# 2026-12-03 — Performance optimization plan

| Field | Value |
|---|---|
| Work package / spec | PERF-1–PERF-8, WP-3.2 / SPEC-0007 v0.9 and WP-5.13 / SPEC-0012 v0.10 |
| Hypothesis | Reduce status, backfill and retrieval overhead while preserving ranking and search under indexing |
| Gates | R3, R5, R6, S1–S5, I1–I3, Recall@100, nDCG@10 |
| Decision | Workstation throughput improved in the measured Auto arm. Fresh-background S5 exceeded the target on this workstation. Locked-budget qualification remains open. |
| Commit | Baseline `a3774c39`. Candidate from the working tree before the final status-cache and snapshot-lifetime changes. |
| Config hash | Dense `sdc-smoke` baseline and candidate `786786182ccb9b8918c8143f8fae7b0237042cba9cfa87ce63c09196ccf8cad1` |
| Hardware tier | T2 Windows x64, local ONNX Runtime 1.32.0 and WebGPU EP 0.6.0 |

## 1. Setup

Release `seeky-bench`, Bekko A8M deployed text graph, `sdc-smoke` dev for
retrieval and `sdc-s` for indexing. CPU, explicitly selected WebGPU, and
measured Auto use the same graph. Initial indexing timings are one fresh
run per configuration. Source outputs are summarized in
[initial-measurements.json](initial-measurements.json).

## 2. Results

| System | nDCG@10 | pt | en | Cross-lingual | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|
| before | 0.401114 | 0.350284 | 0.409819 | 0.518783 | 0.611755 | 0.515933 |
| after | 0.401114 | 0.350284 | 0.409819 | 0.518783 | 0.611755 | 0.515933 |

| Build | Provider policy | Passages | Elapsed (s) | Passages/s |
|---|---|---:|---:|---:|
| before | cpu | 8,344 | 72.890 | 114.47 |
| before | webgpu | 8,344 | 22.649 | 368.40 |
| after | cpu | 8,344 | 48.760 | 171.12 |
| after | webgpu | 8,344 | 21.770 | 383.28 |
| after | auto | 8,344 | 25.895 | 322.22 |

### Release microbenchmarks

| Operation | Inputs | Before p50 / p95 (ms) | After p50 / p95 (ms) |
|---|---:|---:|---:|
| Exact scoring, 768 dimensions, top 100 | 10,000 | 4.282 / 9.688 | 2.287 / 4.956 |
| Exact scoring, 768 dimensions, top 100 | 50,000 | 26.662 / 36.151 | 12.926 / 20.396 |
| Exact scoring, 768 dimensions, top 100 | 100,000 | 65.834 / 101.926 | 44.932 / 63.677 |
| Uncached root coverage, two roots | 100,000 passages | — | 25.779 / 26.694 |
| Backfill target selection | 1,000 files | 1.903 / 2.175 | 1.217 / 1.659 |

Exact scoring measures CPU arithmetic and hit selection on resident vectors.
Coverage measures the store query. Full IPC timing includes other work.

### Bounded search and resource sample

| Policy | Query embedding p50 / p95 (ms) | Search interference and 95% CI | Peak process RSS (GB) |
|---|---:|---:|---:|
| cpu | 0.725 / 1.009 | 1.321 [1.269, 1.434] | 1.053 |
| auto | 0.747 / 0.940 | 1.368 [1.302, 1.428] | 1.009 |

Both rows used 24 dev queries with three repetitions. The harness marked
them ineligible for locked budgets because of the T2 tier, quiet-window
status, and sample size. The legacy startup probe waited for the complete
search before marking Instant. Its readings stay in the raw summary and
do not establish R5. The updated probe marks the actual Instant emission.

### Indexing overlap trace

The `sdc-s` WebGPU trace captured 635 inference
calls. 624 overlapped fast extraction and
634 overlapped the SQLite writer.
Tokenization and inference run sequentially in the semantic lane.
The writer coalesced multiple commands in
46 of
10,418 transactions, with up to
2 commands per transaction.
The separate atomicity and rollback tests cover whole-file companions in a
single embedding submission.

