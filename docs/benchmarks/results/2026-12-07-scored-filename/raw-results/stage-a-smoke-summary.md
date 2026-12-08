# filename bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | sdc-smoke (Dev, limit 100) |
| Corpus hash | `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234` |
| Generated | 2026-12-07T23:32:45Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 3.
- Command: `seeky-bench filename --stage screen --candidates <path> --corpus sdc-smoke --split dev --output <path>`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| sql-scored | — | 0.5573 | 0.6273 | 0.6870 | 0.5750 |
| sql-substring | — | 0.0958 | 0.1608 | 0.7113 | 0.1000 |
| trigram | — | 0.5954 | 0.6729 | 0.8931 | 0.6000 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| sql-scored | false | 0 | 0 | — | — | 0.03 | — | not applicable |
| sql-substring | false | 0 | 0 | — | — | 0.13 | — | not applicable |
| trigram | false | 0 | 118302 | — | — | 0.09 | — | not applicable |

### Pareto view

Frontier: sql-scored, trigram

## 3. Analysis

### Budget checks

- sql-scored: R3 not_measured; S1 pass
- sql-substring: R3 not_measured; S1 pass
- trigram: R3 not_measured; S1 pass

### New-engine margins (methodology section 8.6)

No candidate needs an engine beyond ONNX Runtime.

## 4. Decision and follow-ups

Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) with a confirmation manifest.

## 5. Reproduction

- Raw runs and candidate outputs stay outside the repository and are referenced by hash.
