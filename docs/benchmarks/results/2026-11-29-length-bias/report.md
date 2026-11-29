# 2026-11-29 - search: length-bias correction and its ablation (WP-4.6)

| Field | Value |
|---|---|
| Work package / spec | WP-4.6 / [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) v0.2 (R34-R39, §5.4) |
| Hypothesis | On a length-biased ranking, correcting the dense bucket inside its own ranking (R35), calibrating cross-encoder scores per bucket (R36), and adding the document length prior (R37) recover nDCG@10, and each correction can be measured by enabling it alone while every default stays off (R38) |
| Gate(s) | **R38 ablation row** and the per-bucket length report; the start of **B3**. Q1/Q2 are **not** evaluated: no `sdc-test` quality run and no engine path that passes a `RankingConfig` exists yet (see §3.2) |
| Decision | **Mechanism verified, defaults unchanged.** Every correction is measurable and positive on the biased fixture, but their parameter values are illustrative, so `document.weights.length` stays `0`, `length.dense_min_tokens` stays unset, and the bucket table stays neutral (R38). No ADR |
| Commit | this PR's code commit; this report is committed on top |
| Config hash | `7a461a3465d0bacd62d4d761d535e2a802947afddb7433abee3033640ca019a0` (`RankingConfig::default()`, version 2). WP-4.6 adds no field and changes no default, so this is exactly the base commit's digest; it differs from the WP-4.1/4.2/4.4/4.7 reports only because WP-4.10's snippet keys moved it. |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro). No latency, throughput, or memory entry is a budget claim |

## 1. Setup

- **Corpus (fixed dev fixture)**: the committed
  [`tests/length_bias.rs`](../../../../crates/seeky-search/tests/length_bias.rs)
  corpus - 6 synthetic documents over 12 passages, **length-stratified**:
  - `d1`, `d2` are the relevant documents (grade 1-2) and are short: 4-5 tokens
    in total;
  - `d3`-`d6` are distractors (grade 0) and are long: 126-246 tokens in total;
  - every passage carries the query terms, so the long documents win the raw
    dense ranking on affinity rather than on a lexical accident.
- **The pass runs on the dense channel alone** (`candidate.filename = 0`,
  `candidate.lexical = 0`). That is deliberate: R35 calibrates the dense ranking,
  and a three-way equal-weight RRF flattens a rank-1/rank-12 difference into a
  few percent, which would hide the mechanism. The other retrievers are covered
  by their own unit tests, including `dense_calibration_does_not_rescale_lexical
  _or_filename` (R35).
- **Backends**: deterministic fakes, no store, no model, no PDFium. The dense
  backend is a fixed per-passage affinity times the query's term axes; the
  reranker double scores `0.5 + tokens / 600` (a model that mildly rewards long
  passages). Every input is fixed, so every number is reproducible.
- **Fixed dev queries and document judgments** (grade 0-2), the `test` split is
  never used:

  | query | grade 2 | grade 1 | grade 0 |
  |---|---|---|---|
  | `alpha beta` | d1 | d2 | d3-d6 |
  | `alpha gamma` | d2 | d1 | d3-d6 |
  | `beta gamma` | d1, d2 | - | d3-d6 |
  | `alpha beta gamma` | d1, d2 | d3 | d4-d6 |

- **Systems compared** (same backends, same queries, same depths; one knob at a
  time against the reference row):

  | setting | what changes |
  |---|---|
  | corrections off | shipped values: `weights.length = 0`, `dense_min_tokens` unset, every bucket `1.0` |
  | dense calibration on | `dense_min_tokens = 1`, buckets `64 -> 1.0, 256 -> 0.1, 4096 -> 0.01` |
  | document length prior on | `document.weights.length = 1.0`, `reference_tokens = 64`, `prior_gamma = 1.0` (the base signals stay at weight 0.1) |
  | rerank on, buckets neutral | reranker enabled, neutral bucket table (the control for the next row) |
  | rerank calibration on | reranker enabled, same table as the dense row |
  | all corrections on | the three corrections together |

  Dedupe, diversity, and snippets are disabled in every row so a row isolates
  the length corrections. Candidate depth is the §4.2 default (dense 200,
  visual 0); `limit = 50` so no row is depth-starved.
