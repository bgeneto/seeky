// TypeScript mirrors of the SPEC-0002 §10.4 session payloads (SPEC-0014
// §4.8.1-§4.8.3, WP-7.3). Every value here arrives from the engine unchanged:
// the UI never adds a field, re-scores a hit, or derives a stage.
import type { SearchHit, SearchResponse } from "../types.ts";

export type { SearchHit, SearchResponse };

/** `SessionId` (SPEC-0002 §10.4.1): process-local, monotonic, opaque. */
export type SessionId = number;

/** The four emissions a `SearchUpdate.stage` can carry (§10.4.1). */
export type Emission = "instant" | "hybrid" | "refined" | "reranked";

/**
 * A stage the view can name. `"unknown"` is not an engine value: it is what an
 * unrecognized wire string maps to, so the UI shows a localized generic stage
 * instead of echoing the raw value (SPEC-0014-R24, §4.8.2).
 */
export type StageName = Emission | "unknown";

/** The four known stage strings, in emission order (SPEC-0002 §10.5.2). */
export const EMISSIONS: readonly Emission[] = [
  "instant",
  "hybrid",
  "refined",
  "reranked",
];

/** Which scorer produced a snippet (SPEC-0011). */
export type SnippetStrategy = "heuristic" | "bi_encoder" | "cross_encoder";

/** Byte offsets into the hit's snippet string (SPEC-0011-R32). */
export type Highlight = {
  start_utf8: number;
  end_utf8: number;
  kind: "exact" | "folded";
};

/** A passage's place in its file (SPEC-0006; SPEC-0011-R21). */
export type Locator =
  | { page: { page: number } }
  | { slide: { slide: number } }
  | { sheet_cell: { sheet: number; row: number; col: number } }
  | { line: { line: number } }
  | {
      region: {
        page: number;
        x: number;
        y: number;
        width: number;
        height: number;
      };
    };

/** One structured snippet of one hit (SPEC-0002 §10.4.1). */
export type HitSnippet = {
  hit_index: number;
  start_utf8: number;
  end_utf8: number;
  highlights: Highlight[];
  leading_truncated: boolean;
  trailing_truncated: boolean;
  locator: Locator;
  strategy: SnippetStrategy;
};

/** One executed stage of an emission. Fields are engine data, not UI copy. */
export type StageEvent = {
  emission: string;
  stage: string;
  switch: string | null;
};

/** A stage that failed open (SPEC-0002-R35, §10.4.1). */
export type RankingEvent =
  | { stage: StageEvent }
  | {
      degraded: {
        emission: string;
        stage: string;
        reason: string;
      };
    };

/** Depth diagnostics of one emission (§9.4.1, carried unchanged). */
export type DepthReport = {
  requested_hits: number;
  returned_hits: number;
  distinct_documents: number;
  candidate_depths: { filename: number; lexical: number; dense: number };
  candidate_cap_reached: boolean;
};

export type FilterKind = "extension" | "modified" | "folder" | "size";
export type FilterMode = "pushdown" | "post";

export type FilterReport = {
  mode: FilterMode;
  applications: { kind: FilterKind; mode: FilterMode }[];
  examined: number;
  matched: number;
  returned: number;
  possibly_incomplete: boolean;
};

export type CapabilityKind =
  "filename" | "lexical" | "semantic" | "rerank" | "ocr" | "visual" | "npu";

/**
 * `CapabilityState` is externally tagged (`snake_case`): `"ready"`,
 * `"provisioning"`, `"unavailable"`, or `{ "failed": … }`.
 */
export type CapabilityState =
  "unavailable" | "provisioning" | "ready" | { failed: unknown };

/** `ProvisionCapabilities` is a transparent list of `[kind, state]` pairs. */
export type ProvisionCapabilities = [CapabilityKind, CapabilityState][];

/** In-process diagnostic data; schema 2 (§4.8.2). Never shown as a claim. */
export type SearchTelemetry = {
  schema_version: number;
} & Record<string, unknown>;

/** One emission: the complete ordered list, its diagnostics, and its flags. */
export type SearchUpdate = {
  session_id: SessionId;
  /** `instant`, `hybrid`, `refined`, or `reranked`; anything else is unknown. */
  stage: string;
  sequence: number;
  is_final: boolean;
  response: SearchResponse;
  snippets: HitSnippet[];
  events: RankingEvent[];
  depth: DepthReport;
  filter: FilterReport | null;
  telemetry: SearchTelemetry | null;
  capabilities: ProvisionCapabilities;
  elapsed_ns: number;
  config_version: number;
  config_hash: string;
};

/**
 * The category of the one terminal `Failed` a session sends
 * (SPEC-0002 v2.1 §10.4.1, D-0132). Exactly these five values; the payload
 * carries no error text, path, query, or document content.
 */
export type SessionFailureCause =
  | "store"
  | "generation_unavailable"
  | "shutdown_timeout"
  | "ranking"
  | "internal";

/** The five cause strings in the engine's order (SPEC-0002 §10.4.1). */
export const SESSION_FAILURE_CAUSES: readonly SessionFailureCause[] = [
  "store",
  "generation_unavailable",
  "shutdown_timeout",
  "ranking",
  "internal",
];

/** The typed terminal failure a session sends after the updates it kept. */
export type SessionFailure = {
  session_id: SessionId;
  cause: SessionFailureCause;
};

/**
 * What `start_search`'s channel carries (SPEC-0002 v2.1 §10.4.1, D-0132).
 * The wire form is untagged: an emission keeps the v1 `SearchUpdate` bytes,
 * and the engine sends exactly one `SessionFailure` only when the active
 * session terminates `Failed`. `Completed`, `Cancelled`, and `Superseded`
 * send nothing (SPEC-0014-R27).
 */
