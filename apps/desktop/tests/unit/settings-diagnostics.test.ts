// SPEC-0014-R42, R43, R44, R48: the provider-diagnostics view model and the
// settings controller. The rows carry engine values and message keys only;
// the controller performs every read and follows both push channels.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { createDesktopApi } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { defaultStatus, fakeDesktopTransport } from "./desktop-fixtures.ts";
import { createSettingsController } from "../../src/settings/controller.ts";
import {
  PROVIDER_REFUSALS,
  PROVIDER_STATES,
  diagnosticRows,
  diagnosticsSupported,
  diagnosticsView,
  energyKey,
  indexHealthRows,
  mergeProviderDiagnostics,
  providerStateKey,
  refusalKey,
  snapshotRows,
  truncatedPath,
} from "../../src/settings/diagnostics.ts";
import { settingsStatusRows } from "../../src/settings/status.ts";
import { healthView } from "../../src/indexing/status.ts";
import { sampleHealth, sampleIndexStatus } from "./folders-fixtures.ts";
import {
  CPU,
  diagnostics,
  gpuOffer,
  measuredIndexing,
  measuredQuery,
  refusedNpu,
} from "./settings-fixtures.ts";

async function flush(): Promise<void> {
  for (let step = 0; step < 12; step += 1) await Promise.resolve();
}

describe("provider diagnostics rows (SPEC-0014 R43)", () => {
  test("provider_state_and_refusals_are_localized", () => {
    for (const state of PROVIDER_STATES) {
      const key = providerStateKey(state);
      assert.equal(typeof (en as Record<string, unknown>)[key], "string");
      assert.notEqual((en as Record<string, string>)[key].trim(), "");
      assert.equal(typeof (pt as Record<string, unknown>)[key], "string");
      assert.notEqual((pt as Record<string, string>)[key].trim(), "");
    }
    for (const reason of PROVIDER_REFUSALS) {
      const key = refusalKey(reason);
      assert.equal(typeof (en as Record<string, unknown>)[key], "string");
      assert.equal(typeof (pt as Record<string, unknown>)[key], "string");
      // The closed enum list drives the keys: no variant can ship untranslated.
      assert.equal(providerStateKey({ refused: reason }), key);
    }
  });

  test("measurement_shows_p95_and_throughput_per_workload", () => {
    const view = diagnosticsView(
      diagnostics([measuredQuery, measuredIndexing]),
    );
    assert.equal(view.rows.length, 1);
    assert.equal(view.rows[0].id, "cpu/native/0");
    assert.equal(view.rows[0].driver, "24.1");
    assert.deepEqual(view.speedProviders, ["cpu/native/0"]);
    assert.equal(view.speed.length, 1);
    const lines = view.speed[0].lines;
    assert.deepEqual(
      lines.map((line) => line.workload),
      ["query", "indexing"],
      "measurements are ordered per workload",
    );
    assert.equal(lines[0].label, "settings.provider.workload.query");
    assert.deepEqual(lines[0].cells[0]?.latency, {
      p50_us: 1200,
      p95_us: 2400,
    });
    assert.equal(lines[0].cells[0]?.throughput, null);
    assert.equal(lines[1].label, "settings.provider.workload.indexing");
    assert.equal(lines[1].cells[0]?.throughput, 42.5);
    assert.equal(lines[1].cells[0]?.latency, null);
    // The chosen provider per workload is engine data, not a derived ranking.
    const chosen = diagnosticsView(
      diagnostics([
        measuredQuery,
        {
          provider_selected: {
            model_id: "fake-embedder",
            revision: "r1",
            component: "embedder",
            workload: "query",
            provider: CPU,
          },
        },
      ]),
    );
    assert.deepEqual(chosen.chosen, [
      {
        model: "fake-embedder · embedder",
        workload: "query",
        provider: "cpu/native/0",
      },
    ]);
  });

  test("unavailable_energy_is_stated_not_estimated", () => {
    const view = diagnosticsView(diagnostics([measuredIndexing]));
    const cell = view.speed[0].lines[0].cells[0];
    assert.ok(cell);
    assert.equal(cell.energy, null, "no counter means no number");
    assert.equal(
      energyKey(cell),
      "settings.provider.energyUnavailable",
      "the UI states that it was not measured",
    );
    assert.equal(view.energyMeasured, false);
    assert.equal(cell.throughput, 42.5, "the measured metric is unchanged");
  });

  test("refusals_are_explanations_not_errors", () => {
    const rows = diagnosticRows(diagnostics([refusedNpu]));
    assert.equal(rows[0].state, "settings.provider.refusal.notFasterThanCpu");
    assert.equal(rows[0].refusal, "settings.provider.refusal.notFasterThanCpu");
    assert.equal(rows[0].inUse, false);
  });

  test("diagnostics_schema_unknown_hides_detail", async () => {
    const fake = fakeDesktopTransport({
      providerDiagnostics: { schema_version: 3, events: [measuredQuery] },
    });
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await flush();
    assert.equal(controller.getState().diagnosticsUnsupported, true);
    assert.equal(
      diagnosticsSupported(controller.getState().diagnostics),
      false,
      "an unknown schema is not interpreted",
    );
    controller.stop();
  });
});

