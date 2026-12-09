# ADR-0090 — Every text-bearing document yields a passage: the short-document floor

- **Status:** Accepted (maintainer approval, 2026-12-09, plan `2026-12-08-short-document-passages`)
- **Date:** 2026-12-09
- **Related:** [SPEC-0008](../specs/SPEC-0008-document-extraction.md) R8, R35;
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) R15;
  [ADR-0069](0069-defer-structure-chunking-default.md) (partially superseded, decision 1, the floor only);
  [ADR-0087](0087-text-encoding-detection-and-backfill.md) (the backfill pattern);
  plan [`2026-12-08-short-document-passages`](../plans/2026-12-08-short-document-passages/plan.md)

## Context

A document whose extracted text is shorter than 40 characters is never found
by its words: a one-slide deck with a title and a short line, a one-line note,
a small spreadsheet. Two length floors inherited from the PoC (`f77cfa02`)
cause it:

1. `prepare_file` (seeky-engine) rejects extracted text under 20 trimmed
   characters as `TooShort`;
2. the deployed `poc-v1` chunker (`chunk_text`, 1,200/200) emits no window
   under 40 trimmed characters, so a shorter document yields no chunk
   (`NoChunks`).

Both map to `JobErrorKind::Empty`. The file keeps its row and filename entry
(SPEC-0008-R8) but has no passage. Reproduced on PPTX, ODP, DOCX, and text
through `Engine::index_path`: 39 characters are `Skipped(Empty)` and not
found; 40 characters are indexed. This contradicts SPEC-0007-R15 (a
lexical-only engine "shall make every supported document findable by file
name and by words") and SPEC-0008-R8, which reserves `Empty` for a document
that "yields no extractable text". ADR-0069 keeps the `poc-v1` window and key
deployed but never mentions a floor. The fix changes the deployed chunker's
output for these documents, which is a default (AGENTS.md §4.1), hence this
ADR.

Principles: P5 and P7 (no silent loss of a document's words), P4 (no added
cost for documents already indexed).

## Decision

1. **Text floor.** `Empty` means the extracted text contains no alphanumeric
   character (`char::is_alphanumeric`, Unicode-aware). `prepare_file` rejects
   only such text as `TooShort`; any text with an alphanumeric character
   continues to chunking. The 20-character floor is retired.
2. **Chunk fallback.** `chunk_text` keeps its window loop and its
   40-character fragment floor. After the loop, when it emitted no chunk and
   the trimmed text contains an alphanumeric character, it emits the whole
   trimmed text as one chunk with its offsets. Whenever the old function
   returned a chunk, its output is unchanged.
3. **The key stays `poc-v1`.** Decision 2 leaves every passage of every
   document the old chunker indexed byte-identical, so no generation starts
   and nothing is re-embedded. A property test against a copy of the old
   function proves it. This partially supersedes ADR-0069 decision 1 for the
   floor only; the window, the overlap, and the key are unchanged.
4. **One-time backfill.** A startup backfill keyed `short_document_backfill_v1`
   in `store_meta` re-enqueues, at background priority, the fast-lane jobs of
   document-class files whose persisted skip reason is `Empty` (images
   excluded), then marks itself done. A file that is still textless re-skips
   with the same reason; the backfill never runs twice.

## Consequences

- One-line and title-only documents are found by their words. Each gains at
  most one passage of under 40 characters.
- `Empty` counts in health drop for such files.
- No schema migration, no chunking-key change, no re-embedding.
- Short passages may rank differently under BM25 length normalization; the
  smoke gate guards it, and a ranking change needs its own plan.
- Forbidden: changing `chunk_text`'s output for a document the old floor
  already chunked without bumping the chunking key in a superseding ADR.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Declare the floor by design | Contradicts SPEC-0007-R15; title-only decks and short notes stay unsearchable |
| Drop the 40-character floor for every window | Changes passages of long documents (tiny tails), so needs a key bump and a full re-index |
| Bump the chunking key | Re-chunks and re-embeds everything to gain one passage per tiny file |
| Put short text into the filename channel | Mixes content into another channel's contract; the file still has no passage |
| No floor at all | Punctuation-only text yields no lexical terms; empty-looking passages and dense noise |

## Evidence

- Reproduction table in the plan's Context (39 vs 40 characters, PPTX, ODP,
  DOCX).
- Byte-identity: the property test `chunk_text_is_unchanged_when_the_old_floor_kept_a_chunk`.
- Quality: the CI smoke gate (sdc-smoke dev, lexical), recorded in the plan's
  Log at S2.3.
