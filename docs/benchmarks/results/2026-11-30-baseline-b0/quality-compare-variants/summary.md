# 2026-11-30 — comparison: paired comparison

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0010 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `53dc54a81b5955984c462fe56fa4d1369db91341` |
| Config hash | `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `92af5e18`; provider: `cpu`.
- Command: `seeky-bench seeky-bench --baseline docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-poc-rebaseline-dev\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-dense-only-dev\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-filename-only-dev\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-bm25-rebaseline-dev\\results.json --output <output> --seed seeky-eval-v1 --work-package WP-1.7 --spec SPEC-0010`.

## 2. Results

### Quality

Not measured in this run.

### Performance

Not measured in this run.

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Comparison evidence only

## 5. Reproduction

- Run: `seeky-bench seeky-bench --baseline docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-poc-rebaseline-dev\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-dense-only-dev\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-filename-only-dev\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-baseline-b0\\quality-bm25-rebaseline-dev\\results.json --output <output> --seed seeky-eval-v1 --work-package WP-1.7 --spec SPEC-0010`.
- Commit: `53dc54a81b5955984c462fe56fa4d1369db91341`.
- Config hash: `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8`.
- Artifacts: environment=`environment.json`, checksums=`checksums.sha256`.

