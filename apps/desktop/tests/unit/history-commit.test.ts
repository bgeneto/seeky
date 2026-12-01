// The commit policy of WP-7.10 (SPEC-0014-R74, R75, R76, §5.14). Every test
// drives the pure reducer with its own `nowMs`: no test waits 2 seconds, none
// starts a search, and none reads a wall clock.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import type { MetadataFilter } from "../../src/api/types.ts";
import {
  SEARCH_HISTORY_DWELL_MS,
  applyHistoryCommit,
  dwellDelay,
  filtersEqual,
  initialHistoryCommit,
  mayRecord,
  type HistoryCommitEvent,
  type HistoryCommitResult,
  type HistoryCommitState,
} from "../../src/search/historyCommit.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const MODULE = join(desktop, "src", "search", "historyCommit.ts");

/** The filters of one session: one extension and one size bound. */
function filters(overrides: Partial<MetadataFilter> = {}): MetadataFilter {
  return {
    extensions: ["pdf"],
    modified_after_ns: null,
    modified_before_ns: null,
    folder: null,
    min_bytes: 1024,
    max_bytes: null,
    ...overrides,
  };
}

/** A policy whose flag read returned `enabled`. */
function policy(enabled: boolean | null = true): HistoryCommitState {
  return applyHistoryCommit(initialHistoryCommit(), { type: "flag", enabled })
    .state;
}

/** Applies a list of events, collecting every record request asked for. */
function run(
  state: HistoryCommitState,
  events: readonly HistoryCommitEvent[],
): { state: HistoryCommitState; records: string[]; last: HistoryCommitResult } {
  let current = state;
  const records: string[] = [];
  let last: HistoryCommitResult = { state, record: null };
  for (const event of events) {
    last = applyHistoryCommit(current, event);
    current = last.state;
    if (last.record !== null) records.push(last.record.query);
  }
  return { state: current, records, last };
}

function admitted(
  mode: "submit" | "retry" | "replay" | "filters",
  query: string,
  at: MetadataFilter | null = null,
): HistoryCommitEvent {
  return { type: "admitted", mode, sessionId: 1, query, filters: at };
}

