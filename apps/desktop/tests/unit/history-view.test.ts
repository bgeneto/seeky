// Search history on the Search view (SPEC-0014-R72, R73, R74, R77, R78, R79,
// R158).
// Every component test mounts the real `SearchView` over the fake transport;
// no Tauri global is stubbed (SPEC-0014 §4.14).
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import type { SearchHistoryEntry } from "../../src/api/desktop.ts";
import { createI18n } from "../../src/i18n/messages.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { SearchView } from "../../src/search/SearchView.tsx";
import {
  resetHistoryGate,
  setKnownHistoryEnabled,
} from "../../src/search/historyGate.ts";
import {
  filterHistory,
  recordedAtSeconds,
} from "../../src/search/historyList.ts";
import { applyThemeToRoot } from "../../src/theme/theme.ts";
import { fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const srcDir = join(desktop, "src");
const CATALOGS = { en, pt };

function makeEntry(
  id: string,
  query: string,
  recorded_at_ms: number,
  filters: SearchHistoryEntry["filters"] = {},
): SearchHistoryEntry {
  return { id, query, filters, recorded_at_ms };
}

async function mountSearchWithHistory(
  entries: SearchHistoryEntry[],
  locale: CatalogLocale = "en",
) {
  const { fake, controller } = fakeSearch({ searchHistory: entries });
  controller.setDraft("needle");
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
    locale,
  );
  return { fake, controller, view };
}

async function openHistory(locale: CatalogLocale = "en") {
  const user = userEvent.setup();
  const label = CATALOGS[locale]["search.history.label"];
  const toggle = screen.getByRole("button", { name: label });
  await user.click(toggle);
  return { user, toggle };
}

async function sourceFiles(dir: string): Promise<string[]> {
  const out: string[] = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await sourceFiles(path)));
    else if (/\.(?:ts|tsx)$/.test(entry.name)) out.push(path);
  }
  return out;
}

describe("search history list and presentation (SPEC-0014-R72)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  // SPEC-0014-R72
  test("history_list_renders_query_and_local_time", async () => {
    const ts = 1_710_000_123_456;
    const entry = makeEntry("1", "quarterly budget 2026", ts);
    const { fake } = await mountSearchWithHistory([entry], "en");
    const toggle = screen.getByRole("button", {
      name: en["search.history.label"],
    });
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(
      fake.commands().includes("list_search_history"),
      false,
      "collapsed at first render; does not load until opened",
    );

    await openHistory("en");
    assert.equal(toggle.getAttribute("aria-expanded"), "true");
    assert.ok(fake.commands().includes("list_search_history"));

    const expectedTime = createI18n("en").dateTime(recordedAtSeconds(ts));
    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    const rows = within(list).getAllByRole("option");
    assert.equal(rows.length, 1);
    assert.ok(rows[0].textContent?.includes("quarterly budget 2026"));
    assert.ok(rows[0].textContent?.includes(expectedTime));
  });

  // SPEC-0014-R72
  test("history_list_keeps_engine_order", async () => {
    const entries = [
      makeEntry("3", "third query", 1_710_000_300_000),
      makeEntry("1", "first query", 1_710_000_100_000),
      makeEntry("2", "second query", 1_710_000_200_000),
    ];
    await mountSearchWithHistory(entries, "en");
    await openHistory("en");

    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    const queries = within(list)
      .getAllByRole("option")
      .map((row) => row.querySelector(".history-query")?.textContent);
    assert.deepEqual(
      queries,
      ["third query", "first query", "second query"],
      "entries stay in the engine's exact order without client sorting",
    );
  });

  // SPEC-0014-R72
  test("history_rows_are_not_grouped", async () => {
    const entries = [
      makeEntry("2", "budget", 1_710_000_060_000),
      makeEntry("1", "budget", 1_710_000_065_000),
    ];
    await mountSearchWithHistory(entries, "en");
    await openHistory("en");

    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    const rows = within(list).getAllByRole("option");
    assert.equal(
      rows.length,
      2,
      "repeated queries in the same minute stay two rows",
    );
  });

  // SPEC-0014-R72
  test("history_view_has_no_chart_count_or_suggestion", async () => {
    const entries = [
      makeEntry("2", "alpha", 1_710_000_200_000),
      makeEntry("1", "beta", 1_710_000_100_000),
    ];
    await mountSearchWithHistory(entries, "en");
    const { toggle } = await openHistory("en");

    // No count or badge on the disclosure button.
    assert.equal(toggle.textContent?.trim(), en["search.history.label"]);
    const panel = document.getElementById("search-history-panel");
    assert.ok(panel);
    assert.equal(panel.querySelectorAll("canvas, svg[role='img']").length, 0);
    assert.equal(
      panel.querySelectorAll("[role='combobox'], datalist").length,
      0,
    );
    assert.equal(panel.querySelectorAll(".badge, .pill").length, 0);
    assert.equal(/\bAI\b/.test(panel.textContent ?? ""), false);
  });

  // SPEC-0014-R72
  test("typing_does_not_request_history_suggestions", () => {
    const { fake, controller } = fakeSearch({
      searchHistory: [makeEntry("1", "budget", 1_710_000_000_000)],
    });
    controller.setDraft("b");
    controller.setDraft("bu");
    controller.setDraft("bud");
    controller.setDraft("budget");
    assert.equal(
      fake.commands().includes("list_search_history"),
      false,
      "typing in the query field never calls list_search_history",
    );
  });

  // SPEC-0014-R72
  test("history_list_renders_in_both_themes", async () => {
    const ts = 1_710_000_500_000;
    const expectedTime = createI18n("en").dateTime(recordedAtSeconds(ts));
    for (const theme of ["light", "dark"] as const) {
      applyThemeToRoot(document.documentElement, theme);
      await mountSearchWithHistory([makeEntry("1", "theme check", ts)], "en");
      await openHistory("en");

      assert.equal(document.documentElement.dataset.theme, theme);
      const list = screen.getByRole("listbox", {
        name: en["search.history.label"],
      });
      const row = within(list).getByRole("option");
      assert.ok(row.textContent?.includes("theme check"));
      assert.ok(row.textContent?.includes(expectedTime));
      resetDom();
    }
  });
});

