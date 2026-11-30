# 2026-11-30 — Q1 candidate re-run: MMR off, the fusion candidate, and the index slice

| Field | Value |
|---|---|
| Work package / spec | WP-4.9 / WP-4.7 / SPEC-0010 (R42, R51–R57) |
| Hypothesis | MMR 0.25 is not better than off on `sdc-v2` dev; the identifier-emphasis fusion candidate is better but needs the ADR-0035 conditions |
| Gate(s) | Q7 (MMR), Q1/Q2 context, WP-2.10 chunking pair |
| Decision | **MMR off** (ADR-0051); the fusion candidate is measured but **not adopted** |
| Dataset | `sdc-v2` dev (the deciding split, ADR-0047) |
| Corpus / index | `sdc-s`, 8,110 documents / 8,344 chunks (structured extractor) |
| Corpus hash | `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` |
| Judgment set | `sdc-v2` (`056709a3…`; 226 evaluated queries) |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (ADR-0043/ADR-0048) |
| Evaluated queries | 226 of 264 (38 `code_enabled`, 18 filtered) |
| Config hash (new default) | `0365e03e1321d1aef792846ab09367a4a5734d583bb0f061fca598804cbae42e` |
| Commit | the commit that adds this report (`git log --grep "turn MMR off"`) |
| Hardware tier | T2 dev machine (quality only; the Q1 gate tier remains T1; no budget claim) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |
| Harness fix | `e804690` (SPEC-0003 §5.3 short-list scoring) |

This report has **no held-out confirmation**: release 1.0 decides on the
`sdc-v2` `dev` split and the SDC `test` split stays sealed
([ADR-0047](../../adr/0047-release-1-0-decides-on-dev.md)).

## 1. Why this run exists

The two Q1 candidate arms were indexed but their evaluations were refused by
the short-list guard (`D-0138`). The guard was stricter than SPEC-0003 §5.3:
it treated a reached first-stage candidate cap as a truncated response, so a
ranking that legitimately returned fewer than 100 documents aborted the run.
`e804690` now fails closed only when the request was clamped below the metric
cutoff or a post-filter starves a full-depth list.

The re-run also measured the **progressive default** (the path the desktop
search view uses) instead of the frozen v1 `search_with` path that Stage C
measured. The two paths differ: the v1 baseline disables the document layer,
dedupe, rerank, and MMR (`seeky_search::config::baseline_config`). The old
progressive default ran the document layer, dedupe, rerank, and MMR; ADR-0051
turns MMR off. The engine's schema-2 snapshot records the progressive
`RankingConfig` even when the v1 path executes the baseline, so Stage C's
snapshot showed MMR on while its TREC run had MMR off; the Q1 comparisons use
the saved TREC runs directly.

## 2. Arms and absolute results

All arms below use the same corpus, judgments, model, and index generation;
only the ranking config differs. `stage-c-v1` is the historical Stage C run on
the **old** 5,589-document index and is a reference, not a same-index arm.

| Arm | Fusion | MMR floor | Weighted nDCG@10 | exact_identifier | known_item | mixed | cross-lingual |
|---|---|---:|---:|---:|---:|---:|---:|
| `q1-control-rrf-025` (old progressive default) | rrf | 0.25 | 51.69 | 58.95 | 70.58 | 61.21 | 24.56 |
| **`q1-mmr-off` (new default)** | **rrf** | **off** | **53.43** | **58.95** | **70.58** | **73.84** | **24.56** |
| `q1-mmr-floor0` | rrf | 0.00 | 53.43 | 58.95 | 70.58 | 73.84 | 24.56 |
| `q1-fusion-ident-emphasis` (candidate) | weighted | 0.25 | 56.56 | 80.12 | 76.86 | 61.21 | 24.56 |
| `q1-fusion-ident-mmr-off` (candidate) | weighted | off | 58.30 | 80.12 | 76.86 | 73.84 | 24.56 |
| `q1-doc-off-mmr-off` | rrf | off | 53.84 | 58.20 | 69.80 | 74.11 | 24.00 |
| `q1-pmax-mmr-off` | rrf | off | 53.43 | 58.95 | 70.58 | 73.84 | 24.56 |
| `stage-c-v1` (old index, v1 path) | rrf | off | 45.66 | 47.77 | 50.43 | 33.83 | 45.07 |
| `structure-384-48` (new index, v1 path) | rrf | off | 52.62 | 55.11 | 66.79 | 74.11 | 24.63 |

