# Preview Rendering and In-Context Highlights

- **Status:** draft
- **Owner:** unassigned
- **Approved:**
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-preview-rendering-and-highlights`
- **Records:** ADR-0075, SPEC-0002, SPEC-0014

## Current state

- **Next:** S1.1: write `docs/adr/0075-preview-rendering-boundary.md` and update
  `docs/adr/README.md`; the plan is not approved and no implementation may
  start before S1.1–S1.2 are accepted.
- **Work in progress:** none. This is a draft plan only.
- **Verify before continuing:** `python tools/plan-status/plan_status.py 2026-12-06-preview-rendering-and-highlights`
- **Notes for the next agent:**
  - The current preview is text-only. Do not treat the screenshots that
    motivated this plan as evidence about Seeky's current behavior; they show
    Gety, not Seeky.
  - The feature deliberately adds **no new runtime dependency**. Read
    “Dependency and size red lines” before proposing a library.
  - PDF page rendering reuses the PDFium library that already ships with Seeky;
    it is not a second PDF engine.

## Context and goal

The preview pane currently renders one hit's snippet and, when there is no
snippet, at most 12,000 characters of the reconstructed document text
(`apps/desktop/src/preview/PreviewPane.tsx`). It has no page image, no image
preview, no page navigation, and no way to see the hit in the surrounding
document text:

- `PreviewPane.tsx` renders `hit.snippet` through `toSegments`; when
  `snippet === null` it slices `document.content` to 12,000 characters.
- `DocumentView.content` is reconstructed from the active generation's ordered
  passages (`crates/seeky-store/src/db.rs`, `get_document` and
  `reconstruct_document_content`), so the full normalized document text is
  already available on preview open.
- `HitSnippet.start_utf8` and `HitSnippet.end_utf8` are byte offsets into that
  canonical document text (SPEC-0011-R2/R33); the preview currently ignores
  them except for the snippet's own highlight ranges.
- Seeky already ships PDFium and has a rasterizer:
  `crates/seeky-extract/src/ocr/pdfium.rs` (`PdfiumRasterizer`,
  `PageRasterizer`, `PageImage`). The library is resolved from the installer or
  the provisioned `pdfium/` asset (SPEC-0013-R22/R24).
- The shell already has a narrow raw-bytes precedent:
  `get_file_type_icon` returns `tauri::ipc::Response` PNG bytes, and the
  frontend turns them into a `data:image/png` URL (SPEC-0014-R88–R91).
- The current preview's text-only design is intentional for snippets
  (SPEC-0014-R49: no HTML, Markdown, or markup injection). A full-document
  visual preview is a new capability, not a relaxation of that rule.

Gety's preview is useful as a **design reference**, not as code to copy. The
useful, low-risk ideas are:

1. A file-type-to-renderer registry instead of one monolithic viewer.
2. A page context that reports the requested, actual, and total pages and
   clamps bad requests.
3. A visual/text mode switch for the same document.
4. Page-at-a-time loading rather than rasterizing a whole file.
5. A highlight model expressed as ranges over text, plus a separate cell anchor
   model for spreadsheets.
6. A graceful “preview without highlights” path when preparation is too slow.

Gety's heavy pieces are **not** appropriate for Seeky today: PDF.js in the
webview (a second PDF engine and worker bundle), a DOCX/Office visual renderer
(`docx-rs`/`anydoc`/`docx-preview` and its untrusted-HTML surface), DOM
snapshotting (`modern-screenshot`), and a custom `gety-doc://` protocol. Seeky
already has PDFium, a narrow IPC boundary, and a much smaller installer; adding
those pieces would grow the installer and the attack surface for one feature.

**Goal:** make the preview genuinely useful for the formats Seeky already
indexes — PDF pages, images, and text/Markdown/Office text — with in-context
highlighting, page navigation, and a fast fallback — while adding **zero new
runtime dependencies** and staying inside the D1 installer budget (ADR-0062).

## Scope and non-scope

