# ADR-0107 — A page that is too large is made smaller, not refused

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation;
  plan `2026-12-25-search-ranking`)
- **Date:** 2026-12-26
- **Amends:** [ADR-0078](0078-opt-in-standalone-image-ocr.md) decision 4 (the largest picture that is recognized), and
  [ADR-0106](0106-every-file-can-be-found.md) decision 10 (after the update, pictures without text are read again once, too)
- **Related:** [ADR-0058](0058-large-document-work-budgets.md), [ADR-0064](0064-memory-pressure-relief.md),
  [ADR-0091](0091-extractor-recipe-versions.md), [SPEC-0008](../specs/SPEC-0008-document-extraction.md),
  [SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md)

## Context

Text recognition draws a page of a PDF at 300 dots per inch, and `ocr.max_pixels_per_page` allows 16,777,216 pixels. A page of A3
has 17.4 million at that resolution. So Seeky refuses every scanned A3 page, and every scan whose page was stored in pixels, as if one
pixel were 1/72 inch. The person sees a file without text, and nothing says why.

In a copy of a real index, all five PDFs whose recognition failed have this reason: three have a page of A0 size, two were stored at
72 dots per inch. Pictures have the same limit: 14 of 11,388 are refused, and all of them have fewer than 40 million pixels. A
page of A4 scanned at 600 dots per inch has 35 million.

A second fault keeps a repair from helping: a page whose recognition failed is stored as failed, and no later version tries it
again while the file and the engine stay the same.

## Decision

1. **A page of a PDF is drawn at the highest resolution that fits.** When 300 dots per inch would give more than
   `ocr.max_pixels_per_page` pixels, the page is drawn smaller, with the same proportions, so that it has no more than that. The size of a
   page is no reason to refuse it.
2. **A picture above the limit is decoded and reduced.** A picture, or a page of a TIFF, with at most `ocr.image.max_decoded_pixels` pixels
   (new, provisional 40,000,000) is decoded whole and reduced to `ocr.max_pixels_per_page`. Only a larger one is `ImageTooLarge`. These
   are two numbers: what may be decoded, and what the recognizer gets. The filter that looks at a picture before its recognition
   (ADR-0078, decision 4) uses the first one, and so does the preview. The limit on the size of the file stays.
3. **An update tries again what had failed.** The reader of pictures gets a new version for files without text (SPEC-0008-R38), so
   the refused pictures come back; the readers of PDF and TIFF have theirs from ADR-0106. When a reading is stored with a higher version
   than the one it replaces, whether or not the file changed too, the same transaction forgets the failed pages of the file, and a
   recognition that failed as a whole. The recognition of the file then counts as unfinished, as for the other pages of a TIFF
   (ADR-0106, decision 10), so these pages are tried once more, also when recognition is switched on later. Pages that have a result, or
   that hold no text, are not recognized again.
4. The version of the preprocessing does not rise, because pages within the limit are drawn as before.

## Consequences

- Scanned A3 pages, posters, and pages scanned at 600 dots per inch get their text. Small print on a poster can be too small at the
  reduced resolution; the file is found by its name in any case.
- Decoding a picture of 40 million pixels takes about 120 MB for a moment, one picture at a time. Two synthetic pictures of that size
  took more while step S2.20 was written: 287 MB (PNG with transparency) and 364 MB (progressive JPEG with full colour). The gate O2 at
  the end of Wave 2 of the plan measures it again. When recognition would pass O2 (1.0 GB), the new number becomes what fits.
- After the update, pictures without text are read again once. This reads their header, not their pixels, and only the 14 refused
  ones and the failed ones are recognized.
- A document that has text, also recognized text, is not read again for this: a change for files without text does not reach it. When a
  single page of it had failed, that page is tried when the file changes. The real copy has no such document.

## Alternatives considered

| Alternative | Why not |
|---|---|
| A higher limit for every page | Each page would take more memory and time, also those that fit today. The recognizer reduces a page before it looks for lines, so more pixels help little |
| Cutting a poster into tiles | The best result for small print, but it needs rules for lines that cross two tiles. Three files of 49,998 are no reason for it yet |
| Only a reason in the result ("too large") | True, but the person can do nothing about it, and the file can be read |
| Trying failed pages again in each pass | A page that always fails would be tried for ever, and could take the whole time of each pass |

## Evidence / Revert

- Counts of the real copy: plan `2026-12-25-search-ranking`, evidence, section 5, and findings B29 and B30.
- Read by an independent reviewer on 2026-12-26: nothing brought the refused pictures back, a file that was touched at the update
  kept its failure, a recognition that failed as a whole was never tried again, and the preview kept the old limit. Decisions 2 and 3
  say so now.
- To revert: refuse again above the limit. Texts that were recognized meanwhile stay.
