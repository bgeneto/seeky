# ADR-0084 — Preview rendering boundary: PDFium page worker, neighbor-passage text context, SVG highlight overlays, and zero new runtime dependencies

- **Status:** Accepted (maintainer directive, 2026-12-08; decision 5 amended by [ADR-0088](0088-markdown-and-html-preview.md))
- **Date:** 2026-12-08
- **Related:** [ADR-0006](0006-narrow-webview-capabilities.md), [ADR-0012](0012-two-themes-minimal-ui-en-pt.md), [ADR-0015](0015-engine-first-architecture.md), [ADR-0019](0019-single-inference-engine.md), [ADR-0021](0021-no-generative-models-in-product.md), [ADR-0022](0022-permissive-license-gate.md), [ADR-0062](0062-installer-budget-200-mb.md), [ADR-0078](0078-opt-in-standalone-image-ocr.md); [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md), [SPEC-0002](../specs/SPEC-0002-engine-api.md) (R63–R66), [SPEC-0011](../specs/SPEC-0011-snippet-engine.md), [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md) (R22, R24), [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) (R49–R52, R114–R119), [SPEC-0017](../specs/SPEC-0017-local-diagnostics-and-logging.md); plan [`2026-12-06-preview-rendering-and-highlights`](../plans/2026-12-06-preview-rendering-and-highlights/plan.md)

## Context

Seeky's desktop preview pane previously rendered only a hit's snippet string or, when no structured snippet was present, a 12,000-character prefix of `DocumentView.content` reconstructed by decompressing every passage of the file (`crates/seeky-store/src/db.rs`). It lacked:

1. **In-context text alignment.** `HitSnippet.start_utf8` and `HitSnippet.end_utf8` (`crates/seeky-search/src/outcome.rs`) are byte offsets relative to the **winning passage** (`SearchHit.chunk_id`), not relative to the full reconstructed `DocumentView.content`. Slicing `DocumentView.content` on the frontend fails for every non-zero chunk and forces full-document zstd decompression even on a 500-page PDF.
2. **Visual page and image previews.** Seeky already ships PDFium (`pdfium-render` with `thread_safe`, resolved from `<resource-dir>/resources/pdfium/` or the provisioned `pdfium/` asset per SPEC-0013-R22/R24) and decodes five standalone image formats (PNG, JPEG, WebP, TIFF, BMP) with bounded caps (`crates/seeky-extract/src/ocr/image.rs`, ADR-0078), while the desktop shell already uses `image` to encode `tauri::ipc::Response` PNG bytes for OS file-type icons (SPEC-0014-R88–R92).
3. **Preview body space and highlights.** An always-expanded metadata header consumed significant vertical space before the preview body, and PDF results lacked page navigation, zoom, or in-page highlight overlays.

Principles served: P1 (CPU-first), P3 (local-first; no paths, terms, or text in logs), P4 (performance-first; bounded page-at-a-time loading and fast PNG encoding), P6 (search-only; no generative summarization or untrusted HTML rendering), and ADR-0062 (D1 200 MB installer budget).

## Decision

1. **Dedicated single-thread PDFium preview worker with one open-document slot.**
   - PDF page counts (`Engine::preview_info`), page rendering (`Engine::preview_page`), and highlight-box extraction (`Engine::preview_page_highlights`) reuse the **already-shipped PDFium library** (`seeky-extract`) on a dedicated single-thread preview worker in `seeky-engine`.
   - The worker retains at most one open `PdfDocument` handle keyed by `(PathBuf, modified_ns, len)` and evicts it when the file changes, another document is requested, or the worker drops, so consecutive page flips and highlight lookups do not re-parse the PDF.
   - No PDF.js, no second PDF engine, no browser PDF text layer, no custom range protocol, and no full-document rasterization or persistent page cache are added.
