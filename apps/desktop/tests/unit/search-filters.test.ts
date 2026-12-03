// SPEC-0014-R37-R41 (WP-7.5): filter drafts map onto `MetadataFilter`, are
// validated locally, travel only on the session command, and render chips and
// `FilterReport` counts. The `†` rows of §6.1 (DOM-level chip focus/linking)
// stay with WP-7.8; the pure helpers they exercise are covered here and the
// manual matrix covers the rendered behaviour until then (§4.14).
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createI18n, type Catalog } from "../../src/i18n/messages.ts";
import { createSearchController } from "../../src/search/controller.ts";
import {
  emptyFilterDraft,
  filterChips,
  filterErrorKey,
  filterModeKey,
  filterReportText,
  isFilterDraftEmpty,
  metadataUnavailableKind,
  removeChip,
  removeKind,
  removeLastChip,
  toMetadataFilter,
  type FilterDraft,
} from "../../src/search/filters.ts";
import { filterNotices } from "../../src/search/store.ts";
import { fakeSearchApi, makeHit, makeUpdate } from "./search-fixtures.ts";

const catalogs = { en: en as Catalog, pt: pt as Catalog };
const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const srcDir = join(desktop, "src");

function i18n(locale: "en" | "pt") {
  return createI18n({ locale, catalogs });
}

function draft(overrides: Partial<FilterDraft> = {}): FilterDraft {
  return { ...emptyFilterDraft(), ...overrides };
}

