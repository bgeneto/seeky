# 2026-12-01 — `sdc-v3` dev pool refresh and same-index Q1/Q2 evaluation (8,110-doc index)

| Field | Value |
|---|---|
| Work package / spec | WP-1.4 / WP-4.9 / WP-4.7 / SPEC-0003-R34 / SPEC-0004 §5.6 |
| Hypothesis | Extending the `dev` judgment pool to cover the 8,110-document structured-extractor index eliminates the `sdc-v2` pooling bias (`41.4%` unjudged@10 in `cross_language`) and yields an apples-to-apples Q1/Q2 evaluation including single-retriever controls |
| Gate(s) | Q1/Q2 context on the 8,110-document index (dev only; ADR-0047) |
| Decision | **`sdc-v3` published (`pool_unjudged = 0`)**; Q1 holds decisively on the 8,110-doc index (`+7.30` over BM25-only, `+16.22` over dense-only); MMR off (`+1.74`) confirmed at `0.00%` unjudged; true cross-lingual RRF dilution (`dense-only 48.16` vs `hybrid RRF 12.80`) isolated cleanly for the next ranking experiment |
| Dataset | `sdc-v3` dev (supersedes `sdc-v2`; `test` stays sealed and untouched, ADR-0047) |
| Corpus / index | `sdc-s`, 8,110 documents / 8,344 chunks (structured extractor, ADR-0044) |
| Corpus hash | `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (ADR-0043/ADR-0048) |
| Evaluated queries | 168 default-configuration queries (206 dev total, 38 `code_enabled`; 58 unresolved queries excluded per D-0133, never graded 0) |
| Hardware tier | T2 dev machine (quality only; no latency/budget claim) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |

## 1. Pool construction (`sdc-v3`, ADR-0026)

Depth-20 union across five runs on the same 8,110-document structured-extractor
index (`new-lexical-only`, `new-dense-only`, `q1-mmr-off`, `structure-384-48`,
`q1-fusion-ident-mmr-off`):

- **8,250** unique `(query, document)` pairs across 211 queries: **5,072**
  already verified in `sdc-v2`, **3,178** newly pooled delta pairs (covering
  `.epub`, `.odt`, `.rtf`, `.eml`).
- **Drafter (family 1):** `llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195`
  — 3,178/3,178 drafted, 0 failed (`grade 0: 1,822`, `grade 1: 1,306`,
  `grade 2: 26`, `grade 3: 24`).
- **Reviewer (family 2):** `llm:deepseek-v4.1-flash@2026-11-30` — 209/211
  queries reviewed (`accept: 21`, `fix_grades: 38`, `fix_query: 40`,
  `reject: 110`; 2 timed-out queries excluded).
- **Adjudicator (family 3):** `llm:gemini-4-neon@2026-12-01` — 1,515/1,515
  disputed pairs adjudicated, 0 failed (`adjudicated: 1,513`,
  `unjudgeable: 2`).
- **Published `sdc-v3`:** `bench/qrels/sdc/sdc-v3/` (`state: frozen`,
  `pool_unjudged: 0`, **34,753** document judgments = +2,398 over `sdc-v2`,
  **44,812** passage judgments = +2,706 over `sdc-v2`, **24,356** pool rows,
  `dev: 206` / `test: 360` untouched).

## 2. Same-index Q1/Q2 results on `sdc-v3` dev (`0.00%` unjudged@10)

Every arm below ran on the **same 8,110-document index** and was scored by
`seeky-bench eval --judgment-set sdc-v3` with SPEC-0003-R34 diagnostics
(`unjudged_rate_10 = 0.00%`, so `condensed_ndcg_10 == ndcg_10` identically):

| System (8,110-doc index) | Weighted nDCG@10 | `pt` | `en` | `cross_language` | `other` | `Recall@100` | `MRR@10` | `Unj@10` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `new-lexical-only` (BM25-only) | 44.62 | 54.06 | 48.09 | 9.04 | 50.10 | 52.36 | 51.90 | 0.00% |
| `new-dense-only` (`bekko-a8m`) | 35.70 | 24.48 | 36.06 | **48.16** | 48.58 | 58.06 | 39.50 | 0.00% |
| `q1-control-rrf-025` (old default) | 50.18 | 53.80 | 56.76 | 12.80 | 63.77 | 63.35 | 59.81 | 0.00% |
| **`q1-mmr-off` (new 1.0 default, ADR-0051)** | **51.92** | **56.13** | **58.25** | **12.80** | **66.42** | **67.87** | **59.81** | **0.00%** |
| `q1-fusion-ident-mmr-off` (candidate) | **58.08** | **64.74** | **65.01** | **12.80** | **71.64** | **67.74** | **67.79** | 0.00% |

### 2.1 Per-category nDCG@10 (`0.00%` unjudged)

| Category | `new-lexical-only` | `new-dense-only` | `q1-control-rrf-025` | `q1-mmr-off` | `q1-fusion-ident-mmr-off` |
|---|---:|---:|---:|---:|---:|
| `conceptual` | 23.13 | 42.00 | 46.59 | 46.59 | 46.59 |
| `cross_language` | 9.04 | **48.16** | 12.80 | 12.80 | 12.80 |
| `exact_identifier` | 58.47 | 20.70 | 56.27 | 56.27 | **77.28** |
| `exploratory` | 17.83 | 63.49 | 44.25 | 44.25 | 44.25 |
| `filename_partial` | 16.94 | 19.15 | 24.57 | 24.57 | 24.57 |
| `known_item` | 57.12 | 22.72 | 67.86 | 67.86 | **75.45** |
| `mixed_semantic_metadata` | 74.18 | 75.88 | 55.85 | **71.66** | **71.66** |
| `needle_in_haystack` | 39.10 | 38.90 | 57.48 | 57.48 | **59.90** |

## 3. Key findings

1. **Q1 holds decisively on the 8,110-document index at `0.00%` unjudged:**
   `q1-mmr-off` (`51.92`) beats BM25-only (`44.62`, **`+7.30`**), dense-only
   (`35.70`, **`+16.22`**), and the old MMR-0.25 default (`50.18`, **`+1.74`**,
   confirming ADR-0051 with `mixed_semantic_metadata` `55.85 → 71.66`, `+15.81`).
2. **The identifier-emphasis fusion candidate is `+13.46` over BM25-only and
   `+6.16` over `q1-mmr-off` (`58.08` vs `51.92`)** with zero regression on any
   category (`exact_identifier` `+21.01`, `known_item` `+7.59`,
   `needle_in_haystack` `+2.42`).
3. **True cross-lingual RRF dilution isolated cleanly:** now that pooling bias
   is eliminated (`0.00%` unjudged), `new-dense-only` (`bekko-a8m`) scores
   **`48.16`** on `cross_language` while equal-weight 3-channel RRF (`lexical +
   filename + dense`) scores **`12.80`** (`−35.36` points). On true cross-lingual
   queries, same-language distractors hit two channels (`lexical` + `filename`)
   while cross-lingual targets hit only one (`dense`), burying the #1 dense
   result in RRF. Fixing this requires a measured cross-lingual / dense-priority
   fusion weight or route (not suppressing newly extracted formats).
