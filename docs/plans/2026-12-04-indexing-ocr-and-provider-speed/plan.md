# Indexing responsiveness, OCR scheduling, status UX, and provider speed test

- **Status:** done
- **Owner:** deepseek-v4.1-flash-fast
- **Approved:** llm:claude-opus-5-5@2ec1c841, 2026-12-04
- **Updated:** 2026-12-04
- **Branch:** `plan/2026-12-04-indexing-ocr-and-provider-speed`
- **Records:** ADR-0060 (new, supersedes ADR-0058's OCR per-pass default); ADR-0061 (new, refines ADR-0053 item 7: speed-test methodology and the `Auto` tie rule); SPEC-0007 §5.2/R11, §5.3, `LaneStatus.activity`; SPEC-0009 R14, §4.5/R18/R22/R25, Q9; SPEC-0012 R49, R50/R55, R52; SPEC-0014 v2 status bar

## Current state

- **Next:** none - the plan is complete. The hardware and manual
  confirmations (live two-root restart, five RTX 3090 speed-test runs, the
  `hw-tests` OCR probe, the end-to-end OCR reload, and the status bar in both
  themes × locales) are queued in
  [`maintainer-queue.md`](../maintainer-queue.md) and do not block the code.
- **Wave 3 PR (after S3.7):** the shared-file edits are carried on this
  branch: the SPEC-0007/0009/0012/0014 index rows and requirement status
  cells, the `CHANGELOG.md` line, and the combined OCR/provider hardware
  item in `maintainer-queue.md` (the live two-root restart, the RTX 3090
  five-run repeatability check, the `hw-tests` OCR probe run, the end-to-end
  OCR reload, and the status bar in both themes × locales).
- **Work in progress:** none. S1.1-S5.2 are complete and merged into this
  branch. The S4.5 report is
  [`2026-12-04-ocr-pass-budget`](../../benchmarks/results/2026-12-04-ocr-pass-budget/report.md):
  on a 24-page synthetic image-only page set with the real PP-OCRv6 CPU pack,
  the first commit landed at 10,351 ms with the 10,000 ms budget versus
  41,483 ms without it, total wall time was 41,443 ms versus 41,483 ms
  (-0.1 %), and each page was rendered once per arm; the 10,000 ms default is
  confirmed, and the field image-only PDF set is queued with the hardware
  checks. `IndexProgress.file` is still `String::new()` in both emitters, so
  the reindex state names only the root; a follow-up if it should persist.
- **Verify before continuing:** `cargo test -p seeky-core --lib`,
  `cargo test -p seeky-infer --lib`,
  `cargo test -p seeky-engine --lib`,
  `cargo test -p seeky-engine --test ocr_scheduling --test ocr_store`,
  `cargo clippy -p seeky-core -p seeky-infer -p seeky-engine --all-targets -- -D warnings`;
  in `apps/desktop`: `npm run build`, `npm run test:unit`.
- **Notes for the next agent:** the field evidence was measured at baseline
  commit `716b0236`; the acceptance review ([`review-1.md`](review-1.md) §2)
  re-located every cited root cause in the tree at `2ec1c841`; line numbers
  have moved, so recheck them before editing. Read review-1 §2 "New facts"
  first: a mid-pass pause discards the pass today (`ocr.rs:821-825`), the
  job row decoder is strict, and the measurement structs deny unknown
  fields. Hardware checks
  (RTX 3090 repeatability, live two-root restart, both themes × locales) need
  a person: queue them in [`maintainer-queue.md`](../maintainer-queue.md),
  do not block on them.

## Context and goal

Field investigation of a populated two-root Windows workstation (20 logical
cores, 64 GiB RAM, RTX 3090 24 GB, 6,199 indexed files, 145,407 passages,
167 image-only PDFs), from the app log (`%LOCALAPPDATA%\ai.seeky.desktop\logs\`)
and the provider measurement cache
(`%APPDATA%\ai.seeky.desktop\cache\providers\measurements.json`), found two
coupled groups of defects. Line numbers are at `716b0236`.

### Group A — startup indexing stall, high CPU, `0/s`, stuck footer

| Symptom | Root cause | Evidence |
|---|---|---|
| High CPU on every restart while semantic embedding looks stuck for 3–4 min, then accelerates | **OCR priority inversion on every startup.** `activate_installed_ocr()` → `install_ocr_engine()` → `reenqueue_ocr_candidates()` (`crates/seeky-engine/src/indexing/scheduler.rs:432-473`) re-enqueues all remaining image-only PDFs with `JobTrigger::CapabilityReady` (`BAND_RECONCILE = 3`, `aging_floor = BAND_USER_OPEN = 0`). Coalescing (`crates/seeky-store/src/jobs.rs:60-81`) rewrites each pending row's trigger from `BulkScan` to `CapabilityReady` and its priority to `min(old, 3)`, keeping the old `enqueued_at`, so every OCR PDF ages straight to priority 0, ahead of ~4,900 text `BulkScan` files (floored at 1). Compounding it, `claim()` (`scheduler.rs:1413-1460`) fetches a 64-row ready window ordered by **stored** priority and ages only in memory, so 167 rows at stored priority 3 fill the window and no stored-priority-4 text row is a candidate. | Log 15:42–15:45Z: coverage crawled `17,680/145,407 → 17,958/145,685`, numerator and denominator growing together at 0.15–0.23 files/s from CPU OCR. Once OCR drained at 15:45Z, text embedding ran at **6.72 files/s, ~77 passages/s**. |
| Speed `0/s` and coverage frozen for minutes while `1 in flight` pegs CPU | **All-or-nothing 500-page OCR passes, a job-only 10 s rate meter, no OCR visibility.** `OcrPass::run()` (`crates/seeky-engine/src/indexing/ocr.rs:814-945`) processes up to 500 pages at 300 DPI before writing one passage. `RateMeter` (`indexing/rate.rs:20, 88-112`) counts completed files in a 10 s window, so any file over 10 s shows `0/s` with no sign that OCR runs. | Screenshot: `Semantic: 4,968 pending · 1 in flight · 0 failed · 0/s`, `5,077 of 132,804 embedded (3.8%)`. |
| Footer says `"Watching · applying changes…"` until the whole backlog is 0 | **Unwired v1→v2 status bar fallback.** `App.tsx:455, 706-715` takes the busy branch whenever `health.indexing` is true (v2 `lanes_active`), but the v2 scheduler never emits `index-progress` (only the explicit root reindex at `engine.rs:3181, 3218` does), and `health.current_file` is never set to `Some(...)` (`engine.rs:3169, 3198, 3233` only clear it). | `rg "current_file\|index_progress"`: no scheduler emitter. |
| Heavy background CPU even in `DEFAULT` mode | `default_indexing_threads()` (`crates/seeky-core/src/infer.rs:720-730`) is `available_parallelism() / 2`, and OCR loads with `session_config_for()` (`engine.rs:2651`) instead of the governor hint. | Log 15:42:16Z: OCR and embedder both on CPU with 10 threads. |

### Group B — unreliable "Test speed (CPU vs GPU)" and broken `Auto` GPU selection

| Symptom | Root cause | Evidence |
|---|---|---|
| OCR **never** uses WebGPU under `Auto`, even when GPU wins by 43% | **An indexing-only component evaluated as dual-workload.** `load_installed_ocr_inner()` (`engine.rs:2639-2652`) calls `session_decision_for()` + `decision.shared_policy()`. `session_decision()` (`crates/seeky-engine/src/provider.rs:361-405`) always evaluates `Workload::Query` first; OCR never measures `Query`, so `Query` refuses WebGPU with `NotMeasured` and picks CPU. `shared_policy()` then returns CPU both when paused and when running (`Query = CPU ≠ Indexing = WebGPU` is a split). OCR cannot select WebGPU under `Auto`. | `measurements.json`: OCR WebGPU 43.90/s vs CPU 30.63/s. Log: `provider refused ... model_id="ocr/ppocrv6-tiny" reason=NotMeasured workload=Query` → `cpu/native/0`. |
| A speed test run while paused forces the embedder's indexing session to CPU even when WebGPU wins | `session_decision_for()` (`engine.rs:1102`) sets `indexing_running = (mode != Paused)`; paused, it skips `Workload::Indexing` and installs a CPU placeholder, and `IndexControl::set_mode()` (`indexing/control.rs:40-60`) never rebuilds the embedder on resume. | Right after a run reported `Indexing: WebGPU (+50%)`, `bekko-a8m` loaded `Indexing` on `cpu/native/0`. |
| OCR speed test understates the GPU | **Blank white 640×480 probe.** `benchmark.rs:335-342` passes `vec![255u8; 640 * 480 * 3]`; the detector finds 0 boxes, so the recognizer (most of real OCR compute) never runs. | `crates/seeky-infer/src/benchmark.rs:337`; `ocr_detrec/mod.rs:256-274`. |
| Embedder indexing test makes the GPU look 3× slower than CPU | **8 short sentences** (`PROBE_PASSAGES`, `benchmark.rs:23-32`, ~9 ms on CPU). At that size WebGPU launch and readback latency (~20 ms) dominates. | CPU 892.9/s (8.96 ms) vs WebGPU 285.5/s (28.0 ms). |
| Back-to-back tests swing 2.25–3× (`CPU +49%` → `WebGPU +50%`; rerank `GPU +152%` → `CPU +17%`; OCR `GPU +43%` → `CPU +70%`) | **`warmup = 1`, 2–3 runs, arithmetic mean over 15–45 ms, background indexing still running.** Fresh WebGPU sessions, the GPU P8→P0 clock ramp, and single-run jitter dominate a 2-run mean. | `benchmark.rs:106-120, 166, 215, 273, 301, 345, 370`; `engine.rs:2308-2365`. |

**Goal.** On restart, text semantic embedding starts within seconds while OCR
backfill waits; OCR commits progress every few seconds with visible page
progress; the footer tells the truth; back-to-back speed tests agree; and
`Auto` uses the GPU for OCR when the measurement says it wins outside the
tie band.

## Scope and non-scope

- In scope: the provider-decision model (per-component workloads, paused
  hybrid, resume rebuild); the speed-test harness, probes, isolation, and tie
  rule; OCR backfill scheduling (new trigger, aged-priority ready window,
  idempotent re-enqueue, one-time repair); incremental OCR passes with a
  resume cursor; path-free lane activity; the v2 status bar; the ADR and spec
  amendments that authorize them.
- Not in scope: batched OCR `rec` inference and the `DEFAULT` thread-ceiling
  bake-off (WS-7). Split out at review (Q2, D13) into a follow-up plan
  written after Wave 5 lands; WS-7 below is its input.
- Not in scope: changing `throughput_per_s` units (stays jobs/s, SPEC-0007
  R43/R44); new OCR models or engines; NPU providers; any change to the
  query path's provider choice other than the tie rule.

## Approach and rejected alternatives

### WS-2 — `Auto` selection per component workload (Wave 3)

Files: `crates/seeky-engine/src/provider.rs`, `engine.rs`,
`indexing/control.rs`.

1. A `ComponentWorkloads` enum replaces the `indexing_running: bool`
   overload of `session_decision(...)`:
   ```rust
   #[derive(Clone, Copy, Debug, Eq, PartialEq)]
   pub(crate) enum ComponentWorkloads {
       QueryOnly,        // reranker
       IndexingOnly,     // OCR
       QueryAndIndexing, // text embedder
   }
   ```
   - `QueryOnly` evaluates only `Workload::Query`; `indexing_policy = None`;
     never emits `Indexing` refusals or `WorkloadSplit`.
   - `IndexingOnly` evaluates only `Workload::Indexing`, also while paused,
     with the usual battery and `use_gpu_for_background_indexing` rules;
     `policy = indexing_policy = Explicit(indexing.chosen.kind)`. Never
     evaluates `Query`, never emits `NotMeasured` for it or `WorkloadSplit`.
   - `QueryAndIndexing` evaluates both independently (R52), with the
     **paused hybrid**: select `Indexing` while paused (diagnostics show the
     real winner), build no accelerator indexing session while paused (a
     paused indexer holds no GPU memory), and on `Paused → Default |
     FullSpeed` or any change to `FullSpeed` re-run the decision and rebuild
     the indexing session (embedder and OCR) when its provider differs,
     before the next claim.
2. OCR loads with `session_config_with_hint(decision.policy,
   governor.hint())`, so CPU OCR honors `indexing_threads`.
3. `load_installed_ocr_inner` uses `IndexingOnly`, reports
   `decision.refusals` directly, and OCR reloads on
   `set_use_gpu_for_background_indexing`, `set_provider_policy`, or a
   `FullSpeed` toggle.

Rejected: building the accelerator indexing session while paused (holds GPU
memory for nothing); keeping today's skip-while-paused (the speed test then
cannot take effect until restart); keeping one shared policy for OCR (it is
the bug).

### WS-3 — a representative, isolated, stable speed test (Wave 3)

Files: `crates/seeky-infer/src/benchmark.rs`, `crates/seeky-engine/src/engine.rs`,
`indexing/scheduler.rs` or `control.rs`, optionally
`crates/seeky-core/src/provider.rs`, `apps/desktop/src/settings/SettingsView.tsx`,
the en/pt catalogs.

1. **Isolation.** An internal RAII `BenchmarkQuiesceGuard` on the scheduler
   or governor, separate from `paused_by_user` (never persisted, no "Paused
   by user" UI). While held, lanes claim nothing; `benchmark_providers()`
   waits up to ~2,000 ms for in-flight windows to yield. `OcrPass::run`
   checks the guard between pages and stops with a counted partial (commit
   the pages done, `pages_deferred > 0`). Today a mid-pass pause instead
   returns `Deferred` and discards the pass (`ocr.rs:821-825`); S4.2 moves
   the pause onto the same counted-partial path (D8). An embedding job
   checks the guard between windows. If
   the wait expires the test runs anyway and logs
   `benchmark_contended = true`. Dropping the guard wakes the lanes.
2. **Probes** (synthetic, no user data, no files, no new dependencies):
   - Embedder `Indexing`: 32 en/pt passages of ~160–220 words built
     deterministically from a few synthetic paragraphs (~8–10k tokens per
     call). `Query` stays batch-1.
   - Reranker `Query`: 16 passages of ~120–160 words, `max_pair_tokens:
     192`, production micro-batches (CPU 4, GPU 16).
   - OCR `Indexing`: a deterministic 1,200 × 1,600 RGB8 page with 24 dark
     lines of synthetic en/pt text drawn from an embedded 5×7 bitmap font
     (~500 bytes of `const`, authored for Seeky or from a verifiably
     public-domain source named in the commit, never copied from a licensed
     font, ADR-0022) at 3× scale. The warmup run
     must return at least 10 lines (logged as `ocr_probe_lines`), so the
     probe cannot degrade to a 0-box no-op.
3. **Harness.** `measure_median_ms(spec, f)` replaces
   `time_mean_ms(warmup, runs, f)`:
   ```rust
   struct MeasureSpec {
       min_warmup_runs: usize, // 3
       min_warmup_ms: u64,     // 250 (GPU clock ramp, pipeline compile)
       max_warmup_ms: u64,     // 1_500
       min_samples: usize,     // 5
       min_measure_ms: u64,    // 400
       max_samples: usize,     // 15
       max_measure_ms: u64,    // 2_500
   }
   ```
   Time caps win: warmup stops at `max_warmup_ms` after one run;
   measurement stops at `max_measure_ms` or `max_samples` after at least
   **3** samples, so a slow probe overruns by at most 3 iterations (CPU OCR
   at ADR-0058's 1.34 s/page gets 3 samples). The result carries the median,
   p25/p75, `samples`, and `capped`; a record with fewer than `min_samples`
   is stored and flagged.
4. **Tie rule** (a difference inside the spread is a tie): `Auto` keeps CPU
   (P1) when medians differ by less than `auto_min_improvement` **or** the
   IQRs overlap; Settings shows "about the same" for a tie.
5. **Transparency.** One privacy-safe `tracing::info!` per component with
   medians, IQRs, sample counts, `speedup_ratio` (and `ocr_lines`); the
   Settings copy says `Auto` decides per component and workload, not from
   the headline.
6. The full test takes roughly 15–25 s on a workstation and up to ~45 s on a
   4-core laptop; the real totals are measured and reported, not promised.

Rejected: more runs of the arithmetic mean (still skewed by one spike);
excluding indexing by pausing it through the user pause (persists and lies
in the UI).

### WS-4 — OCR backfill behind text embedding (Wave 2)

Files: `crates/seeky-core/src/indexing.rs`, `crates/seeky-store/src/ocr.rs`,
`crates/seeky-store/src/jobs.rs`, a schema step, `crates/seeky-engine/src/indexing/scheduler.rs`.

1. **Idempotent re-enqueue.** `reocr_candidates` (`seeky-store/src/ocr.rs:177-207`)
   excludes files that already have a pending semantic job in the active
   generation; it only enqueues files whose semantic row is absent or
   terminal while OCR provenance is missing or stale.
2. **A new persisted trigger `JobTrigger::OcrBackfill`** (string
   `"OcrBackfill"`), band `BAND_OCR_BACKFILL = 5`, aging floor
   `BAND_BULK = 4`: it runs after pending `BulkScan` text jobs (which age to
   1), ages among its own rows, and never starves once text drains.
   `reenqueue_ocr_candidates` uses it; `CapabilityReady` stays for
   `reenqueue_model_failures`. Coalescing treats `OcrBackfill` as the
   weakest trigger, so it never escalates a row. A `UserOpened`,
   `UserReindex`, or `Watcher` change on a scanned PDF keeps its own band
   (0–2), so a newly dropped scan is still OCR'd promptly.
3. **One-time repair** (schema step, one transaction, idempotent): pending
   semantic rows with `trigger = 'CapabilityReady'` whose file is an OCR file
   (an OCR provenance row or an `image_only` fast-lane job; the schema step
   cannot evaluate the identity-dependent candidate predicate, D20) become
   `OcrBackfill`, priority 5; model-failure retries of other files are
   untouched.
4. **Aged-priority ready window.** `ready`/`ready_semantic` order by
   `MAX(priority - (:now - enqueued_at) / :aging_ms, <floor by trigger>)`,
   the floor a `CASE` generated from `JobTrigger::aging_floor` so the two
   cannot drift; `claim()` keeps its in-memory sort as the tie-break. This
   fixes a general SPEC-0007-R11 weakness: more than 64 rows at a lower
   stored priority hide rows that aging would promote. Check the query
   plan; if the computed order defeats `idx_jobs_ready`, use a `UNION ALL`
   of small windows partitioned by (stored priority, aging-floor class),
   each ordered by `enqueued_at, id` — aging is monotone in age only within
   such a partition, so the union provably contains the aged top-k (D10).

Rejected: SPEC-0009 Q9's "priority value only, no new field" — the aging
floor comes from the persisted trigger, so a band-5 row with trigger
`CapabilityReady` still ages to 0; fixing the window alone or the trigger
alone leaves the other half of the inversion.

### WS-5 — incremental OCR passes and lane activity (Wave 4)

Files: `crates/seeky-core/src/indexing.rs`, `crates/seeky-engine/src/indexing/{ocr,lanes,scheduler}.rs`,
`crates/seeky-store/src/ocr.rs`, `apps/desktop/src/api/types.ts`,
`apps/desktop/src/indexing/{status.ts,FoldersView.tsx}`, the en/pt catalogs.

1. **Resume cursor first.** This brings the code in line with ADR-0058
   item 7 ("excludes pages that already have valid provenance"); it needs
   no ADR of its own (D11). Today reuse of a committed page first
   re-rasterizes it at 300 DPI to compute `raster_sha256` (`ocr.rs:829-850`),
   so with a small per-pass cap a 500-page PDF at 16 pages per pass costs
   ~8,000 renders instead of 500. Within one OCR identity (engine id,
   revision, preprocessing version) and one file content hash, a resumed
   pass starts at the first page without stored provenance and folds the
   stored outcomes from `ocr_pages` without rasterizing them. Raster-hash
   reuse stays for a full re-OCR after an identity or content change (R20).
2. **Then a pass budget.** `ocr.max_pass_ms` (provisional `10_000`): the pass
   stops before the next page once spent, after at least one page;
   `max_ocr_pages_per_pass` stays as a ceiling. The counted-partial path is
   unchanged (`pages_deferred > 0` → `PartialOcred` → `commit_progress`),
   and the pass's passages are embedded at once. `OcrPass::run` also yields
   to active queries between pages.
3. **`LaneActivity`**, an optional path-free field on `LaneStatus`
   (`#[serde(default, skip_serializing_if = "Option::is_none")]`):
   ```rust
   #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
   #[serde(tag = "stage", rename_all = "snake_case")]
   pub enum LaneActivity {
       Extracting,
       Embedding { done: u32, total: u32 },
       Ocr { page: u32, total_pages: u32 },
   }
   ```
   Held in memory per lane (no SQLite writes, no paths, no text); set before
   each OCR page and each embedding window, cleared when the job finishes or
   yields; picked up by the 2 s status poll. `throughput_per_s` stays jobs/s.
4. **Folders view**: when `lane.activity` is present, a secondary line —
   en `Running OCR · page {page} of {total}` / `Embedding passages · {done}
   of {total}`; pt `Executando OCR · página {page} de {total}` / `Gerando
   vetores · {done} de {total}`. No fabricated ETA; the real `0/s` stays.

Rejected: lowering the page cap alone (e.g. 16) — quadratic re-rasterizing;
changing `throughput_per_s` to passages/s (breaks R43/R44 consistency with
`pending` and `eta_s`).

### WS-6 — the v2 status bar (Wave 5)

A pure `statusBarView(input)` in `apps/desktop/src/indexing/status.ts`,
driven by `IndexStatus`, `RootCoverage[]`, `GovernorStatus`, and
`IndexHealth`, replaces the legacy `progress` / `health.current_file`
fallback in `App.tsx` (lines 703–728 at baseline):

| Engine state | Dot | Footer (en) | Footer (pt) | Bar |
|---|---|---|---|---|
| Explicit root reindex (v1 `index-progress`) | busy | `Reindexing {folder}` (root display name only) | `Reindexando {folder}` | existing phase bar |
| Governor paused, pending > 0 | neutral | `Indexing paused · {count} remaining` | `Indexação pausada · {count} pendentes` | none |
| `reconcile === walking` | busy | `Scanning folders · {scanned} checked` | `Verificando pastas · {scanned} verificados` | none |
| Fast lane active | busy | `Indexing files · {pending} remaining` | `Indexando arquivos · {pending} pendentes` | none |
| Semantic lane in `Ocr` activity | busy | `Running OCR · page {page}/{total} ({pending} files left)` | `Executando OCR · página {page}/{total} ({pending} arquivos restantes)` | optional coverage |
| Semantic lane embedding | busy | `Embedding · {pct}% ({pending} files left)`, or without `{pct}` when coverage is not measurable | `Indexação semântica · {pct}% ({pending} arquivos restantes)` | `displayRatio` |
| Idle with an index issue | issue | existing `status.indexIssue` | existing | none |
| Idle, caught up | ready | existing `status.filesSearchable` | existing | none |

Coverage uses `displayRatio` (truncated, never rounded up to 100%,
SPEC-0014-R32). No logic in `App.tsx`.

### WS-7 — follow-up performance (moved to a follow-up plan, D13)

1. **Batched `rec`.** `DetRecOcrEngine::recognize_page_detailed`
   (`ocr_detrec/mod.rs:260-274`) recognizes one line per call (30–80 GPU
   round-trips per page). Sort crops by resized width, group into micro-
   batches of 8–16 right-padded to the batch's width, one `rec` call each.
2. **`DEFAULT` thread ceiling.** Bench `(cores / 4).clamp(1, 4)` in
   `DEFAULT` vs `(cores * 3 / 4).max(2)` in `FULL_SPEED`, reporting
   throughput and S5 search interference; lock by ADR only if the results
   support it.

## Waves

Step states and rules: [`_template.md`](../_template.md). Each step is one
green commit with `Plan: 2026-12-04-indexing-ocr-and-provider-speed` and
`Step:` lines.

### Wave 1 — Records: ADR-0060 and spec amendments

- [x] S1.1 Write ADR-0060 "Incremental OCR passes" (supersedes ADR-0058's OCR per-pass default only; hidden setting `ocr.max_pass_ms` provisional 10_000, clamped to 1_000–120_000, with at least one page; page cap kept as a ceiling; the resume cursor is ADR-0058 item 7 conformance, cited not re-decided; values confirmed by the S4.5 bench report); add it to the ADR index; ADR-0058's status line gets "Superseded in part by ADR-0060".
- [x] S1.2 Write ADR-0061 "Speed-test methodology and the `Auto` tie rule" (refines ADR-0053 item 7 / ADR-0025 item 1: time-bounded warmup, median of at least 3 samples, IQR-overlap or below-`auto_min_improvement` is a tie, CPU wins ties); add it to the ADR index and a "Refined by ADR-0061" note on ADR-0053. Use the next free numbers if 0060/0061 are taken.
- [x] S1.3 Amend SPEC-0012: R49 per-component workloads (`QueryOnly`, `IndexingOnly`, `QueryAndIndexing`; only a shared-session dual-workload component can produce `WorkloadSplit`); R52 paused hybrid and resume rebuild; R50 or a new R55 for probe representativeness, warmup/median with cap precedence, lane isolation, and the tie rule per ADR-0061. §6.1 test names from Wave 3.
- [x] S1.4 Amend SPEC-0007: §5.2/R11 `JobTrigger::OcrBackfill` (band 5, aging floor 4) and the repair of escalated rows; §5.3 ready window ordered by aged priority; optional path-free `LaneStatus.activity`. R43/R44 unchanged. §6.1 test names from Waves 2 and 4.
- [x] S1.5 Amend SPEC-0009: R14 idempotent re-enqueue without escalation; §4.5/R18/R25 per ADR-0060; R22 a pause or the benchmark guard stops a pass between pages as a counted partial (pages done are committed; cancellation still discards); Q9 resolved by `OcrBackfill`.
- [x] S1.6 Amend SPEC-0014: the v2 status bar projection (states of WS-6, en/pt, no fabricated counts, never a file path; the explicit root reindex names the root only).
- [x] S1.7 Acceptance review of ADR-0060, ADR-0061, and the four amendments by a separate session that wrote none of them, preferably another model family (ADR-0029, Q1); record the verdict in Decisions and set the records to Accepted.

**Acceptance:** ADR-0060, ADR-0061, and the amendments Accepted; every new requirement
names its tests in §6.1 with status Specified, so implementation waves can
mark them Implemented.
**Tests:** `python tools/spec-tests/spec_tests.py --check`,
`python tools/plan-status/plan_status.py --check`.

### Wave 2 — OCR backfill behind text embedding (WS-4)

- [x] S2.1 Add `JobTrigger::OcrBackfill` and `BAND_OCR_BACKFILL` with its string form and aging floor (no writer yet).
- [x] S2.2 Schema step (bumps `user_version`): demote escalated OCR rows to `OcrBackfill`, keep model-failure retries; upgrade and idempotence tests. It must land before any code writes `'OcrBackfill'` (D7).
- [x] S2.3 Make `reocr_candidates` skip files already pending in the active generation; enqueue OCR backfill with `OcrBackfill`; coalescing never escalates with it.
- [x] S2.4 Order the ready window by aged priority in SQL, floors generated from `JobTrigger::aging_floor`; check the query plan; property test and a `claim()` microbenchmark at 100k pending rows, before/after (D10).
- [x] S2.5 Engine integration test of a restart with text and OCR backlogs; queue the live two-root restart check for the maintainer.

**Acceptance:** with 100 text files and 20 image-only PDFs pending, a
restart that installs OCR embeds the text files first and OCR afterwards;
a database escalated by earlier builds is repaired once.
**Tests:** `ocr_backfill_band_ranks_below_bulk_text_even_after_aging`,
`ocr_backfill_trigger_round_trips_through_its_string_form` (seeky-core);
`reocr_candidates_skips_files_already_pending_in_active_generation`,
`repeated_capability_ready_rewrites_no_pending_row`,
`coalescing_never_escalates_with_ocr_backfill`,
`user_open_escalates_a_pending_ocr_backfill_row`,
`migration_demotes_escalated_ocr_rows_and_keeps_model_retries`,
`ocr_backfill_repair_is_idempotent`,
`previous_schema_upgrades_through_the_ocr_backfill_step`,
`ready_window_orders_by_aged_priority_past_a_full_window_of_lower_stored_priority`,
`ready_window_top_k_equals_full_aged_sort` (property test)
(seeky-store, plus the `claim()` microbenchmark at 100,000 pending rows);
`startup_with_text_and_ocr_backlog_embeds_text_files_first_before_ocr`
(seeky-engine, fake clock, OCR, and embedder).

### Wave 3 — `Auto` selection and a reliable speed test (WS-2, WS-3)

- [x] S3.1 `ComponentWorkloads` in `session_decision`; OCR as `IndexingOnly` with the governor hint; reload OCR on GPU-policy and `FullSpeed` changes.
- [x] S3.2 Paused hybrid for `QueryAndIndexing`: select while paused, build on run, rebuild on resume or `FullSpeed`.
- [x] S3.3 `measure_median_ms` with `MeasureSpec` cap precedence; median, IQR, `samples`, `capped` in the measurement record (old records still load; confirm a measurement-file parse failure means "not measured", never a startup error); the tie rule in `Auto` (ADR-0061).
- [x] S3.4 Representative probes: embedder indexing batch, reranker passages, synthetic OCR page with the bitmap font (provenance per WS-3 item 2) and the 10-line warmup check.
- [x] S3.5 `BenchmarkQuiesceGuard`: lanes stop claiming, OCR stops between pages as a counted partial (commits the pages done), embedding yields between windows; `benchmark_contended` on timeout.
- [x] S3.6 Structured per-component speed-test log line; Settings breakdown copy and "about the same" for ties, en/pt.
- [x] S3.7 Queue the RTX 3090 repeatability check (5 back-to-back runs) and the `hw-tests` OCR probe run for the maintainer.

**Acceptance:** OCR selects WebGPU under `Auto` when measured faster
outside the tie band, with no `NotMeasured` or `WorkloadSplit` refusal; a
speed test run while paused takes effect on resume without restart; on the
hardware check, 5/5 runs give the same verdict per component (a switch
between a winner and "tie" only within `auto_min_improvement` of the
threshold) and medians stay within ±10%.
**Tests:** `ocr_indexing_only_auto_selects_webgpu_when_measured_faster`,
`ocr_indexing_only_auto_respects_battery_and_background_gpu_policy`,
`paused_speed_test_followed_by_resume_uses_measured_webgpu_for_indexing`,
`paused_indexing_builds_no_accelerator_session`,
`reranker_query_only_auto_never_evaluates_indexing`,
`ocr_cpu_session_takes_the_governor_indexing_threads`,
`ocr_reloads_when_the_gpu_policy_changes_its_provider` (seeky-engine);
`measure_median_ms_ignores_single_outlier_spike`,
`measure_median_ms_honors_warmup_and_budget_caps`,
`measure_median_ms_keeps_three_samples_when_time_cap_hits_first`,
`auto_treats_overlapping_iqrs_as_a_cpu_tie`,
`record_without_spread_is_judged_by_threshold_only`,
`measurement_file_without_spread_still_loads`,
`unparseable_measurement_file_means_not_measured`,
`synthetic_ocr_probe_page_has_high_contrast_text_bands`,
`ocr_probe_with_too_few_lines_records_nothing` (seeky-infer or
seeky-core, where the code lives);
`benchmark_providers_quiesces_and_restores_scheduler_without_persisting_user_pause`,
`ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken`,
`speed_test_runs_contended_after_the_wait_bound`,
`provider_report_marks_a_tie_per_workload`,
`speed_test_log_carries_counts_and_timings_only` (seeky-engine);
`ocr_probe_page_triggers_both_detector_and_recognizer` (`hw-tests`).
The names are SPEC-0012 v0.11 §6.1 (R55–R60).

### Wave 4 — Incremental OCR passes and lane activity (WS-5)

- [x] S4.1 Resume cursor: a resumed pass starts at the first page without stored provenance and never rasterizes committed pages; raster-hash reuse only after an identity or content change.
- [x] S4.2 `ocr.max_pass_ms` pass budget (hidden setting, clamped, at least one page, page cap as ceiling); yield to queries between pages; a mid-pass pause stops as a counted partial instead of discarding the pass (D8); the setting loads from old settings files.
- [x] S4.3 `LaneActivity` on `LaneStatus` in the engine, set per OCR page and embedding window, cleared on finish or yield.
- [x] S4.4 TypeScript types, `laneView`, Folders secondary line, en/pt strings.
- [x] S4.5 `seeky-bench` before/after report on the image-only PDF set for the ADR-0060 gate; confirm or change the provisional values through ADR-0060's follow-up.

**Acceptance:** a large scanned PDF commits passages about every 10 s with
visible page progress; each page is rasterized once across passes; total OCR
wall time per file does not regress beyond the CI and time to the first
committed page drops (report in `docs/benchmarks/results/`).
**Tests:** `ocr_pass_commits_incrementally_at_time_budget_and_resumes_without_redoing_pages`,
`resumed_ocr_pass_never_rasterizes_committed_pages` (counting fake raster
source), `changed_identity_or_content_falls_back_to_raster_hash_reuse`,
`ocr_pass_paused_mid_pass_commits_completed_pages`,
`ocr_pass_always_commits_at_least_one_page`,
`ocr_max_pass_ms_is_clamped_and_defaults_when_malformed`,
`ocr_pass_yields_to_an_active_query_between_pages`,
`lane_status_reports_ocr_and_embedding_activity_without_paths`,
`lane_status_without_activity_omits_the_field`
(seeky-engine); `lane_view_maps_ocr_and_embedding_activity`,
`lane_activity_line_keeps_the_engine_rate` (SPEC-0014-R102,
`apps/desktop/tests/unit/`); `npm run i18n:check`.

### Wave 5 — The v2 status bar (WS-6)

- [x] S5.1 Pure `statusBarView` in `indexing/status.ts` with a unit test per state of the WS-6 table.
- [x] S5.2 Wire it into `App.tsx`, removing the legacy fallback; en/pt strings; queue the manual check in both themes and locales.

**Acceptance:** the footer never sticks on "Watching · applying changes…"
during bulk indexing; it shows paused, scanning, fast, OCR, and embedding
states and switches to "N files searchable" when caught up.
**Tests:** `status_bar_reindex_names_the_root_only`,
`status_bar_paused_is_neutral_with_remaining_count`,
`status_bar_scanning_shows_the_checked_count`,
`status_bar_fast_lane_shows_remaining_files`,
`status_bar_ocr_shows_page_progress`,
`status_bar_embedding_shows_truncated_coverage`,
`status_bar_embedding_without_coverage_omits_the_percentage`,
`status_bar_idle_shows_issue_or_searchable_count`,
`status_bar_follows_the_state_order`,
`status_bar_never_shows_a_path_or_unreported_count`
(SPEC-0014-R101, `apps/desktop/tests/unit/`);
`npm run build`, `format:check`, `theme:check`, `i18n:check`, `test:unit`.

## Affected files and modules

- `crates/seeky-core`: `indexing.rs` (`JobTrigger`, bands, `LaneStatus`,
  `LaneActivity`), optionally `provider.rs`.
- `crates/seeky-store`: `jobs.rs`, `ocr.rs`, a schema step.
- `crates/seeky-infer`: `benchmark.rs`.
- `crates/seeky-engine`: `provider.rs`, `engine.rs`,
  `indexing/{scheduler,control,ocr,lanes,rate}.rs`.
- `apps/desktop/src`: `api/types.ts`, `indexing/{status.ts,FoldersView.tsx}`,
  `App.tsx`, `settings/SettingsView.tsx`, `i18n/locales/{en,pt}.json`;
  `apps/desktop/tests/unit/`.
- Docs: ADR-0060, ADR-0061, and the ADR index, ADR-0058's status line,
  ADR-0053's "Refined by" note;
  SPEC-0007, SPEC-0009, SPEC-0012, SPEC-0014; `docs/benchmarks/results/`.

Public contracts (AGENTS.md §4.2) and compatibility:

- **`JobTrigger` persisted enum** gains `OcrBackfill`. An existing database
  upgrades through the repair step. The step bumps `user_version`, so an
  older binary refuses the upgraded database with `SchemaTooNew`
  (`seeky-store/src/lib.rs`, existing behavior) before it reads a row;
  downgrade is not supported, as for every schema step. The job row decoder
  stays strict (`jobs.rs` maps an unknown trigger to an error, which
  `claim()` would turn into a silent stall), which is why the schema step
  lands before the first writer of `'OcrBackfill'` (S2.2 before S2.3, D7).
- **SQLite schema**: one new step (data repair only, no new column).
- **`LaneStatus`** event payload: additive optional `activity`; older UI
  builds ignore it.
- **Settings**: new hidden key `ocr.max_pass_ms` with a default, clamped on
  load; an old settings file loads unchanged; an older binary ignores the
  key.
- **Provider measurement file**: new fields (`samples`, `capped`, IQR) with
  defaults; an old file still loads, and its records count as unflagged.
  `WorkloadMeasurement` and `MeasurementTable` are
  `#[serde(deny_unknown_fields)]`, so an older binary cannot read a new
  file: it sees no measurements, `Auto` refuses accelerators with
  `NotMeasured` and serves CPU (P1) until the user reruns the speed test.
  S3.3 confirms that path is a fallback, not a startup error.
- No Tauri command name or argument changes.

## Risks and rollback

| Risk | How it shows | Rollback |
|---|---|---|
| The aged-priority `ORDER BY` defeats the jobs index | `claim()` latency rises on large queues | Partitioned `UNION ALL` windows (S2.4, D10); else revert S2.4 alone |
| The repair step misclassifies a model-retry row | A model retry waits behind text | The step is narrow (current OCR candidates only) and tested; revert the step, rows re-escalate on next retry |
| OCR backfill starves | OCR never runs while text arrives continuously | Aging among band-5 rows; bulk text drains; covered by the S2.5 test |
| Paused hybrid rebuilds sessions too often | Session reload churn on mode toggles | Rebuild only when the provider differs; revert S3.2 |
| Larger probes lengthen the speed test | Users wait 25–45 s | Per-component progress; caps in `MeasureSpec` |
| The pass budget slows total OCR | Bench report shows a regression beyond the CI | Raise `ocr.max_pass_ms` or keep the page cap as the bound via ADR-0060's follow-up; revert S4.2 |
| The quiesce guard leaks | Lanes stay idle after a test | RAII drop on every path, tested; revert S3.5 |

Each wave lands as its own PR from the plan branch and reverts on its own.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Who accepts ADR-0060 and the spec amendments? | maintainer; delegated reviewer (ADR-0029) | **Answered (D12):** a delegated reviewer that wrote none of the records, preferably another model family; no hard stop | S1.7 |
| Q2 | Keep Wave 6 in this plan or split it out? | keep; separate plan after Wave 5 | **Answered (D13):** split out; WS-7 is the input of a follow-up plan | — |
| Q3 | Is `ocr.max_pass_ms` user-visible in Settings? | hidden setting; Settings control | **Answered (D12):** hidden, clamped to 1,000–120,000 ms, until the S4.5 report says a single default does not fit | S4.2 |

## Decisions

### D27 — The spread rides the record with serde defaults, not a schema bump (2026-12-04, S3.3)

- Context: ADR-0061 needs the interquartile span next to each median to call a
  tie, and `WorkloadMeasurement`/`MetricSpread` are `deny_unknown_fields`.
  `MEASUREMENT_SCHEMA_VERSION` says it is bumped on a field change, and every
  reader discards a record whose version differs.
- Chosen: `spread: Option<MetricSpread>`, `samples`, and `capped` are additive
  with `#[serde(default)]`, and the version stays 1. A record written by an
  earlier build loads with no spread and is judged by the improvement threshold
  alone (`record_without_spread_is_judged_by_threshold_only`); bumping would
  throw away every user's measurements on upgrade for fields that only refine a
  tie. A corrupt or unparseable file is still an empty table, never an error
  (`unparseable_measurement_file_means_not_measured`), and a *newer* build's
  record with the fields is refused by an older one as before, which is safe:
  no measurement means `NotMeasured` means CPU (P1).
- The spread is stored in the metric's own unit, and throughput's percentiles
  are inverted from its sample times, because throughput runs opposite to time.
- Rejected: adding percentiles to the `WorkloadMetric` variants (they have
  ~50 literal construction sites across eight files for a field only the
  selection reads); a separate spread table keyed by tuple (a second durable
  format to migrate for no gain).

### D26 — A resume rebuilds the text session only when a model is installed (2026-12-04, S3.2)

- Context: the paused hybrid keeps both workloads *selected* while paused so the
  diagnostics show the measured winner, but builds no indexing session
  (`SessionDecision::session_policies(paused)`). Resuming must therefore replace
  the cached embedder, and the established pattern
  (`set_use_gpu_for_background_indexing`) drops the cached session and lets the
  next claim rebuild it.
- Chosen: the governor-mode hook drops the cached text session and wakes the
  lanes, then reloads an installed OCR session — but only when
  `text_model_dir(state)` resolves. A missing model would otherwise leave the
  app without the embedder it was already serving queries with, and the S2.5
  harness injects an embedder with no model to rebuild from (dropping it made
  the restart test's 20 OCR jobs defer as `model_unavailable` until the 10 s
  deadline, which is how the guard was found).
- Rejected: an `injected_embedder` flag on `Inner` (a second test-only knob next
  to `test_lexical`); rebuilding eagerly inside the hook (a ~1 s ONNX load on
  the caller's thread, where dropping plus a wake keeps the resume cheap).

### D25 — `ComponentWorkloads` retires the shared-session refusal (2026-12-04, S3.1)

- Context: `session_decision` took `indexing_running: bool` and always evaluated
  `Workload::Query`, so OCR — an indexing-only component — refused WebGPU with
  `NotMeasured` for a workload it never serves, and `shared_policy()` then
  served CPU (`WorkloadSplit`). SPEC-0012-R55 (Accepted, v0.11) replaces R49:
  each component declares the workloads it serves, and `WorkloadSplit` is
  reserved for a component that serves both with one session, of which none
  ships.
- Chosen: a `ComponentWorkloads` enum (`QueryOnly` reranker, `IndexingOnly`
  OCR, `QueryAndIndexing` text embedder) replaces the flag. A single-workload
  component serves that workload's choice from both policies, so no caller can
  build a second session by accident. OCR loads through
  `session_config_with_hint`, so its CPU session takes the governor's indexing
  threads and batch budget (R55). The shared-session machinery
  (`shared_policy`, `is_split`, `shared_session_refusals`) and its three R49
  tests are removed: nothing emits `WorkloadSplit` any more, and the divergent
  workloads of the text embedder are two independent sessions (R52). A mode
  change now runs an `IndexControl` hook that rebuilds an installed OCR
  session, and `providers.use_gpu_for_background_indexing` reloads it like
  `providers.policy` already did (R55).
- Verify seam: the reload triggers are covered by the decision they act on
  (`ocr_reloads_when_the_gpu_policy_changes_its_provider`); the end-to-end
  reload needs an installed ONNX pack, so it joins the S3.7 hardware item
  instead of pretending to a hardware-free test.
- Revert: restore the flag and the shared-session path; R55 stays Accepted but
  unimplemented.

### D24 — The restart ordering is witnessed by the event stream, from a paused start (2026-12-04, S2.5)

- Context: S2.5's acceptance is "with 100 text files and 20 image-only PDFs
  pending, a restart that installs OCR embeds the text files first and OCR
  afterwards". Two things made the obvious test flaky. (1) A restart has no
  text backlog in a test that let the earlier session finish, so the pending
  rows have to be seeded; and if the earlier session really embedded them,
  the embedding cache answers for every passage, so the fake embedder is
  never called and cannot witness an order. (2) With nothing pending at open,
  there is no deterministic moment at which both backlogs are pending: the
  semantic lane can drain 100 cached text jobs before the install lands.
- Chosen: three deterministic steps instead of a race. The earlier session
  indexes the corpus with no OCR pack (scans settle `image_only`, the text
  files are embedded, the text generation exists). The restart's durable
  state is then seeded the way the field database had it: 100 `BulkScan`
  semantic rows, and the persisted `index.paused = 1` user setting, which the
  engine honours at open (`engine.rs:1740-1745`), so no lane claims anything
  before the transition. The install then re-enqueues the 20 scans through
  the production path (returns 20, SPEC-0009-R31 intact), the status shows
  120 pending with nothing in flight, and the ordering witness is the
  semantic `IndexerEvent::JobFinished` stream, which carries `ocr: Some(..)`
  for a job that ran an OCR page (the shape SPEC-0009 §7.1 A-3 added) and
  `ocr: None` otherwise. The test asserts the first 100 finishes carry
  `ocr: None` and every later one `ocr: Some(..)`.
- Rejected: gating the embedder to park a text job (it is not called on a
  cache hit, so the gate never opens); changing the file bodies to defeat
  the cache (a startup reconcile would re-enqueue the same files with a
  watcher band, so the test would no longer measure bulk text against
  `OcrBackfill`); a second `Store` handle read mid-run (two connections on
  one database for an assertion the status already carries).
- Verified as a regression test: with S2.3's trigger reverted to
  `CapabilityReady` (band 3, the pre-fix behaviour) the test fails with the
  20 OCR jobs first; with `OcrBackfill` it passes.

### D23 — The aged window reads `(priority, trigger)` partitions over a new index (2026-12-04, S2.4)

- Context: D10 planned a `UNION ALL` of windows partitioned by stored
  priority and aging-floor class over `idx_jobs_ready`. Measured at 100,000
  pending rows (release, `claim_window_microbenchmark_at_100k_pending_rows`):
  a floor-class filter is not in that index, so a class with no rows at a
  busy priority scans the whole priority (33 ms per claim); one partition per
  `(priority, trigger)` over a new index cut that to 2.9 ms, but 48 mostly
  empty partitions in one statement still cost about 2 ms; a row-value
  `(priority, trigger) >` seek cost 4 ms.
- Chosen: schema step 9 adds `idx_jobs_ready_trigger(lane, state,
  generation_id, priority, trigger, enqueued_at, id)`. The store walks the
  `(priority, trigger)` pairs that have pending rows (one seek per pair, by
  "next trigger at this priority" or "next priority"), reads each pair's
  oldest `k` ready rows, and merges them in Rust with `IndexJob::sort_key`,
  so the aging rule exists once, in `seeky-core`. Exact: within one priority
  and trigger the floor is fixed and the aged priority only falls with age.
  `idx_jobs_ready` stays for the companion query. Result: 0.11 → 0.29 ms p50
  per window read (0.34 ms through the store snapshot), about 0.2 ms per
  claim against a semantic job of about 150 ms.
- A new schema step rather than editing step 8, which was already pushed.
- Revert: revert S2.4 before it ships. After it ships, a store at v9 is
  refused by an older build (SPEC-0006-R6), as for any schema step, so a
  rollback ships a fix forward instead.

### D22 — An `OcrBackfill` enqueue onto a pending row is a no-op (2026-12-04, S2.3)

- Context: coalescing already kept the stronger trigger and the lower
  priority, so `OcrBackfill` never escalated; but it still reset `attempts`,
  the backoff, and `last_error_kind` of the pending row it landed on.
- Chosen: an `OcrBackfill` enqueue leaves a pending row entirely unchanged
  (SPEC-0007-R46 "weakest trigger", SPEC-0009-R31 "never rewrite an existing
  pending row"), so an OCR re-enqueue cannot clear another failure's backoff.
  A terminal row is re-armed at band 5 as before. Other triggers keep the
  existing reset.
- SPEC-0009 lists `repeated_capability_ready_rewrites_no_pending_row` as an
  integration test; it is a store integration test
  (`crates/seeky-store/tests/ocr_backfill_enqueue.rs`), as the plan's Wave 2
  test list places it, because an engine test cannot hold rows pending
  between two transitions without a pause hook. The engine path is covered by
  `capability_becoming_ready_reenqueues_candidates_without_reextraction`,
  which now asserts the `OcrBackfill` trigger.

### D21 — Schema step 8 and SPEC-0006's step list (2026-12-04, S2.2)

- Context: the repair is `user_version` 8 (`OCR_BACKFILL_SCHEMA`). SPEC-0006
  §4.2 lists the steps only up to 6 (`file_coverage`): step 7, the query
  indexes, was never recorded there. SPEC-0006 is outside this plan's
  affected files (AGENTS.md §4.6).
- Chosen: first, leave SPEC-0006 to the merger. The maintainer then asked
  for it on the plan branch (2026-12-04), so SPEC-0006 v0.8 records steps 7
  and 8 in §4.2 and §6.1 as a doc correction; SPEC-0006 joins this plan's
  affected files for that edit only. SPEC-0007-R47 is marked Implemented here (a plan record);
  the specs index count for SPEC-0007 is a shared file and goes in the PR.

### D20 — Wave 1 records accepted with fixes (2026-12-04, S1.7)

- By: llm:claude-opus-5-5 (delegated acceptance reviewer, ADR-0029;
  [`review-2.md`](review-2.md)), a separate session that wrote none of the
  records; same model family as their author (another family was not
  available in this session).
- Options: accept; return to the author
- Chosen: accept ADR-0060, ADR-0061, SPEC-0012 v0.11, SPEC-0007 v0.13,
  SPEC-0009 v0.7, and SPEC-0014 v0.18 as reviewed at `5a22418c`, with six
  small fixes made at acceptance: (1) SPEC-0007-R47's repair predicate is
  identity-free (OCR provenance row or `image_only` fast-lane job), because
  `reocr_candidates` takes the active OCR identity and a schema step has
  none; a pending model retry of an OCR file is demoted with it; WS-4 item
  3 follows. (2) SPEC-0007-R46 and its §5.2 note state the tie with bulk
  text younger than one aging step (review-1 N5) instead of "never outranks
  bands 0–4 at any age". (3) SPEC-0009-R32 counts the page cap in attempted
  pages, as `OcrPass::run` does. (4) SPEC-0012 R4, R43, and R48 carry a note
  that R58 adds the IQR condition (R48 said `NotFasterThanCpu` is used
  *only* below the threshold). (5) ADR-0060 also names ADR-0058 decision 7's
  "next page range at bulk priority" clause as superseded (a stopped pass
  keeps its job pending with its trigger and priority, as the code does)
  and lists cancellation as SPEC-0009-R25 does; the "Specs to amend"
  bullets of both ADRs name the amendments that were made. (6) ADR-0025's
  status line and index row note ADR-0061's refinement of its decision 1.
  No hard stop.
- Revert: set the records back to Proposed/draft wording and reopen S1.7.

### D19 — SPEC-0014 v0.18 shape (2026-12-04)

- By: claude-opus-5-5
- Options: amend R35 or the v1 status rows; add R101–R102 as Open in a new
  §3.7
- Chosen: §3.7 with R101 (status bar) and R102 (lane activity line), as for
  the other specs. The WS-6 table became an ordered rule list, because
  several of its states can hold at once (paused with a walking reconcile,
  fast and semantic lanes both busy) and the plan did not say which wins;
  the order follows the table. Paused with nothing pending falls through
  to the idle states. `{pct}` is the summed passage ratio across roots, the
  same counts R32 shows per root, truncated as R32 requires; the plan's
  `displayRatio` is the existing helper for that. Ten R101 and two R102
  test names replace the plan's unnamed "table tests".
- Revert: drop §3.7 and its rows before S1.7.

### D18 — SPEC-0009 v0.7 shape (2026-12-04)

- By: claude-opus-5-5
- Options: edit R14, R25, and R30 in place; add R31–R34 as Open with
  "on acceptance" notes on the rows they change
- Chosen: R31–R34, as D16 and D17 did; R14, R25, and R30 stay Implemented
  and true of today's code. One edit is in force at once: §4.5's page-cap
  key now reads `ocr.max_pages_per_pass`, the key the code reads (D14), a
  documentation fix rather than a behavior change. R32 carries the plan's
  "yield to queries between pages" (WS-5 item 2), which had no test; three
  test names were added (at least one page, clamp, query yield), plus
  `repeated_capability_ready_rewrites_no_pending_row` for R31. Q9 is marked
  resolved by SPEC-0007-R46.
- Revert: drop the v0.7 rows and notes before S1.7; keep the key fix.

### D17 — SPEC-0007 v0.13 shape (2026-12-04)

- By: claude-opus-5-5
- Options: amend R11's text; add R46–R49 as Open
- Chosen: new R46–R49, as D16 did for SPEC-0012, because R11 is Implemented
  and still true (aging and determinism are unchanged; R48 only fixes which
  rows are candidates). The repair is its own requirement (R47) because it
  is a persisted-format change with an upgrade and idempotence test, now
  named. `user_open_escalates_a_pending_ocr_backfill_row` was added so
  "weakest in coalescing" cannot be implemented as "never escalates";
  `lane_status_without_activity_omits_the_field` covers the additive
  payload. The plan's "§5.3 ready window" is in §5.2, where priority and
  the tie-break live. `reocr_candidates_skips_files_already_pending_in_active_generation`
  belongs to SPEC-0009-R14 (S1.5).
- Revert: drop the v0.13 rows and notes before S1.7.

### D16 — SPEC-0012 v0.11 shape (2026-12-04)

- By: claude-opus-5-5
- Options: edit the text of Implemented R4, R43, R48, R49, R52; add new
  requirements that supersede or refine them
- Chosen: new R55–R60 (Open), as v0.10 did for R52–R54. Editing an
  Implemented row's text would make it claim behavior the code does not
  have yet. R49 is marked superseded by R55 and R52's paused sentence by
  R56, "on acceptance"; R4/R43/R48 keep their text and R58 adds the IQR
  condition. Nine test names were added to Wave 3 where the plan named
  none (governor threads, OCR reload, spread-less records, unparseable file,
  log privacy, report tie, short OCR probe, contended run); the guard test
  keeps the reviewer's name
  `ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken`.
- Revert: drop the v0.11 section and the two status notes before S1.7.

### D15 — ADR-0061 details beyond the plan (2026-12-04)

- By: claude-opus-5-5
- Options: leave these to SPEC-0012; state them in the ADR
- Chosen: the ADR states three rules the plan implied but did not fix,
  because each changes what `Auto` does: an OCR probe that recognizes fewer
  than 10 lines fails the measurement instead of recording a no-op; a record
  from an older build (no spread) is judged by the threshold alone; a tie
  is reported as `NotFasterThanCpu`, so no new refusal variant is added.
- Revert: amend ADR-0061 before acceptance (S1.7).

### D14 — ADR-0060 names the page-cap key the code reads (2026-12-04)

- By: claude-opus-5-5
- Options: follow SPEC-0009 §4.5's `ocr.max_ocr_pages_per_pass`; follow the
  code's `ocr.max_pages_per_pass` (with the retired `ocr.max_pages_per_file`
  fallback)
- Chosen: the code's key, because renaming it would drop a stored setting;
  the spec is lower in precedence than the ADR being written, and S1.5
  corrects SPEC-0009 §4.5 to the key the code reads.
- Revert: rename in a later step with a fallback read of both keys.

### D13 — Wave 6 split out (2026-12-04, acceptance review, Q2)

- By: llm:claude-opus-5-5 (acceptance reviewer, [`review-1.md`](review-1.md))
- Options: keep Wave 6 gated last; split it into its own plan
- Chosen: split. Batched `rec` and the `DEFAULT` thread ceiling are
  independent of the defects fixed here, each needs its own bake-off and
  possibly an ADR, and keeping them would hold this plan `in progress` after
  its goal is met. WS-7 stays as the input of a follow-up plan written after
  Wave 5 lands.
- Revert: re-add the two steps as Wave 6 through a plan edit.

### D12 — Q1 and Q3 answered (2026-12-04, acceptance review)

- By: llm:claude-opus-5-5 (acceptance reviewer)
- Chosen: Q1 — a delegated reviewer (ADR-0029) accepts the records in
  S1.7; it must have written none of them and should be another model
  family; nothing in them is a hard stop. Q3 — `ocr.max_pass_ms` is a hidden
  setting, clamped to 1,000–120,000 ms with at least one page per pass,
  documented in ADR-0060.
- Revert: a plan edit.

### D11 — The resume cursor is ADR-0058 conformance (2026-12-04, acceptance review)

- By: llm:claude-opus-5-5 (acceptance reviewer)
- Chosen: ADR-0058 item 7 already says a pass excludes pages with valid
  provenance; the code rasterizes them first (`ocr.rs:842-851`). S4.1
  implements the accepted rule; ADR-0060 decides only the wall-clock budget.
- Revert: none needed.

### D10 — Property test, microbenchmark, and an exact partitioned window (2026-12-04, acceptance review)

- By: llm:claude-opus-5-5 (acceptance reviewer)
- Chosen: the aged-priority window is a scheduling-order and hot-path change,
  so S2.4 adds `ready_window_top_k_equals_full_aged_sort` and a `claim()`
  microbenchmark (AGENTS.md §6). If the computed `ORDER BY` sorts the whole
  pending set, the fallback partitions by (stored priority, aging-floor
  class): aging is monotone in age only within such a partition, so a union
  of per-partition windows ordered by `enqueued_at, id` contains the aged
  top-k.
- Revert: revert S2.4.

### D9 — The tie rule gets ADR-0061 (2026-12-04, acceptance review)

- By: llm:claude-opus-5-5 (acceptance reviewer)
- Options: specify the tie rule in SPEC-0012 only; an ADR refining
  ADR-0053 item 7
- Chosen: ADR-0061 (new S1.2). ADR-0053 item 7 says `Auto` picks WebGPU when
  it beats CPU by `auto_min_improvement`; adding an IQR-overlap tie changes
  that rule, and a spec ranks below an ADR (AGENTS.md §3, §4.4). Wave 1
  steps renumbered S1.2–S1.7.
- Revert: fold the rule back into SPEC-0012 if ADR-0061 is rejected.

### D8 — Pause and the quiesce guard keep the pages done (2026-12-04, acceptance review)

- By: llm:claude-opus-5-5 (acceptance reviewer)
- Chosen: today a mid-pass pause returns `Deferred` and discards every page
  of the pass (`ocr.rs:821-825`), so "defer as for `Paused`" would have made
  each speed test throw OCR work away. The guard (S3.5) and a user pause
  (S4.2) stop before the next page through the counted-partial path;
  cancellation keeps discarding. SPEC-0009 R22 is amended for both (S1.5).
- Revert: revert S3.5 / the pause hunk of S4.2.

### D7 — Downgrade compatibility and Wave 2 order (2026-12-04, acceptance review)

- By: llm:claude-opus-5-5 (acceptance reviewer)
- Chosen: the schema step bumps `user_version`, so an older binary refuses
  the database (`SchemaTooNew`); the "unknown trigger falls back to a safe
  band" idea is dropped and the row decoder stays strict. Because a strict
  decoder plus `claim()`'s `.ok()?` would stall a lane on an unknown
  trigger, the schema step (now S2.2) lands before the first writer of
  `'OcrBackfill'` (now S2.3); the window became S2.4. The measurement-file
  downgrade (an older binary cannot parse new fields, sees no measurements,
  serves CPU) is now stated in the compatibility list.
- Revert: a plan edit.

### D6 — Reshaped onto the plan template (2026-12-04)

- By: claude-opus-5-5
- Options: keep the flat design note driving work packages in the archived
  implementation plan; make it a plan of its own under ADR-0059
- Chosen: a plan of its own. The former WS-1 steps "record decisions in the
  decision log" and "add a work package per workstream to the
  implementation plan" are dropped: those documents are archived, decisions
  live here, and the waves are the work. ADR number 0060 is free (ADR-0059
  is the plan process).
- Revert: none needed; the design content is unchanged.

### D5 — Incremental OCR passes and lane activity (2026-12-04)

- By: plan author (revision 2)
- Options: lower the page cap; wall-clock pass budget with a resume cursor
- Chosen: resume cursor first, then a wall-clock budget (ADR-0060), plus a
  path-free `LaneActivity` and the v2 status bar, because a page cap alone
  makes re-rasterizing quadratic (P4).
- Revert: ADR-0060's follow-up restores the page cap as the bound.

### D4 — OCR scheduling priority (2026-12-04)

- By: plan author (revision 2)
- Options: change the priority value only (SPEC-0009 Q9); a new persisted
  trigger with its own aging floor
- Chosen: `JobTrigger::OcrBackfill`, the aged-priority ready window,
  idempotent re-enqueue, and a one-time repair, because the aging floor is
  derived from the trigger, so a priority value alone still ages to 0.
- Revert: map `OcrBackfill` back to `CapabilityReady` in a later schema step.

### D3 — Speed-test methodology (2026-12-04)

- By: plan author (revision 2)
- Options: more runs of the mean; isolated, representative probes with a
  time-bounded warmup, median, and a tie rule
- Chosen: the latter, because a difference inside the measured spread is a
  tie (AGENTS.md §6) and the CPU wins ties (P1).
- Revert: restore `time_mean_ms`; measurement records keep loading.

### D2 — Paused selection and resume rebuild (2026-12-04)

- By: plan author (revision 2)
- Options: skip `Indexing` while paused (today); build the accelerator
  session while paused; select while paused and build on run
- Chosen: select while paused, build on run, rebuild on resume or
  `FullSpeed` when the provider differs, because diagnostics stay truthful
  and a paused indexer holds no GPU memory.
- Revert: revert S3.2.

### D1 — Component workload classification (2026-12-04)

- By: plan author (revision 2)
- Options: one shared decision for every component; per-component workloads
- Chosen: `Reranker = QueryOnly`, `Ocr = IndexingOnly`,
  `TextEmbedder = QueryAndIndexing`, because OCR never runs a query and a
  shared policy makes WebGPU unreachable for it (SPEC-0012 R49 amended).
- Revert: revert S3.1.

## Log

- 2026-12-04 — plan author — design note written at baseline `716b0236`
  (revision 1), revised after code review (revision 2).
- 2026-12-04 — claude-opus-5-5 — moved to
  `docs/plans/2026-12-04-indexing-ocr-and-provider-speed/` and reshaped onto
  the plan template (process plan step S5.1); status `draft`, ready for
  review.
- 2026-12-04 — llm:claude-opus-5-5 — acceptance review
  ([`review-1.md`](review-1.md)) of `2ec1c841`: approved with fixes D7–D13
  (downgrade statement, Wave 2 order, pause/guard partial path, ADR-0061 for
  the tie rule, window property test and microbenchmark, Wave 6 split out,
  S4.3 split); Q1–Q3 answered; status `approved`.
- 2026-12-04 — claude-opus-5-5 — took ownership; S1.1: ADR-0060 "An OCR pass ends at a wall-clock budget" written (Proposed), ADR index row added, ADR-0058 status line notes the proposed partial supersession (D14). Next: S1.2.
- 2026-12-04 — claude-opus-5-5 — S1.2: ADR-0061 "Provider speed tests measure a stable median, and a tie keeps CPU" written (Proposed), ADR index row added, ADR-0053 status line notes the proposed refinement (D15). Next: S1.3.
- 2026-12-04 — claude-opus-5-5 — S1.3: SPEC-0012 v0.11 proposed: R55–R60 (component workloads, paused selection, ADR-0061 harness and tie rule, probes, lane guard), R49 and R52's paused sentence marked superseded on acceptance, §5.3/§5.16 notes, 22 §6.1 rows, changelog (D16). Next: S1.4.
- 2026-12-04 — claude-opus-5-5 — S1.4: SPEC-0007 v0.13 proposed: R46 `OcrBackfill`, R47 schema repair, R48 aged top-k window, R49 `LaneStatus.activity`; §4.1, §4.4, §5.2 notes, 7 §6.1 rows, changelog (D17). Next: S1.5.
- 2026-12-04 — claude-opus-5-5 — S1.5: SPEC-0009 v0.7 proposed: R31 idempotent `OcrBackfill` re-enqueue, R32 `ocr.max_pass_ms` budget, R33 resume cursor, R34 pause and guard as counted partials; §4.5 key corrected to `ocr.max_pages_per_pass` and `ocr.max_pass_ms` added; §5.2 note; Q9 resolved; 6 §6.1 rows; changelog (D18). Next: S1.6.
- 2026-12-04 — claude-opus-5-5 — S1.6: SPEC-0014 v0.18 proposed: §3.7 R101 (`statusBarView` in a fixed state order, en/pt strings, no paths or invented counts) and R102 (lane activity line, real rate kept); §4.9 and 12 §6.1 rows; changelog (D19). Records for Wave 1 are written. Next: S1.7 review.
- 2026-12-04 — llm:claude-opus-5-5 — S1.7: delegated acceptance review ([`review-2.md`](review-2.md)) of `5a22418c`: ADR-0060, ADR-0061, and the four spec amendments Accepted with six fixes (D20); no hard stop. Wave 1 done. Next: S2.1, and the Wave 1 PR.
- 2026-12-04 — claude-opus-5-5 — Wave 1 merged (bgeneto/seeky#174); specs index rows and changelog line added on `main` (`51ac8996`). S2.1: `JobTrigger::OcrBackfill`, `BAND_OCR_BACKFILL`, string form, aging floor; tests `ocr_backfill_band_ranks_below_bulk_text_even_after_aging`, `ocr_backfill_trigger_round_trips_through_its_string_form`; no writer yet. Next: S2.2.
- 2026-12-04 — claude-opus-5-5 — S2.2: schema step v7 → v8 (`migrate_v7_to_v8`) demotes pending semantic `CapabilityReady` jobs of OCR files to `OcrBackfill` at band 5 in one transaction; tests `migration_demotes_escalated_ocr_rows_and_keeps_model_retries`, `ocr_backfill_repair_is_idempotent`, `previous_schema_upgrades_through_the_ocr_backfill_step`; SPEC-0007-R47 Implemented; SPEC-0006 step-list gap noted for the merger (D21). Next: S2.3.
- 2026-12-04 — claude-opus-5-5 — SPEC-0006 v0.8 records schema steps 7 and 8 at the maintainer's request (D21). S2.3: OCR re-enqueue writes `OcrBackfill`; `reocr_candidates` skips files pending in the active generation; an `OcrBackfill` enqueue onto a pending row is a no-op (D22); tests `reocr_candidates_skips_files_already_pending_in_active_generation`, `repeated_capability_ready_rewrites_no_pending_row`, `coalescing_never_escalates_with_ocr_backfill`, `user_open_escalates_a_pending_ocr_backfill_row`; SPEC-0009-R31 Implemented. Next: S2.4.
- 2026-12-04 — claude-opus-5-5 — S2.4: aged ready window (SPEC-0007-R48) by `(priority, trigger)` partition over schema step 9's `idx_jobs_ready_trigger`, merged with `aged_priority` (D23); `JobTrigger::ALL`; tests `ready_window_orders_by_aged_priority_past_a_full_window_of_lower_stored_priority`, `ready_window_top_k_equals_full_aged_sort` (property, 96 cases), `ready_window_index_exists_on_new_and_upgraded_stores`, `job_trigger_all_lists_every_trigger_once`. Microbenchmark `claim_window_microbenchmark_at_100k_pending_rows` (release, 100,000 pending semantic rows plus 20,000 pending fast rows, no ANALYZE), p50/p95: before 0.110/0.152 ms (stored-priority window), after 0.286/0.389 ms raw, 0.341/0.384 ms through the store. SPEC-0007-R48 Implemented; SPEC-0006 v0.9. Next: S2.5.
- 2026-12-04 — mistral-vibe — resumed by mistral-vibe at S2.5: read the header, Current state, D20–D23, and review-1 §2 "New facts"; `cargo test -p seeky-store --test ready_window --test jobs` green (13 + 3 passed, 1 ignored microbenchmark); S2.1–S2.4 confirmed by their commits, no mismatch. Next: S2.5.
- 2026-12-04 — mistral-vibe — S2.5: `startup_with_text_and_ocr_backlog_embeds_text_files_first_before_ocr` (`crates/seeky-engine/tests/ocr_integration.rs`): an earlier session indexes 100 text files and 20 image-only scans with no OCR pack, the restart's durable state is 100 pending `BulkScan` text jobs with the indexer paused (`index.paused`), the install re-enqueues the 20 scans at `OcrBackfill`, and the semantic `JobFinished` stream reports the 100 text jobs before the first OCR job (D24); SPEC-0007-R46 Implemented. Wave 2 done; the Wave 2 PR carries the shared-file rows for the merger. Next: S3.1.
- 2026-12-04 — mistral-vibe — S3.1: `ComponentWorkloads` (`QueryOnly` reranker, `IndexingOnly` OCR, `QueryAndIndexing` embedder) replaces `session_decision`'s `indexing_running` flag; OCR loads through `session_config_with_hint` and no longer refuses WebGPU with `NotMeasured` for the query workload it does not serve; the shared-session machinery and its three R49 tests are removed (D25, SPEC-0012-R55/R49); a mode-change hook rebuilds an installed OCR session and the background-GPU setting reloads it. Tests `ocr_indexing_only_auto_selects_webgpu_when_measured_faster`, `ocr_indexing_only_auto_respects_battery_and_background_gpu_policy`, `reranker_query_only_auto_never_evaluates_indexing`, `ocr_cpu_session_takes_the_governor_indexing_threads`, `ocr_reloads_when_the_gpu_policy_changes_its_provider`, `auto_divergent_workloads_keep_independent_sessions`. Next: S3.2.
- 2026-12-04 — mistral-vibe — stopping at a clean boundary: Wave 2 is complete and its PR (bgeneto/seeky#176) is open for review, S3.1 is committed and pushed, the tree is clean. Owner set to `unassigned` per AGENTS.md §4.7; resume at S3.2 (`embedder_workloads`), and the Wave 3 PR carries the SPEC-0012 index row, the changelog line, and the S3.7 hardware queue items.
- 2026-12-04 — mistral-vibe — resumed by mistral-vibe at S3.2. S3.2: `SessionDecision::session_policies(paused)` keeps both workloads selected while paused (the diagnostics show the measured winner) and builds no indexing session; `ensure_engine` applies it; the governor-mode hook drops the cached text session and reloads an installed OCR session, but only when a model can replace it (D26). Tests `paused_indexing_builds_no_accelerator_session`, `paused_speed_test_followed_by_resume_uses_measured_webgpu_for_indexing`. Next: S3.3.
- 2026-12-04 - mistral-vibe - S3.3: `measure_median_ms` (`MeasureSpec` caps, median, p25/p75, `samples`, `capped`) replaces `time_mean_ms`, so one spike cannot move the verdict; the record carries the spread additively (D27) and `Auto` treats overlapping interquartile spans, or a gap under `auto_min_improvement`, as a tie that keeps CPU. Tests `measure_median_ms_ignores_single_outlier_spike`, `measure_median_ms_honors_warmup_and_budget_caps`, `measure_median_ms_keeps_three_samples_when_time_cap_hits_first`, `auto_treats_overlapping_iqrs_as_a_cpu_tie`, `record_without_spread_is_judged_by_threshold_only`, `measurement_file_without_spread_still_loads`, `unparseable_measurement_file_means_not_measured`. Next: S3.4, in parallel with the Wave 4 and Wave 5 sessions.
- 2026-12-04 - deepseek-v4.1-flash-fast - took over from mistral-vibe on the
  written handover. S3.6: `summarize_provider_benchmark` now takes
  `(kind, ProbeTiming, Option<ProbeTiming>)`, fills each component's
  `winner` from `judge_provider_speed` (R58's threshold **and** IQR rule),
  and the report carries the optional OCR line count. `seeky-infer` builds
  the timings from the measurement's median/p25/p75/samples/capped and uses
  the same judge for the embedder's query/indexing winners; the engine emits
  one `provider.speed_test` record per component with counts and timings only
  (R57); the Settings chip reads the engine's `winner` instead of the
  hardcoded 1.15 and en/pt show "about the same". Tests
  `provider_report_marks_a_tie_per_workload` (core),
  `speed_test_log_carries_counts_and_timings_only` (engine), and
  `benchmark_component_chip_reads_the_engine_winner` (desktop);
  `provider_report_shows_independent_embedder_workload_winners` still passes.
  S3.4's wip `2b19ed33` was verified green in its worktree (180 infer tests,
  clippy) and is next to merge. Next: merge S3.4, set `ocr_lines`, then S3.5.
- 2026-12-04 - deepseek-v4.1-flash-fast - S3.4 merged into the plan branch
  from `plan/…-s34-probes` (`2b19ed33`): a production-sized embedder batch
  (32 en/pt passages of 160-220 words), 16 reranker passages of 120-160 words
  at the production pair limit and 4/16 micro-batches, and a 1,200 x 1,600
  synthetic page of 24 lines in a 42-glyph 5 x 7 bitmap font authored for
  Seeky (ADR-0022); `measure_ocr_probe` refuses fewer than 10 recognized
  lines and carries the count into `ComponentBenchmarkResult.ocr_lines` for
  the R57 record. Tests `indexing_probe_builds_thirty_two_long_passages`,
  `reranker_probe_pairs_sixteen_representative_passages`,
  `synthetic_ocr_probe_page_has_high_contrast_text_bands`,
  `ocr_probe_with_too_few_lines_records_nothing`, plus the `hw-tests`
  `ocr_probe_page_triggers_both_detector_and_recognizer`; the merged branch
  passes `cargo test -p seeky-infer --lib` (180 tests). Next: Wave 5
  integration, then Wave 4, then S3.5.
- 2026-12-04 - deepseek-v4.1-flash-fast - Wave 5 merged from
  `plan/…-wave5` (`1c98aa80`): a pure `statusBarView` with the SPEC-0014-R101
  state order, `App.tsx` wired to it with the legacy fallback removed, the
  en/pt state strings, and the state/app unit suites (15 new tests). The
  `LaneActivity` TS wire shape is settled to the plan's Rust snake_case
  `total_pages` now, so S4.3 only has to add the engine field. Checks:
  `npm run build`, `format:check`, `theme:check`, `i18n:check`, and
  `test:unit` (466 tests) green. Next: Wave 4 (S4.1 merge, S4.2, S4.3,
  S4.4), then S4.5 and S3.5/S3.7.
- 2026-12-04 - deepseek-v4.1-flash-fast - S4.1 merged from `plan/…-wave4`
  (`e5cad73f`): `OcrPass::run` trusts stored provenance when the job only
  re-arms existing work and folds committed pages from their rows without
  rendering them, while `run_revalidating` keeps raster-hash reuse for a
  watcher/reconcile/user-reindex job whose pixels may have changed (R33,
  R20). The page cap now stops before rendering the next page, so a folded
  page does not consume it. Tests
  `ocr_resume_skips_pages_with_stored_provenance_without_rendering_them`,
  `resumed_ocr_pass_never_rasterizes_committed_pages`,
  `changed_identity_or_content_falls_back_to_raster_hash_reuse`, plus the
  updated revalidation tests; `ocr_scheduling` 31 and `ocr_store` 2 pass.
  Next: S4.2.
- 2026-12-04 - deepseek-v4.1-flash-fast - S4.2-S4.4: `ocr.max_pass_ms`
  (hidden, default 10,000 ms, clamped 1,000-120,000, malformed falls back)
  stops a pass before the next page after at least one attempt; the page cap
  stays as the ceiling; a pause after a page now commits the counted partial
  instead of discarding it (R32, R34); the pass yields to an interactive
  query between pages. `LaneActivity::{Extracting, Embedding, Ocr}` is an
  optional `LaneStatus.activity` (`total_pages`, omitted when absent) set per
  OCR page and embedding window through `OcrPassHooks`/an `ActivityGuard`,
  and cleared on finish, yield, pause, or cancellation (R49). The desktop
  maps it in `laneView` and shows the Folders secondary line while keeping
  the real rate (SPEC-0014-R102). Tests
  `ocr_pass_commits_incrementally_at_time_budget_and_resumes_without_redoing_pages`,
  `ocr_pass_always_commits_at_least_one_page`,
  `ocr_pass_yields_to_an_active_query_between_pages`,
  `ocr_pass_paused_mid_pass_commits_completed_pages`,
  `ocr_max_pass_ms_is_clamped_and_defaults_when_malformed`,
  `lane_status_reports_ocr_and_embedding_activity_without_paths`,
  `lane_status_without_activity_omits_the_field`,
  `lane_view_maps_ocr_and_embedding_activity`, and
  `lane_activity_line_keeps_the_engine_rate`; core 112, engine 180,
  `ocr_scheduling` 35, `ocr_store` 2, desktop 468, clippy and build green.
  Next: S4.5 (bench report), then S3.5/S3.7.
- 2026-12-04 - deepseek-v4.1-flash-fast - S3.5: an in-memory
  `BenchmarkQuiesceGuard` on `Control` (never persisted, never in
  `LaneStatus.paused`) makes the lane loop claim nothing while a speed test
  runs; `Scheduler::begin_benchmark` waits up to 2,000 ms for in-flight
  windows, returns the guard, and reports whether the wait expired. An
  embedding job stops at the next window boundary; the OCR pass checks the
  guard between pages, keeps the finished pages as a counted partial, and
  starts no new page (R60, R34). `Engine::benchmark_providers` holds the
  guard for the measurement and logs `benchmark_contended = true` when the
  wait expired. Tests
  `benchmark_providers_quiesces_and_restores_scheduler_without_persisting_user_pause`,
  `speed_test_runs_contended_after_the_wait_bound`, and
  `ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken`; engine
  lib 182, `ocr_scheduling` 36, clippy green. Next: S3.7 and S4.5.
- 2026-12-04 - deepseek-v4.1-flash-fast - S3.7: queued the combined
  OCR/provider hardware item in `maintainer-queue.md` (live two-root restart,
  five RTX 3090 speed-test runs, the `hw-tests` OCR probe, the end-to-end OCR
  reload, and the status bar in both themes × locales) and carried the
  shared-file rows on this branch: SPEC-0007 R46–R49, SPEC-0009 R32–R34,
  SPEC-0012 R55–R60, and SPEC-0014 R101–R102 read Implemented; the specs
  index and the changelog line are updated. Next: S4.5.
- 2026-12-04 - deepseek-v4.1-flash-fast - S4.5: the pass-budget benchmark
  ([`2026-12-04-ocr-pass-budget`](../../benchmarks/results/2026-12-04-ocr-pass-budget/report.md))
  ran the product `OcrPass` with the installed PP-OCRv6 CPU pack over 24
  synthetic 1,200 x 1,600 page slots. Without the budget the first commit
  landed at 41,483 ms; with the 10,000 ms budget it landed at 10,351 ms
  (4.0x earlier), total wall time was 41,443 ms versus 41,483 ms (-0.1 %),
  and both arms rendered each page once. The 10,000 ms default is confirmed;
  the field image-only PDF set is queued with the hardware checks. The plan is
  complete; the hardware/manual confirmations are in `maintainer-queue.md`.
