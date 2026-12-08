# 2026-12-07 — Ranking: relevance-funnel baseline (v1 path, progressive default, opt-in rerank)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

| Field | Value |
|---|---|
| Work package / spec | Plan `2026-12-07-search-relevance-funnel-bottlenecks` step S1.3 / SPEC-0010, SPEC-0006 / ADR-0083 (Proposed) |
| Hypothesis | None: a baseline. It fixes the numbers every ADR-0083 arm is compared against |
| Gate(s) | Reported, not decided: Q2 inputs per category, language slice, and query class; S1/S2 (T1-emulated); S6 (not measurable, §3.3) |
| Decision | No adoption. The progressive no-rerank arm (`prog`) is the primary baseline for ADR-0083 |
| Commit | Code at `10a2d20` (`main`). Runs were made from plan-branch commits `7fcbee3`…`9429f7d`, which change only docs; the run records name them |
| Config hash | `prog`: ranking `3e59bd15…` (the `RankingConfig::default()` document), run `b2f4e141…`; `rr512`: ranking `5c5fd311…`, run `41c888c9…`; `v1`: run `ee952d36…` (§3.1 explains why its record names the default ranking hash) |
| Hardware tier | Quality: T2 workstation (20 logical CPUs, 64 GB), CPU-only. Latency: **T1-emulated** (logical CPUs 0–7, 12 GiB job memory cap), CPU-only, **not budget-eligible** (quiet window not verified; undersampled) |
| Held-out confirmation | None. Decided on `dev` only; no held-out `test` confirmation (ADR-0047) |

## 1. Setup

- **Datasets:**
  - `sdc-s` with judgment set `sdc-v3` `dev`: 168 default-configuration queries plus the `code_search` queries, which the default configuration skips. The index holds **8,950 documents and 9,397 passages**.
  - `sdc-smoke` / `sdc-smoke-v1` `dev`: 40 queries; 174 documents and 189 passages.
  - `sdc-context-dev` / `sdc-context-dev-v1`: 48 queries; 72 documents and 76 passages.
  - `seeky-bench eval --corpus sdc-s` resolves to `sdc-v1` unless `--judgment-set sdc-v3` is passed; every run here passes it.
- **Not run:** mMARCO pt-en and en-pt `dev`. Their corpora are 8.8 million documents (`bench/datasets/mmarco-pt-en/manifest.json`), which is not runnable on the reference workstation. Per ADR-0083 Decision 4 they are not confirmation sets for this plan.
- **Models:** embedder `bekko-embedding-v1-a8m@c721113d`; reranker `hs-rerank-1@6bc7caf4`; ONNX Runtime 1.32.0; CPU provider.
- **Arms** (configs in [`configs/`](configs/)). Each arm has its own index, because the index sidecar's config hash covers the ranking document.
  - **`v1`** ([`no-rerank.json`](configs/no-rerank.json)): no `ranking` object, so `seeky-bench eval` uses the frozen v1 `search_with` → `baseline_config` path (equal-weight RRF, no document layer). This is the path the SPEC-0002 goldens pin.
  - **`prog`** ([`prog-norr.json`](configs/prog-norr.json) + [`prog-norr.ranking.json`](configs/prog-norr.ranking.json)): an explicit ranking equal to `RankingConfig::default()` (byte-equal to the default the engine snapshot reports), run as a drained progressive session. This is what the desktop app ships: reranking off.
  - **`rr512`** ([`rerank-512.json`](configs/rerank-512.json)): `prog` with `rerank.enabled = true` (`10×1`, `token_budget` 512, `max_pairs` 10). This is the opt-in rerank.