- **In scope:**
  - A pure frontend preview-adapter registry mapping extensions to
    `pdf | image | text` preview modes, with an explicit fallback.
  - A text-context view that shows the hit inside a bounded window of
    `DocumentView.content`, using `HitSnippet.start_utf8/end_utf8`, and keeps
    the existing plain-text/no-markup guarantee.
  - PDF page previews via the **existing** PDFium rasterizer, page count,
    page clamping, fit/100%/150% widths, and previous/next controls.
  - Image previews via the **existing** bounded image decoder
    (`decode_image_file`), with the same pixel/byte caps as OCR.
  - PDF occurrence highlights **burned into the rendered page image** by the
    backend, using PDFium text character boxes and the literal/folded terms
    already present in the hit's snippet. No browser-side PDF text layer.
  - New engine and shell commands that accept only document IDs, page numbers,
    width buckets, and bounded terms; no paths, no new webview capability, no
    new CSP source.
  - ADR-0075 and SPEC-0002/SPEC-0014 amendments for the public contract.
  - Tests, a render-time benchmark, an installer-growth measurement, and the
    manual theme/locale check queue.
- **Not in scope:**
  - Visual DOCX/PPTX/XLSX rendering, Office page snapshots, HTML rendering, or
    Markdown rendering. Those stay text-first in this plan; a future plan may
    revisit them if a small, license-safe converter can meet the dependency
    budget.
  - PDF.js, `pdfjs-dist`, a PDF worker, or a browser PDF text layer. PDFium is
    already shipped and remains the single PDF renderer.
  - A custom `gety-doc://`-style protocol, an iframe, or a new Tauri plugin.
  - Full-document rasterization, persistent page-image caches, thumbnails in
    result rows, or OCR inside the preview.
  - Editing, annotations, copying page images, or exporting.
  - Any generative feature, captioning, or model that is not already part of
    Seeky (P6/ADR-0021).

## Dependency and size red lines

These are acceptance conditions, not suggestions:

1. **No new Rust crate** and no new npm runtime dependency. The renderer uses
   `pdfium-render` (already in `seeky-extract`), `decode_image_file` (already in
   `seeky-extract`), and the shell's existing `image` dependency for PNG
   encoding. `image` is already in the desktop shell for OS icons
   (SPEC-0014-R92).
2. **No new provisioned asset and no new download.** PDFium is already in the
   installer at `<resource-dir>/resources/pdfium/` and may also be provisioned;
   this feature does not change the asset manifest, D2, or first-run.
3. **No new webview capability and no CSP source.** Page images travel as
   `tauri::ipc::Response` PNG bytes and are shown as `data:image/png;base64,…`
   (the existing `img-src` policy already allows `data:` and `asset:`).
4. **Installer growth target:** each release artifact grows by **≤ 1,000,000
   bytes** (D1 is 200,000,000 bytes, ADR-0062). The feature is expected to add
   far less because it adds code, not libraries. The release artifact byte
   counts are recorded in the plan before the plan is marked done.
5. **Frontend growth target:** `npm run build` gzip output grows by
   **≤ 50 KiB**. No new bundled worker and no new font or image asset.
6. **Memory target:** one page image is capped at **6,000,000 pixels**
   (≈18 MiB RGB); at most two page images are held by the frontend and at most
   one by the backend per request. No unbounded cache.
7. **No user data in logs:** terms, document text, paths, and page names never
   reach a log, error string, or diagnostic (SPEC-0017; SPEC-0014-R30).

If a proposed step cannot meet these red lines, it is dropped and recorded as a
Decision; it is not “temporarily” added.

## Approach and rejected alternatives

### What to borrow from Gety, and what not to

