> **Closed 2026-12-04 — history only.** Archived by [ADR-0059](../../adr/0059-plan-driven-change-process.md) (plan [`2026-12-04-plan-driven-process`](../../plans/2026-12-04-plan-driven-process/plan.md)). Current work lives in [`docs/plans/`](../../plans/README.md).

# Seeky Performance Optimization Plan

**Status:** In progress. Implementation and initial verification are recorded below.
**Date:** 2026-12-03
**Baseline Commit:** `d68348b3` (`perf(startup): defer reranker load, skip quick_check on clean shutdown, and unblock UI IPC`)
**Principles:** P1 (CPU-first), P2 (NPU-ready), P3 (Local-first), P4 (Performance-first — measure every change), P7 (Benchmark-driven), P8 (Model-agnostic core)

---

## 1. Context and Measured Baseline

Before `d68348b3`, cold startup on a populated two-root corpus took **8.9–13.5 s** before the main window appeared:

| Phase | Before (`1c92d5d2`) | After (`d68348b3`) | Root Cause / Fix |
|---|---:|---:|---|
| `store.quick_check` (`PRAGMA quick_check(1)`) | 2,180–12,289 ms | **0 ms** (`skipped=true`) | Full B-tree scan on every launch; now skipped when `.clean-shutdown` stamp + SQLite header + empty WAL verify clean exit |
| `engine.install_reranker` (WebGPU/ORT) | 5,655–6,540 ms | **0 ms** on startup path | Loaded synchronously in `Engine::open`; now activated in background after window is visible |
| `get_index_status` multi-root UI freeze | ~8,100 ms | **0 ms** on UI thread | Sync Tauri command blocked Windows UI thread during `window.show()`; moved to `async` + `spawn_blocking` |
| `setup.done` total | 8,555–13,019 ms | **~691 ms** | Remaining: `prune_dead_index_rows` (207 ms), `setup.tray` (193 ms), `start_reconcile` (~180 ms), `resume_build` (90 ms) |

This plan addresses the remaining startup overhead and the broader runtime performance bottlenecks identified across SQLite queries, vector scoring, hybrid CPU/GPU `Auto` execution, indexing throughput, and desktop IPC/polling.

### Delivery status

| Workstream | Implementation and remaining evidence |
|---|---|
| PERF-1 | Commit-keyed root and scheduler status caches, single-instance coverage query, visibility-aware polling. Full two-root IPC timing remains a gate. |
| PERF-2 | Blocking commands use Tauri's blocking pool. Windows settings responsiveness requires the manual app check in the maintainer queue. |
| PERF-3 | Eight-lane sums, bounded top-K and unfiltered scan without the unit-table join. The dense `sdc-smoke` dev comparison preserves nDCG@10 and Recall@100. Alternative backends remain subject to WP-2.9. |
| PERF-4 | Independent measured text sessions in SPEC-0012 v0.10, workload-local fallback and measured winners in the speed-test UI. The exploratory six-round T2 report measured 2.24× Auto indexing throughput versus CPU (paired 95% CI 2.06–2.40×), with fresh-background S5 above target. WP-5.13 remains in progress. |
| PERF-5 | Schema-bound clean stamp, background build recovery, and a tray icon that reads the in-memory governor state. Desktop first-paint timing requires the manual app check. |
| PERF-6 | One backfill query, bounded autocheckpoint, shutdown checkpoint attempt, and short watcher/reindex read snapshots. |
| PERF-7 | Keep ADR-0056's default caps. Apply smaller provider or memory bounds and prove companion-job commits and rollback. The `sdc-s` and indexing-only `sdc-m` traces show WebGPU inference overlapping extraction and writer commits. Tokenization remains sequential within the semantic lane. |
| PERF-8 | Release microbenchmarks, stage-aware search timings, separate background-corpus interference runs, gated tracing, and the [T2 report](../../benchmarks/results/2026-12-03-performance-plan/report.md). T1 locked budgets remain open. |

---

## 2. Workstreams Overview

