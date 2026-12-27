# ADR-0088 — Markdown and HTML visual preview: `marked` React renderer, zero-dependency HTML sanitizer, and `iframe sandbox=""` Blob URL isolation (amends ADR-0084)

- **Status:** Accepted (maintainer approval, 2026-12-08); decisions 2 and 3 changed by [ADR-0111](0111-the-screen-says-what-happened.md): a preview opens at the passage
- **Date:** 2026-12-08
- **Related:** amends [ADR-0084](0084-preview-rendering-boundary.md) (decision 5); [ADR-0006](0006-narrow-webview-capabilities.md), [ADR-0012](0012-two-themes-minimal-ui-en-pt.md), [ADR-0015](0015-engine-first-architecture.md), [ADR-0022](0022-permissive-license-gate.md), [ADR-0062](0062-installer-budget-200-mb.md); [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md), [SPEC-0002](../specs/SPEC-0002-engine-api.md) (R64, R67), [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) (R114, R117, R119, R120–R122), [SPEC-0017](../specs/SPEC-0017-local-diagnostics-and-logging.md); plan [`2026-12-08-markdown-and-html-preview`](../plans/2026-12-08-markdown-and-html-preview/plan.md)

## Context

[ADR-0084](0084-preview-rendering-boundary.md) delivered visual previews and in-context highlights for PDFs and standalone images while explicitly deferring Markdown (`.md`, `.markdown`) and HTML (`.html`, `.htm`) to a dedicated follow-up plan with its own dependency and untrusted-HTML security review.

Today, Markdown and HTML search hits fall back to plain-text context windows, losing headings, tables, task lists, code blocks, GitHub Alerts, Obsidian Callouts, and HTML document layout. Bringing rich visual previews to Markdown and HTML requires narrow, explicitly reviewed amendments to ADR-0084 decision 5 ("zero new runtime dependencies" and "no CSP change") while preserving P3 (local-first: zero external network requests), ADR-0006 (narrow webview capabilities), ADR-0012 (light/dark themes and en/pt localization), ADR-0022 (permissive licenses), and D1 installer/frontend budgets.

## Decision

1. **Extend `PreviewKind` and add bounded source preview engine APIs (`SPEC-0002-R64`, `SPEC-0002-R67`).**
   - `PreviewKind` adds `Markdown` (`md`, `markdown`) and `Html` (`html`, `htm`) with `pages: None` in `Engine::preview_info(doc_id)`.
   - `Engine::preview_markdown_source(doc_id, max_bytes)` reads the indexed file up to a clamped byte cap (default 256 KiB, hard cap 512 KiB), decodes via `seeky-extract`'s encoding-aware text reader (`seeky_extract::read::read_bytes` + `decode`), and returns `PreviewSource { kind, content, truncated, bytes_read }`.
   - `Engine::preview_html(doc_id, terms, max_bytes)` reads and decodes the indexed HTML file up to the same bounded cap, runs a zero-dependency streaming HTML sanitizer and text-node highlight injector in `seeky-extract` using `seeky-core`'s canonical Unicode NFC + case/diacritic folder (at most 8 terms, ≤ 64 chars each, no regex compilation from user input), and returns `PreviewHtml { html, truncated, bytes_read, match_count, has_first_hit }`.
   - Two narrow Tauri commands (`get_preview_markdown`, `get_preview_html`) accept only `doc_id`, clamped `max_bytes`, and bounded `terms` — never filesystem paths — and never log paths, terms, or document content (`SPEC-0017`).

2. **Authorize `marked` (MIT) for pure-React Markdown rendering (`SPEC-0014-R119`, `SPEC-0014-R120`).**
   - Amends ADR-0084 decision 5 to authorize `marked` (MIT license, ADR-0022 compliant, ~13 KiB gzip) in `apps/desktop/package.json`.
   - Markdown is tokenized with `marked.lexer(content, { gfm: true, breaks: false })` and rendered recursively as pure React elements — never `dangerouslySetInnerHTML` and never an iframe.
   - Supports full GFM (headings, paragraphs, lists, task lists, aligned tables, fenced/indented code blocks, inline code, emphasis/strong/strikethrough, horizontal rules, blockquotes, links as safe non-navigating tooltips, images as alt-text placeholders with zero remote or local fetches), GitHub Alerts (`> [!NOTE]`…`> [!CAUTION]`), and Obsidian Callouts (`> [!type][+-] Title` via native `<details>`/`<summary>`), styled exclusively with Seeky's light/dark theme tokens.
   - Raw HTML tokens inside Markdown are rendered as escaped plain text. Query terms are highlighted via `<mark className="snippet-hit">` using folded matching and the first `<mark>` is scrolled into view on load.

