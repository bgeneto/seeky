// SPEC-0014-R36: the health surface renders counts and localized state keys,
// never an engine message, error text, detail string, or progress message.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";

import { FoldersView as FoldersScreen } from "../../src/indexing/FoldersView.tsx";
import { foldersView } from "../../src/indexing/folders.ts";
import { act, fireEvent, screen } from "@testing-library/react";

import { createIndexingController } from "../../src/indexing/controller.ts";
import { healthView, progressView } from "../../src/indexing/status.ts";
import { healthIssueRows } from "../../src/settings/diagnostics.ts";
import type { HealthIssue, IndexHealth } from "../../src/types.ts";
import {
  fakeIndexingApi,
  sampleCapabilities,
  sampleHealth,
  sampleHealthIssue,
  sampleIndexStatus,
} from "./folders-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
function catalog(name: string): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      join(desktop, "src", "i18n", "locales", `${name}.json`),
      "utf8",
    ),
  ) as Record<string, unknown>;
}

function partialStatus() {
  return sampleIndexStatus({
    coverage: [
      {
        channel: "text",
        generation: 7,
        active: true,
        files_total: 10,
        files_complete: 6,
        files_partial: 1,
        files_truncated: 3,
        truncated_reasons: [
          { reason: "char_budget", files: 2 },
          { reason: "memory_budget", files: 1 },
        ],
        files_skipped: 0,
        skipped_reasons: [],
        passages_total: 100,
        passages_embedded: 90,
      },
    ],
  });
}

