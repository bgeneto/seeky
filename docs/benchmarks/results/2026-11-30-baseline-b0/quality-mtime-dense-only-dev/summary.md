# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `96a59b19db850d65ff9e3b73dc0167da1d18af44` |
| Config hash | `51a7794c1352182951cb6518dcb05bb1ac3b763361d0d195c081a0da11d3cffc` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `51a7794c`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-dense-only.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 51a7794c | 0.280719 | 0.301266 | 0.250983 | 0.231473 | 0.351403 | 0.404074 | 0.293459 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.272288 |
| cross_language | 0.231473 |
| exact_identifier | 0.198338 |
| exploratory | 0.515953 |
| filename_partial | 0.066674 |
| known_item | 0.135077 |
| mixed_semantic_metadata | 0.442438 |
| needle_in_haystack | 0.317695 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-dense-only.json --data-dir <data-dir> --output <output> --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003`.
- Commit: `96a59b19db850d65ff9e3b73dc0167da1d18af44`.
- Config hash: `51a7794c1352182951cb6518dcb05bb1ac3b763361d0d195c081a0da11d3cffc`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

