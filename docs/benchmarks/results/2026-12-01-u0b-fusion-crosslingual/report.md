# 2026-12-01 — U0b: Query-class-weighted fusion for cross-lingual RRF dilution + identifier emphasis (`sdc-v3` dev + `sdc-smoke-v1`)

| Field | Value |
|---|---|
| Work package / spec | WP-4.7 / SPEC-0010 (R40–R43) / ADR-0035 decision 3 |
| Hypothesis | Raising `conceptual.dense` weight above `lexical + filename` recovers cross-lingual and exploratory quality lost to equal-weight 3-channel RRF dilution, and combining it with `identifier.filename = 0.1` beats both single retrievers and `q1-mmr-off` on `sdc-v3` dev and a second fixed `dev` set (`sdc-smoke-v1`) |
| Gate(s) | Q1, Q2, ADR-0035 decision 3 (second `dev` set + single-retriever + Q2 + S2) |
| Decision | **`u0b-cand-b` wins** (`60.85` weighted nDCG@10 on `sdc-v3` dev, **`+8.93 [+5.74, +12.45]`** over `q1-mmr-off`, **`+16.23`** over BM25-only, **`+25.15`** over dense-only; confirmed on `sdc-smoke-v1`); proposed as new 1.0 progressive fusion default in [ADR-0054](../../adr/0054-query-class-weighted-fusion-default.md) (Proposed, awaiting independent acceptance review under ADR-0029) |
| Primary dataset | `sdc-v3` dev (`0.00%` unjudged@10; 168 default-configuration queries) |
| Second `dev` dataset | `sdc-smoke-v1` dev (40 default-configuration queries) |
| Corpus / index | `sdc-s`, 8,110 documents / 8,344 chunks (structured extractor, ADR-0044) |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (ADR-0043/ADR-0048) |
| Hardware tier | T2 dev machine (quality only; S2 latency is O(1) weight-table lookup, zero extra I/O or inference) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |

## 1. Motivation

On `sdc-v3` dev (`0.00%` unjudged@10, [D-0169](../../plans/decision-log.md)),
`new-dense-only` (`bekko-a8m`) scored **48.16** on `cross_language` and
**63.49** on `exploratory`, while equal-weight 3-channel RRF (`q1-mmr-off`)
scored only **12.80** (`−35.36`) and **44.25** (`−19.24`). In equal-weight RRF,
same-language distractors match both `lexical` and `filename` (total weight
`2.0`), outvoting a single-channel `dense` cross-lingual match (weight `1.0`).

All four `U0b` candidates use `FusionKind::QueryClassWeighted` (`k = 60`,
`MMR off`, `identifier: {dense: 1.0, lexical: 1.0, filename: 0.1}`,
`navigational: {dense: 1.0, lexical: 1.0, filename: 1.0}`) and vary only the
`conceptual` (and optionally `mixed`) weights:

| Candidate | `conceptual` (`dense / lexical / filename`) | `mixed` (`dense / lexical / filename`) |
|---|---|---|
| `u0b-cand-a` | `2.0 / 1.0 / 0.1` | `1.0 / 1.0 / 1.0` |
| **`u0b-cand-b`** | **`3.0 / 1.0 / 0.1`** | **`1.0 / 1.0 / 1.0`** |
| `u0b-cand-c` | `3.0 / 1.0 / 0.1` | `2.0 / 1.0 / 0.5` |
| `u0b-cand-d` | `3.0 / 1.0 / 1.0` | `1.0 / 1.0 / 1.0` |

## 2. Primary results on `sdc-v3` dev (`0.00%` unjudged@10)

| Arm (8,110-doc index) | Weighted nDCG@10 | `pt` | `en` | `cross_lingual` | `other` | `Recall@100` | `MRR@10` | `Unj@10` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `new-lexical-only` | 44.62 | 54.06 | 48.09 | 9.04 | 50.10 | 52.36 | 51.90 | 0.00% |
| `new-dense-only` | 35.70 | 24.48 | 36.06 | 48.16 | 48.58 | 58.06 | 39.50 | 0.00% |
| `q1-mmr-off` (current default) | 51.92 | 56.13 | 58.25 | 12.80 | 66.42 | 67.87 | 59.81 | 0.00% |
| `q1-fusion-ident-mmr-off` | 58.08 | 64.74 | 65.01 | 12.80 | 71.64 | 67.73 | 67.79 | 0.00% |
| `u0b-cand-a` | 59.70 | 66.37 | 63.41 | 23.20 | 72.00 | 68.71 | 68.75 | 0.00% |
| **`u0b-cand-b`** | **60.85** | **66.99** | **62.99** | **29.41** | **72.94** | **68.80** | **69.21** | **0.00%** |
| `u0b-cand-c` | 60.85 | 66.99 | 62.99 | 29.41 | 72.94 | 68.80 | 69.21 | 0.00% |
| `u0b-cand-d` | 60.63 | 66.89 | 63.24 | 28.53 | 72.02 | 68.74 | 69.04 | 0.00% |

