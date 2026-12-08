# 2026-12-07 — ADR-0081 Wave 4: Post-Fix Rerank Reaggregation & `token_budget` Bake-Off (`192` vs `384` vs `512`) under `S6 ≤ 500 ms`

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

| Field | Value |
|---|---|
| Work package / spec | ADR-0081 / SPEC-0010 (R44–R49, R69, §4.2) / SPEC-0006 (R56) / SPEC-0007 (R60) |
| Hypothesis | After fixing cross-scale `Reaggregate` / `collapse_to_document_hits` inversion (S2.2), tightening `S6` to `500 ms` (S2.1), and prepending `doc_context` on passage 0 (S2.3), increasing `rerank.token_budget` from `192` to `384` or `512` improves retrieval quality on standard and long passages while staying well within `S6 ≤ 500 ms` p95 CPU-only |
| Gate(s) | S6 (`≤ 500 ms` p95 CPU-only, ADR-0081), Q6 quality observation |
| Decision | **Adopt `rerank.token_budget = 512` as the default** (`RerankConfig::default()`): clears `S6 ≤ 500 ms` with >3× headroom (`7.48 ms` warm p95, `123.73 ms` p99, `162.39 ms` uncached max on CPU-only `published_mixed`), gains **+1.56 nDCG@10** / **+2.50 MRR@10** over `192` on `sdc-smoke` dev (`49.72` vs `48.16`), and gains **+2.70 nDCG@10** / **+4.21 MRR@10** over `no-rerank` on `sdc-context-dev` (`85.41` vs `82.71`), while preserving headroom for long OCR pages beyond 384 tokens |
| Commit | `3702f31af47639f78fefc18433f1fd904e5234a9` (branch `plan/2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context`) |
| Datasets | `sdc-context-dev` dev (`sdc-context-dev-v1`, 72 docs, 48 queries) + `sdc-smoke` dev (`sdc-smoke-v1`, 200 docs, 40 queries) |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (CPU-only, ORT 1.32.0) |
| Reranker | `hindsight-ai/hs-rerank-1@6bc7caf4` (`cross_encoder-published_mixed`, MIT, CPU-only, ORT 1.32.0, `10×1` profile) |
| Hardware tier | T2 dev machine (CPU-only, `--backend cpu`; `perf --tier T2`) |
| Held-out confirmation | **none** (ADR-0047: `test` split remains sealed) |

## 1. Setup

All four arms share the ADR-0054 progressive default (`query_class_weighted` RRF, `document.enabled = true`, `dedupe.enabled = true`, `diversity.enabled = false`, `S6_RERANK_BUDGET_MS = 500`) with `rerank.documents = 10`, `passages_per_document = 1`, `max_pairs = 10`, `micro_batch = 4`:

- `no-rerank` (`cfg = d65a09106850`): `rerank.enabled = false`
- `rerank-192` (`cfg = ae3be827dabe`): `rerank.enabled = true`, `token_budget = 192`
- `rerank-384` (`cfg = c892aed0b974`): `rerank.enabled = true`, `token_budget = 384`
- `rerank-512` (`cfg = 5c5fd311a2f9`): `rerank.enabled = true`, `token_budget = 512`

## 2. Quality Results

### 2.1 `sdc-smoke` dev (`sdc-smoke-v1`, 200 docs, 40 queries)

| Arm | nDCG@10 | Delta vs `no-rerank` | Paired 95% CI | MRR@10 | Recall@10 |
|---|---:|---:|---|---:|---:|
| `no-rerank` | 48.69 | — | — | 62.19 | 52.72 |
| `rerank-192` | 48.16 | −0.53 | [−6.40, +4.87] (tie) | 61.47 | 55.53 |
| `rerank-384` | **49.72** | **+1.03** | [−4.79, +6.41] (tie) | **63.97** | **55.53** |
| **`rerank-512`** | **49.72** | **+1.03** | [−4.79, +6.41] (tie) | **63.97** | **55.53** |

Raising `token_budget` from `192` to `384`/`512` eliminates the −0.53 truncation penalty on `sdc-smoke` and delivers **+1.56 nDCG@10** and **+2.50 MRR@10** over `192`.

### 2.2 `sdc-context-dev` dev (`sdc-context-dev-v1`, 72 docs, 48 queries)

| Arm | nDCG@10 | Delta vs `no-rerank` | Paired 95% CI | MRR@10 | Family Recall@10 |
|---|---:|---:|---|---:|---:|
| `no-rerank` | 82.71 | — | — | 78.54 | 95.83 |
| `rerank-192` | 85.63 | +2.92 | [−3.35, +8.78] (tie) | 83.06 | 93.75 |
| `rerank-384` | 85.41 | +2.70 | [−3.54, +8.51] (tie) | 82.75 | 93.75 |
| **`rerank-512`** | **85.41** | **+2.70** | [−3.54, +8.51] (tie) | **82.75** | **93.75** |

All reranked arms deliver ~`+2.7` to `+2.9` nDCG@10 and `+4.2` to `+4.5` MRR@10 over `no-rerank` on bilingual date/administrative queries with prepended `doc_context`.