| Gety idea | Benefit | Effort | New dependency / size | Decision |
|---|---|---|---|---|
| File-type renderer registry | Keeps format rules in one pure table; avoids `if ext === …` scattered through the component | Low | None | **Borrow the concept** |
| Page context with clamping | Safe page navigation, clear total/actual page | Low | None | **Borrow the concept** |
| Visual/text mode | Lets a user see the page and still read the exact snippet | Low | None | **Borrow the concept** |
| Page-at-a-time loading | Bounded memory and fast first paint | Medium | None (PDFium already present) | **Borrow** |
| UTF-8/UTF-16-aware offsets | Correct highlights for Portuguese accents and astral characters | Low | None | **Already in Seeky; reuse** |
| Global occurrence index | Next/previous occurrence navigation | Medium | None | **Borrow later**, after the page/text views |
| “Highlights unavailable” fallback | Preview stays usable when preparation fails | Low | None | **Borrow** |
| PDF.js viewer | Selectable PDF text | High | Large JS + worker + second PDF stack | **Reject** |
| DOCX/Office visual renderer | Visual Word/PPT/XLS | High | `docx-rs`/`anydoc`/`docx-preview`, CSS/HTML surface | **Defer** |
| DOM snapshotting (`modern-screenshot`) | Pixel-identical Word pages | High | New JS/Rust dependency and memory | **Reject** |
| `gety-doc://` custom protocol | Range streaming | Medium | New protocol and webview surface | **Reject** |
| Full-document page snapshots | Fast page flip | High | Large memory/cache; stale on edits | **Reject** |

The Gety implementation is documented in
`docs/research/gety/` for context only. Seeky does not copy its code,
decompiled output, assets, or weights ([`NOTICE.md`](../../../NOTICE.md)).

### 1. Preview adapters are a pure table

Add `apps/desktop/src/preview/adapters.ts`:

```ts
export type PreviewMode = "pdf" | "image" | "text";

export function previewMode(extension: string): PreviewMode {
  // pdf -> "pdf"; png/jpg/jpeg/webp -> "image"; everything else -> "text"
}
```

No hidden renderer name is invented for a format the backend cannot preview.
The table is pure and unit-tested; the component dispatches from it.

### 2. Text preview: hit in context, not a 12,000-character slice

Add `apps/desktop/src/preview/context.ts` with a pure
`contextWindow(text, startUtf8, endUtf8, maxBytes)`:

- Validate that both offsets are UTF-8 boundaries and `start < end`.
- Take a bounded window (target 8 KiB) around the snippet; add a small
  pre/post margin, clamp to the string, and never split a code point.
- If `text[start..end]` does not equal the hit's snippet, fall back to the
  snippet alone instead of guessing. This handles legacy or partially
  reconstructed content.
- Return `before`, the exact snippet, and `after` as separate strings. The
  existing `toSegments` still renders the snippet's `Exact`/`Folded` marks as
  text nodes and `<mark>` elements; no HTML or Markdown is injected (R49).

The result is a “snippet in context” view that works for TXT, Markdown, HTML,
DOCX/PPTX/XLSX text, and any future text-like extractor, with no backend
change and no new dependency.

### 3. PDF and image previews: one additive engine projection

Add two additive engine methods and two additive shell commands:

```rust
pub enum PreviewKind { Pdf, Image, Text }

pub struct PreviewInfo {
    pub kind: PreviewKind,
    pub pages: Option<u32>, // Some for PDF; Some(1) for image; None for text
}

pub struct PreviewPage {
    pub page: u32,
    pub page_count: u32,
    pub width: u32,
    pub height: u32,
    /// RGB8, width*height*3. Not logged, not serialized directly.
    pub rgb: Vec<u8>,
}
```

- `Engine::preview_info(id)` resolves the document through the store and returns
  the kind and page count. PDF page count comes from the existing
  `PdfiumRasterizer`; image is one page; text needs no file open.
- `Engine::preview_page(id, page, max_width, terms)`:
  - **PDF:** open through `PdfiumRasterizer`, clamp `page` to
    `1..=page_count`, compute a DPI that fits `max_width` and the 6M-pixel cap,
    render the page, optionally burn the terms' highlights into the RGB buffer,
    and return the page.
  - **Image:** read the file bytes, decode with `decode_image_file` and its
    existing caps, downscale to `max_width`, return page 1.
  - **Text:** return `None`; the frontend keeps the text view.
