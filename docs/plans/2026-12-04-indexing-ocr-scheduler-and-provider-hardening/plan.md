# Indexing, OCR, scheduler, and provider speed-test hardening

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer, 2026-12-04
- **Updated:** 2026-12-04
- **Branch:** `plan/2026-12-04-indexing-ocr-scheduler-and-provider-hardening`
- **Records:** none (fixes defects and contract violations against existing SPEC-0007, SPEC-0009, SPEC-0012, SPEC-0014, ADR-0058, ADR-0060, and ADR-0061; no defaults, budgets, or rules change)

## Current state

- **Next:** none — all 17 steps across Waves 1–4 complete and verified against the full `AGENTS.md` §5 suite.
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:** written against `main` at `79f437b7` after PR #175 (`fix/pre-release-2026-12-04`) and PR #178 (`plan/2026-12-04-indexing-ocr-and-provider-speed`) both landed. Zero regressions from PR #175 were found. Every file:line reference below was verified at `79f437b7`. Keep steps small (one green commit per step) and write failing-first tests before each fix.

## Context and goal

Re-auditing `main` (`79f437b7`) after integrating `plan/2026-12-04-indexing-ocr-and-provider-speed` (PR #178) confirmed that:

1. All fixes from PR #175 (`fix/pre-release-2026-12-04`) remain intact with zero regressions.
2. All 9 deferred indexing/OCR/scheduler/benchmark items from `docs/audits/2026-12-04-pre-release-bugs-and-bottlenecks.md` §4.1 are still present, and PR #178's 10 s OCR pass budget actively amplifies three of them into P0/P1 production defects:
   - **P0 — Partial-OCR PDF truncation via companion batching** (`crates/seeky-engine/src/indexing/lanes.rs:876-953`): `collect_companions` does not exclude `self.ocr_candidate(candidate)`, so any semantic job can grab a multi-page PDF after pass 1 commits pages `1..N`, embed those pages, and mark the PDF's semantic job `Done` permanently, abandoning all remaining pages.
   - **P0 — Premature job finalization on overlapped `commit_progress`** (`crates/seeky-engine/src/indexing/scheduler.rs:1134-1140, 1220-1245, 1584-1605`, `lanes.rs:1019-1039`): `InFlightCommit` lacks a `partial: bool` flag, so every 10 s partial-OCR or >4k-chunk semantic pass that uses `commit_progress` is finalized as `Done` by `flush_commit`, prematurely firing `JobFinished`, inflating throughput, calling `try_promote`, and resolving `JobHandle::wait()`. Superseded `CommitEmbeddings` batches (`writer.rs:887-900, 2050-2064`) also return `Ok(())` and get finalized as `Done`, while `flush_commit` error paths never defer or notify `ScopeTracker`.
   - **P0 — Silent CPU fallback persisted as WebGPU in provider speed test** (`crates/seeky-infer/src/benchmark.rs:645-677, 721-751`, `runtime.rs:693, 1009-1010`): `load_reranker` and `load_ocr_engine` arm `ResilientRunner`, and `benchmark.rs` only checks `accelerator_record_allowed` before measurement. A WebGPU runtime failure on warmup silently falls back to CPU and persists CPU latency under `ProviderKind::WebGpu`.
   - **P1 — New OCR resume/pass-budget defects from PR #178**:
     - Failed OCR pages write no `ocr_pages` row (`ocr.rs:921-937, 953-961, 1019-1026`), causing every resumed pass to re-attempt them (violating `SPEC-0009-R27`) and creating an infinite loop if failing pages exhaust the 10 s pass budget.
     - `content_may_have_changed(job.trigger)` (`lanes.rs:66-71, 459`, `ocr.rs:877`) disables the `trust_stored` resume cursor for `Watcher | Reconcile | UserReindex`, causing $O(N^2)$ PDFium re-rendering across 10 s passes on newly added/reconciled PDFs.
     - Stopping an OCR pass early on `GovernorMode::Paused` or `benchmark_quiesced()` (`ocr.rs:897-918`, `lanes.rs:465-468, 684-730`) returns `OcrOutcome::Finished` and immediately enters `semantic_windows_batch`, running ONNX embedding inference while indexing is paused or quiesced.
     - `semantic_windows_batch` (`lanes.rs:626-713`) re-commits every cached passage vector to `vector_entries` on every resumed pass ($O(N^2)$ writes on multi-pass PDFs).
   - **P1 — Scheduler, OCR lifecycle, memory/governor, and shutdown defects**:
     - Non-transient `JobOutcome::Failed` (`scheduler.rs:1618-1648`) skips both `DeferJob` and `FinishJob`, causing a 100% CPU busy-loop.
     - Swallowed `commit_ocr` store error (`ocr.rs:1059-1063`, `lanes.rs:605-625`) drops scanned PDFs as `Skipped { Empty }`.
     - Modifying a scanned PDF (`lanes.rs:176-194`, `writer.rs:1328-1330, 1765`) deletes `ocr_files`/`ocr_pages` before OCR runs, breaking `SPEC-0009-R20` per-page `raster_sha256` reuse.
     - `set_ocr_enabled()` (`engine.rs:2723-2737`, `ocr_lane.rs:140, 170-177`) has no live effect until restart; `OcrEngineSlot::reset()` (`ocr.rs:531-537`) ignores `SlotState::Loaded`, preventing provider reload after speed test.
     - 64-job cancelled head-of-line starvation (`scheduler.rs:64, 1435-1533`), missing cancel checks in `walk_root` (`scheduler.rs:1047-1132`) and `reconcile` (`reconcile.rs:462-505`), `ScopeTracker` hangs on `remove_root`/`remove_path` (`engine.rs:3132-3141`, `scheduler.rs:1004-1029`), `UnknownMemory` passed to `Scheduler` (`engine.rs:2042`), `OcrPass::release_if_idle()` (`ocr.rs:695`) never called, and `Engine::shutdown` (`engine.rs:4131-4152`) releasing `InstanceLock` and shutting down SQLite before stopping `watch_worker`.
   - **P1/P2 — Provider speed-test accuracy, mode-change responsiveness, and status bar polish**:
     - `benchmark.rs:305-311` truncates elapsed time to whole milliseconds (`0 ms` triggers false `BenchmarkWinner::Cpu` in `provider.rs:887-889`); `percentile()` (`benchmark.rs:236-243`) drops `samples[2]` on 3-sample probes (`p75 == p50`); `measure_ocr_probe()` (`benchmark.rs:427-458`) runs an extra warmup outside `max_warmup_ms`.
     - `summarize_provider_benchmark` (`seeky-core/src/provider.rs:980-1024`) can headline overall `WebGpu` even when every component is `Tie` due to overlapping IQR spreads.
     - `IndexControl::set_mode` (`control.rs:53-82`, `engine.rs:121-134, 850-870`) synchronously reloads OCR ONNX models and re-enqueues jobs on Pause/Resume; `benchmark_providers` (`engine.rs:2459-2524`) lacks a single-flight guard and drops `benchmark_guard` before rebuilding cached sessions; `set_use_gpu_for_background_indexing` (`engine.rs:2574-2575`) reloads OCR even when unchanged.
     - Status bar (`apps/desktop/src/indexing/status.ts:820-870`) renders `"0 remaining"` / `"0 files left"` while the last file is in flight, and `ocrPages` (`status.ts:667-675`) disagrees with `laneActivityView` (`status.ts:198-203`).

**Goal:** Eliminate every P0/P1/P2 defect above with failing-first regression tests and green `AGENTS.md` §5 validation, with no regressions to existing specs or performance budgets.

## Scope and non-scope

- **In scope:**
  - Indexing scheduler, semantic/OCR lanes, OCR pass resume/budget/lifecycle, reconcile/watcher/shutdown correctness in `seeky-engine` and `seeky-store`.
  - Provider speed-test fallback protection, sub-millisecond timing, IQR/overall verdict consistency, and mode-change/benchmark session coordination in `seeky-infer`, `seeky-core`, and `seeky-engine`.
  - Desktop footer remaining-count and `ocrPages` validation alignment in `apps/desktop/src/indexing/status.ts`.
- **Not in scope:**
  - Changing any locked budget, ADR-0060's 10 s OCR pass default, or ADR-0061's tie rule (this plan makes the implementation obey them accurately).
  - Hardware-only VM/installer validation and signing (tracked in `docs/plans/maintainer-queue.md`).
  - Visual retrieval pack or new execution providers.

## Approach and rejected alternatives

1. **Overlapped `InFlightCommit` & companion safety (Wave 1):**
   - Add `partial: bool` to `InFlightCommit` so `flush_commit` only calls `finalize_settled_jobs` for terminal commits; on `partial == true` it only removes `job.id` from `in_flight` and wakes/continues without emitting `JobFinished` or resolving `ScopeTracker`.
   - Have `WriteCommand::CommitEmbeddings` distinguish `Committed` vs `Superseded` (or return a typed `CommitEmbeddingsOutcome` / skip `finalize_settled_jobs` when `jobs_done` remained pending), and on `flush_commit` error defer with backoff and notify `ScopeTracker`.
   - Exclude `self.ocr_candidate(candidate)` in `collect_companions` so no companion batch can steal a partial-OCR PDF; handle per-companion `StaleJob` by filtering vanished companions instead of aborting the whole savepoint.
   - *Rejected alternative:* disabling overlapped async commits (`pending_commit`) entirely — would regress bulk indexing throughput; fixing `InFlightCommit` keeps overlap while eliminating premature finalization.

2. **OCR resume cursor, failed-page persistence, and pause/quiesce hygiene (Wave 2):**
   - Persist a terminal failed-page marker in `ocr_pages` (or skip failed page numbers on resume within the same file signature) so a failing page is attempted once per file version (`SPEC-0009-R27`) instead of infinitely looping under the 10 s pass budget.
   - After pass 1 commits OCR provenance for a file's current `(mtime_ns, size_bytes)` / `content_sha256`, subsequent resumed passes trust stored `ocr_pages` regardless of whether the initial trigger was `Watcher | Reconcile | UserReindex`, revalidating only when the file's signature/hash actually changed since `ocr_files` was recorded.
   - When `OcrPass` stops early due to `GovernorMode::Paused` or `benchmark_quiesced()`, return an interrupted/paused outcome so `lanes.rs` does not enter `semantic_windows_batch` while paused or quiesced; also re-check cancel/pause/quiesce/budget immediately after `yield_to_queries()`.
   - Propagate `commit_ocr` store errors as retryable failures; preserve existing `ocr_files`/`ocr_pages` on `ImageOnly` fast-lane metadata-only updates (`SPEC-0009-R20`); skip already-indexed `vector_entries` in `semantic_windows_batch` to eliminate $O(N^2)$ vector rewrites.
   - Share `Arc<AtomicBool>` `ocr_enabled` with `OcrLane`/`OcrPass`, clear `SlotState::Loaded` in `OcrEngineSlot::reset()`, and call `release_if_idle()` from `lane_loop` (`SPEC-0009-R26`).
   - *Rejected alternative:* increasing `max_pass_ms` to hide $O(N^2)$ re-rendering — violates ADR-0060 and still fails on large scanned PDFs.

3. **Scheduler cancellation, memory governor, watcher, and shutdown order (Wave 3):**
   - Fix `scheduler.rs:1639` by requiring `reason.is_transient()` before skipping `FinishJob`.
   - Propagate `control.cancel_token(job)` into `prepare_file` and `embed_passages`; prevent 64-job cancelled head-of-line starvation by filtering/finishing cancelled jobs or advancing past cancelled IDs in `claim_next`.
   - Check `tracker.is_cancelled()` / `control.is_stopping()` in `walk_root` and before `reconcile::apply_root`; settle/remove `ScopeTracker` keys on `remove_root` and `remove_path` so `JobHandle::wait()` never hangs.
   - Pass `ProcessMemory` instead of `UnknownMemory` to `Scheduler::new_unstarted`; track pause reasons as a bitmask/set so `disk_loop` never clobbers `OnBattery`/`MemoryPressure`.
   - Trigger `start_reconcile` on `WatchMessage::Error`, avoid recursive `scan_root` on non-new directory `Modify` events, handle vanished single-path `RenameMode::Any` as removal, and fix `Engine::shutdown` order (stop watcher and join `watch_worker` -> `store.shutdown()` -> drop `InstanceLock` last).

4. **Provider speed-test correctness, sub-ms timing, and UI status bar (Wave 4):**
   - Disable `ResilientRunner` fallback when `SessionConfig.measurement == true` AND expose `active_provider()` on `CrossEncoderReranker`/`OcrEngine` so `benchmark.rs` never persists CPU latency as WebGPU.
   - Sample timings in microseconds (`as_micros()`), compute linear-interpolated `p25`/`p50`/`p75`, count `measure_ocr_probe`'s validation call as warmup run 1, and cap overall `ProviderBenchmarkReport.winner` so it never reports `WebGpu` when no component won `WebGpu`.
   - Skip synchronous OCR reload on `GovernorMode::Paused` and unchanged `SessionConfig` in `set_mode()` / `set_use_gpu_for_background_indexing()`; add a single-flight guard to `benchmark_providers()` and hold `benchmark_guard` until after cached sessions are rebuilt.
   - Report `pending + in_flight` (or omit `"0 remaining"` / `"0 files left"`) in `apps/desktop/src/indexing/status.ts` and align `ocrPages` bounds with `laneActivityView`.

## Waves

### Wave 1 — Scheduler & semantic/OCR commit integrity (P0)

- [x] S1.1 Exclude `ocr_candidate` jobs from `collect_companions` in `crates/seeky-engine/src/indexing/lanes.rs` so companion batching can never steal or mark `Done` a partial-OCR PDF.
- [x] S1.2 Add `partial: bool` to `InFlightCommit` and handle superseded `CommitEmbeddings` batches, `flush_commit` error deferral/tracker settlement, and vanished companion `StaleJob` filtering without aborting the head job's savepoint (`lanes.rs`, `scheduler.rs`, `seeky-store/src/writer.rs`).
- [x] S1.3 Fix non-transient `JobOutcome::Failed` busy-loop in `crates/seeky-engine/src/indexing/scheduler.rs` (`reason.is_transient()` guard before skipping `FinishJob`).

**Acceptance:** Multi-page partial-OCR PDFs never get prematurely marked `Done` by companion batching or `flush_commit`; superseded or failing async commits do not emit false `JobFinished` or spin without backoff; non-transient `JobOutcome::Failed` finishes permanently on the first attempt.
**Tests:** `companion_batching_never_steals_partial_ocr_pdf`, `in_flight_partial_commit_does_not_finalize_job_early`, `superseded_embedding_commit_does_not_finalize_settled_jobs`, `flush_commit_error_defers_job_and_settles_tracker`, `non_transient_job_failure_finishes_without_busy_loop`.

### Wave 2 — OCR resume, pass-budget hygiene, provenance reuse, and runtime controls (P1)

- [x] S2.1 Persist/skip failed OCR pages per file version so a failing page is not retried on every resumed pass and cannot trap the 10 s pass budget in an infinite loop; handle final-pass all-failed transition out of `partial_ocred` (`ocr.rs`, `seeky-store/src/ocr.rs`).
- [x] S2.2 Base OCR resume trust (`trust_stored`) on unchanged file signature/hash rather than excluding `Watcher | Reconcile | UserReindex`, eliminating $O(N^2)$ PDFium re-rendering across 10 s passes (`lanes.rs`, `ocr.rs`).
- [x] S2.3 Return an interrupted outcome when OCR stops on `GovernorMode::Paused` or `benchmark_quiesced()` (and re-check after `yield_to_queries()`) so `semantic_windows_batch` never runs embedding inference while paused or quiesced (`ocr.rs`, `lanes.rs`).
- [x] S2.4 Propagate `commit_ocr` store errors instead of settling as `Skipped { Empty }`, preserve `ocr_files`/`ocr_pages` on `ImageOnly` metadata-only file updates (`SPEC-0009-R20`), and fix `reocr_candidates` (`generation_id = 0` + `partial_ocred`) and `next_page` (`ocr.rs`, `lanes.rs`, `seeky-store/src/{writer.rs, ocr.rs}`).
- [x] S2.5 Skip already-indexed `vector_entries` in `semantic_windows_batch` to eliminate $O(N^2)$ redundant vector commits across multi-pass files (`lanes.rs`, `seeky-store`).
- [x] S2.6 Wire live `Arc<AtomicBool>` `ocr_enabled` into `OcrLane`/`OcrPass`, clear `SlotState::Loaded` in `OcrEngineSlot::reset()`, and invoke `release_if_idle()` from `lane_loop` (`SPEC-0009-R26`) (`engine.rs`, `ocr_lane.rs`, `ocr.rs`, `scheduler.rs`).

**Acceptance:** A scanned PDF with a failing page finishes in bounded passes without looping; a 30-page PDF added via watcher renders each page once across 10 s passes; pausing or quiescing during OCR runs zero embedding inference; modifying a scanned PDF reuses unchanged OCR pages; `set_ocr_enabled()` and post-speed-test OCR provider reload take effect immediately without restart.
**Tests:** `failed_ocr_page_is_not_retried_across_resumed_passes`, `watcher_added_multipage_pdf_resumes_without_rerendering_committed_pages`, `ocr_pause_and_quiesce_skip_embedding_pass`, `commit_ocr_store_error_is_deferred_not_skipped_empty`, `modified_scanned_pdf_reuses_unchanged_ocr_pages`, `semantic_windows_batch_skips_already_indexed_vectors`, `set_ocr_enabled_and_engine_slot_reset_apply_live`.

### Wave 3 — Cancellation, memory governor, reconcile/watcher, and shutdown order (P1/P2)

- [x] S3.1 Propagate `control.cancel_token(job)` into `prepare_file` and `embed_passages`, and eliminate 64-job cancelled head-of-line starvation in `scheduler.rs` (`lanes.rs`, `scheduler.rs`).
- [x] S3.2 Check cancellation in `walk_root` and before `reconcile::apply_root`, and settle/cancel `ScopeTracker` keys on `remove_root` and `remove_path` so `JobHandle::wait()` never hangs (`scheduler.rs`, `reconcile.rs`, `engine.rs`).
- [x] S3.3 Wire `ProcessMemory` into `Scheduler::new_unstarted` (`SPEC-0007-R31`) and replace single-slot `lane_pauses` overwrite in `disk_loop` with a pause-reason set so disk checks never clobber `OnBattery`/`MemoryPressure` (`engine.rs`, `scheduler.rs`).
- [x] S3.4 Trigger `start_reconcile` on `WatchMessage::Error`, avoid recursive `scan_root` on directory `Modify` events, handle vanished single-path `RenameMode::Any` as removal, and fix `Engine::shutdown` order (stop watcher & join `watch_worker` -> `store.shutdown()` -> drop `InstanceLock`) (`engine.rs`).

**Acceptance:** >64 cancelled jobs at highest priority do not starve remaining jobs; `remove_root` during active indexing unblocks `JobHandle::wait()` cleanly; memory ceiling observes real process RSS; `disk_loop` preserves battery/memory pauses; watcher overflow self-heals via reconcile; shutdown joins watcher before SQLite checkpoint and releases `InstanceLock` last.
**Tests:** `cancelled_head_of_line_jobs_do_not_starve_remaining_queue`, `remove_root_unblocks_pending_job_handle_wait`, `disk_loop_preserves_battery_and_memory_pause_reasons`, `watcher_error_triggers_reconcile_and_vanished_rename_removes_dir`, `shutdown_joins_watcher_before_store_and_releases_lock_last`.

### Wave 4 — Provider speed-test accuracy, session lifecycle, and UI status bar (P0/P1/P2)

- [x] S4.1 Disable `ResilientRunner` fallback when `SessionConfig.measurement == true` and check post-measurement `active_provider()` for Reranker and OCR in `crates/seeky-infer/src/benchmark.rs` so silent CPU fallback is never persisted as WebGPU (`runtime.rs`, `reranker.rs`, `ocr_detrec/mod.rs`, `benchmark.rs`).
- [x] S4.2 Switch `benchmark.rs` probe timing to microseconds, fix `percentile()` interpolation on 3-sample probes, count `measure_ocr_probe`'s validation run as warmup 1, and cap overall `ProviderBenchmarkReport.winner` when no component won `WebGpu` (`benchmark.rs`, `seeky-core/src/provider.rs`).
- [x] S4.3 Avoid synchronous OCR model reload and re-enqueue on `GovernorMode::Paused` or unchanged `SessionConfig` in `set_mode()` / `set_use_gpu_for_background_indexing()`, serialize `benchmark_providers()` with a single-flight guard, and hold `benchmark_guard` until after cached sessions are rebuilt (`engine.rs`, `control.rs`).
- [x] S4.4 Fix desktop status bar `"0 remaining"` / `"0 files left"` when the last file is in flight (`pending + in_flight`) and align `ocrPages` validation with `laneActivityView` (`apps/desktop/src/indexing/status.ts`, `apps/desktop/tests/unit/status-bar.test.ts`).

**Acceptance:** A WebGPU runtime failure during reranker or OCR speed test records no WebGPU metric; sub-millisecond probes never truncate to `0 ms`; 3-sample probes include `samples[2]` in `p75`; overall report never headlines `WebGpu` when all components are `Tie`; Pause does not reload OCR ONNX models; footer never displays `"0 remaining"` while a file is in flight.
**Tests:** `speed_test_rejects_silent_cpu_fallback_for_reranker_and_ocr`, `sub_millisecond_probe_does_not_truncate_to_zero_ms`, `three_sample_percentile_includes_upper_sample_in_p75`, `overall_winner_is_not_webgpu_when_all_components_tie`, `pause_mode_does_not_reload_ocr_or_wake_lanes`, `status_bar_counts_in_flight_file_instead_of_zero_remaining`.

## Affected files and modules

- `crates/seeky-core/src/provider.rs` (`summarize_provider_benchmark` overall winner rule)
- `crates/seeky-store/src/{writer.rs, ocr.rs}` (`CommitEmbeddings` superseded/companion handling, `ImageOnly` OCR preservation, `reocr_candidates`, `next_page`)
- `crates/seeky-infer/src/{runtime.rs, reranker.rs, ocr_detrec/mod.rs, benchmark.rs}` (measurement fail-closed, `active_provider()`, microsecond timing, `percentile()`, warmup accounting)
- `crates/seeky-engine/src/engine.rs` (`ProcessMemory`, `set_ocr_enabled`, `set_mode` OCR reload guard, `benchmark_providers` single-flight/quiesce order, watcher, `Engine::shutdown` teardown order)
- `crates/seeky-engine/src/indexing/{scheduler.rs, lanes.rs, ocr.rs, ocr_lane.rs, reconcile.rs, control.rs}`
- `apps/desktop/src/indexing/status.ts` and `apps/desktop/tests/unit/status-bar.test.ts`

Public contracts (`AGENTS.md` §4.2) and compatibility:
- No SQLite schema migration is required unless S2.1 chooses a dedicated column; using the existing `ocr_pages` table with a failed-page status/zero-char marker (or existing schema columns) keeps the on-disk schema at v9 and fully backwards-compatible.
- No Tauri command signatures, event shapes, or settings keys change.
- `ProviderBenchmarkReport` JSON shape is unchanged; only the computed `winner` and microsecond-precision `p50_us`/`p25_us`/`p75_us` values become accurate.

## Risks and rollback

- **Wave 1 (`InFlightCommit` & `CommitEmbeddings`):** risk of leaving `in_flight` IDs stuck if a partial or failed path forgets to remove them. Mitigated by unit tests asserting `in_flight` is empty after partial, superseded, and error paths. Rollback: revert Wave 1 commits cleanly (no schema change).
- **Wave 2 (OCR resume & `ImageOnly` preservation):** risk of reusing stale OCR pages if a PDF was modified in place with identical `(mtime_ns, size_bytes)` within coarse filesystem mtime granularity. Mitigated by keying trust on `content_sha256` / file signature stored in `ocr_files` and testing modified-file revalidation. Rollback: revert Wave 2 commits.
- **Wave 3 (shutdown & watcher):** risk of deadlock during `Engine::shutdown` if `watch_worker` is blocked sending to a stopped channel. Mitigated by sending `WatchMessage::Shutdown` and dropping watcher senders before joining `watch_worker`, then shutting down `store` and dropping `InstanceLock`. Rollback: revert Wave 3 commits.
- **Wave 4 (speed test & status bar):** risk of changing existing unit tests that construct synthetic whole-ms clocks or expect `"0 remaining"` in fixtures. Mitigated by updating or checking affected unit tests in `seeky-infer`, `seeky-core`, and `apps/desktop/tests/unit/status-bar.test.ts` in the same step. Rollback: revert Wave 4 commits.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | How should S2.1 record a permanently failed OCR page so resumed passes skip it? | (A) Store a failed row in `ocr_pages` (reusing existing columns, e.g. `outcome = 'failed'` or empty text + `chars = 0` + sentinel); (B) Track per-job failed pages in memory on `OcrLane` keyed by `(file_id, signature)` | Check `ocr_pages` schema in `seeky-store/src/schema.rs` at S2.1 start; prefer (A) if `ocr_pages` already has an outcome/status column (survives restart without schema bump), otherwise (B) + persistent `ocr_files` completion update so no schema bump is needed | S2.1 |

## Decisions

- **S2.1 failed-page persistence:** Persisted failed pages in existing `ocr_pages` using `FAILED_PAGE_TEXT_SENTINEL = [0u8; 32]` for `text_sha256` (no real SHA-256 digest is all zeroes, including `sha256("")`). Survives restart, requires zero SQLite schema bump (stays v9), and automatically retries when the page's raster hash or OCR engine identity changes.

## Log

- 2026-12-04 — antigravity — plan written from full post-PR-#178 re-audit of `main` (`79f437b7`).
- 2026-12-04 — antigravity — approved by maintainer; started on branch `plan/2026-12-04-indexing-ocr-scheduler-and-provider-hardening`.
- 2026-12-04 — antigravity — S1.1 done: extracted `ocr_candidate_in` and filtered OCR-candidate jobs out of `collect_companions`; verified with failing-first test `companion_batching_never_steals_partial_ocr_pdf` and `clippy -D warnings`.
- 2026-12-04 — antigravity — S1.2 done: added `partial` to `InFlightCommit`, guarded `flush_commit` against finalizing partial or superseded pending jobs, added error deferral/finish + `ScopeTracker` settlement on `flush_commit` errors, and filtered vanished companion jobs in `commit_embeddings`; verified with `in_flight_partial_commit_does_not_finalize_job_early`, `superseded_embedding_commit_does_not_finalize_settled_jobs`, `flush_commit_error_defers_job_and_settles_tracker`, `commit_embeddings_ignores_vanished_companion_job`, and `clippy -D warnings`.
- 2026-12-04 — antigravity — S1.3 done: added `reason.is_transient()` guard before skipping `FinishJob` in `run_job`; verified with failing-first test `non_transient_job_failure_finishes_without_busy_loop` (65,451 busy-loop calls -> 1 call). Wave 1 complete.
- 2026-12-04 — antigravity — S2.1 done: persisted failed OCR pages in `ocr_pages` via `FAILED_PAGE_TEXT_SENTINEL` so resumed passes skip failed pages without looping and transition `ocr_files` out of `partial_ocred`; verified with failing-first test `failed_ocr_page_is_not_retried_across_resumed_passes` and all 44 OCR tests.
- 2026-12-04 — antigravity — S2.2 done: tracked revalidated `(enqueued_at_ms, size, mtime_ns)` per partial-OCR file in `FileLaneExecutor` so resumed passes on `Watcher | Reconcile | UserReindex` jobs trust stored `ocr_pages` instead of re-rendering in O(N^2); verified with failing-first test `watcher_added_multipage_pdf_resumes_without_rerendering_committed_pages` (10 renders -> 4 renders).
- 2026-12-04 — antigravity — S2.3 done: re-checked cancel/pause/quiesce/budget after `yield_to_queries()` in `OcrPass` and returned `JobExecution::interrupted()` after `lane.step` when paused or benchmark-quiesced so `semantic_windows_batch` never runs embedding inference; verified with failing-first test `ocr_pause_and_quiesce_skip_embedding_pass`.
- 2026-12-04 — antigravity — S2.4 done: propagated `commit_ocr` store errors as `OcrStep::StoreFailed` -> transient `JobOutcome::Failed(Io)`, preserved `ocr_files`/`ocr_pages` in place on metadata-only `ImageOnly` updates (`SPEC-0009-R20`), revalidated `BulkScan` on existing non-partial OCR files, and fixed `reocr_candidates` (`partial_ocred` + `generation_id IN (?4, 0)`) and `next_page`; verified with `commit_ocr_store_error_is_deferred_not_skipped_empty` and `modified_scanned_pdf_reuses_unchanged_ocr_pages`.
- 2026-12-04 — antigravity — S2.5 done: added `ReadSnapshot::indexed_passage_ids_for_file` and skipped already-indexed passages in `semantic_windows_batch` before `lookup_embeddings` and `commit_vectors`; verified with `semantic_windows_batch_skips_already_indexed_vectors`.
- 2026-12-04 — antigravity — S2.6 done: wired live `Arc<AtomicBool>` `ocr_enabled` into `OcrLane`/`Engine::set_ocr_enabled`, cleared `SlotState::Loaded` in `OcrEngineSlot::reset()`, and added `LaneExecutor::on_idle` -> `OcrLane::release_if_idle()` from `lane_loop` (`SPEC-0009-R26`); verified with `set_ocr_enabled_and_engine_slot_reset_apply_live`. Wave 2 complete.
- 2026-12-04 — antigravity — S3.1 done: propagated `control.cancel_token(job)` into `prepare_file` and `embed_passages` (returning `interrupted` on `InferError::Cancelled`), and sized `claim_fast`/`claim` windows past `cancelled_len() + in_flight_len`; verified with failing-first test `cancelled_head_of_line_jobs_do_not_starve_remaining_queue`.
- 2026-12-04 — antigravity — S3.2 done: added cancellation checks in `walk_root` and before `reconcile::apply_root`, and added `ScopeTracker::drop_root`/`drop_path` + `Scheduler::on_root_removed` wired into `Engine::remove_root` and `remove_path`; verified with `remove_root_unblocks_pending_job_handle_wait`.
- 2026-12-04 — antigravity — S3.3 done: wired `ProcessMemory` into `Scheduler::new_unstarted` (`SPEC-0007-R31`), replaced single-slot `lane_pauses` with `PauseReasonSet`, and updated `disk_loop` to add/clear only `PauseReason::DiskFull`; verified with `disk_loop_preserves_battery_and_memory_pause_reasons` and all 24 governor tests.
- 2026-12-04 — antigravity — S3.4 done: triggered `start_reconcile` on `WatchMessage::Error`, split `ChangeKind::Upsert { scan_dir }` to skip recursive `scan_root` on directory `Modify` events, mapped vanished single-path `RenameMode::Any` to `Remove`, and fixed `Engine::shutdown` teardown order (watcher join -> scheduler shutdown -> store shutdown -> `InstanceLock` release); verified with `watcher_error_triggers_reconcile_and_vanished_rename_removes_dir` and `shutdown_joins_watcher_before_store_and_releases_lock_last`. Wave 3 complete.
- 2026-12-04 — antigravity — S4.1 done: gated `ResilientRunner` arming on `!config.measurement` across all `ModelRegistry` loaders (`load_text_embedder`, `load_visual_embedder`, `load_reranker`, `load_sparse_encoder`, `load_ocr_transcriber`, `load_ocr_engine`) so WebGPU failures during speed tests fail closed instead of silently falling back to CPU; verified with `speed_test_rejects_silent_cpu_fallback_for_reranker_and_ocr`.
- 2026-12-04 — antigravity — S4.2 done: switched `benchmark.rs` probe timing to microseconds (`measure_median_us`), linearly interpolated `percentile()` so 3-sample probes include `samples[2]` in `p75`, counted `measure_ocr_probe`'s validation run as warmup 1, and capped overall `ProviderBenchmarkReport.winner` so it never headlines `WebGpu` when zero components won `WebGpu`; verified with `sub_millisecond_probe_does_not_truncate_to_zero_ms`, `three_sample_percentile_includes_upper_sample_in_p75`, and `overall_winner_is_not_webgpu_when_all_components_tie`.
- 2026-12-04 — antigravity — S4.3 done: restricted `IndexControl::set_mode` rebuild hook to actual `FullSpeed` transitions (never `Paused` or `Default <-> Paused`), gated `set_use_gpu_for_background_indexing` OCR reload on `changed`, added `benchmark_lock` single-flight guard to `benchmark_providers()`, and held `benchmark_guard` until after cached sessions are rebuilt; verified with `pause_mode_does_not_reload_ocr_or_wake_lanes`.
- 2026-12-04 — antigravity — S4.4 done: used `Math.max(pending, in_flight)` in `statusBarView` so the footer never renders `"0 remaining"` / `"0 files left"` while the last file is in flight, and aligned `ocrPages` bounds (`1 <= page <= total_pages`) with `laneActivityView`; verified with `status_bar_counts_in_flight_file_instead_of_zero_remaining` and all 471 frontend unit tests. Wave 4 complete.
- 2026-12-04 — antigravity — plan done: full `AGENTS.md` §5 suite green (`cargo fmt --all --check`, `clippy --workspace --all-targets` with and without `hw-tests`, `cargo test --workspace -j 4`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, Python unittests, and desktop `build`/`format:check`/`theme:check`/`i18n:check`/471 unit tests).
