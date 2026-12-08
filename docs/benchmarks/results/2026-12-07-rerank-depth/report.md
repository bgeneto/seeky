# Opt-In Rerank Depth Sweep (`S3.2`) — Not Adopted (D17)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

- **Date:** 2026-12-07
- **Plan:** [`2026-12-07-search-relevance-funnel-bottlenecks`](../../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md) (Wave 4, `S3.2`)
- **ADR:** [`ADR-0083`](../../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md) (Decision 4, Decision 5, Decision 7)
- **Code revision:** `ca0e3b15` (on top of Waves 2–3 winners: `FilenameScoring::Scored`, `IdentifierContext::Scored`, `Identifier: l=2.0, d=1.0, f=0.1`)
- **Reference baseline:** `S2.2` `rr512-s22-l2-f0p1` (`documents = 10, max_pairs = 10, passages_per_document = 1, token_budget = 512, micro_batch = 4`, [`2026-12-07-identifier-weights`](../2026-12-07-identifier-weights/report.md))
- **Disclosure (ADR-0047):** **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).** T1-emulated latency runs are labeled exploratory (not budget-eligible due to host processes and 3 repetitions).

## 1. Summary and decision (D17)

Moving `(rerank.documents, rerank.max_pairs)` together across `{(10, 10), (15, 15), (20, 20)}` on the opt-in `rr512` arm fails both the quality gate and the S6 latency/budget-cut gates:

- **Quality on `sdc-v3` dev (`rr512` primary):**
  - `(15, 15)` vs `(10, 10)`: `71.16 → 71.37` (`+0.20 [−0.36, +0.83]`, weighted `65.99 → 66.58`, `+0.59 [−0.33, +1.62]`) — statistical tie (CI includes 0) and **Q2 FAIL** (`exploratory −2.16`).
  - `(20, 20)` vs `(10, 10)`: `71.16 → 71.59` (`+0.43 [−0.53, +1.47]`, weighted `65.99 → 66.89`, `+0.89 [−0.70, +2.62]`) — statistical tie (CI includes 0; MRR dips `79.28 → 78.92`, Success@1 dips `77.98 → 77.38`). `cross_language` point estimate rises `31.86 → 36.62` (`+4.75 [−4.26, +14.82]`, CI includes 0).
- **Cold S6 latency and budget-cut share (T1-emulated CPU, `sdc-s`, `queries.dev.jsonl` × 3 = 504 executions, 189 rerank-eligible, `-SkipPowerPlan`):**
  - At every depth, `168 / 189` (`88.9%`) eligible executions were skipped by the S6 budget guard (only `21 / 189` emitted, far exceeding the `≤ 5%` budget-cut gate), and cold S6 p95 exceeded `500 ms` across the board (`591.81 ms` at `(10, 10)`, `574.79 ms` at `(15, 15)`, `620.06 ms` at `(20, 20)`).
- **Decision (D17): do NOT adopt.** Keep the ADR-0081 `(documents = 10, max_pairs = 10)` opt-in default unchanged. ADR-0081 decision 2 and SPEC-0010-R44 / R49 remain untouched.

## 2. Quality on `sdc-v3` dev (`rr512` primary, vs `(10, 10)`)

| `(documents, max_pairs)` | Macro nDCG@10 | Delta (95% CI) | Weighted nDCG@10 | Weighted Delta (95% CI) | MRR@10 | Success@1 | `cross_language` (n=13) | Worst Q2 slice |
|---|---:|---|---:|---|---:|---:|---:|---|
| **`(10, 10)` (kept)** | 71.16 | — | 65.99 | — | 79.28 | 77.98 | 31.86 | — |
| `(15, 15)` | 71.37 | `+0.20 [−0.36, +0.83]` | 66.58 | `+0.59 [−0.33, +1.62]` | 78.76 | 77.38 | 37.14 (`+5.28`) | `−2.16` (`exploratory`, **FAIL**) |
| `(20, 20)` | 71.59 | `+0.43 [−0.53, +1.47]` | 66.89 | `+0.89 [−0.70, +2.62]` | 78.92 | 77.38 | 36.62 (`+4.75`) | `−0.99` (`filename_partial`, PASS) |

## 3. Uncached S6 latency and budget-cut share (T1-emulated, CPU-only, `-SkipPowerPlan`, not budget-eligible)

| `(documents, max_pairs)` | Eligible emitted | Budget-skipped share (gate ≤ 5%) | S6 p50 | S6 p95 (gate ≤ 500 ms) | S6 p99 | Rerank stage p95 |
|---|---:|---:|---:|---:|---:|---:|
| `(10, 10)` | 21 / 189 | 88.9% | 465.55 ms | 591.81 ms | 592.36 ms | 457.95 ms |
| `(15, 15)` | 21 / 189 | 88.9% | 462.75 ms | 574.79 ms | 581.02 ms | 488.00 ms |
| `(20, 20)` | 21 / 189 | 88.9% | 448.13 ms | 620.06 ms | 628.20 ms | 490.75 ms |

## 4. Reproduction

- Configs: [`configs/`](configs/). Raw JSON outputs: [`raw-results/`](raw-results/).
- Named tests: `rerank_depth_moves_documents_and_max_pairs_together` (`crates/seeky-search/src/rerank.rs`) and `rerank_depth_respects_configured_document_limit_and_band_order` (`crates/seeky-search/tests/pipeline.rs`).
- Next step: `S3.4` (optional arm: non-reranked emissions ordered by `document.score` with `p_max 10 : title 1`).
