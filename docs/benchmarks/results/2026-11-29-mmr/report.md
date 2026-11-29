# 2026-11-29 — search: MMR diversity and final per-document limits (WP-4.9)

| Field | Value |
|---|---|
| Work package / spec | WP-4.9 / [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) v0.2 (R51-R54, §5.6) |
| Hypothesis | MMR diversity with a relevance floor and a per-document passage limit removes near-duplicate documents from the top 10 without paying more than Q7's 1.0 nDCG@10 point, while raising distinct relevant@10 |
| Gate(s) | **Q7** (diversity costs ≤ 1.0 nDCG@10 while improving distinct relevant@10), assessed on the **dev** exploratory slice because the task forbids touching the `test` split. Q1/Q2/Q4/Q6 are not measured here; the per-category nDCG@10 table is descriptive only |
| Decision | **Mechanism implemented; Q7 not confirmed on dev.** The initial arm (λ = 0.8, `min_rel_ratio` = 0.25) cuts `DuplicateRate@10` significantly (0.2825 → 0.1956, CI excludes 0) and leaves full-dev nDCG inside the CI (+0.0142, CI −0.0034…+0.0361), but its exploratory nDCG cost is 1.56 points, above Q7's 1.0. Removing the relevance floor (`min_rel_ratio` = 0.0) brings the cost to 0.87 points and moves distinct relevant@10 by +0.2 (CI 0.0…0.6, **inside the CI**), so the "improving" half of Q7 is directional only at five exploratory queries. **No default changes:** §4.2 initial values stay, the as-built `baseline_config` keeps `diversity.enabled = false`, and the deployed path therefore ships unchanged. Re-run on `sdc-test`/`sdc-m` in WP-4.12 with the floor-0 candidate |
| Commit | the WP-4.9 code commit, plus this report and its raw runs |
| Config hash | `7a461a3465d0bacd62d4d761d535e2a802947afddb7433abee3033640ca019a0` (`RankingConfig::default()`; **unchanged** from WP-4.1…4.8 — no knob, default, or shape moved) |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro). No latency, throughput, or memory entry is a budget claim |

## 1. Setup

