# 2026-11-30 — comparison: paired comparison

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 |
| Hypothesis |  |
| Gate(s) |  |
| Decision | NotApplicable |
| Commit | `4b96cdba656fdf14e7a61d7b68caca20751486ba` |
| Config hash | `ebd070f13a11d8b018d1697c2a0a65340112286963d718e66ba36c88abce3346` |
| Hardware tier | not measured |

## 1. Setup

- Dataset: `sdc-s`; split `dev`; configuration `default`.
- Corpus hash: `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; judgment set: `sdc-v2`; fingerprint: `148a2e5293620d4cf457680571e8b3fc647c964f211853a46b4ad177f98e0a00`.
- System: `ebd070f1`; provider: `cpu`.
- Command: `seeky-bench seeky-bench --baseline docs\\benchmarks\\results\\2026-11-30-sdc-v2-b0\\b0-poc-lexical\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-sdc-v2-b0\\b0-dense-only\\results.json --output <output> --seed seeky-eval-v1`.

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

- Run: `seeky-bench seeky-bench --baseline docs\\benchmarks\\results\\2026-11-30-sdc-v2-b0\\b0-poc-lexical\\results.json --candidate docs\\benchmarks\\results\\2026-11-30-sdc-v2-b0\\b0-dense-only\\results.json --output <output> --seed seeky-eval-v1`.
- Commit: `4b96cdba656fdf14e7a61d7b68caca20751486ba`.
- Config hash: `ebd070f13a11d8b018d1697c2a0a65340112286963d718e66ba36c88abce3346`.
- Artifacts: environment=`environment.json`, checksums=`checksums.sha256`.