- **Commands** (`<data>`, `<out>`, and `<configs>` are local scratch directories):

  ```text
  seeky-bench index --corpus <c> --data-dir <data>/<c>-<arm> --config <configs>/<arm>.json --output <out>/index-<c>-<arm>
  seeky-bench eval  --corpus sdc-s --split dev --judgment-set sdc-v3 --config <configs>/<arm>.json --data-dir <data>/sdc-s-<arm> --output <out>/eval-sdc-v3-<arm>
  seeky-bench eval  --corpus sdc-smoke|sdc-context-dev --split dev --config <configs>/<arm>.json --data-dir <data>/<c>-<arm> --output <out>/eval-<c>-<arm>
  # T1-emulated: tools/seeky-bench/scripts/run-t1-emulated.ps1 with -SkipPowerPlan, plus --query-cache cold|warm passed through
  seeky-bench perf  --corpus sdc-s --config <configs>/<arm>.json --data-dir <data>/sdc-s-<arm> --suite search --stage instant|hybrid|reranked \
                    --query-cache cold|warm --repetitions 3 --queries-file bench/qrels/sdc/sdc-v3/queries.dev.jsonl \
                    --tier T1-emulated --cpus 0-7 --memory-limit 12884901888
  ```

- **Query class:** each query is classified by the real analyzer (`seeky_search::analyze`, default `QueryConfig`), with the index's extension set, which the `<name> <ext>` known-item rule reads. The tool is `cargo run -p seeky-search --example query-classes -- --extensions <files.ext set>`, and the output is [`raw-results/query-classes-*.tsv`](raw-results/).
- **Statistics:** paired percentile bootstrap of the per-query nDCG@10 difference: 10,000 resamples, seed `20261207`, 95% interval. `seeky-bench compare` refuses runs with different config hashes (it is built for repeat runs of one config), so the same statistic was computed from the per-query values in `raw-results/`.

## 2. Results

### 2.1 Overall (nDCG@10, MRR@10, Recall@100, Success@1 in points)

| Set | Arm | nDCG@10 (macro) | weighted nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---|---:|---:|---:|---:|---:|
| `sdc-v3` dev (168) | `v1` | 51.64 | 47.27 | 56.64 | 72.87 | 50.60 |
| | **`prog`** | **62.77** | **59.12** | **69.11** | 73.41 | 63.69 |
| | `rr512` | 63.12 | 59.79 | 69.66 | 74.35 | 64.88 |
| `sdc-smoke-v1` dev (40) | `v1` | 57.09 | — | 59.25 | 84.71 | 47.50 |
| | **`prog`** | **59.62** | — | **70.21** | 79.24 | 65.00 |
| | `rr512` | 59.92 | — | 69.81 | 78.68 | 65.00 |
| `sdc-context-dev` (48) | `v1` | 59.02 | — | 53.14 | 100.00 | 41.67 |
| | **`prog`** | **82.71** | — | **78.54** | 100.00 | 64.58 |
| | `rr512` | 88.87 | — | 86.58 | 100.00 | 81.25 |

The weighted primary is reported by `seeky-bench` only for `sdc-v3`; for the two smaller sets, macro nDCG@10 is the overall figure.

### 2.2 Paired differences against `prog` (nDCG@10, points, 95% bootstrap CI)

| Set | `rr512` − `prog` | `v1` − `prog` |
|---|---|---|
| `sdc-v3` dev | +0.35 [−0.41, +1.19] (tie) | −11.13 [−14.98, −7.68] |
| `sdc-smoke-v1` dev | +0.30 [−4.87, +5.03] (tie) | −2.53 [−8.99, +4.11] (tie) |
| `sdc-context-dev` | +6.16 [+0.23, +12.06] | −23.69 [−34.19, −13.55] |

### 2.3 `sdc-v3` dev by category, language slice, and query class (nDCG@10)

| Category | n | `v1` | `prog` | `rr512` |
|---|---:|---:|---:|---:|
| conceptual | 5 | 37.53 | 45.29 | 50.00 |
| cross_language | 13 | 13.16 | 28.13 | 31.98 |
| exact_identifier | 35 | 52.96 | 80.82 | 80.82 |
| exploratory | 3 | 35.75 | 47.54 | 52.49 |
| filename_partial | 11 | 20.66 | 21.56 | 21.14 |
| known_item | 39 | 64.73 | 80.39 | 80.39 |
| mixed_semantic_metadata | 18 | 2.78 | 2.99 | 2.50 |
| needle_in_haystack | 44 | 80.75 | 80.81 | 80.45 |

