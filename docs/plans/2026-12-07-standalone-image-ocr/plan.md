# Opt-in standalone image OCR (PNG, JPEG, WebP, TIFF, BMP)

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer, 2026-12-07
- **Updated:** 2026-12-07
- **Branch:** plan/standalone-image-ocr
- **Records:** ADR-0078; SPEC-0007 (R40), SPEC-0008 (R6, Appendix A, Appendix B), SPEC-0009 (R17, standalone image relevance gate), SPEC-0002, SPEC-0014

## Current state

- **Next:** none — all 5 waves (11/11 steps) completed and verified green. Manual desktop theme × locale check queued in `docs/plans/maintainer-queue.md`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace && cd apps/desktop && npm run build && npm run test:unit && npm run i18n:check && npm run theme:check`
- **Notes for the next agent:** All ADR-0078 requirements (`SPEC-0008-R33`, `SPEC-0009-R38`, `SPEC-0014-R99`) are `Implemented`. AVIF/HEIC and multi-page TIFF remain intentionally out of scope for v1.

## Context and goal

Seeky already runs local CPU-first PP-OCRv6 transcription on scanned PDF pages (`SPEC-0009`, ADR-0049) and already implements bounded PNG, JPEG, and WebP decoding in `crates/seeky-extract/src/ocr/image.rs` (`SPEC-0009-R17`). However, standalone image files (scanned documents saved as PNG/JPEG/TIFF, receipts, bills, screenshots) are never indexed today because:

1. `seeky_core::SUPPORTED_EXTENSIONS` (`crates/seeky-core/src/extraction.rs`, `SPEC-0008` Appendix A) excludes all image extensions, so the ingress gate (`crates/seeky-engine/src/indexing/ingress.rs`) drops every image file before a job or file row is created.
2. The production OCR rasterizer `PdfiumPages` (`crates/seeky-engine/src/indexing/ocr_lane.rs:58-92`) only accepts `.pdf` files.

**Goal:** Allow users to opt in to indexing text inside standalone image files (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp`) through the existing local OCR pipeline, while keeping the feature **off by default** and filtering out both **too-small files** (icons, favicons, thumbnails) before OCR and **too-short or irrelevant OCR output** (stray artifacts on photos) after OCR.

## Scope and non-scope

