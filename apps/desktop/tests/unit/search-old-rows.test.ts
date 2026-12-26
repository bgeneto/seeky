// SPEC-0014-R143: rows of another text or other filters are marked as old, and
// nothing counts or describes them. The real App runs over the fake transport;
// the timers are mocked, so no live search starts by itself.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { afterEach, beforeEach, describe, mock, test } from "node:test";
import { screen } from "@testing-library/react";

import {
  TEXT_PAIRS,
  contrastRatio,
  flatten,
} from "../../scripts/check-theme.mjs";
import { COMMANDS } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { emptyFilterDraft } from "../../src/search/filters.ts";
import {
  applySearchUpdate,
  filterNotices,
  initialSearchState,
  isListOld,
  isStopped,
  meaningNotice,
  notSearchedParts,
  searchBusy,
  sessionFinished,
  setDraft,
  setFilterDraft,
  statusLine,
  submitSearch,
  type SearchState,
} from "../../src/search/store.ts";
import { dark, light } from "../../src/theme/tokens.ts";
import {
  click,
  resetSearchApp,
  row,
  startSearchApp,
} from "../support/search-app.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";

const REPORT = {
  eligible_count: 7,
  mode: "exact_filtered",
  dense_returned: 2,
  lexical_returned: 2,
  filename_returned: 2,
  possibly_incomplete: true,
};

function list(): HTMLElement {
  return screen.getByRole("listbox", { name: en["search.results.label"] });
}

function isMarkedOld(): boolean {
  const old = list().classList.contains("old");
  if (old) assert.equal(list().getAttribute("aria-busy"), "true");
  return old;
}

function meta(): string {
  return document.querySelector(".result-meta")?.textContent ?? "";
}

/** Everything on the screen and in the live region. */
function said(): string {
  return document.body.textContent ?? "";
}

/** A list of one search, made without the App. */
function listOf(text: string): SearchState {
  return applySearchUpdate(
    submitSearch(setDraft(initialSearchState(), text), text),
    {
      ...makeUpdate({
        is_final: true,
        hits: [makeHit("a", 1)],
        filter: REPORT,
        meaning: "partial",
      }),
      events: [{ kind: "degraded", reason: "no_names" } as never],
    },
  );
}