describe("search history keyboard navigation and live region (SPEC-0014-R73)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  // SPEC-0014-R73
  test("history_disclosure_is_a_keyboard_tab_stop", async () => {
    await mountSearchWithHistory(
      [makeEntry("1", "alpha", 1_710_000_000_000)],
      "en",
    );
    const toggle = screen.getByRole("button", {
      name: en["search.history.label"],
    });
    assert.equal(toggle.tabIndex, 0, "disclosure is in the tab order");
    toggle.focus();
    assert.equal(document.activeElement, toggle);
  });

  // SPEC-0014-R73
  test("history_arrows_home_end_and_page_move", async () => {
    const entries = [
      makeEntry("1", "one", 1_710_000_100_000),
      makeEntry("2", "two", 1_710_000_200_000),
      makeEntry("3", "three", 1_710_000_300_000),
      makeEntry("4", "four", 1_710_000_400_000),
    ];
    await mountSearchWithHistory(entries, "en");
    const { user } = await openHistory("en");

    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    act(() => {
      list.focus();
    });
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-0");

    await user.keyboard("{ArrowUp}");
    assert.equal(
      list.getAttribute("aria-activedescendant"),
      "history-row-0",
      "ArrowUp stops at the first row",
    );

    await user.keyboard("{ArrowDown}");
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-1");

    await user.keyboard("{End}");
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-3");

    await user.keyboard("{ArrowDown}");
    assert.equal(
      list.getAttribute("aria-activedescendant"),
      "history-row-3",
      "ArrowDown stops at the last row",
    );

    await user.keyboard("{Home}");
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-0");

    await user.keyboard("{PageDown}");
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-3");

    await user.keyboard("{PageUp}");
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-0");
  });

  // SPEC-0014-R73
  test("history_escape_closes_the_list_before_cancelling_search", async () => {
    const { fake, controller } = await mountSearchWithHistory(
      [makeEntry("1", "alpha", 1_710_000_100_000)],
      "en",
    );
    await act(async () => {
      await controller.submit();
    });
    const { user, toggle } = await openHistory("en");
    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    act(() => {
      list.focus();
    });

    await user.keyboard("{Escape}");
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(
      document.activeElement,
      toggle,
      "focus returns to the disclosure on Escape",
    );
    assert.equal(
      fake.commands().includes("cancel_search"),
      false,
      "Escape closed history first without cancelling the active search",
    );

    // Second Escape (with history closed) cancels the active search (R22).
    await act(async () => {
      await controller.escape();
    });
    assert.equal(fake.commands().includes("cancel_search"), true);
  });

  // SPEC-0014-R73
  test("history_dialog_focus_is_trapped_and_restored", async () => {
    await mountSearchWithHistory(
      [makeEntry("1", "alpha", 1_710_000_100_000)],
      "en",
    );
    const { user } = await openHistory("en");
    const clearButton = screen.getByRole("button", {
      name: en["search.history.action.clear"],
    });
    await user.click(clearButton);

    const dialog = screen.getByRole("dialog");
    const cancelBtn = within(dialog).getByRole("button", {
      name: en["search.history.clear.cancel"],
    });
    const confirmBtn = within(dialog).getByRole("button", {
      name: en["search.history.clear.confirm"],
    });
    assert.equal(document.activeElement, cancelBtn);

    await user.keyboard("{Tab}");
    assert.equal(document.activeElement, confirmBtn);
    await user.keyboard("{Tab}");
    assert.equal(document.activeElement, cancelBtn, "Tab wraps inside dialog");
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    assert.equal(
      document.activeElement,
      confirmBtn,
      "Shift+Tab wraps inside dialog",
    );

    await user.keyboard("{Escape}");
    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(
      document.activeElement,
      clearButton,
      "focus restores to the control that opened the dialog",
    );
  });

  // SPEC-0014-R73
  test("history_queries_are_not_announced_on_the_search_status", async () => {
    const secret = "confidential merger memo 2026";
    const { fake, controller } = await mountSearchWithHistory(
      [makeEntry("1", secret, 1_710_000_100_000)],
      "en",
    );
    await act(async () => {
      await controller.submit();
    });
    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({ sequence: 0, stage: "instant", hits: [] }),
      );
    });
    await openHistory("en");

    const liveRegion = screen.getByRole("status");
    assert.equal(
      (liveRegion.textContent ?? "").includes(secret),
      false,
      "history queries are never written into the search status live region",
    );
  });
});

