// SPEC-0014-R93–R97 (WP-7.14): the readable provider-diagnostics view model.
// Measurements are grouped by model and variant with providers side by side,
// "In use" wins over a stale refusal, "Chosen for" follows the latest choice
// per model and workload, energy is stated once when nowhere measured, and
// query latency reads in milliseconds. Engine values and message keys only.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import type {
  ProviderEvent,
  ProviderId,
  Workload,
  WorkloadMeasurement,
} from "../../src/api/types.ts";
import {
  diagnosticsView,
  energyKey,
  latencyKey,
  latencyMs,
} from "../../src/settings/diagnostics.ts";
import { CPU, diagnostics, measurement } from "./settings-fixtures.ts";

const WEBGPU: ProviderId = {
  kind: "webgpu",
  supplier: "native",
  device_index: 0,
};

function measured(overrides: Partial<WorkloadMeasurement>): ProviderEvent {
  return {
    provider_measured: {
      measurement: measurement({
        energy: { microjoules_per_item: null },
        ...overrides,
      }),
    },
  };
}

function query(
  provider: ProviderId,
  us: number,
  overrides: Partial<WorkloadMeasurement> = {},
): ProviderEvent {
  return measured({
    provider,
    workload: "query",
    metric: { query_latency: { p50_us: us, p95_us: us } },
    ...overrides,
  });
}

function indexing(
  provider: ProviderId,
  rate: number,
  overrides: Partial<WorkloadMeasurement> = {},
): ProviderEvent {
  return measured({
    provider,
    workload: "indexing",
    metric: { indexing_throughput: { items_per_second: rate } },
    ...overrides,
  });
}

function selected(
  provider: ProviderId,
  workload: Workload,
  model_id = "bekko-a8m",
  revision = "r1",
  component = "text",
): ProviderEvent {
  return {
    provider_selected: { model_id, revision, component, workload, provider },
  };
}

function refused(provider: ProviderId): ProviderEvent {
  return { provider_refused: { provider, reason: "not_faster_than_cpu" } };
}

const EMBEDDER = { model_revision: "r1", variant_id: "text-mixed" };
const RERANKER = { model_revision: "rr7", variant_id: "rerank-q8" };