(`u0b-cand-c` is identical to `u0b-cand-b`, so `mixed` weights are left at the
simpler `1.0 / 1.0 / 1.0`.)

### 2.1 Paired bootstrap 95% CIs (`u0b-cand-b`, 10,000 resamples, seed `0x5eed_0000_0000_0001`)

| Comparison | Delta (points) | 95% CI |
|---|---:|---|
| `u0b-cand-b` minus `q1-mmr-off` | **+8.93** | **[+5.74, +12.45]** |
| `u0b-cand-b` minus `q1-fusion-ident-mmr-off` | **+2.77** | **[+0.46, +5.43]** |
| `u0b-cand-b` minus `new-lexical-only` | **+16.23** | **[+12.21, +20.48]** |
| `u0b-cand-b` minus `new-dense-only` | **+25.15** | **[+18.84, +31.43]** |

### 2.2 Per-language slices (`u0b-cand-b` minus `q1-mmr-off`)

Every language slice has a strictly positive 95% CI:

| Language slice | n | Delta (points) | 95% CI |
|---|---:|---:|---|
| `pt` | 43 | **+10.86** | [+5.61, +16.62] |
| `en` | 81 | **+4.74** | [+0.80, +8.97] |
| `cross_lingual` | 13 | **+16.62** | [+3.35, +32.42] |
| `other` | 24 | **+6.52** | [+2.99, +10.49] |
| `non_latin_non_regression` | 7 | **+13.55** | [+1.65, +28.57] |

### 2.3 Per-category nDCG@10 (`u0b-cand-b` minus `q1-mmr-off`)

| Category | n | `q1-mmr-off` | `u0b-cand-b` | Delta (points) | 95% CI |
|---|---:|---:|---:|---:|---|
| `conceptual` | 5 | 46.59 | 45.24 | −1.36 | [−32.61, +21.74] (tie) |
| `cross_language` | 13 | 12.80 | **29.41** | **+16.62** | **[+3.35, +32.42]** |
| `exact_identifier` | 35 | 56.27 | **77.28** | **+21.01** | **[+13.67, +28.81]** |
| `exploratory` | 3 | 44.25 | **57.14** | **+12.89** | **[+0.00, +32.30]** |
| `filename_partial` | 11 | 24.57 | 20.55 | −4.02 | [−9.19, +0.10] (tie) |
| `known_item` | 39 | 67.86 | **75.45** | **+7.59** | **[+3.29, +12.83]** |
| `mixed_semantic_metadata` | 18 | 71.66 | **75.06** | **+3.40** | **[+0.59, +7.44]** |
| `needle_in_haystack` | 44 | 57.48 | 57.98 | +0.50 | [−1.96, +2.85] (tie) |

No category shows a statistically significant regression (every negative point
estimate has a 95% CI crossing zero).

## 3. Second fixed `dev` set confirmation (`sdc-smoke-v1`, 40 queries)

| Arm (`sdc-smoke`, 157 docs / 162 chunks) | `pt` | `en` | `cross_language` | `exploratory` | `exact_identifier` | `filename_partial` | `MRR@10` | `Recall@100` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `q1-mmr-off` | 28.52 | 48.94 | 26.62 | 54.23 | 80.00 | 29.33 | 45.01 | 61.34 |
| **`u0b-cand-b`** | **40.08** | **54.43** | **33.74** | **62.39** | **80.00** | **28.39** | **61.53** | **61.86** |
| `u0b-cand-d` | 34.08 | 52.15 | 34.35 | 60.50 | 80.00 | 26.51 | 54.55 | 61.86 |

`u0b-cand-b` beats both `q1-mmr-off` and `u0b-cand-d` on the independent
`sdc-smoke-v1` dev set (`pt` `+11.56`, `en` `+5.49`, `cross_language` `+7.12`,
`exploratory` `+8.16`, `MRR@10` `+16.52`, `filename_partial` `−0.93`).

## 4. ADR-0035 decision 3 checklist

1. **Beats best single retriever:** Yes (`+16.23` over BM25-only, `+25.15` over
   dense-only, 95% CIs strictly > 0).
2. **Holds Q2 on every category and language:** Yes (every language slice
   strictly positive; zero statistically significant category regressions).
3. **Confirmed on a second fixed `dev` set:** Yes (`sdc-smoke-v1`: `+11.56` pt,
   `+5.49` en, `+7.12` cross-lingual, `+16.52` MRR@10).
4. **No S2 latency regression:** `QueryClassWeighted` performs an O(1) table
   lookup per hit inside `fuse()` with zero extra candidate fetches, I/O, or
   inference.

**Recommendation:** Adopt `u0b-cand-b` as the 1.0 progressive fusion default
via [ADR-0054](../../adr/0054-query-class-weighted-fusion-default.md) once
accepted by an independent reviewer under ADR-0029.
