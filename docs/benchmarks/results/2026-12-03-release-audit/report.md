# Release audit performance on Windows x64

| Field | Value |
|---|---|
| Date | 2026-12-03 America/Sao_Paulo |
| Baseline | d2dcb0618785b6da5f773773bfb3b35655a26ec1 |
| Candidate | The engine and store patch committed with this report |
| Gates examined | S1/S2/S3/S5, I1–I4, R1/R3/R4/R5/R6 and documentary relevance for Q2 |
| Verdict | Exploratory T2 evidence. Reference-tier budgets and release gates remain open. |

## Setup

Windows 11 x64 build 26300, Core Ultra 7 265KF with 20 threads, 68.4 GB RAM,
fixed NTFS work volume. Optimized Rust 1.99.1 builds used the pinned Bekko A8M
c721113d and ONNX Runtime 1.32.0 CPU model/runtime. The smoke validation used
the immutable sdc-smoke-v1 dev judgments. Its document root contains 180
files. The CPU index held 174 files and 183 passages. The generated sdc-s
default document root contains 9000 files and the lexical index held 8950
file rows and 8344 passages. The latter includes filename rows for unsupported
content. The paired runs used the same corpus paths and configurations.

## Performance

| Reading | Baseline | Candidate | Delta |
|---|---:|---:|---:|
| instant warm_idle p50 (ms, n=1200/1200) | 1.510 | 1.540 | +0.030 |
| instant warm_idle p95 (ms, n=1200/1200) | 2.006 | 2.059 | +0.052 |
| instant warm_indexing p50 (ms, n=25/36) | 11.176 | 11.270 | +0.095 |
| instant warm_indexing p95 (ms, n=25/36) | 14.618 | 13.576 | -1.042 |
| hybrid warm_idle p50 (ms, n=1200/1200) | 9.771 | 9.918 | +0.147 |
| hybrid warm_idle p95 (ms, n=1200/1200) | 10.617 | 10.909 | +0.292 |
| hybrid warm_indexing p50 (ms, n=23/30) | 11.421 | 11.078 | -0.344 |
| hybrid warm_indexing p95 (ms, n=23/30) | 13.665 | 13.012 | -0.652 |
| refined warm_idle p50 (ms, n=1050/1050) | 11.600 | 11.738 | +0.138 |
| refined warm_idle p95 (ms, n=1050/1050) | 12.481 | 12.820 | +0.338 |
| refined warm_indexing p50 (ms, n=24/29) | 10.745 | 11.111 | +0.365 |
| refined warm_indexing p95 (ms, n=24/29) | 12.744 | 13.196 | +0.452 |
| Cold process to Instant (ms) | 53.463 | 53.357 | -0.106 |
| Cold process to semantic (ms) | 1552.774 | 1631.511 | +78.738 |
| Bulk index (passages/s, one sample) | 119.113 | 123.478 | +4.365 |
| Headless peak RSS (bytes) | 775761920 | 849649664 | +73887744 |
| lexical ndcg_10 | 0.353434 | 0.353434 | +0.000000 |
| lexical mrr_10 | 0.409435 | 0.409435 | +0.000000 |
| lexical recall_100 | 0.548283 | 0.548283 | +0.000000 |
| lexical success_1 | 0.350000 | 0.350000 | +0.000000 |
| semantic ndcg_10 | 0.475134 | 0.475134 | +0.000000 |
| semantic mrr_10 | 0.512500 | 0.512500 | +0.000000 |
| semantic recall_100 | 0.726755 | 0.726755 | +0.000000 |
| semantic success_1 | 0.400000 | 0.400000 | +0.000000 |

The SQLite profile used SQLITE_TRACE_PROFILE on a separate CPU release build
and the representative lexical corpus. During initial indexing the per-root
lookup with a correlated file count went from 8,951 calls and
1970 ms cumulative to 1 calls and 0 ms
at the timer's precision. The new fast-lane lookup takes a root ID and selects
the path through the existing primary key. The profile retains tracing
overhead. One uninstrumented sdc-s lexical run went from
13522 ms
to 14095 ms,
so the SQL result alone does not establish an end-to-end throughput gain.

## Limits and reproduction

The warm condition ran 30 repetitions of 40 dev queries. The refined stage
was absent for some queries. The under-indexing condition has fewer samples
and reused embeddings. The workload and host do not verify S5. The quiet
window was not certified and the operating-system page cache was uncontrolled.
One bulk sample and one sampled peak cannot attribute an RSS difference to
this patch. No test-split judgment was used.

Build seeky-bench in release mode on each source revision. Use
ci-smoke-lexical.json and q1-fusion-ident-mmr-off.json for paired index and eval
runs on sdc-smoke with --split dev. For perf use a CPU config with semantic
enabled and no ranking override. Run on sdc-smoke with --tier T2
--repetitions 30 --queries 40, separately for --stage instant, hybrid, and
refined. The hybrid run uses --suite all. The other two use
--suite search,interference. Generate and verify sdc-s with the committed
profile and seed sdc-s-v1. Run the lexical configuration on that corpus with
the smoke dev queries as the fixed timing workload.