- `terms` is a bounded list of literal/folded terms taken from the already
  displayed snippet (at most 8 terms, each at most 64 chars). It is not the raw
  query, is never persisted, and is never logged. Empty terms mean “page image
  only”.
- The shell encodes `PreviewPage.rgb` to PNG with the existing `image` crate and
  returns `tauri::ipc::Response` bytes, exactly like `get_file_type_icon`. The
  frontend turns the bytes into a `data:image/png;base64,…` URL. No new
  capability, CSP source, or protocol.

Page images are generated on demand. There is no schema change, no new table,
and no persistent cache. The frontend holds at most the current and previous
page data URLs; the backend may add a small bounded base-image cache only if
the measured p95 misses the render budget (S5.3).

### 4. PDF highlights: burn the marks into the page image

This is the least-effort way to get Gety-like word highlighting without a PDF
text layer or a DOM overlay:

1. Build the page text from PDFium's `PdfPageText::chars()` (the crate already
   exposes `unicode_char()` and `loose_bounds()`).
2. Fold the page text and each term with the same normalization used for
   search/display (NFC + case/diacritic folding), and find literal occurrences.
3. Map each matched character's `PdfRect` into rendered-page pixels and blend a
   fixed highlighter colour over those pixels before PNG encoding. Merge
   adjacent rectangles per line so the result looks like a highlighter, not a
   set of boxes.
4. If no term matches, or the page has no text layer (a scanned page), return
   the page image without highlights. The text snippet remains the exact
   highlighted view; the page is still useful.

This is deliberately **not** a claim that the page highlight is the exact
ranking match. It highlights the literal/folded terms the user can see in the
snippet. Stemming, synonyms, and semantic-only matches keep their text snippet
but do not invent a page highlight. The plan's tests and copy must say that
distinction.

### 5. The visual/text switch

`PreviewPane` becomes a small shell around two modes:

- **Text** (always available): the snippet-in-context view and locator label.
- **Page** (PDF and image only): the page image, page counter, previous/next,
  and fit/100%/150% zoom. Opening a PDF from a hit starts on the locator page
  when the locator is a page; otherwise page 1.
- Unsupported formats stay in text mode and keep the existing Open/Reveal
  actions.
- If `preview_info` says text, or the page request fails, the pane falls back
  to text with a localized “page preview unavailable” notice and keeps the
  snippet. No error string contains a path or document content.

### Rejected alternatives

- **PDF.js in the webview (the Gety route).** It would add a second PDF engine,
  a worker bundle, a text layer, and potentially a custom protocol. Seeky
  already ships PDFium; duplicating it is the largest avoidable dependency and
  installer growth. Rejected.
- **A DOCX/Office visual renderer now.** The smallest credible paths still add
  either a JS/Worker bundle (`docx-preview`, `jszip`) or a Rust parser
  (`docx-rs`, `anydoc`), plus an untrusted-HTML/CSS surface. The text context
  already gives Office hits a useful preview. Deferred to a separate plan with
  a license/binary-size bake-off. Rejected for this plan.
- **Full-page DOM snapshots (`modern-screenshot`).** High memory, a new
  dependency, layout/security complexity, and stale snapshots after edits.
  Rejected.
- **A custom range protocol.** Page-at-a-time commands are enough; a protocol
  adds a new webview surface for no user-visible benefit. Rejected.
- **Full-document text in the DOM.** A bounded context window is cheaper and
  avoids megabytes of DOM nodes; the current 12,000-character slice already
  shows the cost concern. Rejected.
- **A persistent page cache.** Page images are derivable; persisting them
  duplicates storage and creates stale-cache invalidation work. Rejected.

### Binding documents

- P1 CPU-first, P4 performance-first, P6 search-only, P8 model-agnostic
  (`docs/product/vision.md`).
- ADR-0015 (engine-first, thin shell), ADR-0006 (narrow webview), ADR-0062
  (D1 200 MB installer budget), ADR-0022 (permissive licences), ADR-0019
  (ONNX Runtime only; not a PDF renderer, but the “one runtime” spirit).