| Language slice | n | `v1` | `prog` | `rr512` |
|---|---:|---:|---:|---:|
| cross_lingual | 13 | 13.16 | 28.13 | 31.98 |
| en | 81 | 59.79 | 70.32 | 70.29 |
| non_latin_non_regression | 7 | 54.51 | 63.11 | 63.11 |
| other | 24 | 51.13 | 57.49 | 57.49 |
| pt | 43 | 47.73 | 61.90 | 62.19 |

| Query class | n | `v1` | `prog` | `rr512` |
|---|---:|---:|---:|---:|
| conceptual | 33 | 48.98 | 55.47 | 57.67 |
| identifier | 105 | 64.58 | 80.23 | 80.23 |
| mixed | 1 | 0.00 | 0.00 | 0.00 |
| navigational | 29 | 9.56 | 10.03 | 9.57 |

Query classes of the confirmation sets: `sdc-smoke-v1` has identifier 5, conceptual 27, navigational 8; `sdc-context-dev` has conceptual 47, identifier 1. Neither has a `Mixed` query. Category tables for both sets are in `raw-results/`; with n = 5 per category in `sdc-smoke-v1`, those deltas are reported, never gated (ADR-0083).

### 2.4 Latency (T1-emulated, CPU-only, query cache cold, `sdc-s`, 168 queries × 3 repetitions)

| Stage | Arm | p50 | p95 | p99 | Budget (T1, `sdc-m`) | Eligible |
|---|---|---:|---:|---:|---|---|
| Instant (S1) | default ranking | 20.60 ms | **30.65 ms** | 32.46 ms | ≤ 30 ms | no: quiet window not verified; 504 executions < 1,000 |
| Hybrid (S2) | default ranking | 58.63 ms | **157.40 ms** | 177.89 ms | ≤ 120 ms | no: same reasons |
| Reranked (S6) | `rr512` | — | — | — | ≤ 500 ms | **not measured**: 504 of 504 executions never received a Reranked emission (§3.3) |

`perf` always runs progressive sessions with the engine's ranking configuration, so the Instant and Hybrid rows measure the default ranking.

The quiet-window check found `node` processes, which belong to the agent host this run was driven from; they could not be stopped from inside the run. These figures are indicative only. A budget-eligible run needs a quiet machine and ≥ 1,000 executions; it goes to the maintainer queue with Open question 1 of the plan.

## 3. Analysis

### 3.1 The no-ranking `eval` config measures the v1 path, not the shipped default

A `seeky-bench` config without a `ranking` object evaluates through `search_with`, the frozen v1 path (`tools/seeky-bench/src/engine.rs`, `search_for_eval`). Its run record still names the default ranking hash (`3e59bd15…`), because the engine snapshot reports `RankingConfig::default()`. On `sdc-v3`, that v1 arm is 11.13 points below the shipped progressive default. Every ADR-0083 arm therefore carries an explicit `ranking` object. The plan's earlier provisional figures (`10a2d20` commit message; the [token-budget report](../2026-12-07-rerank-reagg-token-budget/report.md) §5: `no-rerank` 53.39) came from an index with 8,344 passages, against 9,397 here. They are not comparable with this baseline and are superseded by it.

### 3.2 Where the bottlenecks stand on the shipped default (`prog`)

