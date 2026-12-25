# 2026-12-25 — full text: common words leave the query

| Field | Value |
|---|---|
| Work package / spec | S1 / Q1 / Q2 (ADR-0104, SPEC-0010-R63, SPEC-0006-R44) |
| Hypothesis | Dropping very common Portuguese and English function words, and searching short wide prefixes as whole words, removes most of the full-text time on a large index and does not change the quality of the full pipeline |
| Gate(s) | Q2: no language slice or category loses more than 2.0 nDCG@10 points |
| Decision | **Adopt**: a listed word leaves the query from 10 % of the passages on and is a whole word from 1 % on; a wide prefix of two or three letters is a whole word |
| Commit | baseline `22cc6839`, candidate `81fdebd5` |
| Config hash | lexical `9b176b944c1d`, full pipeline `42db1ade617e` |
| Hardware tier | Not budget-eligible (T2 workstation, Windows, 24 logical CPUs; queries on the CPU) |

## 1. Setup

- **Quality corpora** (dev splits): `sdc-s` (Portuguese and English, 8,950 documents, 8,344
  chunks; judgment sets `sdc-v1` with 322, `sdc-v2` with 226, and `sdc-v3` with 168
  judged queries), `mldr-pt` (6,569 Portuguese documents, 213,655 chunks, 200 queries),
  `beir-scifact` (5,183 English documents, 9,188 chunks, 809 queries).
- **Configurations.** *Full pipeline*: `backend: cpu, semantic: true`, `bekko-a8m`, no
  reranking. *Full text only*: `tools/seeky-bench/configs/ci-smoke-lexical.json`.
- Baseline and candidate read copies of the same index, built with the baseline. The set of
  common words was computed before the measured run. Differences are paired, with 95 %
  confidence intervals from `seeky-bench compare`.
- **Latency index**: a copy of a real index (562,361 passages, 542,664 vectors; Portuguese,
  English, and source code). It is private, so its table cannot be reproduced from this
  repository. A local program ran 20 queries through `Engine::start_search` with stage
  telemetry, indexing paused. "Before" is the candidate with the rewrite off
  (`SEEKY_HIGH_DF_RATIO=1.0`); the ADR-0070 set of that index was empty, so the expression is
  the one that 0.7.9 sends.

## 2. Results

### Quality of the full pipeline

| Corpus, judgment set | nDCG@10 before | after | Δ points | 95 % CI | Δ Recall@100 | Worst slice or category |
|---|---:|---:|---:|---:|---:|---|
| `sdc-s`, `sdc-v1` (default) | 0.5428 | 0.5417 | −0.11 | [−0.65, +0.38] | +0.10 | exploratory (35) −1.3 |
| `sdc-s`, `sdc-v2` | 0.6248 | 0.6255 | +0.07 | [−0.49, +0.60] | +0.17 | exploratory (7) −3.3 |
| `sdc-s`, `sdc-v3` | 0.6377 | 0.6406 | +0.28 | [+0.07, +0.54] | +0.13 | none below 0 |
| `beir-scifact` | 0.7130 | 0.7131 | +0.01 | [−0.28, +0.31] | +0.25 | 0.0 |

Portuguese slice of `sdc-s`: −0.4 (92 queries), +0.2 (63), +0.4 (43).

### Quality of the full text alone

| Corpus | nDCG@10 before | after | Δ points | 95 % CI |
|---|---:|---:|---:|---:|
| `sdc-s`, `sdc-v1` | 0.3940 | 0.3975 | +0.35 | [−0.24, +0.95] |
| `mldr-pt` | 0.7021 | 0.7025 | +0.04 | [−0.72, +0.86] |
| `beir-scifact` | 0.6003 | 0.5959 | −0.44 | [−0.80, −0.11] |

### Limits that were compared (full pipeline, Δ nDCG@10 points)

| A listed word leaves the query from | `sdc-v1` | `sdc-v2` | `sdc-v3` | `beir-scifact` | Q2 on `sdc-v1` |
|---|---:|---:|---:|---:|---|
| 1 % | −0.55 | **−0.81** | +0.19 | −0.07 | **fails**: conceptual −4.4 |
| 5 %, whole word from 1 % | −0.08 | −0.01 | +0.39 | −0.01 | passes |
| **10 %, whole word from 1 %** | −0.11 | +0.07 | +0.28 | +0.01 | passes |

### Latency on the real index (first run of each query, ms)

| Query | Full text before | after | Results on screen before | after |
|---|---:|---:|---:|---:|
| Portuguese title, 16 words | 1,337 | 11 | 1,404 | 95 |
| `como foi a evolução do ensino superior no Brasil depois da reforma de 1968` | 967 | 56 | 1,014 | 94 |
| `ata da reunião do colegiado de 2023` | 754 | 17 | 799 | 63 |
| `finite element method for heat transfer in solids` | 615 | 38 | 657 | 80 |
| `como configurar o servidor de email` | 403 | 34 | 450 | 76 |
| `orçamento do projeto` | 232 | 12 | 273 | 54 |
| `how to install docker on windows` | 281 | 23 | 326 | 69 |
| `machine learning` | 5 | 5 | 42 | 50 |
| `de` | 373 | 387 | 418 | 433 |

Over the 19 queries with a content word the full-text stage takes at most 56 ms (before:
1,337). Eleven of the 20 queries were not reranked before, because the full text had used the
time of the reranker; now all are.

## 3. Analysis

- The plan started with 1 %. That missed gate Q2 and is reported as missed. The words between
  1 % and 10 % (`sobre`, `como`, `depois`) are cheap as whole words and help the ranking.
- Three limits were compared on the same dev data, so the small gains are not claimed as
  gains. The claim is: no loss that these sets can show in the full pipeline.
- The full text alone loses 0.44 points in English scientific claims, outside the interval.
  The dense channel covers it: the full pipeline is equal on the same queries.
- `exploratory` in `sdc-v2` has seven queries. One of them (`kinds of costs that appear on
  invoices`) loses 32.6 points and causes the −3.3. The same category has 35 queries in the
  default set, where it loses 1.3.
- A query of one common word alone is as slow as before. No rule applies to one term.
- Threats: a synthetic bilingual corpus, one real index, one machine, no other language
  measured (they get the 50 % rule of ADR-0070 as before, and the rule for short Latin
  prefixes).

## 4. Decision and follow-ups

Adopt, as ADR-0104 describes. No follow-up is needed for ANN: the dense stage is 24 to 55 ms
on this index.

## 5. Reproduction

```text
seeky-bench index --corpus <id> --config <config> --data-dir <dir> --output <out> --fresh   (baseline build)
seeky-bench eval --corpus <id> --split dev --config <config> --data-dir <copy of dir> --output <out> [--judgment-set <set>]   (twice; the second run is measured)
seeky-bench compare --baseline <results.json> --candidate <results.json> --output <out>
```