describe("old rows (SPEC-0014 R143)", () => {
  beforeEach(() => mock.timers.enable({ apis: ["setTimeout"] }));
  afterEach(() => {
    resetSearchApp();
    mock.timers.reset();
  });

  test("old_rows_are_marked_until_the_first_new_emission", async () => {
    const app = await startSearchApp();
    await app.search("alpha");
    await app.emit(
      { is_final: true, hits: [makeHit("a", 1), makeHit("b", 1)] },
      { events: [{ kind: "degraded", reason: "no_names" } as never] },
    );
    assert.equal(isMarkedOld(), false);
    assert.match(meta(), /2 results/);
    assert.match(said(), /file names/i);

    // The first change of the text, before any new search.
    await app.type("alphab");
    assert.equal(isMarkedOld(), true);
    assert.equal(meta(), "", "no count and no notice of the old list");
    assert.doesNotMatch(said(), /2 results|file names/i);
    // Old rows still open and preview.
    await click(row("title-a"));
    assert.ok(screen.getByRole("complementary"));

    // The text of the list again.
    await app.type("alpha ");
    assert.equal(isMarkedOld(), false);
    assert.match(meta(), /2 results/);

    // A new search: old until its first list that is taken.
    await app.search("beta");
    assert.equal(isMarkedOld(), true);
    assert.equal(
      meta(),
      en["search.status.searching"] + en["search.action.stop"],
    );
    await app.emit({ hits: [] });
    assert.equal(isMarkedOld(), true, "an empty first list is not taken");
    assert.doesNotMatch(said(), /\d results?/);
    await app.emit({ hits: [makeHit("c", 1)] });
    assert.equal(isMarkedOld(), false);
    assert.ok(row("title-c"));
    assert.match(meta(), /1/);

    // A search that the engine refuses leaves the rows old.
    app.fake.failNext(COMMANDS.startSearch, { kind: "busy" });
    await app.search("gamma");
    assert.equal(isMarkedOld(), true);
    assert.match(said(), new RegExp(en["search.notice.busy"]));
    // And one that fails.
    app.fake.failNext(COMMANDS.startSearch, new Error("no"));
    await app.search("delta");
    assert.equal(isMarkedOld(), true);
    assert.match(said(), new RegExp(en["search.error.sessionFailed"]));
    assert.equal(meta(), "");
  });

  test("a_change_of_a_filter_makes_the_list_old", () => {
    const shown = listOf("alpha");
    assert.equal(isListOld(shown), false);
    assert.equal(statusLine(shown)?.key, "search.results.count");
    assert.deepEqual(notSearchedParts(shown), ["names"]);
    assert.equal(meaningNotice(shown), "search.meaning.partial");
    assert.equal(filterNotices(shown).report, REPORT);

    // A value that cannot be sent changes nothing of the search (R142).
    const invalid = setFilterDraft(shown, {
      ...emptyFilterDraft(),
      minSize: { value: "x", unit: "MB" },
    });
    assert.equal(isListOld(invalid), false);

    for (const change of [
      { extensions: ["pdf"] },
      { minSize: { value: "1", unit: "MB" as const } },
    ]) {
      const edited = setFilterDraft(shown, {
        ...emptyFilterDraft(),
        ...change,
      });
      assert.equal(isListOld(edited), true);
      assert.equal(statusLine(edited), null);
      assert.deepEqual(notSearchedParts(edited), []);
      assert.equal(meaningNotice(edited), null);
      assert.equal(filterNotices(edited).report, null);
      assert.equal(filterNotices(edited).incomplete, false);
      assert.equal(
        isListOld(setFilterDraft(edited, emptyFilterDraft())),
        false,
      );
    }
  });

  test("old_rows_keep_the_contrast_of_their_names", async () => {
    const css = await readFile(
      new URL("../../src/App.css", import.meta.url),
      "utf8",
    );
    const rule = /\.result-list\.old \.result-title,[^{]*\{([^}]*)\}/.exec(css);
    assert.ok(rule, "no rule for the names of old rows");
    const token = /color: var\(--color-(\w+)\)/.exec(rule[1])?.[1];
    assert.ok(token, "the dimmed name has no theme token");
    const delay = Number(/linear (\d+)ms/.exec(rule[1])?.[1]);
    assert.ok(delay <= 200, `dimming starts after ${delay} ms`);
    const surfaces = ["bg", "panel", "hover", "selected"];
    for (const theme of [light, dark]) {
      for (const surface of surfaces) {
        assert.ok(
          TEXT_PAIRS.some(
            (pair) => pair.fg === token && pair.on.at(-1) === surface,
          ),
          `${token} on ${surface} is not checked`,
        );
        const ratio = contrastRatio(
          flatten(theme, [token]),
          flatten(theme, [surface]),
        );
        assert.ok(ratio >= 4.5, `${token} on ${surface}: ${ratio}`);
      }
    }
  });

  test("no_matches_leaves_with_the_text", async () => {
    const app = await startSearchApp();
    await app.search("nothing");
    await app.emit({ is_final: true, hits: [] });
    // Booleans: a failed assert on a DOM node prints the whole document.
    const noMatches = () =>
      screen.queryByText(en["search.empty.title"]) !== null;
    const stopped = () =>
      screen.queryByText(en["search.stopped.title"]) !== null;
    assert.ok(noMatches());

    await app.type("nothings");
    assert.equal(noMatches(), false);
    await app.type("nothing");
    assert.ok(noMatches());
    await app.type("");
    assert.equal(noMatches(), false);
    assert.equal(screen.queryAllByRole("option").length, 0);

    await app.search("halted");
    await click(screen.getByRole("button", { name: en["search.action.stop"] }));
    assert.ok(stopped());
    assert.equal(noMatches(), false);
    await app.type("haltedx");
    assert.equal(stopped(), false);
    await app.type("");
    assert.equal(stopped(), false);
  });

  test("a_stopped_or_refused_search_leaves_the_rows_old", () => {
    const shown = listOf("alpha");
    const next = submitSearch(setDraft(shown, "beta"), "beta");
    const stopped = sessionFinished(next, "cancelled");
    assert.equal(isListOld(stopped), true);
    assert.equal(isListOld(searchBusy(next)), true);
    // "Search stopped" speaks of the search that was stopped, not of the list.
    const empty = sessionFinished(
      submitSearch(setDraft(initialSearchState(), "beta"), "beta"),
      "cancelled",
    );
    assert.equal(isStopped(empty), true);
    assert.equal(isStopped(setDraft(empty, "bet")), false);
  });
});