describe("search history replay (SPEC-0014-R74)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  // SPEC-0014-R74
  test("selecting_history_restores_query_and_filters_and_calls_start_search", async () => {
    setKnownHistoryEnabled(true);
    const storedFilter = {
      extensions: ["pdf"],
      modified_after_ns: null,
      modified_before_ns: null,
      folder: { root_id: "root-docs", relative_prefix: "reports/" },
      min_bytes: 2048,
      max_bytes: null,
    };
    const entry = makeEntry("7", "tax return", 1_710_000_100_000, storedFilter);
    const { fake, controller } = await mountSearchWithHistory([entry], "en");
    const { user } = await openHistory("en");

    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    await user.click(within(list).getByRole("option"));

    assert.equal(controller.getState().draft, "tax return");
    assert.deepEqual(controller.getState().filterDraft.extensions, ["pdf"]);
    assert.equal(controller.getState().filterDraft.folderRootId, "root-docs");
    assert.equal(controller.getState().filterDraft.folderPrefix, "reports/");

    const startCall = fake.invocations.find(
      (c) => c.command === "start_search",
    );
    assert.ok(startCall, "start_search was called");
    assert.equal(startCall.args?.query, "tax return");
    assert.deepEqual(startCall.args?.filters, storedFilter);
    assert.equal(fake.commands().includes("search_with"), false);

    // Replay is a new committed search and records a new entry (R74, R75).
    const recordCall = fake.invocations.find(
      (c) => c.command === "record_search",
    );
    assert.ok(recordCall, "activating a history entry records a new entry");
    assert.equal(recordCall.args?.query, "tax return");
  });

  // SPEC-0014-R74
  test("selecting_history_does_not_filter_results_locally", async () => {
    const storedFilter = {
      extensions: ["pdf"],
      modified_after_ns: null,
      modified_before_ns: null,
      folder: null,
      min_bytes: null,
      max_bytes: null,
    };
    const entry = makeEntry("1", "notes", 1_710_000_100_000, storedFilter);
    const { fake, controller } = fakeSearch({ searchHistory: [entry] });
    await controller.activateHistory(entry);

    // Engine returns a .txt hit even though filter asked for .pdf; desktop
    // must render the engine's list verbatim without client-side filtering.
    const txtHit = { ...makeHit("doc-txt", 1), ext: "txt" };
    fake.emitSearch(
      0,
      makeUpdate({
        sequence: 0,
        stage: "instant",
        hits: [txtHit],
        is_final: true,
      }),
    );
    assert.deepEqual(
      controller.rows().map((r) => r.hit.doc_id),
      ["doc-txt"],
    );
  });
});