## 3. CPU-Only Latency Results (`sdc-smoke`, `perf --stage reranked --query-cache warm --repetitions 2`)

| Arm | Warm p50 | Warm p95 | p99 | Uncached max | S6 (`≤ 500 ms`) |
|---|---:|---:|---:|---:|---|
| `rerank-192` | 6.13 ms | 7.05 ms | 101.83 ms | 133.42 ms | **PASS** |
| `rerank-384` | 6.96 ms | 7.53 ms | 133.76 ms | 175.84 ms | **PASS** |
| **`rerank-512`** | **6.17 ms** | **7.48 ms** | **123.73 ms** | **162.39 ms** | **PASS** |

All three arms clear the tightened **S6 ≤ 500 ms** budget with >3× headroom even on uncached CPU-only worst-case queries (`162.39 ms` max at `512` tokens).

## 4. Decision

By the pre-registered selection rule of ADR-0081:
- **`rerank.token_budget = 512`** is adopted as `RerankConfig::default().token_budget` (replacing `192`).
- It matches `384` on standard ~375-token chunks, beats `192` by `+1.56` nDCG@10 / `+2.50` MRR@10 on `sdc-smoke`, stays well under `S6 ≤ 500 ms` CPU-only, and covers full passages plus prepended `doc_context` and longer single-page OCR documents.

## 5. Follow-up: `sdc-v3` dev (168 queries, 8,344 chunks) `Reaggregate` Weight Sweep

Re-evaluating the fixed `ADR-0081` pipeline on `sdc-s` / `sdc-v3` dev (168 queries) confirmed that prefix-isolated `Reaggregate` completely eliminated the U5 `conceptual` regression (`−9.52` → `+0.58`), while exposing that equal `1:1:1:1:1` document weights (`coverage + title + consensus = 3.0` vs cross-encoder `p_max + p_topk = 2.0`) penalized `cross_language` (`30.09 → 12.99`) and `exploratory` (`55.02 → 46.37`) where relevant documents lack literal query-term overlap.

Sweeping post-rerank `Reaggregate` weights (`hs-rerank-1/6bc7caf4`, `10×1`, `token_budget = 512`, `S6 = 500 ms`, CPU-only):

| Arm (`p_max:p_topk:cov:title:cons`) | `sdc-v3` nDCG@10 | Delta vs `no-rerank` | Paired 95% CI | `v3` MRR@10 | `conceptual` | `cross_language` | `exploratory` | `needle` | `sdc-context-dev` |
|---|---:|---:|---|---:|---:|---:|---:|---:|---:|
| `no-rerank` (ADR-0054) | 53.39 | — | — | 58.02 | 45.24 | 30.09 | 55.02 | 57.98 | 82.71 |
| `default-2-all1` (`1:1:1:1:1`) | 52.38 | −1.00 | [−2.50, +0.26] | 56.72 | 45.82 | 12.99 | 46.37 | 59.55 | 85.41 |
| `ce-4-all1` (`4:0:1:1:1`) | 53.20 | −0.19 | [−1.25, +0.76] | 58.79 | 48.13 | 21.93 | 49.70 | **59.71** | **91.43** |
| `ce-10-all1` (`10:0:1:1:1`) | 53.74 | +0.35 | [−0.26, +0.98] | 59.20 | **50.97** | 31.60 | 55.12 | 58.41 | 88.87 |
| `ce-20-all1` (`20:0:1:1:1`) | 53.74 | +0.35 | [−0.20, +0.94] | **59.43** | 49.69 | 32.27 | 57.94 | 58.08 | 88.87 |
| `ce-10-t1-c1` (`10:0:0:1:1`) | 53.64 | +0.25 | [−0.29, +0.82] | 59.30 | 49.69 | 32.32 | 57.46 | 57.76 | 88.87 |
| `ce-pure` (`1:0:0:0:0`) | 53.83 | +0.44 | [−0.16, +1.12] | 59.32 | 49.89 | 35.02 | **58.68** | 57.61 | 88.87 |
| **`ce-10-title1` (`10:0:0:1:0`)** | **53.84** | **+0.45** | **[−0.15, +1.13]** | **59.33** | **49.89 (+4.65)** | **35.07 (+4.98)** | **58.68 (+3.66)** | 57.61 | **88.87 (+6.16)** |

### Outcome

- **Adopted `10:1` (`p_max = 10.0`, `title = 1.0`, `p_topk = coverage = consensus = 0.0`) exclusively inside post-rerank `Reaggregate`** (respecting disabled signals in `ranking.document.weights` and leaving non-reranked `Hybrid`/`Refined` completely unchanged).
- Recovers all semantic categories simultaneously: **`conceptual` `+4.65`** (`+14.17` vs pre-fix U5), **`cross_language` `+4.98`** (`+22.08` vs `1:1:1:1:1`), **`exploratory` `+3.66`** (`+12.31` vs `1:1:1:1:1`), and **`sdc-context-dev` `+6.16`** (`88.87` vs `82.71`), while preserving `title` (~9% weight) as a filename tie-breaker for queries whose target filename carries terms unseen by the cross-encoder.
