# PR #186 Post-Merge Fixes — Batch 3 (Search Handoff/Snippets/Reranker & Storage/TOCTOU Hardening)

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-pr186-lote3-search-storage-toctou-fixes`
- **Records:** none (restores full compliance with Accepted `SPEC-0002`, `SPEC-0006`, `SPEC-0010`, `SPEC-0012`)

## Current state

- **Next:** none (all 5/5 steps complete; Batches 1, 2, and 3 are all green and ready for PR review and merge into `main`).
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - This plan implements **Batch 3 (Lote 3)** of [`docs/audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md`](../../audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md): findings `A3`, `A4`, `A5`, `A6`, `A12`, `M3`, `M4`, `M5`, `M6`, `M7`, `M8`, `M9`, `M10`, `M11`, `M12`.
  - Branched on top of Batch 2 (`c6167ed`) so Batches 1, 2, and 3 compose cleanly without merge conflicts.

## Context and goal

Batch 3 closes all remaining High and Medium defects from the PR #186 post-merge audit across search, live-search, provider/OCR concurrency, and storage:

1. **Search pipeline, reranker & live-search (`A3`, `A4`, `A5`, `A6`, `M3`, `M4`, `M5`, `M6`):**
   - `A5`: `outcome::build_hits` pushes out-of-budget hits (`rank >= budget`) into `fresh`/`items` when earlier hits are reused, causing `snippet::extract_many` to extract snippets beyond `max_results` and break `SPEC-0002-R37`.
   - `M3`: Global ascending length-sorting before the S6 budget loop in `rerank.rs` inverts priority under budget cutoffs (reranking short low-rank passages while dropping long top-rank passages), biases EWMA upward using the last batch, and skips `cost_sink` on budget overrun.
   - `A3`/`A4`/`M4`/`M5`: `RefinedHandoffSlot` retains `QueryAnalysis` + hydrated passages without TTL and is rarely cleared; `RefinedHandoffKey` omits `semantic_available` and `telemetry`; `handoff_enabled` fires even on `stop_after: None`; `search_reranked_from_refined` never reuses `Refined` snippets and can emit a spurious `Emission::Reranked` when reranking is skipped; `run_rerank_only_pass` holds a double `QueryGuard`.
   - `A6`/`M6`: Typing a trailing space during the 220 ms live-search settle window calls `clearLiveTimers()` before `planLiveSubmit` returns `none`, permanently dropping Tier-2; Tier-2 `submitSearch` resets status to `"starting"` causing status-line flicker, and `applySearchUpdate` can drop `is_final: true` below `stageFloor`.

2. **Provider/OCR concurrency & storage TOCTOU/reclamation (`A12`, `M7`, `M8`, `M9`, `M10`, `M11`, `M12`):**
   - `M7`: `ensure_engine` vs `rebuild_sessions_for_governor_mode` TOCTOU can publish a stale paused CPU placeholder after `Paused -> Default`, and `rebuild` blocks `set_mode` synchronously on OCR reload.
   - `M8`: `MeasurementTable::record()` ignores `driver_version` before `max_by_key`, allowing a newer record from another driver to shadow a valid current-driver record.
   - `M9`: `OcrLane::record_terminal_outcome()` returns `NotRun` after `release_now()`/`release_if_idle()` clears `self.installed`.
   - `A12`: `Promote` + `CollectGarbage` pipelined in the same writer batch can delete a still-published generation before `inner.published` swaps.
   - `M10`: `FlatInt8MmapIndex::open()` has a TOCTOU race with `invalidate_snapshot_cache` that can re-insert retired Windows mmaps.
   - `M11`: `incremental_vacuum` false-triggers its `1..budget` loop when only 1 page is reclaimable, and `process_batch` runs post-delete vacuum even if the command failed.
   - `M12`: `Store::open_with` recreates `quarantine/` instead of pruning it on v11 open, and `Store::quarantine_and_recreate` leaves stale `index/`, `.clean-shutdown`, and cached mmaps behind.

**Goal:** Eliminate every remaining High/Medium correctness, privacy, TOCTOU, and storage defect from the PR #186 audit with targeted regression tests and a 100% green Rust + Frontend §5 suite.

## Scope and non-scope

- **In scope:** `A3`, `A4`, `A5`, `A6`, `A12`, `M3`, `M4`, `M5`, `M6`, `M7`, `M8`, `M9`, `M10`, `M11`, `M12`.
- **Not in scope:** Low/P3 hygiene items and physical hardware benchmark runs (`S6.4` in `maintainer-queue.md`).

## Approach and rejected alternatives

1. **Snippets, Reranker & Pipeline (`S1.1`):** Filter `fresh`/`items` to `rank < budget` in `outcome::build_hits`; in `rerank.rs`, apply predictive budget sizing on rank-ordered pairs before length-sorting and report `total_cost / total_pairs` to `cost_sink` including on overrun; carry `snippet_reuse` in `RefinedState` and skip emitting `Emission::Reranked` when reranking did not run.
2. **Frontend Live Search (`S1.2`):** Only call `clearLiveTimers()` in `inputDraft` when `planned.intent.kind !== "none"`; keep previous `status`/`stage` visible during silent `stageFloor` Tier-2 upgrades and always adopt `is_final: true` if no higher stage was emitted.
3. **Engine Handoff, `QueryGuard`, `MeasurementTable` & `OcrLane` (`S1.3`):** Extend `RefinedHandoffKey` with `semantic_available` and `telemetry` plus a 10 s TTL; clear handoff on cache/config/policy/shutdown; enable handoff publishing only for `stop_after == Some(Emission::Refined)`; drop outer `QueryGuard` before `run_rerank_only_pass`; guard `ensure_engine` publication with `engine_load_gen: AtomicU64` and release OCR lazily in `rebuild_sessions_for_governor_mode`; filter `driver_version` before `max_by_key` in `MeasurementTable::record_for_driver`; cache `OcrActiveIdentity` independently of `Arc<dyn OcrEngine>` in `OcrLane`.
4. **Storage TOCTOU, Writer Barriers, Vacuum & Quarantine (`S2.1`–`S2.2`):** Guard `snapshot_cache()` insertions with an atomic invalidation epoch checked under the cache lock; make `Promote` and `CollectGarbage` batch boundaries in `writer::next_batch`; probe one step in `incremental_vacuum` before looping and only trigger post-delete vacuum on successful delete commands; prune `quarantine/` on v11 open and clean `index/`, `.clean-shutdown`, and `snapshot_cache()` in `quarantine_and_recreate`.

## Waves

### Wave 1 — Search pipeline, reranker, live-search & engine concurrency (`A3`–`A6`, `M3`–`M9`)

- [x] S1.1 Fix snippet reuse `max_results` bound (`crates/seeky-search/src/outcome.rs`), reranker rank-priority budget cutoff + unbiased EWMA (`crates/seeky-search/src/rerank.rs`), and `RefinedState` snippet reuse / no spurious `Reranked` emission (`crates/seeky-search/src/pipeline.rs`).
- [x] S1.2 Fix live-search trailing-space Tier-2 cancellation (`apps/desktop/src/search/controller.ts`), Tier-2 status-line flicker and `is_final` below `stageFloor` (`apps/desktop/src/search/store.ts`).
- [x] S1.3 Harden `RefinedHandoffSlot` (key fields, TTL, explicit clearing, `stop_after` gate), remove double `QueryGuard` in `run_rerank_only_pass`, guard `ensure_engine` vs `rebuild_sessions_for_governor_mode` with `engine_load_gen` (`crates/seeky-engine/src/engine.rs`), filter `driver_version` before `max_by_key` (`crates/seeky-core/src/provider.rs`), and retain `OcrActiveIdentity` across OCR engine release (`crates/seeky-engine/src/indexing/ocr_lane.rs`).

**Acceptance:** Progressive final == blocking holds with snippet reuse when `top.len() > max_results`; reranker never drops rank-#1 long docs ahead of low-rank short docs under budget cutoff; typing a trailing space keeps Tier-2 armed; handoff expires after TTL and keys on `semantic_available` + `telemetry`; `MeasurementTable` finds matching-driver records even when a newer record from another driver exists; `OcrLane::record_terminal_outcome` succeeds after engine release.
**Tests:**
- `build_hits_snippet_reuse_never_exceeds_max_results_budget` (`crates/seeky-search/src/outcome.rs`)
- `reranker_budget_cutoff_preserves_top_ranked_pairs_and_reports_mean_cost` (`crates/seeky-search/src/rerank.rs`)
- `live_search_trailing_space_keeps_tier2_upgrade_armed` (`apps/desktop/tests/unit/search-live-submit.test.ts`)
- `refined_handoff_respects_semantic_availability_telemetry_and_clear` (`crates/seeky-engine/src/engine.rs`)
- `measurement_record_prefers_matching_driver_over_newer_other_driver` (`crates/seeky-core/src/provider/tests.rs`)
- `ocr_lane_records_terminal_outcome_after_engine_release` (`crates/seeky-engine/src/indexing/ocr_lane.rs`)

### Wave 2 — Storage TOCTOU, writer batch barriers, vacuum & quarantine (`A12`, `M10`, `M11`, `M12`)

- [x] S2.1 Guard `flat_vector::snapshot_cache()` insertions with an invalidation epoch checked under the cache lock (`crates/seeky-store/src/flat_vector.rs`).
- [x] S2.2 Make `Promote` and `CollectGarbage` writer batch boundaries, fix `incremental_vacuum` false-trigger and failed-command vacuum (`crates/seeky-store/src/writer.rs`), prune `quarantine/` on v11 open and clean `index/`/`.clean-shutdown`/`snapshot_cache` in `Store::quarantine_and_recreate` (`crates/seeky-store/src/lib.rs`).

**Acceptance:** Concurrent `FlatInt8MmapIndex::open` cannot re-insert a snapshot invalidated mid-open; pipelined `Promote` + `CollectGarbage` never run in the same transaction; `incremental_vacuum` stops immediately when a second step makes no progress; v11 open prunes leftover `quarantine/` directories and `quarantine_and_recreate` leaves no stale `index/` files.
**Tests:**
- `snapshot_cache_epoch_rejects_stale_insert_after_invalidation` (`crates/seeky-store/src/flat_vector.rs`)
- `promote_and_collect_garbage_are_never_batched_in_one_transaction` (`crates/seeky-store/src/writer.rs`)
- `v11_open_prunes_quarantine_and_recreate_cleans_index_dir` (`crates/seeky-store/tests/compact_storage.rs`)

## Affected files and modules

- `crates/seeky-search/src/{outcome.rs, rerank.rs, pipeline.rs}`
- `crates/seeky-core/src/{provider.rs, provider/tests.rs}`
- `crates/seeky-engine/src/{engine.rs, indexing/ocr_lane.rs}`
- `crates/seeky-store/src/{flat_vector.rs, writer.rs, lib.rs}`, `crates/seeky-store/tests/compact_storage.rs`
- `apps/desktop/src/search/{controller.ts, store.ts}`, `apps/desktop/tests/unit/search-live-submit.test.ts`
- **Public contracts (`AGENTS.md` §4.2):** None changed; all fixes preserve existing wire shapes, SQLite schema v11, and API signatures.

## Risks and rollback

| Risk | How it surfaces | Mitigation & rollback |
|---|---|---|
| Separating `Promote` and `CollectGarbage` into distinct batches adds one transaction | Negligible (GC runs rarely, post-promotion) | Rollback: revert `S2.2` barrier check in `next_batch`. |
| Clearing `quarantine/` on v11 open deletes old pre-v11 backups | Pre-v11 DBs are already unsupported per D4 | Rollback: revert `remove_dir_all(quarantine)` in `Store::open_with`. |

## Open questions

None.

## Decisions

None yet.

## Log

- 2026-12-06 — antigravity — plan written and approved by maintainer direction ("seguir agora para o Lote 3"), started on `plan/2026-12-06-pr186-lote3-search-storage-toctou-fixes` stacked on Batch 2 (`c6167ed`).
- 2026-12-06 — antigravity — `S1.1` done: bounded snippet reuse to `max_results`, applied rank-priority budget cutoff and unbiased mean cost reporting in `rerank.rs`, carried `snippet_reuse` in `RefinedState`, and prevented spurious `Reranked` emissions when reranking did not run.
- 2026-12-06 — antigravity — `S1.2` done: live-search trailing space preserves Tier-2 upgrade timer, `stageFloor` avoids `"starting"` flicker, and `is_final: true` below `stageFloor` is adopted cleanly.
- 2026-12-06 — antigravity — `S1.3` done: hardened `RefinedHandoffSlot` (TTL, `semantic_available`, `telemetry`, clearing), removed double `QueryGuard`, guarded `ensure_engine` with `engine_load_gen`, filtered `driver_version` before `max_by_key`, and retained `OcrActiveIdentity` in `OcrLane`.
- 2026-12-06 — antigravity — `S2.1` done: serialized `SnapshotCache` with an invalidation epoch under the cache mutex so concurrent `FlatInt8MmapIndex::open` calls never re-insert invalidated mmaps.
- 2026-12-06 — antigravity — `S2.2` done and plan closed (`5/5`): isolated `Promote`/`CollectGarbage` into separate writer batches, fixed `incremental_vacuum` false-trigger and failed-command vacuum, pruned `quarantine/` on v11 open, and cleaned `index/`/`.clean-shutdown`/`snapshot_cache` in `quarantine_and_recreate`. Full Rust + Frontend §5 suite green (`cargo fmt`, `clippy` with/without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py`, `plan_status.py`, `npm run format:check`/`i18n:check`/`theme:check`/`test:unit` 509/509/`build`).