The generator verified the local `sdc-m` manifest before an indexing-only
trace. It indexed 89,500 documents into 93,396 passages. Of 8,549 WebGPU
inference calls, 7,962 overlapped fast extraction and 7,748 overlapped the
writer. The writer coalesced 62 of 99,393 transactions. Tokenization and
inference remained sequential in the semantic lane on both corpus sizes.
The local corpus has a different hash from the available judgment set, so
the run supplies pipeline evidence without a relevance result. The traced
index is below the approximately one-million-passage locked-budget scale.
[Medium-corpus trace summary](medium-overlap.json)

### Interleaved workstation follow-up

Six fresh T2 Windows indexing rounds rotated CPU, WebGPU, and measured Auto
through all six orders. The `sdc-s` index contained 8,950 documents and
9,347 passages with PDFium enabled. Indexing used `bb16f500`. Search and
startup used a release build of the stage-aware harness at `df1fedbd`.
The workstation used a Core Ultra 7 265KF, RTX 3090, ONNX Runtime 1.32.0 and
WebGPU EP 0.6.0. Rates include engine open and, for fresh Auto, the provider
probe. Confidence intervals use 10,000 paired bootstrap resamples of whole
rounds with seed 168. [Interleaved measurements](interleaved-measurements.json)

| Policy | Mean passages/s [95% CI] | Speedup over CPU [95% CI] | Batch-1 p50 / p95 (ms) | R5 / R6 (ms) | Peak RSS (GB) / device VRAM (MiB) |
|---|---:|---:|---:|---:|---:|
| CPU | 139.6 [121.1, 153.8] | — | 1.32 / 1.60 | 120 / 2386 | 1.11 / 2,073 |
| WebGPU | 390.8 [340.8, 428.0] | 2.80× [2.33, 3.29] | 3.40 / 3.60 | 115 / 2352 | 0.99 / 4,932 |
| Measured Auto | 312.7 [253.5, 358.6] | 2.24× [2.06, 2.40] | 0.84 / 1.10 | 89 / 2219 | 1.10 / 5,047 |

The sample puts the Auto throughput ratio above 1.5× and observes query
embedding latency below the CPU reference. Startup measures a fresh process
against a populated index with an uncontrolled OS cache. RSS is headless
and VRAM is device-wide, including desktop activity. The lowest sampled
device usage was 2,009 MiB.

Copies of `sdc-s` produced no embedding cache misses in the interference
runs, so they sampled cache reuse. A separate run for each policy used the
same warm `sdc-s` index and fixed dev queries while indexing the
generator-verified `sdc-m` background corpus. All three runs incurred fresh
embedding misses. Their workload includes growth in the searchable index.

| Policy | Active Hybrid samples | Idle / active Hybrid p95 (ms) | S5 ratio [95% CI] |
|---|---:|---:|---:|
| CPU | 340 | 94.7 / 324.6 | 3.43 [3.30, 3.52] |
| WebGPU | 340 | 92.9 / 527.7 | 5.68 [5.21, 5.89] |
| Measured Auto | 340 | 90.0 / 831.6 | 9.24 [8.09, 9.68] |

All three fresh-background observations exceeded the S5 target of 1.5, and
Measured Auto remains unverified for WP-5.13. **Confound note:** because
`--interference-corpus sdc-m` (93,396 passages) is indexed into the same live
SQLite store as the warm `sdc-s` index (9,347 passages) and `ExactF32VectorIndex`
scans every `vector_entries` row linearly, the active Hybrid latency combines
background contention with up to ~10× linear-scan growth—which paradoxically
penalizes faster indexers (WebGPU and Measured Auto insert passages faster,
growing the scanned vector table faster during the query loop). These numbers
therefore do **not** isolate pure CPU/GPU/SQLite contention; unconfounded S5
verification requires either a spec-level root filter (current
`MetadataFilter::validate()` rejects an empty `relative_prefix`) or a sublinear
vector backend (WP-2.9). On CPU the warm Instant p95 was 26.1 ms and the warm
Hybrid p95 was 92.9 ms. Refined p95 was 95.4 ms across 250 of 340 executions,
with 90 executions ending at an earlier stage. These runs used a T2
workstation, a nonquiet window, and 10 repetitions; they leave T1 budget
qualification open.