function report(overrides: Record<string, unknown> = {}) {
  return {
    mode: "pushdown" as const,
    applications: [{ kind: "extension" as const, mode: "pushdown" as const }],
    examined: 1234,
    matched: 12,
    returned: 3,
    possibly_incomplete: false,
    ...overrides,
  };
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

describe("filter draft to MetadataFilter (SPEC-0014-R37, R38)", () => {
  test("filter_chips_map_to_metadata_filter_fields", () => {
    const source = draft({
      extensions: ["pdf", "docx"],
      modifiedAfter: "2024-01-01",
      modifiedBefore: "2024-01-31",
      folderRootId: "root-1",
      folderPrefix: "docs",
      minSize: { value: "1", unit: "MB" },
      maxSize: { value: "10", unit: "MB" },
    });
    const result = toMetadataFilter(source);
    assert.equal(result.ok, true);
    if (!result.ok) return;
    assert.deepEqual(result.filter.extensions, ["docx", "pdf"]);
    assert.equal(result.filter.modified_after_ns, 1704067200000000000);
    assert.equal(result.filter.modified_before_ns, 1706745600000000000);
    assert.deepEqual(result.filter.folder, {
      root_id: "root-1",
      relative_prefix: "docs/",
    });
    assert.equal(result.filter.min_bytes, 1048576);
    assert.equal(result.filter.max_bytes, 10485760);

    const chips = filterChips(source);
    assert.deepEqual(
      chips.map((chip) => chip.kind),
      ["extension", "extension", "modified", "folder", "size"],
      "one chip per predicate kind, one per extension value",
    );
  });

  test("extension_values_are_normalized", () => {
    const result = toMetadataFilter(
      draft({ extensions: [".PDF", " Pdf ", "txt", "pdf"] }),
    );
    assert.equal(result.ok, true);
    if (!result.ok) return;
    assert.deepEqual(result.filter.extensions, ["pdf", "txt"]);
  });

  test("an_extension_outside_the_grammar_is_rejected", () => {
    const result = toMetadataFilter(draft({ extensions: ["tar.gz"] }));
    assert.equal(result.ok, false);
    if (result.ok) return;
    assert.deepEqual(result.errors, ["extensionGrammar"]);
    assert.equal(
      filterErrorKey("extensionGrammar"),
      "search.filter.error.extensionGrammar",
    );
  });

  test("date_bounds_are_utc_nanoseconds", () => {
    // The after bound is the inclusive start of the chosen day; the before
    // bound is the exclusive start of the following day (§5.8.3).
    const result = toMetadataFilter(
      draft({ modifiedAfter: "2024-01-01", modifiedBefore: "2024-01-02" }),
    );
    assert.equal(result.ok, true);
    if (!result.ok) return;
    assert.equal(result.filter.modified_after_ns, 1704067200000000000);
    assert.equal(result.filter.modified_before_ns, 1704240000000000000);
  });

  test("a_reversed_date_range_is_dateOrder", () => {
    const result = toMetadataFilter(
      draft({ modifiedAfter: "2024-02-02", modifiedBefore: "2024-02-01" }),
    );
    assert.equal(result.ok, false);
    if (result.ok) return;
    assert.deepEqual(result.errors, ["dateOrder"]);
  });

  test("size_bounds_are_ordered", () => {
    const reversed = toMetadataFilter(
      draft({
        minSize: { value: "10", unit: "MB" },
        maxSize: { value: "1", unit: "MB" },
      }),
    );
    assert.equal(reversed.ok, false);
    if (reversed.ok) return;
    assert.deepEqual(reversed.errors, ["sizeOrder"]);

    const ordered = toMetadataFilter(
      draft({
        minSize: { value: "1", unit: "MB" },
        maxSize: { value: "2", unit: "MB" },
      }),
    );
    assert.equal(ordered.ok, true);
    if (!ordered.ok) return;
    assert.equal(ordered.filter.min_bytes, 1048576);
    assert.equal(ordered.filter.max_bytes, 2097152);

    const unreadable = toMetadataFilter(
      draft({ minSize: { value: "abc", unit: "MB" } }),
    );
    assert.equal(unreadable.ok, false);
    if (unreadable.ok) return;
    assert.deepEqual(unreadable.errors, ["sizeOrder"]);
  });

  test("folder_prefix_is_posix_with_a_trailing_slash", () => {
    const result = toMetadataFilter(
      draft({ folderRootId: "root-1", folderPrefix: "docs\\2024" }),
    );
    assert.equal(result.ok, true);
    if (!result.ok) return;
    assert.deepEqual(result.filter.folder, {
      root_id: "root-1",
      relative_prefix: "docs/2024/",
    });

    // An empty prefix scopes the predicate to the selected root.
    const root = toMetadataFilter(
      draft({ folderRootId: "root-1", folderPrefix: "" }),
    );
    assert.equal(root.ok, true);
    if (!root.ok) return;
    assert.deepEqual(root.filter.folder, {
      root_id: "root-1",
      relative_prefix: "",
    });

    for (const prefix of ["..\\escape", "/absolute", "C:\\docs", "a/../b"]) {
      const bad = toMetadataFilter(
        draft({ folderRootId: "root-1", folderPrefix: prefix }),
      );
      assert.equal(bad.ok, false, prefix);
      if (bad.ok) return;
      assert.deepEqual(bad.errors, ["folderPrefix"], prefix);
    }
  });

  test("empty_filter_is_not_sent", async () => {
    const empty = toMetadataFilter(emptyFilterDraft());
    assert.equal(empty.ok, false);
    if (empty.ok) return;
    assert.deepEqual(empty.errors, ["empty"]);

    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.applyFilters();
    assert.equal(fake.calls.length, 0, "no session for an all-empty filter");
    assert.deepEqual(controller.getState().filterErrors, ["empty"]);

    // A plain query is not a filtered search: it goes out unfiltered, never
    // as an empty filter object the engine would reject.
    await controller.submit();
    assert.equal(fake.calls.length, 1);
    assert.equal(fake.calls[0].request.filters, null);
  });

  test("invalid_date_range_is_rejected_before_the_call", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(
      draft({ modifiedAfter: "2024-02-02", modifiedBefore: "2024-02-01" }),
    );
    await controller.applyFilters();
    assert.equal(fake.calls.length, 0);
    assert.ok(controller.getState().filterErrors.includes("dateOrder"));
  });

  test("a_draft_with_no_predicate_is_empty", () => {
    assert.equal(isFilterDraftEmpty(emptyFilterDraft()), true);
    assert.equal(
      isFilterDraftEmpty(draft({ folderRootId: "root-1" })),
      false,
      "a root scope is a predicate",
    );
  });
});