describe("index health (SPEC-0014-R36)", () => {
  afterEach(resetDom);

  test("partial_reasons_are_counted_and_carry_localized_keys", () => {
    // ADR-0058 decision 9: health exposes the active text channel's
    // per-reason counts, and each reason maps to an en/pt catalog key.
    const view = healthView(sampleHealth(), partialStatus().coverage);
    assert.equal(view.partialFiles, 3);
    assert.deepEqual(view.partialReasons, [
      {
        reason: "char_budget",
        labelKey: "search.result.partial.reason.charBudget",
        files: 2,
      },
      {
        reason: "memory_budget",
        labelKey: "search.result.partial.reason.memoryBudget",
        files: 1,
      },
    ]);

    const noHealth = healthView(null, partialStatus().coverage);
    assert.equal(noHealth.partialFiles, 3);
    assert.equal(noHealth.partialReasons.length, 2);

    const inactive = healthView(
      sampleHealth(),
      partialStatus().coverage.map((entry) => ({ ...entry, active: false })),
    );
    assert.equal(inactive.partialFiles, 0);
    assert.deepEqual(inactive.partialReasons, []);

    // An older projection without the breakdown keeps the count, no reason.
    const old = healthView(sampleHealth(), [
      { ...partialStatus().coverage[0], truncated_reasons: [] },
    ]);
    assert.equal(old.partialFiles, 3);
    assert.deepEqual(old.partialReasons, []);

    for (const key of [
      "folders.health.partial",
      "folders.health.partialReason",
    ]) {
      assert.ok(Object.hasOwn(catalog("en"), key), `en has ${key}`);
      assert.ok(Object.hasOwn(catalog("pt"), key), `pt has ${key}`);
    }
    assert.equal(
      typeof catalog("en")["folders.health.partialReason"],
      "object",
    );
  });

  test("health_panel_hides_reason_breakdown", () => {
    // v0.17 / D-0220: the card keeps the neutral counts; the per-reason
    // breakdown is diagnostic detail shown in Settings › Advanced diagnostics,
    // not a warning line on a healthy index.
    const view = foldersView({
      roots: [],
      coverage: [],
      index: sampleIndexStatus({
        coverage: [
          {
            channel: "text",
            generation: 7,
            active: true,
            files_total: 639,
            files_complete: 506,
            files_partial: 1,
            files_truncated: 3,
            truncated_reasons: [
              { reason: "char_budget", files: 2 },
              { reason: "memory_budget", files: 1 },
            ],
            files_skipped: 132,
            skipped_reasons: [
              { reason: "encrypted", files: 114 },
              { reason: "empty", files: 11 },
              { reason: "image_only", files: 7 },
            ],
            passages_total: 12_602,
            passages_embedded: 12_602,
          },
        ],
      }),
      health: sampleHealth({ last_indexed_at: 1_700_000_123 }),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    const rendered = renderLocalized(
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
      "en",
    );
    const text =
      rendered.container.querySelector(".health-panel")?.textContent ?? "";
    assert.ok(text.includes("Partially indexed: 3"));
    for (const hidden of [
      "Reasons:",
      "the character limit was reached",
      "the memory budget was reached",
      "Not indexed:",
      "the file is encrypted",
      "no text was found",
      "an image-only file has no text layer",
    ]) {
      assert.equal(
        text.includes(hidden),
        false,
        `health panel has no ${hidden}`,
      );
    }
    rendered.unmount();
  });

  test("skipped_reasons_are_counted_and_carry_localized_keys", () => {
    // SPEC-0008-R26/R29: files with no indexable content are counted under
    // their typed fast-lane result, and every reason has an en/pt label.
    const status = sampleIndexStatus({
      coverage: [
        {
          channel: "text",
          generation: 7,
          active: true,
          files_total: 629,
          files_complete: 629,
          files_partial: 0,
          files_truncated: 0,
          truncated_reasons: [],
          files_skipped: 132,
          skipped_reasons: [
            { reason: "encrypted", files: 114 },
            { reason: "empty", files: 11 },
            { reason: "image_only", files: 7 },
          ],
          passages_total: 12_602,
          passages_embedded: 12_602,
        },
      ],
    });
    const view = healthView(sampleHealth(), status.coverage);
    assert.equal(view.filesSkipped, 132);
    assert.deepEqual(view.skippedReasons, [
      {
        reason: "encrypted",
        labelKey: "folders.health.skipReason.encrypted",
        files: 114,
      },
      {
        reason: "empty",
        labelKey: "folders.health.skipReason.empty",
        files: 11,
      },
      {
        reason: "image_only",
        labelKey: "folders.health.skipReason.imageOnly",
        files: 7,
      },
    ]);

    // A legacy projection without the fields has no skip line.
    const legacy = healthView(sampleHealth(), [
      {
        ...status.coverage[0],
        files_skipped: 0,
        skipped_reasons: [],
      },
    ]);
    assert.equal(legacy.filesSkipped, 0);
    assert.deepEqual(legacy.skippedReasons, []);
    const missing = healthView(sampleHealth(), [
      {
        ...status.coverage[0],
        files_skipped: undefined,
        skipped_reasons: undefined,
      } as unknown as (typeof status.coverage)[number],
    ]);
    assert.equal(missing.filesSkipped, 0);
    assert.deepEqual(missing.skippedReasons, []);

    for (const key of [
      "folders.health.notIndexed",
      "folders.health.notIndexedReason",
      "folders.health.skipReason.encrypted",
      "folders.health.skipReason.empty",
      "folders.health.skipReason.imageOnly",
      "folders.health.skipReason.unknown",
    ]) {
      assert.ok(Object.hasOwn(catalog("en"), key), `en has ${key}`);
      assert.ok(Object.hasOwn(catalog("pt"), key), `pt has ${key}`);
    }
  });

  test("health_renders_counts_not_raw_messages", () => {
    // SPEC-0014-R36: counts and booleans only; the engine's strings stay out.
    const health = sampleHealth({
      pending: 7,
      skipped: 5,
      errors: 3,
      last_indexed_at: 1_700_000_123,
      current_file: "C:\\Users\\example\\secret.txt",
      issues: [sampleHealthIssue()],
    });
    const view = healthView(health);
    assert.equal(view.pending, 7);
    assert.equal(view.skipped, 5);
    assert.equal(view.errors, 3);
    assert.equal(view.extractionIssues, 0);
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

    const view = healthView(sampleHealth({ indexing: false }));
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

// SPEC-0014-R36 v0.30, ADR-0092: typed watcher and indexing issues.

function watcherIssue(overrides: Partial<HealthIssue> = {}): HealthIssue {
  return sampleHealthIssue({
    domain: "watcher",
    kind: "unavailable",
    root_id: "root-1",
    root_path: "C:\\Users\\example\\Alpha",
    occurrences: 2,
    last_at_unix_s: 1_700_000_100,
    retry_at_unix_s: 1_700_000_220,
    ...overrides,
  });
}

function renderHealthCard(
  health: IndexHealth,
  locale: "en" | "pt" = "en",
  onRetryWatch: (id: string) => void = () => undefined,
) {
  const view = foldersView({
    roots: [],
    coverage: [],
    index: sampleIndexStatus(),
    health,
    capabilities: sampleCapabilities(),
    provisioning: { assets: [], failure: null },
    pendingScope: null,
  });
  const rendered = renderLocalized(
    createElement(FoldersScreen, {
      view,
      busy: false,
      onAdd: () => undefined,
      onRemove: () => undefined,
      onToggleWatch: () => undefined,
      onRetryWatch,
      onReindexRoot: () => undefined,
      onReindexAll: () => undefined,
      onPause: () => undefined,
      onResume: () => undefined,
      onFullSpeed: () => undefined,
    }),
    locale,
  );
  const panel = rendered.container.querySelector(".health-panel");
  return { rendered, panel, text: panel?.textContent ?? "" };
}

const CLEAN_HEALTH = { errors: 0, skipped: 0, pending: 0, issues: [] };

describe("typed health issues (SPEC-0014-R36 v0.30)", () => {
  afterEach(resetDom);

  test("folders_health_watcher_issue_uses_watcher_copy", () => {
    const cases: [HealthIssue["kind"], string, string][] = [
      [
        "unavailable",
        "Live updates are unavailable",
        "Seeky can't watch Alpha.",
      ],
      ["partial", "Live updates may be incomplete", "some subfolders of Alpha"],
      [
        "resource_limit",
        "Live updates are limited by the system",
        "reached for Alpha",
      ],
    ];
    for (const [kind, title, body] of cases) {
      const { rendered, text } = renderHealthCard(
        sampleHealth({ ...CLEAN_HEALTH, issues: [watcherIssue({ kind })] }),
      );
      assert.ok(text.includes(title), `${kind}: ${text}`);
      assert.ok(text.includes(body), `${kind}: ${text}`);
      assert.equal(text.includes("indexing run"), false, kind);
      assert.equal(text.includes("Needs attention"), false, kind);
      rendered.unmount();
    }
    const pt = renderHealthCard(
      sampleHealth({ ...CLEAN_HEALTH, issues: [watcherIssue()] }),
      "pt",
    );
    assert.ok(pt.text.includes("As atualizações ao vivo estão indisponíveis"));
    pt.rendered.unmount();
    // An engine-wide worker issue names no folder and offers no Retry.
    const engine = renderHealthCard(
      sampleHealth({
        ...CLEAN_HEALTH,
        issues: [
          watcherIssue({ kind: "internal", root_id: null, root_path: null }),
        ],
      }),
    );
    assert.ok(engine.text.includes("live-update service"));
    assert.equal(screen.queryByRole("button", { name: "Retry" }), null);
    engine.rendered.unmount();
  });

  test("folders_health_index_issue_uses_index_copy", () => {
    const { rendered, text, panel } = renderHealthCard(
      sampleHealth({ ...CLEAN_HEALTH, issues: [sampleHealthIssue()] }),
    );
    assert.ok(text.includes("The last indexing run failed"), text);
    assert.ok(text.includes("Needs attention"));
    assert.equal(text.includes("Live updates"), false);
    assert.ok(panel?.querySelector(".health-error"));
    rendered.unmount();
  });

  test("degraded_health_state_is_neutral_and_distinct_from_index_issue", () => {
    const degraded = healthView(
      sampleHealth({ ...CLEAN_HEALTH, issues: [watcherIssue()] }),
    );
    assert.equal(degraded.state, "degraded");
    assert.equal(degraded.stateKey, "folders.health.state.degraded");
    assert.equal(degraded.hasRecordedError, false);
    assert.equal(degraded.indexIssue, null);

    const { rendered, panel, text } = renderHealthCard(
      sampleHealth({ ...CLEAN_HEALTH, issues: [watcherIssue()] }),
    );
    const state = panel?.querySelector(".health-state");
    assert.equal(state?.textContent, "Live updates limited");
    assert.equal(state?.classList.contains("busy"), false, "neutral styling");
    assert.equal(panel?.querySelector(".health-error"), null);
    assert.ok(text.includes("Live updates are unavailable"));
    rendered.unmount();

    // An indexing issue alongside wins the state; the watcher copy stays.
    const both = healthView(
      sampleHealth({
        ...CLEAN_HEALTH,
        issues: [watcherIssue(), sampleHealthIssue()],
      }),
    );
    assert.equal(both.state, "idle");
    assert.equal(both.hasRecordedError, true);
    assert.equal(both.watcherIssues.length, 1);
  });

  test("health_issue_body_names_the_recovery_action", () => {
    const en = catalog("en");
    const pt = catalog("pt");
    for (const key of [
      "folders.health.watcherIssue.partial.body",
      "folders.health.watcherIssue.unavailable.body",
      "folders.health.watcherIssue.limit.body",
    ]) {
      assert.match(String(en[key]), /Retry/, key);
      assert.match(String(pt[key]), /Tentar novamente/, key);
    }
    assert.match(
      String(en["folders.health.watcherIssue.internal.body"]),
      /retries by itself/,
    );
    assert.match(String(en["folders.health.indexIssue.failed"]), /Reindex/);
    assert.match(String(pt["folders.health.indexIssue.failed"]), /Reindexar/);
    assert.match(
      String(en["folders.health.indexIssue.storeFailed"]),
      /Reindex/,
    );
    assert.match(
      String(en["folders.health.indexIssue.completedWithErrors"]),
      /index details/,
    );
    // The automatic retry time is shown when the engine reports one.
    const { rendered, text } = renderHealthCard(
      sampleHealth({ ...CLEAN_HEALTH, issues: [watcherIssue()] }),
    );
    assert.ok(text.includes("Next automatic retry:"), text);
    rendered.unmount();
  });

  test("health_issue_clears_after_recovery", () => {
    const before = healthView(
      sampleHealth({ ...CLEAN_HEALTH, issues: [watcherIssue()] }),
    );
    assert.equal(before.watcherIssues.length, 1);
    const after = healthView(sampleHealth({ ...CLEAN_HEALTH, issues: [] }));
    assert.equal(after.watcherIssues.length, 0);
    assert.equal(after.state, "idle");
    const { rendered, panel } = renderHealthCard(
      sampleHealth({ ...CLEAN_HEALTH, issues: [] }),
    );
    assert.equal(panel?.querySelector(".health-watcher-issue"), null);
    assert.equal(panel?.querySelector(".health-error"), null);
    rendered.unmount();
  });

  test("raw_engine_error_is_not_rendered", () => {
    // An older or hostile payload: legacy string fields and an issue with an
    // unknown kind and an extra message never become copy.
    const health = {
      ...sampleHealth(CLEAN_HEALTH),
      last_error: "raw engine error text",
      last_message: "raw engine message",
      details: ["raw detail"],
      issues: [
        { ...watcherIssue(), message: "raw issue message" },
        watcherIssue({ kind: "not_a_kind" as HealthIssue["kind"] }),
      ],
    } as IndexHealth;
    const view = healthView(health);
    assert.equal(view.watcherIssues.length, 1);
    const { rendered, text } = renderHealthCard(health);
    for (const leaked of [
      "raw engine error text",
      "raw engine message",
      "raw detail",
      "raw issue message",
      "not_a_kind",
      "Users",
      "example",
    ]) {
      assert.equal(text.includes(leaked), false, `no ${leaked}`);
      assert.equal(
        JSON.stringify(view.watcherIssues).includes(leaked),
        false,
        `no ${leaked}`,
      );
    }
    // The diagnostics summaries keep only names and counts, no message.
    assert.equal(JSON.stringify(view.issues).includes("raw issue"), false);
    assert.equal(JSON.stringify(view.issues).includes("Users"), false);
    rendered.unmount();
  });

  test("diagnostics_lists_typed_issues", () => {
    const rows = healthIssueRows(
      healthView(
        sampleHealth({
          ...CLEAN_HEALTH,
          issues: [
            sampleHealthIssue({ kind: "store_failed", last_at_unix_s: 10 }),
            watcherIssue({ kind: "resource_limit", last_at_unix_s: 20 }),
            sampleHealthIssue({
              kind: "mystery" as HealthIssue["kind"],
              last_at_unix_s: 5,
            }),
          ],
        }),
      ),
    );
    assert.deepEqual(
      rows.map((row) => [row.label, row.folder]),
      [
        ["settings.diagnostics.issueKind.resourceLimit", "Alpha"],
        ["settings.diagnostics.issueKind.storeFailed", null],
        ["settings.diagnostics.issueKind.unknown", null],
      ],
    );
    assert.equal(rows[0].occurrences, 2);
    assert.equal(rows[0].lastAt, 20);
  });

  test("retry_action_restarts_watching", async () => {
    const retried: string[] = [];
    const { rendered } = renderHealthCard(
      sampleHealth({
        ...CLEAN_HEALTH,
        issues: [watcherIssue({ kind: "partial", retry_at_unix_s: null })],
      }),
      "en",
      (id) => retried.push(id),
    );
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    assert.deepEqual(retried, ["root-1"]);
    rendered.unmount();

    // The controller turns Retry into `set_root_watching(id, true)`.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await act(async () => {
      await controller.start();
      await controller.retryWatching("root-1");
    });
    assert.deepEqual(fake.lastCall("set_root_watching")?.args, {
      id: "root-1",
      enabled: true,
    });
    controller.stop();
  });

  test("health_issue_keys_exist_in_en_and_pt", () => {
    const en = catalog("en");
    const pt = catalog("pt");
    for (const key of [
      "folders.health.state.degraded",
      "folders.health.watcherIssue.partial.title",
      "folders.health.watcherIssue.partial.body",
      "folders.health.watcherIssue.unavailable.title",
      "folders.health.watcherIssue.unavailable.body",
      "folders.health.watcherIssue.limit.title",
      "folders.health.watcherIssue.limit.body",
      "folders.health.watcherIssue.internal.body",
      "folders.health.watcherIssue.allFolders",
      "folders.health.watcherIssue.retry",
      "folders.health.watcherIssue.retryAt",
      "folders.health.indexIssue.failed",
      "folders.health.indexIssue.completedWithErrors",
      "folders.health.indexIssue.storeFailed",
      "status.liveUpdatesLimited",
      "status.liveUpdatesOff",
      "settings.diagnostics.healthIssuesTitle",
      "settings.diagnostics.healthIssuesNote",
      "settings.diagnostics.issueKind.partial",
      "settings.diagnostics.issueKind.unavailable",
      "settings.diagnostics.issueKind.resourceLimit",
      "settings.diagnostics.issueKind.internal",
      "settings.diagnostics.issueKind.indexFailed",
      "settings.diagnostics.issueKind.indexCompletedWithErrors",
      "settings.diagnostics.issueKind.storeFailed",
      "settings.diagnostics.issueKind.unknown",
      "settings.diagnostics.issueAllFolders",
      "settings.diagnostics.issueOccurrences",
    ]) {
      assert.ok(Object.hasOwn(en, key), `en has ${key}`);
      assert.ok(Object.hasOwn(pt, key), `pt has ${key}`);
    }
    // The old "last indexing run reported an error" copy is gone.
    assert.equal(Object.hasOwn(en, "folders.health.lastError"), false);
  });

  test("extraction_issues_are_left_out_while_counting", () => {
    // SPEC-0014-R36: the counts say nothing until every file is counted.
    const view = healthView(
      sampleHealth(),
      partialStatus().coverage.map((entry) => ({ ...entry, counting: true })),
    );
    assert.equal(view.extractionIssues, 0);
    assert.equal(view.partialFiles, 0);
    assert.deepEqual(view.partialReasons, []);
    assert.deepEqual(view.skippedReasons, []);
  });

  test("extraction_issue_count_uses_coverage_not_details", () => {
    const withDetails = {
      ...sampleHealth(),
      details: ["a", "b", "c", "d", "e"],
    } as IndexHealth;
    const view = healthView(withDetails, partialStatus().coverage);
    // files_truncated 3 + files_skipped 0; the legacy details are ignored.
    assert.equal(view.extractionIssues, 3);
    const skipped = healthView(sampleHealth(), [
      {
        ...partialStatus().coverage[0],
        files_truncated: 2,
        files_skipped: 7,
      },
    ]);
    assert.equal(skipped.extractionIssues, 9);
    assert.equal(healthView(withDetails).extractionIssues, 0);
  });
});
