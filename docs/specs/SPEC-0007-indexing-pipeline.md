# SPEC-0007 — Indexing pipeline: jobs, two-speed lanes, cache, reconcile, governor

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029). v0.23 adds R63 (watcher safety, typed watcher errors, runtime watch state with retry and a reconcile fallback, rescan handling, supervised watch worker; Implemented, ADR-0092 Proposed). v0.22 adds R62 (extraction recipe stamps, stale-recipe replay guard, per-root `ExtractorUpgrade` sweep, Implemented, ADR-0091) and the recipe exception in R10 and R27. v0.21 adds R61 (defense-in-depth default indexing exclusions: dot-prefixed entries, OS hidden/system attributes, `.env`/secret/encrypted/vault/key files, disk images, temp/lockfiles, minified assets, and build/dependency/OS folders enforced uniformly across scan, reconcile, watcher, ingress, and prepare; ADR-0079, Implemented). v0.18 adds R53 (incremental OCR character tracking without `file_contents`) and R54 (idle bounded `IncrementalVacuum`) with ADR-0066 and plan `2026-12-05-sota-vector-and-storage-engine`; both Implemented. v0.20 adds R56-R59 (a `Paused` -> `Default` transition rebuilds an indexing session that was built while paused in CPU fallback, the three `OcrLane` release paths drop the engine and reload it on demand, the OCR pass bound reads the governor's dynamic host-RAM ceiling, and an idle reranker is evicted after 120 s) with plan `2026-12-06-performance-auto-storage-and-bench-hardening`, all `Implemented`. v0.15 adds R51 (embedding-cache orphan sweep, ADR-0065) and R52 (watched rename and cross-root move pairing), Accepted with plan `2026-12-05-deleted-file-cache-and-rename-reuse` (maintainer, 2026-12-05), v0.16 sets R23 back to Implemented (watcher rename pairing, plan S2.4); v0.17 sets R51 and R52 Implemented (plan S4.2, report `2026-12-05-rename-reuse`: I5 = 0, I4 = 39 ms). v0.14 adds R50 (memory-pressure relief: release the text indexing and OCR sessions, latch the 80 %/70 % batch scale, and raise R3 to 1.75 GB per ADR-0064), Accepted (delegated: llm:deepseek-v4.1-flash-fast@revision-unavailable, 2026-12-05, ADR-0029; same-model-family limitation), Implemented (plan S3.1-S3.3). v0.13 adds R46–R49 (OCR backfill trigger, its repair, the aged-priority ready window, lane activity), Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029); R47 is Implemented (schema step v7 → v8, plan S2.2), R48 is Implemented (aged ready window, plan S2.4), R46 is Implemented (restart ordering test, plan S2.5); R49 is Implemented (lane activity, plan S4.3). v0.12 adds the per-reason `skipped_reasons` breakdown to `ChannelCoverage` (SPEC-0008-R26/R29, D-0217); no requirement text changes. v0.11 adds the per-reason `truncated_reasons` breakdown to `ChannelCoverage` (ADR-0058 decision 9); no requirement text changes. v0.10 adds R45 at the maintainer's direction (ADR-0058, D-0213); R45 is Implemented. v0.9 R19 Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-03, ADR-0029); v0.6 amends R19 at the maintainer's direction (cross-file batch windows, decision log D-0182). v0.8 adds R43-R44 at the maintainer's direction (lane rate and time-remaining estimate, D-0186, D-0187). v0.5 is an additive amendment for [SPEC-0009](SPEC-0009-ocr-asset-pack.md) §7.1 A-3 (an optional `ocr` field on `JobFinished` and the `CapabilityReady` trigger); no requirement text changes |
| Version | 0.41 ([ADR-0132](../adr/0132-indexing-waits-a-moment-after-a-search.md), plan `2026-12-27-economical-and-full-speed-modes`, step S4.9: R6), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation); 0.40 (plan `2026-12-27-economical-and-full-speed-modes`, steps S3.1 and S3.2: R4, R56, R77, §4.3), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.39 ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), [ADR-0126](../adr/0126-the-first-index-is-timed-at-full-speed.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6: R2, R3, R32, R77, R78, §4.3, §4.7, §5.8, §6.2), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.38 (plan `2026-12-26-rebuild-damaged-index`, step S1.1, 2026-12-27, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md): R13: the rebuild of a damaged index holds the same lock), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.37 ([ADR-0122](../adr/0122-the-screen-says-cpu-or-gpu.md), plan `2026-12-27-cpu-or-gpu-badge`: R2, R3, §4.3), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.36 ([ADR-0122](../adr/0122-the-screen-says-cpu-or-gpu.md), plan `2026-12-27-cpu-or-gpu-badge`: R76, §4.4), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.35 (`main` and the plan `2026-12-25-search-ranking` joined, 2026-12-27; both used some version numbers for different changes, see the changelog); 0.34 (plan `2026-12-25-search-ranking`, step S10.1: R27, a rebuild and a reported change remove nothing that nobody could read), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.33 (plan `2026-12-25-search-ranking`, step S10.1: R27, a rebuild keeps a file made meanwhile), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.32 (R17: data files get no semantic job, plan `2026-12-25-search-ranking`, step S8.4), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.31 (0.31 amends R62, a second recipe version for files without text, and R52, what a rename keeps, [ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.30 (0.30 amends R68 from ADR-0103 and plan `2026-12-24-busy-gpu`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-24, ADR-0029)); 0.29 (0.29 adds R72 from ADR-0102, plan `2026-12-23-event-driven-lanes`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.28 (0.28 adds R69 to R71 from ADR-0101 and plan `2026-12-23-user-exclusions`, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.27 (0.27 adds R68 from ADR-0100 and amends R63, plan `2026-12-23-idle-gpu-memory-and-code-coverage`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.26 (0.26 amends R38 and adds R65 to R67 from ADR-0098, ADR-0099 and plan `2026-12-23-bounded-fts-merge`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029); 0.25 amends R14 from ADR-0097 and plan `2026-12-22-large-index-responsiveness`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029); 0.24 adds R64 and `PauseReason::Verifying` from ADR-0096 and plan `2026-12-22-large-index-responsiveness`, accepted by maintainer direction, 2026-12-23; 0.23 adds R63 from ADR-0092 and plan `2026-12-09-watcher-safety-and-health-issues`; 0.22 adds R62 from ADR-0091 and plan `2026-12-08-extractor-recipe-versions`; 0.21 adds R61 from ADR-0079 and plan [`2026-12-07-indexing-exclusions-and-hidden-files`](../plans/2026-12-07-indexing-exclusions-and-hidden-files/plan.md); 0.20 adds R56-R59 from plan `2026-12-06-performance-auto-storage-and-bench-hardening`; 0.19 landed in the changelog without the field being bumped; 0.18 plan [`2026-12-05-sota-vector-and-storage-engine`](../plans/2026-12-05-sota-vector-and-storage-engine/plan.md); 0.17 plan [`2026-12-05-deleted-file-cache-and-rename-reuse`](../plans/2026-12-05-deleted-file-cache-and-rename-reuse/plan.md); 0.14 plan [`2026-12-05-memory-pressure-relief`](../plans/2026-12-05-memory-pressure-relief/plan.md); 0.13 plan [`2026-12-04-indexing-ocr-and-provider-speed`](../plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md)) |
| Owner | Maintainer |
| Phase / work packages | Phase 3 — WP-3.1, WP-3.2, WP-3.3, WP-3.6, WP-3.10 |
| Crates touched | `seeky-engine` (scheduler, lanes, reconcile, governor, instance lock), `seeky-store` (job rows, cache protocol; storage stays SPEC-0006's), `seeky-core` (types, errors, events), `seeky-infer` (sessions, governor hints; intra-batch work is SPEC-0005's) |
| Governing docs | [vision](../product/vision.md) P1, P2, P3, P4, P5; [ADR-0005](../adr/0005-incremental-watcher.md); [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md); [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0020](../adr/0020-pluggable-index-backends.md); [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md); [ADR-0058](../adr/0058-large-document-work-budgets.md) (per-pass semantic budgets and backfill); [architecture/indexing](../architecture/indexing.md) §1–§2.6, §4, §5; [architecture/overview](../architecture/overview.md) §4 |
| Benchmark gates | S5, I1–I5, R3, R7 (from [`methodology`](../benchmarks/methodology.md) §5); cache hit-rate report (no letter). R2 is **not** a gate here: no requirement of this spec is verified by idle RSS (§6.2). |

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

**v0.9 amendment to R19 (WP-3.2, PERF-7).** If a companion's remaining
passages fit in the window and its fast job has settled, the writer may commit
its vectors and semantic completion atomically with the head. Each file still
follows R22. A failed or cancelled write leaves its unfinished jobs pending.
Existing limits on priority, generation, order, and window size stay in force.
The engine may supply provider-specific limits at or below the default
32-passage and 8,192-token micro-batch and the governor's limits. SPEC-0005-R12
still owns actual batch formation. A lower configured memory ceiling may
reduce those bounds. The R31 memory-pressure pause and the 128-passage and
32,768-token pipeline window stay governed by ADR-0056 and D-0184.
A superseded write leaves affected jobs pending under R22. Existing
I1–I3, R3 ≤ 1.75 GB, and S5 ≤ 1.5 gates remain in force on their declared
tiers and corpora. PERF-7 adds `sdc-s` dev CPU/WebGPU throughput and
interference measurements with 95% confidence intervals and separate
overlap profiling on `sdc-s` and `sdc-m`. No dependency or data change.

Requirements are grouped by work package; each group heading names the WP so an
implementer can pick its rows. **IDs are stable**: R1–R8 were fixed by the
partial draft v0.1 and are not renumbered, because SPEC-0006 §6.3 cites
SPEC-0007-R7. New requirements continue from R9.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Governor modes (WP-3.1)** | | |
| SPEC-0007-R1 | The governor shall run in exactly one of the modes `default`, `full_speed`, or `paused`, and shall start every engine session in `default`, or in `paused` when the user paused indexing before the last shutdown. | unit `governor_starts_in_default_or_persisted_pause`; `full_speed_is_never_restored_after_restart` | Implemented (WP-3.1) |
| SPEC-0007-R2 | While in `default`, indexing shall follow the economical thread plan (R77), and the governor shall not set `allow_discrete_gpu`, so that the provider layer gives indexing a discrete GPU only as SPEC-0012-R9 allows, and, on battery, shall leave the choice of the most energy-efficient validated provider to that layer or pause semantic indexing, as configured. | unit `the_governor_allows_a_discrete_gpu_only_at_full_speed`, `battery_policy_pauses_only_the_semantic_lane`; integration `default_mode_places_indexing_threads`; for the choice itself, which the provider layer makes (SPEC-0012-R9), unit `default_mode_never_selects_discrete_gpu_for_indexing`, `battery_prefers_lower_energy_provider_for_indexing` | Implemented (v0.39, plan 2026-12-27 S3.2) |
| SPEC-0007-R3 | When the user requests full speed, indexing shall follow the thread plan of full speed (R77), and the governor shall allow the fastest validated provisioned provider for indexing, including a discrete GPU. Full speed shall not change the size of a batch. | unit `the_governor_allows_a_discrete_gpu_only_at_full_speed`; unit `full_speed_may_select_discrete_gpu_for_indexing_on_battery` (SPEC-0012-R9); integration `full_speed_places_indexing_threads`, `full_speed_does_not_change_the_batch` | Implemented (WP-3.1; amended v0.39, ADR-0125, plan `2026-12-27-economical-and-full-speed-modes`, S4.6) |
| SPEC-0007-R4 | When the semantic and lexical backlogs are drained, the user turns full speed off, or the engine restarts, the governor shall return from `full_speed` to `default`. A semantic job that the fast lane queued and the semantic lane has not claimed yet belongs to the backlog (v0.40). | unit `full_speed_ends_when_backlog_drains`, `fast_lane_drain_backfills_files_committed_without_semantic_job`, `full_speed_toggle_off_returns_default`, `restart_never_restores_full_speed` | Implemented (WP-3.1) |
| SPEC-0007-R5 | If AC power is lost while in `full_speed`, then the governor shall return to `default` and emit a mode-change event with reason `power_lost`. | unit with fake power source `ac_loss_ends_full_speed` | Implemented (WP-3.1) |
| SPEC-0007-R6 | While in any mode, the governor shall let interactive queries preempt indexing so that S5 holds. While a query is active, no lane shall start its next unit of work (a file of the fast lane, an embedding window, an OCR page). After the last query has ended, a lane shall wait until no query has run for 300 ms. It shall give up these 300 ms once it has waited 3 s for the unit, counted from the moment it was ready to start it, and start the unit at the first moment at which no query is active. A stop, a cancel of its job, and a speed test (SPEC-0012-R60) shall end the wait at once, and the unit shall not start then. A query shall never wait for a lane ([ADR-0132](../adr/0132-indexing-waits-a-moment-after-a-search.md)). | benchmark gate S5 in both `default` and `full_speed`; integration `queued_batch_yields_to_interactive_query`; unit `a_lane_waits_a_moment_after_a_search`; unit `searches_without_a_break_do_not_stop_a_lane`; unit `a_stop_ends_the_pause_after_a_search`; unit `a_cancel_ends_the_pause_after_a_search`; unit `a_speed_test_ends_the_pause_after_a_search`; unit `a_speed_test_keeps_a_waiting_file_from_starting`; integration `the_first_page_of_a_pass_waits_for_a_search` | Implemented (WP-3.2) |
| SPEC-0007-R7 | The governor shall never change the active model, start a download, or start a reindex as a consequence of a mode change or of detected hardware. | unit `mode_change_keeps_model_and_generation`; inspection | Implemented (WP-3.1) |
| SPEC-0007-R8 | When the mode changes, the engine shall emit a typed event carrying the new mode, the reason (`user`, `backlog_drained`, `power_lost`, `restart`), and whether the machine is on battery, so the UI never parses strings. | unit `mode_events_are_typed`, `mode_change_reasons_are_exhaustive` | Implemented (WP-3.1) |
| | **Durable jobs and scheduler (WP-3.1)** | | |
| SPEC-0007-R9 | The engine shall represent pending indexing work as durable job rows keyed by `(root, relative path, lane, generation)`, where lanes that need no generation use the sentinel `0`, so a path holds at most one pending job per lane **and per generation** (an `active` and a `building` semantic job for the same path coexist); a new change to the same key shall update that row in place instead of adding another; a row that is `done` shall be re-armed in place (never duplicated) only when the observed signature differs; every pending job shall survive a process kill and be replayed on the next session. (The v2 → v3 job-key migration is retired with schema v11's pre-release reset, ADR-0066; a pre-release store below v11 quarantines and recreates.) | unit `job_rows_are_keyed_by_root_path_lane_and_generation`; unit `new_change_updates_one_pending_job`; unit `done_job_rearms_on_a_signature_change`; unit `active_and_building_generations_hold_separate_jobs`; crash test `pending_jobs_replay_after_a_restart` | Implemented (WP-3.1; migration clause retired in v0.18) |
| SPEC-0007-R10 | A job shall reach exactly one terminal outcome — `done`, `skipped`, or `failed` — and its result shall not depend on the job row for correctness: replaying a job whose data commit already happened shall produce no second lexical write for an unchanged signature whose extraction recipe is current (R62) and no second embedding for a cached passage; a transient failure shall be retried with exponential backoff up to a configured bound, and a permanent failure shall be recorded once with a typed reason and never retried. | unit `replaying_a_completed_job_writes_nothing_and_embeds_nothing`; unit with fake clock `transient_failure_backs_off_then_succeeds`; unit `permanent_failure_is_recorded_once_with_typed_reason`; unit `attempts_are_bounded_and_exhaustion_is_terminal`; unit `what_can_pass_is_tried_again_and_the_rest_is_not`; integration `a_held_file_of_every_format_is_read_again` | Implemented (WP-3.1) |
| SPEC-0007-R11 | The scheduler shall order ready jobs by effective priority — user-opened documents, then recently modified or small files, then watcher-observed changes, then reconcile differences, then the bulk initial scan — shall raise the effective priority of a pending job as it waits so that no job starves behind jobs of equal or lower bands, and shall break ties deterministically. | unit `priority_orders_user_open_recent_and_small_before_bulk`; unit with fake clock `aging_lifts_waiting_jobs_above_equal_bands`; unit with fake clock `bulk_jobs_run_between_user_work`; property `scheduler_pop_order_is_deterministic` | Implemented (WP-3.1) |
| SPEC-0007-R12 | When a scope is cancelled, the engine shall stop its jobs at the next batch boundary, queue nothing more for it, leave every unfinished job pending, mark nothing as failed because of the cancellation, and resume those jobs when their file is queued again or in the next session (§5.2). It shall not hold back a job that another scope waits for, record nothing that a lane found about a cancelled job, and not keep a job in mind that is gone. | integration `cancel_stops_at_a_batch_boundary_and_leaves_jobs_pending`; integration `cancelled_lane_resumes_without_rework`; unit `nothing_is_queued_for_a_cancelled_scope`; unit `a_check_takes_up_what_a_cancel_held_back`; unit `a_cancel_leaves_the_jobs_of_another_scope`; unit `a_cancelled_job_stays_pending_whatever_it_found`; unit `a_pass_that_was_told_to_stop_commits_nothing`; unit `a_late_result_of_a_removed_folder_ends_no_other_job`; unit `a_removed_folder_holds_no_job_back`; unit `a_removed_file_is_not_held_back` | Implemented (WP-3.1; amended v0.31) |
| SPEC-0007-R13 | The engine shall acquire an exclusive advisory lock on `<data-dir>/index.lock` **before it opens the store** and hold it for the process lifetime; if another process holds it, `Engine::open` shall fail without opening the store and without creating, modifying, or deleting any file other than that lock file (which it may create and open to attempt the lock), and the operating system shall release the lock when the process exits or is killed. (v0.38, ADR-0123) `Engine::damaged_index` and `Engine::rebuild_damaged_index` (SPEC-0006-R82) shall take the same lock before they open the database and hold it until they return; while another process holds it, they shall fail without creating, modifying, or deleting any file other than the lock file. | integration `refused_open_creates_only_the_lock_file` (lock held by a fake locker in an empty dir); integration `second_engine_open_is_refused_before_the_store_opens` (store file hashes unchanged); integration `advisory_lock_is_released_on_shutdown_and_on_kill`; engine `a_rebuild_is_refused_while_another_process_holds_the_index` | Implemented (WP-3.1; v0.38: plan `2026-12-26-rebuild-damaged-index`, S2.5) |
| SPEC-0007-R14 | The engine shall expose a cheap status snapshot with the governor mode, per-lane pending and in-flight counts, per-lane pause reason, per-channel and per-generation coverage, cache counters, and the reconcile state, consistent with the durable job rows, bounded in size, and computed without reading any user file. (v0.25, ADR-0097) The coverage shall come from the rows of SPEC-0006-R64 in the same read transaction as the job counts, shall carry `counting` while SPEC-0006-R65 applies, and shall not be cached by the engine; one snapshot shall meet budget R7. | integration `index_status_matches_job_rows`; integration `index_status_coverage_is_per_generation`; integration `index_status_reads_no_user_files` (a counting extractor, and the folder is gone); unit `status_reports_counting_until_the_rows_are_complete`; report for R7 | Implemented (WP-3.1) |
| | **Two-speed lanes and search isolation (WP-3.2)** | | |
| SPEC-0007-R15 | When a change is accepted (R40), the engine shall commit it in the fast lane without any embedding model: a lexical-only engine (no model provisioned) shall make every supported document findable by file name and by words, and the fast lane shall open no inference session. | integration `lexical_only_engine_makes_files_findable` (no model configured); inspection `fast_lane_opens_no_inference_session` (counting `TextEmbedder` is never constructed on the fast path) | Implemented (WP-3.2) |
| SPEC-0007-R16 | The fast lane shall commit, in one store-writer transaction per batch, the file row with its signature, content hash, SimHash, language and length statistics, its filename entry, its passages for every live text chunking, and its lexical postings, so that after the commit the file is name- and word-searchable and the semantic lane can be scheduled from durable state alone. | integration with a counting backend `fast_commit_makes_file_findable_by_name_and_words`; unit `fast_commit_writes_signature_hash_simhash_and_language`; unit `fast_commit_uses_one_writer_transaction_per_batch` | Implemented (WP-3.2) |
| SPEC-0007-R17 | The semantic lane shall process files in scheduler order and shall mark a file semantically searchable only when every passage of its chunking in the active generation has a committed vector (a data file, SPEC-0008-R39, has none to wait for: no semantic job is made for it, and a job that an older version left ends without a call of the model; tests of SPEC-0006-R81); a partially committed batch shall count as partial coverage, never as complete. | unit `semantic_coverage_requires_every_passage_committed`; unit `partial_batch_reports_partial_coverage`; unit `a_data_file_renamed_to_text_is_due_a_semantic_job`; integration `a_job_that_an_older_version_left_ends_without_a_call_of_the_model` | Implemented (WP-3.2) |
| SPEC-0007-R18 | The pipeline shall never hold a store lock, read snapshot, generation snapshot, or inference session in a way that makes a search wait: a search issued while a semantic batch is being embedded shall return the last committed results without joining the batch. | integration `search_completes_while_semantic_batch_is_embedding` (fake embedder parked on a barrier inside `embed_passages`; no sleeps); benchmark gate S5 | Implemented (WP-3.2) |
| SPEC-0007-R19 | The engine shall start each batch window with the head job's cache-missing passages in passage order; when they do not fill the window (batch size and token budget), it may top the window up with the cache-missing passages of the next ready semantic jobs of the same generation and no lower priority whose fast job has settled, each file's passages contiguous and in passage order, so a low-priority file still cannot ride along with a high-priority one; a whole companion's vector entries and job completion may commit in the head job's transaction while satisfying R22 for each file; the window's internal length sorting, padding, static-shape buckets, micro-batching, and manifest truncation are `seeky-infer`'s (SPEC-0005-R12) and shall not be reimplemented or counted in the pipeline; the pipeline shall hand every cache-missing passage in the window to the embedder once, unmodified, and write exactly the vectors it returns. | unit `window_keeps_each_file_contiguous_in_passage_order`; unit `small_files_share_one_window`; unit `cache_embeddings_fills_the_cache_without_vector_entries`; unit with a recording fake `window_passes_each_passage_once_and_unmodified`; unit `window_writes_exactly_the_returned_vectors` | Implemented (WP-3.2) |
| SPEC-0007-R20 | The pipeline shall bound its own in-flight work with bounded queues between stages, shall apply backpressure to discovery instead of buffering an unbounded number of files or documents, and shall release memory as it goes. (v0.31) §5.8 names the limits. When the events of watched folders find no more room, the engine shall drop them and walk their folder afterwards (R63), so that no change is lost. For each file, at most one small record without content may be held: by a walk, or for a folder that arrives, until it is compared or queued, and by a manual reindex until the file's job ends. | integration `flood_of_changes_bounds_in_flight_units` (counting fake stages), `a_flood_of_watched_changes_loses_no_file`; property `pipeline_backpressure_is_bounded`; unit `a_full_intake_holds_the_watcher_back` | Implemented (WP-3.2) |
| SPEC-0007-R21 | While a generation is `building` for a channel, the engine shall hold that generation's semantic jobs as separate rows from the `active` generation's jobs for the same path (R9), and shall serve the active generation's backlog before the building generation's, so a background rebuild never delays the coverage of the generation that answers queries. (v0.31) The build shall end without a restart: while no lane has work, the engine shall queue for it each file that no job of the building generation saw as it is now, and shall take the generation into use when no file lacks a vector, also when the last such file left the index. A file that cannot get a vector shall be tried once (once more when a job of another generation for the same file ends later), and again after it changes or at the next start. A loaded model shall compute nothing for a generation of another space. The jobs of a generation that was given up or replaced shall count neither as pending nor as failed. | integration `active_generation_backlog_outranks_building_generation` (two fake generations, shared counting embedder); unit `building_generation_job_survives_active_job_completion`; integration `files_that_change_during_a_build_reach_the_new_generation`; unit `a_build_goes_on_until_no_file_lacks_a_vector`; unit `a_model_computes_nothing_for_the_generation_of_another_space`; store `a_file_is_untried_until_a_job_ends_on_it_as_it_is`; store `a_code_file_lacks_vectors_again_after_it_changed`; store `a_generation_that_is_no_longer_used_leaves_no_work`; store `a_request_for_the_served_recipe_abandons_the_build` and `a_request_for_an_analyzer_keeps_the_model_of_the_build` (SPEC-0006-R38) | Implemented (WP-3.2) |
| | **Embedding cache protocol (WP-3.3)** | | |
| SPEC-0007-R22 | Before embedding a passage the engine shall ask the store's cache for the vector keyed by the active space and the exact embedding-input bytes; on a hit it shall perform no inference for that passage; on a miss it shall embed the passage once and write the vector and its cache entry in one transaction, so a completed commit never leaves a vector without its cache entry or a cache entry without its vector; a kill *after* that commit shall replay without a second embedding, and a kill *between* the embedding and the commit loses the vector and the replay embeds it again. | unit with counting embedder `no_inference_on_hit`; unit `cache_miss_embeds_once_and_writes_cache_atomically`; crash test `kill_after_embedding_commit_replays_without_a_second_embedding`; crash test `kill_between_embed_and_commit_embeds_again_on_replay` | Implemented (WP-3.3) |
| SPEC-0007-R23 | When a watched file is renamed or moved and its content is unchanged, the engine shall update its path, title and filename entries without changing its `FileId`, without re-extracting or re-chunking it, and without computing any embedding. | integration `rename_keeps_vectors` (counting embedder asserts zero passages); integration `watched_rename_keeps_file_id_and_skips_extraction` and `watched_folder_rename_keeps_every_file_id` (real watcher mapping, counting extractor); benchmark gate I5 | Implemented (WP-3.3 scheduler path; watcher pairing by plan `2026-12-05-deleted-file-cache-and-rename-reuse` S2.2–S2.4) |
| SPEC-0007-R24 | When a file is copied, or a new file contains a passage whose embedding input is identical to a cached one in the same space, the engine shall reuse the cached vector and shall not embed that passage again. | integration `copy_of_an_indexed_file_embeds_no_new_passages`; unit `identical_passage_in_two_files_shares_one_cache_entry` | Implemented (WP-3.3) |
| SPEC-0007-R25 | If any element of the embedding input recipe changes (heading-path format, normalization, prompt, model space), then the engine shall compute a new cache key and shall never reuse a vector produced under the previous recipe for that passage. | unit `input_recipe_version_change_changes_the_embed_key`; property `cache_never_returns_a_vector_from_another_recipe`; integration `generation_change_misses` (hardware-free stand-in for the former `hw-tests` space-change row) | Implemented (WP-3.3) |
| SPEC-0007-R26 | The engine shall report per run and in the index status snapshot the cache hits, misses, and passages skipped by reuse, without content, so the I5 and cache-hit-rate reports can be produced from engine telemetry. | unit `cache_counters_match_lookup_outcomes`; consumed by `seeky-bench perf` (SPEC-0003-R27) | Implemented (WP-3.3) |
| | **Startup reconcile (WP-3.6)** | | |
| SPEC-0007-R27 | When the engine opens (after an unclean stop: when the page check has passed, R64), and when a watched root resumes, it shall reconcile the filesystem against stored file signatures, enqueue only the differences (new, changed, missing, renamed), and not extract or embed a file whose signature is unchanged and whose extraction recipe is current (R62, ADR-0091), unless the file could not be read the last time (v0.31, R75). What it and a rebuild of a folder may remove is said in R73 and R74. | integration `reconcile_enqueues_only_differences`; integration `rows_added_while_the_walk_runs_are_kept`; integration with counting extractor `unchanged_file_is_not_extracted_again`; benchmark gate I4 | Implemented (WP-3.6) |
| SPEC-0007-R28 | Where the operating system exposes a stable file identity, reconcile shall use it to recognize a rename as a path update of the existing file; where it does not, a rename shall be observed as a delete plus a create and shall still cost zero embeddings through the cache. | integration `rename_detected_by_file_identity_keeps_file_id`; integration `rename_without_identity_reuses_cached_vectors`; unit `a_rename_that_is_old_news_does_not_fail_the_run` | Implemented (WP-3.6) |
| SPEC-0007-R29 | OS change-journal accelerators shall be disabled by default, shall be enabled only after an accepted ADR with a benchmark report, and shall fall back to the stat walk when unavailable, reset, truncated, or failing, recording the fallback in health; on platforms without an accelerator the reconcile shall always be the parallel stat walk. | unit `journal_accelerator_is_off_by_default`; fault test `journal_failure_falls_back_to_stat_walk`; inspection: no journal code path on the default build without its ADR | Implemented (WP-3.6) |
| SPEC-0007-R30 | Reconcile shall be cancellable and resumable: a cancelled reconcile shall leave no duplicate job, and the next reconcile shall complete the walk without re-enqueuing work it already enqueued. | integration `cancelled_reconcile_resumes_without_duplicate_jobs` | Implemented (WP-3.6) |
| | **Ceilings: memory, CPU, disk, power (WP-3.1)** | | |
| SPEC-0007-R31 | While the process exceeds the effective memory ceiling (when `memory_ceiling_bytes == 0`, computed dynamically from host physical RAM as `clamp(host_total_bytes / 4, 1.75 GB floor, 16 GB cap)` with `1.75 GB` fallback when host RAM is unknown, ADR-0071) **or** host available physical RAM drops below the low-available reserve (`clamp(host_total_bytes / 10, 512 MiB, 2 GiB)`), the governor shall pause the semantic and visual lanes, keep the fast lane and search running, emit a typed pause event with reason `memory_pressure`, and resume the paused lanes when usage falls below the recovery threshold and host available RAM exceeds `1.5×` the reserve. | unit with fake memory gauge `memory_ceiling_pauses_semantic_lane_not_search`; unit `semantic_lane_resumes_below_recovery_threshold`; benchmark gate R3 | Implemented (WP-3.1; ADR-0071 dynamic ceiling & host-available guard in plan S4.1–S4.3) |
| SPEC-0007-R50 | While `memory_pressure` is active, the engine shall (a) pause the semantic and visual lanes as R31 and (b) run escalating staged relief before parking without loading a model: Stage 1 releases the indexing ORT session, any loaded OCR session, and store caches (`Store::relieve_memory_pressure`, keeping `READER_MMAP_BYTES = 1 GiB`); if still under pressure, Stage 2 releases any idle cross-encoder reranker and runs audited OS working-set/heap trim; if still under pressure and no search query is active, Stage 3 releases the idle embedder slot and trims memory. While usage is above 80 % of the effective ceiling, host available RAM is low, or the indexing scale is latched after a `memory_pressure` pause, the engine shall (c) scale indexing batch caps to 50 % (and request ORT arena shrinkage) and restore 100 % only after an indexing window completes with the indexing session loaded at or below 70 % of the effective ceiling and healthy host available RAM. Every release shall be idempotent, rebuild lazily without repeating load-time parity, and (d) apply identically in `full_speed`. | unit `memory_pressure_releases_the_indexing_session_and_resumes`; unit `memory_pressure_releases_ocr_session_immediately`; unit `memory_pressure_release_is_idempotent`; unit `memory_pressure_never_loads_a_missing_embedder`; unit `memory_pressure_is_active_when_user_pause_is_primary`; unit `memory_soft_band_scales_indexing_batches`; unit `memory_scale_restores_below_the_relax_threshold`; unit `memory_pressure_latches_scale_until_loaded_window_completes_below_relax`; unit `unknown_memory_never_scales`; unit `full_speed_does_not_bypass_memory_pressure`; unit `pressure_scale_never_increases_a_small_cap`; benchmark gate R3 | Implemented (plan 2026-12-05-memory-pressure-relief, S3.1-S3.3; ADR-0071 Stages 1–3 in plan S3.2–S4.2) |
| SPEC-0007-R55 | A `memory_pressure` pause shall never be an absorbing deadlock: if pressure remains active after all applicable relief stages have run, the governor shall wait a bounded exponential cooldown on the injected clock (`5 s → 10 s → 20 s`, capped at `30 s`, still resuming early if memory recovers) and then automatically grant one micro-window in crawl mode (`max_batch_size <= 4`, `max_batch_tokens <= 1024`, arena shrinkage enabled) with post-window relief if pressure persists, resetting backoff once memory recovers; the semantic lane shall drain any finite backlog to completion without user intervention or restart while fast-lane indexing and search remain unblocked. | unit `dynamic_memory_ceiling_scales_with_host_ram_and_respects_floor_and_cap`; unit `high_ram_host_never_pauses_at_floor_when_available_ram_is_healthy`; unit `low_host_available_ram_triggers_and_recovers_memory_pressure`; unit `memory_pressure_escalates_stages_only_until_recovered`; integration `memory_pressure_resumes_automatically_in_crawl_mode_when_floor_stays_high`; unit `crawl_mode_clamps_batch_caps_and_releases_between_windows`; integration `crawl_mode_drains_backlog_under_permanent_ceiling_violation_without_user_action`; unit `crawl_mode_resets_backoff_once_memory_recovers`; property `governor_memory_state_machine_never_deadlocks` | Implemented (plan `2026-12-05-memory-footprint-and-pressure-liveness`, S4.1–S4.3) |
| SPEC-0007-R32 | **Retired in v0.39.** The cap on the CPU share of indexing had no caller outside tests, and to work and rest at full clock costs more energy than fewer threads (ADR-0125). R77 limits what indexing uses. | unit `old_ceilings_payload_still_loads` (`CpuShare` and its tests are gone) | Retired (v0.39, ADR-0125) |
| SPEC-0007-R33 | If the disk is full, then the pipeline shall pause with `DiskFull`: no lane claims a job, no walk starts, and a change that the watcher sees is dropped. A lane that looks for work after the refusal claims nothing, also before the pipeline has heard of it. Only what the user asks for is still tried. No job shall be lost, told as ended, or counted as tried, and search shall go on. A lane that wakes (R72) shall look at the free space. When 16 MiB more are free than when the wait began, or 30 minutes after that, the pipeline shall go on and do what a start does, so that nothing is lost that the full disk refused: a walk of every folder, the changed exclusions, the analyzer, the build of a new generation, and the scans that an OCR pack can read. If too little is free for the build of a new generation (SPEC-0006-R39), then only that build shall wait, also when it has not begun, and the semantic lane shall show `DiskFull` while it has nothing else to do. Too little room shall not keep the engine from opening or a model from loading. (Before v0.31: both lanes stopped for a full and for a low disk, and tried again after 0.5 s to 2 s.) | integration `disk_full_pauses_indexing_and_search_continues`, `the_index_of_a_new_model_waits_for_room`, `a_changed_analyzer_waits_for_room`, `a_saved_change_is_finished_when_there_is_room`, `a_scan_is_read_when_there_is_room`; engine `what_a_full_disk_refused_follows_when_there_is_room`, `a_full_disk_is_left_alone`, `a_full_disk_is_tried_again_when_there_is_room`, `a_job_that_finds_no_room_has_not_failed`, `a_job_whose_end_finds_no_room_is_not_over`, `a_commit_that_finds_no_room_is_no_try`, `a_low_disk_holds_back_only_the_build`, `a_build_waits_for_all_that_it_needs`, `a_refusal_from_before_there_was_room_begins_no_wait`, `a_lane_claims_nothing_before_a_refusal_is_told`, `a_wait_for_room_is_logged_once` | Implemented (WP-3.1; plan `2026-12-25-spec-promised-tests` S2.17) |
| SPEC-0007-R34 | While the governor is `paused`, the engine shall start no new extraction and no new embedding, shall keep every already committed file searchable in every stage its index supports, and shall resume pending jobs, not restart them, when the user resumes. | integration `pause_stops_new_work_and_keeps_search`; integration `resume_continues_pending_jobs` | Open |
| | **Engine contract: events, errors, crash, privacy (WP-3.1; every lane)** | | |
| SPEC-0007-R35 | The engine shall report index activity to the v2 subscriber only through typed `IndexerEvent` variants that carry lane, counts, durations, identifiers and a typed reason — never a full path, never a file name, never content; the frozen v1 `IndexProgress { phase, current, total, file, message }` that SPEC-0002-R9/R25 keeps on `EngineEvents` is out of this rule's scope and keeps its `file` and `message` fields. | unit `indexer_events_are_typed_and_carry_lane_and_reason`; unit `indexer_progress_events_carry_ids_and_counts_only`; unit `v1_index_progress_keeps_file_and_message` | Implemented (WP-3.1) |
| SPEC-0007-R36 | The pipeline shall report failures only through the typed variants of `IndexerError` and the existing `StoreError`/`InferError`/`ExtractError`, shall not panic on a malformed, vanished, locked, or unreadable file, shall never take a file that it cannot read now for one that is gone, broken, or unchanged, and shall have no free-text catch-all variant. | unit `pipeline_errors_are_typed_without_free_text`; unit `unreadable_and_vanished_files_yield_typed_outcomes`; unit `a_file_is_gone_with_its_name_or_its_folder`; unit `a_change_of_a_file_that_cannot_be_looked_at_waits_for_the_lane`; unit `a_rename_to_a_file_that_cannot_be_looked_at_stays_a_rename`; inspection of the enums | Implemented (WP-3.1) |
| SPEC-0007-R37 | If the process is killed during a fast-lane commit, a semantic batch, or a reconcile, then on the next open every committed file shall be present exactly once, no committed vector shall be lost, and the interrupted work shall be replayed by jobs without duplicating a lexical write or an embedding already cached. | crash tests `kill_during_fast_commit_replays_job`, `kill_during_semantic_batch_keeps_vectors_and_replays`, `kill_during_reconcile_finishes_on_next_open` | Implemented (WP-3.2) |
| SPEC-0007-R38 | On shutdown the engine shall cancel the lanes, finish or abandon the in-flight batch within the configured budget (R67), leave unfinished work as pending jobs, and never lose committed data. | integration `shutdown_finishes_or_requeues_within_budget`; unit `shutdown_never_loses_a_committed_file` | Implemented (WP-3.1) |
| SPEC-0007-R39 | No `IndexerError` display text, `Debug` text, or `tracing` span field or event emitted by the pipeline shall contain document or passage text, a file name, a root or file path, the data-directory path, or a query; the rule covers `IndexerError`, every `IndexerEvent`, and every pipeline span, and excludes only the v1 payloads for the screen: `IndexProgress { file, message }`, which SPEC-0002-R9/R25 freezes, and the folder of a health issue (ADR-0092) (§5.9). | integration `indexer_spans_contain_no_sentinels`; unit `indexer_errors_contain_no_sentinels`; unit `only_the_v1_payloads_may_carry_a_path` | Implemented (WP-3.1) |
| | **Change ingress (WP-3.1)** | | |
| SPEC-0007-R40 | A filesystem change shall be *accepted* only when the path's extension is in SPEC-0008 Appendix A and its file class is enabled — always for `Document`, for `Code` only while `index.code_indexing` is on (SPEC-0008-R6, ADR-0024), and for `Image` only while `index.image_ocr` is on (SPEC-0008-R33, ADR-0078); a change that is not accepted shall create no job, no file row, and no filename entry, and a path whose extension changes to one that is not accepted shall be treated as a removal of the old entry in the same commit. | unit `unsupported_extension_change_is_not_accepted_and_removes_the_old_entry`; unit `code_file_change_is_not_accepted_while_code_indexing_is_off`; unit `document_change_is_accepted_with_code_indexing_off` | Implemented (WP-3.1; `Image` class gated by `index.image_ocr` per ADR-0078) |
| | **v1 API compatibility (WP-3.1)** | | |
| SPEC-0007-R41 | The v1 `Engine::index_path` and `Engine::cancel_indexing` shall be façades over the scheduler: `index_path` shall add or reuse the root, start watching it when the root's watch setting is enabled (SPEC-0002 §4.2), submit a `Root` reindex scope, and block the calling thread until that scope's job handle resolves (never starting a second pipeline), and `cancel_indexing` shall cancel the `All` scope immediately so a blocked `index_path` returns with `cancelled` set, also one that still waits for its turn; the v1 signatures and payloads shall not change. A job handle shall resolve as soon as no job of its scope is left, whatever ended them, and at an exit (§5.2). | integration `index_path_runs_through_the_scheduler_and_is_single_flight`; integration `cancel_indexing_cancels_the_scope_and_unblocks_index_path`; unit `index_path_starts_watching_when_enabled`; unit `v1_index_path_payload_is_unchanged`; unit `a_scope_that_ended_is_forgotten`; unit `a_scope_waits_for_the_next_try_of_its_job`; unit `a_folder_removed_during_a_reindex_does_not_stop_the_others`; unit `a_scope_ends_when_its_generation_does`; unit `an_exit_answers_who_waits_for_a_scope` | Implemented (WP-3.1; amended v0.31) |
| SPEC-0007-R42 | When the watcher reports that a path was removed, the engine shall bypass the ingress gate of R40 and, in one writer transaction, finish each pending job of that path and of every path below it as `Skipped { Vanished }`, in every lane and generation, and delete their file rows, passages, filename entries, and vector entries. Once the writer resolves, the files shall be absent from every snapshot taken afterwards and need no further reconciliation. While the added folder is out of reach, nothing shall leave (R73). | integration `removed_file_is_deleted_from_every_index`; unit `removal_bypasses_the_ingress_gate`; unit `removal_finishes_pending_jobs_as_vanished`; unit `a_file_that_leaves_while_the_lane_reads_it_is_gone`; unit `a_change_of_a_file_that_is_gone_takes_it_out`; integration `deleted_file_is_absent_from_the_next_snapshot` | Implemented (WP-3.1) |
| | **Lane rate and estimate (maintainer direction, 2026-12-02)** | | |
| SPEC-0007-R43 | The lane status shall report `throughput_per_s` as the jobs that left the queue (done, skipped, or failed for good; a transient failure deferred to a retry has not left) per wall-clock second over a 10-second sliding window, in the same unit as `pending`, divided by at least one second so a burst never overstates it, and shall report `0` while the lane is idle (nothing pending and nothing in flight), is paused, or has settled nothing in the window; a clock that moves backwards shall not inflate it. | unit `fast_jobs_with_stalls_report_wall_clock_rate_not_per_job_speed`; unit `short_bursts_never_overstate_the_rate`; unit `rate_decays_to_zero_when_nothing_settles`; unit `the_window_forgets_old_settlements`; unit `a_backwards_clock_never_inflates_the_rate`; unit `lane_throughput_counts_jobs_that_left_the_queue_not_deferred_retries`; unit `paused_lane_reports_zero_throughput`; unit `drained_lane_reports_zero_throughput` | Implemented (D-0186) |
| SPEC-0007-R44 | The lane status shall report `eta_s`, the jobs ready now (pending minus those in backoff) divided by the measured rate and rounded up to whole seconds, only while all of these hold, and `None` otherwise: the lane has been busy for at least 5 s with at least 5 jobs settled in that span; the older and the newer half of that span each settled jobs and neither settled more than twice the other's; the lane is not paused; the reconcile state is `Idle`, so no walk or journal replay can still add jobs; for the semantic lane, the fast lane has no ready jobs; and the result is at most 24 h. | unit `steady_lane_offers_its_rate`; unit `eta_needs_five_seconds_of_observation`; unit `eta_needs_at_least_five_settled_jobs`; unit `eta_is_withheld_when_the_lane_changed_speed`; unit `eta_is_withheld_when_the_lane_just_stalled`; unit `idle_or_clock_skewed_meter_offers_no_steady_rate`; unit `eta_rounds_up_and_needs_a_rate_and_ready_jobs`; unit `eta_beyond_a_day_is_withheld`; unit `steady_lane_reports_jobs_ready_over_its_measured_rate`; unit `thin_evidence_offers_no_estimate`; unit `estimate_is_offered_only_while_the_backlog_is_final` | Implemented (D-0187) |
| SPEC-0007-R45 | The semantic lane shall embed at most `max_semantic_chunks_per_pass` (provisional 4,000) cache-missing passages per pass, leave the job pending and resumable when more remain, and keep the file's committed lexical passages searchable throughout; a later pass shall continue with the next missing passages, and the file shall be reported as semantically partial until every passage of its chunking has a committed vector. The backfill shall run at the job's existing band or lower, shall yield to interactive search, and shall never duplicate a vector or passage. | unit `semantic_budget_embeds_a_pass_then_resumes`; integration `partial_semantic_coverage_keeps_lexical_results`; unit `semantic_coverage_reaches_complete_over_multiple_passes` (no passage twice) | Implemented (ADR-0058) |
| | **OCR backfill and lane activity (v0.13; plan `2026-12-04-indexing-ocr-and-provider-speed`)** | | |
| SPEC-0007-R46 | When OCR candidates are re-enqueued because the OCR capability became ready (SPEC-0009-R14), the engine shall enqueue them with the persisted trigger `OcrBackfill` (string form `"OcrBackfill"`) in band 5 with an aging floor of band 4, so an OCR backfill job never outranks a pending text job whose effective priority is below band 4 (bands 0–3, and bulk text that has aged at least one step), at most ties a bulk text job younger than one aging step (the §5.2 tie-break orders them), ages among its own band, and runs once the text backlog drains. Coalescing shall treat `OcrBackfill` as the weakest trigger: it shall never raise an existing pending row's trigger or priority, while a stronger change (user open, user reindex, watcher) on a file with a pending `OcrBackfill` row escalates it as for any trigger (§5.2). `CapabilityReady` stays for model-failure retries. | unit `ocr_backfill_band_ranks_below_bulk_text_even_after_aging`; unit `ocr_backfill_trigger_round_trips_through_its_string_form`; store `coalescing_never_escalates_with_ocr_backfill`; store `user_open_escalates_a_pending_ocr_backfill_row`; integration `startup_with_text_and_ocr_backlog_embeds_text_files_first_before_ocr` | Implemented (plan S2.5, engine restart test) |
| SPEC-0007-R47 | **Retired in v0.18.** The one-time schema repair that demoted `CapabilityReady` OCR rows to `OcrBackfill` is no longer reachable: schema v11 quarantines every pre-release store below v11 and creates a fresh job table (ADR-0066). New rows use `OcrBackfill` directly through R46. | — (retired with the pre-release reset) | Retired (v0.18, ADR-0066) |
| SPEC-0007-R48 | The ready jobs the scheduler considers for one claim shall be the lane's top `k` jobs by effective (aged) priority over every ready job of that lane, with the §5.2 tie-break, never the top `k` by stored priority; the aging floors used by the store's query shall come from the same definition as the scheduler's (`JobTrigger::aging_floor`). A `claim()` microbenchmark at 100,000 pending rows shall be reported before and after the change. | store `ready_window_orders_by_aged_priority_past_a_full_window_of_lower_stored_priority`; property `ready_window_top_k_equals_full_aged_sort`; microbenchmark of the claim at 100,000 pending rows (before and after) | Implemented (plan S2.4) |
| SPEC-0007-R49 | `LaneStatus` shall carry an optional `activity` naming what the lane's in-flight job is doing now — `Extracting`, `Embedding { done, total }` passages of the current job, or `Ocr { page, total_pages }` — held in memory only, set before each OCR page and each embedding window, and cleared when the job finishes or yields. It shall carry counts only (no path, file name, or text, §5.9), shall be omitted from the serialized status when absent, and shall not change `throughput_per_s` or `eta_s` (R43, R44). | unit `lane_status_reports_ocr_and_embedding_activity_without_paths`; unit `lane_status_without_activity_omits_the_field` | Implemented (plan S4.3) |
| SPEC-0007-R51 | When a vector entry is deleted for any reason other than root removal (file deletion, re-chunk of a modified file, OCR page replacement), the store shall record its `(space_key, embed_key)` as an orphan in the same transaction; the engine shall periodically sweep orphans at least the grace period old (ADR-0065: 24 h) in batches of at most 1,000, deleting the `embedding_cache` row only when no vector entry of that space still carries the key, and shall never delete a referenced row. | store `deleted_file_cache_rows_are_pruned_after_grace`, `shared_cache_row_survives_deletion_of_one_copy`, `orphan_referenced_again_is_not_pruned`, `orphan_sweep_is_bounded_per_batch`, `orphan_sweep_is_idempotent`; property `sweep_never_deletes_a_referenced_cache_row`; engine `delete_then_create_within_grace_embeds_nothing` | Implemented (plan `2026-12-05-deleted-file-cache-and-rename-reuse` S1.2–S1.5; report `2026-12-05-rename-reuse`) |
| SPEC-0007-R53 | A resumed partial extraction or OCR append shall take its document character cursor from storage metadata (`file_coverage.extracted_chars`, maintained in the same transaction as the passages) and shall never read or maintain a stored copy of the full document text; an OCR page replacement shall delete and reinsert lexical entries by rowid without needing the old text. | store `incremental_ocr_tracks_extracted_chars_without_file_contents`; unit `commit_file_segment_uses_coverage_chars_not_document_text` | Implemented (v0.18, ADR-0066) |
| SPEC-0007-R54 | While no lane has work and no reconcile walk is running, the engine shall issue a bounded, resumable `WriteCommand::IncrementalVacuum { pages }` after a cache-orphan sweep or generation GC, so freed pages return to the filesystem without a blocking full `VACUUM`; the vacuum shall run in its own writer transaction and shall never pause search or a lane's next job. | store `idle_incremental_vacuum_reclaims_freed_pages`; engine `idle_vacuum_is_bounded_and_runs_only_when_idle` | Implemented (v0.18, ADR-0066) |
| SPEC-0007-R52 | When the watcher reports a rename or move of a path inside one root (a paired `From`/`To`, or one event naming both paths), the engine shall treat it as one rename: if the stored row at the old path has the new path's size, modification time, and extension, and the new path is accepted (R40) and not ignored, it shall keep the row's `FileId`, passages, vectors, and OCR rows, and the ended jobs that record what its reading gave (SPEC-0002-R71), update its path, `doc_id`, title, and filename entry (replacing any row already at the destination), and run no extraction, OCR, or embedding; a folder rename shall do the same for every file under it, matched on path-segment boundaries. Otherwise it shall fall back to R42 removal plus a create. A move between two indexed roots, paired in one watcher batch by file name, extension, and signature with exactly one candidate, shall move the row to the new root the same way. | unit `watcher_rename_pair_maps_to_renamed`, `unpaired_rename_from_falls_back_to_remove`, `later_remove_cancels_rename_pairing`; integration `watched_rename_keeps_file_id_and_skips_extraction`, `watched_folder_rename_keeps_every_file_id`, `a_folder_rename_told_twice_keeps_every_file_id`, `a_renamed_file_keeps_the_record_of_its_reading`, `a_renamed_scan_still_waits_for_its_recognition`, `rename_then_create_at_old_path_succeeds`, `renamed_with_changed_signature_gets_one_modify_job`, `rename_changing_extension_reextracts`, `rename_to_unaccepted_extension_removes_the_file`, `rename_into_ignored_path_removes_the_file`, `rename_over_existing_indexed_path_replaces_it`, `renamed_ocr_file_keeps_ocr_rows`, `cross_root_move_keeps_file_id`, `ambiguous_cross_root_move_falls_back`, `cross_root_move_into_excluded_path_removes_the_file`; store `move_file_updates_root_and_coverage`, `a_moved_file_takes_its_ended_jobs_to_the_counts_of_the_new_root` | Implemented (plan `2026-12-05-deleted-file-cache-and-rename-reuse` S2.2–S3.2; report `2026-12-05-rename-reuse`; the ended jobs: plan `2026-12-25-search-ranking` S2.19) |
| | **Provider-mode rebuild, OCR engine release, ceiling-bound OCR, and idle reranker eviction (v0.20; plan `2026-12-06-performance-auto-storage-and-bench-hardening`)** | | |
| SPEC-0007-R56 | When the governor mode returns from `Paused` to `Default`, the engine shall rebuild the text-embedder indexing session under the provider the current policy and measurements select for `Indexing`, so indexing that was built in paused CPU fallback continues on the selected accelerator without a restart. The resident query session serves searches throughout; when the selection moves a provider, a new model is loaded beside the old one and takes its place (SPEC-0012-R56, v0.40). A build started before the transition keeps its results, and the transition creates or promotes no generation. | integration `paused_to_default_rebuilds_indexing_session_for_auto_gpu`; SPEC-0012-R56's paused-selection rule stays in force | Implemented |
| SPEC-0007-R57 | Each `OcrLane` release path - `release_now`, `release_if_idle`, and `release_on_pressure` - shall drop the lane's only `Arc<dyn OcrEngine>` together with its sessions, so the engine is genuinely freed, shall be idempotent and safe when no engine is loaded, and shall leave the next OCR job to reload the engine through the existing factory with the same identity and provenance, so the reload changes no recorded outcome (SPEC-0009-R19, R20). | unit `ocr_lane_release_drops_last_engine_arc` (refcount reaches zero, next job reloads); SPEC-0009-R26 stays in force | Implemented |
| SPEC-0007-R58 | The OCR pass shall take its pause and work bounds from the governor's effective memory ceiling - the dynamic host-RAM value of R31 - and never from a fixed floor constant, so that the pass pauses under the same ceiling as the semantic and visual lanes, resumes below the recovery threshold, and a host whose ceiling is computed from its own RAM gets a bound that follows it rather than the reference-hardware floor. | inspection: the OCR pass reads the effective ceiling from the governor hint, not a constant; `memory_ceiling_pauses_semantic_lane_not_search` stays green | Implemented |
| SPEC-0007-R59 | When no rerank work has needed the reranker for 120 seconds of idleness, the engine shall evict the resident reranker and release its sessions, recording the moment of last use; the next rerank need shall load it lazily and, while that load runs, the pipeline shall keep the previous ordering and report the degradation as SPEC-0010-R48 requires; an active query or indexing batch shall not be interrupted by the eviction. | integration `idle_reranker_unloads_after_120s_inactivity` (`crates/seeky-engine/tests/rerank_pack.rs`, fake clock); R50 stage 2 stays in force | Implemented |
| SPEC-0007-R60 | For `FileClass::Document`, the fast lane and OCR commit path shall compute and persist `files.doc_context` from in-document text only (`FileClass::Code` leaves it `None`; existing v12 OCR files receive a one-shot idempotent background backfill without re-OCR), the semantic lane shall embed passage `ordinal = 0` using the de-noised table-linearized document head plus `doc_context` without adding extra embedding calls or file paths, and renaming a file without content changes shall reuse both `doc_context` and its cached passage-0 embedding (ADR-0077, ADR-0081). | integration `renamed_file_reuses_doc_context_and_doc_head_vector`; integration `ocr_commit_disambiguates_portuguese_dates_for_doc_context`; integration `ocr_doc_context_boosts_retrieval_and_rerank_without_leaking_into_snippets` | Implemented (ADR-0077, ADR-0081) |
| SPEC-0007-R61 | Every indexing entry point (`scan_root`, startup `reconcile` for both directories and files, watcher ingress and `rename_event`, `class_of_rel_path`, and `prepare_file`) shall enforce the default defense-in-depth exclusion policy of ADR-0079 strictly on path segments below the registered root (never rejecting the root itself or ancestors above it): dot-prefixed files and directories (`name.starts_with('.')`), OS hidden and system attributes (`FILE_ATTRIBUTE_HIDDEN`/`FILE_ATTRIBUTE_SYSTEM` on Windows, `UF_HIDDEN` on macOS), `.env` and secret/encrypted/vault/key files (including compound patterns `*.env.*`, `*.sops.*`, `*.vault.*`, `*.enc.*`, `*.encrypted.*`, `*.age.*`, `*.gpg.*`, `*.pgp.*`), disk images (`.vhd`, `.vhdx`, `.vmdk`, `.vdi`, `.qcow2`, `.iso`, `.img`, `.dmg`), Office/editor temp and lock files (`~$*`, `*.swp`, `*.tmp`, `*.bak`, etc.), lockfiles and minified bundles, and the excluded build/dependency/output/OS folders (`node_modules`, `target`, `dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`, etc.); previously indexed files under newly excluded paths shall be pruned on the next startup reconcile, and a watched rename into an excluded or hidden path shall remove the indexed entry (R52). | unit `dotfiles_and_dotfolders_are_ignored`, `env_secret_encrypted_vault_and_key_files_are_ignored`, `disk_images_temp_files_lockfiles_and_minified_assets_are_ignored`, `build_dependency_and_os_folders_are_ignored`, `normal_documents_and_source_files_are_not_ignored`, `root_ancestors_do_not_trigger_is_ignored_under`, `os_hidden_attribute_is_detected_on_supported_platforms`, `ingress_rejects_ignored_segments_and_dot_only_names`; integration `scan_and_reconcile_exclude_dotfiles_env_encrypted_lockfiles_and_build_dirs`, `reconcile_prunes_previously_indexed_files_under_newly_excluded_paths`, `watcher_ignores_excluded_and_hidden_paths_and_removes_on_rename_into_excluded`, `scan_and_reconcile_skip_os_hidden_files_and_folders` | Implemented (ADR-0079, plan `2026-12-07-indexing-exclusions-and-hidden-files`) |
| SPEC-0007-R62 | Every fast-lane commit, skip rows included, shall stamp the file with its format's extraction recipe version; the replay guard shall treat a file whose stamp is lower than the current version of its format as changed (v0.31: lower than the version that holds for this file, SPEC-0008-R38, so that a file with text is not read again because files without text became readable; a file without a passage that is refused again shall get the new stamp, and a file with text whose reading fails shall keep its text and its stamp), and a stale partial file shall restart at offset 0; after each root reconcile that found the root available, the engine shall compare the root's stored recipe table, which names both versions of every format and TIFF by itself, with the build's and, when they differ, enqueue that root's stale rows with the persisted trigger `ExtractorUpgrade` (band 5, aging floor 4) in batches, wake the lanes, and then store the root's table; an unavailable root keeps its old table and is swept when it returns; unchanged recipes cost one row read per root and no job (ADR-0091). | unit `stale_recipe_bypasses_the_unchanged_signature_guard`; unit `current_recipe_keeps_the_replay_guard`; unit `stale_recipe_partial_file_restarts_from_the_beginning`; unit `skip_row_is_stamped_with_its_format_recipe`; unit `failed_reextraction_keeps_the_stored_version_and_stamp`; unit `extractor_upgrade_trigger_round_trips_and_ranks_behind_text_work`; integration `recipe_bump_reenqueues_only_the_bumped_formats`; integration `unchanged_recipes_do_no_upgrade_work`; integration `upgrade_sweep_is_idempotent_after_an_interruption`; integration `offline_root_is_swept_when_it_becomes_available`; integration `search_is_served_while_the_upgrade_sweep_runs`; integration `upgraded_0_7_3_store_reextracts_glued_docx_words_once`; unit `a_refused_file_gets_the_new_stamp_when_it_is_refused_again`; integration `a_change_for_files_without_text_starts_the_sweep` | Implemented (ADR-0091, plan `2026-12-08-extractor-recipe-versions`; the second version: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0007-R63 | Each root watcher shall be built with symlink following off and access events masked (the indexer's walk rule). The engine shall classify every watcher error by its typed kind as benign, ignored (permission denied under an ADR-0079 exclusion), partial (permission denied under an included path; the watcher stays), resource limit, unavailable, or internal (these drop the root's watcher), shall never write a watcher error into the indexing health fields, and shall never persist `watch_enabled = false` because of a failure. A degraded root shall retry automatically on a capped backoff (30 s, 2 min, 10 min, 30 min; partial and permanent failures retry only on open or on request through `set_root_watching(id, true)`), and while it stays degraded the engine shall reconcile that root through the scheduler on a 10 min, 30 min, 2 h backoff, so Pause and the governor apply. An event carrying the rescan flag shall schedule a reconcile of its root and set no health issue; a watcher error no longer reconciles every root. A panic while processing a watch batch shall be caught and logged, followed by a reconcile of every root, and the worker shall resume after a capped backoff, except during shutdown (ADR-0092). (v0.27) A watch batch that could not be applied shall be followed by a reconcile of the folders it had messages of: at once, and for later failures of the same folder no sooner than the 10 min, 30 min, 2 h backoff allows. (v0.31) The files that arrived or changed in a batch that asks for a reconcile of their root are left to that reconcile; removals and renames are applied at once. | unit `watcher_config_disables_symlink_following`, `watcher_config_drops_access_events`, `resource_and_start_failures_drop_the_watcher`, `path_not_found_is_ignored`, `watcher_issue_ignores_excluded_paths`, `symlink_loop_is_not_a_health_issue`, `retry_backoff_is_bounded`, `reconcile_fallback_stops_after_recovery`, `degraded_watch_reconciles_periodically`; integration `symlink_loop_in_an_included_non_pruned_subdirectory_is_not_a_health_issue`, `permission_error_in_an_included_folder_degrades_watcher_not_index`, `watch_limit_sets_watcher_issue_and_keeps_preference`, `watcher_failure_does_not_persist_watch_enabled_false`, `watcher_issue_clears_on_root_removal`, `watcher_issue_clears_on_successful_watch_toggle`, `rescan_flag_triggers_a_reconcile`, `rescan_does_not_set_a_health_issue`, `a_walk_takes_in_the_new_files_of_its_batch`; integration `reconcile_requested_during_a_run_is_queued_not_dropped`, `reindex_updates_health_without_a_restart`, `degraded_watch_retries_with_backoff_and_recovers`, `partial_watch_keeps_watcher_and_marks_partial`, `unavailable_watch_drops_watcher_and_falls_back`, `watch_worker_exit_degrades_and_restarts`, `retry_now_restarts_watching`, `periodic_reconcile_respects_pause_and_governor`, `degraded_watcher_never_reports_an_index_error`, `unresolved_degradation_stays_visible_with_watcher_copy`, `reindex_does_not_clear_watcher_issue`; unit `watcher_issue_counts_and_timestamps_dedupe`, `health_issues_are_bounded`, `successful_reindex_clears_index_issue`, `failed_reindex_sets_index_issue`, `index_errors_are_last_run_only`; integration `a_failed_watch_batch_reconciles_its_folder`; unit `a_lost_batch_owes_one_walk_and_then_waits` | Implemented (ADR-0092 Proposed, plan `2026-12-09-watcher-safety-and-health-issues`, S2.1–S3.8) |
| SPEC-0007-R64 | While the page check of SPEC-0006-R61 is pending, every lane shall be paused with `Verifying`, no job shall be claimed, and the engine shall start no write of its own: the startup reconcile, watcher changes, class sweeps, one-time backfills, the high-DF memo, a changed analyzer recipe, and the resume of a semantic build wait. The reconcile that follows finds a watcher change dropped meanwhile, or the next one does if a full disk stops it; what waits for room (R33) goes on only after the check; a class that was switched is swept when the check passes. Search and user commands shall not wait. When the check passes, the lanes shall resume and the reconcile shall start. When it finds damage, the lanes shall stay paused with `WritesPaused` for the run, a caller that waits for a reindex shall return, a new reindex shall be refused with `Corrupt { Database }`, and health shall carry the typed issue `database_damaged` in the `indexing` domain (ADR-0092). A check that could not run for a reason that says nothing about the pages shall be tried again, with the lanes still paused. Shutdown shall cancel the check without waiting for it to finish, and no reconcile shall start afterwards. | unit `lanes_wait_for_the_page_check_after_a_kill`; unit `page_damage_stops_the_lanes_and_reports_an_issue`; unit `shutdown_cancels_the_store_checks`; unit `a_check_that_could_not_run_is_tried_again`; unit `a_class_switched_off_during_the_check_is_removed`; unit `a_changed_analyzer_waits_for_the_page_check`; unit `a_queued_run_is_dropped_when_the_engine_stops`; unit `room_does_not_end_the_wait_for_the_page_check` | Implemented (ADR-0096, plan `2026-12-22-large-index-responsiveness` S2.4) |
| SPEC-0007-R65 | While `Store::lexical_merge_due` is true and neither lane has work, no search and no reconcile walk is running, the engine is not stopping, and writes are not paused, the idle tick shall submit `MergeLexical` steps of `indexing.merge.pages_per_step` pages for up to `indexing.merge.tick_ms`, shall end the tick when a search begins, and shall leave at least `indexing.merge.pause_ms` between two ticks. (ADR-0098) | engine `idle_merge_runs_only_when_idle_and_stops_when_nothing_is_due` | Implemented (S1.2) |
| SPEC-0007-R66 | After an open, and after a deferred page check has passed (R64), the engine shall finish the root removals that the store has recorded (SPEC-0006-R69) in the background, in transactions of about 4,096 passages, without holding back the lanes, and shall then promote a building generation that is complete without them and reconcile all roots, because a folder inside the removed one may have files that the removed one held. When a root that is added already has files, the engine shall queue the work they still miss, as at an open. (ADR-0099) | engine `stopped_folder_removal_is_finished_after_reopen`; engine `folder_inside_a_recorded_removal_is_indexed`; engine `finished_removal_lets_the_new_generation_take_over`; engine `folder_added_again_gets_its_missing_vectors` | Implemented (S2.3) |
| SPEC-0007-R67 | All steps of `Engine::shutdown` shall share one deadline, `indexing.shutdown_budget_ms` after its start; a step that starts later shall wait at most 100 ms, no step shall wait without a limit or block on a full queue, and the failure of one step shall not leave out the steps after it. The store shall get what is left of the budget, and at least 500 ms, as the grace of SPEC-0006-R68. If the writer is `StillRunning`, the engine shall return and keep the instance lock until the process ends. (ADR-0099) | engine `engine_shutdown_has_one_deadline`; engine `failed_step_does_not_end_the_exit`; engine `shutdown_does_not_block_on_a_full_intake`; engine `lock_is_kept_when_the_writer_does_not_end` | Implemented (S2.3) |
| SPEC-0007-R68 | (ADR-0100) When the semantic lane has been idle for 120 s after an indexing job used the text model, the engine shall release what indexing left in memory: the whole text model when its query session is on an accelerator, whose memory stays while any session is on the device, or when the card had too little memory at the load (SPEC-0012-R68, ADR-0103), so that the next load reads it again, and otherwise the indexing session. A model that has served only searches since it was loaded shall stay loaded. After an accelerator failed while serving or was slower than the CPU (SPEC-0012 R7 and R67), the engine shall release the text model, the OCR session, and the reranker when an indexing job next takes the text model or at the next idle tick, whichever comes first. Neither release shall happen while a query is active. A released model shall load again at the next search or job; lexical results shall not wait for it. | unit `indexing_memory_goes_after_the_idle_time`; unit `a_model_that_only_searches_stays`; unit `only_a_failure_while_serving_is_a_loss`; engine `an_idle_engine_gives_the_accelerator_back`; engine `a_model_that_a_job_loaded_goes_again`; engine `a_job_loads_the_model_again_after_a_loss`; engine `a_lost_accelerator_is_released_at_once`; unit `slower_than_the_cpu_is_a_loss`; engine `an_idle_engine_drops_a_model_that_lacked_gpu_memory` | Implemented |
| SPEC-0007-R69 | (ADR-0101) The user shall be able to exclude subfolders of a root, and names by one list of patterns for all roots, in addition to R61. Patterns are globs matched without regard to case against the path below the root: `*` matches any characters inside one segment, `?` one Unicode character, and a segment `**` zero or more segments; a pattern matches at any depth, which a leading `*/` or `**/` repeats, unless a leading single `/` binds it to the root; a trailing `/`, `/*` or `/**` limits it to folders and their content; `\` equals `/`; surrounding spaces, empty lines, and empty or `.` segments are dropped; case is Unicode case, and composed and decomposed letters are equal. A match on a folder excludes everything in it. A subfolder is a literal path, never a pattern, compared by whole segments, without regard to case on Windows and macOS and with case elsewhere. A pattern without a Unicode letter or digit, with a `..` segment, with a drive (`x:`) or network path (`//`), or with more than 256 characters, and a list of more than 200 patterns, shall be refused with a typed reason, and nothing of that list is saved. A subfolder that is the root itself or outside it shall be refused. One immutable set shall hold the name rules of R61, the patterns and the subfolders, and every entry point of R61 shall ask it: an excluded path gets no job, no file row, and no filename entry, and its content is not opened. No job of an excluded path shall run, and a job that was running when its path was excluded shall leave no entry. A rename into an excluded path removes the entry, and one out of it creates it (R52), also for files inside a renamed folder. | unit `each_documented_pattern_matches_as_documented`, `separators_and_case_do_not_matter`, `patterns_that_exclude_everything_are_refused`, `a_subfolder_is_a_literal_path`; property `matching_never_panics`, `a_folder_match_covers_everything_below`; engine `every_entry_point_refuses_an_excluded_path`, `a_rename_into_an_excluded_folder_removes_the_entry`, `a_rename_out_of_an_excluded_folder_indexes_the_file`, `a_folder_rename_applies_the_exclusions_to_the_files_inside`, `a_queued_file_is_not_processed_after_its_exclusion`, `a_job_running_at_its_exclusion_leaves_no_entry`, `a_burst_in_an_excluded_folder_creates_no_work` | Implemented (user-exclusions S2.3) |
| SPEC-0007-R70 | (ADR-0101) A change of the exclusions shall be saved before it applies, and the call shall not wait for the index work. A worker shall remove the entries and waiting jobs that are now excluded, found by their stored paths, in transactions so short that a commit of a lane waits for about 50 ms at most, and shall never touch a file on disk; it shall then reconcile the roots for which something was taken out of a list, the roots that an unreadable list had blocked, and a root that overlaps one from which files were removed. The last saved value wins, and an interrupted change is finished after the next open from the stored paths, also when the root is offline. Before a change is saved, the engine shall be able to tell how many indexed files would leave the index, with at most ten of their paths, without reading the disk. When a saved list cannot be read or breaks the rules of R69, its root (every root for the patterns) shall take no new or changed file, none of its waiting jobs shall run or be finished, it shall not be reconciled, a reindex of it shall fail while a reindex of all roots skips it, and its entries shall stay, except that a watched deletion removes its entry and a watched rename removes the old one. Health shall carry the typed issue `exclusions_unreadable` in the `indexing` domain until a valid list is saved. Patterns, subfolders and example paths shall not be logged. | engine `taking_an_exclusion_back_restores_the_files`, `an_interrupted_exclusion_is_finished_at_the_next_start`, `the_preview_counts_what_the_change_removes`, `an_unreadable_list_stops_new_files_and_keeps_the_index` | Implemented (user-exclusions S2.3) |
| SPEC-0007-R71 | (ADR-0101) A folder `Temp` or `tmp`, in any case, directly under a root that has no parent folder, such as `D:\`, shall be excluded like the names of R61, also for an existing index. A deeper folder of that name, a file of that name, and a root that is itself such a folder shall not be. | unit `only_a_temp_folder_at_a_drive_root_is_excluded` | Implemented (user-exclusions S2.4) |
| SPEC-0007-R72 | (ADR-0102) A lane that may not work or finds no work shall sleep until the first of: an announced change (a store commit, a change of the governor mode or of a lane pause, the end of a search, a walk, or a speed test, and an exit), its next deadline, or 30 s. It shall take the state of the announcements before it looks for work, so that no announcement is lost to a lane that is busy. Every task that an idle lane does by itself shall have a deadline: the retry of a job, the releases of R59, R68 and SPEC-0009-R26, the sweep of R51, the vacuum of R54, the merge of R65, and the clean stamp of ADR-0095. The once-a-minute diagnostics (SPEC-0017 R10, R12, R13) and the look for room of R33 may wait for the 30 s. A deadline that had passed before the lane looked for work, and that its task did not take, shall not shorten the sleep; one that passed during the look shall be due at once. The power source (R5) shall be read before each job, unless the last reading is less than a second old, and every second while the semantic lane has work, in full speed, or while the battery policy pauses a lane; the memory shall be read every second while a lane is paused for it (R50, R55) and while the fast lane works. A lane that waits for room on the disk does not work. A job that a lane finds after a sleep that nothing announced shall run and be logged as `lane.missed_wake` with the lane and the delay only. | unit `a_wake_up_reaches_a_lane_that_was_busy`; unit `a_wake_up_between_the_look_and_the_sleep_is_kept`; property `no_order_of_events_leaves_ready_work_asleep`; unit `a_deadline_that_has_passed_does_not_count`; unit `a_commit_does_not_stretch_a_short_wait`; engine `a_deadline_that_passes_during_the_look_is_due_now`; engine `a_new_job_starts_without_a_poll`; engine `semantic_work_starts_after_its_fast_job`; engine `a_retry_starts_when_it_is_due`; engine `resume_starts_the_lanes`; engine `the_end_of_a_speed_test_starts_the_lanes`; engine `the_end_of_a_search_or_a_walk_is_a_wake_up`; engine `idle_memory_goes_without_a_poll`; engine `a_deadline_that_stays_due_does_not_spin`; engine `an_exit_does_not_wait_for_a_deadline`; engine `the_safety_check_finds_unannounced_work`; engine `every_idle_task_has_a_deadline`; engine `the_power_source_is_watched_only_while_it_matters`; engine `a_lane_that_waits_for_room_sleeps`; engine `a_clock_jump_runs_what_became_due`; engine `an_idle_engine_sleeps`; report `2026-12-23-idle-wake-ups` | Implemented |
| SPEC-0007-R73 | If a root is out of reach (an unplugged disk, a share that is down), or a folder below it cannot be read, then the reconcile and a manual reindex, which walk a root in the same way (§5.6), shall keep the entries of the files there; so shall a change or a removal that the watcher reports while the root is out of reach (Linux reports every folder of an unmounted disk as removed). A root out of reach shall show as `ReconcileState::Failed` and shall not stop the other roots of the scope; a reindex that could read none of its roots shall fail with `IndexerError::Io`. | integration `reindex_of_a_folder_out_of_reach_keeps_its_entries`; integration `reindex_keeps_the_entries_of_an_unreadable_subfolder`; integration `reindex_all_goes_on_after_a_folder_out_of_reach`; integration `a_disk_that_goes_away_during_a_walk_keeps_its_entries`; integration `a_watched_change_does_not_empty_a_folder_out_of_reach`; integration `a_rebuild_of_a_root_that_is_not_there_keeps_its_rows`; integration `a_rebuild_keeps_the_rows_of_a_folder_it_cannot_read`; integration `a_change_below_a_root_that_is_not_there_removes_nothing`; unit `a_listing_that_ends_with_an_error_is_not_complete` | Implemented (plan `2026-12-25-spec-promised-tests`) |
| SPEC-0007-R74 | A file that a walk did not find shall leave the index only when a second look, right before its removal, finds that it is gone or that the rules in force (exclusions, class switches) leave it out. So a file that arrives, comes back, or is replaced while the walk runs shall keep its entries, and a file whose name changed only in its capital letters shall have one entry, with the name that the folder shows. A file that leaves shall take its waiting jobs with it, and a scope that waits for one of them shall go on without it. The reconcile, a manual reindex, and the sweeps of the exclusions and the class switches shall remove files in this one way. | integration `a_file_that_arrives_during_a_walk_stays_in_the_index`; integration `a_file_replaced_during_a_walk_stays_in_the_index`; integration `a_rebuild_keeps_files_indexed_while_it_runs`; integration `a_renamed_spelling_leaves_no_second_entry`; integration `a_scope_does_not_wait_for_a_file_that_a_reconcile_removed` | Implemented (plan `2026-12-25-spec-promised-tests`) |
| SPEC-0007-R75 | When a walk (the reconcile or a manual reindex) finds a file as the index knows it, and the last job of that file in a lane ended because the file, its disk, or the database was out of reach (`Vanished`, `PermissionDenied`, `Io`, `Busy`, `Store`), then it shall queue that job again, with the same trigger and for the same lane and generation; a file that is read again gets its semantic job too. So a scan that waits for its text recognition, a long text of which a part is missing, and a file that an update reads once more (R62) go on when the disk is back, though nothing about the file changed. A manual reindex shall wait for these files as for changed ones. A file that has an answer, also the answer that it is broken or has no text, shall not be asked again. | store `jobs_that_left_their_file_unread_are_listed_per_folder`; unit `a_walk_asks_again_only_what_a_job_could_not_read`; integration `a_long_text_is_read_to_its_end_when_its_disk_is_back`; integration `a_file_to_read_again_after_an_update_waits_for_its_disk`; integration `a_scan_is_read_when_its_disk_is_back` | Implemented (plan `2026-12-25-spec-promised-tests`) |
| SPEC-0007-R76 | (ADR-0122) `LaneStatus` shall carry an optional `processor`, `cpu` or `gpu`: the class of the processor that runs the work in flight of the lane. In the semantic lane the worker shall write it together with the activity of R49, before each embedding window and each OCR page, from the provider that the model reports in force at that moment (SPEC-0012-R64), and the two shall leave together. So a fallback inside a window or a page shows at the next one, and the batches with which SPEC-0012-R67 measures the CPU do not change the value. The fast lane runs no model and shall report `cpu` while a job is in flight. The visual lane runs no model yet and shall report none. The field shall be absent, and omitted from the serialized status, when the lane has no such work, for a page of a pass that has no OCR engine, and for a provider that does not ship. A page of a pass with an engine reports it from its start, also when its picture is unchanged and its stored text is then kept. Reading the status shall copy the value and ask no model, so that it never waits for a batch. The field names no provider, model, or device. | unit `a_provider_that_does_not_ship_has_no_processor`; unit `lane_status_without_a_processor_omits_the_field`; unit `an_embedding_window_says_where_it_runs`; unit `a_fallback_shows_at_the_next_window`; unit `an_ocr_page_says_where_it_runs`; unit `a_page_without_an_engine_names_no_processor`; unit `the_processor_leaves_with_the_activity`; unit `reading_the_status_asks_no_model`; unit `the_fast_lane_runs_on_the_cpu_while_it_works` | Implemented (plan `2026-12-27-cpu-or-gpu-badge`, S2.1-S2.3) |
| | **Speed modes (v0.39, ADR-0125; plan `2026-12-27-economical-and-full-speed-modes`)** | | |
| SPEC-0007-R77 | All indexing work (the indexing sessions of the text and OCR models, the lanes, the walk of the folders, and the ingest) shall take its cores, quality of service, and priority from the thread plan of the mode and of the processor that runs it, and each indexing session of a model shall have the number of threads of the plan (the number of threads of the walk stays that of §4.7). A pure function shall make the plan from the topology that the system reports, without the brand or the model. On the CPU in `default`: with two or more kinds of cores, one thread for each physical efficient core, at most 4; with one kind, or when nothing is known, at most 4 and at most half of the physical cores, at least 1; with EcoQoS and a priority below normal, never idle. On the CPU in `full_speed`: one thread for each physical core, with high quality of service, normal priority, and a preference for performance cores. On an accelerator: one thread, with the quality of service of the mode. A change of the mode shall reach sessions and lanes that already exist, whoever made it (v0.40). Threads of searches, of the store writer, and of the window shall never follow the plan. When the thread of a lane loads a model that a search may be waiting for, the load shall run at normal priority and quality of service, on any core (v0.40). Where the system has no such request (Linux, macOS), the number of threads shall still hold. | unit `default_plan_prefers_efficient_cores`, `default_plan_on_one_class_uses_few_threads`, `full_plan_prefers_performance_cores`, `a_processor_with_three_classes_has_a_plan`, `an_unknown_processor_has_a_plan`; property `a_plan_never_exceeds_the_processor`; integration `default_mode_places_indexing_threads`, `full_speed_places_indexing_threads`, `query_threads_are_never_placed`, `a_mode_change_moves_the_lane`, `full_speed_that_ends_by_itself_moves_the_lane`, `the_load_that_a_search_can_wait_for_runs_at_normal_speed`, `a_model_change_into_an_emptied_slot_runs_at_normal_speed` | Implemented (v0.40, plan 2026-12-27 S3.2) |
| SPEC-0007-R78 | While in `default` on a processor with two or more kinds of cores, a lane shall note after each batch or page on which kind of core it runs, without a wait and without a timer. When fewer than 80 % of the first 64 samples since the mode began (the start of the engine, or the change to `default`) are on efficient cores, the engine shall name these cores with CPU Sets for all indexing threads until the mode ends, also for sessions that are built again, and shall log it once. The share of the samples on efficient cores shall be in `index.summary` (SPEC-0017-R18) and in Diagnostics. A processor with one kind of core shall have no share and no CPU Sets. | unit `work_on_the_wrong_cores_adds_cpu_sets_once`, `one_class_never_adds_cpu_sets`; integration `work_on_performance_cores_names_the_efficient_ones` | Implemented (v0.39, plan 2026-12-27 S3.4) |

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
pub enum JobTrigger {
    UserOpened, UserReindex, Watcher, Reconcile, BulkScan, GenerationBuild,
    /// v0.5 ([SPEC-0009](SPEC-0009-ocr-asset-pack.md) R14, §7.1 A-3): the OCR
    /// capability became `Ready`, so the candidate files are re-enqueued
    /// through the existing durable job path (`NewJob` →
    /// `WriteCommand::EnqueueJobs`, §4.6) that reconcile and `reindex` already
    /// use, without re-extracting them. It adds no lane, no new scheduling
    /// rule, and no new priority field; re-enqueuing is idempotent per §5.2's
    /// job identity, so a repeated transition cannot duplicate a row.
    CapabilityReady,
    /// v0.13 (R46): OCR backfill after the OCR capability became
    /// ready; band 5, aging floor band 4, the weakest trigger in coalescing.
    /// From v0.13 the capability-ready OCR re-enqueue uses this trigger;
    /// `CapabilityReady` keeps model-failure retries.
    OcrBackfill,
    /// v0.22 (R62, ADR-0091): re-extraction of a file whose extraction
    /// recipe is older than the build's; band 5, aging floor band 4.
    ExtractorUpgrade,
}

pub struct IndexJob {
    pub id: JobId,
    pub root_id: RootId,
    pub rel_path: RelPath,
    pub lane: Lane,
    pub state: JobState,
    pub trigger: JobTrigger,
    pub priority: i32,                        // effective, lower runs first
    pub generation: GenerationId,             // semantic lane: the generation to
                                              // fill; `GenerationId(0)` = "none"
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
version of the path is committed for this lane and generation", and correctness
never depends on it (§5.2).

**Identity.** The persisted key is `(root_id, rel_path, lane, generation_id)`
with `generation_id = 0` for every lane that is not per-generation (§4.6). Using
a sentinel rather than `NULL` keeps SQLite's `UNIQUE` meaningful (it treats
`NULL`s as distinct, which would allow duplicate fast-lane rows). This is what
lets an `active` and a `building` semantic job for one path coexist (R9, R21).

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

/// One scheduler per data directory (R13). Acquired BEFORE the store opens.
pub struct InstanceLock { /* OS advisory lock on <data-dir>/index.lock */ }
impl InstanceLock {
    pub fn acquire(data_dir: &std::path::Path) -> Result<InstanceLock, InstanceLockError>;
}
pub enum InstanceLockError { Held, Io(std::io::ErrorKind) } // no free text
```

`Scheduler::submit` is the only ingress of a change that the watcher reports
(ADR-0005). The reconcile, a user `reindex`, the sweeps and one-time repairs, and
the generation manager compare the files with the index themselves and queue their
jobs in batches. Every job goes through the store writer, which coalesces by
identity (§5.2). Ingress is filtered before a job exists (R40): the extension must
be in SPEC-0008 Appendix A and the file class enabled.

The lock is a small audited wrapper over an OS advisory lock. The crate (or the
`create_new` + process-liveness fallback) is chosen in the WP-3.1 brief with its
license checked under ADR-0022; the lock file is created empty, never written
with content, and released by the OS when the process dies. `InstanceLock` lives
in `seeky-engine`, not in `seeky-store`, precisely so the refusal happens before
`Store::open` (R13, F5).

### 4.3 Governor (`seeky-core`, driven by `seeky-engine`)

```rust
pub enum GovernorMode { Default, FullSpeed, Paused }
pub enum ModeChangeReason { User, BacklogDrained, PowerLost, Restart }
pub enum PowerSource { Ac, Battery, Unknown }

pub struct GovernorCeilings {
    // `cpu_share_percent` left in v0.39; an older payload with it still loads.
    pub memory_ceiling_bytes: u64,      // 0 = derive from the R3 budget
    pub memory_recovery_percent: u8,    // hysteresis, default 90
    pub battery_behavior: BatteryBehavior, // meaningful in default mode only
}
pub enum BatteryBehavior { PreferEfficient, PauseSemantic }

pub struct GovernorStatus {
    pub mode: GovernorMode,
    pub reason: ModeChangeReason,
    pub power: PowerSource,
    pub ceilings: GovernorCeilings,
    pub allow_discrete_gpu: bool,
}

pub trait PowerStatus: Send + Sync { fn current(&self) -> PowerSource; } // real + fake (tests)

impl Governor {
    pub fn status(&self) -> GovernorStatus;
    /// The constraint set the governor hands to the lanes and to `seeky-infer`.
    pub fn hint(&self) -> GovernorHint;    // seeky-core::infer, already defined by WP-2.1
}
```

`GovernorHint { indexing_threads, indexing_placement, indexing_max_batch_size,
indexing_max_batch_tokens, allow_discrete_gpu }` is the only channel from the
governor to inference: the governor passes constraints, the provider layer
(SPEC-0012) makes the measured choice. The number of threads and their place come
from the thread plan of the mode (R77), so the governor knows the processor
(v0.40). The governor therefore reports no provider
(v0.37, ADR-0122): where the work of a lane runs is in `LaneStatus` (R76), and the
provider of each role in SPEC-0012-R62.

### 4.4 Status and events

```rust
pub struct LaneStatus {
    pub lane: Lane,
    pub pending: u64,
    pub in_flight: u64,
    pub failed: u64,
    pub throughput_per_s: f32,          // jobs settled per wall-clock second, 10 s window; 0 when idle or paused (R43)
    pub eta_s: Option<u32>,             // ready jobs / steady rate, rounded up; None unless steady and final (R44)
    pub paused: Option<PauseReason>,
    pub activity: Option<LaneActivity>,  // v0.13 (R49): in-flight job's stage; counts only; omitted when None
    pub processor: Option<Processor>,    // v0.36 (R76): where that work runs; omitted when None
}
/// v0.36 (R76). `"cpu"` or `"gpu"`: a class, never a provider or a device.
pub enum Processor { Cpu, Gpu }
/// v0.13 (R49). Serialized with `stage` as the tag, snake_case.
pub enum LaneActivity {
    Extracting,
    Embedding { done: u32, total: u32 },  // passages of the current job
    Ocr { page: u32, total_pages: u32 },   // candidate pages of the current file
}
pub enum PauseReason {
    UserPaused, BatteryPolicy, MemoryPressure, DiskFull, WritesPaused,
    ModelUnavailable, ProviderUnavailable, GenerationNotReady,
    Verifying,                             // the store's pages are being checked (R64)
}

pub struct PartialReasonCount {
    pub reason: PartialReason,
    pub files: u64,                      // files that stopped for this reason; one reason per file
}

pub struct SkippedReasonCount {
    pub reason: JobErrorKind,            // the fast lane's typed result
    pub files: u64,                      // files with no indexable content for this reason
}

pub struct ChannelCoverage {
    pub channel: ChannelId,
    pub generation: GenerationId,        // coverage is always per generation (R17)
    pub active: bool,
    pub files_total: u64,
    pub files_complete: u64,
    pub files_partial: u64,
    pub files_truncated: u64,            // incomplete extraction/OCR coverage (ADR-0058)
    pub truncated_reasons: Vec<PartialReasonCount>, // per-reason breakdown; sums to files_truncated
    pub files_skipped: u64,              // no indexable content; filename entry only
    pub skipped_reasons: Vec<SkippedReasonCount>,   // per-reason breakdown; sums to files_skipped
    pub passages_total: u64,
    pub passages_embedded: u64,
    pub counting: bool,                  // v0.25: still being counted; every count is 0
}

pub struct CacheCounters { pub hits: u64, pub misses: u64, pub passages_reused: u64 }

pub enum ReconcileState { Idle, Walking { scanned: u64 }, JournalReplay { since: i64 }, Failed { reason: JobErrorKind } }

pub struct IndexStatus {
    pub governor: GovernorStatus,
    pub lanes: [LaneStatus; 3],
    pub coverage: Vec<ChannelCoverage>,   // one per live generation, active first
    pub cache: CacheCounters,
    pub reconcile: ReconcileState,
    pub queued_since_ms: Option<i64>,
}

pub enum IndexerEvent {
    ModeChanged { status: GovernorStatus, reason: ModeChangeReason },
    Progress { lane: Lane, done: u64, total: u64 },
    /// v0.5 (§7.1 A-3): `ocr` is the file's OCR detail when the job ran an OCR
    /// step, and `None` otherwise — every fast-lane and visual-lane job, and a
    /// semantic job that transcribed no page. `OcrJobSummary` is
    /// [SPEC-0009](SPEC-0009-ocr-asset-pack.md) §4.4's `seeky-core` type
    /// (`pages_total`, `pages_ocrd`, `pages_skipped`, typed file outcome); its
    /// `pages_total` is the candidate-page count, not the file's page count.
    /// `JobOutcome` is unchanged, so a `Done` job may carry a summary whose file
    /// outcome is `Unavailable { .. }`: the text layer was indexed and only the
    /// OCR step was deferred, which is not a skip. A `Skipped { reason:
    /// ImageOnly }` job carries `None`, because no OCR step ran. No field of the
    /// summary carries text, a file name, or a path (R39, SPEC-0009-R28).
    JobFinished { lane: Lane, outcome: JobOutcome, ocr: Option<OcrJobSummary> },
    LanePaused { lane: Lane, reason: PauseReason },
    LaneResumed { lane: Lane },
    BacklogDrained { lane: Lane },
    ReconcileFinished { scanned: u64, enqueued: u64, duration_ms: u64 },
}
```

`PauseReason` has no variant for leaving `full_speed`: that is a mode change
(`ModeChanged`), not a pause. Implementers must not add a free-text `detail`
field (R39).

**v0.5 event field (§7.1 A-3).** `JobFinished` gains one optional field and
nothing else: no new enum, no new variant, no second event stream, and
`JobOutcome` is untouched (SPEC-0009-R28). `OcrJobSummary` is not defined here:
it lives in `seeky-core`, and SPEC-0009 §4.4 owns its fields. Because the field
is `None` for every job that ran no OCR step, an emitter written before OCR
existed keeps its observable behavior by passing `None`.

### 4.5 Control surface and the v1 façade

Phase 3 adds **no** public `Engine` method and no new `EngineError` variant. The
control surface is a `seeky-engine` type, which keeps the Accepted SPEC-0002 v1
contract intact (F4 option b):

```rust
/// Obtained from the engine inside `seeky-engine`; not exposed on `Engine` in
/// Phase 3. SPEC-0002 v2 §10 (WP-4.3) publishes it verbatim when the progressive
/// API lands; WP-7.4 then consumes it through the shell.
pub struct IndexControl { /* handle into the same scheduler + governor */ }
impl IndexControl {
    pub fn set_mode(&self, mode: GovernorMode) -> Result<GovernorStatus, IndexerError>;
    pub fn mode(&self) -> GovernorStatus;
    pub fn status(&self) -> IndexStatus;                 // R14
    pub fn reindex(&self, scope: ReindexScope) -> Result<JobHandle, IndexerError>;
    pub fn subscribe(&self) -> IndexerEventReceiver;     // IndexerEvent (R35)
    pub fn cancel(&self, scope: &ReindexScope);          // R12
}

/// The pipeline's only error type (R36): typed, exhaustive, no free text.
/// Lives in `seeky-engine`, not `seeky-core`: it carries `#[from]` conversions to
/// `StoreError`, `InferError`, and `ExtractError`, which would violate the
/// core-dependency limit of SPEC-0001 §4.4 (review correction).
#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    #[error("indexing is already running for this data directory")] InstanceBusy,
    #[error("governor mode is not supported in this build")]        ModeRejected,
    #[error("reindex scope is empty or unknown")]                   InvalidScope,
    #[error("root-relative path is invalid")]                       InvalidRelPath,
    #[error("the saved exclusions cannot be read")]                 ExclusionsUnreadable,   // R70
    #[error("store error: {0}")]                                    Store(#[from] seeky_store::StoreError),
    #[error("inference error: {0}")]                                Inference(#[from] seeky_infer::Error),
    #[error("extraction error: {0}")]                               Extraction(#[from] seeky_core::ExtractError),
    #[error("io error: {0:?}")]                                     Io(std::io::ErrorKind),
}
```

`InstanceLockError::Held` maps to `EngineError::Io(WouldBlock)` at the `Engine::open`
boundary until SPEC-0002 v2 §10 is accepted; inside the engine it is
`IndexerError::InstanceBusy`.

The v1 `Engine` methods are façades over it and keep their signatures and payloads
(SPEC-0002-R9/R25, R41):

| v1 method | Phase 3 behavior |
|---|---|
| `Engine::open(config, events)` | acquires the instance lock, then opens the store (R13) |
| `Engine::index_path(path)` | `add_root` if needed, start watching when the root's setting is enabled, `control.reindex(ReindexScope::Root)`, then block on the `JobHandle`; never starts a second pipeline |
| `Engine::cancel_indexing()` | `control.cancel(&ReindexScope::All)`; the blocked `index_path` returns with `IndexSummary.cancelled = true` |
| `Engine::status()` | unchanged `EngineStatus`; `health` counters are a projection of `IndexStatus` |
| `Engine::set_backend` / `probe_backend` | unchanged; provider selection is SPEC-0012's, not a generation or governor concern (R7) |

`JobHandle` mirrors the v1 `IndexSummary` completion shape (counts, cancelled
flag) and adds the scope, so a user reindex can be awaited without a new
streaming API.

**Deferred public API.** The signatures above are the proposed
SPEC-0002 v2 §10 text, listed as a record in the PR; WP-3.1 does not depend on
that acceptance because nothing outside `seeky-engine` calls them in Phase 3.
A second `Engine::open` on a busy directory therefore surfaces through the
existing v1 error surface: `EngineError::Io(std::io::ErrorKind::WouldBlock)`
until v2 §10 adds the `IndexerBusy` variant. No enum is changed now, so no
exhaustive `match` in the workspace or the shell breaks.

### 4.6 Store additions (`seeky-store`)

The storage layout, writer actor, and generation lifecycle stay SPEC-0006's. This
spec adds the job semantics that SPEC-0006 §4.2 only sketched (its §7 Q12
allows that through a migration) and **replaces** two command shapes so each data
commit has exactly one canonical path (F8).

```rust
// Migration v3 (SPEC-0006 R3 rules: one IMMEDIATE transaction + user_version).
// jobs is recreated with its rows preserved:
//   PRIMARY KEY id; UNIQUE (root_id, rel_path, lane, generation_id)
//     generation_id INTEGER NOT NULL DEFAULT 0   -- 0 = not per-generation
//   adds, with these exact values for every preserved row:
//     lane        TEXT NOT NULL   -- 'fast' for kind in ('fast','lexical','extract'),
//                                 -- 'semantic' for kind in ('semantic','embed','embedding'),
//                                 -- 'fast' for anything else
//     trigger     TEXT NOT NULL   -- 'BulkScan' (every preserved job predates this schema)
//     state       TEXT NOT NULL   -- 'pending'
//     enqueued_at INTEGER NOT NULL-- the migration instant (now_ms)
//     updated_seq INTEGER NOT NULL-- commit_seq after the migration transaction
//   keeps: priority, attempts, not_before, last_error_kind
//   drops: kind (mapped into lane above)
//   semantic rows: generation_id = the active text generation when one exists,
//     else 0 = "bind on claim": the scheduler resolves generation 0 to the
//     active text generation when it claims the job and waits with
//     PauseReason::GenerationNotReady while none exists, so a semantic row is
//     never inert.
//   collisions: a merged row keeps the higher priority; on equal priority it
//     keeps the lowest (oldest) id; the preserved-row count is asserted.

impl WriterHandle {
    pub fn submit(&self, cmd: WriteCommand) -> Result<Pending<ChangeSeq>, StoreError>;
}
pub enum WriteCommand {
    /// REPLACES SPEC-0006 §4.5 `UpsertFile`: the fast-lane commit, its passages
    /// for every live text chunking, and the job completions in ONE transaction
    /// (R16, R37). `jobs_done` is empty on the PoC-migration and reindex paths.
    CommitFile { file: FileRecord, passages: Vec<PassageRecord>, jobs_done: Vec<JobId> },
    /// REPLACES SPEC-0006 §4.5 `PutVectors` + `PutCache`: cache entries, vector
    /// entries, and the job completions in ONE transaction (R22, R37).
    CommitEmbeddings { generation: GenerationId, entries: Vec<EmbeddedUnit>, jobs_done: Vec<JobId> },

    // New, job-only commands:
    EnqueueJobs(Vec<NewJob>),
    FinishJob { id: JobId, outcome: JobOutcome },   // failures, skips, shutdown
    PruneJobs { root_id: RootId },

    // A path leaves with everything below it: its jobs end and its files are
    // deleted in ONE transaction (R42).
    RemovePath { root_id: RootId, rel_path: String },
    RemovePaths { root_id: RootId, rel_paths: Vec<String> },

    // Retained unchanged from SPEC-0006 §4.5 and used as it specifies:
    DeleteFile(FileId), RenameFile { id: FileId, rel_path: String, path: String },
    BeginGeneration(GenerationRecipe), Promote(GenerationId), Abandon(GenerationId),
    CollectGarbage, Settings(Vec<(String, String)>), AddRoot { .. }, RemoveRoot { .. },
    SetRootWatching { .. },

    // Added by ADR-0098 and ADR-0099 (SPEC-0006 R67, R69):
    MergeLexical { pages: u32 }, FinishRootRemovals { max_passages: usize },
}

pub struct NewJob { pub root_id: RootId, pub rel_path: RelPath, pub lane: Lane,
                    pub trigger: JobTrigger, pub priority: i32,
                    pub generation: GenerationId, pub enqueued_at_ms: i64 }
pub struct EmbeddedUnit { pub unit: UnitRef, pub parity_group: String,
                          pub input: String /* cache preimage; never logged */,
                          pub values: Vec<f32> }

impl ReadSnapshot {
    /// Ready jobs for a lane, oldest-priority first; `generation` selects the
    /// per-generation semantic backlog (R21).
    pub fn ready_jobs(&self, lane: Lane, generation: Option<GenerationId>, limit: usize)
        -> Result<Vec<IndexJob>, StoreError>;
    pub fn job_counts(&self) -> Result<JobCounts, StoreError>;
    pub fn lookup_embeddings(&self, space_key: &str, reqs: &[EmbedRequest])
        -> Result<Vec<CacheLookup>, StoreError>;
}
pub struct EmbedRequest { pub unit: UnitRef, pub input: String }
pub enum CacheLookup { Hit(Arc<[f32]>), Miss }
```

`NewJob.generation` is `0` only for lanes that need none (and for the
bind-on-claim semantic rows described above); `ready_jobs(Semantic, None, ..)`
returns those rows so the scheduler can bind them to the active generation once,
and `ready_jobs(Semantic, Some(g), ..)` returns one generation's backlog (R21).

**Which commands remain.** `UpsertFile`, `PutVectors`, and `PutCache` are
*deleted* from `WriteCommand` in the same commit that adds `CommitFile` and
`CommitEmbeddings`; every caller (engine, `seeky-store` tests, the PoC migration
test) is updated, so no second path to a file or vector commit exists (F8). The
generation manager (SPEC-0006 §5.3) writes through `CommitEmbeddings`. This is an
API-shape change only: SPEC-0006 R8/R9/R10/R16/R17 hold unchanged. Its §4.5
amendment is proposed as Q3b and must be recorded with this spec's acceptance.

`lookup_embeddings` takes the cache preimage and returns hits, so the engine never
computes or inspects cache keys: `blake3(preimage)` and the `(space_key,
embed_key)` scoping stay inside `seeky-store` (SPEC-0006 §4.3, R32). A
`CommitEmbeddings` insert for a key that appeared concurrently is an idempotent
upsert of an identical vector. The advisory lock is **not** a store method: it is
acquired before the store opens (§4.2, R13).

### 4.7 Configuration keys

Every key has one owner; a default change follows the benchmark that owns it.

| Key | Default | Owner |
|---|---|---|
| `indexing.jobs.max_attempts` | 5 | WP-3.1 |
| `indexing.jobs.backoff_base_ms` / `backoff_cap_ms` | 500 / 60000 | WP-3.1 |
| `indexing.jobs.aging_ms` | 60000 (one priority step per minute waited) | WP-3.1 |
| `indexing.reconcile.parallelism` | `max(2, min(8, physical_cores / 2))` | WP-3.6 (I4) |
| `indexing.reconcile.journal` | `off` | WP-3.6, enabled only by ADR (§7 Q7) |
| `indexing.reconcile.full_walk_every_hours` | 168 | WP-3.6 |
| `indexing.governor.memory_ceiling_bytes` | 0 → derived from R3 | WP-8.5 (R3) |
| `indexing.governor.battery_behavior` | `prefer_efficient` | WP-8.5 |
| `indexing.semantic.max_in_flight_files` | 2 | WP-3.2 (R3) |
| `indexing.semantic.max_batch_files` | unbounded; companions fill the head file's window up to the batch size and token budget (R19 v0.6) | WP-3.2 |
| `indexing.semantic.max_batch_tokens` | from the manifest; fed to `GovernorHint`, applied inside `seeky-infer` | SPEC-0005 manifest |
| `index.exclude_patterns` | absent (no patterns); a JSON array of strings (R69) | ADR-0101 |
| `index.exclusions_sweep_pending` | absent; internal: `1` from the save of changed exclusions until their files have left the index, so that the next open finishes an interrupted change (R70) | ADR-0101 |
| `indexing.shutdown_budget_ms` | 2000, shared by all steps of the exit (R67) | WP-3.1 |
| `indexing.merge.pages_per_step` / `tick_ms` / `pause_ms` | 256 / 250 / 1000 (R65) | ADR-0098 |
| `store.writer.max_batch_units` / `max_batch_ms` | 512 / 500 (SPEC-0006) | WP-3.2 (I1) |
| `indexing.visual.*` | not present until a visual channel exists | SPEC-0016 |

There is **no scheduler debounce key**: the watcher owns debounce and path dedupe
(ADR-0005; 600 ms as built), and the scheduler only coalesces re-submissions of
the same job key (R9), so I1 is attributable to one window (F-correction, §7 Q10).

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
  `IndexerError::ModeRejected`.

### 5.2 Durable jobs

**Ingress.** A change becomes a job only if it is accepted (R40): its extension is
in SPEC-0008 Appendix A and its class is enabled. A rejected change creates no
row; a path that changes to an unaccepted extension commits a removal of the old
entry. A `Removed` event is not a job at all: it bypasses the class gate and the
signature comparison, and one `RemovePath` ends the pending jobs of the path and of
the paths below it as `Skipped { Vanished }` and deletes their files, in one
transaction (R42). A lane that still works on such a job finds it ended and records
nothing, so it cannot bring the file back. If the path appears again, that change
arms its jobs again. The watcher owns debounce and path dedupe (ADR-0005); the
scheduler owns coalescing by job identity only.

**Identity and coalescing.** One row per `(root, rel_path, lane, generation)`,
with generation `0` for lanes that are not per-generation. A change whose key
already has a `pending` row updates it: the trigger escalates (a watcher change
becomes a user-triggered job if the user opened the file), the priority is
recomputed, `attempts` resets to 0 (the file version changed, so the previous
failure may be gone), and `not_before_ms` clears. A change whose key has a `done`
row **re-arms that same row in place** (an update that keeps its ID; the
`UNIQUE (root_id, rel_path, lane, generation_id)` index allows no second row for
one key) only if the new observed signature
differs from the committed one; otherwise it is a no-op and the `done` row is left
untouched. The fast-lane key (`generation = 0`)
and each generation's semantic key are independent rows, which is what lets the
active and a building generation be served without losing either backlog (R9,
R21).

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
the OCR pack, timeout at the deadline, memory cap, gone, access denied), `failed`
is a transient class that exhausted its attempts (store busy, model unavailable,
I/O on a removable volume). Both are terminal and both are reported once. A later
change to the same path re-arms the job, and so does the next walk of its folder when
the file could not be read (R75). `ImageOnly` keeps the file's row and
filename entry so the file stays findable by name (SPEC-0008 R8, R24).

**A file that cannot be read now.** Another program can hold a file, a disk or a
network folder can go away, and the database can fail to answer. All of these can
pass, so the job is tried again: when the file is looked at, when it is read, in
the middle of a PDF, and when the pages of a scan are rendered for the OCR
(SPEC-0009 §5.6). A watched change, a rename, and a reindex queue a file also when
the system tells nothing about it at that moment; the lane then tries again or
records the reason. Only a missing name, or a folder in its place, says that a file
is gone. When the tries are used up, or the whole folder is away, the job ends, and
the next walk of the folder asks for the file again, changed or not (R75).

**Idempotency without a transactional claim.** The scheduler reads ready jobs
from a read snapshot, keeps in-flight IDs in memory, and never needs an atomic
claim, because the advisory instance lock (R13) guarantees a single scheduler and
because a replay is harmless:

- Fast lane: the committed `files` signature is the guard. A replay whose
  observed signature equals the committed one writes nothing and finishes the
  job.
- Semantic lane: the cache and `vector_entries` are the guard. A replay whose
  passages are all cached or already mapped embeds nothing.
- Reconcile: job enqueuing is idempotent per `(root, rel_path, lane, generation)`.

**Latest change wins.** A file that changes while a lane works on it is not lost:

- The fast lane looks at the file again after it has read it. If the size or the
  modification time differs, it records nothing, and the job stays pending with its
  attempts as they were.
- A change after that second look is reported after the lane has handed over its
  commit. The writer works in order: the commit ends the job, and the change arms
  the same row again.
- The semantic lane records vectors for passage IDs, and no ID is used twice. When
  the file was committed again meanwhile, those passages are gone: their vectors are
  dropped, and the job stays pending. When the job had already ended, the file lacks
  vectors and has no job; the engine queues such files when the fast lane has no more
  work.

**Priority.** Effective priority is an integer; lower runs first:

| Band | Trigger |
|---|---|
| 0 | user-opened document not yet indexed, user `reindex` of one path |
| 1 | watcher change to a file modified in the last 5 minutes, or smaller than 1 MiB |
| 2 | other watcher-observed changes |
| 3 | startup/reconcile differences, and the OCR capability-ready re-enqueue (`CapabilityReady`, v0.5) |
| 4 | bulk initial scan and full `reindex` |
| 5 | OCR backfill after the OCR capability became ready (`OcrBackfill`, v0.13, R46); re-extraction after an extractor recipe bump (`ExtractorUpgrade`, v0.22, R62; aging floor 4 like `OcrBackfill`) |

Aging subtracts one band per `indexing.jobs.aging_ms` waited, floored at band 0
for user-triggered jobs and at 1 for bulk jobs, so a bulk job can never outrank a
live user change; a continuous band-0 stream may therefore delay bulk work
indefinitely, which is the intended behavior — the guarantee is that no job
starves behind jobs of its own or a lower band (R11). Tie-break:
`(effective_priority, enqueued_at_ms, id)`.

**v0.13: OCR backfill and the ready window.** `OcrBackfill` (band 5)
is floored at band 4, so it ages among OCR backfill rows only and never
outranks text work that has aged below band 4; beside bulk text younger than
one aging step it ties, and the tie-break orders them (R46). The v0.5 choice below put the OCR re-enqueue
in band 3 with the reconcile floor of band 0; with coalescing keeping the
oldest `enqueued_at_ms`, every OCR row aged to band 0 within minutes and ran
ahead of the whole text backlog (plan Context, Group A), which is why WP-3.8's
"only the priority value changes" fallback was not enough: the floor comes from
the trigger. Rows that earlier builds escalated are repaired once (R47). The
scheduler's candidate rows are the aged top `k`, not the stored-priority top
`k` (R48): a window of `k` rows at a lower stored priority must never hide a row
that aging has promoted above them.

The v0.5 `CapabilityReady` trigger takes band 3 because §7.1 A-3 adds no band,
no lane, and no priority field: the re-enqueue is a system-observed
re-derivation of a file that is already known — the reconcile-difference case —
not a user action (band 0) or a bulk scan (band 4). That is a choice among the
existing five bands, not a new mechanism. If WP-3.8's report shows the re-enqueue
belongs elsewhere, only the `priority` value the enqueuing caller computes
changes; no field and no new scheduler rule is added. (v0.13: superseded
for the OCR re-enqueue by R46, see above.)

**Backoff.** Attempt *n* waits `min(base * 4^(n-1), cap)` with ±20 % seeded jitter
(the seed is fixed in tests and injected through the fake clock, so tests are
deterministic). A job in backoff is not ready; a drain is not "backlog drained"
while any job is in backoff. It has not ended either: no event tells that it
failed, and a scope waits for its next try.

**Cancellation.** `cancel(scope)` ends every scope that it covers: their handles
resolve with `cancelled`, and a walk that still prepares files queues nothing
more for them. The lanes check between batches and between files whether their job
is cancelled. A cancelled job keeps its state (`pending`), its priority, and its
attempts, and the lanes read past it until somebody queues its file again (the
watcher, a reconcile, a reindex, a class change) or the next session starts. A job
that another scope waits for goes on. A reindex frees the cancelled jobs that it
selects before its walk, so it can count a file that a lane finished meanwhile as
unchanged.

A lane can answer late, for example when a network folder is down. Nothing that it
found about a cancelled job is recorded: its text may be cut off, and the job may
be gone, with its number given to the job of another file.

`cancel_indexing` also ends an `index_path` that has no scope yet, because the
model still loads, or because another walk or call is on. That call returns when
its wait ends, and queues nothing.

**End of a scope.** A scope waits for its jobs, and a job does not have to run to
be over: its file leaves, its folder is removed, its generation ends. Whoever
removes jobs takes them from the scopes, and from the cancelled jobs that the
lanes read past. A lane that finds no job left also ends the scopes that still
count on it. A folder that the user removes during a reindex does not stop the
others. An exit cancels every scope, and so does a reindex that is asked for after
it. A scope that ended keeps nothing in memory.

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
   └─ miss ─► one-file window → embed_passages → CommitEmbeddings (cache + vector)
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
  A data file (SPEC-0008-R39) is complete when its passages are committed; it has no vectors.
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
  one. When neither the fast nor the semantic lane has work, the semantic lane
  looks, once after each write, for files that the build lacks and that no ended
  job of it saw as they are now. It queues them, or asks for the promotion when
  there are none.

### 5.4 Batch windowing at the pipeline seam

The pipeline chooses **which passages** are handed to one `embed_passages` call;
everything that happens *inside* that call is `seeky-infer`'s and SPEC-0005-R12's
(length sorting, padding, static-shape buckets, micro-batching, input-order
restoration, cancellation):

1. Take the head job of the lane (R17).
2. Take that file's cache-missing passages in passage order, up to
   `hint.indexing_max_batch_size` and `hint.indexing_max_batch_tokens`.
3. If those are the file's last passages and the window has room, top it up
   with the cache-missing passages of the next ready semantic jobs (same
   generation, priority no lower than the head's, fast job settled, not a
   source file, not cancelled), file by file in claim order, each file's
   passages contiguous and in passage order, still within both bounds.
4. Call `TextEmbedder::embed_passages` once for the window. `CommitEmbeddings`
   the head and whole companions' results and job completions together (R17,
   R22). The semantic lane may prepare the next window while the writer
   commits, with one pending commit per lane and no re-claim of its jobs.

Rules: a companion never has lower priority than the head, so a low-priority
file cannot ride along with a high-priority one (R19); small files no longer
cost one model call each, which is what lets a GPU or NPU provider see full
batches (D-0182, amended by D-0200). Cache reuse is counted from the
window's cache lookups. The batch size and token budget defaults are chosen by the
batch-size sweep report, not by this spec. The pipeline passes every passage to the
embedder once and unmodified and writes exactly the returned vectors, which is
what the recording-fake test asserts; the pipeline does not sort, pad, or
truncate itself, because the seam passes text, not tensors, and how much the
manifest truncation shortened is a `seeky-infer` span fact (SPEC-0005, decision
log D-0016), not a pipeline counter.

**Per-pass semantic budget (ADR-0058, R45).** The lane also caps the
cache-missing passages it embeds for one file in one pass at
`max_semantic_chunks_per_pass` (provisional 4,000). When passages remain, it
commits the vectors it has, returns a partial execution (`JobExecution::progress`
or the equivalent), and leaves the job pending; the next pass starts from the
next cache-missing passages. The fast lane has already committed every lexical
passage, so the file stays searchable while the semantic coverage fills. The
budget never drops a passage from the chunking, and a file is semantically
complete only when every passage has a committed vector (R17).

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

On `Engine::open` (after SPEC-0006 §5.5 steps; after an unclean stop, once the
page check has passed, R64) and on watcher resume:

1. **Walk.** A bounded parallel stat walk of every watched root
   (`indexing.reconcile.parallelism`), applying exclusions during the walk (no
   descent into ignored directories). Linux always uses this walk. A manual
   reindex walks its roots in the same way (R73). The files come out in the order
   of their paths, whatever thread found them: passages that match equally well are
   ranked in the order in which they entered the index, so two indexes of one folder
   give the same lists.
2. **Compare.** For each file, compare `(size, modified_ns, file_key)` with the
   `files` row. Equal → unchanged, no job, unless the file could not be read the last
   time (R75). Different → `Modified`. Absent → `Created`.
3. **Identity.** With a `FileKey`, a `(size, mtime, key)` match under another path
   in the same root is a rename: one `RenameFile` write (path, title, filename
   entry) and no extraction, chunking, or embedding (R23, R28). Without a
   `FileKey`, the old path is deleted and the new one created; the cache still
   makes it free of embeddings.
4. **Missing.** Rows under the root whose absolute path was not seen are looked at
   once more and then deleted (stale entries leave search, R74), except below a
   folder that could not be read; a root out of reach keeps every row (R73). They
   go before the new jobs are enqueued, because a folder can have taken the name
   of a file. A path that reappears later is a normal create. A folder whose
   listing ends with an error counts as one that could not be read.
5. **Journal accelerators** (Windows USN, macOS FSEvents) may replace step 1 only
   when enabled by an accepted ADR with a report: replay from the last recorded
   position, enqueue the deltas, then run the stat walk anyway on a schedule
   (`indexing.reconcile.full_walk_every_hours`, default one week) because a
   journal can be reset or truncated. Any journal error → stat walk, recorded in
   `ReconcileState::Failed { reason }` until the walk succeeds.
6. **Progress and cancellation.** The walk publishes `ReconcileFinished` on
   completion; cancellation leaves enqueued jobs valid and the next run continues
   from a fresh walk without duplicates.

Reconcile never runs while the governor is `paused`; one run over every root is
deferred to resume. A run that starts first for one root does not take its place.

### 5.7 Crash recovery and shutdown

Durability boundaries are the two store commits: `CommitFile` and
`CommitEmbeddings`. Everything else (job rows, coverage counters, throughput
EWMA) is derived or advisory.

| Moment of kill | On next open |
|---|---|
| before `CommitFile` | job still `pending`; replay re-extracts; nothing was visible |
| inside `CommitFile` | SPEC-0006 R16 atomicity: old or new version; job replayed (harmless) |
| after `CommitFile` (job completion is in the same transaction) | nothing to replay; the fast job is `done` |
| between the embedding call and `CommitEmbeddings` | the vectors were never written and are not cached; the replay embeds that window again (R22) |
| inside `CommitEmbeddings` | cache entries, vectors, and the semantic job's completion are all-or-nothing (R22, Q2) |
| after `CommitEmbeddings` | semantic job is `done`; a replay embeds nothing |
| inside a reconcile walk | next open walks again; enqueue is idempotent |
| after `full_speed` was on | starts in `default` (R1/R4) |

Shutdown is the only place where a job's completion can lag its data commit:
the in-flight batch is finished or abandoned within the budget, and any job whose
data committed but whose completion did not is replayed (harmlessly, because the
signature matches and the cache is warm).

Shutdown: the steps of `Engine::shutdown` share one deadline,
`indexing.shutdown_budget_ms` after it starts (R67, ADR-0099). The lanes are
cancelled and get until then for the in-flight batch; what does not land in time
is abandoned (the vectors are simply not written) and its jobs stay pending. The
store's writer then gets the rest, and at least 500 ms, before it is stopped
(SPEC-0006-R68): work that can be done again is rolled back, the user's settings
and folders are written, and a folder removal is recorded and finished by the
next start (R66). The instance lock is released once the writer has ended.
`full_speed` is never persisted.

### 5.8 Ceilings

- **CPU.** The thread plan of the mode (R77) is the limit: few threads on efficient
  cores in `default`, one for each physical core in `full_speed`. Nothing measures or
  caps a share of the CPU (v0.39). The numbers come from the
  [report of 2026-12-27](../benchmarks/results/2026-12-27-indexing-modes/report.md).
- **Memory.** The ceiling is `memory_ceiling_bytes`, or when 0, the R3 budget
  (1.75 GB peak, ADR-0064) minus a reserve for the query path and the webview.
  Enforcement is three-sided: in-flight accounting bounds what the pipeline can
  allocate; a periodic gauge (RSS read through a trait, faked in tests) pauses
  the semantic and visual lanes above the ceiling and resumes below
  `memory_recovery_percent`; and on a `memory_pressure` pause the engine releases
  the text embedder's indexing ORT session and any loaded OCR session while
  keeping the query session resident, rebuilding the indexing session lazily on
  the next window. Above 80 % of the ceiling, and after a pressure pause, the
  indexing batch caps are halved; they return to 100 % only after a loaded
  indexing window completes at or below 70 % (ADR-0064). The fast lane and search
  are never paused for memory, and `full_speed` does not bypass the rule.
- **Queues (R20).** What waits for a lane waits on the disk, in `jobs`. In memory:
  - from the watchers to their worker, 32,768 events, those in the worker's hands
    included (about 10 MB). An event that finds no room is dropped, and one request
    for a walk of its folder waits in its place;
  - from the worker to the scheduler, 1,024 changes, and from the lanes to the writer,
    `store.writer.queue_capacity` commands. A full queue makes the sender wait;
  - each lane reads 64 waiting jobs at a time and works on one. The semantic lane may
    compute the next vectors while the last ones are written;
  - one record for each file of the root that a walk compares: about 0.5 KB, so 50 MB
    for 100,000 files. A manual reindex holds about 0.2 KB for each file that waits.
    Both were measured on 2026-12-26 with paths of 77 characters, and both are given
    back at the end.
- **Disk (R33).** After `StorageEvent::DiskFull` the lanes are paused first, and then
  `resume_writes()` lets the commands of the user through: one may need little, or
  make room. Nobody takes note of what was refused, because a start finds all of it
  again. A refused job stays as it was: its lane gives it back.
  A commit that began before the lanes went on, and is refused after that, begins no
  new wait (SPEC-0006 R15): the wait would look for even more room than there is.
  `StorageEvent::LowDisk`, or `InsufficientDisk` when a build begins (SPEC-0006 R39),
  holds back only the jobs of that build. A lane looks at the free space each time
  that it goes to sleep, and has no timer of its own for it. The 30 minutes are for a
  system that reports a wrong number, for example with a quota.
- **Power.** `PowerStatus` is a trait so tests inject AC/battery/unknown. On
  battery in `default`, `prefer_efficient` passes `allow_discrete_gpu = false`
  and lets SPEC-0012 choose the most energy-efficient validated provider;
  `pause_semantic` pauses only the semantic lane. `full_speed` may use a discrete
  GPU even on battery (ADR-0025 item 4), and AC loss ends it (R5). A platform
  without a power API reports `Unknown`, which behaves as AC and is visible in
  status; it never pauses.
- **Thermal.** No thermal sensor requirement in 1.0; heat is managed through the
  thread plan of the default mode (ADR-0016, ADR-0125).

### 5.9 Events, errors, privacy

- Spans: `index.submit`, `index.reconcile`, `index.job` (fields `lane`,
  `trigger`, `outcome_kind`, counts, durations), `index.fast`, `index.semantic`,
  `index.batch` (batch size, tokens, hits, misses), `index.cache` (hits, misses),
  `index.governor` (mode, reason, power), `index.shutdown`.
- Forbidden in any span field, `IndexerEvent`, `IndexerError`, or status payload:
  text, file name, root or file path, data-directory path, query, model file path
  (R39). `DocId` and `RootId` are opaque identifiers and are allowed; `RelPath` is
  a path and is allowed **only** in persisted job rows, never in observability
  output.
- **v1 out of scope.** The frozen `IndexProgress { phase, current, total, file,
  message }` (SPEC-0002-R9/R25, Implemented) keeps `file` and `message` and is
  emitted through `EngineEvents` unchanged. The health of the index, also of v1,
  names the folder that has a problem (ADR-0092). R35/R39 apply to `IndexerEvent`,
  `IndexerError`, and pipeline spans only. The v2 events carry identifiers and
  counts, and a future UI resolves a display name through the document APIs
  (SPEC-0014 v2), so no new surface repeats the v1 path field. This is a
  requirement-level scope statement, not a prose carve-out (F3).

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
| `the_governor_allows_a_discrete_gpu_only_at_full_speed`, `battery_policy_pauses_only_the_semantic_lane`, `default_mode_places_indexing_threads`, `default_mode_never_selects_discrete_gpu_for_indexing`, `battery_prefers_lower_energy_provider_for_indexing` | unit | R2 |
| `full_speed_may_select_discrete_gpu_for_indexing_on_battery`, `full_speed_places_indexing_threads`, `full_speed_does_not_change_the_batch` | unit / integration | R3 |
| `default_plan_prefers_efficient_cores`, `default_plan_on_one_class_uses_few_threads`, `full_plan_prefers_performance_cores`, `a_processor_with_three_classes_has_a_plan`, `an_unknown_processor_has_a_plan`, `a_plan_never_exceeds_the_processor` | unit / property | R77 |
| `query_threads_are_never_placed`, `a_mode_change_moves_the_lane`, `the_load_that_a_search_can_wait_for_runs_at_normal_speed` | integration | R77 |
| `work_on_the_wrong_cores_adds_cpu_sets_once`, `one_class_never_adds_cpu_sets` | unit | R78 |
| `full_speed_ends_when_backlog_drains`, `fast_lane_drain_backfills_files_committed_without_semantic_job`, `full_speed_toggle_off_returns_default`, `restart_never_restores_full_speed` | unit | R4 |
| `ac_loss_ends_full_speed` | unit | R5 |
| `queued_batch_yields_to_interactive_query`, `a_lane_waits_a_moment_after_a_search`, `searches_without_a_break_do_not_stop_a_lane`, `a_stop_ends_the_pause_after_a_search`, `a_cancel_ends_the_pause_after_a_search`, `a_speed_test_ends_the_pause_after_a_search`, `a_speed_test_keeps_a_waiting_file_from_starting`, `the_first_page_of_a_pass_waits_for_a_search`; gate S5 | integration / unit / bench | R6 |
| `mode_change_keeps_model_and_generation` + inspection | unit / inspection | R7 |
| `mode_events_are_typed`, `mode_change_reasons_are_exhaustive` | unit | R8 |
| `job_rows_are_keyed_by_root_path_lane_and_generation`, `new_change_updates_one_pending_job`, `done_job_rearms_on_a_signature_change`, `active_and_building_generations_hold_separate_jobs`, `pending_jobs_replay_after_a_restart` | unit / crash | R9 |
| `replaying_a_completed_job_writes_nothing_and_embeds_nothing`, `transient_failure_backs_off_then_succeeds`, `permanent_failure_is_recorded_once_with_typed_reason`, `attempts_are_bounded_and_exhaustion_is_terminal`, `what_can_pass_is_tried_again_and_the_rest_is_not`, `a_held_file_of_every_format_is_read_again` | unit / integration | R10 |
| `priority_orders_user_open_recent_and_small_before_bulk`, `aging_lifts_waiting_jobs_above_equal_bands`, `bulk_jobs_run_between_user_work`, `scheduler_pop_order_is_deterministic` | unit / property | R11 |
| `cancel_stops_at_a_batch_boundary_and_leaves_jobs_pending`, `cancelled_lane_resumes_without_rework` | integration | R12 |
| `nothing_is_queued_for_a_cancelled_scope`, `a_check_takes_up_what_a_cancel_held_back`, `a_cancel_leaves_the_jobs_of_another_scope`, `a_cancelled_job_stays_pending_whatever_it_found`, `a_late_result_of_a_removed_folder_ends_no_other_job`, `a_removed_folder_holds_no_job_back`, `a_removed_file_is_not_held_back` | unit (`seeky-engine` scheduler) | R12 (v0.31) |
| `a_pass_that_was_told_to_stop_commits_nothing` | unit (`seeky-engine` lanes) | R12 (v0.31) |
| `refused_open_creates_only_the_lock_file` (fake locker), `second_engine_open_is_refused_before_the_store_opens` (store hashes unchanged), `advisory_lock_is_released_on_shutdown_and_on_kill` | integration | R13 |
| `status_reports_counting_until_the_rows_are_complete` | unit (`seeky-engine` scheduler) | R14 (v0.25, ADR-0097) |
| `index_status_matches_job_rows`, `index_status_coverage_is_per_generation`, `index_status_reads_no_user_files`, `coverage_counts_skipped_files_by_job_reason` | integration / unit | R14 |
| `lexical_only_engine_makes_files_findable`; inspection `fast_lane_opens_no_inference_session` | integration / inspection | R15 |
| `fast_commit_makes_file_findable_by_name_and_words`, `fast_commit_writes_signature_hash_simhash_and_language`, `fast_commit_uses_one_writer_transaction_per_batch` | integration / unit | R16 |
| `semantic_coverage_requires_every_passage_committed`, `partial_batch_reports_partial_coverage` | unit | R17 |
| `semantic_budget_embeds_a_pass_then_resumes`, `partial_semantic_coverage_keeps_lexical_results`, `semantic_coverage_reaches_complete_over_multiple_passes` | unit / integration | R45 |
| `ocr_backfill_band_ranks_below_bulk_text_even_after_aging`, `ocr_backfill_trigger_round_trips_through_its_string_form` | unit (fake clock) | R46 (v0.13) |
| `coalescing_never_escalates_with_ocr_backfill`, `user_open_escalates_a_pending_ocr_backfill_row` | store | R46 (v0.13) |
| `startup_with_text_and_ocr_backlog_embeds_text_files_first_before_ocr` | engine integration (fake clock, OCR, embedder) | R46 (v0.13) |
| *(R47 retired with the v11 pre-release reset)* | — | R47 (retired v0.18) |
| `ready_window_orders_by_aged_priority_past_a_full_window_of_lower_stored_priority` | store (fake clock) | R48 (v0.13) |
| `ready_window_top_k_equals_full_aged_sort` | property | R48 (v0.13) |
| `lane_status_reports_ocr_and_embedding_activity_without_paths`, `lane_status_without_activity_omits_the_field` | unit | R49 (v0.13) |
| `a_provider_that_does_not_ship_has_no_processor`, `lane_status_without_a_processor_omits_the_field`, `an_embedding_window_says_where_it_runs`, `a_fallback_shows_at_the_next_window`, `an_ocr_page_says_where_it_runs`, `a_page_without_an_engine_names_no_processor`, `the_processor_leaves_with_the_activity`, `reading_the_status_asks_no_model`, `the_fast_lane_runs_on_the_cpu_while_it_works` | unit (fake models) | R76 (v0.36) |
| `search_completes_while_semantic_batch_is_embedding`; gate S5 | integration / bench | R18 |
| `window_keeps_each_file_contiguous_in_passage_order`, `small_files_share_one_window`, `window_passes_each_passage_once_and_unmodified`, `window_writes_exactly_the_returned_vectors` | unit (recording fake) | R19 |
| `companions_commit_in_single_transaction_and_emit_job_finished` | engine integration (shared commit sequence and completion events) | R19 v0.9 |
| `invalid_companion_vector_rolls_back_all_job_completions` | store integration (all jobs remain pending and coverage is unchanged) | R19 v0.9, R22 |
| `provider_micro_batches_respect_window_and_memory_caps` | unit (provider and memory bounds) | R19 v0.9 |
| `cache_embeddings_fills_the_cache_without_vector_entries`, `cache_embeddings_rejects_a_wrong_dimension` | store integration | R19 |
| `flood_of_changes_bounds_in_flight_units`, `a_flood_of_watched_changes_loses_no_file`, `pipeline_backpressure_is_bounded`, `a_full_intake_holds_the_watcher_back` | integration / property / unit | R20 |
| `active_generation_backlog_outranks_building_generation`, `building_generation_job_survives_active_job_completion` | integration / unit | R21 |
| `files_that_change_during_a_build_reach_the_new_generation`, `a_build_goes_on_until_no_file_lacks_a_vector`, `a_model_computes_nothing_for_the_generation_of_another_space` | integration / unit (`seeky-engine`) | R21 (v0.31) |
| `a_file_is_untried_until_a_job_ends_on_it_as_it_is`, `a_code_file_lacks_vectors_again_after_it_changed`, `a_generation_that_is_no_longer_used_leaves_no_work`, `a_request_for_the_served_recipe_abandons_the_build`, `a_request_for_an_analyzer_keeps_the_model_of_the_build` | integration (`seeky-store`) | R21 (v0.31), SPEC-0006-R38 |
| `no_inference_on_hit`, `cache_miss_embeds_once_and_writes_cache_atomically`, `kill_after_embedding_commit_replays_without_a_second_embedding`, `kill_between_embed_and_commit_embeds_again_on_replay` | unit / crash | R22 |
| `rename_keeps_vectors`, `watched_rename_keeps_file_id_and_skips_extraction`, `watched_folder_rename_keeps_every_file_id`; gate I5 | integration / bench | R23 |
| `deleted_file_cache_rows_are_pruned_after_grace`, `shared_cache_row_survives_deletion_of_one_copy`, `orphan_referenced_again_is_not_pruned`, `orphan_sweep_is_bounded_per_batch`, `orphan_sweep_is_idempotent`, `sweep_never_deletes_a_referenced_cache_row`, `delete_then_create_within_grace_embeds_nothing` | unit / property / integration | R51 |
| `watcher_rename_pair_maps_to_renamed`, `unpaired_rename_from_falls_back_to_remove`, `later_remove_cancels_rename_pairing`, `rename_then_create_at_old_path_succeeds`, `renamed_with_changed_signature_gets_one_modify_job`, `rename_changing_extension_reextracts`, `rename_to_unaccepted_extension_removes_the_file`, `rename_into_ignored_path_removes_the_file`, `rename_over_existing_indexed_path_replaces_it`, `renamed_ocr_file_keeps_ocr_rows`, `cross_root_move_keeps_file_id`, `ambiguous_cross_root_move_falls_back`, `cross_root_move_into_excluded_path_removes_the_file`, `move_file_updates_root_and_coverage` | unit / integration | R52 |
| `incremental_ocr_tracks_extracted_chars_without_file_contents`, `commit_file_segment_uses_coverage_chars_not_document_text` | store integration / unit | R53 |
| `idle_incremental_vacuum_reclaims_freed_pages`, `idle_vacuum_is_bounded_and_runs_only_when_idle` | store integration / engine unit | R54 |
| `copy_of_an_indexed_file_embeds_no_new_passages`, `identical_passage_in_two_files_shares_one_cache_entry` | integration / unit | R24 |
| `input_recipe_version_change_changes_the_embed_key`, `cache_never_returns_a_vector_from_another_recipe`, `generation_change_misses` | unit / property / integration | R25 |
| `cache_counters_match_lookup_outcomes`; consumed by `seeky-bench perf` | unit | R26 |
| `reconcile_enqueues_only_differences`, `unchanged_file_is_not_extracted_again`, `rows_added_while_the_walk_runs_are_kept`; gate I4 | integration / bench | R27 |
| `rename_detected_by_file_identity_keeps_file_id`, `rename_without_identity_reuses_cached_vectors`, `a_rename_that_is_old_news_does_not_fail_the_run` | integration, unit | R28 |
| `journal_accelerator_is_off_by_default`, `journal_failure_falls_back_to_stat_walk` + inspection | unit / fault | R29 |
| `cancelled_reconcile_resumes_without_duplicate_jobs` | integration | R30 |
| `memory_ceiling_pauses_semantic_lane_not_search`, `semantic_lane_resumes_below_recovery_threshold`; gate R3 | unit / bench | R31 |
| `memory_pressure_releases_the_indexing_session_and_resumes`, `memory_pressure_releases_ocr_session_immediately`, `memory_pressure_release_is_idempotent`, `memory_pressure_never_loads_a_missing_embedder`, `memory_pressure_is_active_when_user_pause_is_primary`, `memory_soft_band_scales_indexing_batches`, `memory_scale_restores_below_the_relax_threshold`, `memory_pressure_latches_scale_until_loaded_window_completes_below_relax`, `unknown_memory_never_scales`, `full_speed_does_not_bypass_memory_pressure`, `pressure_scale_never_increases_a_small_cap`; gate R3 | unit / bench | R50 |
| *(R32 retired with the CPU-share cap)* | — | R32 (retired v0.39) |
| `disk_full_pauses_indexing_and_search_continues`, `the_index_of_a_new_model_waits_for_room`, `a_changed_analyzer_waits_for_room`, `a_saved_change_is_finished_when_there_is_room`, `a_scan_is_read_when_there_is_room`, `what_a_full_disk_refused_follows_when_there_is_room`, `a_full_disk_is_left_alone`, `a_full_disk_is_tried_again_when_there_is_room`, `a_job_that_finds_no_room_has_not_failed`, `a_job_whose_end_finds_no_room_is_not_over`, `a_commit_that_finds_no_room_is_no_try`, `a_low_disk_holds_back_only_the_build`, `a_build_waits_for_all_that_it_needs`, `a_late_refusal_does_not_prolong_the_wait`, `a_refusal_from_before_there_was_room_begins_no_wait`, `a_lane_claims_nothing_before_a_refusal_is_told`, `a_wait_for_room_is_logged_once` | integration / unit | R33 |
| `a_run_that_waits_for_the_end_of_a_pause_is_not_lost` | unit | §5.6 |
| `pause_stops_new_work_and_keeps_search`, `resume_continues_pending_jobs` | integration | R34 |
| `indexer_events_are_typed_and_carry_lane_and_reason`, `indexer_progress_events_carry_ids_and_counts_only`, `v1_index_progress_keeps_file_and_message` | unit | R35 |
| `pipeline_errors_are_typed_without_free_text`, `unreadable_and_vanished_files_yield_typed_outcomes`, `a_file_is_gone_with_its_name_or_its_folder`, `a_change_of_a_file_that_cannot_be_looked_at_waits_for_the_lane`, `a_rename_to_a_file_that_cannot_be_looked_at_stays_a_rename` + inspection | unit | R36 |
| `kill_during_fast_commit_replays_job`, `kill_during_semantic_batch_keeps_vectors_and_replays`, `kill_during_reconcile_finishes_on_next_open` | crash | R37 |
| `shutdown_finishes_or_requeues_within_budget`, `shutdown_never_loses_a_committed_file` | integration / unit | R38 |
| `indexer_errors_contain_no_sentinels`, `indexer_spans_contain_no_sentinels`, `only_the_v1_payloads_may_carry_a_path` | integration / unit | R39 |
| `unsupported_extension_change_is_not_accepted_and_removes_the_old_entry`, `code_file_change_is_not_accepted_while_code_indexing_is_off`, `document_change_is_accepted_with_code_indexing_off` | unit | R40 |
| `index_path_runs_through_the_scheduler_and_is_single_flight`, `cancel_indexing_cancels_the_scope_and_unblocks_index_path`, `index_path_starts_watching_when_enabled`, `v1_index_path_payload_is_unchanged` | integration / unit | R41 |
| `a_scope_that_ended_is_forgotten`, `a_scope_waits_for_the_next_try_of_its_job`, `a_folder_removed_during_a_reindex_does_not_stop_the_others`, `a_scope_does_not_wait_for_files_below_a_removed_folder`, `a_scope_does_not_wait_for_a_file_that_is_excluded_meanwhile`, `a_scope_ends_when_its_generation_does`, `an_exit_answers_who_waits_for_a_scope` | unit (`seeky-engine` scheduler) | R41 (v0.31) |
| `removed_file_is_deleted_from_every_index`, `removal_bypasses_the_ingress_gate`, `removal_finishes_pending_jobs_as_vanished`, `deleted_file_is_absent_from_the_next_snapshot`, `removing_a_directory_drops_child_files_and_pending_jobs`, `removed_path_cannot_be_restored_by_partial_extraction`, `a_file_that_leaves_while_the_lane_reads_it_is_gone`, `a_change_of_a_file_that_is_gone_takes_it_out` | integration / unit | R42 |
| `file_changed_during_extraction_stays_pending_without_stale_passages`, `an_interrupted_job_stays_in_the_queue_and_runs_again`, `a_superseded_batch_leaves_its_job_pending`, `superseded_embedding_commit_does_not_finalize_settled_jobs`, `fast_lane_drain_backfills_files_committed_without_semantic_job` | unit / integration | R10, R16, R17 (§5.2, latest change wins; v0.31) |
| `fast_jobs_with_stalls_report_wall_clock_rate_not_per_job_speed`, `short_bursts_never_overstate_the_rate`, `rate_decays_to_zero_when_nothing_settles`, `the_window_forgets_old_settlements`, `a_backwards_clock_never_inflates_the_rate`, `lane_throughput_counts_jobs_that_left_the_queue_not_deferred_retries`, `paused_lane_reports_zero_throughput`, `drained_lane_reports_zero_throughput` | unit | R43 |
| `steady_lane_offers_its_rate`, `eta_needs_five_seconds_of_observation`, `eta_needs_at_least_five_settled_jobs`, `eta_is_withheld_when_the_lane_changed_speed`, `eta_is_withheld_when_the_lane_just_stalled`, `idle_or_clock_skewed_meter_offers_no_steady_rate`, `eta_rounds_up_and_needs_a_rate_and_ready_jobs`, `eta_beyond_a_day_is_withheld`, `steady_lane_reports_jobs_ready_over_its_measured_rate`, `thin_evidence_offers_no_estimate`, `estimate_is_offered_only_while_the_backlog_is_final` | unit | R44 |
| `paused_to_default_rebuilds_indexing_session_for_auto_gpu` | integration (`seeky-engine`) | R56 (v0.20) |
| `ocr_lane_release_drops_last_engine_arc` | unit | R57 (v0.20) |
| The OCR pass reads the effective ceiling, not a constant | inspection | R58 (v0.20) |
| `idle_reranker_unloads_after_120s_inactivity` | integration (fake clock) | R59 (v0.20) |
| `dotfiles_and_dotfolders_are_ignored`, `env_secret_encrypted_vault_and_key_files_are_ignored`, `disk_images_temp_files_lockfiles_and_minified_assets_are_ignored`, `build_dependency_and_os_folders_are_ignored`, `normal_documents_and_source_files_are_not_ignored`, `root_ancestors_do_not_trigger_is_ignored_under`, `os_hidden_attribute_is_detected_on_supported_platforms`, `ingress_rejects_ignored_segments_and_dot_only_names` | unit (`seeky-engine`) | R61 (v0.21, ADR-0079) |
| `scan_and_reconcile_exclude_dotfiles_env_encrypted_lockfiles_and_build_dirs`, `reconcile_prunes_previously_indexed_files_under_newly_excluded_paths`, `watcher_ignores_excluded_and_hidden_paths_and_removes_on_rename_into_excluded`, `scan_and_reconcile_skip_os_hidden_files_and_folders` | integration (`seeky-engine`) | R61 (v0.21, ADR-0079) |

Concurrency tests synchronize with barriers and channels, never sleeps (AGENTS.md
§6 Tests). Unit tests never assert ranking quality. `hw-tests` rows run only with
`--features hw-tests -- --test-threads=1`.

The v0.5 shape adds no requirement ID here: the `ocr` field and the
`CapabilityReady` trigger are verified by SPEC-0009 §6.1's R14
(`capability_becoming_ready_reenqueues_candidates_without_reextraction`) and R28
(`ocr_outcomes_ride_indexer_events_without_a_second_stream`,
`ocr_job_summary_carries_no_text_name_or_path`) rows, while R35's
`indexer_events_are_typed_and_carry_lane_and_reason` keeps holding unchanged for
the event's lane and reason. The re-enqueue itself submits `NewJob` rows through
`WriteCommand::EnqueueJobs` (§4.6), so R9's idempotent-enqueue test covers it.

#### Watcher safety tests (v0.23)

| Test | Layer | Requirements |
|---|---|---|
| `watcher_config_disables_symlink_following`, `watcher_config_drops_access_events`, `resource_and_start_failures_drop_the_watcher`, `path_not_found_is_ignored`, `watcher_issue_ignores_excluded_paths`, `symlink_loop_is_not_a_health_issue`, `retry_backoff_is_bounded`, `reconcile_fallback_stops_after_recovery`, `degraded_watch_reconciles_periodically` | unit | R63 |
| `symlink_loop_in_an_included_non_pruned_subdirectory_is_not_a_health_issue`, `permission_error_in_an_included_folder_degrades_watcher_not_index`, `watch_limit_sets_watcher_issue_and_keeps_preference`, `watcher_failure_does_not_persist_watch_enabled_false`, `watcher_issue_clears_on_root_removal`, `watcher_issue_clears_on_successful_watch_toggle`, `rescan_flag_triggers_a_reconcile`, `rescan_does_not_set_a_health_issue` | integration | R63 |
| `reconcile_requested_during_a_run_is_queued_not_dropped`, `reindex_updates_health_without_a_restart`, `degraded_watch_retries_with_backoff_and_recovers`, `partial_watch_keeps_watcher_and_marks_partial`, `unavailable_watch_drops_watcher_and_falls_back`, `watch_worker_exit_degrades_and_restarts`, `retry_now_restarts_watching`, `periodic_reconcile_respects_pause_and_governor`, `degraded_watcher_never_reports_an_index_error`, `unresolved_degradation_stays_visible_with_watcher_copy`, `reindex_does_not_clear_watcher_issue` | integration | R63 |
| `watcher_issue_counts_and_timestamps_dedupe`, `health_issues_are_bounded`, `successful_reindex_clears_index_issue`, `failed_reindex_sets_index_issue`, `index_errors_are_last_run_only` | unit | R63 |
| `lanes_wait_for_the_page_check_after_a_kill`, `page_damage_stops_the_lanes_and_reports_an_issue`, `shutdown_cancels_the_store_checks`, `a_check_that_could_not_run_is_tried_again`, `a_class_switched_off_during_the_check_is_removed`, `a_changed_analyzer_waits_for_the_page_check`, `a_queued_run_is_dropped_when_the_engine_stops`, `room_does_not_end_the_wait_for_the_page_check` | unit | R64, R27 |

#### Bounded merge and exit tests (v0.26)

| Test | Layer | Requirements |
|---|---|---|
| `engine_shutdown_has_one_deadline`, `failed_step_does_not_end_the_exit`, `shutdown_does_not_block_on_a_full_intake`, `lock_is_kept_when_the_writer_does_not_end` | engine | R67 |
| `idle_merge_runs_only_when_idle_and_stops_when_nothing_is_due` | engine | R65 |
| `stopped_folder_removal_is_finished_after_reopen`, `folder_inside_a_recorded_removal_is_indexed`, `finished_removal_lets_the_new_generation_take_over`, `folder_added_again_gets_its_missing_vectors` | engine | R66 |
| `a_wake_up_reaches_a_lane_that_was_busy`, `a_wake_up_between_the_look_and_the_sleep_is_kept`, `no_order_of_events_leaves_ready_work_asleep`, `a_deadline_that_has_passed_does_not_count`, `a_commit_does_not_stretch_a_short_wait`, `a_deadline_that_passes_during_the_look_is_due_now`, `a_new_job_starts_without_a_poll`, `semantic_work_starts_after_its_fast_job`, `a_retry_starts_when_it_is_due`, `resume_starts_the_lanes`, `the_end_of_a_speed_test_starts_the_lanes`, `the_end_of_a_search_or_a_walk_is_a_wake_up`, `idle_memory_goes_without_a_poll`, `a_deadline_that_stays_due_does_not_spin`, `an_exit_does_not_wait_for_a_deadline`, `the_safety_check_finds_unannounced_work`, `every_idle_task_has_a_deadline`, `the_power_source_is_watched_only_while_it_matters`, `a_lane_that_waits_for_room_sleeps`, `a_clock_jump_runs_what_became_due`, `an_idle_engine_sleeps` | unit / property / engine | R72 |

#### User exclusion tests (v0.28)

| Test | Layer | Requirements |
|---|---|---|
| `each_documented_pattern_matches_as_documented`, `separators_and_case_do_not_matter`, `patterns_that_exclude_everything_are_refused`, `a_subfolder_is_a_literal_path`, `matching_never_panics`, `a_folder_match_covers_everything_below` | unit, property | R69 |
| `every_entry_point_refuses_an_excluded_path`, `a_rename_into_an_excluded_folder_removes_the_entry`, `a_rename_out_of_an_excluded_folder_indexes_the_file`, `a_folder_rename_applies_the_exclusions_to_the_files_inside`, `a_queued_file_is_not_processed_after_its_exclusion`, `a_job_running_at_its_exclusion_leaves_no_entry`, `a_burst_in_an_excluded_folder_creates_no_work` | engine | R69 |
| `taking_an_exclusion_back_restores_the_files`, `an_interrupted_exclusion_is_finished_at_the_next_start`, `the_preview_counts_what_the_change_removes`, `an_unreadable_list_stops_new_files_and_keeps_the_index` | engine | R70 |
| `only_a_temp_folder_at_a_drive_root_is_excluded` | unit | R71 |
| `reindex_of_a_folder_out_of_reach_keeps_its_entries`, `reindex_keeps_the_entries_of_an_unreadable_subfolder`, `reindex_all_goes_on_after_a_folder_out_of_reach`, `a_disk_that_goes_away_during_a_walk_keeps_its_entries`, `a_watched_change_does_not_empty_a_folder_out_of_reach`, `a_rebuild_of_a_root_that_is_not_there_keeps_its_rows`, `a_rebuild_keeps_the_rows_of_a_folder_it_cannot_read`, `a_change_below_a_root_that_is_not_there_removes_nothing`, `a_listing_that_ends_with_an_error_is_not_complete` | integration, unit | R73 |
| `a_walk_gives_its_files_in_the_order_of_their_paths`, `the_files_of_a_folder_reach_the_lane_in_the_order_of_their_paths` | unit | R11, R73 (§5.6) |
| `a_file_that_arrives_during_a_walk_stays_in_the_index`, `a_file_replaced_during_a_walk_stays_in_the_index`, `a_rebuild_keeps_files_indexed_while_it_runs`, `a_renamed_spelling_leaves_no_second_entry`, `a_scope_does_not_wait_for_a_file_that_a_reconcile_removed` | integration | R74 |
| `jobs_that_left_their_file_unread_are_listed_per_folder`, `a_walk_asks_again_only_what_a_job_could_not_read`, `a_long_text_is_read_to_its_end_when_its_disk_is_back`, `a_file_to_read_again_after_an_update_waits_for_its_disk`, `a_scan_is_read_when_its_disk_is_back` | store, unit, integration | R75 |

### 6.2 Benchmark gates

Budgets are provisional until the "Locked budgets v1" ADR (WP-1.7); until then a
gate means "meets the provisional target, or no regression outside the confidence
interval versus the named baseline".

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| S5 (interference, `default` and `full_speed`) | `sdc-s` | T1 CPU-only | ≤ 1.5 | B1/B2 |
| I1 (changed file lexically searchable, ≤ 1 MB text) | `sdc-s` watcher workload | T1 CPU-only | ≤ 2 s p95 after the watcher's debounce | B0 |
| I2 (changed file semantically searchable, idle queue) | `sdc-s` | T1 CPU-only | ≤ 10 s | B0 |
| I3 (initial semantic index of `sdc-s`, `full_speed`, ADR-0126; the time of `default` is reported beside it) | `sdc-s` | T1 CPU-only | ≤ 30 min (stretch 10) | B2 |
| I4 (startup reconcile, no changes) | `sdc-s` | T1 CPU-only | ≤ 5 s | B0 |
| I5 (re-embedding on pure rename/move) | rename workload over `sdc-s` | T1 CPU-only | 0 passages | B2 |
| R3 (peak RSS during indexing) | `sdc-m` | T1 CPU-only | ≤ 1.75 GB (ADR-0064) | B2 |
| Cache hit rate (report, not a pass/fail gate) | rename/copy/edit workload | T1 | reported per workload | B2 |
| Full-speed throughput with a provisioned provider (report, never counts for I3) | `sdc-s` | T1 CPU-only + provisioned provider | passages/s, energy/s | B2 |

R2 (idle RSS, `sdc-m`) is **not** gated here: no requirement of this spec changes
idle memory, and the memory ceiling (R31/R50) is verified against R3 above. The
header lists only the gates this spec can move.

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
- Exactly one command writes a file data commit (`CommitFile`) and one writes a
  vector commit (`CommitEmbeddings`); `UpsertFile`, `PutVectors`, and `PutCache`
  are gone (F8).
- The instance lock is acquired before any store object is constructed, and
  `seeky-store` has no lock method (R13).
- `GovernorStatus` uses `ProviderKind` plus an opaque device/EP identity; no
  `ProviderId` type exists.
- No new public `Engine` method or `EngineError` variant is added in Phase 3
  (F4 option b); the control surface is `IndexControl` inside `seeky-engine`.
- No `unwrap`/`expect` on file I/O, job rows, or inference results.

## 7. Risks and open questions

**No blocking question remains after v0.4.** Q1–Q3, Q6, Q8, Q10, Q12, and Q3b are
resolved and record what changed; the rest are recommendations. The SPEC-0006
§4.5 amendment (Q3b) and the truncation decision (Q12) are recorded in the
decision log as D-0014 and D-0016.

| # | Question or risk | Recommendation / decided default | Owner, when | Blocking? |
|---|---|---|---|---|
| Q1 | **Where the control surface lives.** The reviewer rejected adding `set_governor_mode`, `governor_status`, `index_status`, `reindex`, `subscribe_index`, and new `EngineError` variants to the Accepted SPEC-0002 v1 API from Phase 3. | **Resolved in v0.3 (reviewer's option b).** Phase 3 adds no public `Engine` method and no `EngineError` variant: the surface is `IndexControl` inside `seeky-engine` (§4.5), and the v1 methods are façades over it (R41). The v2 §10 text is proposed as a PR record for WP-4.3 to accept; WP-3.1 does not depend on it. A busy directory surfaces as `EngineError::Io(WouldBlock)`, so no exhaustive match breaks. | Acceptance reviewer | Resolved |
| Q2 | **Job completion relative to the data commit.** A separate `FinishJob` leaves a replay window; riding in the data transaction couples job state to store commands. | **Resolved in v0.3:** both `CommitFile` and `CommitEmbeddings` carry `jobs_done` (§4.6), and §5.7 documents the only remaining window (shutdown). | Implementer / WP-3.1 | Resolved |
| Q3 | **`jobs` key vs two lanes and two generations.** SPEC-0006 §4.2 declares `UNIQUE (root_id, rel_path)` with one `kind` column; R21 additionally needs active and building semantic jobs for one path. | **Resolved in v0.3:** migration v3 makes the key `(root_id, rel_path, lane, generation_id)` with the sentinel `0` for non-generation lanes, so a fast row and one row per live generation coexist without a `NULL`-distinctness hole; `kind` is mapped, `priority`/`attempts`/`not_before`/`last_error_kind` are kept (§4.6). SPEC-0006 §7 Q12 permits the migration. | Implementer / WP-3.1 | Resolved |
| Q3b | **SPEC-0006 §4.5 listed `UpsertFile`, `PutVectors`, and `PutCache`; this spec replaces them with `CommitFile` and `CommitEmbeddings`** so each data commit has one canonical path (F8). That is an API-shape change to an Accepted spec's §4.5 code block, not a requirement change (R8/R9/R10/R16/R17 hold). | **Resolved in v0.4:** SPEC-0006 is now v0.3 with the §4.5 amendment applied — `CommitFile { file, passages, jobs_done }` and `CommitEmbeddings { generation, entries, jobs_done }` replace the three old commands, `EmbeddedUnit` folds `VectorRecord` + `CacheRecord`, §5.1/§5.3 prose updated, and a changelog row added; decision log D-0014 records it. The "WP-3.1 must not merge until then" condition is satisfied. | Acceptance reviewer + SPEC-0006 owner | Resolved (SPEC-0006 v0.3, D-0014) |
| Q4 | **Memory-ceiling enforcement mechanism.** In-flight accounting is deterministic and testable but guesses at real RSS; an OS gauge is honest but platform-specific and can lag. | Both (R31): accounting bounds allocation, a trait-based gauge (`MemoryGauge`, faked in tests) pauses the lanes above the ceiling with hysteresis, default ceiling derived from R3 until WP-8.5 measures. No OS memory limit is imposed on the process. | WP-3.1; measured by WP-8.5 | No |
| Q5 | **`paused` persistence.** R1 assumes the pause survives a restart. A user who paused indexing to save battery expects that; a user who paused to finish one task may not. | Persist the pause (R1): it is a user setting, visible in status, one click to undo. | Maintainer / WP-3.1 | No |
| Q6 | **Inter-process single instance (R13).** Two app instances on one data directory would corrupt job semantics and double-embed. | **Resolved in v0.3:** `InstanceLock` is acquired in `Engine::open` **before** `Store::open`, so a refused open creates no file at all (F5); the lock is an OS advisory lock on `<data-dir>/index.lock`, released on process death, and the wrapper crate is chosen in the WP-3.1 brief under ADR-0022. | WP-3.1 | Resolved |
| Q7 | **OS change-journal adoption (USN, FSEvents).** Reconcile is required; a journal is an accelerator (indexing.md §2.1, plan WP-3.6) and needs a report plus an ADR. | Ship the stat walk in WP-3.6; evaluate journals as an accelerator in the same WP, enable only after an accepted ADR that shows I4 improvement beyond the CI, and keep the periodic full walk. Linux stays on the stat walk. | WP-3.6 report + ADR | No |
| Q8 | **One file per window (R19).** `seeky-infer` already does the intra-batch work (SPEC-0005-R12); the pipeline must still choose the window, and a file-crossing window would let a low-priority file ride along with a high-priority one. | **Resolved in v0.3:** R19 fixes one file per window and leaves sorting/padding/bucketing/truncation inside `seeky-infer`; revisit only if a report shows padding loss. **Revisited in v0.6 (D-0182):** the U4 WebGPU gate showed one-file windows of about one passage each, so R19 now lets same-or-higher-priority companions fill the window through the cache. | WP-3.2 / WP-8.1 | Resolved |
| Q9 | **Semantic priority during a generation build.** SPEC-0006 §5.3 delegates this to SPEC-0007. A build that competes with the active backlog delays the generation that answers queries. | Active backlog strictly first (R21); the build fills idle capacity and pauses when the active backlog reappears. | WP-3.1 | No |
| Q10 | **Watcher debounce ownership.** ADR-0005 requires debounce and path dedupe; the v0.2 draft also added a scheduler window. Two windows multiply the latency in I1. | **Resolved in v0.3:** the watcher owns the window (ADR-0005, 600 ms as built); the scheduler only coalesces re-submissions of the same job key (R9) and has no timer. No ADR-0005 change and no decision-log deviation. | WP-3.1, measured by I1 | Resolved |
| Q11 | **Reconcile on network/removable volumes.** `FileKey` may be absent, `mtime` granularity can be 2 s (FAT), and a volume can disappear mid-walk, producing a mass delete. | Absent identity → cache-based rename handling (R28). A root whose volume is unavailable is marked degraded, not emptied: the walk aborts for that root and reports `ReconcileState::Failed`, preserving entries. **0.31:** R73 asks the same of a manual reindex. | WP-3.6 | No |
| Q12 | **Where truncation is counted.** The manifest truncation rule runs inside `TextEmbedder::embed_passages`, whose return type carries no count; `seeky-infer` records it only as a span field. v0.3 asked the pipeline to report it, which is unwritable against the trait. | **Resolved in v0.4 (D-0016):** truncation stays a `seeky-infer` fact (span + the WP-3.4 report's truncated fraction). R19 no longer counts it and only requires the pipeline to pass every cache-missing passage once, unmodified, and write exactly the returned vectors. No SPEC-0005 change is needed. | WP-3.2 / WP-3.4 report | Resolved |
| R-a | Disk full or low disk during a batch (heavy COW in WAL) can fail several commands in a row and fill the health log. | Pause on the first `DiskFull`, go on when there is room (R33); log it once for each wait. | WP-3.1 | No |
| R-b | Two embedders resident during a model swap (old for queries, new for indexing) can exceed R3 while the governor's ceiling is also trying to protect R3 (SPEC-0006 §7 R-a). | Serialize the build's semantic lane when both would be resident above the ceiling; measure in WP-3.7, tune in WP-8.5. | WP-3.7 / WP-8.5 | No |
| R-c | The default mode is slower than I3 allows, because it uses few efficient cores (ADR-0125). | I3 is measured in `full_speed` on the CPU (ADR-0126); each report gives the time of `default` beside it. | plan `2026-12-27-economical-and-full-speed-modes` | No |

### Review findings and where v0.4 fixes them

The first two delegated reviews rejected v0.2 and v0.3; this table is the response
so the re-reviewer can check each finding directly. Rows kept from v0.3 say so.

| Finding | Correction |
|---|---|
| F1 job key lacks the generation | §4.1 identity paragraph, §4.6 migration (`UNIQUE (…, lane, generation_id)`, sentinel `0`), R9, R21, and `active_and_building_generations_hold_separate_jobs` |
| F2 R19 duplicated SPEC-0005-R12 | R19 owns only the one-file window, passage order, and "pass once, unmodified"; sorting/padding/buckets/truncation are SPEC-0005-R12's; §5.4 rewritten; the three batch tests removed |
| F3 R35/R39 vs v1 `IndexProgress` | R35/R39 scope themselves to `IndexerEvent`/`IndexerError`/spans; §5.9 and the two v1 tests |
| F4 Q1 and the v1 ingress | §4.5: no public `Engine`/`EngineError` change (option b), `IndexControl` internal, v1 `index_path`/`cancel_indexing` mapped (R41); the v2 §10 text is a PR record |
| F5 lock after the store opened | R13 + §4.2: lock acquired before `Store::open`; `refused_open_creates_only_the_lock_file`; no store lock method |
| F6 R22 crash test inverted | R22 states both sides; the two crash tests and §5.7 rows |
| F7 `CommitEmbeddings` had no `jobs_done` | §4.6 adds it; Q2 closed; §5.7 rewritten |
| F8 duplicated commands | §4.6 + SPEC-0006 §4.5 (v0.3) now agree; Q3b closed; §6.3 inspects "one command per commit" |
| F9 wrong gate statement | Header drops R2; §6.2 explains why R2 is not gated here |
| F10 undefined "accepted" change | R40 defines acceptance and the extension-change removal |
| `ProviderId` does not exist | It does (SPEC-0012 §4.1); the governor names no provider (v0.37) |
| `CoverageSummary` was global | §4.4 `ChannelCoverage` carries `channel` + `generation` |
| Q10 debounce | Watcher owns the window (ADR-0005); no scheduler timer |
| R11 starvation wording | "behind jobs of equal or lower bands" |
| `index_status_is_lock_free_and_bounded` | Renamed `index_status_reads_no_user_files` |
| `cpu_share_percent` owner | Provisional, measured by WP-8.5; retired with R32 in v0.39 |
| v1 projection unclear | §4.5 + R35 + §5.9 |
| **B1 Q3b unresolved** | SPEC-0006 v0.3 §4.5 amendment applied and logged (D-0014); Q3b is Resolved |
| **B2 migration v3 untested/undefined** | §4.6 gives every new NOT NULL column an exact value for preserved rows, maps lane/trigger from `kind`, sets `enqueued_at` = migration time and `updated_seq` = post-migration `commit_seq`, binds `semantic` rows to the active generation or documents bind-on-claim, and replaces the impossible `enqueued_at` collision rule with priority-then-oldest-id; R9 gains `migration_v3_preserves_jobs_and_maps_kind` and `migration_v3_binds_orphan_semantic_rows_to_the_active_generation` |
| **B3 truncation count had no contract** | Q12 Resolved: R19 no longer counts truncation, `JobOutcome` loses `truncated`, §5.4 says it is a `seeky-infer` span fact and a report gate (D-0016); no SPEC-0005 amendment |
| **B4 live removal path unspecified** | R42 + §5.2 ingress paragraph: a `Removed` event bypasses the gate, drops pending jobs, issues one `DeleteFile` (never `CommitFile`), and is absent from the next snapshot; four named tests |
| `IndexerError` crate placement | §4.5 notes it lives in `seeky-engine`, not `seeky-core`, because of its `#[from]` conversions (SPEC-0001 §4.4) |
| R41 omitted "start watching" | R41, the §4.5 table, and `index_path_starts_watching_when_enabled` |
| R13 lock-file wording | R13: no file other than `index.lock`; `refused_open_creates_only_the_lock_file` |
| `windowing_does_not_change_vectors` was an embedder property | Replaced by seam tests with a recording fake: `window_passes_each_passage_once_and_unmodified`, `window_writes_exactly_the_returned_vectors` |
| §5.2 coalescing vs `Removed` | §5.2 now states what a `Removed` event does to the signature rule |

### Document conflicts noted while drafting

Per AGENTS.md §2 these are reported, not silently resolved. Items 2–4 were
confirmed by the first reviewer (2026-11-29) and are kept for the record.

1. **`jobs` table shape (Q3).** SPEC-0006 §4.2's skeleton (`kind`, one row per
   path) predates the two-lane, two-generation model this spec must schedule;
   migration v3 is required, and its §4.5 command list was amended in SPEC-0006
   v0.3 (Q3b, D-0014).
2. **Provider order on battery — confirmed.** ADR-0025 item 1 ("measured, never
   fixed") governs; item 3's "(NPU, then CPU)" is the fallback when no local
   measurement exists. Passing `allow_discrete_gpu = false` plus `PowerSource`
   to the provider layer (SPEC-0012) is the right reading; no ADR change.
3. **Preemption vs "throttle when the user is searching" — confirmed.**
   ADR-0025 item 4 and S5 make preemption the requirement; `indexing.md` §2.2 and
   overview §4 rule 4 are the same intent. The governor never blocks a query to
   finish a batch (R6/R18).
4. **`IndexProgress` carries a full path (v1) while R35/R39 forbid paths in new
   output — resolved at requirement level.** R35/R39 scope themselves to the v2
   `IndexerEvent`/`IndexerError`/spans and name the frozen v1 payload
   (SPEC-0002-R9/R25) as out of scope; §5.9 says so and every v1 test stays
   unchanged.
5. **Embedding-cache location — confirmed.** Architecture overview §5 lists
   `cache/embeddings/` "if outside SQLite"; SPEC-0006 keeps the cache in SQLite
   (its Q4 resolution). No requirement here names a path.
6. **`full_speed` batch bounds vs the manifest — confirmed.** ADR-0025 item 4
   allows "larger batches" only up to the manifest maximum; no budget relaxes
   (ADR-0025 item 7). R3/R19 say so.
7. **`seeky-store` command list (Q3b) — applied.** SPEC-0006 §4.5 is an Accepted
   spec's code block; the amendment now exists in SPEC-0006 v0.3 and is recorded
   in D-0014, so the replacement is explicit rather than assumed.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.41 | 2026-12-28 | R6 says when a lane goes on after a search: not before 300 ms without one, a wait that is given up 3 s after the lane was ready. Until now a lane started its next unit in the moment between two searches, so somebody who typed had it beside each search (plan `2026-12-27-economical-and-full-speed-modes`, step S4.9, [ADR-0132](../adr/0132-indexing-waits-a-moment-after-a-search.md)). The first page of an OCR pass waits too. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation) |
| 0.40 | 2026-12-27 | R4: a job that the fast lane queued and the semantic lane has not claimed yet belongs to the backlog, so one large file no longer ends full speed before the model starts. R77: a change of mode reaches the sessions whoever made it, and a load that a search may be waiting for runs at normal speed. R56: searches keep their session also when the indexing moves to another provider. §4.3: `GovernorHint` carries the place of the threads (plan `2026-12-27-economical-and-full-speed-modes`, steps S3.1 and S3.2, D7). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.39 | 2026-12-27 | **An economical default and a full speed that is fast ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), [ADR-0126](../adr/0126-the-first-index-is-timed-at-full-speed.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6).** Adds R77 (the thread plan of a mode) and R78 (where the work ran). R2 and R3 name the plan and are Open until their tests exist: no thread had a lower priority, and the larger batch of full speed had no effect. R32 is retired: the cap had no caller. §4.3 and §4.7 lose `cpu_share_percent`, §5.8 names the plan, and §6.2 measures I3 in `full_speed`. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.38 | 2026-12-27 | R13: the functions of `Engine` that read and rebuild a damaged index (SPEC-0006-R82) take the instance lock too (plan `2026-12-26-rebuild-damaged-index`, step S1.1, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md)). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.37 | 2026-12-27 | `GovernorStatus.indexing_provider` and `ProviderIdentity` leave §4.3: they said `cpu` in every build ([ADR-0122](../adr/0122-the-screen-says-cpu-or-gpu.md), decision 5). R2 says what the governor itself sets, because SPEC-0012-R9 already decided the choice, and that rule lets a discrete GPU index in `default` on mains power; R3 stays. Both rows name the tests of the real provider selection instead of those of a selector that no build had. |
| 0.36 | 2026-12-27 | **Where the work of a lane runs ([ADR-0122](../adr/0122-the-screen-says-cpu-or-gpu.md), plan `2026-12-27-cpu-or-gpu-badge`).** Adds R76 (`LaneStatus.processor`). |
| 0.35 | 2026-12-27 | `main` and the plan `2026-12-25-search-ranking` are joined. Both had a version 0.31. R73 and R74 say what a walk, a rebuild, and a reported change may remove, so R27 and R42 no longer say it (they did since 0.33 and 0.34). A rebuild of several folders does not fail for one that is not there, but shows it as failed |
| 0.34 | 2026-12-27 | R27: what question Q11 of §7 decided for the scan holds for a rebuild and for a reported change too, also for a reported removal (R42) (plan `2026-12-25-search-ranking`, step S10.1, finding B42). |
| 0.33 | 2026-12-26 | R27: a rebuild of a folder removes only files that the index had before the folder was listed (plan `2026-12-25-search-ranking`, step S10.1, finding B41). |
| 0.32 | 2026-12-26 | R17: data files get no vector and no semantic job (plan `2026-12-25-search-ranking`, step S8.4, [ADR-0116](../adr/0116-data-files-are-found-by-their-words.md)). |
| 0.31 | 2026-12-26 | R62 follows SPEC-0008-R38: which recipe version holds for a file depends on whether it has text, a file that is refused again gets the new stamp, and the table of a root names both versions. R52: a rename also keeps what the reading of the file gave ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1) |
| 0.31 | 2026-12-26 | **The tests that the spec promised (plan `2026-12-25-spec-promised-tests`).** R9 and R22 name the tests that prove them today. Adds R73: a manual reindex walks a root as the reconcile does, so that a folder out of reach keeps its entries (it lost them before). §5.6: a walk gives its files in the order of their paths. Adds R74: a file that a walk did not find is looked at once more right before it leaves. Files leave in short transactions that grow while they stay short (R70). `PruneMissing` leaves §4.6. R21: the build of a new generation ends without a restart, and a model computes nothing for the generation of another one. R12 and R41: what a cancel reaches and what it leaves alone, and a scope ends when its jobs are gone, not while one waits for its next try (§5.2). R42 and §5.2 describe a removal, and a file that changes while a lane works on it, as the engine handles them. R45: one test of the lane itself replaces two that only looked at a list. R20 and §5.8: the queue of the watchers has a limit, and past it their folder is walked (it had none); R63: that walk takes in the new files of its batch. R36: an extraction error is the typed `ExtractError`; the type before could hold a message. R10, R36, and §5.2: a file that cannot be read now is tried again wherever Seeky reads it, and is never taken for one that is gone, broken, or unchanged. Adds R75, with R27, §5.2, and §5.6: a walk asks again for a file that could not be read the last time, though nothing about it changed. §4.5 lists every kind of error. R39 and §5.9 name the folder of a health issue, which ADR-0092 allows. R33, with R64, R72, §5.6, and §5.8: nothing is lost that a full disk refused, the pipeline goes on when there is room and not every second, and a low disk holds back only the build of a new generation. R33: no lane claims a job between a refusal and the pause that follows it, and a commit that is refused after there was room again begins no new wait |
| 0.30 | 2026-12-24 | ADR-0103, plan `2026-12-24-busy-gpu`: R68 also drops the whole text model when the card lacked memory at its load, and an accelerator that was slower than the CPU counts as a failed one. |
| 0.29 | 2026-12-23 | **Idle lanes sleep (ADR-0102, plan `2026-12-23-event-driven-lanes`).** Adds R72: an idle lane waits for an announcement or a deadline instead of a 50 ms poll. R5, R50, R51, R54, R55, R59, R65 and R68 keep their text; what they do in an idle engine happens at its deadline. |
| 0.28 | 2026-12-23 | **User exclusions (ADR-0101, plan `2026-12-23-user-exclusions`).** Adds R69 (subfolders and patterns, one decision point), R70 (a change applies in the background; preview; unreadable lists), and R71 (`Temp` and `tmp` directly under a drive are excluded). |
| 0.27 | 2026-12-23 | **Indexing memory goes when idle (ADR-0100, plan `2026-12-23-idle-gpu-memory-and-code-coverage`).** Adds R68, and amends R63: a failed watch batch reconciles its folders. |
| 0.26 | 2026-12-23 | **Bounded full-text merge and bounded exit (ADR-0098, ADR-0099, plan `2026-12-23-bounded-fts-merge`, step S0.1).** Adds R67, to which R38 now refers: the steps of the exit share one deadline and none waits without a limit. Adds R65 (idle steps of the full-text merge that deletes leave, keys `indexing.merge.*`) and R66 (a recorded folder removal is finished after the next open). |
| 0.25 | 2026-12-23 | **Coverage is read, not computed (ADR-0097, plan `2026-12-22-large-index-responsiveness`, step S3.1).** Amends R14: the coverage of a status snapshot comes from the store's per-file rows, is not cached by the engine, and carries the additive `ChannelCoverage.counting` while an upgraded or new index is still being counted. |
| 0.24 | 2026-12-23 | **Lanes wait for the store's page check (ADR-0096, plan `2026-12-22-large-index-responsiveness`, steps S2.1 and S2.4).** Adds R64 and the additive `PauseReason::Verifying`; R27 and §5.6: after an unclean stop the startup reconcile follows the page check. |
| 0.23 | 2026-12-09 | **ADR-0092 proposed (plan `2026-12-09-watcher-safety-and-health-issues`, step S1.2).** Adds R63: the watcher no longer follows symlinks or delivers access events, watcher errors are typed and kept out of the indexing health fields, a failure never persists `watch_enabled = false`, degraded roots retry and fall back to a per-root reconcile, a rescan flag reconciles its root, and the watch worker is supervised. The R27 behavior of reconciling every root on any watcher error is replaced by these rules, and a reconcile requested during another run is queued instead of dropped. R63 is `Implemented` (plan steps S2.1–S3.8). |
| 0.22 | 2026-12-09 | **ADR-0091 accepted (plan `2026-12-08-extractor-recipe-versions`, step S1.2).** Adds R62 (`Open`): per-file extraction recipe stamps, the stale-recipe exception to the replay guard with restart at 0 for stale partial files, and the per-root `ExtractorUpgrade` sweep (band 5, aging floor 4). R10 and R27 now skip only files whose signature is unchanged **and** whose recipe is current; §4.1 and the band table gain `ExtractorUpgrade`. R62 is `Implemented` (plan step S5.2). |
| 0.21 | 2026-12-07 | **ADR-0079 accepted and implemented (maintainer directive, 2026-12-07; plan `2026-12-07-indexing-exclusions-and-hidden-files`, steps S1.2–S3.3).** Adds R61: uniform defense-in-depth default indexing exclusions across `scan_root`, `reconcile` (both directories and files), watcher ingress and `rename_event`, `class_of_rel_path`, and `prepare_file`, covering dot-prefixed entries, OS hidden/system attributes, `.env`/secret/encrypted/vault/key files, disk images, Office/editor temp files, lockfiles, minified bundles, and build/dependency/output/OS folders strictly below the registered root. R61 is Implemented with all 12 named unit and integration tests. |
| 0.20 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 4.** Adds R56 (a `Paused` -> `Default` transition rebuilds an indexing session that was built while paused in CPU fallback, so indexing continues on the measured accelerator), R57 (the three `OcrLane` release paths drop the only engine `Arc` and the next job reloads it), R58 (the OCR pass bound follows the dynamic host-RAM ceiling of R31 instead of a fixed floor), and R59 (the resident reranker is evicted after 120 s of idleness and reloaded lazily). Additive and `Open`; R1-R55 are unchanged and no scheduler order, job state, or generation rule moves. |
| 0.19 | 2026-12-05 | **ADR-0071 accepted (maintainer directive, 2026-12-05; plan `2026-12-05-memory-footprint-and-pressure-liveness`, S1.2).** Amends R31 (dynamic host-RAM ceiling with `1.75 GB` floor and `16 GB` cap plus host available-RAM guard), amends R50 (3-stage escalating relief: Stage 1 indexing+OCR+store, Stage 2 idle reranker+OS trim, Stage 3 idle embedder+trim gated on `!query_active`), and adds R55 (bounded-cooldown crawl-mode liveness guarantee eliminating permanent `memory_pressure` stalls). R55 is Open until Wave 4. |
| 0.18 | 2026-12-05 | **ADR-0066 accepted (plan `2026-12-05-sota-vector-and-storage-engine`).** Adds R53 (incremental OCR and partial-extraction cursors use `file_coverage.extracted_chars`, never `file_contents`) and R54 (idle bounded `IncrementalVacuum` after orphan sweeps and generation GC). Retires the v2 → v3 job-migration clause of R9 and its two migration tests: schema v11 quarantines every pre-release store below v11, so no old job table is rewritten. §6.1 names the new tests. R53/R54 are Implemented in the same plan. |
| 0.17 | 2026-12-05 | Status only (plan step S4.2): R51 and R52 Implemented, with the benchmark report `docs/benchmarks/results/2026-12-05-rename-reuse/` (I5 = 0 passages, 0 extractions, 0 cache lookups for watched rename, move, and folder rename; I4 = 39 ms). No requirement text changes. |
| 0.16 | 2026-12-05 | Status only (plan steps S2.1–S2.4): R23 Implemented, because the watcher now pairs rename events and the scheduler keeps the row; R52 Partially implemented (in-root renames and folder renames; cross-root moves follow in Wave 3). No requirement text changes. |
| 0.15 | 2026-12-05 | **Accepted with plan `2026-12-05-deleted-file-cache-and-rename-reuse` (maintainer, 2026-12-05)**, step S1.1. Adds R51 (embedding-cache orphans swept after the ADR-0065 grace period) and R52 (watcher rename and cross-root move pairing keep the `FileId`). R23 is marked Partially implemented: its named test drove only the scheduler's synthetic `Renamed` event, while the live watcher mapped every rename to a delete plus a create (plan D1); its test list gains two real-watcher tests. Numbered after 0.14/R50 of the memory-pressure plan. |
| 0.14 | 2026-12-05 | Edge-case tests added to R50/§6.1: the relief runs while `MemoryPressure` is active even when `UserPaused` is primary, and the pressure floor never raises a cap below 512 tokens. No requirement text changed. |
| 0.14 | 2026-12-05 | Status only (plan step S4.3): R50 Implemented with the S3.1-S3.3 tests. The 80/70 latch, the indexing + OCR release, and the full-speed pressure rule are in the tree; the R3 benchmark report is S4.1. |
| 0.14 | 2026-12-05 | **Accepted (delegated: llm:deepseek-v4.1-flash-fast@revision-unavailable, 2026-12-05, ADR-0029; same-model-family limitation), plan step S1.4.** Memory-pressure relief (ADR-0064; plan `2026-12-05-memory-pressure-relief`, step S1.2). Adds R50: on `memory_pressure` the engine releases the text indexing ORT session and any loaded OCR session, keeps the query session resident, rebuilds the indexing session lazily, and applies a latched 80 %/70 % indexing batch scale; R3 rises to 1.75 GB (superseding ADR-0040's R3 only). §5.8, §6.1, and the R3 rows follow. R50 is Open until S4.3. |
| 0.13 | 2026-12-04 | Status only (plan steps S2.1-S2.5, S4.3): R46-R49 Implemented. `OcrBackfill` runs behind bulk text with the aged-priority window; the repair step is idempotent; `LaneStatus.activity` reports the OCR page and embedding window as path-free counts. No requirement text changed. |
| 0.13 | 2026-12-04 | Status only (plan step S2.4): R48 Implemented. The store returns the top `k` ready jobs by aged priority, read by `(priority, trigger)` partition over a new index (SPEC-0006 schema step 9) and merged with `aged_priority`; claim window at 100,000 pending rows 0.11 → 0.29 ms p50 (plan Log). No requirement text changed. |
| 0.13 | 2026-12-04 | Status only (plan step S2.2): R47 Implemented by the store's schema step v7 → v8 and its three named tests. No requirement text changed. |
| 0.13 | 2026-12-04 | **Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029)**, plan step S1.7 ([review-2](../plans/2026-12-04-indexing-ocr-and-provider-speed/review-2.md)). Fixed at acceptance: R46 and the §5.2 note state the tie with bulk text younger than one aging step instead of "never outranks bands 0–4 at any age"; R47's repair predicate is identity-free (OCR provenance row or an `image_only` fast-lane job), because `reocr_candidates` needs the active OCR identity, which a schema step does not have. R46–R49 stay Open. |
| 0.13 | 2026-12-04 | **Proposed amendment** (plan `2026-12-04-indexing-ocr-and-provider-speed`, step S1.4). Adds R46 (`JobTrigger::OcrBackfill`, band 5, aging floor 4, weakest in coalescing; supersedes v0.5's band-3 choice for the OCR re-enqueue), R47 (one-time, idempotent schema repair of rows earlier builds escalated to `CapabilityReady`, with a schema version bump before any writer), R48 (the claim window is the aged top `k`, floors from one definition, with a property test and a `claim()` microbenchmark), and R49 (optional, path-free `LaneStatus.activity`; R43/R44 unchanged). §4.1, §4.4, §5.2, and §6.1 follow. Accepted in S1.7 (row above). |
| 0.12 | 2026-12-03 | **Not-indexed health projection (SPEC-0008-R26/R29, D-0217).** `ChannelCoverage` gains `files_skipped` and `skipped_reasons: Vec<SkippedReasonCount>`; a file with no indexable content counts once under the fast lane's typed `JobErrorKind`, and the breakdown sums to `files_skipped`. Additive fields; no requirement text changes. |
| 0.11 | 2026-12-03 | **ADR-0058 decision 9 health projection.** `ChannelCoverage` gains `truncated_reasons: Vec<PartialReasonCount>`; each file counts once under its strongest reason, and the breakdown sums to `files_truncated`. Additive field; no requirement text changes. |
| 0.10 | 2026-12-03 | **ADR-0058 accepted (D-0213).** Adds R45: a per-pass semantic budget of 4,000 cache-missing passages, with the job left pending for the next pass, lexical passages searchable throughout, and no duplicate vectors. §5.4 records the rule; R45 remains Open until the semantic-budget phase. No existing requirement changed. |
| 0.9 | 2026-12-03 | Doc correction (D-0203): R23 and its §6.1 row named `rename_reuses_vectors_and_embeds_nothing`; the test that proves R23 (a counting embedder sees no new passage after a rename) is `rename_keeps_vectors`, so both name it. R25 and its §6.1 row named an `hw-tests` test, `space_change_embeds_every_passage_again`, that was never written; `generation_change_misses` proves the same behavior with a counting fake (a new space embeds every passage again, zero cache hits), as the WP-3.3 embedding-cache report already records, so both name it. No requirement text or status changed. |
| 0.9 | 2026-12-03 | R19 permits a single atomic writer commit for complete companion jobs and bounds provider micro-batches below the existing governor and ADR-0056 limits. Shared-commit, rollback and micro-batch tests added. D-0200. |
| 0.8 | 2026-12-02 | **R43 and R44 added at the maintainer's direction (D-0187).** R43 states in requirement form the lane-rate rule v0.7 clarified (D-0186). R44 adds `LaneStatus::eta_s`, a time-remaining estimate the engine offers only while the measured rate is steady and the backlog is final; the UI words it and never computes one (SPEC-0014-R35 v0.8). Additive: no existing requirement text changed. |
| 0.7 | 2026-12-02 | Clarifies §4.4 `LaneStatus::throughput_per_s` (decision log D-0186); no requirement text changed. It is jobs that left the queue per wall-clock second over a 10 s window, in the same unit as `pending`, floored at a one-second span so a burst never overstates it, and `0` when the lane is idle or paused. It was an EWMA of each job's own speed, which a thousand 1 ms jobs could push to ~1,200/s while a lane drained a few files per second, and which never decayed. |
| 0.6 | 2026-12-01 | **R19 amended at the maintainer's direction (D-0182).** A window may hold several files: the head file's cache-missing passages first, then companions' from the next ready semantic jobs of the same generation and no lower priority, each file contiguous and in passage order; companions' vectors go to the embedding cache only (`WriteCommand::CacheEmbeddings`), so every job still commits its own file (R17, R22). §5.4, the §5 config table, §6.1, and Q8 updated; `file_window_contains_one_file_in_passage_order` is replaced by `window_keeps_each_file_contiguous_in_passage_order` and `small_files_share_one_window`. The batch-size default is set by the sweep report. |
| 0.5 | 2026-12-01 | Records only: section 6.1 now names the test that exists for R9 (`pending_jobs_replay_after_a_restart`), as `tools/spec-tests` reports it; no requirement text changed. |
| 0.5 | 2026-11-29 | Additive amendment for [SPEC-0009](SPEC-0009-ocr-asset-pack.md) v0.3 §7.1 A-3 (decision log D-0041): `IndexerEvent::JobFinished` gains `ocr: Option<OcrJobSummary>` — the only shape change, with `JobOutcome` unchanged, `None` for every job that ran no OCR step (all fast/visual jobs and non-OCR semantic jobs), `OcrJobSummary::pages_total` = the candidate count, and a `Done` job permitted to carry `Unavailable { .. }` because the text layer was indexed and only the OCR step deferred; `JobTrigger::CapabilityReady` is added for SPEC-0009-R14's re-enqueue through the existing `NewJob`/`EnqueueJobs` path (band 3, no new lane, rule, or priority field); §5.2 and §6.1 record both. No requirement ID or requirement text changed. |
| 0.4 | 2026-11-29 | **Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029).** Merge records and the reviewer's non-blocking corrections: decision-log references renumbered to D-0014 (SPEC-0006 §4.5), D-0015 (golden baselines), and D-0016 (model-independent chunking) after main took D-0012/D-0013, and the acceptance recorded in D-0017; §5.2's `done`→`pending` rule updates the row in place (the unique key forbids two rows) with `done_job_rearms_on_a_signature_change`; R42 names `FinishJob { Skipped { Vanished } }` as the per-job mechanism; R9 says `trigger = 'BulkScan'` for every preserved row and defines the migration count as survivors plus merged rows; R19 says "every cache-missing passage in the window". |
| 0.4 | 2026-11-29 | Third-pass revision (PR #43 second review): Q3b is closed by the SPEC-0006 v0.3 §4.5 amendment (`CommitFile`/`CommitEmbeddings` with `jobs_done`; D-0014); migration v3 now gives every new NOT NULL column an explicit value, maps `kind` to lane/trigger, sets `enqueued_at`/`updated_seq`, binds old semantic rows to the active generation (or documents bind-on-claim), replaces the impossible `enqueued_at` collision rule, and has two named migration tests in R9/§6.1; R19 no longer counts truncation (a `seeky-infer` fact; D-0016) and its seam tests use a recording fake; R42 adds the live `Removed` path with four tests and §5.2 states its effect on coalescing; `IndexerError` is placed in `seeky-engine`; R41 starts watching when enabled; R13 allows only the lock file; the review-response table covers both passes. Still **Draft**. |
| 0.3 | 2026-11-29 | Revision after the first delegated review (PR #43): job identity is `(root, rel_path, lane, generation)` with the `0` sentinel, so active and building semantic jobs coexist (R9, R21, §4.6) and migration v3 says what happens to the old columns; R19 is reduced to one-file windowing and the truncation count, with intra-batch work left to SPEC-0005-R12 (§5.4); R35/R39 scope themselves to `IndexerEvent`/`IndexerError`/spans and name the frozen v1 `IndexProgress` out of scope; the control surface moves inside `seeky-engine` (no public `Engine`/`EngineError` change) with v1 `index_path`/`cancel_indexing` mapped onto the scheduler (R41, §4.5); the instance lock is taken before `Store::open` (R13); R22 states both crash sides and the test is repointed; `CommitEmbeddings` carries `jobs_done` (Q2, §5.7); the duplicated store commands are replaced explicitly with Q3b tracking the SPEC-0006 §4.5 amendment (§4.6); R2 is dropped from the gates (§6.2); R40 defines an accepted change and the extension-change removal; `ProviderIdentity`, per-generation `ChannelCoverage`, watcher-owned debounce, the revised starvation wording, and the provisional CPU share are fixed. Still **Draft**. |
| 0.2 | 2026-11-29 | Complete draft (Lane P10): durable jobs and scheduler (§4.1, §5.2), two-speed lanes and search isolation (§5.3), dynamic batching (§5.4), content-addressed cache protocol and rename/copy reuse (§5.5), startup reconcile and gated OS journals (§5.6), crash recovery and shutdown (§5.7), memory/CPU/disk/power ceilings (§5.8), typed events/errors/privacy (§5.9), the additive engine and store interfaces (§4.5, §4.6), and R9–R39. R1–R8 kept verbatim from v0.1 (SPEC-0006 §6.3 cites R7). `JobErrorKind::ImageOnly` keeps the typed scanned-path reason of SPEC-0008 R8/R24 as a permanent skip. Status stays **Draft**. |
| 0.1 | 2026-11-27 | Partial draft: governor modes and full-speed indexing from ADR-0025; other sections pending Phase 3 |
