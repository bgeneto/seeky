# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `4b96cdba656fdf14e7a61d7b68caca20751486ba` |
| Config hash | `51a7794c1352182951cb6518dcb05bb1ac3b763361d0d195c081a0da11d3cffc` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v2`; fingerprint: `148a2e5293620d4cf457680571e8b3fc647c964f211853a46b4ad177f98e0a00`.
- System: `51a7794c`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-dense-only.json --data-dir <data-dir> --output <output> --judgment-set sdc-v2 --work-package WP-1.7 --spec SPEC-0003 --limit 100 --seed seeky-eval-v1`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 51a7794c | 0.333423 | 0.256601 | 0.271381 | 0.645609 | 0.345251 | 0.478714 | 0.359473 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.622334 |
| cross_language | 0.645609 |
| exact_identifier | 0.198338 |
| exploratory | 0.598856 |
| filename_partial | 0.121795 |
| known_item | 0.134534 |
| mixed_semantic_metadata | 0.340972 |
| needle_in_haystack | 0.348599 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-dense-only.json --data-dir <data-dir> --output <output> --judgment-set sdc-v2 --work-package WP-1.7 --spec SPEC-0003 --limit 100 --seed seeky-eval-v1`.
- Commit: `4b96cdba656fdf14e7a61d7b68caca20751486ba`.
- Config hash: `51a7794c1352182951cb6518dcb05bb1ac3b763361d0d195c081a0da11d3cffc`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