export type SessionMessage = SearchUpdate | SessionFailure;

/**
 * Maps one wire cause to a known category. A newer engine's value is an
 * unknown shape to this build: it becomes `internal`, so no raw string ever
 * reaches the UI (SPEC-0014-R27, §4.8.2's unknown-variant rule).
 */
export function sessionFailureCause(value: string): SessionFailureCause {
  return (SESSION_FAILURE_CAUSES as readonly string[]).includes(value)
    ? (value as SessionFailureCause)
    : "internal";
}

/** Whether a parsed channel message is the terminal failure, not an emission. */
export function isSessionFailure(
  message: SessionMessage,
): message is SessionFailure {
  return typeof (message as { cause?: unknown }).cause === "string";
}

/**
 * The engine value of one metadata filter (SPEC-0002 §9.4.3), as the shell's
 * `SearchFilters` DTO accepts it (WP-4.3). The desktop only ever forwards it;
 * the engine validates and applies it (SPEC-0014-R37).
 */
export type FolderFilter = {
  root_id: string;
  relative_prefix?: string | null;
};

export type MetadataFilter = {
  extensions?: string[];
  modified_after_ns?: number | null;
  modified_before_ns?: number | null;
  folder?: FolderFilter | null;
  min_bytes?: number | null;
  max_bytes?: number | null;
};

/** The arguments of `start_search(query, limit, filters, channel)`. */
export type StartSearchRequest = {
  query: string;
  limit: number;
  filters: MetadataFilter | null;
};

// ------------------------------------------------------------------ WP-7.6
// TypeScript mirrors of the provider-diagnostics and configuration-snapshot
// payloads (SPEC-0014 §4.8.2, R42, R43; SPEC-0012 §4.2-§4.3; SPEC-0002
// §10.4.6). Every value arrives from the engine unchanged and is rendered as
// engine data, never as translated copy.

/** The schema this build understands; a newer value hides the detail. */
export const PROVIDER_DIAGNOSTICS_SCHEMA_VERSION = 1;

/** Execution-provider identity (SPEC-0012 §4.1), serialized by `label()`. */
export type ProviderKind =
  "cpu" | "openvino" | "qnn" | "vitisai" | "coreml" | "cuda";

/** Who supplies the execution provider (SPEC-0012 §4.1). */
export type EpSupplier = "native" | "windows_ml";

/** One provider and device; an identifier, never a translated word. */
export type ProviderId = {
  kind: ProviderKind;
  supplier: EpSupplier;
  device_index: number;
};

/** Why a provider is not used (SPEC-0012 §4.2, §5.9). */
export type ProviderRefusal =
  | "not_provisioned"
  | "not_present"
  | "driver_unsupported"
  | "parity_failed"
  | "cuda_frozen"
  | "budget_exceeded"
  | "not_faster_than_cpu"
  | "power_policy"
  | "load_failed"
  | "licence_refused";

/** Roll-up state of one provider (SPEC-0012 §4.2, §5.1). */
export type ProviderState =
  | "detected"
  | "provisioned"
  | "loaded"
  | "parity_checked"
  | "measured"
  | "eligible"
  | { refused: ProviderRefusal };

/** Inference workload (SPEC-0012 §4.2). */
export type Workload = "query" | "indexing";

/** Energy per embedded item; `null` means the platform has no counter. */
export type EnergySample = { microjoules_per_item: number | null };

/** One measured workload metric, never compared across workloads. */
export type WorkloadMetric =
  | { query_latency: { p50_us: number; p95_us: number } }
  | { indexing_throughput: { items_per_second: number } };

/** One measured (model, variant, provider, device, driver) record. */
export type WorkloadMeasurement = {
  schema_version: number;
  provider: ProviderId;
  workload: Workload;
  model_revision: string;
  variant_id: string;
  ort_version: string;
  device_fingerprint: string;
  driver_version: string | null;
  metric: WorkloadMetric;
  peak_rss_bytes: number | null;
  energy: EnergySample;
  measured_at_unix_s: number;
};

/** Public hardware fields of a probe (SPEC-0012 §4.1); no path or host name. */
export type HardwareProfile = {
  os: string;
  arch: string;
  cpu: { isa: string; physical_cores: number; logical_cores: number };
  npus: {
    vendor: string;
    device_name: string;
    driver_version: string | null;
    device_index: number;
  }[];
  gpus: { vendor: string; is_discrete: boolean; device_index: number }[];
  power: "ac" | "battery" | "unknown";
  probed: "complete" | { partial: { missing: string[] } };
};

/** One provider diagnostic event (SPEC-0012 §4.3), externally tagged. */
export type ProviderEvent =
  | { hardware_detected: { profile: HardwareProfile } }
  | { provider_measured: { measurement: WorkloadMeasurement } }
  | {
      provider_selected: {
        model_id: string;
        revision: string;
        component: string;
        workload: Workload;
        provider: ProviderId;
      };
    }
  | { provider_refused: { provider: ProviderId; reason: ProviderRefusal } }
  | { gpu_tier_offered: { provider: ProviderId } }
  | { compiled_cache_hit: { provider: ProviderId; variant_id: string } }
  | { compiled_cache_miss: { provider: ProviderId; variant_id: string } };

/** The versioned provider diagnostic surface (SPEC-0012 §4.3). */
export type ProviderDiagnostics = {
  schema_version: number;
  events: ProviderEvent[];
};

/**
 * The `config_snapshot` payload (SPEC-0014 §4.8.2, R42): the engine's
 * canonical schema-2 document and the digest it computed. The desktop never
 * derives a field or a hash of its own.
 */
export type ConfigSnapshotView = {
  document: { schema_version: number } & Record<string, unknown>;
  sha256: string;
};