describe("settings controller (SPEC-0014 R42, R43)", () => {
  test("diagnostics_start_from_the_command_and_follow_the_channel", async () => {
    const fake = fakeDesktopTransport({
      providerDiagnostics: diagnostics([refusedNpu]),
    });
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await flush();
    assert.equal(
      fake.commands().filter((name) => name === "get_provider_diagnostics")
        .length,
      1,
      "the initial state is the command read",
    );
    assert.equal(controller.getState().diagnostics?.events.length, 1);

    fake.emitProviderDiagnostics(diagnostics([measuredQuery]));
    assert.equal(
      controller.getState().diagnostics?.events.length,
      2,
      "a channel envelope is merged into the retained stream",
    );
    assert.equal(controller.getState().diagnostics?.events[1], measuredQuery);
    controller.stop();
  });

  test("config_snapshot_is_read_through_the_command", async () => {
    const fake = fakeDesktopTransport();
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await flush();
    assert.equal(
      fake.commands().includes("config_snapshot"),
      false,
      "the snapshot is not read on startup (R42)",
    );
    await controller.openDiagnostics();
    assert.equal(
      fake.commands().filter((name) => name === "config_snapshot").length,
      1,
      "opening the disclosure reads it through the command",
    );
    assert.equal(controller.getState().snapshot?.sha256, "a".repeat(64));
    await controller.openDiagnostics();
    assert.equal(
      fake.commands().filter((name) => name === "config_snapshot").length,
      1,
      "a second open reuses the value already read",
    );
    controller.stop();
  });

  test("gpu_tier_offer_is_shown_once_per_session", async () => {
    const fake = fakeDesktopTransport({
      providerDiagnostics: diagnostics([gpuOffer]),
    });
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await flush();
    assert.equal(controller.getState().offer?.kind, "vitisai");

    fake.emitProviderDiagnostics(
      diagnostics([
        { gpu_tier_offered: { provider: { ...CPU, kind: "openvino" } } },
      ]),
    );
    assert.equal(
      controller.getState().offer?.kind,
      "vitisai",
      "a second offer never replaces the one offer of the session",
    );

    controller.dismissGpuOffer();
    assert.equal(controller.getState().offer, null);
    fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    assert.equal(
      controller.getState().offer,
      null,
      "a dismissed offer is not raised again in the same session",
    );
    controller.stop();
  });

  test("provider_list_shows_state_driver_and_library_bytes", () => {
    // SPEC-0014-R43: state, driver version, and library bytes come from the list.
    const rows = diagnosticRows({
      schema_version: 1,
      events: [],
      providers: [
        {
          id: CPU,
          state: "loaded",
          driver_version: "32.0.15",
          library_bytes: 4096,
        },
      ],
    });
    assert.equal(rows.length, 1);
    assert.equal(rows[0].state, "settings.provider.state.loaded");
    assert.equal(rows[0].driver, "32.0.15");
    assert.equal(rows[0].libraryBytes, 4096);
  });

  test("diagnostics_merge_keeps_the_provider_list", () => {
    const current = diagnostics([measuredQuery]);
    current.providers = [
      {
        id: CPU,
        state: "loaded",
        driver_version: "32.0.15",
        library_bytes: 4096,
      },
    ];
    const merged = mergeProviderDiagnostics(current, diagnostics([refusedNpu]));
    assert.equal(merged.providers?.length, 1);
    assert.equal(merged.providers?.[0].library_bytes, 4096);
    assert.equal(merged.events.length, 2);
  });

  test("diagnostics_merge_does_not_list_an_event_twice", () => {
    const first = diagnostics([refusedNpu]);
    const merged = mergeProviderDiagnostics(
      first,
      diagnostics([refusedNpu, measuredQuery]),
    );
    assert.equal(merged.events.length, 2);
  });
});