- **`filename_partial` is the weakest non-metadata category** (21.56) and the rerank does not help it (21.14). This is consistent with the filename channel's substring, ASCII-fold, absolute-path, and recency-order behavior (ADR-0083 Context).
- **`cross_language` is 28.13** in the default path (31.98 with rerank).
- **`exact_identifier` is 80.82 and `known_item` 80.39.** Both are Identifier-heavy, and the rerank never touches them (identical in `prog` and `rr512`), as the Identifier class budget requires.
- **`navigational` (29 queries) is 10.03.** The class is exactly `filename_partial` (11) plus `mixed_semantic_metadata` (18). The other categories split as follows: `exact_identifier` and `known_item` are all identifier; `needle_in_haystack` is 31 identifier and 13 conceptual; `cross_language` is 12 conceptual and 1 mixed; `conceptual` and `exploratory` are conceptual.
- **`mixed_semantic_metadata` (18 queries) is about 3** in every arm. These queries need metadata (dates, folders) that no arm here models. They are outside this plan; they are reported so that no Q2 reading mistakes them for a regression.

### 3.3 Finding: the rerank cost estimate can switch reranking off for the rest of the process

`perf --stage reranked` received no Reranked emission in any of its 504 cold or 504 warm executions under T1-emulated pinning. An unpinned 20-query probe received 2.

The mechanism is in `crates/seeky-search/src/rerank.rs` (the floor check before inference) and in `RerankCostEstimate` (`crates/seeky-engine/src/engine.rs`):
- the rolling per-pair cost is recorded only after a pass that ran inference;
- a pass whose predicted floor cost (`per_pair_ms × min(pairs, 10)`) exceeds the S6 remainder returns `SkipReason::Budget` before inference, so it never records a new sample.

One slow pass (a cold model, contended or few cores) can therefore raise the estimate above the budget, and every later query in the process then skips reranking, with nothing to lower the estimate again.

`eval` reranked under the same pinning (`raw-results/eval-sdc-v3-rr512-pinned.json`): 18 of the 63 rerank-eligible `sdc-v3` queries changed against the unpinned run, and overall nDCG@10 fell from 63.12 to 62.77, which equals `prog`. So on 8 CPUs the opt-in rerank's measured gain disappears.

Consequences for this plan:
- S6 cannot be measured until the estimator is fixed, so `S3.2` (rerank depth) is blocked on that fix.
- The `rr512` quality figures above are T2 (20-CPU) figures.

The fix is a separate change: a bug with its own regression test, outside this plan's affected files.

### 3.4 Threats to validity

- Latency is not budget-eligible (§2.4).
- Quality runs used 20 CPUs. The rerank budget makes `rr512` hardware-dependent (§3.3); `v1` and `prog` do not depend on it.
- The confirmation sets are small (40 and 48 queries); their CIs are wide.

## 4. Decision and follow-ups

- **No adoption.** `prog` (the shipped default) is the primary baseline for every ADR-0083 arm, and `rr512` is the opt-in rerank baseline.
- **Follow-up 1:** fix the rerank cost estimate so that a budget skip cannot lock reranking off; for example, re-probe after N skips, or decay the estimate. It needs a regression test with a fake clock. `S3.2` waits for it.
- **Follow-up 2:** run a budget-eligible T1-emulated (or physical T1) latency pass on a quiet machine (maintainer queue).
- **Plan inputs updated:** the Context baseline, the class table (`sdc-smoke-v1`: identifier 5, conceptual 27, navigational 8), and the rule that every arm carries an explicit `ranking` object.

## 5. Reproduction

- Raw per-query results, perf results, query classes: [`raw-results/`](raw-results/). Configs: [`configs/`](configs/).
- Indexes and full output directories (checksums, snapshots, TREC runs) stayed in local scratch and are not committed. Rebuild them with the commands in §1, at about 2 minutes per `sdc-s` index on the T2 workstation.

---

## 6. 2026-12-07 — Post-D10 / S1.4 Re-baseline (reference for B0 and `prog`)

Re-measured at plan step `S1.4` after direct fixes landed on `main` and were merged into `plan/search-relevance-funnel-bottlenecks`:

