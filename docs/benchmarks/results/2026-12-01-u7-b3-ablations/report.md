# 2026-12-01 — U7 (WP-4.12): B3 leave-one-out ablation report on `sdc-v3` dev (`sdc-s`)

| Field | Value |
|---|---|
| Work package / spec | WP-4.12 / SPEC-0010 / ADR-0036 (Q4) / ADR-0051 / ADR-0054 |
| Hypothesis | Each enabled stage in the 1.0 progressive default (ADR-0054 `u0b-cand-b` + dedupe + document layer; MMR off; rerank opt-in) carries measured value on `sdc-v3` dev (`0.00%` unjudged@10), and Q1, Q2, Q4 hold together |
| Gate(s) | Q1, Q2, Q4 (`CollapsibleDuplicateRate@10 ≤ 5.0%` with family `Recall@10` not lower, ADR-0036) |
| Decision | **1.0 progressive default (`adr0054-default`) confirmed across every ablation** (`60.85` weighted nDCG@10, `MRR@10 = 69.21`, Q4 `CollapsibleDuplicateRate@10 = 0.60%` vs `5.52%` without dedupe, `FamilyRecall@10 = 58.49%` vs `57.76%` without dedupe) |
| Dataset | `sdc-v3` dev (`0.00%` unjudged@10; 168 default-configuration queries) |
| Corpus / index | `sdc-s`, 8,110 documents / 8,344 chunks (structured extractor, ADR-0044) |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (ADR-0043/ADR-0048, ORT 1.32.0) |
| Hardware tier | T2 dev machine (quality & Q4 only; `sdc-m` latency/scale ablations remain a quiet-window PERF QUEUE item) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |

## 1. Leave-one-out ablation table (`sdc-v3` dev, `0.00%` unjudged@10)

| Arm (8,110-doc index) | Weighted nDCG@10 | Delta vs 1.0 default | Paired 95% CI | `pt` | `en` | `cross_lingual` | `other` | `Dup@10` | **Q4 `ColDup@10`** | **Q4 `FamR@10`** | `MRR@10` |
|---|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **`adr0054-default` (1.0 default)** | **60.85** | — | — | **66.99** | **62.99** | **29.41** | **72.94** | 2.55% | **0.60%** | **58.49%** | **69.21** |
| `u7-ablate-fusion-rrf` (equal RRF) | 51.92 | **−8.93** | [−12.45, −5.74] | 56.13 | 58.25 | 12.80 | 66.42 | 1.36% | 0.42% | 55.29% | 59.81 |
| `u7-ablate-dedupe-off` (no dedupe) | 61.11 | +0.26 | [−0.27, +0.82] (tie) | 66.96 | 64.35 | 28.03 | 72.94 | **10.14%** | **5.52% (FAIL)** | 57.76% | 69.03 |
| `u7-ablate-mmr-on` (+ MMR 0.25) | 59.22 | **−1.62** | [−2.86, −0.66] | 64.54 | 62.15 | 29.41 | 69.81 | 2.38% | 0.60% | 55.60% | 69.21 |
| `u7-ablate-doc-off` (no doc layer) | 60.85 | 0.00 | [+0.00, +0.00] | 66.99 | 62.99 | 29.41 | 72.94 | 2.55% | 0.60% | 58.49% | 69.21 |
| `u5-rerank-10x1` (+ opt-in rerank) | 61.73 | +0.89 | [−1.30, +3.19] (tie) | 66.37 | 63.24 | 35.78 | 73.36 | 2.37% | 0.60% | 58.63% | 70.32 |
| `new-lexical-only` (BM25-only) | 44.62 | −16.23 | [−20.48, −12.21] | 54.06 | 48.09 | 9.04 | 50.10 | 11.45% | 7.18% | 46.57% | 51.90 |
| `new-dense-only` (`bekko-a8m`) | 35.70 | −25.15 | [−31.43, −18.84] | 24.48 | 36.06 | 48.16 | 48.58 | 10.62% | 5.69% | 34.89% | 39.50 |

## 2. Stage-by-stage conclusions

1. **Query-class-weighted fusion (ADR-0054):** the single largest quality lever
   (**`+8.93 [+5.74, +12.45]`** over equal RRF, `cross_lingual` `12.80 → 29.41`,
   `MRR@10` `59.81 → 69.21`).
2. **Deduplication (WP-4.5 / Q4, ADR-0036):** **Q4 passes cleanly** on the
   full 1.0 default: `CollapsibleDuplicateRate@10` drops **9.2×** from
   **`5.52%`** (above the 5.0% Q4 limit) to **`0.60%`** (≤ 5.0%), all-kinds
   duplicate rate drops `10.14% → 2.55%`, and `FamilyRecall@10` **improves**
   from `57.76% → 58.49%` (+0.73 pp) with no nDCG@10 loss (`+0.26 [-0.27, +0.82]`
   is a tie).
3. **MMR off (ADR-0051):** re-confirmed on top of ADR-0054 — turning MMR 0.25
   back on costs **`−1.62 [−2.86, −0.66]`** weighted nDCG@10 and `−2.89 pp`
   `FamilyRecall@10` with zero improvement in `CollapsibleDuplicateRate@10`
   (`0.60%` vs `0.60%`).
4. **Document layer (WP-4.4):** neutral on `sdc-s` (`0.00` delta) because
   `sdc-s` averages 1.03 chunks/document (8,344 chunks / 8,110 docs); multi-chunk
   document aggregation remains enabled for long-document corpora (`sdc-m`).
5. **Progressive reranker (WP-4.8 / U5):** stays default-off (`+0.89 [-1.30,
   +3.19]` tie overall) and is offered as an opt-in `10×1` pack in Settings
   (`D-0177`).
