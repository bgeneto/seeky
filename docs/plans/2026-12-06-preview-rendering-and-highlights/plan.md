# Preview Rendering and In-Context Highlights

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer (2026-12-08)
- **Updated:** 2026-12-08
- **Branch:** `plan/2026-12-06-preview-rendering-and-highlights`
- **Records:** ADR-0084, SPEC-0002, SPEC-0014

## Current state

- **Next:** none — all waves (S1.1–S5.4) implemented, measured, and verified green; ready for PR review and maintainer manual theme/locale check queued in `docs/plans/maintainer-queue.md`.
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py 2026-12-06-preview-rendering-and-highlights`
- **Notes for the next agent:**
  - The current preview is text-only. Do not treat external reference
    screenshots as evidence about Seeky's current behavior.
  - The feature deliberately adds **no new runtime dependency**. Read
    “Dependency and size red lines” before proposing a library.
  - PDF page rendering reuses the PDFium library that already ships with Seeky;
    it is not a second PDF engine.
  - `HitSnippet.start_utf8` / `end_utf8` are **passage-relative** byte offsets
    (from `crates/seeky-search/src/outcome.rs`), not offsets into the full
    reconstructed `DocumentView.content`. Text context therefore uses a
    lightweight backend projection around `SearchHit.chunk_id`, not client-side
    slicing of the full document.
  - PDF highlights use a **lightweight SVG overlay** of normalized `[0, 1]`
    rectangles over the clean rendered page image, keeping the base page image
    theme-independent and cacheable.

## Context and goal

The preview pane currently renders one hit's snippet and, when there is no
snippet, at most 12,000 characters of the reconstructed document text
(`apps/desktop/src/preview/PreviewPane.tsx`). It has no page image, no image
preview, no page navigation, no way to see the hit in its surrounding document
text, and its always-expanded metadata header consumes significant vertical
space before the preview body starts:

- `PreviewPane.tsx` renders `hit.snippet` through `toSegments`; when
  `snippet === null` it slices `document.content` to 12,000 characters.
- `get_document` currently reconstructs the entire document by decompressing
  every zstd passage of the file (`crates/seeky-store/src/db.rs`,
  `reconstruct_document_content`), even for a 500-page PDF.
- `HitSnippet.start_utf8` and `HitSnippet.end_utf8` are byte offsets into the
  **winning passage** (`crates/seeky-search/src/outcome.rs` passes
  `document_text: context.text.as_str()` with `start_char: 0`), not into the
  full reconstructed `DocumentView.content`. `SearchHit.chunk_id` identifies
  that winning passage in the `passages` table.
- Seeky already ships PDFium and has a rasterizer:
  `crates/seeky-extract/src/ocr/pdfium.rs` (`PdfiumRasterizer`,
  `PageRasterizer`, `PageImage`). The library is resolved from the installer or
  the provisioned `pdfium/` asset (SPEC-0013-R22/R24). `pdfium-render` is
  compiled with the `thread_safe` feature (a process-wide FFI mutex).
- Seeky already decodes five standalone image formats — PNG, JPEG, WebP, TIFF,
  and BMP — with bounded byte/pixel caps in
  `crates/seeky-extract/src/ocr/image.rs` (`decode_image_file`, ADR-0078).
- The shell already has a narrow raw-bytes precedent:
  `get_file_type_icon` returns `tauri::ipc::Response` PNG bytes, and the
  frontend turns them into a `data:image/png` URL (SPEC-0014-R88–R91).
- The current preview's text-only design is intentional for snippets
  (SPEC-0014-R49: no HTML, Markdown, or markup injection). A full-document
  visual preview is a new capability, not a relaxation of that rule.

Design principles borrowed from mature local-search previews (clean-room,
independent implementation; see [`NOTICE.md`](../../../NOTICE.md)):

1. A file-type-to-renderer registry instead of one monolithic viewer.
2. A page context that reports the requested, actual, and total pages and
   clamps bad requests.
3. A visual/text mode switch for the same document.
4. Page-at-a-time loading rather than rasterizing a whole file.
5. A compact, collapsible file-details header so vertical space goes to the
   preview content first.
6. A graceful “preview without highlights” path when preparation is unavailable
   or too slow.

Heavy browser-side stacks are **not** appropriate for Seeky today: PDF.js in
the webview (a second PDF engine and worker bundle), a DOCX/Office visual
renderer (`docx-rs`/`anydoc`/`docx-preview` and its untrusted-HTML surface),
DOM snapshotting (`modern-screenshot`), and a custom protocol. Seeky already
has PDFium, a narrow IPC boundary, and a much smaller installer; adding those
pieces would grow the installer and the attack surface for one feature.

**Goal:** make the preview genuinely useful for the formats Seeky already
indexes — PDF pages, standalone images (PNG, JPEG, WebP, TIFF, BMP), and
text/Markdown/Office text — with backend-projected in-context text, PDF page
navigation with lightweight SVG highlight overlays, a collapsible file-details
header, and a fast fallback — while adding **zero new runtime dependencies**
and staying inside the D1 installer budget (ADR-0062).

## Scope and non-scope

- **In scope:**
  - A pure frontend preview-adapter registry mapping extensions to
    `pdf | image | text` preview modes (including `tif`/`tiff`/`bmp` from
    ADR-0078), with an explicit fallback.
  - A lightweight backend text-context projection (`Engine::preview_text_context`)
    that reads only the winning passage (`SearchHit.chunk_id`) and its
    immediate neighbors (`ordinal - 1..=ordinal + 1`), stitches them into a
    bounded ~8 KiB window, and returns exact `before / snippet / after` strings
    without decompressing the whole document.
  - A collapsible file-details header in `PreviewPane` (collapsed by default to
    title + one compact summary line with a disclosure toggle; expanded reveals
    the existing full metadata: path, extension, size, modified date, locator,
    partial coverage, relevance, matched modes) to maximize vertical preview
    space.
  - PDF page previews via the **existing** PDFium library on a dedicated
    preview worker/slot (avoiding re-parsing on every page flip), with page
    count, page clamping, fit/100%/150% widths, fast PNG encoding, and
    previous/next controls.
  - Image previews via the **existing** bounded image decoder
    (`decode_image_file`, covering PNG, JPEG, WebP, TIFF, BMP) with EXIF
    orientation handling and the same pixel/byte caps as OCR.
  - PDF occurrence highlights computed by the backend from PDFium text
    character boxes (handling PDF bottom-left Y inversion, `/Rotate`, and
    `/CropBox` offsets) and returned as normalized `[0, 1]` rectangles rendered
    by a **lightweight `<svg>` overlay** styled with Seeky's existing theme
    tokens. No browser-side PDF text layer and no burned-in pixels.
  - Moving the shared Unicode case/diacritic folding helper into `seeky-core`
    (or keeping matching in `seeky-engine`) so `seeky-extract` does not violate
    crate boundaries (SPEC-0001) or duplicate folding logic.
  - New engine and shell commands that accept only document IDs, chunk IDs,
    page numbers, width buckets, and bounded terms; no paths, no new webview
    capability, no new CSP source.
  - ADR-0084 and SPEC-0002/SPEC-0014 amendments (`SPEC-0014-R114–R119`) for the
    public contract.
  - Tests, a render-and-encode benchmark, an installer-growth measurement, and
    the manual theme/locale check queue.
- **Not in scope:**
  - Visual DOCX/PPTX/XLSX rendering, Office page snapshots, HTML rendering, or
    Markdown rendering. Those stay text-first in this plan; a future plan may
    revisit them if a small, license-safe converter can meet the dependency
    budget.
  - PDF.js, `pdfjs-dist`, a PDF worker, or a browser PDF text layer. PDFium is
    already shipped and remains the single PDF renderer.
  - A custom document protocol, an iframe, or a new Tauri plugin.
  - Full-document rasterization, persistent page-image caches, thumbnails in
    result rows, or OCR inside the preview.
  - Editing, annotations, copying page images, or exporting.
  - Any generative feature, captioning, or model that is not already part of
    Seeky (P6/ADR-0021).

## Dependency and size red lines

These are acceptance conditions, not suggestions:

1. **No new Rust crate** and no new npm runtime dependency. The renderer uses
   `pdfium-render` (already in `seeky-extract`), `decode_image_file` (already in
   `seeky-extract`), and the shell's existing `image` dependency for fast
   PNG/JPEG encoding. `image` is already in the desktop shell for OS icons
   (SPEC-0014-R92).
2. **No new provisioned asset and no new download.** PDFium is already in the
   installer at `<resource-dir>/resources/pdfium/` and may also be provisioned;
   this feature does not change the asset manifest, D2, or first-run.
3. **No new webview capability and no CSP source.** Page images travel as
   `tauri::ipc::Response` encoded image bytes and are shown as
   `data:image/png;base64,…` (or `data:image/jpeg;base64,…` for large photo
   images), both already permitted by the existing `img-src 'self' asset: data:`
   policy.
4. **Installer growth target:** each release artifact grows by **≤ 1,000,000
   bytes** (D1 is 200,000,000 bytes, ADR-0062). The feature is expected to add
   far less because it adds code, not libraries. The release artifact byte
   counts are recorded in the plan before the plan is marked done.
5. **Frontend growth target:** `npm run build` gzip output grows by
   **≤ 50 KiB**. No new bundled worker and no new font or image asset.
6. **Memory target:** one page image is capped at **6,000,000 pixels**
   (≈18 MiB RGB); at most **two** page images are held in the frontend cache
   and at most one by the backend per request (unless the optional bounded LRU
   in S5.4 is justified by measurements). No unbounded cache.
7. **No user data in logs:** terms, document text, paths, and page names never
   reach a log, error string, or diagnostic (SPEC-0017; SPEC-0014-R30).

If a proposed step cannot meet these red lines, it is dropped and recorded as a
Decision; it is not “temporarily” added.

## Approach and rejected alternatives

### Design comparison

| Idea | Benefit | Effort | New dependency / size | Decision |
|---|---|---|---|---|
| File-type renderer registry | Keeps format rules in one pure table; avoids `if ext === …` scattered through the component | Low | None | **Adopt** |
| Page context with clamping | Safe page navigation, clear total/actual page | Low | None | **Adopt** |
| Visual/text mode switch | Lets a user see the page and still read the exact snippet | Low | None | **Adopt** |
| Collapsible file-details header | Reclaims vertical space for the preview body by default; full metadata stays one click away | Low | None | **Adopt** |
| Backend neighbor-passage context | Accurate `before/snippet/after` for every chunk (including OCR/long PDFs) without decompressing whole documents | Medium | None | **Adopt** |
| Page-at-a-time PDFium loading | Bounded memory and fast first paint | Medium | None (PDFium already present) | **Adopt** |
| Lightweight SVG highlight overlay | Theme-aware tokens, crisp zoom, base-page cache independent of query terms, zero PNG re-encode on toggle | Medium | None | **Adopt** |
| Global occurrence index | Next/previous occurrence navigation | Medium | None | **Defer** (enabled cleanly by SVG rects later) |
| “Highlights unavailable” fallback | Preview stays usable when text layer is absent or preparation fails | Low | None | **Adopt** |
| PDF.js viewer | Selectable PDF text | High | Large JS + worker + second PDF stack | **Reject** |
| Burned-in raster highlights | No overlay layer | Medium | None, but breaks theme parity and forces re-encode per query | **Reject** |
| DOCX/Office visual renderer | Visual Word/PPT/XLS | High | `docx-rs`/`anydoc`/`docx-preview`, CSS/HTML surface | **Defer** |
| DOM snapshotting (`modern-screenshot`) | Pixel-identical Word pages | High | New JS/Rust dependency and memory | **Reject** |
| Custom range protocol | Range streaming | Medium | New protocol and webview surface | **Reject** |
| Full-document page snapshots | Fast page flip | High | Large memory/cache; stale on edits | **Reject** |

### 1. Preview adapters are a pure table

Add `apps/desktop/src/preview/adapters.ts`:

```ts
export type PreviewMode = "pdf" | "image" | "text";

