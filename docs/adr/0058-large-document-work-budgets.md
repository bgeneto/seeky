# ADR-0058 — Large documents use per-format work budgets and bounded partial coverage

- **Status:** Accepted (maintainer decision, 2026-12-03); the OCR pass bound in decision 2 and the
  continuation priority in decision 7 are superseded in part by [ADR-0060](0060-incremental-ocr-passes.md);
  the deadline of decision 2 in the default mode by [ADR-0127](0127-a-slower-core-gets-more-time-for-a-file.md)
- **Date:** 2026-12-03
- **Amends:** the provisional limit stack in
  [SPEC-0008](../specs/SPEC-0008-document-extraction.md) §4.5 and its
  permanent-skip rule for oversized input (R4, R7, R10, R13, R22); the semantic
  coverage rule in [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) R17; the
  OCR page-cap semantics in [SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md)
  R18 and R25. The specs are updated on acceptance.
- **Related:** [ADR-0018](0018-lexical-first-availability.md) (lexical first,
  semantic coverage grows), [ADR-0033](0033-chunking-recipe-and-context-header.md)
  (chunk recipe), [ADR-0044](0044-structured-extraction-default.md) (structured
  extraction), [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md) (CPU OCR
  default); decision log entry on acceptance.

## Context

Seeky currently has six limits that were each chosen in isolation:

| Limit | Current value | Where |
|---|---:|---|
| Global file-size guard | 25 MiB | `crates/seeky-engine/src/indexer.rs` |
| Per-format input cap | PDF 256 MiB, Office 128 MiB, text 32 MiB | `ExtractLimits::for_format` |
| Normalized text cap | 8,000,000 chars | `ExtractLimits::max_chars` |
| Per-file chunk cap | 2,000 | `ChunkRecipe::DEFAULT` / `ChunkPlan` |
| Per-extraction memory cap | 512 MiB | `ExtractLimits::max_memory_bytes` |
| OCR page cap | 500 pages | `ocr.max_pages_per_file` |

They disagree with one another, and the first one overrides the second.

**The global 25 MiB guard is not a SPEC-0008 rule.** It sits in the engine
(`MAX_FILE_BYTES`) and rejects every format before extraction, so the per-format
256 MiB PDF cap, 128 MiB Office cap, and 256 MiB mail cap are unreachable. A
259 MiB PDF never reaches PDFium or OCR.

**A local probe on 2026-12-03 measured what that costs.** A private
271,677,809-byte (259.1 MiB), 1,305-page text-layer PDF produced 1,163,375
normalized characters, 21,179 blocks, and 0 OCR candidates; every page had at
least 88 characters. The real extractor took 1.76 s. It is 3.1 MiB over the
256 MiB PDF cap, more than 10× the 25 MiB engine cap, and its peak working set
was **831 MiB** with the current full-file read and **557 MiB** with a lazy
PDFium load — above the 512 MiB memory cap in both cases. This is a text-layer
document, not a scan. File bytes are not a proxy for text volume, and the three
caps reject a document whose indexing cost is modest.

The opposite case also exists: a 259 MiB image-only PDF may contain a few
hundred pages and need OCR. Its work is measured in pages and OCR candidates,
not bytes. The current stack blocks both cases with the same number.

**Hard skips are not transparent.** `TooLarge` and `TooManyChars` are permanent
skips, and for a newly discovered file they commit no file row and no filename
entry; only `Empty` and `ImageOnly` get one (SPEC-0008-R8). A user cannot even
find the file by name.

**The text and chunk caps are internally inconsistent.** At the deployed
1,200-char window with 200-char overlap, 5M characters is about 5,001 chunks.
At the 384/48 structured recipe it is about 4,651; at the 256/32 target recipe
it is about 6,975. A 4,000-chunk cap therefore covers only 4.0M, 4.3M, or 2.9M
characters respectively. At 8M characters and 256/32 the figure is about
11,160 chunks, and the current 2,000 cap would keep only ~18%.

The 2,000 cap is also not active on the desktop path today: the deployed
`chunk_text` has no cap, and `max_chunks_per_file` only applies when a
`SEEKY_CHUNK_PROFILE` or the structured chunker is used. The current combination
only survives because the deployed path ignores the cap; promoting the
structured chunker without recalculating it would silently drop most of a large
document.

Finally, [ADR-0018](0018-lexical-first-availability.md) already establishes the
right model at the index level: lexical search works first, semantic coverage
grows in the background, and the UI reports coverage. This ADR applies the same
model **inside a large document**.

