# 2026-11-29 — comparison: paired comparison

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `b5c6d1c04d12f350673d639bc4743f46c02b0a1b` |
| Config hash | `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-smoke`; split `dev`; configuration `default`.
- Corpus hash: `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`; judgment set: `sdc-smoke-v1`; fingerprint: `7f6cd6369ef49a6251a65fcce1ee542c0993792f94350438f36a1ba763bb4821`.
- System: `01b45b0f`; provider: `cpu`.
- Command: `seeky-bench seeky-bench --baseline docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/legacy/results.json --output <output> --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/chars-1200-200/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-128-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-256-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-384-48/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-384-48-nohead/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-512-64/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-128-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-128-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-256-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-256-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-384-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-384-0-header/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-384-64/results.json`.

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

- Run: `seeky-bench seeky-bench --baseline docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/legacy/results.json --output <output> --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/chars-1200-200/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-128-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-256-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-384-48/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-384-48-nohead/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/structure-512-64/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-128-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-128-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-256-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-256-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-384-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-384-0-header/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/sdc-smoke/token-384-64/results.json`.
- Commit: `b5c6d1c04d12f350673d639bc4743f46c02b0a1b`.
- Config hash: `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34`.
- Artifacts: environment=`environment.json`, checksums=`checksums.sha256`.

