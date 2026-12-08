# HTML preview local asset inlining, typographic fallback, and external-resource notice

- **Status:** in progress
- **Owner:** antigravity
- **Approved:** maintainer, 2026-12-08
- **Updated:** 2026-12-08
- **Branch:** `plan/2026-12-08-html-preview-local-assets-and-notice`
- **Records:** `SPEC-0002-R67` (v0.17 amendment), `SPEC-0014-R121` (v0.28 amendment)

## Current state

- **Next:** `S3.1`: add `external_resources_blocked` to desktop `PreviewHtml`, render subtle external-resources notice with Open button in `HtmlPreview.tsx`, add `en`/`pt` i18n strings and CSS, update `CHANGELOG.md` and `maintainer-queue.md`, and run the full green suite.
- **Work in progress:** none
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:** Strictly zero network requests and zero script execution (`sandbox=""`, `default-src 'none'`, P3). Local asset inlining must enforce canonicalized parent-directory containment so `..`, absolute paths, and symlinks cannot escape the HTML document's directory.

## Context and goal

`ADR-0088` and `SPEC-0002-R67` / `SPEC-0014-R121` shipped locked-down HTML preview inside `<iframe sandbox="">` with zero network access and zero scripts. Live testing on real HTML files surfaced three gaps that can be closed **without** weakening P3 (Local-First) or `sandbox=""`:

1. Local `<link rel="stylesheet" href="./...">` and local raster `<img src="./...">` assets saved beside an HTML file (for example "Save Page As..." archives or locally generated reports) are currently stripped, even though reading bounded sibling files is 100% offline.
2. When an HTML document relies on blocked web fonts (e.g. Google Fonts), the iframe falls back to raw browser serif defaults instead of a clean system sans-serif fallback.
3. When an HTML document relies on remote CDN stylesheets, CDN scripts (such as Tailwind Play CDN), or remote background images, the preview silently looks different from opening the file in a browser, without telling the user why or offering a one-click "Open" shortcut right in the preview banner.

**Goal:** Inline bounded, directory-contained local CSS stylesheets and local raster images in `seeky-extract`, inject a low-specificity system typographic fallback, report `external_resources_blocked` on `PreviewHtml`, and display a subtle localized notice with an "Open" button in `HtmlPreview` when external assets or scripts were omitted.

## Scope and non-scope

- **In scope:**
  - Bounded, canonicalized-path-contained local `<link rel="stylesheet" href="...">` inlining (passed through `sanitize_css`) and local raster `<img src="...">` inlining (`data:image/<mime>;base64,...`, raster formats only, never SVG) in `crates/seeky-extract/src/preview/html.rs`.
  - Low-specificity `<style data-seeky-base>` typographic fallback (`:where(html, body)`) injected before author `<style>` tags so author rules always take precedence.
  - `external_resources_blocked: bool` field on `seeky_core::PreviewHtml` and TypeScript `PreviewHtml`, set when scripts, remote stylesheets/fonts/media, CSS `@import`, or remote CSS `url(...)` are blocked (not set for plain `<a href="https://...">` hyperlinks).
  - Subtle localized notice banner in `apps/desktop/src/preview/HtmlPreview.tsx` (en + pt) with a direct "Open" button wired to `PreviewPane`'s `onOpen`.
  - Spec amendments to `SPEC-0002-R67` and `SPEC-0014-R121`.
- **Not in scope:**
  - Reimplementing CSS frameworks (Tailwind, Bootstrap, Bulma, etc.) offline.
  - Whitelisting remote CDNs (with or without SRI/SHA) or allowing network traffic or scripts inside the preview iframe (violates P3 and ADR-0088).
  - Inlining SVG images or local `<script>` files.

## Approach and rejected alternatives

