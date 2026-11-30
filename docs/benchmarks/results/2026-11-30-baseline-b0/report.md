# 2026-11-30 — baseline-b0: T1-emulated performance baseline (WP-1.7)

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0003 (R25-R28) |
| Hypothesis | None — this is the B0 reference series; it records where the as-built pipeline stands before any budget is locked |
| Gate(s) | S1-S6, I1-I5, R1-R6 (D1/D2 are WP-9.1/ADR-0037) |
| Decision | Baseline recorded (no default change); budgets are locked by the follow-up ADR after the B0 quality half |
| Commit | `2cd9f6835db288f65fce09d7f5b2e22278aa6b0c` (clean; `dirty: false` in both `results.json`) |
| Config hash | lexical `120db767ef47db28520120e54570998069edf937a4c7bdf3b6c1e2d523d5d43f`; dense `ff833d6a32776079c1193b252eb3dbaa6c1e5e9e396d5e04dced6ccc6ac1b3a6` |
| Hardware tier | `T1-emulated` (Gate H3): logical CPUs 0-7, 12 GiB Job Object cap, Windows High Performance scheme |

## 1. Setup

- **Host:** Intel Core Ultra 7 265KF (20 cores / 20 threads, 3.9 GHz), 63.7 GiB RAM, Windows 11 Pro 10.0.26200. The process was pinned to CPUs 0-7 by the H3 Job Object; the capture in `environment.json` reports 20 logical cores because `available_parallelism` is not affinity-scoped, so inference opened 20 intra-op threads inside the 8-CPU job (a pessimistic, oversubscribed profile; the `execution.intra_op_threads` field in `config.snapshot.json` records it).
- **Runtime:** ONNX Runtime 1.22.0 (CPU provider), `seeky-bench` 0.1.0 from `2cd9f68`. The harness is a release build; a non-shipping benchmark binary, never shipped (ADR-0008).
- **Embedder (dense config only):** `bekko-a8m/c721113d`, variant `text-published_mixed`, SHA-256 `5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8`. Those are the exact bytes of the WP-2.6 Stage B locked artifact (parity group `pg-v1-ca5f41703f7a43aa`, mean cosine 0.9999, R@100 0.9885). No default model is selected; this is the deterministic B0 deployment choice (decision log).
- **Corpus:** `sdc-s`, regenerated 2026-11-29 with the WP-1.4 C3 profile (`needle_mode: per_document`, seed `sdc-s-v1`) and verified at corpus hash `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` — the hash `sdc-v1` was retargeted to. The tree stays git-ignored.
- **Queries:** `bench/qrels/sdc/drafts/sdc-v1/queries.draft.jsonl`, `split == "dev"` only; 50 queries (ID order) x 30 repetitions = 1,500 samples per condition, meeting the SPEC-0003 R25 sample criterion. No `test` query is read.

### Coverage of the as-built extractor — the main limitation

The engine's as-built extraction facade indexes only the six legacy formats. Of the 9,000 document files in `sdc-s`:

| Indexed | Refused / out of scope |
|---|---|
| txt 1,478; md 1,328; html 803; docx 771; pptx 613; xlsx 596 = **5,589 documents / 5,829 chunks** | pdf 840 (no PDFium in the harness/lexical mode); rtf 634, odt 629, epub 631, eml 627, png 50 (outside the legacy `supported_ext`; WP-3.4 engine wiring) |

So the series measures **62.1 % of the documents and 5.3 % of the 109,689 canonical passages**. It is a `sdc-s`-named measurement of the supported subset, **not** an `sdc-m`-scale (about 1M passage) gate. Every latency/throughput number below is therefore a lower bound on the production corpus. Finishing WP-3.4's engine wiring and shipping PDFium to the harness is the prerequisite for a scale-grade B0.

### Quiet window

`results.json` for both runs: `environment.quiet_window.verified = true`, `heavy_processes = []`, `performance.qualifies_for_budget = true`, `commit.dirty = false`, `environment.tier = T1-emulated`, `emulation.logical_cpus = [0..7]`, `memory_limit_bytes = 12,884,901,888`. The runbook's launcher (`tools/seeky-bench/scripts/run-t1-emulated.ps1`) applied the Job-Object affinity/memory cap and the High Performance scheme; the idle editor MCP servers were stopped and no `cargo`/`rustc`/`node`/`python` process was alive.

### Exact commands

```powershell
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir <data-dir>\sdc-s-lexical --output <data-dir>\index-lexical

$env:SEEKY_MODEL_DIR = <external-manifest>; $env:SEEKY_ORT_LIB = <onnxruntime.dll>
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir <data-dir>\sdc-s-cpu --output <data-dir>\index-cpu

pwsh -File tools\seeky-bench\scripts\run-t1-emulated.ps1 `
  -BenchExe <seeky-bench.exe> -Corpus sdc-s -Config <config> -DataDir <data-dir> `
  -Output <artifacts> -QueriesFile bench\qrels\sdc\drafts\sdc-v1\queries.draft.jsonl `
  -Suite all -Stage single -Repetitions 30 -Queries 50 `
  -Cpus "0-7" -MemoryLimitBytes 12884901888 -WorkPackage WP-1.7 -Spec SPEC-0003
```

