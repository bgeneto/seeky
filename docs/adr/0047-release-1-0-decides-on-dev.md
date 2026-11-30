# ADR-0047 — Release 1.0 decides on `dev`; the SDC `test` split stays sealed

- **Status:** Accepted (maintainer decision, 2026-11-30)
- **Date:** 2026-11-30
- **Related:** [methodology](../benchmarks/methodology.md) §2.3, §8.2;
  [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) §4.11 (R21);
  [SPEC-0004](../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.6 (R24);
  [ADR-0017](0017-spec-and-benchmark-driven-development.md),
  [ADR-0029](0029-autonomous-agent-operation.md),
  [ADR-0030](0030-lexical-engine-and-analyzer.md),
  [ADR-0031](0031-filename-index.md),
  [ADR-0034](0034-dense-vector-index-and-quantization.md),
  [ADR-0035](0035-fusion-default.md),
  [ADR-0043](0043-default-text-embedding-model.md);
  decision log D-0136

## Context

The methodology makes the SDC `test` split the deciding dataset: every
product default passes Stage C, a one-time confirmation on `test` (§2.3,
§8.2). On `sdc-v1`, 82–89 % of the panel's top-20 `test` results were
unjudged, so SPEC-0004 §5.6 requires a depth-20 `test` pool, with new
judgments, before any decision rests on `test`.

That pool cannot be built today. `seeky-bench eval --split test` runs only
as a predeclared confirmation (SPEC-0003-R21), and pooling is not a decision
(D-0136). Unblocking it means a new `pool` purpose in `seeky-bench`, then a
full review and adjudication cycle over the `test` pool, of the size that
`dev` needed for `sdc-v2` (thousands of pairs), and then publishing
`sdc-v2.1`. Until then, every Stage C and every provisional default (ADR-0030,
0031, 0034, 0035, 0043) waits.

The `dev` split of `sdc-v2` is ready: 264 queries, a depth-20 pool with
`pool_unjudged: 0`, and verified or adjudicated judgments (ADR-0026). The
maintainer decided that the 1.0 release will not wait on the `test` pool.

## Decision

1. **Release 1.0 decisions rest on `sdc-v2` `dev`.** Stage C ("Confirmation")
   for 1.0 runs on the full `dev` split of the current SDC judgment set,
   plus any public set already wired into `seeky-bench`. No new public-set
   work is required for it. The Q gates (Q1 significance, Q2 no category
   regression) are judged on `dev` with the methodology's paired statistics
   and 95 % confidence intervals. A difference inside the CI is a tie.

2. **The `test` split stays sealed.** No 1.0 decision reads it.
   `test_exposure` stays `unexposed`. The SPEC-0003-R21 guard is unchanged and
   still refuses any `test` run without a confirmation. No `pool` purpose is
   added for 1.0.

3. **The `test` pool and `sdc-v2.1` leave the 1.0 critical path.** They become
   optional post-1.0 work: a held-out audit of the 1.0 defaults. Nothing in
   Phases 1–9 depends on them. D-0136's options stay available for that audit.

4. **Provisional defaults can become final on `dev`.** An ADR that waits only
   on "Stage C on `test`" (ADR-0030, 0031, 0034, 0035, 0043) is confirmed by a
   Stage C run on `dev` under decision 1, through a new ADR or decision-log
   entry, as ADR-0029 allows.

5. **Guarding against overfitting to `dev`.** Because `dev` both selects and
   confirms:
   - candidates and their configurations are predeclared before the Stage C
     run, and Stage C does no further tuning;
   - each report and ADR that rests on this rule states "decided on `dev`
     only; no held-out confirmation (ADR-0047)";
   - claims of "better" or "faster" in user-facing text still need a
     committed report (AGENTS.md §7) and name the split.

6. **Scope.** This rule covers release 1.0. Using the `test` split again for a
   decision, or adopting a new held-out set, needs a new ADR.

## Consequences

- Positive: Stage C and every waiting default unblock now; no new tooling, no
  `test` review cycle, and no model API cost for a `test` pool before 1.0.
- Negative: 1.0 defaults have no independent held-out confirmation, so the
  risk of over-tuning to `dev` is higher. Decision 5 limits that risk and
  reports it; it does not remove it.
- The methodology's §2.3 and §8.2 now point to this ADR for 1.0. SPEC-0004
  §5.6 needs no change: it requires the `test` pool only before a decision
  rests on `test`, and none does.
- Forbidden for 1.0: any `test` read, including a "quick look"; tuning in
  Stage C; reporting a `dev` result as a held-out result.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Add a `pool` purpose and build the `test` pool (D-0136 option a) | Correct, but needs a full `test` review and adjudication cycle before any confirmation; the maintainer chose not to block 1.0 on it. It stays available after 1.0 |
| Confirm on `test` without a pool | 82–89 % of top-20 results were unjudged on `sdc-v1`; the comparison would be meaningless |
| Run the panel under a fake confirmation (D-0136 option b) | Exposes `test` without a decision and breaks the SPEC-0003 audit trail |
| Replace SDC with public benchmarks | Loses Portuguese files, file types and filter queries; new license checks; starts over |

## Evidence

[`sdc-v2`](../../bench/qrels/sdc/sdc-v2/) `dev` publication (264 queries,
`pool_unjudged: 0`) and the B0 re-baseline on it
([report](../benchmarks/results/2026-11-30-baseline-b0/report.md)); decision
log D-0136 for the `test` guard.