- **Metric**: document-level nDCG@10 with exponential gains (`2^rel - 1`) and
  MRR of the first **grade-2** document, means over the four dev queries. The
  95 % interval of each mean delta is a deterministic paired bootstrap over the
  four per-query deltas (4,096 resamples, fixed seed); a difference whose
  interval straddles zero is a tie (methodology §6). With four queries the
  interval is coarse and is reported as such.
- **Length profile**: `RankingOutcome::length` - one row per configured bucket
  with the bucket's `documents`, `mean_rank_ratio` (0 = first, 1 = last) and
  `bias = mean_rank_ratio - pool mean`. Positive bias means the bucket ranks
  **worse** than the pool.
- **Command** (from the workspace root, Windows PowerShell):

  ```powershell
  cargo test -p seeky-search --test length_bias length_bias_ablation_report -- --nocapture
  ```

  Raw output: [`raw/ablation.txt`](raw/ablation.txt).

## 2. Results

### Quality

| setting | mean nDCG@10 | mean MRR | Δ nDCG [95 % CI] | Δ MRR [95 % CI] |
|---|---:|---:|---|---|
| corrections off | 0.4511 | 0.1917 | - | - |
| dense calibration on | 0.6440 | 0.4375 | **+0.1928** [+0.1470, +0.2331] | **+0.2458** [+0.1375, +0.3000] |
| document length prior on | 0.8243 | 0.7083 | **+0.3732** [+0.2627, +0.4836] | **+0.5167** [+0.2333, +0.8000] |
| rerank on, buckets neutral | 0.4419 | 0.1917 | -0.0093 [-0.0279, +0.0000] | 0.0000 [0.0000, 0.0000] |
| rerank calibration on | 0.6885 | 0.4583 | **+0.2373** [+0.1998, +0.2726] | **+0.2667** [+0.2000, +0.3000] |
| all corrections on | 0.9402 | 0.8750 | **+0.4890** [+0.4327, +0.5453] | **+0.6833** [+0.4500, +0.8000] |

Per-query document order (from `raw/ablation.txt`):

| setting | q1 `alpha beta` | q2 `alpha gamma` | q3 `beta gamma` | q4 `alpha beta gamma` |
|---|---|---|---|---|
| corrections off | d4,d3,d5,d6,d1,d2 | d4,d3,d5,d6,d1,d2 | d4,d3,d5,d6,d1,d2 | d4,d3,d5,d6,d1,d2 |
| dense calibration on | d3,d1,d4,d5,d6,d2 | d3,d1,d4,d2,d5,d6 | d3,d1,d4,d2,d5,d6 | d3,d1,d4,d2,d5,d6 |
| document length prior on | d1,d3,d2,d5,d4,d6 | d1,d3,d2,d5,d4,d6 | d3,d1,d2,d5,d4,d6 | d1,d3,d2,d5,d4,d6 |
| rerank on, buckets neutral | d4,d6,d5,d3,d1,d2 | d4,d6,d5,d3,d1,d2 | d4,d6,d5,d3,d1,d2 | d4,d6,d5,d3,d1,d2 |
| rerank calibration on | d3,d1,d2,d4,d6,d5 | d3,d1,d2,d4,d6,d5 | d3,d1,d2,d4,d6,d5 | d3,d1,d2,d4,d6,d5 |
| all corrections on | d1,d3,d2,d5,d4,d6 | d1,d2,d3,d5,d4,d6 | d1,d2,d3,d5,d4,d6 | d1,d2,d3,d5,d4,d6 |

### Length-bias profile

Reference pipeline (default bucket table, 7 buckets):