The MMR decision is the first two rows: off is **+1.74** over the old default,
and floor 0 is identical to off. The fusion rows are candidate evidence for
the follow-up, not the selected default (§4).

### 2.1 All eight categories (old default vs new default vs fusion candidate)

| Category | n | old default | MMR off (new) | fusion + MMR off (candidate) |
|---|---:|---:|---:|---:|
| `conceptual` | 15 | 65.59 | 65.59 | 65.59 |
| `cross_language` | 21 | 24.56 | 24.56 | 24.56 |
| `exact_identifier` | 40 | 58.95 | 58.95 | **80.12** |
| `exploratory` | 7 | 52.95 | 52.91 | 52.91 |
| `filename_partial` | 28 | 13.76 | 13.76 | 13.76 |
| `known_item` | 41 | 70.58 | 70.58 | **76.86** |
| `mixed_semantic_metadata` | 29 | 61.21 | **73.84** | **73.84** |
| `needle_in_haystack` | 45 | 62.55 | 62.55 | 64.62 |

MMR off's only category change is `mixed_semantic_metadata` +12.63 and
`exploratory` −0.04; no category loses more than the Q2 2.0-point bound.

## 3. MMR (WP-4.9, Q7) — new default off

The old `min_rel_ratio = 0.25` default costs **1.74 points** overall on the
same index (paired 95 % CI **[0.82, 2.83]**, Holm p 0.001) and **12.63 points**
in `mixed_semantic_metadata` (61.21 → 73.84). The duplicate rate does not
improve: 0.01904 with 0.25 versus 0.01834 with off (lower is better, so off is
at least as good); floor 0 is byte-identical to off on nDCG, hits, and
duplicate rate. Q7's initial arm is not confirmed; the floor-0 candidate is a
tie with off, so the simpler default is **MMR off**. ADR-0051 records it.

Paired per-category and language slices, MMR off minus old default
(10,000 resamples, seed `0x5eed_0000_0000_0001`):

| Slice | n | Delta (points) | 95 % CI |
|---|---:|---:|---|
| `mixed_semantic_metadata` | 29 | **+12.63** | [+7.33, +18.61] |
| `pt` | 63 | +2.94 | [+0.85, +5.61] |
| `other` | 32 | +1.98 | [+1.98, +1.98] |
| `en` | 99 | +1.18 | [+0.26, +2.44] |
| `exploratory` | 7 | −0.05 | [−0.14, +0.00] |
| every other category/language slice | — | 0.00 | [0.00, 0.00] |

No category or language slice loses more than 0.05 points; the Q2 category
bound is met on this index for the MMR change.

## 4. Identifier-emphasis fusion (WP-4.7) — candidate, not adopted

Down-weighting only the identifier class's filename channel to 0.1 is the
largest single lever in this run: **+4.87 points** at the old MMR floor, with
`exact_identifier` **+21.17 [+14.19, +28.31]** and `known_item`
**+6.27 [+2.09, +11.35]**; with MMR off the combined candidate scores 58.30
(+6.61 [+4.67, +8.63] over the old default).

It is **not adopted** by ADR-0051:

- ADR-0035 decision 3 requires the fusion winner to beat the best single
  retriever, hold Q2 on every category and language, be confirmed on a second
  fixed `dev` set, and show no S2 latency regression. This re-run does not
  demonstrate the single-retriever, second-set, and S2 conditions on the new
  index.
- The new index has an open cross-lingual regression (§6) that Q2 must
  resolve first.