- SPEC-0002 (engine API), SPEC-0011 (snippet offsets and no generated markup),
  SPEC-0013-R22/R24 (PDFium resolution), SPEC-0014-R17/R49–R52 (preview and
  actions), SPEC-0017 (redacted logs).
- This plan adds ADR-0075 and amends SPEC-0002/SPEC-0014; it does not change
  P1–P8, D2, or any locked budget.

## Waves

### Wave 1 — Records and public contract

- [ ] S1.1 Write `docs/adr/0075-preview-rendering-boundary.md`: PDF preview
  uses the already-shipped PDFium, page images are on demand, no PDF.js or
  second PDF engine, no new runtime dependency, no full-document rasterization,
  and Office visual rendering is deferred; update `docs/adr/README.md`.
- [ ] S1.2 Amend `SPEC-0002` with the additive `Engine::preview_info` /
  `Engine::preview_page` contract and DTOs, and `SPEC-0014` with the preview
  requirements R108–R112 (adapters, text context, PDF/image page previews,
  PDF highlight burn-in, no new capability/dependency). Add the rows to
  `docs/specs/README.md` and mark them Planned/In Progress, not Implemented.
- [ ] S1.3 Record the baseline release artifact sizes and frontend gzip size in
  this plan's Log, using the current committed release report or a local
  `npm run build`/release artifact measurement. No code change.

**Acceptance:** ADR-0075 is accepted by the maintainer or a delegated reviewer
(ADR-0029); the spec amendments are internally consistent and cite the new
test names; `python tools/spec-tests/spec_tests.py --check` and
`python tools/plan-status/plan_status.py --check` pass.
**Tests:** doc checks; no code tests yet.

### Wave 2 — Preview adapters and text context (no new IPC)

- [ ] S2.1 Add `apps/desktop/src/preview/adapters.ts` and tests:
  PDF extensions map to `pdf`, PNG/JPEG/WebP map to `image`, every other
  indexed text/Office extension maps to `text`, and an unknown extension still
  falls back to `text`. No path is parsed.
- [ ] S2.2 Add `apps/desktop/src/preview/context.ts` and tests for a bounded
  context window: exact snippet alignment, accented/astral code points, invalid
  or out-of-range offsets, a snippet that does not match the reconstructed
  content, and the “no snippet” first-window fallback.
- [ ] S2.3 Wire the text mode in `PreviewPane.tsx`: show the hit in context
  with the existing `toSegments` marks, keep the current snippet-only fallback,
  add the mode shell (no page image yet), and add the en/pt strings for
  “Text”, “Page”, “Page preview unavailable”, and the page controls. No
  `dangerouslySetInnerHTML`, no Markdown/HTML parser, no new dependency.

**Acceptance:** Every search hit still opens the preview immediately from the
emission; text hits show a bounded context around the exact snippet; a snippet
whose offsets do not align falls back to the old snippet view; no markup is
injected; the existing preview, recovery, and i18n tests stay green.
**Tests:**
- `preview_adapter_maps_extensions_to_modes`
- `preview_context_centers_the_hit_without_dropping_text`
- `preview_context_falls_back_when_offsets_do_not_match`
- `preview_context_handles_accents_and_astral_characters`
- `preview_text_mode_renders_the_hit_marker`
- `preview_modes_have_english_and_portuguese_strings`
- `npm run i18n:check`, `npm run theme:check`

### Wave 3 — Engine and shell preview commands

- [ ] S3.1 Add the additive `PreviewKind`, `PreviewInfo`, and `PreviewPage`
  DTOs plus `Engine::preview_info` / `Engine::preview_page`. The methods take
  a document id, a 1-based page, a width bucket, and bounded terms; they never
  take a path or return one. PDF uses `PdfiumRasterizer`; image uses
  `decode_image_file` with caps; text returns no page.
- [ ] S3.2 Add `get_preview_info` and `get_preview_page` Tauri commands. The
  page command encodes RGB to PNG with the shell's existing `image` crate and
  returns `tauri::ipc::Response`; the info command returns a small JSON object.
  Register both commands in the shell's invoke handler and extend the
  TypeScript API wrapper. No capability or CSP change.
