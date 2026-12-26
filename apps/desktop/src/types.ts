export type Root = {
  id: string;
  path: string;
  documents: number;
  watch_enabled: boolean;
};

export type Counts = {
  documents: number;
  chunks: number;
  roots: number;
  embeddings: number;
};

export type EngineInfo = {
  backend: string;
  model: string;
  device: string;
  detail: string;
};

/** Which subsystem a health issue belongs to (ADR-0092 decision 5). */
export type HealthIssueDomain = "watcher" | "indexing";

/** The typed kind of a health issue; never an engine message. */
export type HealthIssueKind =
  | "partial"
  | "unavailable"
  | "resource_limit"
  | "internal"
  | "index_failed"
  | "index_completed_with_errors"
  | "store_failed"
  | "database_damaged"
  | "exclusions_unreadable";

/** One deduplicated health issue (SPEC-0014-R36 v0.30, ADR-0092). */
export type HealthIssue = {
  domain: HealthIssueDomain;
  kind: HealthIssueKind;
  /** The root it concerns; null for an engine-wide issue. */
  root_id: string | null;
  /** The root's path, for its display name only. */
  root_path: string | null;
  occurrences: number;
  first_at_unix_s: number;
  last_at_unix_s: number;
  /** When the engine retries by itself; null when it waits for the user. */
  retry_at_unix_s: number | null;
};

export type IndexHealth = {
  indexing: boolean;
  watching: boolean;
  watched_roots: number;
  pending: number;
  last_indexed_at: number | null;
  current_file: string | null;
  skipped: number;
  /** Files that failed in the last index run only. */
  errors: number;
  /** Bounded, deduplicated typed issues; an older engine may omit it. */
  issues?: HealthIssue[];
};

export type Status = {
  roots: Root[];
  counts: Counts;
  backend: string;
  backend_label: string;
  available_backends: string[];
  engine: EngineInfo | null;
  model_root: string | null;
  npu_model: string;
  pdfium: string;
  db_path: string;
  model_ready: boolean;
  health: IndexHealth;
};

export type PartialReason =
  | "char_budget"
  | "page_budget"
  | "deadline"
  | "memory_budget"
  | "semantic_budget"
  | "ocr_page_budget"
  | "hard_skip";

/** Why a file has no text, as SPEC-0002-R71 lists it. */
export type NoTextReason =
  | "empty"
  | "picture_too_small"
  | "not_recognized"
  | "no_text_found"
  | "recognition_failed"
  | "password"
  | "too_large"
  | "damaged"
  | "unsupported"
  | "not_read";

/** The other files with the same text (SPEC-0002-R73). */
export type HitCopies = {
  count: number;
  /** At most 20 of the `count` files. */
  files: { doc_id: string; path: string }[];
};

export type SearchHit = {
  chunk_id: number;
  doc_id: string;
  title: string;
  path: string;
  ext: string;
  snippet: string;
  score: number;
  page: number | null;
  start: number;
  end: number;
  partial?: boolean;
  partial_reason?: PartialReason;
  matched: string[];
  /** Set for a file without text; its `chunk_id` is 0, its snippet empty. */
  unit?: "file";
  no_text?: NoTextReason;
  copies?: HitCopies;
};

export type SearchResponse = {
  hits: SearchHit[];
  backend: string;
  semantic_used: boolean;
  took_ms: number;
};

export type Coverage = {
  complete: boolean;
  chars_indexed: number;
  chars_total: number | null;
  pages_indexed: number;
  pages_total: number | null;
  reason: PartialReason | null;
  next_char: number | null;
  next_page: number | null;
};

export type DocumentView = {
  id: string;
  title: string;
  path: string;
  ext: string;
  size: number;
  modified: number;
  content: string;
  coverage?: Coverage;
};

export type IndexProgress = {
  phase: string;
  current: number;
  total: number;
  file: string;
  message: string;
};

export type IndexSummary = {
  details?: string[];
  removed?: number;
  scanned?: number;
  unchanged?: number;
  cancelled?: boolean;
  files: number;
  chunks: number;
  skipped: number;
  errors: number;
};