describe("filters on the session path (SPEC-0014-R39)", () => {
  test("filters_are_sent_on_the_session_command", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(
      draft({
        extensions: ["pdf"],
        folderRootId: "root-1",
        folderPrefix: "docs",
      }),
    );
    await controller.applyFilters();
    assert.equal(fake.calls.length, 1);
    assert.deepEqual(fake.calls[0].request, {
      query: "needle",
      limit: 24,
      filters: {
        extensions: ["pdf"],
        modified_after_ns: null,
        modified_before_ns: null,
        folder: { root_id: "root-1", relative_prefix: "docs/" },
        min_bytes: null,
        max_bytes: null,
      },
    });
  });

  test("search_with_is_never_used_by_the_desktop", async () => {
    const files = await sourceFiles(srcDir);
    for (const file of files) {
      const text = await readFile(file, "utf8");
      assert.equal(
        text.includes("search_with"),
        false,
        `${relative(srcDir, file)}: the v1.1 blocking filter path is never called`,
      );
    }
  });

  test("no_client_side_result_filtering", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(draft({ extensions: ["pdf"] }));
    await controller.applyFilters();
    // The engine returns what it returns; a hit the client might "expect" to
    // be excluded is rendered as is, in the engine's order (R19, R37).
    fake.emit(
      0,
      makeUpdate({
        sequence: 0,
        hits: [
          makeHit("b", 1, 1, { ext: "txt" }),
          makeHit("a", 1, 0.5, { ext: "pdf" }),
        ],
      }),
    );
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["b:1", "a:1"],
    );
  });

  test("metadata_unavailable_filter_is_explained_and_removable", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("first");
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({ sequence: 0, is_final: true, hits: [makeHit("a", 1)] }),
    );

    controller.setDraft("second");
    controller.setFilterDraft(draft({ extensions: ["pdf"] }));
    fake.failNext(new Error("metadata unavailable: extension"));
    await controller.applyFilters();

    const state = controller.getState();
    assert.deepEqual(
      controller.rows().map((row) => row.key),
      ["a:1"],
      "the previous list stays",
    );
    assert.equal(state.filterUnavailable, "extension");
    assert.deepEqual(filterNotices(state), {
      unavailable: "search.filter.error.unavailable",
      filterKind: "extension",
      incomplete: false,
      report: null,
    });
    const shown = JSON.stringify(filterNotices(state));
    assert.equal(shown.includes("metadata unavailable"), false);
    assert.equal(shown.includes("extension:"), false);

    // The offered removal edits the draft and retries without that predicate.
    await controller.removeFilterKind("extension");
    assert.equal(fake.calls.length, 3);
    assert.equal(fake.calls[2].request.filters, null);
    assert.deepEqual(controller.getState().filterDraft.extensions, []);
    assert.equal(controller.getState().filterUnavailable, null);
  });

  test("metadata_unavailable_names_only_the_field", () => {
    assert.equal(
      metadataUnavailableKind(new Error("metadata unavailable: extension")),
      "extension",
    );
    assert.equal(
      metadataUnavailableKind("metadata unavailable: modified"),
      "modified",
    );
    assert.equal(
      metadataUnavailableKind({ kind: "metadataUnavailable", field: "size" }),
      "size",
    );
    assert.equal(metadataUnavailableKind(new Error("store failed")), null);
  });

  test("removeKind_clears_only_that_predicate", () => {
    const source = draft({
      extensions: ["pdf"],
      modifiedAfter: "2024-01-01",
      folderRootId: "root-1",
      folderPrefix: "docs",
      minSize: { value: "1", unit: "MB" },
      maxSize: { value: "2", unit: "MB" },
    });
    const next = removeKind(source, "modified");
    assert.deepEqual(next.extensions, ["pdf"]);
    assert.equal(next.modifiedAfter, "");
    assert.equal(next.modifiedBefore, "");
    assert.equal(next.folderRootId, "root-1");
    assert.equal(next.minSize.value, "1");
  });
});