describe("delete and clear history (SPEC-0014-R77)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  // SPEC-0014-R77
  test("delete_entry_calls_the_engine_and_removes_the_row", async () => {
    const entries = [
      makeEntry("10", "first", 1_710_000_200_000),
      makeEntry("11", "second", 1_710_000_100_000),
    ];
    const { fake } = await mountSearchWithHistory(entries, "en");
    const { user } = await openHistory("en");

    // The per-row control is pointer-only: a listbox option may not contain a
    // focusable button, so Delete on the selected row is the keyboard path
    // (F25). Sighted mouse users still get the visible control.
    const deleteButtons = screen.getAllByTitle(
      en["search.history.action.delete"],
    );
    await user.click(deleteButtons[0]);

    assert.equal(
      screen.queryByRole("dialog"),
      null,
      "no confirmation for single delete",
    );
    const deleteCall = fake.invocations.find(
      (c) => c.command === "delete_search_history",
    );
    assert.deepEqual(deleteCall?.args, { id: "10" });
    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    const remaining = within(list).getAllByRole("option");
    assert.equal(remaining.length, 1);
    assert.ok(remaining[0].textContent?.includes("second"));
  });

  // SPEC-0014-R73, SPEC-0014-R77
  test("history_delete_key_removes_the_active_entry", async () => {
    const entries = [
      makeEntry("20", "alpha", 1_710_000_200_000),
      makeEntry("21", "beta", 1_710_000_100_000),
    ];
    const { fake } = await mountSearchWithHistory(entries, "en");
    const { user } = await openHistory("en");

    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    act(() => {
      list.focus();
    });
    await user.keyboard("{ArrowDown}{Delete}");

    const deleteCall = fake.invocations.find(
      (c) => c.command === "delete_search_history",
    );
    assert.deepEqual(deleteCall?.args, { id: "21" });
    assert.equal(within(list).getAllByRole("option").length, 1);
  });

  // SPEC-0014-R77
  test("clear_history_asks_then_calls_clear", async () => {
    const entries = [
      makeEntry("1", "alpha", 1_710_000_200_000),
      makeEntry("2", "beta", 1_710_000_100_000),
    ];
    const { fake } = await mountSearchWithHistory(entries, "en");
    const { user } = await openHistory("en");

    await user.click(
      screen.getByRole("button", { name: en["search.history.action.clear"] }),
    );
    assert.equal(
      fake.commands().includes("clear_search_history"),
      false,
      "clear waits for confirmation",
    );
    const dialog = screen.getByRole("dialog");
    await user.click(
      within(dialog).getByRole("button", {
        name: en["search.history.clear.confirm"],
      }),
    );

    assert.equal(fake.commands().includes("clear_search_history"), true);
    assert.equal(
      fake.commands().includes("set_search_history_enabled"),
      false,
      "clear does not turn history off",
    );
    assert.ok(screen.getByText(en["search.history.empty"]));
  });

  // SPEC-0014-R77
  test("cancelling_clear_keeps_the_entries", async () => {
    const entries = [makeEntry("1", "alpha", 1_710_000_200_000)];
    const { fake } = await mountSearchWithHistory(entries, "en");
    const { user } = await openHistory("en");

    await user.click(
      screen.getByRole("button", { name: en["search.history.action.clear"] }),
    );
    const dialog = screen.getByRole("dialog");
    await user.click(
      within(dialog).getByRole("button", {
        name: en["search.history.clear.cancel"],
      }),
    );

    assert.equal(fake.commands().includes("clear_search_history"), false);
    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    assert.equal(within(list).getAllByRole("option").length, 1);
  });

  // SPEC-0014-R77
  test("delete_moves_focus_to_a_neighbour", async () => {
    const entries = [
      makeEntry("1", "first", 1_710_000_300_000),
      makeEntry("2", "second", 1_710_000_200_000),
      makeEntry("3", "third", 1_710_000_100_000),
    ];
    await mountSearchWithHistory(entries, "en");
    const { user, toggle } = await openHistory("en");

    const list = screen.getByRole("listbox", {
      name: en["search.history.label"],
    });
    act(() => {
      list.focus();
    });

    // Delete first row -> focus moves to next row ("second", now index 0).
    await user.keyboard("{Delete}");
    assert.equal(document.activeElement, list);
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-0");

    // Move to last row ("third", index 1) and delete -> focus moves to previous ("second", index 0).
    await user.keyboard("{ArrowDown}{Delete}");
    assert.equal(document.activeElement, list);
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-0");

    // Delete final remaining row -> focus moves to the History disclosure.
    await user.keyboard("{Delete}");
    assert.equal(document.activeElement, toggle);
  });
});

