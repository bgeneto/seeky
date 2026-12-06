# PR #186 Post-Merge Fixes — Batch 1 (`seeky-bench` Release Unblock & Critical Runtime Regressions)

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-pr186-lote1-bench-and-runtime-fixes`
- **Records:** none (bug-fix plan restoring compliance with existing `SPEC-0003`, `SPEC-0006`, `SPEC-0007`, `SPEC-0009`, `SPEC-0012`, `ADR-0056`, and `ADR-0073`)

## Current state

- **Next:** none (all 7/7 steps complete; ready for PR review and merge into `main`).
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - This plan implements **Batch 1 (Lote 1)** of [`docs/audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md`](../../audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md): findings `C1`, `C2`, `A1`, `A2`, `A7`, `A8`, `A9`, `A10`, `A11`.
  - Batches 2 (Onboarding/Diagnostics/ADR-0073) and 3 (Search handoff/snippets/TOCTOU/quarantine) are intentionally deferred to follow-up plans so this branch stays focused, fast to review, and unblocks `S6.4` hardware benchmarking first.
  - Keep all commits atomic (`Plan:` + `Step:` trailers) and run the full `AGENTS.md` §5 suite before opening the PR.

## Context and goal

The post-merge audit of PR #186 (`b04b8c9`) in [`docs/audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md`](../../audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md) identified nine critical/high defects in release benchmarking and core runtime behavior that block truthful hardware closeout (`S6.4`) and introduce severe regressions in production:

1. **`seeky-bench` broken in `--release` (`C1`, `C2`, `A1`, `A2`):**
   - `C1`: `BenchInputs::register_ocr_pack()` (`tools/seeky-bench/src/engine.rs:166-175`) calls `engine.load_installed_ocr()` without passing `SEEKY_OCR_DIR`; all engine OCR resolution paths rely on `seeky_infer::dev_ocr_dir_override()`, which returns `None` under `cfg!(not(debug_assertions))` (`crates/seeky-infer/src/ocr_detrec/mod.rs:546-555`). In release builds, `measured_auto` never benchmarks OCR, `config_snapshot` emits `ocr: null`, and `seeky-bench perf` always warns `"no OCR pack is installed"`.
   - `C2`: `Engine::set_reranker_pack_for_test` (`crates/seeky-engine/src/engine.rs:5021-5032`) loads the model into `self.inner.reranker` but never writes `dir` into `self.inner.rerank_dir`. In release builds, `benchmark_providers()` sees `rerank_dir == None` (skipping reranker measurement in `measured_auto`), `component_routing()` reports `reranking: null`, and idle-evicted rerankers cannot reload.
   - `A1`: `Engine::clear_query_cache()` (`crates/seeky-engine/src/engine.rs:4919-4923`) only clears `query_cache`, leaving `rerank_cache` (1,024-entry LRU) warm across `--stage reranked --query-cache cold` repetitions and measuring ~0 ms cache hits.
   - `A2`: `seeky-bench ocr --backend auto` (`tools/seeky-bench/src/ocr.rs:113-119`, `crates/seeky-engine/src/indexing/ocr_benchmark.rs:24-49`) passes `ProviderPolicy::Auto` directly to `seeky-infer::ModelRegistry::load_ocr_engine`, where `provider_candidates(ProviderPolicy::Auto)` always returns `[ProviderKind::Cpu]`.

2. **Severe runtime, memory-relief, OS-handle, and storage regressions (`A7`, `A8`, `A9`, `A10`, `A11`):**
   - `A7`: `OrtTextEmbedder::recommended_indexing_batch()` (`crates/seeky-infer/src/embedder.rs:581-606`) clamps its WebGPU recommendation by mutable `self.caps`, which `apply_governor_hint()` (`embedder.rs:736-740`) overwrites after applying pressure scaling — creating an irreversible downward ratchet that collapses WebGPU indexing to `(1 passage, 512 tokens)` and also caps fresh WebGPU sessions at the default `(32, 8192)`.
   - `A8`: `PdfiumRasterizer` (`crates/seeky-extract/src/ocr/pdfium.rs:26-97`) caches `PdfDocument<'static>` in `thread_local! static OPEN_DOCUMENT` with no `Drop`, leaking an open OS file handle on Windows after OCR finishes (blocking user delete/rename) and serving stale PDFs if the file is replaced at the same path.
   - `A9`: `OcrLane::release_if_idle()` and `release_on_pressure()` (`crates/seeky-engine/src/indexing/ocr_lane.rs:252-268`) only call `self.drop_installed()` when `self.pass.release_*()` returns `true` (`Loaded -> Unloaded`). After startup install with no OCR jobs, or after mid-pass pressure unload inside `OcrPass::run_trusting` (`ocr.rs:774`), `OcrEngineSlot` is already `Unloaded`, so `self.installed` is never dropped and 0 bytes are freed.
   - `A10`: `scheduler::vacuum_due()` (`crates/seeky-engine/src/indexing/scheduler.rs:2037-2042`) short-circuits `vacuum_interval_ms` (30 s) whenever `state.retry == true`, running `IncrementalVacuum { pages: 1_024 }` + `freelist_pages()` at **20 Hz** (every 50 ms) whenever freelist pages remain.
   - `A11`: `generations::begin_generation()` (`crates/seeky-store/src/generations.rs:521-525`) writes `MANIFEST.json` with hardcoded `ProbeConfig::DEFAULT = (4, 64)` before `FlatInt8MmapApplier` calls `open_with_probe` (which ignores `probe` when a manifest already exists, `flat_vector.rs:1154-1161`), and `FlatInt8MmapApplier::rebuild()` (`flat_vector.rs:1955`) also calls `open()` instead of `open_with_probe()`.