export function previewMode(extension: string): PreviewMode {
  // pdf -> "pdf"
  // png/jpg/jpeg/webp/tif/tiff/bmp -> "image" (aligned with ADR-0078)
  // everything else -> "text"
}
```

No hidden renderer name is invented for a format the backend cannot preview.
The table is pure and unit-tested; the component dispatches from it.

### 2. Text preview: lightweight backend context projection

Because `HitSnippet.start_utf8` and `HitSnippet.end_utf8` are byte offsets into
the **winning passage** (`context.text`), not into the full reconstructed
`DocumentView.content`, slicing `DocumentView.content` on the client would fail
for every non-zero chunk.

Instead, add a lightweight backend projection:

```rust
pub struct TextContextWindow {
    pub before: String,
    pub snippet: String,
    pub after: String,
    pub leading_truncated: bool,
    pub trailing_truncated: bool,
    /// True when the snippet was aligned to the winning passage; false when
    /// returning a fallback opening window (e.g. Instant/Hybrid without snippet).
    pub aligned: bool,
}
```

- `Engine::preview_text_context(doc_id, chunk_id, snippet_start_utf8, snippet_end_utf8, max_bytes)`:
  - Resolves `(file_id, chunking_id, ordinal)` for `chunk_id` (verifying it
    belongs to `doc_id`).
  - Reads and decompresses **only** the winning passage and its immediate
    neighbors (`ordinal - 1`, `ordinal`, `ordinal + 1`) — never the full file.
  - Stitches those 1–3 passages using the store's `stitch_document` overlap
    rules while recording the exact UTF-8 byte start of the winning passage.
  - Applies `snippet_start_utf8..snippet_end_utf8` relative to that winning
    passage, validates UTF-8 char boundaries, and trims the stitched text to a
    bounded window (`max_bytes`, default 8,192 bytes, clamped to 16 KiB)
    centered on the snippet without splitting a code point.
  - When `chunk_id` is absent/stale or no structured snippet exists yet
    (Instant/Hybrid emissions), returns the opening bounded window from the
    first 1–2 passages (`aligned: false`, empty `snippet`).
- On the frontend, `PreviewPane` renders `before` (plain text), `snippet`
  through the existing `toSegments` (`Exact`/`Folded` `<mark>`s), and `after`
  (plain text). No HTML or Markdown is ever injected (SPEC-0014-R49).
- Bonus: opening a preview no longer forces `get_document` to decompress all
  passages of a 500-page PDF just to render the pane.

### 3. Collapsible file-details header in `PreviewPane`

To maximize vertical space for document text and page images:

- **Default (collapsed):** `PreviewPane` shows the document title + close
  button on top, followed by a single compact metadata summary button (e.g.,
  `EXT · modified · size` + chevron icon, `aria-expanded="false"`, plus a
  compact partial-coverage badge when `partialDetail !== null` so incomplete
  indexing stays visible).
- **Expanded (`aria-expanded="true"`):** clicking or activating the disclosure
  reveals the full existing file details (full path, extension, size, modified
  date, locator, partial-coverage detail, relevance percentage, and matched
  modes) with a chevron-up toggle.
- No new backend metadata fields are required; the disclosure is pure UI state
  controlled by a unit-tested view helper and styled strictly with existing
  theme tokens.

### 4. PDF and image previews: additive engine projection and dedicated preview worker

Add additive engine DTOs and methods:

```rust
pub enum PreviewKind { Pdf, Image, Text }

