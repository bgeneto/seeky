# 2026-11-29 — mldr-pt: eval mldr-pt Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `acc74b485b46e46ed7dab43e883ee1bd3fd1f7cc` |
| Config hash | `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `mldr-pt`; split `dev`; configuration `default`.
- Corpus hash: `4ebb4f421afa897a35b95b6c0390fea20a4d42b2d0fd114684f41ee9b25f87f3`; judgment set: `mldr-pt-dev`; fingerprint: `471e4f47af3cca3559de978c77736ee5ffdbf4ac5618893fb340b97eb96bb7c9`.
- System: `01b45b0f`; provider: `cpu`.
- Command: `seeky-bench --corpus mldr-pt --split dev --config tools/seeky-bench/configs/chunk-screen-lexical.json --data-dir <data-dir> --output <output> --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 01b45b0f | — | 0.624513 | — | — | — | 0.955000 | 0.529103 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.624513 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus mldr-pt --split dev --config tools/seeky-bench/configs/chunk-screen-lexical.json --data-dir <data-dir> --output <output> --require-clean`.
- Commit: `acc74b485b46e46ed7dab43e883ee1bd3fd1f7cc`.
- Config hash: `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

