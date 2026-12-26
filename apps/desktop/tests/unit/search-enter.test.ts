// SPEC-0014-R145: Enter keeps the finished list of the same text, filters, and
// settings. The real App runs over the fake transport with mocked timers.
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, mock, test } from "node:test";
import { act, screen } from "@testing-library/react";

import { COMMANDS } from "../../src/api/desktop.ts";
import {
  applySearchUpdate,
  initialSearchState,
  isListFinished,
  keepList,
  searchKeptByEnter,
  setDraft,
  submitSearch,
  type SearchState,
} from "../../src/search/store.ts";
import {
  click,
  resetSearchApp,
  startSearchApp,
} from "../support/search-app.ts";
import { settle } from "../support/app.tsx";
import { fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";

type App = Awaited<ReturnType<typeof startSearchApp>>;

const HITS = [makeHit("a", 1)];

async function wait(ms = 10_000) {
  await act(async () => mock.timers.tick(ms));
  await settle();
}

function searched(app: App): Record<string, unknown>[] {
  return app.sent(COMMANDS.startSearch);
}

function recorded(app: App): unknown[] {
  return app.sent(COMMANDS.recordSearch).map((args) => args.query);
}

const NOW = { limit: 24, reranking: false, utcOffsetMinutes: -180 };

/** A final list of a search that was asked with these settings. */
function finished(
  run: Partial<NonNullable<SearchState["asked"]>> = {},
  marks: { text: string; start: boolean }[] = [],
): SearchState {
  return applySearchUpdate(
    submitSearch(setDraft(initialSearchState(), "alpha"), "alpha", null, {
      run: { ...NOW, keepable: true, ...run },
    }),
    makeUpdate({ is_final: true, hits: HITS, marks }),
  );
}

describe("Enter on a finished list (SPEC-0014 R145)", () => {
  beforeEach(() => mock.timers.enable({ apis: ["setTimeout"] }));
  afterEach(() => {
    resetSearchApp();
    mock.timers.reset();
  });

  test("enter_keeps_a_finished_list", async () => {
    const app = await startSearchApp();
    await app.type("budget");
    await wait();
    await app.emit({ is_final: true, hits: HITS });
    const list = screen.getByRole("listbox");

    // The ends of the text do not count.
    await app.type("budget ");
    await app.enter();
    assert.equal(searched(app).length, 1, "nothing is searched again");
    assert.ok(screen.getByRole("listbox") === list);
    assert.deepEqual(recorded(app), ["budget"]);

    // Another text is searched, and only once while it runs (R148).
    await app.search("house");
    await app.enter();
    assert.equal(searched(app).length, 2);
    // A list that is not final, with a word that counts by its start, is
    // searched.
    await app.type("flat");
    await wait();
    await app.emit({ hits: HITS, marks: [{ text: "flat", start: true }] });
    await app.enter();
    assert.equal(searched(app).length, 4);
    assert.equal(searched(app)[3].typing, undefined);
  });

  test("a_second_enter_searches_again", async () => {
    const app = await startSearchApp();
    await app.type("budget");
    await wait();
    await app.emit({ is_final: true, hits: HITS });
    await app.enter();
    assert.equal(searched(app).length, 1);
    await app.enter();
    assert.equal(searched(app).length, 2, "the list was kept once");
    assert.equal(searched(app)[1].typing, undefined);
    // So does a list that Enter asked for.
    await app.emit({ is_final: true, hits: HITS });
    await app.enter();
    assert.equal(searched(app).length, 3);
    assert.deepEqual(recorded(app), ["budget", "budget", "budget"]);
  });

  test("enter_searches_again_after_a_retry_or_a_history_entry", async () => {
    const entry = { query: "budget", filters: {} };
    for (const ask of ["retry", "history"]) {
      const { fake, controller } = fakeSearch();
      controller.start();
      controller.setDraft("budget");
      if (ask === "retry") await controller.searchAgain("retry");
      else await controller.activateHistory({ ...entry, id: "1" } as never);
      fake.emitSearch(0, makeUpdate({ is_final: true, hits: HITS }));
      await controller.submit();
      assert.equal(
        fake.commands().filter((name) => name === COMMANDS.startSearch).length,
        2,
        ask,
      );
      controller.stop();
    }
  });

  test("enter_searches_again_after_a_word_counted_by_its_start", async () => {
    const app = await startSearchApp();
    const start = [{ text: "budg", start: true }];
    await app.type("budg");
    await wait();
    assert.equal(searched(app)[0].typing, true);
    await app.emit({ is_final: true, hits: HITS, marks: start });
    await app.enter();
    assert.equal(searched(app).length, 2);
    assert.equal(searched(app)[1].typing, undefined);

    // A search by itself whose last word is there as a whole word is kept.
    await app.type("house");
    await wait();
    await app.emit({
      is_final: true,
      hits: HITS,
      marks: [{ text: "house", start: false }],
    });
    await app.enter();
    assert.equal(searched(app).length, 3);
  });

  test("enter_searches_again_after_a_change_of_a_setting", async () => {
    const app = await startSearchApp();
    await app.search("budget");
    await app.emit({ is_final: true, hits: HITS });
    // The reranking switch searches again by itself and records nothing.
    await click(screen.getByRole("switch"));
    assert.equal(searched(app).length, 2);
    assert.equal(recorded(app).length, 1);

    for (const [name, value] of Object.entries({
      limit: 30,
      reranking: true,
      utcOffsetMinutes: -120,
    })) {
      assert.equal(
        isListFinished(finished(), { ...NOW, [name]: value }),
        false,
        name,
      );
    }
  });

  test("enter_runs_the_pass_that_a_list_still_waits_for", async () => {
    const app = await startSearchApp({ rerankingEnabled: true });
    await app.type("budget");
    await wait(500);
    await app.emit({ stage: "refined", is_final: true, hits: HITS });
    await app.enter();
    assert.equal(searched(app).length, 2, "the pass is waiting");
    assert.equal(searched(app)[1].stopAfter, undefined);

    // The list of a pass that ran is kept.
    await app.type("rent");
    await wait(500);
    await app.emit({ stage: "refined", is_final: true, hits: HITS });
    await wait(220);
    assert.equal(searched(app).length, 4);
    await app.emit({ stage: "reranked", is_final: true, hits: HITS });
    await app.enter();
    await wait();
    assert.equal(searched(app).length, 4);
  });

  // SPEC-0014-R148
  test("enter_does_not_start_a_running_search_again", async () => {
    const app = await startSearchApp();
    await app.type("budget");
    await wait();
    // The search by itself has sent nothing: its last word may still count by
    // its start, so Enter searches.
    await app.enter();
    assert.equal(searched(app).length, 2);
    assert.equal(searched(app)[1].typing, undefined);
    // That search runs and did not say `typing`. Each Enter records it.
    await app.enter();
    await app.emit({ hits: HITS });
    await app.enter();
    assert.equal(searched(app).length, 2);
    assert.deepEqual(recorded(app), ["budget", "budget", "budget"]);

    // A search by itself whose words have counted whole goes on, too.
    await app.type("house");
    await wait();
    await app.emit({ hits: HITS, marks: [{ text: "house", start: false }] });
    await app.enter();
    assert.equal(searched(app).length, 3);
    assert.deepEqual(recorded(app).slice(3), ["house"]);
    // That Enter kept no list: the final list is kept once (R145).
    await app.emit({ is_final: true, hits: HITS });
    await app.enter();
    assert.equal(searched(app).length, 3);
    await app.enter();
    assert.equal(searched(app).length, 4);

    // One whose last word counts by its start is searched again.
    await app.type("budg");
    await wait();
    await app.emit({ hits: HITS, marks: [{ text: "budg", start: true }] });
    await app.enter();
    assert.equal(searched(app).length, 6);
  });

  // SPEC-0014-R148
  test("only_a_running_search_of_this_moment_is_kept", () => {
    const running = (
      run: Partial<NonNullable<SearchState["asked"]>> = {},
    ): SearchState =>
      submitSearch(setDraft(initialSearchState(), "alpha"), "alpha", null, {
        run: { ...NOW, ...run },
      });
    assert.equal(searchKeptByEnter(running(), NOW)?.text, "alpha");
    assert.equal(searchKeptByEnter(running({ capped: true }), NOW), null);
    assert.equal(searchKeptByEnter(running({ typing: true }), NOW), null);
    assert.equal(
      searchKeptByEnter(setDraft(running(), "alphas"), NOW),
      null,
      "another text",
    );
    assert.ok(searchKeptByEnter(setDraft(running(), " alpha "), NOW));
    for (const [name, value] of Object.entries({
      limit: 30,
      reranking: true,
      utcOffsetMinutes: -120,
    })) {
      assert.equal(
        searchKeptByEnter(running(), { ...NOW, [name]: value }),
        null,
        name,
      );
    }
    // The pass of the reranker of a running search is part of it.
    const reranking = applySearchUpdate(
      running({ reranking: true }),
      makeUpdate({ stage: "refined", hits: HITS }),
    );
    assert.ok(searchKeptByEnter(reranking, { ...NOW, reranking: true }));
  });

  test("only_a_final_list_of_this_moment_is_finished", () => {
    assert.equal(isListFinished(finished(), NOW), true);
    assert.equal(isListFinished(initialSearchState(), NOW), false);
    assert.equal(isListFinished(finished({ keepable: false }), NOW), false);
    assert.equal(isListFinished(keepList(finished()), NOW), false);
    assert.equal(isListFinished(finished({ capped: true }), NOW), false);
    const start = [{ text: "alph", start: true }];
    assert.equal(isListFinished(finished({}, start), NOW), true);
    assert.equal(isListFinished(finished({ typing: true }, start), NOW), false);
    const whole = [{ text: "alpha", start: false }];
    assert.equal(isListFinished(finished({ typing: true }, whole), NOW), true);
    assert.equal(isListFinished(setDraft(finished(), "alph"), NOW), false);
    // Another search of the same text is on its way.
    const again = submitSearch(finished(), "alpha", null, {
      run: { ...NOW, id: 7 },
    });
    assert.equal(isListFinished(again, NOW), false);
  });
});