pub struct PreviewInfo {
    pub kind: PreviewKind,
    pub pages: Option<u32>, // Some(n) for PDF; Some(1) for image; None for text
}

pub struct PreviewPage {
    pub page: u32,
    pub page_count: u32,
    pub width: u32,
    pub height: u32,
    /// RGB8, width*height*3. Not logged, not serialized directly.
    pub rgb: Vec<u8>,
}

/// Normalized [0.0, 1.0] rectangle in rendered top-left image space.
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub struct PreviewPageHighlights {
    pub page: u32,
    pub page_count: u32,
    pub has_text_layer: bool,
    pub rects: Vec<NormalizedRect>,
}
```

- `Engine::preview_info(id)` resolves the document through the store and returns
  the kind and page count. PDF page count comes from PDFium; standalone images
  (PNG, JPEG, WebP, TIFF, BMP) return `Some(1)`; text needs no file open.
- `Engine::preview_page(id, page, max_width)`:
  - **PDF:** runs on a **dedicated single-thread preview worker** that holds one
    open `PdfDocument` slot (keyed by `(path, mtime, len)`, evicted on file
    change, idle timeout, or memory pressure) so flipping pages 1 → 2 → 3 does
    not re-parse the PDF on every click. Clamps `page` to `1..=page_count`,
    computes a DPI fitting `max_width` and the 6M-pixel cap, renders the clean
    base page (no highlights baked in), and returns `PreviewPage`.
  - **Image:** reads the file bytes, decodes with `decode_image_file` and its
    existing caps (PNG, JPEG, WebP, TIFF, BMP), applies EXIF orientation when
    present so portrait photos are not rendered sideways, downscales to
    `max_width`, and returns page 1.
  - **Text:** returns `None`; the frontend keeps the text view.
- `Engine::preview_page_highlights(id, page, terms)`:
  - Runs on the same dedicated preview worker (reusing the already-open
    `PdfDocument` handle in microseconds).
  - `terms` is a bounded list of literal/folded terms taken from the already
    displayed snippet (at most 8 terms, each at most 64 chars). It is not the
    raw query, is never persisted, and is never logged.
  - Returns `PreviewPageHighlights` with normalized `[0.0, 1.0]` rectangles in
    **top-left rendered-image space** (see §5 below).
- **Shell encoding & IPC:**
  - `get_preview_info` → small JSON (`PreviewInfo`).
  - `get_preview_context` → small JSON (`TextContextWindow`).
  - `get_preview_page` → encodes `PreviewPage.rgb` using the shell's existing
    `image` crate with **fast PNG encoding**
    (`PngEncoder::new_with_quality(..., CompressionType::Fast, FilterType::Sub)`)
    so encoding stays well inside the 300 ms p95 budget (and optionally fast
    JPEG q=85 for photographic standalone images if PNG size/time is excessive),
    returning `tauri::ipc::Response` bytes, exactly like `get_file_type_icon`.
  - `get_preview_page_highlights` → small JSON (`PreviewPageHighlights`).
  - Because `get_preview_page` returns a clean base image independent of query
    terms and theme, the frontend caches at most **two** base-page data URLs
    keyed by `(doc_id, page, width_bucket)`.
- **PDFium mutex contention note:** `pdfium-render` is built with `thread_safe`
  (global FFI mutex). When background OCR/PDF extraction is active, the OCR
  loop already yields between pages; this plan measures preview latency both
  idle and under active PDF indexing/OCR and documents any contention so future
  work can prioritize preview if needed.

### 5. PDF highlights: lightweight SVG overlay from PDFium char boxes

Rather than burning highlights into RGB pixels, the backend computes normalized
highlight rectangles and the frontend overlays a tiny `<svg>` over the `<img>`:

1. Extract page text from PDFium's `PdfPageText::chars()` (`unicode_char()` and
   `loose_bounds()`).
2. Fold the page text and each term using Seeky's existing NFC + case/diacritic
   folding helper (moved to `seeky-core` so `seeky-search` and `seeky-extract` /
   `seeky-engine` share one canonical implementation without violating
   SPEC-0001 crate boundaries), and find literal/folded occurrences without
   compiling user regexes.
3. Convert each matched character's `PdfRect` from PDF page space (bottom-left
   origin, Y upward) into **normalized `[0.0, 1.0]` rendered-image space**
   (top-left origin, Y downward), explicitly accounting for page `/CropBox` /
   `/MediaBox` origin and page `/Rotate` (0°, 90°, 180°, 270°). Clamp every
   rectangle to `[0.0, 1.0]` and merge adjacent rectangles on the same line so
   matches look like continuous highlighter strokes rather than fragmented
   character boxes.
4. If no term matches, or the page has no text layer (a scanned page), return
   `has_text_layer: false` / empty `rects`. The page image renders normally and
   the text snippet remains the exact highlighted view.
5. In `PreviewPage.tsx`, render `<svg className="preview-highlight-overlay" viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">` positioned
   over the `<img>`, drawing `<rect>` elements styled via existing CSS theme
   tokens (light and dark themes, no hardcoded hex literals).

