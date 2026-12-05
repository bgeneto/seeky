# Memory footprint reduction, escalating pressure relief, and guaranteed indexing liveness

- **Status:** draft
- **Owner:** unassigned
- **Approved:**
- **Updated:** 2026-12-05
- **Branch:** `plan/2026-12-05-memory-footprint-and-pressure-liveness`
- **Records:** new ADR-0071 (supersedes ADR-0064 decisions 2, 3, and 5; preserves R3 at 1.75 GB, no-override rule, and full-speed non-bypass); SPEC-0001 §5.3 (`unsafe` audit for OS working-set/heap trim); SPEC-0005-R31 (shared `PrepackedWeights` and per-run ORT arena shrinkage); SPEC-0007-R50 amendment and new SPEC-0007-R53 (3-stage escalating relief and bounded-cooldown crawl-mode liveness guarantee); SPEC-0010-R48 note (lazy/pressure-releasable reranker); SPEC-0017 (`memory_pressure.*` redacted diagnostic events).

## Current state

- **Next:** Review and approve this draft plan (maintainer or delegated reviewer under ADR-0029), then begin S1.1 (write ADR-0071 and amend SPEC-0001, SPEC-0005, SPEC-0007, SPEC-0010, and SPEC-0017).
- **Work in progress:** none
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:** Branch `plan/2026-12-05-lexical-query-pruning-and-nfc` is currently active in parallel and modifies `crates/seeky-store/src/{reader.rs, writer.rs, lib.rs}` and `docs/specs/SPEC-0010-ranking-pipeline.md`. Sequence S2.3 and the shared spec/ADR index updates cleanly around that PR (rebase onto `main` after it merges) to avoid merge conflicts. Do **not** switch Windows memory sampling to `PrivateUsage`: live measurements on release build `b8d3986` proved `PrivateUsage` is ~3.38 GiB under WebGPU/D3D12 (more than 2× WorkingSet) due to Dawn/D3D12 virtual staging pools. Keep `WorkingSetSize` on Windows, reduce actual resident footprint, and enforce the bounded-cooldown crawl-mode liveness invariant so indexing can never deadlock.

## Context and goal

