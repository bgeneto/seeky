# ADR-0048 - The 1.0 default retrieval stack is confirmed on `dev`

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029); the dense-vector default is superseded by [0067](0067-mmap-int8-flat-vector-backend.md) and the chunking default by [0068](0068-structure-aware-chunking-default.md)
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
regresses by more than 2.0 points. The Stage A compact spread was 67.54 /
66.89 / 63.24 (`a25m` / `a8m` / `granite-97m-r2`); Stage B put all three
through ORT parity and measured `bekko-a8m` ahead on `beir-scifact` (71.99 vs
66.42 and 65.54), with the lowest peak RSS and the smallest pack, so
`bekko-a8m` was the deployed choice. The two challengers were not re-run on
`dev` (their deployed packs were not retained); no challenger `dev` evidence
exists, so the default stands.
Q2's category bound is met. The language slices are disclosed: `pt` +15.03,
`en` +12.88, `other` +11.39, cross-lingual 0.00, and the **non-Latin slice
(n = 11) −4.89 points**; with 11 queries there is no paired CI, so it is a
recorded finding, not a claimed regression, and a paired slice bootstrap is
owed before Q2 is called met on languages.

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

## Erratum (2026-11-30)

The non-Latin slice now has its paired bootstrap over the same B0 and Stage C
runs: **−4.89 points [−35.90, +25.60]** (n = 11, 10,000 resamples, fixed seed
`0x5eed_0000_0000_0001`). The interval includes zero, so the slice is a tie,
not a confirmed regression; Q2 is met on the old index's language slices with
the small n disclosed. The decision above is unchanged.

The 45.66 measurement was the frozen v1 `search_with` path on the old
5,589-document index, not the progressive default the desktop uses. The Q1
re-run measured the progressive default at 51.69 before ADR-0051 and **53.43**
after it (MMR off); the identifier-emphasis candidate measured 58.30 but is
**not adopted** (ADR-0035 decision 3's conditions and the Q2 blocker). The new
structured-extractor index (8,110 documents) also has a cross-lingual
regression (45.07 → 24.63, −20.44 [−31.37, −11.09] on the same v1 path); Q2
is **not** met on that index until the follow-up in the Q1 report is resolved.
The decision's MMR default is superseded by
[ADR-0051](0051-progressive-ranking-default.md): `diversity.enabled = false`
(the 0.25 floor remains the value when MMR is explicitly enabled); the
embedder decision above stands and the fusion candidate remains unselected.
The earlier note that the candidates were unselected because their runs were
refused is superseded: the re-run completed; the fusion candidate is measured
at 58.30 and remains unselected for the ADR-0035/blocker reasons above, not
because it lost.
