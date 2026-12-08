# Markdown and HTML Visual Preview with Highlights

- **Status:** done
- **Owner:** antigravity-preview
- **Approved:** maintainer (2026-12-08)
- **Updated:** 2026-12-08
- **Branch:** `plan/2026-12-08-markdown-and-html-preview`
- **Records:** ADR-0088 (amends ADR-0084), SPEC-0002 (R64 amendment, R67), SPEC-0014 (R114/R117/R119 amendments, R120–R122)

## Current state

- **Next:** none — all waves (`S1.1`–`S5.1`) are complete and verified on `plan/2026-12-08-markdown-and-html-preview`; manual light/dark × en/pt visual check queued in `docs/plans/maintainer-queue.md`.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test --workspace; python tools/spec-tests/spec_tests.py --check; python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - Builds directly on the preview architecture from `2026-12-06-preview-rendering-and-highlights` (ADR-0084).
  - Depends cleanly on, and benefits from, `2026-12-08-text-encoding-detection-and-backfill` (so legacy Latin-1 `.html` / `.md` files decode cleanly before previewing), though the backend preview reader calls `seeky_extract::read::decode` directly and automatically inherits the upgrade once merged.
  - Markdown uses `marked` (MIT, ~13 KiB gzip) via `marked.lexer()` → safe React components (no `dangerouslySetInnerHTML`, no iframe) with GFM, GitHub Alerts (`> [!NOTE]`…`> [!CAUTION]`), Obsidian Callouts (`> [!type][+-] Title`), theme-native CSS tokens, and `<mark>` highlights + auto-scroll to first match.
  - HTML uses a strict backend/frontend sanitizer + `<iframe sandbox="" referrerpolicy="no-referrer" src={blobUrl + '#seeky-first-hit'}>` (zero scripts, zero `allow-same-origin`, zero external network requests, meta-CSP `default-src 'none'; style-src 'unsafe-inline'; img-src data:;`) with `<mark class="seeky-hit">` injected into sanitized text nodes and automatic scroll via `#seeky-first-hit` without JS.
  - `SPEC-0014-R119` must be amended via ADR-0088 to explicitly authorize `marked` (MIT) and `frame-src blob:` in `tauri.conf.json` while preserving zero new webview capabilities and ID/primitive-only IPC.

## Context and goal

Plan `2026-12-06-preview-rendering-and-highlights` (ADR-0084) delivered visual previews, highlights, and a `Page / Text` mode switch for PDFs and standalone images, while explicitly deferring Markdown and HTML to a dedicated follow-up plan with its own dependency and untrusted-HTML security review.

Today, `.md`, `.markdown`, `.html`, and `.htm` files fall into `"text"` mode in `apps/desktop/src/preview/adapters.ts`, showing only a plain-text context window without headings, tables, code blocks, callouts, or page layout.

**Goal:** bring rich, fast, secure visual preview with query-term highlights, auto-scroll to the first match, and a `Rendered / Text` (or `Page / Text`) toggle to **Markdown** (`.md`, `.markdown`) and **HTML** (`.html`, `.htm`) — while preserving P3 (Local-first: zero external network requests), ADR-0006 (narrow webview capabilities), ADR-0012 (light/dark theme parity and en/pt localization), and D1 installer/frontend budgets.

## Scope and non-scope