- [ ] S3.3 Add the hard limits and fallbacks: 1-based page clamping, 6M-pixel
  cap, 8-term/64-char cap, image byte/pixel caps, and a typed “no preview”
  result when PDFium is missing. Errors and traces contain only IDs, counts,
  page numbers, and durations; never terms, text, or paths.

**Acceptance:** A text document returns `kind: text`; a PDF returns its page
count and a PNG page; an image returns one PNG page; a missing PDFium or a
malformed file returns “no preview” without panicking or exposing a path;
the commands take only IDs/primitives.
**Tests:**
- `preview_info_reports_pdf_pages_and_image_single_page`
- `preview_page_clamps_page_to_document_range`
- `preview_page_rejects_a_non_previewable_document`
- `preview_page_respects_pixel_and_term_caps`
- `preview_page_without_pdfium_returns_no_preview`
- `preview_page_does_not_log_terms_text_or_paths`
- `preview_commands_take_only_ids_and_primitives`
- `image_preview_uses_the_existing_decode_caps`
- `preview_page_never_panics_on_malformed_input`
- shell/API wrapper tests for `get_preview_info` and `get_preview_page`

### Wave 4 — Page UI, image preview, navigation, and zoom

- [ ] S4.1 Add `apps/desktop/src/preview/pages.ts`: pure page clamp, previous/
  next, width-bucket calculation (fit/100%/150% clamped to 480–2000 CSS px ×
  DPR), request identity, and a three-entry data-URL cache. Tests use a fake
  fetch and never touch IPC.
- [ ] S4.2 Add `apps/desktop/src/preview/PreviewPage.tsx`: a page image with a
  busy state, localized failure notice, previous/next buttons, page counter,
  fit/100%/150% controls, and an image `alt` naming the document title and
  page. The component receives PNG bytes through the injected API and creates a
  `data:image/png` URL with the existing helper; it does not build HTML.
- [ ] S4.3 Wire `PreviewPane` to the adapter and page component: a PDF hit opens
  on `HitSnippet.locator.page` when present, an image hit opens on page 1, and
  every other hit stays in text mode. Switch modes without losing the hit,
  keep the snippet/context available, and fall back to text on any page
  failure. Add the page controls and mode labels to `en` and `pt`; use existing
  theme tokens and add no hardcoded palette literal.

**Acceptance:** A PDF result opens on the hit's page, the user can move
previous/next and switch fit/100%/150%, and the page image is keyboard-
accessible and has meaningful alt text; an image result shows a bounded
thumbnail; a failed page request leaves the text preview visible; the preview
adds no new capability or CSP source; both themes and both locales are
represented in the CSS/catalog tests.
**Tests:**
- `preview_page_width_is_clamped_and_bucketed`
- `preview_page_request_uses_the_hit_page`
- `preview_page_cache_is_bounded`
- `preview_page_controls_are_keyboard_accessible`
- `preview_page_image_has_alt_text`
- `preview_page_failure_keeps_the_text_preview`
- `preview_modes_switch_without_losing_the_hit`
- `preview_page_requests_go_through_desktop_api`
- `preview_adds_no_capability_or_csp_source`
- `preview_page_image_is_themed_without_hardcoded_colours`
- `npm run i18n:check`, `npm run theme:check`, `npm run build`

### Wave 5 — PDF occurrence highlights and hardening

- [ ] S5.1 Add `crates/seeky-extract/src/preview/` with a pure term matcher over
  page text: NFC + case/diacritic folding, literal/folded occurrence ranges,
  bounded terms, no regex compilation from user input, and no panics. Reuse the
  existing Unicode folding code rather than adding a new normalization
  dependency.
- [ ] S5.2 Map matched character ranges to PDFium `loose_bounds()` rectangles,
  scale them into the rendered page, merge rectangles per line, and blend a
  fixed highlighter colour into the RGB buffer before PNG encoding. Scanned
  pages with no text layer get the page without highlights; semantic-only hits
  keep their snippet but do not invent a page mark.