| bucket (tokens) | documents | bias |
|---|---:|---:|
| 32 | 2 (d1, d2) | +0.4000 |
| 64 | 0 | 0.0000 |
| 128 | 1 (d3) | -0.3000 |
| 256 | 3 (d4, d5, d6) | -0.1667 |
| 512, 1024, 2048 | 0 | 0.0000 |

The short bucket ranks 0.40 of the list **worse** than the pool average and the
long buckets 0.17-0.30 **better**: the fixture exhibits the bias the corrections
target. The same profile with one correction enabled:

| setting | short bucket bias | long bucket bias |
|---|---:|---:|
| corrections off | +0.4000 | -0.1667 (256), -0.3000 (128) |
| dense calibration on | -0.0500 (64) | +0.0250 (256) |
| document length prior on | -0.2750 (32) | +0.3000 (256) |
| rerank calibration on | -0.2000 (64) | +0.1000 (256) |
| all corrections on | -0.3750 (64) | +0.1875 (256) |

The sign flip is the point: with a correction on, the short bucket is no longer
under-ranked by the pipeline.

### Performance

Not measured. The cost model is explicit: when `dense_min_tokens` is unset (the
default) the dense retriever performs **no** extra work and no extra hydration;
when it is set, it hydrates the returned dense candidates once, re-sorts them,
and truncates to the same depth. The cross-encoder calibration is an `O(pairs)`
multiply inside the existing rerank call. The length profile is one `O(D)` pass
over the ordered documents with no store read. S1-S6 remain WP-4.12's, and no
budget is claimed or changed here.

## 3. Analysis

### 3.1 What the deltas say

- **Dense calibration (R35) works, and only because it runs before the ranking
  is formed.** The calibrated score reorders the dense candidates before fusion
  consumes their ranks, which is exactly the decision recorded in D-0032; with
  the factor applied after the ranking it would have been a no-op under rank-only
  RRF. +0.19 nDCG@10 on the biased fixture.
- **The document length prior (R37) is the largest single effect here**
  (+0.37). It is also the row most dependent on the fixture: the base signals are
  deliberately weak (0.1) so the prior's `[0, 1]` range can separate the
  documents. That is a mechanism check, not a recommendation for the weight,
  which stays `0` (R38).
- **Cross-encoder calibration (R36) recovers what the length-biased model
  costs.** The neutral-bucket control is -0.009 nDCG (inside the interval: a
  tie), and adding the calibration takes the same model to +0.24. The table is
  shared with the dense row, so a real deployment would tune the two separately;
  the mechanism is what is proven here.
- **The reference pipeline's ordering is the biased one** (`d4,d3,d5,d6,d1,d2`
  for every query): the four long distractors take the first four positions
  because their raw dense affinity is high. That is what makes the deltas
  readable.
- **Nothing beats a perfect ranking**: "all corrections on" reaches 0.9402, not
  1.0, because `d2` and the grade-1 `d3` still trade places on two queries. The
  number is reported as it is; it is not tuned.

### 3.2 What this report does and does not measure

- **Not measured: BM25 tuning (R34) — blocked, not skipped.** The requirement asks
  for `k1`/`b` to be passed to the lexical backend with the query. Two
  independent blockers: (1) `LexicalQuery` (SPEC-0006 §4.4) carries only `text`,
  so there is no field the backend could read, and adding it touches a
  SPEC-0006 type plus its call sites in `seeky-store` tests and examples;
  (2) **the deployed backend is SQLite FTS5**, and its built-in `bm25()` has
  `k1 = 1.2` / `b = 0.75` compiled in — the function accepts column weights,
  not BM25 parameters. So even with the carrier the default pipeline cannot
  honor a configured `k1`/`b`: it needs a custom SQL rank function (a store
  change) or a different scorer, and the Tantivy challenger needs a custom
  similarity of its own (`crates/seeky-store/src/tantivy_index.rs` uses the
  default). The BM25 half of WP-4.6 is therefore **not evaluable on the current
  default pipeline**. Both blockers are outside this work package's owned paths,
  so R34 stays Open and the `length.bm25_k1`/`bm25_b` knobs stay in the R2 inert
  list with that reason (the test names it).