2. **On-demand page rendering with fast PNG encoding and bounded memory.**
   - Every rendered page is clamped to `1..=page_count`, fitted to a clamped `max_width`, and capped at **6,000,000 pixels** (`PREVIEW_MAX_PIXELS`).
   - Standalone images (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp`, aligned with ADR-0078) use `decode_image_file` with its existing pixel/byte caps and apply EXIF orientation before downscaling to `max_width`.
   - The desktop shell encodes `PreviewPage` RGB8 pixels using `image`'s fast PNG encoder (`CompressionType::Fast`, `FilterType::Sub`) and returns `tauri::ipc::Response` bytes, rendered as `data:image/png;base64,…` under the existing `img-src 'self' asset: data:` CSP. The frontend caches at most **2** base-page data URLs keyed by `(doc_id, page, width_bucket)`.
3. **Normalized `[0, 1]` SVG highlight overlays instead of burned-in pixels.**
   - PDF highlights are computed on the backend from PDFium `PdfPageText::chars()` (`unicode_char()` and `loose_bounds()`) using the canonical Unicode NFC + case/diacritic folding helper moved to `seeky-core` (shared with `seeky-search`, preserving SPEC-0001 boundaries).
   - Matching accepts at most 8 literal/folded terms of at most 64 chars each (no regex compilation from user input), transforms character boxes from PDF bottom-left space (accounting for `/CropBox` origin and `/Rotate` 0°/90°/180°/270°) into normalized `[0.0, 1.0]` top-left image space, clamps to `[0.0, 1.0]`, and merges adjacent rects per line.
   - The frontend overlays a lightweight `<svg viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">` styled with existing CSS theme tokens over the clean base `<img>`. Scanned pages without a text layer (`has_text_layer: false`) and semantic-only hits receive no invented marks.
4. **Lightweight backend neighbor-passage text context.**
   - `Engine::preview_text_context` reads and decompresses only `ordinal - 1..=ordinal + 1` around `SearchHit.chunk_id` (or the opening 1–2 passages when `chunk_id` or offsets are absent/invalid), stitches them with `stitch_document`'s overlap rules, validates UTF-8 boundaries, and trims to a bounded window (default 8,192 bytes, max 16,384 bytes) returning `TextContextWindow { before, snippet, after, leading_truncated, trailing_truncated, aligned }`.
   - The frontend renders plain text + `<mark>` segments (SPEC-0014-R49) and collapses file details by default to a compact summary button with full metadata behind a keyboard-accessible disclosure.
5. **Zero new runtime dependencies and deferred Office visual rendering.**
   - This feature adds **no new Rust crate**, **no new npm runtime dependency**, **no new provisioned asset**, **no new webview capability**, and **no CSP change**. Commands accept only IDs, page numbers, width buckets, and bounded terms — never paths. Errors and `tracing` events never log paths, terms, or document text (SPEC-0017).
   - Visual DOCX/PPTX/XLSX/HTML/Markdown rendering is explicitly deferred to a future plan with its own dependency/size bake-off and untrusted-HTML review; Office formats continue to use the backend text-context preview.
6. **Budget red lines.**
   - Installer growth per release artifact ≤ 1,000,000 bytes within D1 (200,000,000 bytes, ADR-0062).
   - Production frontend gzip output growth ≤ 50 KiB.
   - Fit-width page render + fast-PNG encode p95 target ≤ 300 ms (any miss is recorded and evaluated against an optional 8-page / 64 MiB backend base-page LRU cache).

## Consequences

- `seeky-core` gains `normalize` (shared NFC + case/diacritic folding moved from `seeky-search`) and additive preview DTOs (`TextContextWindow`, `PreviewKind`, `PreviewInfo`, `PreviewPage`, `NormalizedRect`, `PreviewPageHighlights`).
- `seeky-store` gains a bounded neighbor-passage query and lightweight file-metadata lookup; `get_document` remains intact for callers that need full metadata/content.
- `seeky-extract` exposes PDFium page rendering, EXIF-aware image preview decoding, and normalized PDF char-box highlight extraction; `seeky-engine` owns the dedicated single-thread preview worker.
- `seeky-desktop` adds four narrow commands (`get_preview_context`, `get_preview_info`, `get_preview_page`, `get_preview_page_highlights`) and keeps `capabilities/default.json` and `tauri.conf.json` CSP unchanged.
- Forbidden: adding PDF.js or a second PDF engine; adding a new runtime crate or npm package; passing filesystem paths across IPC; burning highlight colours into raster pixels; logging query terms, paths, or document text; injecting unescaped HTML/Markdown into the preview pane.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Client-side slicing of `DocumentView.content` | `HitSnippet.start_utf8/end_utf8` are passage-relative, so client slicing fails on multi-chunk documents and forces full-document zstd decompression |
| Burned-in raster highlights | Breaks theme parity, forces PNG re-render/re-encode on theme or term changes, and blocks future occurrence navigation |
| PDF.js in the webview | Duplicates PDFium, adds a large JS/worker bundle, and expands the webview/protocol surface |
| DOCX/Office visual converter (`docx-rs`/`docx-preview`) | Adds new dependencies and untrusted-HTML/CSS surface; deferred to a separate plan |
| DOM snapshotting (`modern-screenshot`) | High memory, new dependency, layout/security complexity, stale on edits |
| Custom range protocol / persistent page cache | Adds webview attack surface and stale-cache invalidation work for no benefit |

## Evidence

- Plan [`2026-12-06-preview-rendering-and-highlights`](../plans/2026-12-06-preview-rendering-and-highlights/plan.md) (baseline measurements, Waves 1–5 implementation, render/encode p50/p95, gzip delta, and release artifact measurements).
