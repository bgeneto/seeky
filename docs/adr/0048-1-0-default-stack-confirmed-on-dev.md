# ADR-0048 - The 1.0 default retrieval stack is confirmed on `dev`

- **Status:** Proposed (delegated review pending, ADR-0029)
- **Date:** 2026-11-30
- **Related:** [ADR-0030](0030-lexical-engine-and-analyzer.md),
  [ADR-0031](0031-filename-index.md), [ADR-0034](0034-dense-vector-index-and-quantization.md),
  [ADR-0035](0035-fusion-default.md), [ADR-0043](0043-default-text-embedding-model.md)
  (this ADR removes their "provisional" qualifier for 1.0);
  [ADR-0047](0047-release-1-0-decides-on-dev.md) (the deciding split);
  [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md);
  [B0 report](../benchmarks/results/2026-11-30-sdc-v2-b0/report.md),
  [Q1 report](../benchmarks/results/2026-11-30-q1-identifier-fix/report.md),
  [Stage C report](../benchmarks/results/2026-11-30-stage-c-dev/report.md).

## Context

ADR-0030 (FTS5 with a `uniform` analyzer), ADR-0031 (filename channel),
ADR-0034 (flat dense scan), ADR-0035 (RRF k=60) and ADR-0043
(`bekko-a8m`) were all accepted as provisional: their confirming run was
Stage C on the SDC `test` split. ADR-0047 changed that: release 1.0 decides on
the full `sdc-v2` `dev` split, the `test` split stays sealed, and every report
states it has no held-out confirmation. `dev` is ready (264 queries,
`pool_unjudged: 0`), and the deployed stack has now been measured on it.

## Decision

The **1.0 default retrieval stack is final**:
FTS5 lexical with the `uniform` analyzer, the filename channel, the dense
channel with `bekko-embedding-v1-a8m@c721113d`, RRF fusion with k=60, dedupe,
and MMR with lambda 0.8 / `min_rel_ratio` 0.25.

Evidence on `sdc-v2` dev (226 evaluated queries): the stack weights 45.66
nDCG@10 against 28.98 for BM25-only and 33.34 for dense-only; the identifier
repair alone is +11.48 [+7.82, +15.26] on the same index, and no category
regresses by more than 2.0 points. The three Stage A finalists were within 1.3
macro points and all passed ORT parity in Stage B; `bekko-a8m` was the deployed
choice on nDCG, RSS and size. The two challengers were not re-run on `dev`
(their deployed packs were not retained), so their evidence is a tie and a tie
keeps the current default.

## Consequences

- A default change now needs a new ADR and a paired `dev` report; there is no
  held-out confirmation to appeal to (ADR-0047).
- No locked budget changes: the pinned pack, RSS and latency measurements are
  the same artifacts ADR-0037/ADR-0040 already govern.
- The `uniform` analyzer (D-0131) and the MMR value stay as measured; the
  floor-0 and identifier-emphasis candidates remain unselected because their
  runs were refused by the harness (D-0138), not because they lost.
- The two embedder challengers can be re-opened by a measured pack and a new
  ADR; nothing in this decision forbids it.

## Alternatives

- Keep every default provisional until a `test` pool exists: ADR-0047 makes
  that open-ended, and `test` is sealed by decision.
- Select a challenger without a `dev` run: no evidence, and it would violate
  P7 (benchmark-driven).

## Revert

Supersede this ADR; the underlying stack ADRs return to their provisional
wording. No stored state or index format changes are involved.
