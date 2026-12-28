# ADR-0128 — A scanned page has its own time limit, and it follows the mode

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); decision 2 amended before it reached `main`, accepted by the same reviewer on the same day; the words "and this engine" of decision 1 superseded by [ADR-0129](0129-a-new-ocr-model-does-not-read-pages-again.md)
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0127](0127-a-slower-core-gets-more-time-for-a-file.md) (decision 3, only for the drawing of a page for OCR)
- **Related:** [ADR-0058](0058-large-document-work-budgets.md), [ADR-0060](0060-incremental-ocr-passes.md), SPEC-0009-R18, plan `2026-12-27-ocr-page-time-limit`

## Context

SPEC-0009-R18 gives the drawing of a page 20 s and ends the OCR of the whole file when they are over. This limit was never
connected to the app. When it works, two parts of the rule do harm: one heavy drawing costs the text of all other pages
of its file, and a page that is drawn in time on a performance core can miss the limit on an efficient one. ADR-0127
forbids a limit that is chosen without a look at the slower place, but it left out OCR.

## Decision

1. **The limit is for one page.** A page that takes longer is a failed page with the reason "timeout". The other pages of
   the file are read. The failed page is not tried again for this version of the file and this engine.
2. **A page has 20 s, and 40 s when its drawing starts while the thread plan for the processor asks for EcoQoS.** PDFium
   always draws on the processor. What passes between two checks of the limit counts for at most half of it: a computer
   that slept once, or a preview that had the library, must not end a page for good that needs little time itself. A page
   whose drawing is finished is kept, also over its time.
3. **PDFium draws in slices of about 50 ms, with 10 ms of sleep between them.** The limit is checked there, and other work
   with PDFium gets the lock of the library. PDFium pauses only between the objects of a page, so one object that takes
   long is finished first.
4. **A panic while a page is read ends that page only**, as in the text extraction.
5. The limit of a pass (ADR-0060) and the limits on pixels and bytes stay. The latter bound the decoding of a picture
   file, which cannot be interrupted.

## Consequences

- A document with many heavy pages can use 20 s or 40 s for each of them, but a pass ends after its own limit, and other
  files get their turn.
- A page that needs many slices takes about a fifth longer because of the sleep, and that time counts against its limit. A
  page that is drawn in one slice, like most scans, pays nothing.
- A page with an object that takes longer than half of the limit has more time than the limit says; a second such object
  ends it, unless it is the last. Such an object cannot be interrupted anyway.
- `seeky-extract` gets a module with `unsafe` code, because the safe interface of the binding has no way to pause.
- Forbidden: a limit for PDFium that gives up a thread which is still inside the library. That thread keeps the lock, and
  every other PDF waits for it.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| The limit ends the file, as R18 said | 199 good pages lost for one bad one |
| 20 s in both modes | Pages would be lost to save energy (ADR-0127) |
| Count the time of the processor, not of the clock | The user waits by the clock, and other lanes too |
| A second process for PDFium that can be killed | ADR-0008 |

## Evidence

Measurements in the plan `2026-12-27-ocr-page-time-limit`, on synthetic pages with a limit of 3 s: pages with many objects
stopped at most 0.5 s after the limit. Pages with everything inside one form object stopped only when it was finished,
after 13 s and 20 s (before the rule about half of the limit, which keeps such a page). Two pages that ended in time had the same pixels as with one call. These pages were
drawn at 200 dpi; the application draws at 300 dpi, where they need more than twice the time. In the application, 40 PDF files
with text took 7.3 times as long during a heavy page as alone in the default mode, and 6.0 times at full speed (step S3.1).