- [ ] S5.3 Add a bounded base-page cache only if the measured p95 misses the
  render budget: at most 8 pages / 64 MiB, keyed by `(doc_id, page, width
  bucket)`, cleared on generation change or memory pressure. If the cache is
  not needed, record the measurement and skip it (Decision).
- [ ] S5.4 Measure and record: page render p50/p95 at fit width on a text PDF
  and a scanned PDF (hardware-gated where PDFium is unavailable), frontend gzip
  growth, and release artifact byte growth. Run the full §5 suite. Add the
  manual both-theme/both-locale preview check to `docs/plans/maintainer-queue.md`
  and add a `CHANGELOG.md` entry via the PR (shared file, §4.6).

**Acceptance:** Literal and folded terms are visibly highlighted on the PDF
page for a text PDF; the marks stay inside the page and do not cover the whole
line; a scanned page and a semantic-only hit render without invented marks;
page render p95 is ≤ 300 ms for the fit-width fixture (or the miss is recorded
with a plan Decision); installer growth is ≤ 1,000,000 bytes per artifact and
frontend gzip growth is ≤ 50 KiB; no new dependency appears in `Cargo.lock` or
`package-lock.json`; all §5 checks pass.
**Tests:**
- `pdf_preview_highlights_literal_and_folded_terms`
- `pdf_preview_highlight_rects_stay_inside_the_page`
- `pdf_preview_without_a_text_layer_returns_no_highlights`
- `pdf_preview_semantic_only_hit_gets_no_invented_mark`
- `pdf_preview_highlight_draw_is_bounded`
- `preview_page_render_p95_meets_the_budget` (hw-gated fixture/report)
- `preview_installer_growth_stays_within_budget` (release measurement)
- `preview_frontend_gzip_growth_stays_within_budget`

## Affected files and modules

- **Records/docs:**
  - `docs/adr/0075-preview-rendering-boundary.md` (new),
    `docs/adr/README.md`
  - `docs/specs/SPEC-0002-engine-api.md`,
    `docs/specs/SPEC-0014-desktop-experience.md`,
    `docs/specs/README.md`
  - this plan, `CHANGELOG.md` (shared; PR merge), `docs/plans/maintainer-queue.md`
- **Engine:**
  - `crates/seeky-core/src/preview.rs` or `crates/seeky-core/src/lib.rs`
    (additive DTOs)
  - `crates/seeky-engine/src/preview.rs` (new),
    `crates/seeky-engine/src/engine.rs`,
    `crates/seeky-engine/src/lib.rs`
  - `crates/seeky-extract/src/preview/` (new term matcher/drawing helpers),
    `crates/seeky-extract/src/lib.rs`
  - `crates/seeky-extract/src/ocr/pdfium.rs` (reuse; only expose what the
    preview needs)
- **Shell:**
  - `apps/desktop/src-tauri/src/preview.rs` (new) or `lib.rs` command module
  - `apps/desktop/src-tauri/src/lib.rs` (invoke handler)
  - `apps/desktop/src/api/desktop.ts`, `apps/desktop/src/api/types.ts`
- **Frontend:**
  - `apps/desktop/src/preview/adapters.ts` (new)
  - `apps/desktop/src/preview/context.ts` (new)
  - `apps/desktop/src/preview/pages.ts` (new)
  - `apps/desktop/src/preview/PreviewPage.tsx` (new)
  - `apps/desktop/src/preview/PreviewPane.tsx`
  - `apps/desktop/src/App.css`, `apps/desktop/src/i18n/locales/en.json`,
    `apps/desktop/src/i18n/locales/pt.json`
  - `apps/desktop/tests/unit/preview-*.test.ts`,
    `apps/desktop/tests/unit/csp.test.ts`,
    `apps/desktop/tests/unit/api-boundary.test.ts`
- **Public contracts changed (additive):**
  - Tauri commands `get_preview_info`, `get_preview_page`
  - `Engine::preview_info`, `Engine::preview_page` and their DTOs
  - TypeScript `desktop.ts` API wrappers
  - No schema, settings, event, or v1 payload change; no new capability/CSP.