- **Not measured: Q1/Q2 on `sdc-test`.** `seeky-engine` still has no path that
  passes a `RankingConfig` into `search_ranking` (the same limitation WP-4.4's
  report records), so `seeky-bench` cannot run this configuration on `sdc-smoke`
  or `sdc-test` yet. The ablation therefore uses a fixed dev fixture, which
  §4.3 of the brief allows. No significance claim about a real corpus is made.
- **Not measured: performance.** The corrections are off in every measured
  budget path, and the on-path cost is bounded by the existing depths (§2).
- **The CIs are coarse.** Four queries cannot support a 2.5-point confidence
  claim; the intervals are paired bootstrap ranges and are printed so a reader
  can see the width rather than a false precision.

### 3.3 Threats to validity

- The corpus is synthetic and its long documents contain many `word` tokens
  around the query terms; a real corpus mixes length and topicality. The
  correction factors in the two calibration rows are **illustrative** (0.1 and
  0.01 discounts), chosen to be visible, not to be adopted.
- The dense-only pass isolates R35; a three-channel default pipeline dilutes a
  within-ranking reorder through RRF, so the real-corpus gain will be smaller.
  That is a Q2 question for the fused configuration, not evidence against the
  mechanism.
- The length profile uses one bucket table per row; the rows are not comparable
  bucket-for-bucket across different tables (they are labeled per row in the raw
  output).

## 4. Decision and follow-ups

- **Defaults stay as shipped (R38).** `document.weights.length = 0`,
  `length.dense_min_tokens` unset, every bucket factor `1.0`; WP-4.6 adds no
  field and no default, so the config digest equals the base commit's, and the
  v1 goldens are byte-identical. No ADR: no default or rule changed.
- **WP-4.6 mechanism is implemented** (R35, R36, R37, R39 and the report half of
  R38) with the spec-named tests. **R34 is blocked, not deferred silently**:
  SPEC-0006's `LexicalQuery` has no `k1`/`b` carrier, and the deployed lexical
  backend is SQLite FTS5, whose built-in `bm25()` has compiled-in `k1 = 1.2` /
  `b = 0.75` and accepts column weights only. Honoring R34 on the default
  pipeline therefore needs a custom SQL rank function (a store change) as well
  as the carrier; the Tantivy challenger would need a custom similarity. The
  BM25 half of this work package is **not evaluable on the current default**
  and is recorded as blocked.
- **Follow-ups**: (a) a parameterized lexical scorer — a custom FTS5 rank
  function for the default, or a custom Tantivy similarity for the challenger —
  plus the SPEC-0006 `LexicalQuery` carrier, then re-run this ablation with real
  BM25 values; (b) engine wiring of `RankingConfig` (WP-4.3), which unlocks the
  same ablation on `sdc-smoke`/`sdc-test` and Q2 per category; (c) WP-4.12's B3
  report carries these rows as the length correction's contribution.

## 5. Reproduction

1. `cargo test -p seeky-search --test length_bias` runs the three WP-4.6 tests
   (the ablation, the off-by-default identity, and the per-bucket profile).
2. The ablation test prints the tables above and asserts the committed means
   (tolerance 1e-4), so a change to the aggregation, the calibration, or the
   fixture fails the test instead of silently editing the report.
3. The finding-level tests live beside the code:
   `document::length::tests` (bucket boundaries, identity when off, `[0, 1]`
   bounds, the typed non-finite defect, the prior curve, the report),
   `retrieve::tests::dense_calibration_precedes_ranking_and_spares_the_other_retrievers`,
   `retrieve::tests::dense_calibration_is_off_without_the_gate`,
   `rerank::tests::rerank_scores_are_calibrated_per_length_bucket`, and the
   R2 probe in `tests/pipeline.rs`.
4. Raw output: [`raw/ablation.txt`](raw/ablation.txt), generated by the command
   in §1 and committed with cargo's build lines removed (the table lines are
   unedited); the file carries no local path.
