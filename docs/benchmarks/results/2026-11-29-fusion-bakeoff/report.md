# 2026-11-29 — search: fusion strategy bake-off (WP-4.7)

| Field | Value |
|---|---|
| Work package / spec | WP-4.7 / [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) v0.2 (R40–R43, §5.3) |
| Hypothesis | A challenger fusion rule (RRF `k` variants, weighted RRF, per-ranking normalized convex combination, query-class weights) beats the ADR-0003 equal-weight RRF baseline on document-level quality without regressing a category or language slice beyond Q2 |
| Gate(s) | **Q1** (default beats the best single retriever) and **Q2** (no category or language slice regresses by more than 2.0 nDCG@10 points) are evaluated in §2.6. S1–S6 are **not** measured: no index or latency run was made, and fusion adds one pass over at most 200 candidates |
| Decision | **No challenger adopted — explicit tie and a Q2 failure.** Every challenger regresses at least one category or language slice beyond Q2's 2.0-point limit; the two that do not (RRF `k = 30`, `k = 100`) are inside the confidence interval of the baseline. The default stays `rrf`, `k = 60`, equal weights ([ADR-0003](../../../adr/0003-hybrid-retrieval-rrf.md)). A Proposed [ADR-0035 draft](ADR-0035-draft-fusion-default.md) records the outcome; it changes no default until accepted |
| Commit | `e3d8824` (fusion tests); this report, the ADR draft and the raw runs are committed on top (`ebce07b`) |
| Config hash | `ed861df4ecb28cf4186c2b75a0ec69771dd283a9b57798cebba5a27d2f1b8aec` (`RankingConfig::default()`, **unchanged** from WP-4.1/4.2/4.4 — challengers are non-default configurations measured offline, not a default or shape change) |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, 63.7 GB, Windows 11 Pro). No latency, throughput, or memory entry is a budget claim |

## 1. Setup

