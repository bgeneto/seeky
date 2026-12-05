// The provider-policy options (SPEC-0014-R42, R43, §5.11.2):
// `Auto`, `CPU`, and `WebGPU` when the engine reports it as available.
// A change is dispatched as an intent; the app calls the v1 `probe_backend`
// boundary, which selects the policy and probes it, so the next session uses
// it without a restart (SPEC-0012-R12). The options are stable wire names and
// catalog keys, not engine text.
//
// 1.0 offers no NPU option (ADR-0038 decision 1: it is not selected, shipped,
// or downloaded, and a control that does nothing is not shown, ADR-0012). The
// engine still parses an explicit `npu` request and refuses it with a typed
// error (SPEC-0012-R8, §5.9), so `npu` stays a wire value `selectedPolicy`
// can report; it is simply never offered as a choice.
import type {
  ComponentBenchmarkResult,
  ProviderBenchmarkReport,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";

export type PolicyId = "auto" | "cpu" | "webgpu" | "npu";

export type PolicyOption = {
  id: PolicyId;
  label: MessageKey;
  detail: MessageKey;
  description: MessageKey;
  available: boolean;
};

const OPTIONS: readonly Omit<PolicyOption, "available">[] = [
  {
    id: "auto",
    label: "settings.backend.auto.label",
    detail: "settings.backend.auto.detail",
    description: "settings.backend.auto.description",
  },
  {
    id: "cpu",
    label: "settings.backend.cpu.label",
    detail: "settings.backend.cpu.detail",
    description: "settings.backend.cpu.description",
  },
  {
    id: "webgpu",
    label: "settings.backend.webgpu.label",
    detail: "settings.backend.webgpu.detail",
    description: "settings.backend.webgpu.description",
  },
];

/**
 * `Auto` and `CPU` are always offered; a provider/backend is offered only
 * when `get_status` lists it, so the UI never promises a path the engine has
 * not validated on this machine (ADR-0025 item 2).
 */
export function policyOptions(
  availableBackends: readonly string[] | null | undefined,
): PolicyOption[] {
  const available = new Set(availableBackends ?? []);
  return OPTIONS.map((option) => ({
    ...option,
    available:
      option.id === "auto" || option.id === "cpu" || available.has(option.id),
  }));
}

/** The selected option id, from the engine's own backend value (R48). */
export function selectedPolicy(backend: string | null | undefined): PolicyId {
  return backend === "cpu" || backend === "webgpu" || backend === "npu"
    ? backend
    : "auto";
}

export type BenchmarkSummaryLine = {
  key: MessageKey;
  pct?: string;
  factor?: number;
};

export function embedderWinnerLabels(
  report: ProviderBenchmarkReport | null,
): { query: MessageKey; indexing: MessageKey } | null {
  const winners = report?.embedder_winners;
  if (!winners) return null;
  const keys = {
    cpu: "settings.benchmark.winner.cpu",
    web_gpu: "settings.benchmark.winner.webgpu",
    tie: "settings.benchmark.winner.tie",
  } as const;
  return { query: keys[winners.query], indexing: keys[winners.indexing] };
}

/** Pure projection of a `ProviderBenchmarkReport` into catalog key + params. */
export function benchmarkHeadline(
  report: ProviderBenchmarkReport,
): BenchmarkSummaryLine {
  if (report.winner === "web_gpu" && report.weighted_speedup > 1) {
    return {
      key: "settings.benchmark.result.webgpu",
      pct: String(Math.max(1, Math.round((report.weighted_speedup - 1) * 100))),
      factor: Math.round(report.weighted_speedup * 10) / 10,
    };
  }
  if (report.winner === "cpu" && report.weighted_speedup > 0) {
    const inv = 1 / report.weighted_speedup;
    return {
      key: "settings.benchmark.result.cpu",
      pct: String(Math.max(1, Math.round((inv - 1) * 100))),
      factor: Math.round(inv * 10) / 10,
    };
  }
  if (report.winner === "cpu") {
    return { key: "settings.benchmark.result.cpuOnly" };
  }
  return { key: "settings.benchmark.result.tie" };
}

export type BenchmarkComponentChip = {
  nameKey: MessageKey;
  statusKey: MessageKey;
  pct?: string;
};

/** Pure per-component summary chip for the quick speed check. */
export function benchmarkComponentChip(
  entry: ComponentBenchmarkResult,
): BenchmarkComponentChip {
  const nameKey: MessageKey =
    entry.component === "embedder"
      ? "settings.benchmark.component.embedder"
      : entry.component === "reranker"
        ? "settings.benchmark.component.reranker"
        : "settings.benchmark.component.ocr";
  if (entry.webgpu === null || entry.speedup_ratio === null) {
    return { nameKey, statusKey: "settings.benchmark.component.cpuOnly" };
  }
  // The engine's R58 verdict, not a percentage threshold here: a tie reads
  // "about the same" even when the medians happen to differ.
  if (entry.winner === "web_gpu" && entry.speedup_ratio > 1) {
    return {
      nameKey,
      statusKey: "settings.benchmark.component.gpuFaster",
      pct: String(Math.round((entry.speedup_ratio - 1) * 100)),
    };
  }
  if (entry.winner === "cpu" && entry.speedup_ratio > 0) {
    return {
      nameKey,
      statusKey: "settings.benchmark.component.cpuFaster",
      pct: String(Math.round((1 / entry.speedup_ratio - 1) * 100)),
    };
  }
  return { nameKey, statusKey: "settings.benchmark.component.tie" };
}
