# 2026-11-30 — sdc-s: eval sdc-s Dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `a5082bedb6f3ab116748dbc69e6761ce181a3068` |
| Config hash | `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v2`; fingerprint: `148a2e5293620d4cf457680571e8b3fc647c964f211853a46b4ad177f98e0a00`.
- System: `q1-default`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --judgment-set sdc-v2 --system-id q1-default --limit 100 --seed seeky-eval-v1`.

## 2. Results

### Quality

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| q1-default | 0.456632 | 0.403935 | 0.491279 | 0.450687 | 0.504695 | 0.529573 | 0.509037 |

| Category | nDCG@10 |
|---|---:|
| conceptual | 0.617957 |
| cross_language | 0.450687 |
| exact_identifier | 0.477680 |
| exploratory | 0.643018 |
| filename_partial | 0.139995 |
| known_item | 0.504338 |
| mixed_semantic_metadata | 0.338336 |
| needle_in_haystack | 0.615310 |

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Benchmark evidence only

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --split dev --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --judgment-set sdc-v2 --system-id q1-default --limit 100 --seed seeky-eval-v1`.
- Commit: `a5082bedb6f3ab116748dbc69e6761ce181a3068`.
- Config hash: `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8`.
- Artifacts: run=`run.trec`, config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

