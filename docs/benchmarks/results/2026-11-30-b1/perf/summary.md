# 2026-11-30 — sdc-s: perf sdc-s T1-emulated

| Field | Value |
|---|---|
| Work package / spec | WP-2.12 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `117143cd880fc960dedbdedf6653bc3679437c3b` |
| Config hash | `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8` |
| Hardware tier | T1-emulated |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `dev-queries-only`; fingerprint: `9fbb6f6b65acd3f314e17ac5ea03dada1fa9d211fa3a0bf279da982fad187368`.
- System: `92af5e18`; provider: `cpu`.
- Command: `seeky-bench --corpus sdc-s --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --suite all --stage single --repetitions 30 --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 --work-package WP-2.12 --spec SPEC-0003 --queries 50 --queries-file bench\\qrels\\sdc\\drafts\\sdc-v1\\queries.draft.jsonl`.

## 2. Results

### Quality

Not measured in this run.

### Performance

| System | S1 p95 | S2 p95 | S3 p95 | passages/s | RSS idle | RSS peak | disk/1M | download |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 92af5e18 | — | — | — | 44.223896 | 785915904.000000 | 958935040.000000 | 80217141876.822784 | — |

- Warning: startup.os_cache uncontrolled: the OS page cache was not flushed
- Warning: indexing.samples is 1: one bulk run; extraction and embedding share one timed pass
- Warning: time_to_searchable measures a single changed file indexed explicitly (watching off, no debounce)
- Warning: resources.page_cache_bytes unavailable: the OS exposes no per-index page-cache figure to the harness
- Warning: distribution unavailable: no installer package is part of this run
- Warning: ocr unavailable: no OCR pack is installed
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

- Run: `seeky-bench --corpus sdc-s --config tools\\seeky-bench\\configs\\b0-poc-cpu.json --data-dir <data-dir> --output <output> --suite all --stage single --repetitions 30 --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 --work-package WP-2.12 --spec SPEC-0003 --queries 50 --queries-file bench\\qrels\\sdc\\drafts\\sdc-v1\\queries.draft.jsonl`.
- Commit: `117143cd880fc960dedbdedf6653bc3679437c3b`.
- Config hash: `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8`.
- Artifacts: config_snapshot=`config.snapshot.json`, environment=`environment.json`, checksums=`checksums.sha256`.

