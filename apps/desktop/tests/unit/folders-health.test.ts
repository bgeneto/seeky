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
import { healthView, progressView } from "../../src/indexing/status.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import {
  sampleCapabilities,
  sampleHealth,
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
      "folders.health.partialReasons",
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

  test("partial_health_reasons_are_localized", () => {
    // The Folders health panel renders the count and each reason in the
    // active locale, never the raw engine label (ADR-0058 decision 9).
    const view = foldersView({
      roots: [],
      coverage: [],
      index: partialStatus(),
      health: sampleHealth({ last_indexed_at: 1_700_000_123 }),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    const expected: Array<[CatalogLocale, string[]]> = [
      [
        "en",
        [
          "Partially indexed: 3",
          "the character limit was reached (2 files)",
          "the memory budget was reached (1 file)",
        ],
      ],
      [
        "pt",
        [
          "Parcialmente indexados: 3",
          "o limite de caracteres foi atingido (2 arquivos)",
          "o limite de memória foi atingido (1 arquivo)",
        ],
      ],
    ];
    for (const [locale, fragments] of expected) {
      const rendered = renderLocalized(
        createElement(FoldersScreen, {
          view,
          busy: false,
          onAdd: () => undefined,
          onRemove: () => undefined,
          onToggleWatch: () => undefined,
          onReindexRoot: () => undefined,
          onReindexAll: () => undefined,
          onCancel: () => undefined,
          onPause: () => undefined,
          onResume: () => undefined,
          onFullSpeed: () => undefined,
        }),
        locale,
      );
      const text =
        rendered.container.querySelector(".health-panel")?.textContent ?? "";
      for (const fragment of fragments) {
        assert.ok(text.includes(fragment), `${locale}: ${fragment}`);
      }
      rendered.unmount();
    }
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

  test("skipped_health_reasons_are_localized", () => {
    // The Folders health panel names the reason and the file count, never the
    // raw `job_error_kind` token (SPEC-0008-R26, R29).
    const view = foldersView({
      roots: [],
      coverage: [],
      index: sampleIndexStatus({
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
      }),
      health: sampleHealth({ last_indexed_at: 1_700_000_123 }),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    const expected: Array<[CatalogLocale, string[]]> = [
      [
        "en",
        [
          "Not indexed: 132 files",
          "the file is encrypted (114 files)",
          "no text was found (11 files)",
          "an image-only file has no text layer and OCR did not run (7 files)",
        ],
      ],
      [
        "pt",
        [
          "Não indexados: 132 arquivos",
          "o arquivo está criptografado (114 arquivos)",
          "nenhum texto foi encontrado (11 arquivos)",
          "arquivo somente de imagem sem camada de texto e o OCR não foi executado (7 arquivos)",
        ],
      ],
    ];
    for (const [locale, fragments] of expected) {
      const rendered = renderLocalized(
        createElement(FoldersScreen, {
          view,
          busy: false,
          onAdd: () => undefined,
          onRemove: () => undefined,
          onToggleWatch: () => undefined,
          onReindexRoot: () => undefined,
          onReindexAll: () => undefined,
          onCancel: () => undefined,
          onPause: () => undefined,
          onResume: () => undefined,
          onFullSpeed: () => undefined,
        }),
        locale,
      );
      const text =
        rendered.container.querySelector(".health-panel")?.textContent ?? "";
      for (const fragment of fragments) {
        assert.ok(text.includes(fragment), `${locale}: ${fragment}`);
      }
      rendered.unmount();
    }
  });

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