| ID | Workstream | Priority | Primary Crates / Paths | Expected Impact |
|---|---|---|---|---|
| **PERF-1** | Cache `root_coverage` per `commit_seq` & stop idle 2 s polling | **P0** | `seeky-store`, `seeky-engine`, `apps/desktop/src` | Eliminates repeated multi-second O(N) SQL joins every 2 s on 2+ root installs; near-zero idle CPU/disk |
| **PERF-2** | Move remaining blocking Tauri commands off the UI thread | **P0** | `apps/desktop/src-tauri/src` | Eliminates 1–6 s UI freezes when toggling Reranker, OCR, Provider Policy, Code Indexing, or removing roots |
| **PERF-3** | Vectorize & top-K heap `ExactF32VectorIndex::search` | **P1** | `seeky-store` | 3–6× faster CPU dense scoring (zero `unsafe`), eliminates O(N) hit allocation & full sort, removes needless `passages` join on unfiltered queries |
| **PERF-4** | Hybrid per-workload `Auto` provider (CPU Query + WebGPU Indexing) | **P1** | `seeky-core`, `seeky-infer`, `seeky-engine` | Stops `Auto` from falling back to CPU for *both* workloads when CPU wins batch-1 Query and WebGPU wins batch-N Indexing |
| **PERF-5** | Remaining cold-start polish (< 500 ms to interactive) | **P2** | `seeky-store`, `seeky-engine`, `apps/desktop/src-tauri` | Cuts `setup.done` from ~691 ms to < 250 ms by deferring `prune_dead_index_rows`, `resume_build`, and `start_reconcile` |
| **PERF-6** | SQLite & storage query hot-path optimization | **P2** | `seeky-store`, `seeky-engine` | Eliminates N+1 `job_row` queries in `backfill_active`, optimizes `prune_dead_index_rows` and WAL checkpointing |
| **PERF-7** | Indexing pipeline batching, overlap, and parallelism | **P2** | `seeky-engine`, `seeky-infer`, `seeky-extract` | Higher sustained passages/sec on both CPU and WebGPU while holding S5 search interference ≤ 1.5 |
| **PERF-8** | Microbenchmarks, `seeky-bench` verification & regression gates | **P1** | `crates/*/benches`, `tools/seeky-bench`, `docs/benchmarks` | Enforces P4/P7: every workstream ships with measured before/after numbers and locked-budget checks |

---

## 3. Detailed Workstream Specifications

### PERF-1: Cache `root_coverage` per `commit_seq` & Stop Idle 2 s Polling

**Problem & Evidence**
- In `crates/seeky-store/src/db.rs` (`root_coverage`, lines 1558–1621), single-root installs use two fast scalar `COUNT(*)` queries, but installs with **2+ roots** execute `passages_per_file` and `embedded_per_file` (`JOIN vector_entries ve` × `passages p GROUP BY p.file_id`). On cold disk cache this took ~8 s; even warm it scales O(N passages).
- `apps/desktop/src/App.tsx` (lines 235–237) runs `setInterval(() => indexingController.refresh(), 2000)`, calling `get_status`, `list_roots`, and `get_index_status` every 2 seconds unconditionally — even when the index is completely idle or the window is hidden in the system tray.

**Design**
1. **Engine-level `commit_seq` cache for `semantic_coverage()`** (mirroring `corpus_extensions` in `crates/seeky-engine/src/engine.rs`):
   - Store `coverage_cache: Mutex<Option<(u64, Vec<RootCoverage>)>>` on `Inner`.
   - In `Engine::semantic_coverage()`, read `snapshot.commit_seq().0`. On cache hit, return cloned `Vec<RootCoverage>` in O(roots) with zero SQLite work.
   - Only recompute when `commit_seq` advances (i.e. a real write committed).
2. **Optimize multi-root SQL when cache misses** (`crates/seeky-store/src/db.rs`):
   - When `instances.len() == 1`, drop the `JOIN generation_components` indirection and query `vector_entries WHERE instance_id = ?1 AND unit_kind = 'passage'` directly.
   - Evaluate whether a covering index on `passages(id, chunking_id, file_id)` or `passages(chunking_id, file_id, id)` avoids touching the `passages` body pages during `embedded_per_file`.
3. **Smart UI polling** (`apps/desktop/src/App.tsx`, `apps/desktop/src/indexing/controller.ts`):
   - Pause the 2 s poll when `document.hidden` is true (window hidden to system tray) and trigger one immediate `refresh()` on `visibilitychange` when restored.
   - When idle (no active indexing jobs, no active reconcile, no active provisioning), back off polling (e.g. 10–15 s or purely event-driven via `index-event`), resuming 2 s polling only while indexing is active.

