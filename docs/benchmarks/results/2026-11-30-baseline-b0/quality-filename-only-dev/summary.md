# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `cba0d67f2548b2f967debe935516690b7f2cba3c` |
| Config hash | `a9bc2b73fbdd58675995a9d3efc400e542519317175c68da9486cc645a0642ad` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `a9bc2b73`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-filename-only.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| a9bc2b73 | 0.014734 | 0.001617 | 0.027875 | 0.029412 | 0.000000 | 0.012911 | 0.020704 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.004021 |
| cross_language | 0.029412 |
| exact_identifier | 0.000000 |
| exploratory | 0.060572 |
| filename_partial | 0.000000 |
| known_item | 0.000000 |
| mixed_semantic_metadata | 0.000000 |
| needle_in_haystack | 0.038994 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-filename-only.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --require-clean`.
- Commit: `cba0d67f2548b2f967debe935516690b7f2cba3c`.
- Config hash: `a9bc2b73fbdd58675995a9d3efc400e542519317175c68da9486cc645a0642ad`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

