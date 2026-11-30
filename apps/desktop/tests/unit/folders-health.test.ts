// SPEC-0014-R36: the health surface renders counts and localized state keys,
// never an engine message, error text, detail string, or progress message.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import { healthView, progressView } from "../../src/indexing/status.ts";
import { sampleHealth } from "./folders-fixtures.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
function catalog(name: string): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      join(desktop, "src", "i18n", "locales", `${name}.json`),
      "utf8",
    ),
  ) as Record<string, unknown>;
}

describe("index health (SPEC-0014-R36)", () => {
  test("health_renders_counts_not_raw_messages", () => {
    // SPEC-0014-R36: counts and booleans only; the engine's strings stay out.
    const health = sampleHealth({
      pending: 7,
      skipped: 5,
      errors: 3,
      last_indexed_at: 1_700_000_123,
      last_message: "internal engine detail",
      last_error: "internal engine error",
      current_file: "C:\\Users\\example\\secret.txt",
      details: ["detail alpha", "detail beta", "detail gamma", "detail delta"],
    });
    const view = healthView(health);
    assert.equal(view.pending, 7);
    assert.equal(view.skipped, 5);
    assert.equal(view.errors, 3);
    assert.equal(view.extractionIssues, 4);
    assert.equal(view.lastIndexedAt, 1_700_000_123);
    assert.equal(view.hasRecordedError, true);

    const rendered = JSON.stringify(view);
    for (const leaked of [
      "internal engine detail",
      "internal engine error",
      "detail alpha",
      "secret.txt",
      "Users",
    ]) {
      assert.equal(rendered.includes(leaked), false, `no ${leaked}`);
    }
  });

  test("extraction_issue_count_is_localized", () => {
    // SPEC-0014-R36: the issue count has a plural message in both catalogs,
    // and the health state keys exist there too.
    const en = catalog("en");
    const pt = catalog("pt");
    for (const key of [
      "folders.health.extractionIssues",
      "folders.health.state.idle",
      "common.state.indexing",
      "folders.health.noActivity",
    ]) {
      assert.ok(Object.hasOwn(en, key), `en has ${key}`);
      assert.ok(Object.hasOwn(pt, key), `pt has ${key}`);
    }
    assert.equal(typeof en["folders.health.extractionIssues"], "object");

    const view = healthView(sampleHealth({ indexing: false, details: [] }));
    assert.equal(view.extractionIssues, 0);
    assert.equal(view.state, "idle");
    assert.equal(view.stateKey, "folders.health.state.idle");

    const fresh = healthView(sampleHealth({ last_indexed_at: null }));
    assert.equal(fresh.state, "no_activity");
    assert.equal(fresh.stateKey, "folders.health.noActivity");

    const busy = healthView(sampleHealth({ indexing: true }));
    assert.equal(busy.state, "indexing");
    assert.equal(busy.stateKey, "common.state.indexing");
  });

  test("raw_progress_message_is_not_shown_as_copy", () => {
    // SPEC-0014-R36: an `IndexProgress.message` never becomes UI copy; only
    // the localized phase and the exact counts cross into the view.
    const view = progressView({
      phase: "scan",
      current: 5,
      total: 10,
      file: "C:\\Users\\example\\secret.txt",
      message: "raw engine progress message",
    });
    assert.ok(view);
    assert.equal(view.phaseKey, "indexing.progress.scanning");
    assert.equal(view.current, 5);
    assert.equal(view.total, 10);
    assert.equal(view.percent, 50);
    const rendered = JSON.stringify(view);
    assert.equal(rendered.includes("raw engine progress message"), false);
    assert.equal(rendered.includes("secret.txt"), false);

    // An unknown phase gets the localized generic, never the raw phase string.
    const unknown = progressView({
      phase: "not-a-phase",
      current: 0,
      total: 0,
      file: "",
      message: "",
    });
    assert.ok(unknown);
    assert.equal(unknown.phaseKey, "common.state.working");
    assert.equal(unknown.percent, null);
    assert.equal(progressView(null), null);
  });
});
