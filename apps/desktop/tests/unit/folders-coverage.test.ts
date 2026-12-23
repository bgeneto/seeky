// SPEC-0014-R32: exact coverage counts, the engine's own ratio, and the two
// special states (`0.0` without a generation, `1.0` for an empty root).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { createElement } from "react";
import { screen } from "@testing-library/react";

import { FoldersView as FoldersScreen } from "../../src/indexing/FoldersView.tsx";
import { foldersView } from "../../src/indexing/folders.ts";
import { coverageView, displayRatio } from "../../src/indexing/status.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import {
  sampleCapabilities,
  sampleCoverage,
  sampleHealth,
  sampleIndexStatus,
  sampleRoot,
} from "./folders-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const catalog = en as Record<string, string>;

describe("per-root semantic coverage (SPEC-0014-R32)", () => {
  test("coverage_uses_exact_counts", () => {
    // SPEC-0014-R32: the displayed counts and ratio are the engine's exact
    // values; the view never recomputes the ratio from the counts.
    const coverage = sampleCoverage({
      passages_total: 1000,
      passages_embedded: 250,
      coverage: 0.25,
    });
    const view = coverageView(coverage);
    assert.equal(view.embedded, 250);
    assert.equal(view.total, 1000);
    assert.equal(view.ratio, 0.25);
    assert.equal(view.state, "partial");

    // Counts that disagree with the ratio still render the ratio verbatim.
    const skewed = coverageView(
      sampleCoverage({
        passages_total: 1000,
        passages_embedded: 999,
        coverage: 0.5,
      }),
    );
    assert.equal(skewed.embedded, 999);
    assert.equal(skewed.total, 1000);
    assert.equal(skewed.ratio, 0.5);
  });

  test("complete_coverage_keeps_the_percentage_visible", () => {
    // The user asked for the percentage on every measurable row, including a
    // complete one: the counts alone do not answer "how much % is done?".
    const view = foldersView({
      roots: [sampleRoot({ id: "root-1", documents: 4 })],
      coverage: [
        sampleCoverage({
          root_id: "root-1",
          generation_id: 3,
          passages_total: 12_602,
          passages_embedded: 12_602,
          coverage: 1,
        }),
      ],
      index: sampleIndexStatus(),
      health: sampleHealth(),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    renderLocalized(
      createElement(FoldersScreen, {
        view,
        busy: false,
        onAdd: () => undefined,
        onRemove: () => undefined,
        onToggleWatch: () => undefined,
        onReindexRoot: () => undefined,
        onReindexAll: () => undefined,
        onPause: () => undefined,
        onResume: () => undefined,
        onFullSpeed: () => undefined,
      }),
    );
    assert.equal(view.rows[0]?.coverage.state, "complete");
    assert.match(
      document.querySelector(".coverage-percent")?.textContent ?? "",
      /100\s?%/,
      "a complete row still shows 100 %",
    );
    assert.equal(
      screen.queryByText(catalog["folders.coverage.complete"]),
      null,
      "the adjective stays off a complete row",
    );
    resetDom();
  });

  test("coverage_without_a_generation_is_not_an_error", () => {
    // SPEC-0014-R32: `generation_id: null` and `coverage: 0.0` is the
    // localized "semantic not ready" state, not a failure state.
    const view = coverageView(
      sampleCoverage({
        generation_id: null,
        passages_total: 500,
        passages_embedded: 0,
        coverage: 0,
      }),
    );
    assert.equal(view.state, "not_ready");
    assert.equal(view.ratio, 0);
    assert.equal(view.generationId, null);
    assert.equal(view.total, 500);
    assert.equal(view.embedded, 0);
    // The state has a localized key, and it is not the generic error key.
    assert.equal(view.stateKey, "folders.coverage.notReady");
    assert.notEqual(view.stateKey, "common.error.generic");
  });

  test("empty_root_coverage_is_complete", () => {
    // SPEC-0014-R32: a root with no passages is complete, not 0 %.
    const view = coverageView(
      sampleCoverage({
        generation_id: 3,
        passages_total: 0,
        passages_embedded: 0,
        coverage: 1,
      }),
    );
    assert.equal(view.state, "complete");
    assert.equal(view.ratio, 1);
    assert.equal(view.displayRatio, 1);
    assert.equal(view.total, 0);
  });

  test("coverage_is_never_estimated", () => {
    // SPEC-0014-R32: a value below 1.0 never displays as 100 %, and the view
    // carries no estimate of its own.
    assert.equal(displayRatio(0.999_9), 0.999);
    assert.equal(displayRatio(0.994), 0.994);
    assert.equal(displayRatio(0.5), 0.5);
    assert.equal(displayRatio(1), 1);
    assert.equal(displayRatio(0), 0);
    assert.equal(displayRatio(2), 1);
    assert.equal(displayRatio(-1), 0);

    const almost = coverageView(sampleCoverage({ coverage: 0.999_9 }));
    assert.equal(almost.state, "partial");
    assert.ok(almost.displayRatio !== null);
    assert.ok(almost.displayRatio < 1);
    assert.equal(almost.ratio, 0.9999);

    // A missing coverage entry is "not reported": no ratio, no percent.
    const unknown = coverageView(null);
    assert.equal(unknown.state, "unknown");
    assert.equal(unknown.ratio, null);
    assert.equal(unknown.displayRatio, null);
    assert.equal(unknown.total, null);
  });

  test("coverage_without_a_generation_shows_no_percentage_or_bar", () => {
    // F2 of the 2026-12-01 validation: a root with no semantic generation
    // showed "semantic not ready" beside `0 %` and an empty bar. With no
    // generation there is nothing to measure, so the model offers no
    // percentage, no bar width, and no `0 of 0` counts (R32, §5.9).
    const view = coverageView(
      sampleCoverage({
        generation_id: null,
        passages_total: 0,
        passages_embedded: 0,
        coverage: 0,
      }),
    );
    assert.equal(view.state, "not_ready");
    assert.equal(view.displayRatio, null);
    assert.equal(view.barPercent, null);

    const withPassages = coverageView(
      sampleCoverage({
        generation_id: null,
        passages_total: 500,
        passages_embedded: 0,
        coverage: 0,
      }),
    );
    assert.equal(withPassages.displayRatio, null, "never 0 %");
    assert.equal(withPassages.barPercent, null, "no bar to animate");
  });

  test("the_not_ready_row_renders_only_the_localized_state", () => {
    // SPEC-0014-R32: the row says the state and what to expect, and no
    // percentage, bar, or count line accompanies it.
    const view = foldersView({
      roots: [sampleRoot({ id: "root-1", documents: 4 })],
      coverage: [
        sampleCoverage({
          root_id: "root-1",
          generation_id: null,
          passages_total: 4,
          passages_embedded: 0,
          coverage: 0,
        }),
      ],
      index: sampleIndexStatus(),
      health: sampleHealth(),
      capabilities: sampleCapabilities({
        filename: "ready",
        lexical: "ready",
        semantic: "pending",
      }),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    renderLocalized(
      createElement(FoldersScreen, {
        view,
        busy: false,
        onAdd: () => undefined,
        onRemove: () => undefined,
        onToggleWatch: () => undefined,
        onReindexRoot: () => undefined,
        onReindexAll: () => undefined,
        onPause: () => undefined,
        onResume: () => undefined,
        onFullSpeed: () => undefined,
      }),
    );

    assert.ok(
      screen.getByText(catalog["folders.coverage.notReady"]),
      "the localized state renders",
    );
    // The same sentence is also the first-run note, so scope to "renders".
    assert.ok(
      screen.getAllByText(catalog["folders.coverage.notReadyDetail"]).length >=
        1,
      "the explanation renders",
    );
    assert.equal(
      document.querySelector(".coverage-percent"),
      null,
      "no percentage beside an unavailable generation",
    );
    assert.equal(
      document.querySelector(".coverage-bar"),
      null,
      "no progress bar for an unavailable generation",
    );
    assert.equal(
      document.querySelector(".coverage-counts"),
      null,
      "no `0 of 0` counts without a generation",
    );
    resetDom();
  });

  test("unindexed_root_is_not_reported_complete", () => {
    // Field bug F3 (plan §16): a folder with no indexed document showed
    // "fully embedded 100 %" because the engine reports `1.0` for a root
    // with no passages (SPEC-0013-R19). With no document the row says
    // nothing is indexed yet, with no percentage, bar, or `0 of 0` counts
    // (SPEC-0014-R32 v0.13, D-0205).
    const view = foldersView({
      roots: [sampleRoot({ id: "root-1", documents: 0 })],
      coverage: [
        sampleCoverage({
          root_id: "root-1",
          generation_id: 3,
          passages_total: 0,
          passages_embedded: 0,
          coverage: 1,
        }),
      ],
      index: sampleIndexStatus(),
      health: sampleHealth(),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    const coverage = view.rows[0]?.coverage;
    assert.equal(coverage?.state, "not_indexed");
    assert.equal(coverage?.stateKey, "folders.coverage.notIndexed");
    assert.equal(coverage?.displayRatio, null, "never 100 %");
    assert.equal(coverage?.barPercent, null, "no full bar");
    // The engine's value is still carried verbatim (never estimated).
    assert.equal(coverage?.ratio, 1);

    renderLocalized(
      createElement(FoldersScreen, {
        view,
        busy: false,
        onAdd: () => undefined,
        onRemove: () => undefined,
        onToggleWatch: () => undefined,
        onReindexRoot: () => undefined,
        onReindexAll: () => undefined,
        onPause: () => undefined,
        onResume: () => undefined,
        onFullSpeed: () => undefined,
      }),
    );
    assert.ok(screen.getByText(catalog["folders.coverage.notIndexed"]));
    assert.equal(
      screen.queryByText(catalog["folders.coverage.complete"]),
      null,
      "an unindexed folder is never fully embedded",
    );
    assert.equal(document.querySelector(".coverage-percent"), null);
    assert.equal(document.querySelector(".coverage-bar"), null);
    assert.equal(document.querySelector(".coverage-counts"), null);
    resetDom();

    // A root whose documents have no passages (all empty) stays complete.
    const empty = coverageView(
      sampleCoverage({
        generation_id: 3,
        passages_total: 0,
        passages_embedded: 0,
        coverage: 1,
      }),
      2,
    );
    assert.equal(empty.state, "complete");
  });

  test("counting_coverage_shows_no_number", () => {
    // SPEC-0014-R32, ADR-0097: while the store counts, the engine sends zeros.
    // They read as "counting": not as an empty folder, a complete one, or one
    // without a model, whatever the document count is.
    const counting = sampleCoverage({
      root_id: "root-1",
      passages_total: 0,
      passages_embedded: 0,
      coverage: 0,
      counting: true,
    });
    for (const documents of [undefined, 0, 4]) {
      const view = coverageView(counting, documents);
      assert.equal(view.state, "counting");
      assert.equal(view.displayRatio, null);
      assert.equal(view.barPercent, null);
    }

    for (const locale of ["en", "pt"] as const) {
      renderLocalized(
        createElement(FoldersScreen, {
          view: foldersView({
            roots: [sampleRoot({ id: "root-1", documents: 4 })],
            coverage: [counting],
            index: sampleIndexStatus(),
            health: sampleHealth(),
            capabilities: sampleCapabilities(),
            provisioning: { assets: [], failure: null },
            pendingScope: null,
          }),
          busy: false,
          onAdd: () => undefined,
          onRemove: () => undefined,
          onToggleWatch: () => undefined,
          onReindexRoot: () => undefined,
          onReindexAll: () => undefined,
          onPause: () => undefined,
          onResume: () => undefined,
          onFullSpeed: () => undefined,
        }),
        locale,
      );
      const line = document.querySelector(".coverage-line")?.textContent ?? "";
      assert.match(line, locale === "en" ? /counting…$/ : /contando…$/);
      assert.doesNotMatch(line, /[0-9%]/);
      assert.equal(document.querySelector(".coverage-bar"), null);
      assert.equal(document.querySelector(".coverage-detail"), null);
      resetDom();
    }
  });
});
