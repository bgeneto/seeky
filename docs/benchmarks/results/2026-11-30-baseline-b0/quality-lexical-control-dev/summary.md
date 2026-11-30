# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `53dc54a81b5955984c462fe56fa4d1369db91341` |
| Config hash | `0d3bab32601c03d1036852541d27262c021c817ac105de6091b7343f65105425` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `0d3bab32`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-lexical-control.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 0d3bab32 | 0.237978 | 0.200957 | 0.322876 | 0.013284 | 0.350961 | 0.352293 | 0.283328 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.130171 |
| cross_language | 0.013284 |
| exact_identifier | 0.561599 |
| exploratory | 0.277765 |
| filename_partial | 0.032038 |
| known_item | 0.419647 |
| mixed_semantic_metadata | 0.000000 |
| needle_in_haystack | 0.530349 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-lexical-control.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.
- Commit: `53dc54a81b5955984c462fe56fa4d1369db91341`.
- Config hash: `0d3bab32601c03d1036852541d27262c021c817ac105de6091b7343f65105425`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