**Goal:** Fix all nine `Batch 1` defects with regression tests that fail before the fix and pass after it, unblocking truthful `--release` benchmarking (`S6.4`) and eliminating the active runtime/OS/memory regressions on `main`.

## Scope and non-scope

- **In scope:**
  - `C1`, `C2`, `A1`, `A2` (`seeky-bench` release OCR/reranker pack registration, cold `rerank_cache` eviction, `ocr --backend auto` routing).
  - `A7` (`OrtTextEmbedder::recommended_indexing_batch()` ratchet fix).
  - `A8` (`PdfiumRasterizer` deterministic `Drop` handle release).
  - `A9` (`OcrLane::release_if_idle` / `release_on_pressure` dropping `self.installed` when slot is already `Unloaded`).
  - `A10` (`scheduler::vacuum_due` / `vacuum_tick` 20 Hz busy-loop fix + zero-progress guard).
  - `A11` (`flat-int8-mmap` `probe_multiplier` / `probe_floor` wired through `begin_generation` and `rebuild`).
- **Not in scope:**
  - Batch 2 (Onboarding `calibrate` navigation bug `C3`, `Skip` discard `C4`, `download` itemization `C5`, `mergeProviderDiagnostics` `A13`, `set_provider_policy`/`select_backend` `A14`, diagnostics races `M13`/`M14`) — separate follow-up plan.
  - Batch 3 (Search handoff privacy/key `A3`/`A4`, snippet reuse `max_results` `A5`, live-search trailing space `A6`, reranker budget sort/EWMA `M3`, `Promote`+`CollectGarbage` race `A12`, `snapshot_cache` TOCTOU `M10`, `quarantine/` cleanup `M12`) — separate follow-up plan.
  - Running physical GPU hardware benchmarks (`S6.4` remains in `maintainer-queue.md`, unblocked once this plan merges).

## Approach and rejected alternatives

1. **Release pack overrides (`C1`, `C2`):**
   - **Design:** Change `Inner.rerank_dir` to `RwLock<Option<PathBuf>>` and add `Inner.ocr_dir: RwLock<Option<PathBuf>>`. `Engine::set_reranker_pack_for_test` updates `Inner.rerank_dir` before installing/clearing the reranker. Add `#[doc(hidden)] pub fn set_ocr_pack_for_test(&self, dir: Option<PathBuf>) -> Result<bool>` that records `Inner.ocr_dir` and calls `load_installed_ocr_inner(true)` (or clears the OCR lane when `None`). Update `installed_ocr_dir`, `build_installed_ocr_engine`, and `benchmark_providers` to read `Inner.ocr_dir` before falling back to `dev_ocr_dir_override()` / `InstalledAssets`. Wire `BenchInputs::register_ocr_pack()` to pass `dev_path("SEEKY_OCR_DIR")`.
   - **Rejected alternative — enabling `SEEKY_OCR_DIR` in release builds globally:** Violates `SPEC-0013-R22` (shipped release builds must never honor dev env-var path overrides; only `seeky-bench` explicitly passes paths through hidden `*_for_test` hooks).

