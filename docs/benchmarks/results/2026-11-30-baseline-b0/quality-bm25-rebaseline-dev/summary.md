# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `cba0d67f2548b2f967debe935516690b7f2cba3c` |
| Config hash | `ebd070f13a11d8b018d1697c2a0a65340112286963d718e66ba36c88abce3346` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `ebd070f1`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-lexical.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| ebd070f1 | 0.237978 | 0.200957 | 0.322876 | 0.013284 | 0.350961 | 0.352293 | 0.283328 |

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

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-lexical.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.
- Commit: `cba0d67f2548b2f967debe935516690b7f2cba3c`.
- Config hash: `ebd070f13a11d8b018d1697c2a0a65340112286963d718e66ba36c88abce3346`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

