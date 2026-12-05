# ADR-0068 — Structure-aware `384/48` chunking with the heading header is the default

- **Status:** Superseded for the deployed default switch by [0069](0069-defer-structure-chunking-default.md); the recipe selection, heading-path plumbing, and measurement record remain binding
- **Date:** 2026-12-05
- **Related:** supersedes [ADR-0033](0033-chunking-recipe-and-context-header.md)
  decisions 1–2 and ADR-0048's chunker line; SPEC-0008,
  [ADR-0058](0058-large-document-work-budgets.md), plan
  [`2026-12-05-sota-vector-and-storage-engine`](../plans/2026-12-05-sota-vector-and-storage-engine/plan.md)

## Context

ADR-0033 left the structure-aware chunker as a candidate and kept the PoC
1,200-character / 200-character window deployed, with 256/32 as the
conservative target. Its own post-fix measurement showed 0.01–0.05 %
truncation at 384/48 (0.00 % at 256/32) against 27.18 % before the budget fix,
and a +0.17 nDCG point estimate (not significant) for 384/48. The PoC window
produces about 29 passages per 6,490-file corpus (190,771 passages), inflating
the passage table, the FTS5 inverted index, and the vector component by
1.6–2.3×.

The storage plan's field profile makes the count itself a first-order cost:
the compact v11 format reaches its footprint target only if the corpus is not
chunked twice as finely as the model needs. The structure chunker is anchored
(SPEC-0008-R19), respects page/slide/code boundaries (R17), and its
`384/48` recipe carries the in-document heading header (R18).

## Decision

1. **The deployed default chunker is `seeky-extract`'s structure-aware chunker**
   with `target_tokens = 384`, `overlap_tokens = 48`, `min_tokens = 24`,
   `heading_path_format = 1`, `normalization_format = 1`, and
   `max_chunks_per_file = 2000` (the `ChunkRecipe::DEFAULT` used by
   `ChunkPlan::STRUCTURE_DEFAULT`).
2. **The default chunking key is `structure-384-48`**, recorded on the initial
   generation and in the engine config snapshot. `SEEKY_CHUNK_PROFILE` stays a
   benchmark/development override; it is not the production path.
3. **The heading path is stored on every passage** (`passages.heading_path`) and
   the embedding input is `heading_path + "\n" + passage_text`, never the file
   name, folder, extension, or any out-of-document metadata.
4. **The PoC `chunk_text` window is removed from the engine pipeline.** It
   remains only in extraction tests that compare boundary policies.
5. This adopts 384/48 over the ADR-0033 256/32 target because both now respect
   the chunk budget, 384/48 is ~35–40 % fewer passages than the PoC window with
   a positive (if not significant) lexical point estimate, and the storage plan
   prices the larger chunk directly. The dense `bekko-a8m` bake-off report
   (`docs/benchmarks/results/2026-12-05-chunking-dense-bakeoff/`) is the
   follow-up evidence; if it finds a `Q2` regression beyond 2.0 nDCG on any
   slice, this decision reverts to 256/32 or the PoC window without touching
   Waves 1–4.

## Consequences

- Passage and vector counts drop by roughly a third on long documents, cutting
  text, FTS5, and vector bytes and improving indexing throughput; the exact
  saving is reported by the Stage B report.
- Anchoring keeps edits local: a change rewrites the containing chunk and its
  neighbour, not every later boundary.
- The heading header costs ~1.5 tokens per chunk on a corpus with headings and
  is charged to the chunk budget.
- A chunk that starts exactly at a heading does not repeat that heading in its
  path, so the first chunk of a section carries an empty path; later chunks of
  the same section carry it.
- Forbidden: putting the file name, path, extension, or folder in the embedding
  input; re-enabling the PoC window as the default without a superseding ADR.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the PoC 1,200/200 window | 1.6–2.3× more passages and vectors; it is the footprint/latency problem this plan removes. |
| 256/32 (ADR-0033 target) | Also valid, but 384/48 has the better passage-count reduction and a positive point estimate after the budget fix; the dense report can still revert. |
| Token-only windows | Not anchored and can split tables, slides, and code blocks. |
| Heading path ablation off | Loses the in-document context the model was trained for, for ~1.5 tokens per chunk. |

## Evidence

- ADR-0033 post-fix truncation measurement (0.01–0.05 % at 384/48) and its
  +0.17 nDCG point estimate.
- `docs/benchmarks/results/2026-12-05-chunking-dense-bakeoff/report.md` (the
  dense follow-up) and the storage report
  `docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md`.
- Tests: `heading_path_enters_embedding_input_without_filename_or_path`,
  `default_chunking_uses_structure_384_48_and_records_profile_in_snapshot`,
  `anchored_edit_keeps_downstream_passage_embeddings_cached`.