## Decision

1. **Input caps are per format; the engine has no global file-size cap.**
   `MAX_FILE_BYTES` is removed and every enqueued file is checked against
   `ExtractLimits::for_format`. The PDF input cap becomes **512 MiB
   provisional** (was 256 MiB); Office/e-book stays 128 MiB, mail 256 MiB, and
   text/light markup 32 MiB. A file above its input cap is a typed skip, not a
   partial document. 512 MiB is chosen because the measured real file is
   259.1 MiB and the existing 256 MiB cap rejects it by 3.1 MiB; the exact value
   is owned by the large-document report.

2. **Size, page, chunk, OCR, deadline, and memory limits are per-pass work
   budgets, not file-lifetime verdicts.** When a budget is reached, the pass
   stops at a safe boundary (a block, a page, or a committed chunk batch) and
   returns a partial result with an explicit coverage record. It does not return
   `TooManyChars` or `TooLarge` for a soft budget. Hard rejection remains for
   binary content, encryption, malformed input, and the per-format input cap.
   Provisional defaults:
   - `max_extract_chars` = **5,000,000** per pass;
   - `max_pages_per_pass` = **2,000** for paginated formats;
   - `max_ocr_pages_per_pass` = **500**;
   - `max_semantic_chunks_per_pass` = **4,000**;
   - `deadline` = **20 s** per pass;
   - `max_memory_bytes` = **512 MiB** general, **1 GiB PDF** provisional.

   The PDF memory figure is required by the measured 557 MiB lazy-load peak and
   831 MiB full-read peak; it is within the R3 ceiling of 1.5 GB and must be
   re-measured for O2 when OCR runs on a large scan.

3. **Extraction ranges are resumable, contiguous, and non-overlapping.**
   A document over `max_extract_chars` or `max_pages_per_pass` is processed in
   deterministic ranges: character ranges aligned to block boundaries for text,
   page ranges for PDF. Each range is a complete extraction of that range; a
   later pass continues at the next uncommitted range. A file is `complete` only
   when every range and every vector is committed. A range boundary never cuts
   a page, a block, or a Unicode scalar value, and committed passages are never
   duplicated.

4. **Lexical and semantic coverage have separate budgets.** The fast lane
   commits every passage of the extracted text (up to the extraction budget) and
   the lexical index covers it. The semantic lane embeds at most
   `max_semantic_chunks_per_pass` cache-miss passages per pass and enqueues a
   low-priority backfill for the rest. A file with missing vectors stays
   lexically searchable, is reported as semantically partial, and does not hide
   its results. This extends ADR-0018; embedding completeness is eventual, not a
   prerequisite for finding the file.

5. **Chunk caps are derived, not hardcoded.** The 2,000 default is withdrawn.
   If a per-file chunk cap is kept, it must be at least
   `ceil(max_extract_chars / effective_stride) + margin` for the active recipe
   (about 5,001 at 1,200/200, 4,651 at 384/48, and 6,975 at 256/32 for 5M
   characters). It must never truncate lexical content below the extraction
   budget. Semantic work is bounded by `max_semantic_chunks_per_pass`, not by
   `max_chunks_per_file`.

6. **PDF input is probed lazily.** The PDF extractor reads only a bounded
   prefix for the `%PDF-` signature and a bounded tail for the `/Encrypt`
   trailer hint, loads the document from its path through PDFium, takes
   encryption from PDFium's typed load error as the authority when PDFium is
   available, and records `bytes_read` from metadata. It must not hold the
   entire PDF in a `Vec<u8>`. This is what makes the 512 MiB input cap safe:
   the measured peak drops from 831 MiB to 557 MiB before the page text is
   normalized.

7. **OCR is per-pass and resumable.** `ocr.max_pages_per_file` becomes
   `max_ocr_pages_per_pass` (500 provisional). A pass OCRs at most that many
   candidate pages, excludes pages that already have valid provenance, commits
   `PartialOcred { pages, pages_skipped }`, and enqueues the next page range at
   bulk priority. The file becomes `Ocred` only when every candidate page is
   committed. No page is OCR'd twice, and a cap is counted, never silent. A
   blank-page prefilter is a later optimization, not part of this decision.

