# Optional Arm `S3.4` — Non-Reranked Emissions Ordered by `document.score` (Not Adopted, D18)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

- **Date:** 2026-12-07
- **Plan:** [`2026-12-07-search-relevance-funnel-bottlenecks`](../../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md) (Wave 4, `S3.4`)
- **ADR:** [`ADR-0083`](../../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md) (Decision 4, Decision 5, Decision 7)
- **Code revision:** `bc2173e9` + `S3.4` (`DocumentConfig::order_non_reranked_by_document_score`, default `false`, `baseline_config` `false`)
- **Reference baseline:** `S2.2` `prog-s22-l2-f0p1` / `rr512-s22-l2-f0p1` ([`2026-12-07-identifier-weights`](../2026-12-07-identifier-weights/report.md))
- **Disclosure (ADR-0047):** **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).**

## 1. Summary and decision (D18)

Ordering non-reranked Hybrid/Refined emissions by `document.score` with the post-rerank `p_max 10 : title 1` weights fails both halves of the ADR-0083 tuning-lever rule:

- **`sdc-v3` dev (`prog` primary):** `70.48 → 70.86` (`+0.38 [−0.05, +0.90]`, weighted `64.95 → 65.40`, `+0.45 [−0.08, +1.12]`) — **statistical tie** (CI crosses 0; MRR dips `77.23 → 77.03`, Success@1 dips `75.00 → 74.40`). While `filename_partial` improves (`21.74 → 25.14`, `+3.40 [+0.56, +7.24]`), the overall gain is not statistically significant.
- **Held-out confirmation (`prog` primary):**
  - `sdc-smoke-v1` dev (40): `60.96 → 64.58` (`+3.62 [+1.08, +6.75]`).
  - **`sdc-context-dev` (48, 47 Conceptual):** **`82.84 → 77.97` (`−4.88 [−9.15, −1.07]`)**, MRR `78.78 → 72.25`, Success@1 `66.67 → 56.25` — **statistically significant regression**, because min-max `title` normalization at `1/11` weight promotes incidental filename hits over dense-only Conceptual documents.
- **Opt-in `rr512`:** statistical tie (`71.16 → 71.24`, `+0.08 [−0.18, +0.47]` on `sdc-v3`, `+0.16` on `sdc-smoke-v1`, `+0.00` on `sdc-context-dev`).
- **Decision (D18): do NOT adopt `S3.4`.** Keep `DocumentConfig::order_non_reranked_by_document_score = false` (default off, `baseline_config` off); ADR-0081 decision 2 ("non-reranked emissions unchanged") and SPEC-0010-R24/R49 remain unchanged.

## 2. Full results (vs `S2.2` `best.score` order)

| Set | Arm | Macro nDCG@10 | Paired 95% CI | Weighted nDCG@10 | MRR@10 | Success@1 | Gate |
|---|---|---:|---|---:|---:|---:|---|
| `sdc-v3` dev (168) | **`prog` (primary)** | `70.48 → 70.86` | `+0.38 [−0.05, +0.90]` | `64.95 → 65.40` (`+0.45 [−0.08, +1.12]`) | `77.23 → 77.03` | `75.00 → 74.40` | **FAIL (tie)** |
| | `rr512` (opt-in) | `71.16 → 71.24` | `+0.08 [−0.18, +0.47]` | `65.99 → 66.13` (`+0.13 [−0.17, +0.66]`) | `79.28 → 79.28` | `77.98 → 77.98` | info |
| `sdc-smoke-v1` dev (40) | `prog` | `60.96 → 64.58` | `+3.62 [+1.08, +6.75]` | — | `72.50 → 76.50` | `67.50 → 75.00` | pass |
| | `rr512` | `61.07 → 61.23` | `+0.16 [+0.00, +0.48]` | — | `71.18 → 71.18` | `67.50 → 67.50` | info |
| `sdc-context-dev` (48) | **`prog`** | **`82.84 → 77.97`** | **`−4.88 [−9.15, −1.07]`** | — | `78.78 → 72.25` | `66.67 → 56.25` | **FAIL** |
| | `rr512` | `87.83 → 87.83` | `+0.00 [+0.00, +0.00]` | — | `85.19 → 85.19` | `79.17 → 79.17` | info |

## 3. Reproduction

- Configs: [`configs/`](configs/). Raw JSON outputs: [`raw-results/`](raw-results/).
- Named test: `non_reranked_emission_orders_by_document_score_when_enabled` (`crates/seeky-search/tests/pipeline.rs`).
- Wave 4 complete; next step: Wave 5 `S5.1` (final combined confirmation report vs `S1.4` baseline).
