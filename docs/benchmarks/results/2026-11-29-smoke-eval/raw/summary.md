# 2026-11-29 — sdc-smoke: eval sdc-smoke Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `b1a61b4f7fa0954b17a05f3404d3ee6efa47ea6c` |
| Config hash | `fe55cc5329f8f42de7784ffbab3cd7976a621a27c66a75a36c760c4e7bf88b49` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-smoke`; split `dev`; configuration `default`.
- Corpus hash: `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`; judgment set: `sdc-smoke-v1`; fingerprint: `7f6cd6369ef49a6251a65fcce1ee542c0993792f94350438f36a1ba763bb4821`.
- System: `fe55cc53`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-smoke --split dev --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <output> --require-clean --work-package WP-1.2 --spec SPEC-0003`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| fe55cc53 | — | 0.220418 | 0.329025 | 0.164882 | — | 0.387683 | 0.352976 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.334698 |
| cross_language | 0.164882 |
| exact_identifier | 0.289279 |
| exploratory | 0.396589 |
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

- Run: `seeky-bench --corpus sdc-smoke --split dev --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <output> --require-clean --work-package WP-1.2 --spec SPEC-0003`.
- Commit: `b1a61b4f7fa0954b17a05f3404d3ee6efa47ea6c`.
- Config hash: `fe55cc5329f8f42de7784ffbab3cd7976a621a27c66a75a36c760c4e7bf88b49`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

