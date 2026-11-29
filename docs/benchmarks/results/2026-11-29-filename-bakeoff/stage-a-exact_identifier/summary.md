# filename bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | sdc-smoke (Dev, limit 100) |
| Corpus hash | `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234` |
| Generated | 2026-11-29T05:27:08Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 4.
- Command: `seeky-bench filename --stage screen --candidates docs/benchmarks/results/2026-11-29-filename-bakeoff/candidates-exact_identifier.json --corpus sdc-smoke --split dev --output docs/benchmarks/results/2026-11-29-filename-bakeoff/stage-a-exact_identifier`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| fst | — | 0.0608 | 0.0563 | 0.1000 | 0.0500 |
| fts5 | — | 0.0658 | 0.0563 | 0.1000 | 0.0500 |
| sql | — | 0.0000 | 0.0000 | 0.0750 | 0.0000 |
| trigram | — | 0.0875 | 0.0833 | 0.1000 | 0.0750 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| fst | false | 0 | 38145 | — | — | 0.72 | — | not applicable |
| fts5 | false | 0 | 77827 | — | — | 0.16 | — | not applicable |
| sql | false | 0 | 0 | — | — | 0.26 | — | not applicable |
| trigram | false | 0 | 118302 | — | — | 0.02 | — | not applicable |

### Pareto view

Frontier: fst, fts5, sql, trigram

## 3. Analysis

### Budget checks

- fst: R3 not_measured; S1 pass
- fts5: R3 not_measured; S1 pass
- sql: R3 not_measured; S1 pass
- trigram: R3 not_measured; S1 pass

### New-engine margins (methodology section 8.6)

No candidate needs an engine beyond ONNX Runtime.

## 4. Decision and follow-ups

Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) with a confirmation manifest.

## 5. Reproduction

- Raw runs and candidate outputs stay outside the repository and are referenced by hash.