describe("filter chips and the FilterReport (SPEC-0014-R40)", () => {
  test("active_chips_are_visible_and_removable", () => {
    const source = draft({
      extensions: ["pdf", "docx"],
      modifiedAfter: "2024-01-01",
      modifiedBefore: "2024-01-31",
      folderRootId: "root-1",
      folderPrefix: "docs",
      minSize: { value: "1", unit: "MB" },
      maxSize: { value: "10", unit: "MB" },
    });
    const chips = filterChips(source);
    assert.ok(chips.length >= 4);

    const pdf = chips.find(
      (chip) => chip.kind === "extension" && chip.extension === "pdf",
    );
    assert.ok(pdf);
    if (pdf) {
      const next = removeChip(source, pdf);
      assert.deepEqual(next.extensions, ["docx"]);
    }

    const date = chips.find((chip) => chip.kind === "modified");
    assert.ok(date);
    if (date) {
      const next = removeChip(source, date);
      assert.equal(next.modifiedAfter, "");
      assert.equal(next.modifiedBefore, "");
    }

    const folder = chips.find((chip) => chip.kind === "folder");
    assert.ok(folder);
    if (folder) {
      const next = removeChip(source, folder);
      assert.equal(next.folderRootId, "");
      assert.equal(next.folderPrefix, "");
    }

    const size = chips.find((chip) => chip.kind === "size");
    assert.ok(size);
    if (size) {
      const next = removeChip(source, size);
      assert.equal(next.minSize.value, "");
      assert.equal(next.maxSize.value, "");
    }
  });

  test("backspace_removes_the_last_chip", () => {
    // R41's DOM-level `chip_remove_is_keyboard_reachable†` is WP-7.8; the
    // Backspace rule itself is this pure helper.
    const source = draft({
      extensions: ["pdf"],
      modifiedAfter: "2024-01-01",
    });
    assert.equal(filterChips(source).length, 2);
    const once = removeLastChip(source);
    assert.equal(filterChips(once).length, 1);
    const twice = removeLastChip(once);
    assert.equal(filterChips(twice).length, 0);
    assert.equal(removeLastChip(twice).extensions.length, 0);
  });

  test("filter_report_counts_are_localized", () => {
    assert.equal(
      filterReportText(i18n("en"), report()),
      "1,234 examined · 12 matched · 3 shown",
    );
    assert.equal(
      filterReportText(i18n("pt"), report()),
      "1.234 examinados · 12 correspondentes · 3 exibidos",
    );
    assert.equal(filterModeKey("pushdown"), "search.filter.mode.pushdown");
    assert.equal(filterModeKey("post"), "search.filter.mode.post");
  });

  test("removing_a_chip_re_runs_the_active_filtered_search", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(
      draft({
        extensions: ["pdf"],
        modifiedAfter: "2024-01-01",
        modifiedBefore: "2024-01-31",
      }),
    );
    await controller.applyFilters();
    fake.emit(
      0,
      makeUpdate({ sequence: 0, is_final: true, hits: [makeHit("a", 1)] }),
    );

    const chip = filterChips(controller.getState().filterDraft).find(
      (candidate) => candidate.kind === "extension",
    );
    assert.ok(chip);
    if (chip === undefined) return;
    await controller.removeFilterChip(chip);

    assert.equal(fake.calls.length, 2);
    assert.deepEqual(fake.calls[1].request.filters?.extensions, []);
    assert.equal(
      fake.calls[1].request.filters?.modified_after_ns,
      1704067200000000000,
    );
    assert.deepEqual(controller.getState().filterDraft.extensions, []);
  });

  test("possibly_incomplete_shows_a_hint", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(draft({ extensions: ["pdf"] }));
    await controller.applyFilters();
    fake.emit(
      0,
      makeUpdate({
        sequence: 0,
        is_final: true,
        hits: [makeHit("a", 1)],
        filter: report({ possibly_incomplete: true }),
      }),
    );
    assert.deepEqual(filterNotices(controller.getState()), {
      unavailable: null,
      filterKind: null,
      incomplete: true,
      report: report({ possibly_incomplete: true }),
    });
  });
});

describe("filter drafts are in memory only (SPEC-0014-R41)", () => {
  test("filter_controls_are_native_and_errors_are_linked", async () => {
    // The `†` rows `chip_remove_is_keyboard_reachable` and
    // `filter_errors_are_announced_and_linked` are DOM-level and arrive with
    // WP-7.8 (§4.14); this inspection holds the implementation to native
    // controls, a keyboard handler, and an error/control association now.
    const text = await readFile(
      join(srcDir, "search", "FilterBar.tsx"),
      "utf8",
    );
    for (const marker of [
      "<button",
      "<input",
      "<select",
      "onKeyDown",
      "aria-invalid",
      "aria-describedby",
      'role="alert"',
      "aria-label",
    ]) {
      assert.equal(text.includes(marker), true, `${marker} is present`);
    }
  });

  test("filters_are_not_persisted", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(draft({ extensions: ["pdf"] }));
    await controller.applyFilters();
    controller.leave();
    const state = controller.getState();
    assert.deepEqual(state.filterDraft, emptyFilterDraft());
    assert.equal(state.filters, null);

    for (const file of await sourceFiles(srcDir)) {
      const text = await readFile(file, "utf8");
      assert.equal(
        text.includes("seeky.ui.filter"),
        false,
        `${relative(srcDir, file)}: filters are never stored`,
      );
    }
  });

  // F1 of the 2026-12-03 critique: leaving Search drops the filter, so a list
  // the filter produced must not stay behind with no chip and no way to clear
  // it. An unfiltered list still survives the view switch.
  test("returning_to_search_drops_a_list_that_a_filter_produced", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    controller.setFilterDraft(draft({ extensions: ["pdf"] }));
    await controller.applyFilters();
    fake.emit(0, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
    assert.equal(controller.rows().length, 1);

    controller.leave();

    const state = controller.getState();
    assert.equal(state.filters, null);
    assert.equal(state.view, null);
    assert.deepEqual(controller.rows(), []);
  });

  test("returning_to_search_keeps_an_unfiltered_list", async () => {
    const fake = fakeSearchApi();
    const controller = createSearchController(fake.api);
    controller.setDraft("needle");
    await controller.submit();
    fake.emit(0, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
    assert.equal(controller.rows().length, 1);

    controller.leave();

    assert.equal(controller.rows().length, 1);
  });
});