- `d466b205`: re-probe rerank cost estimate after budget skips so a slow pass cannot permanently disable reranking (D9).
- `99353f1e` + `8d59c987`: fold all filename matches in Rust via `bm25::fold_into` and sort only matching rows (D10, SPEC-0006 v0.14 R45).
- `6b53d3f3`: per-directory/prefix flat-vector snapshot cache invalidation.

**Commit:** code at `main` `6b53d3f3` (run from plan branch `85cb5a01`). Same configs ([`configs/`](configs/)), same `sdc-s` / `sdc-smoke` / `sdc-context-dev` indexes (query-time changes only), same T1-emulated pinning (`-SkipPowerPlan`, logical CPUs 0–7, 12 GiB cap; **not budget-eligible**: quiet window failed due to unrelated `node`/`node_repl` host processes and 504 < 1,000 executions), and same paired bootstrap settings (10,000 resamples, seed `20261207`, 95% CI). Decided on `dev` only; no held-out `test` confirmation (ADR-0047).

**Reference rule:** The `S1.4` figures below supersede `S1.3` as the B0 (`v1`) and `prog` baseline for every Wave 2–5 gate in ADR-0083. The `S1.3` tables in §§1–4 remain above for history.

### 6.1 Overall (S1.4; nDCG@10, MRR@10, Recall@100, Success@1 in points)

| Set | Arm | nDCG@10 (macro) | weighted nDCG@10 | MRR@10 | Recall@100 | Success@1 | Δ vs S1.3 (95% CI) |
|---|---|---:|---:|---:|---:|---:|---|
| `sdc-v3` dev (168) | `v1` (B0) | 51.80 | 47.49 | 56.64 | 72.79 | 50.60 | +0.16 [+0.00, +0.49] (1 query) |
| | **`prog`** | **62.77** | **59.12** | **69.11** | 73.41 | 63.69 | 0.00 [0.00, 0.00] (0 queries) |
| | `rr512` | 63.12 | 59.79 | 69.66 | 74.35 | 64.88 | 0.00 [0.00, 0.00] (0 queries) |
| `sdc-smoke-v1` dev (40) | `v1` (B0) | 56.17 | — | 58.00 | 84.96 | 45.00 | −0.92 [−2.77, +0.00] (1 query) |
| | **`prog`** | **58.71** | — | **68.96** | 79.24 | 62.50 | −0.91 [−2.77, +0.04] (2 queries) |
| | `rr512` | 60.02 | — | 70.90 | 78.99 | 65.00 | +0.10 [−2.71, +2.86] (6 queries) |
| `sdc-context-dev` (48) | `v1` (B0) | 59.02 | — | 53.14 | 100.00 | 41.67 | 0.00 [0.00, 0.00] (0 queries) |
| | **`prog`** | **82.71** | — | **78.54** | 100.00 | 64.58 | 0.00 [0.00, 0.00] (0 queries) |
| | `rr512` | 88.87 | — | 86.58 | 100.00 | 81.25 | 0.00 [0.00, 0.00] (0 queries) |

### 6.2 Paired differences against `prog` (S1.4; nDCG@10, points, 95% bootstrap CI)

| Set | `rr512` − `prog` | `v1` − `prog` |
|---|---|---|
| `sdc-v3` dev | +0.35 [−0.41, +1.19] (tie) | −10.97 [−14.77, −7.46] |
| `sdc-smoke-v1` dev | +1.31 [−1.18, +4.38] (tie) | −2.55 [−9.14, +4.31] (tie) |
| `sdc-context-dev` | +6.16 [+0.06, +12.02] | −23.69 [−33.96, −13.71] |

### 6.3 `sdc-v3` dev by category, language slice, and query class (S1.4; nDCG@10)

| Category | n | `v1` | `prog` | `rr512` |
|---|---:|---:|---:|---:|
| conceptual | 5 | 42.98 | 45.29 | 50.00 |
| cross_language | 13 | 13.16 | 28.13 | 31.98 |
| exact_identifier | 35 | 52.96 | 80.82 | 80.82 |
| exploratory | 3 | 35.75 | 47.54 | 52.49 |
| filename_partial | 11 | 20.66 | 21.56 | 21.14 |
| known_item | 39 | 64.73 | 80.39 | 80.39 |
| mixed_semantic_metadata | 18 | 2.78 | 2.99 | 2.50 |
| needle_in_haystack | 44 | 80.75 | 80.81 | 80.45 |

