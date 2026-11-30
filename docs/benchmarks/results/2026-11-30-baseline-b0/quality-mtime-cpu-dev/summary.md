# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `4a020a6a6f807944942aaf87d50e4969fbce18f1` |
| Config hash | `ff833d6a32776079c1193b252eb3dbaa6c1e5e9e396d5e04dced6ccc6ac1b3a6` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `ff833d6a`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003 --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| ff833d6a | 0.293864 | 0.312354 | 0.350318 | 0.024527 | 0.388334 | 0.451936 | 0.325394 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.361589 |
| cross_language | 0.024527 |
| exact_identifier | 0.301527 |
| exploratory | 0.598997 |
| filename_partial | 0.083574 |
| known_item | 0.222095 |
| mixed_semantic_metadata | 0.417739 |
| needle_in_haystack | 0.445386 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003 --require-clean`.
- Commit: `4a020a6a6f807944942aaf87d50e4969fbce18f1`.
- Config hash: `ff833d6a32776079c1193b252eb3dbaa6c1e5e9e396d5e04dced6ccc6ac1b3a6`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

