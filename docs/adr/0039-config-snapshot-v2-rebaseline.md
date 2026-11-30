# ADR-0039 — The v2 config-snapshot schema re-baselines the WP-1.8 smoke gate

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029)
- **Date:** 2026-11-30
- **Related:** [SPEC-0002](../specs/SPEC-0002-engine-api.md) v2 §10 and R41;
  [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R19-R21;
  [smoke-gate activation](../benchmarks/smoke-gate-activation.md);
  [B0 performance report](../benchmarks/results/2026-11-30-baseline-b0/report.md);
  decision log D-0091; WP-4.3, WP-1.8

## Context

The WP-1.8 smoke gate compares a candidate against a committed `sdc-smoke-v1`
baseline and fails closed with `INPUT_MISMATCH` when
`baseline.system.config_hash` differs from the candidate's. The hash is computed
from the canonical `EngineConfigSnapshot`.

SPEC-0002 v2 (Accepted, delegated, D-0091) adds a second snapshot schema. Schema
2 carries the progressive-search ranking object and the declared telemetry
schema-2 names; R41 freezes the v1/v1.1 search results, commands, and goldens
and declares exactly three versioned changes: telemetry schema 2, snapshot
schema 2, and `EngineError::SearchBusy`. WP-4.3 (PR #95) implements those
changes. Its v1/v1.1 goldens and search payloads are unchanged, but every schema
1 config hash necessarily changes, so the smoke gate refuses the run before it
compares rankings.

The gate's own re-baseline path exists for exactly this case: a standalone
`smoke-rebaseline: ADR-NNNN` line in the PR body plus the maintainer-applied
`smoke-rebaseline` label, and `seeky-bench compare --allow-config-change ADR-NNNN`.
It still enforces a clean candidate and repeat run with equal config hashes, the
current `main` SHA, the frozen corpus/judgments, and every ranking threshold.

## Decision

1. A schema-version bump declared by an Accepted spec is a permitted
   re-baseline cause. This ADR authorizes the WP-1.8 smoke gate to be
   re-baselined once for `SPEC-0002` v2 schema 2, using
   `smoke-rebaseline: ADR-0039`.
2. Only the config-hash equality may be waived. The gate keeps every other
   rule: both runs clean, candidate and repeat hashes equal, baseline on the
   current `main` SHA, `sdc-smoke-v1` frozen and verified, and the ranking
   threshold unchanged. A candidate that changes ranking behavior still needs
   its own report and ADR; this override is not a behavior waiver.
3. The B0 performance baseline recorded at schema 1
   (`docs/benchmarks/results/2026-11-30-baseline-b0/`) stays valid for the
   numbers it measured, but its config hashes must not be compared with
   schema-2 runs. The next perf comparison starts a schema-2 baseline; no
   measured value is re-labelled.
4. The re-baseline is recorded in the smoke-gate evidence and the PR, with
   both hashes and the override, as the workflow already does.

## Consequences

- WP-4.3 can merge without inventing a fake ranking change or keeping a schema-1
  hash that contradicts the Accepted spec.
- The gate remains a behavior gate: a ranking regression still fails, and the
  re-baseline does not touch the 1.0-point threshold.
- One baseline regeneration is required; later PRs compare against the schema-2
  baseline normally.
- Future schema bumps follow the same rule and need their own ADR, not a reuse
  of this one.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the schema-1 hash and add fields without a schema bump | Contradicts SPEC-0002-R41 and makes two incompatible snapshot shapes hash-identical |
| Hash only the ranking-relevant subset, ignoring the schema | Hides a versioned contract change and makes the gate unable to reason about it |
| Disable the config-hash check permanently | Removes the gate's protection against unannounced default changes |
| Gate schema 2 behind a feature flag | The v2 API is the declared transport; a second hash path would be dead code |

## Evidence

- [SPEC-0002](../specs/SPEC-0002-engine-api.md) v2 §10, R41 (the three
  versioned changes), Accepted under ADR-0029.
- WP-4.3 PR: <https://github.com/bgeneto/seeky/pull/95> — the only failing check
  is `INPUT_MISMATCH: the candidate config hash differs from the baseline`; the
  v1/v1.1 goldens are unchanged.
- [B0 performance report](../benchmarks/results/2026-11-30-baseline-b0/report.md)
  (schema 1 baseline; not comparable across the bump).
- Decision log D-0091 (v2 acceptance) and the re-baseline entry added on
  acceptance.