8. **Every enqueued supported file gets a file row and a filename entry.**
   A hard skip (`Binary`, `Encrypted`, `TooLarge`, `Timeout`, `Corrupt`) commits
   the file row and filename entry with empty content and the typed reason in
   health. A partial file commits the file row, the passages it has, and its
   coverage reason. No content, name, or path enters a log, event, or metric;
   only counts and typed reasons do. This widens SPEC-0008-R8 from
   `Empty`/`ImageOnly` to every enqueued supported file.

9. **Coverage is persisted and visible.** A file carries a
   `Coverage { complete, chars_indexed, chars_total, pages_indexed,
   pages_total, reason }` record (optional totals where the format cannot know
   them without reading everything). Health and result-level flags expose
   "partially indexed" and the reason; the existing `files_partial` counter
   remains the semantic-coverage view. UI strings ship in English and
   Portuguese. A partial file is never presented as complete.

10. **A reindex never silently downgrades coverage.** If a file's content is
    unchanged and the new pass would cover less than the stored version, the
    stored version is kept and the reason is recorded. If the file changed, the
    new partial version replaces the stale one and records its coverage. A user
    action that explicitly asks for a rebuild may replace it only with the
    partial reason visible.

**Forbidden by this ADR:** reintroducing a global file-size cap; making a soft
budget a permanent skip; using `max_chunks_per_file` as the semantic budget;
buffering a whole PDF before PDFium; raising the OCR page cap without per-pass
resumption; hiding a truncation, cap, or missing-range count.

## Consequences

- **Positive:** the measured 259 MiB text-layer PDF becomes indexable; 200 MiB
  scanned PDFs reach OCR; no supported file disappears because of a byte count;
  per-pass work is bounded; lexical search remains immediate; filename search
  survives hard skips; the existing `files_partial`/`rebuild_targets` machinery
  can carry semantic backfill.
- **Negative:** the engine, store schema, job model, and health UI grow a
  coverage concept; partial files need backfill scheduling and fairness;
  PDF extraction may use up to 1 GiB; more passages mean more disk and lexical
  indexing work; the exact values are provisional and need a report.
- **Specs to amend on acceptance:** SPEC-0008 §4.5 and R4/R7/R10/R13/R22;
  SPEC-0007 R17 (per-pass semantic budget and backfill trigger); SPEC-0009
  R18/R25 (`max_pages_per_pass`, `PartialOcred`, resume). The plan gains a
  work package for large-document handling; the ADR index moves 0058 to
  Accepted; the decision log records the limits.
- **Benchmarks required before the values are locked:** a synthetic 259 MiB /
  1,305-page text PDF with the same page/byte/text ratio; a 200 MiB image-only
  scan; 5M and 20M character text; queries with answer passages at 10 %, 50 %,
  and 90 % of the document. Measure I1, I3, R3, S2/S5 during OCR, O1/O2, peak
  RSS, and tail recall. The private fixture is never committed.
- **Follow-ups, not this decision:** content-defined or anchored chunking for
  large files (the fixed window re-embeds every later chunk after an edit);
  token-aware chunk sizing for CJK and code (1,200 chars is ~750 CJK tokens,
  above the model maximum); blank-page OCR prefilter; avoiding duplicate
  `file_contents` storage; a same-binary worker process for extreme PDFs if
  1 GiB is still not enough.
- **Phasing:** the first implementation slice lands the per-format input caps,
  the lazy PDF probe, and the filename entry for permanent skips. The 5M
  character, 2,000-page, 4,000-chunk, and 500-OCR-page values stay Open in the
  amended specs until the partial-coverage and backfill machinery lands, so the
  first slice never increases the number of hard skips.
- **Until those requirements land:** the current 8M character cap, deployed
  chunker, and OCR page cap remain in force; no code may claim the unlanded
  parts of this policy.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the 25 MiB global cap and skip oversized files | The measured 259 MiB text PDF is a valid, cheap document; 200 MiB scans never reach OCR; the user loses even name search. |
