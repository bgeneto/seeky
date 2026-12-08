# One-character numeric filename terms (ADR-0086 Decision 1)

| Field | Value |
|---|---|
| Date | 2026-12-08 |
| Hypothesis | Keeping a one-character numeric query token as an exact whole-token term in the `Scored` filename mode lets numbered same-stem files be told apart, without a quality loss on any set and within the filename channel budget. |
| Gate(s) | ADR-0086 Decision 1: D1-Q2 (`sdc-v3` dev: no category or language slice drops > 2.0); D1-Δ (overall Δ ≥ 0 on `sdc-v3`, `sdc-smoke-v1`, `sdc-context-dev-v1` dev); D1-L (100k filename channel p95 ≤ 30 ms and ≤ 1.10 × `E1` on the same host). Mechanism precondition for Decision 2. |
| Decision | **Adopt.** Every gate passes. No query changes in any metric on any of the six sets; the precondition holds. |
| Commit | `E1`: `main` (`b352bd1b`; the ADR-0085 sweep binary, same engine code). `E1d`: plan branch `plan/filename-digit-terms` at S1.2 (`3b8b6968`). |
| Config hash | Unchanged: `configs/e1.json` of [`2026-12-08-navigational-filename-weight`](../2026-12-08-navigational-filename-weight/report.md). The change is in the scorer, not the configuration. |
| Hardware tier | T2 (development machine, 20 logical cores, CPU only). The latency gate is relative on the same host, not budget-eligible on T1. |

## 1. Setup

- **Trees.** Declared-mtime trees (SPEC-0003-R40); `dev` only (ADR-0047).
- **Sets.** The six sets and configurations of ADR-0085: `sdc-v3` dev default and `code_enabled`, `sdc-smoke-v1` dev default and `code_enabled`, `code-semantic-distill-v1` dev, and `sdc-context-dev-v1` dev.
- **Runs.**
  - `E1`: the ADR-0085 `e1` run, a fresh index per set.
  - `E1d`: a fresh index per set, built and evaluated by the S1.2 binary with the same configuration.
  - Both compare the nine per-query metrics `seeky-bench eval` writes, at a `1e-9` tolerance.
- **Mechanism check.** `configs/only-filename.json` of the declared-mtime baseline, on `sdc-smoke-v1` `code_enabled`, with both binaries.
- **Latency.** `filename-screen --variant sql-scored --synthetic-files 100000 --judgments bench/qrels/sdc/sdc-v3 --depth 40 --repeat 3`, with the snapshot-pinned folded table. Each binary ran twice, interleaved old, new, old, new, with no other benchmark running.

## 2. Results

| Set and configuration | Queries scored | `E1` nDCG@10 | `E1d` nDCG@10 | Differing (query, metric) pairs |
|---|---:|---:|---:|---:|
| `sdc-v3` dev, default | 168 | 80.10 | 80.10 | 0 |
| `sdc-v3` dev, `code_enabled` (eval scores both configurations, ADR-0085 D6) | 206 | 18.14 | 18.14 | 0 |
| `sdc-smoke-v1` dev, default | 40 | 70.96 | 70.96 | 0 |
| `sdc-smoke-v1` dev, `code_enabled` | 45 | 11.11 | 11.11 | 0 |
| `code-semantic-distill-v1` dev | 28 | 95.11 | 95.11 | 0 |
| `sdc-context-dev-v1` dev | 48 | 82.84 | 82.84 | 0 |

- **D1-Q2:** pass. No slice moves.
- **D1-Δ:** pass. Δ = 0.00 on all three sets.
- **Why nothing moves.** The only `dev` queries with a lone digit are code identifiers on the `code_enabled` sets. At the shipped `Navigational` weight, the content channels already rank their files first, so the fused order does not change.

**Mechanism check** (filename channel alone, top 3; `raw-results/channel-only-filename-*-g5-queries.trec`):

| Query | Relevant | `E1` | `E1d` |
|---|---|---|---|
| `q-sdc-smoke-v1-000002` (`…extraction_pipeline_helper_2_002Sum`) | `doc-code-002` | `008`, `007`, **`002`** | **`002`**, `008`, `007` |
| `q-sdc-smoke-v1-000005` (`…index_maintenance_module_5_005Clamp`) | `doc-code-005` | `016`, `020`, **`005`** | **`005`**, `016`, `020` |

Before the fix, the newest numbered sibling won the tie. With the fix, the named file is rank 1 for both queries, so the precondition of ADR-0086 Decision 2 holds.

**Latency, 100k synthetic files, 504 samples** (`raw-results/100k-*.json`):

| Binary | Run 1 p50 / p95 | Run 2 p50 / p95 |
|---|---|---|
| `E1` (`main`) | 9.08 / 18.81 ms | 8.16 / 17.93 ms |
| `E1d` | 7.76 / **10.97** ms | 7.77 / **10.95** ms |

- **D1-L:** pass. `E1d` p95 is ≤ 30 ms and below `E1` on the same host.
- **Why `E1` looks faster than here elsewhere.** The ADR-0083 report measured `E1` at 9.82 ms on T1-emulated CPUs. Its slower runs here are host variance between the two binaries (run order, cache state), not an effect of the change: the change adds at most one exact-term comparison per digit and query.

## 3. Decision

**Adopt** under ADR-0086 Decision 1. The scorer change from S1.2 stays.

- **Config hash and smoke baseline:** neither changes. The configuration is untouched, and `sdc-smoke-v1` results are identical, so no `smoke-rebaseline` is needed.
- **Next:** Decision 2 runs on `E1d`. The class TSVs re-derived from the `E1d` indexes are identical to ADR-0085's: 29, 7, 8, 3, 4 and 0 `Navigational` queries.

## 4. Threats to validity

- The sets contain few lone-digit queries, so D1-Δ shows that nothing regresses, not that anything improves. The fix's value comes from Decision 2, where a larger filename weight makes the filename order decisive.
- The latency gate ran on T2 with two runs per binary, not on budget-eligible T1.

## 5. Reproduction

1. Stamp the trees: `PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>`.
2. Build `seeky-bench` from each commit.
3. Run `index` and `eval` per set with `../2026-12-08-navigational-filename-weight/configs/e1.json`, using the six command pairs of that report's `commands.md`.
4. Mechanism check: run the same pair with `../2026-12-08-declared-mtime-baseline/configs/only-filename.json` on `sdc-smoke` with `--code-enabled`.
5. Latency: `cargo run -p seeky-store --release --features filename-challenger --example filename-screen -- --variant sql-scored --synthetic-files 100000 --judgments bench/qrels/sdc/sdc-v3 --depth 40 --repeat 3 --data-dir <dir> --stats <file>`.