- Keeping `rrf` avoids superseding ADR-0003/ADR-0035 and preserves the frozen
  v1 goldens.

The candidate is measured and reproducible (`q1-fusion-ident-mmr-off`); it is
the next ranking experiment after the cross-lingual route.

## 5. Document layer (WP-4.4)

The document layer is a small band on this corpus: `q1-doc-off-mmr-off` is
53.84 (+0.41 [−0.16, +1.05] over `q1-mmr-off`), while the `pmax` weight table is
byte-identical to the all-1 table (53.43). The gains and losses are inside or
near the category bound (known −0.78, exact −0.75, cross −0.56 against filename
+3.35 and exploratory +3.32). This report keeps the SPEC-0010 §4.2 document
values; no default change is claimed for the layer.

## 6. The new-index cross-lingual regression (Q2 blocker)

The structured-extractor index (ADR-0044) adds 2,521 documents
(5,589 → 8,110) and raises the weighted primary. It also drops the
cross-lingual slice from **45.07 to 24.63** on the same v1 path:

| Comparison | n | Delta (points) | 95 % CI |
|---|---:|---:|---|
| old index → new index, cross-lingual | 21 | **−20.44** | [−31.37, −11.09] |
| old index → new index, non-Latin | 11 | −1.90 | [−4.66, +0.18] |
| old index → new index, pt | 63 | +13.71 | [+5.21, +22.86] |
| old index → new index, en | 99 | +10.98 | [+5.26, +17.18] |

Every ranking arm on the new index has cross-lingual 24.0–24.6; the v1 and
progressive paths agree, so the loss is in the **index**, not the ranking
default. The deployed 1,200/200 character window on the new index scores
52.68 / cross 24.63, essentially the same as the structured 384/48 plan
(52.62 / 24.63): the chunking plan is **not** the cause. The added 2,521
documents are. Q2 is **not met** on the new index until a cross-lingual
retrieval route or a document/language prior is measured; the 45.66 Stage C
number is the old index and cannot be used for the 1.0 Q2 claim.

### 6.1 Erratum (2026-11-30): root cause is `sdc-v2` pooling bias, not a retrieval regression

Direct inspection of the saved `run.trec` files (`stage-c-v1` vs
`structure-384-48` and `q1-mmr-off`), `bench/qrels/sdc/sdc-v2/qrels.dev.documents.jsonl`,
and `bench/corpora/sdc/sdc-s/corpus.jsonl` shows that the −20.44 drop in
`cross_language` is caused by **judgment-pool incompleteness**, not a retrieval
regression (decision log `D-0151`):

- `sdc-v2` was pooled from runs on the old 5,589-document index, which did not
  extract `.epub`, `.odt`, `.rtf`, or `.eml` files.
- On the 21 `cross_language` queries (210 top-10 slots), the old index has
  **0 unjudged** top-10 results (`0.0%`), whereas the new 8,110-document index
  (`structure-384-48`) has **87 unjudged** top-10 results (**`41.4%`**):
  `epub` (31), `odt` (28), `rtf` (15), `eml` (10), `pptx` (2), `md` (1).
  Spot-checking `corpus.jsonl` confirms these newly indexed files contain direct
  answers to the queries (e.g., `q-sdc-v1-000951`, `q-sdc-v1-000969`).
- Standard nDCG@10 scores all 87 unjudged documents as grade `0`. On
  **condensed-list nDCG@10** (linear gain, judged documents only; SPEC-0003-R34),
  the new index ties or beats the old index across every category:

| Category | n | Old std | New v1 std | Old cond | New v1 cond | New prog cond | Old unj@10 | New v1 unj@10 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `cross_language` | 21 | 45.07 | 24.63 | **45.07** | **44.96** | **44.31** | 0.0% | **41.4%** |
| `exploratory` | 7 | 64.30 | 56.99 | 64.30 | 65.43 | 64.79 | 0.0% | 18.6% |
| `filename_partial` | 28 | 14.00 | 15.34 | 14.00 | 26.02 | 21.79 | 0.0% | 46.1% |
| `known_item` | 41 | 50.43 | 66.79 | 50.60 | 71.16 | 73.71 | 6.6% | 36.6% |

