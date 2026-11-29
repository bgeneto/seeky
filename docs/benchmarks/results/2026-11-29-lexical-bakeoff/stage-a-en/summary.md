# lexical bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | sdc-smoke (Dev, limit 100) |
| Corpus hash | `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234` |
| Generated | 2026-11-29T04:38:53Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 8.
- Command: `seeky-bench lexical --stage screen --candidates docs/benchmarks/results/2026-11-29-lexical-bakeoff/candidates-en.json --corpus sdc-smoke --split dev --output docs/benchmarks/results/2026-11-29-lexical-bakeoff/stage-a-en`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| fts5 | — | 0.3375 | 0.3581 | 0.4633 | 0.3500 |
| fts5-nofold | — | 0.3375 | 0.3581 | 0.4633 | 0.3500 |
| fts5-porter | — | 0.3220 | 0.3378 | 0.4696 | 0.3250 |
| fts5-trigram | — | 0.3328 | 0.3456 | 0.4633 | 0.3250 |
| tantivy-en-stem-stop | — | 0.2946 | 0.3175 | 0.4717 | 0.3000 |
| tantivy-plain | — | 0.2941 | 0.3144 | 0.4112 | 0.3000 |
| tantivy-pt-plain | — | 0.2941 | 0.3144 | 0.4335 | 0.3000 |
| tantivy-pt-stem-stop | — | 0.2896 | 0.3119 | 0.4335 | 0.3000 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| fts5 | false | 0 | 0 | — | — | 0.79 | 12594.40 | not applicable |
| fts5-nofold | false | 0 | 0 | — | — | 0.91 | 12773.50 | not applicable |
| fts5-porter | false | 0 | 0 | — | — | 0.78 | 13052.30 | not applicable |
| fts5-trigram | false | 0 | 0 | — | — | 1.77 | 10299.90 | not applicable |
| tantivy-en-stem-stop | false | 0 | 0 | — | — | 1.93 | 7589.00 | not applicable |
| tantivy-plain | false | 0 | 0 | — | — | 2.46 | 8547.30 | not applicable |
| tantivy-pt-plain | false | 0 | 0 | — | — | 2.31 | 7561.80 | not applicable |
| tantivy-pt-stem-stop | false | 0 | 0 | — | — | 2.68 | 5476.20 | not applicable |

### Pareto view

Frontier: fts5, fts5-nofold

## 3. Analysis

### Budget checks

- fts5: I3 pass; R3 not_measured; S1 pass
- fts5-nofold: I3 pass; R3 not_measured; S1 pass
- fts5-porter: I3 pass; R3 not_measured; S1 pass
- fts5-trigram: I3 pass; R3 not_measured; S1 pass
- tantivy-en-stem-stop: I3 pass; R3 not_measured; S1 pass
- tantivy-plain: I3 pass; R3 not_measured; S1 pass
- tantivy-pt-plain: I3 pass; R3 not_measured; S1 pass
- tantivy-pt-stem-stop: I3 pass; R3 not_measured; S1 pass

### New-engine margins (methodology section 8.6)

No candidate needs an engine beyond ONNX Runtime.

## 4. Decision and follow-ups

Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) with a confirmation manifest.

## 5. Reproduction

- Raw runs and candidate outputs stay outside the repository and are referenced by hash.