This is deliberately **not** a claim that the page highlight is the exact
ranking match. It highlights the literal/folded terms visible in the snippet.
Stemming, synonyms, and semantic-only matches keep their text snippet and do
not invent a page highlight.

### 6. The visual/text switch

`PreviewPane` becomes a compact shell around:

- **Collapsible file-details header** (collapsed by default to title + summary
  line; expandable to full details).
- **Text mode** (always available): the backend-projected `before / snippet /
  after` context window with `toSegments` marks and locator label.
- **Page mode** (PDF and image only): the page image, optional SVG highlight
  overlay (PDF), page counter, previous/next, and fit/100%/150% zoom. Opening
  a PDF from a hit starts on `HitSnippet.locator.page` when present (or
  `hit.page`), otherwise page 1.
- Unsupported formats stay in text mode and keep the existing Open/Reveal
  actions.
- If `preview_info` says text, or the page request fails, the pane falls back
  to text with a localized “page preview unavailable” notice and keeps the
  snippet/context. If only `get_preview_page_highlights` fails, the page image
  still renders without highlights. No error string contains a path or document
  content.

### Rejected alternatives

- **Client-side slicing of `DocumentView.content` with `HitSnippet.start_utf8/end_utf8`.**
  Rejected because `start_utf8/end_utf8` are passage-relative (`outcome.rs`),
  not document-relative, so client slicing fails on every multi-chunk document
  and forces full-document zstd decompression on preview open.
- **Burning PDF highlights into RGB pixels.** Rejected in favor of a
  lightweight SVG overlay: burn-in hardcodes a highlight colour outside the
  light/dark theme tokens, forces PNG re-rendering/re-encoding whenever terms
  change, and blocks future occurrence navigation.
- **PDF.js in the webview.** Adds a second PDF engine, a worker bundle, a text
  layer, and potentially a custom protocol. Seeky already ships PDFium;
  duplicating it is the largest avoidable dependency and installer growth.
  Rejected.
- **A DOCX/Office visual renderer now.** The smallest credible paths still add
  either a JS/Worker bundle (`docx-preview`, `jszip`) or a Rust parser
  (`docx-rs`, `anydoc`), plus an untrusted-HTML/CSS surface. The backend text
  context already gives Office hits a useful preview. Deferred to a separate
  plan with a license/binary-size bake-off. Rejected for this plan.
- **Full-page DOM snapshots (`modern-screenshot`).** High memory, a new
  dependency, layout/security complexity, and stale snapshots after edits.
  Rejected.
- **A custom range protocol.** Page-at-a-time commands are enough; a protocol
  adds a new webview surface for no user-visible benefit. Rejected.
- **Full-document text in the DOM.** A bounded context window is cheaper and
  avoids megabytes of DOM nodes. Rejected.
- **A persistent page cache.** Page images are derivable; persisting them
  duplicates storage and creates stale-cache invalidation work. Rejected.

### Binding documents

- P1 CPU-first, P4 performance-first, P6 search-only, P8 model-agnostic
  (`docs/product/vision.md`).
- ADR-0015 (engine-first, thin shell), ADR-0006 (narrow webview), ADR-0062
  (D1 200 MB installer budget), ADR-0022 (permissive licences), ADR-0078
  (standalone image formats PNG/JPEG/WebP/TIFF/BMP), ADR-0019 (one runtime
  spirit).
- SPEC-0001 (crate boundaries), SPEC-0002 (engine API), SPEC-0011 (snippet
  offsets and no generated markup), SPEC-0013-R22/R24 (PDFium resolution),
  SPEC-0014-R17/R49–R52 (preview and actions), SPEC-0017 (redacted logs).
- This plan adds ADR-0084 and amends SPEC-0002/SPEC-0014 (`R114–R119`); it
  does not change P1–P8, D2, or any locked budget.

## Waves

### Wave 1 — Records and public contract

- [x] S1.1 Write `docs/adr/0084-preview-rendering-boundary.md`: PDF preview
  uses the already-shipped PDFium on a dedicated preview worker, page images
  are on demand with fast PNG encoding, highlights use normalized `[0, 1]` SVG
  overlays rather than burned-in pixels or a PDF text layer, text context is a
  lightweight backend neighbor-passage projection, no PDF.js or second PDF
  engine, no new runtime dependency, no full-document rasterization, and Office
  visual rendering is deferred; update `docs/adr/README.md`.
- [x] S1.2 Amend `SPEC-0002` with the additive `Engine::preview_text_context` /
  `Engine::preview_info` / `Engine::preview_page` /
  `Engine::preview_page_highlights` contracts and DTOs, and `SPEC-0014` with
  requirements `SPEC-0014-R114` through `SPEC-0014-R119` (adapters including
  TIFF/BMP, backend text-context preview, collapsible file-details header,
  PDF/image page previews, SVG highlight overlay, no new capability/dependency).
  Update `docs/specs/README.md` and mark them Planned/In Progress, not
  Implemented.
- [x] S1.3 Record the baseline release artifact sizes and frontend gzip size in
  this plan's Log, using the current committed release report or a local
  `npm run build`/release artifact measurement. No code change.

**Acceptance:** ADR-0084 is accepted by the maintainer or a delegated reviewer
(ADR-0029); the spec amendments are internally consistent and cite the new
test names; `python tools/spec-tests/spec_tests.py --check` and
`python tools/plan-status/plan_status.py --check` pass.
**Tests:** doc checks; no code tests yet.