describe("measured speed groups (SPEC-0014 R93, R94)", () => {
  test("measurements_are_grouped_by_model_and_variant", () => {
    const view = diagnosticsView(
      diagnostics([
        indexing(CPU, 968.7, EMBEDDER),
        query(CPU, 874, EMBEDDER),
        query(WEBGPU, 3238, EMBEDDER),
        indexing(WEBGPU, 2495.5, EMBEDDER),
        query(CPU, 17250, RERANKER),
        query(WEBGPU, 8343, RERANKER),
      ]),
    );
    assert.equal(view.speed.length, 2, "one group per model and variant");
    const [embedder, reranker] = view.speed;
    assert.deepEqual(
      embedder.lines.map((line) => line.workload),
      ["query", "indexing"],
      "Query first, then Indexing",
    );
    assert.deepEqual(
      reranker.lines.map((line) => line.workload),
      ["query"],
      "a workload with no record has no line",
    );
    assert.equal(embedder.lines[0].label, "settings.provider.workload.query");
    assert.equal(
      embedder.lines[1].label,
      "settings.provider.workload.indexing",
    );
  });

  test("newer_measurement_replaces_older_for_the_same_tuple", () => {
    const view = diagnosticsView(
      diagnostics([
        query(CPU, 900, { ...EMBEDDER, measured_at_unix_s: 100 }),
        query(CPU, 874, { ...EMBEDDER, measured_at_unix_s: 200 }),
        query(CPU, 999, { ...EMBEDDER, measured_at_unix_s: 150 }),
        query(WEBGPU, 4000, { ...EMBEDDER, measured_at_unix_s: 300 }),
        // A tie goes to the later event.
        query(WEBGPU, 3238, { ...EMBEDDER, measured_at_unix_s: 300 }),
      ]),
    );
    assert.equal(view.speed.length, 1);
    assert.equal(
      view.speed[0].lines.length,
      1,
      "a repeat replaces, never adds",
    );
    const cells = view.speed[0].lines[0].cells;
    assert.deepEqual(cells[0]?.latency, { p50_us: 874, p95_us: 874 });
    assert.deepEqual(cells[1]?.latency, { p50_us: 3238, p95_us: 3238 });
  });

  test("speed_group_is_labelled_with_engine_identifiers", () => {
    const view = diagnosticsView(
      diagnostics([
        query(CPU, 874, EMBEDDER),
        query(CPU, 17250, RERANKER),
        selected(CPU, "query", "bekko-a8m", "r1", "text"),
      ]),
    );
    assert.equal(
      view.speed[0].model,
      "bekko-a8m · text-mixed",
      "a selection with the same revision names the model",
    );
    assert.equal(
      view.speed[1].model,
      "rr7 · rerank-q8",
      "without a selection the revision stands in, never a guess",
    );
  });

  test("cpu_and_gpu_measurements_sit_side_by_side_per_workload", () => {
    const view = diagnosticsView({
      schema_version: 1,
      events: [query(WEBGPU, 3238, EMBEDDER), query(CPU, 874, EMBEDDER)],
      providers: [
        { id: CPU, state: "loaded", driver_version: null, library_bytes: 0 },
        {
          id: WEBGPU,
          state: "loaded",
          driver_version: null,
          library_bytes: 13,
        },
      ],
    });
    assert.deepEqual(
      view.speedProviders,
      ["cpu/native/0", "webgpu/native/0"],
      "columns follow the provider list, not event order",
    );
    const cells = view.speed[0].lines[0].cells;
    assert.equal(cells[0]?.provider, "cpu/native/0");
    assert.deepEqual(cells[0]?.latency, { p50_us: 874, p95_us: 874 });
    assert.equal(cells[1]?.provider, "webgpu/native/0");
    assert.deepEqual(cells[1]?.latency, { p50_us: 3238, p95_us: 3238 });
  });

  test("missing_measurement_is_stated_not_estimated", () => {
    const view = diagnosticsView(
      diagnostics([
        query(CPU, 874, EMBEDDER),
        indexing(WEBGPU, 2495.5, EMBEDDER),
        query(CPU, 17250, RERANKER),
      ]),
    );
    const [embedder, reranker] = view.speed;
    assert.deepEqual(view.speedProviders, ["cpu/native/0", "webgpu/native/0"]);
    assert.equal(embedder.lines[0].cells[1], null, "no WebGPU query record");
    assert.equal(embedder.lines[1].cells[0], null, "no CPU indexing record");
    assert.equal(
      reranker.lines[0].cells[1],
      null,
      "another model's WebGPU record never fills the cell",
    );
  });

  test("speed_view_computes_no_ratio_or_winner", () => {
    const view = diagnosticsView(
      diagnostics([query(CPU, 874, EMBEDDER), query(WEBGPU, 3238, EMBEDDER)]),
    );
    for (const cell of view.speed[0].lines[0].cells) {
      assert.ok(cell !== null);
      assert.deepEqual(
        Object.keys(cell).sort(),
        ["energy", "latency", "provider", "throughput"],
        "a cell carries engine values only",
      );
    }
  });
});

