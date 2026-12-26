# ADR-0089 — Structured Office and OpenDocument preview: zero-dependency bounded DTOs and pure-React rendering (amends ADR-0084)

- **Status:** Accepted (maintainer approval, 2026-12-08); decision 3 changed by [ADR-0111](0111-the-screen-says-what-happened.md): a preview opens at the passage
- **Date:** 2026-12-08
- **Related:** amends [ADR-0084](0084-preview-rendering-boundary.md) (decision 5) alongside [ADR-0088](0088-markdown-and-html-preview.md); [ADR-0006](0006-narrow-webview-capabilities.md), [ADR-0012](0012-two-themes-minimal-ui-en-pt.md), [ADR-0015](0015-engine-first-architecture.md), [ADR-0022](0022-permissive-license-gate.md), [ADR-0062](0062-installer-budget-200-mb.md); [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md), [SPEC-0002](../specs/SPEC-0002-engine-api.md) (R64, R68), [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) (R114, R117, R119, R123), [SPEC-0017](../specs/SPEC-0017-local-diagnostics-and-logging.md); plan [`2026-12-08-structured-office-and-odf-preview`](../plans/2026-12-08-structured-office-and-odf-preview/plan.md)

## Context

[ADR-0084](0084-preview-rendering-boundary.md) introduced visual previews for PDFs and standalone images, and [ADR-0088](0088-markdown-and-html-preview.md) extended visual preview to Markdown and HTML. Office documents (`.docx`, `.xlsx`, `.xls`, `.pptx`) and OpenDocument files (`.odt`, `.ods`, `.odp`) still fall back to plain-text context windows, losing document headings, inline formatting, tables, embedded figures, spreadsheet sheets/grids, and presentation slide cards and presenter notes.

Converting Office/ODF files to PDF or HTML via external suites or heavy rendering libraries would violate D1 installer budgets, P3 offline guarantees, and ADR-0084's zero-new-runtime-dependency posture. Seeky already ships `calamine`, `zip`, a zip-bomb-guarded container reader (`zip_support`), and a zero-dependency streaming XML scanner (`crate::xml`) inside `seeky-extract`.

## Decision

1. **Extend `PreviewKind` and add `Engine::preview_office` (`SPEC-0002-R64`, `SPEC-0002-R68`).**
   - `PreviewKind` adds `Document` (`docx`, `odt`), `Spreadsheet` (`xlsx`, `xls`, `ods`), and `Presentation` (`pptx`, `odp`), each returning `pages: None` from `Engine::preview_info(doc_id)`.
   - `seeky-core` defines a serde-tagged `PreviewOffice` DTO (`Document`, `Spreadsheet`, `Presentation`) with custom redacted `Debug` implementations that emit only structural counts and byte lengths — never text, cells, titles, notes, or image payloads (`SPEC-0017`).
   - `Engine::preview_office(doc_id, sheet_hint, row_hint, slide_hint)` resolves `doc_id` via the store, verifies the extension, invokes `seeky_extract::preview::read_office_preview`, and never logs paths, queries, or document text.
   - A single narrow Tauri command `get_preview_office(id, sheet_hint, row_hint, slide_hint)` accepts only `doc_id` and primitive integer hints — never filesystem paths (`ADR-0006`, `ADR-0015`).

2. **Zero-dependency bounded extraction with strict safety envelopes (`seeky-extract`).**
   - ZIP-based containers (`.docx`, `.odt`, `.ods`, `.pptx`, `.odp`) use `zip_support` decompression limits to defeat zip bombs and reject oversized archives cleanly (`None`, never a panic).
   - **Documents (`.docx`, `.odt`):** extract headings, formatted runs (bold, italic, monospace/code), list items (ordered/unordered with depth), tables, and bounded embedded raster images (`PNG`, `JPEG`, `GIF`, `WebP`, `BMP` only — never SVG; ≤ 256 KiB per image, ≤ 1 MiB total), capped at 400 blocks and 128 KiB text.
   - **Spreadsheets (`.xlsx`, `.xls` via `calamine`; `.ods` via `zip_support` + `xml`):** extract up to 16 sheets, up to 200 rows per sheet (windowed around `row_hint` on the active sheet so matches deep in large sheets appear immediately), and up to 32 columns, never materializing huge ODS repeat counts.
   - **Presentations (`.pptx`, `.odp`):** extract up to 100 slides (windowed around `slide_hint`), slide titles, body/bullet items (with depth), inline tables, presenter notes, and optional cover thumbnails (`docProps/thumbnail.*` or `Thumbnails/thumbnail.png`, ≤ 256 KiB raster data URL, never SVG).

3. **Pure-React visual rendering with zero new dependencies, capabilities, or CSP changes (`SPEC-0014-R114`, `R117`, `R119`, `R123`).**
   - Amends ADR-0084 decision 5 alongside ADR-0088 to authorize structured Office/ODF previews with **zero new Rust crates, zero new npm packages, zero new Tauri capabilities, and zero CSP changes**.
   - `OfficePreview.tsx` renders pure React elements (`dangerouslySetInnerHTML` and iframes are forbidden), styled exclusively with Seeky's existing light/dark `--color-*` tokens (`npm run theme:check`), localized in `en` and `pt` (`npm run i18n:check`).
   - Reuses the shared folded-text highlighter (`splitFoldedHighlights`) to wrap matched query terms in `<mark className="snippet-hit">` and auto-scroll to the matched row, slide, or first `<mark>`.
   - Displays a localized truncation notice with a one-click "View match in Text" switch and falls back automatically to `Text` mode on any error.

## Consequences

- `seeky-core` adds `PreviewKind::{Document, Spreadsheet, Presentation}` and `PreviewOffice` + supporting block/sheet/slide DTOs with redacted `Debug`.
- `seeky-extract` adds `preview::office` with zero new Cargo dependencies.
- `seeky-engine` exposes `Engine::preview_office`; `seeky-desktop` exposes `get_preview_office`.
- `apps/desktop` adds `OfficePreview.tsx` with zero new npm dependencies, zero capability changes, and zero CSP changes.
- Extension-based dispatch allows `.ods` and `.odp` preview support to work immediately and activate automatically once `.ods`/`.odp` indexing lands.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Headless LibreOffice / OS COM converter | External process/dependency, slow startup, breaks offline/self-contained cross-platform portability |
| `docx-preview` / `xlsx` / `pptx` npm packages | Adds large JS runtime dependencies, license surface, and forces file bytes across IPC |
| Render Office/ODF to HTML in an iframe | Unnecessary HTML attack surface when structured React elements are safer, themed, and interactive (sheet tabs, collapsible notes) |

## Evidence

- Plan [`2026-12-08-structured-office-and-odf-preview`](../plans/2026-12-08-structured-office-and-odf-preview/plan.md) (extractors, security/zip-bomb tests, engine redaction tests, frontend unit tests, and production gzip delta).
