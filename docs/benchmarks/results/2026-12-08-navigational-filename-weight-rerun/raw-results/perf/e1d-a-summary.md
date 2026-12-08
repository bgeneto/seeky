# 2026-12-08 — sdc-s: perf sdc-s T1-emulated

| Field | Value |
|---|---|
| Work package / spec | WP-1.6 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `4912c812f17f03a658c5e2ad497dd63668655319` |
| Config hash | `dfdfe96ebae5f1fef2e94fc7b48f87fc3ac399c8a6245fad8b913543f4d3ddeb` |
| Hardware tier | T1-emulated |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `dfdfe96e`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --config docs/benchmarks/results/2026-12-08-navigational-filename-weight-rerun/configs/e1.json --data-dir <data-dir> --output <output> --suite search --stage hybrid --query-cache cold --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 --repetitions 30`.

## 2. Results

### Quality

Not measured in this run.

### Performance

| System | S1 p95 | S2 p95 | S3 p95 | passages/s | RSS idle | RSS peak | disk/1M | download |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| dfdfe96e | — | 26.661535 | — | — | — | — | — | — |

#### Stage latency — hybrid / warm_idle

| Stage | samples | p50 (ms) | p95 (ms) |
|---|---:|---:|---:|
| dedupe | 9660 | 0.463 | 0.622 |
| dense | 9660 | 3.536 | 3.773 |
| document | 9660 | 1.265 | 1.653 |
| filename | 9660 | 0.731 | 1.214 |
| fuse | 9660 | 0.059 | 0.073 |
| hydrate | 9660 | 1.456 | 2.053 |
| length | 9660 | 0.000 | 0.000 |
| lexical | 9660 | 1.637 | 7.810 |
| query_embed | 9660 | 1.265 | 1.886 |

- Warning: query_embedding not measured: suite not requested
- Warning: startup not measured: suite not requested
- Warning: indexing and time_to_searchable not measured: suite not requested
- Warning: interference_ratio not measured: suite not requested
- Warning: resources not measured: suite not requested
- Warning: distribution unavailable: no installer package is part of this run
- Warning: ocr unavailable: the perf suite does not time OCR pages; run `seeky-bench ocr`
- Warning: visual unavailable: no visual pack is installed
- Warning: energy unavailable: energy is not measurable by the harness
- Warning: not budget-eligible: quiet window not verified (exploratory run)

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Not budget-eligible: 1 reason(s) listed in performance.warnings

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --config docs/benchmarks/results/2026-12-08-navigational-filename-weight-rerun/configs/e1.json --data-dir <data-dir> --output <output> --suite search --stage hybrid --query-cache cold --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 --repetitions 30`.
- Commit: `4912c812f17f03a658c5e2ad497dd63668655319`.
- Config hash: `dfdfe96ebae5f1fef2e94fc7b48f87fc3ac399c8a6245fad8b913543f4d3ddeb`.
- Artifacts: config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

