# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `cba0d67f2548b2f967debe935516690b7f2cba3c` |
| Config hash | `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `92af5e18`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 92af5e18 | 0.244480 | 0.245173 | 0.302456 | 0.034544 | 0.317523 | 0.378230 | 0.282990 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.351279 |
| cross_language | 0.034544 |
| exact_identifier | 0.356544 |
| exploratory | 0.568512 |
| filename_partial | 0.083067 |
| known_item | 0.248022 |
| mixed_semantic_metadata | 0.000000 |
| needle_in_haystack | 0.451868 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.
- Commit: `cba0d67f2548b2f967debe935516690b7f2cba3c`.
- Config hash: `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