2. **Cold rerank cache (`A1`) & `ocr --backend auto` (`A2`):**
   - **Design:** Add `#[doc(hidden)] pub fn clear_rerank_cache_for_test(&self)` (or clear `rerank_cache` in `EngineTarget::evict_query_cache` alongside `clear_query_cache`) so `--query-cache cold` resets both embedding and cross-encoder score caches without altering production `clear_query_cache` semantics. For `seeky-bench ocr --backend auto`, resolve `ProviderPolicy::Auto` through `seeky-engine`'s `MeasurementTable` (loaded from `--data-dir` if provided, or running `benchmark_ocr_providers` against the target OCR pack when unmeasured) to obtain an explicit `ProviderPolicy::Explicit(WebGpu | Cpu)` before calling `load_ocr`.
   - **Rejected alternative — making `seeky-infer::provider_candidates(Auto)` try WebGPU unconditionally:** Violates ADR-0053 / SPEC-0012 (`Auto` must only promote WebGPU on measured evidence, never optimistically).

3. **WebGPU batch ceiling (`A7`):**
   - **Design:** Remove the `self.caps` clamp from `OrtTextEmbedder::recommended_indexing_batch()` so it returns the static hardware/shape capability ceiling `(max_passages, ACCELERATOR_WINDOW_TOKENS)`. `FileLaneExecutor::sync_embedder_hint` already applies governor `indexing_batch_scale()` and `crawl_mode` on top of the recommendation and writes the effective limit into `self.caps` via `apply_governor_hint`.
   - **Rejected alternative — storing a second `base_caps` field:** Unnecessary state; `shape_mode` + `ACCELERATOR_WINDOW_PASSAGES` / `ACCELERATOR_WINDOW_TOKENS` already define the immutable capability ceiling.

4. **PDFium handle release (`A8`):**
   - **Design:** Implement `Drop` on `PdfiumRasterizer` to clear `OPEN_DOCUMENT` when the thread-local slot currently holds `&self.pdf` (preserving single-open reuse across all pages of one file while guaranteeing deterministic handle closure the moment `PdfiumRasterizer` drops).
   - **Rejected alternative — adding `mtime` check without `Drop`:** Still leaks the OS file handle on Windows indefinitely after OCR completes, blocking user deletion/rename.

5. **`OcrLane` release (`A9`):**
   - **Design:** Extend `OcrPass::release_if_idle()` / `release_on_pressure()` (or check idle/pressure condition in `OcrLane`) so `OcrLane` drops `self.installed` whenever the idle timeout elapsed or pressure is active — even if `OcrEngineSlot` was already `Unloaded`. Also track `last_used_ms` on `install()` so an installed-but-unused engine becomes eligible for idle eviction after `session_idle_seconds`.
   - **Rejected alternative — removing `self.installed` completely:** `OcrLane` needs a reference to serve `active_provider()` and `active_identity()` while loaded; dropping it cleanly on idle/pressure while keeping the factory is minimal and already tested for `release_now()`.

6. **Scheduler idle vacuum (`A10`):**
   - **Design:** Change `vacuum_due(state, now_ms, interval_ms)` to require `elapsed >= interval_ms` whenever `state.retry` is `true` (and use the normal cadence when `false`), and clear `state.retry = false` if `remaining == 0 || remaining >= before` so un-reclaimable freelist pages never spin the scheduler.
   - **Rejected alternative — removing `state.retry`:** Keeping `state.retry` at `vacuum_interval_ms` (30 s) preserves S5.3's goal of reclaiming a removed root in minutes without busy-looping at 20 Hz.

7. **Manifest `probe_multiplier` / `probe_floor` (`A11`):**
   - **Design:** Extract `ProbeConfig` from `choice.backend.config` in `generations::begin_generation()` and `FlatInt8MmapApplier::rebuild()`, calling `FlatInt8MmapWriter::open_with_probe`. When `open_with_probe` opens an existing manifest whose `probe_multiplier`/`probe_floor` differ from the requested `ProbeConfig`, update the manifest values on the next commit (or immediately on open if clean).
   - **Rejected alternative — ignoring `MANIFEST.json` probe fields at query time:** Violates `SPEC-0006` self-describing manifest contract where `FlatInt8MmapIndex::open` reads probe parameters from `MANIFEST.json`.

## Waves

### Wave 1 — Unblock `seeky-bench` in `--release` (`C1`, `C2`, `A1`, `A2`)

- [x] S1.1 Persist `Inner.rerank_dir` in `Engine::set_reranker_pack_for_test` and add `Engine::set_ocr_pack_for_test` (backed by `Inner.ocr_dir`), wired through `installed_ocr_dir`, `build_installed_ocr_engine`, `benchmark_providers`, and `tools/seeky-bench/src/engine.rs` (`BenchInputs::register_ocr_pack`).
- [x] S1.2 Clear `Engine.rerank_cache` in `--query-cache cold` (`Engine::clear_rerank_cache_for_test` + `tools/seeky-bench/src/perf.rs`), and resolve `seeky-bench ocr --backend auto` through `seeky-engine` measurements/benchmarking (`tools/seeky-bench/src/ocr.rs`, `crates/seeky-engine/src/indexing/ocr_benchmark.rs`).

