# Performance, Auto-Mode Calibration, Storage Reclamation, Diagnostics, and Benchmark Hardening

- **Status:** in progress
- **Owner:** unassigned (handed off at 19/20; `S6.4` waits on the maintainer queue)
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-performance-auto-storage-and-bench-hardening`
- **Records:** ADR-0073, SPEC-0002, SPEC-0003, SPEC-0005, SPEC-0006, SPEC-0007, SPEC-0009, SPEC-0010, SPEC-0012, SPEC-0013, SPEC-0014

## Current state

- **Next:** `S6.4` only. All code and docs are merged; the hardware closeout is queued in [`../maintainer-queue.md`](../maintainer-queue.md) with its three blockers (the `--stage reranked` arm receives no emission, `perf` reports the OCR pack unavailable despite a valid `SEEKY_OCR_DIR`, and the real-corpus bake-off needs `mldr-pt`/`beir-scifact` materialized). The partial run is in [`../../benchmarks/results/2026-12-06-search-auto-storage/report.md`](../../benchmarks/results/2026-12-06-search-auto-storage/report.md).
- **Work in progress:** none. All code, specs, ADR, changelog, and the partial benchmark report are committed and pushed; the working tree is clean.
- **Verify before continuing:** the full `AGENTS.md` §5 suite, then `python tools/spec-tests/spec_tests.py --check` and `python tools/plan-status/plan_status.py --check`.
- **Notes for the next agent:**
  - Finish `S6.4` from the queue item; nothing else in this plan is open. Do not claim `S1`/`S2`/`S5`/`S6`/`R*`/`Q*` until a report is committed.
  - The plan branch must not merge while the manual both-theme/both-locale check is unperformed: it is queued with a recommendation to run before merging.
  - Do not touch unrelated working-tree modifications owned by other plans (e.g., `2026-12-05-linux-packages-and-rpm`).

## Context and goal

A full codebase audit on 2026-12-06 after PRs #180–#185 and direct commits through `95befdd` uncovered concrete defects, redundant work, storage leaks, diagnostics staleness, and benchmark blind spots across five areas that explain why real-world search, indexing, OCR, and disk footprint still underperform expectations:

1. **Benchmark blind spots (`tools/seeky-bench`):**
   - `seeky-bench perf --suite search` (`tools/seeky-bench/src/perf/suites.rs:104-130`) runs a warm-up pass followed by identical repetitions over the same query set, hitting `Engine.query_cache` (256-entry LRU, `crates/seeky-core/src/session.rs:140`) **100% of the time** when `queries <= 256` (measuring 0 ms of query embedding) and thrashing 100% cache-miss when `queries > 256`.
   - `seeky-bench perf` (`tools/seeky-bench/src/perf.rs:103-113, 301-306`) explicitly rejects `--stage reranked` and `--config ranking`, defaults `--stage single` to legacy `Engine::search()` rather than progressive search, disables `telemetry` (no per-stage latency breakdown), and hardcodes OCR as unavailable (`perf.rs:479`).
   - `EngineAdapter::open_with_events` (`tools/seeky-bench/src/engine.rs:134-161`) invokes `engine.benchmark_providers()` **before** `set_ranking_config` and `set_reranker_pack_for_test` (and without OCR), so `measured_auto` never measures reranker or OCR and silently falls back to CPU.
   - `seeky-bench ocr` (`tools/seeky-bench/src/ocr.rs:200-209`) hardcodes `load_cpu_ocr` with no WebGPU/Auto option.
   - `EngineConfigSnapshot` (`crates/seeky-engine/src/config_snapshot.rs:52-56`) flattens `Backend::Auto` to `"cpu"`, hiding split CPU+GPU routing.
   - All five recent performance plans remain unmeasured on real hardware in `docs/plans/maintainer-queue.md`.

2. **Search pipeline & adaptive live-search waste:**
   - Two-tier adaptive live search (`apps/desktop/src/search/controller.ts:406-436`, `liveSubmit.ts:43`, `store.ts:208-254`) fires Tier 1 (`stopAfter = "refined"`), then 220 ms after *dispatch* (not completion) fires a brand-new `startSearch(..., null)` from scratch — either cancelling Tier 1 mid-flight or re-running FTS5, filename scan, vector scan, zstd hydration, dedupe, aggregation, and snippets a second time while visibly regressing the UI from `Refined` back to lexical-only `Instant`.
   - Within a single progressive pass, `instant_emission()` (`crates/seeky-search/src/pipeline.rs:1995-1998`) hydrates and zstd-decompresses up to 120 lexical+filename passages, and `Hybrid` (`pipeline.rs:611-625`) immediately re-hydrates and re-decompresses the entire fused pool (up to 200 passages) from scratch.
   - `LeasedReader` (`crates/seeky-engine/src/engine.rs:4760-4985`) opens 12–15 separate `read_leased` SQLite snapshots per query; `chunk_contexts` (`crates/seeky-store/src/db.rs:1400-1423`) compiles dynamic uncached SQL with two correlated `EXISTS(SELECT 1 FROM ocr_files ...)` subqueries per row; `retrieve::retrieve` (`crates/seeky-search/src/retrieve/mod.rs:119-151`) runs `lexical` and `filename` sequentially instead of in parallel.
   - `seeky-search/src/rerank.rs:501-526` slices uncached pairs into micro-batches *before* length-sorting inside `OrtCrossEncoderReranker`, defeating length bucketing on CPU; `engine.rs:5088` always passes `per_pair_ms: None`; and `pipeline.rs:1514-1527` rebuilds all snippets even for unchanged hits.

3. **`Auto` mode, GPU utilization, OCR speed, and memory-relief bugs:**
   - `Auto` never measures on first use: `ProviderLayer::ensure_measured` (`crates/seeky-infer/src/provider/mod.rs:379-414`) is dead code, and the WebGPU pack is excluded from first-run downloads (`crates/seeky-provision/src/provision.rs:748-761`), leaving every user on CPU until they discover Settings and click **Test speed (CPU vs GPU)**.
   - `MeasurementTable::record` (`crates/seeky-core/src/provider.rs:452-466`) ignores `ort_version`, `driver_version`, and `device_fingerprint`, returning stale measurements forever after driver/ORT updates (`measurement.rs:110-125`).
   - Resuming `Paused → Default` never rebuilds the embedder (`crates/seeky-engine/src/indexing/control.rs:76-88`), stranding indexing on CPU when loaded while paused; conversely, `session_policies(true)` still builds a WebGPU indexing session while paused when `Query = WebGPU` (`provider.rs:294-303`, `runtime.rs:264-293`).
   - `PowerState::Unknown` refuses discrete-GPU indexing/OCR in `Default` mode (`seeky-core/src/provider.rs:530-537`), breaking Linux discrete-GPU `Auto`.
   - Per-run ORT arena shrinkage (`crates/seeky-infer/src/session.rs:376-401`) only wraps `RunOptions::set` in fail-open, not `run_with_options`, risking permanent WebGPU → CPU fallback if WebGPU EP rejects `"gpu:0"`.
   - `ResilientRunner::run` (`crates/seeky-infer/src/provider/router.rs:70`) clones every input tensor on every GPU call (up to ~33.5 MB per OCR `det` page); `recommended_indexing_batch()` (`embedder.rs:34-36, 549-563`) clamps even WebGPU and `FullSpeed` to 32 passages / 8,192 tokens; `with_optimized_model_path` (`session.rs:287-294`, `runtime.rs:1151-1165`) re-optimizes and overwrites a shared `optimized.onnx` on every load; and lazy indexing session rebuild resets `accelerator_allowed: true` (`embedder.rs:540-547, 641-647`, `router.rs:45`).
   - OCR recognizer (`crates/seeky-infer/src/ocr_detrec/mod.rs:175-214, 260-274`) dispatches strictly 1 line crop per ONNX/GPU call; `PdfiumRasterizer::render` (`crates/seeky-extract/src/ocr/pdfium.rs:32-47`) reopens and reparses the entire PDF on every page.
   - `OcrLane::release_now` / `release_if_idle` / `release_on_pressure` (`crates/seeky-engine/src/indexing/ocr_lane.rs:137, 203-224`) never clear `self.installed`, freeing 0 bytes; `OcrPass` still reads the hardcoded 1.75 GB floor instead of the dynamic ceiling (`engine.rs:2101-2104`); and 120 s idle reranker eviction (`reranker_last_used_ms`, `engine.rs:527, 3187, 5082`) is never read.

4. **Storage footprint, Windows mmap GC, and write amplification:**
   - `flat_vector::snapshot_cache()` (`crates/seeky-store/src/flat_vector.rs:423-444, 1254-1261`) is never invalidated on commit or in `generations::collect_garbage` (`generations.rs:1032-1074`), pinning Windows `Mmap` handles so segment sweep leaks files and GC fails with `PermissionDenied`.
   - `MAX_SEGMENTS = 16` triggers full-component rewrites every 17 semantic batches (`flat_vector.rs:50, 1276-1361`) — $O(N^2)$ disk write amplification during bulk indexing — while `FlatInt8MmapApplier::apply` opens/closes a fresh SQLite connection on every batch (`flat_vector.rs:1473-1481, 1719`), never evicts retired writers, and ignores configured `probe_multiplier`/`probe_floor`.
   - `incremental_vacuum` (`crates/seeky-store/src/writer.rs:1250-1271`) executes up to `budget` redundant `PRAGMA incremental_vacuum(1)` statements while the scheduler (`scheduler.rs:80-83, 1981-2024`) reclaims only 2 MiB/hour and never triggers after `RemoveRoot`/`CollectGarbage`.
   - `StorageReport::total_bytes()` (`crates/seeky-store/src/report.rs:82-93`) double-counts `embedding_cache`; `estimate_build_bytes` (`generations.rs:247-294`) omits `embedding_cache`; `<data_dir>/quarantine/` grows unboundedly and `Store::quarantine_and_recreate` (`lib.rs:1204-1224`) leaves stale `index/` files behind; two `embedding_cache_orphans` tracking leaks and an unnecessary v11 backfill scan remain (`writer.rs:2319-2362, 2496-2508`, `schema.rs:609-704`).

5. **Desktop Advanced Diagnostics staleness & first-run onboarding UX:**
   - `apps/desktop/src/settings/controller.ts` calls `readDiagnostics()` only once at app startup (`L505`); `setRerankingEnabled`, `setOcrEnabled`, `setPolicy`, `setUseGpuForBackgroundIndexing`, and `openDiagnostics()` never refresh `state.diagnostics.routing`, so **Model & device routing** displays stale startup data (e.g., `Reranking: DISABLED` while reranking is enabled and running, and `READY` instead of `ACTIVE`). Furthermore, `component_routing()` (`engine.rs:2740-2741, 2813-2814`) does not detect live WebGPU→CPU fallbacks for Reranker or OCR, and `set_provider_policy` leaves `state.backend` stale (`engine.rs:2891-2921`).
   - Users installing Seeky on a machine with a supported GPU should be able to download the small MIT WebGPU plugin (~7–18 MB) during first-run setup and run the quick CPU-vs-GPU calibration on an intermediate onboarding modal step (`welcome → search → download → calibrate → folder`) so `Auto` selects the optimal CPU+GPU combination *before* the user adds their first folder.

**Goal:** Make `seeky-bench` truthful across CPU/GPU/Auto, reranking, and OCR; eliminate redundant search/hydration/compaction/OCR work and all identified provider/memory/storage bugs; keep **Advanced diagnostics** live and accurate; and deliver seamless first-run WebGPU provisioning + `Auto` hardware calibration inside the onboarding modal while strictly preserving P1 (CPU-first) and D2.

## Scope and non-scope

- **In scope:**
  - `ADR-0073` and spec amendments (`SPEC-0002`, `SPEC-0003`, `SPEC-0005`, `SPEC-0006`, `SPEC-0007`, `SPEC-0009`, `SPEC-0010`, `SPEC-0012`, `SPEC-0013`, `SPEC-0014`).
  - `tools/seeky-bench` upgrades (`measured_auto` order, `--stage reranked`, `--config ranking`, `--query-cache`, stage telemetry breakdown, `ocr --backend`, per-role routing snapshot).
  - Search pipeline and desktop live-search deduplication (non-restarting/non-flickering Tier-2 rerank upgrade, single-pass delta hydration, parallel `lexical` ∥ `filename`, batched snapshot reuse, pre-batch reranker length sorting + rolling `per_pair_ms`, incremental snippet reuse).
  - `Auto` provider routing, GPU throughput, OCR line batching, PDFium handle reuse, and memory-relief/idle-eviction fixes.
  - Storage engine fixes (`snapshot_cache` invalidation on commit/GC, tiered `flat-int8-mmap` compaction, `FlatInt8MmapApplier` reader reuse, fast/clean `incremental_vacuum`, `StorageReport` & `quarantine` cleanup, orphan cache leaks).
  - Desktop Advanced Diagnostics live refresh + live fallback reporting, first-run hardware-conditional WebGPU download, and the intermediate onboarding `calibrate` step (`en` + `pt`, light + dark themes).
  - Real-hardware benchmark closure (queued in `maintainer-queue.md` where physical GPU/model assets are required).
- **Not in scope:**
  - Adding non-WebGPU GPU backends (CUDA, DirectML, ROCm) or NPU execution providers (deferred post-1.0 per ADR-0038 / ADR-0053).
  - Changing the default deployed embedding/reranker/OCR model weights or adding generative/VLM features (forbidden by P6 / ADR-0021).
  - Unilaterally switching the default chunker (`structure-384-48`) or dropping `f16le` rescoring without real-corpus `Q1`/`Q2`/`Q5` evidence (those switches remain gated by `2026-12-05-sota-vector-and-storage-engine` S5.2 and `S6.4` evidence).
  - Full-table filename index redesign (B-tree / Unicode case-folding trigram) — tracked separately if `S1` profiling shows `filename_files` remains a bottleneck after parallelization.

## Approach and rejected alternatives

### 1. First-run WebGPU download + Onboarding `calibrate` step (`ADR-0073`)
- **Design:** Extend `plan_first_run` / `apply_first_run` so that when `PlatformProbe` detects a supported GPU on a supported WebGPU platform (Windows x64, Linux x64), the first-run plan includes the MIT `ep/webgpu/*` pack (~7–18 MB) as a hardware-conditional companion asset (still outside `D2` per ADR-0037). Download/install of WebGPU is **fail-open**: if fetching or verifying the plugin fails, CPU runtime + embedding + OCR assets still complete and activate normally. In the desktop onboarding modal (`apps/desktop/src/onboarding/`), insert a `calibrate` step between `download` and `folder` (`welcome → search → download → calibrate → folder`). When WebGPU is installed and no current-fingerprint measurement exists, `calibrate` offers a one-click (or automatic-on-enter with Skip/Cancel) quick hardware benchmark (`benchmark_providers`) in `Auto` mode and renders the resulting per-role CPU/GPU summary before the user adds folders. On CPU-only hosts, unsupported platforms, or when the user skips/closes the modal, `calibrate` is omitted or skipped cleanly and Seeky runs on CPU with zero blocking (ADR-0018, P1).
- **Rejected alternative — silent background auto-benchmark on first query/indexing:** Running 6–15 s of CPU + WebGPU probes silently while the user is already typing or indexing causes unpredictable RSS/VRAM spikes, S5 latency interference, and confusing provider flips mid-index. An explicit, skippable onboarding calibration step before adding the first folder runs on an idle machine and makes `Auto`'s choice transparent.
- **Rejected alternative — bundling WebGPU into the installer:** Violates `D1` (200 MB installer budget, ADR-0062) and ships GPU binaries to CPU-only hosts.
- **Binding docs changed:** Amends `ADR-0053` decisions 1, 8, 9 via `ADR-0073`; amends `SPEC-0012` (calibration lifecycle, fingerprint-keyed `MeasurementTable::record`, live fallback routing), `SPEC-0013` (hardware-conditional WebGPU inclusion in first-run plan, fail-open), and `SPEC-0014` (onboarding `calibrate` step + Advanced Diagnostics refresh).

### 2. Two-tier adaptive live search without redundant execution or UI flicker
- **Design:** Keep the SPEC-0002-R28 two-tier concept, but fix both scheduling and execution:
  1. In `apps/desktop/src/search/controller.ts`, start the `rerankSettleMs` timer only **after** Tier 1's `Refined` emission finishes (not at dispatch time), so Tier 2 never cancels a slow Tier 1 mid-flight.
  2. In `crates/seeky-engine` / `apps/desktop/src-tauri/src/sessions.rs`, add a lightweight short-lived **last-refined handoff cache** (keyed by `(generation_id, query, filters_hash, limit, ranking_config_hash)` with single-slot bounded retention, no plaintext query stored — SHA-256 digest only per SPEC-0002-R44) so when a Tier-2 full search arrives for the exact same normalized request on the same generation, the engine skips `Instant`/`Hybrid`/`Refined` re-retrieval and runs **only** the `Reranked` stage over the already-computed `Refined` state, emitting a single `Reranked` (`is_final: true`) update! As defense-in-depth in `store.ts`, when upgrading an identical `(query, filters)` from `Refined` to `Reranked`, never regress `state.view` back to `Instant` or `Hybrid`.
- **Rejected alternative — keeping a paused live session open waiting for an IPC "resume" call:** Holds a `GenerationLease` and worker slot open indefinitely across user think-time, complicating SPEC-0002-R34 concurrency bounds and GC. A single-entry generation-verified digest-keyed handoff slot holds zero leases/transactions, drops immediately on generation change or memory pressure, and falls back transparently to a full pass on cache miss.

### 3. Single-pass progressive hydration & parallel `Instant` retrieval
- **Design:** Inside `crates/seeky-search/src/pipeline.rs`, retain the `HashMap<i64, ChunkContext>` produced by `instant_emission()` and pass it into `Hybrid`, hydrating only passage IDs not already in the map (the dense delta). Execute `lexical::retrieve` and `filename::retrieve` concurrently with `std::thread::scope` over two pooled `ReadSnapshot`s, and reuse one `ReadSnapshot` for the contiguous read-only phase after `dense_query()` (still dropping the snapshot before any ONNX inference per SPEC-0002-R31). Rewrite `db::chunk_contexts` to use a `LEFT JOIN ocr_files` (with index on `ocr_files(file_id)`) or pre-aggregated join and chunked `prepare_cached` templates (e.g., fixed-arity batches of 16/64/256 or SQLite `rarray`/temp-free fixed buckets) instead of uncached dynamic SQL with per-row correlated `EXISTS` subqueries.
- **Rejected alternative — keeping one `ReadSnapshot` open across the entire search session:** Violates SPEC-0002-R31 (holding a SQLite read transaction across ONNX inference blocks WAL checkpoints).

### 4. OCR line batching, PDFium handle reuse & WebGPU throughput
- **Design:**
  - In `crates/seeky-infer/src/ocr_detrec/mod.rs`, group detected line crops per page into width-sorted micro-batches (padded to the batch max width rounded up to a 32 px bucket; batch size 16 on WebGPU, 4 on CPU, capped by aspect-ratio spread so extreme wide lines do not pad tiny lines excessively), verifying parity against single-line recognition.
  - In `crates/seeky-extract/src/ocr/pdfium.rs`, cache the loaded `PdfDocument` inside a single-file `PdfiumRasterizer` (borrowing `&Pdfium` lifetime safely or holding an owned thread-confined wrapper per OCR job) so a 100-page PDF is parsed once instead of 101 times.
  - In `crates/seeky-infer/src/provider/router.rs`, pass `&[TensorInput]` (borrowed slices) to `primary.run` and clone/convert only when executing the rare CPU fallback path.
  - In `crates/seeky-infer/src/embedder.rs`, decouple `recommended_indexing_batch()` from the 32-passage CPU floor when running on WebGPU or `FullSpeed` (allowing up to 128 passages / 32,768 tokens on WebGPU/FullSpeed subject to governor pressure scale, ADR-0056).
  - In `crates/seeky-infer/src/session.rs`, wrap `run_with_options` in the arena-shrinkage fail-open path (clearing `shrink_supported` and retrying `session.run` without treating it as an EP failure) and apply `"cpu:0"` only on CPU sessions until WebGPU EP allocator naming is verified; stop passing `with_optimized_model_path` on every load (only write once if missing, or omit when ORT does not reload it).

### 5. Storage compaction, Windows mmap GC & vacuum reclamation
- **Design:**
  - Call `flat_vector::invalidate_snapshot_cache_for(dir)` before `sweep_unreferenced()` in `FlatInt8MmapWriter::commit_inner()` and before `std::fs::remove_dir_all()` in `generations::collect_garbage()`, releasing cached Windows `Mmap` handles deterministically.
  - Replace the flat `MAX_SEGMENTS = 16` full-rewrite rule with size-tiered compaction (merge only segments within a 2× size tier, deferring full single-segment merge until idle/promotion or `total_segments > 32` with tombstones > 20%), cutting bulk-indexing write amplification from $O(N^2)$ to $O(N \log N)$.
  - Reuse a pooled `Store` reader inside `FlatInt8MmapApplier` instead of `Connection::open_with_flags` per commit batch, and remove writers for collected instances.
  - Fix `writer.rs::incremental_vacuum` (step `PRAGMA incremental_vacuum(budget)` once and check `freelist_count`, looping only if the SQLite build truly advanced 1 page), trigger bounded vacuum batches after `RemoveRoot` and `CollectGarbage`, and re-arm the scheduler idle vacuum tick (e.g., 1,024 pages = 8 MiB every 30 s while idle and `freelist_count > 0`) instead of 2 MiB/hour.
  - Fix `StorageReport::total_bytes()`, `estimate_build_bytes`, and `Store::quarantine_and_recreate`; remove pre-v11 backward-compatibility quarantine/backfill baggage (delete pre-v11 DB files cleanly instead of retaining unbounded `<data_dir>/quarantine/` copies, and remove the legacy v9→v10 `cache_orphan_backfill` path).

### 6. Truthful `seeky-bench` before performance claims
- **Design:** Land `seeky-bench` fixes in Wave 2 before measuring Waves 3–5 so every latency, throughput, RSS, and DB-size claim is backed by comparable, stage-broken-down, uncached-query evidence on CPU, WebGPU, and hybrid `Auto`.

## Waves

### Wave 1 — ADR-0073 and spec amendments

- [x] S1.1 Write `docs/adr/0073-first-run-webgpu-and-onboarding-calibration.md` (amending ADR-0053 decisions 1, 8, 9; preserving P1, D2/ADR-0037, and ADR-0061), update `docs/adr/README.md`, and obtain delegated/maintainer acceptance.
- [x] S1.2 Amend `SPEC-0002`, `SPEC-0003`, `SPEC-0005`, `SPEC-0006`, `SPEC-0007`, `SPEC-0009`, `SPEC-0010`, `SPEC-0012`, `SPEC-0013`, `SPEC-0014` and `docs/specs/README.md` for: onboarding WebGPU inclusion and `calibrate` step; live Advanced Diagnostics routing refresh and runtime fallback reporting; fingerprint-matched `MeasurementTable::record`; single-pass Tier-2 rerank handoff; tiered `flat-int8-mmap` compaction and vacuum scheduling; OCR batching; and upgraded `seeky-bench` suites.

**Acceptance:** `ADR-0073` is Accepted; all amended specs pass `python tools/spec-tests/spec_tests.py --check` (new requirements marked Planned/In Progress until their wave lands); no conflict remains with `vision.md` or Accepted ADRs.
**Tests:** `python tools/spec-tests/spec_tests.py --check`, `python tools/plan-status/plan_status.py --check`.

### Wave 2 — `seeky-bench` observability & truthful CPU / GPU / Auto benchmarking

- [x] S2.1 Fix `EngineAdapter::open_with_events` (`tools/seeky-bench/src/engine.rs`) so `set_ranking_config`, `set_reranker_pack_for_test`, and optional OCR pack registration run *before* `measured_auto`'s `benchmark_providers()`; extend `EngineConfigSnapshot` (`crates/seeky-engine/src/config_snapshot.rs`) to record per-role active routing (`query`, `indexing`, `rerank`, `ocr`) without flattening `Auto` to `"cpu"`.
- [x] S2.2 Upgrade `seeky-bench perf` (`tools/seeky-bench/src/perf.rs`, `suites.rs`, `lib.rs`): support `--stage reranked` and `--config ranking`; add `--query-cache <cold|warm>` (clearing/bypassing `QueryCache` in `cold` mode so `queries <= 256` never measures 0 ms query embedding); enable `telemetry: true` and emit per-stage p50/p95 latencies (`lexical`, `filename`, `query_embed`, `dense`, `hydrate`, `dedupe`, `snippets`, `rerank`) in `results.json` and `summary.md`.
- [x] S2.3 Upgrade `seeky-bench ocr` (`tools/seeky-bench/src/ocr.rs`) with `--backend <cpu|webgpu|auto>` and separated `raster_ms` / `det_ms` / `rec_ms` timings; allow `seeky-bench perf` to exercise an installed OCR pack when `SEEKY_OCR_DIR` is set instead of unconditionally warning `"no OCR pack is installed"`.

**Acceptance:** `seeky-bench perf` can run `--stage reranked` with `--config ranking`, reports distinct non-zero `query_embed` and `rerank` stage latencies under `--query-cache cold`, records all four component providers in `config.snapshot.json` under `measured_auto`, and `seeky-bench ocr --backend webgpu` parses and routes cleanly.
**Tests:**
- `measured_auto_registers_reranker_and_ocr_before_benchmark` (`tools/seeky-bench`)
- `config_snapshot_records_per_role_hybrid_routing` (`crates/seeky-engine/src/config_snapshot.rs`)
- `perf_accepts_reranked_stage_and_ranking_config` (`tools/seeky-bench/src/perf.rs`)
- `perf_cold_query_cache_measures_uncached_embedding` (`tools/seeky-bench/src/perf/suites.rs`)
- `perf_report_includes_per_stage_latency_breakdown` (`tools/seeky-bench/src/perf.rs`)
- `ocr_command_parses_backend_flag_and_stage_timings` (`tools/seeky-bench/src/ocr.rs`)

### Wave 3 — Search pipeline & adaptive live-search deduplication

- [x] S3.1 Fix two-tier live search duplicate execution and UI flicker: add a bounded, single-slot, SHA-256-keyed, generation-verified `Refined` handoff cache in `crates/seeky-engine` so Tier-2 `start_search(..., stop_after: None)` runs only the `Reranked` stage on cache hit (dropping on generation change or memory pressure); in `apps/desktop/src/search/controller.ts` & `store.ts`, arm `rerankSettleMs` after Tier-1 `Refined` completes and prevent a same-query Tier-2 upgrade from overwriting `Refined` with `Instant`/`Hybrid`.
- [x] S3.2 Eliminate duplicate passage hydration & zstd decompression in `crates/seeky-search/src/pipeline.rs` (carry the `Instant` hydrated `ChunkContext` map into `Hybrid` and hydrate only unhydrated dense passage IDs); optimize `db::chunk_contexts` (`crates/seeky-store/src/db.rs`) to remove per-row correlated `EXISTS(ocr_files)` subqueries and use cached fixed-bucket prepared statements.
- [x] S3.3 Parallelize `Instant` retrieval (`lexical` ∥ `filename` via `std::thread::scope` over pooled readers) in `crates/seeky-search/src/retrieve/mod.rs` and consolidate contiguous non-inference store reads per emission phase onto one short-lived `ReadSnapshot` (still dropped before any ONNX inference per SPEC-0002-R31) in `crates/seeky-engine/src/engine.rs`.
- [x] S3.4 Sort all uncached reranker pairs by estimated token length *before* slicing into micro-batches (`crates/seeky-search/src/rerank.rs`, `crates/seeky-infer/src/reranker.rs`), wire a rolling EWMA `per_pair_ms` estimator into `Engine`'s `RerankWiring`, and reuse `Refined` snippets for unchanged hits in `Reranked` (`crates/seeky-search/src/pipeline.rs`).

**Acceptance:** Typing a query with reranking enabled never runs FTS5/filename/dense/hydration twice and never flickers back to `Instant`; a single progressive pass calls `hydrate` at most once per unique passage ID; `Instant` runs `lexical` and `filename` concurrently; reranker micro-batches are globally length-sorted and budget-aware; all SPEC-0002-R37 equality tests (progressive final == blocking) remain green.
**Tests:**
- `tier2_rerank_upgrade_reuses_refined_handoff_without_rerunning_retrieval` (`crates/seeky-engine/tests/`)
- `live_search_upgrade_waits_for_refined_and_never_regresses_to_instant` (`apps/desktop/tests/unit/search-live-submit.test.ts`)
- `progressive_pass_hydrates_each_passage_id_at_most_once` (`crates/seeky-search/src/pipeline.rs`)
- `chunk_contexts_matches_ocr_partial_status_without_correlated_subqueries` (`crates/seeky-store/src/db.rs`)
- `instant_retrieval_runs_lexical_and_filename_in_parallel_and_preserves_order` (`crates/seeky-search/src/retrieve/mod.rs`)
- `reranker_sorts_all_uncached_pairs_by_length_before_micro_batching` (`crates/seeky-search/src/rerank.rs`)
- `engine_updates_rolling_rerank_per_pair_ms_estimate` (`crates/seeky-engine/src/engine.rs`)
- **Benchmark gate:** `seeky-bench perf` (`--query-cache cold`, `--stage instant/hybrid/refined/reranked`) shows lower `S1`/`S2`/`S6` p50/p95 and zero `Q1`/`Q2` regression (`docs/benchmarks/results/2026-12-06-search-auto-storage/report.md`).

### Wave 4 — `Auto` mode reliability, GPU throughput, OCR batching & memory-relief fixes

- [x] S4.1 Fix `Auto` measurement and mode-transition bugs: make `MeasurementTable::record` (`crates/seeky-core/src/provider.rs`) filter/match `(ort_version, device_fingerprint, driver_version)` and prefer the latest matching entry (`measurement.rs`); fix `IndexControl::set_mode` (`crates/seeky-engine/src/indexing/control.rs`) so `Paused → Default` rebuilds sessions when indexing was built in paused/CPU fallback mode, and ensure `load_text_embedder` skips building a WebGPU indexing session while paused; treat `PowerState::Unknown` consistently with `energy.rs` (behaves as AC) so Linux discrete GPUs are not permanently refused under `Auto`.
- [x] S4.2 Fix GPU inference bottlenecks & arena-shrink safety: wrap `session.run_with_options` in the `shrink_arena` fail-open path (falling back cleanly to `session.run` without triggering `ResilientRunner` CPU fallback, and restricting `"cpu:0"` shrinkage to CPU sessions until WebGPU allocator name is validated); eliminate unconditional `inputs.clone()` in `ResilientRunner::run` (`crates/seeky-infer/src/provider/router.rs`); uncap `recommended_indexing_batch()` (`crates/seeky-infer/src/embedder.rs`) for WebGPU and `FullSpeed` (up to 128 passages / 32,768 tokens); stop `OrtSessionRunner::create` from overwriting a shared `optimized.onnx` on every load; and preserve `accelerator_allowed` across lazy indexing session rebuilds.
- [x] S4.3 Implement width-bucketed line batching for OCR `rec` (`crates/seeky-infer/src/ocr_detrec/mod.rs`) and keep the `Pdfium` document handle open across pages of one file (`crates/seeky-extract/src/ocr/pdfium.rs`).
- [x] S4.4 Fix memory-relief & fallback visibility: refactor `OcrLane` (`crates/seeky-engine/src/indexing/ocr_lane.rs`) so `release_now` / `release_if_idle` / `release_on_pressure` drop the only `Arc<dyn OcrEngine>` (reloading via factory on next job) and wire `OcrPass`'s `CeilingPressure` to the dynamic host-RAM ceiling; wire the 120 s idle reranker eviction check reading `reranker_last_used_ms` on idle/scheduler tick (`crates/seeky-engine/src/engine.rs`, `lanes.rs`); add `active_provider()` to `CrossEncoderReranker` and `OcrEngine` so `component_routing()` reports live WebGPU→CPU fallbacks truthfully.

**Acceptance:** `Auto` picks the newest driver/ORT-matched measurement; `Paused → Default` restores GPU indexing; arena shrinkage never causes permanent WebGPU→CPU fallback; `ResilientRunner` performs zero input clones on the happy path; OCR batches multiple lines per `rec` call with identical decoded text; PDFium parses a multi-page PDF once; `OcrLane::release_now` drops refcount to 0; idle reranker unloads after 120 s; `component_routing()` reflects live runtime fallbacks for all 4 roles.
**Tests:**
- `measurement_record_matches_current_ort_driver_and_fingerprint` (`crates/seeky-core/src/provider.rs`)
- `paused_to_default_rebuilds_indexing_session_for_auto_gpu` (`crates/seeky-engine/tests/`)
- `unknown_power_state_permits_discrete_gpu_indexing_in_default_mode` (`crates/seeky-core/src/provider.rs`)
- `arena_shrinkage_run_error_disables_shrink_and_keeps_primary_provider` (`crates/seeky-infer/src/session.rs`)
- `resilient_runner_avoids_input_clone_on_primary_success` (`crates/seeky-infer/src/provider/router.rs`)
- `lazy_indexing_rebuild_honors_battery_accelerator_policy` (`crates/seeky-infer/src/embedder.rs`)
- `ocr_rec_batches_lines_by_width_bucket_with_parity` (`crates/seeky-infer/src/ocr_detrec/mod.rs`)
- `pdfium_rasterizer_opens_document_once_for_multiple_pages` (`crates/seeky-extract/src/ocr/pdfium.rs`)
- `ocr_lane_release_drops_last_engine_arc` (`crates/seeky-engine/src/indexing/ocr_lane.rs`)
- `idle_reranker_unloads_after_120s_inactivity` (`crates/seeky-engine/tests/rerank_pack.rs`)
- `component_routing_reports_live_fallback_for_reranker_and_ocr` (`crates/seeky-engine/src/engine.rs`)

### Wave 5 — Storage engine, DB size reclamation & Windows mmap GC

- [x] S5.1 Invalidate `flat_vector::snapshot_cache()` for the component directory before `sweep_unreferenced()` in `FlatInt8MmapWriter::commit_inner()` (`crates/seeky-store/src/flat_vector.rs`) and before `remove_dir_all()` in `generations::collect_garbage()` (`crates/seeky-store/src/generations.rs`).
- [x] S5.2 Replace full-rewrite compaction in `flat-int8-mmap` (`crates/seeky-store/src/flat_vector.rs`) with size-tiered compaction ($O(N \log N)$ bulk write amplification), reuse a pooled SQLite reader in `FlatInt8MmapApplier`, evict writers for collected instances, and wire manifest `probe_multiplier` / `probe_floor` instead of hardcoded constants.
- [x] S5.3 Fix DB space reclamation and storage reporting: fix `writer.rs::incremental_vacuum` (remove unconditional `1..budget` loop), trigger bounded incremental vacuum after `RemoveRoot` and `CollectGarbage`, and re-arm idle vacuum ticks (`scheduler.rs`) until `freelist_count == 0`; fix `StorageReport::total_bytes()` double-counting (`report.rs`) and `estimate_build_bytes` (`generations.rs`); remove pre-v11 backward-compatibility quarantine/backfill code (recreate incompatible pre-v11 stores cleanly including `index/` and `.clean-shutdown` without keeping `<data_dir>/quarantine/` copies, prune any existing `quarantine/` directory on open, and remove the legacy v9→v10 `cache_orphan_backfill` cursor); close the two `embedding_cache_orphans` leaks (`writer.rs`).

**Acceptance:** Windows GC deletes retired `flat-int8-mmap` generations even after searches cached their mmaps; 100-batch bulk indexing writes $< 3\times$ raw vector bytes instead of $O(N^2)$; removing a root reclaims freed pages from `seeky.db` within minutes of idle time instead of ~100 hours; `StorageReport::total_bytes()` matches actual on-disk bytes; no pre-v11 quarantine backups or legacy v9→v10 backfill code remain.
**Tests:**
- `collect_garbage_deletes_cached_mmap_generation_on_windows` (`crates/seeky-store/tests/flat_mmap.rs`)
- `flat_int8_mmap_tiered_compaction_bounds_write_amplification` (`crates/seeky-store/src/flat_vector.rs`)
- `flat_int8_mmap_honors_manifest_probe_config` (`crates/seeky-store/src/flat_vector.rs`)
- `incremental_vacuum_reclaims_freelist_without_redundant_statements` (`crates/seeky-store/tests/compact_storage.rs`)
- `remove_root_rearms_idle_vacuum_until_freelist_empty` (`crates/seeky-engine/src/indexing/scheduler.rs`)
- `storage_report_total_bytes_does_not_double_count_embedding_cache` (`crates/seeky-store/src/report.rs`)
- `pre_v11_store_recreates_cleanly_without_quarantine_or_stale_index_dir` (`crates/seeky-store/src/schema.rs`)
- `overwrite_vector_entry_and_aborted_cache_record_orphans` (`crates/seeky-store/tests/`)

### Wave 6 — First-run WebGPU download, Onboarding calibration step, Advanced Diagnostics refresh & hardware verification

- [x] S6.1 Hardware-conditional WebGPU inclusion in first-run provisioning (ADR-0073): update `crates/seeky-provision/src/provision.rs` and `crates/seeky-engine/src/engine.rs` (`plan_first_run`, `apply_first_run`) to include the platform-matching `ep/webgpu/*` pack when a supported GPU is detected, failing open to CPU-only if GPU probe is empty or WebGPU download fails; keep `state.backend` synchronized inside `set_provider_policy` and reload/release reranker+OCR consistently in `select_backend`.
- [x] S6.2 Fix Advanced Diagnostics live routing refresh (`apps/desktop/src/settings/controller.ts`, `SettingsView.tsx`): call `readDiagnostics()` after `setRerankingEnabled`, `setOcrEnabled`, `setPolicy`, `setUseGpuForBackgroundIndexing`, pack install/remove, and whenever **Advanced diagnostics** is expanded, so **Model & device routing** always shows current `ACTIVE`/`READY`/`DISABLED` status and live providers.
- [x] S6.3 Add the intermediate `calibrate` step to the onboarding modal (`apps/desktop/src/onboarding/onboarding.ts`, `Onboarding.tsx`, `apps/desktop/src/App.tsx`, `apps/desktop/src/i18n/locales/en.json`, `pt.json`, `App.css`): update step sequence to `welcome → search → download → calibrate → folder` (auto-omitted when no supported GPU / WebGPU pack is installed or valid measurements already exist); automatically start `benchmark_providers()` in `Auto` mode upon entering `calibrate` once `download.ready` is true, showing a progress indicator and an immediate **Skip (use CPU)** action at all times (ADR-0018/P1), then display the chosen per-role CPU/GPU summary (using the same pure `benchmarkRoutingLines` projection) and advance cleanly to `folder`.
- [ ] S6.4 Hardware benchmark & validation closeout (maintainer/workstation run, queued in `docs/plans/maintainer-queue.md` if no physical GPU/assets are available in-session): run `seeky-bench perf` (CPU vs WebGPU vs Auto, `--query-cache cold`, `--stage instant/hybrid/refined/reranked`), `seeky-bench ocr` (CPU vs WebGPU), real-corpus `S5.2` chunking + `int8`-only `Q5` bake-off, commit `docs/benchmarks/results/2026-12-06-search-auto-storage/report.md`, and complete manual desktop checks in both themes (light/dark) and both locales (`en`/`pt`).

**Acceptance:** On a supported-GPU machine, fresh onboarding downloads the WebGPU plugin alongside the default set, presents the `calibrate` step before `folder`, runs the speed test, saves `Auto` per-role selections, and shows live `ACTIVE`/`DISABLED` routing in **Advanced diagnostics** immediately when toggling Reranking, OCR, or Policy; on a CPU-only machine, onboarding skips WebGPU and `calibrate` cleanly. All hardware-free checks in `AGENTS.md` §5 pass (`cargo fmt`, `cargo clippy` with/without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, `npm run build/format:check/theme:check/i18n:check/test:unit`).
**Tests:**
- `first_run_plan_includes_webgpu_only_when_supported_gpu_present` (`crates/seeky-provision/src/provision.rs`)
- `first_run_apply_fails_open_to_cpu_when_webgpu_download_fails` (`crates/seeky-engine/tests/`)
- `set_provider_policy_keeps_status_backend_in_sync` (`crates/seeky-engine/src/engine.rs`)
- `settings_controller_refreshes_routing_on_rerank_ocr_policy_and_diagnostics_open` (`apps/desktop/tests/unit/`)
- `onboarding_inserts_calibrate_step_between_download_and_folder_when_gpu_unmeasured` (`apps/desktop/tests/unit/`)
- `onboarding_skips_calibrate_step_on_cpu_only_or_already_measured_host` (`apps/desktop/tests/unit/`)
- `onboarding_calibrate_step_is_skippable_and_displays_per_role_combo` (`apps/desktop/tests/unit/`)
- `npm run i18n:check` and `npm run theme:check`

## Affected files and modules

- **Docs / ADRs / Specs:**
  - `docs/adr/0073-first-run-webgpu-and-onboarding-calibration.md` (new), `docs/adr/README.md`
  - `docs/specs/SPEC-0002-engine-api.md`, `SPEC-0003-benchmark-and-eval-harness.md`, `SPEC-0005-model-manifest-and-ort-adapter.md`, `SPEC-0006-storage-and-index-abstractions.md`, `SPEC-0007-indexing-pipeline.md`, `SPEC-0009-ocr-and-visual-retrieval.md`, `SPEC-0010-retrieval-and-ranking-pipeline.md`, `SPEC-0012-execution-providers-and-npu.md`, `SPEC-0013-provisioning-and-distribution.md`, `SPEC-0014-desktop-experience.md`, `docs/specs/README.md`
  - `docs/benchmarks/results/2026-12-06-search-auto-storage/report.md` (Wave 6.4)
  - `CHANGELOG.md` (shared file — added on PR merge per AGENTS.md §4.6)
- **Tools (`seeky-bench`):**
  - `tools/seeky-bench/src/{engine.rs, perf.rs, perf/suites.rs, ocr.rs, lib.rs, environment.rs}`
- **Engine crates:**
  - `crates/seeky-core/src/{provider.rs, infer.rs, session.rs}`
  - `crates/seeky-infer/src/{session.rs, embedder.rs, reranker.rs, runtime.rs, benchmark.rs, provider/router.rs, provider/measurement.rs, ocr_detrec/mod.rs}`
  - `crates/seeky-extract/src/ocr/pdfium.rs`
  - `crates/seeky-store/src/{flat_vector.rs, generations.rs, writer.rs, db.rs, report.rs, schema.rs, lib.rs}`
  - `crates/seeky-search/src/{pipeline.rs, rerank.rs, retrieve/mod.rs}`
  - `crates/seeky-provision/src/provision.rs`
  - `crates/seeky-engine/src/{engine.rs, provider.rs, config_snapshot.rs, indexing/control.rs, indexing/lanes.rs, indexing/ocr_lane.rs, indexing/scheduler.rs}`
- **Desktop app:**
  - `apps/desktop/src-tauri/src/{sessions.rs, projections.rs, first_run.rs}`
  - `apps/desktop/src/search/{controller.ts, liveSubmit.ts, store.ts}`
  - `apps/desktop/src/settings/{controller.ts, diagnostics.ts, SettingsView.tsx}`
  - `apps/desktop/src/onboarding/{onboarding.ts, Onboarding.tsx}`
  - `apps/desktop/src/{App.tsx, App.css}`
  - `apps/desktop/src/i18n/locales/{en.json, pt.json}`

### Public contracts & compatibility (AGENTS.md §4.2)

- **`seeky-bench` CLI:** Additive flags only (`--stage reranked`, `--query-cache <cold|warm>`, `ocr --backend <cpu|webgpu|auto>`); existing invocations remain backward-compatible.
- **`EngineConfigSnapshot` (schema v2):** Additive `routing` array / per-role provider map; existing readers ignoring unknown fields remain compatible, and `smoke-rebaseline` / `config_hash` impact is declared in ADR-0073 / Wave 2.
- **`plan_first_run` / `apply_first_run`:** Existing `FirstRunPlanView` and `DefaultSetPlan` wire shapes stay unchanged — the WebGPU asset already uses the existing `"execution-provider"` asset class (`apps/desktop/src/provisioning/first-run.ts:64`). Existing installs that already completed first-run are untouched (Settings keeps its existing WebGPU pack install/remove row).
- **`CrossEncoderReranker` and `OcrEngine` traits (`seeky-core`):** Additive default method `fn active_provider(&self) -> ProviderKind` (defaulting to `self.descriptor().provider`) preserves source compatibility for test fakes.
- **Persisted settings & `measurements.json`:** Existing `measurements.json` files continue loading (`MeasurementKey` already stores `ort_version`, `device_fingerprint`, `driver_version`); only lookup matching tightens so stale pre-upgrade records no longer shadow fresh ones. No SQLite schema version bump is required (remains v11).
- **Onboarding local preference (`seeky.onboarding.v1`):** Existing users with `"done"` are never re-prompted; they can still run **Test speed (CPU vs GPU)** from Settings.

## Risks and rollback

| Risk | How it surfaces | Mitigation & rollback |
|---|---|---|
| Including WebGPU in first-run fails on broken drivers/offline Linux Vulkan | First-run download or `benchmark_providers` fails during onboarding | Fail-open in `apply_first_run` (WebGPU failure logs a typed refusal and does not fail CPU install); `calibrate` step catches errors cleanly, shows CPU fallback, and lets the user continue to `folder`. Rollback: revert `S6.1` filter line in `provision.rs`. |
| Tier-2 `Refined` handoff cache serves stale hits after index write | Search results miss newly committed file | Key handoff cache by `(generation_id, store_change_seq, sha256(query, filters, limit, ranking_hash))`; any write or generation promotion invalidates it immediately. Rollback: disable handoff lookup (falls back to full pass, keeping fixed UI timer). |
| Width-bucketed OCR `rec` batching changes CER on wide/short lines | OCR parity/CER test fails | Enforce max aspect-ratio spread per bucket (e.g., $\le 2\times$ width ratio within a batch) and verify line-by-line output parity against batch-1 on synthetic + real pages before enabling. Rollback: set `OCR_REC_MAX_BATCH = 1`. |
| Uncapped WebGPU indexing batch size raises peak VRAM / RSS | OOM or `memory_pressure` pause during indexing | Honor governor `indexing_batch_scale()` and dynamic host-RAM ceiling; cap WebGPU micro-batch at 128 passages / 32,768 tokens (ADR-0056). Rollback: restore constant cap in `embedder.rs`. |
| Tiered `flat-int8-mmap` compaction leaves slightly more segments open | Slightly higher Pass-1 scan latency | Bound max active segments at 32 and compact down to 1 segment on idle / generation promotion. Rollback: revert compaction policy in `flat_vector.rs`. |
| Removing pre-v11 quarantine deletes an old local dev DB on open | Pre-v11 DB is wiped and re-indexed at v11 | Pre-release software with no pre-v11 production users (D4); SQLite index is fully rebuildable from user files, and v11 stores are untouched. |

## Open questions

None — all open questions were resolved by the maintainer on 2026-12-06 (see Decisions D3–D5).

## Decisions

### D5 — Minimize PRs by grouping waves on the plan branch (2026-12-06)

- By: maintainer
- Options: (A) One PR per wave (6 PRs); (B) Minimize PR count by grouping waves into one consolidated PR (or at most two) on `plan/2026-12-06-performance-auto-storage-and-bench-hardening`.
- Chosen: **(B)**, because CI turnaround is long; land all waves as clean, logical per-step commits on `plan/2026-12-06-performance-auto-storage-and-bench-hardening` and open a single grouped PR (or at most two if an intermediate merge point is needed).
- Revert: Cherry-pick or split commits into smaller PRs if review requires it.

### D4 — Remove pre-v11 backward compatibility, quarantine retention, and legacy v9→v10 backfill (2026-12-06)

- By: maintainer
- Options: (A) Keep `<data_dir>/quarantine/` with 7-day auto-pruning and Settings cleanup; (B) Remove pre-v11 backward-compatibility quarantine retention and legacy v9→v10 backfill code entirely.
- Chosen: **(B)**, because no pre-v11 production installs exist; recreating incompatible pre-v11 stores cleanly (removing `seeky.db*`, `index/`, `.clean-shutdown`, and any leftover `quarantine/` directory) eliminates dead disk bloat and simplifies `seeky-store`.
- Revert: Restore `schema::quarantine_database` from git history if pre-v11 preservation is ever needed.

### D3 — Onboarding `calibrate` step auto-starts once download completes, with immediate Skip (2026-12-06)

- By: maintainer
- Options: (A) Auto-start `benchmark_providers()` on entering `calibrate` (gated on `download.ready`) with an immediate **Skip (use CPU)** button; (B) Require a manual click to start calibration.
- Chosen: **(A)**, so first-run hardware selection in `Auto` is automatic and frictionless once assets finish downloading, while preserving ADR-0018 and P1 via instant Skip/Back/Close.
- Revert: Guard the `useEffect` auto-start in `Onboarding.tsx` behind a manual button click.

### D1 — Fix `seeky-bench` before implementing search/provider/storage optimizations (2026-12-06)

- By: antigravity
- Options: (A) Fix production bugs first and benchmark later; (B) Fix `seeky-bench` in Wave 2 right after ADR/spec wave so every optimization in Waves 3–6 is measured cleanly.
- Chosen: **(B)**, because `AGENTS.md` §1 (P4, P7) and §7 forbid performance claims without trustworthy benchmarks, and today's `seeky-bench` cannot measure `--stage reranked`, uncached query embedding (`<= 256` queries), OCR on WebGPU, or hybrid `Auto` routing.
- Revert: Reorder Waves 2–5 in this plan before approval if urgent hotfixes are preferred ahead of bench fixes.

### D2 — Solve "Auto never measures on first use" via onboarding WebGPU download + `calibrate` step rather than silent background probing (2026-12-06)

- By: maintainer direction (2026-12-06)
- Options: (A) Silent background auto-benchmark on first query/indexing; (B) Download hardware-conditional WebGPU pack during first-run setup and add an intermediate `calibrate` step in the onboarding modal before `folder`.
- Chosen: **(B)**, per maintainer direction; preserves P1 (CPU-first, GPU optional/fail-open) and ADR-0018 (non-blocking tour, skippable at any step) while ensuring `Auto` runs on real hardware measurements before initial bulk indexing begins. Requires `ADR-0073` amending `ADR-0053` decisions 1, 8, and 9.
- Revert: Supersede `ADR-0073` and remove the `calibrate` step / WebGPU first-run filter.

### D6 — Amend ADR-0016 decision 3 and ADR-0025 item 5 rather than claim they are untouched (2026-12-06)

- By: llm:mistral-large-4
- Trigger: the delegated review of `ADR-0073` (ADR-0029) found that a first-run WebGPU download contradicts ADR-0016 decision 3 ("no GPU runtime is downloaded by default") and ADR-0025 item 5 ("no GPU runtime is downloaded without the user's explicit choice"), and that ADR-0057 decision 1's "opt-in exactly as ADR-0053 decisions 3, 7, and 8 describe" no longer holds.
- Options: (A) leave those records untouched and claim the first-run plan is still opt-in (false, and AGENTS.md §3 forbids silently picking one); (B) amend them in `ADR-0073` for this one asset, and make the consent explicit in the download step's itemized plan.
- Chosen: **(B)**. `ADR-0073` decision 3 records the narrow amendment: a GPU runtime may be planned by default only on a capable host, only for the pinned MIT WebGPU provider, and only when the download step itemizes the pack and its bytes before the user starts it. ADR-0016's, ADR-0025's, and ADR-0057's status lines and index rows point at `ADR-0073`; no accepted decision text inside them was rewritten.
- Also settled by the same review, recorded in `ADR-0073`: the true pack sizes (Windows 43.9 MB, Linux 17.7 MB), that the gating token comes from the platform probe and not from a manifest `hardware` block, that only provider `webgpu` is planned, that **Skip** discards the records the calibration run wrote so the label is literal, and that the calibration summary stays capability-level (vision §5.2).
- Revert: supersede `ADR-0073` and restore the unconditional `ExecutionProvider` filter in `Provisioner::plan`.

## Log

- 2026-12-06 — antigravity — draft plan written from full codebase audit (provider routing/`Auto`, storage/DB size, search/live-search/memory pipeline, Advanced Diagnostics refresh bug, `seeky-bench` blind spots) and maintainer direction for onboarding WebGPU download + `calibrate` step.
- 2026-12-06 — antigravity — recorded maintainer decisions D3 (auto-start `calibrate` once `download.ready` with immediate Skip), D4 (remove pre-v11 backward-compatibility quarantine/backfill code), and D5 (group waves into minimal PRs); cleared Open questions.
- 2026-12-06 — maintainer — plan approved; ready to start Wave 1 (`S1.1`).
- 2026-12-06 — llm:mistral-large-4 — `S1.1` done: `ADR-0073` written and indexed (amends ADR-0053 decisions 1, 8, 9; P1, D1, D2, ADR-0061 unchanged), ADR-0053's status line and the ADR index point at it. Waves 2–6 are being worked on parallel per-wave branches from `main` and land here wave by wave; this branch is the only writer of `plan.md` and `CHANGELOG.md` (AGENTS.md §4.6).
- 2026-12-06 — llm:mistral-large-4 — delegated review of `ADR-0073` (ADR-0029) returned six blocking findings; all six fixed and the amendments widened to ADR-0016 decision 3, ADR-0025 item 5, and ADR-0057 decision 1 (decision D6). `S6.1` provisioning half narrowed to provider `webgpu`.
- 2026-12-06 — llm:mistral-large-4 — `S1.2` done and merged: 41 new requirements across the ten specs, each `Open` until its wave lands, with all 39 test names of Waves 2–6 placed exactly once (`spec_tests.py --check` and `plan_status.py --check` green). SPEC-0012-R9 was amended in place for `PowerState::Unknown`; SPEC-0006-R53 supersedes `older_known_schema_is_quarantined_at_open`, so Wave 5 must update R3's cell with the rename.
- 2026-12-06 — llm:mistral-large-4 — `S2.1`–`S2.3` done and merged from `plan/2026-12-06-perf-bench`; SPEC-0003-R35, R36, R38, R39 flipped to `Implemented` (R37 waits for the `hydrate` stage landing with Wave 3, and SPEC-0009-R37 for the OCR det/rec durations asked of the infer lane). Added the `perf_query_cache_mode_defaults_to_warm` unit test the spec named.
- 2026-12-06 — llm:mistral-large-4 — Waves 4 and 5 merged (`plan/2026-12-06-perf-infer`, `plan/2026-12-06-perf-store`) while Wave 3 runs, so the merge order is 1, 2, 4, 5, then 3; each wave is verified green before its rows flip. Added the two spec-named tests the lanes left out and wired the new `OcrStageTimings` into `seeky-bench ocr`. Wave 5 recorded that the bundled SQLite releases exactly one page per `incremental_vacuum` statement, which is why the single-statement-plus-freelist-check shape stays.
- 2026-12-06 — llm:mistral-large-4 — `S4.4`, `S6.1` and `S6.3` done and merged from `plan/2026-12-06-perf-engine`: the OCR lane reloads through its factory, the OCR pass reads the dynamic ceiling, the idle reranker is evicted after 120 s, `component_routing()` reports the provider actually serving, `first_run_profile` reports the WebGPU vendor and `apply_first_run` fails open with a typed refusal, `set_provider_policy` reports the effective backend, and the diagnostics payload carries `measured_for_current_fingerprint` for the calibrate step. Added the `webgpu_failure_is_a_typed_refusal_and_keeps_the_cpu_set` unit test that SPEC-0013-R47 names. `main` was merged in (ADR-0074, the audit report, and a live-search draft fix); 503 frontend tests pass.
- 2026-12-06 — llm:mistral-large-4 — handoff at 19/20. `AGENTS.md` §5 verified on the merged tree: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and the same with `--features hw-tests` (0 diagnostics), `cargo test --workspace` (132 suites, 2,267 passed, 0 failed, 16 ignored), `cargo deny check` (advisories, bans, licenses, sources ok), `spec_tests.py --check`, `plan_status.py --check`, the two tool unit-test suites, and `npm run format:check`/`i18n:check`/`theme:check`/`test:unit` (503 passed)/`build`. Only `S6.4` remains, queued with its three blockers; the spec headers and index were reconciled to `Implemented` in the same pass.
