# ADR-0078 — Opt-in standalone image OCR (PNG, JPEG, WebP, TIFF, BMP)

- **Status:** Accepted (maintainer directive, 2026-12-07)
- **Date:** 2026-12-07
- **Related:** [ADR-0021](0021-no-generative-models-in-product.md), [ADR-0022](0022-permissive-license-gate.md), [ADR-0023](0023-multimodal-ready-engine.md), [ADR-0024](0024-source-code-indexing-opt-in.md), [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md); [SPEC-0002](../specs/SPEC-0002-engine-api.md), [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md), [SPEC-0008](../specs/SPEC-0008-document-extraction.md), [SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md), [SPEC-0014](../specs/SPEC-0014-desktop-experience.md); [plan](../plans/2026-12-07-standalone-image-ocr/plan.md)

## Context

Seeky already runs local CPU-first OCR (PP-OCRv6, ADR-0049) on scanned PDF pages and already implements bounded PNG, JPEG, and WebP decoding in `seeky-extract` (`SPEC-0009-R17`). Many users store scanned bills, receipts, contracts, and screenshots as standalone image files rather than PDFs. [ADR-0023](0023-multimodal-ready-engine.md) notes that most visual value for primary users comes from verbatim OCR transcription rather than visual embeddings.

At the same time, user folders (`Downloads`, `Pictures`, home directories) frequently contain thousands of photos, icons, and thumbnails that carry no document text. Indexing standalone images by default would spend CPU time and disk metadata on photo libraries and risk adding stray OCR noise from photos.

## Decision

1. **Third file class (`FileClass::Image`), off by default.**
   Supported files now have three classes: `Document` (always indexed), `Code` (opt-in via `index.code_indexing`, ADR-0024), and `Image` (opt-in via `index.image_ocr`, default `false`). While `index.image_ocr` is off, image files are rejected at ingress: no job, file row, filename entry, extraction, or OCR work is performed.
2. **Supported formats in v1.**
   `SUPPORTED_EXTENSIONS` (`SPEC-0008` Appendix A) maps `png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, and `bmp` to `(DocumentFormat::Image, FileClass::Image)`. Each image file is treated as a single-page document (page 1, `SPEC-0009-R17`; multi-page TIFF iteration is deferred). **AVIF and HEIC/HEIF are postponed** to a future ADR because their decoders add license/binary-size/build complexity.
3. **Toggling `index.image_ocr`.**
   Turning `index.image_ocr` on persists `"true"`, updates the scheduler live, and enqueues existing image files across active roots at background priority (SPEC-0007 band 4). Turning it off persists `"false"`, updates the scheduler live, and removes image entries from the store and indexes while leaving documents and code untouched.
4. **Pre-OCR size and dimension filter (fast lane).**
   Before decoding full pixels or scheduling OCR, `ImageExtractor` checks encoded file size and header dimensions against configurable bounds:
   - `ocr.image.min_bytes` (default `4_096` bytes) and `ocr.image.max_bytes` (default `67_108_864` bytes).
   - `ocr.image.min_side_px` (default `128` px on either side) and `ocr.max_pixels_per_page` (default `16_777_216`).
   Files below the minimum size or dimension skip permanently as `ExtractError::Empty` without creating an OCR job. Files above the maximum fail with `ExtractError::TooLarge`; malformed images fail with `ExtractError::Corrupt`. Eligible images return `ExtractError::ImageOnly` so the existing OCR pipeline processes them.
5. **Post-OCR relevance filter (standalone images only).**
   After OCR transcription of a standalone image, the text is accepted as `OcrPageOutcome::Transcribed` only if it meets all of:
   - at least `ocr.image.min_alnum_chars` Unicode alphanumeric characters (default `12`);
   - at least `ocr.image.min_words` words containing ≥ 2 alphanumeric characters (default `3`, i.e., strictly `> 2` words);
   - at least `50%` of non-whitespace characters are alphanumeric;
   - when reported by the OCR engine, `mean_confidence >= ocr.image.min_confidence` (default `0.45`).
   Output failing any check resolves to `OcrPageOutcome::NoText`: zero passages are persisted, the file's filename entry is kept (`SPEC-0008-R8` / `SPEC-0009-R14`), and `ocr_pages` provenance is recorded so the file is never re-OCR'd unless modified. Scanned PDFs keep their existing behavior unchanged.
6. **PDFium-independent image rasterization.**
   `OcrLane` uses a composite `DocumentRasterizers` that routes `.pdf` to PDFium and supported image extensions to `ImagePages` (`decode_image_bounded`), so standalone image OCR works even without PDFium.

## Consequences

- Default behavior, budgets, and benchmarks are unchanged because `index.image_ocr` defaults to `false`.
- Users who opt in can search text inside scanned bills, receipts, and screenshots saved as PNG/JPEG/WebP/TIFF/BMP while icons, tiny thumbnails, and textless/noisy photos are filtered out.
- **Forbidden:** indexing standalone image files while `index.image_ocr` is off; generating captions or non-verbatim descriptions for images (ADR-0021); adding AVIF/HEIC decoders without a permissive-license (ADR-0022) and installer-budget (D1) check.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Enable standalone image OCR by default | Photo-heavy folders would saturate background CPU and create unexpected OCR load |
| Include AVIF and HEIC in v1 | Decoder license, binary size (D1), and native build complexity warrant a separate follow-up |
| Accept any non-empty OCR output on images | 1–2 word noise detections on photos/signs pollute search results |
| Omit `NoText` images from filename search | Breaks consistency with `SPEC-0008-R8` / `SPEC-0009-R14` for image-only files |

## Evidence

Maintainer directive, 2026-12-07 (approving [plan](../plans/2026-12-07-standalone-image-ocr/plan.md) with decisions D1 and D2). Uses the existing PP-OCRv6 engine selected by ADR-0049 and pure-Rust `image` crate decoders verified under `cargo deny check`.