- **Corpus and split:** `sdc-smoke`, **`dev` only**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`; judgment
  set `sdc-smoke-v1`, hash
  `524300c7b5378ae2e8d96bdf9e06b131da99a285a00952a993327049c0e74c10`. The
  `test` split does not exist for `sdc-smoke` and nothing here is tuned on it.
- **Queries:** the 40 `default`-configuration dev queries (the 5
  `code_search` queries belong to the `code_enabled` set and are excluded by
  the harness's `EvaluationConfiguration::Default`), of which **5 are
  `exploratory`** and carry the subtopic labels Q7 needs. The harness filters
  source-code documents the same way, leaving **180 documents / 2,172
  passages**.
- **Fixed retrieval fixture:** every passage is scored with a deterministic
  BM25 (`k1 = 1.2`, `b = 0.75`) over the folded tokens the real
  `seeky_search::analyze` produces, capped at 200 candidates. This is **not**
  the product's FTS5 backend. The point is that both arms consume the same
  candidate list, so the only variable is `seeky_search::diversify` — the same
  stage code the pipeline calls.
- **Document groups:** candidates are grouped per document with the stage's
  input shape (score descending with the R8 tie-break, document score = best
  passage score, 8 passages per document before the diversity limit). The
  harness then calls the real `diversify` with `depth = 10`, no document
  vectors, and the query's analyzed content terms and phrases as aspects. The
  final hit list is re-sorted score-first (SPEC-0010-R8); diversity decides
  **which** documents reach it, not the frozen score order.
- **Similarity:** `sdc-smoke` has no embeddings, so the `jaccard_shingles`
  fallback is the measured path. The vector path (mean of the document's
  passage vectors) is covered by the stage's unit tests
  (`mmr_uses_vector_similarity_when_available`) but cannot be measured on this
  corpus.
- **Systems:**

  | system | diversity | λ | `min_rel_ratio` | fallback | passages/doc |
  |---|---|---:|---:|---|---:|
  | `mmr-off` | off | — | — | — | — |
  | `mmr-l050` | on | 0.5 | 0.25 | `jaccard_shingles` | 3 |
  | `mmr-l060` | on | 0.6 | 0.25 | `jaccard_shingles` | 3 |
  | `mmr-l080` | on | 0.8 | 0.25 | `jaccard_shingles` | 3 |
  | `mmr-l080-floor0` | on | 0.8 | 0.0 | `jaccard_shingles` | 3 |
  | `mmr-l090` | on | 0.9 | 0.25 | `jaccard_shingles` | 3 |
  | `mmr-l100` | on | 1.0 | 0.25 | `jaccard_shingles` | 3 |
  | `mmr-none` | on | 0.8 | 0.25 | `none` | 3 |
  | `mmr-l080-p1` | on | 0.8 | 0.25 | `jaccard_shingles` | 1 |

- **Metrics:** the real `seeky_eval::evaluate` with nDCG@10, MRR@10, Recall@10,
  Success@1, DuplicateRate@10, CollapsibleDuplicateRate@10, FamilyRecall@10,
  DistinctRelevant@10 and SubtopicRecall@10 (SPEC-0003 §4.4), and the real
  `seeky_eval::compare_many` paired randomization/bootstrap against
  `mmr-off` with Holm adjustment. The exploratory slice is additionally
  bootstrapped per metric (10,000 resamples, fixed LCG seed
  `0x5eed12349abcdef0`). "Relevant documents@10" is a descriptive count of
  judged (`grade > 0`) documents in the top 10; it is **not** the SPEC-0003
  subtopic metric and is reported beside it because Q7's plain-language
  wording can be read both ways.
- **Command** (from the workspace root, Windows PowerShell; the harness is a
  scratch crate in `%TEMP%`, so no dependency enters `seeky-search`):

  ```powershell
  pwsh -File docs/benchmarks/results/2026-11-29-mmr/run.ps1
  ```

  Raw runs: `raw/*.trec`, `raw/metrics.txt`, `raw/paired.txt`,
  `raw/exploratory.txt`, `raw/relevant.txt`, `raw/categories.txt`,
  `raw/setup.txt`, `raw/inputs.sha256`. No number in this report is
  hand-edited; every table is copied from those files.

## 2. Results — all 40 dev queries

| system | nDCG@10 | MRR@10 | Recall@10 | Success@1 | Duplicate@10 | Collapsible@10 | FamilyRecall@10 | DistinctRelevant@10 | SubtopicRecall@10 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| mmr-off | 0.4658 | 0.4913 | 0.5079 | 0.4500 | 0.2825 | 0.1250 | 0.5252 | 2.4000 | 0.8500 |
| mmr-l060 | 0.4579 | 0.5034 | 0.4978 | 0.4500 | 0.1531 | 0.0824 | 0.5390 | 2.4000 | 0.8500 |
| mmr-l080 | 0.4799 | 0.4998 | 0.5432 | 0.4500 | 0.1956 | 0.0999 | 0.5765 | 2.4000 | 0.8500 |
| mmr-l080-floor0 | 0.4808 | 0.4998 | 0.5491 | 0.4500 | 0.1425 | 0.0700 | 0.5907 | 2.6000 | 0.9000 |
| mmr-l090 | 0.4766 | 0.4962 | 0.5380 | 0.4500 | 0.2181 | 0.1049 | 0.5640 | 2.4000 | 0.8500 |
| mmr-l100 | 0.4649 | 0.4913 | 0.5048 | 0.4500 | 0.2981 | 0.1449 | 0.5202 | 2.4000 | 0.8500 |
| mmr-none | 0.4649 | 0.4913 | 0.5048 | 0.4500 | 0.2981 | 0.1449 | 0.5202 | 2.4000 | 0.8500 |
| mmr-l080-p1 | 0.4799 | 0.4998 | 0.5432 | 0.4500 | 0.1956 | 0.0999 | 0.5765 | 2.4000 | 0.8500 |
| mmr-l050 | 0.4654 | 0.5070 | 0.5228 | 0.4500 | 0.1356 | 0.0724 | 0.5665 | 2.4000 | 0.8500 |

Paired against `mmr-off` (candidate − baseline, 95 % CI, Holm-adjusted p):

| system | metric | delta | ci95_low | ci95_high | p | holm_p | significance |
|---|---|---:|---:|---:|---:|---:|---|
| mmr-l080 | ndcg_10 | +0.014171 | −0.003394 | +0.036065 | 0.172583 | 1.000000 | not significant |
| mmr-l080 | mrr_10 | +0.008403 | +0.001389 | +0.017431 | 0.029597 | 0.236776 | significant (unadjusted) |
| mmr-l080 | duplicate_rate_10 | −0.086944 | −0.125208 | −0.049028 | 0.000200 | 0.001000 | **significant** |
| mmr-l080 | collapsible_duplicate_rate_10 | −0.025139 | −0.052222 | +0.002500 | 0.085091 | 0.255274 | not significant |
| mmr-l080 | family_recall_10 | +0.051250 | +0.000625 | +0.118750 | 0.125187 | 0.876312 | inconclusive |
| mmr-l080 | distinct_relevant_10 | +0.000000 | +0.000000 | +0.000000 | 1.000000 | 1.000000 | not significant |
| mmr-l080-floor0 | ndcg_10 | +0.015035 | −0.003520 | +0.037331 | 0.160284 | 1.000000 | not significant |
| mmr-l080-floor0 | mrr_10 | +0.008403 | +0.001389 | +0.017431 | 0.029597 | 0.236776 | significant (unadjusted) |
| mmr-l080-floor0 | duplicate_rate_10 | −0.140000 | −0.167500 | −0.112500 | 0.000100 | 0.000800 | **significant** |
| mmr-l080-floor0 | collapsible_duplicate_rate_10 | −0.055000 | −0.075000 | −0.035000 | 0.000100 | 0.000800 | **significant** |
| mmr-l080-floor0 | family_recall_10 | +0.065417 | +0.014583 | +0.131266 | 0.014599 | 0.116788 | significant (unadjusted) |
| mmr-l080-floor0 | distinct_relevant_10 | +0.200000 | +0.000000 | +0.600000 | 1.000000 | 1.000000 | not significant |
| mmr-l050 | duplicate_rate_10 | −0.146944 | −0.198682 | −0.095693 | 0.000100 | 0.000800 | **significant** |
| mmr-l050 | ndcg_10 | −0.000328 | −0.039596 | +0.038390 | 0.988801 | 1.000000 | not significant |

The complete table for every arm and metric is `raw/paired.txt`.

## 3. Results — Q7's exploratory slice (5 dev queries)

| system | metric | baseline | arm | delta | ci95_low | ci95_high |
|---|---|---:|---:|---:|---:|---:|
| mmr-l080 | ndcg_10 | 0.5770 | 0.5614 | −0.0156 | −0.0706 | +0.0377 |
| mmr-l080 | mrr_10 | 0.8400 | 0.8400 | +0.0000 | +0.0000 | +0.0000 |
| mmr-l080 | distinct_relevant_10 | 2.4000 | 2.4000 | +0.0000 | +0.0000 | +0.0000 |
| mmr-l080-floor0 | ndcg_10 | 0.5770 | 0.5683 | **−0.0087** | −0.0785 | +0.0610 |
| mmr-l080-floor0 | mrr_10 | 0.8400 | 0.8400 | +0.0000 | +0.0000 | +0.0000 |
| mmr-l080-floor0 | distinct_relevant_10 | 2.4000 | 2.6000 | **+0.2000** | +0.0000 | +0.6000 |
| mmr-l090 | ndcg_10 | 0.5770 | 0.5614 | −0.0156 | −0.0706 | +0.0377 |
| mmr-l100 | ndcg_10 | 0.5770 | 0.5700 | −0.0070 | −0.0211 | +0.0000 |
| mmr-none | ndcg_10 | 0.5770 | 0.5700 | −0.0070 | −0.0211 | +0.0000 |
| mmr-l050 | ndcg_10 | 0.5770 | 0.5460 | −0.0310 | −0.0955 | +0.0298 |

Distinct judged-relevant documents in the top 10 (descriptive, not the
SPEC-0003 subtopic metric; baseline 1.8750 of 10):

| system | relevant_documents@10 | paired delta | ci95_low | ci95_high |
|---|---:|---:|---:|---:|
| mmr-off | 1.8750 | +0.0000 | +0.0000 | +0.0000 |
| mmr-l080 | 1.9000 | +0.0250 | −0.1000 | +0.1500 |
| mmr-l080-floor0 | 1.9500 | +0.0750 | −0.0500 | +0.2000 |
| mmr-l090 | 1.9000 | +0.0250 | −0.0750 | +0.1250 |
| mmr-l100 | 1.8500 | −0.0250 | −0.0750 | +0.0000 |
| mmr-none | 1.8500 | −0.0250 | −0.0750 | +0.0000 |
| mmr-l050 | 1.7750 | −0.1000 | −0.3500 | +0.1000 |

## 4. Analysis

- **The duplicate-rate effect is real and significant.** For the initial arm,
  `DuplicateRate@10` falls from 28.25 % to 19.56 % (CI −12.5…−4.9 points,
  Holm-corrected p = 0.001); the floor-0 arm reaches 14.25 % (CI −16.8…−11.3,
  p = 0.0008). Recall@10 and family recall move in the same direction, which is
  what a diversity stage should do: the top 10 stops spending slots on
  documents that repeat the same content.
- **The full dev set shows no nDCG cost inside the CI.** +1.42 points for
  λ = 0.8 (CI −0.34…+3.61) and +1.50 for floor 0; MRR gains +0.84 points with
  an interval excluding zero before Holm. No Q2-style category regression is
  claimed: the per-category table is descriptive and WP-4.12 owns Q2.
- **The relevance floor is the parameter that decides Q7 on this slice.** With
  `min_rel_ratio = 0.25`, selecting only documents whose normalized relevance
  is at least a quarter of the best costs 1.56 nDCG points on the exploratory
  slice, above Q7's 1.0. With the floor removed the cost is 0.87 and distinct
  relevant@10 moves from 2.4 to 2.6. The improvement is inside the bootstrap
  interval (+0.0…+0.6) with five queries, so it is a direction, not a
  statistically supported gain; the floor-0 arm is the candidate to carry to
  `sdc-test`/`sdc-m`, not a confirmed default.
- **λ = 1.0 and the `none` fallback are not diversity.** They reproduce almost
  exactly the previous ordering (and the floor still trims the list, which
  explains the small duplicate-rate increase); they serve as controls, not
  candidates.
- **The per-document limit alone (`mmr-l080-p1`, one passage) is identical to
  λ = 0.8 on document-level metrics**, because the metrics are document-level
  and one passage per document cannot change which documents are selected. Its
  effect is observable in `raw/setup.txt`: 354 passages shown for 354 selected
  documents instead of 553, i.e. most documents show one passage and only the
  documents with an extra query aspect show more.

## 5. Decision and follow-ups

- The stage is implemented as specified: MMR with λ, a normalized relevance
  floor, vector similarity with a configured `jaccard_shingles`/`none`
  fallback, a deterministic total order, and the per-document passage limit
  with the "new query aspect" rule. Disabled diversity is the exact identity
  of its input (unit property); the v1 `baseline_config` keeps it disabled, so
  the goldens and the frozen `EngineConfigSnapshot` are unchanged.
- **Q7 is recorded as not confirmed**, not as passed. The candidate that meets
  the numeric cost bound on dev is `lambda = 0.8, min_rel_ratio = 0.0,
  fallback = jaccard_shingles, passages_per_document = 3`; the initial
  `min_rel_ratio = 0.25` would miss Q7 on this slice.
- **No default change in this work package** (ADR-0029 conservative choice):
  `RankingConfig::default()` keeps the §4.2 initial values, the config hash is
  unchanged, and the deployed path stays off. If WP-4.12 confirms the gain on
  `sdc-test` with the floor-0 candidate, the value change is a one-line default
  edit plus a superseding ADR, exactly as R57 requires.
- Follow-ups for WP-4.12 / the next WP-4.9 pass: (1) rerun this matrix on
  `sdc-test` and `sdc-m`; (2) measure the vector-similarity path once an
  embedded generation exists (the current corpus has no vectors); (3) revisit
  `diversity.min_rel_ratio` with the floor-0 candidate; (4) report Q2 per
  category and S3 latency for the Refined emission, neither of which this
  work package claims.
- Known limitation: the candidate list comes from a fixture BM25, not the
  product's FTS5 backend, and `sdc-smoke`'s exploratory slice has five queries.
  The absolute nDCG values are therefore not a product-quality statement; only
  the paired deltas are read.

## 6. Reproducibility

- Inputs pinned by `raw/inputs.sha256` (corpus, passages, queries, document
  qrels). The default ranking config hash in `raw/setup.txt` matches the
  committed `RankingConfig::default()` hash.
- The harness is committed as `harness.rs` and rebuilt by `run.ps1` in a
  scratch crate; no `test` split is loaded and no product crate gained a
  dependency.
