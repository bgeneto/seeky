// SPEC-0014-R20, R24, R25, R27, R30: the store keeps identity, stage, and
// empty/failed states, and never carries document data into a notice.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import {
  applySearchUpdate,
  contextDue,
  followPreview,
  currentRow,
  failureErrorKey,
  initialSearchState,
  isEmptyResult,
  noticeKeys,
  resultRows,
  searchBusy,
  selectSearchRow,
  sessionFailed,
  sessionFinished,
  setCapabilities,
  setDraft,
  showSemanticNotice,
  statusLine,
  submitSearch,
  type SearchState,
} from "../../src/search/store.ts";
import {
  SEMANTIC_PENDING,
  makeFailure,
  makeHit,
  makeSnippet,
  makeUpdate,
} from "./search-fixtures.ts";

function start(session = 1, sequence = 0): SearchState {
  return applySearchUpdate(
    submitSearch(initialSearchState(), "needle"),
    makeUpdate({ session_id: session, sequence }),
  );
}

function withHits(docIds: string[], session = 1, sequence = 0): SearchState {
  return applySearchUpdate(
    submitSearch(initialSearchState(), "needle"),
    makeUpdate({
      session_id: session,
      sequence,
      hits: docIds.map((docId) => makeHit(docId, 1)),
    }),
  );
}

describe("store identity and selection (SPEC-0014 R20)", () => {
  test("selection_follows_the_same_hit_across_emissions", () => {
    const instant = withHits(["a", "b", "c"]);
    const selected = selectSearchRow(instant, "b");
    assert.equal(currentRow(selected)?.key, "b");

    // Hybrid inserts a hit above the selection.
    const hybrid = applySearchUpdate(
      selected,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        stage: "hybrid",
        hits: ["x", "a", "b", "c"].map((docId) => makeHit(docId, 1)),
      }),
    );
    assert.equal(currentRow(hybrid)?.key, "b");
    assert.equal(
      resultRows(hybrid).findIndex((row) => row.key === "b"),
      2,
    );
  });

  test("no_other_row_is_selected_when_the_hit_is_gone", () => {
    const instant = withHits(["a", "b", "c"]);
    const selected = selectSearchRow(instant, "b");
    const refined = applySearchUpdate(
      selected,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        stage: "refined",
        is_final: true,
        hits: [makeHit("a", 1), makeHit("c", 1)],
      }),
    );
    assert.equal(currentRow(refined), null);
    assert.equal(refined.selection.selected, null);
  });

  test("a_search_that_ends_without_a_final_list_ends_a_lost_selection", () => {
    const selected = selectSearchRow(withHits(["a", "b"]), "b");
    const lacking = applySearchUpdate(
      selected,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("a", 1)],
      }),
    );
    // The search can still bring the document back.
    assert.equal(lacking.selection.selected, "b");
    assert.equal(followPreview(setDraft(lacking, "needle"), "b").kind, "waits");

    for (const ended of [
      sessionFinished(lacking, "cancelled"),
      sessionFinished(lacking, "failed"),
      sessionFailed(lacking, makeFailure("internal", 1)),
    ]) {
      assert.equal(ended.selection.selected, null);
      assert.equal(followPreview(setDraft(ended, "needle"), "b").kind, "ends");
      // A document that the list still has stays.
      assert.equal(followPreview(setDraft(ended, "needle"), "a").kind, "row");
    }
  });

  test("a_removed_list_ends_the_selection", () => {
    const selected = selectSearchRow(
      setDraft(withHits(["a", "b"]), "needle"),
      "b",
    );
    assert.equal(followPreview(selected, "b").kind, "row");
    const removed = setDraft(selected, "  ");
    assert.equal(removed.selection.selected, null);
    assert.equal(removed.selection.place, null, "the arrows start at the top");
    assert.equal(followPreview(removed, "b").kind, "ends");
  });

  test("the_context_is_asked_for_once_for_each_passage", () => {
    const [row] = resultRows(withHits(["a"]));
    const windowed = { ...row, snippet: makeSnippet(0) };
    assert.equal(contextDue(null, windowed, true), true);
    assert.equal(contextDue(7, windowed, true), true);
    assert.equal(contextDue(1, windowed, false), false);
    // Without its window the request cannot name the passage: it waits for it
    // while the search can bring it.
    assert.equal(contextDue(null, row, true), false);
    assert.equal(contextDue(null, row, false), true);
  });

  test("rows_keep_one_identity_for_a_repeated_hit", () => {
    const instant = withHits(["a", "b"]);
    const hybrid = applySearchUpdate(
      instant,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("a", 1, 0.4), makeHit("b", 1, 0.9)],
      }),
    );
    assert.deepEqual(
      resultRows(hybrid).map((row) => row.key),
      ["a", "b"],
    );
  });
});