- **In scope:**
  - Opt-in `FileClass::Image` gated by `index.image_ocr` (default `false`), mirroring `index.code_indexing` (ADR-0024): turning it on enqueues existing image files at background priority (band 4); turning it off removes image entries and stops accepting image changes.
  - Supported formats in v1: `png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp` (pure-Rust decoding via `image` crate).
  - Pre-OCR size and dimension gate: skip files below `ocr.image.min_bytes` (provisional 4 KiB) or below `ocr.image.min_side_px` (provisional 128 px on the shorter side) in the fast lane without running OCR.
  - Post-OCR relevance gate for standalone images: convert too-short, punctuation-only, or low-confidence OCR output into `OcrPageOutcome::NoText` (zero passages persisted, provenance recorded so the file is never re-OCR'd unless changed).
  - Desktop Settings toggle (`get_image_ocr` / `set_image_ocr`) with English and Portuguese copy.
- **Not in scope:**
  - **AVIF and HEIC/HEIF** decoding (postponed to a follow-up plan/ADR due to decoder license, D1 installer size, and native build complexity).
  - **Multi-page TIFF** iteration beyond page 1 (v1 decodes frame 1 only, keeping `SPEC-0009-R17`'s single-page contract; multi-page TIFF can follow later).
  - **Visual/semantic photo search** (image embeddings / CLIP / SigLIP — remains a separate optional pack under ADR-0023).
  - **Image captioning or VLM description** (prohibited by P6 and ADR-0021; verbatim OCR transcription only).

## Approach and rejected alternatives

### Design

1. **Opt-in file class (`FileClass::Image` + `index.image_ocr`, default `false`):**
   - Adds `FileClass::Image` and `DocumentFormat::Image` in `seeky-core`, mapping `png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp` in `SUPPORTED_EXTENSIONS`.
   - `ingress.rs`, `reconcile.rs`, and `scheduler.rs` accept `FileClass::Image` only while `index.image_ocr` is `true` (exact parity with `FileClass::Code` / `index.code_indexing`).
   - `Engine::set_image_ocr(true)` persists `index.image_ocr = "true"`, updates the scheduler's atomic flag, and enqueues existing image files across active roots at background priority (band 4). `Engine::set_image_ocr(false)` persists `"false"`, updates the flag, and removes image entries from the store/indexes while leaving documents and code intact.
2. **Pre-OCR size and dimension filter (fast lane, zero OCR cost):**
   - `ImageExtractor` in `seeky-extract` handles `DocumentFormat::Image`:
     - Checks encoded byte size against `[ocr.image.min_bytes, ocr.image.max_bytes]` (provisional `4_096` B .. `67_108_864` B). Below minimum → `ExtractError::Empty` (permanent skip, no OCR job). Above maximum → `ExtractError::TooLarge`.
     - Sniffs magic bytes (PNG, JPEG, WebP, TIFF, BMP) and reads header dimensions without allocating the full pixel buffer (`image::ImageReader::into_dimensions()`). Below `ocr.image.min_side_px` (provisional `128` px on either side) → `ExtractError::Empty`. Above `ocr.max_pixels_per_page` → `ExtractError::TooLarge`. Malformed/unrecognized → `ExtractError::Corrupt`.
     - Eligible images return `ExtractError::ImageOnly`, which records the file row and hands the file to the semantic lane's existing OCR step (`SPEC-0008-R24`, `SPEC-0009-R14`).
3. **Production image rasterizer (`DocumentRasterizers`):**
   - Replace `PdfiumPages` in `OcrLane` wiring with a composite `DocumentRasterizers` that routes `.pdf` to `PdfiumPages` and supported image extensions to `ImagePages` (wrapping `decode_image_bounded` as a 1-page `PageRasterizer`).
   - Images remain independent of PDFium: standalone image OCR works even on builds or environments where PDFium is unavailable.
4. **Post-OCR relevance filter (standalone images only):**
   - After `recognize_page_detailed` produces normalized text for a standalone image, apply a deterministic relevance filter before accepting it as `OcrPageOutcome::Transcribed`:
     - Count Unicode alphanumeric characters (`alnum_chars`) and words containing ≥ 2 alphanumeric characters (`real_words`).
     - Reject as `OcrPageOutcome::NoText` when:
       - `alnum_chars < ocr.image.min_alnum_chars` (provisional `12`), OR
       - `real_words < ocr.image.min_words` (provisional `3`, i.e., strictly `> 2` words), OR
       - alphanumeric ratio among non-whitespace characters is `< 0.5` (rejects punctuation/symbol noise), OR
       - `mean_confidence` (when reported by the OCR engine) is `< ocr.image.min_confidence` (provisional `0.45`).
   - Rejected images resolve to `OcrPageOutcome::NoText` (zero passages, filename entry kept per `SPEC-0008-R8` / `SPEC-0009-R14`, provenance saved with `raster_sha256`, never retried unless the file changes).
   - Scanned PDFs keep their existing behavior unchanged so PDF OCR quality gates (O1–O4) cannot regress.

### Rejected alternatives

- **Default-on whenever `ocr.enabled` is true:** Rejected. Users commonly index `Downloads` or home folders containing thousands of photos and memes; running OCR detection on all of them unexpectedly would burn CPU and inflate index metadata. Opt-in matches ADR-0024 (`index.code_indexing`) and the user's explicit direction.
- **Skip too-small images only inside `OcrLane` after enqueuing a semantic job:** Rejected. Filtering in the fast lane (`ImageExtractor`) avoids creating semantic/OCR jobs or waking the OCR session for icons and thumbnails.
- **Include AVIF/HEIC in v1:** Rejected. Pure-Rust `image` already supports PNG, JPEG, WebP, TIFF, and BMP with permissive licenses (ADR-0022) and minimal binary-size impact (D1). AVIF/HEIC decoders (`rav1d`, `libheif`) add C/asm build or binary-size risk and belong in a dedicated follow-up.
- **Add a new `JobErrorKind::TooSmall` variant:** Rejected for v1. Reusing `ExtractError::Empty` / `JobErrorKind::Empty` keeps the persisted schema, `IndexStatus` payload, and diagnostics i18n surface stable while still recording a permanent skip with zero OCR cost.

### Binding documents amended

- New **ADR-0078** (`docs/adr/0078-opt-in-standalone-image-ocr.md`).
- **SPEC-0007** (`SPEC-0007-R40`): add `FileClass::Image` gated by `index.image_ocr`.
- **SPEC-0008** (`SPEC-0008-R6`, Appendix A, Appendix B): add `FileClass::Image`, `DocumentFormat::Image`, extensions `png`/`jpg`/`jpeg`/`webp`/`tif`/`tiff`/`bmp`, and `ImageExtractor` pre-filter contract.
- **SPEC-0009** (`SPEC-0009-R17` + new requirement for standalone image relevance filter): extend image decoding to TIFF and BMP and specify the post-OCR relevance filter.
- **SPEC-0002** & **SPEC-0014**: add `Engine::image_ocr()` / `Engine::set_image_ocr(bool)`, Tauri commands `get_image_ocr` / `set_image_ocr`, and the Settings toggle.

## Waves

### Wave 1 — ADR and spec amendments

- [x] S1.1 Write `docs/adr/0078-opt-in-standalone-image-ocr.md` and register it in `docs/adr/README.md`.
- [x] S1.2 Amend `SPEC-0007`, `SPEC-0008`, `SPEC-0009`, `SPEC-0002`, `SPEC-0014`, and `docs/specs/README.md` with the new requirements, Appendix A/B rows, and §6.1 test names.

**Acceptance:** ADR-0078 is accepted (maintainer or delegated reviewer per ADR-0029); spec amendments are reviewed and `python tools/spec-tests/spec_tests.py --check` stays green (new requirements marked `Draft` / `Planned` until implemented).
**Tests:** `python tools/spec-tests/spec_tests.py --check`, `python tools/plan-status/plan_status.py --check`.

### Wave 2 — Core types, TIFF/BMP decoding, and pre-OCR filter

- [x] S2.1 Add `FileClass::Image`, `DocumentFormat::Image`, image extensions (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp`), and `ocr.image.*` config defaults to `seeky-core`.
- [x] S2.2 Enable `tiff` and `bmp` features on `image` in workspace `Cargo.toml` (verify `cargo deny check`), extend `crates/seeky-extract/src/ocr/image.rs` to decode TIFF and BMP and inspect header dimensions without full allocation.
- [x] S2.3 Implement `ImageExtractor` in `crates/seeky-extract/src/formats/image.rs` and register it in `InProcessExtraction`: skips too-small files (`< min_bytes` or `< min_side_px`) as `ExtractError::Empty`, oversized as `TooLarge`, malformed as `Corrupt`, and eligible images as `ImageOnly`.

**Acceptance:** `classify_extension` maps all 7 image extensions to `(DocumentFormat::Image, FileClass::Image)`; `decode_image_file` decodes PNG, JPEG, WebP, TIFF, and BMP and rejects bombs/malformed bytes without panicking; `ImageExtractor` skips tiny icons without decoding full pixel buffers and routes valid document-sized images to `ImageOnly`; `cargo deny check` passes.
**Tests:** `image_extensions_classify_as_opt_in_image`, `tiff_and_bmp_decode_as_page_one`, `too_small_image_is_skipped_before_ocr`, `oversized_image_returns_too_large`, `malformed_image_returns_corrupt_without_panic`, `eligible_image_returns_image_only`.

### Wave 3 — Post-OCR relevance filter and image rasterizer

- [x] S3.1 Implement the standalone-image OCR relevance filter (`is_relevant_image_ocr_text`) in `crates/seeky-extract/src/ocr/` with unit and property tests covering short bills/receipts (`≥ 12` alnum chars and `> 2` words) vs. 1–2 word photo noise, punctuation gibberish, and low-confidence artifacts.
- [x] S3.2 Implement `ImagePages` and composite `DocumentRasterizers` (`PdfiumPages` + `ImagePages`) in `crates/seeky-engine/src/indexing/ocr_lane.rs`, and apply the relevance filter in `OcrPass` for standalone image files (mapping rejected text to `OcrPageOutcome::NoText`).

**Acceptance:** `DocumentRasterizers` rasterizes PDFs via PDFium and standalone images via `decode_image_bounded` (even when PDFium is absent); standalone image OCR outputs that fail the relevance filter resolve to `OcrPageOutcome::NoText` with zero passages and persisted provenance; PDF OCR behavior is unchanged.
**Tests:** `short_or_noisy_image_ocr_text_is_rejected_as_no_text`, `minimal_bill_or_receipt_text_is_accepted`, `relevance_filter_invariants` (proptest), `image_pages_rasterizes_without_pdfium`, `standalone_image_irrelevant_ocr_writes_no_passages_and_is_not_retried`.

### Wave 4 — Engine opt-in gate, backfill, and end-to-end tests

- [x] S4.1 Wire `FileClass::Image` and `index.image_ocr` (default `false`) through `ingress.rs`, `reconcile.rs`, `scheduler.rs`, and `Engine::image_ocr()` / `Engine::set_image_ocr(bool)` (enqueuing existing images at band 4 when enabled, removing image entries when disabled).
- [x] S4.2 Add end-to-end `seeky-engine` integration tests with a fake `OcrEngine` covering the full lifecycle: ignored while off, tiny icon skipped, textless/noisy photo produces `NoText` with no passages, text-bearing image becomes searchable, and toggling off removes image entries without affecting documents.

**Acceptance:** Default config ignores all image files with zero overhead; enabling `index.image_ocr` indexes text-bearing images and skips tiny/irrelevant ones; disabling removes image entries cleanly; all existing tests and `spec_tests.py --check` pass (mark new spec requirements `Implemented`).
**Tests:** `image_file_change_is_not_accepted_while_image_ocr_is_off`, `enabling_image_ocr_enqueues_existing_images_and_indexes_text`, `disabling_image_ocr_removes_image_entries_only`, `standalone_image_ocr_end_to_end_filters_small_and_irrelevant`.

### Wave 5 — Desktop Settings UI, i18n, and manual check queue

- [x] S5.1 Expose `get_image_ocr` and `set_image_ocr` Tauri commands in `apps/desktop/src-tauri` and add typed wrappers in `apps/desktop/src/api/desktop.ts`.
- [x] S5.2 Add the opt-in image OCR toggle in Desktop Settings (`apps/desktop/src/settings/`), add `en` and `pt` i18n catalog entries, add frontend unit tests, update `CHANGELOG.md`, and add the manual desktop check (both themes × en/pt) to `docs/plans/maintainer-queue.md`.

**Acceptance:** Settings displays the off-by-default image OCR toggle in English and Portuguese across light and dark themes; toggling invokes `set_image_ocr` and updates UI state cleanly; `npm run build`, `npm run format:check`, `npm run theme:check`, `npm run i18n:check`, and `npm run test:unit` all pass.
**Tests:** `image_ocr_setting_defaults_off_and_persists_toggle`, `settings_renders_image_ocr_toggle_in_en_and_pt`, `npm run i18n:check`, `npm run theme:check`.

## Affected files and modules

- **Docs:** `docs/adr/0078-opt-in-standalone-image-ocr.md`, `docs/adr/README.md`, `docs/specs/SPEC-0002-engine-api.md`, `docs/specs/SPEC-0007-indexing-pipeline.md`, `docs/specs/SPEC-0008-document-extraction.md`, `docs/specs/SPEC-0009-ocr-asset-pack.md`, `docs/specs/SPEC-0014-desktop-experience.md`, `docs/specs/README.md`, `docs/plans/maintainer-queue.md`, `CHANGELOG.md`
- **Workspace:** `Cargo.toml` (`image` features `tiff`, `bmp`)
- **`seeky-core`:** `crates/seeky-core/src/extraction.rs`, `crates/seeky-core/src/lib.rs`, config defaults
- **`seeky-extract`:** `crates/seeky-extract/src/ocr/image.rs`, `crates/seeky-extract/src/ocr/mod.rs`, `crates/seeky-extract/src/ocr/relevance.rs` (new), `crates/seeky-extract/src/formats/image.rs` (new), `crates/seeky-extract/src/formats/mod.rs`, `crates/seeky-extract/src/registry.rs`, `crates/seeky-extract/src/detect.rs`, `crates/seeky-extract/src/lib.rs`
- **`seeky-engine`:** `crates/seeky-engine/src/indexing/ingress.rs`, `crates/seeky-engine/src/indexing/reconcile.rs`, `crates/seeky-engine/src/indexing/scheduler.rs`, `crates/seeky-engine/src/indexing/ocr.rs`, `crates/seeky-engine/src/indexing/ocr_lane.rs`, `crates/seeky-engine/src/engine.rs`, `crates/seeky-engine/tests/`
- **Desktop app:** `apps/desktop/src-tauri/src/projections.rs`, `apps/desktop/src-tauri/src/lib.rs`, `apps/desktop/src/api/desktop.ts`, `apps/desktop/src/settings/`, `apps/desktop/src/i18n/`, `apps/desktop/tests/unit/`

**Public contracts changed (`AGENTS.md` §4.2):**
- `seeky_core::FileClass` (adds `Image` variant) and `DocumentFormat` (adds `Image` variant)
- `seeky_core::SUPPORTED_EXTENSIONS` (adds `png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp`)
- Persisted settings keys: `index.image_ocr` (default `false`), `ocr.image.min_bytes`, `ocr.image.min_side_px`, `ocr.image.min_alnum_chars`, `ocr.image.min_words`, `ocr.image.min_confidence` — all additive; old settings files load with defaults unchanged.
- `Engine` API: `image_ocr(&self) -> bool`, `set_image_ocr(&self, enabled: bool) -> Result<bool>`
- Tauri commands: `get_image_ocr`, `set_image_ocr` and TypeScript wrappers in `apps/desktop/src/api/desktop.ts`

## Risks and rollback

- **Photo-heavy folders saturating OCR when opted in:** Mitigated by keeping `index.image_ocr` off by default, running image backfill at background priority (band 4) under the existing governor and memory-pressure ceiling (ADR-0071), skipping small files in the fast lane, and persisting `ocr_pages` provenance for `NoText` images so they are never re-OCR'd.
- **Over-aggressive or under-aggressive text relevance threshold:** Mitigated by making `ocr.image.min_*` configurable and covering edge cases (short receipts, invoice numbers, screenshots vs. photo noise) in unit/property tests; thresholds can be tuned later without schema migration (bumping `ocr.preprocessing_version` if re-OCR is desired).
- **Malformed TIFF/BMP decoder panics or OOM bombs:** Mitigated by `image::Limits` (`max_image_width`, `max_image_height`, `max_alloc`), `max_bytes` pre-check, `catch_unwind` extraction isolation (ADR-0032), and fuzz/malformed-input tests.
- **License / binary size of `tiff` and `bmp` features:** Verified in S2.2 with `cargo deny check` (ADR-0022) and release binary check (D1).
- **Rollback:** Turning `index.image_ocr` off immediately stops image ingress and removes image entries; reverting the branch leaves existing databases and settings files unaffected because all new settings keys are additive and default off.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should enabling `index.image_ocr` in Settings display a note if `ocr.enabled` is off or the OCR pack is not installed? | A: Show subtle inline hint when OCR is unavailable; B: Independent toggles | A (prevents user confusion when enabling image OCR with OCR disabled) | S5.2 |

## Decisions

### D2 — Standalone image OCR relevance threshold (2026-12-07)

- By: maintainer
- Options: `≥ 12` alnum chars with `≥ 2` words or 6-char identifier bypass; strict `≥ 12` alnum chars AND `> 2` words (`min_words = 3`)
- Chosen: `≥ 12` alphanumeric chars AND strictly `> 2` words (`ocr.image.min_alnum_chars = 12`, `ocr.image.min_words = 3`, plus alphanumeric ratio `≥ 0.5` and `mean_confidence ≥ 0.45`), because 1–2 word detections on photos/signs are usually noise rather than scanned documents or bills.
- Revert: adjust `ocr.image.min_alnum_chars` / `ocr.image.min_words` defaults in ADR-0078 and `seeky-core`.

### D1 — Keep filename entry for `NoText` standalone images (2026-12-07)

- By: maintainer
- Options: Keep filename entry on `NoText`; remove filename entry on `NoText`
- Chosen: Keep filename entry, consistent with `SPEC-0008-R8` and `SPEC-0009-R14` for image-only PDFs.
- Revert: drop filename entry on `OcrPageOutcome::NoText` for `FileClass::Image` in `seeky-engine`.

## Log

- 2026-12-07 — Antigravity — draft plan written (`docs/plans/2026-12-07-standalone-image-ocr/plan.md`).
- 2026-12-07 — Antigravity — recorded maintainer decisions D1 (keep filename entry on `NoText`) and D2 (`≥ 12` alnum chars AND `> 2` words).
- 2026-12-07 — Antigravity — S1.1: approved by maintainer; wrote ADR-0078 and registered in `docs/adr/README.md`. Next: S1.2.
- 2026-12-07 — Antigravity — S1.2: amended SPEC-0007, SPEC-0008, SPEC-0009, SPEC-0014 for ADR-0078. Wave 1 complete. Next: S2.1.
- 2026-12-07 — Antigravity — S2.1: added `FileClass::Image`, `DocumentFormat::Image`, 7 image extensions, `ImageOcrFilterConfig`, and minimal `ImageExtractor` stub. Next: S2.2.
- 2026-12-07 — Antigravity — S2.2: enabled `tiff` and `bmp` on `image`, added `tiff` to `half` wrappers in `deny.toml`, extended `ocr::image` for TIFF/BMP decoding and header dimension probing. Next: S2.3.
- 2026-12-07 — Antigravity — S2.3: implemented `ImageExtractor` pre-OCR size/dimension/header filter with unit tests. Wave 2 complete. Next: S3.1.
- 2026-12-07 — Antigravity — S3.1: implemented `is_relevant_image_ocr_text` with unit and property tests. Next: S3.2.
- 2026-12-07 — Antigravity — S3.2: implemented `ImagePages`, `DocumentRasterizers`, and standalone-image relevance filter in `OcrPass`; marked `SPEC-0009-R38` Implemented. Wave 3 complete. Next: S4.1.
- 2026-12-07 — Antigravity — S4.1: wired `index.image_ocr` (default off) through reconcile, scheduler, and `Engine::image_ocr()`/`set_image_ocr(bool)`. Next: S4.2.
- 2026-12-07 — Antigravity — S4.2: added end-to-end `standalone_image_ocr` integration tests; marked `SPEC-0008-R33` Implemented. Wave 4 complete. Next: S5.1.
- 2026-12-07 — Antigravity — S5.1: exposed `get_image_ocr`/`set_image_ocr` Tauri commands and TypeScript API wrappers. Next: S5.2.
- 2026-12-07 — Antigravity — S5.2: added Settings UI toggle, en/pt i18n strings, unit tests, `CHANGELOG.md` entry, and manual check in `maintainer-queue.md`; marked `SPEC-0014-R99` Implemented and plan `done`.
