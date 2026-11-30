# ADR-0044 - Structured extraction is the engine's default

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029)
- **Date:** 2026-11-30
- **Related:** [SPEC-0008](../specs/SPEC-0008-document-extraction.md) R6, R7, R8,
  R16; [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) R15, R40;
  [SPEC-0002](../specs/SPEC-0002-engine-api.md) §5.5 (golden baselines);
  decision log D-0015; [B0 report](../benchmarks/results/2026-11-30-baseline-b0/report.md);
  [smoke-gate activation](../benchmarks/smoke-gate-activation.md); WP-3.4, WP-1.8

## Context

The engine shipped the as-built extractor on its open path: it indexed 5,589 of
9,000 `sdc-s` documents and skipped RTF, ODT, EPUB and EML entirely. Before
PR #112 the shared decoder also lost 1,164 Greek `txt/md/html` documents to a
control-byte defect; the post-fix as-built run indexes 5,589 including them.
The structured extractor (`seeky_extract::InProcessExtraction`, SPEC-0008)
existed but ran only when `SEEKY_CHUNK_PROFILE` was set for a benchmark. WP-3.4
wired the structured path into `Engine::open` and measured both sides on the
same tree after the decoder fix (PR #112).

## Decision

`Engine::open` always uses `InProcessExtraction` (with PDFium when configured);
`SEEKY_CHUNK_PROFILE` selects only the benchmark chunking plan. The as-built
extractor is removed (a test seam may keep it for parsing comparisons). Document
and code classification comes from `seeky_core::SUPPORTED_EXTENSIONS` (SPEC-0007
R40); an empty or image-only document keeps a file row and a filename entry with
a typed `Skipped` reason (SPEC-0008 R8); the per-chunk token estimate
(SPEC-0008-R21) is exercised through the engine by the wired test.

Because the extractor changes the indexed text, it also changes every
`sdc-smoke` ranking. The WP-1.8 lexical golden is re-captured as the versioned
baseline 2 under D-0015, and this ADR is the authorization recorded by the
smoke gate's `smoke-rebaseline: ADR-0044` line, once the maintainer applies the
`smoke-rebaseline` label. The gate still enforces a clean candidate, a repeat
run with equal config hashes, and the ≤1.0 nDCG@10 drop ceiling against `main`.

## Evidence

On one dev machine, both sides on the decoder-fixed tree (`sdc-v1` dev, 322
queries, lexical): 5,589 → 8,110 of 9,000 documents indexed (+2,521: RTF +634,
ODT +629, EPUB +631, EML +627); passages 5,829 → 8,344; index 10,184 → 17,282
ms; weighted nDCG@10 0.2504 → 0.3222, paired +7.17 points [4.56, 9.90],
p = 0.0001. The non-Latin slice is 0.2943: it was 0.2519 as built, fell to
0.0000 in the pre-#112 draft, and is 0.2943 here. Cross-lingual 0.0094 → 0.0025
is recorded as an observation, not a gate. The 840 PDFs remain unindexed without PDFium; the 50
PNGs are image-only and wait for OCR (WP-3.8). That is unchanged and disclosed.

## Consequences

- Every Appendix A non-PDF document format is indexed; PDF and image-only
  documents wait for PDFium or OCR (WP-3.8/WP-2.11).
- The golden baseline moves to version 2; a tool reading version 1 must be
  updated, and `hybrid-cpu.json` stays baseline 1 until a hardware capture.
- R16 stays wholly Open: it is the analyzer-change requirement (a new text
  generation with a different lexical key on an analyzer change) and needs a
  store/engine analyzer API outside WP-3.4's paths. The per-chunk token
  estimate it was confused with is SPEC-0008-R21 and already wired.
- No locked budget changes (S/I/R/D are untouched).

## Alternatives

- Keep the as-built extractor until PDFium lands: leaves four formats
  unindexed.
- Keep both behind a flag: two code paths with different text for the same
  file, and a default that silently picks one; the golden baseline cannot
  describe both.

## Revert

Restore `AsBuiltExtraction`, switch `Engine::open` back to it, restore the
lexical golden to baseline 1, and keep the #112 decoder fix. The smoke gate
needs the inverse authorization: a superseding ADR plus its
`smoke-rebaseline: ADR-NNNN` line and the maintainer's label. The decision log
records the revert and the evidence that forced it.