describe("stage narrative (SPEC-0014 R24)", () => {
  test("completion_is_shown_only_after_the_final_flag", () => {
    let state = withHits(["a", "b"]);
    let line = statusLine(state);
    assert.equal(line?.key, "search.status.refining");
    assert.equal(
      line?.key === "search.status.refining" && line.stage,
      "instant",
    );
    // The line carries the running count, so a stalled stage still moves
    // (F2 of the 2026-12-03 critique).
    assert.equal(line?.key === "search.status.refining" && line.count, 2);

    state = applySearchUpdate(
      state,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    line = statusLine(state);
    assert.equal(line?.key, "search.status.refining");
    assert.equal(
      line?.key === "search.status.refining" && line.stage,
      "hybrid",
    );
    assert.equal(state.outcome, null);

    state = applySearchUpdate(
      state,
      makeUpdate({
        session_id: 1,
        sequence: 2,
        stage: "refined",
        is_final: true,
        took_ms: 87,
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    line = statusLine(state);
    assert.equal(line?.key, "search.results.count");
    assert.deepEqual(line, {
      key: "search.results.count",
      count: 2,
      elapsedMs: 87,
    });
    assert.equal(state.outcome, "completed");
  });
});

describe("empty and busy states (SPEC-0014 R25, R26)", () => {
  test("empty_instant_keeps_the_previous_list", () => {
    const first = applySearchUpdate(
      withHits(["a", "b"]),
      makeUpdate({
        session_id: 1,
        sequence: 1,
        is_final: true,
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    assert.equal(first.outcome, "completed");
    assert.equal(resultRows(first).length, 2);

    const second = submitSearch(first, "another query");
    assert.equal(resultRows(second).length, 2);
    const instant = applySearchUpdate(
      second,
      makeUpdate({ session_id: 2, sequence: 0, hits: [] }),
    );
    // The previous list stays while the new session searches (R22, R25).
    assert.deepEqual(
      resultRows(instant).map((row) => row.key),
      ["a", "b"],
    );
    assert.equal(instant.stage?.stage, "instant");
    assert.equal(instant.status, "streaming");
  });

  test("final_empty_emission_shows_the_empty_state", () => {
    const state = applySearchUpdate(
      withHits(["a"]),
      makeUpdate({ session_id: 1, sequence: 1, is_final: true, hits: [] }),
    );
    assert.deepEqual(resultRows(state), []);
    assert.equal(isEmptyResult(state), true);
    assert.deepEqual(statusLine(state), {
      key: "search.results.count",
      count: 0,
      elapsedMs: 4,
    });
  });

  test("pending_semantic_capability_is_explained_once", () => {
    const ready = setCapabilities(initialSearchState(), SEMANTIC_PENDING);
    assert.equal(ready.semanticReady, false);

    const state = applySearchUpdate(
      setCapabilities(
        applySearchUpdate(
          submitSearch(ready, "needle"),
          makeUpdate({ session_id: 1, sequence: 0, hits: [] }),
        ),
        SEMANTIC_PENDING,
      ),
      makeUpdate({ session_id: 1, sequence: 1, is_final: true, hits: [] }),
    );
    assert.equal(isEmptyResult(state), true);
    // The explanation is a derived boolean: reading it twice explains once.
    assert.equal(showSemanticNotice(state), true);
    assert.equal(showSemanticNotice(state), true);

    // A non-empty result never carries the explanation.
    const withHitsState = applySearchUpdate(
      submitSearch(ready, "needle"),
      makeUpdate({
        session_id: 1,
        sequence: 0,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );
    assert.equal(showSemanticNotice(withHitsState), false);

    // A ready semantic channel never carries it either.
    const readyState = applySearchUpdate(
      submitSearch(initialSearchState(), "needle"),
      makeUpdate({ session_id: 1, sequence: 0, is_final: true, hits: [] }),
    );
    assert.equal(showSemanticNotice(readyState), false);
  });

  test("search_busy_is_a_transient_notice_not_a_modal", () => {
    const settled = applySearchUpdate(
      withHits(["a"]),
      makeUpdate({
        session_id: 1,
        sequence: 1,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );
    const busy = searchBusy(submitSearch(settled, "next"));
    assert.equal(busy.busy, true);
    assert.equal(busy.outcome, null);
    assert.equal(busy.retry, null);
    assert.deepEqual(noticeKeys(busy), {
      busy: "search.notice.busy",
      error: null,
      retry: null,
    });
    // No session was started and the list is untouched.
    assert.deepEqual(
      resultRows(busy).map((row) => row.key),
      ["a"],
    );
    assert.equal(busy.status, "settled");
    assert.equal(busy.slot?.terminal, true);
  });
});

describe("terminal outcomes (SPEC-0014 R27)", () => {
  test("cancelled_and_superseded_are_not_errors", () => {
    const streaming = withHits(["a"]);
    // A completed session is a final emission, not a terminal error.
    const completed = applySearchUpdate(
      streaming,
      makeUpdate({
        session_id: 1,
        sequence: 1,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );
    assert.equal(completed.outcome, "completed");
    assert.deepEqual(noticeKeys(completed), {
      busy: null,
      error: null,
      retry: null,
    });
    for (const outcome of ["cancelled", "superseded"] as const) {
      const state = sessionFinished(streaming, outcome);
      assert.equal(state.outcome, outcome);
      assert.equal(state.retry, null);
      assert.deepEqual(noticeKeys(state), {
        busy: null,
        error: null,
        retry: null,
      });
      assert.deepEqual(
        resultRows(state).map((row) => row.key),
        ["a"],
      );
    }
  });

  test("a_terminal_failure_keeps_the_cause_and_one_error_key", () => {
    const state = sessionFailed(
      withHits(["a", "b"]),
      makeFailure("ranking", 1),
    );
    assert.equal(state.outcome, "failed");
    assert.equal(state.failure, "ranking");
    assert.equal(state.status, "settled");
    assert.equal(state.slot?.terminal, true);
    assert.deepEqual(
      resultRows(state).map((row) => row.key),
      ["a", "b"],
    );
    assert.deepEqual(state.retry, { query: "needle", filters: null });
    assert.deepEqual(noticeKeys(state), {
      busy: null,
      error: "search.error.sessionFailed.ranking",
      retry: "search.action.retry",
    });

    // The five causes each select their own key; a rejected start has none.
    assert.equal(
      failureErrorKey("generation_unavailable"),
      "search.error.sessionFailed.generationUnavailable",
    );
    assert.equal(
      failureErrorKey("shutdown_timeout"),
      "search.error.sessionFailed.shutdownTimeout",
    );
    assert.equal(failureErrorKey("store"), "search.error.sessionFailed.store");
    assert.equal(
      failureErrorKey("internal"),
      "search.error.sessionFailed.internal",
    );
    assert.equal(failureErrorKey(null), "search.error.sessionFailed");

    // A second terminal message changes nothing (R21).
    assert.equal(sessionFailed(state, makeFailure("store", 1)), state);
    // A failure from an older session is discarded.
    const streaming = withHits(["a"]);
    assert.equal(sessionFailed(streaming, makeFailure("store", 7)), streaming);

    // An early SessionFailure on a 2nd query (while status === "starting" and
    // slot still holds query 1's id) must settle the search instead of being
    // silently dropped.
    const settledFirst = applySearchUpdate(
      submitSearch(initialSearchState(), "first"),
      makeUpdate({
        session_id: 1,
        sequence: 0,
        is_final: true,
        hits: [makeHit("a", 1)],
      }),
    );
    const startingSecond = submitSearch(settledFirst, "second");
    const failedSecond = sessionFailed(
      startingSecond,
      makeFailure("ranking", 2),
    );
    assert.equal(failedSecond.status, "settled");
    assert.equal(failedSecond.outcome, "failed");
    assert.equal(failedSecond.failure, "ranking");
    assert.equal(failedSecond.slot?.id, 2);
  });

  test("failed_outcome_keeps_the_list_and_sets_the_retry", () => {
    const state = sessionFinished(withHits(["a", "b"]), "failed");
    assert.equal(state.outcome, "failed");
    assert.deepEqual(
      resultRows(state).map((row) => row.key),
      ["a", "b"],
    );
    assert.deepEqual(state.retry, { query: "needle", filters: null });
    assert.deepEqual(noticeKeys(state), {
      busy: null,
      error: "search.error.sessionFailed",
      retry: "search.action.retry",
    });
    // A failed session leaves search usable: a new submit starts from it.
    const next = submitSearch(state, "other");
    assert.equal(next.outcome, null);
    assert.equal(next.retry, null);
  });

  test("session_error_text_is_never_displayed", () => {
    const state = sessionFinished(withHits(["a"]), "failed");
    // The failure action takes no error argument: the typed `SessionError`
    // has nowhere to enter the state, and only message keys leave the store.
    assert.equal("error" in state, false);
    assert.equal("message" in state, false);
    const notices = JSON.stringify(noticeKeys(state));
    assert.equal(notices.includes("store error"), false);
    assert.equal(notices.includes("C:"), false);
    assert.equal(notices.includes("doc.pdf"), false);
    for (const key of Object.values(noticeKeys(state))) {
      if (key !== null) {
        assert.match(key, /^[a-z][a-z0-9]*(\.[a-z][A-Za-z0-9]*)+$/);
      }
    }

    // A terminal failure records only its category; the store never holds the
    // engine text, and only the category's message key leaves it.
    const terminal = sessionFailed(withHits(["a"]), makeFailure("internal", 1));
    assert.equal(terminal.failure, "internal");
    const terminalNotices = JSON.stringify(noticeKeys(terminal));
    assert.equal(terminalNotices.includes("stage panic"), false);
    assert.equal(terminalNotices.includes("private.pdf"), false);
    for (const key of Object.values(noticeKeys(terminal))) {
      if (key !== null) {
        assert.match(key, /^[a-z][a-z0-9]*(\.[a-z][A-Za-z0-9]*)+$/);
      }
    }
  });

  test("notices_and_errors_contain_no_document_identifiers", () => {
    const failed = sessionFinished(withHits(["secret-doc"]), "failed");
    const busy = searchBusy(submitSearch(failed, "private query"));
    for (const state of [failed, busy]) {
      const notices = JSON.stringify(noticeKeys(state));
      assert.equal(notices.includes("secret-doc"), false);
      assert.equal(notices.includes("private query"), false);
      assert.equal(notices.includes("docs"), false);
      const line = JSON.stringify(statusLine(state));
      assert.equal(line.includes("docs"), false);
      assert.equal(line.includes("secret-doc"), false);
    }
  });
});
