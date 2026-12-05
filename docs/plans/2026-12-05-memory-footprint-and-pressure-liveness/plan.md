# Dynamic host-RAM memory budget, footprint reduction, escalating relief, and guaranteed indexing liveness

- **Status:** in progress
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-05
- **Updated:** 2026-12-05
- **Branch:** `plan/2026-12-05-memory-footprint-and-pressure-liveness`
- **Records:** new ADR-0071 (supersedes ADR-0064 decisions 2, 3, and 5 and decouples the runtime memory ceiling from the `R3` benchmark gate: `1.75 GB` becomes the **floor**, while the runtime ceiling scales dynamically with host RAM plus an available-RAM pressure guard); SPEC-0001 §5.3 (`unsafe` audit for `GlobalMemoryStatusEx` in `seeky-engine` and OS working-set/heap trim); SPEC-0005-R31 (shared `PrepackedWeights` and per-run ORT arena shrinkage); SPEC-0007-R31/R50 amendments and new SPEC-0007-R55 (dynamic host-RAM ceiling, 3-stage escalating relief, and bounded-cooldown crawl-mode liveness guarantee); SPEC-0010-R48 note (lazy/pressure-releasable reranker); SPEC-0017 (`memory_pressure.*` redacted diagnostic events).

## Current state

- **Next:** S5.1 (hardware-only `seeky-bench perf` + live desktop verification, queued in `docs/plans/maintainer-queue.md`); all code, ADR-0071, specs, and `AGENTS.md §5` hardware-free checks are green and ready for PR review/merge.
- **Work in progress:** none
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check && python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:** Branch `plan/2026-12-05-lexical-query-pruning-and-nfc` is currently active in parallel and modifies `crates/seeky-store/src/{reader.rs, writer.rs, lib.rs}` and `docs/specs/SPEC-0010-ranking-pipeline.md`. Sequence S2.3 and the shared spec/ADR index updates cleanly around that PR (rebase onto `main` after it merges) to avoid merge conflicts. Keep `READER_MMAP_BYTES = 1 GiB` intact (`2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066). Do **not** switch Windows process sampling to `PrivateUsage`: live measurements on release build `b8d3986` proved `PrivateUsage` is ~3.38 GiB under WebGPU/D3D12 (more than 2× WorkingSet) due to Dawn/D3D12 virtual staging pools. Keep `R3 ≤ 1.75 GB` strictly as the CPU-only `sdc-m` benchmark gate and the **floor** of the dynamic runtime ceiling — never throttle or pause a 16–64 GB workstation at 1.75 GB.

## Context and goal

Field testing on release build `b8d3986` (after PR #180 / ADR-0064 and PR #182 merged) with a real ~5,440-file / 148,000-passage corpus on Windows x64 (**64 GB RAM, 41.3 GB free**, discrete GPU with WebGPU EP active) reproduced a **permanent `paused: memory pressure` stall at 2.4% semantic coverage** (`3,679 / 148,088` passages). Redacted production logs (`seeky.2026-12-05.log`) and live process telemetry proved four compounding root causes:

1. **A CI benchmark budget (`R3 = 1.75 GB`) was wired directly as a hardcoded runtime kill-switch across all hardware:**
   - `GovernorCeilings::R3_BUDGET_BYTES` (`crates/seeky-core/src/indexing.rs:706`) hardcodes `1,750,000,000` bytes (`1,668.9 MiB`, 90% recovery = `1,502.0 MiB`) identically for an 8 GB laptop and a 64 GB workstation.
   - In the live log (`ram_total_mb=65230 ram_available_mb=41365`), Seeky paused indexing at 2.4% while using only **2.6% of system RAM** and **41.3 GB sat completely free**.

2. **Avoidable resident bloat (~1.45–1.72 GiB WS; 4.54 GiB peak WS; 3.38 GiB private commit):**
   - `OrtTextEmbedder` (`crates/seeky-infer/src/runtime.rs:1142-1171`, `session.rs:213-267`) creates two independent ONNX Runtime sessions (`query` and `indexing`) for the 124 MB embedding model **without** sharing `ort::PrepackedWeights`, duplicating prepacked weights and arenas, alongside a 32.8 MB `tokenizer.json` (~100+ MB parsed Rust heap).
   - `activate_installed_reranker()` (`apps/desktop/src-tauri/src/lib.rs:543`, `crates/seeky-engine/src/engine.rs:3157`) eagerly loads the 153 MB cross-encoder (`hs-rerank-1`) plus a **second** 32.8 MB `tokenizer.json` (~300–450 MB total resident footprint) at startup and on provider-pack install even when zero searches have been issued, and never releases it on idle or memory pressure.
   - `OrtSessionRunner::run` (`crates/seeky-infer/src/session.rs:288-324`) never invokes ORT's per-run arena shrinkage (`memory.enable_memory_arena_shrinkage`), so CPU and WebGPU arenas grow monotonically to the peak batch high-water mark.

3. **ADR-0064 single-stage relief freed only 26 MiB under WebGPU, trapping the governor in an absorbing deadlock:**
   - At `17:35:18`, `rss_mb` crossed `1,668.9 MiB` (`1,723 MiB`). `FileLaneExecutor::on_memory_pressure` (`crates/seeky-engine/src/indexing/lanes.rs:1323-1335`) dropped only the indexing session and OCR session, reducing `rss_mb` to **`1,697 MiB`** (only 26 MiB freed — still 195 MiB above the `1,502 MiB` recovery threshold).
   - Because `Governor::observe_memory` (`crates/seeky-engine/src/indexing/governor.rs:347-398`) has **only one exit** (`used_bytes < recovery_threshold`), the semantic lane parked at `0/s` for 5+ straight minutes until the user manually toggled Full Speed off (which triggered `rebuild_sessions_for_governor_mode`, dropping the entire embedder slot and immediately freeing **252 MiB** down to `1,445 MiB`).

4. **Zero observability for pressure transitions:**
   - The redacted log recorded `rss_mb` only once per minute in `index.summary`, with no event when `MemoryPressure` triggered, which relief action ran, how many MB it freed, or why the lane resumed or stayed paused.

**Goal:**
1. Compute the runtime memory ceiling **dynamically from host RAM** with `1.75 GB` as the **floor** (plus a real host available-RAM guard so constrained laptops stay safe while 16–64 GB machines never suffer nuisance throttling or pauses), while keeping `R3 ≤ 1.75 GB` as the CPU-only `sdc-m` benchmark gate in `seeky-bench`.
2. Cut Seeky's avoidable resident footprint across `seeky-infer`, `seeky-store`, and `seeky-engine` without touching `READER_MMAP_BYTES = 1 GiB`.
3. Replace single-step relief with a 3-stage escalating relief ladder and a deterministic bounded-cooldown crawl mode so that even on a heavily loaded 8 GB laptop, semantic indexing **always resumes automatically and completes to 100%** without user intervention, mode toggling, or app restart.

## Scope and non-scope

- **In scope:**
  - New **ADR-0071** superseding ADR-0064 decisions 2, 3, and 5 (decoupling the dynamic host-RAM runtime ceiling from the `R3 = 1.75 GB` CPU `sdc-m` benchmark gate; preserving full-speed non-bypass and no user-facing memory-override escape hatch).
  - Spec updates: `SPEC-0001 §5.3`, `SPEC-0005-R31`, `SPEC-0007-R31/R50`, new `SPEC-0007-R55`, `SPEC-0010-R48`, and `SPEC-0017`.
  - Dynamic host-RAM memory ceiling computation (`max(1.75 GB floor, min(25% of host total RAM, 16 GB cap))`) + host available-RAM low-memory guard (`avail < min(10% of total RAM, 2.0 GB)` floored at `512 MB`, recovering at `1.5×` reserve). Explicit `memory_ceiling_bytes > 0` continues to override for tests and benchmarks.
  - Shared `ort::PrepackedWeights` between `query` and `indexing` sessions of `OrtTextEmbedder` (including lazy rebuilds).
  - Per-run ORT arena shrinkage (`RunOptions::set("memory.enable_memory_arena_shrinkage", ...)`) on indexing runs when soft pressure (`> 80%` of the dynamic ceiling or low host available RAM) or latch is active, plus benchmark evaluation of `CPUExecutionProvider.use_arena = 0` on indexing sessions.
  - `Store::relieve_memory_pressure()` (close idle `ReaderPool` connections + `PRAGMA shrink_memory;` on the single writer actor), while preserving `READER_MMAP_BYTES = 1 GiB` from `2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066.
  - Lazy, idle-releasable, and pressure-releasable cross-encoder reranker (`hs-rerank-1`) that validates pack availability without pinning ~300–450 MB in RAM before the first search, releases on Stage 2 pressure or idle timeout, and reloads transparently without blocking Stage 1 (`Instant`) or Stage 2 (`Refined`).
  - Audited OS memory helpers in `seeky-engine`: host total/available RAM query (`GlobalMemoryStatusEx` on Windows, `/proc/meminfo` on Linux, `sysctl`/Mach on macOS) and working-set/heap trim (`SetProcessWorkingSetSizeEx` on Windows, `malloc_trim(0)` on glibc Linux; no-op elsewhere; zero new crate dependencies).
  - Three-stage escalating relief in `FileLaneExecutor` / `Scheduler`:
    - Stage 1: release indexing ORT session + OCR session + `Store::relieve_memory_pressure()`.
    - Stage 2: release idle reranker + `trim_process_memory()`.
    - Stage 3: release idle embedder slot (`*engine = None`, strictly gated on `!control.query_active()`) + `trim_process_memory()`.
  - Liveness-preserving governor state machine (`Clock`-driven, deterministic): bounded exponential cooldown (`5 s → 10 s → 20 s → 30 s` cap) granting single micro-windows in **crawl mode** (`4` passages / `1,024` tokens) with post-window relief whenever all 3 relief stages still leave pressure active.
  - Redacted `SPEC-0017` tracing events: `memory_pressure.entered`, `memory_pressure.relief`, and `memory_pressure.resumed`.
  - `seeky-bench perf` verification report covering R1, R3, I3, S1/S2/S5/S6, and the arena ablation.
- **Not in scope:**
  - Lowering `READER_MMAP_BYTES` below `1 GiB` (explicitly preserved per ADR-0066 / S2.5).
  - Weakening the `R3 ≤ 1.75 GB` CPU-only `sdc-m` benchmark gate in `seeky-bench` (remains enforced in benchmarks so baseline footprint stays lean).
  - Switching Windows process RSS sampling to `PrivateUsage` (disproven by live 3.38 GiB WebGPU commit telemetry).
  - Adding a user-facing ceiling slider or "ignore memory pressure" button.
  - Replacing `tokenizers` or changing the embedding/reranker model weights.

## Approach and rejected alternatives

### 1. Dynamic host-RAM memory ceiling + real OS available-RAM guard

Decouple the **engineering benchmark budget** (`R3 = 1.75 GB` on CPU-only `sdc-m`) from the **runtime governor ceiling**. `1.75 GB` becomes the **floor**, never a fixed ceiling that starves 16–64 GB machines:

- **Process ceiling formula (`effective_memory_ceiling_for(host_total_bytes)`):**
  - If `GovernorCeilings.memory_ceiling_bytes > 0`: use the explicit override (preserving deterministic test and benchmark control).
  - Otherwise, if `host_total_bytes == 0` (platform without RAM query): fall back to `FLOOR_MEMORY_CEILING_BYTES = 1_750_000_000` (1.75 GB).
  - Otherwise:
    ```text
    ceiling = clamp(host_total_bytes / 4, FLOOR_MEMORY_CEILING_BYTES (1.75 GB), MAX_DYNAMIC_CEILING_BYTES (16.0 GB))
    ```
  - Resulting dynamic lookup table:

    | Host RAM | Dynamic Process Ceiling (25%, floor 1.75 GB, cap 16 GB) | Soft Band (80% — arena shrink + 50% batch) | Recovery (90%) | Host Low-Available Pause / Resume Reserve |
    |---|---|---|---|---|
    | **Unknown / < 7 GB** | **1.75 GB** *(floor)* | 1.40 GB | 1.575 GB | `512 MB` / `768 MB` |
    | **8 GB** | **2.00 GB** | 1.60 GB | 1.80 GB | `800 MB` / `1.20 GB` |
    | **16 GB** | **4.00 GB** | 3.20 GB | 3.60 GB | `1.60 GB` / `2.40 GB` |
    | **32 GB** | **8.00 GB** | 6.40 GB | 7.20 GB | `2.00 GB` / `3.00 GB` |
    | **64 GB** | **16.00 GB** | 12.80 GB | 14.40 GB | `2.00 GB` / `3.00 GB` |

- **Host available-RAM pressure guard (`MemorySnapshot`):**
  - Extend `MemoryGauge` (`crates/seeky-engine/src/indexing/mod.rs`) with an additive default method `fn snapshot(&self) -> MemorySnapshot` returning `{ process_used_bytes: self.used_bytes(), host_total_bytes: 0, host_available_bytes: 0 }` (100% backward compatible with all existing fake gauges in tests!).
  - `ProcessMemory::snapshot()` reads both process working set / `VmRSS` and host `total` / `available` physical memory (`GlobalMemoryStatusEx` on Windows, `/proc/meminfo` `MemTotal`/`MemAvailable` on Linux).
  - Pressure enters when **either** `process_used_bytes > dynamic_ceiling` **or** (`host_available_bytes > 0 && host_available_bytes < low_avail_pause_bytes`), where `low_avail_pause_bytes = clamp(host_total_bytes / 10, 512 MiB, 2 GiB)`.
  - Pressure recovers when **both** `process_used_bytes < dynamic_ceiling * 90%` **and** (`host_available_bytes == 0 || host_available_bytes > low_avail_pause_bytes * 3 / 2`).
  - Result: On a 64 GB workstation with 41 GB free RAM, Seeky runs at **100% unthrottled speed with zero nuisance pauses**, while an 8 GB laptop with Chrome + Teams open is still actively protected against swapping and OOM!

### 2. Real footprint reduction (keep Seeky lean by design on every machine)

- **Shared `PrepackedWeights` (`seeky-infer`):** `ort = 2.0.0-rc.15` exposes `PrepackedWeights::new()` and `SessionBuilder::with_prepacked_weights(&weights)`. `ModelRegistry::create_pair` creates one `Arc<PrepackedWeights>` per text embedder load and passes it into `SessionSpec` for both `Workload::Query` and `Workload::Indexing` (and captures a clone inside `indexing_rebuild`). Both sessions share prepacked weight buffers instead of duplicating them, and lazy rebuilds avoid re-packing.
- **Per-run ORT arena shrinkage (`seeky-infer`):** `SessionRunner` supports per-run arena shrinkage via `RunOptions::set("memory.enable_memory_arena_shrinkage", target)` (`"cpu:0;gpu:0"` for WebGPU, `"cpu:0"` for CPU; fail-open fallback to plain `session.run` if unsupported). `OrtTextEmbedder::embed_passages` requests shrinkage whenever soft pressure (`> 80%` of the dynamic ceiling or low host available RAM) or the pressure latch is active.
- **Pressure-only store cache relief while preserving `1 GiB` reader mmap (`seeky-store`):** Keep `READER_MMAP_BYTES` at `1 GiB` (`crates/seeky-store/src/reader.rs:74`, adopted in `2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066 to eliminate VFS `pread` stalls on 270–350+ MB v11 databases). Add `WriteCommand::ShrinkMemory` in `crates/seeky-store/src/writer.rs` executing `PRAGMA shrink_memory;` on the single writer connection, and expose `Store::relieve_memory_pressure(&self)` which calls `self.inner.readers.close_idle()` (releasing idle readers' mmap views and 16 MB page caches *only during a pressure event*) and dispatches `ShrinkMemory`.
- **Lazy, idle-releasable, and pressure-releasable reranker (`seeky-engine`):**
  - `activate_installed_reranker()` validates the installed pack's manifest/availability and configures `reranker_cache` (`ComponentStatus::Ready`), **without** eagerly loading the 153 MB ONNX model + 33 MB tokenizer into RAM before any search occurs.
  - On the first search when `reranking.enabled` is true and a pack is configured, the engine triggers single-flight loading off the Stage 1 (`Instant`) and Stage 2 (`Refined`) critical path: Instant and Refined emit immediately without waiting; if the reranker is ready before Stage 3 starts, Stage 3 scores candidates normally; otherwise Stage 3 fails open with `Skipped` per `SPEC-0010-R48` while warming up in the background for subsequent searches.
  - Track `last_rerank_used_ms` so idle eviction (default `120 s` without search) and Stage 2 memory-pressure relief (`Engine::release_idle_reranker`) drop the loaded `Arc<dyn CrossEncoderReranker>` while retaining pack configuration and `Ready` status.

### 3. Three-stage escalating relief ladder (fix the 26 MiB no-op trap)

Replace `LaneExecutor::on_memory_pressure(&self, lane: Lane)` with staged escalation coordinated by `Scheduler::lane_loop` and `Governor`:

| Stage | Trigger condition | Actions | Search impact |
|---|---|---|---|
| **Stage 1 (`IndexingAndStore`)** | Immediately when `MemoryPressure` is entered | `embedder.release_indexing_session()`, `ocr.release_now()`, `store.relieve_memory_pressure()` | None (query session & reranker warm) |
| **Stage 2 (`RerankerAndTrim`)** | Still under pressure after Stage 1 | `release_idle_reranker()`, `trim_process_memory()` (`SetProcessWorkingSetSizeEx` / `malloc_trim(0)`) | Instant/Refined untouched; reranker reloads on next search |
| **Stage 3 (`IdleEmbedderAndTrim`)** | Still under pressure after Stage 2 **and** `!control.query_active()` | Drop idle `engine_slot` (`*slot = None`, freeing query session + 33 MB tokenizer + WebGPU/Dawn session state), `trim_process_memory()` | Instant/Lexical (<10 ms) untouched; `SessionDense` reloads lazily on next search |

Each stage re-samples `memory.snapshot()` immediately after running and emits a redacted `memory_pressure.relief` event (`stage`, `before_rss_mb`, `after_rss_mb`, `freed_mb`, `host_avail_mb`). If any stage clears pressure, escalation stops immediately and the lane resumes without touching higher stages.

### 4. Guaranteed liveness via deterministic bounded-cooldown crawl mode

Even on a heavily loaded 8 GB laptop where all 3 relief stages still leave pressure active, the governor must never enter an absorbing permanent stall:

- Using the existing injected `Clock` (zero sleeps):
  - When `MemoryPressure` activates, record `pressure_entered_at_ms = clock.now_ms()`, `next_relief_stage = Stage1`, `cooldown_ms = INITIAL_PRESSURE_COOLDOWN_MS` (`5_000` ms), `cooldown_until_ms = None`, and `crawl_active = false`.
  - While paused for `MemoryPressure`, `Scheduler::lane_loop` calls `governor.memory_pressure_step(snapshot, query_active)`:
    1. If recovered → clear `MemoryPressure`, reset escalation/cooldown, keep 80/70 soft-band latch, emit `memory_pressure.resumed { reason: "recovered" }`, resume at 50% batch caps.
    2. Else if an unrun relief stage remains (skipping Stage 3 while `query_active` is true) → return `PressureStep::Relieve(stage)`. Re-sample `memory.snapshot()` immediately after running `stage`; if recovered, clear pause; otherwise advance `next_relief_stage` (and when all stages are exhausted, arm `cooldown_until_ms = now + cooldown_ms`).
    3. Else if `now < cooldown_until_ms` → stay paused and wait `poll_ms` (keeping recovery polling responsive on every tick).
    4. Else (`now >= cooldown_until_ms`) → **automatically grant one crawl window**: set `crawl_active = true`, clear `MemoryPressure` for this window, double `cooldown_ms` for the next cycle up to `MAX_PRESSURE_COOLDOWN_MS` (`30_000` ms), emit `memory_pressure.resumed { reason: "crawl_cooldown" }`.
  - While `crawl_active` is true:
    - `Governor::hint()` clamps `indexing_max_batch_size` to `min(cap, CRAWL_MAX_BATCH_SIZE = 4)` and `indexing_max_batch_tokens` to `min(cap, CRAWL_MAX_BATCH_TOKENS = 1024)` and sets `shrink_arena = true`.
    - `FileLaneExecutor::semantic_windows_batch` runs **one** micro-window, commits it, and calls `governor.note_indexing_window_completed(snapshot)`.
    - On `note_indexing_window_completed` when `crawl_active` was true: clear `crawl_active`; if recovered, reset `cooldown_ms = INITIAL_PRESSURE_COOLDOWN_MS` and stay resumed; if still under pressure, re-enter `MemoryPressure` at Stage 1 so the indexing session is dropped between crawl windows and the next bounded cooldown begins.
- **Liveness invariant:** Under any finite backlog and any permanently elevated memory pressure, the semantic lane provably commits at least one micro-window every `≤ 30 s` until `pending == 0`, with zero user interaction and zero app restarts, while fast-lane indexing and search remain completely unblocked.

### Rejected alternatives

| Alternative | Why rejected |
|---|---|
| Keep a hardcoded `1.75 GB` or `2.0 GB` runtime ceiling on all machines | Treats a 64 GB workstation with 41 GB free RAM identically to an 8 GB laptop; causes needless throttling/pauses under WebGPU + 1 GiB SQLite mmap. `1.75 GB` belongs as the **floor** and the CPU `sdc-m` benchmark gate, not a fixed runtime ceiling. |
| Set an unguarded flat `20 GB` ceiling without an available-RAM guard | Risks OOM/swap-death on 8 GB laptops running Chrome/Teams alongside PDF/OCR extraction. Scaling by `25%` of host RAM (floor `1.75 GB`, cap `16 GB`) + low-available-RAM guard gives big machines full headroom while keeping small laptops safe. |
| Lower `READER_MMAP_BYTES` from `1 GiB` to `256 MiB` | Regresses `2026-12-05-sota-vector-and-storage-engine` S2.5 / ADR-0066, which raised the window to `1 GiB` specifically to eliminate VFS `pread` stalls on 270–350+ MB v11 databases (and saves 0 MB on a 246 MB DB). Keeping `1 GiB` while closing idle readers via `Store::relieve_memory_pressure()` only under pressure gets the best of both worlds. |
| Measure `PrivateUsage` instead of `WorkingSetSize` on Windows | Empirically disproven on `b8d3986`: `PrivateUsage` was `3,382 MiB` while `WorkingSetSize` was `1,458–1,715 MiB` under WebGPU/D3D12. |
| Drop the query session unconditionally on every pressure event | Hurts search latency unnecessarily when Stage 1 or Stage 2 suffices. Gating Stage 3 behind Stage 1–2 failure AND `!query_active()` keeps search warm in the common case while guaranteeing recovery when WebGPU/Dawn pins memory. |

## Waves

### Wave 1 — ADR-0071 and Spec Amendments

- [x] S1.1 Write and get accepted **ADR-0071** (*Dynamic host-RAM memory budget, footprint reduction, escalating relief, and guaranteed indexing liveness*, superseding ADR-0064 decisions 2, 3, and 5 and decoupling runtime ceilings from the `R3 = 1.75 GB` benchmark floor); update `docs/adr/0064-memory-pressure-relief.md` status line and `docs/adr/README.md`.
- [x] S1.2 Amend `SPEC-0001` (§5.3 `unsafe` audit for `GlobalMemoryStatusEx` in `seeky-engine` and `trim_process_memory`), `SPEC-0005` (R31 shared `PrepackedWeights` and per-run arena shrinkage), `SPEC-0007` (R31 dynamic host-RAM ceiling with 1.75 GB floor + available-RAM guard, R50 escalating 3-stage relief, new R55 bounded-cooldown crawl-mode liveness invariant, §6.1 named tests), `SPEC-0010` (R48 lazy/pressure-releasable reranker note), and `SPEC-0017` (`memory_pressure.*` redacted diagnostic events); update `docs/specs/README.md`.

**Acceptance:** ADR-0071 accepted (maintainer or delegated ADR-0029 reviewer); all amended specs consistent with each other and ADR-0071; `python tools/spec-tests/spec_tests.py --check` and `python tools/plan-status/plan_status.py --check` pass.
**Tests:** Spec/plan validator checks (`spec_tests.py --check`, `plan_status.py --check`); new requirement R55 recorded as Open until Wave 4 implements its named tests.

### Wave 2 — Real Memory Footprint Reduction (`seeky-infer`, `seeky-store`, `seeky-engine`)

- [x] S2.1 Share `ort::PrepackedWeights` across `query` and `indexing` sessions (and lazy rebuilds) of `OrtTextEmbedder` in `crates/seeky-infer/src/{session.rs, runtime.rs, embedder.rs}`.
- [x] S2.2 Add fail-open per-run ORT arena shrinkage (`memory.enable_memory_arena_shrinkage`) to `SessionRunner` / `OrtSessionRunner` and invoke it from `OrtTextEmbedder::embed_passages` when soft pressure or pressure latch is active (plumbed through `GovernorHint` / `EmbedderPowerHint`).
- [x] S2.3 Add `WriteCommand::ShrinkMemory` (`PRAGMA shrink_memory;`) in `crates/seeky-store/src/writer.rs` and expose `Store::relieve_memory_pressure(&self)` in `crates/seeky-store/src/lib.rs` (closing idle `ReaderPool` connections + shrinking writer cache while keeping `READER_MMAP_BYTES = 1 GiB` intact; rebase cleanly after `2026-12-05-lexical-query-pruning-and-nfc` merges).
- [x] S2.4 Make the cross-encoder reranker lazy, idle-releasable, and pressure-releasable (`crates/seeky-engine/src/{rerank.rs, engine.rs}`): validate pack metadata at startup without loading weights until first search, reload off the Instant/Refined critical path, and add `release_idle_reranker()` + idle eviction.

**Acceptance:** `OrtTextEmbedder` constructs both sessions from one shared `PrepackedWeights` container; indexing batches under soft pressure pass arena-shrinkage run options fail-open; `Store::relieve_memory_pressure` closes idle readers and runs `PRAGMA shrink_memory` without touching `READER_MMAP_BYTES = 1 GiB`; startup with a provisioned reranker leaves the reranker slot unloaded (`ComponentStatus::Ready`) until searched and releases it cleanly on demand.
**Tests:** Written first:
- `text_embedder_shares_prepacked_weights_across_sessions_and_rebuilds` (unit, `seeky-infer`, SPEC-0005-R31)
- `indexing_session_requests_arena_shrinkage_under_soft_pressure` (unit, `seeky-infer`, SPEC-0005-R31)
- `store_relieve_memory_pressure_closes_idle_readers_and_shrinks_writer` (unit, `seeky-store`)
- `reranker_stays_unloaded_at_startup_and_reloads_after_pressure_release` (integration, `seeky-engine`, SPEC-0010-R48)
- `reranker_lazy_load_never_blocks_instant_or_refined_search` (integration, `seeky-engine`, SPEC-0010-R45/R48)

### Wave 3 — Host-RAM Snapshot, Audited OS Trim & 3-Stage Escalating Relief Hook

- [x] S3.1 Add `MemorySnapshot` (process RSS + host total/available RAM via audited `GlobalMemoryStatusEx` on Windows and `/proc/meminfo` on Linux) and audited `trim_process_memory()` (`SetProcessWorkingSetSizeEx` on Windows, `malloc_trim(0)` on glibc Linux, no-op elsewhere; zero new dependencies) in `crates/seeky-engine/src/extraction.rs` and `crates/seeky-engine/src/indexing/mod.rs`.
- [x] S3.2 Upgrade `LaneExecutor::on_memory_pressure` (`crates/seeky-engine/src/indexing/{mod.rs, lanes.rs}`, `crates/seeky-engine/src/engine.rs`) to execute `PressureReliefStage::{IndexingAndStore, RerankerAndTrim, IdleEmbedderAndTrim}`, strictly gating Stage 3 on `!control.query_active()`, returning a structured `PressureReliefOutcome`.

**Acceptance:** `ProcessMemory::snapshot()` reports nonzero process and host RAM on Windows/Linux; `trim_process_memory()` compiles and passes safely on Windows, Linux, and macOS with `clippy -D warnings`; each relief stage runs only its designated actions, is idempotent, never loads a missing model, and never drops the embedder while a search query is active.
**Tests:** Written first:
- `process_memory_snapshot_reads_host_ram_on_supported_platforms` (unit, `seeky-engine`, SPEC-0001-R6)
- `trim_process_memory_succeeds_without_error` (unit, `seeky-engine`, SPEC-0001-R6)
- `stage1_relief_releases_indexing_ocr_and_store_without_touching_reranker_or_query` (unit, `seeky-engine`, SPEC-0007-R50)
- `stage2_relief_releases_idle_reranker_and_trims_memory` (unit, `seeky-engine`, SPEC-0007-R50)
- `stage3_relief_releases_idle_embedder_only_when_no_query_is_active` (unit, `seeky-engine`, SPEC-0007-R50)

### Wave 4 — Dynamic Ceiling, Liveness-Preserving Governor, Scheduler Integration & Telemetry

- [x] S4.1 Implement dynamic host-RAM ceiling computation (`1.75 GB` floor, `25%` of host RAM capped at `16 GB`, explicit override support), host available-RAM guard, and the `Clock`-driven escalating relief + bounded-cooldown crawl-mode state machine in `crates/seeky-core/src/indexing.rs` and `crates/seeky-engine/src/indexing/governor.rs`.
- [x] S4.2 Wire `memory.snapshot()`, `governor.memory_pressure_step`, and crawl-window batch clamping into `Scheduler::lane_loop` (`crates/seeky-engine/src/indexing/scheduler.rs`) and `FileLaneExecutor::semantic_windows_batch` (`crates/seeky-engine/src/indexing/lanes.rs`), emitting redacted `memory_pressure.entered`, `memory_pressure.relief`, and `memory_pressure.resumed` tracing events (`SPEC-0017`).
- [x] S4.3 Add end-to-end deterministic liveness tests, dynamic-ceiling table tests, property tests, and telemetry redaction tests proving: (a) a 64 GB host never throttles or pauses at 1.75–3.5 GB RSS while available RAM is healthy, (b) low host available RAM triggers protective relief even below process ceiling, and (c) even under a permanently elevated memory floor (`used_bytes > ceiling` forever), the semantic lane automatically drains 100% of pending jobs via crawl windows without user action while fast-lane indexing and search remain unblocked.

**Acceptance:** All SPEC-0007-R31/R50/R55 tests pass deterministically under `FakeClock` (zero real sleeps); property test confirms zero absorbing deadlock states; redacted telemetry contains zero paths or document content.
**Tests:** Written first:
- `dynamic_memory_ceiling_scales_with_host_ram_and_respects_floor_and_cap` (unit, `seeky-core`, SPEC-0007-R31)
- `high_ram_host_never_pauses_at_floor_when_available_ram_is_healthy` (unit, `governor.rs`, SPEC-0007-R31)
- `low_host_available_ram_triggers_and_recovers_memory_pressure` (unit, `governor.rs`, SPEC-0007-R31)
- `memory_pressure_escalates_stages_only_until_recovered` (unit, `governor.rs` / `scheduler.rs`, SPEC-0007-R50)
- `memory_pressure_resumes_automatically_in_crawl_mode_when_floor_stays_high` (integration, `scheduler.rs`, SPEC-0007-R55)
- `crawl_mode_clamps_batch_caps_and_releases_between_windows` (unit, `governor.rs` / `lanes.rs`, SPEC-0007-R55)
- `crawl_mode_drains_backlog_under_permanent_ceiling_violation_without_user_action` (integration, `scheduler.rs`, SPEC-0007-R55)
- `crawl_mode_resets_backoff_once_memory_recovers` (unit, `governor.rs`, SPEC-0007-R55)
- `governor_memory_state_machine_never_deadlocks` (proptest, `governor.rs`, SPEC-0007-R55)
- `memory_pressure_events_emit_redacted_diagnostics` (unit, `scheduler.rs`, SPEC-0017)

### Wave 5 — Benchmark Verification, Green Suite, and Closeout

- [ ] S5.1 Run `seeky-bench perf` (`sdc-s` / `sdc-m`, CPU-only and WebGPU arm where provisioned) measuring R1 idle RSS, R3 peak RSS (verifying `≤ 1.75 GB` on CPU `sdc-m`), I3 indexing throughput, S1/S2/S5/S6 search latencies, pressure relief counts, and `CPUExecutionProvider.use_arena = 0` ablation; commit report at `docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md`.
- [x] S5.2 Run the full `AGENTS.md §5` hardware-free green suite (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, frontend build/unit/theme/i18n checks), mark SPEC-0007-R55 Implemented, update `CHANGELOG.md` under `Unreleased`, queue live-corpus desktop verification in `docs/plans/maintainer-queue.md`, and set plan status to `done`.

**Acceptance:** Every `AGENTS.md §5` check green; benchmark report committed with paired CIs proving R1/R3/I3/S1/S2/S5/S6 compliance (or documenting any tradeoff explicitly per §4.5); zero personal data or paths in diff.
**Tests:** Full workspace suite + `seeky-bench perf` report (`docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md`).

## Affected files and modules

- **Docs & governance:**
  - `docs/adr/0071-memory-footprint-and-pressure-liveness.md` (new)
  - `docs/adr/0064-memory-pressure-relief.md` (status line only)
  - `docs/adr/README.md` (shared — update on merge if parallel PR active)
  - `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (§5.3)
  - `docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md` (R31)
  - `docs/specs/SPEC-0007-indexing-pipeline.md` (R31, R50, R55, §5.8, §6.1)
  - `docs/specs/SPEC-0010-ranking-pipeline.md` (R48 note — coordinate with `2026-12-05-lexical-query-pruning-and-nfc`)
  - `docs/specs/SPEC-0017-local-diagnostics-and-logging.md` (`memory_pressure.*` events)
  - `docs/specs/README.md` (shared)
  - `docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md` (new)
  - `CHANGELOG.md` (shared)
- **Crates:**
  - `crates/seeky-core/src/{indexing.rs, infer.rs}` (`GovernorCeilings::effective_memory_ceiling_for`, `EmbedderPowerHint` additive `shrink_arena: bool` with `Default = false` — backward compatible)
  - `crates/seeky-infer/src/{session.rs, runtime.rs, embedder.rs}` (shared `PrepackedWeights`, per-run arena shrinkage)
  - `crates/seeky-store/src/{writer.rs, lib.rs}` (`WriteCommand::ShrinkMemory`, `Store::relieve_memory_pressure`, keeping `reader.rs`'s `1 GiB` `READER_MMAP_BYTES` intact — coordinate S2.3 with `2026-12-05-lexical-query-pruning-and-nfc`)
  - `crates/seeky-engine/src/{extraction.rs, rerank.rs, engine.rs}` (`MemorySnapshot`, `trim_process_memory`, lazy/releasable reranker, Stage 1–3 wiring)
  - `crates/seeky-engine/src/indexing/{mod.rs, governor.rs, lanes.rs, scheduler.rs}` (dynamic ceiling, available-RAM guard, escalating relief trait, crawl-mode state machine, redacted telemetry)
- **Public contracts (`AGENTS.md §4.2`):**
  - **No Tauri command, event schema, SQLite schema, settings key, or UI wire contract changes.** Existing `GovernorCeilings` JSON/TypeScript shape (`memory_ceiling_bytes: 0` = dynamic default, `> 0` = explicit override), `PauseReason::MemoryPressure`, and `ComponentStatus::Ready` / `Active` contracts are preserved unchanged.
  - Additive internal/crate APIs: `GovernorCeilings::effective_memory_ceiling_for(u64)`, `MemoryGauge::snapshot(&self)` (defaulted), `Store::relieve_memory_pressure(&self)`, `EmbedderPowerHint::shrink_arena` (default `false`), `LaneExecutor::on_memory_pressure` (internal to `seeky-engine`). Existing callers and persisted databases remain 100% compatible.

## Risks and rollback

| Risk | How it would show | Mitigation / Rollback |
|---|---|---|
| `PrepackedWeights` behaves unexpectedly with WebGPU EP (weight ownership or device mismatch) | WebGPU session creation fails or fails load-time parity | Attach `PrepackedWeights` only when both sessions share the same `ProviderKind` (and verify on WebGPU in S5.1; trivially guarded to CPU-only if WebGPU EP rejects shared container). |
| `memory.enable_memory_arena_shrinkage` adds per-batch latency or is rejected by an EP | Higher p95 batch time in S5.1 or ORT run error | Fail-open fallback to plain `session.run` on unsupported key; only enabled when soft pressure (`> 80%` of dynamic ceiling or low host available RAM) or latch is active, never on the query session. |
| Lazy reranker adds latency to the first search after startup or pressure release | First query emits `Refined` without `Reranked` while warming up | Single-flight background warm-up keeps Stage 1 (`Instant`) and Stage 2 (`Refined`) completely unblocked (`SPEC-0010-R48`); subsequent queries are warm. Revertible by restoring eager load in `activate_installed_reranker`. |
| `SetProcessWorkingSetSizeEx` / `malloc_trim` causes brief page-fault spike | Slight latency bump on the next batch | Executed strictly in Stage 2/3 *after* real memory has already been freed and only when Stage 1 alone failed to recover; never called on the hot path. |
| Crawl mode makes slow progress on a heavily loaded 8 GB laptop | Indexing progresses at 4 passages per cooldown window instead of full speed | Strictly superior to permanent 0/s deadlock; exponential backoff caps at 30 s and resets immediately as soon as memory recovers. Every wave lands in clean per-step commits and can be reverted individually. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should `CPUExecutionProvider.use_arena = 0` be enabled by default on indexing sessions in addition to `memory.enable_memory_arena_shrinkage`? | A: Keep CPU arena on and shrink on pressure; B: Disable CPU arena on indexing sessions permanently | Measure both arms in S5.1 (`seeky-bench perf`) and lock the winner per ADR-0064/ADR-0071 evidence rule | S5.1 only (does not block Waves 1–4) |

## Decisions

*(None yet — decisions made during execution are appended here newest first.)*

## Log

- 2026-12-05 — llm:gemini-4-neon — plan written from live release `b8d3986` forensic log and process memory telemetry; updated to keep `1 GiB` SQLite reader mmap intact and scale the runtime memory ceiling dynamically from host RAM with `1.75 GB` as the floor.
- 2026-12-05 — llm:gemini-4-neon — approved by maintainer; S1.1 completed (ADR-0071 written and indexed, ADR-0064 status updated, R53 renumbered to R55 because SPEC-0007 already uses R53/R54 for ADR-0066). Next: S1.2.
- 2026-12-05 — llm:gemini-4-neon — S1.2 completed (SPEC-0001/0005/0007/0010/0017 amended; Wave 1 complete). Next: S2.1.
- 2026-12-05 — llm:gemini-4-neon — S2.1 completed (`SharedWeights` / `ort::PrepackedWeights` shared across query, indexing, and lazy rebuilds in `seeky-infer`; unit test + clippy green). Next: S2.2.
- 2026-12-05 — llm:gemini-4-neon — S2.2 completed (fail-open per-run ORT arena shrinkage via `TextEmbedder::set_indexing_arena_shrink` and `OrtSessionRunner` `RunOptions`; unit test + clippy green). Next: S2.3.
- 2026-12-05 — llm:gemini-4-neon — S2.3 completed (`WriteCommand::ShrinkMemory` + `Store::relieve_memory_pressure()`, preserving `READER_MMAP_BYTES = 1 GiB`; unit test + clippy green). Next: S2.4.
- 2026-12-05 — llm:gemini-4-neon — S2.4 completed (lazy/pressure-releasable reranker in `seeky-engine`, non-blocking single-flight warmup on search; Wave 2 complete). Next: S3.1.
- 2026-12-05 — llm:gemini-4-neon — S3.1 completed (`MemorySnapshot` with host total/available RAM + audited `trim_process_memory()` in `extraction.rs`; tests + clippy green). Next: S3.2.
- 2026-12-05 — llm:gemini-4-neon — S3.2 completed (3-stage `PressureReliefStage` escalating relief hook in `LaneExecutor`, `FileLaneExecutor`, and `engine.rs`, gating Stage 3 on `!query_active()`; Wave 3 complete). Next: S4.1.
- 2026-12-05 — llm:gemini-4-neon — S4.1–S4.3 completed (dynamic host-RAM ceiling with 1.75 GB floor / 16 GB cap, host available-RAM guard, bounded-cooldown crawl-mode liveness state machine, redacted `memory_pressure.*` events, deterministic & proptest suite green; Wave 4 complete). Next: Wave 5 verification and closeout.
- 2026-12-05 — llm:gemini-4-neon — S5.2 completed (full `AGENTS.md §5` hardware-free workspace suite green: `spec_tests.py`, `plan_status.py`, `cargo fmt`, `cargo clippy` with/without `hw-tests`, `cargo deny check`, `cargo test --workspace`; `CHANGELOG.md` updated; S5.1 physical-hardware benchmark queued in `maintainer-queue.md`; handed off as `Owner: unassigned` ready for PR merge).