| Raise the global cap to 512 MiB and change nothing else | Text and Office would read huge files; no page/char budget; the full PDF read still doubles memory; the first oversized file still becomes a permanent skip. |
| Only lower the text cap to 5M and raise 2,000 to 4,000 | More files become permanent skips; the 2,000 cap is not deployed; 4,000 still covers only 4.0M/4.3M/2.9M characters depending on the recipe; the PDF case is untouched. |
| Prefix-truncate every oversized document | The tail and middle become invisible; lexical coverage is lost as well as semantic; no way to resume. |
| Keep the full PDF read and raise the memory cap | 831 MiB versus 557 MiB for the measured file; more OOM risk; the read is pure waste for header/encryption checks. |
| Raise the OCR page cap to 2,000 | 500 pages is already ~4.5 min at 0.55 s/page or ~11 min at 1.34 s/page; 2,000 blocks the semantic lane for much longer and delays every other file. |
| Use a worker process only | Contains native memory but does not define per-pass budgets, coverage, or backfill; a useful follow-up for extreme files, not a substitute for this policy. |
| Store the full text once in `file_contents` and again in passages | The measured file is 259 MiB; duplicate text is a separate storage issue, not a reason to skip it. |

## Evidence

### Local probe (2026-12-03, Windows 11 x64, release build, pinned PDFium)

The fixture is a private local document; only counts are recorded here and it is
never committed.

| Measurement | Value |
|---|---:|
| File size | 271,677,809 bytes (259.1 MiB) |
| Pages | 1,305 |
| Normalized characters | 1,163,375 |
| Blocks | 21,179 |
| Pages with any text / at or above 40 chars | 1,305 / 1,305 |
| OCR candidates | 0 |
| Minimum chars on a page | 88 |
| Extraction time (real seam) | 1.76 s |
| PDFium load | 10–11 ms |
| Text-layer scan | 1.39–1.93 s |
| Peak working set, current full-file read | 831 MiB |
| Peak working set, lazy PDFium load probe | 557 MiB |

The current caps reject it three times over: the engine guard at 25 MiB, the
SPEC-0008 PDF cap at 256 MiB (3.1 MiB short), and the extraction memory cap at
512 MiB (831 MiB measured, 557 MiB even without the full read).

After the Phase 1/2 implementation, the same file under the ADR's limits
(512 MiB input, 1 GiB PDF memory, 5M chars, 2,000 pages) extracts in 1.83 s
with 1,163,375 characters, 21,179 blocks, complete coverage, and a 581 MiB peak
working set. A one-page range probe returned `next_page = 2` and committed the
first two pages before stopping, confirming the range path.

The committed synthetic report is
[`2026-12-03-large-documents`](../benchmarks/results/2026-12-03-large-documents/report.md):
271,673,848 bytes, 1,305 pages, 1,233,728 characters, 336 ms, 35.0 MiB peak on
the synthetic text fixture, plus the soft-memory and range tests. It supports
the provisional values but does not lock them; an image-only OCR scan and the
same-binary worker remain follow-ups.

Decisions 9-10 are implemented by SPEC-0008 v0.11 R29-R30 (D-0216). A partial
hit carries the typed `partial_reason`, `Engine::document` exposes the persisted
`Coverage`, `IndexStatus` carries the per-reason `files_truncated` breakdown,
the desktop renders localized English/Portuguese labels with the reason in
results, preview, and health, and
`unchanged_lower_coverage_keeps_the_stored_version` proves that an unchanged
file is never downgraded. SPEC-0008 v0.12 (D-0217) completes the health half:
a completed OCR pass makes an image-only file complete (including a legacy
`hard_skip` row), and files with no indexable content are counted under their
typed `JobErrorKind` in the `files_skipped`/`skipped_reasons` breakdown instead
of being hidden or reported as partial.

### Code and arithmetic

- `crates/seeky-engine/src/indexer.rs:77,126` — the 25 MiB global guard.
- `crates/seeky-core/src/extraction.rs:1089-1109,1301-1310` — per-format caps,
  8M chars, 512 MiB, 2,000 chunks.
- `crates/seeky-extract/src/formats/pdf.rs:54-68` — full-file read before
  PDFium.
- `crates/seeky-extract/src/blocks.rs:158-165` — `TooManyChars` hard error.
- `crates/seeky-extract/src/chunk.rs:1-2` — deployed 1,200/200 window, no cap.
- `crates/seeky-extract/src/chunking/mod.rs:208-216` — the 2,000 cap in the
  structured path.
- `crates/seeky-engine/src/indexing/ocr.rs:59-75,961-963` — 500-page OCR cap.
- `crates/seeky-store/src/db.rs:1795-1833` — `files_partial` already exists.

At 5M characters, the required chunk count is about 5,001 at 1,200/200, 4,651
at 384/48, and 6,975 at 256/32. A 4,000 cap covers about 4.0M, 4.3M, and 2.9M
characters respectively. At 8M characters and 256/32, the figure is about
11,160 chunks; 2,000 keeps ~18 %.
