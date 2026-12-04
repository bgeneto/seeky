# Indexing Responsiveness, OCR Scheduling, Status UX, and Provider Speed-Test Plan

**Status:** Draft (revision 2, after code review) — supporting design note; each workstream becomes a work package in [`seeky-implementation-plan.md`](../archive/plans/seeky-implementation-plan.md) §15.3, which stays the single active plan  
**Date:** 2026-12-04  
**Baseline Commit:** `716b0236` (`fix(provision): unify download progress across the desktop`)  
**Scope:** Bug fixes and targeted spec amendments across `seeky-core`, `seeky-store`, `seeky-infer`, `seeky-engine`, and `apps/desktop`  
**Principles:** P1 (CPU-first), P2 (NPU/GPU-ready with CPU parity & fallback), P3 (Local-first, privacy-safe), P4 (Performance-first — measure every change), P5 (Multilingual en/pt), P7 (Benchmark-driven), P8 (Model-agnostic core)

---

## 1. Problem Statement and Measured Evidence

Field investigation of a populated two-root Windows workstation (`20` logical cores, `64 GiB` RAM, NVIDIA RTX 3090 24 GB, `6,199` indexed files, `145,407` passages, `167` image-only PDFs) using `%LOCALAPPDATA%\ai.seeky.desktop\logs\seeky.2026-12-04.log` and `%APPDATA%\ai.seeky.desktop\cache\providers\measurements.json` revealed two tightly coupled groups of defects:

### Group A — Startup Indexing Stall, High CPU, `0/s` Speed, and Stuck Footer

| Observed Symptom | Proven Root Cause | Evidence |
|---|---|---|
| High CPU immediately on every restart while semantic embedding appears stuck for 3–4 minutes, then suddenly accelerates | **OCR priority inversion on every startup.** `activate_installed_ocr()` → `install_ocr_engine()` → `reenqueue_ocr_candidates()` (`crates/seeky-engine/src/indexing/scheduler.rs:432-473`) re-enqueues all remaining image-only PDFs with `JobTrigger::CapabilityReady` (`BAND_RECONCILE = 3`, `aging_floor = BAND_USER_OPEN = 0`). Coalescing (`crates/seeky-store/src/jobs.rs:60-81`) rewrites each pending row's trigger from `BulkScan` to `CapabilityReady` and its stored priority to `min(old, 3)` while keeping the old `enqueued_at`, so every OCR PDF ages straight to **Priority 0** ahead of all ~4,900 normal text `BulkScan` files (floored at **Priority 1**). A second, compounding cause: `claim()` (`crates/seeky-engine/src/indexing/scheduler.rs:1413-1460`) fetches a `ready_window` of 64 rows ordered by **stored** priority (`jobs.rs` `ORDER BY j.priority, j.enqueued_at, j.id`) and applies aging only in memory afterwards, so 167 rows at stored priority 3 fill the whole window and no stored-priority-4 text row is even a candidate. | Log `15:42–15:45Z`: coverage crawled `17,680/145,407 → 17,858/145,585 → 17,958/145,685` (numerator and denominator growing identically at `0.15–0.23 files/s` from CPU OCR). Once OCR drained at `15:45Z`, normal text embedding immediately ran at **`6.72 files/s` and `3,830–4,620 passages/min` (~77/s)**. |
| Speed shows `0/s` and semantic coverage looks frozen for minutes while `1 in flight` pegs CPU | **All-or-nothing 500-page OCR passes + job-only 10 s rate meter + no OCR visibility.** `OcrPass::run()` (`crates/seeky-engine/src/indexing/ocr.rs:814-945`) processes up to `max_pages_per_pass = 500` pages at `300 DPI` before writing a single passage to SQLite. `RateMeter` (`crates/seeky-engine/src/indexing/rate.rs:20, 88-112`) counts only *completed files* in a 10 s window, so any file taking >10 s displays `0/s` with zero indication that OCR is running. | Screenshot at `12:43 PM`: `Semantic: 4,968 pending · 1 in flight · 0 failed · 0/s`, `5,077 of 132,804 embedded (3.8%)`. |
| Bottom-left status bar permanently says `"Watching · applying changes…"` until the entire backlog reaches 0 | **Unwired v1→v2 status bar fallback.** `App.tsx:455, 706-715` activates the busy branch whenever `health.indexing` is `true` (wired to v2 `lanes_active`), but the v2 scheduler's bulk and background work never emits `index-progress` (`progress` stays `null`; the only emitters are the explicit root-reindex path at `engine.rs:3181, 3218`), and `health.current_file` is never set to `Some(...)` anywhere in the codebase (`engine.rs:3169, 3198, 3233` only clear it to `None`). | `rg "current_file\|index_progress"`: no scheduler emitter; only the explicit reindex path emits the v1 event. |
| Aggressive background CPU load even in `DEFAULT` mode | `default_indexing_threads()` (`crates/seeky-core/src/infer.rs:720-730`) uses `available_parallelism() / 2` (10 threads on a 20-thread CPU), and OCR loads with `session_config_for()` (`engine.rs:2651`) rather than the governor hint. | Log `15:42:16Z`: `physical_cores=20 logical_cores=20`, OCR & embedder both on CPU with 10 threads. |

### Group B — Unreliable "Test speed (CPU vs GPU)" Benchmark and Broken `Auto` GPU Selection

