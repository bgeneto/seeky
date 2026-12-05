# ADR-0069 - Keep the PoC chunking window deployed until the bake-off

- **Status:** Accepted (delegated: llm:deepseek-v4.1-flash@2026-12-05, ADR-0029; separate session from the plan author)
- **Date:** 2026-12-05
- **Supersedes:** [ADR-0068](0068-structure-aware-chunking-default.md) for the deployed default switch only; the recipe selection, heading-path plumbing, and measurement record remain binding
- **Related:** [ADR-0033](0033-chunking-recipe-and-context-header.md), [ADR-0048](0048-1-0-default-stack-confirmed-on-dev.md), [SPEC-0008](../specs/SPEC-0008-document-extraction.md), [smoke-gate report](../benchmarks/results/2026-12-05-sota-storage-vector/report.md)

## Context

ADR-0068 selected the structure-aware `structure-384-48` recipe as the
deployed default and moved `TEXT_CHUNKING_KEY` to it before the Wave 5 dense
bake-off (S5.2) ran. The earlier Stage A lexical bake-off
(`docs/benchmarks/results/2026-11-29-chunking-bakeoff/report.md`) had already
found every quality difference inside its confidence interval and kept the
as-built window. The missing evidence was the dense/end-to-end comparison.

The WP-1.8 smoke gate then compared the switch against `main` on the committed
`sdc-smoke` dev split with the hardware-free lexical configuration:

- baseline (main `c787ef5`): macro nDCG@10 **0.37408**
- candidate (structure default): macro nDCG@10 **0.35076**
- drop **2.33 points**, above the locked `<= 1.0` ceiling
- concentrated in `filename_partial` (**0.27413 -> 0.04088**), because the
  structure chunker splits short slides and pages at hard boundaries and the
  resulting shorter passages change corpus-wide BM25 statistics; no filename
  ordering or storage behavior changed.

That is a measured regression of a deployed default, not a tuning preference.
The plan's Wave 5 gate says a failed quality comparison keeps the old chunker
while keeping the Wave 1–4 storage wins. `vision.md` P7 also forbids adopting a
default without the bake-off.

## Decision

1. **The deployed default remains the as-built `poc-v1` recipe**: the
   1,200-character window with 200 characters of overlap, key `poc-v1`, and the
   legacy `seeky_extract::chunk_text` path when no benchmark profile is selected.
   The initial text generation records that key and recipe.
2. **`structure-384-48` remains implemented and selectable** through
   `SEEKY_CHUNK_PROFILE` (and the generic `ChunkPlan` API). The heading-path
   persistence and embedding-input plumbing stay in the tree; they activate
   when a structure-aware profile is selected.
3. **The default switch returns to Wave 5.** It requires the S5.2 dense
   bake-off on `bekko-a8m` (and the real-corpus gates), a smoke-gate result
   within the `<= 1.0` quality drop, and a superseding ADR that records the
   measured trade-off. Until then, passage-count and disk projections that
   assume the structure chunker are projections only.
4. No schema change is needed: v11 already keys the initial generation by the
   deployed `poc-v1` recipe, and the pre-release quarantine policy still applies
   to older stores.

## Consequences

- The compact v11 storage and `flat-int8-mmap` vector wins remain fully
  deployed; only the chunking default is deferred.
- The smoke gate returns to its `main` baseline behavior; a candidate that
  selects the structure profile still has to prove its quality in S5.2.
- The plan's S5.3/S5.4 remain open as a benchmark-gated change instead of being
  claimed as landed.

## Alternatives rejected

- **Bypass the smoke gate threshold.** The gate's re-baseline label only
  authorizes a configuration-hash change; it still enforces the `<= 1.0` drop
  ceiling. Lowering the ceiling without evidence would violate SPEC-0003.
- **Change the filename ordering to rescue `filename_partial`.** That would
  alter a public ranking contract to hide a chunking regression, and the
  regression is corpus-statistics, not filename ordering.
- **Merge both changes and rebaseline later.** A merged default regression is
  harder to attribute and reversible only by a second schema/generation change;
  the conservative, reversible option is to keep the deployed window.
