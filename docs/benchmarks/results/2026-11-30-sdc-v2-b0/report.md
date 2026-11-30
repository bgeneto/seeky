# 2026-11-30 - B0 quality re-baseline on `sdc-v2` (dev)

| Field | Value |
|---|---|
| Judgment set | `sdc-v2` dev |
| Corpus hash | `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` |
| Judgment-set fingerprint | `056709a33fe976057851a26be246b9410ae437b861c35132382c26866c256233` |
| Commit evaluated | `4b96cdba656fdf14e7a61d7b68caca20751486ba` (dirty: true) |
| Config hashes | b0-poc-lexical `ebd070f13a11d8b018d1697c2a0a65340112286963d718e66ba36c88abce3346`, b0-poc-cpu `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8`, b0-dense-only `51a7794c1352182951cb6518dcb05bb1ac3b763361d0d195c081a0da11d3cffc` |
| Split / depth | dev only, document level, `--limit 100` |
| Hardware tier | not measured / T2 - `eval` is a correctness run, the metrics are deterministic |

This report has **no held-out confirmation**: release 1.0 decides on the
`sdc-v2` `dev` split and the SDC `test` split stays sealed
([ADR-0047](../../adr/0047-release-1-0-decides-on-dev.md)).

## 1. Setup

All three systems were indexed from the same materialized-mtime `sdc-s`
tree, at the same commit, into separate data directories, then evaluated
against `sdc-v2` dev with the same judgment set and depth. No index was
compared across a rebuild or another checkout (D-0099, D-0100 remain
open); every delta below is same-tree, same-commit.

```powershell
seeky-bench index --corpus sdc-s --config <system>.json --data-dir <dir> --output <dir> --fresh
seeky-bench eval --corpus sdc-s --split dev --config <system>.json --data-dir <dir>
  --output <dir> --judgment-set sdc-v2 --work-package WP-1.7 --spec SPEC-0003 --limit 100
seeky-bench compare --baseline <results.json> --candidate <results.json> --output <dir>
```

## 2. Headline

Weighted nDCG@10 (primary):

| System | Weighted nDCG@10 | Macro nDCG@10 | Queries without a positive |
|---|---:|---:|---:|
| BM25-only | 28.98 | 29.79 | 0 |
| PoC hybrid | 34.19 | 35.01 | 0 |
| Dense-only | 33.34 | 30.76 | 0 |

| Metric | BM25-only | PoC hybrid | Dense-only |
|---|---:|---:|---:|
| nDCG@10 (macro) | 29.79 | 35.01 | 30.76 |
| MRR@10 | 34.61 | 38.53 | 35.95 |
| Recall@100 | 49.47 | 53.44 | 47.87 |
| Success@1 | 24.78 | 31.86 | 29.65 |

## 3. Paired comparisons

Paired bootstrap over the same queries, seed `seeky-eval-v1`; a difference
whose 95 % CI spans zero is a tie. `holm_p` is the multiple-comparison
adjusted value reported by the harness.

### PoC vs BM25-only

| Metric | Delta (points) | 95 % CI (points) | p | Holm p | Significance |
|---|---:|---|---:|---:|---|
| Weighted nDCG@10 (primary) | +5.20 | [+2.18, +8.39] | 0.0016 | 0.0016 | significant |
| nDCG@10 (macro) | +5.22 | [+1.90, +8.60] | 0.0020 | 0.0020 | significant |
| MRR@10 | +3.92 | [+0.52, +7.40] | 0.0284 | 0.0284 | significant |
| Recall@100 | +3.97 | [+2.57, +5.54] | 0.0001 | 0.0001 | significant |
| Success@1 | +7.08 | [+2.65, +11.50] | 0.0051 | 0.0051 | significant |
| Family Recall@10 | -2.60 | [-7.02, +1.65] | 0.2467 | 0.2467 | notsignificant |

### Dense-only vs BM25-only

| Metric | Delta (points) | 95 % CI (points) | p | Holm p | Significance |
|---|---:|---|---:|---:|---|
| Weighted nDCG@10 (primary) | +4.36 | [+0.05, +8.82] | 0.0811 | 0.0811 | inconclusive |
| nDCG@10 (macro) | +0.97 | [-3.44, +5.36] | 0.6736 | 0.6736 | notsignificant |
| MRR@10 | +1.34 | [-3.44, +6.14] | 0.5899 | 0.5899 | notsignificant |
| Recall@100 | -1.60 | [-5.32, +1.89] | 0.3932 | 0.3932 | notsignificant |
| Success@1 | +4.87 | [-0.44, +10.62] | 0.1174 | 0.1174 | notsignificant |
| Family Recall@10 | -9.74 | [-14.78, -4.97] | 0.0001 | 0.0001 | significant |

### Dense-only vs PoC

