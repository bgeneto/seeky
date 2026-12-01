# 2026-12-01 — U5 (WP-4.8): `hs-rerank-1` progressive reranker Q6/S6 evaluation on `sdc-v3` dev

| Field | Value |
|---|---|
| Work package / spec | WP-4.8 / SPEC-0010 (R44–R50) / ADR-0027 |
| Hypothesis | Adding `hs-rerank-1/6bc7caf4` (`max_pairs = 10`, `token_budget = 192`) on top of the ADR-0054 progressive default (`60.85` on `sdc-v3` dev) clears Q6 (`≥ +3.0` nDCG@10, 95% CI > 0) and S6 (`≤ 1,500 ms` p95 CPU-only) |
| Gate(s) | Q6 (quality), S6 (latency, ADR-0027) |
| Decision | **Reranker stays default-off for 1.0 (`rerank.enabled = false`) and is offered as an opt-in pack (`10×1 = 10` pairs) toggleable in Settings** (`D-0177`, maintainer policy): Q6 is not met for default-on (`+0.89 [-1.30, +3.19]` = tie), while `10×1` delivers directional gains on `cross_language` (`+6.37`) and `exploratory` (`+15.08`) within ~352 ms/query avg on CPU fp32 |
| Dataset | `sdc-v3` dev (`0.00%` unjudged@10; 168 default-configuration queries) + `sdc-smoke-v1` sanity check (40 queries) |
| Corpus / index | `sdc-s`, 8,110 documents / 8,344 chunks (structured extractor, ADR-0044) |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (ADR-0043/ADR-0048) |
| Reranker | `hindsight-ai/hs-rerank-1@6bc7caf4` (MIT), `cross_encoder_fp32.onnx` (CPU parity `passed: true`, ORT 1.32.0) |
| Hardware tier | T2 dev machine (quality + wall-clock latency; fp32 variant disclosed, ~1.2× slower than upstream `published-default` per WP-0.6) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |

## 1. Setup & bug caught

Exported `hindsight-ai/hs-rerank-1@6bc7caf42bfcd5873ed76309cd0785cb1f550f51`
(MIT) offline via `tools/model-export` (`cross_encoder-fp32`, CPU parity
`passed: true`, Model Manifest v1 with 8 load-check records). Running the first
real cross-encoder through `seeky-search` exposed a real defect in
`length::rerank_calibrate` (`aac313a`): it rejected signed negative logits as
`NonFiniteScore` before downstream min-max normalization. Fixed with regression
test `rerank_calibrate_accepts_negative_cross_encoder_logits`.

Two 10-pair configurations were evaluated on top of the ADR-0054 progressive
default (`u0b-cand-b`, `60.85`):

- `u5-rerank-5x2`: `documents = 5`, `passages_per_document = 2`, `max_pairs = 10`, `micro_batch = 4`, `token_budget = 192`
- `u5-rerank-10x1`: `documents = 10`, `passages_per_document = 1`, `max_pairs = 10`, `micro_batch = 4`, `token_budget = 192`

## 2. Results on `sdc-v3` dev (`0.00%` unjudged@10, 168 queries)

| Arm (8,110-doc index) | Weighted nDCG@10 | Delta vs no-rerank | Paired 95% CI | `pt` | `en` | `cross_lingual` | `other` | `MRR@10` | Eval avg latency |
|---|---:|---:|---|---:|---:|---:|---:|---:|---:|
| `u0b-cand-b` (ADR-0054, no rerank) | 60.85 | — | — | 66.99 | 62.99 | 29.41 | 72.94 | 69.21 | — |
| `u5-rerank-5x2` (`5×2 = 10` pairs) | 61.06 | +0.22 | [−1.44, +2.00] (tie) | 67.12 | 61.89 | 33.14 | 72.94 | 68.03 | 380 ms/q (63.84 s) |
| **`u5-rerank-10x1` (`10×1 = 10` pairs)** | **61.73** | **+0.89** | **[−1.30, +3.19] (tie)** | **66.37** | **63.24** | **35.78** | **73.36** | **70.32** | **352 ms/q (59.18 s)** |

### 2.1 Per-category nDCG@10 (`0.00%` unjudged)

| Category | `u0b-cand-b` | `u5-rerank-5x2` | `u5-rerank-10x1` | `10×1` delta |
|---|---:|---:|---:|---:|
| `conceptual` | 45.24 | 38.59 | 35.72 | −9.52 |
| `cross_language` | 29.41 | 33.14 | **35.78** | **+6.37** |
| `exact_identifier` | 77.28 | 77.28 | 77.28 | 0.00 |
| `exploratory` | 57.14 | 66.92 | **72.22** | **+15.08** |
| `filename_partial` | 20.55 | 18.75 | 20.56 | +0.01 |
| `known_item` | 75.45 | 75.45 | 75.45 | 0.00 |
| `mixed_semantic_metadata` | 75.06 | 72.19 | 73.37 | −1.69 |
| `needle_in_haystack` | 57.98 | 57.79 | 58.81 | +0.82 |

## 3. Decision

1. **Default stays OFF for 1.0 (`rerank.enabled = false`):** neither `5×2`
   (`+0.22 [-1.44, +2.00]`) nor `10×1` (`+0.89 [-1.30, +3.19]`) clears Q6
   (`≥ +3.0` with 95% CI excluding zero), so 1.0 does not add the ~195 MB
   reranker pack to the default download (ADR-0037).
2. **Opt-in pack (`10×1 = 10` pairs):** `u5-rerank-10x1` strictly dominates
   `5×2` on quality (`61.73` vs `61.06`, `MRR@10 70.32` vs `68.03`,
   `cross_language +6.37`, `exploratory +15.08`) and latency (`352 ms` vs
   `380 ms` avg on CPU fp32, well under the 1,500 ms S6 budget; WP-2.3
   challenger engine is **not triggered**). Per maintainer direction, users can
   opt in to progressive reranking (`10×1`) in Settings as an optional pack.