describe("the commit rule (SPEC-0014-R75)", () => {
  test("enter_records_once_on_admission", () => {
    const { records } = run(policy(), [admitted("submit", "budget 2026")]);
    assert.deepEqual(records, ["budget 2026"], "one record at admission");
  });

  test("search_button_records_once_on_admission", () => {
    // The Search button is the same explicit submit path as Enter.
    const { records } = run(policy(), [admitted("submit", "needle")]);
    assert.deepEqual(records, ["needle"]);
  });

  test("retry_records_on_admission", () => {
    const { records } = run(policy(), [
      admitted("submit", "flaky query"),
      { type: "rejected" },
      admitted("retry", "flaky query"),
    ]);
    assert.deepEqual(records, ["flaky query", "flaky query"]);
  });

  test("whitespace_submit_records_nothing", () => {
    for (const query of ["", " ", "\t\n  "]) {
      const { records } = run(policy(), [admitted("submit", query)]);
      assert.deepEqual(records, [], `${JSON.stringify(query)} records nothing`);
    }
  });

  test("typing_without_submit_records_nothing", () => {
    const { records } = run(policy(), [
      { type: "draft", query: "b", filters: null },
      { type: "draft", query: "bu", filters: null },
      { type: "draft", query: "bud", filters: null },
    ]);
    assert.deepEqual(records, []);
  });

  test("edit_before_dwell_records_nothing", () => {
    const { records, state } = run(policy(), [
      admitted("filters", "budget", filters()),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: filters(),
        nowMs: 1000,
      },
      { type: "draft", query: "budget 2026", filters: filters() },
      { type: "tick", nowMs: 1000 + SEARCH_HISTORY_DWELL_MS },
    ]);
    assert.deepEqual(records, [], "the edit cancelled the dwell");
    assert.equal(state.pending?.deadline, null);
  });

  test("filter_apply_records_only_after_dwell", () => {
    const filter = filters();
    const { records, state } = run(policy(), [
      admitted("filters", "budget", filter),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: filter,
        nowMs: 5000,
      },
    ]);
    assert.deepEqual(records, [], "a filter apply waits for the dwell");
    assert.equal(dwellDelay(state, 5000), SEARCH_HISTORY_DWELL_MS);
    const fired = applyHistoryCommit(state, { type: "tick", nowMs: 7000 });
    assert.equal(fired.record?.query, "budget");
    assert.deepEqual(fired.record?.filters, filter);
  });

  test("dwell_records_once_when_the_final_emission_stays", () => {
    const filter = filters();
    let state = policy();
    const events: HistoryCommitEvent[] = [
      admitted("filters", "budget", filter),
      {
        type: "emission",
        final: false,
        query: "budget",
        filters: filter,
        nowMs: 100,
      },
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: filter,
        nowMs: 900,
      },
    ];
    for (const event of events) {
      const result = applyHistoryCommit(state, event);
      state = result.state;
      assert.equal(result.record, null);
    }
    const first = applyHistoryCommit(state, { type: "tick", nowMs: 2900 });
    assert.equal(first.record?.query, "budget", "records exactly at the dwell");
    const second = applyHistoryCommit(first.state, {
      type: "tick",
      nowMs: 9000,
    });
    assert.equal(second.record, null, "and only once");
  });

  test("open_or_reveal_records_an_uncommitted_submission", () => {
    const filter = filters();
    const { records, state } = run(policy(), [
      admitted("filters", "budget", filter),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: filter,
        nowMs: 0,
      },
      { type: "reveal" },
    ]);
    assert.deepEqual(records, ["budget"]);
    assert.equal(state.pending?.recorded, true);
    const later = applyHistoryCommit(state, {
      type: "reveal",
    });
    assert.equal(later.record, null, "a second reveal records nothing");
  });

  test("second_submit_of_the_same_query_records_again", () => {
    const { records } = run(policy(), [
      admitted("submit", "budget"),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: null,
        nowMs: 0,
      },
      { type: "tick", nowMs: 2000 },
      admitted("submit", "budget"),
    ]);
    assert.deepEqual(records, ["budget", "budget"], "a log, not a set");
  });

  test("failed_start_does_not_record", () => {
    const { records, state } = run(policy(), [
      admitted("submit", "budget"),
      { type: "rejected" },
    ]);
    // Admission recorded it before the failure: that row is legitimate.
    assert.deepEqual(records, ["budget"]);
    const neverAdmitted = run(policy(), [
      { type: "draft", query: "budget", filters: null },
      { type: "rejected" },
    ]);
    assert.deepEqual(
      neverAdmitted.records,
      [],
      "a rejected start records nothing",
    );
    assert.equal(state.pending, null);
  });

  test("failed_start_without_admission_does_not_record", () => {
    // SPEC-0014-R75: a busy or rejected `start_search` is not recorded.
    const rejectedAfterDwell = run(policy(), [
      admitted("filters", "budget", null),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: null,
        nowMs: 0,
      },
      { type: "rejected" },
      { type: "tick", nowMs: 2000 },
    ]);
    assert.deepEqual(rejectedAfterDwell.records, []);
  });

  test("unknown_or_disabled_flag_does_not_record", () => {
    for (const enabled of [null, false]) {
      const { records } = run(policy(enabled), [
        admitted("submit", "budget"),
        admitted("replay", "budget"),
        { type: "reveal" },
      ]);
      assert.deepEqual(
        records,
        [],
        `enabled=${String(enabled)} records nothing`,
      );
      assert.equal(mayRecord(policy(enabled)), false);
    }
  });

  test("turn_off_dialog_suppresses_recording_until_cancel", () => {
    // R76: opening the dialog stops recording immediately and deletes nothing;
    // cancelling resumes recording.
    const filter = filters();
    let state = policy();
    state = applyHistoryCommit(state, {
      type: "turnOffDialog",
      open: true,
    }).state;
    const during = run(state, [
      admitted("submit", "while open"),
      admitted("replay", "while open"),
      { type: "reveal" },
      { type: "tick", nowMs: 99_999 },
    ]);
    assert.deepEqual(
      during.records,
      [],
      "nothing records while the dialog is open",
    );

    const cancelled = applyHistoryCommit(during.state, {
      type: "turnOffDialog",
      open: false,
    }).state;
    assert.equal(mayRecord(cancelled), true);
    const after = run(cancelled, [
      admitted("filters", "resumed", filter),
      {
        type: "emission",
        final: true,
        query: "resumed",
        filters: filter,
        nowMs: 0,
      },
      { type: "tick", nowMs: SEARCH_HISTORY_DWELL_MS },
    ]);
    assert.deepEqual(
      after.records,
      ["resumed"],
      "cancelling resumes recording",
    );
  });

  test("dwell_does_not_start_a_search", async () => {
    // The module owns no timer, no transport, and no session: it can only ask
    // for `record_search`.
    const source = (await readFile(MODULE, "utf8"))
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "")
      .replace(/\/\/.*$/gm, "");
    for (const forbidden of [
      "start_search",
      "startSearch",
      "@tauri-apps",
      "invoke",
      "setTimeout",
      "setInterval",
      "Date.now",
      "new Date",
    ]) {
      assert.equal(source.includes(forbidden), false, `${forbidden} is absent`);
    }
    const { records, state } = run(policy(), [
      admitted("filters", "budget", null),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: null,
        nowMs: 0,
      },
      { type: "tick", nowMs: SEARCH_HISTORY_DWELL_MS },
    ]);
    assert.deepEqual(records, ["budget"]);
    assert.equal(state.pending?.recorded, true);
  });
});

