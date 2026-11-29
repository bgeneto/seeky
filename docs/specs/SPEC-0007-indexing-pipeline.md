# SPEC-0007 — Indexing pipeline: jobs, two-speed lanes, cache, reconcile, governor

| Field | Value |
|---|---|
| Status | Draft |
| Version | 0.2 |
| Owner | Maintainer |
| Phase / work packages | Phase 3 — WP-3.1, WP-3.2, WP-3.3, WP-3.6 |
| Crates touched | `seeky-engine` (scheduler, lanes, reconcile, governor), `seeky-store` (job rows, cache protocol; storage stays SPEC-0006's), `seeky-core` (types, errors, events), `seeky-infer` (sessions, governor hints, batching — with SPEC-0005/SPEC-0012) |
| Governing docs | [vision](../product/vision.md) P1, P2, P3, P4, P5; [ADR-0005](../adr/0005-incremental-watcher.md); [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md); [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0020](../adr/0020-pluggable-index-backends.md); [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md); [architecture/indexing](../architecture/indexing.md) §1–§2.6, §4, §5; [architecture/overview](../architecture/overview.md) §4 |
| Benchmark gates | S5, I1–I5, R2, R3 (from [`methodology`](../benchmarks/methodology.md) §5); cache hit-rate report (no letter) |

## 1. Problem and goal

Seeky's indexer is the part that must never be noticed. The corpus is a live
filesystem: files appear, are edited, renamed, copied, deleted and come back
while the user searches. On CPU, neural embedding costs orders of magnitude more
than extraction and lexical indexing, so the indexer cannot be one loop that
walks a folder and embeds everything at full speed. It must be a **crawler for
one machine**: durable, resumable, incremental, prioritized, interruptible, and
invisible.

This spec turns that architecture into a checkable contract: a durable job model
that survives a kill, two-speed lanes so a file is findable by name and words in
seconds while meaning fills in the background, an embedding cache that makes a
rename cost zero passages, a startup reconcile that repairs offline edits
without a manual reindex, and a resource governor that keeps search first, the
machine cool, and battery respected — with explicit modes, including a temporary
full-speed mode the user asks for (ADR-0025).

**Done means:** after a cold start on a folder edited while Seeky was closed, the
index converges with no user action; a rename or a copy of an indexed file costs
zero embeddings (I5); a changed file is lexically searchable within I1 and
semantically within I2; a kill at any moment loses no committed work and
duplicates none; and a search issued while the semantic lane is embedding still
meets S2 within the S5 interference ratio, in every governor mode.

## 2. Scope

- **In:** the durable job model and its scheduler (states, priorities, aging,
  attempts, backoff, cancellation, replay); the fast, semantic, and (hook only)
  visual lanes with their commit boundaries and coverage accounting; dynamic
  batching policy at the pipeline seam; the embedding-cache protocol (lookup,
  write ordering, reuse on rename/copy, invalidation); startup reconcile and the
  gated OS-journal accelerators; crash recovery and shutdown; the governor's
  modes, ceilings, and power policy; typed events, errors, and privacy for all of
  it; the `seeky-engine`/`seeky-store` interfaces the pipeline needs.
- **Out and owned elsewhere:** storage layout, schema spine, writer actor,
  snapshots, generation lifecycle, promotion, GC, disk thresholds, and cache
  table shape (SPEC-0006 — this spec adds only the job and cache *protocol*
  refinements it needs, §4.6); model manifest, sessions, provider selection,
  parity-on-load (SPEC-0005, SPEC-0012); extraction, normalization, language ID,
  chunking (SPEC-0008); OCR packs and OCR budgets (SPEC-0009); the watcher's OS
  mechanics and debounce (ADR-0005, `notify`); UI controls and strings
  (SPEC-0014 v2, WP-7.4); ranking behavior (SPEC-0010+).

## 3. Requirements (EARS)

Requirements are grouped by work package; each group heading names the WP so an
implementer can pick its rows. **IDs are stable**: R1–R8 were fixed by the
partial draft v0.1 and are not renumbered, because SPEC-0006 §6.3 cites
SPEC-0007-R7. New requirements continue from R9.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Governor modes (WP-3.1)** | | |
| SPEC-0007-R1 | The governor shall run in exactly one of the modes `default`, `full_speed`, or `paused`, and shall start every engine session in `default`, or in `paused` when the user paused indexing before the last shutdown. | unit `governor_starts_in_default_or_persisted_pause`; `full_speed_is_never_restored_after_restart` | Open |
| SPEC-0007-R2 | While in `default`, the governor shall run indexing at background priority under the configured CPU-share cap, shall not select a discrete GPU for indexing, and, on battery, shall prefer the most energy-efficient validated provider or pause semantic indexing as configured. | unit with fake power source and fake providers `default_mode_never_selects_discrete_gpu`, `battery_prefers_efficient_provider` | Open |
| SPEC-0007-R3 | When the user requests full speed, the governor shall lift the background priority and CPU-share cap, allow larger batches, and allow the fastest validated provisioned provider for indexing, including a discrete GPU. | unit `full_speed_allows_fastest_validated_provider`; integration with fake `TextEmbedder` timing `full_speed_raises_thread_priority_and_batch_bounds` | Open |
| SPEC-0007-R4 | When the semantic and lexical backlogs are drained, the user turns full speed off, or the engine restarts, the governor shall return from `full_speed` to `default`. | unit `full_speed_ends_when_backlog_drains`, `full_speed_toggle_off_returns_default`, `restart_never_restores_full_speed` | Open |
| SPEC-0007-R5 | If AC power is lost while in `full_speed`, then the governor shall return to `default` and emit a mode-change event with reason `power_lost`. | unit with fake power source `ac_loss_ends_full_speed` | Open |
| SPEC-0007-R6 | While in any mode, the governor shall let interactive queries preempt indexing so that S5 holds. | benchmark gate S5 in both `default` and `full_speed`; integration `queued_batch_yields_to_interactive_query` | Open |
| SPEC-0007-R7 | The governor shall never change the active model, start a download, or start a reindex as a consequence of a mode change or of detected hardware. | unit `mode_change_keeps_model_and_generation`; inspection | Open |
| SPEC-0007-R8 | When the mode changes, the engine shall emit a typed event carrying the new mode, the reason (`user`, `backlog_drained`, `power_lost`, `restart`), and whether the machine is on battery, so the UI never parses strings. | unit `mode_events_are_typed`, `mode_change_reasons_are_exhaustive` | Open |
| | **Durable jobs and scheduler (WP-3.1)** | | |
| SPEC-0007-R9 | The engine shall represent pending indexing work as durable job rows keyed by `(root, relative path, lane)`, so that each path has at most one pending job per lane; a new change to the same path shall update that row instead of adding another, and every pending job shall survive a process kill and be replayed on the next session. | unit `job_enqueue_is_idempotent_per_path_and_lane`; unit `new_change_updates_one_pending_job`; crash test `pending_jobs_replay_after_kill` | Open |
| SPEC-0007-R10 | A job shall reach exactly one terminal outcome — `done`, `skipped`, or `failed` — and its result shall not depend on the job row for correctness: replaying a job whose data commit already happened shall produce no second lexical write for an unchanged signature and no second embedding for a cached passage; a transient failure shall be retried with exponential backoff up to a configured bound, and a permanent failure shall be recorded once with a typed reason and never retried. | unit `replaying_a_completed_job_writes_nothing_and_embeds_nothing`; unit with fake clock `transient_failure_backs_off_then_succeeds`; unit `permanent_failure_is_recorded_once_with_typed_reason`; unit `attempts_are_bounded_and_exhaustion_is_terminal` | Open |
| SPEC-0007-R11 | The scheduler shall order ready jobs by effective priority — user-opened documents, then recently modified or small files, then watcher-observed changes, then reconcile differences, then the bulk initial scan — shall raise the effective priority of a pending job as it waits, so no job starves, and shall break ties deterministically. | unit `priority_orders_user_open_recent_and_small_before_bulk`; unit with fake clock `aging_prevents_bulk_starvation`; property `scheduler_pop_order_is_deterministic` | Open |
| SPEC-0007-R12 | When indexing is cancelled by the user or by a scope replacement, the engine shall stop at the next batch boundary, leave every unfinished job pending, mark nothing as failed because of the cancellation, and resume those jobs in a later session. | integration `cancel_stops_at_a_batch_boundary_and_leaves_jobs_pending`; integration `cancelled_lane_resumes_without_rework` | Open |
| SPEC-0007-R13 | The engine shall run at most one indexing scheduler per data directory: a second `Engine::open` on a directory already owned shall fail with a typed `EngineError::IndexerBusy` without modifying that directory, and the advisory lock shall be released on shutdown or when the process dies. | integration `second_engine_open_on_the_same_dir_is_refused`; integration `advisory_lock_is_released_on_shutdown_and_on_kill` | Open |
| SPEC-0007-R14 | The engine shall expose a cheap `index_status()` snapshot with the governor mode, per-lane pending and in-flight counts, per-lane pause reason, semantic coverage, cache counters, and the reconcile state, consistent with the durable job rows and computed without reading user files or blocking the pipeline. | unit `index_status_matches_job_rows`; unit `index_status_is_lock_free_and_bounded` (no I/O over user files) | Open |
| | **Two-speed lanes and search isolation (WP-3.2)** | | |
| SPEC-0007-R15 | When a change is accepted, the engine shall commit it in the fast lane without any embedding model: a lexical-only engine (no model provisioned) shall make every supported document findable by file name and by words, and the fast lane shall open no inference session. | integration `lexical_only_engine_makes_files_findable` (no model configured); inspection `fast_lane_opens_no_inference_session` (counting `TextEmbedder` is never constructed on the fast path) | Open |
| SPEC-0007-R16 | The fast lane shall commit, in one store-writer transaction per batch, the file row with its signature, content hash, SimHash, language and length statistics, its filename entry, its passages for every live text chunking, and its lexical postings, so that after the commit the file is name- and word-searchable and the semantic lane can be scheduled from durable state alone. | integration with a counting backend `fast_commit_makes_file_findable_by_name_and_words`; unit `fast_commit_writes_signature_hash_simhash_and_language`; unit `fast_commit_uses_one_writer_transaction_per_batch` | Open |
| SPEC-0007-R17 | The semantic lane shall process files in scheduler order and shall mark a file semantically searchable only when every passage of its chunking in the active generation has a committed vector; a partially committed batch shall count as partial coverage, never as complete. | unit `semantic_coverage_requires_every_passage_committed`; unit `partial_batch_reports_partial_coverage` | Open |
| SPEC-0007-R18 | The pipeline shall never hold a store lock, read snapshot, generation snapshot, or inference session in a way that makes a search wait: a search issued while a semantic batch is being embedded shall return the last committed results without joining the batch. | integration `search_completes_while_semantic_batch_is_embedding` (fake embedder parked on a barrier inside `embed_passages`; no sleeps); benchmark gate S5 | Open |
| SPEC-0007-R19 | When a batch of passages is assembled, the engine shall order it by estimated token length, bound it by the model's and governor's maximum batch size and token budget, pad only to the manifest's declared padding and static-shape bucket, truncate an over-budget passage only as the manifest's truncation rule allows and count it, and produce the same vectors regardless of how the passage set is split into batches. | unit `batch_is_length_sorted_within_count_and_token_bounds`; property `batching_does_not_change_vectors` (deterministic fake embedder); `hw-tests` `real_model_vectors_are_batch_invariant` (manifest parity tolerance); unit `over_budget_passage_is_truncated_per_manifest_and_counted` | Open |
| SPEC-0007-R20 | The pipeline shall bound its own in-flight work with bounded queues between stages, shall apply backpressure to discovery instead of buffering an unbounded number of files or documents, and shall release memory as it goes. | integration `flood_of_changes_bounds_in_flight_units` (counting fake stages); property `pipeline_backpressure_is_bounded` | Open |
| SPEC-0007-R21 | While a generation is `building` for a channel, the engine shall serve that channel's semantic backlog for the `active` generation before the `building` generation's backlog, so a background rebuild never delays the coverage of the generation that answers queries. | integration `active_generation_backlog_outranks_building_generation` (two fake generations, shared counting embedder) | Open |
| | **Embedding cache protocol (WP-3.3)** | | |
| SPEC-0007-R22 | Before embedding a passage the engine shall ask the store's cache for the vector keyed by the active space and the exact embedding-input bytes; on a hit it shall perform no inference for that passage; on a miss it shall embed the passage once and write the vector and its cache entry in one transaction, so a crash never leaves a vector without its cache entry or a cache entry without its vector. | unit with counting embedder `cache_hit_skips_inference`; unit `cache_miss_embeds_once_and_writes_cache_atomically`; crash test `kill_between_embed_and_commit_replays_without_a_second_embedding` | Open |
| SPEC-0007-R23 | When a watched file is renamed or moved and its content is unchanged, the engine shall update its path, title and filename entries without changing its `FileId`, without re-extracting or re-chunking it, and without computing any embedding. | integration `rename_reuses_vectors_and_embeds_nothing` (counting embedder asserts zero passages); benchmark gate I5 | Open |
| SPEC-0007-R24 | When a file is copied, or a new file contains a passage whose embedding input is identical to a cached one in the same space, the engine shall reuse the cached vector and shall not embed that passage again. | integration `copy_of_an_indexed_file_embeds_no_new_passages`; unit `identical_passage_in_two_files_shares_one_cache_entry` | Open |
| SPEC-0007-R25 | If any element of the embedding input recipe changes (heading-path format, normalization, prompt, model space), then the engine shall compute a new cache key and shall never reuse a vector produced under the previous recipe for that passage. | unit `input_recipe_version_change_changes_the_embed_key`; property `cache_never_returns_a_vector_from_another_recipe`; `hw-tests` `space_change_embeds_every_passage_again` | Open |
| SPEC-0007-R26 | The engine shall report per run and in `index_status()` the cache hits, misses, and passages skipped by reuse, without content, so the I5 and cache-hit-rate reports can be produced from engine telemetry. | unit `cache_counters_match_lookup_outcomes`; consumed by `seeky-bench perf` (SPEC-0003-R27) | Open |
| | **Startup reconcile (WP-3.6)** | | |
| SPEC-0007-R27 | When the engine opens, and when a watched root resumes, it shall reconcile the filesystem against stored file signatures, enqueue only the differences (new, changed, missing, renamed), and not extract or embed a file whose signature is unchanged. | integration `reconcile_enqueues_only_differences`; integration with counting extractor `unchanged_file_is_not_extracted_again`; benchmark gate I4 | Open |
| SPEC-0007-R28 | Where the operating system exposes a stable file identity, reconcile shall use it to recognize a rename as a path update of the existing file; where it does not, a rename shall be observed as a delete plus a create and shall still cost zero embeddings through the cache. | integration `rename_detected_by_file_identity_keeps_file_id`; integration `rename_without_identity_reuses_cached_vectors` | Open |
| SPEC-0007-R29 | OS change-journal accelerators shall be disabled by default, shall be enabled only after an accepted ADR with a benchmark report, and shall fall back to the stat walk when unavailable, reset, truncated, or failing, recording the fallback in health; on platforms without an accelerator the reconcile shall always be the parallel stat walk. | unit `journal_accelerator_is_off_by_default`; fault test `journal_failure_falls_back_to_stat_walk`; inspection: no journal code path on the default build without its ADR | Open |
| SPEC-0007-R30 | Reconcile shall be cancellable and resumable: a cancelled reconcile shall leave no duplicate job, and the next reconcile shall complete the walk without re-enqueuing work it already enqueued. | integration `cancelled_reconcile_resumes_without_duplicate_jobs` | Open |
| | **Ceilings: memory, CPU, disk, power (WP-3.1)** | | |
| SPEC-0007-R31 | While the process exceeds the configured memory ceiling, the governor shall pause the semantic and visual lanes, keep the fast lane and search running, emit a typed pause event with reason `memory_pressure`, and resume the paused lanes when usage falls below the recovery threshold. | unit with fake memory gauge `memory_ceiling_pauses_semantic_lane_not_search`; unit `semantic_lane_resumes_below_recovery_threshold`; benchmark gate R3 | Open |
| SPEC-0007-R32 | While in `default`, the governor shall throttle indexing work so that its own CPU time over a measurement window stays at or below the configured share, and in `full_speed` it shall not throttle; interactive query work shall never be counted against or blocked by the indexing share. | unit with fake CPU meter `default_mode_respects_indexing_cpu_share`; unit `full_speed_does_not_throttle`; inspection: the query pool holds no governor token | Open |
| SPEC-0007-R33 | If the store reports a full or low disk, then the pipeline shall pause without losing jobs, keep search serving, and resume automatically when writes are accepted again; a paused pipeline shall not retry in a tight loop. | integration with fake `DiskSpace` `disk_full_pauses_indexing_and_search_continues`; unit with fake clock `paused_pipeline_retries_on_a_backoff` | Open |
| SPEC-0007-R34 | While the governor is `paused`, the engine shall start no new extraction and no new embedding, shall keep every already committed file searchable in every stage its index supports, and shall resume pending jobs, not restart them, when the user resumes. | integration `pause_stops_new_work_and_keeps_search`; integration `resume_continues_pending_jobs` | Open |
| | **Engine contract: events, errors, crash, privacy (WP-3.1; every lane)** | | |
| SPEC-0007-R35 | The engine shall report index activity only through typed variants that carry lane, counts, durations, identifiers and a typed reason — never a full path, never a file name, never content — so a UI can render progress without parsing strings. | unit `index_events_are_typed_and_carry_lane_and_reason`; unit `progress_events_carry_ids_and_counts_only` | Open |
| SPEC-0007-R36 | The pipeline shall report failures only through the typed variants of `IndexerError` and the existing `StoreError`/`InferError`/`ExtractError`, shall not panic on a malformed, vanished, locked, or unreadable file, and shall have no free-text catch-all variant. | unit `pipeline_errors_are_typed_without_free_text`; unit `unreadable_and_vanished_files_yield_typed_outcomes`; inspection of the enums | Open |
| SPEC-0007-R37 | If the process is killed during a fast-lane commit, a semantic batch, or a reconcile, then on the next open every committed file shall be present exactly once, no committed vector shall be lost, and the interrupted work shall be replayed by jobs without duplicating a lexical write or an embedding already cached. | crash tests `kill_during_fast_commit_replays_job`, `kill_during_semantic_batch_keeps_vectors_and_replays`, `kill_during_reconcile_finishes_on_next_open` | Open |
| SPEC-0007-R38 | On shutdown the engine shall cancel the lanes, finish or abandon the in-flight batch within the configured budget, leave unfinished work as pending jobs, and never lose committed data. | integration `shutdown_finishes_or_requeues_within_budget`; unit `shutdown_never_loses_a_committed_file` | Open |
| SPEC-0007-R39 | No `IndexerError` display text, `Debug` text, or `tracing` span field or event emitted by the pipeline shall contain document or passage text, a file name, a root or file path, the data-directory path, or a query; fields are limited to identifiers, kinds, counts, sizes, sequence numbers, and durations. | unit `indexer_errors_contain_no_sentinels` (every variant constructed from sentinel fixtures); unit `indexer_spans_contain_no_sentinels` (capturing `tracing-subscriber` layer) | Open |

Status: `Open` → `Implemented` (code and its test merged; the WP is named, for
example `Implemented (WP-3.1)`) → `Verified` (benchmark gate passed; report
linked). The commit that implements or verifies a requirement updates its row;
the header status and the [specs index](README.md#index) follow (README rule 6).

## 4. Interfaces

Signatures are normative in shape; private helper names are not. Public types
live in `seeky-core` unless stated, and `seeky-core` keeps its dependency limit
(`serde` + `thiserror`, SPEC-0001-R14).

### 4.1 Job model (`seeky-core::indexing`)

```rust
pub struct JobId(pub i64);
pub struct RelPath(pub String);              // root-relative, '/' separators (SPEC-0002 §9.5.5)

pub enum Lane { Fast, Semantic, Visual }
pub enum JobState { Pending, Done, Skipped, Failed }
pub enum JobTrigger { UserOpened, UserReindex, Watcher, Reconcile, BulkScan, GenerationBuild }

pub struct IndexJob {
    pub id: JobId,
    pub root_id: RootId,
    pub rel_path: RelPath,
    pub lane: Lane,
    pub state: JobState,
    pub trigger: JobTrigger,
    pub priority: i32,                        // effective, lower runs first
    pub generation: Option<GenerationId>,     // semantic lane: the generation to fill
    pub attempts: u32,
    pub not_before_ms: Option<i64>,
    pub last_error: Option<JobErrorKind>,
    pub enqueued_at_ms: i64,
}

/// Typed, privacy-safe failure classes. No free text, no path, no message.
pub enum JobErrorKind {
    Encrypted, Unsupported, Binary, TooLarge, Empty, ImageOnly, Corrupt, Timeout,
    MemoryLimit, Panic, PermissionDenied, Vanished, Io, Busy,
    ModelUnavailable, Store, Inference,
}

pub enum JobOutcome { Done { passages: u32, embedded: u32, cached: u32 }, Skipped { reason: JobErrorKind }, Failed { reason: JobErrorKind, attempts: u32 } }
```

A job is a **work item, not a transaction**: `done` means "the data for this
version of the path is committed", and correctness never depends on it (§5.2).

### 4.2 Change set and scheduler (`seeky-engine`)

```rust
pub struct FileKey(pub [u8; 16]);   // OS identity: (volume, file index) or (dev, ino); absent when unavailable

pub enum ChangeKind { Created, Modified, Removed, Renamed { from: RelPath } }
pub struct FileChangeEvent {
    pub root_id: RootId,
    pub rel_path: RelPath,
    pub kind: ChangeKind,
    pub observed_at_ms: i64,
    pub file_key: Option<FileKey>,
}

pub struct Scheduler { /* Arc<inner> */ }
impl Scheduler {
    pub fn submit(&self, change: FileChangeEvent);            // never blocks on I/O
    pub fn submit_batch(&self, changes: &[FileChangeEvent]);   // watcher / reconcile batch
    pub fn cancel(&self, scope: &ReindexScope);                // cooperative
    pub fn status(&self) -> IndexStatus;                       // cheap snapshot (R14)
    pub fn shutdown(&self, budget: std::time::Duration) -> ShutdownReport;
}

pub enum ReindexScope { All, Root(RootId), Path { root: RootId, rel_path: RelPath }, MissingOnly }
```

`Scheduler::submit` is the pipeline's only ingress: the watcher (ADR-0005),
startup reconcile, a user `reindex`, and the generation manager all submit
changes; nothing writes a job row directly.

### 4.3 Governor (`seeky-core`, driven by `seeky-engine`)

```rust
pub enum GovernorMode { Default, FullSpeed, Paused }
pub enum ModeChangeReason { User, BacklogDrained, PowerLost, Restart }
pub enum PowerSource { Ac, Battery, Unknown }

pub struct GovernorCeilings {
    pub cpu_share_percent: u8,          // of one core-equivalent set; §4.7
    pub memory_ceiling_bytes: u64,      // 0 = derive from the R3 budget
    pub memory_recovery_percent: u8,    // hysteresis, default 90
    pub battery_behavior: BatteryBehavior, // 0 only meaningful in default mode
}
pub enum BatteryBehavior { PreferEfficient, PauseSemantic }

pub struct GovernorStatus {
    pub mode: GovernorMode,
    pub reason: ModeChangeReason,
    pub power: PowerSource,
    pub indexing_provider: ProviderId,  // chosen for the indexing workload (SPEC-0012)
    pub ceilings: GovernorCeilings,
    pub allow_discrete_gpu: bool,
}

pub trait PowerStatus: Send + Sync { fn current(&self) -> PowerSource; } // real + fake (tests)

impl Governor {
    pub fn set_mode(&self, mode: GovernorMode) -> Result<GovernorStatus, IndexerError>;
    pub fn status(&self) -> GovernorStatus;
    /// The constraint set the governor hands to the lanes and to `seeky-infer`.
    pub fn hint(&self) -> GovernorHint;    // seeky-core::infer, already defined by WP-2.1
}
```

`GovernorHint { indexing_threads, indexing_max_batch_size,
indexing_max_batch_tokens, allow_discrete_gpu }` is the only channel from the
governor to inference: the governor passes constraints, the provider layer
(SPEC-0012) makes the measured choice.

### 4.4 Status and events

```rust
pub struct LaneStatus {
    pub lane: Lane,
    pub pending: u64,
    pub in_flight: u64,
    pub failed: u64,
    pub throughput_per_s: f32,          // EWMA; 0 when idle
    pub paused: Option<PauseReason>,
}
pub enum PauseReason {
    UserPaused, BatteryPolicy, MemoryPressure, DiskFull, WritesPaused,
    ModelUnavailable, ProviderUnavailable, GenerationNotReady,
}

pub struct CoverageSummary {
    pub files_total: u64,
    pub files_semantic_complete: u64,
    pub files_semantic_partial: u64,
    pub passages_total: u64,
    pub passages_embedded: u64,
}

pub struct CacheCounters { pub hits: u64, pub misses: u64, pub passages_reused: u64 }

pub enum ReconcileState { Idle, Walking { scanned: u64 }, JournalReplay { since: i64 }, Failed { reason: JobErrorKind } }

pub struct IndexStatus {
    pub governor: GovernorStatus,
    pub lanes: [LaneStatus; 3],
    pub coverage: CoverageSummary,
    pub cache: CacheCounters,
    pub reconcile: ReconcileState,
    pub queued_since_ms: Option<i64>,
}

pub enum IndexerEvent {
    ModeChanged { status: GovernorStatus, reason: ModeChangeReason },
    Progress { lane: Lane, done: u64, total: u64 },
    JobFinished { lane: Lane, outcome: JobOutcome },
    LanePaused { lane: Lane, reason: PauseReason },
    LaneResumed { lane: Lane },
    BacklogDrained { lane: Lane },
    ReconcileFinished { scanned: u64, enqueued: u64, duration_ms: u64 },
}
```

`PauseReason` has no variant for leaving `full_speed`: that is a mode change
(`ModeChanged`), not a pause. Implementers must not add a free-text `detail`
field (R39).

### 4.5 Engine API additions

These are **additive** and land as SPEC-0002 v2 §10 (see §7 Q1). No v1 signature
or payload changes (SPEC-0002-R25; `IndexProgress` and `EngineStatus.health`
keep their v1 shape and become a projection of `IndexStatus`).

```rust
impl Engine {
    pub fn set_governor_mode(&self, mode: GovernorMode) -> Result<GovernorStatus, EngineError>;
    pub fn governor_status(&self) -> GovernorStatus;
    pub fn index_status(&self) -> IndexStatus;
    pub fn reindex(&self, scope: ReindexScope) -> Result<JobHandle, EngineError>;
    pub fn subscribe_index(&self) -> IndexerEventReceiver;   // v2; v1 keeps EngineEvents
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    // … v1 and SPEC-0006 variants unchanged …
    #[error("indexer already running for this data directory")] IndexerBusy,
    #[error("governor mode rejected: {0:?}")]                    GovernorRejected(ModeRejectReason),
}
pub enum ModeRejectReason { UnsupportedInThisBuild }  // no free text
```

`JobHandle` mirrors the v1 `IndexSummary` completion shape (counts, cancelled
flag) and adds `scope`, so the shell can await a user reindex without a new
streaming API.

### 4.6 Store additions (`seeky-store`)

The storage layout, writer actor, and generation lifecycle stay SPEC-0006's. This
spec adds the job semantics that SPEC-0006 §4.2 only sketched (its §7 Q12
allows this through a migration) and one combined embedding-commit command.

```rust
// Migration v3 (SPEC-0006 R3 rules apply: one IMMEDIATE transaction, user_version).
// jobs is recreated with its rows preserved:
//   UNIQUE (root_id, rel_path, lane)  replaces UNIQUE (root_id, rel_path)
//   adds: lane TEXT NOT NULL, state TEXT NOT NULL, trigger TEXT NOT NULL,
//         generation_id INTEGER NULL, enqueued_at INTEGER NOT NULL,
//         updated_seq INTEGER NOT NULL, last_error_kind TEXT NULL

impl WriterHandle {
    pub fn submit(&self, cmd: WriteCommand) -> Result<Pending<ChangeSeq>, StoreError>;
}
pub enum WriteCommand {
    // … SPEC-0006 §4.5 commands unchanged …
    EnqueueJobs(Vec<NewJob>),
    /// Fast lane: the file data, its passages for each live chunking, and the
    /// job completion, in ONE transaction (R16, R37).
    CommitFile { file: FileRecord, passages: Vec<PassageRecord>, jobs_done: Vec<JobId> },
    /// Semantic lane: cache entries and vectors in ONE transaction (R22).
    CommitEmbeddings { generation: GenerationId, entries: Vec<EmbeddedUnit> },
    FinishJob { id: JobId, outcome: JobOutcome },
    PruneJobs { root_id: RootId, keep_lanes: bool },
}

pub struct NewJob { pub root_id: RootId, pub rel_path: RelPath, pub lane: Lane,
                    pub trigger: JobTrigger, pub priority: i32,
                    pub generation: Option<GenerationId>, pub enqueued_at_ms: i64 }
pub struct EmbeddedUnit { pub unit: UnitRef, pub parity_group: String,
                          pub input: String /* cache preimage; never logged */,
                          pub values: Vec<f32> }

impl ReadSnapshot {
    pub fn ready_jobs(&self, lane: Lane, limit: usize) -> Result<Vec<IndexJob>, StoreError>;
    pub fn job_counts(&self) -> Result<JobCounts, StoreError>;
    pub fn lookup_embeddings(&self, space_key: &str, reqs: &[EmbedRequest])
        -> Result<Vec<CacheLookup>, StoreError>;
}
pub struct EmbedRequest { pub unit: UnitRef, pub input: String }
pub enum CacheLookup { Hit(Arc<[f32]>), Miss }

impl Store {
    pub fn acquire_instance_lock(&self) -> Result<InstanceGuard, StoreError>; // R13
}
```

`lookup_embeddings` takes the cache preimage and returns hits, so the engine never
computes or inspects cache keys: `blake3(preimage)` and the `(space_key,
embed_key)` scoping stay inside `seeky-store` (SPEC-0006 §4.3, R32). A
`CommitEmbeddings` insert for a key that appeared concurrently is an idempotent
upsert of an identical vector.

### 4.7 Configuration keys

Every key has one owner; a default change follows the benchmark that owns it.

| Key | Default | Owner |
|---|---|---|
| `indexing.jobs.max_attempts` | 5 | WP-3.1 |
| `indexing.jobs.backoff_base_ms` / `backoff_cap_ms` | 500 / 60000 | WP-3.1 |
| `indexing.jobs.aging_ms` | 60000 (one priority step per minute waited) | WP-3.1 |
| `indexing.coalesce_ms` | 250 (a second change within the window replaces the first) | WP-3.1 (with ADR-0005 debounce) |
| `indexing.reconcile.parallelism` | `max(2, min(8, physical_cores / 2))` | WP-3.6 (I4) |
| `indexing.reconcile.journal` | `off` | WP-3.6, enabled only by ADR (§7 Q7) |
| `indexing.reconcile.full_walk_every_hours` | 168 | WP-3.6 |
| `indexing.governor.cpu_share_percent` | 50 | WP-8.5 energy report |
| `indexing.governor.memory_ceiling_bytes` | 0 → derived from R3 | WP-8.5 (R3) |
| `indexing.governor.battery_behavior` | `prefer_efficient` | WP-8.5 |
| `indexing.semantic.max_in_flight_files` | 2 | WP-3.2 (R3) |
| `indexing.semantic.max_batch_files` | 1 (batching is intra-file per R19) | WP-3.2 |
| `indexing.semantic.max_batch_tokens` | from the manifest; governor caps it | SPEC-0005 manifest |
| `indexing.shutdown_budget_ms` | 2000 | WP-3.1 |
| `store.writer.max_batch_units` / `max_batch_ms` | 512 / 500 (SPEC-0006) | WP-3.2 (I1) |
| `indexing.visual.*` | not present until a visual channel exists | SPEC-0016 |

`full_speed` has no persisted key by design (ADR-0025 item 4). `paused` is
persisted as a boolean user setting, not as a governor mode string.

## 5. Behavior details

### 5.1 Governor modes

```text
            user: full speed                backlog drained / user off /
  default ───────────────────► full_speed ── AC lost / restart ──► default
     ▲  │                          │
     │  └──── user: pause ───► paused ◄──── user: pause ────┘
     └──────── user: resume ──────┘
```

- `paused` stops the fast, semantic, and visual lanes from starting new work;
  already committed files stay searchable in every stage their index supports.
  Folder-level watching is a separate control (WP-7.4): with watching off, no
  new change is submitted, while queued jobs for that root are dropped and the
  existing index stays.
- Starting `full_speed` on battery is allowed; `GovernorStatus.power` reports
  `Battery` so the UI can say so, and the ceiling in `hint()` still governs
  memory and disk.
- Provider choice per workload follows ADR-0025 items 1–3 through the SPEC-0012
  provider layer; the governor only passes the mode, the power source, and
  `allow_discrete_gpu` as constraints. It never names a provider itself.
- `full_speed` ends on the first of: both the fast and semantic backlogs drained
  and no job `not_before` a future instant (`BacklogDrained`), the user turning it
  off (`User`), AC loss (`PowerLost`), and process exit (`Restart`; never
  restored).
- Mode transitions are cheap and idempotent: setting the current mode is a no-op
  that emits no event; an unknown/unsupported mode in this build is rejected with
  `GovernorRejected(UnsupportedInThisBuild)`.

### 5.2 Durable jobs

**Identity and coalescing.** One row per `(root, rel_path, lane)`. A change whose
path already has a `pending` row updates it: the trigger escalates (a watcher
change becomes a user-triggered job if the user opened the file), the priority is
recomputed, `attempts` resets to 0 (the file version changed, so the previous
failure may be gone), and `not_before_ms` clears. A change whose path has a
`done` row inserts a new `pending` row only if the new observed signature differs
from the committed one; otherwise it is a no-op.

**States.**

```text
  (change) ─► pending ──commit ok────────► done
                 │  ▲
                 │  └── backoff (not_before) ── transient failure
                 ├── permanent reason ───────► skipped   (health, never retried)
                 └── attempts exhausted ─────► failed    (health, never retried)
```

`skipped` and `failed` differ only in cause: `skipped` is a permanent property of
the file (encrypted, binary, unsupported, too large, empty, image-only without
the OCR pack, timeout at the deadline, memory cap), `failed` is a transient class
that exhausted its attempts (store busy, model unavailable, I/O on a removable
volume). Both are terminal and both are reported once. A later change to the same
path re-arms the job. `ImageOnly` keeps the file's row and filename entry so the
file stays findable by name (SPEC-0008 R8, R24).

**Idempotency without a transactional claim.** The scheduler reads ready jobs
from a read snapshot, keeps in-flight IDs in memory, and never needs an atomic
claim, because the advisory instance lock (R13) guarantees a single scheduler and
because a replay is harmless:

- Fast lane: the committed `files` signature is the guard. A replay whose
  observed signature equals the committed one writes nothing and finishes the
  job.
- Semantic lane: the cache and `vector_entries` are the guard. A replay whose
  passages are all cached or already mapped embeds nothing.
- Reconcile: job enqueuing is idempotent per `(root, rel_path, lane)`.

**Latest change wins.** While a job for version *v1* is in flight, a change
observed as *v2* updates the row. When the in-flight result returns, the
scheduler compares the result's observed signature with the row's: if they
differ, the result is committed (it is still a consistent older version, never
torn) and the job is re-armed for *v2*; if they match, the job finishes
normally. Nothing older than the committed version is ever written.

**Priority.** Effective priority is an integer; lower runs first:

| Band | Trigger |
|---|---|
| 0 | user-opened document not yet indexed, user `reindex` of one path |
| 1 | watcher change to a file modified in the last 5 minutes, or smaller than 1 MiB |
| 2 | other watcher-observed changes |
| 3 | startup/reconcile differences |
| 4 | bulk initial scan and full `reindex` |

Aging subtracts one band per `indexing.jobs.aging_ms` waited, floored at band 0
for user-triggered jobs and at 1 for bulk jobs (so bulk can never outrank a live
user change). Tie-break: `(effective_priority, enqueued_at_ms, id)`.

**Backoff.** Attempt *n* waits `min(base * 4^(n-1), cap)` with ±20 % seeded jitter
(the seed is fixed in tests and injected through the fake clock, so tests are
deterministic). A job in backoff is not ready; a drain is not "backlog drained"
while any job is in backoff.

**Cancellation.** `cancel(scope)` sets a token the lanes check between batches
and between files. Cancelled jobs keep their state (`pending`), keep their
attempts, and the scope's job is re-armed at its original priority on the next
submit or reconcile.

### 5.3 Two-speed lanes

```text
submit(change)
   │
   ▼
fast lane (no model): stat → signature → extract → normalize → chunk
   │                    └─ one CommitFile txn: file row, passages (all live
   │                       chunkings), lexical postings, filename entry,
   │                       content hash, SimHash, language, jobs_done
   ▼  (file is now name- and word-searchable)
semantic job (only if the active text generation has a space recipe)
   │  passages → embedding input → cache lookup
   ├─ hit  ──────────────────────────────► CommitEmbeddings (cache no-op, vector)
   └─ miss ─► length-sorted batch → embed → CommitEmbeddings (cache + vector)
   ▼  (file is semantically searchable when every passage is committed)
```

- **Commit boundaries.** One `CommitFile` per file (batched by the writer into
  ≤ `max_batch_units` / ≤ `max_batch_ms`, SPEC-0006 R8). The fast lane never
  joins a semantic batch and never waits for the model.
- **Coverage.** A file is `semantic_complete` for a generation when the number of
  `vector_entries` for its passages equals its passage count for that generation's
  chunking; anything else is `semantic_partial` and is reported, never hidden.
  Coverage counts only units present in the same `commit_seq` (deleted files never
  count, mirroring SPEC-0006 R35).
- **Extraction/chunking inputs** come from SPEC-0008; the pipeline treats them as
  pure functions of (bytes, recipe) and caches nothing about them beyond what the
  store keeps.
- **Visual lane hook.** `Lane::Visual` exists in the API so a visual channel
  (ADR-0023, SPEC-0016) can be scheduled below the semantic lane with its own
  budgets. Until a visual channel exists, the lane is `Absent`, reports zero
  counts, and the pipeline never opens a vision session (SPEC-0006 R28).
- **Generation builds.** A `building` generation enqueues `Semantic` jobs with its
  `generation_id`; the scheduler runs them behind the active generation's
  backlog (R21). A generation that cannot be built (model unavailable) pauses
  those jobs with `PauseReason::ModelUnavailable` and does not affect the active
  one.

### 5.4 Dynamic batching

Batch assembly is a pure function of the ready passage set, the `GovernorHint`,
and the model descriptor:

1. Take up to `hint.indexing_max_batch_size` passages from the head of the lane's
   order (R17), i.e. one file at a time.
2. Sort that window by estimated token length (ascending).
3. Split it into consecutive windows whose summed estimate is
   ≤ `hint.indexing_max_batch_tokens`.
4. For a static-shape provider, round every window up to the smallest declared
   bucket (SPEC-0005 manifest `shape`); for a dynamic-shape provider, pad to the
   longest passage in the window using the manifest pad token and side.
5. Embed, then restore the original passage order before writing.

Rules: padding never changes a vector beyond the manifest parity tolerance
(R19); one passage longer than the model budget is truncated only through the
manifest truncation rule, is counted in `JobOutcome`/`IndexStatus` telemetry, and
is flagged in the WP-3.4 truncation report (SPEC-0008 R20); batching is
deterministic so the same passage set produces the same batch boundaries and the
same cache-key sequence.

### 5.5 Embedding cache protocol

- **Preimage.** The embedding input is exactly SPEC-0008's recipe output
  (in-document heading path + passage text, versioned by
  `input_recipe_version`). The file name and path are never in it, which is what
  makes I5 possible.
- **Key.** `embed_key = blake3(preimage)`, scoped by the generation's `space_key`
  (SPEC-0006 §4.3, R32). Precision and provider are not in the key; they are in
  the parity group, so variants that passed parity share vectors (ADR-0019
  decision 7).
- **Ordering.** `CommitEmbeddings` writes cache rows and vector entries in one
  transaction. A crash therefore leaves both or neither; there is no state in
  which a vector exists that a later generation cannot reuse.
- **Reuse.** Cache hits skip inference entirely. The same preimage in a different
  file, a copy, a rename, a new chunking with identical text, or a new generation
  of the same space hits the same row. GC of cache rows is SPEC-0006 R37's; this
  spec only requires that a live generation's rows are never collected.
- **Invalidation.** A new `input_recipe_version`, normalization version, prompt
  template, or model space produces a different preimage or a different
  `space_key`, so old vectors are unreachable rather than wrong. There is no
  in-place migration of cached vectors.

### 5.6 Startup reconcile

On `Engine::open` (after SPEC-0006 §5.5 steps) and on watcher resume:

1. **Walk.** A bounded parallel stat walk of every watched root
   (`indexing.reconcile.parallelism`), applying exclusions during the walk (no
   descent into ignored directories). Linux always uses this walk.
2. **Compare.** For each file, compare `(size, modified_ns, file_key)` with the
   `files` row. Equal → unchanged, no job. Different → `Modified`. Absent →
   `Created`.
3. **Identity.** With a `FileKey`, a `(size, mtime, key)` match under another path
   in the same root is a rename: one `RenameFile` write (path, title, filename
   entry) and no extraction, chunking, or embedding (R23, R28). Without a
   `FileKey`, the old path is deleted and the new one created; the cache still
   makes it free of embeddings.
4. **Missing.** Rows under the root whose absolute path was not seen are deleted
   (stale entries leave search). A path that reappears later is a normal create.
5. **Journal accelerators** (Windows USN, macOS FSEvents) may replace step 1 only
   when enabled by an accepted ADR with a report: replay from the last recorded
   position, enqueue the deltas, then run the stat walk anyway on a schedule
   (`indexing.reconcile.full_walk_every_hours`, default one week) because a
   journal can be reset or truncated. Any journal error → stat walk, recorded in
   `ReconcileState::Failed { reason }` until the walk succeeds.
6. **Progress and cancellation.** The walk publishes `ReconcileFinished` on
   completion; cancellation leaves enqueued jobs valid and the next run continues
   from a fresh walk without duplicates.

Reconcile never runs while the governor is `paused`; it is deferred to resume.

### 5.7 Crash recovery and shutdown

Durability boundaries are the two store commits: `CommitFile` and
`CommitEmbeddings`. Everything else (job rows, coverage counters, throughput
EWMA) is derived or advisory.

| Moment of kill | On next open |
|---|---|
| before `CommitFile` | job still `pending`; replay re-extracts; nothing was visible |
| inside `CommitFile` | SPEC-0006 R16 atomicity: old or new version; job replayed (harmless) |
| after `CommitFile`, before `FinishJob` | job replayed; signature matches; no lexical write, no embedding |
| inside `CommitEmbeddings` | both or neither; replay re-embeds only cache misses |
| inside a reconcile walk | next open walks again; enqueue is idempotent |
| after `full_speed` was on | starts in `default` (R1/R4) |

Shutdown: `Scheduler::shutdown(budget)` cancels the lanes, waits up to
`indexing.shutdown_budget_ms` for the in-flight batch, finishes it if it lands in
time, otherwise abandons it (the vectors are simply not written) and leaves the
jobs pending; then the store's writer drains (SPEC-0006 §5.1) and the instance
lock is released. `full_speed` is never persisted.

### 5.8 Ceilings

- **CPU.** In `default`, the indexing pools are set to OS background priority
  where the platform has it, and a token bucket limits the CPU time consumed by
  indexing threads over a 1 s window to `cpu_share_percent` of the cores the
  governor granted. Query threads are never charged to the bucket. In
  `full_speed` the bucket is removed and priority is normal.
- **Memory.** The ceiling is `memory_ceiling_bytes`, or when 0, the R3 budget
  (1.5 GB peak) minus a reserve for the query path and the webview. Enforcement
  is two-sided: in-flight accounting bounds what the pipeline can allocate, and a
  periodic gauge (RSS read through a trait, faked in tests) pauses the semantic and
  visual lanes above the ceiling and resumes below `memory_recovery_percent`. The
  fast lane and search are never paused for memory.
- **Disk.** The pipeline reacts to `StorageEvent::{DiskFull, LowDisk}` and
  `StoreError::{DiskFull, WritesPaused}` by pausing, and resumes on
  `resume_writes()`; job rows survive (R33). Build-time disk refusal is
  SPEC-0006 R39's.
- **Power.** `PowerStatus` is a trait so tests inject AC/battery/unknown. On
  battery in `default`, `prefer_efficient` passes `allow_discrete_gpu = false`
  and lets SPEC-0012 choose the most energy-efficient validated provider;
  `pause_semantic` pauses only the semantic lane. `full_speed` may use a discrete
  GPU even on battery (ADR-0025 item 4), and AC loss ends it (R5). A platform
  without a power API reports `Unknown`, which behaves as AC and is visible in
  status; it never pauses.
- **Thermal.** No thermal sensor requirement in 1.0; heat is managed through the
  CPU-share cap and background priority (ADR-0016).

### 5.9 Events, errors, privacy

- Spans: `index.submit`, `index.reconcile`, `index.job` (fields `lane`,
  `trigger`, `outcome_kind`, counts, durations), `index.fast`, `index.semantic`,
  `index.batch` (batch size, tokens, hits, misses), `index.cache` (hits, misses),
  `index.governor` (mode, reason, power), `index.shutdown`.
- Forbidden in any span field, event, error, or status payload: text, file name,
  root or file path, data-directory path, query, model file path (R39). `DocId`
  and `RootId` are opaque identifiers and are allowed; `RelPath` is a path and is
  allowed **only** in persisted job rows, never in observability output.
- `IndexProgress` (SPEC-0002 v1) keeps its path field because v1's shell displays
  it; the v2 events do not carry it, and the UI resolves a display name through
  the existing document APIs (SPEC-0014 v2). This is a documented divergence, not
  a new leak: v1 behavior is frozen by SPEC-0002-R25.

## 6. Acceptance

### 6.1 Tests

Written first, hardware-free unless marked. Fixtures are synthetic and live in
`crates/seeky-engine/tests/fixtures/` and `crates/seeky-store/tests/fixtures/`;
crash tests re-invoke the test binary with an environment variable selecting a
fail point (the pattern SPEC-0006 R16 already uses). Time, power, memory, disk,
CPU meters, and the `TextEmbedder` are injected fakes; no test sleeps.

| Test | Layer | Requirements |
|---|---|---|
| `governor_starts_in_default_or_persisted_pause`, `full_speed_is_never_restored_after_restart` | unit | R1 |
| `default_mode_never_selects_discrete_gpu`, `battery_prefers_efficient_provider` | unit | R2 |
| `full_speed_allows_fastest_validated_provider`, `full_speed_raises_thread_priority_and_batch_bounds` | unit / integration | R3 |
| `full_speed_ends_when_backlog_drains`, `full_speed_toggle_off_returns_default`, `restart_never_restores_full_speed` | unit | R4 |
| `ac_loss_ends_full_speed` | unit | R5 |
| `queued_batch_yields_to_interactive_query`; gate S5 | integration / bench | R6 |
| `mode_change_keeps_model_and_generation` + inspection | unit / inspection | R7 |
| `mode_events_are_typed`, `mode_change_reasons_are_exhaustive` | unit | R8 |
| `job_enqueue_is_idempotent_per_path_and_lane`, `new_change_updates_one_pending_job`, `pending_jobs_replay_after_kill` | unit / crash | R9 |
| `replaying_a_completed_job_writes_nothing_and_embeds_nothing`, `transient_failure_backs_off_then_succeeds`, `permanent_failure_is_recorded_once_with_typed_reason`, `attempts_are_bounded_and_exhaustion_is_terminal` | unit | R10 |
| `priority_orders_user_open_recent_and_small_before_bulk`, `aging_prevents_bulk_starvation`, `scheduler_pop_order_is_deterministic` | unit / property | R11 |
| `cancel_stops_at_a_batch_boundary_and_leaves_jobs_pending`, `cancelled_lane_resumes_without_rework` | integration | R12 |
| `second_engine_open_on_the_same_dir_is_refused`, `advisory_lock_is_released_on_shutdown_and_on_kill` | integration | R13 |
| `index_status_matches_job_rows`, `index_status_is_lock_free_and_bounded` | unit | R14 |
| `lexical_only_engine_makes_files_findable`; inspection `fast_lane_opens_no_inference_session` | integration / inspection | R15 |
| `fast_commit_makes_file_findable_by_name_and_words`, `fast_commit_writes_signature_hash_simhash_and_language`, `fast_commit_uses_one_writer_transaction_per_batch` | integration / unit | R16 |
| `semantic_coverage_requires_every_passage_committed`, `partial_batch_reports_partial_coverage` | unit | R17 |
| `search_completes_while_semantic_batch_is_embedding`; gate S5 | integration / bench | R18 |
| `batch_is_length_sorted_within_count_and_token_bounds`, `batching_does_not_change_vectors`, `real_model_vectors_are_batch_invariant` (`hw-tests`), `over_budget_passage_is_truncated_per_manifest_and_counted` | unit / property / hw | R19 |
| `flood_of_changes_bounds_in_flight_units`, `pipeline_backpressure_is_bounded` | integration / property | R20 |
| `active_generation_backlog_outranks_building_generation` | integration | R21 |
| `cache_hit_skips_inference`, `cache_miss_embeds_once_and_writes_cache_atomically`, `kill_between_embed_and_commit_replays_without_a_second_embedding` | unit / crash | R22 |
| `rename_reuses_vectors_and_embeds_nothing`; gate I5 | integration / bench | R23 |
| `copy_of_an_indexed_file_embeds_no_new_passages`, `identical_passage_in_two_files_shares_one_cache_entry` | integration / unit | R24 |
| `input_recipe_version_change_changes_the_embed_key`, `cache_never_returns_a_vector_from_another_recipe`, `space_change_embeds_every_passage_again` (`hw-tests`) | unit / property / hw | R25 |
| `cache_counters_match_lookup_outcomes`; consumed by `seeky-bench perf` | unit | R26 |
| `reconcile_enqueues_only_differences`, `unchanged_file_is_not_extracted_again`; gate I4 | integration / bench | R27 |
| `rename_detected_by_file_identity_keeps_file_id`, `rename_without_identity_reuses_cached_vectors` | integration | R28 |
| `journal_accelerator_is_off_by_default`, `journal_failure_falls_back_to_stat_walk` + inspection | unit / fault | R29 |
| `cancelled_reconcile_resumes_without_duplicate_jobs` | integration | R30 |
| `memory_ceiling_pauses_semantic_lane_not_search`, `semantic_lane_resumes_below_recovery_threshold`; gate R3 | unit / bench | R31 |
| `default_mode_respects_indexing_cpu_share`, `full_speed_does_not_throttle` + inspection | unit / inspection | R32 |
| `disk_full_pauses_indexing_and_search_continues`, `paused_pipeline_retries_on_a_backoff` | integration / unit | R33 |
| `pause_stops_new_work_and_keeps_search`, `resume_continues_pending_jobs` | integration | R34 |
| `index_events_are_typed_and_carry_lane_and_reason`, `progress_events_carry_ids_and_counts_only` | unit | R35 |
| `pipeline_errors_are_typed_without_free_text`, `unreadable_and_vanished_files_yield_typed_outcomes` + inspection | unit | R36 |
| `kill_during_fast_commit_replays_job`, `kill_during_semantic_batch_keeps_vectors_and_replays`, `kill_during_reconcile_finishes_on_next_open` | crash | R37 |
| `shutdown_finishes_or_requeues_within_budget`, `shutdown_never_loses_a_committed_file` | integration / unit | R38 |
| `indexer_errors_contain_no_sentinels`, `indexer_spans_contain_no_sentinels` | unit | R39 |

Concurrency tests synchronize with barriers and channels, never sleeps (AGENTS.md
§6 Tests). Unit tests never assert ranking quality. `hw-tests` rows run only with
`--features hw-tests -- --test-threads=1`.

### 6.2 Benchmark gates

Budgets are provisional until the "Locked budgets v1" ADR (WP-1.7); until then a
gate means "meets the provisional target, or no regression outside the confidence
interval versus the named baseline".

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| S5 (interference, `default` and `full_speed`) | `sdc-s` | T1 CPU-only | ≤ 1.5 | B1/B2 |
| I1 (changed file lexically searchable, ≤ 1 MB text) | `sdc-s` watcher workload | T1 CPU-only | ≤ 2 s p95 after debounce | B0 |
| I2 (changed file semantically searchable, idle queue) | `sdc-s` | T1 CPU-only | ≤ 10 s | B0 |
| I3 (initial semantic index of `sdc-s`) | `sdc-s` | T1 CPU-only | ≤ 30 min (stretch 10) | B2 |
| I4 (startup reconcile, no changes) | `sdc-s` | T1 CPU-only | ≤ 5 s | B0 |
| I5 (re-embedding on pure rename/move) | rename workload over `sdc-s` | T1 CPU-only | 0 passages | B2 |
| R3 (peak RSS during indexing) | `sdc-m` | T1 CPU-only | ≤ 1.5 GB | B2 |
| Cache hit rate (report, not a pass/fail gate) | rename/copy/edit workload | T1 | reported per workload | B2 |
| Full-speed throughput (report, never relaxes I3) | `sdc-s` | T1 CPU-only + provisioned provider | passages/s, energy/s | B2 |

### 6.3 Inspection

- The fast lane constructs no `TextEmbedder`, opens no inference session, and
  links no `seeky-infer` symbol on its path (R15).
- No code path selects a model, downloads an asset, or starts a reindex from a
  governor mode change or hardware detection (R7, ADR-0025).
- `seeky-engine` contains no SQL and no `rusqlite` type; job reads and writes go
  through `seeky-store` (SPEC-0001 §4.4, SPEC-0006 R7/R10).
- The query pool holds no governor token, no scheduler lock, and no store
  snapshot across inference (R18, R32).
- No journal code path is reachable on the default build without its ADR (R29).
- No `unwrap`/`expect` on file I/O, job rows, or inference results.

## 7. Risks and open questions

Blocking questions first. A spec cannot be accepted while a blocking question is
open; each names a recommendation and the decision it needs.

| # | Question or risk | Recommendation / proposed default | Owner, when | Blocking? |
|---|---|---|---|---|
| Q1 | **Where the additive engine API lives.** R13, R14 and §4.5 add `set_governor_mode`, `governor_status`, `index_status`, `reindex`, `subscribe_index`, `EngineError::IndexerBusy`, and a `ModeRejectReason`. SPEC-0002 v2 (WP-4.3) owns the engine API but is a Phase 4 package, while WP-3.1 needs the surface in Phase 3. | Accept an **additive** "SPEC-0002 v2 §10 indexing control" section with this spec, implemented by WP-3.1 ahead of the rest of v2; no v1 signature or payload changes. Alternative: an engine-internal trait only and a later public API, which would leave WP-7.4 without a control. | Maintainer / acceptance reviewer, with this spec | **Yes** |
| Q2 | **Job-state durability relative to the data commit.** If a job's completion is a separate write, a kill between the data commit and `FinishJob` leaves a `pending` job whose replay must be harmless (R10); if the completion rides in the data transaction (`CommitFile`, `CommitEmbeddings`), it is atomic but couples job semantics to store commands. | Couple them: `CommitFile` and `CommitEmbeddings` carry the job completion (R16, R22), and also keep replay harmless for the crash window that still exists (shutdown, backoff). This costs one migration (§4.6) and removes a whole class of duplicate-work bugs. | Implementer / WP-3.1 | **Yes** |
| Q3 | **`jobs` uniqueness vs two lanes.** SPEC-0006 §4.2 declares `UNIQUE (root_id, rel_path)` with one `kind` column, which cannot hold a `fast` and a `semantic` job for the same path, nor the per-generation semantic work R21 needs. Document conflict (below). | Migration v3 replaces the unique index with `UNIQUE (root_id, rel_path, lane)` and adds `lane`, `state`, `trigger`, `generation_id`, `enqueued_at`, `updated_seq` (§4.6); the old `kind`/`priority` columns are mapped. SPEC-0006 §7 Q12 explicitly allows SPEC-0007 to change the skeleton through a migration. | Implementer / WP-3.1, reviewed with SPEC-0006 | **Yes** (the conflict must be recorded, not silently resolved) |
| Q4 | **Memory-ceiling enforcement mechanism.** In-flight accounting is deterministic and testable but guesses at real RSS; an OS gauge is honest but platform-specific and can lag. | Both (R31): accounting bounds allocation, a trait-based gauge (`MemoryGauge`, faked in tests) pauses the lanes above the ceiling with hysteresis, default ceiling derived from R3 until WP-8.5 measures. No OS memory limit is imposed on the process. | WP-3.1; measured by WP-8.5 | No |
| Q5 | **`paused` persistence.** R1 assumes the pause survives a restart. A user who paused indexing to save battery expects that; a user who paused to finish one task may not. | Persist the pause (R1): it is a user setting, visible in status, one click to undo. | Maintainer / WP-3.1 | No |
| Q6 | **Inter-process single instance (R13).** Two app instances on one data directory would corrupt job semantics and double-embed. Nothing in the current specs prevents it. | Advisory lock file `<data-dir>/index.lock` held for the process lifetime, released by the OS on death; second open returns `EngineError::IndexerBusy` without writes. | WP-3.1 (with Q1) | No |
| Q7 | **OS change-journal adoption (USN, FSEvents).** Reconcile is required; a journal is an accelerator (indexing.md §2.1, plan WP-3.6) and needs a report plus an ADR. | Ship the stat walk in WP-3.6; evaluate journals as an accelerator in the same WP, enable only after an accepted ADR that shows I4 improvement beyond the CI, and keep the periodic full walk. Linux stays on the stat walk. | WP-3.6 report + ADR | No |
| Q8 | **Within-file batching vs file priority.** Length-sorted batching (R19) groups passages across a file window; priority is per file. If batches crossed files, a low-priority file could ride along with a high-priority one. | Batch inside one file (`indexing.semantic.max_batch_files = 1`), which keeps priority exact and matches the arrival model; revisit only if a report shows padding loss. | WP-3.2 / WP-8.1 | No |
| Q9 | **Semantic priority during a generation build.** SPEC-0006 §5.3 delegates this to SPEC-0007. A build that competes with the active backlog delays the generation that answers queries. | Active backlog strictly first (R21); the build fills idle capacity and pauses when the active backlog reappears. | WP-3.1 | No |
| Q10 | **Watcher debounce ownership.** ADR-0005 requires debounce and path dedupe, and `notify` already implements part of it; the scheduler also coalesces (`indexing.coalesce_ms`). Two windows can multiply the latency in I1. | One window, owned by the scheduler (250 ms default); the watcher forwards raw events, dedupes, and does not debounce, so I1 is attributable to one place. | WP-3.1, measured by I1 | No |
| Q11 | **Reconcile on network/removable volumes.** `FileKey` may be absent, `mtime` granularity can be 2 s (FAT), and a volume can disappear mid-walk, producing a mass delete. | Absent identity → cache-based rename handling (R28). A root whose volume is unavailable is marked degraded, not emptied: the walk aborts for that root and reports `ReconcileState::Failed`, preserving entries. | WP-3.6 | No |
| R-a | Disk full or low disk during a batch (heavy COW in WAL) can fail several commands in a row and fill the health log. | Pause on the first `DiskFull`, dedupe the health entry, resume on `resume_writes()` (R33); report the event once per transition. | WP-3.1 | No |
| R-b | Two embedders resident during a model swap (old for queries, new for indexing) can exceed R3 while the governor's ceiling is also trying to protect R3 (SPEC-0006 §7 R-a). | Serialize the build's semantic lane when both would be resident above the ceiling; measure in WP-3.7, tune in WP-8.5. | WP-3.7 / WP-8.5 | No |
| R-c | The CPU-share throttle can cause I3 to slip on a busy machine, because the cap is relative to granted cores. | I3 is measured with the default cap on an otherwise idle T1, which is the budget's condition; full speed is reported separately and never relaxes I3 (ADR-0025 item 7). | WP-8.5 | No |

### Document conflicts noted while drafting

Per AGENTS.md §2 these are reported, not silently resolved:

1. **`jobs` table shape (Q3).** SPEC-0006 §4.2's skeleton (`kind`, one row per
   path) predates the two-lane model this spec must schedule; migration v3 is
   required. Recorded as Q3 with a recommendation.
2. **Provider order on battery.** ADR-0025 item 1 says the provider order is
   "measured, never fixed", while item 3 names "the most energy-efficient
   validated provider (NPU, then CPU)". This spec treats the parenthetical as the
   fallback order when no local measurement exists and otherwise passes only
   `allow_discrete_gpu = false` plus `PowerSource` to the provider layer
   (SPEC-0012). No requirement changes; the reviewer should confirm the reading.
3. **Priorities: indexed-time vs query-time.** `indexing.md` §2.2 and
   architecture overview §4 rule 4 describe the governor as throttling "when the
   user is searching" and "under memory pressure"; ADR-0025 item 4 requires
   queries to preempt indexing rather than the governor to wait for an idle
   moment. This spec implements preemption (R6/R18) and treats the other wording
   as the same intent; the governor never blocks a query to finish a batch.
4. **`IndexProgress` carries a full path (v1) while R35/R39 forbid paths in new
   observability output.** SPEC-0002-R25 freezes the v1 payload, so this spec
   keeps it for the v1 shell and requires the v2 events to carry IDs; the
   divergence is explicit in §5.9 rather than an exception in the tests.
5. **Embedding-cache location.** Architecture overview §5 lists
   `cache/embeddings/` "if outside SQLite"; SPEC-0006 keeps the cache in SQLite
   (its Q4 resolution). This spec depends on the store API only, so the location
   remains SPEC-0006's decision and no requirement here names a path.
6. **`full_speed` batch bounds vs the manifest.** ADR-0025 item 4 allows "larger
   batches" in full speed, while the manifest owns the model's maximum batch and
   token budget. This spec lets full speed raise the governor's bound up to, never
   beyond, the manifest's maximum (R3, R19).

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.2 | 2026-11-29 | Complete draft (Lane P10): durable jobs and scheduler (§4.1, §5.2), two-speed lanes and search isolation (§5.3), dynamic batching (§5.4), content-addressed cache protocol and rename/copy reuse (§5.5), startup reconcile and gated OS journals (§5.6), crash recovery and shutdown (§5.7), memory/CPU/disk/power ceilings (§5.8), typed events/errors/privacy (§5.9), the additive engine and store interfaces (§4.5, §4.6), and R9–R39. R1–R8 kept verbatim from v0.1 (SPEC-0006 §6.3 cites R7). `JobErrorKind::ImageOnly` keeps the typed scanned-path reason of SPEC-0008 R8/R24 as a permanent skip. Status stays **Draft**. |
| 0.1 | 2026-11-27 | Partial draft: governor modes and full-speed indexing from ADR-0025; other sections pending Phase 3 |
