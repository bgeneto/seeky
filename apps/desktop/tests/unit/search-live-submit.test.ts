// Adaptive intent-aware live search and two-tier rerank gating
// (SPEC-0014-R23 v0.20, SPEC-0014-R147). Every timer test uses an injected
// deterministic clock and scheduler — zero wall-clock sleeps.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { createDesktopApi, utcOffsetMinutes } from "../../src/api/desktop.ts";
import type { SearchUpdate } from "../../src/api/types.ts";
import { createSearchController } from "../../src/search/controller.ts";
import {
  LIVE_SUBMIT_CONFIG,
  initialLiveSubmitState,
  isIncompleteQuery,
  markLiveDispatched,
  planLiveSubmit,
} from "../../src/search/liveSubmit.ts";
import { statusLine } from "../../src/search/store.ts";
import { fakeDesktopTransport } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";

type ScheduledTask = {
  id: number;
  runAt: number;
  cancelled: boolean;
  fn: () => void;
};

function createFakeClock(startMs = 1000) {
  let now = startMs;
  let nextId = 1;
  const tasks: ScheduledTask[] = [];

  function schedule(fn: () => void, delayMs: number): () => void {
    const task: ScheduledTask = {
      id: nextId++,
      runAt: now + delayMs,
      cancelled: false,
      fn,
    };
    tasks.push(task);
    return () => {
      task.cancelled = true;
    };
  }

  function advance(deltaMs: number): void {
    const target = now + deltaMs;
    while (true) {
      const due = tasks
        .filter((t) => !t.cancelled && t.runAt <= target)
        .sort((a, b) => a.runAt - b.runAt || a.id - b.id)[0];
      if (!due) break;
      due.cancelled = true;
      now = due.runAt;
      due.fn();
    }
    now = target;
  }

  return {
    nowMs: () => now,
    schedule,
    advance,
    pendingCount: () => tasks.filter((t) => !t.cancelled).length,
  };
}

