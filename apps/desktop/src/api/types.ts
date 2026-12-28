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
  | { kind: "page"; page: number }
  | { kind: "slide"; slide: number }
  | { kind: "sheet_cell"; sheet: number; row: number; col: number }
  | { kind: "line"; line: number }
  | {
      kind: "region";
      page: number;
      x: number;
      y: number;
      width: number;
      height: number;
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

/**
 * An executed stage, or one that failed open (SPEC-0002-R35, §10.4.1). The
 * engine tags the variant with `kind`.
 */
export type RankingEvent =
  | ({ kind: "stage" } & StageEvent)
  | { kind: "degraded"; emission: string; stage: string; reason: string };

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

/**
 * One optional pack on the capabilities projection (SPEC-0014-R46).
 * Path-free: identifier, kind, download size, and SPDX licence.
 */
export type OptionalPack = {
  id: string;
  kind: string;
  bytes: number;
  /** Installed size on disk in bytes (SPEC-0014-R80, SPEC-0013-R45). */
  installed_bytes?: number;
  spdx: string;
  installed: boolean;
};

/**
 * Byte-level download and verification progress on `provisioning-progress`
 * (SPEC-0014 §4.16, R81). Path-free: asset id, stage, and byte counts only.
 */
export type ProvisioningProgress = {
  asset_id: string;
  stage: "planned" | "downloading" | "verifying" | "installed" | "failed";
  operation?: "first_run" | "webgpu" | "rerank" | "repair" | "ocr_update";
  error?: string;
  received?: number;
  total?: number;
};

/**
 * `get_capabilities` (SPEC-0014-R46). `capabilities` is the provisioner value;
 * `packs` is empty when the installed manifest names no optional pack.
 */
export type CapabilitiesProjection = {
  capabilities: ProvisionCapabilities;
  packs: OptionalPack[];
  /** The update of a replaced OCR pack (R157). Absent reads as `"none"`. */
  ocr_update?: OcrUpdate;
};

/** Where the update of a replaced OCR pack stands (SPEC-0014-R157). */
export type OcrUpdate = "none" | "running" | "waiting";

/** The state of the OCR update on a capabilities read; `"none"` by default. */
export function ocrUpdateOf(
  value: ProvisionCapabilities | CapabilitiesProjection | null | undefined,
): OcrUpdate {
  if (value == null || Array.isArray(value)) return "none";
  const update = value.ocr_update;
  return update === "running" || update === "waiting" ? update : "none";
}

/**
 * The capability list from either the historical array or the projection.
 * Callers that only need states keep working when the command grows `packs`.
 */
export function capabilitiesOf(
  value: ProvisionCapabilities | CapabilitiesProjection | null | undefined,
): ProvisionCapabilities {
  if (Array.isArray(value)) return value;
  if (value && Array.isArray(value.capabilities)) return value.capabilities;
  return [];
}

/**
 * Optional packs on a capabilities read (SPEC-0014-R46).
 *
 * A historical capability array has no pack list: the result is empty, not a
 * guessed pack. A projection keeps every pack the engine sent.
 */
export function packsOf(
  value: ProvisionCapabilities | CapabilitiesProjection | null | undefined,
): OptionalPack[] {
  if (value == null || Array.isArray(value)) return [];
  return Array.isArray(value.packs) ? value.packs : [];
}

/** `NoticeKind` (SPEC-0013-R26). An identifier, never a translated word. */
export type NoticeKind = "asset" | "dependency";

/** ADR-0022 classification on a notice entry. An identifier. */
export type NoticeLicenseStatus = "allowed" | "review_required";

/**
 * One installed asset or compiled-in dependency (SPEC-0013-R26, SPEC-0014-R45).
 * No path, timestamp, host name, or account.
 */
export type NoticeEntry = {
  kind: NoticeKind;
  name: string;
  version: string;
  spdx: string;
  status: NoticeLicenseStatus;
  upstream_url: string | null;
};

/** The deterministic third-party notices document (`get_notices`). */
export type ThirdPartyNotices = {
  format: number;
  manifest_id: string;
  assets: NoticeEntry[];
  dependencies: NoticeEntry[];
};

/** In-process diagnostic data; schema 2 (§4.8.2). Never shown as a claim. */
export type SearchTelemetry = {
  schema_version: number;
} & Record<string, unknown>;

/** One piece of a query that the engine read as a filter (SPEC-0002-R77). */
export type TypedFilter = {
  kind: "extension" | "folder" | "modified";
  /** What was typed: the extensions, the folder, or the whole date piece. */
  value: string;
  /** The bytes of the whole piece in the query as it was sent, in UTF-8. */
  start_utf8: number;
  end_utf8: number;
  /** The bounds of a date piece alone, UTC nanoseconds, `before` exclusive. */
  after_ns?: number;
  before_ns?: number;
};

/** One word of the query, as the rows name it (SPEC-0002-R79). */
export type QueryWord = {
  /** The word as typed. */
  word: string;
  /** Whether its search covered the whole text of the files. */
  whole_text: boolean;
};

/** Where the file of one result has one word; `word` is its place in `words`. */
export type HitWord = {
  word: number;
  in_name: boolean;
  in_folder: boolean;
  in_text: boolean;
};

/** Why one result is there: the words that its file has. */
export type HitWhy = {
  hit_index: number;
  words: HitWord[];
};

/** Why the search by meaning did not cover what a person expects (R78). */
export type MissingMeaning = "failed" | "not_ready" | "partial";

/** One emission: the complete ordered list, its diagnostics, and its flags. */
export type SearchUpdate = {
  session_id: SessionId;
  /** `instant`, `hybrid`, `refined`, or `reranked`; anything else is unknown. */
  stage: string;
  sequence: number;
  is_final: boolean;
  response: SearchResponse;
  snippets: HitSnippet[];
  /** The words to mark in the texts of these results (SPEC-0002-R76). */
  marks: Mark[];
  /** The pieces of the query read as filters, in its order (R77). */
  typed_filters: TypedFilter[];
  /** Only in a final update, and only when something is missing (R78). */
  meaning?: MissingMeaning;
  /** The words of the query (R79). */
  words: QueryWord[];
  /** Why each hit is there, one entry for each. */
  why: HitWhy[];
  /** Only in a final update: no file that may be returned has any word. */
  no_word?: boolean;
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

/**
 * One word, or several words in a row, to mark in a text (SPEC-0002-R76):
 * folded text, and whether its last word is only the start of a word.
 */
export type Mark = { text: string; start: boolean };

/**
 * The arguments of `start_search(query, limit, filters, stop_after, channel)`
 * that the caller chooses. The client adds `utc_offset_minutes` itself.
 */
export type StartSearchRequest = {
  query: string;
  limit: number;
  filters: MetadataFilter | null;
  /** Optional stage ceiling (SPEC-0002-R28) for two-tier live search. */
  stopAfter?: Emission | null;
  /** The person is still writing the last word (SPEC-0002-R75). */
  typing?: boolean;
};

// ---------------------------------------------------------------- WP-7.4
// Mirrors of the indexing and provisioning payloads the Folders view reads
// (SPEC-0014 §4.8.1, SPEC-0007 §4.4, SPEC-0013 §4.4-§4.5). Every field keeps
// the engine's name and value: the view maps, it never recomputes.

/** One indexing lane (SPEC-0007 §4.1). */
export type Lane = "fast" | "semantic" | "visual";

/** Why a lane is not starting work (SPEC-0007 §4.4). */
export type PauseReason =
  | "user_paused"
  | "battery_policy"
  | "memory_pressure"
  | "disk_full"
  | "writes_paused"
  | "model_unavailable"
  | "provider_unavailable"
  | "generation_not_ready"
  | "verifying";

/**
 * What a lane's in-flight job is doing now (SPEC-0007-R49), tagged by `stage`.
 * Counts only: the payload carries no path, file name, or text. `Embedding`
 * counts the passages of the current job; `Ocr` counts the pages of the
 * current file.
 */
export type LaneActivity =
  | { stage: "extracting" }
  | { stage: "embedding"; done: number; total: number }
  | { stage: "ocr"; page: number; total_pages: number };

/** The class of processor a lane's work runs on (SPEC-0007-R76). */
export type LaneProcessor = "cpu" | "gpu";

/** One lane's status, exactly as `get_index_status` returns it. */
export type LaneStatus = {
  lane: Lane;
  pending: number;
  in_flight: number;
  failed: number;
  throughput_per_s: number;
  /** Seconds until the ready jobs drain at a steady rate; null otherwise. */
  eta_s: number | null;
  paused: PauseReason | null;
  /**
   * The in-flight job's stage (SPEC-0007-R49). Additive: an engine that does
   * not report lane activity omits the field, so every reader must handle its
   * absence.
   */
  activity?: LaneActivity | null;
  /**
   * Where the in-flight work runs (SPEC-0007-R76). Additive: absent when the
   * engine does not know. A class of processor, never a provider or a device.
   */
  processor?: LaneProcessor | null;
};

/** The three governor modes (SPEC-0007-R1), as snake_case wire strings. */
export type GovernorMode = "default" | "full_speed" | "paused";

/** Why the governor last changed mode (SPEC-0007-R8). */
export type ModeChangeReason =
  "user" | "backlog_drained" | "power_lost" | "restart";

/** The observed power source (SPEC-0007 §5.8). */
export type PowerSource = "ac" | "battery" | "unknown";

/** `GovernorStatus` (SPEC-0007 §4.3). */
export type GovernorStatus = {
  mode: string;
  reason: string;
  power: string;
  ceilings: {
    memory_ceiling_bytes: number;
    memory_recovery_percent: number;
    battery_behavior: string;
  };
  allow_discrete_gpu: boolean;
};

/** Files whose extraction or OCR coverage stopped for one typed reason. */
export type PartialReasonCount = {
  reason: string;
  files: number;
};

/** A fast-lane skip class: the file has no indexable content (SPEC-0008-R26). */
export type JobErrorKind =
  | "encrypted"
  | "unsupported"
  | "binary"
  | "too_large"
  | "empty"
  | "image_only"
  | "corrupt"
  | "timeout"
  | "memory_limit"
  | "panic"
  | "permission_denied"
  | "vanished"
  | "io"
  | "busy"
  | "model_unavailable"
  | "store"
  | "inference";

/** Files with no indexable content, grouped by typed job result. */
export type SkippedReasonCount = {
  reason: JobErrorKind;
  files: number;
};

/** Coverage of one channel in one generation (SPEC-0007 §4.4). */
export type ChannelCoverage = {
  channel: string;
  generation: number;
  active: boolean;
  /** The store is still counting the files; every count is zero. */
  counting?: boolean;
  files_total: number;
  files_complete: number;
  files_partial: number;
  files_truncated: number;
  truncated_reasons: PartialReasonCount[];
  files_skipped: number;
  skipped_reasons: SkippedReasonCount[];
  passages_total: number;
  passages_embedded: number;
};

/** Startup reconcile state (SPEC-0007 §4.4), externally tagged. */
export type ReconcileState =
  | "idle"
  | { walking: { scanned: number } }
  | { journal_replay: { since: number } }
  | { failed: { reason: string } };

/** The cheap status snapshot (SPEC-0007-R14). */
export type IndexStatus = {
  governor: GovernorStatus;
  lanes: LaneStatus[];
  coverage: ChannelCoverage[];
  cache: { hits: number; misses: number; passages_reused: number };
  reconcile: ReconcileState;
  queued_since_ms: number | null;
};

/** Semantic coverage of one root (SPEC-0013-R19). */
export type RootCoverage = {
  root_id: string;
  generation_id: number | null;
  passages_total: number;
  passages_embedded: number;
  coverage: number;
  /** The store is still counting the files; every number here is zero. */
  counting?: boolean;
};

/** Why the CPU replaces an accelerator until a restart (SPEC-0012-R70). */
export type CpuStandIn = "failed" | "slower" | "low_memory";

/** The `get_index_status` payload (SPEC-0014 §4.8.1). */
export type IndexStatusView = {
  status: IndexStatus;
  coverage: RootCoverage[];
  cpu_stand_in?: CpuStandIn | null;
};

/** One `IndexerEvent` (SPEC-0007 §4.4), unversioned and externally tagged. */
export type IndexEvent = {
  mode_changed?: { status: GovernorStatus; reason: ModeChangeReason };
  progress?: { lane: Lane; done: number; total: number };
  job_finished?: { lane: Lane; outcome: unknown };
  lane_paused?: { lane: Lane; reason: PauseReason };
  lane_resumed?: { lane: Lane };
  backlog_drained?: { lane: Lane };
  reconcile_finished?: {
    scanned: number;
    enqueued: number;
    duration_ms: number;
  };
};

/** One `ProvisionEvent` (SPEC-0013 §4.5), unversioned and externally tagged. */
export type ProvisionEvent = {
  manifest_fetched?: {
    manifest_id: string;
    digest?: unknown;
    from_cache?: boolean;
  };
  asset_download_started?: { id: string; bytes: number };
  asset_download_progress?: { id: string; received: number; total: number };
  asset_verified?: { id: string; sha256?: unknown };
  asset_installed?: { id: string; version: string };
  asset_skipped?: { id: string; reason: string };
  capability_changed?: { kind: string; state: CapabilityState };
  provision_failed?: {
    id: string | null;
    error: string;
    [extra: string]: unknown;
  };
};

/** One asset's repair outcome, path-free (SPEC-0014-R61). */
export type RepairAssetOutcome = {
  id: string;
  status: "valid" | "repaired" | "failed";
  files: number | null;
  bytes: number | null;
  reason: string | null;
};

/** The `repair_assets` reply, path-free (SPEC-0014-R61). */
export type RepairOutcome = {
  assets: RepairAssetOutcome[];
  bytes_downloaded: number;
  /** A damaged replaced OCR pack: a newer pack can replace it (R157). */
  ocr_update_offered?: boolean;
};

// ------------------------------------------------------------------ WP-7.6
// TypeScript mirrors of the provider-diagnostics and configuration-snapshot
// payloads (SPEC-0014 §4.8.2, R42, R43; SPEC-0012 §4.2-§4.3; SPEC-0002
// §10.4.6). Every value arrives from the engine unchanged and is rendered as
// engine data, never as translated copy.

/** The newest schema this build understands (SPEC-0012 v0.9, R47). */
export const PROVIDER_DIAGNOSTICS_SCHEMA_VERSION = 2;

/** Every schema this build interprets; any other hides the detail (R98). */
export const SUPPORTED_PROVIDER_DIAGNOSTICS_SCHEMAS: readonly number[] = [1, 2];

/** Execution-provider identity (SPEC-0012 §4.1), serialized by `label()`. */
export type ProviderKind =
  "cpu" | "openvino" | "qnn" | "vitisai" | "coreml" | "webgpu";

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
  | "budget_exceeded"
  | "not_faster_than_cpu"
  | "power_policy"
  | "load_failed"
  | "licence_refused"
  | "not_measured"
  | "workload_split";

/** The component and workload a refusal was decided for (SPEC-0012-R47). */
export type RefusalScope = {
  model_id: string;
  revision: string;
  component: string;
  workload: Workload;
};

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

/** One physical GPU detected on the machine (SPEC-0012-R61); public fields only. */
export type GpuInfo = {
  vendor: string;
  is_discrete: boolean;
  device_index: number;
  device_name?: string | null;
  driver_version?: string | null;
};

/** Logical neural component and workload role (SPEC-0012-R62). */
export type ComponentRole =
  "query_embedding" | "indexing_embedding" | "reranking" | "ocr";

/** Effective lifecycle status of a neural component role (SPEC-0012-R62). */
export type ComponentStatus = "active" | "ready" | "disabled" | "not_installed";

/** Complete, path-free routing entry for one neural component role (SPEC-0012-R62). */
export type ComponentRoutingEntry = {
  role: ComponentRole;
  status: ComponentStatus;
  model_id?: string | null;
  variant_id?: string | null;
  provider?: ProviderId | null;
  gpu_device?: GpuInfo | null;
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
  gpus: GpuInfo[];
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
  | {
      provider_refused: {
        provider: ProviderId;
        reason: ProviderRefusal;
        /** Absent on schema 1 and on a refusal not tied to a component. */
        scope?: RefusalScope;
      };
    }
  | { gpu_tier_offered: { provider: ProviderId } }
  | { compiled_cache_hit: { provider: ProviderId; variant_id: string } }
  | { compiled_cache_miss: { provider: ProviderId; variant_id: string } };

/** One provider the process can offer (SPEC-0012 §4.2). No path. */
export type ProviderAvailability = {
  id: ProviderId;
  state: ProviderState;
  driver_version: string | null;
  library_bytes: number;
};

/** The versioned provider diagnostic surface (SPEC-0012 §4.3). */
export type ProviderDiagnostics = {
  schema_version: number;
  /**
   * Schema 2: the engine's sequence number of `events[0]`; each later event
   * is `first_seq + index` (SPEC-0012-R47). Absent on schema 1.
   */
  first_seq?: number;
  events: ProviderEvent[];
  /** Present on the command's initial read (SPEC-0014-R43). */
  providers?: ProviderAvailability[];
  /** Physical GPUs detected on this machine (SPEC-0012-R61). */
  gpus?: GpuInfo[];
  /** Complete per-role component routing snapshot (SPEC-0012-R62). */
  routing?: ComponentRoutingEntry[];
  /**
   * The share of the indexing work on efficient cores since the default mode
   * began (SPEC-0007-R78). Absent when there is none.
   */
  efficient_core_share_percent?: number;
  /**
   * Whether a measurement for this machine's current runtime tuple already
   * exists for an installed component role (ADR-0073 decisions 7 and 9).
   *
   * Additive: absent on an older shell, so the first-run tour treats a missing
   * value as "not measured". Carries no path, model identifier, or device.
   */
  measured_for_current_fingerprint?: boolean;
};

export type GpuDevicePreferences = {
  choices: { token: string; name: string; inventory_index?: number }[];
  saved_token: string | null;
  unavailable: boolean;
  restart_required: boolean;
  active_name: string | null;
};

/** `set_provider_policy` reply. `auto`, `cpu`, or `webgpu`. */
export type ProviderPolicyView = {
  policy: "auto" | "cpu" | "webgpu";
};

/** One component benchmarked by `benchmark_providers`. */
export type BenchmarkComponentKind = "embedder" | "reranker" | "ocr";

/** Recommended provider from `benchmark_providers`. */
export type BenchmarkWinner = "web_gpu" | "cpu" | "tie";

/** One provider's probe sample from `benchmark_providers` (ADR-0061). */
export type ProbeTiming = {
  median_ms: number;
  spread?: { p25: number; p75: number };
  samples: number;
  capped: boolean;
};

/** One component's CPU vs WebGPU timing from `benchmark_providers`. */
export type ComponentBenchmarkResult = {
  component: BenchmarkComponentKind;
  weight: number;
  cpu: ProbeTiming;
  webgpu: ProbeTiming | null;
  speedup_ratio: number | null;
  /** R58's per-component verdict; a tie reads "about the same". */
  winner: BenchmarkWinner;
  /** Lines the OCR probe recognized, when OCR was measured. */
  ocr_lines?: number;
  /** Model identifier tested for this component, when known (SPEC-0012-R62). */
  model_id?: string | null;
};

/** Path-free summary returned by `benchmark_providers`. */
export type ProviderBenchmarkReport = {
  winner: BenchmarkWinner;
  weighted_speedup: number;
  components: ComponentBenchmarkResult[];
  elapsed_ms: number;
  embedder_winners?: { query: BenchmarkWinner; indexing: BenchmarkWinner };
  /** Physical GPU device tested by WebGPU, when detected (SPEC-0012-R62). */
  gpu_device?: GpuInfo | null;
  /** Post-benchmark effective routing for all four roles (SPEC-0012-R62). */
  routing?: ComponentRoutingEntry[];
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

/** Runtime registration state of the desktop global shortcut (ADR-0076). */
export type ShortcutRegistrationStatus =
  "registered" | "disabled" | "conflict" | "unsupported_wayland" | "error";

/** Payload returned by `get_global_shortcut` and `set_global_shortcut`. */
export type GlobalShortcutStatus = {
  shortcut: string | null;
  default_shortcut: string;
  status: ShortcutRegistrationStatus;
};

/** Payload returned by `get_autostart` and `set_autostart` (ADR-0076). */
export type AutostartStatus = {
  enabled: boolean;
  supported: boolean;
};

/** Bounded surrounding text window returned by `get_preview_context` (SPEC-0002-R63). */
export type TextContextWindow = {
  before: string;
  snippet: string;
  after: string;
  leading_truncated: boolean;
  trailing_truncated: boolean;
  aligned: boolean;
};

/** Preview surface kind reported by `get_preview_info` (SPEC-0002-R64, ADR-0088, ADR-0089). */
export type PreviewKind =
  | "pdf"
  | "image"
  | "markdown"
  | "html"
  | "document"
  | "spreadsheet"
  | "presentation"
  | "text";

/** Preview capability and page count returned by `get_preview_info` (SPEC-0002-R64). */
export type PreviewInfo = {
  kind: PreviewKind;
  pages: number | null;
};

/** Normalized `[0.0, 1.0]` highlight rectangle in top-left image space (SPEC-0002-R66). */
export type NormalizedRect = {
  x: number;
  y: number;
  width: number;
  height: number;
};

/** Matched PDF page highlight rectangles returned by `get_preview_page_highlights` (SPEC-0002-R66). */
export type PreviewPageHighlights = {
  page: number;
  page_count: number;
  has_text_layer: boolean;
  rects: NormalizedRect[];
};

/** Bounded raw Markdown source returned by `get_preview_markdown` (SPEC-0002-R67, ADR-0088). */
export type PreviewSource = {
  kind: PreviewKind;
  content: string;
  truncated: boolean;
  bytes_read: number;
};

/** Sanitized and highlighted HTML payload returned by `get_preview_html` (SPEC-0002-R67, ADR-0088). */
export type PreviewHtml = {
  html: string;
  truncated: boolean;
  bytes_read: number;
  match_count: number;
  has_first_hit: boolean;
  /** `id="seeky-passage"` marks where the passage begins (SPEC-0002-R81). */
  has_passage: boolean;
  external_resources_blocked: boolean;
};

/** One styled text run of an Office/ODF paragraph or list item (SPEC-0002-R68, ADR-0089). */
export type OfficeTextRun = {
  text: string;
  bold: boolean;
  italic: boolean;
  code: boolean;
};

/** One structural block of a `.docx`/`.odt` preview (SPEC-0002-R68). */
export type OfficeDocBlock =
  | { kind: "heading"; level: number; text: string }
  | { kind: "paragraph"; runs: OfficeTextRun[] }
  | {
      kind: "list_item";
      ordered: boolean;
      depth: number;
      runs: OfficeTextRun[];
    }
  | { kind: "table"; rows: string[][]; truncated_rows: boolean }
  | { kind: "image"; mime: string; data_base64: string; alt: string | null };

/** One numbered spreadsheet row; `row_number` is 1-based (SPEC-0002-R68). */
export type OfficeSheetRow = {
  row_number: number;
  cells: string[];
};

/** One worksheet of a `.xlsx`/`.xls`/`.ods` preview (SPEC-0002-R68). */
export type OfficeSheet = {
  name: string;
  headers: string[];
  rows: OfficeSheetRow[];
  total_rows: number;
  truncated_rows: boolean;
  truncated_cols: boolean;
};

/** One content item of a presentation slide (SPEC-0002-R68). */
export type OfficeSlideItem =
  | { kind: "paragraph"; text: string }
  | { kind: "bullet"; depth: number; text: string }
  | { kind: "table"; rows: string[][] };

/** One slide of a `.pptx`/`.odp` preview; `number` is 1-based (SPEC-0002-R68). */
export type OfficeSlide = {
  number: number;
  title: string | null;
  items: OfficeSlideItem[];
  notes: string | null;
};

/** Bounded structured Office/ODF payload returned by `get_preview_office` (SPEC-0002-R68, ADR-0089). */
export type PreviewOffice =
  | {
      kind: "document";
      blocks: OfficeDocBlock[];
      truncated: boolean;
      bytes_read: number;
    }
  | {
      kind: "spreadsheet";
      sheets: OfficeSheet[];
      /** 0-based index into `sheets`. */
      active_sheet: number;
      truncated: boolean;
      bytes_read: number;
    }
  | {
      kind: "presentation";
      slides: OfficeSlide[];
      /** 1-based slide number. */
      active_slide: number;
      thumbnail_data_url: string | null;
      truncated: boolean;
      bytes_read: number;
    };

// ------------------------------------------------- exclusions (ADR-0101)

/** Why an exclusion is refused (SPEC-0007-R69). */
export type ExclusionRefusal =
  | "no_letter_or_digit"
  | "parent_folder"
  | "absolute"
  | "too_long"
  | "too_many"
  | "outside_folder"
  | "folder_itself";

export type RefusedExclusion = {
  /** The entry as the user gave it. */
  text: string;
  reason: ExclusionRefusal;
};

export type FolderExclusions = {
  root_id: string;
  /** Paths below the folder, with `/`. */
  subfolders: string[];
  /** The saved list cannot be read; `subfolders` is empty then. */
  unreadable: boolean;
};

export type Exclusions = {
  patterns: string[];
  patterns_unreadable: boolean;
  folders: FolderExclusions[];
};

export type ExclusionChange =
  | { kind: "patterns"; patterns: string[] }
  | { kind: "add_subfolder"; root_id: string; path: string }
  | { kind: "remove_subfolder"; root_id: string; subfolder: string }
  | { kind: "clear_subfolders"; root_id: string };

export type ExclusionPreview = {
  /** How many indexed files would leave the index. */
  files: number;
  /** The first of them, at most ten. */
  examples: string[];
  refused: RefusedExclusion[];
};

export type ExclusionsSaved = {
  /** Not empty when nothing was saved. */
  refused: RefusedExclusion[];
  exclusions: Exclusions;
};