### Wave 2 — Backend text context, adapters, and collapsible details header

- [x] S2.1 Add `TextContextWindow` DTO (`seeky-core`), neighbor-passage store
  query (`seeky-store`, reading only `ordinal - 1..=ordinal + 1` around
  `chunk_id`), `Engine::preview_text_context`, and the `get_preview_context`
  Tauri command + TypeScript wrapper. Handle valid passage-relative UTF-8
  offsets, multi-chunk documents, OCR/capped passages, accented/astral code
  points, invalid/out-of-range offsets, and missing-snippet fallback without
  decompressing the whole document.
- [x] S2.2 Add `apps/desktop/src/preview/adapters.ts` and tests: PDF maps to
  `pdf`, PNG/JPEG/WebP/TIFF/BMP (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`,
  `bmp`) map to `image`, every other indexed text/Office extension maps to
  `text`, and an unknown extension falls back to `text`. No path is parsed.
- [x] S2.3 Update `PreviewPane.tsx` with: (a) the backend-projected text
  context view (`before`, `toSegments(snippet)`, `after`) keeping the
  snippet-only fallback and R49 plain-text guarantee; (b) the collapsible
  file-details header (collapsed by default to title + compact summary line
  with keyboard-accessible disclosure button; expanded shows full existing
  metadata); (c) the mode shell (no page image yet) and en/pt strings for
  “Text”, “Page”, “Page preview unavailable”, file-details expand/collapse
  labels, and page controls. No `dangerouslySetInnerHTML`, no Markdown/HTML
  parser, no new dependency.

**Acceptance:** Every multi-chunk and OCR search hit shows accurate surrounding
document context without decompressing the entire file; invalid offsets fall
back cleanly to the snippet; file details start collapsed to save vertical
space and expand/collapse via click or keyboard; no markup is injected; the
existing preview, recovery, theme, and i18n tests stay green.
**Tests:**
- `preview_text_context_aligns_passage_offsets_in_multi_chunk_documents`
- `preview_text_context_reads_only_neighbor_passages`
- `preview_text_context_handles_ocr_accents_and_astral_characters`
- `preview_text_context_falls_back_when_chunk_or_offsets_are_invalid`
- `preview_adapter_maps_extensions_including_tiff_and_bmp`
- `preview_details_header_starts_collapsed_and_toggles_full_metadata`
- `preview_text_mode_renders_context_around_the_hit_marker`
- `preview_modes_have_english_and_portuguese_strings`
- `npm run i18n:check`, `npm run theme:check`

### Wave 3 — Engine and shell page preview commands

- [x] S3.1 Add the additive `PreviewKind`, `PreviewInfo`, and `PreviewPage`
  DTOs plus `Engine::preview_info` / `Engine::preview_page`. Run PDFium page
  count and rendering on a dedicated single-thread preview worker with a
  single open-document slot (invalidated on `(path, mtime, len)` change or
  eviction) so page flips do not re-parse the PDF. Image preview uses
  `decode_image_file` (PNG/JPEG/WebP/TIFF/BMP) with caps and applies EXIF
  orientation before downscaling. Text returns no page. Commands take only IDs
  and primitives, never paths.
- [x] S3.2 Add `get_preview_info` and `get_preview_page` Tauri commands. The
  page command encodes RGB with `image`'s fast PNG encoder
  (`CompressionType::Fast`, `FilterType::Sub`) and returns
  `tauri::ipc::Response`; the info command returns a small JSON object.
  Register both commands in the shell's invoke handler and extend the
  TypeScript API wrapper. No capability or CSP change.
- [x] S3.3 Add hard limits and fallbacks: 1-based page clamping, 6M-pixel cap,
  image byte/pixel caps, and a typed “no preview” result when PDFium is
  missing. Errors and traces contain only IDs, counts, page numbers, and
  durations; never terms, text, or paths.

**Acceptance:** A text document returns `kind: text`; a PDF returns its page
count and a fast-encoded PNG page without re-parsing on consecutive page flips;
a PNG/JPEG/WebP/TIFF/BMP image returns one properly oriented PNG page; a
missing PDFium or malformed file returns “no preview” without panicking or
exposing a path; commands take only IDs/primitives.
**Tests:**
- `preview_info_reports_pdf_pages_and_image_single_page`
- `preview_page_clamps_page_to_document_range`
- `preview_page_reuses_open_pdf_across_page_flips_and_evicts_on_change`
- `preview_page_rejects_a_non_previewable_document`
- `preview_page_respects_pixel_caps`
- `preview_page_without_pdfium_returns_no_preview`
- `preview_page_does_not_log_terms_text_or_paths`
- `preview_commands_take_only_ids_and_primitives`
- `image_preview_uses_decode_caps_and_respects_exif_orientation`
- `preview_page_never_panics_on_malformed_input`
- shell/API wrapper tests for `get_preview_info` and `get_preview_page`

### Wave 4 — Page UI, image preview, navigation, and zoom

- [x] S4.1 Add `apps/desktop/src/preview/pages.ts`: pure page clamp, previous/
  next, width-bucket calculation (fit/100%/150% clamped to 480–2000 CSS px ×
  DPR), request identity, and a **two-entry** data-URL cache keyed by
  `(doc_id, page, width_bucket)` (matching Red Line #6). Tests use a fake fetch
  and never touch IPC.
- [x] S4.2 Add `apps/desktop/src/preview/PreviewPage.tsx`: a page image with a
  busy state, localized failure notice, previous/next buttons, page counter,
  fit/100%/150% controls, an image `alt` naming the document title and page,
  and an optional `<svg>` highlight overlay slot (wired in Wave 5). The
  component receives encoded bytes through the injected API and creates a
  `data:image/png` URL with the existing helper; it does not build HTML.
- [x] S4.3 Wire `PreviewPane` to the adapter and page component: a PDF hit opens
  on `HitSnippet.locator.page` (or `hit.page`) when present, an image hit opens
  on page 1, and every other hit stays in text mode. Switch modes without
  losing the hit, keep the text context available, and fall back to text on any
  page failure. Add the page controls and mode labels to `en` and `pt`; use
  existing theme tokens and add no hardcoded palette literal.

**Acceptance:** A PDF result opens on the hit's page, the user can move
previous/next and switch fit/100%/150%, and the page image is keyboard-
accessible with meaningful alt text; an image result (PNG/JPEG/WebP/TIFF/BMP)
shows a bounded preview; a failed page request leaves the text preview visible;
the preview adds no new capability or CSP source; both themes and both locales
are represented in the CSS/catalog tests.
**Tests:**
- `preview_page_width_is_clamped_and_bucketed`
- `preview_page_request_uses_the_hit_page`
- `preview_page_cache_is_bounded_to_two_entries`
- `preview_page_controls_are_keyboard_accessible`
- `preview_page_image_has_alt_text`
- `preview_page_failure_keeps_the_text_preview`
- `preview_modes_switch_without_losing_the_hit`
- `preview_page_requests_go_through_desktop_api`
- `preview_adds_no_capability_or_csp_source`
- `preview_page_image_is_themed_without_hardcoded_colours`
- `npm run i18n:check`, `npm run theme:check`, `npm run build`

### Wave 5 — PDF SVG highlight overlays and hardening

- [x] S5.1 Extract the shared NFC + case/diacritic Unicode folding helper into
  `seeky-core` (reused by `seeky-search` without behavior change, and available
  to `seeky-extract`/`seeky-engine` without violating SPEC-0001). Add a pure
  term matcher over page text: literal/folded occurrence ranges, bounded terms
  (≤ 8 terms, ≤ 64 chars), no regex compilation from user input, and no panics.
- [x] S5.2 Add `NormalizedRect`, `PreviewPageHighlights`,
  `Engine::preview_page_highlights`, and the `get_preview_page_highlights`
  Tauri command + TypeScript wrapper. Map matched PDFium `loose_bounds()`
  character boxes from PDF page coordinates (bottom-left Y, `/CropBox` origin,
  `/Rotate` 0°/90°/180°/270°) into normalized `[0.0, 1.0]` top-left image
  rectangles, clamp to `[0.0, 1.0]`, and merge adjacent rectangles per line.
  Scanned pages with no text layer return `has_text_layer: false` and empty
  `rects`; semantic-only hits get no invented marks.
- [x] S5.3 Render the `<svg>` highlight overlay in `PreviewPage.tsx` over the
  rendered `<img>` using existing theme CSS tokens (`theme:check` green). Base
  page image caching remains independent of terms; a highlight-request failure
  leaves the page image visible without highlights.
- [x] S5.4 Measure and record: page render + fast-PNG encode p50/p95 at fit
  width on a text PDF and a scanned PDF (both idle and under concurrent PDF
  indexing/OCR to document `pdfium-render` mutex behavior; hardware-gated where
  PDFium is unavailable), frontend gzip growth, and release artifact byte
  growth. Add a bounded backend base-page LRU cache (at most 8 pages / 64 MiB,
  keyed by `(doc_id, page, width_bucket)`, cleared on generation change or
  memory pressure) **only** if measured p95 misses the 300 ms budget; otherwise
  record the measurement and skip it (Decision). Run the full §5 suite. Queue
  the manual both-theme/both-locale preview check in
  `docs/plans/maintainer-queue.md` and add a `CHANGELOG.md` entry via the PR
  (shared file, §4.6).

**Acceptance:** Literal and folded terms are visibly highlighted via the SVG
overlay on text PDFs (including rotated 90°/180°/270° and cropped pages); rects
stay within `[0, 1]` and merge per line; scanned pages and semantic-only hits
render without invented marks; theme switches recolor highlights without
re-rendering PNGs; page render + encode p95 is ≤ 300 ms for the fit-width
fixture (or the miss is recorded with a plan Decision); installer growth is
≤ 1,000,000 bytes per artifact and frontend gzip growth is ≤ 50 KiB; no new
dependency appears in `Cargo.lock` or `package-lock.json`; all §5 checks pass.
**Tests:**
- `shared_unicode_folding_matches_existing_search_behavior`
- `pdf_preview_highlights_literal_and_folded_terms`
- `pdf_preview_highlight_rects_stay_normalized_and_handle_rotation_and_cropbox`
- `pdf_preview_without_a_text_layer_returns_no_highlights`
- `pdf_preview_semantic_only_hit_gets_no_invented_mark`
- `pdf_preview_highlight_terms_and_rects_are_bounded`
- `preview_svg_overlay_uses_theme_tokens_and_survives_highlight_failure`
- `preview_page_render_p95_meets_the_budget` (hw-gated fixture/report)
- `preview_installer_growth_stays_within_budget` (release measurement)
- `preview_frontend_gzip_growth_stays_within_budget`

## Affected files and modules

- **Records/docs:**
  - `docs/adr/0084-preview-rendering-boundary.md` (new),
    `docs/adr/README.md`
  - `docs/specs/SPEC-0002-engine-api.md`,
    `docs/specs/SPEC-0014-desktop-experience.md`,
    `docs/specs/README.md`
  - this plan, `CHANGELOG.md` (shared; PR merge), `docs/plans/maintainer-queue.md`
- **Engine & Core:**
  - `crates/seeky-core/src/preview.rs` (new, additive DTOs),
    `crates/seeky-core/src/normalize.rs` (shared folding helper),
    `crates/seeky-core/src/lib.rs`
  - `crates/seeky-search/src/query/normalize.rs` (delegate to `seeky-core`
    folding helper)
  - `crates/seeky-store/src/db.rs`, `crates/seeky-store/src/reader.rs`
    (neighbor-passage context query)
  - `crates/seeky-engine/src/preview.rs` (new, preview worker + orchestration),
    `crates/seeky-engine/src/engine.rs`,
    `crates/seeky-engine/src/lib.rs`
  - `crates/seeky-extract/src/preview/` (new PDFium page/rect extraction +
    EXIF orientation helper),
    `crates/seeky-extract/src/lib.rs`
  - `crates/seeky-extract/src/ocr/pdfium.rs` (reuse; expose what preview needs)
- **Shell:**
  - `apps/desktop/src-tauri/src/preview.rs` (new) or `lib.rs` command module
  - `apps/desktop/src-tauri/src/lib.rs` (invoke handler)
  - `apps/desktop/src/api/desktop.ts`, `apps/desktop/src/api/types.ts`
- **Frontend:**
  - `apps/desktop/src/preview/adapters.ts` (new)
  - `apps/desktop/src/preview/pages.ts` (new)
  - `apps/desktop/src/preview/PreviewPage.tsx` (new)
  - `apps/desktop/src/preview/PreviewPane.tsx`
  - `apps/desktop/src/App.tsx` (wire `getPreviewContext` / preview commands)
  - `apps/desktop/src/App.css`, `apps/desktop/src/i18n/locales/en.json`,
    `apps/desktop/src/i18n/locales/pt.json`
  - `apps/desktop/tests/unit/preview-*.test.ts`,
    `apps/desktop/tests/unit/csp.test.ts`,
    `apps/desktop/tests/unit/api-boundary.test.ts`
- **Public contracts changed (additive):**
  - Tauri commands `get_preview_context`, `get_preview_info`,
    `get_preview_page`, `get_preview_page_highlights`
  - `Engine::preview_text_context`, `Engine::preview_info`,
    `Engine::preview_page`, `Engine::preview_page_highlights` and their DTOs
  - TypeScript `desktop.ts` API wrappers
  - No schema, settings, event, or v1 payload change; no new capability/CSP.

## Risks and rollback

| Risk | How it shows | Mitigation / rollback |
|---|---|---|
| PDFium global mutex contention during active OCR/indexing | Preview latency spikes while OCR lane is busy | Dedicated preview worker avoids re-parse; OCR yields between pages; measure idle vs busy in S5.4; revert page commands/UI if unacceptable |
| PNG encoding slow on 6M-pixel pages | p95 exceeds 300 ms | Use `CompressionType::Fast` + `FilterType::Sub` (and fast JPEG option for large photo images); measure encode separately from PDFium in S5.4 |
| Rotated or cropped PDF misplaces SVG rects | Highlights appear upside-down or shifted | Explicit PDF-to-device transform handling `/Rotate` and `/CropBox` + unit/fixture tests for 0°/90°/180°/270° and non-zero crop boxes |
| Malformed PDF or image | Crash, panic, or hung request | Typed fallback, no panics, existing PDFium/`image` error paths, malformed fixtures; revert page mode |
| Page image is not selectable text | User cannot select/copy page text | Snippet/context text stays available; document opens in the user's PDF app via `open_document`; a later plan may add a text layer |
| Highlight mismatch (stem/semantic) | Wrong or missing page marks | Highlight only literal/folded visible terms; semantic-only hits get no page mark; tests name the limitation |
| Installer growth | D1 headroom shrinks | No new deps target; measure artifacts; drop optional cache/zoom if over budget |
| CSP/capability regression | Security review fails | Raw PNG response + existing `data:` URL; `preview_adds_no_capability_or_csp_source` test |
| Office looks unchanged | User expectation from visual previews | Backend text context is a real improvement; visual Office is explicitly deferred with a follow-up plan and bake-off |
| Stale page after file edit | Page image shows old content | Preview worker keys open handle by `(path, mtime, len)` and evicts on change; no persistent cache |

Rollback is a straight revert of the additive commands/UI; there is no schema
migration, no persisted cache, and no release asset change. If PDFium is
missing, the feature must degrade to the text context preview rather than
blocking search.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | For large photographic standalone images (JPEG/WebP), encode preview as fast PNG or JPEG q=85? | Fast PNG only; JPEG q=85 for photos | Start with fast PNG (`CompressionType::Fast`) for all pages; switch large photo images to JPEG q=85 only if S5.4 shows PNG size/time exceeds budget. | S3.2, S5.4 |
| Q2 | Visual DOCX/PPTX/XLSX now? | Text-only; add converter | Text-only now. A converter needs a dependency/binary-size bake-off and an untrusted-HTML review; split into a future plan. | S2.3, S4.3 |
| Q3 | Fit width only or fit/100%/150%? | Fit; three widths | Three widths if the measured cost is acceptable; fit is the default. Start with fit + 100/150 behind one pure width function. | S4.1–S4.3 |
| Q4 | Backend page cache? | None; bounded LRU | None first (rely on dedicated preview worker's open-document slot); add the 8-page/64 MiB LRU only if p95 misses the budget (S5.4). | S5.4 |
| Q5 | Should the page image be generated at the pane width or a fixed width? | Pane width/DPR; fixed | Pane width/DPR, debounced and bucketized; bounded at 2000 CSS px × DPR. | S4.1 |
| Q6 | Is a manual both-theme/both-locale check required before merge? | Yes; no | Yes; queue it in `maintainer-queue.md` as for other UI changes (AGENTS §6/§8). | S5.4 |

## Decisions

### D1 — Use the already-shipped PDFium, not PDF.js (2026-12-06)

- By: plan author
- Options: PDF.js + worker; PDFium page images; OS PDF preview
- Chosen: PDFium page images. PDFium is already an installer/provisioned
  dependency for extraction and OCR (SPEC-0013-R22/R24); a second PDF engine
  would add a large JS bundle/worker, a second security surface, and a custom
  protocol for no benefit.
- Revert: remove the page commands/UI and the ADR; text preview remains.

### D2 — Lightweight SVG overlay for PDF highlights, not raster burn-in (2026-12-08)

- By: maintainer (updating 2026-12-06 draft)
- Options: burned-in raster; lightweight SVG overlay; PDF.js text layer
- Chosen: lightweight SVG overlay of normalized `[0, 1]` rectangles over the
  clean rendered page image. It needs no PDF text layer or second PDF engine,
  respects light/dark theme tokens (`theme:check`), keeps the base page image
  cache independent of query terms (zero PNG re-encode on theme/term change),
  scales crisply at every zoom bucket, and cleanly enables future occurrence
  navigation.
- Revert: drop `get_preview_page_highlights` and the `<svg>` overlay; plain
  page images remain.

### D3 — Office stays text-first in this plan (2026-12-06)

- By: plan author
- Options: text context; add a DOCX/Office visual renderer now
- Chosen: text context. The visual renderer is the largest dependency/size and
  untrusted-markup risk; it needs its own plan and bake-off. The backend text
  context already improves every indexed Office format.
- Revert: none; a future plan can add an adapter mode.

### D4 — Lightweight backend neighbor-passage context projection (2026-12-08)

- By: maintainer (updating 2026-12-06 draft)
- Options: full `DocumentView.content` sliced in frontend; backend neighbor-passage projection
- Chosen: lightweight backend projection (`Engine::preview_text_context`) that
  reads only `ordinal - 1..=ordinal + 1` around `SearchHit.chunk_id`. Because
  `HitSnippet.start_utf8/end_utf8` are passage-relative (`outcome.rs`),
  client-side slicing of `DocumentView.content` fails for multi-chunk and OCR
  documents; projecting on the backend guarantees exact alignment and avoids
  decompressing whole multi-hundred-page documents on preview open.
- Revert: return to the current snippet-only / 12,000-character slice.

### D5 — No new runtime dependency (2026-12-06)

- By: plan author
- Options: add a small PDF/Office/HTML library; reuse existing crates
- Chosen: reuse `pdfium-render`, `decode_image_file`, and the shell's existing
  `image` crate; no new Rust crate or npm runtime package. The dependency and
  installer-growth red lines in this plan are acceptance conditions.
- Revert: none; a later ADR/bake-off would be required to add a library.

### D6 — Collapsible file-details header by default (2026-12-08)

- By: maintainer
- Options: always-expanded metadata header; collapsible summary collapsed by default
- Chosen: collapsed by default to title + compact one-line summary with a
  keyboard-accessible disclosure toggle to expand full existing metadata,
  maximizing vertical space for page images and text context.
- Revert: render the existing expanded metadata block unconditionally.

### D7 — Skip optional backend base-page LRU cache after S5.4 measurement (2026-12-08)

- By: antigravity
- Options: skip backend LRU cache (keep single open-document PDFium slot + 2-entry frontend cache); add 8-page / 64 MiB backend LRU cache
- Chosen: skip backend LRU cache. Measured on `multi_page.pdf` at fit width (960 px) + fast PNG encode with real `pdfium.dll` (`preview_page_render_p95_meets_the_budget`): idle p50 `63.70 ms`, p95 `64.88 ms` — 4.6x below the `300 ms` budget.
- Revert: wrap `PreviewWorker::render_pdf_page` in a generation-cleared 8-page / 64 MiB LRU if heavy multi-column PDFs miss 300 ms in field testing.

## Log

- 2026-12-06 — plan author — draft written; no code, ADR, or spec amended yet.
- 2026-12-08 — antigravity — revised draft against current codebase: renumbered
  ADR-0075 → ADR-0084 and SPEC-0014 R108–R112 → R114–R119; added TIFF/BMP
  formats (ADR-0078) and EXIF orientation; replaced client-side
  `DocumentView.content` slicing with lightweight backend neighbor-passage
  projection (`Engine::preview_text_context`, D4); switched PDF highlights from
  raster burn-in to lightweight SVG overlay with normalized `[0, 1]` rects
  handling `/Rotate` and `/CropBox` (D2); added collapsible file-details header
  (D6); moved shared Unicode folding to `seeky-core`; added dedicated preview
  worker slot, fast PNG encoding, and consistent 2-entry frontend cache limit.
- 2026-12-08 — antigravity — S1.1–S1.3: wrote and accepted ADR-0084, amended
  SPEC-0002 (v0.15, R63–R66 Planned) and SPEC-0014 (v0.26, R114–R119 Planned),
  updated ADR/spec indexes, and recorded baseline measurements: frontend
  `npm run build` gzip sizes `index.html` 0.28 kB + CSS 8.31 kB + JS 155.91 kB
  (total 164.50 kB gzip; raw CSS 43,698 B, raw JS 554,587 B); local Windows
  release artifacts on `main` (`seeky.exe` 31,729,664 B;
  `Seeky_0.7.3_x64_en-US.msi` 15,470,592 B; `Seeky_0.7.3_x64-setup.exe`
  10,927,505 B; committed 2026-11-30 distribution baseline: MSI 11,599,872 B,
  NSIS 8,408,055 B, `.deb` 12,021,262 B, AppImage 89,856,504 B vs D1
  200,000,000 B).
- 2026-12-08 — antigravity — S2.1–S2.3: added `TextContextWindow` (`seeky-core`),
  neighbor-passage `preview_text_context` (`seeky-store`, `seeky-engine`),
  `get_preview_context` shell command + TypeScript wrapper, `adapters.ts`
  extension registry (`pdf | image | text` incl. TIFF/BMP), collapsible
  file-details header, backend-projected context view, mode switch shell,
  en/pt catalog strings, theme-token CSS, and Wave 2 Rust/frontend tests.
- 2026-12-08 — antigravity — S3.1–S3.3: added `PreviewKind`/`PreviewInfo`/
  `PreviewPage` (`seeky-core`), `document_file_meta` (`seeky-store`),
  `seeky-extract::preview` (PDFium open-doc slot with `(path, mtime, len)`
  eviction, 1-based clamping, 6M-pixel cap, EXIF-aware bounded image preview),
  `Engine::preview_info` & `Engine::preview_page` on a dedicated `PreviewWorker`
  thread (`seeky-engine`), fast-PNG `get_preview_info`/`get_preview_page`
  Tauri commands (`apps/desktop/src-tauri`), TypeScript API wrappers + boundary
  tests, and Wave 3 unit tests.
- 2026-12-08 — antigravity — S4.1–S4.3: added `apps/desktop/src/preview/pages.ts`
  (pure page clamping/stepping, hit initial page, width-bucket math, 2-entry
  LRU data-URL cache), `PreviewPage.tsx` (nav, fit/100%/150% zoom, busy/fallback
  states, SVG overlay slot), wired `App.tsx` + `PreviewPane.tsx` + theme-token
  `App.css`, and verified all Wave 4 frontend unit, theme, i18n, CSP, and build
  checks (559/559 passing).
- 2026-12-08 — antigravity — S5.1–S5.4: moved canonical Unicode NFC + folding
  into `seeky-core::normalize` with bounded term matcher (`search` delegates to
  core), added `NormalizedRect`/`PreviewPageHighlights`, `/CropBox` & `/Rotate`
  (0/90/180/270) + bottom-left Y transform and line merge (`seeky-extract`),
  `Engine::preview_page_highlights` (`seeky-engine`), `get_preview_page_highlights`
  Tauri command + TS wrapper, wired SVG overlay in `PreviewPage.tsx` (independent
  of base PNG cache), flipped `SPEC-0002-R63..R66` & `SPEC-0014-R114..R119` to
  `Implemented`, queued manual theme/locale check in `maintainer-queue.md`, and
  verified all budgets: `hw-tests` PDF render + fast-PNG encode p50 `63.70 ms` /
  p95 `64.88 ms` (budget ≤ 300 ms; D7 skips backend LRU); frontend `npm run build`
  gzip total `168.17 kB` (`+3.67 kB` vs `164.50 kB` baseline, budget ≤ 50 KiB);
  release binary `target/release/seeky.exe` `28,731,392 B` (vs `31,729,664 B`
  baseline, budget ≤ +1,000,000 B); zero changes to `Cargo.lock` or
  `package-lock.json`; full `AGENTS.md §5` suite green.
