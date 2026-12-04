// SPEC-0014-R22, R23, R25-R27: submit, supersede, cancel, busy, and failure
// over the SPEC-0002 v2.1 session contract (`start_search` returns on
// admission; the channel carries `SearchUpdate` emissions and one typed
// terminal `SessionFailure`; `is_final` closes a successful session).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { createSearchController } from "../../src/search/controller.ts";
import {
  isEmptyResult,
  noticeKeys,
  resultRows,
  showSemanticNotice,
  statusLine,
} from "../../src/search/store.ts";
import {
  SEMANTIC_PENDING,
  fakeSearchApi,
  makeFailure,
  makeHit,
  makeUpdate,
} from "./search-fixtures.ts";

const tick = () => new Promise<void>((resolve) => setImmediate(resolve));

describe("submit and supersede (SPEC-0014 R22, R23)", () => {
  test("typing_does_not_start_a_session", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("n");
    controller.setDraft("ne");
    controller.setDraft("needle");
    assert.equal(fake.calls.length, 0);
    assert.equal(controller.getState().status, "idle");

    await controller.submit();
    assert.equal(fake.calls.length, 1);
    assert.equal(fake.calls[0].request.query, "needle");
    assert.equal(fake.calls[0].request.limit, 24);
    assert.equal(fake.calls[0].request.filters, null);
  });

  test("every_emission_is_applied_exactly_once", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.submit();

    const seen: number[] = [];
    fake.emit(0, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
    seen.push(controller.rows().length);
    fake.emit(
      0,
      makeUpdate({ sequence: 1, hits: [makeHit("a", 1), makeHit("b", 1)] }),
    );
    seen.push(controller.rows().length);
    fake.emit(
      0,
      makeUpdate({
        sequence: 2,
        is_final: true,
        stage: "refined",
        hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)],
      }),
    );
    seen.push(controller.rows().length);
    assert.deepEqual(seen, [1, 2, 3]);

    // A duplicate of a sequence already applied changes nothing.
    fake.emit(0, makeUpdate({ sequence: 1, hits: [makeHit("z", 9)] }));
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1", "b:1", "c:1"],
    );
  });

  test("emissions_are_applied_in_arrival_order", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.submit();
    fake.emit(0, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
    const stages = [controller.getState().stage?.stage];
    fake.emit(
      0,
      makeUpdate({ sequence: 1, stage: "hybrid", hits: [makeHit("b", 1)] }),
    );
    stages.push(controller.getState().stage?.stage);
    fake.emit(
      0,
      makeUpdate({ sequence: 2, stage: "refined", hits: [makeHit("c", 1)] }),
    );
    stages.push(controller.getState().stage?.stage);
    assert.deepEqual(stages, ["instant", "hybrid", "refined"]);
  });

  test("new_query_supersedes_the_previous_session", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );

    controller.setDraft("second");
    await controller.submit();
    assert.equal(fake.calls.length, 2);
    assert.equal(fake.calls[1].request.query, "second");
    // The previous list stays until the new session says otherwise (R22).
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );

    // A late update of the superseded call's channel is discarded.
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 1, hits: [makeHit("z", 1)] }),
    );
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );

    fake.emit(
      1,
      makeUpdate({ session_id: 2, sequence: 0, hits: [makeHit("b", 1)] }),
    );
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["b:1"],
    );
  });

  test("previous_list_stays_until_the_first_non_empty_update", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );

    controller.setDraft("second");
    await controller.submit();
    fake.emit(1, makeUpdate({ session_id: 2, sequence: 0, hits: [] }));
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
    assert.equal(isEmptyResult(controller.getState()), false);

    fake.emit(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("b", 1)],
      }),
    );
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["b:1"],
    );
  });

  test("superseded_session_shows_no_error", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );
    controller.setDraft("second");
    await controller.submit();
    fake.emit(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 0,
        is_final: true,
        hits: [makeHit("b", 1)],
      }),
    );
    const state = controller.getState();
    assert.equal(state.outcome, "completed");
    assert.deepEqual(noticeKeys(state), {
      busy: null,
      error: null,
      retry: null,
    });
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["b:1"],
    );
  });
});