| Observed Symptom | Proven Root Cause | Evidence |
|---|---|---|
| OCR **never** uses WebGPU in `Auto` mode even when GPU wins by +43% | **Indexing-only component evaluated as dual-workload.** `load_installed_ocr_inner()` (`engine.rs:2639-2652`) calls `session_decision_for()` + `decision.shared_policy()`. `session_decision()` (`crates/seeky-engine/src/provider.rs:361-405`) always evaluates `Workload::Query` first. OCR never measures `Query` → `Query` refuses WebGPU with `NotMeasured` → picks `CPU`. Then `shared_policy()` returns `CPU` when indexing is paused (`self.policy = Query = CPU`) *and* returns `CPU` when indexing is running (`is_split() == true` because `Query = CPU ≠ Indexing = WebGPU`). It is mathematically impossible for OCR to select WebGPU under `Auto`. | `measurements.json` (`16:01:12Z`): OCR WebGPU `43.90/s` vs CPU `30.63/s` (+43%). Log (`16:01:14Z`): `provider refused ... model_id="ocr/ppocrv6-tiny" reason=NotMeasured workload=Query` → `provider selected ... cpu/native/0`. |
| Running the speed test while indexing is paused forces `bekko-a8m` Indexing to CPU even when WebGPU wins | `session_decision_for()` (`engine.rs:1102`) sets `indexing_running = (mode != Paused)`. When paused, `session_decision()` skips `Workload::Indexing` and installs a CPU placeholder — and `IndexControl::set_mode()` (`control.rs:40-60`) never invalidates/rebuilds the embedder when indexing is resumed. | Log (`16:00:53Z`): immediately after Run 2 reported `Indexing: WebGPU (+50%)`, `bekko-a8m` loaded `Indexing` on `cpu/native/0`. |
| OCR speed test dramatically understates RTX 3090 vs CPU | **Blank white 640×480 test image.** `benchmark.rs:335-342` passes `vec![255u8; 640 * 480 * 3]`. The DB detector finds `0` text boxes, so **the CTC recognizer (`rec`) — most of real OCR compute — never executes once**. | `crates/seeky-infer/src/benchmark.rs:337`; `crates/seeky-infer/src/ocr_detrec/mod.rs:256-274`. |
| Embedder indexing speed test makes an RTX 3090 look 3× slower than CPU | **Tiny 8-sentence micro-batch.** `PROBE_PASSAGES` (`benchmark.rs:23-32`) is 8 short ~35-word sentences (~9 ms total on CPU = `893/s`, vs ~70/s real indexing throughput on full chunks). At 9 ms, WebGPU command launch/readback latency (~20 ms) dominates over compute. | `measurements.json`: CPU `892.9/s` (`8.96 ms`) vs WebGPU `285.5/s` (`28.0 ms`). |
| Back-to-back speed tests swing by 2.25×–3× (`CPU +49%` → `WebGPU +50%`; Rerank `GPU +152%` → `CPU +17%`; OCR `GPU +43%` → `CPU +70%`) | **`warmup = 1`, `runs = 2..3` arithmetic mean over a 15–45 ms window, with background indexing unpaused.** Fresh WebGPU/Dawn sessions + NVIDIA GPU P8→P0 clock ramp (~210 MHz → ~1700 MHz) + single-run jitter completely dominate a 2-run mean. | `crates/seeky-infer/src/benchmark.rs:106-120, 166, 215, 273, 301, 345, 370`; `engine.rs:2308-2365`. |

---

## 2. Spec Precedence and Required Amendments (SDD Gate)

Per `AGENTS.md` §2 and §4, no code change may contradict an Accepted ADR or spec. Where an Accepted ADR's decision is the limitation, the fix is a **superseding ADR** (never an edit of the Accepted one, `AGENTS.md` §7), reviewed under ADR-0029 like the spec amendments.

### 2.1 ADRs

| ADR | Current Decision | Required Change | Workstream |
|---|---|---|---|
| **ADR-0058** (Accepted) | `max_ocr_pages_per_pass = 500` (provisional) — one OCR pass may hold the semantic lane for ~4.5–11 min before committing anything. | **New ADR-0060 "Incremental OCR passes"**, superseding ADR-0058's OCR per-pass default only (its page caps, extract budgets, and counted-partial rule stay): an OCR pass ends at a wall-clock budget (`ocr.max_pass_ms`, provisional `10_000`, at least one page) or at `ocr.max_ocr_pages_per_pass` (kept as a safety ceiling), and a resumed pass starts at the first page without stored provenance instead of re-rasterizing committed pages. Provisional values are confirmed by a `seeky-bench` report (P4/P7). | **WS-5** |
| *(none yet)* | `default_indexing_threads() = available_parallelism / 2` — a default with no ADR. | A new ADR (next free number) only once the WS-7 bake-off supports a different `DEFAULT` ceiling. | **WS-7** |

### 2.2 Specs

The following specs must be amended (Draft → Acceptance Review under ADR-0029 + `decision-log.md` entries) **before or alongside** the corresponding workstreams:

| Spec | Current Requirement | Required Amendment | Workstream |
|---|---|---|---|
| **SPEC-0012** | **R49** classifies OCR as a dual-workload shared-session component (`Query` + `Indexing`), causing `Query = NotMeasured` → `WorkloadSplit` → CPU. **R52** skips `Indexing` while paused and installs a CPU placeholder without defining resume reload. | Amend **R49** to classify each component by its actual workloads: `QueryOnly` (reranker), `IndexingOnly` (OCR), `QueryAndIndexing` (text embedder, per R52). Only a future shared-session dual-workload component can produce `WorkloadSplit`. Amend **R52** so selection evaluates `Workload::Indexing` even while paused (diagnostics show the real winner) but the indexing session is built only when indexing runs, and resuming from `Paused` (or entering `FullSpeed`) rebuilds an indexing session whose provider differs from the live decision. Amend **R50** (or add **R55**) for speed-test workload representativeness, warmup/median stability with explicit cap precedence, background-lane isolation, and the `Auto` tie rule (medians within `auto_min_improvement` or overlapping IQRs → CPU). | **WS-1, WS-2, WS-3** |
| **SPEC-0007** | **§5.2 / v0.5** sets `JobTrigger::CapabilityReady` to `BAND_RECONCILE (3)` with `aging_floor = BAND_USER_OPEN (0)`, outranking `BulkScan` (`aging_floor = BAND_RECENT (1)`). **R43/R44** lock `throughput_per_s` to jobs/s over 10 s. | Amend **§5.2 / R11** so OCR backfill never outranks text-layer `BulkScan` semantic jobs (per SPEC-0009-R22 §7 Q9). Because the aging floor is derived from the **trigger**, not the priority value, Q9's "priority value only, no new field" option cannot hold once aging runs; add a persisted `JobTrigger::OcrBackfill` (band `BAND_OCR_BACKFILL = 5`, aging floor `BAND_BULK = 4`) to the trigger enum and its string form, plus a one-time repair of rows already rewritten to `CapabilityReady` (§4 WS-4). Amend **§5.3** so the ready-window query orders by the aged priority, not the stored one. Keep **R43/R44** `throughput_per_s` untouched (jobs/s), and add an optional additive `activity` field on `LaneStatus` (path-free active stage + unit progress) to surface in-flight OCR / large-file work. | **WS-1, WS-4, WS-5** |
| **SPEC-0009** | **R14** re-enqueues candidates on capability ready; **§4.5** defaults `ocr.max_pages_per_pass` to `500`. | Clarify **R14** that re-enqueueing skips files already carrying a pending semantic job for the active generation (idempotent without priority escalation). Amend **§4.5 / R18 / R25** to follow ADR-0060: a pass ends at `ocr.max_pass_ms` (or the page ceiling), commits what it did as a counted partial, and resumes at the first page without stored provenance; amend **R22** so a pass also stops between pages when the benchmark quiesce guard is held. Clarify Q9 as resolved by SPEC-0007's `OcrBackfill` trigger. | **WS-1, WS-4, WS-5** |
| **SPEC-0014** | **§4.9 / R35** covers Folders screen; global status bar footer fell back to legacy `progress` / `health.current_file`. | Specify the v2 status bar projection from `IndexStatus` + `RootCoverage[]` (localized en/pt, no fabricated counts, respects paused/reconcile/fast/semantic/OCR states), and state how the remaining v1 `index-progress` event from an explicit root reindex is shown (it names the folder being reindexed; the projection never shows a file path). | **WS-1, WS-6** |

