# ADR-0033 - Chunking recipe and the context header

- **Status:** Superseded by [0068](0068-structure-aware-chunking-default.md) for the decisions 1–2 target (the deployed default remains the PoC window under [0069](0069-defer-structure-chunking-default.md)); the budget-conformance fix and the measurement record remain binding.
- **Date:** 2026-11-29 (WP-2.10)
- **Related:** [SPEC-0008](../specs/SPEC-0008-document-extraction.md),
  [WP-2.10 report](../benchmarks/results/2026-11-29-chunking-bakeoff/report.md),
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md),
  [ADR-0019](0019-single-inference-engine.md), [ADR-0029](0029-autonomous-agent-operation.md)

## Context

[SPEC-0008](../specs/SPEC-0008-document-extraction.md) defines the
chunking recipe (`target_tokens`, `overlap_tokens`, `min_tokens`,
`heading_path_format`, `max_chunks_per_file`) and leaves the values to
WP-2.10. §4.5 carried provisional defaults of 384/48/24 before this ADR; the
v0.5 amendment records the target 256/32/24 with the heading path on. The deployed pipeline still chunks with the as-built 1,200
character / 200 character window (`seeky_extract::chunk_text`), which is what
the WP-2.10 bake-off measured against.

The bake-off compared the deployed window, the same policy through the new
API, seven token-window plans, four structure-aware plans, and the
heading-path ablation on `mldr-pt` `dev` (200 queries, 6,569 long documents)
and `sdc-smoke` `dev` (40 queries). Every retrieval metric came from
`seeky-eval`; no `test` query was run.

What it found:

1. **Quality is a tie.** Every paired 95 % CI against the deployed baseline
   contains zero on 200 queries; the largest plausible movement is about ±1.5
   nDCG points and nothing is significant. No plan wins on quality.
2. **The structure chunker as built overshoots its own budget.** At the
   provisional 384/48, 27 % of chunks exceed 512 real tokens (`e5-small`;
   24 % `granite`, 28 % `bekko`) and are truncated by the manifest rule inside
   `seeky-infer`; at 512/64 it is 67 %. The fill loop adds whole sentence units
   and then reaches for an anchor up to `2 × target`, without SPEC-0008 §5.7
   step 2's rule for a sentence larger than the budget. This is a
   conformance defect, fixable in the chunker, not a property of the family;
   decision item 3 records the fix and the post-fix shares.
3. **The window families are size-safe but not anchored.** They never exceed
   512 real tokens (≤ 0.02 %), but each window chains from the previous one's
   end, so an edit early in a document moves every later boundary; and a window
   can split a table row, a slide body, or a code block.
4. **Fewer chunks is not cheaper at this scale.** 384-token structure chunks
   are 40 % fewer than the deployed window yet the data directory is 7 %
   larger; the document content view and per-row overhead dominate.
5. **The heading header is cheap and privacy-safe.** +1.5 `e5-small` tokens per
   chunk on a corpus with headings, 0 on plain text; the file name, folder, and
   extension never reach the embedding input (engine test). Its retrieval
   benefit is a dense-space question and is not measurable in a lexical run.

## Decision

1. **The deployed default does not change in this work package.** The as-built
   1,200/200 character window stays the chunker of record until this ADR is
   accepted. WP-2.10 delivers measurement, not a behaviour change.
2. **Adopt structure-aware, anchored chunking as the target default now that it
   respects its budget** (item 3), with the SPEC-0008 recipe
   `target_tokens = 256`, `overlap_tokens = 32`, `min_tokens = 24`,
   `heading_path_format = 1`, `normalization_format = 1`,
   `max_chunks_per_file = 2000`, on the evidence that:
   - it is the only family that is anchored (SPEC-0008-R19 property tests) and
     structure-aware (R17: never crosses a page, slide, section, or code block);
   - it was quality-neutral on `dev` pre-fix, so it costs nothing measurable in quality; the 256/32 post-fix quality is the WP-2.10 follow-up;
   - after the budget fix of item 3 its truncation share is 0.00 % at 256/32
     (was 3.12 %); the fix's `2 × target` ceiling is a separate sizing bound on
     the chunk estimate, not a truncation allowance;
   - the header costs ~1.5 tokens and never carries file metadata.
   384/48 **was** rejected pre-fix, when 27.18 % of its chunks were truncated.
   Post-fix that share is 0.01–0.05 %, so the recipe is viable; it is also the
   bake-off's best point estimate (+0.17 nDCG points, not significant). It is
   not the target only because that point estimate is not significant and was
   measured pre-fix, and no dense run has priced the larger chunk either. 256/32
   is the conservative target until the post-fix re-measure, and the target may
   move up after it.