**Acceptance:** Even without `cfg!(debug_assertions)` (`--release`), `EngineAdapter` registers both `SEEKY_RERANK_DIR` and `SEEKY_OCR_DIR` so `benchmark_providers()` sees both packs, `config_snapshot()` reports non-null providers for `reranking` and `ocr`, `--query-cache cold` evicts `rerank_cache` before every execution, and `seeky-bench ocr --backend auto` resolves via `MeasurementTable` instead of hardcoding CPU.
**Tests:**
- `set_reranker_pack_for_test_populates_rerank_dir_for_routing_and_benchmark` (`crates/seeky-engine/src/engine.rs`)
- `set_ocr_pack_for_test_registers_ocr_dir_without_debug_env_override` (`crates/seeky-engine/src/engine.rs`)
- `perf_cold_query_cache_evicts_rerank_cache_between_runs` (`tools/seeky-bench/src/perf/suites.rs`)
- `ocr_backend_auto_resolves_provider_from_measurements` (`tools/seeky-bench/src/ocr.rs`)

### Wave 2 — Fix critical runtime, memory-relief, OS-handle & storage regressions (`A7`, `A8`, `A9`, `A10`, `A11`)

- [x] S2.1 Remove mutable `self.caps` clamping from `OrtTextEmbedder::recommended_indexing_batch()` (`crates/seeky-infer/src/embedder.rs`) so WebGPU indexing batches stay at the static capability ceiling and recover after memory pressure / `crawl_mode`.
- [x] S2.2 Implement `Drop` on `PdfiumRasterizer` (`crates/seeky-extract/src/ocr/pdfium.rs`) to evict `self.pdf` from thread-local `OPEN_DOCUMENT`, releasing the OS file handle as soon as the file's rasterizer drops.
- [x] S2.3 Fix `OcrLane::release_if_idle()` and `OcrLane::release_on_pressure()` (`crates/seeky-engine/src/indexing/ocr_lane.rs`, `ocr.rs`) to drop `self.installed` whenever the idle/pressure condition holds even when `OcrEngineSlot` is already `Unloaded`.
- [x] S2.4 Fix `scheduler::vacuum_due()` and `vacuum_tick()` (`crates/seeky-engine/src/indexing/scheduler.rs`) so `state.retry` respects `vacuum_interval_ms` and clears `retry` when a tick makes zero progress.
- [x] S2.5 Wire `ProbeConfig` from `choice.backend.config` through `generations::begin_generation()` (`crates/seeky-store/src/generations.rs`) and `FlatInt8MmapApplier::rebuild()` (`crates/seeky-store/src/flat_vector.rs`), ensuring `flat-int8-mmap` honors configured `probe_multiplier` and `probe_floor` end-to-end.

**Acceptance:** WebGPU `recommended_indexing_batch()` does not shrink monotonically after repeated `apply_governor_hint()` calls and recovers when pressure clears; dropping `PdfiumRasterizer` clears the thread-local document slot so the PDF can be deleted/replaced immediately on Windows; `OcrLane::release_if_idle()` and `release_on_pressure()` drop the last `Arc<dyn OcrEngine>` even if `OcrEngineSlot` was already `Unloaded`; `vacuum_due()` never fires faster than `vacuum_interval_ms` and stops retrying on zero progress; `Store::ensure_text_generation` with custom `probe_multiplier`/`probe_floor` persists those values into `MANIFEST.json` and preserves them across `rebuild()`.
**Tests:**
- `recommended_indexing_batch_does_not_ratchet_down_under_repeated_pressure_hints` (`crates/seeky-infer/src/embedder.rs`)
- `pdfium_rasterizer_drop_releases_thread_local_document_slot` (`crates/seeky-extract/src/ocr/pdfium.rs`)
- `ocr_lane_release_if_idle_and_on_pressure_drop_installed_when_slot_unloaded` (`crates/seeky-engine/src/indexing/ocr_lane.rs`)
- `vacuum_due_respects_interval_while_retrying_and_stops_on_zero_progress` (`crates/seeky-engine/src/indexing/scheduler.rs`)
- `store_begin_generation_and_rebuild_preserve_configured_probe_width` (`crates/seeky-store/tests/flat_mmap.rs`)