Field testing on release build `b8d3986` (after PR #180 / ADR-0064 and PR #182 merged) with a real ~5,440-file / 148,000-passage corpus on Windows x64 (64 GB RAM, discrete GPU with WebGPU EP active) reproduced a **permanent `paused: memory pressure` stall at 2.4% semantic coverage** (`3,679 / 148,088` passages). Redacted production logs (`seeky.2026-12-05.log`) and live process telemetry proved four compounding root causes:

1. **Excessive resident baseline before indexing even starts (~1.45–1.72 GiB WS; 4.54 GiB peak WS; 3.38 GiB private commit):**
   - `OrtTextEmbedder` (`crates/seeky-infer/src/runtime.rs:1142-1171`, `session.rs:213-267`) creates two independent ONNX Runtime sessions (`query` and `indexing`) for the 124 MB embedding model **without** sharing `ort::PrepackedWeights`, duplicating prepacked weights and arenas, alongside a 32.8 MB `tokenizer.json` (~100+ MB parsed Rust heap).
   - `activate_installed_reranker()` (`apps/desktop/src-tauri/src/lib.rs:543`, `crates/seeky-engine/src/engine.rs:3157`) eagerly loads the 153 MB cross-encoder (`hs-rerank-1`) plus a **second** 32.8 MB `tokenizer.json` (~300–450 MB total resident footprint) at startup and on provider-pack install even when zero searches have been issued, and never releases it on idle or memory pressure.
   - `OrtSessionRunner::run` (`crates/seeky-infer/src/session.rs:288-324`) never invokes ORT's per-run arena shrinkage (`memory.enable_memory_arena_shrinkage`), so CPU and WebGPU arenas grow monotonically to the peak batch high-water mark (`128` passages / `32,768` tokens window → `32` / `8,192` micro-batch).
   - SQLite readers set `PRAGMA mmap_size = 1 GiB` (`crates/seeky-store/src/reader.rs:74`) and `ReaderPool` retains idle connections indefinitely. On Windows, `ProcessMemory::used_bytes()` (`crates/seeky-engine/src/extraction.rs:436-452`) reads `K32GetProcessMemoryInfo().working_set_size`, which includes all resident file-backed mmap pages (`seeky.db` 246 MB + WAL 20 MB + vector mmap 22 MB) and un-trimmed freed heap pages that Windows never evicts while the host has abundant free RAM.

2. **ADR-0064 single-stage relief freed only 26 MiB under WebGPU:**
   - When the fast lane finished bulk extraction (`17:35:18`), `rss_mb` crossed the 1.75 GB ceiling (`1,723 MiB` vs `1,668.9 MiB` ceiling / `1,502.0 MiB` 90% recovery threshold).
   - `FileLaneExecutor::on_memory_pressure` (`crates/seeky-engine/src/indexing/lanes.rs:1323-1335`) dropped only the indexing session and OCR session.
   - Measured result: `rss_mb` fell from `1,723 MiB` to **`1,697 MiB`** (only 26 MiB freed) — still **195 MiB above** the `1,502 MiB` recovery threshold — and stayed pinned at `1,697 MiB` with `semantic_settled=0` for 5+ straight minutes until the user manually toggled Full Speed off (which triggered `rebuild_sessions_for_governor_mode`, dropping the entire embedder slot and immediately freeing **252 MiB** down to `1,445 MiB`).

3. **Absorbing deadlock state in the governor state machine:**
   - `Governor::observe_memory` (`crates/seeky-engine/src/indexing/governor.rs:347-398`) and `Scheduler::lane_loop` (`crates/seeky-engine/src/indexing/scheduler.rs:1791-1815`) have **only one exit** from `PauseReason::MemoryPressure`: `used_bytes < recovery_threshold`.
   - Once `on_memory_pressure` has already set `indexing = None` and `ocr = None`, every subsequent `poll_ms` tick is an idempotent no-op. Any machine/provider/corpus whose steady-state baseline exceeds `1,502 MiB` is trapped forever until user intervention or app restart.

4. **Zero observability for pressure transitions:**
   - The redacted log recorded `rss_mb` only once per minute in `index.summary`, with no event when `MemoryPressure` triggered, which relief action ran, how many MB it freed, or why the lane resumed or stayed paused.

**Goal:** Cut Seeky's steady-state and indexing RSS substantially across `seeky-infer`, `seeky-store`, and `seeky-engine`, replace single-step relief with a 3-stage escalating relief ladder, and mathematically eliminate permanent `MemoryPressure` stalls via a deterministic bounded-cooldown crawl mode so semantic indexing **always resumes automatically and completes to 100%** without user intervention, mode toggling, or app restart — while keeping search instant (`S1`/`S2`), preserving R3 (`≤ 1.75 GB` on `sdc-m`), and keeping all logs redacted (`SPEC-0017`).

## Scope and non-scope

- **In scope:**
  - New **ADR-0071** superseding ADR-0064 decisions 2, 3, and 5 (preserving R3 at 1.75 GB, full-speed non-bypass, and no user-facing memory-override escape hatch).
  - Spec updates: `SPEC-0001 §5.3`, `SPEC-0005-R31`, `SPEC-0007-R50`, new `SPEC-0007-R53`, `SPEC-0010-R48`, and `SPEC-0017`.
  - Shared `ort::PrepackedWeights` between `query` and `indexing` sessions of `OrtTextEmbedder` (including lazy rebuilds).
  - Per-run ORT arena shrinkage (`RunOptions::set("memory.enable_memory_arena_shrinkage", ...)`) on indexing runs under soft pressure / latch, plus benchmark evaluation of `CPUExecutionProvider.use_arena = 0` on indexing sessions.
  - `Store::relieve_memory_pressure()` (close idle `ReaderPool` connections + `PRAGMA shrink_memory;` on the single writer actor), while preserving `READER_MMAP_BYTES = 1 GiB` from `2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066 so normal search keeps zero-VFS-stall mappings.
  - Lazy, idle-releasable, and pressure-releasable cross-encoder reranker (`hs-rerank-1`) that validates pack availability without pinning ~300–450 MB in RAM before the first search, releases on Stage 2 pressure or idle timeout, and reloads transparently without blocking Stage 1 (`Instant`) or Stage 2 (`Refined`).
  - Audited OS working-set/heap trim helper (`trim_process_memory`: Windows `SetProcessWorkingSetSizeEx`, Linux glibc `malloc_trim(0)`, no-op elsewhere; zero new crate dependencies).
  - Three-stage escalating relief in `FileLaneExecutor` / `Scheduler`:
    - Stage 1: release indexing ORT session + OCR session + `Store::relieve_memory_pressure()`.
    - Stage 2: release idle reranker + `trim_process_memory()`.
    - Stage 3: release idle embedder slot (`*engine = None`, strictly gated on `!control.query_active()`) + `trim_process_memory()`.
  - Liveness-preserving governor state machine (`Clock`-driven, deterministic): bounded exponential cooldown (`5 s → 10 s → 20 s → 30 s` cap) granting single micro-windows in **crawl mode** (`4` passages / `1,024` tokens) with post-window relief whenever all 3 relief stages still leave `used_bytes >= recovery_threshold`.
  - Redacted `SPEC-0017` tracing events: `memory_pressure.entered`, `memory_pressure.relief`, and `memory_pressure.resumed`.
  - `seeky-bench perf` verification report covering R1, R3, I3, S1/S2/S5/S6, and the arena ablation.
- **Not in scope:**
  - Raising R3 above 1.75 GB, adding a user-facing ceiling slider, or adding an "ignore memory pressure" button (still forbidden by P4 and ADR-0064 decision 6 / ADR-0071).
  - Switching Windows RSS measurement to `PrivateUsage` (disproven by live 3.38 GiB WebGPU commit telemetry).
  - Replacing `tokenizers` or changing the embedding/reranker model weights (model selection is governed by ADR-0043/ADR-0048).
  - Changing WebGPU's `allow_discrete_gpu` policy routing (tracked separately if needed; this plan fixes memory footprint and liveness for both CPU and WebGPU).
  - UI redesign or new settings toggles (existing `paused: memory pressure` badge continues to reflect actual transient pause state cleanly and now clears automatically).

## Approach and rejected alternatives

### 1. Real footprint reduction (prevent crossing 1.75 GB during normal indexing)

- **Shared `PrepackedWeights` (`seeky-infer`):** `ort = 2.0.0-rc.15` exposes `PrepackedWeights::new()` and `SessionBuilder::with_prepacked_weights(&weights)`. `ModelRegistry::create_pair` creates one `Arc<PrepackedWeights>` per text embedder load and passes it into `SessionSpec` for both `Workload::Query` and `Workload::Indexing` (and captures a clone inside `indexing_rebuild`). Both sessions share the same prepacked weight buffers in memory instead of duplicating them, and lazy rebuilds after relief avoid re-packing weights.
- **Per-run ORT arena shrinkage (`seeky-infer`):** `SessionRunner` gains a `shrink_arena_next_run(&mut self)` (or `RunMode { Normal, ShrinkArena }` parameter on `run_with_mode` with default delegation). When `ShrinkArena` is requested, `OrtSessionRunner` constructs `ort::session::RunOptions`, sets `"memory.enable_memory_arena_shrinkage"` to `"cpu:0;gpu:0"` (when `provider == ProviderKind::WebGpu`) or `"cpu:0"` (CPU), and calls `self.session.run_with_options(feeds, &options)`. If ORT rejects the option on any provider/runtime build, it logs once and falls back fail-open to `self.session.run(feeds)`. `OrtTextEmbedder::embed_passages` requests `ShrinkArena` whenever the governor's soft-pressure band (`> 80%`) or pressure latch is active, preventing arena high-water creep across consecutive batches.
- **Pressure-only store cache relief while preserving `1 GiB` reader mmap (`seeky-store`):** Keep `READER_MMAP_BYTES` at `1 GiB` (`crates/seeky-store/src/reader.rs:74`, adopted in `2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066 to eliminate VFS `pread` stalls on 270–350+ MB v11 databases). Add `WriteCommand::ShrinkMemory` in `crates/seeky-store/src/writer.rs` executing `PRAGMA shrink_memory;` on the single writer connection, and expose `Store::relieve_memory_pressure(&self)` which calls `self.inner.readers.close_idle()` (releasing idle readers' mmap views and 16 MB page caches *only during a pressure event*) and dispatches `ShrinkMemory`.
- **Lazy, idle-releasable, and pressure-releasable reranker (`seeky-engine`):**
  - `activate_installed_reranker()` validates the installed pack's manifest/availability and configures `reranker_cache` (`ComponentStatus::Ready`), **without** eagerly loading the 153 MB ONNX model + 33 MB tokenizer into RAM before any search occurs.
  - On the first search when `reranking.enabled` is true and a pack is configured, the engine triggers single-flight loading of the reranker off the Stage 1 (`Instant`) and Stage 2 (`Refined`) critical path: Instant and Refined emit immediately without waiting; if the reranker is ready before Stage 3 starts (or warms up in background for subsequent queries), Stage 3 scores candidates normally; otherwise Stage 3 fails open with `Skipped` per `SPEC-0010-R48`.
  - Track `last_rerank_used_ms` so idle eviction (default `120 s` when no search runs) and Stage 2 memory-pressure relief (`Engine::release_idle_reranker`) drop the loaded `Arc<dyn CrossEncoderReranker>` from `state.reranker` and clear the live instance in `reranker_cache` while retaining pack configuration and `Ready` status.

### 2. Three-stage escalating relief ladder (fix the 26 MiB no-op trap)

Replace `LaneExecutor::on_memory_pressure(&self, lane: Lane)` with staged escalation coordinated by `Scheduler::lane_loop` and `Governor`:

| Stage | Trigger condition | Actions | Search impact |
|---|---|---|---|
| **Stage 1 (`IndexingAndStore`)** | Immediately when `MemoryPressure` is entered | `embedder.release_indexing_session()`, `ocr.release_now()`, `store.relieve_memory_pressure()` | None (query session & reranker warm) |
| **Stage 2 (`RerankerAndTrim`)** | Still `used_bytes >= recovery_threshold` after Stage 1 | `release_idle_reranker()`, `trim_process_memory()` (`SetProcessWorkingSetSizeEx` / `malloc_trim(0)`) | Instant/Refined untouched; reranker reloads on next search |
| **Stage 3 (`IdleEmbedderAndTrim`)** | Still `used_bytes >= recovery_threshold` after Stage 2 **and** `!control.query_active()` | Drop idle `engine_slot` (`*slot = None`, freeing query session + 33 MB tokenizer + WebGPU/Dawn session state), `trim_process_memory()` | Instant/Lexical (<10 ms) untouched; `SessionDense` reloads lazily on next search |

Each stage re-samples `memory.used_bytes()` immediately after running and emits a redacted `memory_pressure.relief` event (`stage`, `before_rss_mb`, `after_rss_mb`, `freed_mb`). If any stage brings `used_bytes < recovery_threshold`, escalation stops immediately and the lane resumes without touching higher stages.

### 3. Guaranteed liveness via deterministic bounded-cooldown crawl mode

Even after all 3 relief stages, an OS driver (e.g., WebGPU/Dawn/D3D12) or massive corpus can theoretically pin resident memory above `recovery_threshold`. A production engine must never convert a high memory floor into an infinite stall.

- In `Governor` (using the existing injected `Clock`, zero sleeps):
  - When `MemoryPressure` activates, record `pressure_entered_at_ms = clock.now_ms()`, `next_relief_stage = Stage1`, `cooldown_ms = INITIAL_PRESSURE_COOLDOWN_MS` (`5_000` ms), `cooldown_until_ms = None`, and `crawl_active = false`.
  - While paused for `MemoryPressure`, `Scheduler::lane_loop` asks `governor.memory_pressure_step(used_bytes, query_active)`:
    1. If `used_bytes < recovery_threshold` → clear `MemoryPressure`, reset escalation/cooldown, keep 80/70 soft-band latch, emit `memory_pressure.resumed { reason: "recovered" }`, resume at 50% batch caps.
    2. Else if an unrun relief stage remains (skipping Stage 3 while `query_active` is true) → return `PressureStep::Relieve(stage)`. After the executor runs `stage`, re-sample `used_bytes` immediately; if recovered, clear pause; otherwise advance `next_relief_stage` (and when all stages are exhausted, arm `cooldown_until_ms = now + cooldown_ms`).
    3. Else if `now < cooldown_until_ms` → stay paused and wait `poll_ms` (keeping `used_bytes < recovery_threshold` polling responsive on every tick).
    4. Else (`now >= cooldown_until_ms`) → **automatically grant one crawl window**: set `crawl_active = true`, clear `MemoryPressure` for this window, double `cooldown_ms` for the next cycle up to `MAX_PRESSURE_COOLDOWN_MS` (`30_000` ms), emit `memory_pressure.resumed { reason: "crawl_cooldown" }`.
  - While `crawl_active` is true:
    - `Governor::hint()` clamps `indexing_max_batch_size` to `min(cap, CRAWL_MAX_BATCH_SIZE = 4)` and `indexing_max_batch_tokens` to `min(cap, CRAWL_MAX_BATCH_TOKENS = 1024)`.
    - `FileLaneExecutor::semantic_windows_batch` runs **one** micro-window (with `ShrinkArena` enabled), commits it to SQLite/vector store, and calls `governor.note_indexing_window_completed(used_bytes)`.
    - On `note_indexing_window_completed` when `crawl_active` was true: clear `crawl_active`; if `used_bytes < recovery_threshold`, reset `cooldown_ms = INITIAL_PRESSURE_COOLDOWN_MS` and stay resumed (normal 50% latched mode); if `used_bytes > ceiling`, re-enter `MemoryPressure` at Stage 1 so the indexing session is dropped between crawl windows and the next bounded cooldown begins.
- **Liveness invariant:** Under any finite backlog and any constant or bounded memory floor, the semantic lane provably commits at least one micro-window every `≤ 30 s` until `pending == 0`, with zero user interaction and zero app restarts, while fast-lane indexing and search remain completely unblocked.

### Rejected alternatives

| Alternative | Why rejected |
|---|---|
| Raise R3 ceiling to 2.5–4.0 GB | Masks memory bloat instead of fixing it; violates P4 (lightweight desktop search engine) and still deadlocks on smaller laptops or larger corpora. |
| Measure `PrivateUsage` instead of `WorkingSetSize` on Windows | Empirically disproven on `b8d3986`: `PrivateUsage` was `3,382 MiB` while `WorkingSetSize` was `1,458–1,715 MiB` under WebGPU/D3D12, which would trigger permanent pressure immediately on launch. |
| Drop the query session unconditionally on every pressure event | Hurts search latency unnecessarily when Stage 1 (indexing + OCR + store) or Stage 2 (reranker + trim) is already sufficient. Gating Stage 3 behind Stage 1–2 failure AND `!query_active()` keeps search warm in the common case while guaranteeing recovery when WebGPU/Dawn pins memory. |
| Disable memory-pressure pausing altogether | Violates P4 and risks OOM on 8 GB / 16 GB laptops during large PDF/OCR bursts. Bounded-cooldown crawl mode keeps memory actively bounded while guaranteeing forward progress. |
| Lower `READER_MMAP_BYTES` from `1 GiB` to `256 MiB` | Regresses `2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066, which raised the window to `1 GiB` specifically to eliminate VFS `pread` stalls on 270–350+ MB v11 databases (and saves 0 MB on a 246 MB DB). Keeping `1 GiB` while closing idle readers via `Store::relieve_memory_pressure()` only under pressure gets the best of both worlds. |
| Rely solely on `EmptyWorkingSet` without real footprint cuts | Trimming pages without reducing duplicate weights and eager reranker residency just causes immediate page-fault thrashing; trim is strictly Stage 2 *after* freeing real allocations. |

## Waves

### Wave 1 — ADR-0071 and Spec Amendments

- [ ] S1.1 Write and get accepted **ADR-0071** (*Memory footprint reduction, escalating pressure relief, and guaranteed indexing liveness*, superseding ADR-0064 decisions 2, 3, and 5); update `docs/adr/0064-memory-pressure-relief.md` status line and `docs/adr/README.md`.
- [ ] S1.2 Amend `SPEC-0001` (§5.3 `unsafe` audit for `trim_process_memory`), `SPEC-0005` (R31 shared `PrepackedWeights` and per-run arena shrinkage), `SPEC-0007` (R50 escalating 3-stage relief + new R53 bounded-cooldown crawl-mode liveness invariant + §6.1 named tests), `SPEC-0010` (R48 lazy/pressure-releasable reranker note), and `SPEC-0017` (`memory_pressure.*` redacted diagnostic events); update `docs/specs/README.md`.

**Acceptance:** ADR-0071 accepted (maintainer or delegated ADR-0029 reviewer); all amended specs consistent with each other and ADR-0071; `python tools/spec-tests/spec_tests.py --check` and `python tools/plan-status/plan_status.py --check` pass.
**Tests:** Spec/plan validator checks (`spec_tests.py --check`, `plan_status.py --check`); new requirement R53 recorded as Open until Wave 4 implements its named tests.

### Wave 2 — Real Memory Footprint Reduction (`seeky-infer`, `seeky-store`, `seeky-engine`)

- [ ] S2.1 Share `ort::PrepackedWeights` across `query` and `indexing` sessions (and lazy rebuilds) of `OrtTextEmbedder` in `crates/seeky-infer/src/{session.rs, runtime.rs, embedder.rs}`.
- [ ] S2.2 Add fail-open per-run ORT arena shrinkage (`memory.enable_memory_arena_shrinkage`) to `SessionRunner` / `OrtSessionRunner` and invoke it from `OrtTextEmbedder::embed_passages` when soft pressure or pressure latch is active (plumbed through `GovernorHint` / `EmbedderPowerHint`).
- [ ] S2.3 Add `WriteCommand::ShrinkMemory` (`PRAGMA shrink_memory;`) in `crates/seeky-store/src/writer.rs` and expose `Store::relieve_memory_pressure(&self)` in `crates/seeky-store/src/lib.rs` (closing idle `ReaderPool` connections + shrinking writer cache while keeping `READER_MMAP_BYTES = 1 GiB` intact; rebase cleanly after `2026-12-05-lexical-query-pruning-and-nfc` merges).
- [ ] S2.4 Make the cross-encoder reranker lazy, idle-releasable, and pressure-releasable (`crates/seeky-engine/src/{rerank.rs, engine.rs}`): validate pack metadata at startup without loading weights until first search, reload off the Instant/Refined critical path, and add `release_idle_reranker()` + idle eviction.

**Acceptance:** `OrtTextEmbedder` constructs both sessions from one shared `PrepackedWeights` container; indexing batches under soft pressure pass arena-shrinkage run options fail-open; `Store::relieve_memory_pressure` closes idle readers and runs `PRAGMA shrink_memory` without blocking concurrent queries; startup with a provisioned reranker leaves the reranker slot unloaded (`ComponentStatus::Ready`) until searched and releases it cleanly on demand.
**Tests:** Written first:
- `text_embedder_shares_prepacked_weights_across_sessions_and_rebuilds` (unit, `seeky-infer`, SPEC-0005-R31)
- `indexing_session_requests_arena_shrinkage_under_soft_pressure` (unit, `seeky-infer`, SPEC-0005-R31)
- `store_relieve_memory_pressure_closes_idle_readers_and_shrinks_writer` (unit, `seeky-store`)
- `reranker_stays_unloaded_at_startup_and_reloads_after_pressure_release` (integration, `seeky-engine`, SPEC-0010-R48)
- `reranker_lazy_load_never_blocks_instant_or_refined_search` (integration, `seeky-engine`, SPEC-0010-R45/R48)

### Wave 3 — Audited OS Working-Set Trim & 3-Stage Escalating Relief Hook

- [ ] S3.1 Add audited `trim_process_memory()` in `crates/seeky-engine/src/extraction.rs` (`SetProcessWorkingSetSizeEx` on Windows, `malloc_trim(0)` on glibc Linux, no-op elsewhere; `// SAFETY:` comments matching `SPEC-0001 §5.3`, zero new crate dependencies).
- [ ] S3.2 Upgrade `LaneExecutor::on_memory_pressure` (`crates/seeky-engine/src/indexing/{mod.rs, lanes.rs}`, `crates/seeky-engine/src/engine.rs`) to execute `PressureReliefStage::{IndexingAndStore, RerankerAndTrim, IdleEmbedderAndTrim}`, strictly gating Stage 3 on `!control.query_active()`, returning a structured `PressureReliefOutcome`.

**Acceptance:** `trim_process_memory()` compiles and passes safely on Windows, Linux, and macOS with `clippy -D warnings`; each relief stage runs only its designated actions, is idempotent, never loads a missing model, and never drops the embedder while a search query is active.
**Tests:** Written first:
- `trim_process_memory_succeeds_without_error` (unit, `seeky-engine`, SPEC-0001-R6)
- `stage1_relief_releases_indexing_ocr_and_store_without_touching_reranker_or_query` (unit, `seeky-engine`, SPEC-0007-R50)
- `stage2_relief_releases_idle_reranker_and_trims_memory` (unit, `seeky-engine`, SPEC-0007-R50)
- `stage3_relief_releases_idle_embedder_only_when_no_query_is_active` (unit, `seeky-engine`, SPEC-0007-R50)

### Wave 4 — Liveness-Preserving Governor, Scheduler Integration & Redacted Telemetry

- [ ] S4.1 Implement the `Clock`-driven escalating relief + bounded-cooldown crawl-mode state machine in `crates/seeky-engine/src/indexing/governor.rs` (`INITIAL_PRESSURE_COOLDOWN_MS = 5_000`, exponential backoff capped at `30_000`, `CRAWL_MAX_BATCH_SIZE = 4`, `CRAWL_MAX_BATCH_TOKENS = 1_024`, post-window re-evaluation and latch preservation).
- [ ] S4.2 Wire `governor.memory_pressure_step` and crawl-window batch clamping into `Scheduler::lane_loop` (`crates/seeky-engine/src/indexing/scheduler.rs`) and `FileLaneExecutor::semantic_windows_batch` (`crates/seeky-engine/src/indexing/lanes.rs`), emitting redacted `memory_pressure.entered`, `memory_pressure.relief`, and `memory_pressure.resumed` tracing events (`SPEC-0017`).
- [ ] S4.3 Add end-to-end deterministic liveness tests, property tests, and telemetry redaction tests proving that even under a permanently elevated memory floor (`used_bytes > ceiling` forever), the semantic lane automatically drains all pending jobs via crawl windows without user action while fast-lane indexing and search remain unblocked.

**Acceptance:** All SPEC-0007-R50 and SPEC-0007-R53 tests pass deterministically under `FakeClock` (zero real sleeps); property test confirms zero absorbing deadlock states; redacted telemetry contains zero paths or document content.
**Tests:** Written first:
- `memory_pressure_escalates_stages_only_until_recovered` (unit, `governor.rs` / `scheduler.rs`, SPEC-0007-R50)
- `memory_pressure_resumes_automatically_in_crawl_mode_when_floor_stays_high` (integration, `scheduler.rs`, SPEC-0007-R53)
- `crawl_mode_clamps_batch_caps_and_releases_between_windows` (unit, `governor.rs` / `lanes.rs`, SPEC-0007-R53)
- `crawl_mode_drains_backlog_under_permanent_ceiling_violation_without_user_action` (integration, `scheduler.rs`, SPEC-0007-R53)
- `crawl_mode_resets_backoff_once_memory_recovers` (unit, `governor.rs`, SPEC-0007-R53)
- `governor_memory_state_machine_never_deadlocks` (proptest, `governor.rs`, SPEC-0007-R53)
- `memory_pressure_events_emit_redacted_diagnostics` (unit, `scheduler.rs`, SPEC-0017)

### Wave 5 — Benchmark Verification, Green Suite, and Closeout

- [ ] S5.1 Run `seeky-bench perf` (`sdc-s` / `sdc-m`, CPU-only and WebGPU arm where provisioned) measuring R1 idle RSS, R3 peak RSS, I3 indexing throughput, S1/S2/S5/S6 search latencies, pressure relief counts, and `CPUExecutionProvider.use_arena = 0` ablation; commit report at `docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md`.
- [ ] S5.2 Run the full `AGENTS.md §5` hardware-free green suite (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, frontend build/unit/theme/i18n checks), mark SPEC-0007-R53 Implemented, update `CHANGELOG.md` under `Unreleased`, queue live-corpus desktop verification in `docs/plans/maintainer-queue.md`, and set plan status to `done`.

**Acceptance:** Every `AGENTS.md §5` check green; benchmark report committed with paired CIs proving R1/R3/I3/S1/S2/S5/S6 compliance (or documenting any tradeoff explicitly per §4.5); zero personal data or paths in diff.
**Tests:** Full workspace suite + `seeky-bench perf` report (`docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md`).

## Affected files and modules

- **Docs & governance:**
  - `docs/adr/0071-memory-footprint-and-pressure-liveness.md` (new)
  - `docs/adr/0064-memory-pressure-relief.md` (status line only)
  - `docs/adr/README.md` (shared — update on merge if parallel PR active)
  - `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (§5.3)
  - `docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md` (R31)
  - `docs/specs/SPEC-0007-indexing-pipeline.md` (R50, R53, §5.8, §6.1)
  - `docs/specs/SPEC-0010-ranking-pipeline.md` (R48 note — coordinate with `2026-12-05-lexical-query-pruning-and-nfc`)
  - `docs/specs/SPEC-0017-local-diagnostics-and-logging.md` (`memory_pressure.*` events)
  - `docs/specs/README.md` (shared)
  - `docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md` (new)
  - `CHANGELOG.md` (shared)
- **Crates:**
  - `crates/seeky-core/src/infer.rs` (`EmbedderPowerHint` additive `shrink_arena: bool` with `Default = false` — backward compatible)
  - `crates/seeky-infer/src/{session.rs, runtime.rs, embedder.rs}` (shared `PrepackedWeights`, per-run arena shrinkage)
  - `crates/seeky-store/src/{writer.rs, lib.rs}` (`WriteCommand::ShrinkMemory`, `Store::relieve_memory_pressure`, keeping `reader.rs`'s `1 GiB` `READER_MMAP_BYTES` intact — coordinate S2.3 with `2026-12-05-lexical-query-pruning-and-nfc`)
  - `crates/seeky-engine/src/{extraction.rs, rerank.rs, engine.rs}` (`trim_process_memory`, lazy/releasable reranker, Stage 1–3 wiring)
  - `crates/seeky-engine/src/indexing/{mod.rs, governor.rs, lanes.rs, scheduler.rs}` (escalating relief trait, crawl-mode state machine, redacted telemetry)
- **Public contracts (`AGENTS.md §4.2`):**
  - **No Tauri command, event schema, SQLite schema, settings key, or UI wire contract changes.** Existing `PauseReason::MemoryPressure` and `ComponentStatus::Ready` / `Active` contracts are preserved unchanged.
  - Additive internal/crate APIs: `Store::relieve_memory_pressure(&self)`, `EmbedderPowerHint::shrink_arena` (default `false`), `LaneExecutor::on_memory_pressure` (internal to `seeky-engine`). Existing callers and persisted databases remain 100% compatible.

## Risks and rollback

| Risk | How it would show | Mitigation / Rollback |
|---|---|---|
| `PrepackedWeights` behaves unexpectedly with WebGPU EP (weight ownership or device mismatch) | WebGPU session creation fails or fails load-time parity | Attach `PrepackedWeights` only when both sessions share the same `ProviderKind` (and verify on WebGPU in S5.1; trivially guarded to CPU-only if WebGPU EP rejects shared container). |
| `memory.enable_memory_arena_shrinkage` adds per-batch latency or is rejected by an EP | Higher p95 batch time in S5.1 or ORT run error | Fail-open fallback to plain `session.run` on unsupported key; only enabled when soft pressure (`> 80%`) or latch is active, never on the query session. |
| Lazy reranker adds latency to the first search after startup or pressure release | First query emits `Refined` without `Reranked` while warming up | Single-flight background warm-up keeps Stage 1 (`Instant`) and Stage 2 (`Refined`) completely unblocked (`SPEC-0010-R48`); subsequent queries are warm. Revertible by restoring eager load in `activate_installed_reranker`. |
| `SetProcessWorkingSetSizeEx` / `malloc_trim` causes brief page-fault spike | Slight latency bump on the next batch | Executed strictly in Stage 2/3 *after* real memory has already been freed and only when Stage 1 alone failed to recover; never called on the hot path. |
| Crawl mode makes slow progress under a permanently high floor | Indexing progresses at 4 passages per cooldown window instead of full speed | Strictly superior to permanent 0/s deadlock; exponential backoff caps at 30 s and resets immediately as soon as RSS recovers below 90%. Every wave lands in clean per-step commits and can be reverted individually. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should `CPUExecutionProvider.use_arena = 0` be enabled by default on indexing sessions in addition to `memory.enable_memory_arena_shrinkage`? | A: Keep CPU arena on and shrink on pressure; B: Disable CPU arena on indexing sessions permanently | Measure both arms in S5.1 (`seeky-bench perf`) and lock the winner per ADR-0064/ADR-0071 evidence rule | S5.1 only (does not block Waves 1–4) |

## Decisions

*(None yet — decisions made during execution are appended here newest first.)*

## Log

- 2026-12-05 — llm:gemini-4-neon — plan written from live release `b8d3986` forensic log and process memory telemetry.
