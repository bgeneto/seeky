# Structured visual preview for Office and ODF documents (`.docx`, `.xlsx`/`.xls`, `.pptx`, `.odt`/`.ods`/`.odp`)

- **Status:** in progress
- **Owner:** claude-opus-5-5
- **Approved:** maintainer, 2026-12-08
- **Updated:** 2026-12-08
- **Branch:** `plan/2026-12-08-structured-office-and-odf-preview`
- **Records:** [ADR-0089](../../adr/0089-structured-office-and-odf-preview.md) (amends [ADR-0084](../../adr/0084-preview-rendering-boundary.md) decision 5 alongside [ADR-0088](../../adr/0088-markdown-and-html-preview.md)); [SPEC-0002](../../specs/SPEC-0002-engine-api.md) v0.18 (R64 amendment, R68); [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) v0.29 (R114/R117/R119 amendments, R123)

## Current state

- **Next:** S4.1 — add desktop API wrappers, adapter modes, `OfficePreview.tsx`, `PreviewPane`/`App` wiring, theme-token CSS, `en`/`pt` i18n strings, and frontend unit tests.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test preview_api && cargo test -p seeky-desktop preview::tests`
- **Notes for the next agent:** Front 1 (`plan/ods-and-odp-extraction`) runs in parallel and owns `DocumentFormat`, `SUPPORTED_EXTENSIONS`, `detect.rs`, `formats/odf.rs`, and `SPEC-0008`. Do not touch those files; dispatch preview extraction strictly by lowercase file extension (`docx`, `odt`, `xlsx`, `xls`, `ods`, `pptx`, `odp`).

## Context and goal

Seeky renders visual previews for PDFs, standalone images (ADR-0084), Markdown, and HTML (ADR-0088), while Office (`.docx`, `.xlsx`, `.xls`, `.pptx`) and OpenDocument (`.odt`, `.ods`, `.odp`) hits still fall back to plain-text context windows. Users lose headings, inline formatting, tables, embedded raster figures, spreadsheet tabs/grids, and slide cards/notes.

Goal: deliver a fast, 100% offline, zero-new-dependency structured visual preview across `.docx`, `.odt`, `.xlsx`/`.xls`, `.ods`, `.pptx`, and `.odp` that preserves Seeky's engine-first boundary (ADR-0015), strict privacy redaction (SPEC-0017), zero-HTML-injection pure-React rendering, light/dark themes, and English/Portuguese localization.

## Scope and non-scope

- **In scope:**
  - Extend `PreviewKind` with `Document`, `Spreadsheet`, and `Presentation` and add redacted `PreviewOffice` DTOs in `seeky-core`.
  - Add bounded, zip-bomb-guarded Office/ODF preview extractors in `crates/seeky-extract/src/preview/office.rs` using existing workspace crates (`calamine`, `zip`, `crate::xml`, `crate::zip_support`).
  - Expose `Engine::preview_office(doc_id, sheet_hint, row_hint, slide_hint)` in `seeky-engine` and narrow IPC command `get_preview_office` in `apps/desktop/src-tauri/src/preview.rs`.
  - Add pure-React `OfficePreview.tsx` (document, spreadsheet, and presentation views) wired into `PreviewPane.tsx` and `App.tsx`, styled strictly with existing CSS theme variables, with complete `en`/`pt` i18n catalogs and unit tests.
- **Not in scope:**
  - Adding `.ods` / `.odp` indexing support (`DocumentFormat`, `SUPPORTED_EXTENSIONS`, `detect.rs`, `formats/odf.rs`, `SPEC-0008` — owned by parallel plan `plan/ods-and-odp-extraction`).
  - Pixel-accurate WYSIWYG layout rendering, headless LibreOffice/Office converters, or new Rust/npm runtime dependencies.
  - Inline SVG rendering from Office/ODF containers (raster images only: PNG, JPEG, GIF, WebP, BMP).

## Approach and rejected alternatives

1. **Structured engine DTO + pure-React renderer (chosen):** `seeky-extract` reads bounded structure directly from existing `calamine` (`.xlsx`/`.xls`) and `zip_support` + `xml` (`.docx`, `.odt`, `.ods`, `.pptx`, `.odp`) into a tagged `PreviewOffice` enum (`Document` | `Spreadsheet` | `Presentation`). `OfficePreview.tsx` renders pure React elements using existing theme tokens and shared folded-text highlighting from `markdown.ts` — zero `dangerouslySetInnerHTML`, zero iframe, zero scripts, zero new Rust crates, zero new npm packages, zero CSP/capability changes.
2. **Converting Office/ODF to HTML or PDF on disk (rejected):** requires external binaries or heavy conversion crates, breaks D1 installer/dependency budgets, and expands the untrusted-HTML attack surface unnecessarily.
3. **Client-side ZIP/XML parsing in TypeScript (rejected):** violates ADR-0015 (engine-first) and ADR-0006 (shell/webview never reads user files or paths).

Changes to binding documents: amends ADR-0084 decision 5 via [ADR-0089](../../adr/0089-structured-office-and-odf-preview.md), amends SPEC-0002 to v0.18 (R64, R68), and amends SPEC-0014 to v0.29 (R114, R117, R119, R123).

## Waves

### Wave 1 — Plan, ADR-0089, and Spec Amendments

- [x] S1.1 Write plan, ADR-0089, and amend SPEC-0002 (v0.18) and SPEC-0014 (v0.29)

**Acceptance:** Plan passes `plan_status.py --check`; ADR-0089 indexed in `docs/adr/README.md`; SPEC-0002 and SPEC-0014 amended and indexed in `docs/specs/README.md`; `spec_tests.py --check` green.
**Tests:** `python tools/plan-status/plan_status.py --check`, `python tools/spec-tests/spec_tests.py --check`.

### Wave 2 — Core DTOs and Office/ODF Preview Extractors

- [x] S2.1 Add `PreviewKind::{Document, Spreadsheet, Presentation}` and redacted `PreviewOffice` DTOs in `seeky-core` and implement bounded Office/ODF extractors in `crates/seeky-extract/src/preview/office.rs`

**Acceptance:** All 7 extensions (`docx`, `odt`, `xlsx`, `xls`, `ods`, `pptx`, `odp`) produce bounded structured `PreviewOffice` payloads with zip-bomb/size/block/row/col/slide/image caps, never inline SVG, never panic on malformed/truncated/encrypted containers, and redact content in `Debug`.
**Tests:** `office_preview_extracts_docx_structure_and_bounded_raster_images`, `office_preview_extracts_odt_structure_and_blocks_svg_images`, `office_preview_extracts_xlsx_and_ods_sheets_with_row_hint_windowing`, `office_preview_extracts_pptx_and_odp_slides_notes_and_thumbnail`, `office_preview_rejects_zip_bomb_malformed_and_oversized_containers`.

### Wave 3 — Engine API and Narrow Tauri Shell Wiring

- [x] S3.1 Wire `Engine::preview_office` and `preview_info` classification in `seeky-engine` and expose `get_preview_office` in `apps/desktop/src-tauri`

**Acceptance:** `Engine::preview_info` classifies `docx`/`odt` as `Document`, `xlsx`/`xls`/`ods` as `Spreadsheet`, and `pptx`/`odp` as `Presentation`; `Engine::preview_office` resolves `doc_id` safely without logging paths or content; `get_preview_office` accepts only `id` and primitive hint integers and is registered in `tauri::generate_handler!`.
**Tests:** `preview_info_classifies_office_and_odf_documents`, `preview_office_never_logs_paths_or_content_and_redacts_debug`, `preview_commands_take_only_ids_and_primitives`.

### Wave 4 — Desktop Frontend `OfficePreview` UI, Styles, i18n, and Unit Tests

- [ ] S4.1 Add API wrappers, adapter modes, `OfficePreview.tsx`, `PreviewPane`/`App` wiring, theme-token CSS, `en`/`pt` i18n strings, and unit tests

**Acceptance:** Pure-React document/spreadsheet/presentation views render with folded `<mark className="snippet-hit">` highlights, sheet tabs, sticky grid headers, matched-row highlighting, slide cards with collapsible notes, optional cover thumbnail, truncation banner with one-click Text switch, and automatic fallback to Text on failure; `npm run theme:check`, `npm run i18n:check`, `npm run build`, and `npm run test:unit` pass; frontend gzip delta stays well within the +50 KiB budget.
**Tests:** `preview_adapter_maps_office_and_odf_extensions`, `office_preview_renders_document_headings_formatting_tables_and_images_safely`, `office_preview_renders_spreadsheet_tabs_sticky_grid_and_matched_row`, `office_preview_renders_presentation_slides_thumbnail_and_notes`, `office_preview_highlights_folded_terms_shows_truncation_and_falls_back_to_text`, `office_preview_strings_exist_in_en_and_pt`.

### Wave 5 — Closeout, Full Green Suite, and PR

- [ ] S5.1 Mark SPEC-0002-R68 and SPEC-0014-R123 Implemented, update `CHANGELOG.md` and `maintainer-queue.md`, close plan, verify full §5 green suite, and open PR

**Acceptance:** All §5 Rust, Python, and desktop checks pass; manual theme/locale check queued in `docs/plans/maintainer-queue.md`; PR opened against `main`.
**Tests:** Full AGENTS.md §5 suite.

## Affected files and modules

- Docs: `docs/plans/2026-12-08-structured-office-and-odf-preview/plan.md`, `docs/adr/0089-structured-office-and-odf-preview.md`, `docs/adr/README.md`, `docs/specs/SPEC-0002-engine-api.md`, `docs/specs/SPEC-0014-desktop-experience.md`, `docs/specs/README.md`, `CHANGELOG.md`, `docs/plans/maintainer-queue.md`.
- Rust: `crates/seeky-core/src/preview.rs`, `crates/seeky-core/src/lib.rs`, `crates/seeky-extract/src/preview/mod.rs`, `crates/seeky-extract/src/preview/office.rs`, `crates/seeky-extract/src/preview/html.rs` (share `pub(crate)` base64 encoder), `crates/seeky-engine/src/engine.rs`, `crates/seeky-engine/src/lib.rs`, `crates/seeky-engine/tests/preview_api.rs`, `apps/desktop/src-tauri/src/preview.rs`, `apps/desktop/src-tauri/src/lib.rs`.
- Desktop frontend: `apps/desktop/src/api/types.ts`, `apps/desktop/src/api/desktop.ts`, `apps/desktop/src/preview/adapters.ts`, `apps/desktop/src/preview/markdown.ts`, `apps/desktop/src/preview/OfficePreview.tsx`, `apps/desktop/src/preview/PreviewPane.tsx`, `apps/desktop/src/App.tsx`, `apps/desktop/src/App.css`, `apps/desktop/src/i18n/locales/en.json`, `apps/desktop/src/i18n/locales/pt.json`, `apps/desktop/tests/unit/api-boundary.test.ts`, `apps/desktop/tests/unit/preview-adapters.test.ts`, `apps/desktop/tests/unit/preview-office.test.ts`.
- Public contracts (AGENTS.md §4.2): additive `PreviewKind` variants (`document`, `spreadsheet`, `presentation`), additive `PreviewOffice` DTO, additive `Engine::preview_office`, additive Tauri command `get_preview_office` and `DesktopApi.getPreviewOffice`. Fully backward-compatible with existing databases, settings, and search payloads.

## Risks and rollback

- **Malformed/adversarial ZIP or XML containers (zip bombs, huge repeated ODS cells, encrypted files):** mitigated by `zip_support` decompression limits, strict caps on sheets/rows/cols/blocks/slides/images/bytes, and ignoring huge trailing repeat attributes without materializing them. Rollback: revert the PR cleanly (no schema or persisted-format changes).
- **Theme contrast or stray colour regressions:** mitigated by using exclusively existing `--color-*` tokens and enforcing `npm run theme:check`.
- **Parallel branch conflict with Front 1 (`plan/ods-and-odp-extraction`):** avoided by never modifying `DocumentFormat`, `SUPPORTED_EXTENSIONS`, `detect.rs`, `formats/odf.rs`, or `SPEC-0008`.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Manual visual check of Office/ODF structured preview across light/dark themes and `en`/`pt` locales | Human review on Windows/Linux desktop | Queue in `docs/plans/maintainer-queue.md` | Post-PR verification only |

## Decisions

### D1 — Extension-based dispatch in `preview_office` for parallel independence (2026-12-08)

- By: antigravity
- Options: Wait for Front 1 (`DocumentFormat::Ods`/`Odp`) vs. dispatch by lowercase extension in `preview::office` and `preview_info`
- Chosen: Dispatch by lowercase file extension (`docx`, `odt`, `xlsx`, `xls`, `ods`, `pptx`, `odp`), because it avoids touching Front 1's owned files while letting `.ods`/`.odp` previews activate automatically the moment Front 1 merges.
- Revert: Replace extension match with `DocumentFormat` match if desired later.

## Log

- 2026-12-08 — antigravity — S1.1 plan, ADR-0089, and SPEC-0002 v0.18 / SPEC-0014 v0.29 amendments written.
- 2026-12-08 — antigravity — S2.1 added `PreviewKind::{Document, Spreadsheet, Presentation}`, redacted `PreviewOffice` DTOs, and bounded `.docx`/`.odt`/`.xlsx`/`.xls`/`.ods`/`.pptx`/`.odp` preview extractors with 5 unit tests passing.
- 2026-12-08 — claude-opus-5-5 — resumed by claude-opus-5-5 at S3.1 (maintainer-authorized takeover from antigravity without the 24 h stale window). `plan_status` showed S3.1 ticked with no commit: the S3.1 work sat uncommitted in the worktree and was not green — `preview_office_never_logs_paths_or_content_and_redacts_debug` failed because its one-line PPTX fixture produced no indexed passage, so the search never returned the deck.
- 2026-12-08 — antigravity, claude-opus-5-5 — S3.1 wired `Engine::preview_office` and the narrow `get_preview_office` Tauri command (registered in `generate_handler!`), with engine classification/privacy integration tests; the PPTX privacy fixture now carries a realistic sentence so it is indexed and searched. `cargo test -p seeky-engine --test preview_api` (8/8) and `cargo test -p seeky-desktop --lib preview::tests` (2/2) green.