describe("search in the history (SPEC-0014-R158)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  /** `count` entries, the newest first; one of them is the edital of the UnB. */
  const many = (count: number) =>
    Array.from({ length: count }, (_, index) =>
      makeEntry(
        String(index),
        index === 4 ? "Diário Oficial UnB" : `needle ${index}`,
        1_710_000_000_000 - index,
      ),
    );
  const field = (locale: CatalogLocale = "en") =>
    screen.queryByRole("textbox", {
      name: CATALOGS[locale]["search.history.search.label"],
    }) as HTMLInputElement | null;
  const shown = () =>
    screen
      .queryAllByRole("option")
      .map((row) => row.querySelector(".history-query")?.textContent);

  // SPEC-0014-R158
  test("history_search_matches_parts_of_words_in_any_order", () => {
    const entries = [
      "meu concurso UnB edital 80/2026",
      "edital 668",
      "diário oficial",
      "100% (a+b)",
    ].map((query, index) => makeEntry(String(index), query, index));
    const found = (search: string) =>
      filterHistory(entries, search).map((entry) => entry.id);

    assert.deepEqual(found("edit"), ["0", "1"], "the order stays");
    assert.deepEqual(found("80 unb conc"), ["0"], "every word, any order");
    assert.deepEqual(found("edital diario"), [], "every word is needed");
    assert.deepEqual(found("DIARIO"), ["2"], "no case, no accents");
    assert.deepEqual(found("dia\u0301rio"), ["2"], "decomposed accents");
    assert.deepEqual(found("(a+b"), ["3"], "signs are plain text");
    assert.deepEqual(found("  "), ["0", "1", "2", "3"]);
  });

  // SPEC-0014-R158
  test("history_search_shows_only_above_ten_entries", async () => {
    await mountSearchWithHistory(many(10));
    await openHistory();
    assert.equal(field(), null);
    resetDom();

    for (const locale of ["en", "pt"] as const) {
      await mountSearchWithHistory(many(11), locale);
      await openHistory(locale);
      assert.ok(field(locale));
      resetDom();
    }
  });

  // SPEC-0014-R158
  test("history_search_filters_the_list_without_the_engine", async () => {
    const { fake, controller } = await mountSearchWithHistory(many(12));
    const { user, toggle } = await openHistory();
    const before = fake.commands().length;

    await user.type(field()!, "ofic diar");
    assert.deepEqual(shown(), ["Diário Oficial UnB"]);
    await user.type(field()!, "x");
    assert.deepEqual(shown(), []);
    assert.ok(screen.getByText(en["search.history.search.noMatch"]));
    assert.equal(fake.commands().length, before, "no command is called");
    assert.equal(controller.getState().draft, "needle");

    // The next time the list is whole again.
    await user.keyboard("{Escape}");
    assert.ok(document.activeElement === toggle, "the toggle has the focus");
    await user.click(toggle);
    assert.equal(field()!.value, "");
    assert.equal(shown().length, 12);
  });

  // SPEC-0014-R158
  test("history_search_works_from_the_keyboard", async () => {
    const { controller } = await mountSearchWithHistory(many(12));
    const { user } = await openHistory();

    await user.type(field()!, "needle 1{ArrowDown}");
    const list = screen.getByRole("listbox");
    assert.ok(document.activeElement === list, "the list has the focus");
    assert.deepEqual(shown(), ["needle 1", "needle 10", "needle 11"]);
    await user.keyboard("{ArrowDown}");
    assert.equal(list.getAttribute("aria-activedescendant"), "history-row-1");

    await user.clear(field()!);
    await user.type(field()!, "unb{Enter}");
    assert.equal(controller.getState().draft, "Diário Oficial UnB");
  });

  // SPEC-0014-R158, SPEC-0014-R77
  test("deleting_a_match_keeps_the_history_search_usable", async () => {
    const { fake } = await mountSearchWithHistory(many(12));
    const { user } = await openHistory();

    await user.type(field()!, "unb{ArrowDown}{Delete}");
    assert.deepEqual(
      fake.invocations.find((c) => c.command === "delete_search_history")?.args,
      { id: "4" },
    );
    assert.deepEqual(shown(), []);
    assert.ok(document.activeElement === field(), "the field has the focus");

    // With ten entries left the field goes, and its filter goes with it.
    await user.clear(field()!);
    await user.type(field()!, "needle 11{ArrowDown}{Delete}");
    assert.equal(field(), null);
    assert.equal(shown().length, 10);
    assert.ok(
      document.activeElement === screen.getByRole("listbox"),
      "the list has the focus",
    );
  });

  // SPEC-0014-R158
  test("a_new_entry_brings_back_an_empty_history_search", async () => {
    setKnownHistoryEnabled(true);
    const { controller } = await mountSearchWithHistory(many(11));
    const { user } = await openHistory();
    await user.type(field()!, "needle 10{ArrowDown}{Delete}");
    assert.equal(field(), null);

    controller.setDraft("budget");
    await act(async () => {
      await controller.submit();
    });
    assert.equal(field()?.value, "");
    assert.equal(shown().length, 11);
    assert.equal(shown()[0], "budget");
  });

  // SPEC-0014-R158
  test("escape_of_a_composition_keeps_the_history_open", async () => {
    await mountSearchWithHistory(many(11));
    await openHistory();
    fireEvent.keyDown(field()!, { key: "Escape", isComposing: true });
    assert.ok(field());
    fireEvent.keyDown(field()!, { key: "Escape" });
    assert.equal(field(), null);
  });
});