## 3. Analysis

The dense smoke run produced identical nDCG@10, Recall@100 and MRR@10
before and after the exact scan changes, including the displayed language
slices. Exact search now stores at most the requested hit count during a
scan. Cosine continues to use the stored vector's actual norm because the
space recipe does not guarantee normalized vectors across existing data.

The provider probe selected CPU for query latency and WebGPU for indexing
throughput. The initial hybrid indexing observation was 1.88× the candidate
CPU observation. The single runs and concurrent workstation activity
preclude using this ratio to certify the 95% confidence floor.

Status caches avoid WAL reads at an unchanged commit while idle. Backfill
uses one pending-job exclusion query. Reindex releases read transactions
before filesystem metadata reads and writer waits. A verified clean
shutdown skips the database repair scan on reopen.

On the generated `sdc-s` index, SQLite already used `idx_passages_chunking`
as a covering index for embedded-per-file coverage. A forced covering plan
used the same two index probes. The warm medians were 4.344 and 4.362 ms
over 20 reads of 8,110 result rows. Keep the existing index and avoid an
additional schema migration.

## 4. Decision and follow-ups

Keep the ADR-0056 inference and pipeline limits. Per-provider hints may
reduce the micro-batch cap for static shapes or a lower governor memory
ceiling. A larger shipped default needs measured evidence and an ADR. The
separate challenger-index bake-off remains outside this plan's implementation.

The Windows settings responsiveness and desktop first-paint checks stay
in the maintainer queue. Headless measurements cannot establish window
responsiveness. Repeat the locked-budget checks on a quiet T1 or approved
T1-emulated run at the required scale. The T2 interference observations
leave the workstation gate open.

The targeted hardware parity test passed on the deployed text model
with a minimum CPU/WebGPU cosine of 1.000000000. The full optional
hardware suite stopped at the legacy PoC golden test because its local
model fixture is unavailable. The updated startup probe emitted both
capability markers against the populated CPU index in a debug smoke run.

## 5. Reproduction

Set `SEEKY_MODEL_DIR`, `SEEKY_ORT_LIB` and `SEEKY_WEBGPU_LIB` to the
locally staged assets and keep all data directories under scratch.

```text
seeky-bench index --corpus sdc-smoke --config tools/seeky-bench/configs/b0-dense-only.json --data-dir <scratch> --output <index-out> --fresh
seeky-bench eval --corpus sdc-smoke --split dev --config tools/seeky-bench/configs/b0-dense-only.json --data-dir <scratch> --output <eval-out>
seeky-bench index --corpus sdc-s --config <cpu, WebGPU, or measured-auto config> --data-dir <scratch> --output <index-out> --fresh
seeky-bench perf --corpus sdc-s --config <config> --data-dir <indexed-scratch> --output <perf-out> --suite all --tier T2 --repetitions 10
seeky-bench perf --corpus sdc-s --config <config> --data-dir <indexed-scratch> --output <perf-out> --suite interference,resources --stage hybrid --interference-corpus sdc-m --tier T2 --queries 34 --repetitions 10
cargo test --release -p seeky-store exact_vector_scoring_microbenchmark -- --ignored --nocapture
cargo test --release -p seeky-store --test root_coverage two_root_coverage_and_backfill_microbenchmarks -- --ignored --nocapture
```

For overlap profiling, set `SEEKY_BENCH_INDEX_TRACE=1` around fresh indexing
on `sdc-s` and `sdc-m`, recording stderr locally. The trace limits itself to
extraction, tokenization, inference and writer spans. Compare their start
and close timestamps and check writer batches for multiple commands.
