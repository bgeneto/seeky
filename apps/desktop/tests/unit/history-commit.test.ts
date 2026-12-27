// The commit policy of WP-7.10 (SPEC-0014-R74, R75, R76, R147, §5.14). Every
// test drives the pure reducer or the controller over a fake transport: none
// waits for a time and none reads a wall clock.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import type { MetadataFilter } from "../../src/api/types.ts";
import {
  applyHistoryCommit,
  filtersEqual,
  initialHistoryCommit,
  mayRecord,
  type AdmissionMode,
  type HistoryCommitEvent,
  type HistoryCommitResult,
  type HistoryCommitState,
  type HistorySearch,
} from "../../src/search/historyCommit.ts";
import {
  resetHistoryGate,
  setKnownHistoryEnabled,
} from "../../src/search/historyGate.ts";
import { fakeSearch } from "./desktop-fixtures.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const MODULE = join(desktop, "src", "search", "historyCommit.ts");

type Step = HistoryCommitEvent | readonly HistoryCommitEvent[];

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

let searches = 0;

/** A new search, as the controller hands it to the policy. */
function search(
  query: string,
  at: MetadataFilter | null = null,
): HistorySearch {
  searches += 1;
  return { id: searches, query, filters: at };
}

/** The event of one submission that the shell admitted. */
function submitted(
  mode: AdmissionMode,
  query: string,
  at: MetadataFilter | null = null,
): HistoryCommitEvent {
  return { type: "admitted", mode, search: search(query, at) };
}

/** Applies steps in order, collecting every query the policy asks to record. */
function run(
  state: HistoryCommitState,
  steps: readonly Step[],
): { state: HistoryCommitState; records: string[]; last: HistoryCommitResult } {
  let current = state;
  const records: string[] = [];
  let last: HistoryCommitResult = { state, record: null };
  for (const step of steps) {
    for (const event of Array.isArray(step)
      ? step
      : [step as HistoryCommitEvent]) {
      last = applyHistoryCommit(current, event);
      current = last.state;
      if (last.record !== null) records.push(last.record.query);
    }
  }
  return { state: current, records, last };
}

describe("the commit rule (SPEC-0014-R75)", () => {
  test("enter_records_once_on_admission", () => {
    const { records } = run(policy(), [submitted("submit", "budget 2026")]);
    assert.deepEqual(records, ["budget 2026"], "one record at admission");
  });

  test("search_button_records_once_on_admission", () => {
    // The Search button is the same explicit submit path as Enter.
    const { records } = run(policy(), [submitted("submit", "needle")]);
    assert.deepEqual(records, ["needle"]);
  });

  test("retry_records_on_admission", () => {
    const { records } = run(policy(), [
      submitted("submit", "flaky query"),
      submitted("retry", "flaky query"),
    ]);
    assert.deepEqual(records, ["flaky query", "flaky query"]);
  });

  test("whitespace_submit_records_nothing", () => {
    for (const query of ["", " ", "\t\n  "]) {
      const { records } = run(policy(), [submitted("submit", query)]);
      assert.deepEqual(records, [], `${JSON.stringify(query)} records nothing`);
    }
  });

  test("typing_without_submit_records_nothing", () => {
    // A search that starts by itself is told to the policy and is not kept.
    const { records } = run(policy(), [
      submitted("auto", "b"),
      submitted("auto", "bu"),
      submitted("auto", "bud"),
    ]);
    assert.deepEqual(records, []);
  });

  test("filter_apply_records_only_on_an_action", () => {
    const filter = filters();
    const applied = search("budget", filter);
    const { records, state } = run(policy(), [
      { type: "admitted", mode: "auto", search: applied },
    ]);
    assert.deepEqual(records, []);
    const opened = applyHistoryCommit(state, {
      type: "action",
      search: applied,
    });
    assert.equal(opened.record?.query, "budget");
    assert.deepEqual(opened.record?.filters, filter);
  });

  test("open_or_reveal_records_an_uncommitted_submission", () => {
    const found = search("budget", filters());
    const { records } = run(policy(), [
      { type: "admitted", mode: "auto", search: found },
      { type: "action", search: found },
      { type: "action", search: found },
    ]);
    assert.deepEqual(records, ["budget"], "a second action records nothing");
  });

  test("an_action_records_the_search_that_made_the_result", () => {
    // Recorded by Enter, another search after it, then an old result again.
    const first = search("alpha");
    const { records } = run(policy(), [
      { type: "admitted", mode: "submit", search: first },
      submitted("auto", "beta"),
      { type: "action", search: first },
    ]);
    assert.deepEqual(records, ["alpha"]);
  });

  test("second_submit_of_the_same_query_records_again", () => {
    const { records } = run(policy(), [
      submitted("submit", "budget"),
      submitted("submit", "budget"),
    ]);
    assert.deepEqual(records, ["budget", "budget"], "a log, not a set");
    // So does Enter on a list that is kept (R145).
    const kept = search("budget");
    const again = run(policy(), [
      { type: "admitted", mode: "submit", search: kept },
      { type: "kept", search: kept },
    ]);
    assert.deepEqual(again.records, ["budget", "budget"]);
  });

  test("failed_start_does_not_record", async () => {
    // A submission never admitted by the shell leaves no row behind.
    for (const error of [new Error("no"), { kind: "busy" }]) {
      const { fake, controller } = fakeSearch();
      setKnownHistoryEnabled(true);
      controller.start();
      fake.failNext("start_search", error);
      controller.setDraft("budget");
      await controller.submit();
      assert.equal(fake.commands().includes("record_search"), false);
      controller.stop();
      resetHistoryGate();
    }
  });

  test("unknown_or_disabled_flag_does_not_record", () => {
    for (const enabled of [null, false]) {
      const kept = search("budget");
      const { records } = run(policy(enabled), [
        submitted("submit", "budget"),
        submitted("replay", "budget"),
        submitted("auto", "budget"),
        { type: "kept", search: kept },
        { type: "action", search: kept },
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
    let state = policy();
    state = applyHistoryCommit(state, {
      type: "turnOffDialog",
      open: true,
    }).state;
    const open = search("while open", filters());
    const during = run(state, [
      submitted("submit", "while open"),
      submitted("replay", "while open"),
      { type: "admitted", mode: "auto", search: open },
      { type: "kept", search: open },
      { type: "action", search: open },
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
    // What was not recorded then is recorded by the next action.
    const after = run(cancelled, [{ type: "action", search: open }]);
    assert.deepEqual(
      after.records,
      ["while open"],
      "cancelling resumes recording",
    );
  });

  test("the_policy_starts_no_search_and_reads_no_clock", async () => {
    // The module owns no timer, no transport, and no session: it can only ask
    // for `record_search`. Comments are stripped so the prose above does not
    // count as code.
    const source = (await readFile(MODULE, "utf8"))
      .replace(/\/\*[\s\S]*?\*\//g, "")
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
  });
});

describe("history entries as committed searches (SPEC-0014-R74)", () => {
  test("selecting_history_records_a_new_entry", () => {
    // A replay of a stored entry is a new committed search (R74, R75).
    const { records } = run(policy(), [
      submitted("replay", "budget 2026", filters()),
    ]);
    assert.deepEqual(records, ["budget 2026"]);
  });
});

describe("filter comparison", () => {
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
