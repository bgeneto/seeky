# ADR-0054 — Query-class-weighted RRF (`u0b-cand-b`) as the 1.0 progressive fusion default

- **Status:** Accepted (maintainer decision, 2026-12-01)
- **Date:** 2026-12-01
- **Supersedes:** the progressive-path fusion default (`FusionKind::Rrf`) of
  [ADR-0035](0035-fusion-default.md) and [ADR-0051](0051-progressive-ranking-default.md);
  the frozen v1 `search_with` path (`baseline_config`) and its goldens are
  unchanged, and MMR stays off (ADR-0051).
- **Related:** [ADR-0035](0035-fusion-default.md),
  [ADR-0047](0047-release-1-0-decides-on-dev.md),
  [ADR-0051](0051-progressive-ranking-default.md),
  [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) R40–R43,
  [U0b report](../benchmarks/results/2026-12-01-u0b-fusion-crosslingual/report.md),
  [sdc-v3 Q1 report](../benchmarks/results/2026-12-01-sdc-v3-q1/report.md).

## Context

On the `0.00%`-unjudged `sdc-v3` dev evaluation (`D-0169`, 8,110-document
structured-extractor index), equal-weight 3-channel RRF (`q1-mmr-off`) scored
**51.92** weighted nDCG@10, with `cross_language` at **12.80** against
`new-dense-only`'s **48.16** (`−35.36`) and `exact_identifier` at **56.27**.
Two independent structural causes were observed:

1. For `QueryClass::Identifier` queries, equal `filename = 1.0` weight lets
   partial filename hits compete with exact lexical/dense identifier matches.
2. For `QueryClass::Conceptual` queries (natural-language, exploratory, and
   cross-lingual queries), `lexical = 1.0` + `filename = 1.0` (`2.0`) outvotes
   a single-channel `dense` hit (`1.0`), burying cross-lingual and semantic
   matches.

The `U0b` experiment evaluated four principled `FusionKind::QueryClassWeighted`
candidates (`k = 60`, `MMR off`) on `sdc-v3` dev and confirmed the winner
(`u0b-cand-b`) on the independent `sdc-smoke-v1` dev set:

- **`sdc-v3` dev (`0.00%` unjudged, 168 queries):** `u0b-cand-b` scores
  **60.85** weighted nDCG@10 — **`+8.93 [+5.74, +12.45]`** over `q1-mmr-off`
  (51.92), **`+16.23 [+12.21, +20.48]`** over BM25-only (44.62), and
  **`+25.15 [+18.84, +31.43]`** over dense-only (35.70). Every language slice
  has a strictly positive 95% CI (`pt` +10.86, `en` +4.74, `cross_lingual`
  **+16.62**, `other` +6.52, `non_latin_non_regression` +13.55), and zero
  categories show a statistically significant regression.
- **`sdc-smoke-v1` dev (second fixed `dev` set, 40 queries):** `u0b-cand-b`
  improves `pt` (`28.52 → 40.08`, +11.56), `en` (`48.94 → 54.43`, +5.49),
  `cross_language` (`26.62 → 33.74`, +7.12), `exploratory` (`54.23 → 62.39`,
  +8.16), and `MRR@10` (`45.01 → 61.53`, +16.52), with `filename_partial`
  within 1 point (`29.33 → 28.39`, −0.93).

All four ADR-0035 decision 3 conditions are satisfied.

## Decision

Set `FusionConfig::default()` for the 1.0 progressive ranking pipeline to
`FusionKind::QueryClassWeighted` (`k = 60.0`) with the `u0b-cand-b` class weight
table:

| `QueryClass` | `dense` | `lexical` | `filename` | `visual` |
|---|---:|---:|---:|---:|
| `Conceptual` | `3.0` | `1.0` | `0.1` | `1.0` |
| `Identifier` | `1.0` | `1.0` | `0.1` | `1.0` |
| `Mixed` | `1.0` | `1.0` | `1.0` | `1.0` |
| `Navigational` | `1.0` | `1.0` | `1.0` | `1.0` |

- `DiversityConfig::default().enabled` remains `false` (ADR-0051).
- The frozen v1 `search_with` path (`baseline_config`) and its goldens remain
  unchanged; no index rebuild is required.

## Consequences

- Updating `FusionConfig::default()` moves the schema-2 ranking config hash to
  `97172b28ab3f2c666597b5b48a77e78c620534134e5d3e2c241a645df5ea49ec`, requiring
  a WP-1.8 `smoke-rebaseline: ADR-0054` PR with the `smoke-rebaseline` label.
- P4: `QueryClassWeighted` adds only an O(1) class-table lookup inside `fuse()`
  with zero extra candidate fetches, I/O, or inference.
- No new dependency, model, dataset, or licence impact.

## Alternatives

- Keep equal-weight `rrf`: leaves −8.93 weighted nDCG@10 and −16.62
  cross-lingual nDCG@10 on the table.
- Adopt `u0b-cand-d` (`conceptual.filename = 1.0`): slightly lower on both
  `sdc-v3` (60.63 vs 60.85) and `sdc-smoke-v1` (MRR@10 54.55 vs 61.53).

## Revert

Supersede this ADR and restore `FusionConfig::default().kind = FusionKind::Rrf`
with equal weights; no stored state or index format changes are involved.