## Risks and rollback

| Risk | How it shows | Mitigation / rollback |
|---|---|---|
| PDFium render blocks or uses too much memory | Slow preview, RSS spike on huge pages | Blocking pool, 6M-pixel cap, one page per request, one-page frontend cache; revert the page command/UI |
| Malformed PDF or image | Crash, panic, or hung request | Typed fallback, no panics, existing PDFium/`image` error paths, fuzz-like malformed fixtures; revert page mode |
| Page image is not selectable text | User cannot select/copy page text | Snippet/context text stays available; document opens in the user's PDF app via `open_document`; a later plan may add a text layer |
| Highlight mismatch (stem/semantic) | Wrong or missing page marks | Highlight only literal/folded visible terms; semantic-only hits get no page mark; tests name the limitation |
| Installer growth | D1 headroom shrinks | No new deps target; measure artifacts; drop optional cache/zoom if over budget |
| CSP/capability regression | Security review fails | Raw PNG response + existing `data:` URL; `preview_adds_no_capability_or_csp_source` test |
| Office looks unchanged | User expectation from Gety screenshots | Text context is a real improvement; visual Office is explicitly deferred with a follow-up plan and bake-off |
| Stale page after file edit | Page image shows old content | Preview uses current path; on a changed document the index/open path updates; no persistent cache; a stale generation is no worse than today's text preview |

Rollback is a straight revert of the additive commands/UI; there is no schema
migration, no persisted cache, and no release asset change. If PDFium is
missing, the feature must degrade to the existing text preview rather than
blocking search.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Burn PDF highlights into the page image or overlay them in the DOM? | Burn-in; overlay | Burn-in: no coordinate/CSS layer, no text-layer dependency, and the page is a static preview anyway. Revisit if selectable text becomes required. | S5.1–S5.2 |
| Q2 | Visual DOCX/PPTX/XLSX now? | Text-only; add converter | Text-only now. A converter needs a dependency/binary-size bake-off and an untrusted-HTML review; split into a future plan. | S2.3, S4.3 |
| Q3 | Fit width only or fit/100%/150%? | Fit; three widths | Three widths if the measured cost is acceptable; fit is the default. Start with fit + 100/150 behind one pure width function. | S4.1–S4.3 |
| Q4 | Backend page cache? | None; bounded LRU | None first; add the 8-page/64 MiB LRU only if p95 misses the budget (S5.3). | S5.3 |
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

### D2 — Burn PDF highlights into the page image (2026-12-06)

- By: plan author
- Options: DOM overlay; burned-in raster; PDF text layer
- Chosen: burned-in raster. It needs no text layer, no coordinate CSS, and no
  second PDF engine; the page image is already a static preview. The snippet
  remains the exact text highlight.
- Revert: drop the term argument/drawing and render plain pages.

### D3 — Office stays text-first in this plan (2026-12-06)

- By: plan author
- Options: text context; add a DOCX/Office visual renderer now
- Chosen: text context. The visual renderer is the largest dependency/size and
  untrusted-markup risk in the Gety comparison; it needs its own plan and
  bake-off. The text context already improves every indexed Office format.
- Revert: none; a future plan can add an adapter mode.

### D4 — Bounded context window, not full-document DOM (2026-12-06)

- By: plan author
- Options: full content; bounded context
- Chosen: bounded context around the hit. It keeps memory/DOM bounded and
  preserves the exact snippet while making the hit readable in place.
- Revert: return to the current 12,000-character slice.

### D5 — No new runtime dependency (2026-12-06)

- By: plan author
- Options: add a small PDF/Office/HTML library; reuse existing crates
- Chosen: reuse `pdfium-render`, `decode_image_file`, and the shell's existing
  `image` crate; no new Rust crate or npm runtime package. The dependency and
  installer-growth red lines in this plan are acceptance conditions.
- Revert: none; a later ADR/bake-off would be required to add a library.

## Log

- 2026-12-06 — plan author — draft written; no code, ADR, or spec amended yet.