describe("cancel and admission (SPEC-0014 R22)", () => {
  test("escape_cancels_and_keeps_the_last_list", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );

    await controller.escape();
    assert.deepEqual(fake.cancelled, [1]);
    const state = controller.getState();
    assert.equal(state.outcome, "cancelled");
    assert.equal(state.status, "settled");
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
    assert.deepEqual(noticeKeys(state), {
      busy: null,
      error: null,
      retry: null,
    });
    // A late update is discarded after the terminal outcome (R21).
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 1, hits: [makeHit("z", 1)] }),
    );
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
  });

  test("escape_clears_an_idle_draft_instead_of_cancelling", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("draft");
    await controller.escape();
    assert.equal(controller.getState().draft, "");
    assert.deepEqual(fake.cancelled, []);
  });

  test("a_session_admitted_before_its_first_update_can_be_cancelled", async () => {
    const fake = fakeSearchApi();
    fake.holdAdmission();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    const pending = controller.submit();
    // An update may arrive before the admission resolves (WP-4.3 contract).
    fake.emit(
      0,
      makeUpdate({ session_id: 42, sequence: 0, hits: [makeHit("a", 1)] }),
    );
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
    fake.admit(0, 42);
    await pending;
    await controller.escape();
    assert.deepEqual(fake.cancelled, [42]);
  });

  test("leaving_the_view_cancels_and_drops_the_slot", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );
    controller.leave();
    const state = controller.getState();
    assert.equal(state.status, "idle");
    assert.equal(state.slot, null);
    assert.deepEqual(fake.cancelled, [1]);
  });
});

describe("busy and failure (SPEC-0014 R26, R27)", () => {
  test("search_busy_keeps_the_previous_list", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 0,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );

    controller.setDraft("second");
    fake.failNext({ kind: "busy" });
    await controller.submit();
    const state = controller.getState();
    assert.equal(state.busy, true);
    assert.equal(state.outcome, null);
    assert.equal(state.retry, null);
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
  });

  test("search_busy_is_a_transient_notice_not_a_modal", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 0,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );
    controller.setDraft("second");
    fake.failNext(new Error("search busy"));
    await controller.submit();

    assert.deepEqual(noticeKeys(controller.getState()), {
      busy: "search.notice.busy",
      error: null,
      retry: null,
    });
    controller.dismissBusy();
    assert.equal(controller.getState().busy, false);
    // The last list is still rendered and search remains usable.
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
  });

  test("search_busy_is_not_retried_automatically", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 0,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );
    controller.setDraft("second");
    fake.failNext({ kind: "busy" });
    await controller.submit();
    // No second call is made; the next explicit submit is the retry path.
    assert.equal(fake.calls.length, 2);
    await tick();
    assert.equal(fake.calls.length, 2);
    assert.equal(controller.getState().status, "settled");
  });

  test("failed_session_keeps_the_last_list_and_offers_retry", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );

    controller.setDraft("second");
    fake.failNext(new Error("store error: C:\\docs\\private.pdf"));
    await controller.submit();

    const state = controller.getState();
    assert.equal(state.outcome, "failed");
    assert.deepEqual(state.retry, { query: "second", filters: null });
    assert.deepEqual(noticeKeys(state), {
      busy: null,
      error: "search.error.sessionFailed",
      retry: "search.action.retry",
    });
    const notices = JSON.stringify(noticeKeys(state));
    assert.equal(notices.includes("private.pdf"), false);
    assert.equal(notices.includes("store error"), false);
    // The last list is kept and the retry is explicit.
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
    await controller.retry();
    assert.equal(fake.calls.length, 3);
    assert.equal(fake.calls[2].request.query, "second");
  });

  test("a_terminal_failure_keeps_the_list_and_retries_the_same_query", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 0, hits: [makeHit("a", 1)] }),
    );

    fake.emit(0, makeFailure("generation_unavailable", 1));
    const state = controller.getState();
    assert.equal(state.outcome, "failed");
    assert.equal(state.failure, "generation_unavailable");
    assert.deepEqual(noticeKeys(state), {
      busy: null,
      error: "search.error.sessionFailed.generationUnavailable",
      retry: "search.action.retry",
    });
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );

    // A second terminal message is not a second error (R21, R27).
    const failed = controller.getState();
    fake.emit(0, makeFailure("store", 1));
    assert.equal(controller.getState(), failed);

    await controller.retry();
    assert.equal(fake.calls.length, 2);
    assert.equal(fake.calls[1].request.query, "first");
    assert.equal(controller.getState().outcome, null);
    assert.equal(controller.getState().failure, null);
  });

  test("a_terminal_failure_before_admission_is_adopted", async () => {
    const fake = fakeSearchApi();
    fake.holdAdmission();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    const pending = controller.submit();
    // The failure names the admitted session before the promise settles.
    fake.emit(0, makeFailure("shutdown_timeout", 42));
    fake.admit(0, 42);
    await pending;

    const state = controller.getState();
    assert.equal(state.outcome, "failed");
    assert.equal(state.failure, "shutdown_timeout");
    assert.equal(state.slot?.id, 42);
    assert.equal(state.slot?.terminal, true);
    assert.deepEqual(state.retry, { query: "needle", filters: null });
  });

  test("a_failure_from_an_older_session_is_discarded", async () => {
    const fake = fakeSearchApi();
    fake.holdAdmission();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    const pending = controller.submit();
    fake.emit(
      0,
      makeUpdate({ session_id: 42, sequence: 0, hits: [makeHit("a", 1)] }),
    );
    // A late failure of a retired session never poisons the active one.
    fake.emit(0, makeFailure("store", 7));

    const state = controller.getState();
    assert.equal(state.outcome, null);
    assert.equal(state.failure, null);
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
    );
    fake.admit(0, 42);
    await pending;
    assert.equal(controller.getState().outcome, null);
  });
});