## Affected files and modules

- **Tools (`seeky-bench`):**
  - `tools/seeky-bench/src/engine.rs`
  - `tools/seeky-bench/src/perf.rs`
  - `tools/seeky-bench/src/perf/suites.rs`
  - `tools/seeky-bench/src/ocr.rs`
- **Engine & core crates:**
  - `crates/seeky-engine/src/engine.rs`
  - `crates/seeky-engine/src/indexing/ocr_benchmark.rs`
  - `crates/seeky-engine/src/indexing/ocr_lane.rs`
  - `crates/seeky-engine/src/indexing/ocr.rs`
  - `crates/seeky-engine/src/indexing/scheduler.rs`
  - `crates/seeky-infer/src/embedder.rs`
  - `crates/seeky-extract/src/ocr/pdfium.rs`
  - `crates/seeky-store/src/generations.rs`
  - `crates/seeky-store/src/flat_vector.rs`
  - `crates/seeky-store/tests/flat_mmap.rs`
- **Public contracts (`AGENTS.md` §4.2):**
  - Only `#[doc(hidden)]` test/bench hooks (`set_ocr_pack_for_test`, `clear_rerank_cache_for_test`) are added to `Engine`; no Tauri command, wire type, SQLite schema, or persisted format changes.

## Risks and rollback

| Risk | How it surfaces | Mitigation & rollback |
|---|---|---|
| Removing `self.caps` clamp raises WebGPU peak VRAM during bulk indexing | Memory-pressure pause triggers earlier on low-VRAM GPUs | `FileLaneExecutor::sync_embedder_hint` still scales by `governor.indexing_batch_scale()` and caps at `ACCELERATOR_WINDOW_PASSAGES` (128) / `ACCELERATOR_WINDOW_TOKENS` (32,768) per ADR-0056. Rollback: revert `S2.1`. |
| `PdfiumRasterizer::drop` clears slot while another nested rasterizer exists for the same path on the same thread | Extra PDF reopen (safe, never UB) | `OcrLane` creates one `PdfiumRasterizer` per file sequentially; `Rc<PdfDocument>` guarantees any live reference stays valid. Rollback: revert `S2.2`. |
| `vacuum_tick` stops retrying when freelist is transiently pinned by a long-running read | Freelist stays non-empty until next normal interval | Clearing `retry` only stops the fast 30 s cadence; the regular idle vacuum interval still checks again later. Rollback: revert `S2.4`. |

## Open questions

None.

## Decisions

None yet.

## Log

- 2026-12-06 — antigravity — draft plan written from Batch 1 (Lote 1) of [`docs/audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md`](../../audits/2026-12-06-audit-pr186-performance-auto-storage-bench.md) covering `C1`, `C2`, `A1`, `A2`, `A7`, `A8`, `A9`, `A10`, `A11`.
- 2026-12-06 — maintainer — plan approved; started by antigravity on `plan/2026-12-06-pr186-lote1-bench-and-runtime-fixes`.
- 2026-12-06 — antigravity — `S1.1` & `S1.2` done: release `seeky-bench` registers `SEEKY_RERANK_DIR` + `SEEKY_OCR_DIR` into `Inner.rerank_dir`/`Inner.ocr_dir`, `--query-cache cold` evicts `rerank_cache`, and `ocr --backend auto` resolves via `MeasurementTable`.
- 2026-12-06 — antigravity — `S2.1` done: removed mutable `self.caps` clamp from `OrtTextEmbedder::recommended_indexing_batch()`, eliminating the WebGPU downward batch ratchet.
- 2026-12-06 — antigravity — `S2.2` done: implemented `Drop` on `PdfiumRasterizer` to evict the thread-local `OPEN_DOCUMENT` handle when the rasterizer finishes.
- 2026-12-06 — antigravity — `S2.3` done: `OcrLane::release_if_idle()` and `release_on_pressure()` now drop `self.installed` whenever idle/pressure holds, even if `OcrEngineSlot` is already `Unloaded`.
- 2026-12-06 — antigravity — `S2.4` done: `vacuum_due()` now enforces `vacuum_interval_ms` while retrying and `vacuum_tick()` clears `retry` on zero progress, eliminating the 20 Hz busy-loop.
- 2026-12-06 — antigravity — `S2.5` done and plan closed (`7/7`): `ProbeConfig` wired end-to-end through `begin_generation()` and `rebuild()`. Full `AGENTS.md` §5 suite green (`cargo fmt --check`, `cargo clippy` with/without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, and Python tool suites).
