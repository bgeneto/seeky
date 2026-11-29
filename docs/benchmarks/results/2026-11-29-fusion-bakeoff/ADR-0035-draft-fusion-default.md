# ADR-0035 — Fusion default after the WP-4.7 bake-off (draft)

> **Draft for the orchestrator.** This file lives beside the evidence so the
> WP-4.7 worker does not edit the ADR index. If accepted it becomes
> `docs/adr/0035-fusion-default.md` and a row is added to
> [`docs/adr/README.md`](../../../adr/README.md). ADR-0035 is reserved by the
> orchestrator.

- **Status:** Proposed (draft)
- **Date:** 2026-11-29
- **Relates to:** ADR-0003 (hybrid retrieval with RRF; the baseline this ADR
  confirms), ADR-0017 (spec- and benchmark-driven development), ADR-0031
  (filename/path index default — the channel this bake-off found to be the
  binding constraint), ADR-0029 (autonomous operation)
- **Evidence:** [WP-4.7 fusion bake-off report](report.md) and its committed
  `raw/` runs

## Context

[ADR-0003](../../../adr/0003-hybrid-retrieval-rrf.md) set reciprocal rank
fusion (`k = 60`, equal weights) as the baseline and said it stays the default
"until a benchmarked alternative (weighted RRF, normalized convex combination,
query-type-aware weights) wins on the evaluation protocol without a latency
regression". SPEC-0010 §5.3 fixed the closed strategy set and R42 requires the
default to remain `rrf` until the WP-4.7 report and, if a challenger wins, an
ADR supersedes ADR-0003 for this decision.

WP-4.7 replayed the committed lexical and filename first-stage runs of
`sdc-smoke` dev (40 default queries, document-level judgments) through the
shipped `seeky-search` pipeline: 13 fusion configurations, paired
randomization/bootstrap with Holm adjustment, `seeky-eval` only. There is no
dense run on this corpus and no `test` split, so this is a two-retriever `dev`
screen, not the methodology's Stage C confirmation.

The measured situation:

- The **equal-weight baseline is worse than its own lexical channel**: 0.3381
  against 0.5003 nDCG@10 (Δ −0.1622, 95 % CI [−0.2651, −0.0618]). The
  as-built `sql-filename` matcher is a boolean substring OR ordered by file
  mtime (0.0946 nDCG@10 alone; ADR-0031), and equal weights let that recency
  order compete with lexical rank 1.
- **Down-weighting the filename channel is the only significant lever.**
  Weighted RRF and convex at filename weight 0.1–0.25 gain +0.14 to +0.17
  nDCG@10 over the baseline, all outside the CI. The combination rule is a
  tie: the leader (`convex`, 0.25) and weighted RRF (0.25) differ by −0.0265
  [−0.0896, +0.0415].
- **None of them beats the best single retriever.** The leader is +0.0036
  [−0.0065, +0.0179] over lexical-only; its navigational and identifier scores
  are identical to lexical-only. Fusion only adds recall@100 (+0.065 to
  +0.070), which does not move the top ten.
- **Every challenger fails gate Q2.** Each regresses at least one category or
  language slice by more than 2.0 nDCG@10 points versus the default: the convex
  rows lose the cross-lingual slice entirely (0.0000, −17.6 points) and
  `filename_partial` by 16.7–23.4 points; weighted RRF loses cross-lingual by
  7.0–10.1 and `filename_partial` by 3.2–13.4; the class-weighted row loses
  exact-identifier by 25.0 points. The only Q2-adjacent variants (`k = 30`,
  `k = 100`) miss one category by 3.2–3.8 points and are inside the baseline's
  CI on the primary metric.
- The mechanism is understood: convex min-max maps each ranking's best hit to
  1.0, so a 0.25 filename weight caps every filename-only document below any
  lexical hit. On cross-lingual queries lexical has no relevant hit at all;
  the slice goes to zero. Per-ranking normalization is allowed by SPEC-0010-R41,
  but a weighted sum of normalized magnitudes across channels behaves as a
  filter when the weights differ sharply.

## Decision

1. **The default stays `rrf` with `k = 60` and equal weights.** No challenger
   is adopted. This is an explicit tie, not a silent "keep the old default":
   the leader ties the lexical channel and every challenged rule fails Q2.
   ADR-0003 is not superseded.
2. **The two leading conditional candidates are recorded for the next
   measurement**, in this order:
   - `weighted_rrf`, filename `0.25`, lexical `1.0`, `k = 60` — rank-only, no
     raw-score arithmetic, the smallest change that captures the measured
     effect;
   - `convex`, filename `0.25`, lexical `1.0` — tied with the first on nDCG@10
     and flatter across filename weights, but it reads normalized scores and
     must be labeled as such in its outcome tags (SPEC-0010-R41).
3. **A future default may change only with all of:**
   - (a) a screen in which the winner beats the **best single retriever** (Q1),
     not only the equal-weight mix;
   - (b) Q2 on every category and language slice of the source corpus;
   - (c) a measurement on a second fixed `dev` set (the `sdc-v1` dev set once it
     is in the tree) and, where available, the predeclared `test` confirmation;
   - (d) the filename backend of ADR-0031 as deployed, and the analyzer's
     extension registry supplied by the engine (WP-4.3), because both change
     the ranking this decision weighs;
   - (e) no S2 latency regression; fusion remains one pass over the candidate
     sets.
4. **The query-class weight table stays equal** until (d) lands. On the
   as-built filename matcher, emphasizing it for navigational and identifier
   queries is measured to be harmful (navigational 0.1170 → 0.0387, exact
   identifier 0.5269 → 0.2774). The `query_class_weighted` strategy and the
   per-class table remain selectable; only their values are provisional.
5. **The challenger implementations stay in `fuse.rs` behind the existing
   config.** No code is removed; the closed set of R42 is unchanged.

## Consequences

- No shipped behavior, golden, or `RankingConfig` hash changes. The default
  path is byte-identical and `golden_lexical` is unchanged.
- The WP-4.7 report is the evidence for the R40–R43 status, but the default
  stays ADR-0003: the fusion *mechanism* is implemented and tested, the
  *strategy choice* is not changed.
- Two known limitations are carried forward, stated rather than hidden:
  - the as-built equal-weight mix is dominated by the lexical channel on the
    `sdc-smoke` dev mix, which is a further input to ADR-0031's filename
    decision;
  - the `sdc-smoke` screen has no dense channel and no `test` split, so the
    three-channel and confirmation questions remain open.
- Re-run triggers: acceptance of a scored filename index (ADR-0031), engine
  wiring of the query environment (WP-4.3), or the arrival of the `sdc-v1`
  dev/test sets. The harness (`run.ps1` beside the report) makes the re-run
  one command.
- If the maintainer prefers an interim mitigation before ADR-0031, the
  measured option is `weighted_rrf` filename 0.25: it is significantly better
  than the equal-weight default and simpler than convex, but it still fails Q2
  on the cross-lingual slice, so adopting it would be a deliberate,
  recorded trade-off — not a quality win.