describe("adaptive live-search scheduler (SPEC-0014-R23 v0.20)", () => {
  test("adaptive_cadence_scales_with_typing_speed", () => {
    // Fast burst typing (60 ms between keys) builds a low EWMA and waits
    // briefly for the burst pause; completing a word trims the delay.
    let fast = initialLiveSubmitState();
    let t = 1000;
    for (const draft of ["qu", "qua", "quan", "quant", "quantu", "quantum"]) {
      const res = planLiveSubmit(fast, {
        draft,
        kind: "typing",
        filtersKey: "null",
        rerankEnabled: false,
        nowMs: t,
      });
      fast = res.state;
      t += 60;
    }
    const fastMidWord = planLiveSubmit(fast, {
      draft: "quantums",
      kind: "typing",
      filtersKey: "null",
      rerankEnabled: false,
      nowMs: t,
    });
    assert.equal(fastMidWord.intent.kind, "schedule");
    assert.ok(
      fastMidWord.intent.delayMs >= LIVE_SUBMIT_CONFIG.fastMinMs &&
        fastMidWord.intent.delayMs <= LIVE_SUBMIT_CONFIG.fastMaxMs,
    );

    const fastWordBoundary = planLiveSubmit(fast, {
      draft: "quantum ",
      kind: "typing",
      filtersKey: "null",
      rerankEnabled: false,
      nowMs: t,
    });
    assert.equal(fastWordBoundary.intent.kind, "schedule");
    assert.ok(
      fastWordBoundary.intent.delayMs < fastMidWord.intent.delayMs,
      "word boundary shortens the fast-burst pause",
    );

    // Slow exploratory typing (300 ms between keys) stays responsive without
    // ballooning to 2.2x the interval.
    let slow = initialLiveSubmitState();
    let st = 2000;
    for (const draft of ["qu", "qua", "quan", "quant"]) {
      const res = planLiveSubmit(slow, {
        draft,
        kind: "typing",
        filtersKey: "null",
        rerankEnabled: false,
        nowMs: st,
      });
      slow = res.state;
      st += 300;
    }
    const slowRes = planLiveSubmit(slow, {
      draft: "quantum",
      kind: "typing",
      filtersKey: "null",
      rerankEnabled: false,
      nowMs: st,
    });
    assert.equal(slowRes.intent.kind, "schedule");
    assert.ok(
      slowRes.intent.delayMs >= LIVE_SUBMIT_CONFIG.slowMinMs &&
        slowRes.intent.delayMs <= LIVE_SUBMIT_CONFIG.slowMaxMs,
    );

    // Continuous typing past maxWaitMs fires immediately at a word boundary.
    const maxWait = planLiveSubmit(fast, {
      draft: "quantum wells ",
      kind: "typing",
      filtersKey: "null",
      rerankEnabled: false,
      nowMs: (fast.burstStartMs ?? t) + LIVE_SUBMIT_CONFIG.maxWaitMs + 10,
    });
    assert.equal(maxWait.intent.kind, "run");

    // Backspace uses the calmer delete delay, and clearing cancels immediately.
    const del = planLiveSubmit(fast, {
      draft: "quant",
      kind: "delete",
      filtersKey: "null",
      rerankEnabled: false,
      nowMs: t + 50,
    });
    assert.equal(del.intent.kind, "schedule");
    assert.equal(del.intent.delayMs, LIVE_SUBMIT_CONFIG.deleteDelayMs);

    const empty = planLiveSubmit(fast, {
      draft: "   ",
      kind: "delete",
      filtersKey: "null",
      rerankEnabled: false,
      nowMs: t + 100,
    });
    assert.equal(empty.intent.kind, "cancel");
  });

  test("paste_and_drop_submit_immediately_with_rerank", () => {
    const initial = initialLiveSubmitState();
    const pasted = planLiveSubmit(initial, {
      draft: "Campo Elétrico Poços Quânticos",
      kind: "paste",
      filtersKey: "null",
      rerankEnabled: true,
      nowMs: 1000,
    });
    assert.deepEqual(pasted.intent, {
      kind: "run",
      stopAfter: null,
      upgradeAfterMs: null,
    });

    const dispatched = markLiveDispatched(
      pasted.state,
      "Campo Elétrico Poços Quânticos",
      "null",
      null,
      1000,
    );
    const duplicate = planLiveSubmit(dispatched, {
      draft: "  Campo Elétrico Poços Quânticos  ",
      kind: "paste",
      filtersKey: "null",
      rerankEnabled: true,
      nowMs: 1050,
    });
    assert.deepEqual(duplicate.intent, { kind: "none" });

    const dropped = planLiveSubmit(initial, {
      draft: "dropped phrase",
      kind: "drop",
      filtersKey: "null",
      rerankEnabled: true,
      nowMs: 1200,
    });
    assert.deepEqual(dropped.intent, {
      kind: "run",
      stopAfter: null,
      upgradeAfterMs: null,
    });
  });

  test("incomplete_syntax_holds_auto_submit", () => {
    for (const draft of [
      "",
      "a",
      " a ",
      '"quantum wells',
      "(quantum OR wells",
      "quantum AND",
      "quantum OR",
      "quantum NOT",
      "quantum +",
      "quantum -",
      "quantum ext:",
      "in:",
      "after:",
      "before:",
    ]) {
      assert.equal(
        isIncompleteQuery(draft),
        true,
        `expected incomplete: ${JSON.stringify(draft)}`,
      );
    }

    for (const draft of [
      "ab",
      '"quantum wells"',
      "(quantum OR wells)",
      "quantum ext:pdf",
      "quantum -draft",
    ]) {
      assert.equal(
        isIncompleteQuery(draft),
        false,
        `expected complete: ${JSON.stringify(draft)}`,
      );
    }
  });

  test("a_date_word_without_a_value_holds_the_search", () => {
    // SPEC-0014-R133: the value of the word is still to come.
    for (const draft of [
      "report date:",
      "report Date:",
      "after:",
      "report before:",
      "report in:",
      "report ext:",
    ]) {
      const planned = planLiveSubmit(initialLiveSubmitState(), {
        draft,
        kind: "type",
        filtersKey: "null",
        rerankEnabled: false,
        nowMs: 1000,
      });
      assert.deepEqual(planned.intent, { kind: "none" }, draft);
    }
    // No `size:` filter exists, so nothing waits for its value.
    for (const draft of ["report date:2024", "report 2024-03-01", "size:"]) {
      assert.equal(isIncompleteQuery(draft), false, draft);
    }
  });

  test("a_search_sends_the_offset_from_utc", async (t) => {
    // SPEC-0014-R133, SPEC-0002-R72. `getTimezoneOffset` counts to the west,
    // the engine counts to the east.
    let toTheWest = 180;
    t.mock.method(Date.prototype, "getTimezoneOffset", () => toTheWest);
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    const request = { query: "report", limit: 10, filters: null };
    await api.startSearch(request, () => {});
    // The offset of that moment, not of the start of the app.
    toTheWest = -330;
    await api.startSearch(request, () => {});
    toTheWest = 0;
    await api.startSearch(request, () => {});
    assert.deepEqual(
      fake.invocations
        .filter((call) => call.command === "start_search")
        .map((call) => call.args?.utcOffsetMinutes),
      [-180, 330, 0],
    );
    assert.equal(utcOffsetMinutes(new Date()), 0);
  });

  test("only_a_search_that_starts_by_itself_says_typing", async () => {
    // SPEC-0014-R135.
    const fake = fakeDesktopTransport({ searchHistoryEnabled: true });
    const api = createDesktopApi(fake.transport);
    const clock = createFakeClock(1000);
    let rerankOn = true;
    const controller = createSearchController(api, {
      nowMs: clock.nowMs,
      schedule: clock.schedule,
      isRerankEnabled: () => rerankOn,
    });
    controller.start();
    const sent = () =>
      fake.invocations
        .filter((call) => call.command === "start_search")
        .map((call) => [call.args?.query, call.args?.typing ?? false]);
    let session = 0;
    const settle = async () => {
      clock.advance(1000);
      await Promise.resolve();
    };
    const refined = async () => {
      session += 1;
      fake.emitSearch(
        sent().length - 1,
        makeUpdate({
          session_id: session,
          sequence: 1,
          stage: "refined",
          hits: [makeHit("a", 1)],
          is_final: true,
        }),
      );
      await Promise.resolve();
      await settle();
    };

    // The person writes; the pass of the reranker says the same.
    controller.inputDraft("contr", "typing");
    await settle();
    await refined();
    assert.deepEqual(sent(), [
      ["contr", true],
      ["contr", true],
    ]);

    // A deletion is writing too. A space at the end ends the word.
    rerankOn = false;
    controller.inputDraft("cont", "delete");
    await settle();
    controller.inputDraft("nota ", "typing");
    await settle();
    // A pasted text is complete.
    controller.inputDraft("aluguel", "paste");
    await settle();
    assert.deepEqual(sent().slice(2), [
      ["cont", true],
      ["nota", false],
      ["aluguel", false],
    ]);

    // Enter, the history, a change of filters, and a repetition say nothing.
    const before = sent().length;
    // Another text: Enter does not start the running search again (R148).
    controller.setDraft("alugueis");
    await controller.submit();
    await controller.activateHistory({
      id: "1",
      query: "recibo",
      filters: {},
      recorded_at_ms: 0,
    });
    await controller.setFilterDraft({
      ...controller.getState().filterDraft,
      extensions: ["pdf"],
    });
    fake.emitSearch(sent().length - 1, {
      session_id: 99,
      cause: "internal",
    });
    await controller.retry();
    const explicit = sent().slice(before);
    assert.equal(explicit.length, 4);
    assert.deepEqual(
      explicit.map(([, typing]) => typing),
      [false, false, false, false],
    );

    controller.stop();
  });

  test("two_tier_live_search_gates_rerank_until_settle", async () => {
    const fake = fakeDesktopTransport({ searchHistoryEnabled: true });
    const api = createDesktopApi(fake.transport);
    const clock = createFakeClock(1000);
    let rerankOn = true;
    const controller = createSearchController(api, {
      nowMs: clock.nowMs,
      schedule: clock.schedule,
      isRerankEnabled: () => rerankOn,
    });
    controller.start();

    // User types "quantum" -> tier 1 runs with stopAfter: "refined" after pause.
    controller.inputDraft("qu", "typing");
    clock.advance(80);
    controller.inputDraft("quant", "typing");
    clock.advance(80);
    controller.inputDraft("quantum", "typing");
    assert.equal(
      fake.invocations.filter((c) => c.command === "start_search").length,
      0,
      "no search fired mid-burst",
    );

    clock.advance(250);
    await Promise.resolve();
    const afterTier1 = fake.invocations.filter(
      (c) => c.command === "start_search",
    );
    assert.equal(afterTier1.length, 1);
    assert.equal(afterTier1[0].args?.query, "quantum");
    assert.equal(
      afterTier1[0].args?.stopAfter,
      "refined",
      "tier 1 caps at refined while rerank is enabled",
    );

    // User resumes typing BEFORE rerankSettleMs (220 ms): tier 2 must be cancelled!
    clock.advance(100);
    controller.inputDraft("quantum wells", "typing");
    clock.advance(150);
    await Promise.resolve();
    assert.equal(
      fake.invocations.filter((c) => c.command === "start_search").length,
      1,
      "resuming typing cancels the pending rerank upgrade",
    );

    // Pause long enough for tier 1 ("quantum wells", stopAfter: "refined")
    clock.advance(200);
    await Promise.resolve();
    const afterSecondTier1 = fake.invocations.filter(
      (c) => c.command === "start_search",
    );
    assert.equal(afterSecondTier1.length, 2);
    assert.equal(afterSecondTier1[1].args?.query, "quantum wells");
    assert.equal(afterSecondTier1[1].args?.stopAfter, "refined");

    // Tier 1 for "quantum wells" completes at Refined: only now may the
    // settle delay start counting (S3.1).
    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 2,
        stage: "refined",
        hits: [makeHit("refined", 1)],
        is_final: true,
      }),
    );
    await Promise.resolve();

    // Now the user stops typing and waits past rerankSettleMs -> tier 2 upgrades!
    clock.advance(LIVE_SUBMIT_CONFIG.rerankSettleMs + 10);
    await Promise.resolve();
    const afterTier2 = fake.invocations.filter(
      (c) => c.command === "start_search",
    );
    assert.equal(afterTier2.length, 3);
    assert.equal(afterTier2[2].args?.query, "quantum wells");
    assert.equal(
      afterTier2[2].args?.stopAfter,
      undefined,
      "tier 2 omits stopAfter so full Reranked stage runs",
    );

    // When rerank is OFF, live search runs once with no tier-2 upgrade.
    rerankOn = false;
    controller.invalidateLiveCache();
    controller.inputDraft("optics", "typing");
    clock.advance(1000);
    await Promise.resolve();
    const afterRerankOff = fake.invocations.filter(
      (c) => c.command === "start_search",
    );
    assert.equal(afterRerankOff.length, 4);
    assert.equal(afterRerankOff[3].args?.query, "optics");
    assert.equal(afterRerankOff[3].args?.stopAfter, undefined);

    controller.stop();
  });

  test("live_search_upgrade_waits_for_refined_and_never_regresses_to_instant", async () => {
    // S3.1: the tier-2 rerank upgrade is armed by tier 1's completed `Refined`
    // emission (never by dispatch), and the upgrade session's `Instant`/`Hybrid`
    // emissions never replace the `Refined` list with the lexical-only one.
    const fake = fakeDesktopTransport({ searchHistoryEnabled: true });
    const api = createDesktopApi(fake.transport);
    const clock = createFakeClock(1000);
    const controller = createSearchController(api, {
      nowMs: clock.nowMs,
      schedule: clock.schedule,
      isRerankEnabled: () => true,
    });
    controller.start();

    controller.inputDraft("quantum", "typing");
    clock.advance(400);
    await Promise.resolve();
    const tier1 = fake.invocations.filter((c) => c.command === "start_search");
    assert.equal(tier1.length, 1);
    assert.equal(tier1[0].args?.query, "quantum");
    assert.equal(tier1[0].args?.stopAfter, "refined");

    // A slow tier 1 must never be cancelled by an upgrade timer started at
    // dispatch: with no `Refined` emission yet, no second search may run.
    clock.advance(LIVE_SUBMIT_CONFIG.rerankSettleMs * 3);
    await Promise.resolve();
    assert.equal(
      fake.invocations.filter((c) => c.command === "start_search").length,
      1,
      "no upgrade fires before tier 1 emits Refined",
    );

    // Tier 1's last update is `Refined`: the list is rendered, and the settle
    // delay starts from this completion.
    fake.emitSearch(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 2,
        stage: "refined",
        hits: [makeHit("refined", 1)],
        is_final: true,
      }),
    );
    await Promise.resolve();
    assert.equal(controller.getState().view?.stage, "refined");
    assert.equal(controller.getState().status, "settled");

    // The user has stopped typing: the same query now upgrades to full ranking.
    // The silent upgrade keeps the rendered Refined stage line without
    // flickering back to `"starting"` / "Searching...".
    const observedStatuses: string[] = [];
    const observedStatusKeys: (string | null)[] = [];
    const unsub = controller.subscribe(() => {
      const s = controller.getState();
      observedStatuses.push(s.status);
      observedStatusKeys.push(statusLine(s)?.key ?? null);
    });
    clock.advance(LIVE_SUBMIT_CONFIG.rerankSettleMs + 1);
    await Promise.resolve();
    unsub();
    const upgraded = fake.invocations.filter(
      (c) => c.command === "start_search",
    );
    assert.equal(upgraded.length, 2);
    assert.equal(upgraded[1].args?.query, "quantum");
    assert.equal(
      upgraded[1].args?.stopAfter,
      undefined,
      "the upgrade omits stopAfter",
    );
    assert.ok(
      !observedStatuses.includes("starting"),
      "silent tier-2 upgrade never flickers status to starting",
    );
    assert.ok(
      !observedStatusKeys.includes("search.status.searching"),
      "silent tier-2 upgrade never flickers status line to Searching...",
    );
    assert.equal(controller.getState().stage?.stage, "refined");
    assert.equal(
      statusLine(controller.getState())?.key,
      "search.results.count",
    );

    // The upgrade session restarts the pipeline: its lexical-only emissions
    // must not overwrite the refined list.
    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 0,
        stage: "instant",
        hits: [makeHit("lexical", 1)],
      }),
    );
    await Promise.resolve();
    assert.equal(
      controller.getState().view?.stage,
      "refined",
      "an Instant emission of the upgrade never regresses the view",
    );
    assert.equal(controller.getState().stage?.stage, "refined");
    assert.deepEqual(
      controller.rows().map((row) => row.hit.doc_id),
      ["refined"],
    );

    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("dense", 1)],
      }),
    );
    await Promise.resolve();
    assert.equal(
      controller.getState().view?.stage,
      "refined",
      "a Hybrid emission of the upgrade never regresses the view",
    );

    // The upgrade's `Reranked` emission is the one that replaces the list.
    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 2,
        stage: "reranked",
        hits: [makeHit("reranked", 1)],
        is_final: true,
      }),
    );
    await Promise.resolve();
    assert.equal(controller.getState().view?.stage, "reranked");
    assert.deepEqual(
      controller.rows().map((row) => row.hit.doc_id),
      ["reranked"],
    );
    assert.equal(controller.getState().status, "settled");

    controller.stop();
  });

  test("auto_submit_records_history_only_after_an_action", async () => {
    const fake = fakeDesktopTransport({ searchHistoryEnabled: true });
    const api = createDesktopApi(fake.transport);
    const clock = createFakeClock(5000);
    const controller = createSearchController(api, {
      nowMs: clock.nowMs,
      schedule: clock.schedule,
      isRerankEnabled: () => false,
    });
    controller.start();
    await Promise.resolve();

    // Auto-submit fires after typing pause, completes final emission, but does
    // NOT record in history on admission.
    controller.inputDraft("quantum", "typing");
    clock.advance(400);
    await Promise.resolve();
    const finalUpdate: SearchUpdate = makeUpdate({
      session_id: 1,
      sequence: 0,
      stage: "refined",
      hits: [makeHit("a", 1)],
      is_final: true,
    });
    fake.emitSearch(0, finalUpdate);
    await Promise.resolve();

    assert.equal(
      fake.invocations.filter((c) => c.command === "record_search").length,
      0,
      "auto submit never records on admission",
    );

    // No time records it; an action on a result does.
    clock.advance(60_000);
    await Promise.resolve();
    assert.equal(
      fake.invocations.filter((c) => c.command === "record_search").length,
      0,
    );
    controller.recordAction(controller.getState().shown);
    await Promise.resolve();
    const recorded = fake.invocations.filter(
      (c) => c.command === "record_search",
    );
    assert.equal(recorded.length, 1);
    assert.equal(recorded[0].args?.query, "quantum");

    // A second auto-submit followed immediately by opening a result records on reveal.
    controller.inputDraft("quantum wells", "paste");
    await Promise.resolve();
    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 0,
        stage: "refined",
        hits: [makeHit("b", 1)],
        is_final: true,
      }),
    );
    await Promise.resolve();
    assert.equal(
      fake.invocations.filter((c) => c.command === "record_search").length,
      1,
    );
    controller.recordAction(controller.getState().shown);
    await Promise.resolve();
    assert.equal(
      fake.invocations.filter((c) => c.command === "record_search").length,
      2,
      "opening a result commits an uncommitted auto search",
    );

    controller.stop();
  });

  // SPEC-0014-R23: a live search sends the trimmed query to the engine but
  // never writes it back into the field. Regression: a search fired on the
  // space keystroke (max-wait), after a pause following the space (debounce),
  // or by the rerank upgrade replaced the draft with its trimmed form, so the
  // next keystroke glued the words together ("contrato imóvel" became
  // "contratoimóvel").
  test("live_search_never_rewrites_the_typed_draft", async () => {
    // Each keystroke appends to what the controlled <input> shows: the draft.
    function typeText(
      controller: ReturnType<typeof createSearchController>,
      clock: ReturnType<typeof createFakeClock>,
      text: string,
      gapMs: number,
    ): void {
      for (const ch of text) {
        controller.inputDraft(controller.getState().draft + ch, "typing");
        clock.advance(gapMs);
      }
    }

    for (const rerank of [false, true]) {
      for (const pauseAfterSpaceMs of [0, 400]) {
        const fake = fakeDesktopTransport({ searchHistoryEnabled: false });
        const clock = createFakeClock(1000);
        const controller = createSearchController(
          createDesktopApi(fake.transport),
          {
            nowMs: clock.nowMs,
            schedule: clock.schedule,
            isRerankEnabled: () => rerank,
          },
        );
        controller.start();
        const label = `rerank=${rerank} pause=${pauseAfterSpaceMs}`;

        typeText(controller, clock, "contrato ", 100);
        clock.advance(pauseAfterSpaceMs);
        await Promise.resolve();
        const queries = fake.invocations
          .filter((c) => c.command === "start_search")
          .map((c) => c.args?.query);
        assert.ok(
          queries.includes("contrato"),
          `${label}: a live search fired with the trimmed query`,
        );
        assert.equal(
          controller.getState().draft,
          "contrato ",
          `${label}: the typed space survives the live search`,
        );

        typeText(controller, clock, "imóvel", 100);
        clock.advance(2000);
        await Promise.resolve();
        assert.equal(controller.getState().draft, "contrato imóvel", label);
        controller.stop();
      }
    }
  });

  test("live_search_trailing_space_keeps_tier2_upgrade_armed", async () => {
    // A6: typing a trailing space during the 220 ms Tier-2 settle window
    // produces `intent: { kind: "none" }` and must not cancel the armed
    // Tier-2 rerank upgrade timer.
    // M6: if the Tier-2 upgrade terminates below `stageFloor` with
    // `is_final: true` (e.g. degraded cache-miss session), its terminal
    // hits and stage are adopted instead of silently discarded.
    const fake = fakeDesktopTransport({ searchHistoryEnabled: false });
    const api = createDesktopApi(fake.transport);
    const clock = createFakeClock(1000);
    const controller = createSearchController(api, {
      nowMs: clock.nowMs,
      schedule: clock.schedule,
      isRerankEnabled: () => true,
    });
    controller.start();

    controller.inputDraft("hello", "typing");
    clock.advance(400);
    await Promise.resolve();
    const tier1 = fake.invocations.filter((c) => c.command === "start_search");
    assert.equal(tier1.length, 1);
    assert.equal(tier1[0].args?.query, "hello");
    assert.equal(tier1[0].args?.stopAfter, "refined");

    // Tier 1 completes at Refined, arming the 220 ms Tier-2 settle timer.
    fake.emitSearch(
      0,
      makeUpdate({
        session_id: 1,
        sequence: 2,
        stage: "refined",
        hits: [makeHit("refined", 1)],
        is_final: true,
      }),
    );
    await Promise.resolve();
    assert.equal(controller.getState().view?.stage, "refined");
    assert.equal(controller.getState().status, "settled");

    // User types a trailing space mid-settle window: normalized query is
    // unchanged, so the Tier-2 upgrade timer must stay armed.
    clock.advance(Math.floor(LIVE_SUBMIT_CONFIG.rerankSettleMs / 2));
    controller.inputDraft("hello ", "typing");
    assert.equal(controller.getState().draft, "hello ");

    // Remaining settle window elapses -> Tier-2 upgrade still dispatches!
    clock.advance(LIVE_SUBMIT_CONFIG.rerankSettleMs);
    await Promise.resolve();
    const upgraded = fake.invocations.filter(
      (c) => c.command === "start_search",
    );
    assert.equal(
      upgraded.length,
      2,
      "trailing space during settle window must not drop Tier-2 upgrade",
    );
    assert.equal(upgraded[1].args?.query, "hello");
    assert.equal(upgraded[1].args?.stopAfter, undefined);
    assert.notEqual(
      controller.getState().status,
      "starting",
      "Tier-2 upgrade preserves visible status without starting flicker",
    );
    assert.equal(
      statusLine(controller.getState())?.key,
      "search.results.count",
    );

    // Non-final below-floor update is still suppressed by stageFloor.
    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 0,
        stage: "instant",
        hits: [makeHit("transient-instant", 1)],
        is_final: false,
      }),
    );
    await Promise.resolve();
    assert.deepEqual(
      controller.rows().map((row) => row.hit.doc_id),
      ["refined"],
    );

    // Final degraded update below stageFloor is adopted so the terminal
    // result is never silently discarded.
    fake.emitSearch(
      1,
      makeUpdate({
        session_id: 2,
        sequence: 1,
        stage: "instant",
        hits: [makeHit("degraded-final", 1)],
        is_final: true,
      }),
    );
    await Promise.resolve();
    assert.equal(controller.getState().status, "settled");
    assert.equal(controller.getState().outcome, "completed");
    assert.equal(controller.getState().view?.stage, "instant");
    assert.equal(controller.getState().stage?.stage, "instant");
    assert.deepEqual(
      controller.rows().map((row) => row.hit.doc_id),
      ["degraded-final"],
    );

    controller.stop();
  });
});