describe("settings status and paths (SPEC-0014 R42, R48)", () => {
  test("settings_status_uses_the_shared_view_model", () => {
    const status = defaultStatus({
      counts: { documents: 7, chunks: 11, roots: 2, embeddings: 13 },
    });
    const rows = settingsStatusRows(status);
    assert.deepEqual(
      rows.map((row) => row.value),
      [7, 11, 13, 2],
      "the counts are the engine's, in one place, with no recomputation",
    );
    assert.equal(rows[0].label, "settings.index.documents");
    assert.equal(rows[3].label, "settings.index.roots");
  });

  test("diagnostic_paths_are_truncated_by_default", () => {
    const windows = "C:\\Users\\ana\\AppData\\Local\\seeky\\models\\bge";
    const posix = "/home/ana/.local/share/seeky/models/bge";
    assert.equal(truncatedPath(windows), "bge");
    assert.equal(truncatedPath(posix), "bge");
    assert.notEqual(truncatedPath(windows), windows);
    assert.notEqual(truncatedPath(posix), posix);
  });

  test("snapshot_rows_are_engine_fields_only", async () => {
    const fake = fakeDesktopTransport();
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    await controller.openDiagnostics();
    const rows = snapshotRows(controller.getState().snapshot);
    const values = rows.map((row) => String(row.value));
    assert.ok(values.includes("fake-embedder"));
    assert.ok(values.includes("b".repeat(64)), "the engine's ranking hash");
    assert.ok(values.includes("a".repeat(64)), "the engine's snapshot hash");
    controller.stop();
  });
});

describe("index health details rows (SPEC-0014 R36)", () => {
  test("reason_rows_are_grouped_and_localized", () => {
    const view = healthView(
      sampleHealth(),
      sampleIndexStatus({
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
      }).coverage,
    );
    const rows = indexHealthRows(view);
    assert.deepEqual(rows, [
      { label: "folders.health.partial", files: 3, nested: false },
      {
        label: "settings.diagnostics.reason.charBudget",
        files: 2,
        nested: true,
      },
      {
        label: "settings.diagnostics.reason.memoryBudget",
        files: 1,
        nested: true,
      },
      {
        label: "settings.diagnostics.indexHealthNotIndexed",
        files: 132,
        nested: false,
      },
      {
        label: "settings.diagnostics.reason.encrypted",
        files: 114,
        nested: true,
      },
      {
        label: "settings.diagnostics.reason.empty",
        files: 11,
        nested: true,
      },
      {
        label: "settings.diagnostics.reason.imageOnly",
        files: 7,
        nested: true,
      },
    ]);
    for (const row of rows) {
      assert.equal(typeof (en as Record<string, unknown>)[row.label], "string");
      assert.equal(typeof (pt as Record<string, unknown>)[row.label], "string");
    }
    assert.deepEqual(indexHealthRows(healthView(null)), []);
  });

  test("unknown_reason_uses_the_generic_label", () => {
    const view = healthView(
      sampleHealth(),
      sampleIndexStatus({
        coverage: [
          {
            channel: "text",
            generation: 7,
            active: true,
            files_total: 2,
            files_complete: 0,
            files_partial: 2,
            files_truncated: 2,
            truncated_reasons: [{ reason: "future_reason", files: 2 }],
            files_skipped: 0,
            skipped_reasons: [],
            passages_total: 0,
            passages_embedded: 0,
          },
        ],
      }).coverage,
    );
    assert.deepEqual(indexHealthRows(view), [
      { label: "folders.health.partial", files: 2, nested: false },
      {
        label: "settings.diagnostics.reason.unknown",
        files: 2,
        nested: true,
      },
    ]);
  });
});
