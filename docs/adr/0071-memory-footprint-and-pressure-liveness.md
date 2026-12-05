# ADR-0071 — Dynamic host-RAM memory budget, footprint reduction, escalating relief, and guaranteed indexing liveness

- **Status:** Accepted (maintainer directive, 2026-12-05)
- **Date:** 2026-12-05
- **Related:** [ADR-0064](0064-memory-pressure-relief.md) (supersedes decisions 2, 3, and 5 and decouples the runtime ceiling from the `R3` benchmark gate; preserves `R3 = 1.75 GB` on CPU `sdc-m`, full-speed non-bypass, and no user-facing override), [ADR-0066](0066-compact-sqlite-v11-storage.md) (keeps `READER_MMAP_BYTES = 1 GiB` intact), [ADR-0027](0027-progressive-reranking-budget.md), [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md); SPEC-0001 §5.3, SPEC-0005-R31, SPEC-0007-R31/R50/R55, SPEC-0010-R48, SPEC-0017.

## Context

Field testing on release build `b8d3986` (after ADR-0064 / PR #180 and ADR-0066 / PR #182 landed) with a ~5,440-file / 148,000-passage corpus on a 64 GB Windows workstation (`ram_total_mb=65230`, `ram_available_mb=41365`, WebGPU EP active) reproduced a **permanent `paused: memory pressure` stall at 2.4% semantic coverage**. Redacted diagnostic logs (`seeky.2026-12-05.log`) and live process telemetry proved four root causes:

1. **A CI benchmark budget (`R3 = 1.75 GB`) was wired directly as a hardcoded runtime ceiling on every machine.** On a 64 GB host with 41.3 GB free RAM, Seeky paused indexing at 2.4% while using only 2.6% of system memory.
2. **Avoidable resident bloat (~1.45–1.72 GiB WS; 4.54 GiB peak WS; 3.38 GiB private commit):**
   - `OrtTextEmbedder` created two separate ONNX Runtime sessions (`query` and `indexing`) without sharing `ort::PrepackedWeights`.
   - `activate_installed_reranker()` eagerly loaded the 153 MB cross-encoder (`hs-rerank-1`) plus a second 32.8 MB `tokenizer.json` (~300–450 MB resident) at startup and on provider-pack install even when zero searches had occurred, and never released it on idle or pressure.
   - `OrtSessionRunner::run` never invoked ORT per-run arena shrinkage (`memory.enable_memory_arena_shrinkage`).
3. **ADR-0064's single-stage relief freed only 26 MiB under WebGPU (`1,723 → 1,697 MiB`)**, leaving the process 195 MiB above the `1,502 MiB` recovery threshold (`90%` of `1.75 GB`). Dropping the whole embedder slot via a manual Full-Speed toggle freed `252 MiB` (`1,697 → 1,445 MiB`).
4. **The governor state machine had an absorbing deadlock state:** once the indexing and OCR sessions were `None`, every subsequent `poll_ms` tick was a no-op with no escalation and no automatic recovery path.

P4 demands both a lean, measured footprint (`R3 ≤ 1.75 GB` on CPU `sdc-m`) and reliable desktop usability without user workarounds or restarts.

## Decision

1. **Decouple the runtime memory ceiling from the `R3` benchmark gate; `1.75 GB` becomes the floor.**
   - `R3 ≤ 1,750,000,000` bytes (1.75 GB decimal) remains the locked CPU-only `sdc-m` peak-RSS gate in `seeky-bench`.
   - At runtime, when `GovernorCeilings.memory_ceiling_bytes == 0` (the default), the effective process ceiling scales dynamically with host physical RAM:
     `clamp(host_total_bytes / 4, 1_750_000_000, 16_000_000_000)`
     (yielding `1.75 GB` floor on `< 7 GB` or unknown hosts, `2.0 GB` on 8 GB, `4.0 GB` on 16 GB, `8.0 GB` on 32 GB, and `16.0 GB` on 64 GB). An explicit `memory_ceiling_bytes > 0` continues to override for deterministic tests and benchmarks.
   - A real **host available-RAM guard** complements the process ceiling: pressure also activates when host available RAM falls below `clamp(host_total_bytes / 10, 512 MiB, 2 GiB)` and clears once host available RAM rises above `1.5×` that reserve (and process RSS is below `memory_recovery_percent` of the dynamic ceiling).
   - Windows process sampling remains `WorkingSetSize` (not `PrivateUsage`, which was measured at `3.38 GiB` under WebGPU/D3D12 virtual staging pools).

2. **Reduce avoidable resident memory across `seeky-infer`, `seeky-store`, and `seeky-engine`.**
   - `OrtTextEmbedder` shares a single `ort::PrepackedWeights` container across its `query` and `indexing` sessions (and lazy rebuilds) when both sessions share the same provider.
   - `OrtSessionRunner` supports fail-open per-run ORT arena shrinkage (`RunOptions::set("memory.enable_memory_arena_shrinkage", "cpu:0;gpu:0" | "cpu:0")`), enabled on indexing batches whenever soft pressure (`> 80%` of the dynamic ceiling or low host available RAM) or the pressure latch is active.
   - `READER_MMAP_BYTES` stays at **`1 GiB`** (preserving ADR-0066 / S2.5 search latency). `Store::relieve_memory_pressure()` closes idle `ReaderPool` connections and runs `PRAGMA shrink_memory;` on the single store writer only during a pressure event.
   - The cross-encoder reranker (`hs-rerank-1`) is **lazy, idle-releasable, and pressure-releasable**: startup/pack activation validates manifest availability (`ComponentStatus::Ready`) without pinning model weights until first search; first-search loading runs off the Stage 1 (`Instant`) and Stage 2 (`Refined`) critical path (`SPEC-0010-R48`); idle eviction (120 s) and Stage 2 pressure release drop the loaded instance while keeping `Ready` status.

3. **Three-stage escalating memory-pressure relief** (supersedes ADR-0064 decision 2).
   - **Stage 1 (`IndexingAndStore`):** release indexing ORT session, release OCR session, run `Store::relieve_memory_pressure()`.
   - **Stage 2 (`RerankerAndTrim` — only if still under pressure after Stage 1):** release idle reranker and call audited `trim_process_memory()` (`SetProcessWorkingSetSizeEx` on Windows; `malloc_trim(0)` on glibc Linux; no-op elsewhere; zero new crate dependencies).
   - **Stage 3 (`IdleEmbedderAndTrim` — only if still under pressure after Stage 2 and `!query_active`):** drop the idle cached embedder slot (`*engine = None`, freeing query session + tokenizer + EP pools) and call `trim_process_memory()`. Instant/Lexical search stays unblocked (<10 ms) and dense reloads lazily on the next search.

4. **Guaranteed automatic liveness via bounded-cooldown crawl mode** (supersedes ADR-0064 decision 3's recovery path).
   - The 80% soft / 70% relax batch-cap latch remains, evaluated against the **dynamic** ceiling (and active low-available-RAM guard).
   - If pressure remains active even after all 3 relief stages, the governor never parks indefinitely: using the injected `Clock`, it waits a bounded exponential cooldown (`5 s → 10 s → 20 s`, capped at `30 s`) while continuing to poll for early recovery, then automatically grants **one micro-window in crawl mode** (`CRAWL_MAX_BATCH_SIZE = 4` passages, `CRAWL_MAX_BATCH_TOKENS = 1_024` tokens, with arena shrinkage). After the window commits, if pressure is still active, the governor re-enters Stage 1 relief and arms the next bounded cooldown; if recovered, backoff resets immediately.
   - Redacted diagnostic events (`memory_pressure.entered`, `memory_pressure.relief`, `memory_pressure.resumed`) record pressure transitions without paths or content (`SPEC-0017`).

5. **Unchanged rules from ADR-0064:** Full speed never bypasses memory pressure; there is no user-facing "ignore memory pressure" or ceiling override toggle; the `CPUExecutionProvider.use_arena = 0` indexing ablation remains benchmark-gated in Wave 5.

## Consequences

- High-RAM workstations (16–64 GB) no longer suffer nuisance throttling or pauses at 1.75 GB while abundant RAM is free, and `1 GiB` SQLite reader mappings stay intact for fast search.
- Constrained laptops (8 GB) remain protected by both the 2.0 GB dynamic ceiling (1.75 GB floor) and the host available-RAM guard, with real footprint reductions (~300–450 MB saved from lazy reranking + shared prepacked weights + arena shrinkage).
- Permanent `paused: memory pressure` stalls are mathematically impossible: the semantic lane always resumes automatically and drains to 100% without user interaction or restart.
- Forbidden: wiring `R3` as a hardcoded ceiling on high-RAM hosts; introducing an absorbing pause state with no automatic recovery; dropping `READER_MMAP_BYTES` below `1 GiB` without a new storage ADR; dropping an actively serving embedder while `query_active()` is true.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep hardcoded `1.75 GB` or `2.0 GB` ceiling on all hardware | Starves 16–64 GB machines with gigabytes of free RAM while still risking deadlocks on larger corpora. |
| Flat `20 GB` ceiling with no available-RAM guard | Risks OOM/swapping on 8 GB laptops running browsers and productivity apps alongside indexing. |
| Lower `READER_MMAP_BYTES` from `1 GiB` to `256 MiB` | Regresses ADR-0066 / S2.5 search latency and saves 0 MB on databases smaller than 256 MB. |
| Measure `PrivateUsage` on Windows | Live `b8d3986` telemetry showed `3.38 GiB` private commit under WebGPU/D3D12 (over 2× WorkingSet), causing immediate false pauses. |

## Evidence

- Live `b8d3986` redacted log (`seeky.2026-12-05.log`) and process counters: `ram_total_mb=65230`, `ram_available_mb=41365`, `1,723 → 1,697 MiB` (26 MiB relief), `1,697 → 1,445 MiB` (252 MiB on full embedder drop), `Private_MB=3,382.7`, `PeakWS_MB=4,539.9`.
- Plan [`2026-12-05-memory-footprint-and-pressure-liveness`](../plans/2026-12-05-memory-footprint-and-pressure-liveness/plan.md) and its Wave 5 `seeky-bench perf` report (`docs/benchmarks/results/2026-12-05-memory-footprint-and-pressure-liveness/report.md`).