## 2. Results

`single` is the v1 full pipeline (filename + lexical + dense + fusion + document layer + snippets). The progressive Instant/Hybrid/Refined/Reranked split does not exist on this commit (WP-4.3), so S1/S2/S3 are read as envelope checks, not staged numbers.

| Metric | Lexical (BM25-only) | Dense (CPU) | Budget | Verdict at this scale |
|---|---:|---:|---|---|
| Search warm idle p50 / p95 / p99 | 11.48 / 15.25 / 16.01 ms | 35.33 / 42.40 / 46.25 ms | S1 30, S2 120, S3 400 (ms p95) | Envelope pass; staged numbers await WP-4.3 |
| Search warm under indexing p95 | 19.69 ms | 56.54 ms | — | — |
| Interference ratio S5 (p95 indexing / idle) | 1.302 [1.268, 1.346] | 1.477 [1.440, **1.502**] | ≤ 1.5 | Lexical pass; dense at the ceiling (CI upper crosses 1.5) |
| Query embedding (batch 1) p95 / p99 | n/a | 1.17 / 10.64 ms | — | p99 has a cold tail; median 0.72 ms |
| Indexing throughput (files/s, chunks/s) | 618.5, 645.1 | 50.8, 53.0 | I3 ≤ 30 min / 100k | Dense projects to about 31.4 min; **projected miss**, not verified at scale |
| I1 lexical searchable p95 | 29.3 ms | 176.1 ms | ≤ 2 s | Pass |
| I2 semantic searchable p95 | n/a | 206.0 ms | ≤ 10 s | Pass |
| Idle RSS (engine, headless) | 19.7 MB | 750.4 MB | R1 ≤ 300 MB | **Dense miss** (2.5x; webview not included) |
| Peak RSS during indexing | 61.8 MB | 920.8 MB | R3 ≤ 1.5 GB | Pass at this scale (R3 is `sdc-m`) |
| Disk footprint per 1M passages | 4.29 GB (measured 4.29 MB/1k) | 7.77 GB index-only, 103.3 GB as harness-reported | R4 ≤ 2.5 GB | **Miss** (both, extrapolated) |
| Cold start to Instant | 49.6 ms | 26,582 ms (contaminated; see §3) | R5 ≤ 1.5 s | Lexical pass; dense not comparable |
| Cold start to semantic-capable | n/a | 26,583 ms | R6 ≤ 3 s | **Miss** (8.9x) |
| S4 stale-query cancellation | n/a | n/a | ≤ 5 ms | Not measurable before WP-4.3 |
| S6 reranked refinement | n/a | n/a | ≤ 1.5 s | No cross-encoder exists (WP-2.3/4.8) |

The harness's generated `summary.md` leaves S1/S2/S3 empty (it has no staged mapping yet) and reports the dense disk figure as **103.3 GB/1M**. That number is not an index footprint: the resources suite walks the whole data directory while the run is still open, which at that moment contained a 124.0 MB ORT compiled-graph cache and about 432 MB of uncheckpointed WAL. After shutdown the store is 45.3 MB (7.77 MB/1k). R4 is missed either way; §3 asks for the harness fix so the number is meaningful.

### Per-run artifacts

| Artifact | Purpose |
|---|---|
| [`perf-sdc-s-lexical/`](perf-sdc-s-lexical/results.json) | lexical config: `results.json`, `environment.json`, `config.snapshot.json`, `summary.md`, checksums |
| [`perf-sdc-s-cpu/`](perf-sdc-s-cpu/results.json) | dense config: the same set |
| [`index-lexical.json`](index-lexical.json), [`index-cpu.json`](index-cpu.json) | index sidecars: corpus/config hashes, counts, and the deployed model variant with its SHA-256 |

The quality half and its follow-ups are
[`quality-dev.md`](quality-dev.md) (PoC vs BM25-only),
[`quality-mtime.md`](quality-mtime.md) (the SDC mtime fix), and
[`quality-variants.md`](quality-variants.md) (dense-only/filename-only) and
[`r6-parity-fixture.md`](r6-parity-fixture.md) (the 16-record load check).

## 3. Analysis