**Tests & Gates**
- Unit test in `seeky-engine`: `semantic_coverage` returns cached values on identical `commit_seq` and invalidates immediately after a committed write.
- Frontend unit test: `indexingController` skips polls while hidden and refreshes on visibility restore.
- Benchmark: measure `get_index_status` p50/p95 with 2 roots at 50k+ passages (target: < 1 ms cached, < 100 ms uncached).

---

### PERF-2: Move All Blocking Tauri Commands off the Windows UI Main Thread

**Problem & Evidence**
In Tauri 2 on Windows, synchronous `#[tauri::command] fn ...` handlers execute directly on the main UI thread. Several commands perform disk I/O, SQLite writes, folder walks, or multi-second ONNX/WebGPU model loads synchronously:

| Command | File | Blocking Work on UI Thread |
|---|---|---|
| `set_reranking_enabled` | `projections.rs:453` | Calls `install_reranker` — **5–6 s WebGPU/ORT model load** |
| `set_ocr_enabled` | `projections.rs:472` | Calls `activate_installed_ocr` — **multi-second OCR session load** |
| `set_provider_policy` | `projections.rs:481` | Reloads reranker/OCR/embedder sessions |
| `set_code_indexing` | `projections.rs:437` | Walks every root on disk (`enqueue_existing_source_files` / `remove_source_entries`) |
| `remove_root` | `lib.rs:82` | Synchronous SQLite write + wait on writer actor |
| `set_root_watching` | `lib.rs:97` | Starts/stops OS filesystem watcher + SQLite write |
| `set_backend` | `lib.rs:105` | SQLite write + `status()` |
| `get_document`, `open_document`, `reveal_document` | `lib.rs`, `projections.rs` | SQLite read + `fs::metadata` + OS shell open |
| `config_snapshot` | `projections.rs:328` | SQLite reads across settings/generations |
| `record_search`, `list_search_history`, `delete_search_history`, `clear_search_history`, `set_search_history_enabled` | `lib.rs:282–345` | Synchronous SQLite reads/writes (history deletion can trigger WAL truncate checkpoint) |

**Design**
- Convert all commands above to `async fn` wrapping the engine call in `tauri::async_runtime::spawn_blocking(move || ...)`, matching `probe_backend`, `start_index`, `search_documents`, `benchmark_providers`, `get_status`, `get_index_status`, and `plan_first_run`.
- Keep truly O(1) in-memory atomic/RwLock reads (`cancel_index`, `cancel_search`, `get_capabilities`, `get_code_indexing`, `get_reranking_enabled`, `get_ocr_enabled`, `get_use_gpu_for_background_indexing`, `get_provider_diagnostics`) synchronous so they have zero thread-hop overhead.

**Tests & Gates**
- All existing `seeky-desktop` unit tests (including `settings_commands_are_on_the_invoke_allowlist` and `api-boundary.test.ts`) pass unchanged — Tauri IPC wire signatures are identical for sync vs async commands.
- Manual check: toggling Reranker / OCR / Code Indexing in Settings never freezes window dragging or animations.

---

### PERF-3: Vectorize & Top-K Heap `ExactF32VectorIndex::search`

**Problem & Evidence**
In `crates/seeky-store/src/index.rs` (`ExactF32VectorIndex::search`, lines 434–529):
1. **Non-vectorized inner loop:** `vector.iter().zip(query.values.iter()).map(|(a, b)| a * b).sum()` performs a serial `f32` reduction. Because IEEE-754 addition is non-associative, LLVM cannot auto-vectorize it into AVX2/NEON FMA instructions.
2. **O(N) allocation and O(N log N) full sort:** Every scanned passage is pushed into `hits: Vec<Scored<UnitRef>>`, then the entire `Vec` is sorted before `hits.truncate(limit)`.
3. **Redundant `passages` join on unfiltered queries:** `db::scan_embeddings` (`crates/seeky-store/src/db.rs:1159–1166`) always executes `JOIN passages p ON p.id = ve.unit_id` even when `files` is `None`. That forces a random lookup into the `passages` table for every vector even though hydration already filters dead units on the top-K results.
4. **Redundant norm computation:** Under `Metric::Cosine`, every stored vector's L2 norm is recomputed on every query even when the embedder already L2-normalizes outputs.

