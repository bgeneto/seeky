# ADR-0036 — Gate Q4 counts only collapsible duplicates and family recall

- **Status:** Accepted (maintainer decision, 2026-11-29)
- **Date:** 2026-11-29
- **Related:** [methodology](../benchmarks/methodology.md) §5.5 (Q4);
  [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) R28–R33 and §6 gate
  table; [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R8 and §4.4;
  [SPEC-0004](../specs/SPEC-0004-sdc-corpus-and-judgments.md) duplicate-cluster
  kinds; [ADR-0017](0017-spec-and-benchmark-driven-development.md);
  [ADR-0029](0029-autonomous-agent-operation.md); WP-4.5 report
  `docs/benchmarks/results/2026-11-29-near-duplicates/`
  ([PR #81](https://github.com/bgeneto/seeky/pull/81))

## Context

Gate Q4 (methodology §5.5) reads: *duplicate rate@10 ≤ 5 % on the
duplicate-heavy slice, with Recall@10 not lower*. SPEC-0003 §4.4 computes that
duplicate rate from the union-find of **every** SPEC-0004 duplicate-cluster
kind (`exact_byte`, `exact_text`, `near_duplicate`, `version`,
`scanned_variant`), and Recall@10 counts each judged document ID separately.

SPEC-0010-R29 deliberately forbids the engine to collapse two documents whose
recorded extension differs or which belong to a labeled version group: a
`.md` must not hide the `.pdf` scan that may carry figures the text lost, and
an older contract version must stay visible next to the newer one.

The WP-4.5 measurement on `sdc-smoke` dev (24 duplicate-heavy queries) showed
the two definitions cannot both hold:

| system | Recall@10 | dup rate@10 | family Recall@10 |
|---|---:|---:|---:|
| no dedupe | 0.4772 | 27.08 % | 0.5851 |
| exact + SimHash ≤ 12 | 0.3957 | 15.42 % | 0.5851 |

- Every duplicate left in the top 10 after the strongest configuration is a
  kind R29 forbids collapsing: same text in another extension (`exact_text`),
  a text document and its scan (`scanned_variant`), or a labeled `version`.
  Q4's 5 % is unreachable without breaking R29.
- The literal Recall@10 falls only because the qrels grade both copies of a
  duplicate pair as separate positives; hiding one copy "loses" a hit although
  no relevant content is lost. Counting each duplicate family once leaves
  recall unchanged.

The gate's intent — do not show useless copies, and do not lose relevant
content — is sound; its definition measured something else. This is a
gate-definition conflict, not a missed budget, and it is not resolved by
tuning thresholds.

## Decision

1. **Q4 is redefined** (methodology §5.5 and the SPEC-0010 gate table):

   > **Q4** — Collapsible duplicate rate@10 ≤ 5 % on the duplicate-heavy slice,
   > with family Recall@10 not lower than the same system with dedupe off.

2. **Collapsible duplicate rate@k.** Over the first `k` unique document IDs, a
   document is *redundant* when an earlier document in that list forms a
   **collapsible pair** with it; the value is `redundant / returned` (0 when
   nothing is returned). Two documents form a collapsible pair when all of
   these hold:
   - they share at least one SPEC-0004 cluster of kind `exact_byte`,
     `exact_text`, or `near_duplicate`;
   - their recorded file extensions (lowercase, without the dot) are equal;
   - they share no `version` cluster.

   `scanned_variant` and `version` clusters never make a pair collapsible.
   Pairs are evaluated directly, not through a transitive union-find, so a
   chain cannot join two documents that R29 keeps apart. The size-ratio and
   SimHash thresholds of R29 are **not** part of the metric: they are the
   mechanism under test, and putting them in the metric would make the gate
   pass by construction.

3. **Family Recall@k.** Duplicate families are the union-find of all SPEC-0004
   cluster kinds (unchanged from SPEC-0003 §4.4). Each family, and each
   document outside any family, is one target whose grade is the best grade of
   its members. Family Recall@k is the number of positive targets with at
   least one member among the first `k` unique documents, divided by the
   number of positive targets (0 when there are none).

4. **The duplicate-heavy slice is unchanged**: queries with at least one
   positive judged document in a nontrivial family (SPEC-0003 §4.4).

5. **The existing metrics stay.** `DuplicateRate@k` over all kinds and the
   literal Recall@10 are still computed and reported beside the Q4 metrics, so
   the residual of non-collapsible duplicates stays visible; they no longer
   decide Q4.

6. **SPEC-0003 gains R33** (§4.4) for the two metrics, owned by `seeky-eval`.
   Until R33 is implemented, Q4 may be reported only from a harness that
   computes these definitions exactly and says so; it cannot be claimed as
   passed by `seeky-bench`.

7. **R29 is unchanged.** Collapsing across extensions or inside version groups
   remains forbidden; changing that needs its own ADR and a representation-level
   identity (for example a scan-to-text link), never a wider SimHash threshold.

## Consequences

- Q4 measures what the engine is allowed to do. The 5 % threshold, the split
  (`sdc-test`), the tier (T1 CPU-only), and the baseline (B3) are unchanged.
- Duplicates that R29 keeps visible (cross-format copies, scans, versions) no
  longer count against the gate. The plain duplicate rate stays in every
  report, so a corpus where these dominate the top 10 is still visible to
  reviewers; reducing them is a product question for a future ADR, not a Q4
  failure.
- The recall clause no longer penalizes hiding a copy whose content another
  shown family member carries, and still fails when a collapse hides a family
  whose content is not otherwise shown.
- Follow-up: implement SPEC-0003-R33 in `seeky-eval` with the reference
  fixtures named in the spec, then let WP-4.5's escalation and WP-4.12 use it.
  The WP-4.5 report's family-aware analysis is a harness preview of the same
  definitions and is not re-labeled as a gate pass.
- Forbidden: putting mechanism thresholds (SimHash distance, size ratio) into
  the Q4 metric, or claiming Q4 from the all-kinds duplicate rate.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Relax R29 so `.md`/`.pdf` copies and scans collapse | Changes product behavior: users lose a variant that may carry figures, layout, or a signature the text lacks; needs a representation identity the index does not record |
| Keep Q4 as written and record it as missed | The gate cannot pass under R29 on any corpus with cross-format or versioned duplicates, so it would never inform a decision |
| Fix the qrels so each family is judged once | Repairs only the recall clause, not the 5 % threshold, and rewrites frozen judgment sets |
| Put R29's size-ratio and SimHash thresholds in the metric | Makes the metric agree with the mechanism by definition; the gate would stop testing anything |

## Evidence

- WP-4.5 near-duplicate report:
  `docs/benchmarks/results/2026-11-29-near-duplicates/report.md` §2.2, §3.1,
  §3.2 (residual by kind; literal versus family recall).
- Maintainer decision recorded as
  [D-0077](../archive/plans/decision-log.md#d-0077---q4-gate-definition-versus-spec-0010-r29-2026-11-29).
