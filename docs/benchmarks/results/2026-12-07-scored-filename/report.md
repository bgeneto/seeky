# 2026-12-07 — Ranking: scored filename mode (`FilenameScoring::Scored`, Wave 2)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

| Field | Value |
|---|---|
| Work package / spec | Plan `2026-12-07-search-relevance-funnel-bottlenecks` steps `S4.4`, `S4.2` / `SPEC-0006-R57`, `SPEC-0010` / `ADR-0083` (Proposed) |
| Hypothesis | Replacing recency-ordered substring matching (`Substring`) with token-boundary, IDF-weighted title + `rel_path` + extension scoring (`Scored`) in `sql-filename` improves overall progressive retrieval quality with Q2 holding, stays ≤ 30 ms p95 at 100k files on T1-emulated CPU, and matches `trigram-filename` channel-only without adding an external component |
| Gate(s) | ADR-0083 Decision 5 single decision rule: (a) correctness-fix adoption rule end to end (Q2 on `sdc-v3` dev; overall point estimate ≥ 0 on tuning and confirmation sets); (b) channel p95 ≤ 30 ms at 100k files on T1-emulated CPU; (c) channel-only nDCG@10 not below `trigram-filename` with a paired 95% CI excluding 0 |
| Decision | **Adopt `FilenameScoring::Scored` as the Wave 2 winner** (default adoption lands at `S5.2` after Waves 3–4). All three ADR-0083 conditions pass: (a) `prog` improves `+1.16 [+0.31, +2.15]` on `sdc-v3` dev, `+2.25` on `sdc-smoke-v1`, `+0.13` on `sdc-context-dev`, with Q2 holding (max drop `−0.52`); (b) 100k channel p95 is **`9.82 ms`** with the pre-declared snapshot-pinned folded filename table (D11); (c) channel-only `sql-scored` ties `trigram-filename` on both `sdc-smoke` (`−3.68 [−9.81, +2.25]`) and `sdc-s` (`−1.25 [−2.76, +0.22]`) at 3.5× lower latency and 0 bytes on disk |
| Commit | Plan branch `plan/search-relevance-funnel-bottlenecks` after `62fb22a2` + exact-token extension matching in `crates/seeky-store/src/db.rs` |
| Config hash | `prog-scored`: ranking `7419de670674…`, run `e93aec9b7b7b…`; `rr512-scored`: ranking `b06652334255…`, run `236df80c5aae…`. Baseline reference: `S1.4` ([baseline report §6](../2026-12-07-relevance-funnel-baseline/report.md#6-2026-12-07--post-d10--s14-re-baseline-reference-for-b0-and-prog)) |
| Hardware tier | Quality: T2 workstation (20 logical CPUs, 64 GB), CPU-only. Latency & 100k scale: **T1-emulated** (logical CPUs 0–7, 12 GiB job memory cap, `-SkipPowerPlan`), CPU-only, **not budget-eligible** (quiet window failed due to host `node`/`node_repl` processes; 504 < 1,000 executions) |
| Held-out confirmation | Confirmation sets `sdc-smoke-v1` dev (40) and `sdc-context-dev` (48), never tuned on. **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).** |

## 1. Setup

- **Baseline:** `S1.4` (`prog` and `rr512` with `FilenameScoring::Substring`, post-D9/D10).
- **Candidate:** `FilenameScoring::Scored` (`SPEC-0006-R57`) with the pre-declared snapshot-pinned `FoldedFilenameTable` cache (`ADR-0083` Decision 5, plan Decision `D11`).
  - Reads `(f.id, f.title, f.rel_path, f.ext, f.modified, p.id)` in one pass (`files.path` is never read).
  - Folds with `bm25::fold_into` (NFC, Unicode lowercase, Latin diacritics stripped, non-Latin scripts unchanged).
  - Token-boundary matching: exact token for numeric, two-character, and mixed tokens; exact or prefix for ≥ 3-character alphabetic tokens; exact token match against `files.ext` so queries naming extensions without a dot (e.g. `em pdf`, `in xlsx`) score matching extensions.
  - Smooth IDF computed over the scanned snapshot; score combines title IDF share (weight `1.0`), `rel_path` directory IDF share (weight `0.5`), folded-stem exact bonus (`+0.25`), and trailing `.ext` match bonus (`+0.15`), normalized to `(0, 1]`, tie-broken by `modified DESC, title ASC, p.id ASC`.
- **Arms:** explicit schema-2 `ranking` objects ([`configs/`](configs/)): `prog-scored` (shipped default path, rerank off — primary endpoint) and `rr512-scored` (opt-in rerank, `10×1`, `token_budget = 512`).
- **Statistics:** paired percentile bootstrap of per-query nDCG@10 differences (10,000 resamples, seed `20261207`, 95% CI).

## 2. End-to-end quality (`Scored` vs `S1.4` `Substring`)

### 2.1 Overall (nDCG@10, weighted nDCG@10, MRR@10, Success@1 in points)

| Set | Arm | nDCG@10 (macro) | Δ vs S1.4 (95% CI) | weighted nDCG@10 | MRR@10 | Success@1 |
|---|---|---:|---|---:|---:|---:|
| `sdc-v3` dev (168) | `prog` (S1.4) | 62.77 | — | 59.12 | 69.11 | 63.69 |
| | **`prog-scored`** | **63.93** | **+1.16 [+0.31, +2.15]** | **60.23** (+1.11) | **69.57** | **64.29** |
| | `rr512` (S1.4) | 63.12 | — | 59.79 | 69.66 | 64.88 |
| | `rr512-scored` | 64.61 | +1.49 [+0.58, +2.54] | 61.27 (+1.48) | 71.63 | 67.26 |
| `sdc-smoke-v1` dev (40) | `prog` (S1.4) | 58.71 | — | — | 68.96 | 62.50 |
| | **`prog-scored`** | **60.96** | **+2.25 [−0.24, +5.96]** | — | **72.50** | **67.50** |
| | `rr512` (S1.4) | 60.02 | — | — | 70.90 | 65.00 |
| | `rr512-scored` | 61.07 | +1.05 [−1.55, +3.78] | — | 71.18 | 67.50 |
| `sdc-context-dev` (48) | `prog` (S1.4) | 82.71 | — | — | 78.54 | 64.58 |
| | **`prog-scored`** | **82.84** | **+0.13 [−2.49, +2.89]** | — | **78.78** | **66.67** |
| | `rr512` (S1.4) | 88.87 | — | — | 86.58 | 81.25 |
| | `rr512-scored` | 87.83 | −1.04 [−3.12, +0.00] | — | 85.19 | 79.17 |

### 2.2 `sdc-v3` dev by category and language slice (Q2 check: no slice drops > 2.0 nDCG@10)

| Category | n | `prog` (S1.4) | `prog-scored` | Δ `prog` (95% CI) | `rr512` (S1.4) | `rr512-scored` | Δ `rr512` |
|---|---:|---:|---:|---|---:|---:|---:|
| conceptual | 5 | 45.29 | 45.29 | +0.00 [+0.00, +0.00] | 50.00 | 50.00 | +0.00 |
| cross_language | 13 | 28.13 | 27.62 | −0.52 [−1.54, +0.00] | 31.98 | 31.86 | −0.12 |
| exact_identifier | 35 | 80.82 | 84.05 | **+3.23 [+0.75, +6.53]** | 80.82 | 84.05 | +3.23 |
| exploratory | 3 | 47.54 | 47.31 | −0.23 [−0.70, +0.00] | 52.49 | 52.68 | +0.19 |
| filename_partial | 11 | 21.56 | 21.74 | +0.18 [−3.03, +3.45] | 21.14 | 24.83 | +3.70 |
| known_item | 39 | 80.39 | 81.73 | +1.34 [−0.40, +3.78] | 80.39 | 81.73 | +1.34 |
| mixed_semantic_metadata | 18 | 2.99 | 4.97 | +1.98 [+0.00, +5.94] | 2.50 | 5.05 | +2.54 |
| needle_in_haystack | 44 | 80.81 | 80.81 | +0.00 [+0.00, +0.00] | 80.45 | 80.45 | −0.00 |

| Language slice | n | `prog` (S1.4) | `prog-scored` | Δ `prog` | `rr512` (S1.4) | `rr512-scored` | Δ `rr512` |
|---|---:|---:|---:|---:|---:|---:|---:|
| cross_lingual | 13 | 28.13 | 27.62 | −0.52 | 31.98 | 31.86 | −0.12 |
| en | 81 | 70.32 | 71.27 | +0.95 | 70.29 | 71.53 | +1.24 |
| non_latin_non_regression | 7 | 63.11 | 66.16 | **+3.04** | 63.11 | 66.16 | +3.04 |
| other | 24 | 57.49 | 57.42 | −0.07 | 57.49 | 57.42 | −0.07 |
| pt | 43 | 61.90 | 64.36 | **+2.46** | 62.19 | 65.26 | +3.07 |

**Q2 holds** across every category and language slice in both arms (worst delta is `−0.52` on `cross_language` / `cross_lingual`).

## 3. Channel-only comparison against `trigram-filename` (`filename-screen`)

Evaluated through `filename-screen` + `seeky-bench bakeoff filename --stage screen` (`seeky-eval`, depth 100):

| Corpus (dev) | Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 | p95 ms | Disk bytes | `sql-scored − trigram` (95% CI) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| `sdc-smoke` (40) | `sql-substring` | — | 9.58 | 16.08 | 71.13 | 10.00 | 0.133 | 0 | — |
| | **`sql-scored`** | — | **55.73** | **62.73** | 68.70 | 57.50 | **0.036** | **0** | **−3.68 [−9.81, +2.25] (tie)** |
| | `trigram` | — | 59.54 | 67.29 | 89.31 | 60.00 | 0.091 | 118,302 | — |
| `sdc-s` / `sdc-v3` (168) | `sql-substring` | 0.51 | 0.33 | 0.53 | 3.18 | 0.00 | 5.854 | 0 | — |
| | **`sql-scored`** | **16.59** | **15.73** | **14.35** | 35.51 | 7.14 | **0.897** | **0** | **−1.25 [−2.76, +0.22] (tie)** |
| | `trigram` | 17.70 | 16.93 | 16.85 | 42.73 | 9.52 | 3.099 | 5,017,185 | — |

On `sdc-smoke`, `sql-scored` matches `trigram` on `filename_partial` (`100.00` vs `100.00`), `known_item` (`100.00` vs `100.00`), and `mixed_semantic_metadata` (`82.62` vs `82.62`). On `sdc-s` (`sdc-v3`), `sql-scored` lifts `filename_partial` from `0.17 → 71.18` (vs `trigram` `73.02`), `known_item` from `0.08 → 36.13` (vs `37.14`), and beats `trigram` on `mixed_semantic_metadata` (`25.73` vs `23.92`).

## 4. Latency and 100k scale (T1-emulated, CPU-only, `-SkipPowerPlan`, not budget-eligible)

| Benchmark | Variant | p50 | p95 | p99 | Budget (S1 ≤ 30 ms) |
|---|---|---:|---:|---:|---|
| Synthetic 10k channel (`filename-screen`, depth 40, 504 q) | `sql-substring` | 5.92 ms | 7.09 ms | 8.30 ms | — |
| | `sql-scored` (uncached SQL scan) | 4.90 ms | 6.05 ms | 6.51 ms | — |
| | **`sql-scored` (folded table cache, D11)** | **0.60 ms** | **0.87 ms** | **0.95 ms** | pass |
| Synthetic 100k channel (`filename-screen`, depth 40, 504 q) | `sql-substring` | 82.43 ms | 90.43 ms | 92.61 ms | — |
| | `sql-scored` (uncached SQL scan) | 50.75 ms | 60.92 ms | 64.91 ms | miss (> 30 ms, triggered D11) |
| | **`sql-scored` (folded table cache, D11)** | **6.56 ms** | **9.82 ms** | **10.91 ms** | **pass (>3× headroom)** |
| End-to-end `sdc-s` cold (`seeky-bench perf`, 504 q) | Instant (S1) `prog-scored` | 2.61 ms | **8.45 ms** | 10.59 ms | pass (filename p95 `1.09 ms`; S1.4 was `10.99 ms`) |
| | Hybrid (S2) `prog-scored` | 30.47 ms | **69.56 ms** | 95.32 ms | pass (S2 ≤ 120 ms; S1.4 was `144.10 ms`) |

## 5. Analysis: why end-to-end `filename_partial` stays below 60 despite channel-only 71.18

In the filename channel alone on `sdc-s`, `sql-scored` lifts `filename_partial` from `0.17` to **`71.18`** (and `0.00 → 100.00` on `sdc-smoke`), ranking the target file at #1. End-to-end in `prog-scored`, however, `filename_partial` moved only `21.56 → 21.74` (`+0.18 [−3.03, +3.45]`; `21.14 → 24.83`, `+3.70` in `rr512-scored`), missing the plan's aspirational ≥ 60 note.

Root cause: `filename_partial` queries in `sdc-s` name specific byte/text copies (e.g. `Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf`) whose distinguishing tokens (`cópia idêntica 31`) appear only in the filename, not in the document body, while dozens of other copies share the body text. Under `Navigational` RRF weights (`filename 1.0, lexical 1.0, dense 1.0`), a copy matching both lexical #1 and dense #1 (`2/61`) outranks the exact filename match (`1/61`), and non-reranked Hybrid emissions order by `best.score` (ignoring `document.score` and its `title` signal). Steps `S4.5` (absolute `title` signal) and `S3.4` (ordering non-reranked emissions by `document.score`) test surfacing the `title` signal directly.

## 6. Decision and follow-ups

- **Decision (D12): adopt `FilenameScoring::Scored` as the Wave 2 winner** (switched on as default at `S5.2`). All three pre-registered ADR-0083 Decision 5 conditions pass:
  - (a) End-to-end `prog`: `+1.16 [+0.31, +2.15]` on `sdc-v3` dev, `+2.25` on `sdc-smoke-v1`, `+0.13` on `sdc-context-dev`, Q2 holds;
  - (b) 100k channel T1-emulated p95 `9.82 ms` ≤ 30 ms (`sdc-s` Instant p95 `8.45 ms`);
  - (c) Channel-only `sql-scored` statistically ties `trigram-filename` on both `sdc-smoke` and `sdc-s` with 0 external disk bytes and 3.5× lower latency.
- **No escalation to `trigram-filename`** is needed.
- **Next:** `S4.5` (optional arm: absolute `title` signal), then Wave 3 (`S2.x`) on top of `Scored`.

## 7. Optional arm S4.5 — absolute `title` signal (not adopted, D13)

`DocumentConfig::absolute_title_signal` (default `false`, `baseline_config` pinned `false`) replaces min-max normalization of `title` over surfaced documents with the clamped normalized filename score `(0, 1]` directly. Measured on top of `prog-scored` and `rr512-scored` (decided on `dev` only; no held-out `test` confirmation, ADR-0047):

| Set | Arm | Macro nDCG@10 vs `S4.2` | Paired 95% CI | Weighted nDCG@10 | MRR@10 | Changed queries |
|---|---|---:|---|---:|---:|---:|
| `sdc-v3` dev (168) | **`prog-scored-abstitle` (primary)** | `63.93 → 63.93` | `+0.00 [+0.00, +0.00]` | `60.23 → 60.23` (`+0.00`) | `69.57 → 69.57` | `0 / 168` |
| | `rr512-scored-abstitle` (opt-in) | `64.61 → 64.59` | `−0.03 [−0.10, +0.02]` | `61.27 → 61.25` (`−0.01`) | `71.63 → 71.62` | `4 / 168` |
| `sdc-smoke-v1` dev (40) | **`prog-scored-abstitle`** | `60.96 → 60.96` | `+0.00 [+0.00, +0.00]` | — | `72.50 → 72.50` | `0 / 40` |
| | `rr512-scored-abstitle` | `61.07 → 60.91` | `−0.16 [−0.67, +0.43]` | — | `71.18 → 72.43` | `6 / 40` |
| `sdc-context-dev` (48) | **`prog-scored-abstitle`** | `82.84 → 82.84` | `+0.00 [+0.00, +0.00]` | — | `78.78 → 78.78` | `0 / 48` |
| | `rr512-scored-abstitle` | `87.83 → 88.10` | `+0.27 [+0.00, +0.82]` | — | `85.19 → 85.54` | `1 / 48` |

**Decision (D13): do not adopt.** Under the ADR-0083 tuning-lever rule, adoption requires a `prog` CI lower bound > 0 on `sdc-v3` dev and point estimate ≥ 0 on both confirmation sets. Because non-reranked Hybrid emissions order by `best.score` (and no dedupe canonical tie flipped), `prog-scored-abstitle` is an exact no-op (`0` changed queries across all three sets), and `rr512-scored-abstitle` is a slight negative tie (`−0.03 [−0.10, +0.02]` on `sdc-v3`, `−0.16` on `sdc-smoke-v1`). `DocumentConfig::absolute_title_signal` remains `false` by default and SPEC-0010-R25 is unchanged.

## 8. Reproduction

- Configs: [`configs/`](configs/). Raw `seeky-bench` and `filename-screen` JSON/summary outputs: [`raw-results/`](raw-results/).
- Indexes and full output directories stayed in local scratch and are not committed.