3. **Triple-layered isolation for HTML preview and narrow `frame-src blob:` CSP amendment (`SPEC-0014-R119`, `SPEC-0014-R121`, `SPEC-0014-R122`).**
   - **Layer 1 (backend sanitizer, zero new Rust crates):** strips active/dangerous elements (`<script>`, `<iframe>`, `<frame>`, `<frameset>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<meta http-equiv="refresh">`, `<noscript>`), strips `<form action>`/`formaction`, removes all `on*` event handler attributes and `javascript:`/`vbscript:`/`data:text/html` URLs, and removes all remote network references (`http://`, `https://`, `//` in `src`, `srcset`, `poster`, `href` on `<link>`/`<use>`, CSS `@import`, and CSS `url(...)`). Local `<style>` rules and inline `style` attributes are preserved after stripping `@import`, `expression(...)`, and remote `url(...)`.
   - **Layer 2 (inner document meta-CSP):** injects `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;">` plus a minimal highlight stylesheet (`.seeky-hit`) and wraps matched text-node occurrences in `<mark class="seeky-hit">` with `id="seeky-first-hit"` on the first match.
   - **Layer 3 (locked-down iframe):** the frontend creates a `Blob` (`text/html;charset=utf-8`), binds `<iframe sandbox="" referrerpolicy="no-referrer" src={blobUrl + (hasFirstHit ? "#seeky-first-hit" : "")} />` (no `allow-scripts`, no `allow-same-origin`, no `allow-forms`, no `allow-popups`), and revokes the Blob URL immediately on hit change or unmount (at most 1 active Blob URL).
   - Amends ADR-0084 decision 5 and `SPEC-0014-R119` to add `frame-src blob:` to `csp` and `devCsp` in `apps/desktop/src-tauri/tauri.conf.json`. Zero other CSP directives are relaxed, and `apps/desktop/src-tauri/capabilities/default.json` remains unchanged.

4. **Unified mode switch and truncation fallback (`SPEC-0014-R114`, `SPEC-0014-R117`).**
   - `PreviewMode` extends to `"pdf" | "image" | "markdown" | "html" | "text"`.
   - Markdown and HTML hits default to visual mode with the existing `Rendered / Text` toggle without losing hit state, fall back automatically to `Text` mode on error, and display a localized truncation banner when the file exceeds `max_bytes` with a one-click switch to `Text` mode (`preview_text_context` centered on the winning passage anywhere in the file).

5. **Budgets unchanged.**
   - Frontend production gzip delta remains ≤ 50 KiB (`marked` + preview components expected ≤ 20 KiB gzip).
   - Installer growth remains ≤ 1,000,000 bytes within D1 (200 MB, ADR-0062).
   - Zero new Rust runtime crates; zero new provisioned assets.

## Consequences

- `seeky-core` adds `PreviewKind::{Markdown, Html}`, `PreviewSource`, and `PreviewHtml`.
- `seeky-extract` adds `preview::markdown` and `preview::html` with zero new crate dependencies.
- `seeky-engine` exposes `Engine::preview_markdown_source` and `Engine::preview_html`; `seeky-desktop` exposes `get_preview_markdown` and `get_preview_html`.
- `apps/desktop` adds `marked` (MIT) and `frame-src blob:` in `tauri.conf.json` while keeping `capabilities/default.json` untouched.
- Forbidden: `dangerouslySetInnerHTML` for Markdown, `allow-scripts` or `allow-same-origin` on HTML preview iframes, remote image/stylesheet/script fetches from previewed files, passing filesystem paths across IPC, or logging paths/terms/content.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Hand-rolled Markdown parser | Misses GFM edge cases (tables, nested lists, task lists, autolinks, escaped punctuation) and increases maintenance burden |
| `markdown-it` + plugins | Larger bundle (~38 KiB gzip + plugins) and HTML-string-first output |
| `pulldown-cmark` in Rust | Requires a custom IPC AST DTO for every Markdown node type |
| `ammonia` / `html5ever` in Rust | Pulls heavy crates and strips `<style>` by default; zero-dependency streaming sanitizer preserves local `<style>` behind `sandbox=""` + meta-CSP |
| HTML `srcdoc` without Blob URL | Cannot scroll to `#seeky-first-hit` without scripts or `allow-same-origin` |

## Evidence

- Plan [`2026-12-08-markdown-and-html-preview`](../plans/2026-12-08-markdown-and-html-preview/plan.md) (Waves 1–5 implementation, security tests, frontend gzip delta, and release artifact delta).