**Design**
1. **8-lane unrolled `dot_f32` and `norm_sq_f32` (safe Rust, zero `unsafe`):**
   - Process slices in `chunks_exact(8)` accumulating into 8 independent `f32` lanes (`[f32; 8]`), then fold lanes + remainder. LLVM reliably emits AVX2 `vfmadd231ps` on x86_64 and `fmla` on aarch64.
   - Verify parity against naive dot product within `1e-5` (and preserve deterministic tie-breaking by `UnitRef`).
2. **Bounded top-K min-heap (`BinaryHeap<Reverse<...>>` of capacity `limit`):**
   - Maintain only the top `limit` hits while streaming chunks from `scan_embeddings`.
   - Zero heap growth past `limit`, O(N log K) instead of O(N log N).
3. **Skip `JOIN passages` in `scan_embeddings` when `files.is_none()`:**
   - When unfiltered, query only `vector_entries` joined with `embedding_cache` (no `passages` table lookup at all).
   - Keep `JOIN {unit_table}` only when a `FileSet` filter is present.
4. **Optional parallel chunk scoring (feature-gated or threshold-gated):**
   - For large chunks (e.g. `units.len() >= 1024`), benchmark splitting the chunk across worker threads vs single-threaded AVX2 (measure first under P4 — memory bandwidth may saturate before CPU cores).
5. **Follow-up (separate ADR if changing default backend):**
   - Evaluate promoting `FlatVectorIndex` (`int8` / `f16` memory-mapped) or `UsearchVectorIndex` (HNSW) from challenger to default via the WP-2.9 benchmark protocol once corpus sizes exceed 50k–100k passages.

**Tests & Gates**
- Property test (`proptest`): unrolled `dot_f32` matches reference within `1e-5`; bounded top-K heap returns the exact same ordered top-K as full sort (including ties and `NaN` / non-finite error rejection).
- Microbenchmark (`cargo bench` / criterion or `seeky-bench`): before/after latency at 10k, 50k, and 100k × 768-dim vectors.
- `seeky-bench` dense quality check: Recall@100 and nDCG@10 unchanged.

---

### PERF-4: Hybrid Per-Workload `Auto` Provider (CPU Query + WebGPU Indexing)

**Problem & Evidence**
- `ModelRegistry::benchmark_providers` (`crates/seeky-infer/src/benchmark.rs`) already benchmarks CPU vs WebGPU **separately** for `Workload::Query` (batch-1 latency) and `Workload::Indexing` (batch-8 throughput) for the embedder, and separately for reranker and OCR.
- Across *different* components (embedder vs reranker vs OCR), `Auto` already mixes CPU and WebGPU independently.
- **However, within the text embedder itself**, `crates/seeky-engine/src/provider.rs` (lines 316–324) has a conservative fallback:
  ```rust
  let chosen = match &indexing {
      Some(indexing) if indexing.chosen.kind != query.chosen.kind => ProviderKind::Cpu,
      _ => query.chosen.kind,
  };
  ```
  On many desktop/laptop GPUs, **batch-1 `Query` is faster on CPU** (no GPU dispatch/copy overhead) while **batch-N `Indexing` is 1.5–4× faster on WebGPU**. Because the two workloads pick different providers, `Auto` currently discards WebGPU and forces **both** onto CPU.

**Design**
1. **Extend `SessionConfig` in `seeky-core` (additive, backward-compatible):**
   - Add `pub indexing_provider_policy: Option<ProviderPolicy>` (defaults to `None`, meaning "same as `provider_policy`").
   - `provider_policy` continues to govern `Workload::Query` (and single-workload components like reranker/OCR).
2. **Return per-workload policies from `session_decision` in `crates/seeky-engine/src/provider.rs`:**
   - Replace the divergence-to-CPU collapse with:
     - `query_policy = ProviderPolicy::Explicit(query.chosen.kind)`
     - `indexing_policy = indexing.map(|sel| ProviderPolicy::Explicit(sel.chosen.kind))`
   - Preserve all existing power-policy & battery-refusal rules (`use_gpu_for_background_indexing`, `PowerState::Battery`, `GovernorHint::FullSpeed`): if indexing refuses WebGPU on battery, `indexing_policy` stays `Explicit(Cpu)` while `query_policy` keeps its own valid choice!