3. **The budget-conformance fix has landed** (PR #64): an oversized sentence
   splits at the last whitespace before the budget, no unit carries a chunk
   past the ceiling, and anchor reach is bounded to boundaries the fill
   reached, per SPEC-0008 §5.7 step 2. Post-fix measurement with the same
   tooling: 0.00 % of chunks over 512 real tokens at 256/32 and 0.01–0.05 % at
   384/48 (was 3.12 % and 27.18 %); 512/64 keeps a residual from its overlap.
   Recipes may now be re-measured, and the default still waits for acceptance.
4. **Token windows are rejected as the default** even though they are
   size-safe and the cheapest index: they are neither anchored nor
   structure-aware, which is the property a re-indexing desktop engine needs,
   and they showed no quality gain.
5. **The heading path is always on (`heading_path_format = 1`)** in any recipe
   this ADR recommends. The ablation is unmeasurable in a lexical run; the
   cost is bounded; and R18's privacy property is what makes the header
   acceptable at all (in-document text only).
6. **The chunking profile must enter the engine config snapshot** when it
   stops being a `SEEKY_CHUNK_PROFILE` benchmark override, together with a
   chunking-key change, so generations and harness rows can tell two recipes
   apart. Today all rows share one system id.

## Consequences

- No user-visible behaviour changes now; the default chunker is untouched and
  the new strategies are reachable only through the benchmark override.
- The engine keeps a chunker that can move every downstream boundary on an
  edit, until item 2 lands (item 3's budget fix is done). This is the cost the
  ADR accepts in exchange for not shipping a recipe whose post-fix quality has
  not been measured.
- Re-chunking on adoption changes every chunking key and forces one re-embed of
  the corpus (SPEC-0007 generation rules); the ADR records that as a one-time
  cost, not a regression.
- The dense-space benefit of bigger chunks and of the header remains unproven
  until WP-2.6 Stage B runs the same plans with the deployed embedder; the ADR
  is revisable then, on evidence, not on the point estimates here.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Adopt `structure-384-48` immediately | Post-fix its truncation share is 0.01–0.05 %, so the budget objection is gone; what is still missing is the post-fix quality re-measure (and any dense run), so 256/32 stays the conservative target |
| Adopt `token-256-32` (cheap index, size-safe) | Not anchored, structure-blind; no quality gain; the anchoring property is the reason to change at all |
| Keep the window default and drop structure-aware chunking | Loses R19 anchoring, R17 structure boundaries, and the heading path; the bake-off shows no quality *gain* but no loss either, and the family is already implemented and tested |
| Ship both and choose by document type | Adds a configuration dimension with no evidence to set it; rejected as complexity |
| Promote a recipe now and re-measure later | The truncation defect is fixed (0.00 % at 256/32, 0.01–0.05 % at 384/48), so this is no longer a truncation risk; it is still a default set on a quality tie measured only pre-fix, which ADR-0029's "reversible and conservative" rule forbids |

## Evidence

- [`report.md`](../benchmarks/results/2026-11-29-chunking-bakeoff/report.md) — setup, tables, analysis, threats to validity.
- [`raw/`](raw/) — harness artifacts (`results.json`, `run.trec`,
  `measurements.csv`, `compare-*/`), unedited.
- [`sizes/`](sizes/) — chunk-size statistics and real-token distributions per
  plan and tokenizer, with the measurement instructions.
- [`stage-a-matrix.md`](stage-a-matrix.md) — quality × cost per row.
- `crates/seeky-extract/src/chunking/` — the strategies, `ChunkPlan`, and the
  R17–R22 tests the ADR relies on.