describe("history entries as committed searches (SPEC-0014-R74)", () => {
  test("selecting_history_records_a_new_entry", () => {
    const filter = filters();
    const { records, state } = run(policy(), [
      // A replay of a stored entry is a new committed search (R74, R75).
      admitted("replay", "budget 2026", filter),
    ]);
    assert.deepEqual(records, ["budget 2026"]);
    assert.deepEqual(
      state.pending,
      {
        sessionId: 1,
        query: "budget 2026",
        filters: filter,
        recorded: true,
        deadline: null,
      },
      "a new session, not the old row",
    );
  });
});

describe("the dwell arithmetic", () => {
  test("dwell_delay_is_zero_at_the_deadline", () => {
    const state = run(policy(), [
      admitted("filters", "budget", null),
      {
        type: "emission",
        final: true,
        query: "budget",
        filters: null,
        nowMs: 250,
      },
    ]).state;
    assert.equal(dwellDelay(state, 250), SEARCH_HISTORY_DWELL_MS);
    assert.equal(dwellDelay(state, 2250), 0);
    assert.equal(dwellDelay(state, 9000), 0);
    assert.equal(dwellDelay(policy(), 0), null, "nothing pending, no timer");
  });

  test("filters_equal_compares_predicates_not_objects", () => {
    assert.equal(filtersEqual(null, null), true);
    assert.equal(filtersEqual(null, filters()), false);
    assert.equal(filtersEqual(filters(), filters()), true);
    assert.equal(
      filtersEqual(filters(), filters({ min_bytes: 2048 })),
      false,
      "a changed bound is a changed submission",
    );
    assert.equal(
      filtersEqual(
        { extensions: ["pdf"] },
        { extensions: ["pdf"], folder: null, min_bytes: null },
      ),
      true,
      "an absent predicate equals an explicitly null one",
    );
    assert.equal(
      filtersEqual(
        { folder: { root_id: "root-1", relative_prefix: "docs/" } },
        { folder: { root_id: "root-1", relative_prefix: "docs/" } },
      ),
      true,
    );
  });
});
