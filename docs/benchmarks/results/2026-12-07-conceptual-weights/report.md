# Conceptual Class Lexical Weight Sweep (`S3.3`) — Not Adopted (D16)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

- **Date:** 2026-12-07
- **Plan:** [`2026-12-07-search-relevance-funnel-bottlenecks`](../../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md) (Wave 4, `S3.3`)
- **ADR:** [`ADR-0083`](../../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md) (Decision 4, Decision 5, Decision 7)
- **Code revision:** `98cf11ee` (on top of Waves 2–3 winners: `FilenameScoring::Scored`, `IdentifierContext::Scored`, `Identifier: l=2.0, d=1.0, f=0.1`)
- **Reference baseline:** `S2.2` `prog-s22-l2-f0p1` / `rr512-s22-l2-f0p1` (`Conceptual: dense 3.0, lexical 1.0, filename 0.1`, [`2026-12-07-identifier-weights`](../2026-12-07-identifier-weights/report.md))
- **Disclosure (ADR-0047):** **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).** Tuning ran solely on `sdc-v3` dev; held-out confirmation sets (`sdc-smoke-v1`, `sdc-context-dev`) were evaluated once on the selected candidate without back-fitting.

## 1. Summary and decision (D16)

- **Tuning set (`sdc-v3` dev, `prog` primary):** lowering Conceptual `lexical` from `1.0` to `0.5` beat both `1.0` (`70.48 → 71.24`, `+0.76 [+0.10, +1.54]`; weighted `64.95 → 66.45`, `+1.50 [+0.33, +2.67]`; `cross_language 27.62 → 36.85`, `+9.23 [+2.17, +16.00]`; Q2 PASS, worst slice `−0.43` on `conceptual`) and `0.75` (`70.85 → 71.24`, `+0.39 [+0.01, +0.83]`; weighted `+0.79 [+0.12, +1.50]`). `lexical = 0.5` was therefore selected on the tuning set before touching confirmation sets.
- **Held-out confirmation (`prog` primary):**
  - `sdc-smoke-v1` dev (40): `60.96 → 61.20` (`+0.24 [−1.18, +1.88]`).
  - `sdc-context-dev` (48, 47 Conceptual including 28 `known_item` queries): **`82.84 → 81.78` (`−1.06 [−3.99, +1.68]`)**, MRR `78.78 → 77.38`, Success@1 `66.67 → 64.58` (**fails the pre-registered confirmation gate `point estimate ≥ 0`**).
- **Opt-in `rr512` (reported alongside):** `sdc-v3` `71.16 → 71.72` (`+0.56 [+0.02, +1.21]`, weighted `65.99 → 67.12`, `cross_language 31.86 → 38.88`), `sdc-smoke-v1` `61.07 → 61.87` (`+0.79`), `sdc-context-dev` `87.83 → 87.83` (`+0.00`).
- **Decision (D16): do NOT adopt `S3.3`.** `lexical = 0.5` fails the ADR-0083 tuning-lever confirmation gate on `sdc-context-dev` (`−1.06 < 0`), confirming the plan's pre-registered risk that weakening Conceptual lexical weight hurts same-language `known_item` Conceptual queries when reranking is off. Per ADR-0047 §5 and ADR-0083 ("Forbidden: tuning on a confirmation set"), we do not back-fit to `0.75` using `sdc-context-dev`. The **ADR-0054 Conceptual row (`dense = 3.0, lexical = 1.0, filename = 0.1`) stays unchanged**.

## 2. Tuning-set sweep on `sdc-v3` dev (`prog` primary, vs `S2.2` `lexical = 1.0`)

| Conceptual `lexical` | Macro nDCG@10 | Delta (95% CI) | Weighted nDCG@10 | Weighted Delta (95% CI) | `cross_language` (n=13) | `needle` (n=44) | `conceptual` (n=5) | Worst Q2 slice |
|---:|---:|---|---:|---|---:|---:|---:|---:|
| **1.0 (kept)** | 70.48 | — | 64.95 | — | 27.62 | 81.64 | 45.29 | — |
| 0.75 | 70.85 | `+0.37 [+0.03, +0.79]` | 65.66 | `+0.71 [+0.10, +1.34]` | 31.71 (`+4.10`) | 81.49 (`−0.15`) | 44.99 (`−0.30`) | `−0.30` |
| 0.50 (selected for confirm) | 71.24 | `+0.76 [+0.10, +1.54]` | 66.45 | `+1.50 [+0.33, +2.67]` | 36.85 (`+9.23`) | 81.29 (`−0.35`) | 44.86 (`−0.43`) | `−0.43` |

## 3. Held-out confirmation and `rr512` (`Conceptual: lexical = 0.5`)

| Set | Arm | Macro nDCG@10 vs `S2.2` | Paired 95% CI | MRR@10 | Success@1 | Gate (≥ 0) |
|---|---|---:|---|---:|---:|---|
| `sdc-smoke-v1` dev (40) | `prog` | `60.96 → 61.20` | `+0.24 [−1.18, +1.88]` | `72.50 → 72.67` | `67.50 → 67.50` | pass |
| `sdc-context-dev` (48) | **`prog`** | **`82.84 → 81.78`** | **`−1.06 [−3.99, +1.68]`** | `78.78 → 77.38` | `66.67 → 64.58` | **FAIL** |
| `sdc-v3` dev (168) | `rr512` | `71.16 → 71.72` | `+0.56 [+0.02, +1.21]` | `79.28 → 79.73` | `77.98 → 78.57` | info |
| `sdc-smoke-v1` dev (40) | `rr512` | `61.07 → 61.87` | `+0.79 [−1.15, +3.09]` | `71.18 → 73.82` | `67.50 → 70.00` | info |
| `sdc-context-dev` (48) | `rr512` | `87.83 → 87.83` | `+0.00 [+0.00, +0.00]` | `85.19 → 85.19` | `79.17 → 79.17` | info |

## 4. Reproduction

- Configs: [`configs/`](configs/). Raw JSON outputs: [`raw-results/`](raw-results/).
- Unit test: `conceptual_class_fusion_promotes_dense_over_single_lexical_noise` in `crates/seeky-search/src/fuse.rs`.
- Next step: `S3.2` (opt-in rerank depth sweep `(documents, max_pairs) ∈ {(10, 10), (15, 15), (20, 20)}` on `rr512` with uncached T1-emulated S6 latency and budget-cut share).