- **Corpus and split**: `sdc-smoke`, **`dev` only**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`. The
  judgment set `sdc-smoke-v1` is frozen, hash
  `524300c7b5378ae2e8d96bdf9e06b131da99a285a00952a993327049c0e74c10`. The
  **40** `default`-configuration dev queries are evaluated (the 5
  `code_search` queries need `code_enabled`); the `test` split does not exist
  for this set and none was used.
- **Inputs are committed first-stage runs, not re-ranked candidates.** The only
  committed document-level **single-retriever** `sdc-smoke` dev runs are the
  lexical and filename screens (the smoke-evaluation `run.trec` is the engine's
  already-fused output, so it can never be a fusion input):

  | Retriever | Run | alone nDCG@10 | SHA-256 |
  |---|---|---:|---|
  | lexical (FTS5, `unicode61 remove_diacritics 2`) | [`2026-11-29-lexical-bakeoff/raw/fts5.trec`](../2026-11-29-lexical-bakeoff/raw/fts5.trec) | 0.5003 | `ba4d7788…` |
  | filename (`sql-filename`, as built) | [`2026-11-29-filename-bakeoff/raw/sql.trec`](../2026-11-29-filename-bakeoff/raw/sql.trec) | 0.0946 | `51926c55…` |

  The lexical run covers all 40 queries; the filename run covers 39 (one query
  has no filename hit). Both are document-level and resolve against the same
  corpus, so they fuse in one unit space. **No dense run exists on
  `sdc-smoke`**: the embedding bake-off used BEIR/MLDR and the engine's
  semantic channel needs a local model (not available here). This report
  therefore measures **two-retriever** fusion, not the full three-channel mix.
  It is a limitation, not a hidden result.
- **Replay through the real pipeline.** [`bakeoff.rs`](bakeoff.rs) implements
  the SPEC-0006 `LexicalIndex`/`FilenameIndex`/`Hydration` traits over the run
  rows (one ordinal-0 passage per document) and calls
  `seeky_search::search_with_ranking_in` once per query. Analysis, retrieval,
  fusion, hydration, dedupe (disabled), document layer (disabled), and ranking
  are the shipped code; only the backends are fake. The four challenger
  strategies are the WP-4.1 implementations in `crates/seeky-search/src/fuse.rs`
  under test here; no fusion formula is reimplemented in the harness.
- **Query classes**: the analyzer's extension registry is the documented
  external input of SPEC-0010-R18. The harness supplies it from the corpus tree
  (`docx, eml, epub, html, md, odt, pdf, png, pptx, rtf, txt, xlsx`), so the
  classes are the WP-4.2 table: **25 conceptual, 10 navigational, 5
  identifier**, 0 mixed. The shipped engine path leaves the registry inert until
  WP-4.3; without it the 10 navigational queries fall into Conceptual and the
  class table cannot be measured at all (see §3.5).
- **Systems compared** (same backends, queries, depths and pre-processing;
  `limit = 200`, candidate depths filename 200 / lexical 200 / dense 0):

  | id | rule | weights (filename / lexical) |
  |---|---|---|
  | `rrf-k60` | RRF `k = 60` (ADR-0003 baseline) | 1 / 1 |
  | `rrf-k10`, `rrf-k30`, `rrf-k100` | RRF `k` variants | 1 / 1 |
  | `wr-fname-low` | weighted RRF | 0.25 / 1 |
  | `wr-fname-010`, `wr-fname-050` | sensitivity | 0.1 / 1, 0.5 / 1 |
  | `wr-fname-high` | direction probe | 2 / 1 |
  | `convex-equal` | per-ranking min-max convex | 1 / 1 |
  | `convex-fname-low` | per-ranking min-max convex | 0.25 / 1 |
  | `convex-fname-010`, `convex-fname-050` | sensitivity | 0.1 / 1, 0.5 / 1 |
  | `qcw` | query-class weighted RRF | nav/ident 3 / 0.5; conceptual 0.5 / 3 |

  Sensitivities are declared up front; they bound the weight, they are not a
  second selection step. Two **reference** rows score each input run alone
  (`lexical-only`, `filename-only`), because a fusion result that only matches
  the lexical channel has not beaten it.
- **Metric**: document-level nDCG@10, MRR@10, Recall@10, Recall@100, Success@1
  from `seeky-eval` only. Means are macro over the 40 queries. Paired
  randomization/bootstrap with 10,000 resamples, α = 0.05, seed
  `seeky-eval-v1`; Holm adjustment across the candidates of each metric. A
  difference inside the CI is a tie (§6/§7 of the methodology).
- **Command** (from the workspace root, Windows PowerShell; the harness is a
  scratch crate in `%TEMP%` so no dev-dependency enters `seeky-search`):

  ```powershell
  pwsh -File docs/benchmarks/results/2026-11-29-fusion-bakeoff/run.ps1
  ```

  It writes [`raw/`](raw/) beside itself: `metrics.txt`, `paired.txt`,
  `paired-vs-lexical.txt`, `paired-leader-vs-weighted.txt`, `classes.txt`,
  `categories.txt`, `languages.txt`, `setup.txt`, `inputs.sha256`, and one
  `<system>.trec` per row. Running it twice produced byte-identical files
  (checked with `Get-FileHash`).

## 2. Results

### 2.1 Quality (document-level, 40 dev queries)

| system | nDCG@10 | MRR@10 | Recall@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| `rrf-k60` (baseline) | 0.3381 | 0.3382 | 0.5005 | 0.9103 | 0.2250 |
| `rrf-k10` | 0.3773 | 0.3865 | 0.5105 | 0.9103 | 0.2750 |
| `rrf-k30` | 0.3540 | 0.3485 | 0.5245 | 0.9103 | 0.2250 |
| `rrf-k100` | 0.3337 | 0.3399 | 0.4922 | 0.9103 | 0.2250 |
| `wr-fname-low` (0.25) | 0.4775 | 0.5224 | 0.5564 | 0.9103 | 0.4750 |
| `wr-fname-010` (0.1) | 0.4970 | 0.5151 | 0.5575 | 0.9103 | 0.4750 |
| `wr-fname-050` (0.5) | 0.3923 | 0.3945 | 0.5307 | 0.9103 | 0.2500 |
| `wr-fname-high` (2.0) | 0.2861 | 0.3110 | 0.4091 | 0.8937 | 0.2250 |
| `convex-equal` | 0.4178 | 0.4186 | 0.5321 | 0.9103 | 0.3000 |
| **`convex-fname-low` (0.25)** | **0.5039** | 0.5107 | **0.5884** | 0.9053 | 0.4750 |
| `convex-fname-010` (0.1) | 0.5026 | 0.5107 | 0.5863 | 0.9103 | 0.4750 |
| `convex-fname-050` (0.5) | 0.4961 | 0.5074 | 0.5654 | 0.9103 | 0.4750 |
| `qcw` | 0.3998 | 0.4300 | 0.4672 | 0.8353 | 0.4000 |
| `lexical-only` (reference) | 0.5003 | **0.5110** | 0.5738 | 0.8408 | 0.4750 |
| `filename-only` (reference) | 0.0946 | 0.1546 | 0.1223 | 0.5656 | 0.1000 |

`convex-fname-low` is the measured winner among challengers. It is **not**
better than the lexical channel alone: its conceptual score is +0.0058 and its
navigational and identifier scores are identical to `lexical-only` (§2.3). The
whole apparent gain over the baseline is the removal of the filename channel's
noise, not a better combination of the two channels.

### 2.2 Paired differences versus the baseline

Candidate minus baseline. CI is the 95 % paired bootstrap interval; Holm is
across the 12 challengers. Full table: [`raw/paired.txt`](raw/paired.txt).

| system | metric | Δ | 95 % CI | Holm p | verdict |
|---|---|---:|---|---:|---|
| `convex-fname-low` | nDCG@10 | +0.1659 | [+0.0643, +0.2686] | 0.0270 | significant |
| `convex-fname-low` | MRR@10 | +0.1726 | [+0.0478, +0.3003] | 0.0972 | raw p significant, Holm > 0.05 |
| `convex-fname-low` | Success@1 | +0.2500 | [+0.1000, +0.4000] | 0.0671 | raw p significant, Holm > 0.05 |
| `wr-fname-low` | nDCG@10 | +0.1394 | [+0.0700, +0.2146] | 0.0048 | significant |
| `wr-fname-010` | nDCG@10 | +0.1589 | [+0.0722, +0.2505] | 0.0154 | significant |
| `wr-fname-050` | nDCG@10 | +0.0542 | [+0.0199, +0.0956] | 0.0270 | significant |
| `convex-equal` | nDCG@10 | +0.0797 | [−0.0093, +0.1715] | 0.5084 | not significant |
| `rrf-k10` | nDCG@10 | +0.0392 | [−0.0152, +0.1097] | 0.7079 | not significant |
| `rrf-k30` | nDCG@10 | +0.0159 | [−0.0043, +0.0409] | 0.7079 | not significant |
| `rrf-k100` | nDCG@10 | −0.0044 | [−0.0172, +0.0065] | 0.7079 | tie |
| `qcw` | nDCG@10 | +0.0617 | [−0.0189, +0.1503] | 0.7079 | not significant |

Down-weighting the filename channel is the only lever with a significant
effect. Every variant that does so is a large gain over the equal-weight
baseline; the combination rule itself (weighted RRF vs convex) is a tie.

### 2.3 Does fusion beat the lexical channel alone? (Q1)

[`raw/paired-vs-lexical.txt`](raw/paired-vs-lexical.txt), same statistics.

| system | nDCG@10 Δ vs `lexical-only` | 95 % CI | Recall@100 Δ | verdict |
|---|---:|---|---:|---|
| `rrf-k60` (baseline) | **−0.1622** | [−0.2651, −0.0618] | +0.0696 | baseline is *worse* |
| `rrf-k10` | −0.1230 | [−0.1924, −0.0528] | +0.0696 | worse |
| `wr-fname-low` | −0.0229 | [−0.0865, +0.0454] | +0.0696 | tie |
| `wr-fname-010` | −0.0034 | [−0.0377, +0.0316] | +0.0696 | tie |
| `convex-fname-low` | +0.0036 | [−0.0065, +0.0179] | +0.0646 | tie |
| `convex-fname-010` | +0.0023 | [−0.0076, +0.0165] | +0.0646 | tie |
| `qcw` | −0.1006 | [−0.1993, −0.0146] | −0.0054 | worse |

- **Q1 fails for the baseline and for every challenger.** No fusion
  configuration beats the best single retriever (lexical) on nDCG@10.
- Fusion does buy **recall@100** (+0.0696, CI [+0.0113, +0.1500] for the
  weighted variants; the randomization p-value leaves it Inconclusive): the
  filename channel surfaces relevant documents the lexical channel misses.
  That is the mechanism's real value on this set, but it does not lift the
  top-10 ordering.
- Head-to-head, the measured winner and the simplest weighted alternative are
  a tie: `convex-fname-low` − `wr-fname-low` nDCG@10 −0.0265
  [−0.0896, +0.0415] ([`raw/paired-leader-vs-weighted.txt`](raw/paired-leader-vs-weighted.txt)).

### 2.4 Query-class table

nDCG@10 by the analyzer class of §5.2 (the query counts are the WP-4.2 table;
the harness supplies the registry, see §1). Full table:
[`raw/classes.txt`](raw/classes.txt).

| system | conceptual (25) | navigational (10) | identifier (5) |
|---|---:|---:|---:|
| `rrf-k60` | 0.3888 | 0.1170 | 0.5269 |
| `rrf-k30` | 0.4191 | 0.0993 | 0.5379 |
| `rrf-k100` | 0.3859 | 0.1170 | 0.5065 |
| `wr-fname-low` | 0.5436 | 0.1378 | 0.8262 |
| `wr-fname-010` | 0.5631 | 0.0801 | 1.0000 |
| `convex-fname-low` | 0.5683 | 0.0950 | 1.0000 |
| `qcw` | 0.5687 | **0.0387** | **0.2774** |
| `lexical-only` | 0.5625 | 0.0950 | 1.0000 |

- **`qcw` (the class-aware strategy) is the worst of the sensible rows.** Its
  navigational table weights filename 3.0, and on the as-built matcher that
  *lowers* the navigational score from 0.1170 to 0.0387; its identifier table
  collapses exact-identifier from 0.5269 to 0.2774. Class weighting amplifies a
  channel that is currently noise.
- The navigational class is hard for every rule (0.04–0.14). The
  `filename_partial` category is five of those ten queries; the as-built
  matcher scores 0.0000 on it alone (ADR-0031) and the recency ordering carries
  no name-similarity signal to weight.

### 2.5 Category and language slices (Q2)

nDCG@10 per SDC category and language slice. Full tables:
[`raw/categories.txt`](raw/categories.txt), [`raw/languages.txt`](raw/languages.txt).
Q2 allows no regression beyond **2.0 points** (0.020) versus the current
default; a cell in bold exceeds it.

| system | cross-lingual slice | worst category | worst category Δ |
|---|---:|---|---:|
| `rrf-k60` | 0.1764 | — | — |
| `rrf-k10` | **0.1291 (−4.7 pts)** | filename_partial | **−10.8 pts** |
| `rrf-k30` | 0.1764 (0) | filename_partial | **−3.6 pts** |
| `rrf-k100` | 0.2004 (+2.4) | needle_in_haystack | **−3.8 pts** |
| `wr-fname-low` | **0.1067 (−7.0 pts)** | cross_language | **−7.0 pts** |
| `wr-fname-010` | **0.0756 (−10.1 pts)** | filename_partial | **−13.4 pts** |
| `wr-fname-050` | 0.1985 (+2.2) | filename_partial | **−3.2 pts** |
| `wr-fname-high` | 0.1875 (+1.1) | exact_identifier | **−18.3 pts** |
| `convex-equal` | **0.0000 (−17.6 pts)** | filename_partial | **−23.4 pts** |
| `convex-fname-low` | **0.0000 (−17.6 pts)** | filename_partial | **−16.7 pts** |
| `convex-fname-010` | **0.0000 (−17.6 pts)** | filename_partial | **−16.7 pts** |
| `convex-fname-050` | **0.0000 (−17.6 pts)** | filename_partial | **−17.4 pts** |
| `qcw` | **0.1054 (−7.1 pts)** | exact_identifier | **−25.0 pts** |

- **No challenger passes Q2.** The two that come closest (`rrf-k30`,
  `rrf-k100`) fail one category by 3.2–3.8 points and are ties on the primary
  metric.
- The cross-lingual slice is the structural reason. Its only candidates come
  from the filename channel (lexical scores 0.0000 on it, see the reference
  row); any rule that reduces the filename channel's ability to outrank
  lexical hits erases the slice.

### 2.6 Reading of the gates

| gate | result | why |
|---|---|---|
| **Q1** | **fail** | no fusion row beats `lexical-only` on nDCG@10; the best is +0.0036 inside the CI |
| **Q2** | **fail for every challenger** | each regresses a category or language slice by 3.2–25.0 points; the largest is the cross-lingual loss of the convex rows |

### 2.7 Performance

Not measured. Fusion is one pass over the retrieved rankings (at most 200
candidates per retriever here) plus a `BTreeMap` reduction; the default path's
allocation and arithmetic are unchanged by this work package. S1/S2 and the
interaction of candidate depth with fusion stay with WP-4.12/WP-1.7; no budget
is claimed or changed.

## 3. Analysis

### 3.1 The filename channel, not the combination rule, is the lever

The equal-weight RRF baseline scores 0.3381 nDCG@10 while its own lexical input
scores 0.5003. The as-built filename matcher is a boolean substring OR ordered
by file mtime (ADR-0031 measures it at 0.0946 alone), so its rank-1 hit earns
the same `1/61` as a lexical rank-1 hit. On conceptual queries that injects
recency noise into the top ten. Down-weighting the channel to 0.1–0.25 recovers
the lexical ordering (0.49–0.50 nDCG@10). That is a real, significant effect
over the baseline — but it is a *repair* of the channel mix, not evidence that
the challenger rule is better at combining evidence.

### 3.2 Why convex loses the cross-lingual slice completely

Convex normalizes each ranking by min-max inside that ranking, so the best hit
of every ranking maps to 1.0. With filename weight 0.25 the best filename-only
document can score at most 0.25, while any lexical hit scores up to 1.0. A
filename-only relevant document can therefore never outrank a lexical
irrelevant one. On cross-lingual queries the lexical channel has no relevant
hit at all, and the row scores 0.0000. This is the exact failure mode R41/Q10
warn about: the normalization itself is per-ranking (allowed), but the weighted
sum compares normalized magnitudes across channels, so a low weight is
effectively a hard filter. Weighted RRF has no such absolute cap, which is why
it degrades more gently (0.0756–0.1985 cross-lingual) even though its overall
score is similar.

### 3.3 `k` variants

A smaller `k` raises the weight of the exact top ranks. `k = 10` improves
conceptual (+0.09) and identifier (+0.09) but loses the cross-lingual slice
(−4.7 points) and filename_partial (−10.8 points), because the filename
channel's useful documents are frequently outside its first few ranks. `k = 30`
and `k = 100` are ties with the baseline; `k = 100` is the only row that is
close to clean on language slices but it loses needle_in_haystack by 3.8 points.
No `k` change is justified.

### 3.4 Query-class weights

The mechanism is implemented and selectable (`fusion.kind =
query_class_weighted` with the per-class table); the dev screen says the
*values* cannot be set with the current filename backend. Emphasizing the
filename channel for navigational and identifier queries is harmful exactly
because that channel's ordering is recency. The class table can only become a
win after ADR-0031 replaces the matcher; until then the conservative table is
the equal one, i.e. the ADR-0003 default.

### 3.5 What this report does and does not measure

- It measures **fusion over committed runs**, replayed through the shipped
  pipeline. It does not re-run the lexical/filename backends; their ranking is
  the frozen input (with its own bake-off caveats).
- It **supplies the extension registry** to the analyzer, which the shipped
  engine path does not yet do (WP-4.2 deviation 3, WP-4.3). The class table is
  therefore a mechanism measurement under the intended inputs, not the current
  engine's classification. The fusion rows other than `qcw` do not read the
  class, so their numbers are unaffected.
- There is **no dense channel** on this corpus: the product's three-channel
  fusion is not measured. The embedding bake-off (WP-2.6) has no `sdc-smoke`
  runs, so a dense challenger needs a model run outside this work package.
- The engine's absolute quality on `sdc-smoke` is lower than this replay
  (0.2678 nDCG@10 in the WP-1.2 smoke evaluation) because that run indexes 93
  of 180 documents (no PDFium in the lexical mode, unsupported formats). This
  report compares fusion rules on the same candidate pool; it makes no claim
  about the engine's absolute score.
- **No `test` split exists** for `sdc-smoke`; nothing here is tuned on test
  data. The methodology's Stage C confirmation cannot be run on this corpus,
  and `sdc-v1` dev/test is not in the tree.
- Threats to validity: 40 queries, one corpus, two retrievers; the filename
  weights are a small predeclared grid, and choosing 0.1 vs 0.25 moves the
  winner by ~0.005–0.02 nDCG@10, i.e. within the observed CI width. The
  winner/tie conclusion is robust; the exact weight is not.

### 3.6 Behaviour changes to report

None. The default remains `rrf`, `k = 60`, equal weights; the `RankingConfig`
default hash is unchanged; `golden_lexical` and `golden_hybrid_cpu` are
untouched. `cargo tree -p seeky-search` still shows no `seeky-store`. The code
change in this work package adds the spec-named and invariant tests to
`fuse.rs` (`fusion_uses_ranks_not_raw_scores`, `fused_unit_keeps_per_retriever_ranks`,
determinism, monotonicity, rank-padding invariance, no invented units, `k`
emphasis, class-table selection) and documents that a disabled retriever is a
zero depth, which produces no ranking at all (the existing
`zero_depth_disables_the_retriever_and_is_reported` covers it).

## 4. Decision and follow-ups

**Decision: no challenger adopted — explicit tie, Q1 and Q2 fail.** The default
stays `rrf` with `k = 60` and equal weights (ADR-0003). The measured winner
among challengers (`convex`, filename 0.25 / lexical 1.0) is statistically
tied with the lexical channel alone, and it loses the cross-lingual slice and
the `filename_partial` category by 17 points — far outside Q2. Weighted RRF at
0.1–0.25 is the simpler equal-quality alternative and fails Q2 too. The
Q2-clean `k` variants (`k = 30`, `k = 100`) are inside the baseline's CI, so
they win nothing. A Proposed [ADR-0035 draft](ADR-0035-draft-fusion-default.md)
records the outcome; because it changes no default, it does not supersede
ADR-0003.

Follow-ups:

- **ADR-0031 / WP-2.8**: the filename channel is the binding constraint. When
  the scored filename index becomes the default, re-run this bake-off; the
  optimal filename weight and any class table are conditional on that ranking.
- **WP-4.3**: supply the extension registry (and `now`) from the engine so the
  navigational class and the class-weight strategy are measured on the deployed
  path, not only in this harness.
- **WP-4.9 / embedding work**: add the dense channel to the `sdc-smoke` dev
  pool and re-measure the three-channel fusion; the convex cross-lingual
  failure is specific to a two-channel mix where one channel alone carries the
  slice.
- **WP-4.12**: the S2 interaction of fusion with candidate depth (Q1 of the
  spec) is still unmeasured; this report uses depth 200 and no latency claim.
- The **`test` split** for `sdc-v1` is not in the tree. A confirmation of any
  future fusion default needs it (methodology Stage C); until then, every
  decision here is a `dev` screen.

## 5. Reproduction

All commands from the workspace root, Windows PowerShell.

```powershell
# 1. The R40-R43 and invariant tests (default untouched).
cargo test -p seeky-search --lib fuse

# 2. The v1 identity: goldens and the config hash.
cargo test -p seeky-engine --test golden_lexical
cargo test -p seeky-core --lib ranking

# 3. The bake-off tables and raw runs (scratch crate; writes raw/ beside it).
pwsh -File docs/benchmarks/results/2026-11-29-fusion-bakeoff/run.ps1
```

The harness prints the same tables that are committed in `raw/`, and
`raw/inputs.sha256` pins the five input files. It never opens the `test` split:
`load_sdc(..., Split::Dev, ...)` is the only dataset call.

Checks run for the code commit: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`,
`cargo test --workspace`, `cargo deny check`,
`cargo tree -p seeky-search` (no `seeky-store`).
