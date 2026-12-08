# filename bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | sdc-s (Dev, limit 100) |
| Corpus hash | `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` |
| Generated | 2026-12-07T23:32:22Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 3.
- Command: `seeky-bench filename --stage screen --candidates <path> --corpus sdc-s --judgment-set sdc-v3 --split dev --output <path>`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| sql-scored | 0.1659 | 0.1573 | 0.1435 | 0.3551 | 0.0714 |
| sql-substring | 0.0051 | 0.0033 | 0.0053 | 0.0318 | 0.0000 |
| trigram | 0.1770 | 0.1693 | 0.1685 | 0.4273 | 0.0952 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| sql-scored | false | 0 | 0 | — | — | 0.86 | — | not applicable |
| sql-substring | false | 0 | 0 | — | — | 5.85 | — | not applicable |
| trigram | false | 0 | 5017185 | — | — | 3.10 | — | not applicable |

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
