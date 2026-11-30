// Literal SPEC-0012/SPEC-0002 payloads for the WP-7.6 tests (SPEC-0014
// §6.1). No test starts an engine, opens a window, or stubs a Tauri global.
import type {
  ProviderDiagnostics,
  ProviderEvent,
  ProviderId,
  WorkloadMeasurement,
} from "../../src/api/types.ts";

export const CPU: ProviderId = {
  kind: "cpu",
  supplier: "native",
  device_index: 0,
};

export const NPU: ProviderId = {
  kind: "openvino",
  supplier: "native",
  device_index: 0,
};

export const GPU: ProviderId = {
  kind: "vitisai",
  supplier: "native",
  device_index: 0,
};

export function diagnostics(events: ProviderEvent[] = []): ProviderDiagnostics {
  return { schema_version: 1, events };
}

export function measurement(
  overrides: Partial<WorkloadMeasurement> = {},
): WorkloadMeasurement {
  return {
    schema_version: 1,
    provider: CPU,
    workload: "query",
    model_revision: "r1",
    variant_id: "q8",
    ort_version: "1.22.0",
    device_fingerprint: "cpu-generic",
    driver_version: null,
    metric: { query_latency: { p50_us: 1200, p95_us: 2400 } },
    peak_rss_bytes: null,
    energy: { microjoules_per_item: 12 },
    measured_at_unix_s: 1_700_000_000,
    ...overrides,
  };
}

export const refusedNpu: ProviderEvent = {
  provider_refused: {
    provider: NPU,
    reason: "not_faster_than_cpu",
  },
};

export const measuredQuery: ProviderEvent = {
  provider_measured: {
    measurement: measurement({
      provider: CPU,
      workload: "query",
      driver_version: "24.1",
      energy: { microjoules_per_item: 12 },
    }),
  },
};

export const measuredIndexing: ProviderEvent = {
  provider_measured: {
    measurement: measurement({
      provider: CPU,
      workload: "indexing",
      metric: { indexing_throughput: { items_per_second: 42.5 } },
      energy: { microjoules_per_item: null },
      measured_at_unix_s: 1_700_000_100,
    }),
  },
};

export const selectedQuery: ProviderEvent = {
  provider_selected: {
    model_id: "fake-embedder",
    revision: "r1",
    component: "embedder",
    workload: "query",
    provider: CPU,
  },
};

export const gpuOffer: ProviderEvent = {
  gpu_tier_offered: { provider: GPU },
};