3. **Support split sessions in `seeky-infer::ModelRegistry::load_text_embedder`:**
   - The text embedder already maintains separate query and indexing session pools (`SPEC-0005` / P4: search never waits for indexing).
   - Instantiate the query session with `config.provider_policy` and the indexing session with `config.indexing_provider_policy.unwrap_or(config.provider_policy)`.
   - **Parity invariant (ADR-0019 / SPEC-0005-R17):** Both sessions must resolve to variants in the **same `parity_group` and `space_key`** so query vectors and passage vectors remain in the exact same vector space. If either session fails parity, fall back that session to CPU with a typed `ProviderEvent::ProviderFallback`.
4. **Update `ProviderBenchmarkReport` & Settings UI diagnostics:**
   - Surface per-workload winners cleanly (e.g. "Query: CPU · Indexing: WebGPU") so the user sees the hybrid configuration transparently.

**Tests & Gates**
- Unit tests in `seeky-engine/src/provider/tests.rs`:
  - `auto_selects_cpu_for_query_and_webgpu_for_indexing_when_measurements_diverge`
  - `battery_policy_keeps_indexing_on_cpu_without_blocking_query_provider`
- Unit test in `seeky-infer`: split query/indexing sessions verify shared `space_key` and `parity_group`; fallback of one session leaves the other unaffected.
- `hw-tests` + `seeky-bench` report verifying:
  - Query p50/p95 latency improves (or matches CPU best)
  - Indexing throughput matches WebGPU (≥ 1.5× CPU)
  - S5 interference ≤ 1.5 (CPU query + WebGPU indexing has even *lower* interference than running both on the same device!).
- Spec update: amend `SPEC-0012` §4.2 / §5.3 (and decision log entry) to document per-workload split under `Auto`.

---

### PERF-5: Remaining Cold-Start Polish (< 500 ms to Interactive)

**Problem & Evidence**
After `d68348b3`, `setup.done` is ~691 ms:
- `store.prune_dead_index_rows`: **207 ms**
- `setup.tray`: **193 ms**
- `start_reconcile`: **~180 ms**
- `engine.resume_build`: **90 ms**

**Design**
1. **Skip `store.prune_dead_index_rows` on verified clean shutdown** (or run it asynchronously once the store writer starts):
   - `prune_dead_index_rows` exists to clean up rows leaked by older builds or crashes. On a verified `.clean-shutdown` where schema version hasn't changed, nothing could have leaked. Record the schema version in `.clean-shutdown` (`v2 <len> <mtime_s> <mtime_ns> <change_counter> <schema_ver>`) and run `prune_dead_index_rows` only after migrations, crashes, or unclean exits.
2. **Defer `engine.resume_build` and `start_reconcile` off `Engine::open`:**
   - Trigger them on the scheduler's background thread right after `Engine::open` returns (or after `window.became_visible`), saving ~270 ms on the critical path to first paint.
3. **Investigate `setup.tray` (193 ms):**
   - Check whether `app.default_window_icon()` decodes/resizes a large PNG on every launch; if so, use the pre-sized 32×32 tray icon directly or build the tray icon after showing the window.

**Tests & Gates**
- Existing `seeky-store` leak/hardening tests pass (uncaught crash or schema migration still triggers `prune_dead_index_rows`).
- Startup trace (`SEEKY_STARTUP_LOG=1`): target `setup.done` < 250 ms and `window.became_visible` < 750 ms.

---

### PERF-6: SQLite & Storage Hot-Path Optimization

**Problem & Evidence**
1. **N+1 queries in `backfill_active`** (`crates/seeky-engine/src/generations.rs:104–111`):
   - After `rebuild_targets(active)` returns `Vec<(root_id, rel_path)>`, `backfill_active` loops over every target and executes a separate SQLite query `snapshot.job_row(&root_id, &rel_path, Lane::Semantic, active)?`. With 10,000 un-embedded files, that is 10,000 individual SQL queries on startup!
2. **WAL size & checkpointing during heavy indexing:**
   - Under sustained bulk indexing, `seeky.db-wal` can grow large if a long-lived reader pins an old frame, slowing subsequent reads and shutdown checkpoints.
3. **`embedding_cache` page locality:**
   - `embedding_cache` is keyed by `(space_key, embed_key)` (a content hash), so `scan_embeddings` ordered by `unit_id` does random B-tree lookups into `embedding_cache` on every vector.

