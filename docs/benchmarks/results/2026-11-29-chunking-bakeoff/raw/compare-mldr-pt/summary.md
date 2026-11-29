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

- Dataset: `mldr-pt`; split `dev`; configuration `default`.
- Corpus hash: `4ebb4f421afa897a35b95b6c0390fea20a4d42b2d0fd114684f41ee9b25f87f3`; judgment set: `mldr-pt-dev`; fingerprint: `471e4f47af3cca3559de978c77736ee5ffdbf4ac5618893fb340b97eb96bb7c9`.
- System: `01b45b0f`; provider: `cpu`.
- Command: `seeky-bench seeky-bench --baseline docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/legacy/results.json --output <output> --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/chars-1200-200/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-128-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-384-48/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-384-48-nohead/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-512-64/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/token-128-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/token-256-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/token-384-64/results.json`.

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

- Run: `seeky-bench seeky-bench --baseline docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/legacy/results.json --output <output> --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/chars-1200-200/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-128-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-384-48/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-384-48-nohead/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/structure-512-64/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/token-128-0/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/token-256-32/results.json --candidate docs/benchmarks/results/2026-11-29-chunking-bakeoff/raw/mldr-pt/token-384-64/results.json`.
- Commit: `b5c6d1c04d12f350673d639bc4743f46c02b0a1b`.
- Config hash: `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34`.
- Artifacts: environment=`environment.json`, checksums=`checksums.sha256`.