1. **The dominant threat is coverage, not the engine.** 5,829 chunks are 18.8x fewer than the 109,689 canonical passages; the exact-f32 scan that dominated the pre-WP-2.9 pipeline is O(passages). The 42 ms dense p95 is a supported-subset number and must not be read as an `sdc-m` budget claim. The next B0 iteration needs WP-3.4 engine wiring (rtf/odt/epub/eml), PDFium in the lexically-measured path, and OCR/visual excluded as now.
2. **R6 was a real, actionable miss.** Cold open spent about 24 s verifying the manifest's load-time parity fixture: `parity_text.jsonl` carries the full 1,100-record Stage B parity slice, and the loader encodes every record before the engine can answer a semantic query. D-0102/PR #101 fixed it: `emit-manifest` now ships a deterministic per-kind 16-record load check (8 query + 8 passage) while the full report stays as bake-off evidence, and R6 measures **2.01 s median** on the same index. The B0 numbers above stay as measured.
3. **R1 misses because the model session holds about 700 MB of RSS.** The engine is 750 MB idle with no webview; the published graph is 130 MB on disk, so the gap is ORT session/arena retention, not the assets. Turning off the memory arena or trimming after load is the obvious follow-up; it belongs with the WP-5 selector work, and R1 as written (300 MB) is not met.
4. **R4 misses at this scale and does not improve with the extrapolation.** The lexical index is 4.29 GB/1M (FTS5 + rows); the dense index is 7.77 GB/1M (exact-f32 vectors, embedding cache, text, FTS). ADR-0034 kept exact-f32; the B0 is the first end-to-end evidence that the default vector representation cannot meet R4 on its own. `int8-rescore` (ADR-0034's viable compression) plus deduplicating the cache copy of the same vectors is the path.
5. **The harness R4 measurement was wrong for dense runs.** It included the ORT cache and an uncheckpointed WAL; D-0101 fixes it (walk after the store checkpoint and exclude `<data-dir>/cache/`), with a unit test. The B0 artifacts stay as measured and their corrected index-only figure is 7.77 GB/1M.
6. **Interference is at the ceiling.** Dense S5 is 1.477 with a CI upper bound of 1.502; the point estimate passes but the interval does not exclude a miss. The 20-thread inference inside the 8-CPU job likely inflates it; a thread count that follows the emulated CPU set is the first experiment.
7. **I3 is borderline.** 53 chunks/s puts 100k passages at 31.4 min against a 30 min budget. The measured subset cannot confirm the gate; the compact model plus 8 CPUs is already at the line, so a 10-minute stretch goal needs either a smaller model, batching/thread tuning, or a different budget decision.
8. **Startup Instant for the dense config is not a real R5 number.** The probe opens the full engine and runs a dense search before emitting `instant-capable`, so model load and parity are inside the "Instant" timestamp. Only the lexical config's 49.6 ms is a clean Instant measurement today; WP-4.3's staged first emission fixes the measurement, not just the metric.

## 4. Decision and follow-ups

- **No default change.** The B0 is recorded; no model, configuration, or budget value is changed by this report.
- **Budgets:** the follow-up ADR (`Locked budgets v1`) locks S/I/R/D after the B0 quality half. The misses above (R1, R4, R6, projected I3) are recorded as misses, not hidden or relaxed; each has a follow-up below.
- **Follow-ups:**
  1. WP-3.4: wire the structured extractor into the engine and add PDFium to the measured lexical path; re-run B0 at full `sdc-s` coverage, then the `sdc-m` scale gate.
  2. Manifest load check: **done** (D-0102, PR #101) — a per-kind 16-record check, R6 2.01 s median; the full report stays as evidence.
  3. Memory: trim/disable the ORT arena after load where it does not cost latency; re-measure R1/R3.
  4. Disk: adopt `int8-rescore` and stop duplicating vectors between the embedding cache and the vector index; re-measure R4.
  5. Harness: exclude `<data-dir>/cache/` and checkpoint before the R4 walk; time Instant before semantic load once WP-4.3 lands.
  6. Threads: derive `intra_op_threads` from the effective affinity (8 here) and repeat S5.
- **Quality half:** the B0 quality comparison on `sdc-v1` (PoC vs BM25-only vs dense-only vs filename-only vs the Gety 0.2/0.8 reference) is the remaining WP-1.7 deliverable and gates the budget ADR.

## 5. Reproduction

- Artifacts: `results.json`, `environment.json`, `config.snapshot.json`, `summary.md`, and `checksums.sha256` in each `perf-sdc-s-*` directory; the index sidecars at the root.
- The two data directories, the external model directory, and the ONNX Runtime DLL are deliberately outside the repository; the sidecars pin the model variant and its SHA-256 so the index can be rebuilt.
- `sdc-s` is regenerated (never committed) with `tools/sdc-generator` from `bench/corpora/sdc/profiles/sdc-s.json`, seed `sdc-s-v1`; `python -m sdc_generator verify` prints `3dbc2e22...`.
- The report's numbers are copied from the committed `results.json` files, never hand-edited.
