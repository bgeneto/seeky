# 2026-11-29 — sdc-smoke: eval sdc-smoke Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `b5c6d1c04d12f350673d639bc4743f46c02b0a1b` |
| Config hash | `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-smoke`; split `dev`; configuration `default`.
- Corpus hash: `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`; judgment set: `sdc-smoke-v1`; fingerprint: `7f6cd6369ef49a6251a65fcce1ee542c0993792f94350438f36a1ba763bb4821`.
- System: `01b45b0f`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-smoke --split dev --config tools/seeky-bench/configs/chunk-screen-lexical.json --data-dir <data-dir> --output <output> --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 01b45b0f | — | 0.220418 | 0.328491 | 0.164882 | — | 0.387683 | 0.352976 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.334698 |
| cross_language | 0.164882 |
| exact_identifier | 0.289279 |
| exploratory | 0.394455 |
| filename_partial | 0.261315 |
| known_item | 0.326557 |
| mixed_semantic_metadata | 0.000000 |
| needle_in_haystack | 0.368917 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-smoke --split dev --config tools/seeky-bench/configs/chunk-screen-lexical.json --data-dir <data-dir> --output <output> --require-clean`.
- Commit: `b5c6d1c04d12f350673d639bc4743f46c02b0a1b`.
- Config hash: `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