**Design**
1. **Fold the pending-job exclusion directly into SQL** (`crates/seeky-store/src/db.rs`):
   - Add `AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.root_id = f.root_id AND j.rel_path = f.rel_path AND j.lane = 'semantic' AND j.generation_id = ?1 AND j.state = 'pending')` to a dedicated `backfill_targets` query. Turns O(N) SQL queries into **1 query**.
2. **Bounded WAL autocheckpoint & reader hygiene:**
   - Audit all `ReadSnapshot` lifetimes to ensure no reader is held across I/O or inference (already an architecture rule; add a debug-only duration warning if a snapshot lives > 500 ms).
   - Ensure clean `Store::shutdown` runs `PRAGMA wal_checkpoint(TRUNCATE)` if no other readers remain, guaranteeing `.clean-shutdown` is written reliably even right after heavy indexing.

**Tests & Gates**
- Unit/integration test for `backfill_targets` proving identical results to the old loop, with 1k+ un-embedded files completing in < 20 ms.

---

### PERF-7: Indexing Pipeline Batching, Overlap, and Parallelism

**Problem & Evidence**
- Background indexingthroughput depends heavily on batch size (WebGPU benefits significantly from larger batches like 32–64 passages, while CPU peaks earlier around 8–16 passages before L3 cache pressure).
- Extraction, chunking, embedding, and SQLite writes should stay overlapped without holding locks across I/O or inference, and without violating S5 search-interference ≤ 1.5.

**Design**
1. **Provider-aware embedding batch sizing:**
   - Expose a recommended batch size hint from the active indexing provider (`Cpu` vs `WebGpu` vs `Npu`) instead of one fixed batch size, bounded by the governor's memory ceiling.
2. **Verify extraction-to-embedding pipeline overlap:**
   - Profile `crates/seeky-engine/src/indexing/lanes.rs` on `sdc-s` and `sdc-m` to confirm CPU extraction/tokenization overlaps with WebGPU kernel execution and SQLite writer commits.
3. **Coalesce writer commits:**
   - Confirm `writer.rs` batches multiple `UpsertVectors` / `CompleteJob` messages per SQLite transaction during bulk indexing to minimize `fsync` overhead.

**Tests & Gates**
- `seeky-bench` indexing throughput report (`sdc-s`, CPU and WebGPU) with 95% CI + S5 interference ratio ≤ 1.5.

---

### PERF-8: Microbenchmarks, `seeky-bench` Verification & Regression Gates

Per **P4** and **P7**, no optimization is declared done without measured evidence:
1. Add hardware-free microbenchmarks next to the hot paths (`ExactF32VectorIndex::search`, `root_coverage`, `backfill_targets`).
2. Run `seeky-bench` before and after PERF-3, PERF-4, and PERF-7 on `sdc-smoke` / `sdc-s` (`dev` split only — never tune on `test`), committing reports under `docs/benchmarks/results/` using `docs/benchmarks/_report-template.md`.
3. Verify all locked budgets hold (R5 cold start ≤ 1.5 s, R6 semantic cold start ≤ 3 s, S1–S5 search latency & interference, I1–I3 indexing throughput & RSS).
4. Keep `seeky::startup` tracing logs permanently gated (printed only in debug builds or when `SEEKY_STARTUP_LOG=1`) so startup regressions can always be diagnosed in one run without adding noise to release builds.

---

## 4. Recommended Execution Order

1. **Wave 1 (Quick Wins, Zero Spec Risk):** **PERF-1** (cache `root_coverage` + pause hidden polling) → **PERF-2** (async-ify remaining blocking Tauri commands) → **PERF-6** (eliminate N+1 in `backfill_active`).
2. **Wave 2 (CPU Hot Path):** **PERF-3** (8-lane vectorized dot product, top-K heap, drop unfiltered `passages` join) + microbenchmarks.
3. **Wave 3 (Hybrid Auto CPU+GPU):** **PERF-4** (per-workload `Query` vs `Indexing` provider split in `seeky-core`, `seeky-infer`, `seeky-engine`, plus `SPEC-0012` amendment and `hw-tests` / `seeky-bench` report).
4. **Wave 4 (Final Polish):** **PERF-5** (sub-500 ms cold start) → **PERF-7** (provider-aware indexing batching & overlap) → **PERF-8** (consolidated benchmark report).