describe("privacy, localization, and boundaries (SPEC-0014-R78, R79)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  // SPEC-0014-R78, SPEC-0014-R79
  test("history_adds_no_local_storage_key", async () => {
    localStorage.clear();
    sessionStorage.clear();
    setKnownHistoryEnabled(true);
    const { controller } = await mountSearchWithHistory(
      [makeEntry("1", "private query", 1_710_000_100_000)],
      "en",
    );
    const beforeLocal = Object.keys(localStorage).sort();
    const beforeSession = Object.keys(sessionStorage).sort();
    await openHistory("en");
    await act(async () => {
      await controller.submit();
    });
    assert.deepEqual(
      Object.keys(localStorage).sort(),
      beforeLocal,
      "history adds no localStorage key",
    );
    assert.deepEqual(
      Object.keys(sessionStorage).sort(),
      beforeSession,
      "history adds no sessionStorage key",
    );
  });

  // SPEC-0014-R78
  test("history_commands_go_through_desktop_api", async () => {
    const historyCommands = [
      "record_search",
      "list_search_history",
      "delete_search_history",
      "clear_search_history",
      "search_history_enabled",
      "set_search_history_enabled",
    ];
    for (const fullPath of await sourceFiles(srcDir)) {
      const rel = relative(srcDir, fullPath).replaceAll("\\", "/");
      if (rel === "api/desktop.ts") continue;
      const text = await readFile(fullPath, "utf8");
      for (const cmd of historyCommands) {
        assert.equal(
          text.includes(`"${cmd}"`) || text.includes(`'${cmd}'`),
          false,
          `${rel}: history wire command ${cmd} must only appear in src/api/desktop.ts`,
        );
      }
    }
  });

  // SPEC-0014-R78
  test("history_error_does_not_include_the_query", async () => {
    const secretQuery = "salary-sheet-secret-2026";
    const { fake } = await mountSearchWithHistory([], "en");
    fake.failNext(
      "list_search_history",
      new Error(`sqlite failed for ${secretQuery} at C:\\Users\\secret\\db`),
    );

    await openHistory("en");
    const alert = screen.getByRole("alert");
    assert.equal(alert.textContent, en["search.history.error"]);
    assert.equal((alert.textContent ?? "").includes(secretQuery), false);
    assert.equal((alert.textContent ?? "").includes("C:\\Users"), false);
  });

  // SPEC-0014-R72, SPEC-0014-R78
  test("history_strings_render_in_english_and_portuguese", async () => {
    for (const locale of ["en", "pt"] as const) {
      const catalog = CATALOGS[locale];
      await mountSearchWithHistory([], locale);
      assert.ok(
        screen.getByRole("button", { name: catalog["search.history.label"] }),
      );
      await openHistory(locale);
      assert.ok(screen.getByText(catalog["search.history.empty"]));
      resetDom();
    }
  });

  // SPEC-0014-R78 (inspection)
  test("history_adds_no_webview_capability", async () => {
    const capsDir = join(desktop, "src-tauri", "capabilities");
    const files = await readdir(capsDir);
    for (const file of files) {
      const text = await readFile(join(capsDir, file), "utf8");
      assert.equal(
        /history/i.test(text),
        false,
        `${file}: history adds no webview capability`,
      );
    }
  });

  // SPEC-0014-R79
  test("restart_does_not_restore_a_query_or_filter_draft", () => {
    const first = fakeSearch({
      searchHistory: [
        makeEntry("1", "saved query", 1_710_000_100_000, {
          extensions: ["pdf"],
        }),
      ],
    });
    first.controller.setDraft("draft before restart");
    first.controller.stop();

    // A fresh controller models a restart: draft and filter draft start empty.
    const second = fakeSearch({
      searchHistory: [
        makeEntry("1", "saved query", 1_710_000_100_000, {
          extensions: ["pdf"],
        }),
      ],
    });
    assert.equal(second.controller.getState().draft, "");
    assert.deepEqual(second.controller.getState().filterDraft.extensions, []);
    assert.equal(second.controller.getState().historyOpen, false);
  });

  // SPEC-0014-R79
  test("history_restore_requires_activating_an_entry", async () => {
    const entry = makeEntry("1", "archived query", 1_710_000_100_000, {
      extensions: ["docx"],
    });
    const { fake, controller } = await mountSearchWithHistory([entry], "en");
    act(() => {
      controller.setDraft("current draft");
    });
    await openHistory("en");

    // Opening the disclosure alone does not overwrite draft or filterDraft.
    assert.equal(controller.getState().draft, "current draft");
    assert.deepEqual(controller.getState().filterDraft.extensions, []);
    assert.equal(fake.commands().includes("start_search"), false);
  });

  // SPEC-0014-R79
  test("history_adds_no_preference_key", async () => {
    const prefsText = await readFile(join(srcDir, "preferences.ts"), "utf8");
    assert.equal(
      /history/i.test(prefsText),
      false,
      "no history preference key is added beyond v1 §4.2",
    );
  });
});