describe("capabilities and the stage line (SPEC-0014 R24, R25)", () => {
  test("capability_state_comes_from_the_command", async () => {
    const fake = fakeSearchApi();
    fake.setCapabilities(SEMANTIC_PENDING);
    const controller = createSearchController(fake.api);
    await controller.refreshCapabilities();
    assert.equal(controller.getState().semanticReady, false);

    controller.setDraft("needle");
    await controller.submit();
    fake.emit(0, makeUpdate({ session_id: 1, sequence: 0, hits: [] }));
    fake.emit(
      0,
      makeUpdate({ session_id: 1, sequence: 1, is_final: true, hits: [] }),
    );
    assert.equal(isEmptyResult(controller.getState()), true);
    assert.equal(showSemanticNotice(controller.getState()), true);
  });

  test("capability_change_re_reads_the_command", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    await controller.refreshCapabilities();
    assert.equal(controller.getState().semanticReady, true);
    fake.setCapabilities(SEMANTIC_PENDING);
    fake.capabilitiesChanged();
    await tick();
    assert.equal(controller.getState().semanticReady, false);
  });

  test("the_stage_line_tracks_each_emission", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.submit();
    assert.equal(
      statusLine(controller.getState())?.key,
      "search.status.searching",
    );
    fake.emit(0, makeUpdate({ sequence: 0, hits: [] }));
    assert.equal(
      statusLine(controller.getState())?.key,
      "search.status.refining",
    );
    fake.emit(
      0,
      makeUpdate({
        sequence: 1,
        stage: "refined",
        is_final: true,
        took_ms: 12,
        hits: [],
      }),
    );
    assert.deepEqual(statusLine(controller.getState()), {
      key: "search.results.count",
      count: 0,
      elapsedMs: 12,
    });
  });

  test("busy_rejection_during_streaming_keeps_first_session_listening", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 0,
        stage: "instant",
        is_final: false,
        hits: [makeHit("a", 1)],
      }),
    );
    assert.equal(controller.getState().status, "streaming");

    // Query B is rejected with SearchBusy while Query A is still streaming.
    controller.setDraft("second");
    fake.failNext({ kind: "busy" });
    await controller.submit();
    assert.equal(controller.getState().status, "streaming");
    assert.equal(controller.getState().busy, true);

    // Query A's final update must still be accepted and settle the spinner.
    fake.emit(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        stage: "refined",
        is_final: true,
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    assert.equal(controller.getState().status, "settled");
    assert.equal(controller.getState().outcome, "completed");
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1", "b:1"],
    );
  });

  test("cancel_while_start_search_in_flight_cancels_admitted_session", async () => {
    const fake = fakeSearchApi();
    fake.holdAdmission();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    const pending = controller.submit();
    // User cancels before start_search resolves with the backend session id.
    await controller.cancel();
    assert.equal(controller.getState().outcome, "cancelled");
    assert.deepEqual(fake.cancelled, []);

    // When start_search resolves late, the controller must cancel that
    // admitted backend session instead of leaving it orphaned.
    fake.admit(0, 77);
    await pending;
    assert.deepEqual(fake.cancelled, [77]);
  });
});
