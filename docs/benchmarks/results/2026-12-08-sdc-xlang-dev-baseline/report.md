# 2026-12-08 — sdc-s: cross-language baseline on sdc-xlang-dev-v1

| Field | Value |
|---|---|
| Plan | `2026-12-08-sdc-xlang-dev-set` (S4.2) |
| Hypothesis | Fusion's loss to dense on cross-language queries holds on a larger, verified set. |
| Gate(s) | none (diagnostic) |
| Decision | Gap confirmed |
| Commit | `ee7b55e4` (configs unchanged since; `seeky-bench` built at `377767da`) |
| Hardware tier | not measured (quality only) |

## 1. Setup

- Dataset: `sdc-s`, split `dev`, judgment set `sdc-xlang-dev-v1` (156 queries; frozen, dev-only; see its README).
- Systems, on the S2.1 indexes:
  - lexical only and dense only: `2026-12-08-declared-mtime-baseline/configs/only-lexical.json` and `only-dense.json`;
  - fused, the shipped default (ADR-0086): `2026-12-08-navigational-filename-weight-rerun/configs/nav-w4.json`.
- CIs: 95 %, paired bootstrap over queries, 10,000 resamples, seed 7.
- `unjudged_rate_10` is 0.0 for all three systems.

## 2. Results

### Quality

| Slice | Queries | Lexical nDCG@10 | Dense nDCG@10 | Fused nDCG@10 | Fused − dense (95 % CI) | Recall@100 dense / fused |
|---|---:|---:|---:|---:|---|---|
| All | 156 | 0.00 | 40.32 | 21.38 | −18.94 (−21.76, −16.34) | 57.88 / 53.21 |
| pt → en | 78 | 0.00 | 47.23 | 26.66 | −20.56 (−24.46, −16.83) | 65.32 / 61.16 |
| en → pt | 78 | 0.00 | 33.41 | 16.09 | −17.32 (−21.35, −13.47) | 50.44 / 45.26 |
| Half A | 86 | 0.00 | 37.09 | 19.34 | −17.75 (−21.57, −14.20) | |
| Half B | 70 | 0.00 | 44.29 | 23.89 | −20.41 (−24.53, −16.29) | |

MRR@10: dense 63.81, fused 27.37.

Candidate gates from the diagnosis, on this set's top 10s (the share of cross-language queries each would catch):

| Gate | Cross-language queries flagged |
|---|---:|
| Zero lexical/dense top-10 overlap | 69 / 156 |
| Different dominant language in the two top-10s | 89 / 156 |

### Performance

Not measured; no runtime path changed.

## 3. Analysis

- **Lexical:** the channel finds nothing relevant (nDCG@10 0.00, Recall@100 0.9). It returns query-language documents, which the rubric grades 0.
- **Fused:** RRF puts those documents ahead of dense's hits, so fusion halves the score of dense alone. The CIs exclude zero in both directions and both halves.
- **The size of the gap:** −18.9 points matches the city-anchored subset of `sdc-v3` (fused 38.07 vs dense 69.80; plan D3). It is not a judgment artifact.
- **The gates:**
  - neither flags most cross-language queries (44 % and 57 %);
  - on the monolingual sets the language gate flagged 31 of 222 queries (14 %);
  - a gate based on the top-10 alone is weak; a query-language signal is the next thing to test.

## 4. Decision and follow-ups

- The cross-language gap is real and large. The set is the dev evidence for the fix.
- **Follow-up (next plan):** route cross-language queries away from the lexical channel's language. Select on half A, confirm on half B, and check the monolingual sets for regressions.

## 5. Reproduction

- Set: `bench/qrels/sdc/sdc-xlang-dev-v1/`.
- Run, for each system: `seeky-bench eval --corpus sdc-s --split dev --judgment-set sdc-xlang-dev-v1 --config <config> --data-dir <index> --output <out>`.
- The per-query results stay outside the repository. The CIs come from `results.json` `quality.per_query[].metrics.ndcg_10`.