| Language slice | n | `v1` | `prog` | `rr512` |
|---|---:|---:|---:|---:|
| cross_lingual | 13 | 13.16 | 28.13 | 31.98 |
| en | 81 | 59.79 | 70.32 | 70.29 |
| non_latin_non_regression | 7 | 54.51 | 63.11 | 63.11 |
| other | 24 | 51.13 | 57.49 | 57.49 |
| pt | 43 | 48.36 | 61.90 | 62.19 |

| Query class | n | `v1` | `prog` | `rr512` |
|---|---:|---:|---:|---:|
| conceptual | 33 | 49.80 | 55.47 | 57.67 |
| identifier | 105 | 64.58 | 80.23 | 80.23 |
| mixed | 1 | 0.00 | 0.00 | 0.00 |
| navigational | 29 | 9.56 | 10.03 | 9.57 |

### 6.4 Latency (S1.4; T1-emulated, CPU-only, `sdc-s`, 168 queries × 3 repetitions)

| Stage | Arm / cache | Emitted | p50 | p95 | p99 | Filename p95 | Budget (T1, `sdc-m`) | Eligible |
|---|---|---:|---:|---:|---:|---:|---|---|
| Instant (S1) | default / cold | 504 | 8.99 ms | **10.99 ms** | 12.39 ms | 8.05 ms | ≤ 30 ms | no: quiet window not verified (`node`, `node_repl`); 504 < 1,000 |
| Hybrid (S2) | default / cold | 504 | 69.78 ms | **144.10 ms** | 164.53 ms | 38.59 ms | ≤ 120 ms | no: same reasons |
| Reranked (S6) | `rr512` / cold | 21 | 534.94 ms | **839.37 ms** | 1135.83 ms | 48.67 ms | ≤ 500 ms | no: quiet window; 483/504 skipped (315 ineligible + 168 budget-skipped); n = 21 |
| Reranked (S6) | `rr512` / warm | 21 | 339.64 ms | **510.99 ms** | 544.42 ms | 8.40 ms | ≤ 500 ms (cold) | no: same reasons (warm cache, indicative only) |

### 6.5 S1.4 observations

- **Rust filename folding and sort-matches-only cut Instant p95 nearly 3×** (from `30.65 ms` to `10.99 ms`; filename stage p95 dropped from `27.62 ms` to `8.05 ms`).
- **Why `filename_partial` on `sdc-v3` did not move under `Substring`:** folding brings accented names into the candidate pool, but `Substring` still sorts by `modified DESC` and truncates at 40 files, so newer partial matches continue to crowd out the target filename. On `sdc-smoke-v1`, folding changed one `filename_partial` query (`q-sdc-smoke-v1-000030`, `100.00 → 63.09` in `v1`/`prog`) for the same recency-crowding reason, and moved one Portuguese `conceptual` query in `v1` on `sdc-v3` (`q-sdc-v1-000938`, `49.78 → 77.02`).
- **Rerank re-probe (`d466b205`) unblocks S6 measurement, but T1-emulated budget skips remain high:** `perf-reranked-cold-rr512` now emits 21 Reranked results (vs 0 in S1.3) out of 189 rerank-eligible executions (63 eligible queries × 3 repetitions), with 11 inference samples (rerank stage p50 `392.00 ms`, p95 `492.50 ms`). Under T1-emulated pinning, `eval` of `rr512` on `sdc-v3` scores `62.85` macro / `59.18` weighted (18 queries differ from unpinned `63.12`, Δ `−0.27 [−1.14, +0.56]`).
- **Raw artifacts:** [`raw-results/s14/`](raw-results/s14/).