| Metric | Delta (points) | 95 % CI (points) | p | Holm p | Significance |
|---|---:|---|---:|---:|---|
| Weighted nDCG@10 (primary) | -0.84 | [-4.21, +2.70] | 0.6578 | 0.6578 | notsignificant |
| nDCG@10 (macro) | -4.24 | [-7.51, -1.07] | 0.0137 | 0.0137 | significant |
| MRR@10 | -2.58 | [-6.47, +1.27] | 0.2013 | 0.2013 | notsignificant |
| Recall@100 | -5.57 | [-8.89, -2.64] | 0.0003 | 0.0003 | significant |
| Success@1 | -2.21 | [-7.52, +3.10] | 0.5136 | 0.5136 | notsignificant |
| Family Recall@10 | -7.14 | [-10.80, -3.80] | 0.0001 | 0.0001 | significant |

## 4. Per-category nDCG@10 (Q2 view)

Q2's bound is 2.0 points against the current default; B0 has no selected
default, so this table applies the bound descriptively between systems and
claims no gate. `flag` marks a category below -2.00 points.

| Category | n | BM25-only | PoC | Dense-only | PoC - BM25 | Dense - BM25 | Dense - PoC | flag |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| `conceptual` | 15 | 27.88 | 61.80 | 62.23 | +33.91 | +34.35 | +0.44 |  |
| `cross_language` | 21 | 30.17 | 45.07 | 64.56 | +14.90 | +34.39 | +19.49 |  |
| `exact_identifier` | 40 | 34.07 | 30.04 | 19.83 | -4.03 | -14.24 | -10.21 | **Q2** |
| `exploratory` | 7 | 29.35 | 64.30 | 59.89 | +34.95 | +30.54 | -4.42 | **Q2** |
| `filename_partial` | 28 | 9.64 | 14.00 | 12.18 | +4.36 | +2.54 | -1.82 |  |
| `known_item` | 41 | 21.49 | 22.55 | 13.45 | +1.07 | -8.03 | -9.10 | **Q2** |
| `mixed_semantic_metadata` | 29 | 34.22 | 33.83 | 34.10 | -0.39 | -0.13 | +0.26 |  |
| `needle_in_haystack` | 45 | 43.74 | 46.40 | 34.86 | +2.66 | -8.88 | -11.54 | **Q2** |

## 5. Q3 candidate coverage (Recall@100)

Q3 asks for Recall@100 >= 0.95 on known-item, identifier and needle slices.
This is a B0 baseline report, so the table is evidence, not a gate claim.

| Slice | BM25-only | PoC hybrid | Dense-only |
|---|---:|---:|---:|
| `known_item` | 69.51 | 70.73 | 60.75 |
| `exact_identifier` | 72.50 | 72.50 | 52.50 |
| `needle_in_haystack` | 57.52 | 60.66 | 59.11 |

## 6. Unjudged top-20 disclosure

A returned document with no judgment row is unjudged, never grade 0; an
explicit 0 is judged. `unjudged_rate` is the fraction of returned slots at
k = 20 without a judgment.

| System | Returned rows | Judged | Unjudged | Unjudged rate | Explicit 0 |
|---|---:|---:|---:|---:|---:|
| BM25-only | 3902 | 3889 | 13 | 0.33 % | 3318 |
| PoC hybrid | 3995 | 3994 | 1 | 0.03 % | 3068 |
| Dense-only | 3995 | 3995 | 0 | 0.00 % | 3065 |

## 7. Analysis

The evaluated population is **226 of 264** dev queries. The 38 `code_search` queries are `code_enabled` and the shipped default does not index source code (ADR-0024), so they leave the population instead of being scored 0. The 96 recorded exclusions (D-0133) are not in the set at all.

**18 filtered queries return no document** (the evaluator's `queries without results`), the known WP-3.4 metadata gap: they are scored 0 inside `mixed_semantic_metadata`, so that category's absolute number understates the engine. Every other system shares the same population.

PoC hybrid beats BM25-only by **+5.20 points** weighted nDCG@10 [+2.18, +8.39], so the RRF hybrid keeps the ranking default; dense-only is **+4.36** [+0.05, +8.82] against BM25 and -0.84 against PoC, a tie, so it does not replace the hybrid.

The Q2 flags are the Q1 lane's targets: PoC loses `exact_identifier` to BM25-only while gaining `exploratory` and `conceptual`; dense-only loses `known_item` and `needle_in_haystack` to both. No Q3 gate is claimed: no system reaches Recall@100 0.95 on the known-item, identifier or needle slice, so candidate coverage, not fusion, is the constraint.

`dirty: true` on the evaluated commit is this untracked results directory itself; the runner refuses any other work-tree change. Unjudged top-20 is 0.00-0.33 %, so a delta here is not an artifact of missing judgments (the `sdc-v1` baseline ran at 82-89 % unjudged).

## 8. Reproduction

- Runs: `b0-poc-lexical`, `b0-poc-cpu`, `b0-dense-only` under this directory.
- Comparisons: `compare-poc-vs-bm25`, `compare-dense-vs-bm25`, `compare-dense-vs-poc`.
- Unjudged counts: `b0-*-unjudged.json`.
- Regenerate this file: `python summarize.py`.