describe("provider state and choices (SPEC-0014 R95)", () => {
  test("provider_in_use_shows_in_use_over_a_refusal", () => {
    const view = diagnosticsView(
      diagnostics([
        query(WEBGPU, 3238, EMBEDDER),
        refused(WEBGPU),
        selected(WEBGPU, "query"),
        refused(WEBGPU),
      ]),
    );
    const row = view.rows.find(
      (candidate) => candidate.id === "webgpu/native/0",
    );
    assert.ok(row);
    assert.equal(row.inUse, true);
    assert.equal(row.state, "settings.provider.state.inUse");
    assert.deepEqual(
      row.refusals,
      [
        {
          scope: null,
          workload: null,
          reason: "settings.provider.refusal.notFasterThanCpu",
        },
      ],
      "the refusal stays visible in the list (R100)",
    );
  });

  test("refusal_without_a_current_choice_stays_the_state", () => {
    const view = diagnosticsView(
      diagnostics([
        selected(WEBGPU, "query"),
        selected(CPU, "query"),
        refused(WEBGPU),
      ]),
    );
    const gpu = view.rows.find(
      (candidate) => candidate.id === "webgpu/native/0",
    );
    assert.ok(gpu);
    assert.equal(gpu.inUse, false, "a later choice of CPU replaced it");
    assert.equal(gpu.state, "settings.provider.refusal.notFasterThanCpu");
    assert.equal(gpu.refusals.length, 1, "the pill and the list (R100)");
    assert.deepEqual(gpu.chosenFor, []);
  });

  test("chosen_for_follows_the_latest_selection_per_model_and_workload", () => {
    const view = diagnosticsView(
      diagnostics([
        selected(CPU, "query", "bekko-a8m", "r1", "text"),
        selected(CPU, "indexing", "bekko-a8m", "r1", "text"),
        selected(WEBGPU, "query", "bekko-a8m", "r1", "text"),
        selected(WEBGPU, "indexing", "bekko-a8m", "r1", "text"),
        selected(CPU, "query", "rerank", "rr7", "reranker"),
      ]),
    );
    const cpu = view.rows.find((candidate) => candidate.id === "cpu/native/0");
    const gpu = view.rows.find(
      (candidate) => candidate.id === "webgpu/native/0",
    );
    assert.deepEqual(cpu?.chosenFor, ["query"], "only the reranker's query");
    assert.deepEqual(gpu?.chosenFor, ["query", "indexing"]);
    assert.equal(cpu?.inUse, true);
    assert.deepEqual(view.chosen, [
      {
        model: "bekko-a8m · text",
        workload: "query",
        provider: "webgpu/native/0",
      },
      {
        model: "bekko-a8m · text",
        workload: "indexing",
        provider: "webgpu/native/0",
      },
      {
        model: "rerank · reranker",
        workload: "query",
        provider: "cpu/native/0",
      },
    ]);
  });
});

describe("several choices (SPEC-0014 R95)", () => {
  test("several_providers_can_be_in_use_at_once", () => {
    const view = diagnosticsView(
      diagnostics([
        selected(CPU, "query", "bekko-a8m", "r1", "text"),
        selected(WEBGPU, "query", "rerank", "rr7", "reranker"),
      ]),
    );
    const inUse = view.rows.filter((row) => row.inUse).map((row) => row.id);
    assert.deepEqual(inUse.sort(), ["cpu/native/0", "webgpu/native/0"]);
  });
});

describe("energy and units (SPEC-0014 R96, R97)", () => {
  test("energy_unavailable_everywhere_is_stated_once", () => {
    const view = diagnosticsView(
      diagnostics([query(CPU, 874, EMBEDDER), indexing(CPU, 968.7, EMBEDDER)]),
    );
    assert.equal(view.energyMeasured, false, "the section states it once");
  });

  test("energy_sample_is_shown_with_its_subject", () => {
    const view = diagnosticsView(
      diagnostics([
        query(CPU, 874, { ...EMBEDDER, energy: { microjoules_per_item: 12 } }),
        query(WEBGPU, 3238, EMBEDDER),
      ]),
    );
    assert.equal(view.energyMeasured, true);
    const [cpu, gpu] = view.speed[0].lines[0].cells;
    assert.ok(cpu && gpu);
    assert.equal(cpu.energy, 12);
    assert.equal(energyKey(cpu), "settings.provider.energy");
    assert.equal(gpu.energy, null);
    assert.equal(
      energyKey(gpu),
      "settings.provider.energyUnavailable",
      "an absent sample names its subject, never a bare 'Not measured'",
    );
  });

  test("query_latency_is_shown_in_milliseconds", () => {
    assert.equal(latencyMs(874), 0.874);
    assert.equal(latencyMs(17250), 17.25);
    assert.equal(
      latencyKey({ p50_us: 874, p95_us: 2400 }),
      "settings.provider.latencyMs",
    );
  });

  test("equal_p50_and_p95_show_one_value", () => {
    assert.equal(
      latencyKey({ p50_us: 3238, p95_us: 3238 }),
      "settings.provider.latencySingle",
    );
  });
});
