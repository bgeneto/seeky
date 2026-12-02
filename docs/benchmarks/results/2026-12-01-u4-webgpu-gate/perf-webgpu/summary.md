# 2026-12-01 — sdc-s: perf sdc-s T2

| Field | Value |
|---|---|
| Work package / spec | WP-1.6 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `2c7b20a8019972c84eaded367b918b7df92c6f32` |
| Config hash | `d3df79a3f8ecd27130658f9b8767dd1a460c03991206f4e07f1ad90a345068ac` |
| Hardware tier | T2 |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v1`; fingerprint: `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- System: `d3df79a3`; provider: `webgpu`.
- Command: `seeky-bench --corpus sdc-s --config tools\\seeky-bench\\configs\\webgpu-bekko.json --data-dir <data-dir> --output <output> --suite all --tier T2 --repetitions 10`.

## 2. Results

### Quality

Not measured in this run.

### Performance

| System | S1 p95 | S2 p95 | S3 p95 | passages/s | RSS idle | RSS peak | disk/1M | download |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| d3df79a3 | — | — | — | 339.414739 | 658075648.000000 | 917274624.000000 | 72344631831.255981 | — |

- Warning: startup.os_cache uncontrolled: the OS page cache was not flushed
- Warning: indexing.samples is 1: one bulk run; extraction and embedding share one timed pass
- Warning: time_to_searchable measures a single changed file indexed explicitly (watching off, no debounce)
- Warning: resources.page_cache_bytes unavailable: the OS exposes no per-index page-cache figure to the harness
- Warning: distribution unavailable: no installer package is part of this run
- Warning: ocr unavailable: no OCR pack is installed
- Warning: visual unavailable: no visual pack is installed
- Warning: energy unavailable: energy is not measurable by the harness
- Warning: not budget-eligible: tier T2 never verifies a budget
- Warning: not budget-eligible: quiet window not verified (exploratory run)

### Pareto view

Not generated

## 3. Analysis


## 4. Decision and follow-ups

- Status: `NotApplicable`.
- Not budget-eligible: 2 reason(s) listed in performance.warnings

## 5. Reproduction

- Run: `seeky-bench --corpus sdc-s --config tools\\seeky-bench\\configs\\webgpu-bekko.json --data-dir <data-dir> --output <output> --suite all --tier T2 --repetitions 10`.
- Commit: `2c7b20a8019972c84eaded367b918b7df92c6f32`.
- Config hash: `d3df79a3f8ecd27130658f9b8767dd1a460c03991206f4e07f1ad90a345068ac`.
- Artifacts: config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

