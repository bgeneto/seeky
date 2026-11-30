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
  | "generation_not_ready";

/** One lane's status, exactly as `get_index_status` returns it. */
export type LaneStatus = {
  lane: Lane;
  pending: number;
  in_flight: number;
  failed: number;
  throughput_per_s: number;
  paused: PauseReason | null;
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
  indexing_provider: {
    kind: string;
    device: string | null;
    ep: string | null;
  };
  ceilings: {
    cpu_share_percent: number;
    memory_ceiling_bytes: number;
    memory_recovery_percent: number;
    battery_behavior: string;
  };
  allow_discrete_gpu: boolean;
};

/** Coverage of one channel in one generation (SPEC-0007 §4.4). */
export type ChannelCoverage = {
  channel: string;
  generation: number;
  active: boolean;
  files_total: number;
  files_complete: number;
  files_partial: number;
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
};

/** The `get_index_status` payload (SPEC-0014 §4.8.1). */
export type IndexStatusView = {
  status: IndexStatus;
  coverage: RootCoverage[];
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
