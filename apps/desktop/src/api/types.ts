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
