// SPEC-0014-R32: exact coverage counts, the engine's own ratio, and the two
// special states (`0.0` without a generation, `1.0` for an empty root).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { coverageView, displayRatio } from "../../src/indexing/status.ts";
import { sampleCoverage } from "./folders-fixtures.ts";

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
});
