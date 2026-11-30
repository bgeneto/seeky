# lexical bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | sdc-smoke (Dev, limit 100) |
| Corpus hash | `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234` |
| Generated | 2026-11-30T14:23:00Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 2.
- Command: `seeky-bench lexical --stage screen --candidates <path> --corpus sdc-smoke --split dev --output <path>`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| fts5 | — | 0.5003 | 0.5110 | 0.8408 | 0.4750 |
| fts5-porter | — | 0.4697 | 0.4851 | 0.8470 | 0.4500 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| fts5 | false | 0 | 0 | — | — | 0.82 | 5232.60 | not applicable |
| fts5-porter | false | 0 | 0 | — | — | 0.81 | 18214.50 | not applicable |

### Pareto view

Frontier: fts5

## 3. Analysis

### Budget checks

- fts5: I3 pass; R3 not_measured; S1 pass
- fts5-porter: I3 pass; R3 not_measured; S1 pass

### New-engine margins (methodology section 8.6)

No candidate needs an engine beyond ONNX Runtime.

## 4. Decision and follow-ups

Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) with a confirmation manifest.

## 5. Reproduction

- Raw runs and candidate outputs stay outside the repository and are referenced by hash.