- **Local asset containment:** Resolve relative `href`/`src` paths against `html_path.parent()`. Reject any URL with a scheme (`http:`, `https:`, `file:`, `data:`, etc.), leading `/` or `\` or drive prefix, or `..` path component. Canonicalize both `base_dir` and the candidate path and require `canonical_asset.starts_with(&canonical_base)` so symlinks cannot escape the document's directory. Enforce strict byte budgets:
  - CSS: max 128 KiB per `<link>` file, max 256 KiB total inlined CSS per preview; decoded with `crate::read::decode` and sanitized with `sanitize_css` (which also resolves safe local raster `url(...)` relative to the CSS file's directory within `base_dir` or strips remote URLs).
  - Raster images: `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.avif` only (never `.svg`); max 512 KiB per image, max 1 MiB total inlined raw image bytes per preview; encoded with a small zero-dependency base64 helper in `html.rs`.
- **External-resource detection:** Track `external_resources_blocked` during sanitization whenever `<script>` is stripped, `<link>` has a remote URL, `src`/`poster` on media/embed/iframe has a remote URL, or CSS `@import` / remote `url(...)` is stripped. Plain `<a href="https://...">` hyperlinks are stripped as non-navigable links without flipping `external_resources_blocked`, so ordinary local pages with outbound links do not show a noisy banner.
- **Rejected alternatives:**
  1. *Offline Tailwind JIT compiler in Rust:* rejected because supporting one framework invites maintaining 15+ frameworks (Bootstrap, Bulma, Pico, etc.).
  2. *CDN whitelist with SRI (`integrity="sha384-..."`):* rejected because it still leaks network requests on preview selection (violating P3), does not cover dynamic endpoints like Tailwind Play CDN or Google Fonts, and still exposes DOM-clobbering risks if `allow-scripts` is enabled.

## Waves

### Wave 1 — Spec amendments

- [x] S1.1 Amend `SPEC-0002-R67` (v0.17) and `SPEC-0014-R121` (v0.28) for bounded local CSS/raster inlining, low-specificity typographic fallback, `PreviewHtml.external_resources_blocked`, and the localized external-resources notice with an Open action.

**Acceptance:** `SPEC-0002`, `SPEC-0014`, and `docs/specs/README.md` reflect the amended contracts and named tests; `python tools/plan-status/plan_status.py --check` passes.
**Tests:** Spec-named test rows updated for Wave 2 and Wave 3.

### Wave 2 — Backend local asset inlining, fallback CSS, and `external_resources_blocked`

- [x] S2.1 Add `external_resources_blocked: bool` to `seeky_core::PreviewHtml` and implement bounded, directory-contained local CSS & raster image inlining, low-specificity typographic fallback, and accurate `external_resources_blocked` tracking in `crates/seeky-extract/src/preview/html.rs` (zero new dependencies).

**Acceptance:** Local sibling CSS and raster images render inline; `..`/absolute/symlink paths outside the HTML's directory are rejected; SVG and scripts are never inlined; `external_resources_blocked` is true for scripts/remote assets and false for plain `<a href="https://...">` links; `cargo test --workspace` and `clippy -D warnings` pass.
**Tests:** `html_preview_inlines_local_css_and_raster_images_within_parent_dir`; `html_preview_rejects_path_traversal_svg_and_oversized_local_assets`; `html_sanitizer_flags_external_resources_without_false_positives_on_links`; `html_sanitizer_injects_low_specificity_typographic_fallback` (all `SPEC-0002-R67`).

### Wave 3 — Desktop notice banner, i18n, and verification

- [ ] S3.1 Add `external_resources_blocked` to `apps/desktop/src/api/types.ts`, render the subtle localized notice banner with an "Open" button in `HtmlPreview.tsx` wired from `PreviewPane.tsx`, add `en`/`pt` i18n strings and CSS styles (both themes), update `CHANGELOG.md` and `docs/plans/maintainer-queue.md`, and verify the full green suite.

**Acceptance:** When `external_resources_blocked` is true, `HtmlPreview` renders a localized status notice with an Open button that invokes `onOpen`; when false, no notice is rendered; `npm run build`, `npm run test:unit`, `npm run theme:check`, `npm run i18n:check`, `spec_tests.py --check`, `plan_status.py --check`, `cargo deny check`, and `cargo clippy` all pass.
**Tests:** `html_preview_shows_external_resources_notice_with_open_action` (`SPEC-0014-R121`).

## Affected files and modules

- `docs/specs/SPEC-0002-engine-api.md`
- `docs/specs/SPEC-0014-desktop-experience.md`
- `docs/specs/README.md`
- `crates/seeky-core/src/preview.rs` (public contract: additive `external_resources_blocked: bool` field on `PreviewHtml`)
- `crates/seeky-extract/src/preview/html.rs`
- `apps/desktop/src/api/types.ts` (public contract: `PreviewHtml.external_resources_blocked`)
- `apps/desktop/src/preview/HtmlPreview.tsx`
- `apps/desktop/src/preview/PreviewPane.tsx`
- `apps/desktop/src/App.css`
- `apps/desktop/src/i18n/locales/en.json`
- `apps/desktop/src/i18n/locales/pt.json`
- `apps/desktop/tests/unit/htmlPreview.test.tsx`
- `CHANGELOG.md`
- `docs/plans/maintainer-queue.md`

**Compatibility:** `PreviewHtml.external_resources_blocked` is an additive boolean field on the JSON response of `get_preview_html`; no persisted schema, settings key, or existing IPC argument changes.

## Risks and rollback

- **Path traversal / symlink escape when inlining local assets:** mitigated by rejecting `..`/absolute/scheme URLs AND verifying `fs::canonicalize` containment inside the canonicalized HTML parent directory, with unit tests covering `..` traversal and symlink escape.
- **Memory blowup from huge local images/CSS:** mitigated by strict per-file and per-preview byte budgets (128 KiB/file & 256 KiB total CSS; 512 KiB/file & 1 MiB total images).
- **Rollback:** Revert the branch commits cleanly; no schema migration or persisted state is involved.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| — | None | — | — | — |

## Decisions

### D1 — Framework-agnostic local inlining + notice over offline framework shims or CDN whitelists (2026-12-08)

- By: maintainer + antigravity
- Options: (A) Offline Tailwind JIT shim in Rust; (B) SRI/SHA CDN whitelist; (C) Bounded local sibling CSS/raster inlining + system typographic fallback + subtle external-resources notice with Open button.
- Chosen: (C), because P3 (Local-First) forbids network requests during preview and maintaining framework-specific CSS shims does not scale across CSS frameworks.
- Revert: Revert the plan commits.

## Log

- 2026-12-08 — antigravity — plan written.
- 2026-12-08 — antigravity — S1.1 amended `SPEC-0002-R67` (v0.17) and `SPEC-0014-R121` (v0.28); next `S2.1`.
- 2026-12-08 — antigravity — S2.1 implemented local CSS/raster inlining, low-specificity typographic fallback, and `PreviewHtml.external_resources_blocked` (8/8 HTML preview tests pass); next `S3.1`.