---

## 3. Workstreams Overview

| ID | Workstream | Priority | Primary Crates / Paths | User-Visible Outcome |
|---|---|---|---|---|
| **WS-1** | ADR-0060, spec amendments, plan WPs & decision-log entries | **P0** | `docs/adr/0059-*`, `docs/specs/SPEC-0007, 0009, 0012, 0014`, `docs/plans/seeky-implementation-plan.md`, `docs/plans/decision-log.md` | Accepted ADR + specs authorize every change cleanly under SDD |
| **WS-2** | Fix `Auto` provider selection for OCR (`IndexingOnly`), paused-to-active reload, and OCR governor hints | **P0** | `seeky-core`, `seeky-engine`, `seeky-infer` | OCR actually uses WebGPU when GPU wins; pausing during speed test never traps indexing on CPU |
| **WS-3** | Representative, isolated, statistically stable CPU vs WebGPU speed test | **P0** | `seeky-infer`, `seeky-engine`, `seeky-core`, `apps/desktop/src` | Back-to-back speed tests agree consistently; OCR exercises both `det` + `rec`; Embedder tests real indexing batch sizes |
| **WS-4** | Fix startup OCR priority inversion & redundant re-enqueue | **P0** | `seeky-core`, `seeky-store`, `seeky-engine` | On restart, normal text semantic embedding starts immediately at full speed; OCR runs after text backlog |
| **WS-5** | Incremental, resume-from-first-pending-page OCR passes & path-free live lane activity (`Ocr` / `Embedding`) | **P1** | `seeky-core`, `seeky-store`, `seeky-engine`, `apps/desktop/src` | Coverage advances smoothly every few seconds; Folders view clearly shows OCR page progress or passage embedding instead of looking frozen at `0/s` |
| **WS-6** | Replace stuck `"Watching · applying changes…"` footer with live v2 status bar | **P1** | `apps/desktop/src/indexing`, `apps/desktop/src/App.tsx`, `apps/desktop/src/i18n` | Footer accurately reflects paused, scanning, keyword indexing, OCR, semantic embedding progress (with progress bar), or idle searchable count |
| **WS-7** | Follow-up performance: Batched `rec` inference in `DetRecOcrEngine` & `DEFAULT` CPU thread ceiling | **P2** | `seeky-infer`, `seeky-core`, `docs/benchmarks` | Unlocks true RTX 3090 speedup on multi-line OCR (`batch > 1`) and keeps background CPU usage comfortable in `DEFAULT` mode |

---

## 4. Detailed Workstream Designs

### WS-1: Spec Amendments & Decision-Log Prerequisite

1. Record decisions in [`docs/plans/decision-log.md`](../archive/plans/decision-log.md):
   - **Component workload classification (`SPEC-0012`)**: `Reranker = QueryOnly`, `Ocr = IndexingOnly`, `TextEmbedder = QueryAndIndexing`.
   - **Paused selection and resume rebuild (`SPEC-0012-R52`)**: `Workload::Indexing` is evaluated while paused, its session is built only when indexing runs, and resuming from `Paused` or entering `FullSpeed` rebuilds an indexing session whose provider differs from the live decision.
   - **Speed-test methodology (`SPEC-0012`)**: isolated execution (lanes quiesced via internal guard, OCR checks it between pages), representative payloads (OCR synthetic text page exercising `det` + `rec`; realistic embedder indexing batch), time-bounded warmup + median aggregation with explicit cap precedence, and a tie rule for winners inside the measured spread.
   - **OCR scheduling priority (`SPEC-0007` + `SPEC-0009`)**: new persisted `JobTrigger::OcrBackfill` whose aging floor keeps it behind text-layer `BulkScan`; the ready window orders by aged priority; startup `reenqueue_ocr_candidates` is a no-op for rows already pending in the active generation; a one-time repair restores rows already escalated to `CapabilityReady`.
   - **Incremental OCR passes & lane activity (ADR-0060, `SPEC-0007`, `SPEC-0009`, `SPEC-0014`)**: wall-clock-budgeted passes that resume at the first unprovenanced page, path-free `LaneActivity` on `LaneStatus`, and the v2 status bar.