The Q2 blocker on the new 8,110-document index is therefore a **stale judgment
pool**, not a cross-lingual ranking defect. Tuning retrieval against stale
`sdc-v2` qrels would wrongly penalize valid `.epub`/`.odt`/`.rtf`/`.eml`
documents. The required fix is to refresh/extend the `dev` judgment pool on the
8,110-document index (ADR-0026) and re-evaluate Q1/Q2 on the refreshed pool.

## 7. Chunking controls (WP-2.10)

| Arm | Profile | Weighted nDCG@10 | cross-lingual | pt | en | other |
|---|---|---:|---:|---:|---:|---:|
| `structure-384-48` (code default) | `structure,target=384,overlap=48,min=24,header=1` | 52.62 | 24.63 | 54.10 | 60.11 | 59.67 |
| `chars-1200-200` (deployed window) | `chars,chars=1200,overlap=200` | 52.68 | 24.63 | 54.10 | 60.28 | 59.67 |
| `structure-256-32` (ADR-0033 target) | `structure,target=256,overlap=32,min=24,header=1` | 49.72 | 16.36 | 53.57 | 56.05 | 59.33 |

The 384/48 and 1,200/200 arms are a tie (52.62 vs 52.68; cross 24.63 both),
and neither recovers the cross-lingual slice; the chunking plan is not the
cause of the index regression. The ADR-0033 target 256/32 **loses** 2.90
points overall and 8.27 cross-lingual against 384/48 (14,146 chunks vs 8,344;
paired CI [−5.56, −0.33], Holm-adjusted p 0.175); the CI excludes zero but
the Holm-adjusted p across the five metrics is above 0.05, so the loss is not
Holm-significant; the default stays either way. The chunking pair decides WP-2.10; it does not change the cross-lingual
finding.

## 8. Decision

ADR-0051 sets the 1.0 progressive default to **rrf + MMR off**
(`q1-mmr-off`, 53.43 on `sdc-v2` dev, +1.74 [0.82, 2.83] over the old default).
The fusion candidate (58.30) is recorded but not adopted; the document layer
and chunking values stay. The new-index cross-lingual regression is a release
blocker with its own follow-up.

**Scope:** this report is Q7/MMR and WP-2.10 evidence, not a Q1 gate run. A
same-index BM25-only/B0/best-single-retriever Q1 comparison on the new index
remains owed; the Stage C and B0 numbers are the old index.

P4: MMR off removes the MMR pass from the default query path, so the direction
is a pure work removal; an S3/S1–S6 run on the new default is a PERF QUEUE
follow-up and no latency claim is made here. The schema-2 config hash moves to
`0365e03e…`; the WP-1.8 smoke gate needs a config-hash re-baseline
(`smoke-rebaseline: ADR-0051` and the maintainer label).

## 9. Reproduction

```powershell
# The new default (repeat for each config):
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\q1-mmr-off.json `
  --data-dir <dir> --output <index-dir> --fresh
seeky-bench eval  --corpus sdc-s --split dev --judgment-set sdc-v2 `
  --config tools\seeky-bench\configs\q1-mmr-off.json `
  --data-dir <dir> --output <run-dir> --system-id q1-mmr-off `
  --limit 100 --seed seeky-eval-v1
```

The paired tables are produced by the committed `harness.rs` (a scratch crate
outside the workspace, like the WP-4.9 harness) over the saved `run.trec`
files; the raw runs and indexes live outside the repository. `run.ps1`
reproduces the tables with `-Baseline q1-control-rrf-025` for the
old-default comparison or `-Baseline q1-mmr-off` for the candidate table. The
index-slice table uses the committed `slice.rs`:
`cargo run --release --bin slice -- <repo> <old run.trec> <new run.trec> <old> <new>`.
No `test` split is touched.