- **In scope:**
  - **Backend bounded source preview API (`SPEC-0002-R67`):**
    - Extend `PreviewKind` (`crates/seeky-core/src/preview.rs`) with `Markdown` and `Html`.
    - Extend `Engine::preview_info(doc_id)` to report `PreviewKind::Markdown` for `md`/`markdown` and `PreviewKind::Html` for `html`/`htm` (with `pages: None` and `truncated: bool` or size cap metadata).
    - Add `Engine::preview_document_source(doc_id, max_bytes)` + narrow Tauri command `get_preview_source(id, max_bytes)` (accepting only `doc_id` and clamped `max_bytes`, default 256 KiB, hard cap 512 KiB — never filesystem paths).
    - Reads the indexed file from disk up to `max_bytes`, decodes via `seeky-extract`'s encoding-aware text decoder, and returns `PreviewSource { kind, content, truncated, bytes_read }` without logging paths or text (`SPEC-0017`).
    - For `PreviewKind::Html`, run **backend HTML sanitization + highlight injection** (`Engine::preview_html(doc_id, terms, max_bytes)` or sanitize inside `preview_document_source` with bounded `terms` ≤ 8, ≤ 64 chars each, using the canonical `seeky-core` Unicode NFC + case/diacritic folder) so untrusted HTML is already stripped and marked before crossing IPC.
  - **Markdown renderer (`apps/desktop/src/preview/MarkdownPreview.tsx`):**
    - Add `marked` (MIT) to `apps/desktop/package.json`.
    - Parse Markdown with `marked.lexer(content, { gfm: true, breaks: false })` and render tokens recursively as **pure React elements** — never `dangerouslySetInnerHTML`.
    - Support full GFM: headings (`h1–h6`), paragraphs, lists (ordered, unordered, GFM task lists), tables with alignment, fenced/indented code blocks, inline code, emphasis/strong/strikethrough, horizontal rules, blockquotes, links (render text + safe `title`/`href` tooltip; no external navigation inside webview), and images (render alt-text placeholder — never load remote URLs or arbitrary local paths).
    - Support **GitHub Alerts** (`> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`) and **Obsidian Callouts** (`> [!type]` with optional custom title and `+`/`-` fold state rendered via native `<details>`/`<summary>`), styled exclusively with Seeky's light/dark theme tokens.
    - Raw HTML tokens inside Markdown are escaped as plain text (never injected).
    - Apply query-term highlights (`<mark className="snippet-hit">`) across text nodes using the same folded matching semantics as PDF/snippet highlights, and auto-scroll the first `<mark>` into view on load.
  - **HTML renderer (`apps/desktop/src/preview/HtmlPreview.tsx`):**
    - Backend sanitizer strips all dangerous/active elements (`<script>`, `<iframe>`, `<frame>`, `<frameset>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<meta http-equiv="refresh">`, `<form>` actions, `<noscript>` scripts), all `on*` event attributes, `javascript:`/`vbscript:`/`data:text/html` URLs, and all external network references (`http://`, `https://`, `//` in `src`, `srcset`, `poster`, `<link rel="stylesheet">`, and CSS `url(...)` / `@import`).
    - Preserves local `<style>` rules (with `@import` and remote `url(...)` stripped) and inline `style` attributes (with `expression(...)` and remote `url(...)` stripped) for faithful layout fidelity.
    - Injects a restrictive document-level `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;">` plus a minimal highlight stylesheet (`.seeky-hit` using Seeky's marker yellow) and wraps matched text-node occurrences with `<mark class="seeky-hit">` (`id="seeky-first-hit"` on the first match).
    - Frontend creates a `Blob` (`text/html;charset=utf-8`), binds `<iframe sandbox="" referrerpolicy="no-referrer" src={blobUrl + (hasFirstHit ? "#seeky-first-hit" : "")} />`, and revokes the Blob URL on unmount/change.
    - Update `apps/desktop/src-tauri/tauri.conf.json` CSP (`csp` and `devCsp`) to add `frame-src blob:` only; zero changes to `capabilities/default.json`.
  - **Unified `PreviewPane` mode switch and UX:**
    - Extend `PreviewMode` in `apps/desktop/src/preview/adapters.ts` to `"pdf" | "image" | "markdown" | "html" | "text"`.
    - For `markdown` and `html`, default to visual mode with the existing mode switch (`Rendered / Text` or localized `Página / Texto` / `Visual / Texto`) without losing hit state, and automatic fallback to Text mode on read failure or oversized/empty source.
    - Show a localized truncation notice when a file exceeds `max_bytes` (e.g., > 512 KiB), with one-click switch to Text mode (which uses `preview_text_context` centered on the winning passage anywhere in a multi-megabyte file!).
    - Localized strings in `en.json` and `pt.json`; theme check (`npm run theme:check`) and i18n check (`npm run i18n:check`) green.
  - **Governance:** ADR-0088 amending ADR-0084; `SPEC-0002` and `SPEC-0014` amendments; manual check queued in `docs/plans/maintainer-queue.md`.
- **Not in scope:**
  - Syntax-highlighted code preview for arbitrary programming languages (separate future plan if desired).
  - LaTeX math rendering (`KaTeX` / `MathJax`) inside Markdown (heavy font/JS bundle; defer unless requested later).
  - Mermaid diagram rendering inside Markdown (heavy JS bundle + SVG/XSS surface; render as fenced code block).
  - Local relative image resolution (`./img.png`) inside Markdown/HTML (requires path-traversal-safe root-scoped asset loading; defer to a future plan).
  - DOCX/PPTX/XLSX visual rendering.

## Approach and rejected alternatives

### Security model (defense in depth)

| Layer | Markdown | HTML |
|---|---|---|
| IPC contract | `doc_id` + bounded `max_bytes` only (no paths) | `doc_id` + bounded `max_bytes` + bounded `terms` (≤ 8, ≤ 64 chars) only |
| Execution surface | Pure React elements from `marked.lexer()` (zero `dangerouslySetInnerHTML`) | `<iframe sandbox="">` (no `allow-scripts`, no `allow-same-origin`, no `allow-forms`, no `allow-popups`) |
| Network isolation (P3) | Images render as alt placeholder; links do not auto-fetch | Sanitizer strips all remote URLs + inner meta-CSP `default-src 'none'; style-src 'unsafe-inline'; img-src data:;` |
| Webview CSP | No change needed | Additive `frame-src blob:` only; `capabilities/default.json` unchanged |
| Highlighting & scroll | React `<mark>` + `element.scrollIntoView()` | Backend-injected `<mark class="seeky-hit" id="seeky-first-hit">` + `blobUrl#seeky-first-hit` native scroll (zero JS) |
| Large files (> 512 KiB) | Bounded read + truncation banner; `Text` mode shows exact hit window anywhere in file | Same bounded read + truncation banner; `Text` mode shows exact hit window anywhere in file |

### Alternatives considered

| Option | Why not chosen |
|---|---|
| `marked` (`marked.lexer()` → React) for Markdown | **Chosen.** MIT license, ~13 KiB gzip, full GFM spec compliance, zero `dangerouslySetInnerHTML`, trivial ~50-line transformer for GitHub Alerts + Obsidian Callouts, native theme tokens. |
| Hand-rolled Markdown parser | Misses GFM edge cases (tables, nested lists, task lists, autolinks, escaped punctuation) and grows into a maintenance burden. |
| `markdown-it` + plugins | Larger bundle (~38 KiB gzip + plugins) and produces HTML strings by default rather than a clean React-friendly AST. |
| `pulldown-cmark` in Rust for Markdown | Great parser, but requires defining a custom IPC AST DTO for every Markdown node type just to render in React; `marked` is tiny and keeps the engine IPC surface minimal. |
| HTML `srcdoc` without Blob URL | `srcdoc` cannot navigate to `#seeky-first-hit` without enabling scripts or `allow-same-origin`. Blob URL + `#fragment` gives native browser scroll-to-highlight with `sandbox=""` completely locked down. |
| HTML Reader-Mode only (strip all CSS) | Loses visual fidelity for saved web pages, reports, and HTML exports; `iframe sandbox=""` with sanitized local CSS preserves layout while keeping full isolation and offering `Text` mode for theme-native reading. |

### Dependency and size budgets

- **Frontend runtime dependency:** `marked` (MIT), expected gzip delta **≤ 20 KiB** (well within the 50 KiB frontend budget).
- **Backend runtime dependency:** **none** (HTML sanitization and text-node highlight injection use a focused, streaming state-machine HTML tokenizer in `crates/seeky-extract/src/preview/html.rs` with zero new crates, or if an existing MIT crate like `ammonia` is evaluated later it requires a Decision entry; default is zero new Rust crates).
- **Installer growth:** ≤ 200 KiB within D1 (200 MB, ADR-0062).
- **Memory cap:** preview source hard-capped at **512 KiB** per request; at most **1** active Blob URL held by `HtmlPreview` and revoked immediately on hit change or unmount.

## Waves

### Wave 1 — ADR-0088 and spec amendments

- [x] S1.1 Write ADR-0088 amending ADR-0084 (authorizing `marked` MIT, `PreviewKind::Markdown`/`Html`, bounded `get_preview_source` / `get_preview_html` IPC, and `frame-src blob:` in `tauri.conf.json`); amend `SPEC-0002` (R64, R67) and `SPEC-0014` (R114, R117, R119, R120–R122).

**Acceptance:** ADR-0088 accepted; indexes updated; `python tools/plan-status/plan_status.py --check` passes.
**Tests:** `python tools/spec-tests/spec_tests.py --check` (requirements stay Draft/Planned until implemented).

### Wave 2 — Backend bounded source reader and HTML sanitizer + highlighter

- [x] S2.1 Extend `PreviewKind` (`Markdown`, `Html`) and add `PreviewSource` / `PreviewHtml` DTOs in `crates/seeky-core/src/preview.rs`; update `Engine::preview_info` to classify `md`/`markdown` and `html`/`htm`.
- [x] S2.2 Implement bounded Markdown source reading (`crates/seeky-extract/src/preview/markdown.rs`) and streaming HTML sanitizer + text-node highlight injector (`crates/seeky-extract/src/preview/html.rs`) using `seeky-core`'s canonical Unicode folder (no regex from user input, zero external URLs, strict meta-CSP injection, `id="seeky-first-hit"`).
- [x] S2.3 Expose `Engine::preview_markdown_source` and `Engine::preview_html` in `crates/seeky-engine` and narrow Tauri commands `get_preview_markdown` and `get_preview_html` in `apps/desktop/src-tauri/src/preview.rs` (ID + primitives only, zero path/text logging).

**Acceptance:** Backend reads bounded Markdown/HTML via `doc_id` only; HTML sanitizer strips `<script>`, `<iframe>`, `on*` handlers, `javascript:` URLs, `<meta http-equiv="refresh">`, and remote `http(s)://`/`//` asset/CSS URLs; folded terms (accents/case) wrap inside text nodes without corrupting HTML tags or attributes; malformed/truncated HTML never panics.
**Tests (written first, SPEC-0002-R64 / R67):**
- `preview_info_classifies_markdown_and_html_documents`
- `preview_markdown_source_enforces_byte_cap_and_flags_truncation`
- `html_sanitizer_strips_scripts_handlers_iframes_and_remote_urls`
- `html_sanitizer_preserves_local_styles_and_injects_strict_csp`
- `html_highlighter_marks_folded_terms_only_in_text_nodes_and_sets_first_hit_id`
- `html_sanitizer_never_panics_on_malformed_or_truncated_markup`
- `preview_markdown_and_html_never_log_paths_terms_or_content`

### Wave 3 — Frontend Markdown preview (`marked` + GFM + Alerts/Callouts)

- [x] S3.1 Add `marked` (MIT) to `apps/desktop/package.json`, extend `apps/desktop/src/preview/adapters.ts` (`markdown` / `html`), and add typed wrappers in `apps/desktop/src/api/{desktop,tauri,types}.ts`.
- [x] S3.2 Build pure token-to-view helpers (`apps/desktop/src/preview/markdown.ts`) supporting GFM, GitHub Alerts (`[!NOTE]`..`[!CAUTION]`), Obsidian Callouts (`[!type][+-] Title`), escaped raw HTML, safe alt-only images, and folded highlight segmentation.
- [x] S3.3 Build `MarkdownPreview.tsx` with auto-scroll to first `<mark>`, light/dark theme tokens, and localized truncation notice.

**Acceptance:** Markdown files render headings, tables, task lists, code blocks, GitHub Alerts, and Obsidian Callouts in both light and dark themes with zero `dangerouslySetInnerHTML`; query matches are highlighted in marker yellow and scrolled into view; raw `<script>` in `.md` renders harmlessly as text.
**Tests (written first, SPEC-0014-R114 / R120):**
- `preview_adapter_maps_markdown_and_html_extensions`
- `markdown_preview_renders_gfm_tables_task_lists_and_code_blocks_safely`
- `markdown_preview_renders_github_alerts_and_obsidian_callouts`
- `markdown_preview_escapes_raw_html_and_blocks_remote_images`
- `markdown_preview_highlights_folded_terms_across_inline_nodes`

### Wave 4 — Frontend HTML preview (`iframe sandbox=""` + Blob URL) and `PreviewPane` integration

- [x] S4.1 Update `apps/desktop/src-tauri/tauri.conf.json` (`csp` and `devCsp`) with `frame-src blob:` only; update CSP unit test to verify no other CSP relaxation or capability change.
- [x] S4.2 Build `HtmlPreview.tsx` creating/revoking Blob URLs with `#seeky-first-hit`, `<iframe sandbox="" referrerpolicy="no-referrer">`, accessible `title`, and fallback-to-Text on error.
- [x] S4.3 Wire `MarkdownPreview` and `HtmlPreview` into `PreviewPane.tsx` with the `Rendered / Text` mode switch, `en.json`/`pt.json` strings, and CSS tokens in `App.css`.

**Acceptance:** HTML files render faithfully inside a locked-down `sandbox=""` iframe with highlights and automatic scroll to `#seeky-first-hit`; switching between Rendered and Text preserves hit state; both `npm run theme:check` and `npm run i18n:check` pass; Blob URLs are always revoked on unmount/change.
**Tests (written first, SPEC-0014-R117 / R119 / R121 / R122):**
- `html_preview_renders_in_locked_sandbox_iframe_with_blob_fragment_and_revokes_url`
- `html_preview_failure_falls_back_to_text_mode`
- `markdown_and_html_modes_switch_to_text_without_losing_hit`
- `preview_csp_adds_only_blob_frame_src_and_no_capabilities`
- `markdown_and_html_preview_strings_exist_in_en_and_pt`

### Wave 5 — Measurements, green suite, and maintainer queue

- [x] S5.1 Measure frontend gzip delta (`npm run build`) and release binary delta against the budgets; update `SPEC-0002` / `SPEC-0014` requirement statuses to Implemented; add `CHANGELOG.md` entry; run full green suite (§5); queue manual light/dark × en/pt visual check for Markdown (GFM + Alerts + Obsidian Callouts) and HTML (`iframe sandbox`) in `docs/plans/maintainer-queue.md`.

**Acceptance:** Every hardware-free check in `AGENTS.md` §5 passes; frontend gzip delta ≤ 50 KiB; installer growth ≤ 1,000,000 B; manual check queued.
**Tests:** Full §5 suite (`cargo test --workspace`, `cargo clippy` with and without `hw-tests`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, `npm run build`, `npm run test:unit`, `npm run theme:check`, `npm run i18n:check`, `npm run format:check`).

## Affected files and modules

- `crates/seeky-core/src/preview.rs`
- `crates/seeky-extract/src/preview/{mod,markdown,html}.rs`
- `crates/seeky-engine/src/engine.rs`, `crates/seeky-engine/tests/preview_api.rs`
- `apps/desktop/src-tauri/src/{preview,lib}.rs`, `apps/desktop/src-tauri/tauri.conf.json`
- `apps/desktop/package.json`, `apps/desktop/package-lock.json`
- `apps/desktop/src/api/{desktop,tauri,types}.ts`
- `apps/desktop/src/preview/{adapters,markdown,MarkdownPreview,HtmlPreview,PreviewPane}.ts(x)`
- `apps/desktop/src/App.css`, `apps/desktop/src/i18n/locales/{en,pt}.json`
- `apps/desktop/tests/unit/preview*.test.ts`
- `docs/adr/0088-*.md`, `docs/adr/README.md`, `docs/specs/SPEC-0002-engine-api.md`, `docs/specs/SPEC-0014-desktop-experience.md`, `docs/plans/maintainer-queue.md`, `CHANGELOG.md`

**Public contracts changed (§4.2):**
- `PreviewKind` enum adds `Markdown` and `Html` (additive; unknown/legacy callers still handle fallback to `"text"`).
- Two new narrow Tauri commands (`get_preview_markdown`, `get_preview_html`) and TypeScript API wrappers.
- `tauri.conf.json` CSP adds `frame-src blob:` (no new capabilities in `capabilities/default.json`).
- New npm runtime dependency: `marked` (MIT).

## Risks and rollback

| Risk | How it shows | Mitigation / Rollback |
|---|---|---|
| HTML sanitizer misses an obscure XSS or remote-resource vector (e.g., SVG `<use href="https://...">`, CSS `@import`, `<math>`) | Security test failure or unexpected network request in devtools | Triple defense: (1) allowlist-oriented element/attribute sanitizer stripping remote URLs + active tags, (2) inner `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:;">`, (3) `<iframe sandbox="">` with no scripts and no same-origin. |
| Large Markdown/HTML file (> 512 KiB) where the search hit is near the end | Highlight not present in the truncated visual prefix | Show clear localized truncation banner with one-click switch to `Text` mode, which always shows the exact backend-projected `TextContextWindow` around the hit's `chunk_id`. |
| WebView2 Blob URL navigation quirks with `#fragment` inside `sandbox=""` | Iframe renders at top instead of scrolling to `#seeky-first-hit` | Verify explicitly in Wave 5 manual check on Windows WebView2; if WebView2 suppresses fragment scroll on opaque-origin blob iframes, fall back cleanly to keeping visual preview at top + showing a subtle hint (never enable `allow-scripts`). |
| Rollback | Need to revert Markdown or HTML preview | Remove `"markdown"` / `"html"` from `adapters.ts` (instant fallback to existing `Text` preview) and revert the wave commits; no persisted schema or settings migration to undo. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | For HTML sanitization, should we implement a small zero-dependency streaming HTML sanitizer in `seeky-extract` or add a permissive Rust crate (e.g. `html5ever` / `ammonia`)? | A: Zero-dependency streaming tokenizer/sanitizer in `seeky-extract` (keeps binary tiny; backed by `sandbox=""` + meta-CSP); B: `ammonia` (heavier, pulls `html5ever`, strips `<style>` by default) | **A (zero-dependency sanitizer + `sandbox=""` + meta-CSP)** — preserves local `<style>` for fidelity while keeping installer growth minimal and triple-layered isolation. | S2.2 |

## Decisions

### D1 — Zero-dependency streaming HTML sanitizer in `seeky-extract` (2026-12-08)

- By: maintainer
- Options: Zero-dependency streaming tokenizer/sanitizer in `seeky-extract` paired with `sandbox=""` + meta-CSP; `ammonia` crate
- Chosen: Zero-dependency streaming tokenizer/sanitizer in `seeky-extract`, preserving local `<style>` for visual fidelity while keeping installer growth minimal and enforcing triple-layered isolation (`sandbox=""` + meta-CSP + sanitizer).
- Revert: Swap the sanitizer implementation in `crates/seeky-extract/src/preview/html.rs` behind the same API.

## Log

- 2026-12-08 — antigravity — plan drafted with maintainer agreement on `marked` (GFM + GitHub Alerts + Obsidian Callouts) and HTML `<iframe sandbox="">` with sanitization and `Blob URL #seeky-first-hit`.
- 2026-12-08 — maintainer — plan approved (including `marked` MIT and D1 zero-dependency HTML sanitizer); ready for implementation on `plan/2026-12-08-markdown-and-html-preview`.
- 2026-12-08 — antigravity-preview — S1.1: wrote ADR-0088 amending ADR-0084, amended SPEC-0002 (v0.16, R64/R67) and SPEC-0014 (v0.27, R114/R117/R119/R120–R122), and updated ADR/spec indexes.
- 2026-12-08 — antigravity-preview — S2.1: extended `PreviewKind` with `Markdown`/`Html`, added `PreviewSource`/`PreviewHtml` DTOs and source byte-cap constants in `seeky-core`, updated `preview_kind_for_ext` and `Engine::preview_info`, and added `preview_info_classifies_markdown_and_html_documents`.
- 2026-12-08 — antigravity-preview — S2.2: implemented bounded Markdown source reader (`crates/seeky-extract/src/preview/markdown.rs`) and zero-dependency streaming HTML sanitizer + folded text-node highlighter (`crates/seeky-extract/src/preview/html.rs`) with all 5 unit tests green.
- 2026-12-08 — antigravity-preview — S2.3: exposed `Engine::preview_markdown_source`/`Engine::preview_html` and narrow Tauri commands `get_preview_markdown`/`get_preview_html` with `preview_markdown_and_html_never_log_paths_terms_or_content` green.
- 2026-12-08 — antigravity-preview — S3.1: added `marked` (MIT), extended `PreviewMode`/`PreviewKind` with `markdown`/`html`, added `getPreviewMarkdown`/`getPreviewHtml` typed wrappers, and added `preview_adapter_maps_markdown_and_html_extensions` (564/564 frontend tests green).
- 2026-12-08 — antigravity-preview — S3.2: implemented pure Markdown AST and folded highlight helpers (`apps/desktop/src/preview/markdown.ts`) supporting GFM, GitHub Alerts, Obsidian Callouts, escaped raw HTML, and alt-only images.
- 2026-12-08 — antigravity-preview — S3.3: implemented `MarkdownPreview.tsx` with pure React rendering, auto-scroll to first `<mark>`, localized truncation notice, `en`/`pt` keys, and all 4 Wave 3 DOM tests green.
- 2026-12-08 — antigravity-preview — S4.1: added `frame-src blob:` only to `tauri.conf.json` (`csp` and `devCsp`) and added `preview_csp_adds_only_blob_frame_src_and_no_capabilities` in `csp.test.ts`.
- 2026-12-08 — antigravity-preview — S4.2: implemented `HtmlPreview.tsx` (`<iframe sandbox="" referrerpolicy="no-referrer">`, Blob URL with `#seeky-first-hit`, immediate revocation, fallback) with both Wave 4 HTML tests green.
- 2026-12-08 — antigravity-preview — S4.3: wired `MarkdownPreview` and `HtmlPreview` into `PreviewPane.tsx` and `App.tsx`, added theme-native styles in `App.css` (`theme:check` + `i18n:check` green), and added `markdown_and_html_modes_switch_to_text_without_losing_hit` and `markdown_and_html_preview_strings_exist_in_en_and_pt`. Frontend gzip delta: +21.95 kB (168.24 kB → 190.19 kB, budget ≤ 50 KiB).
- 2026-12-08 — antigravity-preview — S5.1: flipped SPEC-0002-R67 and SPEC-0014-R120–R122 to Implemented, updated `docs/specs/README.md` and `CHANGELOG.md`, queued manual visual check in `docs/plans/maintainer-queue.md`, verified full §5 hardware-free suite green (frontend gzip delta +21.95 kB ≤ 50 KiB; zero new Rust crates), and marked plan done.