2. Write **ADR-0060** (Incremental OCR passes, superseding ADR-0058's OCR per-pass default) and update the ADR index; ADR-0058 gets a "Superseded in part by ADR-0060" note in its status line only.
3. Update `SPEC-0007`, `SPEC-0009`, `SPEC-0012`, and `SPEC-0014` with exact requirement text and §6.1 named tests, and run an acceptance review (separate session per ADR-0029) of the ADR and the amendments before merging implementation commits.
4. Add one work package per workstream (WS-2 … WS-7) to `seeky-implementation-plan.md` §15.3 with this note as its design reference, and the next actions to §16.

---

### WS-2: Fix `Auto` Provider Selection for OCR, Paused State, and OCR Thread Hints

**Files:**
- `crates/seeky-engine/src/provider.rs`
- `crates/seeky-engine/src/engine.rs`
- `crates/seeky-engine/src/indexing/control.rs`

**Design:**
1. **Explicit `ComponentWorkloads` enum** in `crates/seeky-engine/src/provider.rs`:
   ```rust
   #[derive(Clone, Copy, Debug, Eq, PartialEq)]
   pub(crate) enum ComponentWorkloads {
       QueryOnly,        // Reranker
       IndexingOnly,     // OCR
       QueryAndIndexing, // Text embedder
   }
   ```
   - Refactor `session_decision(...)` to take `workloads: ComponentWorkloads` (replacing the ambiguous `indexing_running: bool` overload used to fake `QueryOnly` for the reranker).
   - `QueryOnly`: evaluates **only** `Workload::Query`; `policy = Explicit(query.chosen.kind)`, `indexing_policy = None`. Never emits `Indexing` refusals or `WorkloadSplit`.
   - `IndexingOnly`: evaluates **only** `Workload::Indexing`, also while paused (same hybrid as below: the decision is made, the accelerator session is built when OCR first runs), respecting `use_gpu_for_background_indexing` and battery rules as usual; `policy = Explicit(indexing.chosen.kind)`, `indexing_policy = Some(policy)`. Never evaluates `Workload::Query` and never emits `NotMeasured` for `Query` or `WorkloadSplit`.
   - `QueryAndIndexing`: evaluates `Query` and `Indexing` independently (R52). When indexing is paused, use the **hybrid**:
     - **Select while paused:** evaluate `Workload::Indexing` under `Auto` in `session_decision`, so Settings diagnostics show the real measured winner even while paused.
     - **Build on run:** do not build the accelerator indexing session while paused (a paused indexer holds no GPU memory); keep the CPU placeholder until a job runs.
     - **Rebuild on transition:** on `Paused -> Default | FullSpeed` and on any change to `FullSpeed` (which sets `allow_discrete_gpu = true`), re-run the decision and rebuild the indexing session (embedder and OCR) when its provider differs from the live decision, before the next job is claimed.
2. **Pass governor hints when loading OCR (`engine.rs:2651`):**
   - Replace `session_config_for(decision.shared_policy())` with `session_config_with_hint(decision.policy, state.control.status().governor.hint())`, so CPU OCR respects the governor's `indexing_threads` instead of ignoring the governor.
3. **Update `load_installed_ocr_inner` (`engine.rs:2639-2652`):**
   - Call `session_decision_for_component(..., ComponentWorkloads::IndexingOnly)`.
   - Report `decision.refusals` directly (never `shared_session_refusals()`).
   - On `set_use_gpu_for_background_indexing` or `set_provider_policy` or `FullSpeed` toggle, reload OCR when installed so discrete-GPU policy changes take effect immediately without restart.

**Tests (`cargo test -p seeky-engine`):**
- `ocr_indexing_only_auto_selects_webgpu_when_measured_faster` — proves OCR chooses WebGPU without any `Query` measurement and emits zero `NotMeasured`/`WorkloadSplit` refusals.
- `ocr_indexing_only_auto_respects_battery_and_background_gpu_policy` — proves battery/discrete-GPU rules still hold for OCR.
- `paused_speed_test_followed_by_resume_uses_measured_webgpu_for_indexing` — proves running the speed test while paused and then resuming indexing actually uses the measured WebGPU indexing provider.
- `paused_indexing_builds_no_accelerator_session` — proves the paused decision names the winner but builds no accelerator indexing session.
- `reranker_query_only_auto_never_evaluates_indexing` — regression guard.

---

### WS-3: Representative, Isolated, and Statistically Stable CPU vs WebGPU Speed Test

**Files:**
- `crates/seeky-infer/src/benchmark.rs`
- `crates/seeky-engine/src/engine.rs`
- `crates/seeky-engine/src/indexing/scheduler.rs` (or `control.rs` for internal pause/quiesce guard)
- `crates/seeky-core/src/provider.rs` (optional dispersion metadata or doc updates)
- `apps/desktop/src/settings/SettingsView.tsx` & `en.json` / `pt.json` (clearer breakdown copy)

**Design:**

1. **Benchmark Isolation Guard (`seeky-engine`):**
   - Add an internal RAII `BenchmarkQuiesceGuard` on `Scheduler`/`Governor` (separate from `paused_by_user` so it never persists to SQLite and never emits misleading "Paused by user" UI state).
   - While held, `lane_loop` stops claiming new jobs; `benchmark_providers()` waits up to a short bound (e.g., `2_000 ms`) for any in-flight `Fast`/`Semantic` batch window to yield before starting CPU vs WebGPU timings. On drop (normal return or error), lanes immediately wake and resume.
   - The guard only stops new claims, and an OCR pass today checks only `GovernorMode::Paused` between pages (`ocr.rs:821`). `OcrPass::run` must also check the guard between pages and defer with a counted partial (as for `Paused`), and an embedding window must check it between windows, or a long in-flight file keeps loading the CPU through the whole test. If the wait bound expires, the speed test runs anyway and logs `benchmark_contended = true` (no silent contamination).
   - Prevents 10 background CPU threads from ruining CPU timings during the speed test.

2. **Representative Synthetic Probes (`crates/seeky-infer/src/benchmark.rs`):**
   - **Embedder — `Workload::Indexing`:**
     - Replace the 8 tiny ~35-word sentences (`8.96 ms` total on CPU) with **32 multilingual (en/pt) passages of ~160–220 words each** (built deterministically from a small set of synthetic domain paragraphs — zero user data, zero external files).
     - Keeps total batch tokens around ~8,000–10,000 tokens per call, matching real indexing chunks and overcoming WebGPU's ~10–20 ms fixed dispatch overhead so an RTX 3090's actual matrix-multiply throughput is measured instead of launch latency.
     - Keep **`Workload::Query`** at batch-1 (`PROBE_QUERY`) because real search embeds 1 query at a time.
   - **Reranker — `Workload::Query`:**
     - Expand from 10 short 1-sentence passages to **16 realistic multi-sentence passages (~120–160 words each)** with `max_pair_tokens: 192` and `micro_batch_size` matching production (`cpu: 4`, `gpu: 16`), matching real search rerank depth.
   - **OCR — `Workload::Indexing`:**
     - **Replace the blank white 640×480 rectangle (`vec![255u8; ...]`)** with a deterministic, zero-dependency synthetic document rasterizer in `crates/seeky-infer/src/benchmark.rs`:
       - Embed a compact 5×7 ASCII bitmap font table (~500 bytes of `const` bitmaps — zero new crate dependencies, clean ADR-0022 compliance).
       - Render an **1,200 × 1,600 RGB8** white page containing **24 crisp, dark, well-spaced lines of synthetic en/pt text** at 3× glyph scale (~21 px tall characters, clean margins and line spacing — directly analogous to a scanned A4/Letter page).
       - This forces **both** `DetRecOcrEngine::detect()` (`det`) **and** `DetRecOcrEngine::recognize_line()` (`rec` across ~24 text boxes) to execute!
       - Verify during the warmup run that `result.lines.len() >= 10` (logging `ocr_probe_lines` in tracing diagnostics) so the benchmark can never silently degenerate to a 0-box no-op.

3. **Stable Warmup + Median Timing Harness (`crates/seeky-infer/src/benchmark.rs`):**
   - Replace `time_mean_ms(warmup, runs, f)` with `measure_median_ms(spec, f)`:
     ```rust
     struct MeasureSpec {
         min_warmup_runs: usize, // e.g. 3
         min_warmup_ms: u64,     // e.g. 250 ms (lets GPU ramp P8 -> P0 & Dawn finish pipeline compile)
         max_warmup_ms: u64,     // e.g. 1_500 ms (hard ceiling on slow CPUs)
         min_samples: usize,     // e.g. 5
         min_measure_ms: u64,    // e.g. 400 ms
         max_samples: usize,     // e.g. 15
         max_measure_ms: u64,    // e.g. 2_500 ms (bounds total speed-test duration)
     }
     ```
   - **Cap precedence (time caps win):** warmup runs until both `min_warmup_runs` and `min_warmup_ms` are met, but stops at `max_warmup_ms` after at least one run. Measurement runs until both `min_samples` and `min_measure_ms` are met, but stops at `max_measure_ms` or `max_samples`, whichever comes first, after at least **3** samples (a median needs 3). So a slow probe can exceed `max_measure_ms`, by at most 3 iterations. Example: CPU OCR at ADR-0058's 1.34 s/page gets 3 samples (~4 s), not 5.
   - The result reports `samples` and `capped: bool`; a record measured with fewer than `min_samples` is still stored but flagged in diagnostics.
   - Record each individual iteration's `Instant::now().elapsed()` into `samples: Vec<f64>`.
   - Sort `samples` and return the **median** (plus `p25`/`p75` for tracing diagnostics).
   - **Tie rule (AGENTS.md: a difference inside the spread is a tie):** `Auto` treats CPU vs WebGPU as a tie, and keeps CPU (P1), when the medians differ by less than `auto_min_improvement` **or** their IQRs overlap. The Settings breakdown shows "about the same" for a tie instead of a percentage winner.
   - **Why median + minimum warmup duration:**
     - Guarantees GPU boost clocks settle at P0 before the first timed sample.
     - Single OS scheduler hiccups, DWM frame syncs, or GC/driver interrupts are ignored by the median instead of inflating a 2-run mean by 2×.
     - Total speed-test runtime stays bounded: roughly 15–25 s across all components and both providers on a workstation (larger probes mean longer runs), and up to ~45 s on a 4-core laptop where the 3-sample floor dominates. The UI shows progress per component, and the real totals are measured and recorded in the WS-3 report rather than promised here.

4. **Log Transparency & UI Copy (`seeky-infer` + `apps/desktop/src`):**
   - Emit one structured `tracing::info!` per benchmarked component with `cpu_median_ms`, `cpu_iqr_ms`, `cpu_samples`, `webgpu_median_ms`, `webgpu_iqr_ms`, `webgpu_samples`, `speedup_ratio` (and `ocr_lines` for OCR) — strictly privacy-safe (SPEC-0017).
   - In `SettingsView.tsx`, keep the per-component lines clear and ensure the explanation states that `Auto` selects CPU or WebGPU **per component and workload** based on these measurements (not from the overall weighted headline).

**Tests & Verification:**
- Hardware-free unit tests in `crates/seeky-infer/src/benchmark.rs`:
  - `measure_median_ms_ignores_single_outlier_spike`
  - `measure_median_ms_honors_warmup_and_budget_caps`
  - `measure_median_ms_keeps_three_samples_when_time_cap_hits_first`
  - `auto_treats_overlapping_iqrs_as_a_cpu_tie`
  - `synthetic_ocr_probe_page_has_high_contrast_text_bands` (verifies dimensions, non-blank pixel density, deterministic bytes)
- Hardware-free unit test in `crates/seeky-engine`:
  - `benchmark_providers_quiesces_and_restores_scheduler_without_persisting_user_pause`
  - `ocr_pass_defers_between_pages_while_benchmark_guard_is_held`
- `hw-tests` on RTX 3090 workstation:
  - `ocr_probe_page_triggers_both_detector_and_recognizer` (`lines.len() >= 10`)
  - Repeatability check: run `benchmark_providers` **5 times back-to-back**. Each component's verdict (CPU, WebGPU, or tie) is the same on 5/5 runs. A verdict may switch between a winner and "tie" only when that run's margin is within `auto_min_improvement` of the threshold. Median timings stay within ±10% across runs.

---

### WS-4: Fix Startup OCR Priority Inversion & Redundant Re-Enqueue

**Files:**
- `crates/seeky-core/src/indexing.rs` (`JobTrigger::OcrBackfill`, `BAND_OCR_BACKFILL`)
- `crates/seeky-store/src/ocr.rs`, `crates/seeky-store/src/jobs.rs`, schema migration step
- `crates/seeky-engine/src/indexing/scheduler.rs`

**Design:**
1. **Make `ocr_reocr_candidates()` idempotent for already-pending semantic jobs (`crates/seeky-store/src/ocr.rs:177-207`):**
   - Pass the active `generation_id` (or check in SQL) so `reocr_candidates` excludes files that **already have** `jobs.lane = 'semantic' AND jobs.generation_id = ? AND jobs.state = 'pending'`.
   - Rationale: if an image-only file is already queued for OCR/semantic work in the active generation, restarting the app must **not** rewrite its row or escalate its priority on every launch! It only needs to enqueue files whose semantic row is absent or terminal (`done`/`skipped`/`failed`) while OCR provenance is missing or stale.
2. **Fix the priority inversion between OCR backfill and text-layer `BulkScan` (`crates/seeky-core/src/indexing.rs`, `crates/seeky-store/src/jobs.rs`, `crates/seeky-engine/src/indexing/scheduler.rs`):**
   - **Problem:** `CapabilityReady` maps to `BAND_RECONCILE (3)` with `aging_floor = BAND_USER_OPEN (0)`, whereas normal text files from `BulkScan` have `BAND_BULK (4)` with `aging_floor = BAND_RECENT (1)`. Even newly enqueued OCR jobs outrank every normal text file in the user's roots after three aging steps (`aging_ms = 60_000`, so three minutes).
   - **Why a priority value alone cannot fix it:** `aged_priority()` floors at `trigger.aging_floor()`. The floor is derived from the persisted **trigger**, so a band-5 row with trigger `CapabilityReady` still ages to 0. SPEC-0009 Q9's "priority value only, no new field" option is therefore insufficient.
   - **Fix:**
     1. Add a persisted trigger **`JobTrigger::OcrBackfill`** (string `"OcrBackfill"` in `as_str`/`parse`; additive, older binaries never see it because the schema does not roll back) with `band_for_change = BAND_OCR_BACKFILL = 5` and `aging_floor = BAND_BULK = 4`. It runs strictly after pending text-layer `BulkScan` jobs (which age to 1), ages among its own rows, and never starves once text embedding drains.
     2. `reenqueue_ocr_candidates` enqueues with `OcrBackfill`. `CapabilityReady` stays as it is for `reenqueue_model_failures` (model-load retries are not OCR work).
     3. Coalescing in `jobs.rs` treats `OcrBackfill` as the weakest trigger, so it never escalates an existing row's trigger or priority.
     4. A single-file `UserOpened`/`UserReindex`/`Watcher` change on a scanned PDF keeps its own band (0–2), so a newly dropped scan is still OCR'd promptly. Only capability-driven backfill sits behind text embedding.
3. **Repair rows already escalated (one-time, `seeky-store` migration step):**
   - Existing databases already hold pending semantic rows rewritten to `trigger = 'CapabilityReady'`, `priority <= 3` by earlier startups. Skipping pending rows (item 1) leaves them escalated.
   - A schema step rewrites, in one transaction, every pending semantic row with `trigger = 'CapabilityReady'` whose file is a current OCR candidate (same predicate as `reocr_candidates`) to `trigger = 'OcrBackfill'`, `priority = 5`. Rows of genuine model-failure retries are untouched. The step is idempotent and gets a store test.
4. **Order the ready window by aged priority (`crates/seeky-store/src/jobs.rs`):**
   - Today `ready`/`ready_semantic` use `ORDER BY j.priority, j.enqueued_at, j.id LIMIT window`, by stored priority, and aging is applied only to those rows in `claim()`. Any set of more than 64 rows with a lower stored priority hides rows that aging would promote above them. This is a general SPEC-0007-R11 weakness, not only an OCR one.
   - Compute the aged priority in SQL: `MAX(j.priority - (:now - j.enqueued_at) / :aging_ms, <floor by trigger>)`, with the floor as a `CASE` over the trigger string generated from `JobTrigger::aging_floor` so the two cannot drift. Order the window by it. `claim()` keeps its in-memory sort as the tie-break.
   - Check the query plan (the last store commit fixed several). If the computed ordering defeats the index, fall back to a per-band `UNION ALL` of small windows.

**Tests (`cargo test --workspace`):**
- Unit test in `seeky-core`: `ocr_backfill_band_ranks_below_bulk_text_even_after_aging`
- Unit test in `seeky-core`: `ocr_backfill_trigger_round_trips_through_its_string_form`
- Store test in `seeky-store`: `reocr_candidates_skips_files_already_pending_in_active_generation`
- Store test in `seeky-store`: `coalescing_never_escalates_with_ocr_backfill`
- Store test in `seeky-store`: `migration_demotes_escalated_ocr_rows_and_keeps_model_retries`
- Store test in `seeky-store`: `ready_window_orders_by_aged_priority_past_a_full_window_of_lower_stored_priority`
- Integration test in `seeky-engine` (fake clock + fake OCR + fake embedder): `startup_with_text_and_ocr_backlog_embeds_text_files_first_before_ocr` — queues 100 normal text files and 20 image-only PDFs, calls `install_ocr_engine` on restart, and asserts text files embed immediately without being blocked by OCR, and OCR runs afterward.

---

### WS-5: Incremental OCR Passes & Live Path-Free Lane Activity

**Files:**
- `crates/seeky-core/src/indexing.rs` (`LaneStatus`, `LaneActivity`)
- `crates/seeky-engine/src/indexing/ocr.rs` (`OcrRunConfig::default`, per-pass time budget, resume cursor, progress callback)
- `crates/seeky-store/src/ocr.rs` (first page without stored provenance, from `ocr_pages`)
- `crates/seeky-engine/src/indexing/lanes.rs` (report active stage during OCR & embedding windows)
- `crates/seeky-engine/src/indexing/scheduler.rs` (store in-memory active stage per lane, populate `LaneStatus.activity`)
- `apps/desktop/src/api/types.ts`, `apps/desktop/src/indexing/status.ts`, `apps/desktop/src/indexing/FoldersView.tsx`, `apps/desktop/src/i18n/locales/{en,pt}.json`

**Design:**
1. **Incremental OCR Passes (`crates/seeky-engine/src/indexing/ocr.rs`, per ADR-0060):**
   - **The existing resume is not cheap.** To reuse a committed page, `OcrPass::run` first **re-rasterizes it at 300 DPI** to compute `raster_sha256` (`ocr.rs:829-850`); reuse saves only the OCR call. With a small per-pass cap, a resumed pass re-renders every page committed so far. A 500-page PDF at 16 pages per pass takes ~32 passes and ~8,000 page renders instead of 500 (quadratic). Lowering the cap without changing resume makes large scans much slower overall.
   - **Resume cursor first.** Within one OCR identity (engine id, revision, preprocessing version unchanged) and one file content hash (the file has not changed since the partial commit), a resumed pass starts at the first candidate page **without stored page provenance** and skips the committed pages without rasterizing them. Their stored outcomes are folded into the file outcome from `ocr_pages`. The raster-hash reuse path stays for its real purpose: a full re-OCR after an identity change, or a changed file (R20).
   - **Then the pass budget.** Add `ocr.max_pass_ms` (provisional `10_000`): the pass stops before the next page once the budget is spent, after at least one page. `max_ocr_pages_per_pass` stays as a safety ceiling (ADR-0058 value until ADR-0060's bench says otherwise). A time budget adapts to the hardware: a fast GPU does many pages per pass, a slow laptop a few, and each commits every ~10 s.
   - With both, a 200-page scanned PDF commits passages every ~10 seconds instead of locking the lane silently for 5–10 minutes, and total work stays linear in the page count. The counted-partial path is unchanged (`pages_deferred > 0` → `OcrFileOutcome::PartialOcred` → `commit_progress` in `lanes.rs:585, 811` leaves the job pending).
   - **Gate (ADR-0060):** a `seeky-bench` before/after report on the image-only PDF set: total OCR wall time per file must not regress beyond the CI, and time-to-first-committed-page must drop.
   - Also check `lanes.rs`: when `ocr_partial` is true, **immediately embed the passages produced by that pass** (already done by `semantic_windows_batch`!) and commit progress, so both lexical and semantic search gain those pages right away.
   - Ensure `OcrPass::run` checks `control.query_active()` / `yield_to_queries()` between pages so interactive search never competes with OCR.
2. **Path-Free Live Lane Activity (`LaneActivity`):**
   - Keep `LaneStatus.throughput_per_s` strictly in **jobs/s** (preserving SPEC-0007-R43/R44 unit consistency with `pending` and `eta_s`).
   - Add an optional, strictly path-free field to `LaneStatus` (`#[serde(default, skip_serializing_if = "Option::is_none")]`):
     ```rust
     #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
     #[serde(tag = "stage", rename_all = "snake_case")]
     pub enum LaneActivity {
         Extracting,
         Embedding { done: u32, total: u32 },
         Ocr { page: u32, total_pages: u32 },
     }
     ```
   - Updated in-memory via an `Arc<Mutex<[Option<LaneActivity>; 3]>>` (zero SQLite writes, zero paths, zero user text — 100% P3/SPEC-0017 safe):
     - Before each OCR page in `OcrPass::run`, set `LaneActivity::Ocr { page, total_pages }`.
     - Before each embedding window in `lanes.rs`, set `LaneActivity::Embedding { done: cursor, total: misses.len() }`.
     - Clear to `None` when the job finishes or yields.
   - Emit a throttled `IndexerEvent::Progress` (or let the 2 s active poll pick it up from `get_index_status`) so the Folders screen updates live every 1–2 seconds even during a slow OCR PDF or a 4,000-chunk document!
3. **Folders UI Display (`FoldersView.tsx`):**
   - Inside each lane card, when `lane.activity` is present (especially when `inFlight > 0` and `throughputPerSecond === 0`), show a crisp secondary line:
     - `en`: `"Running OCR · page {page} of {total}"` / `"Embedding passages · {done} of {total}"`
     - `pt`: `"Executando OCR · página {page} de {total}"` / `"Gerando vetores · {done} de {total}"`
   - Never fabricate an ETA or hide the real `0/s` job rate; simply explain *what* the in-flight job is actively doing.

**Tests:**
- Unit test in `seeky-engine`: `ocr_pass_commits_incrementally_at_time_budget_and_resumes_without_redoing_pages`
- Unit test in `seeky-engine` (counting fake raster source): `resumed_ocr_pass_never_rasterizes_committed_pages`
- Unit test in `seeky-engine`: `changed_identity_or_content_falls_back_to_raster_hash_reuse`
- Unit test in `seeky-engine`: `lane_status_reports_ocr_and_embedding_activity_without_paths`
- Frontend unit tests in `apps/desktop/tests/unit/`: `laneView` maps `ocr` and `embedding` activity cleanly; `i18n:check` passes.

---

### WS-6: Fix the Permanently Stuck `"Watching · applying changes…"` Status Bar

**Files:**
- `apps/desktop/src/indexing/status.ts` (add pure `statusBarView`)
- `apps/desktop/src/App.tsx` (replace lines 703–728 with `statusBarView`)
- `apps/desktop/src/i18n/locales/en.json` & `pt.json`
- `apps/desktop/tests/unit/` (unit tests for every status-bar state)

**Design:**
Replace the dead legacy `progress` / `health.current_file` fallback in [`App.tsx:703-728`](../../apps/desktop/src/App.tsx) with a pure view-model function `statusBarView(input)` driven by the live v2 `IndexStatus`, `RootCoverage[]`, `GovernorStatus`, and `IndexHealth`:

| Engine State | Indicator Dot | Footer Text (`en`) | Footer Text (`pt`) | Progress Bar |
|---|---|---|---|---|
| Explicit root reindex in progress (v1 `index-progress` still emitted by `engine.rs:3181, 3218`) | `busy` | `Reindexing {folder}` (root display name only, never a file path) | `Reindexando {folder}` | existing phase bar |
| Governor `paused` with pending > 0 | neutral (not spinning/busy) | `Indexing paused · {count} remaining` | `Indexação pausada · {count} pendentes` | none |
| `reconcile === walking` | `busy` | `Scanning folders · {scanned} checked` (or `Scanning folders…`) | `Verificando pastas · {scanned} verificados` | none |
| Fast lane active (`pending > 0` or `in_flight > 0`) | `busy` | `Indexing files · {pending} remaining` | `Indexando arquivos · {pending} pendentes` | none |
| Semantic lane actively running `Ocr` activity | `busy` | `Running OCR · page {page}/{total} ({pending} files left)` | `Executando OCR · página {page}/{total} ({pending} arquivos restantes)` | optional coverage bar |
| Semantic lane active (embedding, `pending > 0` or `in_flight > 0`) | `busy` | `Embedding · {pct}% ({pending} files left)` (if coverage measurable, else `Embedding · {pending} files left`) | `Indexação semântica · {pct}% ({pending} arquivos restantes)` | exact truncated coverage ratio (`displayRatio`) |
| Idle with index issue | `issue` | `Index needs attention` (existing `status.indexIssue`) | existing | none |
| Idle and caught up | `ready` (if docs > 0) | `{count} files searchable` (existing `status.filesSearchable`) | existing | none |

**Rules preserved:**
- Coverage percentage uses existing `displayRatio` (truncated, never rounded up to 100%, SPEC-0014-R32).
- Zero business logic in `App.tsx`; all state derivation lives in pure TypeScript (`status.ts`) and is 100% unit-tested.
- Both `en` and `pt` catalogs updated in parity (`npm run i18n:check`) and verified in both light and dark themes (`npm run theme:check`).

---

### WS-7: Follow-Up Performance — Batched OCR `rec` Inference & `DEFAULT` CPU Thread Ceiling (P2)

*Deferred until WS-1 through WS-6 are green and verified on hardware, so each performance claim gets its own `seeky-bench` before/after report (P4/P7).*

1. **Batched CTC line recognition (`DetRecOcrEngine::recognize_page_detailed`, `crates/seeky-infer/src/ocr_detrec/mod.rs:260-274`):**
   - Currently runs `recognize_line` one quad at a time (`batch = 1`), causing 30–80 sequential GPU dispatch + readback round-trips per page.
   - Sort detected line crops by resized width, group into width-similar micro-batches (e.g., `batch_size = 8..16`, right-padded to the batch's max width), and execute one `rec` ONNX call per micro-batch.
   - **Gate:** CPU/WebGPU output text parity test on real scanned PDFs + `hw-tests` benchmark report comparing batch-1 vs batched `rec` pages/s on CPU and RTX 3090 WebGPU.
2. **Gentler `DEFAULT` mode CPU thread budget (`crates/seeky-core/src/infer.rs:720-730`):**
   - Today `default_indexing_threads()` returns `available_parallelism() / 2` (10 threads on a 20-thread CPU, pegging the machine even in `DEFAULT` mode).
   - Benchmark `(cores / 4).clamp(1, 4)` in `DEFAULT` mode vs `(cores * 3 / 4).max(2)` in `FULL_SPEED` mode (reporting both throughput and S5 search interference), and lock via ADR if results support lowering the `DEFAULT` ceiling.

---

## 5. Execution Sequence & Milestones

```mermaid
flowchart LR
    WS1["WS-1: ADR-0060, Spec Amendments, Plan WPs"] --> WS4["WS-4: Fix OCR Priority Inversion"]
    WS1 --> WS2["WS-2: Auto OCR & Paused Reload"]
    WS1 --> WS3["WS-3: Reliable Speed Test"]
    WS2 --> WS3
    WS4 --> WS5["WS-5: Incremental OCR & Lane Activity"]
    WS5 --> WS6["WS-6: Live v2 Status Bar"]
    WS3 --> WS7["WS-7: Batched OCR rec & CPU Budget"]
```

| Wave | Workstreams | Commit Strategy | Verification Gate |
|---|---|---|---|
| **Wave 1** | **WS-1** (ADR-0060 + spec amendments + plan WPs + ADR-0029 review) | Doc commits: ADR-0060 + index; spec amendments + decision log; plan §15.3/§16 rows | `python tools/spec-tests/spec_tests.py --check`, `python -m unittest discover -s tools/plan-status/tests` |
| **Wave 2** | **WS-4** (`OcrBackfill` trigger, aged-priority ready window, idempotent re-enqueue, escalated-row repair) — first because it is the largest user-visible win and the smallest change | 2–3 logical commits (trigger + band; ready-window ordering; migration repair) | Full §5 suite + live two-root restart check: text semantic embedding starts within seconds of launch while OCR backlog waits |
| **Wave 3** | **WS-2** (`Auto` OCR + paused hybrid + OCR hints) + **WS-3** (isolated, representative, median speed test with tie rule) | 2 logical commits (tests + code together per `AGENTS.md` §9) | Full §5 suite + RTX 3090 `hw-tests`: 5/5 consecutive speed tests give the same verdict (winner or tie) per component outside the tie band; OCR selects WebGPU under `Auto` when GPU wins outside the tie band |
| **Wave 4** | **WS-5** (resume cursor, then time-budgeted OCR passes per ADR-0060 + `LaneActivity`) | 2 logical commits (resume cursor; pass budget + activity) + `seeky-bench` report | Full §5 suite + ADR-0060 bench gate + live check: OCR commits every ~10 s with visible page progress |
| **Wave 5** | **WS-6** (live v2 status bar replacing stuck `"Watching · applying changes…"`) | 1 logical commit | `npm run build`, `format:check`, `theme:check`, `i18n:check`, `test:unit`, plus manual visual check in light/dark + en/pt |
| **Wave 6** | **WS-7** (batched `rec` OCR + `DEFAULT` thread ceiling bake-off) | Separate benchmarked PR + report under `docs/benchmarks/results/` | Parity check + `seeky-bench` before/after report |

---

## 6. Verification Checklist (`AGENTS.md` §5 + Field Acceptance)

Every implementation commit must pass all hardware-free checks locally before commit:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features hw-tests -- -D warnings
cargo test --workspace
cargo deny check
python tools/spec-tests/spec_tests.py --check
python -m unittest discover -s tools/plan-status/tests
python -m unittest discover -s tools/spec-tests/tests

cd apps\desktop
npm run build
npm run format:check
npm run theme:check
npm run i18n:check
npm run test:unit
```

Hardware & desktop acceptance criteria (RTX 3090 workstation, two-root corpus):
1. **Speed-test repeatability:** Clicking "Test speed (CPU vs GPU)" 5 times back-to-back gives the **same verdict** (CPU, WebGPU, or tie) for Text Query, Text Indexing, Reranker, and OCR on all 5 runs. A verdict may switch between a winner and "tie" only when the margin sits within `auto_min_improvement` of the threshold, because a difference inside the measured spread is a tie (`AGENTS.md`). Per-component median variance stays ≤ 10%.
2. **Real OCR GPU usage:** Under `Auto` mode after a speed test where WebGPU wins OCR outside the tie band, `seeky.log` shows `provider selected ... model=ocr/ppocrv6-tiny ... provider=webgpu/native/0` with **zero** `NotMeasured` or `WorkloadSplit` refusals for OCR.
3. **Paused speed test → resume:** Pausing indexing, running "Test speed (CPU vs GPU)", and clicking Resume uses the measured WebGPU indexing provider immediately without restarting the app.
4. **Instant startup embedding:** Closing and reopening Seeky with pending text + image-only OCR backlogs begins increasing text semantic coverage within seconds (not minutes), including on a database whose OCR rows were escalated by earlier builds (repair step).
5. **Linear OCR work:** A large scanned PDF processed across several passes is rasterized once per page (ADR-0060 bench report), not once per page per pass.
6. **Truthful UI throughout:** Bottom-left status bar never sticks on `"Watching · applying changes…"` during bulk indexing; it shows live embedding percentage / OCR page progress / paused state and switches cleanly to `"N files searchable"` when caught up.
