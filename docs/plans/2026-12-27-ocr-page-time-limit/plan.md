# The time limit of a scanned page works in the app

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** llm:claude-sonnet-5-6@revision-unavailable (delegated, ADR-0029; same-model-family limitation), 2026-12-27, with ADR-0128 and the two amendments, after two rounds of changes
- **Updated:** 2026-12-27
- **Branch:** `plan/2026-12-27-ocr-page-time-limit`
- **Records:** ADR-0128 (supersedes in part ADR-0127, decision 3); SPEC-0009 v0.19 (R18, R36), SPEC-0001 v0.14 (§5.3)

## Current state

- **Next:** nothing; the pull request waits for the merge
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-extract ocr::`
- **Notes for the next agent:** the measurements below come from a throw-away program; it is not in the repository

## Context and goal

SPEC-0009-R18 says that the drawing of a page for OCR has 20 s, and is marked as implemented. The code that does it,
`run_bounded_raster` and `decode_image_bounded` in `crates/seeky-extract/src/ocr/guard.rs`, is called only by its own
tests. The app calls the renderer directly (`RasterPages::page` in `crates/seeky-engine/src/indexing/ocr.rs`). So:

1. **A heavy page has no limit.** The lane for images and vectors waits until PDFium is finished.
2. **It also holds up all other PDF files.** The binding has one lock for the whole library, and a page is drawn in one
   call. No other thread can open a PDF or read its text during that time.
3. **A panic while a page is read is not contained in this lane.** The text extraction contains it, and R18 asks for the
   same here.

The old code would not have helped. It gives up a second thread that goes on drawing with the lock in its hands, so the
next pages would run into their own limits without a fault of theirs.

Measured on this computer (Core Ultra 7, performance cores, 200 dpi, synthetic pages, 2026-12-27; without the sleep
between slices that the design below has, and before D4, which lets a page go on after one long object):

| Page | Drawn in one call | Drawn in slices of 50 ms, with a limit of 3 s |
|---|---:|---|
| 20,000 curves | 1.8 s | finished in 3 s (six programs ran at once); **every pixel the same**; longest slice 64 ms |
| 200,000 curves | over 20 s | stopped after 3 s, longest slice 68 ms |
| 1,000,000 curves (23 MB) | not tried | stopped after 3 s, longest slice 65 ms |
| 3,000 transparent areas | 11.5 s | with a limit of 14 s finished in 12 s; **every pixel the same**; longest slice 426 ms |
| 30,000 transparent areas | over 20 s | stopped after 3 s, longest slice 507 ms |
| 3,000 transparent areas inside one form object | – | one slice of 13 s, then stopped |
| 200,000 curves inside one form object | – | one slice of 20 s, then stopped |

**Done means:** a page that takes too long ends as a failed page, the other pages of its file are still read, the file is
not tried again, and other PDF files are read in the meantime, except while PDFium draws one single object.

## Scope and non-scope

- In scope: the limit for drawing a PDF page; the containment of a panic for every page; the removal of the code that
  only tests use; the ADR and the specs.
- Not in scope:
  - Interrupting one single object. PDFium asks for a pause between the objects of a page, never inside a form object, a
    shading, or an image. Such a page is given up when that object is finished. ADR-0008 allows no second process, which
    would be the only way to end it earlier.
  - A limit for decoding a picture file. The decoder cannot be interrupted; the limits on pixels and bytes, which are
    checked before, already bound its time.
  - A limit for opening a document and for reading the content stream of a page: one call each, bounded by the size of
    the file (0.8 s for the page of 23 MB).
  - Showing the reason to the user. The index stores that a page failed, not why; a file with some failed pages is shown
    as partly read, with the text for the limit of pages, as it is today for every broken page. A line in the log names the reason (S2.2).
  - Ending a page earlier when the user pauses the indexing. The pause waits for the page, as today, but now not longer
    than its limit.

## Approach and rejected alternatives

**PDFium draws in slices.** `FPDF_RenderPageBitmap_Start` and `FPDF_RenderPage_Continue` ask a function of ours, between
objects, whether to pause. Ours says yes after 50 ms. Between two slices the thread looks at the clock and sleeps for 10 ms. This is
how a browser draws a PDF.

The sleep is for the other threads. Without it, the thread would take the lock again at once, because the lock of the
binding is not a fair one, and a waiting thread could starve. With it, the others have about a sixth of the time of a page
that needs more than one slice. The price: such a page takes about a fifth longer, and that counts against its limit, so
20 s have about 17 s of drawing. A page of one slice pays nothing.

The clock of a page starts before the page is loaded and runs until its last pixel, so waiting for the lock and the
sleeps count.

The binding `pdfium-render` offers these functions only on the lowest level, and it keeps the handles of an opened
document to itself, also in its newest version (0.9.8). So `crates/seeky-extract/src/ocr/pdfium_draw.rs` opens the document of the OCR
pass itself, with the functions of the binding. It is a small audited module with `unsafe` (SPEC-0001-R6), and nothing
else moves: the text extraction and the preview stay with the safe API. The module

- reads the file through the `NotingReader` of `read.rs`, so that a file that cannot be read stays apart from a broken
  page;
- does what the binding does today for one page, in the same order (`page.rs`, `render_into_bitmap_with_settings`): the
  white background, the flags for annotations and for the order of the bytes, and after the last slice the fields of the
  form, only when the document has one. So filled forms keep their text;
- frees everything in the order that PDFium asks for, also after a page was given up: the drawing
  (`FPDF_RenderPage_Close`), the bitmap, the page, the form, the document, the reader;
- has two callbacks, one for the bytes of the file and one for the pause. A panic in them would end the process, so they
  have no code that can panic.

A panic while a page is read is contained by the pass around each page. The open document is dropped then, and the next
page opens it again.

**The page fails, not the file.** R18 let an exceeded limit end the OCR of the whole file. One heavy drawing in a scan of
200 pages would cost the other 199. The pass already treats a page that is too large or broken as a failed page
(`PartialOcred`), and a page that takes too long becomes one more reason. It is permanent for this version of the file
and this engine, like every failed page.

**The time follows the mode** (ADR-0128): 20 s, and 40 s for a page that starts while the thread plan asks for EcoQoS,
the rule that ADR-0127 has for the text extraction. That ADR left out OCR; its limit had no effect then.

| Alternative | Why not |
|---|---|
| Call the existing `run_bounded_raster` | The thread that is given up keeps the lock of PDFium; every PDF waits for it, and innocent pages fail |
| Draw the page in horizontal strips with the safe API and look at the clock between them | A strip of a page with 20,000 curves took 1.2 s, the whole page 1.8 s: PDFium goes through all objects for each strip. So a strip has no limit either, and a page costs 4 to 14 times as much. It also loses the fields of forms |
| Measure the time after the drawing and mark the page | Nothing ends earlier |
| Refuse pages with many objects | The number of objects does not tell the time: 20,000 curves need 1.8 s, 3,000 areas 11.5 s |
| A change in `pdfium-render` upstream | Good, but not in our hands; the module can go when it exists |

## Waves

### Wave 1 — records

- [x] S1.1 ADR-0128, SPEC-0009 v0.19, SPEC-0001 v0.14, and this plan, accepted

**Acceptance:** a delegated reviewer accepts them.
**Tests:** `spec_tests.py --check` and `plan_status.py --check`.

### Wave 2 — the limit

- [x] S2.1 `pdfium_draw.rs`: a document that is drawn in slices, and `PdfiumRasterizer` on top of it with the time of the
  request; `RasterError::Timeout`
- [x] S2.2 The engine gives each page its time by the mode, counts a page over it as `Failed { Timeout }`, and contains a
  panic of a page. A pass with failed pages writes one line to the log: how many pages failed for which reason, no name
  and no path
- [x] S2.3 `guard.rs` loses the code that only tests used; the index of the specs and the changelog

**Gate:** O1 (time for a page) and O2 (memory) of `seeky-bench ocr`, before and after on the same pages; the change must
stay inside the noise of repeated runs for O1 and must not raise the peak for O2.
**Acceptance:** the seven pages of the table end at the limit or finish, as the table says; every page of the PDF
fixtures has the same pixels as before; drawing a scan (`stages.raster_ms` of the same runs) takes at most 5 % longer. Both are for scans; a heavy page pays for the
sleep, as said above.
**Tests**, written first:

- S2.1 without PDFium: `a_page_is_given_up_when_its_time_is_over` and `a_page_in_time_is_drawn_to_its_end` (the loop
  over the slices, with a clock of the test). With PDFium (`hw-tests`): `a_heavy_page_stops_at_its_limit`,
  `a_page_after_a_given_up_page_is_drawn`, `pages_drawn_in_slices_have_the_same_pixels` (against `render_with_config`; the
  fixtures, a filled form, a page with an annotation; the pause is asked for at every opportunity, and at least one page
  must have had more than one slice), `another_document_is_read_while_a_page_is_drawn` (its text is complete before the
  heavy page ends).
- S2.2: `a_page_over_its_time_fails_alone` (the pages beside it are stored, the file is `PartialOcred`, a second pass
  does not draw it), `a_page_has_twice_the_time_in_the_economical_mode`, `a_page_whose_reader_panics_fails_alone`,
  `failed_pages_are_logged_with_their_reason_and_no_name`.
- S2.3: the tests of the removed functions go with them; `fold_page_outcomes` keeps its test.

### Wave 3 — proof in the app

- [x] S3.1 A release build of the app (with its own data folder) indexes a folder with heavy pages, scans, and text PDFs
  in both modes: the heavy pages end at the limit, every other page is found, and the text PDFs are indexed while the
  heavy page is drawn. The time of a text PDF during a heavy page is at most ten times its time alone. The evidence goes
  into this plan

- [x] S3.2 What the review of the code found (D4): one long wait must not end a page, and a finished page keeps its form

**Acceptance:** as the steps say; a delegated reviewer accepts the amended R18 and ADR-0128.
**Tests**, written first (S3.2): `one_long_wait_does_not_use_up_the_time_of_a_page`,
`a_finished_page_over_its_time_keeps_its_form` (`hw-tests`).

**Evidence (2026-12-27, Core Ultra 7 with 8 performance and 16 efficient cores, Windows 11).** A release build with its own
identifier and its own data folder. For each mode: two PDF files with a page that would take minutes, ten scans, and 40 PDF
files with text (12 pages each). The first try of the default mode ended early with an orderly shutdown on a
thread that only Exit in the tray uses; it was started again from an empty index, hidden in the tray.

| | Default | Full speed |
|---|---:|---:|
| A page of 1,000,000 curves was given up after about | 40 s | 20 s |
| A page of 400,000 curves between two scans, given up after | 40 s | 20 s |
| The two scans beside it (pages 1 and 3) | read and found | read and found |
| The ten scans | read and found | read and found |
| 40 PDF files with text, alone | 1.0 s | 1.1 s |
| The same number while a heavy page was drawn | 7.4 s (7.3 times) | 6.8 s (6.0 times) |

"Found": the search for the words of the page gave this file first, for both scans beside the heavy page and one of the ten
in each mode; all ten have their text in the index. The log has one line for each file with a failed page, and none of the
names of the files or folders.

**The seven heavy pages at 300 dpi.** The application draws at 300 dpi; the table at the top was measured at 200 dpi, where
the same pages need less than half the time. So the seven were drawn again as the application does, with the limit of 20 s of
full speed, one after another on a quiet computer:

| Page | Time | Result |
|---|---:|---|
| 20,000 curves | 4.0 s | read |
| 200,000 curves; 1,000,000 curves; 30,000 transparent areas | 20 s | given up |
| 3,000 transparent areas | 20 s | given up; **the old code finished it, in 30 s** (33 s on efficient cores) |
| 3,000 transparent areas inside one form object | 29 s, one slice | read, because its last slice finished it |
| 200,000 curves inside one form object | 31 s, one slice | read, for the same reason |

So the acceptance of wave 2 holds with one difference from the table: at 300 dpi the page of 3,000 areas ends at the limit
(D3). The price of the pauses was measured for the page of 20,000 curves: 3.3 s before and 3.6 s after on performance cores,
4.9 s and 5.2 s on efficient ones.

**The gate of wave 2.** `seeky-bench ocr` on 40 scans of one page (pictures of 200 dpi in a PDF, drawn at 300 dpi), five runs
before and five after in turn, medians:

| | Before | After |
|---|---:|---:|
| Drawing a page | 32.5 ms | 27.6 ms (15 % less, no page slower) |
| O1, a page with its recognition, p95 | 576 ms | 579 ms (inside the noise: 530 to 732 before, 573 to 691 after) |
| O2, added memory | 808 MB | 808 MB |

**The tests with the real libraries** (`hw-tests`): `seeky-extract` 355 passed; `seeky-engine` 488 passed in the library and 686
in the test programs. Two of these programs (`engine_api`, `release_assets`) check an environment without variables, so they ran
apart from the others.

**Tests:** the full hardware-free suite and the `hw-tests` of `seeky-extract` and `seeky-engine`.

## Affected files and modules

- `crates/seeky-extract/src/ocr/{pdfium_draw.rs (new), pdfium.rs, raster.rs, guard.rs, mod.rs}`, `lib.rs`
- `crates/seeky-engine/src/indexing/{ocr.rs, ocr_lane.rs, lanes.rs}`, `engine.rs` (one more hook of the pass)
- `docs/adr/0128-*`, `docs/specs/SPEC-0009*`, `docs/specs/SPEC-0001*`, the indexes, `CHANGELOG.md`

Public contracts: none changes. The rows of the index have no field for the reason of a failed page, and a stored one is
read back as "could not be drawn". So nothing new is written, and an older app reads the index. An index stays valid: pages
that are stored are not read again. The recipe version stays, because the pixels are the
same.

## Risks and rollback

- **`unsafe` with a C library.** A wrong order of closing can end the process. The module has one owner for each handle,
  the hardware tests give up pages and close documents many times, and the app run repeats it. Rollback: revert S2.1.
- **A page that worked before now fails**, because it needed more than its limit. That is what the limit is for. The file
  counts as partly read, and a line in the log names the reason. It gets a new chance with a new version of the file, of the engine,
  or of the recipe (R33).
- **Different pixels** would read all stored scans again (R20 compares the picture). The test over the fixtures guards
  against it.

## Open questions

None for the maintainer.

## Decisions

### D1 — What a limit ends (2026-12-27)

- By: llm:claude-opus-5-6
- Options: the file (R18 as written); the page
- Chosen: the page, because the pass treats every other broken page like this, and P4 and the purpose of the product ask
  for as much searchable text as can be had. R18 is amended
- Revert: map the timeout to the end of the pass

### D2 — What the acceptance review changed (2026-12-27)

- By: llm:claude-opus-5-6, after the review of llm:claude-sonnet-5-6
- Options: free the lock and go on at once; sleep between two slices
- Chosen: 10 ms of sleep after each slice of 50 ms, because the lock is not fair. The review also found that the reason of
  a failed page is not stored, that the evidence said more than was measured, and that the test of the pixels could pass
  without a single pause. All of it is corrected
- Revert: remove the sleep

### D3 — The limit stays at 20 s, although it was judged at 200 dpi (2026-12-27)

- By: llm:claude-opus-5-6
- Options: keep 20 s and 40 s; raise them for the higher resolution
- Chosen: keep them. The number comes from R18, not from the table, and only a page that needs more than 20 s of drawing is lost
  at full speed (40 s in the default mode). Such a page has thousands of transparent areas or some 100,000 curves and no text of
  its own, because only pages without text go to OCR. An ordinary scan needs 0.03 s. A slower computer reaches the limit with
  lighter pages; no real file of this kind was measured
- Revert: another number in ADR-0128 and R18

### D4 — A long wait counts for at most half of the limit (2026-12-27)

- By: llm:claude-opus-5-6, after the review of the code by llm:claude-sonnet-5-6, which found nothing that blocks
- Found: the limit counts the time of the clock. When the computer sleeps while a page is drawn, or a preview holds the library
  for long, the page fails for good without a fault of its own. A scan of one slice cannot fail like this, but on a slow computer
  a scan may need more than one. Also, a finished page over its time was thrown away when its PDF has form fields
- Options: leave it; measure the wait for the lock apart; let what passes between two checks count for at most half
- Chosen: the last. It covers the sleep of the computer too, needs no other call of PDFium, and a heavy page still ends, because
  its slices are short. The check before the form fields is gone
- Not changed: the preview still draws a page in one call and holds the library meanwhile, as before this plan
- Revert: count the whole time again

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written, with the measurements above
- 2026-12-27 — llm:claude-opus-5-6 — S1.1: accepted after two rounds of changes (D2); next S2.1
- 2026-12-27 — llm:claude-opus-5-6 — S2.1: PDFium draws in slices; the same pixels in ten files at 72 and 200 dpi, a heavy page
  ends at its limit, and another PDF is read meanwhile (tests with the real library). The 50 ms of a slice start when PDFium
  asks for the first time, so waiting for the lock does not use them up. All checks pass (3,733 tests); next S2.2
- 2026-12-27 — llm:claude-opus-5-6 — S2.2: 20 s or 40 s by the mode, asked for each page; a panic ends the page, and one while
  the file is opened ends that file; one line in the log for a pass with failed pages. All checks pass; next S2.3
- 2026-12-27 — llm:claude-opus-5-6 — S2.3: the unused guard is gone, `guard.rs` is `outcome.rs` now, R18 is Implemented. All
  checks pass; next the gate and S3.1
- 2026-12-27 — llm:claude-opus-5-6 — S3.1: proved in the application in both modes, and the gate of wave 2 holds. One page of
  the table ends at the limit at the 300 dpi of the application (D3); next S3.2
- 2026-12-27 — llm:claude-opus-5-6 — S3.2: a long wait counts for at most half of the limit (D4); llm:claude-sonnet-5-6 accepted
  the amended R18 and ADR-0128 (delegated, ADR-0029; same-model-family limitation). Done; the merge is the maintainer's
