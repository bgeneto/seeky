# ADR-0086 — One-character numeric filename terms, and a pre-registered re-run of the `Navigational` filename weight

- **Status:** Accepted. Both outcomes are fixed by the pre-registered rules of the maintainer-approved plan (2026-12-08): Decision 1 **adopted**; Decision 2 **adopted, `w = 4`**.
- **Date:** 2026-12-08
- **Amends / Supersedes:**
  - **Decision 1** amends [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md)-R57 (the `Scored` filename mode of [ADR-0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md)) if adopted.
  - **Decision 2** supersedes the **Navigational** row of the [ADR-0054](0054-query-class-weighted-fusion-default.md) class-weight table. That row is now `filename 4 : lexical 1 : dense 1`; every other row stays.
  - [ADR-0085](0085-navigational-filename-fusion-weight.md) stays as it is. Its run is not reinterpreted; this is a new pre-registration.
- **Related:**
  - specs and methodology: [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) R42; [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R11 and R40; [methodology](../benchmarks/methodology.md) §5.5 and §6; [ADR-0047](0047-release-1-0-decides-on-dev.md);
  - plan [`2026-12-08-filename-digit-terms`](../plans/2026-12-08-filename-digit-terms/plan.md);
  - diagnosis [`2026-12-08-fusion-followups-diagnosis`](../benchmarks/results/2026-12-08-fusion-followups-diagnosis/report.md) §3.

## Context

ADR-0085 swept the `Navigational` filename fusion weight `w ∈ {2, 4, 8, 16, 32}`.

- **G1–G4 passed for every arm:**
  - the `sdc-v3` dev `Navigational` subset gained +4.13 to +12.15 nDCG@10;
  - overall nDCG@10 gained +0.71 to +2.10, with Holm-adjusted p ≤ 0.0076;
  - no non-`Navigational` query changed.
- **G5 failed for every arm**, on two `sdc-smoke-v1` `code_enabled` queries, so nothing was adopted.

**The cause is a tokenizer rule of the `Scored` filename mode, not the weight.**
- `collect_scored_terms` drops every query token shorter than two characters.
- In `go package main func extraction_pipeline_helper_2_002Sum`, the `2` is the only token that tells `Extraction pipeline helper 2.go` from its numbered siblings (`7`, `8`, `10`, `12`, `19`), and it never becomes a term.
- Every sibling then gets the same score, and the R57 tie-break (`modified DESC`) puts the newest, `helper 8`, first.
- `…index_maintenance_module_5_005Clamp` fails the same way.

R57 already restricts a numeric term to an equal token. The two-character floor was written against one-letter noise (`a`, `e`, `o` in pt). For a digit it removes the most discriminating token of a numbered file family.

## Decision

Two decisions, pre-registered here before any measurement. Decision 2 runs only after Decision 1 is adopted.

### Decision 1 — Keep one-character numeric query terms in the `Scored` filename mode

- **The change.** In `FilenameScoring::Scored` (the direct scan and the snapshot-pinned folded table, which share the parser), a query token of exactly one character that is a decimal digit becomes an `Exact` term. It matches only an equal whole token, with IDF weighting like every other term.
- **What does not change:**
  - single letters and other one-character tokens stay dropped;
  - `FilenameScoring::Substring` and `baseline_config` are unchanged.
- **Comparison.**
  - `E1`: the shipped default built from `main` before the change.
  - `E1d`: the same configuration built from the change.
  - Same declared-mtime trees (SPEC-0003-R40); `dev` only. The ranking configuration does not change, so the engine config hash stays the same; each binary gets its own fresh index.
- **Adoption rule:** ADR-0083's correctness-fix rule, plus a latency bound.

  | Gate | Set | Criterion |
  |---|---|---|
  | D1-Q2 | `sdc-v3` dev, default (168) | No category or language slice drops by more than 2.0 nDCG@10 (methodology §5.5) |
  | D1-Δ | `sdc-v3` dev, `sdc-smoke-v1` dev, `sdc-context-dev-v1` dev (default) | Overall Δ nDCG@10 point estimate ≥ 0 on each |
  | D1-L | Filename channel at 100k synthetic files (`filename-screen` scale run of the ADR-0083 scored-filename report, depth 40) | `E1d` p95 ≤ 30 ms, and not more than 10 % above `E1` measured back to back on the same host |

- **Reported, not gated:**
  - the three `code_enabled` sets (`sdc-v3`, `sdc-smoke-v1`, `code-semantic-distill-v1`);
  - every changed query;
  - the paired 95 % CIs (10,000 resamples, seed `20261208`);
  - a channel-only check that ranks the two G5 queries' files in the filename channel alone.
- **Precondition for Decision 2** (a mechanism check, not a quality claim): in the filename channel alone, `Extraction pipeline helper 2.go` and `Index maintenance module 5.go` are rank 1 for their queries under `E1d`. If either is not, Decision 2 does not run and the report says why.

**Outcome of Decision 1 (S1.4): adopted.** [Report](../benchmarks/results/2026-12-08-filename-digit-terms/report.md).

- **Quality.** `E1d` equals `E1` in all nine per-query metrics on all six sets (0 differing pairs), so D1-Q2 and D1-Δ (Δ = 0.00 on `sdc-v3`, `sdc-smoke-v1` and `sdc-context-dev-v1` dev) pass.
- **Latency.** D1-L passes: 100k filename channel p95 10.97 / 10.95 ms, against 18.81 / 17.93 ms for `E1`, interleaved on the same T2 host.
- **Mechanism.** The precondition holds: in the filename channel alone, `doc-code-002` and `doc-code-005` move from rank 3 to rank 1.
- **Consequences.** SPEC-0006 v0.16 R57 stands. The ranking configuration, the engine config hash and the smoke baseline do not change.

### Decision 2 — Re-run the ADR-0085 `Navigational` weight grid on `E1d`

The protocol of ADR-0085 §Decision applies verbatim. The only change is that the baseline is `E1d`, the adopted Decision 1, instead of ADR-0085's E1. The protocol covers:

- the grid `w ∈ {2, 4, 8, 16, 32}`, with `lexical = 1`, `dense = 1`, `k = 60` and every other knob at the shipped default;
- the six sets and configurations;
- class TSVs re-derived from the new `E1d` indexes before any arm runs;
- the determinism control `e1`/`e1b`, the nine metrics, the `1e-9` tolerance and the G3 adjudication;
- the Holm family over the five arms on `sdc-v3` dev with `seeky-bench compare`;
- gates G1–G6 with the same thresholds and populations;
- the selection rule (smallest eligible `w`), the G6 latency protocol, and `rr512` as an informational run;
- the paired bootstrap, 10,000 resamples, seed `20261208`.

| Gate | Criterion (as ADR-0085) |
|---|---|
| G1 | `sdc-v3` dev `Navigational` subset Δ > 0, CI lower bound > 0, Holm p < 0.05 |
| G2 | `sdc-v3` dev overall Δ ≥ 0; no category or language slice drops > 2.0 |
| G3 | No non-`Navigational` query changes (determinism control and adjudication as ADR-0085) |
| G4 | `sdc-smoke-v1` dev Δ ≥ 0; `filename_partial` and `mixed_semantic_metadata` each drop ≤ 2.0 |
| G5 | Each guard set's `Navigational` subset Δ ≥ −2.0; no subset query loses Success@1 or > 0.10 nDCG@10 |
| G6 | `sdc-s` Hybrid cold p95 of the selected arm ≤ 1.10 × `E1d` |

**On adoption:**
- `FusionConfig::default()`'s `Navigational` row becomes `filename w : lexical 1 : dense 1`;
- the engine config hash changes, and the smoke baseline is rebased;
- SPEC-0010-R42 names this ADR;
- the physical-T1 confirmation of G6 is queued for the maintainer.

**Outcome of Decision 2 (S2.3): adopted, `w = 4`.** [Report](../benchmarks/results/2026-12-08-navigational-filename-weight-rerun/report.md).

- **Determinism.** `e1d` and `e1db` agree on every query and metric of all six sets.
- **G1–G5 pass for every arm.**
  - On `sdc-v3` dev, the `Navigational` subset gains +4.13 (`w = 2`) to +12.15 (`w = 32`), and the whole set gains +0.71 to +2.10 nDCG@10, with Holm-adjusted p ≤ 0.0076.
  - No category or language slice drops, and no non-`Navigational` query changes in any metric.
  - Smoke default gains +0.99 to +1.30.
  - The two code queries that failed G5 under ADR-0085 keep nDCG@10 1.000 and Success@1 at every weight.
- **Selection.** `b = 32` (subset 78.28). The smallest eligible arm is `w = 4` (74.13; `b − w4` [−1.54, +10.60] includes 0).
- **G6 passes.** Hybrid cold S2 p95 is 26.60 ms against 26.66 ms for `e1d` (T1-emulated, CPUs 0–7, 30 repetitions). This is exploratory and not budget-eligible, because the quiet window was not verified.
- **Effect of `w = 4` on `sdc-v3` dev.** Overall +1.38 [+0.64, +2.25]; `Navigational` subset +8.00 [+4.39, +12.02]; `filename_partial` +10.16; `mixed_semantic_metadata` +6.68.
- **`rr512`, informational:** +0.30 [−0.08, +0.79], a tie.

## Consequences

- `FusionConfig::default()` sets the `Navigational` row to `filename 4.0, lexical 1.0, dense 1.0, visual 1.0`. The ranking config hash changes to `1bd2f9e45ae6653ee274d0927a56bf0d4d0129a7c303364b3044c9e0df2e5726`, so the PR carries `smoke-rebaseline: ADR-0086`. SPEC-0010 v0.9 R42 names this ADR.
- G6 on physical T1 hardware is queued for the maintainer.
- **Disclosure** (ADR-0047): both decisions are taken on `dev` only. The `Navigational` populations are small (ADR-0085: 29, 8, 7, 3, 4) and template-generated, so the results are exploratory.
- A query with a stray digit (`relatório 2 trimestre`) gains a filename term. IDF keeps a frequent digit cheap, and D1-Q2 and the changed-query list watch for regressions.
- **Forbidden:**
  - changing either decision's sets, gates, grid or rules after a measurement has run;
  - reading or tuning on `test`.

## Alternatives considered

- **Keep a snake_case or camelCase code identifier alone from making a query `Navigational`.** This changes the analyzer's class contract for every code query and moves queries between classes, which G3 cannot hold fixed. The digit rule is local to one channel.
- **Leading-zero equivalence (`002` = `2`).** The discriminating digit already appears on its own in both failing queries. Leading-zero folding widens matching everywhere, with no case in the sets.
- **Keep every one-character token.** One-letter pt function words (`a`, `e`, `o`) would match most names, collapse IDF, and add work.
- **Split compact date numerals (`202610` → `2026`, `10`).** The diagnosis report §2 records three `sdc-context-dev` queries it might help: too few for a rule, and outside this ADR.

## Evidence

- Mechanism: [`2026-12-08-fusion-followups-diagnosis`](../benchmarks/results/2026-12-08-fusion-followups-diagnosis/report.md) §3; ADR-0085 report, G5 per-query table.
- Decision 1 outcome: [`2026-12-08-filename-digit-terms`](../benchmarks/results/2026-12-08-filename-digit-terms/report.md).
- Decision 2 outcome: [`2026-12-08-navigational-filename-weight-rerun`](../benchmarks/results/2026-12-08-navigational-filename-weight-rerun/report.md). Its pre-registered configurations, classes, and command lines are in the same folder.
