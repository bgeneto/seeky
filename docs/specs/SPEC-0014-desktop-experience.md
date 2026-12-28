# SPEC-0014 — Desktop experience (v1: localization and themes; v2: progressive search UI, folders, filters, settings, preview, tests, security; v0.6: search history; v0.10: file-type badge and OS icons; v0.11: readable provider diagnostics; v0.12: scoped refusals; v0.14: Full speed toggle; v0.15: coverage percentage and not-indexed health; v0.16: Cancel indexing with the indexing controls; v0.17: index-health reasons in advanced diagnostics; v0.18: the v2 status bar and lane activity)

| Field | Value |
|---|---|
| Status | Accepted (maintainer direction, 2026-11-30, ADR-0029; v0.7 revision for [ADR-0053](../adr/0053-webgpu-replaces-cuda.md) / WP-7.12, superseding the v0.5 CUDA revision; v0.6 search-history addendum Accepted (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029); v1 R1–R17 and v2 R18–R64 remain unchanged; v0.10 file-type badge and OS icon addendum R87–R92 Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); v0.11 readable provider diagnostics addendum R93–R97 Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); v0.12 scoped refusals addendum R98–R100 Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); v0.13 R32 amendment Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0205); v0.14 R35 amendment Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0211); v0.15 R32/R36 amendment Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0217); v0.16 R35 amendment Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0218); v0.17 R36 amendment Accepted (maintainer direction, 2026-12-04, ADR-0029, D-0220); v0.18 status bar and lane activity (R101–R102) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029); v0.21 adds R105-R107 per [ADR-0073](../adr/0073-first-run-webgpu-and-onboarding-calibration.md) decisions 5-10 (the onboarding `calibrate` step between download and folder, Advanced Diagnostics that re-reads routing on every action that can change it and on expansion, and a same-query live-search upgrade that waits for `Refined` and never regresses to `Instant`) with plan `2026-12-06-performance-auto-storage-and-bench-hardening`, all `Implemented`)| v0.24 Settings destinations accepted (maintainer direction, 2026-12-07, ADR-0029); v0.25 desktop search result limit accepted (maintainer direction, 2026-12-07, ADR-0082); v0.26 preview rendering and in-context highlights (R114–R119, [ADR-0084](../adr/0084-preview-rendering-boundary.md), plan `2026-12-06-preview-rendering-and-highlights`), `Implemented`; v0.27 Markdown and HTML visual preview (R114/R117/R119 amendments, R120–R122, [ADR-0088](../adr/0088-markdown-and-html-preview.md), plan `2026-12-08-markdown-and-html-preview`), `Implemented`; v0.28 amends R121 (HTML external-resources notice with Open action, plan `2026-12-08-html-preview-local-assets-and-notice`), `Implemented`; v0.29 amends R114/R117/R119 and adds R123 (structured Office/ODF preview, [ADR-0089](../adr/0089-structured-office-and-odf-preview.md), plan `2026-12-08-structured-office-and-odf-preview`), `Implemented`; v0.32 Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029); v0.33 R35 amendment Accepted (delegated: llm:gpt-6.2-sol@revision-unavailable, 2026-12-10, ADR-0029); v0.34 cross-platform GPU device preference Accepted (maintainer direction, 2026-12-11, ADR-0029); v0.35 startup gate R125 Accepted (maintainer direction, 2026-12-11, ADR-0095); v0.36 folder loading (R31) and switch saving state (R126) Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029; plan `2026-12-22-large-index-responsiveness`) |
| Version | 0.58 (plan `2026-12-28-history-search`: R158, §4.17, §5.14), accepted (maintainer direction, 2026-12-28); 0.57 ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), plan `2026-12-27-sumoocr-default`, step S2.1: R46, R157), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.56 ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6: R83, §5), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.55 (plan `2026-12-27-tray-language`: R156, §4.8.1), accepted (maintainer direction, 2026-12-27); 0.54 (plan `2026-12-27-tray-add-folder`: R155), accepted (maintainer direction, 2026-12-27); 0.53 ([ADR-0124](../adr/0124-the-window-is-placed-before-it-is-shown.md), plan `2026-12-27-window-size-and-position`: R151 to R154, §4.5), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.52 (plan `2026-12-26-rebuild-damaged-index`, step S1.1, 2026-12-27, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md): adds R150 (the startup screen rebuilds a damaged index); amends R125, R127, and §4.8.1), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.51 ([ADR-0122](../adr/0122-the-screen-says-cpu-or-gpu.md), plan `2026-12-27-cpu-or-gpu-badge`: R149, §4.8.1), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.50 (plan `2026-12-25-search-ranking`, step S10.1: R19 and R136, a row is known by its document only), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.49 (plan `2026-12-25-search-ranking`, step S6.1: R148, a running search is not started a second time; amends R23 and R145), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.48 (plan `2026-12-25-search-ranking`, step S5.1, [ADR-0111](../adr/0111-the-screen-says-what-happened.md): R136 to R147), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.47 (plan `2026-12-25-search-ranking`, step S3.1, [ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.46 (plan `2026-12-25-search-ranking`, step S2.16: R117, a picture opens on the page of the hit), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.45 (files without text, copies, the local day, and an index that does not answer: R131 to R134, plan `2026-12-25-search-ranking`, step S2.1, [ADR-0106](../adr/0106-every-file-can-be-found.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.44 (the status bar says "Semantic indexing", accepted (maintainer direction, 2026-12-24, ADR-0029)); 0.43 (confirmation before a subfolder is no longer ignored, accepted (maintainer direction, 2026-12-24, ADR-0029)); 0.42 (the notice after choosing WebGPU, accepted (maintainer direction, 2026-12-24, ADR-0029)); 0.41 (one Settings page per subject, plan `2026-12-24-settings-tabs`, accepted (maintainer direction, 2026-12-24, ADR-0029)); 0.40 (the CPU replaces a busy card, ADR-0103, plan `2026-12-24-busy-gpu`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-24, ADR-0029)); 0.39 (user exclusions, ADR-0101, plan `2026-12-23-user-exclusions`, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.38 ("counting" coverage state, ADR-0097, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.37 (Confirmation before image text is removed); 0.36 (Folder loading and switch saving states); 0.35 (Startup gate: first paint before the engine, ADR-0095); 0.34 (Cross-platform GPU device preference); 0.32 (Named Windows GPU device preference); 0.31 amends R103-R104 for physical WebGPU identity. 0.30 (amends R36 for typed watcher and indexing health issues, ADR-0092). 0.29 amends R114/R117/R119 and adds R123 for structured Office/ODF preview. Prior revisions are recorded in §8. |
| Owner | Maintainer (v0.7 revision written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md); v0.5/v0.6 drafts written the same way) |
| Phase / work packages | Phase 7 — WP-7.1, WP-7.2 (v1, implemented); WP-7.3–WP-7.9 (v2); WP-7.10 (search history); WP-7.12 (WebGPU pack in Settings); WP-7.13 (file-type badge and OS icons); WP-7.14 (readable provider diagnostics); WP-5.12 desktop half (scoped refusals) |
| Crates touched | `seeky-desktop` only (`apps/desktop` React UI, its typed frontend API, the Tauri shell command set and capability file). v0.6 adds six shell commands that project SPEC-0002 §11 and does not implement storage. v0.10 adds one shell-owned command, `get_file_type_icon`, that calls the OS file-type icon service by extension only. No engine crate is edited by this spec; v0.12 consumes SPEC-0012 v0.9's schema-2 diagnostics. |
| Governing docs | [vision](../product/vision.md) §2 P1–P8, §4, §5.2–§5.3, §6; [ADR-0006](../adr/0006-narrow-webview-capabilities.md); [ADR-0012](../adr/0012-two-themes-minimal-ui-en-pt.md); [ADR-0015](../adr/0015-engine-first-architecture.md); [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md); [ADR-0027](../adr/0027-progressive-reranking-budget.md); [ADR-0029](../adr/0029-autonomous-agent-operation.md); [ADR-0045](../adr/0045-local-search-history.md); [ADR-0080](../adr/0080-search-history-deduplication.md); [ADR-0082](../adr/0082-desktop-search-result-limit.md); [ADR-0053](../adr/0053-webgpu-replaces-cuda.md); [architecture overview](../architecture/overview.md) §3, §6; [SPEC-0002](SPEC-0002-engine-api.md) §4.3–§4.4, §5.4, §9.4.3–§9.4.5, §10 (v2), §11 (search history); [SPEC-0007](SPEC-0007-indexing-pipeline.md) §4.4–§4.5; [SPEC-0011](SPEC-0011-snippet-engine.md) §4.1, §5.5; [SPEC-0012](SPEC-0012-execution-providers-and-npu.md) v0.6 §4.2–§4.3; [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) v0.8 §4.3–§4.5; [SPEC-0008](SPEC-0008-document-extraction.md) §4 (locators, code-indexing setting) |
| Benchmark gates | None locked and none claimed. No retrieval, indexing, inference, provisioning, or asset-size behavior changes. v2 records UI-side timings as diagnostics for its own report (§6.2); it claims no S*/I*/R*/D*/O*/V*/Q* row |

> **Accepted (v0.7, maintainer direction, 2026-11-30, ADR-0029).** Written to
> the [template](_template.md). v1 (R1–R17), v2 (R18–R64), and v0.6's
> R72–R79 remain Accepted. v0.7 supersedes v0.5's R65–R71 (CUDA) and adds §2.2,
> §3.2 (R80–R86), §4.16, §5.13, §6.1 v0.7 component tests, and §7.5 for
> WP-7.12 (opt-in WebGPU acceleration pack in Settings).

## 1. Problem and goal

The current desktop UI is English-only and dark-only. Translatable copy,
notices, accessible names, the native folder-dialog title, and the window title
are embedded in `App.tsx`, `index.html`, or `tauri.conf.json`; counts and dates
use the webview's implicit locale. The native window is fixed to `Dark` with a
dark background, so even an OS-level light preference cannot be honored.

Desktop experience v1 makes the existing Search, Local Files, Settings, and
Preview surfaces available in English and Portuguese, with OS-locale detection,
a local user override, and English fallback. It also adds exactly one light and
one dark token set, follows the OS theme by default, persists an optional user
override, synchronizes the native Tauri window, and checks WCAG 2.2 AA contrast
targets. The user can change either preference without restarting or reloading.
The engine remains headless and unchanged: v1 adds no search, indexing, model,
or filesystem behavior and performs no network request.

## 2. Scope

- **In — WP-7.1:** statically bundled `en` and `pt` catalogs; migration of all
  existing user-facing UI copy, including native dialog/window text and the new
  preference controls; BCP 47 OS-locale resolution; regional-variant mapping;
  immediate and persistent locale override; per-message English fallback;
  interpolation and CLDR plural selection through `Intl`; explicit number,
  byte, date, and time formatting; localized operation errors and status
  fallbacks; a CI catalog-parity check; hardware-free unit tests and the manual
  locale/theme matrix in §6.
- **In — WP-7.2:** exactly two semantic-color token sets (`light` and `dark`);
  OS-theme detection and change tracking; immediate and persistent
  `system`/`light`/`dark` override; matching webview, native window theme,
  native background, and initial paint; text/non-text/focus contrast checks;
  hardware-free unit tests and manual inspection in both themes and locales.
- **Out — later SPEC-0014 versions:** the following work packages are not
  requirements of v1 and must not be implemented against this version:

  | Work package | Deferred scope | Spec version |
  |---|---|---|
  | WP-7.3 | Progressive results, stable reordering, keyboard-first result navigation, and instant cancellation | v2 |
  | WP-7.4 | Folders coverage, health, pause/resume, and exclusions redesign, including the semantic-indexing status with Pause and the temporary Full speed control (§7.3, ADR-0025) | v2 |
  | WP-7.5 | Retrieval-backed folder/type/date/size filters | v2 |
  | WP-7.6 | Full Settings and advanced diagnostics, including the ADR-0024 “Index source code” control, path redaction, the `Auto`/`CPU`/per-provider override, and the opt-in GPU quality tier entry (§7.3, ADR-0025) | v2 |
  | WP-7.7 | Preview highlights and opening at a locator | v2 |
  | WP-7.8 | Full accessibility pass, React component tests with mocked IPC, and WebDriver E2E | v2 |
  | WP-7.9 | Strict Content Security Policy | v2 |

- **Also out:** additional locales or regional translation catalogs, a theme
  editor, custom palettes, more than two themes, UI layout redesign (except
  the resizable preview of R17 and §5.5), typed
  changes to SPEC-0002 engine errors or payloads, new engine IPC business logic,
  and generative translation at runtime. V1 only adds the minimal Language and
  Theme controls needed by WP-7.1/WP-7.2; it does not deliver the WP-7.6
  Settings redesign.

### 2.1 Desktop experience v2 scope (WP-7.3–WP-7.9)

v2 delivers the seven work packages that v1 §2 deferred. It is a **UI and shell
draft**: it adds no engine method, no engine payload, and no ranking, indexing,
snippet, provisioning, or provider behavior. Every value it renders comes from
a surface that an accepted spec already defines (SPEC-0002 §10, SPEC-0007 §4.4–
§4.5, SPEC-0011 §4.1, SPEC-0012 §4.2–§4.3, SPEC-0013 §4.4–§4.5, SPEC-0008 §4).

| WP | v2 scope | Requirements | Depends on |
|---|---|---|---|
| WP-7.3 | Progressive search UI: `Instant`/`Hybrid`/`Refined`/`Reranked` emissions rendered incrementally over the SPEC-0002 §10 session channel, stable hit identity and focus across emissions, stale-session discard, cancel and supersede, empty/busy/failed states, keyboard-first selection, no layout thrash | R18–R30 | WP-4.3, which is **In progress**: the session API (SPEC-0002 §10.4) is merged; the R46 shell commands (`start_search` forwarder, `cancel_search`, `get_capabilities`, active-session registry) are **not** and remain WP-4.3 work. WP-7.3 starts on the session API and lands its view only once those commands exist |
| WP-7.4 | Folders, coverage, indexing status, and provisioning: per-root state and watching, exact semantic coverage, lexical-first availability, download/resume/repair progress, lane status, Pause/Resume and the temporary Full speed action, health counts; repair is R61 | R31–R36, R61 | WP-3.1/WP-3.2 (governor, lanes), WP-6.3 (capabilities, coverage), §4.8.1 transport addendum |
| WP-7.5 | Search entry and filters: extension, date, folder, and size predicates pushed into retrieval over the session path, filter chips, validation, and the v1.1 rejection semantics where they still apply | R37–R41 | WP-4.2 (query filters), SPEC-0002-R45 (interactive filters) |
| WP-7.6 | Settings and status: roots, provider diagnostics and the `Auto`/`CPU`/provider override, notices and licences, optional packs gated off by default, the privacy statement, and advanced diagnostics behind a disclosure; the code-indexing control (R63), the GPU-tier actions (R62), and pack installation (R64) are blocked | R42–R48, R62–R64 | WP-5.1 (providers), WP-6.3/WP-6.5 (capabilities, notices), §4.8.1 |
| WP-7.7 | Preview, highlights, and locators: snippet spans and flags from SPEC-0011, one-to-one alignment with hits, localized locator labels, open versus reveal through narrow Rust commands | R49–R52 | WP-4.10 (snippets, implemented) |
| WP-7.8 | IPC and command testing seam: one typed frontend API, no business logic in components, component tests with mocked IPC (jsdom + Testing Library, dev-only), and an optional WebDriver smoke suite | R53–R56 | WP-7.1–WP-7.7 |
| WP-7.9 | Security, accessibility, and polish: strict CSP, WCAG 2.2 AA baseline, keyboard completeness, error recovery, `prefers-reduced-motion`, two-theme and en/pt closure for every new surface | R57–R60 | WP-7.3 |

- **In:** the seven rows above, the v2 sections of this document, the typed
  frontend API of §4.9, and the narrow shell commands and events of §4.8.
- **Out (and where it is handled instead):**
  - ranking, filtering, snippet, coverage, governance, or provisioning logic in
    the UI → SPEC-0002, SPEC-0007, SPEC-0011, SPEC-0013;
  - a second search path, a re-ranker in the webview, client-side result
    filtering, or client-side score normalization → forbidden (§5.6);
  - result persistence, telemetry, analytics, crash upload, or a network
    request → forbidden (P3, ADR-0010, ADR-0021);
  - search history (persisted queries with their date and time) → **not in
    v2**; [ADR-0045](../adr/0045-local-search-history.md) requires it, and
    v0.6 §2.3 specifies it for WP-7.10. R18–R64 do not implement it;
  - generative copy, summaries, chat, AI badges, dashboards, onboarding
    carousels, or decorative metrics → forbidden (ADR-0012, ADR-0021);
  - per-root exclusion editing → **not in v2**; added in v0.39 (R128, R129,
    ADR-0101, §7.4 Q6);
  - opening a document at a locator through an OS handler → only where a
    tested mechanism exists (§5.10, §7.4 Q7);
  - a visual/image-search UI → Phase 10 and SPEC-0016; v2 only keeps the
    optional-pack gate of §5.11 so the entry appears when the pack ships;
  - model selection, downloads, or reindexes triggered by hardware detection →
    forbidden (ADR-0025);
  - additional locales, a theme editor, or a third theme → v1 §2 stays in force.

Work-package numbering follows [plan §7](../archive/plans/seeky-implementation-plan.md#phase-7--desktop-experience-parallel-track)
and the consumer map at the end of [SPEC-0002 §10.3](SPEC-0002-engine-api.md#103-requirements-ears):
WP-7.4 Folders, WP-7.5 filters, WP-7.6 Settings, WP-7.7 preview. §7.4 Q1 records
that this is the binding numbering: the plan (precedence level 5) and the
accepted SPEC-0002 (level 3) both state it, so a brief or draft that assigns
filters to WP-7.4 and the preview to WP-7.5 is the lower-precedence document and
must be corrected rather than followed.

### 2.2 Opt-in WebGPU acceleration pack scope (WP-7.12, ADR-0053)

v0.7 adds **WP-7.12** (Settings UI for the opt-in native WebGPU acceleration
pack, [ADR-0053](../adr/0053-webgpu-replaces-cuda.md)). It depends on WP-5.10
(SPEC-0012 v0.6 provider surface) and WP-6.8 (SPEC-0013 v0.8 engine pack API in
`crates/seeky-engine/src/provision_pack.rs`).

- **In:** the "GPU acceleration (WebGPU)" pack row in Settings (shown only on
  Windows x64, Linux x64, and macOS arm64 with a supported GPU), download and
  installed size, plain statement that results do not change, SPDX MIT licence
  (no vendor terms or acceptance step), install progress, removal, the
  "restart to return to CPU" notice, `WebGPU` in the provider
  override when installed, the "Use the GPU for background indexing" switch,
  the one-time dismissible offer, localized refusals and pack errors,
  retirement of the PoC `settings.backend.cuda.*` strings and "FP16 Gety
  export" copy, `en`/`pt` keys, and component tests with mocked IPC.
- **Out:** engine pack provisioning and provider selection logic (owned by
  SPEC-0013 v0.8 and SPEC-0012 v0.6); the post-1.0 GPU quality tier (larger
  models, ADR-0025 item 6, R62); any "AI" badges, decorative GPU metrics, or
  direct webview network requests (ADR-0012, P3).

### 2.3 Local search history scope (WP-7.10, ADR-0045)

v0.6 adds the History surface ADR-0045 requires. It depends on SPEC-0002 §11
(the engine log, retention, and commands) and on the Search view (WP-7.3) and
Settings (WP-7.6).

- **In:** a History disclosure on the Search view; one row per entry showing
  the query and the local date and time; keyboard operation; selecting an
  entry restores its query and filters and runs the search; delete one and
  clear; the Settings on/off switch, which stops recording when the turn-off
  dialog opens and deletes existing entries only after confirmation
  (ADR-0045); the commit rule (Enter or an action on a result, never a time, R147,
  ADR-0111);
  `en`/`pt` keys; component tests with a fake transport.
- **Out:** storage, retention, and deletion (SPEC-0002 §11); suggestions or
  autocomplete from history; charts, counts, and dashboards (ADR-0012);
  grouping of repeated queries; a user setting for 180 days, 1,000 entries,
  or the dwell; webview persistence of queries or filters (R30, R41).

> **Narrow amendment to R30 and R41 (declared, not a rewrite).** R30 remains
> the rule for webview storage, logs, the console, and error notices: the
> desktop does not persist a query, result, title, path, snippet, filter, or
> selection there. The only persistence of a committed query and its filters
> is the engine history API, which the desktop calls and does not implement.
> R41 remains true of the filter draft: it is not kept when the user leaves
> the view or restarts. Activating a history entry is a new user action that
> fills the draft; it is not the draft surviving. R65–R71 are not amended.

### 2.4 File-type badge and OS file-type icons scope (WP-7.13, Accepted v0.10)

v0.10 adds **WP-7.13**: each result row names its file type with a coloured
badge, and shows the operating system's default icon for that file type in
place of the generic file glyph. It depends on WP-7.3 (result rows) and WP-7.8
(typed `DesktopApi` and the fake transport).

- **In:** the format badge (label and tone from a pure module, existing token
  pairs only); one shell-owned command, `get_file_type_icon`, that takes an
  **extension only** and returns the OS default icon for that type as PNG
  bytes; Windows and macOS lookups; a bounded per-extension cache in the shell
  and an in-memory per-extension cache in the webview; the generic glyph as
  the placeholder and fallback; component tests with the fake transport.
- **Out:** per-file icons (an executable's own icon, a shortcut's target, a
  folder's custom icon, document thumbnails), because each needs the file's
  path or content and the shell does not touch user files (ADR-0015); a Linux
  lookup in v0.10 (§7.7 Q1); icons in the preview header or the Folders view;
  a user setting to turn icons off (ADR-0012); any change to ranking, the
  engine API, the webview capabilities, or the CSP.

### 2.5 Readable provider diagnostics scope (WP-7.14, Accepted v0.11)

v0.11 adds **WP-7.14**: the advanced-diagnostics provider section (R43) is
rearranged so a person can read it. In v0.10 a provider card shows a refusal
pill that an earlier event set even after the provider was chosen, lists every
measurement without the model it belongs to (so each workload appears once per
installed model with no way to tell them apart), and ends every measurement
line with a bare "Not measured" that is about the energy counter, not the
speed. Every value needed to fix this is already in the schema-1
`ProviderDiagnostics` stream: `ProviderMeasured` carries `model_revision` and
`variant_id`, and `ProviderSelected` carries `model_id`, `revision`, and
`component`.

- **In:** a "Measured speed" section that groups measurement records by model
  and variant and sets each provider's latest record side by side per
  workload; a provider pill that reads "In use" while the provider is the
  latest choice for some model and workload, with its last refusal kept as a
  labelled note; "Chosen for" derived from the latest choice per model,
  component, and workload; energy stated once when no record has a sample;
  query latency in milliseconds; new `en`/`pt` keys; unit tests on the pure
  view model in `src/settings/diagnostics.ts`.
- **Known limit on schema 1:** the engine emits `ProviderSelected` on every
  successful component load, including the CPU and WebGPU loads the speed
  test makes. "In use" therefore means "the provider of the latest load",
  which right after a speed test can be the test's own load, until the next
  search or indexing reloads the component under the configured policy
  (§7.8 Q5). Removing that window is the engine follow-up, not this
  addendum.
- **Out:** any engine, shell, or event-schema change (the engine side —
  scoping `ProviderRefused` to a model and workload and a distinct
  "not measured yet" reason — is a later SPEC-0012 revision); a "faster"
  marker or a computed speed-up (§7.8 Q1); a new theme token; any change to
  the provider policy control, the benchmark action, or the GPU offer.

### 2.6 Scoped refusals in diagnostics scope (WP-5.12 desktop half, Accepted v0.12)

v0.12 is the desktop half of [SPEC-0012](SPEC-0012-execution-providers-and-npu.md)
v0.9 (WP-5.12), which bumps `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` to 2: a
`ProviderRefused` may carry a `scope` (model, revision, component, workload),
and two refusal reasons are added (`not_measured`, `workload_split`). Both
halves land in one change, because a desktop that knows only schema 1 hides
the whole provider detail of a schema-2 stream (R43).

- **In:** the shell's `provider-diagnostics` channel implementing SPEC-0012's
  `SequencedProviderEventSink`, so each pushed envelope carries the engine's
  sequence number as `first_seq`; the TypeScript mirror of the schema-2 types; reading schema 1 and 2;
  the two reason strings in `en`/`pt`; a per-scope refusal list on each
  provider card, replacing v0.11's single "Last refusal" note.
- **Out:** any change to the speed tables (R93, R94, R96, R97), the "In use"
  rule of R95, or the engine.

## 3. Requirements (EARS)

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R1 | The desktop shall load all translations from statically bundled, flat JSON catalogs named `en` and `pt`, using the key, message, plural-form, and placeholder contracts in §4.1 and without fetching catalogs at runtime. | unit `catalogs_have_identical_flat_keys_and_shapes`; inspection of bundled assets and network-free startup | Implemented (WP-7.1) |
| SPEC-0014-R2 | When rendering a v1 surface, native dialog, accessible name, notification, or window title, the desktop shall obtain every translatable string through the catalog and shall retain only the exemptions in §4.6; the migration shall cover every item in §4.7. | unit `literal_translation_references_exist`; source inspection against §4.7; manual `localized_surfaces_have_no_hardcoded_copy` | Implemented (WP-7.1) |
| SPEC-0014-R3 | When no valid locale override is stored, the desktop shall select the first supported language in the OS preference list, map regional variants to `en` or `pt` as in §5.1, and use English when no supported language can be resolved. | unit `os_locale_prefers_first_supported_language`, `os_locale_maps_regional_variants_to_base_catalogs`, `os_locale_falls_back_to_english`, `invalid_stored_locale_uses_os_locale` | Implemented (WP-7.1) |
| SPEC-0014-R4 | When the user selects System default, English, or Português, the desktop shall apply that locale preference immediately, update `<html lang>`, persist only the corresponding enum value locally, and survive unavailable storage without failing; System default shall resume OS resolution. | unit `locale_override_persists_and_applies_without_reload`, `storage_failure_uses_in_memory_preferences`; manual restart and `languagechange` checks | Implemented (WP-7.1) |
| SPEC-0014-R5 | If a Portuguese message, corresponding plural form, or translation is unavailable, then the desktop shall use the English message with the same parameters; if a key is absent from English, then it shall use `common.error.generic` rather than expose the key, and CI shall reject the invalid catalog before release. | unit `missing_pt_message_uses_english`, `missing_english_message_uses_generic_error_not_key`, `parity_checker_rejects_missing_english_key` | Implemented (WP-7.1) |
| SPEC-0014-R6 | When a message has a numeric `count`, the desktop shall select its plural form with `Intl.PluralRules` for the active formatting locale and interpolate all values as plain text, without plural suffix keys, string concatenation for grammar, or HTML evaluation. | unit `plural_categories_come_from_intl`, `plural_placeholders_match_across_catalogs`, `interpolation_does_not_evaluate_markup` | Implemented (WP-7.1) |
| SPEC-0014-R7 | When rendering a count, elapsed time, byte size, date, or time, the desktop shall use explicit `en` or `pt-BR` `Intl` formatting as in §4.2 and shall not call parameterless `toLocaleString`/`toLocaleDateString` or hardcode decimal/group separators. No score and no percentage of a result is rendered (ADR-0111, R139). | unit `numbers_use_active_locale`, `dates_use_active_locale_and_explicit_timezone`, `bytes_use_binary_units_and_locale_number`; inspection | Implemented (WP-7.1) |
| SPEC-0014-R8 | If an IPC operation rejects or an engine-supplied status, phase, progress message, health message, extraction detail, or error has no localization code, then the desktop shall show the corresponding localized operation/status fallback and shall not display the raw string as translated UI. | unit `ipc_failures_map_to_operation_messages`, `unknown_progress_phase_uses_localized_generic`; inspection of every `catch` and dynamic field in §4.6 | Implemented (WP-7.1) |
| SPEC-0014-R9 | When the `en` and `pt` catalogs differ in keys, message kinds, plural categories, or corresponding placeholders, or contain an empty message, the desktop CI shall fail `npm run i18n:check`; a missing key in either catalog shall always be a nonzero result. | unit `parity_checker_rejects_missing_extra_and_mismatched_keys`, `parity_checker_rejects_missing_english_key`, `parity_checker_rejects_empty_messages`; CI inspection | Implemented (WP-7.1) |
| SPEC-0014-R10 | The desktop shall define exactly two complete semantic token sets, `light` and `dark`, with identical keys and the roles in §4.4, and component CSS shall consume semantic variables rather than palette literals. | unit `token_sets_have_same_semantic_keys`; `npm run theme:check`; CSS inspection | Implemented (WP-7.2) |
| SPEC-0014-R11 | While the theme preference is `system`, the desktop shall use the resolved OS light/dark theme and shall update the effective theme when the OS theme changes; while an explicit override is active, it shall not change the effective theme in response to OS events. | unit `system_theme_changes_only_in_system_mode`, `os_theme_resolution_has_deterministic_fallback`; manual OS-switch check | Implemented (WP-7.2) |
| SPEC-0014-R12 | When the user selects System default, Light, or Dark, the desktop shall apply the theme immediately without reload, persist only `system`, `light`, or `dark` locally, treat an invalid stored value as `system`, and survive unavailable storage without failing. | unit `theme_override_persists_and_applies_without_reload`, `invalid_theme_falls_back_system`, `storage_failure_uses_in_memory_preferences`; manual restart check | Implemented (WP-7.2) |
| SPEC-0014-R13 | When the effective theme or locale changes, the Tauri shell shall synchronize the native theme, window and webview background, and localized window title as in §4.5; startup shall not show the fixed dark configuration or an incorrect-theme flash, and an initialization failure shall not leave the window hidden. The window shall be shown once the theme is applied, before the engine is ready; the application mounts when `await_engine_ready` resolves, and a failed open shows the localized startup failure instead of a blank or hidden window (R125). | unit `native_theme_receives_null_for_system_and_explicit_override`, `native_background_matches_effective_background_token`, `initialization_failure_still_shows_window`; manual native startup/titlebar check | Implemented (WP-7.2) |
| SPEC-0014-R14 | For every text/background pair used by either theme, the desktop shall meet WCAG 2.2 AA contrast: at least 4.5:1 for normal text and at least 3:1 for large text, including muted, placeholder, selected, marked, notice, error, hover, and focus text states. | unit `contrast_black_white_is_21`, `text_token_pairs_meet_aa_in_both_themes`, `alpha_tokens_are_composited_before_contrast`; manual computed-style spot check | Implemented (WP-7.2) |
| SPEC-0014-R15 | For visual information required to identify controls, control states, meaningful icons, and focus indicators, the desktop shall meet at least 3:1 contrast against adjacent colors and shall keep a visible focus indicator in both themes. | unit `nontext_token_pairs_meet_aa_in_both_themes`; manual `focus_and_control_states_meet_contrast_targets` | Implemented (WP-7.2) |
| SPEC-0014-R16 | The WP-7.1/WP-7.2 implementation shall not change engine APIs, ranked output, indexing behavior, model behavior, file access, or telemetry/network behavior, and shall add no production dependency unless §7 is revised before acceptance. | diff and `cargo tree`/npm dependency inspection; existing golden and hardware-free suites; no benchmark report required | Implemented (WP-7.1) |
| SPEC-0014-R17 | While a preview is open, the desktop shall show a vertical separator between the results and the preview that the user can drag with the pointer or move with the keyboard to change the preview width within the §5.5 bounds, shall persist the chosen width locally under `seeky.ui.previewWidth.v1`, and shall keep the preview close control visible at every width. | unit `preview_width_is_clamped_to_container`, `invalid_stored_preview_width_uses_default`, `keyboard_resize_steps_and_clamps`; manual drag, keyboard, restart, and narrow-window check | Implemented (WP-7.1) |

Status: `Open` → `Implemented` (code and its test merged; name WP-7.1 or WP-7.2)
→ `Verified` (any applicable acceptance gate passed). This draft defines no
benchmark-verified requirement.

### 3.1 Desktop experience v2 requirements (WP-7.3–WP-7.9, Draft)

Every row is `Open`; the WP that implements it is named. R18–R60 are the
implementable v2 rows; R61–R64 are blocked rows added in v0.4 that stay `Open`
after their work package until the missing engine surface exists (§4.8.1, §7.4).
R18–R64 are additive and do not renumber, supersede, or weaken R1–R17. A row that
consumes engine data names its source spec in §4.8; a row whose data arrives only
through the §4.8.1 transport addendum says so.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Progressive search UI (WP-7.3)** | | |
| SPEC-0014-R18 | The search view shall obtain results only through `start_search` and its `SearchUpdate` channel, cancellation only through `cancel_search`, and capability state only through `get_capabilities` and the `capabilities-changed` event; it shall call no other search command, shall not use the v1 `search_documents` command once the session path is active, and shall add no webview permission beyond the v1 §4.5 set. | inspection `search_view_uses_only_the_declared_commands`; inspection `no_new_capability_permission_is_added` | Implemented (WP-7.3) |
| SPEC-0014-R19 | When a `SearchUpdate` for the active session is applied, the desktop shall replace the rendered list with that update's complete ordered list, in the engine's order, keyed by the document (R136); it shall never sort, re-score, merge, or deduplicate by `score` or by any client-side rule, and a document present in both emissions shall keep one row identity. | unit `update_replaces_the_full_list`; unit `a_row_is_keyed_by_its_document`; unit `list_is_never_sorted_by_score` | Implemented (WP-7.3) |
| SPEC-0014-R20 | While an update is applied, the desktop shall keep the selected row, the keyboard focus, and the results scroll anchor on the same row when it is still present. R136 says which row is the same one, and what happens when it is gone: no other row becomes selected. | unit `selection_follows_the_same_hit_across_emissions`; unit `focus_survives_a_reorder`; unit `scroll_anchor_survives_items_inserted_above`; unit `removed_hit_leaves_no_row_selected_and_keeps_its_place` | Implemented (WP-7.3) |
| SPEC-0014-R21 | If an arriving update's `session_id` is not the active session, its `sequence` is not greater than the last applied sequence for that session, or a terminal outcome has already been recorded, then the desktop shall discard it without changing the list, the counters, the selection, or the focus. | unit `update_from_a_previous_session_is_discarded`; unit `non_increasing_sequence_is_discarded`; unit `update_after_a_terminal_outcome_is_discarded` | Implemented (WP-7.3) |
| SPEC-0014-R22 | When the user submits a new query while a session is active, the desktop shall start the new session and rely on the engine's interactive supersession to terminate the previous one (SPEC-0002-R33, R46), shall keep the previous list rendered until the new session produces its first update that either has hits or is final, and shall never show an empty flash or an error for a superseded or cancelled session. Escape shall cancel the active session through `cancel_search` and keep the last list. The kept list is marked as old (ADR-0111, R143). | unit `new_query_supersedes_the_previous_session`; unit `previous_list_stays_until_the_first_non_empty_update`; unit `escape_cancels_and_keeps_the_last_list`; unit `superseded_session_shows_no_error` | Implemented (WP-7.3) |
| SPEC-0014-R23 | Programmatic draft updates (`setDraft`) shall not start a session; live user edits (`inputDraft`) may schedule an adaptive intent-aware submission (immediate on paste/drop, EWMA cadence-scaled on typing, held back during IME composition or incomplete syntax, and two-tier `stop_after: "refined"` gated before upgrading to `Reranked` when settled); explicit Enter submits immediately; the desktop shall apply every emission of the active session exactly once in arrival order, and shall never coalesce, drop, or re-order emissions. Every change of the text shall cancel the searches that wait (ADR-0111, R147). Enter on a finished list shall start no session (ADR-0111, R145). From step S6.4 on, Enter starts no session either when the same search still runs (R148). | unit `typing_does_not_start_a_session`; unit `every_emission_is_applied_exactly_once`; unit `emissions_are_applied_in_arrival_order`; unit `adaptive_cadence_scales_with_typing_speed`; unit `paste_and_drop_submit_immediately_with_rerank`; unit `incomplete_syntax_holds_auto_submit`; unit `two_tier_live_search_gates_rerank_until_settle`; from S6.4: `enter_does_not_start_a_running_search_again` (R148) | Implemented (WP-7.3; amended v0.20) |
| SPEC-0014-R24 | While emissions arrive, the desktop shall label the current stage from the update's `stage` with a localized label and show the cumulative `took_ms` formatted per v1 §4.2; it shall claim completion only after `is_final`, and an unrecognized `stage` value shall render a localized generic stage, never the raw value. | unit `stage_label_follows_the_emission`; unit `completion_is_shown_only_after_the_final_flag`; unit `unknown_stage_uses_a_localized_generic` | Implemented (WP-7.3) |
| SPEC-0014-R25 | If a non-final emission has no hits, then the desktop shall keep the previous list and show a localized in-progress state; if the final emission has no hits, then it shall show the localized empty state; and where the empty result coincides with an unready semantic capability, it shall state that only filename and lexical matches were searched, once, from the capability state. The empty state shall leave as soon as the text changes (ADR-0111, R143). The line about the search by meaning is that of R144 (ADR-0111), above a list and above the empty state, and it comes from the update. | unit `empty_instant_keeps_the_previous_list`; unit `final_empty_emission_shows_the_empty_state`; unit `pending_semantic_capability_is_explained_once` | Implemented (WP-7.3) |
| SPEC-0014-R26 | If `start_search` returns `SearchBusy`, then the desktop shall start no session, keep the previous list, show a localized transient busy notice instead of a modal or a persistent error, and shall not retry automatically; the next explicit submit is the retry path. | unit `search_busy_keeps_the_previous_list`; unit `search_busy_is_a_transient_notice_not_a_modal`; unit `search_busy_is_not_retried_automatically` | Implemented (WP-7.3) |
| SPEC-0014-R27 | When a session terminates, `Completed`, `Cancelled`, and `Superseded` shall produce no error state; `Failed` shall keep the last rendered list, show a localized operation error with a retry action, and never display the typed `SessionError` text, a store error, or a path. A failed session shall leave search usable. | unit `cancelled_and_superseded_are_not_errors`; unit `failed_session_keeps_the_last_list_and_offers_retry`; unit `session_error_text_is_never_displayed` | Implemented (WP-7.3, PR #125) |
| SPEC-0014-R28 | The result list shall be a single tab stop with roving focus: ArrowUp/ArrowDown move one row and stop at the ends, Home/End select the first/last row, PageUp/PageDown move by the visible page, and Enter loads the selected hit's preview. A selected document that is gone leaves no row selected; the next arrow key starts from its place (R136). | unit `arrow_keys_move_selection_and_stop_at_the_ends`; unit `home_and_end_select_the_first_and_last_hit`; unit `page_up_and_page_down_move_by_the_visible_page`; unit `enter_loads_the_selected_hit_preview`†; unit `the_next_arrow_key_starts_from_the_place_of_a_lost_row` | Implemented (WP-7.3) |
| SPEC-0014-R29 | When an update is applied, the desktop shall not remount a row whose hit identity is unchanged, shall not move the results container's scroll offset while the selected hit survives, and shall not animate, transition, or re-order a row under the pointer or the keyboard focus. | unit `unchanged_rows_are_not_remounted`; unit `container_scroll_offset_is_stable_on_reorder`; unit `no_transition_animates_a_reordered_row` | Implemented (WP-7.3) |
| SPEC-0014-R30 | The desktop shall persist no query, result, title, path, snippet, filter, or selection, shall write none of them to the console, a log, an error notice, or a developer diagnostic, and shall keep its only stored values at the v1 §4.2 preference keys. | unit `only_documented_preferences_are_persisted`; unit `query_and_paths_are_not_logged`; unit `notices_and_errors_contain_no_document_identifiers` | Implemented (WP-7.3) |
| | **Folders, coverage, indexing status, provisioning (WP-7.4)** | | |
| SPEC-0014-R31 | The Folders view shall render every root from `list_roots`/`get_status` with its path, document count, and watch state, and shall change watch state only through `set_root_watching`, showing the engine's returned value rather than an optimistically toggled one. (v0.36) The view shall show the folders as soon as `list_roots` answers, without waiting for the status or coverage reads, and shall say that the folders are loading until then; it shall state that there are no folders only after the engine has reported an empty list. | unit `root_rows_render_from_engine_data`; unit `root_watch_toggle_calls_set_root_watching`; unit `watch_state_comes_from_the_engine_reply`; unit `roots_are_published_before_slow_status`; unit `unloaded_folders_are_not_empty` | Implemented (v0.36) |
| SPEC-0014-R32 | Where the shell reports per-root coverage, the desktop shall display the exact `passages_embedded`/`passages_total` counts and the `coverage` ratio formatted for the active locale, shall render a missing generation (`coverage = 0.0`, `Unavailable`) as a localized "semantic not ready" state rather than an error, and shall render an empty root (`total = 0`, `coverage = 1.0`) as complete when the root holds indexed documents, and as a localized "no documents indexed yet" state, with no percentage, bar, or counts, when it holds none (v0.13, field bug F3); the percentage shall be displayed whenever the ratio is measurable, including `1.0` (v0.15, D-0217); while `counting` is set (v0.38, SPEC-0013-R19) it shall show a localized "counting" state with no percentage, bar, or counts, and never a complete, empty, or not-ready one; it shall never estimate, animate, or round a coverage value in the user's favour. | unit `coverage_uses_exact_counts`; unit `coverage_without_a_generation_is_not_an_error`; unit `empty_root_coverage_is_complete`; unit `coverage_is_never_estimated`; unit `unindexed_root_is_not_reported_complete`; unit `complete_coverage_keeps_the_percentage_visible`; unit `counting_coverage_shows_no_number`; unit `status_is_polled_often_while_counting` | Open |
| SPEC-0014-R33 | While filename and lexical capabilities are ready, the desktop shall keep search enabled, shall not block the app on provisioning or show a blocking download wall, and shall state which capabilities are active from `get_capabilities` and `capabilities-changed`; a capability transition shall update that statement without a restart or a reload of the views. | unit `search_is_available_while_semantic_is_not_ready`; unit `no_blocking_provisioning_wall`; unit `capability_change_updates_the_status_line`; manual `search_stays_usable_while_indexing_and_downloading` | Open |
| SPEC-0014-R34 | When provisioning events arrive, the desktop shall render per-asset progress from `received`/`total` with v1 §4.2 byte formatting, shall show a resumed download as continuing from its recorded offset rather than restarting at zero, shall show verified and installed transitions, and on failure shall show a localized reason keyed by the typed error — never a raw error string or a path; the repair action itself is R61. | unit `download_progress_uses_received_and_total`; unit `resumed_download_continues_at_the_recorded_offset`; unit `provision_failure_shows_a_localized_reason` | Open |
| SPEC-0014-R35 | The indexing surface shall show lane pending/in-flight/failed counts, throughput, and the reconcile state from `get_index_status`, shall show a lane's time-remaining estimate only when the engine reports `eta_s` (SPEC-0007-R44) — worded as a coarse duration rounded up and stated as holding at the current speed, and never computed, smoothed, or kept from an earlier snapshot by the UI — and shall offer Pause/Resume and the temporary Full speed toggle of ADR-0025 item 4: Pause and Resume shall call `set_index_mode` and show the engine's returned `GovernorStatus`; Full speed shall be one toggle that is pressed while the engine reports `full_speed` and, pressed again in that mode, shall call `set_index_mode` with `default` and show the engine's returned `GovernorStatus`, so the user returns to the default speed without waiting for the backlog to drain or unplugging the charger (SPEC-0007-R4), and the control shall never be disabled while it is pressed; Full speed shall be shown as active only while the engine reports the `full_speed` mode, shall revert when a `ModeChanged` reports another mode, shall be stored nowhere, and shall state the battery condition while it runs on battery. The indexing and health surfaces shall omit the one-shot Cancel indexing action. | unit `lane_status_renders_pending_and_throughput`; unit `pause_and_resume_call_set_index_mode`; unit `mode_control_shows_the_engine_reply`; unit `full_speed_toggle_requests_default_when_active`; unit `full_speed_toggle_stays_enabled_while_active`; unit `full_speed_is_shown_only_while_the_engine_reports_it`; unit `mode_change_event_reverts_the_control`; unit `full_speed_is_never_persisted`; unit `full_speed_on_battery_is_stated`; unit `indexing_controls_offer_pause_and_resume_without_cancel`; unit `lane_eta_is_shown_only_when_the_engine_reports_it`; unit `lane_eta_is_never_computed_by_the_ui`; unit `lane_eta_rounds_up_and_never_counts_seconds`; unit `lane_eta_text_states_the_current_speed_in_both_locales` | Open |
| SPEC-0014-R36 | The health surface shall show counts (pending, skipped, errors, last indexed, extraction issues) from typed engine data and localized state keys, and a last-indexed/activity state that reflects a v2 reindex without a restart (v0.15, D-0217), and shall not echo `last_message`, `last_error`, `details[]`, or an `IndexProgress.message` as translated copy, consistent with v1 R8; the active text channel's per-reason `files_skipped`/`skipped_reasons` and partial-indexing breakdown shall be rendered only in Settings › Diagnostics › Index. The health card shall offer a direct action to open that section and continue to show its neutral counts. (v0.30, ADR-0092) The health payload carries a bounded list of typed `issues` (domain `watcher` or `indexing`, kind, root, occurrences, first and last seen, next retry) instead of raw strings. The Folders card shall render a watcher issue with watcher copy ("Live updates are unavailable", "Live updates may be incomplete", or the watch-limit variant) and a Retry action that calls `set_root_watching(id, true)`, and shall never describe it as the last indexing run; an indexing issue keeps indexing copy. The status bar shall say "Live updates limited" or "Live updates off" for a watcher issue and "Indexing needs attention" for an indexing issue. Settings › Diagnostics › Index lists the typed issues. The extraction-issue count comes from the active text channel's coverage (`files_truncated + files_skipped`), and shall be left out while that coverage is `counting` (v0.38). | unit `health_renders_counts_not_raw_messages`; unit `extraction_issue_count_is_localized`; unit `raw_progress_message_is_not_shown_as_copy`; unit `skipped_reasons_are_counted_and_carry_localized_keys`; unit `health_reasons_are_localized_in_diagnostics`; unit `folders_index_health_links_to_diagnostic_details`; unit `health_panel_hides_reason_breakdown`; engine `reindex_updates_health_without_a_restart`; unit `folders_health_watcher_issue_uses_watcher_copy`; unit `folders_health_index_issue_uses_index_copy`; unit `degraded_health_state_is_neutral_and_distinct_from_index_issue`; unit `health_issue_body_names_the_recovery_action`; unit `health_issue_clears_after_recovery`; unit `raw_engine_error_is_not_rendered`; unit `diagnostics_lists_typed_issues`; unit `status_bar_distinguishes_watcher_and_index_issues`; unit `retry_action_restarts_watching`; unit `health_issue_keys_exist_in_en_and_pt`; unit `extraction_issue_count_uses_coverage_not_details`; unit `extraction_issues_are_left_out_while_counting` | Implemented (v0.30, ADR-0092 Proposed, plan `2026-12-09-watcher-safety-and-health-issues`) |
| | **Search entry and filters (WP-7.5)** | | |
| SPEC-0014-R37 | The filter entry shall express extension (multi-select), modified date range, folder (root plus relative prefix), and size (min/max in binary units) as chips that map one-to-one onto the `MetadataFilter` fields of SPEC-0002 §9.4.3, and the desktop shall perform no filtering of its own: every predicate is sent to the engine and the rendered list is the engine's. The chips show what is applied (ADR-0111, R142). The filters that are typed in the text have chips too (R141). | unit `filter_chips_map_to_metadata_filter_fields`; unit `no_client_side_result_filtering`; unit `extension_values_are_normalized` | Implemented (WP-7.5) |
| SPEC-0014-R38 | The desktop shall refuse an invalid value of the filter draft locally — a modified-after bound not earlier than the modified-before bound, a minimum size above the maximum, an extension outside the §9.4.3 grammar, or a folder prefix that is not POSIX with a trailing slash — with an inline localized message; bounds shall be converted to UTC nanoseconds in one pure module. An invalid value keeps only its own predicate out of the search, a draft without a predicate is sent as no filter, and a day is a day of the computer's time zone (ADR-0111, R142). | unit `invalid_date_range_is_rejected_before_the_call`; unit `empty_filter_is_not_sent`; unit `size_bounds_are_ordered`; unit `folder_prefix_is_posix_with_a_trailing_slash` | Implemented (WP-7.5) |
| SPEC-0014-R39 | Filters shall be applied only on the session path (`start_search`), and the desktop shall never call the v1.1 blocking `search_with`; if the engine reports a filter that cannot be served because the index lacks the metadata (`MetadataUnavailable`), then the desktop shall show a localized explanation, keep the previous list, and offer removing that specific predicate. | unit `filters_are_sent_on_the_session_command`; unit `search_with_is_never_used_by_the_desktop`; unit `metadata_unavailable_filter_is_explained_and_removable` | Implemented (WP-7.5) |
| SPEC-0014-R40 | While filters are active, the desktop shall show one removable chip per predicate plus a clear-all action, and shall state the applied filter mode and the `examined`/`matched`/`returned` counts from the emission's `FilterReport` with localized, grouped numbers; when `possibly_incomplete` is true it shall show a localized hint that lower-ranked matches may be missing. | unit `active_chips_are_visible_and_removable`; unit `filter_report_counts_are_localized`; unit `possibly_incomplete_shows_a_hint` | Implemented (WP-7.5) |
| SPEC-0014-R41 | Every filter control and chip removal shall be reachable and operable by keyboard with a visible focus indicator, a validation message shall be announced to assistive technology and associated with its input, and the filter draft shall not survive leaving the view or restarting the app. | unit `chip_remove_is_keyboard_reachable`; unit `filter_errors_are_announced_and_linked`; unit `filters_are_not_persisted` | Implemented (WP-7.5) |
| | **Settings, diagnostics, notices, packs (WP-7.6)** | | |
| SPEC-0014-R42 | General shall present the language and theme controls, and Performance the provider controls (R112). The default Settings page shall show no model internals, paths, or decorative metrics. In Diagnostics, a path shall be truncated before explicit reveal, shall reset when leaving its disclosure, and shall never be logged or transmitted. The Engine and paths disclosure shall read `EngineConfigSnapshot` through `config_snapshot` only on expansion. | unit `advanced_diagnostics_are_behind_a_disclosure`; unit `default_settings_view_shows_no_model_internals`; unit `config_snapshot_is_read_through_the_command`; unit `diagnostic_paths_are_truncated_by_default` | Implemented (WP-7.6) |
| SPEC-0014-R43 | The diagnostics surface shall take its initial state from `get_provider_diagnostics` and then follow the `provider-diagnostics` channel, and shall render each provider's state, driver, measured workload metric, and energy sample or an explicit "unavailable" from `ProviderDiagnostics`, shall localize every `ProviderRefusal` and `ProviderState` value, and shall show the provider actually chosen per workload; changing the policy shall take effect for new sessions without a restart, and an unavailable energy counter shall never be shown as an estimate. | unit `provider_state_and_refusals_are_localized`; unit `diagnostics_start_from_the_command_and_follow_the_channel`; unit `measurement_shows_p95_and_throughput_per_workload`; unit `unavailable_energy_is_stated_not_estimated`; unit `policy_change_does_not_need_a_restart` | Implemented (WP-7.6) |
| SPEC-0014-R44 | Where the engine reports the GPU quality-tier offer, the desktop shall show at most one offer per session, dismissible in the UI, and shall never download, install, or reindex anything on detection alone; persisting the dismissal and accepting the tier are R62. The offer shall show on General, where a control opens Performance, and on Performance, which holds the control that it names; it shall not show once the pack is installed. | unit `gpu_tier_offer_is_shown_once_per_session`; unit `gpu_tier_never_downloads_without_confirmation`; unit `the_gpu_offer_shows_on_general_and_performance`; unit `the_gpu_offer_goes_away_once_the_pack_is_installed` | Implemented (WP-7.6) |
| SPEC-0014-R45 | The Third-party notices disclosure in About shall render the deterministic third-party notices document (SPEC-0013-R26) as selectable plain text covering every installed asset and compiled-in dependency, localizing only its surrounding labels and headings and never the licence names, SPDX identifiers, or upstream project names, and shall add no path, timestamp, host name, or account identifier of its own. | unit `notices_view_renders_the_deterministic_document`; unit `notices_view_adds_no_paths_or_timestamps`; unit `notices_identifiers_are_not_translated` | Implemented (About and existing notices projection) |
| SPEC-0014-R46 | Optional packs (the CPU OCR pack today, the visual pack when it exists) shall be shown as optional and off by default, with their download size and licence before any installation, and no pack, runtime, or model shall be planned or downloaded without an explicit user action, except the pack that replaces an OCR pack in use (v0.57, SPEC-0013-R50), whose size and licence need not be shown first; an entry for a pack that does not exist in the installed build shall not be rendered; the install action itself is R64. Optional packs (R112) shall say when the engine names no pack, and shall show a localized error when the packs cannot be read. | unit `optional_packs_are_off_by_default`; unit `pack_entry_shows_size_and_licence`; unit `visual_pack_entry_is_absent_without_the_pack`; unit `the_packs_page_says_when_there_is_no_pack` | Open |
| SPEC-0014-R47 | The privacy statement in About shall be a localized, static description of P3: content and indexes stay local, there is no account, telemetry, analytics, or crash upload, and the only network use is downloading public signed assets; it shall have no consent switch, no analytics toggle, and no interactive opt-in. | unit `privacy_statement_is_localized_and_static`; unit `no_telemetry_or_analytics_control_exists` | Implemented (WP-7.6) |
| SPEC-0014-R48 | The Settings surface shall consume the same status view models as the other views instead of recomputing counts, and shall render engine-supplied technical identifiers (provider, device, model, shape, version) as identifiers, never as translatable copy, consistent with v1 §4.6. | unit `settings_status_uses_the_shared_view_model`; unit `technical_identifiers_are_not_translated` | Implemented (WP-7.6) |
| | **Preview, highlights, locators (WP-7.7)** | | |
| SPEC-0014-R49 | The preview shall render the hit's snippet text as plain text split into segments by `HitSnippet.highlights` byte ranges, distinguishing `Exact` from `Folded` only by a style token and an accessible label, and shall never inject HTML, Markdown, or markup; leading/trailing truncation shall be shown as a locale-appropriate marker driven by the flags, never by text the engine added. | unit `highlights_render_as_text_segments`; unit `no_markup_is_injected_by_the_preview`; unit `truncation_markers_follow_the_flags` | Implemented (WP-7.7) |
| SPEC-0014-R50 | The desktop shall align `HitSnippet` to its hit by `hit_index` into the same update's `response.hits` and keep that alignment across emissions by the identity of the row, which is the document (R136); it shall ignore a highlight range that is empty, inverted, or outside the snippet text (dropping the highlight, keeping the text), and shall never re-slice, re-flow, collapse, or normalize the snippet string. | unit `snippets_align_by_hit_index`; unit `invalid_ranges_drop_the_highlight_not_the_text`; unit `snippet_text_is_never_reflowed` | Implemented (WP-7.7) |
| SPEC-0014-R51 | The preview shall render the hit's locator as a localized label for its kind (page, slide, sheet cell, line, region), shall never derive or shift a locator from character or byte offsets, and shall offer an "open at locator" action only where the shell has a tested mechanism for that format. | unit `locator_labels_are_localized_per_kind`; unit `locator_is_never_derived_from_offsets`; unit `open_at_locator_is_offered_only_where_supported` | Implemented (WP-7.7) |
| SPEC-0014-R52 | The preview's primary action shall call `open_document` and its secondary action shall call `reveal_document`; both shall take only the document id, never a path, and the desktop shall add no opener, shell, or filesystem capability, so source files and every type outside the SPEC-0002 §5.4 allowlist are revealed rather than executed (ADR-0024 decision 4). | unit `open_and_reveal_take_only_a_document_id`; shell unit `reveal_document_reveals_an_allowlisted_file_without_opening_it`; inspection `no_opener_or_fs_permission_is_added` | Implemented (WP-7.7; shell unit landed as `reveal_document_reveals_an_allowlisted_file_without_opening_it`) |
| | **IPC and command testing seam (WP-7.8)** | | |
| SPEC-0014-R53 | The desktop shall have exactly one typed IPC module, `src/api/desktop.ts`, which owns every `invoke` call and every event subscription, exposes one function or subscription per §4.8 command and channel, and is constructed over an injectable transport so a test can substitute a fake; no component, hook, or view module shall import a Tauri API or call `invoke` or `listen` directly. | unit `components_do_not_call_invoke_or_listen`; unit `api_surface_matches_the_command_inventory`; unit `fake_transport_satisfies_the_api_interface` | Implemented (WP-7.8; the WP-7.4/WP-7.6 projection commands join this module with their views) |
| SPEC-0014-R54 | Components shall render view models and dispatch intents only: session handling, emission application, selection, filtering, formatting, byte-range segmentation, locator labelling, and status derivation shall live in the pure modules of §4.9, which shall be testable without a React renderer or a Tauri runtime. | unit `pure_modules_own_computation`; unit `components_render_view_models_only`; inspection `no_formatting_or_filtering_in_components` | Implemented (WP-7.8) |
| SPEC-0014-R55 | Each view shall have component tests over a fake transport that cover the states of §5.6–§5.11 — every emission, empty, searching, busy, failed, provisioning, coverage, governor, settings/diagnostics, and preview — in both `en` and `pt`, including the keyboard paths of R28 and R41. | unit `search_view_renders_each_emission_from_a_fake_transport`; unit `folders_view_renders_coverage_and_governor_states`; unit `settings_view_renders_provider_diagnostics`; unit `preview_renders_highlights_from_a_fake_transport`; unit `component_states_render_in_both_locales` | Open (WP-7.8 search and preview tests merged; folders/settings wait on the WP-7.4/WP-7.6 views) |
| SPEC-0014-R56 | Where a display-capable runner is available, the frontend suite shall include an end-to-end smoke test that launches the built app against `apps/desktop/demo`, searches, opens the preview, and switches theme and locale; the job shall be additive and dormant until the maintainer enables it as a check, and it shall never be required for a hardware-free pull request to pass. | e2e script `apps/desktop/tests/e2e/smoke.mjs` (`npm run test:e2e`; dormant job, runbook entry) | Implemented (WP-7.8; dormant, no CI wiring) |
| | **Security, accessibility, polish (WP-7.9)** | | |
| SPEC-0014-R57 | The built app shall ship a strict Content Security Policy instead of `csp: null`: no `unsafe-eval`, no remote `script`/`style`/`font`/`img`/`connect` origin, no `http:` or `https:` script source, and a documented, minimal exception list for the local dev server only; a build whose `csp` is null or remote-permissive shall fail the check. | inspection `csp_is_not_null_and_allows_no_remote_origin`; unit `csp_allows_no_unsafe_eval_or_inline_script`; manual `csp_blocks_a_remote_request_and_eval` | Implemented (WP-7.9) |
| SPEC-0014-R58 | The UI shall meet a WCAG 2.2 AA baseline: landmarks and one heading order, listbox/option semantics for results and list semantics for filter chips, a polite live region for the stage and result count that does not announce every emission more than once per settle window, a visible focus indicator in both themes, focus trapped in dialogs and restored on close, no keyboard trap, and `prefers-reduced-motion` disabling reordering and other transitions. | unit `results_announce_stage_and_count_politely`; unit `focus_is_visible_in_both_themes`; unit `dialog_focus_is_trapped_and_restored`; unit `reduced_motion_disables_transitions`; unit `landmarks_and_heading_order` | Implemented (WP-7.9) |
| SPEC-0014-R59 | Every v2 action shall be reachable and operable by keyboard, and every error state shall be recoverable in place: a visible localized message, one next action (retry, remove the predicate, repair, open settings), and focus returned to the control that caused the error or to its nearest surviving equivalent. | unit `every_v2_action_is_keyboard_reachable`; unit `error_focus_returns_to_the_originating_control`; unit `every_error_state_offers_a_next_action` | Implemented (WP-7.9) |
| SPEC-0014-R60 | Every new v2 string shall exist in `en` and `pt` under the v1 §4.1 grammar, with the two new first segments of §4.10, and shall pass `npm run i18n:check`; no new palette literal shall appear outside `tokens.ts`, and every new semantic pair shall be enumerated in `theme:check` and meet the v1 R14/R15 targets in both themes. | unit `new_catalogs_pass_parity_and_key_grammar`; unit `no_new_palette_literals_outside_tokens`; unit `new_token_pairs_meet_aa`; `npm run i18n:check`, `npm run theme:check` | Implemented (WP-7.9) |
| | **Blocked v2 rows (added in v0.4; each names its missing surface)** | | |
| SPEC-0014-R61 | WP-7.4. When a provisioning failure is shown, the desktop shall offer a repair action that asks the engine to repair the affected asset and shall report the per-asset outcome, without re-downloading a valid asset and without interrupting search. | unit `repair_action_requests_a_repair_and_reports_the_outcome`; integration `search_stays_available_during_repair` (SPEC-0013-R12) | Open (blocked: no engine or shell transport for `Provisioner::repair`, §7.4 Q4) |
| SPEC-0014-R62 | WP-7.6. When the user dismisses the GPU quality-tier offer, the desktop shall persist the dismissal so the offer is not raised again until the user resets it, and when the user accepts the tier after seeing its download size and reindex cost, the desktop shall install it only after that explicit confirmation. | unit `gpu_tier_dismissal_persists_through_the_engine`; unit `gpu_tier_confirmation_shows_size_and_reindex_cost`; unit `gpu_tier_accept_requires_explicit_confirmation` | Open (blocked: no provider-offer setter and no pack-install transport; the tier is post-1.0 per ADR-0025 item 8, §7.4 Q4) |
| SPEC-0014-R63 | WP-7.6. Settings shall offer an "Index source code" control that is off by default, shows the engine's current value, and turning it on indexes source files in the existing roots while turning it off removes their entries, with the engine performing the work and the desktop adding no file logic. | unit `code_indexing_control_defaults_off`; unit `code_indexing_control_shows_the_engine_value`; unit `code_indexing_toggle_calls_the_engine` | Open (blocked: no engine accessor, and SPEC-0008-R6 is still `Open`, §7.4 Q3) |
| SPEC-0014-R64 | WP-7.6. When the user confirms installing an optional pack, the desktop shall request the engine's plan first, show the exact remaining bytes and the licence, and start the download only after a second explicit confirmation, with removal offered for an installed pack. | unit `pack_install_requests_a_plan_before_downloading`; unit `pack_install_shows_remaining_bytes_and_licence`; unit `pack_removal_is_offered_for_an_installed_pack` | Open (blocked: no engine or shell transport for `Provisioner::plan`/`apply`/`remove_bundle`, §7.4 Q4) |
| SPEC-0014-R99 | ADR-0078. Settings shall offer an "Index text in images (OCR)" control (`get_image_ocr` / `set_image_ocr`) that is off by default, shows the engine's current value, and delegates toggling to the engine without desktop file logic. (v0.37) Turning it off removes the entries of the image files, so the desktop shall say so and ask for confirmation first, as it does for source code; the PDF OCR switch removes nothing and shall not ask. | unit `image_ocr_setting_defaults_off_and_persists_toggle`; unit `settings_renders_image_ocr_toggle_in_en_and_pt`; unit `turning_image_ocr_off_asks_before_it_removes_the_entries`; unit `turning_pdf_ocr_off_does_not_ask` | Implemented (ADR-0078) |

Status legend: `Open` means the requirement is specified and waits for its work
package. `Open (blocked: …)` means the requirement also waits for a surface that
does not exist yet, and it stays `Open` even after its work package lands; the
parenthetical names the missing surface and the §7.4 question that tracks it.
`Open` rows never mean "implemented"; v2 is a Draft and no row is `Implemented`
or `Verified`.

Status: `Open` → `Implemented (WP-7.x)` when its named tests are merged, →
`Verified` only through §6.4's UX acceptance for its work package. v2 defines no
benchmark-verified requirement (§6.2).

### 3.2 Opt-in WebGPU acceleration pack requirements (WP-7.12, v0.7)

R65–R71 were the v0.5 CUDA requirements. They are **Superseded by
[ADR-0053](../adr/0053-webgpu-replaces-cuda.md)** and were never implemented;
the IDs are never reused. R80–R86 are the WebGPU requirements. They are
additive and do not renumber or weaken R1–R64. Every requirement is implemented
in `apps/desktop` over `src/api/desktop.ts` with component tests over a fake
transport (§4.14, §6.1).

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R65 | (Superseded) Settings renders a CUDA pack row only on Windows/Linux x64 with an NVIDIA GPU, with NVIDIA terms acceptance before install. | — | Superseded (ADR-0053) |
| SPEC-0014-R66 | (Superseded) Acceptance, install/remove, progress, and restart notices for the CUDA pack. | — | Superseded (ADR-0053) |
| SPEC-0014-R67 | (Superseded) `CUDA` appears in the provider override only when the pack is installed. | — | Superseded (ADR-0053) |
| SPEC-0014-R68 | (Superseded) The background-indexing GPU switch for the CUDA pack. | — | Superseded (ADR-0053) |
| SPEC-0014-R69 | (Superseded) The one-time CUDA offer banner and dismissal. | — | Superseded (ADR-0053) |
| SPEC-0014-R70 | (Superseded) Localized CUDA refusals and pack errors. | — | Superseded (ADR-0053) |
| SPEC-0014-R71 | (Superseded) Retirement of the PoC CUDA strings and replacement with the CUDA pack catalog. | — | Superseded (ADR-0053) |
| SPEC-0014-R80 | Settings shall render a "GPU acceleration (WebGPU)" optional pack row **only** on Windows x64, Linux x64, and macOS arm64 when the engine's hardware profile reports a supported GPU; on another platform/architecture or without a GPU, the row shall not be rendered. Before installation, the row shall show the exact formatted download and installed size (v1 §4.2), the SPDX `MIT` licence, and a plain localized statement that search results do not change (same models, no reindex); there is no vendor terms checkbox or acceptance step. The Install button starts the action of R81. | component `webgpu_pack_row_shown_only_on_supported_platform_with_gpu`†; component `webgpu_pack_row_shows_size_mit_and_no_result_change`†; component `webgpu_pack_row_has_no_vendor_terms_gate`† | Implemented (WP-7.12) |
| SPEC-0014-R81 | When the user confirms installation, the desktop shall call the engine pack API (`install_webgpu_pack`) and render live download progress (`received`/`total`) and verification/install state without blocking search. The progress shall show beside the control that started the installation, on Performance as on Optional packs; Performance shall show neither the progress nor the error of another pack. An install control that waits for the work of another pack shall say so. Once installed, the pack shall be usable without a restart (SPEC-0012-R39 v0.8): the desktop shall show no restart notice, shall re-read the shared status so the `WebGPU` policy follows `available_backends`, and shall offer a Remove action (`remove_webgpu_pack`) that removes the pack and displays a localized "Restart Seeky to return to CPU" notice (never claiming a reindex is needed). | component `webgpu_pack_install_shows_progress`†; component `webgpu_pack_installed_is_usable_without_restart_and_offers_remove`†; component `webgpu_pack_remove_calls_engine_and_shows_restart_notice`†; unit `performance_shows_the_download_that_its_card_starts` | Implemented (WP-7.12) |
| SPEC-0014-R82 | When the WebGPU pack is installed and a supported GPU is present, the Settings provider policy selector shall include `WebGPU` (`Explicit(WebGpu)`) alongside `Auto` and `CPU`, and switching between them shall apply to new sessions without a restart notice (SPEC-0012-R12, R43). When the pack is not installed or no supported GPU is present, `WebGPU` shall not be offered as a selectable override. After the user chooses `WebGPU`, the notice shall say where indexing and where searches run, from the routing of SPEC-0012-R62, because each may have its own provider (SPEC-0012-R69). It shall not name the CPU alone while indexing uses the GPU, shall say so when the CPU does all of it, and shall only confirm the choice when the routing is not known. | component `provider_override_includes_webgpu_only_when_pack_installed`†; component `provider_override_switches_without_restart_notice`†; unit `webgpu_notice_says_where_each_task_runs`; unit `choosing_webgpu_never_answers_that_the_cpu_is_ready` | Implemented (WP-7.12) |
| SPEC-0014-R83 | While the WebGPU pack is installed, Performance shall show the "Use the GPU for background indexing" switch (`providers.use_gpu_for_background_indexing`, off unless the user turned it on, ADR-0125 decision 4), reading its value from the engine and persisting updates through `set_use_gpu_for_background_indexing`, accompanied by a localized note that says what happens while it is off (background indexing uses the CPU; the GPU serves searches and Full speed) and that, when it is on, background indexing uses the GPU on AC power only. When the pack is not installed, the switch shall not be shown. | component `background_indexing_gpu_switch_defaults_off_when_installed`†; component `background_indexing_gpu_switch_calls_engine_and_explains_the_rule`†; unit `background_indexing_gpu_switch_is_on_performance` | Implemented (v0.56, plan 2026-12-27 S3.3, S3.6) |
| SPEC-0014-R84 | When the engine emits `ProviderEvent::GpuTierOffered` for `ProviderKind::WebGpu` (SPEC-0012-R10), the desktop shall show at most one dismissible offer banner stating that optional GPU acceleration is available and offering a link to Settings; dismissing it shall persist the dismissal through `dismiss_webgpu_pack_offer` so it does not reappear, and hardware detection alone shall never trigger a download or install. | component `webgpu_pack_offer_shown_once_and_dismissal_persists`†; component `webgpu_pack_offer_never_starts_download_directly`† | Implemented (WP-7.12) |
| SPEC-0014-R85 | Every WebGPU-relevant `ProviderRefusal` (`NotPresent`, `DriverUnsupported`, `NotProvisioned`, `ParityFailed`, `PowerPolicy`, `BudgetExceeded`, `NotFasterThanCpu`, `LoadFailed`, `LicenceRefused`) and pack provisioning error (`WebGpuPackUnavailable`, `WebGpuPackIncomplete`, `InsufficientSpace`, `ChecksumMismatch`, `Offline`) shall render a localized `en`/`pt` message naming the condition and an actionable next step (such as installing the Vulkan loader on Linux or updating the GPU driver), never exposing raw error strings, filesystem paths, or a retired CUDA variant. | unit `webgpu_refusals_and_pack_errors_have_localized_en_pt_keys`; component `driver_unsupported_refusal_shows_localized_guidance`† | Implemented (WP-7.12) |
| SPEC-0014-R86 | WP-7.12 shall retire the PoC `settings.backend.cuda.detail`, `settings.backend.cuda.description`, and "FP16 Gety export" copy in `settings.backendNotes.body` (and remove `"cuda_frozen"` from the diagnostics enum/catalog), replacing them with the model-neutral WebGPU pack strings of §4.16 in both `en.json` and `pt.json`, passing `npm run i18n:check` and `npm run theme:check`, with no "AI" badges or decorative metrics (ADR-0012). | unit `poc_cuda_and_fp16_gety_strings_are_retired`; `npm run i18n:check`; `npm run theme:check` | Implemented (WP-7.12) |

### 3.3 Local search history requirements (WP-7.10, Accepted v0.6)

R72–R79 are additive for [ADR-0045](../adr/0045-local-search-history.md).
They do not change R1–R71. Component tests use the WP-7.8 fake transport
(§4.14). A `†` row needs a document or a key event. Pure commit decisions are
unit tests of `historyCommit.ts` and do not sleep.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R72 | The Search view shall offer a History disclosure that lists entries from `list_search_history` in the engine's order, one row per entry, showing the query as plain text and the local date and time through the existing `dateTime` helper (v1 §4.2, epoch seconds truncated toward zero from `recorded_at_ms`, the user's time zone). The list shall be plain: no chart, no visible count or badge, no dashboard, no grouping of repeated queries, and no suggestion or autocomplete drawn from history. Typing in the query field shall not call `list_search_history`. The disclosure shall start collapsed, and that open/closed state shall not be persisted. Both themes shall render the query and the time. | component `history_list_renders_query_and_local_time`†; component `history_list_keeps_engine_order`†; component `history_rows_are_not_grouped`†; component `history_view_has_no_chart_count_or_suggestion`†; unit `typing_does_not_request_history_suggestions`; component `history_list_renders_in_both_themes`† | Implemented (WP-7.10) |
| SPEC-0014-R73 | History shall be reachable and operable by keyboard alone, in both themes, with a visible focus indicator and no keyboard trap. The disclosure is a tab stop. The list is one tab stop with roving focus: ArrowUp/ArrowDown move one row and stop at the ends, Home/End move to the first/last row, PageUp/PageDown move by the visible page. Enter on a row activates it (R74). Delete removes that row (R77). Escape closes the history list first and returns focus to the disclosure; only when the list is closed does Escape keep the R22 search-cancel behavior. A confirmation dialog traps focus and restores it to the control that opened it. History queries shall not be written into the search status live region. | component `history_disclosure_is_a_keyboard_tab_stop`†; component `history_arrows_home_end_and_page_move`†; component `history_escape_closes_the_list_before_cancelling_search`†; component `history_dialog_focus_is_trapped_and_restored`†; component `history_queries_are_not_announced_on_the_search_status`† | Implemented (WP-7.10) |
| SPEC-0014-R74 | When the user activates a history entry, the desktop shall put that entry's query into the query field and its filters into the filter draft, then start a search through `start_search` with that query and those filters, and shall not filter, sort, or score the rendered list itself. It shall not call `search_with`. A folder predicate shall be sent as stored. If the engine then rejects the restored filter, the existing filter error path applies and the history row stays. Activating an entry is a new committed search (R75) and calls `record_search` so the engine refreshes its timestamp and promotes it to the top of the deduplicated history (SPEC-0002 R53, ADR-0080). | component `selecting_history_restores_query_and_filters_and_calls_start_search`†; unit `selecting_history_does_not_filter_results_locally`; unit `selecting_history_records_a_new_entry` | Implemented (WP-7.10) |
| SPEC-0014-R75 | The desktop shall call `record_search` only for a committed search, and never for an empty or whitespace-only query. R147 says which actions commit a search; time records nothing (ADR-0111). A commit by Enter, the Search button, Retry, or a history entry is recorded when `start_search` is admitted. An action on a result records the search that made it, if it is not recorded yet. A search that started by itself, or because filters or a setting changed, is recorded by such an action and not at admission. A rejected or busy `start_search` is not recorded. `record_search` shall not be awaited before the result list is updated, and a record failure shall not fail the session or show the query. While the enabled flag is unknown or false, the desktop shall not record. While the turn-off dialog is open, the desktop shall not record even though the engine flag is still enabled; cancelling that dialog shall resume recording and shall not delete entries (R76). | unit `enter_records_once_on_admission`; unit `search_button_records_once_on_admission`; unit `retry_records_on_admission`; unit `whitespace_submit_records_nothing`; unit `typing_without_submit_records_nothing`; unit `filter_apply_records_only_on_an_action`; unit `open_or_reveal_records_an_uncommitted_submission`; unit `second_submit_of_the_same_query_records_again`; unit `failed_start_does_not_record`; unit `the_policy_starts_no_search_and_reads_no_clock`; unit `unknown_or_disabled_flag_does_not_record`; unit `turn_off_dialog_suppresses_recording_until_cancel` | Implemented (WP-7.10) |
| SPEC-0014-R76 | Settings shall show one search-history switch whose checked state is the boolean `search_history_enabled()` returns, not an optimistic local value. The switch shows that boolean, so it is off when the boolean is `false`. An unknown `search.history.enabled` value (neither absent, `1`, nor `0`) makes that getter return `false` (SPEC-0002 R56), and the switch shows off. History is on when the engine reports enabled (the default). Turning the switch on shall call `set_search_history_enabled(true)` and shall not clear entries. Opening the turn-off dialog shall stop recording immediately and shall not delete entries; the dialog shall say that the existing entries will be deleted. Cancelling that dialog, or leaving the page that shows it, shall leave every entry in place and shall resume recording. Only confirming it shall call `set_search_history_enabled(false)`, which deletes the entries. The switch shall be separate from the R47 privacy statement, which gains no consent or analytics control. Settings shall offer no retention, count, or dwell control. | component `history_switch_shows_the_engine_value`†; component `turning_history_off_stops_recording_immediately`†; component `cancelling_history_off_keeps_entries_and_resumes_recording`†; component `confirming_history_off_calls_set_enabled_false`†; component `turning_history_on_does_not_clear`†; component `settings_has_no_history_retention_control`†; unit `leaving_the_search_page_cancels_the_history_question` | Implemented (WP-7.10) |
| SPEC-0014-R77 | The user shall be able to delete the active history entry without a second confirmation, by the Delete key or the row's delete button, which shall call `delete_search_history` for that id only. Focus shall move to the next row, or to the previous row if the deleted row was last, or to the History disclosure if the list is empty. Clear shall be a separate action on the history list: it shall ask for confirmation, and only the confirm action shall call `clear_search_history`. Cancelling clear shall keep every entry. Clear shall not turn history off. | component `delete_entry_calls_the_engine_and_removes_the_row`†; component `history_delete_key_removes_the_active_entry`†; component `clear_history_asks_then_calls_clear`†; component `cancelling_clear_keeps_the_entries`†; component `delete_moves_focus_to_a_neighbour`† | Implemented (WP-7.10) |
| SPEC-0014-R78 | The desktop shall not write a history query, filter, entry, or enabled flag to `localStorage`, `sessionStorage`, the console, a log, a diagnostic, or an error notice, and shall not add a webview capability. History commands shall go through `src/api/desktop.ts` only. A history failure shall show the localized generic history error and shall not include the query, a path, or a raw engine string. The §4.17 keys shall exist in `en` and `pt` with the same placeholders, and `npm run i18n:check` and `npm run theme:check` shall pass. The history UI shall add no "AI" badge, chart, or decorative metric. | unit `history_adds_no_local_storage_key`; unit `history_commands_go_through_desktop_api`; component `history_error_does_not_include_the_query`†; component `history_strings_render_in_english_and_portuguese`†; inspection `history_adds_no_webview_capability`; `npm run i18n:check`; `npm run theme:check` | Implemented (WP-7.10) |
| SPEC-0014-R79 | The desktop shall keep R30 and R41 for the webview: a restart or leaving the Search view shall discard the query draft and the filter draft, and shall not restore them from webview storage. A history entry shall be applied only when the user activates that entry. No preference key shall be added beyond v1 §4.2. | unit `restart_does_not_restore_a_query_or_filter_draft`; unit `history_restore_requires_activating_an_entry`; unit `history_adds_no_preference_key` | Implemented (WP-7.10) |

### 3.4 File-type badge and OS file-type icon requirements (WP-7.13, Accepted v0.10)

R87–R92 are additive. They change no R1–R86 row. A `†` row needs a document
and runs in the WP-7.8 harness (§4.14). R87's code landed before this draft
as a non-spec UI change (`cb2c9e6`) and moved to `Implemented` with no code
change once the addendum was Accepted. R88's macOS path is proven by the
inspection test and the macOS compile check; its runtime check is the §6.4
manual row.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R87 | Each result row shall show the hit's extension as an uppercase label in a pill whose tone `formatBadge` in `src/search/formatBadge.ts` chooses from the §4.18 family table; an unlisted extension shall get the `neutral` tone and an empty extension no pill. The pill shall use only semantic token pairs enumerated in `check-theme.mjs` over every row state (`panel`, `hover`, `selected`), shall add no palette literal (§4.11), and its label shall name the format so tone is never the only cue (WCAG 1.4.1). | unit `office_families_get_their_conventional_tone`; unit `unknown_extensions_are_neutral`; unit `extension_is_normalised_before_lookup`; unit `empty_extension_renders_no_badge`; `npm run theme:check` | Implemented (WP-7.13) |
| SPEC-0014-R88 | The shell shall expose `get_file_type_icon(extension)`, which accepts only a value matching the SPEC-0002 §9.4.3 extension grammar after lowercasing and never a path, file name, or document id. It shall return the OS default icon for that file type as one square PNG image of at most 64 px, or an empty response when the input is invalid, the platform has no lookup (Linux in v0.10), or the lookup fails; it shall never return an error string. The lookup shall be by type alone: on Windows `SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES` on the synthetic name `x.<extension>`; on macOS `NSWorkspace` for the content type of that extension. It shall not open, stat, or enumerate any file, and shall not log the extension. | unit `icon_request_rejects_a_path_or_invalid_extension`; unit `icon_provider_receives_only_the_extension`; unit `failed_lookup_returns_empty_not_an_error`; unit `linux_has_no_icon_lookup` (Linux CI); unit `windows_icon_for_txt_is_a_square_png_of_at_most_64_px` (Windows CI); inspection `macos_icon_lookup_uses_the_content_type_only` (macOS compile check) | Implemented (WP-7.13) |
| SPEC-0014-R89 | The shell shall cache each lookup's outcome, including an empty one, per normalised extension for the life of the process, holding at most 256 entries; concurrent requests for one extension shall make one OS call; and a lookup shall run off the main thread with any per-thread initialisation the OS requires (COM on Windows), so it never blocks a search command, an event, or the window. | unit `icon_lookup_is_cached_per_extension`; unit `empty_outcome_is_cached_too`; unit `icon_cache_holds_at_most_256_entries`; unit `concurrent_requests_share_one_lookup` | Implemented (WP-7.13) |
| SPEC-0014-R90 | A result row shall render the generic file glyph at once and shall replace it with the OS icon only when non-empty bytes arrive for the row's extension. The webview shall request an extension at most once per app run, through `src/api/desktop.ts` only, holding results in an in-memory map in the pure module `src/search/fileIcons.ts`; an empty response or a rejection shall keep the generic glyph and show no notice. The icon shall be decorative (`alt=""`, hidden from assistive technology, since R87 names the type), shall occupy the existing fixed-size icon tile so a row's size never changes, and rendering, selection, and emission handling shall never wait on an icon. | unit `icon_is_requested_once_per_extension`; unit `empty_or_failed_icon_keeps_the_generic_glyph`; unit `icon_requests_go_through_desktop_api`; component `result_row_shows_the_generic_glyph_until_the_os_icon_arrives`†; component `os_icon_is_decorative`†; component `os_icon_fills_the_fixed_icon_tile`† | Implemented (WP-7.13) |
| SPEC-0014-R91 | The icon feature shall add no webview capability and no CSP source: the webview shows the bytes as a `data:image/png` URL, which the §4.15 `img-src` already allows. Only the extension shall cross IPC toward the shell; no icon byte or extension shall be written to `localStorage`, `sessionStorage`, the console, a log, or a diagnostic. | unit `icon_cache_adds_no_storage_key`; unit `csp_policy_is_unchanged_by_icons`; inspection `icons_add_no_webview_capability` | Implemented (WP-7.13) |
| SPEC-0014-R92 | The OS bindings shall be target-gated dependencies of `seeky-desktop` only, licensed per ADR-0022 and passing `cargo deny check`; PNG encoding shall reuse the workspace `image` crate; and every `unsafe` block shall sit in `apps/desktop/src-tauri/src/file_icon/` with a `// SAFETY:` comment, releasing each OS handle it acquires on every path. | `cargo deny check`; inspection `unsafe_is_confined_to_the_file_icon_module`; unit `windows_icon_lookup_releases_its_handles` (Windows CI) | Implemented (WP-7.13) |

### 3.5 Readable provider diagnostics requirements (WP-7.14, Accepted v0.11)

R93–R97 are additive and refine how the data R43 already requires is laid
out; they change no R1–R92 row. R43's named tests keep their names and assert
the same engine values; `measurement_shows_p95_and_throughput_per_workload`
and `refusals_are_explanations_not_errors` are rewritten against the
`speed` and `inUse` fields of §4.19, because `ProviderRow.measurements` is
removed. The R43 test keeps a fixture with p50 different from p95, so it
still proves both values are carried (the speed test itself always records
p50 equal to p95). All rows are proven on the
pure view model; the manual two-theme and two-locale check is the §6.4
WP-7.14 row.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R93 | The diagnostics surface shall show measurement records in a "Measured speed" section grouped by model, one group per distinct (`model_revision`, `variant_id`), labelled with engine identifiers only (§4.19): the `model_id` of the latest `ProviderSelected` event with the same `revision` when one exists, otherwise the revision, followed by the variant id. Within a group, for each provider and workload only the latest record shall be shown (greatest `measured_at_unix_s`, a tie going to the later event), so a repeated speed test replaces rather than adds lines. | unit `measurements_are_grouped_by_model_and_variant`; unit `newer_measurement_replaces_older_for_the_same_tuple`; unit `speed_group_is_labelled_with_engine_identifiers` | Implemented (WP-7.14) |
| SPEC-0014-R94 | Within a group, each workload shall be one line with one cell per column; the columns are the providers that have at least one shown record in any group, ordered by the `providers[]` list and then, for a provider the list does not name, by its first record in the stream (§4.19); a listed provider with no record gets no column, so the CPU and accelerator values for the same model and workload sit side by side. A provider with no record for that line shall show the localized "not available" value, never an estimate or a value from another model. The surface shall not mark a winner or compute a ratio (§7.8 Q1). | unit `cpu_and_gpu_measurements_sit_side_by_side_per_workload`; unit `missing_measurement_is_stated_not_estimated`; unit `speed_view_computes_no_ratio_or_winner` | Implemented (WP-7.14) |
| SPEC-0014-R95 | A provider card's pill shall read "In use" while that provider is the provider of the latest `ProviderSelected` event for at least one (`model_id`, `revision`, `component`, `workload`) — on schema 1 that is the provider of that component's latest load, which may be a speed-test load (§2.5, §7.8 Q5) — and several providers may read "In use" at once when each is latest for a different tuple; its "Chosen for" list and the section's chosen summary shall be derived from those latest selections only, each summary entry naming the model and component. When such a provider has a `ProviderRefused` event, its latest refusal reason shall be shown as a labelled note ("Last refusal: …") instead of the pill. A provider that is not in use keeps the v0.10 rule: a refusal is its state, otherwise the most specific listed or measured state. | unit `provider_in_use_shows_in_use_over_a_refusal`; unit `refusal_without_a_current_choice_stays_the_state`; unit `chosen_for_follows_the_latest_selection_per_model_and_workload`; unit `several_providers_can_be_in_use_at_once` | Implemented (WP-7.14) |
| SPEC-0014-R96 | Energy shall be stated, never estimated, with its subject named: when no record in the stream has an energy sample, the "Measured speed" section shall state once that energy use is not measured on this computer and no cell shall carry an energy line; when at least one record has a sample, each cell shall show "{value} µJ per item" or the labelled "Energy: not measured". No line shall read a bare "Not measured". | unit `energy_unavailable_everywhere_is_stated_once`; unit `energy_sample_is_shown_with_its_subject`; unit `unavailable_energy_is_stated_not_estimated` | Implemented (WP-7.14) |
| SPEC-0014-R97 | Query latency shall be shown in milliseconds (the engine's microseconds divided by 1,000, at most two fraction digits, locale-formatted), as one value when p50 equals p95 and as "p50 … ms · p95 … ms" otherwise; indexing throughput keeps "{rate} items/s". | unit `query_latency_is_shown_in_milliseconds`; unit `equal_p50_and_p95_show_one_value` | Implemented (WP-7.14) |

### 3.6 Scoped refusals in diagnostics requirements (WP-5.12, Accepted v0.12)

R98–R100 are additive. R100 replaces R95's single labelled note ("Last
refusal: …") with a per-scope list; R95's pill rule is unchanged.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R98 | The desktop shall interpret `ProviderDiagnostics` of schema 1 and schema 2 (SPEC-0012 v0.9 §4.6) in both `diagnosticsSupported` and `mergeProviderDiagnostics`: its typed mirror in `src/api/types.ts` shall carry `first_seq`, the optional `scope` of `provider_refused` (absent when unscoped), and the `not_measured` and `workload_split` reasons; a schema-1 envelope shall render as in v0.11 (every refusal unscoped); any other version shall still hide the detail (R43). For schema 2, merging shall append only events whose sequence number is above the last one held, so an event identical to an earlier one (a repeated `ProviderSelected` after a rebuild) is kept; content-based de-duplication shall remain only for schema 1. | unit `diagnostics_schema_2_is_supported`; unit `schema_1_envelope_renders_its_refusals_unscoped`; unit `schema_2_merge_keeps_a_repeated_event_and_drops_overlap_by_sequence`; unit `diagnostics_schema_unknown_hides_detail` | Implemented (WP-5.12) |
| SPEC-0014-R99 | Every `ProviderRefusal` value of SPEC-0012 v0.9, including `not_measured` and `workload_split`, shall have an `en` and a `pt` string through the closed enum list of §4.10. | unit `provider_state_and_refusals_are_localized`; `npm run i18n:check` | Implemented (WP-5.12) |
| SPEC-0014-R100 | A provider card shall list its refusals as the latest refusal per scope, in the order each scope was first refused: a scoped line reads `{model_id} · {component} · {workload}: {reason}` (identifiers per R48, the workload localized), and an unscoped refusal is one line with the reason alone. A provider not in use (R95) keeps its latest refusal's reason as the pill and the list below it; a provider in use shows "In use" and the list. | unit `scoped_refusals_are_listed_per_scope`; unit `latest_refusal_per_scope_wins`; unit `unscoped_refusal_is_one_line` | Implemented (WP-5.12) |

### 3.7 The v2 status bar and lane activity (v0.18)

Added by the plan above and accepted in its step S1.7.
R101–R102 are additive. Field defect (plan Context, Group A): the status bar
fell back to the v1 `index-progress` event and `IndexHealth.current_file`,
which the v2 scheduler never emits or sets, so it read "Watching · applying
changes…" for the whole backlog. R101 replaces that fallback with a
projection of v2 engine data; R102 shows SPEC-0007-R49's lane activity.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R101 | The status bar shall be a pure projection, `statusBarView`, of `IndexStatus`, `RootCoverage[]`, `GovernorStatus`, `IndexHealth`, and an active explicit-reindex progress, never of `IndexHealth.current_file` or of an `IndexProgress` message. It shall show the first state that holds, in this order (R127 adds a damaged index before them all and the check of the index after (2)): (1) an explicit root reindex runs — busy dot, "Reindexing {folder}" with the root's display name only and the existing phase bar; (2) the governor is paused with jobs pending — a neutral dot (not busy), "Indexing paused · {count} remaining"; (3) reconcile is walking — busy, "Scanning folders · {scanned} checked" (without the count during a journal replay); (4) the fast lane has jobs pending or in flight — busy, "Indexing files · {pending} remaining"; (5) the semantic lane reports `Ocr` activity — busy, "Running OCR · page {page}/{total} ({pending} files left)"; (6) the semantic lane has jobs pending or in flight — busy, "Semantic indexing · {pct} ({pending} files left)" (v0.44; it holds for files whose embeddings are reused, too), where `{pct}` is the sum of the roots' `passages_embedded` over the sum of their `passages_total`, formatted and truncated as R32 requires (never rounded up to 100 %), and is left out with its separator when no root's coverage is measurable or any root is still being counted (v0.38); (7) idle with an index issue — the issue dot and the existing `status.indexIssue`; (8) otherwise — the ready dot when documents exist and the existing `status.filesSearchable`. Every count shall come from the engine (lane `pending`, reconcile `scanned`, activity pages), formatted for the active locale with plural forms (R6, R7); the bar shall never show a file path, a file name, or a count the engine did not report. Every string shall have `en` and `pt` messages: "Reindexando {folder}", "Indexação pausada · {count} pendentes", "Verificando pastas · {scanned} verificados", "Indexando arquivos · {pending} pendentes", "Executando OCR · página {page}/{total} ({pending} arquivos restantes)", "Indexação semântica · {pct} ({pending} arquivos restantes)". `App.tsx` shall hold no state logic for the bar. | unit `status_bar_reindex_names_the_root_only`; unit `status_bar_paused_is_neutral_with_remaining_count`; unit `status_bar_scanning_shows_the_checked_count`; unit `status_bar_fast_lane_shows_remaining_files`; unit `status_bar_ocr_shows_page_progress`; unit `status_bar_embedding_shows_truncated_coverage`; unit `status_bar_embedding_without_coverage_omits_the_percentage`; unit `status_bar_embedding_while_counting_omits_the_percentage`; unit `status_bar_embedding_while_counting_omits_the_percentage`; unit `status_bar_idle_shows_issue_or_searchable_count`; unit `status_bar_follows_the_state_order`; unit `status_bar_never_shows_a_path_or_unreported_count`; `npm run i18n:check` | Implemented (plan S5.1, S5.2) |
| SPEC-0014-R102 | When a lane reports `activity` (SPEC-0007-R49), the lane cell of the indexing surface (R35) shall add one secondary line — `en` "Running OCR · page {page} of {total}" or "Embedding passages · {done} of {total}", `pt` "Executando OCR · página {page} de {total}" or "Gerando vetores · {done} de {total}" — and nothing for `Extracting` or an absent activity; it shall keep showing the engine's real rate, including `0/s`, and shall not compute or show an estimate from the activity. | unit `lane_view_maps_ocr_and_embedding_activity`; unit `lane_activity_line_keeps_the_engine_rate`; `npm run i18n:check` | Implemented (plan S4.4) |

### 3.8 Complete speed-test routing and GPU diagnostics (v0.19)

Accepted (maintainer direction, 2026-12-05, ADR-0029; plan `2026-12-05-provider-routing-and-gpu-diagnostics`). R103–R104 are additive: the speed-test summary card and Settings > Advanced diagnostics surface the engine's full per-role routing (Query embedding, Indexing embedding, Reranking, OCR) and detected GPU adapters without inventing values in the UI.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R103 | After **Test speed (CPU vs GPU)**, Performance shall show the overall verdict and the tested GPU name only when WebGPU was measured and a physical GPU was supplied. **View test results** opens Diagnostics with Providers and devices expanded. The detailed report shows CPU, WebGPU or the named GPU for each role as supplied, the measured verdict where available, and disabled or not-installed roles in en and pt. R104 shows model identifiers. | unit `speed_test_uses_compact_result_and_opens_provider_details`; unit `speed_test_does_not_name_a_gpu_for_a_cpu_only_report`; `npm run i18n:check` | Implemented (v0.31, S1.1) |
| SPEC-0014-R104 | **Settings › Diagnostics › Providers and devices** shall render a **Model & device routing** table for the four roles with status, model and variant, and target. Show WebGPU when the engine reports that provider but physical identity is unavailable. Show a physical GPU name when supplied. List all detected GPUs with their Seeky inventory number, name, vendor and discrete or integrated class. Mark an adapter selected for WebGPU only when the engine associates it with an active WebGPU role; when the role's GPU and the detected list come from different sources (Linux runtime Vulkan versus sysfs inventory) they are never matched by index alone, so no adapter is marked unless name and index agree. | unit `advanced_diagnostics_renders_all_four_roles_and_multi_gpu_list`; unit `advanced_diagnostics_marks_the_adapter_reported_for_an_active_role`; unit `advanced_diagnostics_does_not_match_independent_linux_inventory_and_vulkan_lists`; unit `advanced_diagnostics_reports_disabled_reranker_and_ocr_explicitly`; `npm run i18n:check` | Implemented (v0.31, S1.1; v0.34 adds the cross-source rule) |
| SPEC-0014-R124 | Show **GPU device** on Performance on Windows and Linux when the installed WebGPU pack offers at least two selectable named adapters. Offer Automatic and each named adapter. Preserve a reset for a saved choice that is no longer available. A choice is persisted through an engine token and applies on the next process start. Indicate pending restart and show the current device when confirmed. The getter exposes names and temporary tokens; the setter rejects a stale token and clears on null. On Linux the names come from the runtime's Vulkan enumeration and the picker does not claim a sysfs inventory slot; on Windows from the OS inventory gated by the pack's LUID capability. Selection alone does not enable WebGPU. | unit `gpu_picker_lists_detected_names_and_saves_a_pending_choice`; unit `linux_gpu_picker_lists_vulkan_names_and_saves_a_pending_choice`; unit `gpu_picker_can_reset_a_missing_preference`; unit `legacy_webgpu_pack_offers_only_automatic_selection`; unit `gpu_picker_rejects_a_stale_choice_token`; unit `gpu_device_choice_omits_absent_inventory_index` | Implemented for adapter-aware Windows and Linux development packs (ADR-0093 as amended by ADR-0094) |

### 3.9 Onboarding calibration, live routing refresh, and the non-regressing upgrade (v0.21)

Adds R105-R107 for Wave 6 of plan `2026-12-06-performance-auto-storage-and-bench-hardening` and
[ADR-0073](../adr/0073-first-run-webgpu-and-onboarding-calibration.md) decisions 5-10. R105 is the onboarding
`calibrate` step; R106 makes **Model & device routing** live instead of a startup snapshot; R107 closes the
same-query upgrade that re-ran the search from scratch and could show `Instant` after `Refined`. The desktop calls
only the existing engine commands: `start_search` for the upgrade and `benchmark_providers()` for calibration.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R105 | The onboarding modal shall order its steps `welcome -> search -> download -> calibrate -> folder`, and shall render the `calibrate` step only when the WebGPU pack is installed and valid, the host is on a platform ADR-0053 decision 4 offers with a supported GPU, and no measurement matching the current host exists; entering the step once the download is ready shall start the existing `benchmark_providers()` in `Auto` mode without a further click, show its progress, and always offer **Skip (use CPU)** beside the tour's Back and Close. Leaving by Skip, Back, or Close, by a failure, or by an app exit shall leave `Auto` with no measurement, so the app runs on CPU exactly as before; search stays usable throughout and no step gates the app (ADR-0018), and the step shall show the same per-role projection the Settings speed test uses, one row per role with its chosen provider and measured difference, and a tie as "about the same" rather than a winner. | unit `onboarding_inserts_calibrate_step_between_download_and_folder_when_gpu_unmeasured`; unit `onboarding_skips_calibrate_step_on_cpu_only_or_already_measured_host`; unit `onboarding_calibrate_step_is_skippable_and_displays_per_role_combo` | Implemented |
| SPEC-0014-R106 | After any action that can change provider routing - toggling reranking, toggling OCR, changing the provider policy, changing the background-GPU setting, installing or removing a pack, and expanding **Providers and devices** - Diagnostics shall re-read the engine diagnostics and render the current **Model & device routing** table and **Detected GPUs** list, so the section never shows the startup snapshot; if the re-read fails, the last rendered values shall stay with a statement that they may be out of date, never zeros, a default provider, or an invented role status. | unit `settings_controller_refreshes_routing_on_rerank_ocr_policy_and_diagnostics_open`; `advanced_diagnostics_renders_all_four_roles_and_multi_gpu_list` stays green | Open |
| SPEC-0014-R107 | When a settled submission would upgrade an active live search for the same query and filters, the desktop shall wait for the Tier-1 `Refined` emission and then request the upgrade once, shall not regress the view from `Refined` to `Instant` or `Hybrid` for that query and filters, and shall apply the final `Reranked` update as the rendered state; a still-running Tier-1 session shall not be cancelled mid-flight by the settle timer, and a changed query, changed filters, or a new index generation shall start a new search instead of an upgrade (R23, SPEC-0002-R61, SPEC-0002-R62). | unit `live_search_upgrade_waits_for_refined_and_never_regresses_to_instant`; unit `every_emission_is_applied_exactly_once` stays green | Implemented |

### 3.10 Global shortcut activation and start-at-login (v0.22, ADR-0076)

Adds R108–R111 for plan `2026-12-06-global-shortcut-and-autostart` and
[ADR-0076](../adr/0076-global-shortcut-and-autostart.md). Both features are
owned by `seeky-desktop` through narrow shell commands (`get_global_shortcut`,
`set_global_shortcut`, `get_autostart`, `set_autostart`, `get_started_hidden`)
and one shell event (`shortcut-focus-search`), with no engine change and no new
webview capability permission.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R108 | The desktop shell shall register a configurable global shortcut (default `Alt+Space`, persisted atomically in `shell-settings.json` inside `app_data_dir`, disableable as `null`), shall require at least one modifier and a non-modifier key, shall never fail startup on a registration conflict or Linux Wayland restriction, and when pressed shall always restore, show, and focus the main window and emit `shortcut-focus-search` so the UI switches to Search and focuses the query input without hiding the window. | unit `shell_settings_defaults_and_round_trips_atomically`; unit `shortcut_validation_requires_modifier_and_normalizes`; unit `shortcut_focus_event_switches_to_search_and_focuses_input` | Implemented |
| SPEC-0014-R109 | **Settings** shall expose a **Global shortcut** control showing the active shortcut or disabled state, a key-combination recorder, Reset-to-default and Clear/Disable actions, and localized status or error feedback (including shortcut conflict and Linux Wayland guidance) in both `en` and `pt`; changing a shortcut shall roll back to the previous working registration if OS registration fails. | unit `global_shortcut_recorder_formats_and_validates_key_combos`; unit `settings_shortcut_control_saves_resets_clears_and_shows_conflicts`; `npm run i18n:check` | Implemented |
| SPEC-0014-R110 | **Settings** shall expose a **Start at login** switch (off by default) backed by OS autostart registration (`--autostart`) on Windows and Linux via `get_autostart`/`set_autostart`, reflecting the shell's reply rather than toggling optimistically; when launched with `--autostart`, Seeky shall keep the main window hidden in the system tray (suppressing both frontend initial `show()` and the shell startup fallback while still applying the theme and activating installed models), and a failure reading `get_started_hidden` shall fail open and show the window (R13). | unit `autostart_flag_is_detected_from_launch_args`; unit `startup_fallback_skips_show_when_started_hidden`; unit `initialize_window_skips_show_when_started_hidden_and_fails_open`; unit `settings_autostart_switch_reflects_shell_reply_and_handles_errors` | Implemented |
| SPEC-0014-R111 | The global-shortcut and autostart surfaces shall add no webview capability permission in `capabilities/default.json`, no CSP relaxation in `tauri.conf.json`, and no dependency or API change in `seeky-engine`. | unit `settings_commands_are_on_the_invoke_allowlist`; unit `api_surface_matches_the_command_inventory`; unit `components_do_not_call_invoke_or_listen` | Implemented |

### 3.11 Settings workspace destinations (v0.24)

| ID | Requirement | Acceptance test | Status |
|---|---|---|---|
| SPEC-0014-R112 | The main navigation shall expose Search, Local Files, and Settings. Settings shall use a visible secondary navigation in en and pt for General, Search, Indexing, Performance, and Optional packs, which hold the settings, and, apart from them at its end, Diagnostics and About. Opening Settings from the main navigation or tray shall open General. Changing the page shall identify the active destination and restart its scroll at the top with focus on its title. Each setting shall be on one page only: language, theme, global shortcut, and start at login on General; the result limit, reranking, and search history on Search; scanned PDFs, image text, source code, and "Ignore by name" on Indexing; the provider policy, GPU device, background GPU use, and speed test on Performance; the packs on Optional packs. The detailed log (SPEC-0017-R15) is on Diagnostics, with the actions that use it. Diagnostics shall expose the redacted support actions from SPEC-0017-R6/R15 and gate detailed tables behind explicit navigation and disclosure. About shall present the app version, privacy statement, and Third-party notices disclosure. | unit `settings_navigation_keeps_primary_destinations_and_resets_to_general`; unit `settings_open_on_general_from_the_bar_and_the_tray`; unit `each_setting_is_on_exactly_one_page`; unit `folders_index_health_links_to_diagnostic_details`; unit `about_section_shows_app_version_in_both_locales` | Implemented (v0.41) |

### 3.12 Desktop search result limit (v0.25)

| ID | Requirement | Acceptance test | Status |
|---|---|---|---|
| SPEC-0014-R113 | Settings › Search shall expose a native keyboard-operable range with a visible current maximum in en and pt. Its permitted values are integers 10 through 50 inclusive, in steps of one. The desktop shall save the value locally as a decimal integer using the preference store in §4.2 and use 24 if the saved value is missing or invalid. Changing the value shall update the preference without starting a search. Every subsequent desktop search session shall send the selected value as its existing `start_search` limit. The engine may return fewer matches. The value is the number of the first rows; "Show more" asks for 50 (ADR-0111, R146). | unit `desktop_search_limit_defaults_to_24`; unit `desktop_search_limit_is_saved_and_applied_to_new_searches`; unit `desktop_search_limit_recovers_from_invalid_storage`; unit `desktop_search_limit_is_localized_in_portuguese` | Implemented (ADR-0082) |

### 3.13 Preview rendering and in-context highlights (v0.26, ADR-0084)

| ID | Requirement | Acceptance test | Status |
|---|---|---|---|
| SPEC-0014-R114 | A pure preview-adapter registry (`src/preview/adapters.ts`) shall map file extensions to `pdf` (`pdf`), `image` (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp`), `markdown` (`md`, `markdown`), `html` (`html`, `htm`), `document` (`docx`, `odt`), `spreadsheet` (`xlsx`, `xls`, `ods`), `presentation` (`pptx`, `odp`), or `text` (every other indexed or unknown extension) without parsing filesystem paths. | unit `preview_adapter_maps_extensions_including_tiff_and_bmp` | Implemented |
| SPEC-0014-R115 | Text preview shall render the backend-projected `TextContextWindow` (`before`, `toSegments(snippet)`, `after`) with localized truncation markers while preserving R49's plain-text guarantee (no HTML/Markdown injection) and falling back cleanly to the snippet when chunk offsets are absent or invalid. (ADR-0111) The Text view opens at the passage (R138). | unit `preview_text_mode_renders_context_around_the_hit_marker`; unit `preview_modes_have_english_and_portuguese_strings` | Implemented |
| SPEC-0014-R116 | `PreviewPane` shall render file details collapsed by default to the document title and one compact keyboard-accessible disclosure summary line (preserving locator and partial-coverage indicators) and reveal full metadata on activation, styled exclusively with existing light/dark theme tokens. | unit `preview_details_header_starts_collapsed_and_toggles_full_metadata` | Implemented |
| SPEC-0014-R117 | For `pdf`, `image`, `markdown`, `html`, `document`, `spreadsheet`, and `presentation` hits, `PreviewPane` shall offer a mode switch between visual (Page/Rendered) and Text without losing the active hit; for `pdf`/`image`, open on `HitSnippet.locator.page` (or `hit.page`, else 1; a TIFF can have more than one page, SPEC-0009-R39), provide keyboard-accessible previous/next when there is more than one page, and `fit`/`100%`/`150%` width controls (480–2000 CSS px × DPR, bounded to a 2-entry data-URL cache), render accessible `alt` text, and fall back to Text on any visual-preview failure. (ADR-0111) R137 says when a preview scrolls and when it asks again. | unit `preview_page_width_is_clamped_and_bucketed`; unit `preview_page_request_uses_the_hit_page`; unit `preview_page_cache_is_bounded_to_two_entries`; unit `preview_page_controls_are_keyboard_accessible`; unit `preview_page_image_has_alt_text`; unit `preview_page_failure_keeps_the_text_preview`; unit `preview_modes_switch_without_losing_the_hit`; unit `preview_page_requests_go_through_desktop_api` | Implemented |
| SPEC-0014-R118 | For PDF pages, `PreviewPage` shall fetch normalized `[0, 1]` highlight rectangles from `get_preview_page_highlights` for the `marks` of the update (SPEC-0002-R76) and render them as a theme-token-styled `<svg>` overlay over the clean base page image, leaving the page image visible without marks if highlights fail or no text layer exists. No preview takes the words to mark from the snippet. (ADR-0111) The rectangles of a page are asked for once for the same marks (R137). | unit `preview_svg_overlay_uses_theme_tokens_and_survives_highlight_failure`; unit `preview_page_image_is_themed_without_hardcoded_colours` ; unit `pdf_and_html_previews_ask_with_the_marks_of_the_search` | Implemented |
| SPEC-0014-R119 | Preview commands (`get_preview_context`, `get_preview_info`, `get_preview_page`, `get_preview_page_highlights`, `get_preview_markdown`, `get_preview_html`, `get_preview_office`) shall accept only IDs and primitives (never paths), authorize only `marked` (MIT) as a frontend runtime dependency and `frame-src blob:` in `tauri.conf.json` (ADR-0088) with zero new Rust runtime crates, npm packages, or webview capabilities for Office/ODF preview (ADR-0089), and stay within the frontend gzip (+50 KiB) and installer (+1,000,000 B) growth budgets. | unit `preview_commands_take_only_ids_and_primitives`; unit `preview_adds_no_capability_or_csp_source`; unit `preview_frontend_gzip_growth_stays_within_budget`; unit `preview_installer_growth_stays_within_budget` | Implemented |
| SPEC-0014-R120 | Markdown preview (`src/preview/MarkdownPreview.tsx` and `src/preview/markdown.ts`) shall parse bounded Markdown via `marked.lexer()` into pure React elements (zero `dangerouslySetInnerHTML`, no iframe) supporting GFM headings, lists, task lists, aligned tables, code blocks, inline formatting, non-navigating link tooltips, alt-only image placeholders, GitHub Alerts (`[!NOTE]`…`[!CAUTION]`), Obsidian Callouts (`[!type][+-] Title`), escaped raw HTML, a `<mark className="snippet-hit">` around each match of the `marks` of the update (SPEC-0002-R76), by the rules of the engine's matcher and with auto-scroll to the first match, light/dark theme tokens, and a localized truncation notice with one-click switch to Text mode. (ADR-0111) The preview does not scroll again by itself (R137). It opens at the passage, not at the first mark (R138). | unit `preview_adapter_maps_markdown_and_html_extensions`; unit `markdown_preview_renders_gfm_tables_task_lists_and_code_blocks_safely`; unit `markdown_preview_renders_github_alerts_and_obsidian_callouts`; unit `markdown_preview_escapes_raw_html_and_blocks_remote_images`; unit `markdown_preview_highlights_folded_terms_across_inline_nodes` ; unit `markdown_preview_marks_a_plural_and_no_part_of_a_word` | Implemented |
| SPEC-0014-R121 | HTML preview (`src/preview/HtmlPreview.tsx`) shall render backend-sanitized HTML from `get_preview_html`, asked for with the `marks` of the update (SPEC-0002-R76), inside `<iframe sandbox="" referrerpolicy="no-referrer">` backed by a `text/html;charset=utf-8` Blob URL (appending `#seeky-first-hit` when `has_first_hit` is true), revoke the Blob URL immediately on hit change or unmount (at most one active Blob URL), provide an accessible iframe `title`, display a localized truncation notice when truncated, display a localized notice with a direct Open action when `external_resources_blocked` is true, and fall back to Text mode on error. (ADR-0111) The fragment of the Blob URL is `#seeky-passage` when the engine found the passage (R138, SPEC-0002-R81). | unit `html_preview_renders_in_locked_sandbox_iframe_with_blob_fragment_and_revokes_url`; unit `html_preview_failure_falls_back_to_text_mode`; unit `html_preview_shows_external_resources_notice_with_open_action` ; unit `pdf_and_html_previews_ask_with_the_marks_of_the_search` | Implemented |
| SPEC-0014-R122 | Markdown and HTML preview integration shall add only `frame-src blob:` to `tauri.conf.json` (`csp` and `devCsp`) without adding any webview capability, switch between Rendered and Text modes without losing the active hit, and provide complete English and Portuguese UI strings in `en.json` and `pt.json`. | unit `markdown_and_html_modes_switch_to_text_without_losing_hit`; unit `preview_csp_adds_only_blob_frame_src_and_no_capabilities`; unit `markdown_and_html_preview_strings_exist_in_en_and_pt` | Implemented |
| SPEC-0014-R123 | Structured Office and OpenDocument preview (`src/preview/OfficePreview.tsx`) shall fetch bounded `PreviewOffice` payloads via `get_preview_office` passing `doc_id` and locator-derived `sheetHint`/`rowHint`/`slideHint` and render purely with React elements (zero `dangerouslySetInnerHTML`, zero iframe, zero scripts, exclusively existing light/dark theme tokens): for documents (`docx`, `odt`), headings, formatted runs (bold/italic/code), lists, styled tables, and bounded inline raster images; for spreadsheets (`xlsx`, `xls`, `ods`), interactive sheet tabs starting on `active_sheet`, a scrollable grid with sticky headers, row numbers, and matched-row emphasis; for presentations (`pptx`, `odp`), optional cover thumbnail, slide cards with titles, body/bullet items, inline tables, and collapsible presenter notes; with a `<mark className="snippet-hit">` around each match of the `marks` of the update (SPEC-0002-R76), auto-scroll to the matched row/slide/first hit, localized truncation notices with one-click Text switch, complete `en`/`pt` strings, and automatic fallback to Text mode on error. (ADR-0111) The preview does not scroll again by itself (R137). A document without a sheet, row, or slide of the locator opens at the passage (R138). | unit `preview_adapter_maps_office_and_odf_extensions`; unit `office_preview_renders_document_headings_formatting_tables_and_images_safely`; unit `office_preview_renders_spreadsheet_tabs_sticky_grid_and_matched_row`; unit `office_preview_renders_presentation_slides_thumbnail_and_notes`; unit `office_preview_highlights_folded_terms_shows_truncation_and_falls_back_to_text`; unit `office_preview_strings_exist_in_en_and_pt` ; unit `office_preview_marks_a_plural_and_no_part_of_a_word` | Implemented |

### 3.14 Startup gate (v0.35, ADR-0095)

Adds R125 for plan `2026-12-11-startup-critical-path` and
[ADR-0095](../adr/0095-startup-critical-path.md). The shell returns from
`setup()` before the engine is open, shows the localized startup surface, and
resolves the new `await_engine_ready` command when the background open
finishes. The application mounts after that command; a failed open shows the
localized failure with the logs action. `--autostart` still suppresses the
show (R110), and the startup record is still written after a successful open.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0014-R125 | The desktop shall paint the localized startup surface and show the main window as soon as the theme is applied, without waiting for the engine open; the application shall mount only after `await_engine_ready` resolves, and a failed open shall replace the startup surface with the localized failure and a logs action, never a blank or hidden window. The startup surface shall exist in `en` and `pt`; no engine command may be invoked before the gate resolves; `--autostart` shall still suppress the show. (v0.52, ADR-0123) For a damaged index the failed start also offers the rebuild of R150. The surface calls `await_engine_ready` when a window loads, also after a reload, and again after `rebuild_damaged_index` returns; the application mounts only after it resolves. | unit `engine_gate_shows_splash_until_ready`; unit `engine_gate_shows_error_on_failure`; unit `engine_gate_renders_the_startup_surface_in_portuguese`; unit `startup_gate_reports_ready_and_failure` (Rust); `startup_fallback_shows_only_a_hidden_window` and `initialize_window_skips_show_when_started_hidden_and_fails_open` stay green; manual startup matrix | Implemented (v0.35, ADR-0095; v0.52: ADR-0123) |
| SPEC-0014-R126 | A Settings switch whose value the engine saves (source code, image text, OCR, reranking, background GPU use) shall show a saving state from the click until the reply, shall keep the keyboard focus, and shall ignore further clicks meanwhile. The reply decides the value; when the call fails, the switch shall keep the last confirmed value and show a localized error. | unit `switch_shows_pending_and_rolls_back`; unit `background_indexing_gpu_switch_shows_an_error_when_it_is_not_saved` | Implemented (v0.36) |
| SPEC-0014-R127 | The desktop shall name the pause reason `verifying` as a check of the index after an unexpected stop, with search available, and shall show the health issue `database_damaged` with copy that says the index is damaged, that indexing has stopped, that the user's files are not affected, and what to do next. The status bar (R101) shall say that the index is being checked while a lane is paused with `verifying`, after an explicit reindex and the user's own pause, and before every other working state; with `database_damaged` it shall show the index issue before every other state. All of it shall exist in `en` and `pt`. (v0.52, ADR-0123) The last sentence of the `database_damaged` copy of the folder health is "Close Seeky and open it again. If the index cannot be opened then, Seeky offers to rebuild it." / "Feche o Seeky e abra-o de novo. Se o índice não abrir, o Seeky oferece a reconstrução." | unit `verifying_pause_is_named`; unit `database_damage_has_its_own_copy` | Implemented (v0.36, ADR-0096; v0.52: ADR-0123) |
| SPEC-0014-R128 | (ADR-0101) **Local Files** shall offer "Ignored subfolders" for each folder: the list of its excluded subfolders, a control that opens the folder picker and adds one, and a control that takes each one out. A picked path that is the folder itself or outside it shall be refused with a localized reason. When the change removes indexed files, a confirmation shall name their number and show up to ten of them before anything is saved, and shall say that the files on disk stay; adding a subfolder that removes none asks nothing. Taking a subfolder off the list shall always ask first, in the same dialog, naming the subfolder and saying that Seeky indexes it again, with the focus on Cancel (v0.43). A list that cannot be read shall be shown as an error, with a way to start a new one, and the health issue `exclusions_unreadable` (R36) shall have its own copy. | unit `the_confirmation_names_the_number_of_files`; unit `taking_a_subfolder_off_the_list_asks_first`; unit `a_subfolder_outside_the_folder_is_refused`; unit `an_unreadable_list_is_shown_as_an_error` | Implemented (user-exclusions S3.1) |
| SPEC-0014-R129 | (ADR-0101) **Settings** shall offer "Ignore by name": one pattern per line, saved by an explicit action, with three examples. A refused pattern shall be shown with its localized reason, and nothing is saved. Text not saved yet shall stay when the user leaves the page, until it is saved or the application ends. The confirmation, and an unreadable list, are handled as in R128. All strings of R128 and R129 shall exist in `en` and `pt`, and both controls shall work with the keyboard alone. | unit `a_refused_pattern_shows_its_reason`; unit `the_patterns_confirmation_names_the_number_of_files`; unit `an_unsaved_pattern_draft_survives_a_change_of_page` | Implemented (user-exclusions S3.2) |
| SPEC-0014-R130 | (ADR-0103) While `get_index_status` reports `cpu_stand_in` (SPEC-0012-R70), the status bar shall show "Using the CPU · restart Seeky to go back to the GPU" at its right side, in the muted text of the bar, next to the state of R101 and never in its place. Its tooltip shall name the reason (the card failed, was slower than the CPU, or had no free memory) and say that the speed test also tries the card again. It shall be a button that opens Performance (R112), which holds the speed test and the backend, and work with the keyboard alone. Without the field, with `null`, or with an unknown reason there shall be no notice. The strings shall exist in `en` and `pt`, and contain no path and no device name. | unit `cpu_notice_names_the_reason`; unit `no_cpu_notice_without_a_stand_in`; unit `cpu_notice_ignores_an_unknown_reason`; unit `index_status_keeps_the_stand_in`; shell `index_status_view_carries_the_stand_in` | Implemented |
| SPEC-0014-R131 | (ADR-0106) A result that is a file without text (SPEC-0002-R71) shall be a row like the others, with its name, folder, and type; where the others have their snippet, it shall say in one localized sentence why Seeky has no text of it, one sentence for each value of `no_text` and a general one when the value is absent or unknown. Its preview shall show the file itself where the application can show it, from its first page; elsewhere it shall show the same sentence and the action that opens the file. | unit `a_file_without_text_says_why`; unit `every_reason_has_a_sentence_in_both_languages`; unit `the_preview_of_a_file_without_text_shows_the_file` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R132 | (ADR-0106) A result with copies (SPEC-0002-R73) shall say how many other files have the same text. The preview shall list them with name and folder, each with the actions that open the file and its folder, and shall say so when there are more than the list holds. | unit `a_result_says_how_many_copies_it_has`; unit `the_copies_are_listed_with_their_folders`; unit `a_list_of_copies_says_when_it_is_cut` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R133 | (ADR-0106) Every search shall send the offset of the computer from UTC at that moment (SPEC-0002-R72). A search that starts while typing shall wait after `date:`, as it does after `after:`, `before:`, `in:`, and `ext:`. The tour shall teach that a date filters with one of these words and that `in:` takes the name of a folder. | unit `a_search_sends_the_offset_from_utc`; unit `a_date_word_without_a_value_holds_the_search` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R134 | (ADR-0106) When the last update of a search says that an index did not answer (SPEC-0002-R74), the screen shall say once, beside the number of results, which part was not searched, as a notice and not as an error. A part that the person switched off, or a search by meaning without its model, is not named here. When a query with quotes, `+`, `-`, `AND`, or `OR` is empty for that reason, the empty state shall say that the search in the text is not available. Meaning is not named here when the line of R144 says that it did not work (ADR-0111). | unit `an_index_that_did_not_answer_is_named_once`; unit `an_exact_search_without_the_full_text_says_why_it_is_empty` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R135 | (ADR-0109) A search that starts by itself while the person writes in the search field shall say `typing` (SPEC-0002-R75) unless the text ends in a space, and so shall the pass of the reranker that follows it. A search by Enter, from the history, after a change of filters, or repeated after a failure shall not. | unit `only_a_search_that_starts_by_itself_says_typing` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R136 | (ADR-0111) A row, the selection, the keyboard position, and the open preview shall be known by `doc_id`. The engine gives one hit for each document (SPEC-0010-R9). When a later list has another passage for a document, the row, the selection, the keyboard position, the preview, its view (rendered or text), its zoom, and its details shall stay, and an open preview shall ask once for the context of the new passage and show the page of its locator. When the selected document is no longer a row but is a file of the copies of a row (SPEC-0002-R73), the selection and the preview shall move to that row. When a list that is not final lacks the document, no row shall be marked as selected, and the preview shall stay until the document returns or a final list comes. When a final list lacks it, when its search ends without a final list and the list on screen lacks it, or when the list is removed, the selection shall end and the preview shall close: no other row becomes selected, the next arrow key shall start from the place of the lost row (from the top when the list was removed), and a focus that was inside the preview shall go to the result list. | unit `a_better_passage_keeps_selection_and_preview`; unit `a_quick_list_without_the_document_keeps_its_preview`; unit `a_document_that_leaves_takes_its_preview_with_it`; unit `a_selected_copy_moves_to_the_row_that_holds_it` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R137 | (ADR-0111) A preview shall scroll by itself once when it opens, as soon as its content is there, and once when its passage (`chunk_id`) changes. A view that the person opens (rendered, text, a sheet) counts as opening. Nothing else shall scroll it: no read of a status, no new render, no list with the same passage, and no change of the marks. A request for a preview shall be made only when the document, the passage, the page, the width, or the marks, compared by value, differ from those of the last request, and no page image that the cache of R117 holds shall be asked for again. The one exception is the HTML preview, which cannot be changed from the screen: when a final list has other marks for the same passage, it shall be requested again and shows the passage again; a list that is not final shall not reload it. | unit `a_status_poll_does_not_scroll_the_preview`; unit `a_list_with_the_same_passage_does_not_scroll_the_preview`; unit `the_pdf_preview_asks_for_a_page_once`; unit `the_html_preview_reloads_only_for_new_marks_of_a_final_list` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R138 | (ADR-0111) Every preview shall open at the passage that matched. The passage is the first 200 characters (Unicode scalar values) of the row's `SearchHit.snippet`. It shall be looked for in the text of the preview, both without regard to case and accents, with every run of white space as one space and the ends cut; the end of a block, a list item, or a table cell counts as white space; the first place wins. A preview shall open at the first of these that it has: the row or slide that the locator names (spreadsheets and presentations), the place of the passage, the first mark, the top. A Markdown preview shall read the passage with the same reader as the file, so that signs of the syntax do not count. The HTML preview gets the place from the engine (SPEC-0002-R81). The Text view shall show the marked passage of the context window, or look for the passage in the text that it shows instead. A PDF or a picture opens on the page of R117, and a file without text on its first page (R131). The screen and the engine shall compare alike: both shall pass the same file of examples. | unit `every_preview_opens_at_the_passage`; unit `a_markdown_passage_is_found_without_its_syntax`; unit `without_the_passage_a_preview_opens_at_the_first_mark`; unit `the_passage_is_found_by_the_shared_examples` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R139 | (ADR-0111) Each row shall say in one line which words of the query it has, from `words` and `why` of the update (SPEC-0002-R79), each word once, under the first of name, folder, and text that has it: "In the name: {words}" / "No nome: {words}", "In the folder: {words}" / "Na pasta: {words}", "In the text: {words}" / "No texto: {words}", and then "Missing: {words}" / "Faltam: {words}" for the words with `whole_text` that the file does not have; a word without `whole_text` is never called missing. A row without any of the words that meaning found (`matched` has `semantic`) shall say "Found by meaning" / "Encontrado pelo significado" instead. A query without words has no such line. When the query has words and each has `whole_text`, a row of a file with text that has none of them in its text and that meaning did not find shall show "Its text has none of the words of your search." / "O texto deste arquivo não tem nenhuma das palavras da busca." in place of the snippet. When the final update says `no_word`, one line above the list shall say "No file has any word of your search." / "Nenhum arquivo tem alguma palavra da sua busca.", and with a filter "No file that your filters allow has any word of your search." / "Nenhum arquivo permitido pelos filtros tem alguma palavra da sua busca." The words are shown as `words` gives them, joined in the list format of the locale, and the line is part of the accessible description of the row. No surface shall show a score or a percentage of a result; the keys `preview.meta.relevance` and `search.result.score` leave the catalogs. | unit `a_row_names_the_words_it_lacks`; unit `a_row_found_by_meaning_says_so`; unit `a_hit_by_name_does_not_show_an_unrelated_text`; unit `a_list_without_any_word_says_so_first`; unit `no_surface_shows_a_score` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R140 | (ADR-0111) From the first list of a search on, every row of a file with text shall show the snippet of that update (SPEC-0002-R80), except one for which R139 has a sentence in place of it; a row of a file without text shows the sentence of R131. No row shall have an empty line of text: a hit of a file with text whose snippet is empty shall say "No passage of this file can be shown." / "Não é possível mostrar um trecho deste arquivo." | unit `a_row_has_its_text_line_from_the_first_list_on`; unit `a_version_number_keeps_the_snippets` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R141 | (ADR-0111) Each entry of `typed_filters` of the list on screen (SPEC-0002-R77) shall be a chip with the active chips of the filter bar, also while the bar is closed: "Type: {value}" / "Tipo: {value}", "Folder: {value}" / "Pasta: {value}", and for a date "{value}: {range}" in both languages, where the range has the words of the date chips of the filter bar (one day alone when the first and the last day are the same), with local days. Its remove control has the name of `search.filter.action.remove`. Removing a chip shall cut the bytes `start_utf8..end_utf8` from the text of the search that named it, make one space of each run of spaces, cut the ends, put the result in the field, and search again at once; an empty result empties the field. "Clear filters" shall remove the typed pieces too. While the list is old (R143) these chips are not shown. The tour shall add the tip `search.tour.tips.chips`: "Seeky shows each filter that it reads in your words as a chip; remove the chip to search without it." / "O Seeky mostra como marcador cada filtro que lê nas suas palavras; remova o marcador para buscar sem ele." | unit `a_typed_filter_becomes_a_chip`; unit `removing_a_typed_chip_removes_its_words`; unit `a_relative_date_becomes_a_chip_with_its_days` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R142 | (ADR-0111) The filter bar shall have no button that applies. A choice or a date applies when it changes; a typed field (extensions, subfolder, sizes) applies on Enter or when the focus leaves it. A value that R38 refuses shall be explained at its field, announced and associated (R41), and shall keep its predicate out of the search, both bounds of a pair in the wrong order; the search shall go on with the others, also while the person types. The chips of the bar shall show what the last search got. A day of a date field is a day of the computer: the lower bound is the start of that day, the upper bound the start of the next one, each with the offset from UTC that the computer has on that day. A filter from the history (R74) shall be sent as it is stored until the person changes a date; its field shows for the lower bound the local day of the instant plus 12 hours, and for the upper bound that of the instant minus 12 hours (in time zones 12 hours or more east of UTC an entry stored as days of UTC shows the next day). The key `search.filter.action.apply` leaves the catalogs. | unit `an_invalid_filter_says_so`; unit `a_valid_filter_applies_at_once`; unit `a_typed_search_goes_on_with_the_valid_filters`; unit `date_bounds_are_local_days`; unit `a_stored_utc_day_is_shown_as_the_same_day` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R143 | (ADR-0111) While the text of the field, its ends cut, or the filters differ from those of the search that made the list on screen, that list is old: its rows shall be dimmed with a theme token (their names keep the contrast of R58), the list shall have `aria-busy`, and nothing that counts or describes the old list shall be shown: the number of results, the counts of the filter report, the notices of R134 and R144, the line of R139 for no word, and "Show more". The dimming may begin up to 200 ms after the change, so that a quick answer does not make the list flicker; the rest holds from the change on. The list stops being old when the new search gives the first list that R22 takes, or when the text and the filters are those of the list again. Old rows still open, preview, and copy their file. When the new search fails or is refused, the rows stay old and the notice is shown. "No matches" and "Search stopped" shall leave as soon as the text changes, and an empty field shows no rows. | unit `old_rows_are_marked_until_the_first_new_emission`; unit `no_matches_leaves_with_the_text` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R144 | (ADR-0111) When the final update of the list on screen has `meaning` (SPEC-0002-R78), one line above the list, and above the empty state, shall say it: for `not_ready` the text of `search.status.semanticPending`, except when the text in files was not searched (R134); for `partial` "Not every file can be searched by meaning yet." / "Ainda não é possível buscar todos os arquivos pelo significado."; for `failed` "Search by meaning did not work this time." / "A busca por significado não funcionou desta vez." It is text, not a colour alone, opens no dialog, and is announced once with the number of results (R58). | unit `a_partial_index_is_announced_with_results`; unit `a_missing_meaning_is_said_above_results`; unit `a_failed_meaning_is_said_once` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R145 | (ADR-0111) Enter in the query field, and the Search button, shall start no session, once for one list, when the list on screen was made by a search that started by itself (live, "Show more", a filter, or a setting) and no earlier Enter kept it, it is that of the text, its ends cut, the filters, and the settings of this moment (result limit, reranking, offset from UTC; a list of "Show more" counts), the final update of its completed search is applied, no pass of the reranker is waiting, and that search either did not say `typing` (R135) or its `marks` have none with `start: true` (SPEC-0002-R76). Enter then records the search (R147) and changes nothing else. In every other case Enter searches at once, without `typing`: also when Enter, Retry, or the history asked for the list, or an earlier Enter kept it, so that files indexed in the meantime appear. From step S6.4 of plan `2026-12-25-search-ranking` on, R148 adds one case in which they start no session. | unit `enter_keeps_a_finished_list`; unit `a_second_enter_searches_again`; unit `enter_searches_again_after_a_word_counted_by_its_start`; from S6.4: R148 | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R146 | (ADR-0111) Below a final list of a completed search whose `depth.returned_hits` equals `depth.requested_hits`, while that number is below 50, one button "Show more" / "Mostrar mais" shall be reachable by Tab. It shall start a search with the same text and filters, without `typing`, and with the limit 50, the largest limit of an interactive search (SPEC-0002 §10.4.6). The rows of the list are not old while it runs. The focus goes to the result list, and the keyboard position stays on its document. A search with another text or other filters uses the limit of the setting again. | unit `show_more_searches_with_the_largest_limit`; unit `show_more_is_offered_only_for_a_full_list` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R147 | (ADR-0111) Every change of the text of the field, also to an empty one or to one that is held back, shall cancel every search that waits for its delay, the pass of the reranker among them; when the text is again that of the last search and its pass of the reranker was cancelled, that pass shall wait again. A search shall enter the history only when the person presses Enter or the Search button (also when R145 keeps the list), repeats it with Retry or from the history (R74), or opens, previews, reveals, or copies from one of its results, by the list, its menu, or the preview. The entry has the text and the filters of the search that made the result, never the text of the field. No time records a search. Each press of Enter records, also a second one for the same list; an action on a result records only a search that is not recorded yet. A copy made inside the sandboxed HTML preview is not seen by the application and records nothing. The rules of R75 about the enabled flag, the dialog that turns history off, and failures hold. | unit `half_typed_queries_stay_out_of_the_history`; unit `a_copy_records_the_search`; unit `an_old_timer_starts_nothing` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0014-R148 | (Plan `2026-12-25-search-ranking`, step S6.4) Enter in the query field, and the Search button, shall start no session while a session runs that has the text of the field, its ends cut, the filters, and the settings of this moment (R145), has no `stop_after`, and either did not say `typing` or has sent an update whose `marks` have none with `start: true`. That search goes on, its pass of the reranker included, and Enter records it (R147). The engine and the commands of the shell do not change. | unit `enter_does_not_start_a_running_search_again` | Implemented (plan `2026-12-25-search-ranking`) |
| SPEC-0014-R149 | (ADR-0122) While a lane reports `processor` (SPEC-0007-R76), its cell on the indexing surface (R35) shall show one badge, "CPU" or "GPU" in `en` and `pt`, right after the activity text of R102, or alone in the place of that line when there is none. Without the field, with `null`, or with an unknown value there shall be no badge. A localized sentence shall be its tooltip and its text for screen readers: `en` "This work runs on the processor (CPU). Settings > Diagnostics shows the model and the device." or "This work runs on the graphics processor (GPU). Settings > Diagnostics shows the model and the device.", `pt` "Esta etapa roda no processador (CPU). O modelo e o dispositivo estão em Configurações > Diagnósticos." or "Esta etapa roda no processador gráfico (GPU). O modelo e o dispositivo estão em Configurações > Diagnósticos." The badge is no control, it names no provider, model, or device, and the screen shall not work out its value from anything else. The counts, the rate, the estimate, and the activity text stay as they are. | unit `lane_badge_names_the_processor`; unit `no_badge_without_a_processor`; unit `an_unknown_processor_has_no_badge`; unit `the_badge_stands_alone_without_an_activity`; unit `the_badge_says_its_sentence_to_a_screen_reader`; `npm run i18n:check`; `npm run theme:check` | Implemented (plan `2026-12-27-cpu-or-gpu-badge`, S3.1, S3.2) |
| SPEC-0014-R150 | (ADR-0123, plan `2026-12-26-rebuild-damaged-index`) **Reason.** `await_engine_ready` shall reject with `{ code: "index-damaged", folders: string[] or null }` when the engine open failed on damage of the database (SPEC-0006-R82), where `folders` are the folders that a rebuild keeps and `null` means that they cannot be read, and with `{ code: "failed" }` for every other failure, a newer index, a held lock, and a denied access among them. Only `index-damaged` shall offer the action. **Command.** `rebuild_damaged_index` shall take one boolean, that the user agreed to start without folders, and no path. It shall be refused, with nothing changed, unless the startup gate failed with `index-damaged`; in the same step the gate goes back to starting, so a second call is refused and `await_engine_ready` of a window that reloads waits. It shall run on a worker thread and ask for no `State<Engine>`. It shall open the engine as the start does, and only when that fails on damage again run the rebuild of SPEC-0006-R82 and then open once more, in the same process; an index that opens is used as it is. The gate shall end ready, or failed with the reason of the last open. When the rebuild is refused or fails, or another process holds the index lock at the first of these opens, the command shall return one of `index-in-use`, `disk-full`, `folders-unreadable`, and `rebuild-failed`, and the gate shall go back to `index-damaged` with the folders as they are read now, or as they were when nobody can ask (a held lock), so the action stays. A missing marker is `rebuild-failed`. A call that the gate refuses returns `rebuild-refused`, which the surface shows nowhere, because its own state already stops a second call. **Surface.** For `index-damaged` the surface shall have the title "The search index is damaged." / "O índice de busca está danificado.", the text "Seeky can’t open it, but your files are not affected. Rebuild the index to use Seeky again." / "O Seeky não consegue abri-lo, mas seus arquivos não foram afetados. Reconstrua o índice para voltar a usar o Seeky.", and the button "Rebuild index…" / "Reconstruir índice…" next to the logs action. The button shall open the existing `ConfirmDialog`: the focus is on Cancel, Escape cancels, and Cancel calls no command and changes nothing. Its title is "Rebuild the search index?" / "Reconstruir o índice de busca?", its actions are "Delete and rebuild" / "Excluir e reconstruir" and "Cancel" / "Cancelar", and it shall also say "If this happens again, check the disk for errors." / "Se isso acontecer de novo, verifique se o disco tem erros." With folders, the dialog shall say "Seeky deletes the damaged index and your search history. Your folders then have to be indexed again. With many files this can take hours; keyword search comes back first. Your files on disk are not touched. Your settings and these folders are kept:" / "O Seeky exclui o índice danificado e o seu histórico de busca. Depois, suas pastas precisam ser indexadas de novo. Com muitos arquivos, isso pode levar horas; a busca por palavras-chave volta primeiro. Seus arquivos no disco não são alterados. Suas configurações e estas pastas são mantidas:", list at most ten of them, and then "and {count} more" / "e mais {count}"; an index that has no folder says "No folders" / "Nenhuma pasta" there. With `null` it shall say "Seeky deletes the damaged index and your search history. It can’t read the list of your folders or your settings. Add your folders again afterwards, and check your settings, including what Seeky should ignore. Your files on disk are not touched." / "O Seeky exclui o índice danificado e o seu histórico de busca. Ele não consegue ler a lista das suas pastas nem suas configurações. Depois, adicione suas pastas de novo e confira suas configurações, inclusive o que o Seeky deve ignorar. Seus arquivos no disco não são alterados." Only this second form calls the command with `true`. While the command runs, the surface shall say "Rebuilding the index…" / "Reconstruindo o índice…". A refusal shall show its sentence: `index-in-use` "Another program is using the index. Close that program and try again." / "Outro programa está usando o índice. Feche esse programa e tente de novo."; `disk-full` "The disk is full. Nothing was deleted. Free some space and try again." / "O disco está cheio. Nada foi excluído. Libere espaço e tente de novo."; `rebuild-failed` "Seeky could not rebuild the index. The details are in the local log." / "O Seeky não conseguiu reconstruir o índice. Os detalhes estão no registro local.". After `folders-unreadable` the dialog opens again, in its second form. After a success the surface shall call `await_engine_ready` again and mount the application in the same window. All of it shall exist in `en` and `pt`, in both themes, and work with the keyboard alone. In `pt`, the startup surface shall say "índice de busca" and "Iniciando o Seeky…". | unit `startup_gate_names_a_damaged_index`; unit `startup_gate_starts_again_only_for_a_rebuild`; unit `a_second_rebuild_call_is_refused`; unit `a_refused_rebuild_can_be_tried_again`; unit `a_window_that_reloads_waits_for_the_rebuild`; unit `an_index_that_opens_after_all_is_not_rebuilt`; unit `the_rebuild_command_is_refused_unless_the_index_is_damaged`; unit `every_failure_of_a_rebuild_has_its_code`, `a_panic_while_opening_settles_the_gate` (Rust); unit `a_damaged_index_offers_the_rebuild_in_en_and_pt`; unit `other_failures_do_not_offer_it`; unit `the_confirmation_names_the_folders_and_what_is_lost`; unit `the_confirmation_says_when_the_folders_cannot_be_read`; unit `cancel_changes_nothing`; unit `a_refused_rebuild_shows_its_reason`; unit `the_app_mounts_after_the_rebuild`; unit `only_the_second_form_agrees_to_start_without_folders`; `engine_gate_*` pass unchanged; manual startup matrix | Implemented (ADR-0123, plan `2026-12-26-rebuild-damaged-index`, S3.1 to S3.5); the manual check is open |
| SPEC-0014-R151 | (ADR-0124) The shell shall set the size, the position, and the maximized state of the main window while it is hidden: once in `setup`, before the frontend can show it, and again, for the monitors of that moment, right before each show that the shell does (tray, global shortcut, second start, and the fallback of R13). It shall do so on the main thread, together with the show. It shall not touch a window that is already in its place, and shall never move or size a visible one. A hidden window that is maximized, and was closed to the tray so, is in its place. A hidden window that is minimized shall not be placed: it shall be shown minimized and then restored, so that no step shows it and hides it again. | unit `the_window_is_placed_before_it_is_shown`; unit `a_window_in_its_place_is_not_touched`; unit `a_visible_window_is_never_moved`; unit `a_window_closed_while_minimized_is_shown_before_it_is_restored`; unit `a_window_that_waits_to_be_maximized_follows_the_screens`; manual check: the first opening after a sign-in, and reopening from the tray a moved, a maximized, and a minimized window, without a jump | Implemented (plan `2026-12-27-window-size-and-position`) |
| SPEC-0014-R152 | (ADR-0124) With nothing remembered, the main window shall open with an inner size of 1280 × 860 logical units, made smaller so that its outer size is at most 85% of the work area on each axis, but never below 1000 × 680, in the center of the work area of the main screen. A work area that cannot hold the minimum size gets the window at its top left corner. | unit `the_first_opening_is_the_default_size_in_the_center`; unit `the_first_opening_leaves_room_on_a_small_screen` | Implemented (plan `2026-12-27-window-size-and-position`) |
| SPEC-0014-R153 | (ADR-0124) The shell shall remember the inner size in logical units, the outer position, and whether the window is maximized, from the moves and changes of size of a visible window. A maximized window keeps the size and position it restores to; a minimized or hidden one, and a place that the shell set, change nothing. The window shall open there again, on the monitor that shows the largest share of it, made smaller or moved only as far as that work area needs (its invisible resize border may lie outside). A window at the top left corner of a work area that cannot hold the minimum size stays on that monitor. A window that is maximized on another monitor than its remembered position shall open maximized there, and restore to its size in the center of that work area. When no monitor shows any of it, it shall open with its size in the center of the main screen. With Wayland the compositor decides the position, and what the shell sets or keeps for it has no effect. | unit `a_place_is_always_inside_one_work_area`; unit `a_change_of_scale_keeps_the_logical_size`; unit `a_missing_monitor_sends_the_window_to_the_main_screen`; unit `a_window_snapped_to_an_edge_comes_back_there`; unit `a_maximized_window_keeps_its_normal_size`; unit `a_window_maximized_on_another_monitor_opens_there`; unit `a_move_in_the_middle_of_maximizing_is_not_a_place`; unit `a_minimized_or_hidden_window_is_not_remembered`; unit `a_place_made_smaller_does_not_replace_the_remembered_one`; unit `a_window_that_answers_later_does_not_replace_the_remembered_one` | Implemented (plan `2026-12-27-window-size-and-position`) |
| SPEC-0014-R154 | (ADR-0124) The remembered place shall be in `window-state.json` in `app_data_dir`, written with a temporary file and a rename when the window loses the focus or is closed to the tray, off the main thread, and when the app exits, before the engine closes. It is written only when it changed; no timer or polling shall serve it. The process shall end only after the last write. A file that is missing, broken, of an unknown version, or with an impossible size counts as nothing remembered, and a failed write shall change nothing else. The feature shall add no command, no webview permission, and no dependency. | unit `window_state_round_trips`; unit `a_broken_window_state_is_as_none`; unit `a_failed_write_does_not_stop_the_window`; unit `an_unchanged_state_is_not_written`; unit `the_last_place_is_written_before_the_app_ends`; inspection `no_new_capability_permission_is_added`; unit `api_surface_matches_the_command_inventory` | Implemented (plan `2026-12-27-window-size-and-position`) |
| SPEC-0014-R155 | The tray menu shall have **Add folder…** ("Adicionar pasta…"). A click shall show the main window and open the folder dialog of the system. A chosen folder shall be added like one from **Add folder** in Local Files, with the same messages, and Local Files shall show. A cancelled dialog shall change nothing. While a folder dialog to add a folder is open, another request shall open no second one. | unit `the_tray_adds_a_folder_through_the_folder_dialog`; unit `a_cancelled_folder_dialog_from_the_tray_changes_nothing`; unit `a_second_click_does_not_open_a_second_folder_dialog`; unit `tray_actions_parse_all_declared_menu_ids`; manual check in the native window | Implemented |
| SPEC-0014-R156 | The tray menu shall be in the language of the window (R3, R4). The window shall send `en` or `pt` with `set_tray_locale` when it loads, before the engine is ready and also after a start with `--autostart`, and after each change of the language; every item shall change at once, and the Pause/Resume item shall keep naming what a click does. If the call fails, the menu shall keep its text. | unit `the_tray_hears_the_language_at_the_start_and_after_a_change`; unit `tray_locale_takes_the_names_of_the_catalogs`; unit `pause_label_follows_the_language_and_the_mode`; manual check in the native window | Implemented |
| SPEC-0014-R157 | ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md)) A replaced OCR pack (SPEC-0013-R48) shall count as installed: Local Files shall not show the card for the first installation because of it. The page **Optional packs** shall say about the OCR pack whether it is installed, is being updated, or waits for an update, and in the last case shall have a button that starts the update now, also for a pack that this version of the app has refused. The list shall read its state again when the update begins and ends. A failed update shall show no error message, no card, and no notification. While OCR is off, or the runtime of the manifest is not installed, a replaced pack shall read as installed. The update and its button need no confirmation, unlike the installations of R64, because the user has asked for OCR before, and the user guide shall say that it happens and what it downloads. | unit `a_replaced_ocr_pack_shows_no_first_installation_card`; unit `the_packs_page_shows_the_state_of_the_ocr_update`; unit `the_update_button_starts_the_update`; unit `a_failed_ocr_update_shows_no_error`; manual check in both themes and both languages | Implemented (plan `2026-12-27-sumoocr-default`, S2.5) |
| SPEC-0014-R158 | When more than 10 searches are saved, the History list shall have a search field below it, beside Clear; with 10 or fewer there shall be no field and no filter. The field shall keep the entries whose query contains every word of its text, in any order, also as a part of a longer word, without regard to case or Latin accents. The order of R72 stays. The filter shall run in the window over the entries already loaded: it shall call no command, start no search, and write its text nowhere, and the text shall be discarded when the list closes or the field goes. The selected row shall be in view. The list shall keep its height while the number of matches changes. When nothing matches, the list shall say so. From the field, ArrowDown or ArrowUp shall move to the list, Enter shall activate the selected match (R74), and Escape shall close the list (R73). When the last match is deleted, focus shall go to the field, or to the list if the field is gone (the exception to R77). | unit `history_search_matches_parts_of_words_in_any_order`; component `history_search_shows_only_above_ten_entries`†; component `history_search_filters_the_list_without_the_engine`†; component `history_search_works_from_the_keyboard`†; component `deleting_a_match_keeps_the_history_search_usable`†; component `a_new_entry_brings_back_an_empty_history_search`†; component `escape_of_a_composition_keeps_the_history_open`†; manual check in both themes and both languages | Implemented |

## 4. Interfaces

### 4.1 Catalog files, keys, and messages

WP-7.1 adds these frontend-owned files (names are part of the contract):

```text
apps/desktop/src/i18n/locales/en.json
apps/desktop/src/i18n/locales/pt.json
apps/desktop/src/i18n/locale.ts
apps/desktop/src/i18n/messages.ts
apps/desktop/src/i18n/format.ts
apps/desktop/scripts/check-i18n.mjs
```

Both catalogs are strict JSON, imported into the local bundle. JSON has no
comments, functions, remote URLs, HTML message markup, or nested namespaces.
A key is a flat, dot-separated semantic identifier matching
`^[a-z][a-z0-9]*(?:\.[a-z][A-Za-z0-9]*)+$`. The first segment is one of
`common`, `window`, `nav`, `search`, `folders`, `settings`, `preview`,
`indexing`, `status`, or `errors`; later segments use lower camel case. Keys describe
purpose, not an English phrase, CSS class, or array position.

Examples: `search.input.placeholder`, `folders.root.action.remove`,
`settings.theme.option.system`, `common.action.dismiss`. Shared actions and
states use `common` rather than duplicates. Static backend labels and details
also have keys even when their translated value is the same technical name.

A value is either a nonempty string or a plural object with exactly the CLDR
categories needed by v1, `one` and `other`, each nonempty:

```json
{
  "common.action.dismiss": "Dismiss",
  "search.results.count": {
    "one": "{count} result · {elapsedMs} ms",
    "other": "{count} results · {elapsedMs} ms"
  }
}
```

```json
{
  "common.action.dismiss": "Dispensar",
  "search.results.count": {
    "one": "{count} resultado · {elapsedMs} ms",
    "other": "{count} resultados · {elapsedMs} ms"
  }
}
```

Plural selection uses one base key, never `key_one`/`key_other`. A plural call
requires an integer, finite, nonnegative `count`. Count zero is not a special
category: the result comes from CLDR (notably, `pt-BR` classifies zero as
`one`). Additional categories may be introduced only by a later spec version
that adds a language needing them.

Placeholders use `{lowerCamelCase}` and values are strings or numbers. React
renders the completed message as text; `dangerouslySetInnerHTML` is forbidden.
The same message in both catalogs has the same kind and plural categories, and
each corresponding form has the same placeholder set. Parity is per category:
English `one` and Portuguese `one` must match, but `one` and `other` within one
catalog may use different placeholders when grammar requires it.

The following types define the frontend boundary; `MessageKey` is derived from
the English catalog so nonliteral references remain type-checked:

```ts
import enCatalog from "./locales/en.json";

type CatalogLocale = "en" | "pt";
type LocalePreference = "system" | CatalogLocale;
type MessageValues = Record<string, string | number>;
type MessageKey = keyof typeof enCatalog;

interface I18n {
  readonly locale: CatalogLocale;
  t(key: MessageKey, values?: MessageValues): string;
  number(value: number, options?: Intl.NumberFormatOptions): string;
  dateTime(epochSeconds: number, timeZone?: string): string;
  date(epochSeconds: number, timeZone?: string): string;
  bytes(bytes: number): string;
}
```

`common.error.generic` is mandatory. During development, a missing key or
parameter also raises a developer diagnostic containing only the key/parameter
name. In production, §3 R5's generic fallback applies; a catalog without
`common.error.generic` is invalid and cannot pass CI. Diagnostics never include
document text, paths, queries, or user data.

### 4.2 Locale and formatting contracts

The persisted webview keys and values are:

| Key | Allowed values | Default / invalid value |
|---|---|---|
| `seeky.ui.locale.v1` | `system`, `en`, `pt` | `system` |
| `seeky.ui.theme.v1` | `system`, `light`, `dark` | `system` |
| `seeky.ui.previewWidth.v1` | Integer CSS pixels (R17) | `420`; clamped to §5.5 at use |
| `seeky.ui.searchLimit.v1` | Decimal integer from 10 to 50 (R113) | `24` |

The desktop stores these view preferences in webview `localStorage`. The
preference store keeps its current value in memory for the session when storage
is unavailable. Search sends the result limit using the existing session
request. Locale and theme are local to the shell.

The catalog locale and the formatting locale are deliberately separate:

| Catalog | `<html lang>` | `Intl` locale | Used for |
|---|---|---|---|
| `en` | `en` | `en` | Every English regional variant |
| `pt` | `pt-BR` | `pt-BR` | The shared Portuguese catalog; v1 uses Brazilian Portuguese number/date conventions |

`Intl.NumberFormat`, `Intl.DateTimeFormat`, `Intl.PluralRules`, and
`Intl.ListFormat` instances are cached by locale and options rather than
recreated for every result row. Their inputs/defaults are:

- General counts use grouping; page numbers and identifiers disable grouping.
  Scores use two fraction digits; elapsed milliseconds use a nonnegative integer
  followed by the locale-independent `ms` symbol inside a catalog message.
- `bytes` uses the existing binary thresholds (1024; B, KB, MB, GB), zero or one
  fraction digit below 10 above the byte unit and zero otherwise. Unit symbols
  come from `common.unit.byte`, `common.unit.kilobyte`,
  `common.unit.megabyte`, and `common.unit.gigabyte`; the number is localized.
  Nonfinite or negative values render `common.status.notAvailable`.
- `dateTime` uses `dateStyle: "medium", timeStyle: "short"`; `date` uses
  `dateStyle: "medium"`. Both consume Unix seconds and default to the user's
  local timezone. A nullable engine timestamp renders `common.time.never` only
  for `null`/`undefined`; epoch zero remains a valid timestamp. Tests inject a
  fixed timezone rather than depending on the runner timezone.
- Multipart indexing summaries are formatted as separately pluralized messages
  and joined with `Intl.ListFormat` using `type: "unit", style: "short"`, not
  English word order or hardcoded conjunctions.

### 4.3 Preference and theme modules

WP-7.2 adds:

```text
apps/desktop/src/theme/tokens.ts
apps/desktop/src/theme/theme.ts
apps/desktop/scripts/check-theme.mjs
```

```ts
import { light } from "./tokens";

type EffectiveTheme = "light" | "dark";
type ThemePreference = "system" | EffectiveTheme;

type SemanticToken = keyof typeof light;
type ThemeTokens = Record<SemanticToken, string>;

function resolveLocale(
  preference: LocalePreference,
  osLanguages: readonly string[],
): CatalogLocale;

function resolveTheme(
  preference: ThemePreference,
  osTheme: EffectiveTheme | null,
): EffectiveTheme;
```

`resolveTheme` returns an explicit preference unchanged; for `system` it returns
`osTheme`, with `light` as the deterministic fallback when neither the webview
nor Tauri can provide an OS theme. The Tauri adapter supplies OS information,
native setters, and subscriptions behind a small interface so pure preference
logic and native-call sequencing can be unit-tested with fakes. This is not the
WP-7.8 React component/IPC test suite.

### 4.4 Semantic theme tokens

`tokens.ts` exports `light` and `dark` objects with identical keys. It is the
single palette source for CSS variables, the contrast checker, and native
background colors. Palette literals (`#...`, `rgb(...)`, `rgba(...)`, and named
colors) are allowed there, not in component CSS. `theme.ts` applies the selected
object as `--color-<token>` custom properties, sets `data-theme` and
`color-scheme` on the root element, and uses the same `bg` value natively.

| Token group | Required tokens and roles |
|---|---|
| Surfaces | `bg` (root/native background), `panel`, `panelRaised`, `sidebar`, `preview`, `input`, `hover`, `selected`, `statusbar` |
| Borders/focus | `border`, `borderStrong`, `focusRing` |
| Text | `text`, `muted`, `subtle`, `placeholder`, `onAccent`, `onMark` |
| Accent/action | `accent`, `accentHover`, `accentText`, `accentSecondary` |
| Semantic states | `danger`, `dangerBg`, `warning`, `warningBg`, `success`, `successBg`, `info`, `infoBg` |
| Highlight/disabled | `mark`, `disabled`, `onDisabled` |
| Effects | `shadow` (exempt from contrast ratios, but still theme-specific) |

Every semantic foreground/background combination used by CSS is enumerated in
`check-theme.mjs`; an unlisted combination is not permitted. Alpha colors are
composited over their actual token backdrop before calculating contrast.
Gradients are checked at their lowest-contrast stop. Disabled text is exempt
from WCAG 1.4.3, but its state must remain distinguishable and is manually
inspected. No third high-contrast or custom theme is added by v1.

### 4.5 Tauri window integration and narrow capabilities

The current static values `"theme": "Dark"` and
`"backgroundColor": "#0f1216"` are removed. The main window configuration has
`"title": "Seeky"` (a brand-only startup title), omits `theme` so the native
window follows the OS, omits a fixed `backgroundColor`, and uses
`"visible": false` until initialization completes.

The shell places the hidden window in `setup`, before any step below can show it, and
again before each show of its own (R151 to R154, ADR-0124). The frontend only shows it.

Startup ordering is:

1. Read both preferences safely and resolve locale/effective theme.
2. While the window is hidden, apply `<html lang>`, root tokens/data attributes,
   the localized title, the native theme, and the native window/webview
   background. `index.html` also uses only `Seeky` as its static title, avoiding
   a second hardcoded English tagline.
3. Render the startup surface and show the window. The application mounts when
   `await_engine_ready` resolves; a failed engine open replaces the surface
   with the localized failure and the logs action (R125). If native
   synchronization rejects, retain the resolved web theme, record only a
   redacted developer diagnostic, and still show the window; initialization
   must never deadlock startup.
4. Subscribe to OS theme changes and, where the webview emits it,
   `languagechange`; subscriptions are idempotent under React StrictMode and
   are removed on teardown.

The Tauri JavaScript calls are `getCurrentWindow().setTitle(...)`,
`getCurrentWindow().setTheme(null | "light" | "dark")`,
`getCurrentWebviewWindow().setBackgroundColor(tokens[effective].bg)`, and
`getCurrentWindow().show()`. For `system`, native `setTheme(null)` restores OS
tracking; an override passes its explicit value. Initial web resolution uses the
`prefers-color-scheme` media query; if it has no usable result, the adapter
queries `getCurrentWindow().theme()`, then applies the `light` fallback. OS
events use both that media query and Tauri `onThemeChanged`, with duplicate
notifications harmless and the media query remaining the primary web source.

ADR-0006's core-only boundary remains. Only these narrow setters are added to
the existing main-window capability; no filesystem, opener, shell, store, or
new plugin permission is granted:

```text
core:window:allow-set-title
core:window:allow-set-theme
core:window:allow-set-background-color
core:webview:allow-set-webview-background-color
core:window:allow-show
```

### 4.6 Exempt and dynamic strings

The no-hardcoded-copy rule does not translate or alter the following data:

- `Seeky` and its brand mark; document titles, paths, filenames, extensions,
  queries, extracted snippets/content, and user-selected folder names;
- stable technical identifiers received from IPC (CPU, CUDA, NPU, ONNX Runtime,
  OpenVINO, BM25, model/device names and dimensions), file-format acronyms, SI
  symbols, punctuation-only separators, SVG path data, and internal enum values;
- text rendered by the OS inside native controls/dialogs.

Static technical labels still use catalog keys. Dynamic technical identifiers
may be displayed as identifiers, never interpolated into logs or treated as
translation keys. V1 does not introduce a hardcoded replacement for the current
`384-d`/`gety-embed-v0` fallback copy: absent engine details use
`common.status.notLoaded` or `common.status.notAvailable`; the indexing
explanation is model-neutral.

Engine payloads remain SPEC-0002-compatible. Raw `String(err)`,
`IndexHealth.last_message`, `last_error`, `details[]`, and
`IndexProgress.message` are diagnostic data, not translated UI. V1 shows a
localized message for the attempted operation, known localized state/phase, or
numeric issue count instead. Unknown `phase`/`matched` values use a localized
generic state or are not rendered as a tag; they are never echoed as English
copy. Full diagnostic presentation is deferred to WP-7.6.

### 4.7 Current user-facing string inventory

The tables below are the WP-7.1 migration checklist for `apps/desktop/src` and
the associated HTML/Tauri titles. English text in quotation marks is the
current source text or template, not a requirement to preserve awkward copy;
the key and parameter contract is normative. A plural key uses the message
object in §4.1.

#### Application, navigation, search, and preview

| Key | Current English text / dynamic template |
|---|---|
| `window.title` | “Seeky — local semantic search” (`index.html` and `tauri.conf.json`) |
| `common.brand.tagline` | “local semantic search” |
| `nav.search` | “Search” |
| `nav.folders` | “Local Files” |
| `nav.settings` | “Settings” |
| `common.inference.label` | “Inference” |
| `common.status.notLoaded` | “not loaded” |
| `common.status.notFound` | “not found” |
| `common.status.notAvailable` | Current em-dash fallback |
| `common.time.never` | “never” |
| `common.state.working` | “working…” |
| `common.state.applyingChanges` | “applying changes…” |
| `common.action.dismiss` | “Dismiss” (both banners) |
| `common.count.files` | “{count} file/files” (sidebar) |
| `common.count.chunks` | “{count} chunk/chunks” (sidebar/status bar) |
| `common.unit.byte` / `common.unit.kilobyte` / `common.unit.megabyte` / `common.unit.gigabyte` | “B”, “KB”, “MB”, “GB”, including “0 B” |
| `search.input.placeholder` | “Search keyword, phrase, or meaning…” |
| `search.input.action.clear` | Accessible name “Clear search” |
| `search.action.addFolder` | “Add folder” |
| `search.hero.kicker` | “PRIVATE · LOCAL · FAST” |
| `search.hero.title` | “Meet Seeky, your personal semantic file search.” (currently split by `<br>`) |
| `search.hero.body` | “Index your folders once. Then ask in plain language and get the passages that matter — with citations, on your machine.” |
| `search.hero.action.addFolder` | “Add a folder” |
| `search.hero.action.chooseBackend` | “Choose CPU / CUDA / NPU” |
| `search.hero.stats.filesIndexed` | “files indexed” |
| `search.hero.stats.semanticChunks` | “semantic chunks” |
| `search.hero.stats.activeBackend` | “active backend” |
| `search.status.searching` | “Searching…” |
| `search.results.count` | “{count} result/results · {elapsedMs} ms” |
| `search.status.noResultsYet` | “No results yet” |
| `search.mode.hybrid` | “hybrid BM25 + embeddings” |
| `search.mode.lexical` | “BM25 only” |
| `search.empty.title` | “No matches” |
| `search.empty.body` | “Try a broader phrase, or add and index another folder.” |
| `search.tag.semantic` | “semantic” |
| `search.tag.filename` | “filename” |
| `search.tag.bm25` | “BM25” |
| `search.result.page` | “p.{page}” |
| `preview.kicker` | “PREVIEW” |
| `preview.action.close` | Accessible name “Close preview” |
| `preview.action.openFile` | “Open file” |

The literal brand strings `s` and `seeky.` and dynamic result titles, paths,
extensions, snippets, scores-as-data, and backend identifiers are covered by
§4.6 rather than duplicated as translations. Page numbers still use §4.2
formatting. No score is shown (ADR-0111, R139).

#### Folder actions, notices, indexing summaries, and health

| Key | Current English text / dynamic template |
|---|---|
| `folders.dialog.addTitle` | Native dialog title “Add a folder to Seeky” |
| `folders.notice.addedWatching` | “Folder added. Watching for changes — index it to make it searchable.” |
| `folders.notice.addedWatchFailed` | “Folder added, but watching failed. Check Index health, then index it manually.” |
| `folders.notice.removed` | “Removed {folder} and its indexed documents.” |
| `folders.notice.watchResumed` | “Watching {folder} for changes.” |
| `folders.notice.watchPaused` | “Paused watching {folder}.” |
| `folders.notice.indexCancelled` | Current “Index cancelled after {files} files / {chunks} chunks.”; v1 uses a separately formatted `{summary}` |
| `indexing.progress.scanning` | “Scanning…” |
| `indexing.summary.updated` | “{count} updated” (plural message) |
| `indexing.summary.unchanged` | “{count} unchanged” (plural message) |
| `indexing.summary.chunks` | “{count} chunk/chunks” |
| `indexing.summary.skipped` | “{count} skipped” (plural message) |
| `indexing.summary.removed` | “{count} removed” (plural message) |
| `folders.eyebrow` | “INDEX” |
| `folders.title` | “Local Files” |
| `folders.description` | “Folders Seeky can watch and search. Nothing leaves this machine.” |
| `folders.action.add` | “Add folder” |
| `folders.empty.title` | “No folders yet” |
| `folders.empty.body` | “Add a folder to start building your local index.” |
| `folders.root.meta.documents` | “{count} document/documents” |
| `folders.root.status.indexed` | “indexed” |
| `folders.root.status.readyToIndex` | “ready to index” |
| `folders.root.action.pauseWatching` | Tooltip “Pause filesystem watching” |
| `folders.root.action.resumeWatching` | Tooltip “Resume filesystem watching” |
| `common.state.watching` | “Watching” |
| `common.state.paused` | “Paused” |
| `common.state.indexing` | “Indexing” |
| `folders.root.action.indexing` | “Indexing…” |
| `folders.root.action.reindex` | “Reindex” |
| `folders.root.action.index` | “Index” |
| `folders.root.action.remove` | Accessible name “Remove folder” |
| `folders.health.title` | “Index health” |
| `folders.health.noActivity` | “No indexing activity yet.” |
| `folders.health.action.cancel` | “Cancel” |
| `folders.health.state.idle` | “Idle” |
| `folders.health.watcher.label` | “Watcher” |
| `folders.health.watcher.watching` | “Watching {count} folder/folders” |
| `folders.health.pending` | “Pending changes” |
| `folders.health.lastIndexed` | “Last indexed” |
| `folders.health.skippedErrors` | “Skipped / errors” |
| `folders.health.processing` | “Processing” (the path remains dynamic data) |
| `folders.health.recentIssues` | “Recent extraction issues ({count})” |
| `folders.health.hint` | “Live changes are applied automatically. Use Reindex to pick up edits made while Seeky was closed.” |
| `folders.supported.title` | “Supported today” |
| `folders.supported.pdf` | “text + pages” |
| `folders.supported.docx` | “paragraphs” |
| `folders.supported.xlsx` | “sheet cells” |
| `folders.supported.pptx` | “slide text” |
| `folders.supported.text` | “plain text” |
| `folders.supported.html` | “readable text” |
| `folders.supported.code` | “source files” |
| `folders.how.title` | “How indexing works” |
| `folders.how.body` | “Seeky extracts text, chunks it, embeds every chunk with `gety-embed-v0`, and stores both BM25 and vector indexes in one SQLite file.”; v1 makes it model-neutral |
| `status.filesSearchable` | “{count} file/files searchable” |
| `status.indexingFolder` | “Indexing {folder}” |
| `status.watching` | “Watching” |

The format labels `PDF`, `DOCX`, `XLSX`, `PPTX`, `TXT / MD`, `HTML`, and `CODE`
are static technical labels and receive parallel `folders.supported.*.label`
keys even though their values need not change between locales. `Processing`,
`Watching`, and indexing status separators do not expose raw progress messages.

#### Settings, backends, and new preferences

> **Retired v1 keys.** The rows below describe the PoC 0.1.0 copy. The
> normative key table for this revision is §4.16 (v0.7), and the CUDA rows were
> retired with [ADR-0053](../adr/0053-webgpu-replaces-cuda.md) by R86; the
> "OpenVINO IR" row went with the bundled IR removal in WP-6.4, and
> `settings.backendNotes.body` is rewritten under R45. They stay here only so an
> older build can be read.

| Key | Current English text / dynamic template |
|---|---|
| `settings.eyebrow` | “INFERENCE” |
| `settings.title` | “Hardware & models” |
| `settings.backend.auto.label` | “Auto” |
| `settings.backend.cpu.label` / `settings.backend.cuda.label` / `settings.backend.npu.label` | “CPU”, “CUDA”, “NPU” |
| `settings.backend.auto.detail` | “CPU” |
| `settings.backend.cpu.detail` | “ONNX Runtime · uint8” |
| `settings.backend.cuda.detail` | “RTX / ONNX Runtime · FP16” |
| `settings.backend.npu.detail` | “Intel AI Boost · OpenVINO” |
| `settings.backend.auto.description` | “Uses the CPU. NPU and GPU run only when chosen explicitly until they pass validation.” |
| `settings.backend.cpu.description` | “Universal fallback. Smallest model, lowest memory.” |
| `settings.backend.cuda.description` | “Fastest path on NVIDIA GPUs.” |
| `settings.backend.npu.description` | “Low-power inference on Intel Core Ultra NPUs.” |
| `settings.backend.noticeReady` | “{backend} ready · {device}” |
| `settings.backend.noticeWebgpu.*` (v0.42) | where indexing and searches run after choosing WebGPU (R82) |
| `settings.backend.active` | “active” |
| `settings.backend.unavailable` | “unavailable” |
| `settings.engine.title` | “Active engine” |
| `settings.engine.backend` / `settings.engine.device` / `settings.engine.model` / `settings.engine.shape` | “Backend”, “Device”, “Model”, “Shape” |
| `settings.engine.empty` | “No engine loaded yet. Choose a backend or run a search/index.” |
| `settings.index.title` | “Index” |
| `settings.index.documents` / `settings.index.chunks` / `settings.index.embeddings` / `settings.index.roots` | “Documents”, “Chunks”, “Embeddings”, “Roots” |
| `settings.paths.title` | “Model paths” |
| `settings.paths.embeddingModel` | Current “Gety model”; v1 uses “Embedding model” |
| `settings.paths.openvinoIr` | “OpenVINO IR” |
| `settings.paths.pdfium` | “PDFium” |
| `settings.paths.database` | “Database” |
| `settings.backendNotes.title` | “Backend notes” |
| `settings.backendNotes.body` | “CUDA uses the FP16 Gety export and NVIDIA’s runtime. NPU uses the OpenVINO IR on Intel AI Boost. CPU uses the uint8 ONNX export. The first load compiles/loads the model and may take a few seconds.” |
| `settings.navigation.general` | Default Settings destination, “General” |
| `settings.locale.label` | New “Language” label |
| `settings.locale.option.system` | New “System default” option |
| `settings.locale.option.en` | New endonym “English” |
| `settings.locale.option.pt` | New endonym “Português” |
| `settings.theme.label` | New “Theme” label |
| `settings.theme.option.system` | New “System default” option |
| `settings.theme.option.light` | New “Light” option |
| `settings.theme.option.dark` | New “Dark” option |

The current hardcoded `384-d Gety embeddings` and status-bar `384-d` fallbacks
are intentionally not catalog entries; §4.6 defines their localized neutral
fallback. Engine-provided backend, device, model, shape, and path values remain
dynamic diagnostic identifiers, with full diagnostics/redaction deferred.

#### Operation errors and untyped dynamic diagnostics

The current `Document not found in the index.` becomes
`errors.document.notFound`. Each existing raw `String(err)` display is replaced
by its operation-specific key:

| Operation | Required key |
|---|---|
| Refresh/get status | `errors.status.refresh` |
| Search | `errors.search.failed` |
| Add folder/native dialog | `errors.folders.add` |
| Remove folder | `errors.folders.remove` |
| Pause/resume watching | `errors.folders.watch` |
| Start/reindex | `errors.indexing.start` |
| Cancel indexing | `errors.indexing.cancel` |
| Probe/choose backend | `errors.settings.probeBackend` |
| Load document preview | `errors.preview.load` |
| Open file | `errors.preview.open` |
| Unmapped translation/operation failure | `common.error.generic` |

`health.last_message`, `health.last_error`, `health.details[]`, and
`progress.message` have no fixed English inventory because they are arbitrary
backend strings. Their current render sites are covered by R8: use
`folders.health.noActivity`, `folders.health.state.*`,
`folders.health.recentIssues`, `indexing.progress.scanning`, another known
localized phase key, or `common.state.working`/`common.error.generic` as
appropriate. Raw extraction-detail list items are not shown as default v1 UI.

### 4.8 Shell boundary for v2: commands, events, and schema 2

v2 restates v1 §4.5's narrow boundary for the new command and event set. The
rule is unchanged: **the webview calls commands and listens to events; it never
touches SQLite, models, user files, or the filesystem.** A command body in
`apps/desktop/src-tauri` may map arguments, apply interactive supersession, run
the SPEC-0002 §10.4.5 forwarding loop, and translate a typed error into a typed
command error. It contains no ranking, filtering, snippet, coverage, provisioning,
provider-selection, or path logic (ADR-0015, SPEC-0002-R46).

#### 4.8.1 Command inventory

| Command | Status | Owner of the payload | Used by |
|---|---|---|---|
| `get_status` | v1, unchanged | SPEC-0002 §4.4 | v1 surfaces, Folders summary |
| `list_roots`, `add_root`, `remove_root`, `set_root_watching` | v1, unchanged | SPEC-0002 §4.4 | Folders |
| `start_index`, `cancel_index` | v1 façade, unchanged | SPEC-0007-R41 | Folders, manual reindex |
| `get_document` | v1, unchanged | SPEC-0002 §4.4 | Preview text |
| `open_document` | v1, unchanged | SPEC-0002 §5.4, ADR-0024 | Preview primary action |
| `search_documents` | v1, unchanged; retired from the search view by WP-7.3 and kept in the shell until the §10.5.9 item 7 removal is authorized | SPEC-0002 §4.4 | none after WP-7.3 |
| `start_search` | v2 (SPEC-0002-R46) | SPEC-0002 §10.4.1 | WP-7.3, WP-7.5 |
| `cancel_search` | v2 (SPEC-0002-R46) | SPEC-0002 §10.4.2 | WP-7.3 |
| `get_capabilities` | v2 (SPEC-0002-R46) | SPEC-0002 §10.4.2, SPEC-0013 §4.4 | WP-7.4, WP-7.6 |
| `config_snapshot` | v2 **projection** (addendum, §7.4 Q2) | `Engine::config_snapshot()`, SPEC-0002 §10.4.2 / §10.4.6 | WP-7.6 advanced diagnostics |
| `get_index_status` | v2 **projection** (addendum) | `Engine::index_control().status()`, SPEC-0007 §4.4 + `RootCoverage`, SPEC-0013 §4.4 + `Engine::cpu_stand_in()`, SPEC-0012-R70 | WP-7.4, WP-7.6 |
| `set_index_mode` | v2 **projection** (addendum) | `Engine::index_control().set_mode()`, SPEC-0007 §4.5, published by SPEC-0002-R49 | WP-7.4 |
| `reindex` | v2 **projection** (addendum) | `Engine::index_control().reindex()`, SPEC-0007 §4.5 | WP-7.4, WP-7.6 |
| `get_provider_diagnostics` | v2 **projection** (addendum) | `ProviderDiagnostics`, SPEC-0012 §4.3 (`ModelRegistry::provider_diagnostics()`), forwarded by the engine | WP-7.6 |
| `benchmark_providers` | v2 **projection** | `ProviderBenchmarkReport`, `Engine::benchmark_providers()` (SPEC-0012-R4, R5) | WP-7.6 / WP-7.12 |
| `reveal_document` | v2, shell-owned (addendum) | ADR-0006 pattern (§5.10) | WP-7.7 |
| `get_file_type_icon` | v0.10, shell-owned; takes an extension, never a path; projects no engine type | this spec, §4.18 (R88–R89) | WP-7.13 |
| `get_image_ocr`, `set_image_ocr` | ADR-0078 | `Engine::image_ocr()` / `Engine::set_image_ocr(bool)` (SPEC-0008-R33) | Settings (R99) |
| `get_exclusions`, `preview_exclusions`, `set_exclusions` | ADR-0101 | `Engine::exclusions()`, `Engine::preview_exclusions(change)`, `Engine::set_exclusions(change)` (SPEC-0007-R69, R70) | Local Files (R128), Settings (R129) |
| `get_preview_context`, `get_preview_info`, `get_preview_page`, `get_preview_page_highlights`, `get_preview_markdown`, `get_preview_html`, `get_preview_office` | v0.26 (ADR-0084) / v0.27 (ADR-0088) / v0.29 (ADR-0089) | `Engine::preview_text_context()`, `Engine::preview_info()`, `Engine::preview_page()`, `Engine::preview_page_highlights()`, `Engine::preview_markdown_source()`, `Engine::preview_html()`, `Engine::preview_office()` (SPEC-0002-R63–R68); `get_preview_page` fast-encodes RGB8 as `tauri::ipc::Response` PNG | Preview (R114–R123) |
| `await_engine_ready` | v0.35, shell-owned (ADR-0095); no engine type | the startup gate: resolves when the background `Engine::open` succeeded, rejects when it failed; from v0.52 with a typed reason (R150) | Startup surface (R125, R150): when a window loads, also after a reload, and again after `rebuild_damaged_index` returns |
| `rebuild_damaged_index` | v0.52, shell-owned (ADR-0123); takes one boolean and no path | `Engine::rebuild_damaged_index` (SPEC-0006-R82); returns nothing, or one stable code (R150) | Startup surface (R150), only while the gate failed with `index-damaged` |
| `set_tray_locale` | v0.55, shell-owned; no engine type | takes `en` or `pt` and sets the text of the tray menu; returns nothing (R156) | The language provider: when a window loads, and after each change of the language |
| `update_ocr_pack` | v0.57, `Engine::update_ocr_pack` | [ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), SPEC-0013-R50; returns when the update has ended. `get_capabilities` carries `ocr_update` (`running` or `waiting`; absent means none) and is read again after `capabilities-changed`, which the shell also emits when an update begins and ends | The page **Optional packs**: the update button (R157) |

Two commands are declared by [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) §5.1 rather
than by this spec, and are listed here only so the inventory matches the typed
client: `plan_first_run` returns the first-run default-set plan (per asset its
id, class, version, SPDX, bytes, and whether it is installed, plus the number
and bytes still to download), and `apply_first_run` installs the missing
assets. Both take no arguments, neither is part of the transport addendum
below, and their payload owner is SPEC-0013 §5.1.

Every command takes only identifiers and primitives — a `String` root/document
id, a query string, a limit, a filter object, an enum name. The v1 root commands
keep taking the single path the native dialog returned (`add_root`,
`start_index`), because that payload is frozen (v1 §4.5); **no v2 command takes a
path**, no command takes a document path, the folder filter carries a
root-relative prefix (§5.8), and no command returns a path it did not receive
from the engine's own payload.

`get_index_status` returns exactly the union of three published values:

```ts
type IndexStatusView = {
  status: IndexStatus;            // SPEC-0007 §4.4, unchanged
  coverage: RootCoverage[];       // SPEC-0013 §4.4, unchanged
  cpu_stand_in: "failed" | "slower" | "low_memory" | null; // SPEC-0012-R70, v0.40
};
```

Capabilities are **not** duplicated here: `get_capabilities` and
`capabilities-changed` are their only source (SPEC-0013-R18, SPEC-0002-R40), so a
capability never disagrees between two payloads. The same rule applies to the
provider snapshot: `get_provider_diagnostics` is the initial read and
`provider-diagnostics` is the push, and no other payload repeats a provider
field. `cpu_stand_in` is not one: it names a reason for the user and no provider, and
`get_index_status` is its only source. Neither is `processor` of a lane (v0.51, ADR-0122,
SPEC-0007-R76): it says CPU or GPU for the work in flight, and no provider, model, or
device.

**The addendum is exactly these eight items, and nothing else:**

| Kind | Item | Engine surface it projects |
|---|---|---|
| command | `config_snapshot` | `Engine::config_snapshot()` (v1.1, SPEC-0002 §10.4.2) |
| command | `get_index_status` | `Engine::index_control()` `status()` (SPEC-0002-R49 → SPEC-0007 §4.4) plus `RootCoverage` (SPEC-0013-R19) |
| command | `set_index_mode` | `Engine::index_control()` `set_mode()` (SPEC-0007 §4.5) |
| command | `reindex` | `Engine::index_control()` `reindex()` (SPEC-0007 §4.5) |
| command | `get_provider_diagnostics` | the `ProviderDiagnostics` snapshot of SPEC-0012 §4.3, forwarded by the engine from `ModelRegistry::provider_diagnostics()` |
| command | `reveal_document` | none — shell-owned file action, the sibling of `open_document` (ADR-0006); declared here because it is also a v2 transport addition |
| channel | `index-event` | `IndexControl::subscribe()` (`IndexerEvent`, SPEC-0007 §4.4) |
| channel | `provider-diagnostics` | `ProviderEventSink` (`ProviderEvent`, SPEC-0012 §4.3) |

The five `command` rows that name an engine surface are projections; the sixth
(`reveal_document`) is the shell's own narrow action and projects no engine type.

None of these items adds an engine method, engine type, or `EngineError`
variant; each carries an accepted value to the webview unchanged. If an engine
forwarding accessor named above is absent when its work package starts (the
provider snapshot forwarding is the only one in doubt), that command and the
requirement that consumes it stay `Open` until the accessor lands; the desktop
does not read the value any other way. Adding the eight items to SPEC-0002's
§4.4/§10.4.5 tables is a transport-only amendment recorded in §7.4 Q2 and in the
acceptance review; this spec does not edit SPEC-0002.

Deliberately **not** in the addendum, because the surface does not exist:

- `get_code_indexing` / `set_code_indexing` — no engine accessor and SPEC-0008-R6
  is still `Open` (§7.4 Q3). R63 stays blocked.
- a repair action — `Provisioner::repair` (SPEC-0013 §4.3, §5.4) has no
  engine/shell transport (§7.4 Q4). R61 stays blocked.
- a GPU-tier dismissal/acceptance action — `ProviderEvent::GpuTierOffered` is a
  push only, and the tier is post-1.0 (ADR-0025 item 8) (§7.4 Q4). R62 stays
  blocked.
- a pack plan/install action — `Provisioner::plan`/`apply` (SPEC-0013 §4.3) has
  no engine/shell transport (§7.4 Q4). R64 stays blocked.

#### 4.8.2 Event channels and schema 2

| Channel | Payload | Source | Versioning rule |
|---|---|---|---|
| `index-progress` | `IndexProgress` | SPEC-0002 §4.2 `EngineEvents` (frozen v1) | v1 shape; never extended, never read for translated copy (v1 R8) |
| `index-health` | `IndexHealth` | SPEC-0002 §4.2 `EngineEvents` (frozen v1) | v1 shape |
| `index-event` | `IndexerEvent` | SPEC-0007 §4.4 | unversioned enum; an unknown variant is ignored and recorded only as a redacted developer diagnostic (addendum channel) |
| `provisioning-progress` | `ProvisionEvent` | SPEC-0013 §4.5 | unversioned enum; same unknown-variant rule (engine forwarding pending, §7.4 Q4) |
| `capabilities-changed` | `CapabilityChanged` payload of `ProvisionEvent` | SPEC-0013-R18, §4.5 | unversioned; the desktop re-reads `get_capabilities` after it |
| `provider-diagnostics` | `ProviderDiagnostics` | SPEC-0012 §4.3 | `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` (currently 1); an unknown value hides the section's detail, never guesses a field (addendum channel) |
| search channel (`tauri::ipc::Channel<SearchUpdate>`) | `SearchUpdate` | SPEC-0002 §10.4.1 | payload unversioned; its `telemetry` is schema 2 |
| (not a channel) `EngineConfigSnapshot` | `EngineConfigSnapshot` | SPEC-0002 §10.4.6 | `schema_version = 2`, delivered through the `config_snapshot` command |

**Schema-2 rule.** `SearchTelemetry.schema_version` and
`EngineConfigSnapshot.schema_version` are the versioned v1.1 diagnostics that
SPEC-0002-R41/R42 declare. The desktop shall read both values and shall treat an
unknown value as "diagnostics unavailable in this build": the advanced
diagnostics section shows a localized notice and no field-by-field detail, and
the search view keeps rendering hits, stages, and filter counts, because none of
those depends on telemetry. The desktop shall never derive a `config_hash`, a
`ranking.sha256`, or a stage duration of its own, and shall never display a
telemetry or snapshot value as a quality or speed claim. The snapshot is fetched
only when the advanced diagnostics section is opened, not on startup and not per
search.

The `stage` field of an update serializes as `instant`, `hybrid`, `refined`, or
`reranked` (SPEC-0002 §10.4.1); the desktop maps those four strings to keys and
treats anything else as `search.stage.unknown` (R24).

#### 4.8.3 Webview capabilities

The capability file keeps the exact v1 §4.5 permission list:
`core:default`, the five narrow window/webview setters, and `dialog:default`.
v2 adds **no** permission: no `opener`, no `fs`, no `shell`, no `store`, no
`http`, no `process`, no `updater`. Opening and revealing are Rust commands
(ADR-0006, R52). The dialog plugin stays user-initiated only.

### 4.9 Frontend modules, pure logic, and view models

v2 adds these frontend-owned files. Paths and exported names are part of the
contract; everything under `src/search`, `src/preview`, `src/indexing`,
`src/provisioning`, and `src/settings` is pure TypeScript with no Tauri import,
so it runs under `node --test` (v1 §6.1's rule).

```text
apps/desktop/src/api/desktop.ts        the single IPC boundary (R53)
apps/desktop/src/api/types.ts          TS mirrors of the §4.8 payloads
apps/desktop/src/search/session.ts     session slot, sequence, stale discard (R21)
apps/desktop/src/search/emissions.ts   SearchUpdate -> ResultView (R19, R24, R25)
apps/desktop/src/search/selection.ts   keyboard model, anchor reconcile (R20, R28)
apps/desktop/src/search/filters.ts     FilterDraft <-> MetadataFilter (R37-R40)
apps/desktop/src/preview/segments.ts   snippet text + highlights -> segments (R49, R50)
apps/desktop/src/preview/locator.ts    Locator -> localized label (R51)
apps/desktop/src/indexing/status.ts    IndexStatus -> governor/lane view (R35)
apps/desktop/src/provisioning/status.ts ProvisionEvent -> progress view (R34)
apps/desktop/src/settings/diagnostics.ts ProviderDiagnostics -> rows (R43)
```

```ts
// search/session.ts
export type SessionSlot = {
  id: number;                 // SearchUpdate.session_id
  last_sequence: number | null;
  terminal: boolean;
};
export function acceptUpdate(
  slot: SessionSlot,
  update: SearchUpdate,
): { slot: SessionSlot; applied: boolean };

// search/emissions.ts
export type ResultRow = { key: string; hit: SearchHit; snippet: HitSnippet | null };
export type ResultView = {
  rows: ResultRow[];
  stage: Emission;            // "instant" | "hybrid" | "refined" | "reranked"
  sequence: number;
  took_ms: number;
  is_final: boolean;
  filter: FilterReport | null;
};
export function applyUpdate(previous: ResultView | null, update: SearchUpdate): ResultView;

// search/selection.ts
export type SelectionState = { selected: string | null; page_size: number; place: number | null };
export function moveSelection(state: SelectionState, rows: ResultRow[],
  key: "up" | "down" | "home" | "end" | "pageUp" | "pageDown"): SelectionState;
export function reconcileSelection(state: SelectionState, rows: ResultRow[], open: boolean): SelectionState;

// search/filters.ts
export type FilterError =
  | "empty" | "dateOrder" | "sizeOrder" | "extensionGrammar" | "folderPrefix";
export function toMetadataFilter(
  draft: FilterDraft,
): { ok: true; filter: MetadataFilter } | { ok: false; errors: FilterError[] };

// preview/segments.ts
export type Segment = { text: string; kind: "plain" | "exact" | "folded" };
export function toSegments(text: string, highlights: Highlight[]): Segment[];

// preview/locator.ts
export function locatorLabel(locator: Locator): MessageKey; // never derived from offsets

// indexing/status.ts
export function governorView(status: IndexStatus): {
  mode: "default" | "full_speed" | "paused";
  lanes: { pending: number; in_flight: number; failed: number; throughput: number }[];
  reconcile: ReconcileState;
};
// v0.18 (R101, R102): the status bar projection; laneView adds the
// lane's activity line. Pure, unit-tested, no state in App.tsx.
export function statusBarView(input: StatusBarInput): StatusBarView;

// provisioning/status.ts
export function provisionView(events: ProvisionEvent[]): {
  assets: { id: string; received: number; total: number; state: ProvisionAssetState }[];
};

// settings/diagnostics.ts
export function diagnosticRows(diagnostics: ProviderDiagnostics): DiagnosticRow[];
```

`applyUpdate` is total: it never throws, never reads a clock, never formats a
number for display (that stays in the existing `I18n` module), and returns a new
`ResultView` whose `rows` keep the order of `update.response.hits`. It attaches a
`HitSnippet` only where `hit_index` is in range (R50). It is the only place that
converts an engine payload into render data.

### 4.10 i18n key and message policy for v2

v1 §4.1 stays in force: flat JSON, `en` and `pt`, the same key grammar, per-message
English fallback, CLDR plurals through `Intl`, no HTML in messages, and
`npm run i18n:check` as the gate. v2 adds exactly two first segments to the
allowed set — `provisioning` and `notices` — for first-run/download/repair copy
and the third-party notices view. Every other v2 string uses an existing first
segment (`search`, `folders`, `indexing`, `settings`, `preview`, `status`,
`errors`, `common`, `nav`, `window`). No v1 key is renamed or removed.

Additional v2 rules:

1. One key per engine enum value, never a key per observed message: provider
   states, provider refusals, capability kinds, capability failure reasons,
   pause reasons, lane names, and locator kinds each get a
   `…state.<enumValue>`/`…refusal.<enumValue>` style key, and a test iterates the
   closed enum list so a new variant cannot ship untranslated (R43, R60).
2. Dynamic identifiers remain data (v1 §4.6): provider, model, device, shape,
   version, asset id, and root path are never interpolated into a message as
   translated words; they are placed in a parameterised message as values.
3. A stage, count, coverage, size, date, or duration is formatted through the v1
   `I18n` helpers (`number`, `bytes`, `dateTime`, `date`), never by string
   concatenation. Coverage uses `Intl.NumberFormat` with
   `style: "percent"` and at most one fraction digit.
4. Highlight text is never part of a message: the preview renders text nodes and
   styles them with semantic tokens (R49). A truncation marker is a message plus
   an accessible label, not an injected character in `SearchHit.snippet`.
5. Error copy names the operation and the next action in one sentence (vision
   §5.2) and never includes a typed error text, a path, or an asset path.

The table fixes the key names that more than one work package shares. The full
list is produced by each WP under these rules; a key not listed here is still
bound by the grammar and by rule 1.

| Key | en | pt |
|---|---|---|
| `search.stage.instant` | Instant | Imediato |
| `search.stage.hybrid` | Hybrid | Híbrido |
| `search.stage.refined` | Refined | Refinado |
| `search.stage.reranked` | Reranked | Reordenado |
| `search.stage.unknown` | Searching… | Pesquisando… |
| `search.status.searchingStage` | Searching ({stage})… | Pesquisando ({stage})… |
| `search.status.semanticPending` | Filename and keyword matches only. Semantic search is still preparing. | Somente nomes de arquivo e palavras-chave. A busca semântica ainda está sendo preparada. |
| `search.notice.busy` | Search is busy. Try again in a moment. | A busca está ocupada. Tente novamente em instantes. |
| `search.action.retry` | Try again | Tentar novamente |
| `search.error.sessionFailed` | The search could not finish. | Não foi possível concluir a busca. |
| `search.filter.extension.label` | File type | Tipo de arquivo |
| `search.filter.date.label` | Modified | Modificado |
| `search.filter.folder.label` | Folder | Pasta |
| `search.filter.size.label` | Size | Tamanho |
| `search.filter.action.clearAll` | Clear filters | Limpar filtros |
| `search.filter.action.remove` | Remove filter {label} | Remover filtro {label} |
| `search.filter.error.dateOrder` | The start date must be before the end date. | A data inicial deve ser anterior à final. |
| `search.filter.error.sizeOrder` | The minimum size must be smaller than the maximum. | O tamanho mínimo deve ser menor que o máximo. |
| `search.filter.report` | {examined} examined · {matched} matched · {returned} shown | {examined} examinados · {matched} correspondentes · {returned} exibidos |
| `search.filter.incomplete` | Lower-ranked matches may be missing. | Resultados menos relevantes podem estar ausentes. |
| `folders.coverage.label` | Semantic coverage | Cobertura semântica |
| `folders.coverage.counts` | {embedded} of {total} passages | {embedded} de {total} trechos |
| `folders.coverage.notReady` | Semantic search not ready | Busca semântica não disponível |
| `folders.coverage.complete` | Complete | Completa |
| `indexing.lane.pending` | Pending | Pendentes |
| `indexing.lane.inFlight` | In progress | Em andamento |
| `indexing.lane.failed` | Failed | Com falha |
| `provisioning.firstRun.note` | Search works now. Semantic search starts automatically when its files are ready. | A busca já funciona. A busca semântica começa automaticamente quando os arquivos estiverem prontos. |
| `provisioning.asset.downloading` | Downloading {asset} · {received} of {total} | Baixando {asset} · {received} de {total} |
| `provisioning.asset.verifying` | Verifying {asset} | Verificando {asset} |
| `provisioning.asset.installed` | {asset} installed | {asset} instalado |
| `provisioning.action.repair` | Repair | Reparar |
| `provisioning.error.offline` | You appear to be offline. Try again when the connection is back. | Você parece estar sem conexão. Tente novamente quando a conexão voltar. |
| `provisioning.error.checksum` | A downloaded file does not match its checksum. Repair to continue. | Um arquivo baixado não corresponde ao seu checksum. Repare para continuar. |
| `provisioning.error.insufficientSpace` | Not enough free disk space. Free {required} and try again. | Espaço em disco insuficiente. Libere {required} e tente novamente. |
| `settings.navigation.diagnostics` | Diagnostics | Diagnósticos |
| `settings.diagnostics.unsupported` | These diagnostics come from a newer version of the engine. | Estes diagnósticos vêm de uma versão mais nova do motor. |
| `settings.diagnostics.indexHealthTitle` | Index health details | Detalhes da saúde do índice |
| `settings.diagnostics.indexHealthNote` | Why some files were partially indexed or not indexed. Everything else is still searchable. | Por que alguns arquivos foram indexados em parte ou não foram indexados. Todo o resto continua pesquisável. |
| `settings.diagnostics.indexHealthPartial` | Partially indexed: {count} file/files — {reasons} (plural message) | Parcialmente indexado/indexados: {count} arquivo/arquivos — {reasons} (mensagem plural) |
| `settings.provider.workload.query` | Query | Consulta |
| `settings.provider.workload.indexing` | Indexing | Indexação |
| `settings.provider.energyUnavailable` | Not measured | Não medido |
| `settings.packs.title` | Optional packs | Pacotes opcionais |
| `settings.packs.ocr.label` | Text in scanned documents (OCR) | Texto em documentos digitalizados (OCR) |
| `settings.privacy.title` | Privacy | Privacidade |
| `settings.privacy.body` | Everything stays on this computer: no account, no telemetry, no uploads. Only public, signed model files are downloaded. | Tudo fica neste computador: sem conta, sem telemetria, sem envios. Apenas arquivos de modelo públicos e assinados são baixados. |
| `notices.title` | Third-party notices | Avisos de terceiros |
| `preview.locator.page` | Page {page} | Página {page} |
| `preview.locator.slide` | Slide {slide} | Slide {slide} |
| `preview.locator.sheetCell` | Sheet {sheet}, cell {cell} | Planilha {sheet}, célula {cell} |
| `preview.locator.line` | Line {line} | Linha {line} |
| `preview.locator.region` | Region | Região |
| `preview.action.reveal` | Show in folder | Mostrar na pasta |
| `preview.truncation.leading` | Snippet starts earlier | O trecho começa antes |
| `preview.truncation.trailing` | Snippet continues | O trecho continua |

### 4.11 The two-theme rule for v2

Exactly two token sets stay the rule (v1 R10–R15, ADR-0012). v2 adds no palette,
no third theme, and no per-surface override:

- Components consume only `--color-<token>` variables produced by `theme.ts`; a
  new literal in component CSS fails `npm run theme:check`.
- If a v2 state needs a role the token set lacks, the token is added to **both**
  `light` and `dark`, its pairs are enumerated in `check-theme.mjs`, and both
  themes are inspected. The pairs v2 must add are: selected chip text on
  `selected`/`accent`, stage badge text on `panelRaised`, progress track and bar
  on `panel`/`accent`, notice text on `infoBg`/`warningBg`/`dangerBg`/
  `successBg`, listbox row text and marker on `selected` and `hover`, focused
  row indicator (`focusRing`) against `selected`, highlighted text on `mark`
  with `onMark`, and disabled text on `disabled`.
- Highlight rendering uses the `mark`/`onMark` pair for exact matches and the
  same pair with `accentText`-weighted decoration for folded matches; a folded
  highlight must remain distinguishable from an exact one without relying on
  colour alone (a dotted underline), so WCAG 1.4.1 is not violated.
- Both themes are a manual check for every v2 surface until WP-7.8's component
  tests exist; after that, the component tests render both themes and the manual
  matrix shrinks to native-window and screen-reader checks.

### 4.12 Keyboard and accessibility contract

| Surface | Roles and keyboard |
|---|---|
| Result list | one tab stop, `role="listbox"` with `role="option"` rows and `aria-activedescendant`; ArrowUp/Down, Home/End, PageUp/PageDown; Enter loads the preview (R28) |
| Query input | `role="searchbox"`; Enter submits; Escape clears the input when it is empty of a session, otherwise cancels the session (R22) |
| Filter chips | `role="list"`; each chip is a button with the localized remove name; Backspace removes the last chip while the filter row has focus; the clear-all action is a button (R41) |
| Stage/status line | `role="status"`, `aria-live="polite"`, announcing the stage and result count at most once per settled emission (R58) |
| Preview | `role="region"` with an accessible name; the v1 R17 splitter keeps `role="separator"` and its ARIA values; close returns focus to the results row that opened it |
| Settings pages | labeled secondary navigation with `aria-current`; focus moves to the page title on a destination change |\n| Diagnostics | disclosures (`aria-expanded`) over static tables; no focusable cell unless it is an action |
| Errors | `role="alert"` for a failed session or a provisioning failure, with the next action as the first focusable element (R59) |

Rules: no keyboard trap; focus is always visible in both themes; `prefers-reduced-motion: reduce` disables reorder transitions and progress animation; every icon-only action has a localized accessible name; and a removed row, a removed chip, or a closed dialog returns focus deterministically (R20, R59).

### 4.13 Performance expectations

The UI must not be the reason a stage feels slow, and it must never hide or
reorder an emission. These targets are **provisional diagnostics**, measured in
the implementing work package's report with `performance.mark`/`measure` around
the emission→paint path; none of them is a locked budget, and none of them is an
S*, I*, R*, or Q* row (SPEC-0002 §10.6.2 owns the latency budgets).

| ID | Target (dev machine, 50 hits) | Measured by |
|---|---|---|
| P-UI1 | received → list painted ≤ 16 ms, one frame | WP-7.3 report |
| P-UI2 | reorder with 30 % new hits ≤ 8 ms | WP-7.3 report |
| P-UI3 | no single main-thread task > 50 ms during a session | WP-7.3 report |
| P-UI4 | one 320-character snippet segmented ≤ 1 ms | WP-7.7 report |
| P-UI5 | 1,000 `index-event`/`provisioning-progress` events applied ≤ 16 ms total, no unbounded queue | WP-7.4 report |

Consequences that are requirements, not targets: no debounce or coalescing that
delays or merges an emission (R23); no per-hit IPC call (R19, R53); no scroll
jump or remount on update (R29); and no unbounded in-memory history of updates
(the desktop keeps the last applied `ResultView` and the session slot, R19, R21).

### 4.14 Testability before WP-7.8

WP-7.8 owns the IPC seam and the component suite, but WP-7.3–WP-7.7 must be
provable before it lands. The split is:

- **Unit-testable from the first commit of each WP**, with Node 24's `node:test`
  and no React renderer, because §4.9's modules are pure and take plain payload
  objects: `acceptUpdate`, `applyUpdate`, `moveSelection`,
  `reconcileSelection`, `toMetadataFilter`, `toSegments`, `locatorLabel`,
  `governorView`, `provisionView`, `diagnosticRows`. Their tests construct
  literal `SearchUpdate`/`IndexStatus`/`ProvisionEvent` values in the fixture
  style of `apps/desktop/tests/unit/` and assert view models, not DOM.
- **DOM-level behaviour is WP-7.8's, and only WP-7.8's.** The §6.1 rows marked
  `†` need a document, a key event, a focus ring, or a computed style; bare
  `node --test` cannot provide them, so those tests are written in WP-7.8 with
  the harness below, not earlier. Before WP-7.8, the manual matrix of §6.4 covers
  the same behaviour.
- **The WP-7.8 harness (dev-only dependencies).** `jsdom` (MIT) plus
  `@testing-library/react`, `@testing-library/user-event`, and
  `@testing-library/jest-dom` (all MIT), installed as `devDependencies` only and
  introduced by WP-7.8 in its own PR with the license check ADR-0022 requires.
  They never enter a production bundle. WP-7.8 also decides whether to run the
  DOM tests under `node --test` with a jsdom global or under a runner it adds;
  either way `npm run test:unit` stays the single entry point and the
  hardware-free suite stays the gate.
- **Manual-only until WP-7.8:** component rendering, focus order, live-region
  behaviour, native window and screen-reader checks. §6.4's matrix is mandatory
  and is not reported as an automated test.
- **WP-7.8 then adds** the fake transport, component tests (§6.1 v2 table), and
  the optional WebDriver smoke job (R56), and it converts the manual rows it can
  cover; the native and screen-reader rows stay manual.

The fake transport is one object satisfying `src/api/desktop.ts`'s interface,
returning fixtures and pushing fixture events. It is the only test seam; a test
never stubs a Tauri global.

### 4.15 Security: CSP and file actions

- **CSP (R57).** `tauri.conf.json` shall replace `"csp": null` with a policy
  whose minimum is: `default-src 'self'`; `script-src 'self'`; `style-src 'self'
  'unsafe-inline'` (React style attributes and Tauri's injected styles; inline
  **script** stays forbidden); `img-src 'self' asset: data:`; `font-src 'self'`;
  `connect-src 'self' ipc: http://ipc.localhost` (the Tauri IPC transport);
  `object-src 'none'`; `base-uri 'self'`; `form-action 'none'`;
  `frame-ancestors 'none'`. No `http:`/`https:` origin appears in a release
  policy. The Vite dev server origin belongs in the dev-only config
  (`tauri.linux.conf.json`/dev overrides), never in the shipped policy, and the
  dev exception is documented in the WP-7.9 report.
- **File actions (R52).** `open_document` and `reveal_document` are the only
  file actions, they take a document id, they resolve the path inside the shell
  from `Engine::document_path`, they reject an unknown or stale id before any OS
  call, they normalise Windows verbatim paths in one place, and they are tested
  with the existing `#[cfg(test)]` fakes. Source files and every non-allowlisted
  type are revealed, never opened (ADR-0024 decision 4).
- **No new network.** The desktop makes no request of its own; provisioning
  requests remain SPEC-0013's, made by the engine's provisioner. There is no
  telemetry client, no crash reporter, no update checker in the webview.

### 4.16 Opt-in WebGPU pack UI contract, shell projections, and `en`/`pt` keys (WP-7.12)

All WebGPU pack actions go through `apps/desktop/src/api/desktop.ts` (R53),
projecting the engine pack API (`crates/seeky-engine/src/provision_pack.rs`) and
the provider policy surface:

| Command (`src/api/desktop.ts`) | Engine surface it projects | Used by |
|---|---|---|
| `get_webgpu_pack_status` | Pack availability (platform/GPU eligible, installed, active in this process, download bytes, installed bytes, SPDX `MIT`, restart-pending flag) | R80, R81, R82, R83 |
| `install_webgpu_pack` | `Provisioner::install_webgpu_pack` (SPEC-0013-R41); progress streams over `provisioning-progress` | R81 |
| `remove_webgpu_pack` | `Provisioner::remove_webgpu_pack` (SPEC-0013-R41) | R81 |
| `benchmark_providers` | `Engine::benchmark_providers` (SPEC-0012-R4, R5); quick CPU-vs-WebGPU speed check that persists measurements for `Auto` | R43, R82 |
| `set_provider_policy` | Engine provider policy setter (`Auto`, `Cpu`, `WebGpu`) (SPEC-0012-R8, R12, R43) | R82 |
| `set_use_gpu_for_background_indexing` | `providers.use_gpu_for_background_indexing` setter (SPEC-0012-R9) | R83 |
| `dismiss_webgpu_pack_offer` | Persists dismissal of `ProviderEvent::GpuTierOffered` for `WebGpu` (SPEC-0012-R10) | R84 |

**Retired PoC keys and copy (R86):**
- Retire `settings.backend.cuda.label`, `settings.backend.cuda.detail`, and
  `settings.backend.cuda.description` (which described the frozen PoC path).
- Update `settings.backendNotes.body` to remove all references to "FP16 Gety
  export", "OpenVINO IR", and "uint8 ONNX export", replacing them with
  model-neutral copy (or retire the key if Settings v2 no longer renders that
  legacy block).
- Remove `"cuda_frozen"` from `apps/desktop/src/api/types.ts`,
  `apps/desktop/src/settings/diagnostics.ts`, and the `en`/`pt` catalogs.

**Normative `en` and `pt` catalog keys for WP-7.12 (all use existing first
segments `settings` and `provisioning`):**

| Key | en | pt |
|---|---|---|
| `settings.packs.webgpu.title` | GPU acceleration (WebGPU) | Aceleração por GPU (WebGPU) |
| `settings.packs.webgpu.description` | Run Seeky's existing models faster on your GPU. Search results do not change and no reindex is needed. | Execute os modelos existentes do Seeky mais rápido na sua GPU. Os resultados da busca não mudam e não é necessário reindexar. |
| `settings.packs.webgpu.downloadSize` | Download size: {size} | Tamanho do download: {size} |
| `settings.packs.webgpu.installedSize` | Installed size: {size} | Tamanho instalado: {size} |
| `settings.packs.webgpu.licence` | Licence: MIT | Licença: MIT |
| `settings.packs.webgpu.action.install` | Install GPU pack | Instalar pacote de GPU |
| `settings.packs.webgpu.action.remove` | Remove GPU pack | Remover pacote de GPU |
| `settings.packs.webgpu.status.installing` | Installing GPU pack… | Instalando pacote de GPU… |
| `settings.packs.webgpu.status.installed` | Installed | Instalado |
| `settings.packs.webgpu.notice.restartToCpu` | GPU pack removed. Restart Seeky to return to CPU. | Pacote de GPU removido. Reinicie o Seeky para voltar à CPU. |
| `settings.packs.webgpu.backgroundIndexing.label` | Use the GPU for background indexing | Usar a GPU para indexação em segundo plano |
| `settings.packs.webgpu.backgroundIndexing.hint` | Used on AC power only; on battery Seeky uses the CPU unless Full speed is active. | Usada somente na energia elétrica; na bateria o Seeky usa a CPU, exceto em Velocidade máxima. |
| `settings.packs.webgpu.offer.title` | GPU detected | GPU detectada |
| `settings.packs.webgpu.offer.body` | An optional WebGPU acceleration pack can speed up indexing and search without changing your results. | Um pacote opcional de aceleração WebGPU pode acelerar a indexação e a busca sem alterar seus resultados. |
| `settings.packs.webgpu.offer.action.openSettings` | Open Settings | Abrir Configurações |
| `settings.provider.option.webgpu` | WebGPU (any supported GPU) | WebGPU (qualquer GPU compatível) |
| `settings.provider.refusal.driverUnsupported` | The GPU driver is too old for WebGPU. Update your driver to use GPU acceleration. | O driver da GPU é muito antigo para o WebGPU. Atualize o driver para usar a aceleração por GPU. |
| `settings.provider.refusal.notPresent` | No compatible GPU was detected on this computer. | Nenhuma GPU compatível foi detectada neste computador. |
| `provisioning.error.webgpuPackUnavailable` | This platform has no WebGPU pack. Seeky will use the CPU. | Esta plataforma não tem pacote WebGPU. O Seeky usará a CPU. |
| `provisioning.error.webgpuPackIncomplete` | A required GPU pack file is missing or corrupt. Try installing again. | Um arquivo obrigatório do pacote de GPU está ausente ou corrompido. Tente instalar novamente. |

### 4.17 Search history UI contract and `en`/`pt` keys (WP-7.10)

v0.6 does not edit the catalog JSON files. The implementation adds the keys
below to both `en.json` and `pt.json`. They use the existing first segments
`search` and `settings` and the v1 §4.1 grammar. `{query}` and `{when}` are
placeholders; the query is user text, never a catalog lookup, and it is
rendered as a text node.

Commands, each one engine call (SPEC-0002 §11.4.5), are added to
`src/api/desktop.ts` and nowhere else:

| Command | Engine call | Used by |
|---|---|---|
| `record_search` | `record_search` | R75 |
| `list_search_history` | `list_search_history` | R72 |
| `delete_search_history` | `delete_search_history` | R77 |
| `clear_search_history` | `clear_search_history` | R77 |
| `search_history_enabled` | `search_history_enabled` | R75, R76 |
| `set_search_history_enabled` | `set_search_history_enabled` | R76 |

The commit policy is a pure module `apps/desktop/src/search/historyCommit.ts`.
It does not import Tauri, does not read a wall clock, and does not call
`start_search`. It has no timer and reads no clock: no time records a search
(R147, ADR-0111).

| Key | en | pt |
|---|---|---|
| `search.history.label` | History | Histórico |
| `search.history.empty` | No searches yet. | Nenhuma busca ainda. |
| `search.history.entryLabel` | {query}, {when} | {query}, {when} |
| `search.history.action.delete` | Delete search | Excluir busca |
| `search.history.action.clear` | Clear history | Limpar histórico |
| `search.history.clear.title` | Clear search history? | Limpar o histórico de busca? |
| `search.history.clear.body` | This deletes every saved search on this computer. | Isto exclui todas as buscas salvas neste computador. |
| `search.history.clear.confirm` | Delete history | Excluir histórico |
| `search.history.clear.cancel` | Cancel | Cancelar |
| `search.history.error` | Could not update search history. | Não foi possível atualizar o histórico de busca. |
| `search.history.search.label` | Search history | Buscar no histórico |
| `search.history.search.noMatch` | No matching searches. | Nenhuma busca encontrada. |
| `search.history.search.hint` | Enter searches again with the first match, and the arrow keys go to the list. | Enter busca novamente com o primeiro resultado, e as setas vão para a lista. |
| `settings.history.label` | Search history | Histórico de busca |
| `settings.history.switch` | Save searches on this computer | Salvar buscas neste computador |
| `settings.history.hint` | Saved on this computer only. Turning this off deletes the searches already saved. | Salvo somente neste computador. Desligar exclui as buscas já salvas. |
| `settings.history.disable.title` | Turn search history off? | Desligar o histórico de busca? |
| `settings.history.disable.body` | Search history stops now, and every saved search on this computer is deleted. | O histórico de busca para agora e todas as buscas salvas neste computador são excluídas. |
| `settings.history.disable.confirm` | Turn off and delete | Desligar e excluir |
| `settings.history.disable.cancel` | Cancel | Cancelar |
| `settings.history.error` | Could not update search history. | Não foi possível atualizar o histórico de busca. |

`settings.history.disable.body` is the confirmation ADR-0045 decision 6
requires: it says the existing entries will be deleted. `{when}` is the
string already produced by `dateTime`, not a second format.

### 4.18 File-type badge and OS icon contract (WP-7.13, Accepted v0.10)

**Badge families (R87).** `formatBadge(ext)` normalises the extension (trim,
strip leading dots, lowercase), returns `null` for an empty one, and otherwise
returns `{ label: EXT, tone }`:

| Tone | Token pair | Extensions |
|---|---|---|
| `danger` | `danger` on `dangerBg` | `pdf` |
| `info` | `info` on `infoBg` | `doc`, `docx`, `odt`, `rtf` |
| `success` | `success` on `successBg` | `xls`, `xlsx`, `ods`, `csv` |
| `warning` | `warning` on `warningBg` | `ppt`, `pptx`, `odp` |
| `neutral` | `muted` on `panelRaised`, `border` outline | everything else |

The label is a file-format acronym, which §4.6 exempts from translation. The
tones borrow the notice hues for their familiar format colours, not for their
notice meaning; the label, not the hue, carries the information. Adding a
family is a spec change; adding an extension to a family is too.

**Command (R88–R89).**

```rust
// apps/desktop/src-tauri/src/file_icon/mod.rs (shell-owned)
#[tauri::command]
async fn get_file_type_icon(extension: String) -> tauri::ipc::Response;
// Body: PNG bytes, or zero bytes for "no icon". Never an Err.
```

```ts
// src/api/desktop.ts
getFileTypeIcon(extension: string): Promise<Uint8Array>; // empty = no icon
```

- Input: the normalised extension; anything outside the SPEC-0002 §9.4.3
  grammar, or containing a path separator, `.`, `:`, or NUL, returns empty
  before any OS call.
- The OS call sits behind a `FileTypeIconProvider` trait in the shell
  (`fn icon_png(&self, ext: &str) -> Option<Vec<u8>>`), so cache, validation,
  and concurrency are tested with a fake provider and no OS.
- Windows: `SHGetFileInfoW(L"x.<ext>", FILE_ATTRIBUTE_NORMAL, …,
  SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX)`, then the system image
  list's extra-large (48 px) icon, converted to straight-alpha RGBA and encoded
  as PNG. `SHGFI_USEFILEATTRIBUTES` makes the shell resolve the type from the
  name alone; it reads the OS's file-type associations, never a user file. COM
  is initialised (apartment-threaded) on the worker thread that runs lookups.
  Lookups are serialised by one process-wide lock: the shell's icon cache
  intermittently fails (`SHGetFileInfoW` returns 0) when two threads make
  their first lookups at once, and lookups happen once per type (R89).
- macOS: `NSWorkspace.iconForContentType:` for
  `UTType.typeWithFilenameExtension:`, drawn at 64 × 64 px and encoded as PNG.
- Linux: no lookup in v0.10; the provider returns `None` (§7.7 Q1).
- Cache: a `Mutex`-guarded map from extension to `Option<Arc<[u8]>>`, at most
  256 entries; at the bound a new extension is looked up and returned but not
  stored. One in-flight lookup per extension (later callers await it).

**Webview (R90–R91).** `src/search/fileIcons.ts` holds
`Map<string, "pending" | "none" | string>` (the string is the `data:` URL),
exposes `iconFor(ext)` and `subscribe`, and is reset only by a restart. The
result row reads it through a hook and never awaits it. No new `en`/`pt` key
is needed: the icon is decorative and the badge label is exempt.

### 4.19 Readable provider diagnostics contract (WP-7.14, Accepted v0.11)

`diagnosticsView(diagnostics)` keeps its signature and adds `speed` and
`energyMeasured`; `chosen` entries gain `model`. `ProviderRow.measurements`
is removed (the records move to `speed`), and `ProviderRow` gains `inUse` and
`lastRefusal`. All values are engine values or message keys; the component
formats them with the `I18n` helpers.

```ts
type ChosenEntry = { model: string; workload: Workload; provider: string };
// model = `${model_id} · ${component}` from the latest ProviderSelected.

type SpeedCell = {
  provider: string;                       // providerLabel(), never translated
  latency: { p50_us: number; p95_us: number } | null;
  throughput: number | null;
  energy: number | null;                  // µJ per item, or null
} | null;                                 // null: no record (R94)

type SpeedLine = { workload: Workload; label: MessageKey; cells: SpeedCell[] };
type SpeedGroup = { model: string; lines: SpeedLine[] };
// model = `${model_id ?? revision} · ${variant_id}` (R93).

type DiagnosticsView = {
  rows: ProviderRow[];
  chosen: ChosenEntry[];
  offer: ProviderId | null;
  speedProviders: string[];   // providers with a shown record: providers[] order,
                              // then first record for an unlisted provider (R94)
  speed: SpeedGroup[];        // group order: first record in the stream
  energyMeasured: boolean;    // any record with a sample (R96)
};
```

Lines inside a group are ordered Query, then Indexing. The R93 label takes
the `model_id` of the latest `ProviderSelected` with that revision. `chosen`
has one entry per (`model_id`, `revision`, `component`, `workload`), in the
order that tuple was first selected, and the component renders one
`settings.provider.chosenByModel` line per entry. Helpers stay pure:
`latencyMs(us)` returns `us / 1000`; `latencyKey(latency)` returns
`settings.provider.latencySingle` when p50 equals p95, else
`settings.provider.latencyMs`.

New or changed `en` / `pt` keys:

| Key | en | pt |
|---|---|---|
| `settings.provider.state.inUse` | In use | Em uso |
| `settings.provider.lastRefusal` | Last refusal: {reason} | Última recusa: {reason} |
| `settings.provider.chosenByModel` | {model} — chosen for {workload}: {provider} | {model} — escolhido para {workload}: {provider} |
| `settings.provider.speedTitle` | Measured speed | Velocidade medida |
| `settings.provider.speedWorkload` | Workload | Tarefa |
| `settings.provider.latencyMs` | p50 {p50} ms · p95 {p95} ms | p50 {p50} ms · p95 {p95} ms |
| `settings.provider.latencySingle` | {value} ms | {value} ms |
| `settings.provider.energyUnavailable` (changed) | Energy: not measured | Energia: não medida |
| `settings.provider.energyNotMeasuredHere` | Energy use is not measured on this computer. | O consumo de energia não é medido neste computador. |

`settings.provider.chosen` and `settings.provider.latency` become unused and
are removed from both catalogs.

### 4.20 Scoped refusal contract (WP-5.12, Accepted v0.12)

```ts
type RefusalScope = {
  model_id: string; revision: string; component: string; workload: Workload;
};
// ProviderEvent: { provider_refused: { provider; reason; scope?: RefusalScope | null } }
// ProviderRefusal gains "not_measured" | "workload_split".
// PROVIDER_DIAGNOSTICS_SCHEMA_VERSIONS = [1, 2] (the supported set).
// ProviderDiagnostics gains first_seq: number (schema 2).

type RefusalLine = {
  scope: string | null;          // `${model_id} · ${component}`, or null
  workload: Workload | null;     // localized by the component
  reason: MessageKey;
};
// ProviderRow.lastRefusal (v0.11) is replaced by ProviderRow.refusals: RefusalLine[].
```

| Key | en | pt |
|---|---|---|
| `settings.provider.refusal.notMeasured` | Not measured yet | Ainda não medido |
| `settings.provider.refusal.workloadSplit` | Faster for only one workload; this model uses one provider for both | Mais rápido em só uma tarefa; este modelo usa um único provedor para as duas |
| `settings.provider.refusals` | Refusals | Recusas |
| `settings.provider.refusalScoped` | {scope} · {workload}: {reason} | {scope} · {workload}: {reason} |

`settings.provider.lastRefusal` (v0.11) is removed from both catalogs.

## 5. Behavior details

### 5.1 Locale resolution and changes

1. Parse the stored preference as an enum; any other value is `system`.
2. For an explicit `en`/`pt`, use it and ignore OS languages until the preference
   returns to `system`.
3. For `system`, iterate `navigator.languages` in order, falling back to
   `navigator.language` when the list is empty or unavailable. Canonicalize each
   candidate with `Intl.getCanonicalLocales` inside error handling, compare its
   lowercase base subtag, and select the first `pt` or `en`. Examples:

   | OS languages | Catalog / formatting locale |
   |---|---|
   | `["pt-BR", "en-US"]` | `pt` / `pt-BR` |
   | `["pt-PT"]` | `pt` / `pt-BR` (shared v1 Portuguese catalog) |
   | `["en-GB"]` | `en` / `en` |
   | `["fr-FR", "pt-BR"]` | `pt` / `pt-BR` |
   | `["fr-FR", "de-DE"]` | `en` / `en` |
   | empty, malformed, or unavailable | `en` / `en` |

4. A `languagechange` event recomputes only a `system` preference. There is no
   polling and no assumption that every webview emits the event; the next
   startup always recomputes it.
5. The Settings control displays `System default`, `English`, and `Português`.
   Changing it updates all rendered messages, accessible names, native titles,
   formats, and `<html lang>` before the next paint; no reload or engine call
   occurs.

Fallback is per message, not a wholesale switch after one missing translation.
English parameters are reused, including `count`, so fallback still selects the
English plural correctly. Parity failure is a developer/build error and must
not silently ship as a partially English Portuguese UI.

### 5.2 Theme state and native synchronization

`system` is the default. The effective web and native themes always derive from
the same preference and OS value. An OS event while in `system` recomputes and
applies tokens/background; an explicit override leaves the effective value
unchanged. Returning to `system` calls native `setTheme(null)` and immediately
resolves the current OS value rather than waiting for another event.

A theme change updates all semantic variables, native controls via
`color-scheme`, the Tauri native theme/background, and the root `data-theme`.
There is no timed animation requirement and no polling. Listener registration
and native calls are safe to repeat during development StrictMode setup.

### 5.3 Catalog parity CI

`npm run i18n:check` runs `node scripts/check-i18n.mjs` with Node 24 and no new
runtime dependency. It parses the real `en.json` and `pt.json`, rejects invalid
JSON/empty leaves, and compares:

1. exact flat key sets in both directions (missing and extra keys both fail);
2. string versus plural-object kind at every key;
3. exact plural-category sets and nonempty forms;
4. sorted placeholder sets for each corresponding message/form;
5. every literal `t("…")` reference against the English key set (TypeScript's
   `MessageKey` checks typed nonliteral references);
6. mandatory `common.error.generic` and the §4.1 key grammar.

The checker exits nonzero and prints only catalog keys and mismatch reasons,
never document/user data. `apps/desktop/package.json` exposes the script and the
CI frontend job invokes it on every pull request. Tests create synthetic catalog
fixtures in per-test temporary directories; they do not weaken or edit the real
catalogs to demonstrate failure.

### 5.4 Contrast calculation and inspection

`npm run theme:check` verifies identical token sets and evaluates the declared
pair matrix with the WCAG sRGB relative-luminance formula. It uses opaque,
composited colors and fails below 4.5:1 or 3:1 as assigned in §3 R14/R15; no
rounding up is allowed (for example, 4.499 fails 4.5). Black/white is a
known-answer test at 21:1. “Large text” follows WCAG: at least 24 CSS px for
regular weight or approximately 18.66 CSS px for bold; smaller text uses the
4.5:1 target.

Automated token checks complement, not replace, manual computed-style and focus
checks. V1 targets WCAG 2.2 AA Success Criteria 1.4.3 (Contrast Minimum) and
1.4.11 (Non-text Contrast), plus visible focus. It does not claim complete WCAG
conformance; the full accessibility pass, including screen readers and E2E, is
WP-7.8.

### 5.5 Resizable preview (R17)

Addendum accepted by the maintainer on 2026-11-27 (v0.2); it belongs to
WP-7.1. The separator
is a focusable `role="separator"` element with `aria-orientation="vertical"`,
a localized `preview.action.resize` accessible name, and `aria-valuenow`,
`aria-valuemin`, and `aria-valuemax` in CSS pixels. Bounds: at least 300 px
and at most 60% of the content area (never below the minimum); CSS applies the
same `clamp()`, so a window resize never needs a script. Dragging updates the
width live and persists it on release. `ArrowLeft`/`ArrowRight` widen/narrow by
16 px, `Home`/`End` jump to the minimum/maximum, and a double click restores
420 px. A stored value that is not a finite integer of at least 300 is ignored.
Below 900 px the preview stays hidden as before. No engine call is involved.

### 5.6 Search session lifecycle in the UI

The desktop mirrors the SPEC-0002 §10.5.1 state machine without owning any of
it. What it holds is one session slot per active search:

```text
idle ──submit──> starting ──update*──> streaming ──final update──> settled
                    │                     │
                    ├─SearchBusy────────> idle (previous list kept, transient notice)
                    └─other error───────> idle (previous list kept, error + retry)
                                          └──cancel/Escape/new query──> cancelled
```

Rules:

1. **Submit** starts a new session (the engine supersedes the previous one,
   SPEC-0002-R33), sets the slot, and leaves the previous `ResultView` rendered.
   The list is replaced only by the new session's first update that has hits or
   is final; an empty non-final `Instant` therefore keeps the old list and shows
   the new session's searching state (R22, R25).
2. **Emission order is the render order.** `applyUpdate` is called for each
   update in arrival order and its output is rendered as is; the UI never sorts,
   re-scores, or merges (R19). SPEC-0002 §10.5.5 states why: a hit's score is
   normalized over the list of its own emission, so it can change between
   emissions, and only the final emission's scores are comparable.
3. **Identity, not index.** Rows are keyed by `(doc_id, chunk_id)`; selection and
   focus are keyed the same way, so `Hybrid` inserting hits above the current
   selection does not move the selection (R20).
4. **Stage narrative.** Each update shows its stage label, the cumulative
   `took_ms`, and the result count; `Reranked` is shown only when it arrives, and
   its absence is not an error (SPEC-0002 §10.5.2, ADR-0027). `is_final` is the
   only completion signal (R24).
5. **No speculative work.** The desktop does not request the next stage, does not
   poll, does not re-issue a slower query to "improve" a list, and does not cache
   a previous query's hits for reuse across sessions.
6. **Teardown.** Leaving the view, closing the window, or shutting down cancels
   the active session and drops the slot; no update arriving after that changes
   state (R21).

From plan `2026-12-25-search-ranking`, Wave 5, on (ADR-0111): rows, selection, and focus are keyed by `doc_id`
in place of rule 3 (R136, step S5.2), and the list kept by rule 1 is marked as old (R143, step S5.9).

### 5.7 Stale, superseded, cancelled, busy, failed

| Situation | Engine signal | Desktop behavior |
|---|---|---|
| A late update from a replaced query | `session_id` ≠ active | discard silently; no notice (R21) |
| A duplicate or out-of-order update | `sequence` ≤ last applied | discard silently (R21) |
| The user submits a new query | engine supersedes | previous list stays until the new session's first non-empty or final update; no error (R22, R25) |
| The user presses Escape | `Finished(Cancelled)` | keep the last list; show the idle state; no error (R22, R27) |
| Admission limit reached | `EngineError::SearchBusy` | keep the list, transient localized notice, no auto-retry (R26) |
| A required stage failed | `Finished(Failed{..})` | keep the last list, localized error + retry, never the error text (R27) |
| An optional stage degraded | `events[]` with a degraded entry | render the list; show the degraded note once in the stage line, not as an error (SPEC-0002-R35) |
| Provisioning/semantic not ready | `meaning` of the final update (SPEC-0002-R78) | keep search working; say it once above the list or the empty state (R25, R33, R144) |

The desktop never converts a `Cancelled` or `Superseded` outcome into an error,
never retries a failed session on its own, and never shows a modal for a
transient condition.

### 5.8 Filters

1. A chip carries exactly one predicate of `MetadataFilter`
   (SPEC-0002 §9.4.3): `extensions[]`, a `{after, before}` date pair, a
   `{root_id, relative_prefix}` folder, or a `{min_bytes, max_bytes}` pair.
   Multiple chips of the same kind merge into one predicate list — extensions
   are ORed and deduplicated and sorted, date and size keep one bound pair — and
   different kinds are ANDed by the engine, not by the UI (R37).
2. Validation happens in `toMetadataFilter` before the call (R38). The engine
   remains the authority: if it still rejects the request (for example a
   `MetadataUnavailable` predicate), the desktop shows the localized explanation
   and offers removal of that chip (R39).
3. Dates are chosen with a locale-formatted date input, converted to UTC
   nanoseconds at the boundaries of the day of the computer's time zone
   (inclusive start of day, exclusive start of the following day for an end
   date; R142), and never sent as a local string; sizes are entered in binary
   units and converted to exact bytes.
4. The folder predicate is a root chosen from `list_roots` plus a relative
   prefix inside it, picked with the native folder dialog or typed; the desktop
   normalises it to POSIX with a trailing slash, refuses a value outside the
   selected root, and sends only `{root_id, relative_prefix}` to the engine. The
   normalisation uses only data the engine already returned, so the engine never
   receives a webview-supplied absolute path.
5. Filters are **in memory only** (R41): they are not persisted, not restored on
   restart, and are cleared by the explicit clear-all action.
6. The v1.1 rule that `search_with` rejects interactive filters stays true
   because the desktop never calls `search_with` (R39).

### 5.9 Folders, coverage, provisioning, and the governor

1. **Roots.** The view renders the engine's roots and the engine's watch state
   (R31). Removing a root and adding one go through the v1 commands unchanged; a
   notices sentence states what happened, using the v1 catalog keys where they
   exist.
2. **Coverage.** v2 shows the per-root semantic coverage from `RootCoverage`
   (SPEC-0013 §4.4, R19): exact counts, a percent formatted for the locale, `1.0`
   for an empty root that holds indexed documents, "no documents indexed yet"
   for a root that holds none (v0.13), and the "not ready" state — not 0 % as a failure — when no
   semantic generation exists (R32).
3. **Lexical-first.** Nothing in the app gates on provisioning: a fresh install
   with no assets searches filename and lexical immediately (ADR-0018), the
   semantic state is stated once, and the first-run note says semantic search
   will start by itself (R33, `provisioning.firstRun.note`).
4. **Downloads.** Progress comes from `received`/`total` of the current asset, a
   resumed attempt continues from its offset, and a failure shows a localized
   reason derived from the typed `ProvisionErrorKind` (SPEC-0013 §5.6, R34). The
   repair control exists only once R61's surface lands; until then the failure
   state says what to do and offers no button that cannot work. No download
   starts because hardware was detected (ADR-0025 item 5).
5. **Governor.** Pause/Resume calls `set_index_mode`. Full speed is a toggle,
   pressed while `GovernorStatus.mode == full_speed`; pressing it again in that
   mode calls `set_index_mode("default")` and shows the engine's reply, so a
   user on a busy CPU is never stuck at full speed until the backlog drains. It
   reverts on `ModeChanged` (including the AC-power-loss transition of
   ADR-0025 item 4 and `full_speed_endedPowerLost` from v1 §7.3), is never
   written to storage, is never rendered as a disabled control, and says so
   while on battery (R35). Pause follows SPEC-0007-R1: it persists and
   survives a restart, and it never pauses search. The indexing and health surfaces
   omit a one-shot Cancel indexing action (R35).
6. **Health.** Counts and localized states only; a raw engine message is not
   translated and not echoed (R36, v1 R8).

### 5.10 Preview, highlights, locators, open versus reveal

1. Selecting a hit loads the preview from the hit already in the update — the
   snippet text and `HitSnippet` are in the payload, so no extra call is needed
   for the highlighted view. `get_document` is used only for the surrounding
   document text when the UI offers it, and it is not called for every row.
2. **Highlights.** `HitSnippet.highlights` are byte ranges into
   `SearchHit.snippet` (SPEC-0002-R39, SPEC-0011-R32). `toSegments` walks the
   string once by UTF-8 byte offsets, emits plain and highlighted segments, and
   drops any range that is empty, inverted, or out of bounds (R49, R50). No
   `dangerouslySetInnerHTML`, no `innerHTML`, no Markdown, and no re-flow: the
   text is rendered exactly as received, including newlines and tabs.
3. **Truncation.** A leading or trailing flag renders a marker element with the
   localized accessible label; the snippet string itself is untouched
   (SPEC-0011-R5).
4. **Locators.** `HitSnippet.locator` (SPEC-0011-R21) is rendered as a localized
   label by kind; the desktop never recomputes a locator from offsets and never
   shows a page number it inferred from the hit's `page` field when a locator is
   present.
5. **Open versus reveal.** The primary action calls `open_document`, which opens
   an allowlisted document and reveals anything else; the secondary action calls
   `reveal_document`, which always reveals. Both take only the document id
   (R52). "Open at locator" is offered only where the shell has a tested
   mechanism for that format; otherwise the document opens at the top and the
   locator label stays visible in the preview (R51, §7.4 Q7).
6. **Preview width.** v1 R17 and §5.5 are unchanged, including the keyboard
   resize and the persisted `seeky.ui.previewWidth.v1`.

### 5.11 Settings, diagnostics, notices, and packs

1. **Structure.** Settings opens in General from the main bar or tray. Its
   secondary navigation remains visible while the content scrolls. General,
   Search, Indexing, Performance, and Optional packs hold the settings, each
   named after its subject. Indexing and Optional packs have one group each and
   no heading below the page title. Diagnostics and About are for support and
   stand apart at the end of the bar.
   Diagnostics provides the local support actions first, then Index, Providers
   and devices, and Engine and paths disclosures. The Local Files shortcut
   opens Index. The speed-test results shortcut opens Providers and devices.
   Engine and paths reads its snapshot on expansion. Its full paths require
   explicit reveal on each visit. About shows the version, local privacy
   statement, and notices on request.
2. **Provider policy.** `Auto`, `CPU`, and each validated provider present on the
   machine; `Auto` describes itself as the fastest validated option for this
   computer rather than naming a fixed order (ADR-0025 item 2, v1 §7.3). A
   policy change applies to new sessions without a restart (SPEC-0012-R12).
3. **Diagnostics.** Rows come from `ProviderDiagnostics`
   (`PROVIDER_DIAGNOSTICS_SCHEMA_VERSION`): state, driver, `QueryLatency
   {p50_us,p95_us}` or `IndexingThroughput {items_per_second}`, energy per
   1,000 items or "not measured", the chosen provider per workload, and the
   refusal reason for every refused provider (R43). A refusal is an explanation,
   not an error state.
4. **GPU tier.** At most one dismissible offer per session, from
   `ProviderEvent::GpuTierOffered` (SPEC-0012-R10); nothing is downloaded, and
   dismissal persistence, the size/reindex-cost disclosure, and acceptance are
   R62, blocked because no setter or install transport exists (§7.4 Q4). The
   tier itself stays post-1.0 (ADR-0025 item 8).
5. **Notices.** The view renders the deterministic document of SPEC-0013-R26. It
   is compiled in or returned by the engine; the view adds no path, timestamp, or
   host data and needs no network (R45). The typed `get_notices` projection
   supplies that document to About.
6. **Optional packs.** OCR today, visual later: shown with size and licence, off
   by default, and absent from the list when the build has no such pack (R46,
   ADR-0023). Planning, downloading, installing, and removing a pack are R64,
   blocked on the provisioner transport (§7.4 Q4); no pack is installed by any
   path in v2 as it stands.
7. **Privacy.** A static localized statement of P3 with no switch (R47). There is
   no analytics, telemetry, crash-report, or update-check control, because none
   of those exists.

### 5.12 Error recovery matrix

Every failure the UI can show has one visible message, one next action, and a
defined focus destination (R59).

| Failure | Message key | Next action | Focus |
|---|---|---|---|
| `start_search` rejected (validation) | the filter-specific error (R38) | fix the chip | the offending control |
| `SearchBusy` | `search.notice.busy` | retry by submitting again | the query input |
| Session `Failed` | `search.error.sessionFailed` | `search.action.retry` | the retry button |
| `MetadataUnavailable` for a filter | `search.filter.*` explanation | remove that chip | the chip |
| Preview document missing or stale | `errors.preview.load` | reload the list / reveal | the preview close button |
| Open/reveal refused | `errors.preview.open` | try reveal | the action button |
| Provisioning failure | the typed reason key (R34) | `provisioning.action.repair` | the repair button |
| Unsupported diagnostics schema | `settings.diagnostics.unsupported` | none (informational) | the disclosure header |
| Indexing paused (disk, battery, user) | the pause-reason key | resume or free space | the pause control |

No path, document text, query, asset path, or engine error text appears in any
of these messages.

### 5.13 Opt-in WebGPU pack flow in Settings (WP-7.12, R80–R86)

1. **Visibility.** The "GPU acceleration (WebGPU)" row under Optional packs is
   rendered **only** when `get_webgpu_pack_status` reports an eligible platform
   (`windows`/`linux` + `x86_64`, or `macos` + `aarch64`) and a supported GPU
   present. On another platform/architecture or without a GPU, nothing is
   rendered (R80).
2. **Pre-install disclosure.** Before install, the row shows the exact
   formatted download and installed sizes, the SPDX `MIT` licence, and the
   plain statement that search results do not change and no reindex is needed.
   There is no vendor terms checkbox; Install is enabled immediately (R80).
3. **Install.** Clicking Install calls `install_webgpu_pack`. Live
   progress renders from `provisioning-progress` without blocking Search or
   Folders. When installation succeeds, the pack is usable at once: the
   desktop re-reads the status and `WebGPU` becomes selectable with no restart
   (SPEC-0012-R39 v0.8, R81).
4. **Remove and restart.** Clicking Remove calls `remove_webgpu_pack` and shows
   "Restart Seeky to return to CPU", keeping the CPU runtime and all indexes
   intact (R81).
5. **Provider override and background-indexing switch.** Once the pack is
   installed and a supported GPU is present, `WebGPU` appears in the provider
   policy selector (applying to new sessions without a restart, R82), and the
   "Use the GPU for background indexing" switch appears (default off, with its
   note, R83).
6. **One-time offer.** On `ProviderEvent::GpuTierOffered` for `WebGpu`, at most
   one dismissible banner links to Settings; dismissing calls
   `dismiss_webgpu_pack_offer` so it never repeats unless reset. Neither the
   banner nor hardware detection ever starts a download (R84).
7. **Errors and refusals.** Every refusal (`DriverUnsupported`, `NotPresent`,
   `LicenceRefused`, etc.) and provisioning error (`WebGpuPackUnavailable`,
   `WebGpuPackIncomplete`, `InsufficientSpace`, etc.) renders its localized
   `en`/`pt` key with an actionable next step and never echoes raw errors or
   paths (R85). No "AI" badge, GPU utilization meter, or decorative metric is
   rendered (ADR-0012, R86).

### 5.14 Search history on the Search view (WP-7.10, R72–R79)

The commit module is the only place that decides whether a session is
recorded. Its state is the enabled flag (`null` until
`search_history_enabled` returns), whether the turn-off dialog is open, and
which searches are recorded. A search is known by a number; the pass of the
reranker that follows a search has the number of that search. Events are
pure.

| Event | Effect |
|---|---|
| Flag still unknown, enabled is false, or the turn-off dialog is open | Record nothing, even when the engine flag is still enabled because the user has not confirmed. Do not delete entries. |
| Admitted by Enter, the Search button, or Retry | If enabled, the turn-off dialog is not open, and the query is non-empty, record once now. |
| Admitted by activating a history entry | If enabled and the turn-off dialog is not open, record once now (promotes/refreshes the entry in engine history, R74, SPEC-0002 R53). |
| Admitted by itself, or because filters or a setting changed | Do not record. An action on a result may record it later. |
| `start_search` rejected, busy, or not admitted | Do not record. |
| Enter or the Search button keeps the finished list (R145) | Record, if enabled and the turn-off dialog is not open. |
| A result is opened, previewed, revealed, or copied from, by the list, its menu, or the preview | If the search that made the result is not yet recorded, enabled, and the turn-off dialog is not open, record it once. |
| Time passes, or keystrokes that never admit a session | Record nothing. |

Recording calls `record_search` with the query and filters of that
`start_search` and does not trim them again. The desktop does not wait for
the call before applying search updates. A failure shows
`search.history.error` or `settings.history.error` and does not change the
result list.

The History disclosure on the Search view loads the list when it is opened
and after a successful record, delete, or clear. It does not poll and it
does not load while the user is typing. Empty history shows
`search.history.empty` and no rows. Each row shows the full query, wrapping,
not clamped to an ellipsis, plus `dateTime`. Two entries in the same
displayed minute stay two rows. With more than 10 entries the list has a
search field (R158).

The Settings switch reads the engine value when Settings opens. Opening the
turn-off dialog (`settings.history.disable.*`) stops recording immediately:
the desktop calls no `record_search` while the dialog is open, and it does
not delete. Cancel closes the dialog, leaves every entry, and resumes
recording. Confirm is the only path that calls
`set_search_history_enabled(false)`, which deletes the entries (SPEC-0002
R56). On calls `set_search_history_enabled(true)`. The privacy statement
(R47) is unchanged and does not contain this switch.

Delete of one row has no dialog (ADR-0045 requires the confirmation for
turning history off, not for one row). Clear has its own dialog
(`search.history.clear.*`) because it deletes every entry; that confirmation
is a choice of this draft (§7.6 Q2), and cancelling it deletes nothing.
Clear leaves recording on.

Neither dialog, nor the list, writes to `localStorage`. No new preference
key is added (R79).

### 5.15 File-type icons on result rows (WP-7.13, R87–R92)

1. An emission renders its rows immediately, each with its badge and the
   generic glyph.
2. For each distinct extension in the rows that `fileIcons.ts` has not seen,
   the webview marks it `pending` and calls `getFileTypeIcon` once. A page of
   50 hits with four types makes at most four calls, for the whole run.
3. The shell answers from its cache, or validates, looks up on the icon worker,
   caches the outcome, and answers. Bytes become a `data:image/png;base64,` URL
   in the webview; empty bytes or a rejection become `none`.
4. Every visible row with that extension swaps the glyph for the image in the
   same fixed tile (30 × 32 CSS px, the image drawn at 28 × 28 px; the
   up-to-64 px source keeps it sharp at 200 % scaling), and the tile drops its
   frame. The row does not move, resize, or re-announce; the live region
   (R58) is not touched.
5. A later search reuses the map; no extension is requested twice in one run.

Provisional expectation, measured in WP-7.13's report and not a gate: an
uncached Windows lookup takes at most 15 ms at P95 on the reference machine,
and the webview map stays under 2 MiB for 256 types.

### 5.16 Reading provider diagnostics (WP-7.14, R93–R97)

1. The provider cards keep their order and their identity lines (id, driver,
   library, "Chosen for"). Their pill follows R95; the measurement lines leave
   the cards.
2. Below the cards, "Measured speed" shows one small table per model group:
   the first column names the workload, then one column per provider id.
   With the embedder and reranker installed and the speed test run, the
   embedder group has a Query and an Indexing line and the reranker group a
   Query line, each with a CPU and a WebGPU cell.
3. A cell shows the latency or throughput of R97; an absent record shows the
   "not available" value. Energy follows R96; on Windows today, with no
   counter, one sentence under the section says so.
4. A new `provider-diagnostics` event re-derives the view; a newer record for
   the same tuple replaces its cell in place.
5. No line ranks the providers. Whether `Auto` uses an accelerator is the
   engine's decision against its `auto_min_improvement` margin. On schema 1
   the pill and "Chosen for" show the latest load, so right after a speed
   test they can name the test's last load until the next search or indexing
   reloads the embedder (§7.8 Q5).

## 6. Acceptance

### 6.1 Tests

Write these hardware-free tests before implementation and name/comment each
with its requirement ID. Pure locale, message, formatting, preference, native
adapter sequencing, token, and contrast logic is unit-testable immediately with
Node 24's built-in `node:test` runner and small fakes; no React renderer, model,
PDFium, GPU, NPU, or Tauri runtime is required. Pure TypeScript modules use
Node-compatible, erasable-only type syntax. Keep these tests outside the
frontend `tsconfig` application include when necessary, and add
`npm run test:unit` for `node --test` over them. React component tests with
mocked IPC are explicitly deferred to WP-7.8; until then, the manual matrix is
mandatory and is not represented as an automated component test.

| Test | Requirement IDs |
|---|---|
| `catalogs_have_identical_flat_keys_and_shapes` | R1, R9 |
| `literal_translation_references_exist` | R2, R9 |
| `catalog_values_are_nonempty_and_valid` | R1, R9 |
| `os_locale_prefers_first_supported_language` | R3 |
| `os_locale_maps_regional_variants_to_base_catalogs` | R3 |
| `os_locale_falls_back_to_english` | R3 |
| `invalid_stored_locale_uses_os_locale` | R3, R4 |
| `locale_override_persists_and_applies_without_reload` | R4 |
| `missing_pt_message_uses_english` | R5 |
| `missing_english_message_uses_generic_error_not_key` | R5, R9 |
| `parity_checker_rejects_missing_english_key` | R5, R9 |
| `plural_categories_come_from_intl` (en and pt-BR counts 0, 1, 2) | R6 |
| `plural_placeholders_match_across_catalogs` | R6, R9 |
| `interpolation_does_not_evaluate_markup` | R6 |
| `numbers_use_active_locale` (fixed `1234567.89` en/pt-BR examples) | R7 |
| `dates_use_active_locale_and_explicit_timezone` (fixed epoch, UTC) | R7 |
| `bytes_use_binary_units_and_locale_number` (0, 1024, 1536, invalid input) | R7 |
| `ipc_failures_map_to_operation_messages` | R8 |
| `unknown_progress_phase_uses_localized_generic` | R8 |
| `parity_checker_rejects_missing_extra_and_mismatched_keys` | R9 |
| `parity_checker_rejects_empty_messages` | R9 |
| `token_sets_have_same_semantic_keys` | R10 |
| `system_theme_changes_only_in_system_mode` | R11, R12 |
| `os_theme_resolution_has_deterministic_fallback` | R11 |
| `theme_override_persists_and_applies_without_reload` | R12 |
| `invalid_theme_falls_back_system` | R12 |
| `storage_failure_uses_in_memory_preferences` | R4, R12 |
| `native_theme_receives_null_for_system_and_explicit_override` | R13 |
| `native_background_matches_effective_background_token` | R13 |
| `initialization_failure_still_shows_window` | R13 |
| `contrast_black_white_is_21` | R14 |
| `text_token_pairs_meet_aa_in_both_themes` | R14 |
| `alpha_tokens_are_composited_before_contrast` | R14, R15 |
| `nontext_token_pairs_meet_aa_in_both_themes` | R15 |

The following manual checks are required until WP-7.8 adds component/E2E
coverage; both themes and both locales are exercised in each applicable row:

| Manual check | Requirement IDs |
|---|---|
| `localized_surfaces_have_no_hardcoded_copy`: Search, results/empty state, Local Files, health, Settings, Preview, notices, accessible names, native folder dialog/title | R2, R4, R8 |
| OS locale en, pt-BR, unsupported-only, and mixed unsupported/supported lists; each override and restart persistence | R3, R4 |
| OS light/dark at startup and live OS switching under `system`; Light/Dark override and restart persistence | R11, R12 |
| Native titlebar, window/webview background, first paint, native call rejection, and React StrictMode development startup | R13 |
| `focus_and_control_states_meet_contrast_targets`: keyboard focus, buttons, input, selected/hover states, meaningful icons, errors/notices, marks, placeholders, disabled controls; spot-check computed colors | R14, R15 |
| Portuguese expansion/wrapping at minimum window size, with no clipped action or unreadable ellipsis-only meaning | R2, R4, R14 |

Implementation PRs for WP-7.1/WP-7.2 also run the AGENTS.md §5 checks and
`npm run i18n:check`, `npm run theme:check`, and `npm run test:unit` from
`apps/desktop`. No hardware-dependent test is required.

#### v2 tests (WP-7.3–WP-7.9)

v2 keeps the v1 split: pure modules are unit-tested with Node 24's `node:test`
under `apps/desktop/tests/unit/` from the first commit of each work package
(§4.14), component tests arrive with WP-7.8, and the manual rows of §6.4 stay
mandatory until then. Fixtures are literal `SearchUpdate`, `IndexStatus`,
`ProvisionEvent`, `ProviderDiagnostics`, and `SearchHit`/`HitSnippet` values
committed beside the tests; no test starts an engine, opens a window, or stubs a
Tauri global. Each name below carries its requirement ID in the test name or a
doc comment.

`†` marks a DOM-level test: it needs a document, a key event, a focus ring, or a
computed style, so it is written in WP-7.8 with the `jsdom` + Testing Library
harness of §4.14 and does not run under bare `node --test` before it. Every
unmarked row is a pure-module test that must exist as soon as its work package
starts. Rows whose requirement is blocked are listed under "blocked rows" and
name the missing surface.

| Test | Requirement IDs |
|---|---|
| **WP-7.3** | |
| `search_view_uses_only_the_declared_commands` (inspection) | R18 |
| `no_new_capability_permission_is_added` (inspection) | R18, R52 |
| `update_replaces_the_full_list` | R19 |
| `a_row_is_keyed_by_its_document` | R19 |
| `list_is_never_sorted_by_score` | R19 |
| `selection_follows_the_same_hit_across_emissions` | R20 |
| `focus_survives_a_reorder`† | R20 |
| `scroll_anchor_survives_items_inserted_above`† | R20 |
| `removed_hit_leaves_no_row_selected_and_keeps_its_place` | R20 |
| `update_from_a_previous_session_is_discarded` | R21 |
| `non_increasing_sequence_is_discarded` | R21 |
| `update_after_a_terminal_outcome_is_discarded` | R21 |
| `new_query_supersedes_the_previous_session` | R22 |
| `previous_list_stays_until_the_first_non_empty_update` | R22, R25 |
| `escape_cancels_and_keeps_the_last_list` | R22 |
| `superseded_session_shows_no_error` | R22, R27 |
| `typing_does_not_start_a_session` | R23 |
| `every_emission_is_applied_exactly_once` | R23 |
| `emissions_are_applied_in_arrival_order` | R23 |
| `stage_label_follows_the_emission` | R24 |
| `completion_is_shown_only_after_the_final_flag` | R24 |
| `unknown_stage_uses_a_localized_generic` | R24 |
| `empty_instant_keeps_the_previous_list` | R25 |
| `final_empty_emission_shows_the_empty_state` | R25 |
| `pending_semantic_capability_is_explained_once` | R25, R33 |
| `search_busy_keeps_the_previous_list` | R26 |
| `search_busy_is_a_transient_notice_not_a_modal` | R26 |
| `search_busy_is_not_retried_automatically` | R26 |
| `cancelled_and_superseded_are_not_errors` | R27 |
| `failed_session_keeps_the_last_list_and_offers_retry` | R27 |
| `session_error_text_is_never_displayed` | R27 |
| `arrow_keys_move_selection_and_stop_at_the_ends` | R28 |
| `home_and_end_select_the_first_and_last_hit` | R28 |
| `page_up_and_page_down_move_by_the_visible_page` | R28 |
| `enter_loads_the_selected_hit_preview`† | R28 |
| `the_next_arrow_key_starts_from_the_place_of_a_lost_row` | R28 |
| `unchanged_rows_are_not_remounted`† | R29 |
| `container_scroll_offset_is_stable_on_reorder`† | R29 |
| `no_transition_animates_a_reordered_row`† | R29 |
| `only_documented_preferences_are_persisted` | R30, R41 |
| `query_and_paths_are_not_logged` | R30 |
| `notices_and_errors_contain_no_document_identifiers` | R30 |
| **WP-7.4** | |
| `root_rows_render_from_engine_data` | R31 |
| `root_watch_toggle_calls_set_root_watching` | R31 |
| `watch_state_comes_from_the_engine_reply` | R31 |
| `roots_are_published_before_slow_status`, `unloaded_folders_are_not_empty` | R31 (v0.36) |
| `coverage_uses_exact_counts`, `counting_coverage_shows_no_number`, `status_is_polled_often_while_counting` | R32 |
| `extraction_issues_are_left_out_while_counting` | R36 |
| `status_bar_embedding_while_counting_omits_the_percentage` | R101 |
| `coverage_without_a_generation_is_not_an_error` | R32 |
| `empty_root_coverage_is_complete` | R32 |
| `coverage_is_never_estimated` | R32 |
| `unindexed_root_is_not_reported_complete` | R32 |
| `complete_coverage_keeps_the_percentage_visible` | R32 |
| `search_is_available_while_semantic_is_not_ready` | R33 |
| `no_blocking_provisioning_wall` | R33 |
| `capability_change_updates_the_status_line` | R33 |
| `download_progress_uses_received_and_total` | R34 |
| `resumed_download_continues_at_the_recorded_offset` | R34 |
| `provision_failure_shows_a_localized_reason` | R34 |
| `lane_status_renders_pending_and_throughput` | R35 |
| `pause_and_resume_call_set_index_mode` | R35 |
| `indexing_controls_offer_pause_and_resume_without_cancel` | R35 |
| `mode_control_shows_the_engine_reply` | R35 |
| `full_speed_toggle_requests_default_when_active` | R35 |
| `full_speed_toggle_stays_enabled_while_active` | R35 |
| `full_speed_is_shown_only_while_the_engine_reports_it` | R35 |
| `mode_change_event_reverts_the_control` | R35 |
| `full_speed_is_never_persisted` | R35 |
| `full_speed_on_battery_is_stated` | R35 |
| `lane_eta_is_shown_only_when_the_engine_reports_it` | R35 |
| `lane_eta_is_never_computed_by_the_ui` | R35 |
| `lane_eta_rounds_up_and_never_counts_seconds` | R35 |
| `lane_eta_text_states_the_current_speed_in_both_locales` | R35 |
| `status_bar_reindex_names_the_root_only` | R101 (v0.18) |
| `status_bar_paused_is_neutral_with_remaining_count` | R101 (v0.18) |
| `status_bar_scanning_shows_the_checked_count` | R101 (v0.18) |
| `status_bar_fast_lane_shows_remaining_files` | R101 (v0.18) |
| `status_bar_ocr_shows_page_progress` | R101 (v0.18) |
| `status_bar_embedding_shows_truncated_coverage` | R101 (v0.18) |
| `status_bar_embedding_without_coverage_omits_the_percentage` | R101 (v0.18) |
| `status_bar_idle_shows_issue_or_searchable_count` | R101 (v0.18) |
| `status_bar_follows_the_state_order` | R101 (v0.18) |
| `status_bar_never_shows_a_path_or_unreported_count` | R101 (v0.18) |
| `verifying_pause_is_named`, `database_damage_has_its_own_copy` | R127, R101 (v0.36) |
| `switch_shows_pending_and_rolls_back`, `background_indexing_gpu_switch_shows_an_error_when_it_is_not_saved` | R126 (v0.36, v0.41) |
| `the_confirmation_names_the_number_of_files`, `a_subfolder_outside_the_folder_is_refused`, `an_unreadable_list_is_shown_as_an_error` | R128 (v0.39) |
| `taking_a_subfolder_off_the_list_asks_first` | R128 (v0.43) |
| `a_refused_pattern_shows_its_reason`, `the_patterns_confirmation_names_the_number_of_files`, `an_unsaved_pattern_draft_survives_a_change_of_page` | R129 (v0.39, v0.41) |
| `cpu_notice_names_the_reason`, `no_cpu_notice_without_a_stand_in`, `cpu_notice_ignores_an_unknown_reason`, `index_status_view_carries_the_stand_in` | R130 (v0.40) |
| `lane_view_maps_ocr_and_embedding_activity` | R102 (v0.18) |
| `lane_activity_line_keeps_the_engine_rate` | R102 (v0.18) |
| `health_renders_counts_not_raw_messages` | R36 |
| `extraction_issue_count_is_localized` | R36 |
| `raw_progress_message_is_not_shown_as_copy` | R36 |
| `skipped_reasons_are_counted_and_carry_localized_keys` | R36 |
| `health_reasons_are_localized_in_diagnostics` | R36 |
| `health_panel_hides_reason_breakdown` | R36 |
| `reindex_updates_health_without_a_restart` | R36 |
| **WP-7.5** | |
| `filter_chips_map_to_metadata_filter_fields` | R37 |
| `no_client_side_result_filtering` | R37 |
| `extension_values_are_normalized` | R37 |
| `invalid_date_range_is_rejected_before_the_call` | R38 |
| `empty_filter_is_not_sent` | R38 |
| `size_bounds_are_ordered` | R38 |
| `folder_prefix_is_posix_with_a_trailing_slash` | R38 |
| `filters_are_sent_on_the_session_command` | R39 |
| `search_with_is_never_used_by_the_desktop` | R39 |
| `metadata_unavailable_filter_is_explained_and_removable` | R39 |
| `active_chips_are_visible_and_removable`† | R40 |
| `filter_report_counts_are_localized` | R40 |
| `possibly_incomplete_shows_a_hint` | R40 |
| `chip_remove_is_keyboard_reachable`† | R41 |
| `filter_errors_are_announced_and_linked`† | R41 |
| `filters_are_not_persisted` | R41 |
| **WP-7.6** | |
| `advanced_diagnostics_are_behind_a_disclosure`† | R42 |
| `default_settings_view_shows_no_model_internals`† | R42 |
| `config_snapshot_is_read_through_the_command` | R42 |
| `diagnostic_paths_are_truncated_by_default` | R42 |
| `provider_state_and_refusals_are_localized` | R43 |
| `diagnostics_start_from_the_command_and_follow_the_channel` | R43 |
| `measurement_shows_p95_and_throughput_per_workload` | R43 |
| `unavailable_energy_is_stated_not_estimated` | R43 |
| `policy_change_does_not_need_a_restart` | R43 |
| `gpu_tier_offer_is_shown_once_per_session` | R44 |
| `gpu_tier_never_downloads_without_confirmation` | R44, R62 |
| `notices_view_renders_the_deterministic_document` | R45 |
| `notices_view_adds_no_paths_or_timestamps` | R45 |
| `notices_identifiers_are_not_translated` | R45 |
| `optional_packs_are_off_by_default` | R46 |
| `pack_entry_shows_size_and_licence` | R46 |
| `visual_pack_entry_is_absent_without_the_pack` | R46 |
| `privacy_statement_is_localized_and_static` | R47 |
| `no_telemetry_or_analytics_control_exists` | R47 |
| `settings_status_uses_the_shared_view_model` | R48 |
| `technical_identifiers_are_not_translated` | R48, R60 |
| **WP-7.7** | |
| `highlights_render_as_text_segments` | R49 |
| `no_markup_is_injected_by_the_preview`† | R49 |
| `truncation_markers_follow_the_flags` | R49 |
| `snippets_align_by_hit_index` | R50 |
| `invalid_ranges_drop_the_highlight_not_the_text` | R50 |
| `snippet_text_is_never_reflowed` | R50 |
| `locator_labels_are_localized_per_kind` | R51 |
| `locator_is_never_derived_from_offsets` | R51 |
| `open_at_locator_is_offered_only_where_supported` | R51 |
| `open_and_reveal_take_only_a_document_id` | R52 |
| `reveal_document_reveals_an_allowlisted_file_without_opening_it` (shell unit, `src-tauri`) | R52 |
| `no_opener_or_fs_permission_is_added` (inspection) | R52 |
| **WP-7.8** | |
| `components_do_not_call_invoke_or_listen` | R53 |
| `api_surface_matches_the_command_inventory` | R53, R18 |
| `fake_transport_satisfies_the_api_interface` | R53 |
| `engine_gate_shows_splash_until_ready` | R125 |
| `engine_gate_shows_error_on_failure` | R125 |
| `engine_gate_renders_the_startup_surface_in_portuguese` | R125 |
| `startup_gate_reports_ready_and_failure` | R125 |
| `pure_modules_own_computation` | R54 |
| `components_render_view_models_only` | R54 |
| `no_formatting_or_filtering_in_components` (inspection) | R54 |
| `search_view_renders_each_emission_from_a_fake_transport`† | R55 |
| `folders_view_renders_coverage_and_governor_states`† | R55 |
| `settings_view_renders_provider_diagnostics`† | R55 |
| `preview_renders_highlights_from_a_fake_transport`† | R55 |
| `component_states_render_in_both_locales`† | R55 |
| e2e script `apps/desktop/tests/e2e/smoke.mjs` (`npm run test:e2e`; dormant job): searches, opens the preview, switches theme and locale | R56 |
| **WP-7.9** | |
| `csp_is_not_null_and_allows_no_remote_origin` (inspection) | R57 |
| `csp_allows_no_unsafe_eval_or_inline_script` (unit over the parsed policy) | R57 |
| `results_announce_stage_and_count_politely`† | R58 |
| `focus_is_visible_in_both_themes`† | R58 |
| `dialog_focus_is_trapped_and_restored`† | R58 |
| `reduced_motion_disables_transitions`† | R58 |
| `landmarks_and_heading_order`† | R58 |
| `every_v2_action_is_keyboard_reachable`† | R59 |
| `error_focus_returns_to_the_originating_control`† | R59 |
| `every_error_state_offers_a_next_action` | R59 |
| `new_catalogs_pass_parity_and_key_grammar` | R60 |
| `no_new_palette_literals_outside_tokens` | R60 |
| `new_token_pairs_meet_aa` | R60 |
| **Blocked rows (R61–R64)** | |
| `repair_action_requests_a_repair_and_reports_the_outcome` | R61 |
| `search_stays_available_during_repair` (integration, SPEC-0013-R12) | R61 |
| `gpu_tier_dismissal_persists_through_the_engine` | R62 |
| `gpu_tier_confirmation_shows_size_and_reindex_cost` | R62 |
| `gpu_tier_accept_requires_explicit_confirmation` | R62 |
| `code_indexing_control_defaults_off` | R63 |
| `code_indexing_control_shows_the_engine_value` | R63 |
| `code_indexing_toggle_calls_the_engine` | R63 |
| `pack_install_requests_a_plan_before_downloading` | R64 |
| `pack_install_shows_remaining_bytes_and_licence` | R64 |
| `pack_removal_is_offered_for_an_installed_pack` | R64 |
| **WP-7.12 (v0.7 WebGPU pack in Settings)** | |
| `webgpu_pack_row_shown_only_on_supported_platform_with_gpu`† | R80 |
| `webgpu_pack_row_shows_size_mit_and_no_result_change`† | R80 |
| `webgpu_pack_row_has_no_vendor_terms_gate`† | R80 |
| `webgpu_pack_install_shows_progress`† | R81 |
| `webgpu_pack_installed_is_usable_without_restart_and_offers_remove`† | R81 |
| `webgpu_pack_remove_calls_engine_and_shows_restart_notice`† | R81 |
| `provider_override_includes_webgpu_only_when_pack_installed`† | R82 |
| `provider_override_switches_without_restart_notice`† | R82 |
| `webgpu_notice_says_where_each_task_runs`, `choosing_webgpu_never_answers_that_the_cpu_is_ready` | R82 (v0.42) |
| `background_indexing_gpu_switch_defaults_off_when_installed`† | R83 |
| `background_indexing_gpu_switch_calls_engine_and_explains_the_rule`† | R83 |
| `webgpu_pack_offer_shown_once_and_dismissal_persists`† | R84 |
| `webgpu_pack_offer_never_starts_download_directly`† | R84 |
| `webgpu_refusals_and_pack_errors_have_localized_en_pt_keys` | R85 |
| `driver_unsupported_refusal_shows_localized_guidance`† | R85 |
| `poc_cuda_and_fp16_gety_strings_are_retired` | R86 |
| **WP-7.10 (v0.6 search history)** | |
| `history_list_renders_query_and_local_time`† | R72 |
| `history_list_keeps_engine_order`† | R72 |
| `history_rows_are_not_grouped`† | R72 |
| `history_view_has_no_chart_count_or_suggestion`† | R72 |
| `typing_does_not_request_history_suggestions` | R72 |
| `history_list_renders_in_both_themes`† | R72 |
| `history_disclosure_is_a_keyboard_tab_stop`† | R73 |
| `history_arrows_home_end_and_page_move`† | R73 |
| `history_escape_closes_the_list_before_cancelling_search`† | R73 |
| `history_dialog_focus_is_trapped_and_restored`† | R73 |
| `history_queries_are_not_announced_on_the_search_status`† | R73 |
| `selecting_history_restores_query_and_filters_and_calls_start_search`† | R74 |
| `selecting_history_does_not_filter_results_locally` | R74 |
| `selecting_history_records_a_new_entry` | R74, R75 |
| `enter_records_once_on_admission` | R75 |
| `search_button_records_once_on_admission` | R75 |
| `retry_records_on_admission` | R75 |
| `whitespace_submit_records_nothing` | R75 |
| `typing_without_submit_records_nothing` | R75 |
| `filter_apply_records_only_on_an_action` | R75 |
| `open_or_reveal_records_an_uncommitted_submission` | R75 |
| `second_submit_of_the_same_query_records_again` | R75 |
| `failed_start_does_not_record` | R75 |
| `the_policy_starts_no_search_and_reads_no_clock` | R75 |
| `unknown_or_disabled_flag_does_not_record` | R75 |
| `turn_off_dialog_suppresses_recording_until_cancel` | R75, R76 |
| `history_switch_shows_the_engine_value`† | R76 |
| `turning_history_off_stops_recording_immediately`† | R76 |
| `cancelling_history_off_keeps_entries_and_resumes_recording`† | R76 |
| `confirming_history_off_calls_set_enabled_false`† | R76 |
| `turning_history_on_does_not_clear`† | R76 |
| `settings_has_no_history_retention_control`† | R76 |
| `delete_entry_calls_the_engine_and_removes_the_row`† | R77 |
| `history_delete_key_removes_the_active_entry`† | R73, R77 |
| `clear_history_asks_then_calls_clear`† | R77 |
| `cancelling_clear_keeps_the_entries`† | R77 |
| `delete_moves_focus_to_a_neighbour`† | R77 |
| `history_adds_no_local_storage_key` | R78, R79 |
| `history_commands_go_through_desktop_api` | R78 |
| `history_error_does_not_include_the_query`† | R78 |
| `history_strings_render_in_english_and_portuguese`† | R72, R78 |
| `history_adds_no_webview_capability` (inspection) | R78 |
| `restart_does_not_restore_a_query_or_filter_draft` | R79 |
| `history_restore_requires_activating_an_entry` | R79 |
| `history_adds_no_preference_key` | R79 |
| **WP-7.13 (v0.10 file-type badge and OS icons)** | |
| `office_families_get_their_conventional_tone` | R87 |
| `unknown_extensions_are_neutral` | R87 |
| `extension_is_normalised_before_lookup` | R87 |
| `empty_extension_renders_no_badge` | R87 |
| `icon_request_rejects_a_path_or_invalid_extension` | R88 |
| `icon_provider_receives_only_the_extension` | R88 |
| `failed_lookup_returns_empty_not_an_error` | R88 |
| `linux_has_no_icon_lookup` (Linux CI) | R88 |
| `windows_icon_for_txt_is_a_square_png_of_at_most_64_px` (Windows CI) | R88 |
| `macos_icon_lookup_uses_the_content_type_only` (inspection, macOS compile) | R88 |
| `icon_lookup_is_cached_per_extension` | R89 |
| `empty_outcome_is_cached_too` | R89 |
| `icon_cache_holds_at_most_256_entries` | R89 |
| `concurrent_requests_share_one_lookup` | R89 |
| `icon_is_requested_once_per_extension` | R90 |
| `empty_or_failed_icon_keeps_the_generic_glyph` | R90 |
| `icon_requests_go_through_desktop_api` | R90 |
| `result_row_shows_the_generic_glyph_until_the_os_icon_arrives`† | R90 |
| `os_icon_is_decorative`† | R90 |
| `os_icon_fills_the_fixed_icon_tile`† | R90 |
| `icon_cache_adds_no_storage_key` | R91 |
| `csp_policy_is_unchanged_by_icons` | R91 |
| `icons_add_no_webview_capability` (inspection) | R91 |
| `unsafe_is_confined_to_the_file_icon_module` (inspection) | R92 |
| `windows_icon_lookup_releases_its_handles` (Windows CI) | R92 |

| **WP-7.14 (v0.11 readable provider diagnostics)** | |
| `measurements_are_grouped_by_model_and_variant` | R93 |
| `newer_measurement_replaces_older_for_the_same_tuple` | R93 |
| `speed_group_is_labelled_with_engine_identifiers` | R93, R48 |
| `cpu_and_gpu_measurements_sit_side_by_side_per_workload` | R94 |
| `missing_measurement_is_stated_not_estimated` | R94 |
| `speed_view_computes_no_ratio_or_winner` | R94 |
| `provider_in_use_shows_in_use_over_a_refusal` | R95 |
| `refusal_without_a_current_choice_stays_the_state` | R95, R43 |
| `chosen_for_follows_the_latest_selection_per_model_and_workload` | R95 |
| `several_providers_can_be_in_use_at_once` | R95 |
| `energy_unavailable_everywhere_is_stated_once` | R96 |
| `energy_sample_is_shown_with_its_subject` | R96 |
| `unavailable_energy_is_stated_not_estimated` | R43, R96 |
| `query_latency_is_shown_in_milliseconds` | R97 |
| `equal_p50_and_p95_show_one_value` | R97 |
| **WP-5.12 (v0.12 scoped refusals, desktop half)** | |
| `diagnostics_schema_2_is_supported` | R98 |
| `schema_1_envelope_renders_its_refusals_unscoped` | R98 |
| `schema_2_merge_keeps_a_repeated_event_and_drops_overlap_by_sequence` | R98 |
| `provider_state_and_refusals_are_localized` | R99, R43 |
| `scoped_refusals_are_listed_per_scope` | R100 |
| `latest_refusal_per_scope_wins` | R100 |
| `unscoped_refusal_is_one_line` | R100 |
| **v0.21 onboarding calibration, live routing, and the non-regressing upgrade** | |
| `onboarding_inserts_calibrate_step_between_download_and_folder_when_gpu_unmeasured` | R105 (v0.21) |
| `onboarding_skips_calibrate_step_on_cpu_only_or_already_measured_host` | R105 (v0.21) |
| `onboarding_calibrate_step_is_skippable_and_displays_per_role_combo` | R105 (v0.21) |
| `settings_controller_refreshes_routing_on_rerank_ocr_policy_and_diagnostics_open` | R106 (v0.21) |
| `live_search_upgrade_waits_for_refined_and_never_regresses_to_instant` | R107 (v0.21) |

v0.11 claims no benchmark gate; it changes no engine behavior and no value
the engine reports.

The R88 OS tests are not hardware tests: they need only the OS of the CI
runner that already runs the hardware-free suite, so they are `#[cfg]`-gated
by target, not behind `hw-tests`. v0.10 claims no benchmark gate; it changes
no retrieval, indexing, or inference behavior.

v0.6 claims no benchmark gate. History does not change retrieval, indexing,
or the provisional P-UI timings. The manual two-theme and two-locale check
for this surface is WP-7.10's, recorded in §6.4, and is not a gate of this
draft.

A blocked row's tests are written with the row, not before the missing surface
exists: they exercise the desktop's own behavior over a fake transport, so they
can be green while the engine surface is absent, but the requirement stays
`Open (blocked: …)` and is not reported as `Implemented` until the surface lands
and the real path is exercised once.

Every v2 PR also runs the AGENTS.md §5 checks, `npm run i18n:check`,
`npm run theme:check`, and `npm run test:unit` from `apps/desktop`. No new
production dependency, model, or asset is required by v2; the only new
dependencies are WP-7.8's dev-only DOM libraries (§4.14), which need the ADR-0022
license note in that PR. A PR that needs anything else stops and reports (§4.8).

#### Settings navigation tests (v0.24, v0.41)

| Tests | Level | Requirements |
|---|---|---|
| `settings_open_on_general_from_the_bar_and_the_tray`, `each_setting_is_on_exactly_one_page` | UI, mocked IPC | R112 |
| `the_gpu_offer_shows_on_general_and_performance`, `the_gpu_offer_goes_away_once_the_pack_is_installed`, `the_packs_page_says_when_there_is_no_pack` | UI, mocked IPC | R44, R46 |
| `background_indexing_gpu_switch_is_on_performance`, `performance_shows_the_download_that_its_card_starts` | UI, mocked IPC | R81, R83 |
| `leaving_the_search_page_cancels_the_history_question` | UI, mocked IPC | R76 |
| `settings_navigation_keeps_primary_destinations_and_resets_to_general`, `about_section_shows_app_version_in_both_locales` | UI, mocked IPC | R42, R45, R47, R112 |
| `folders_index_health_links_to_diagnostic_details`, `health_reasons_are_localized_in_diagnostics` | UI, mocked IPC | R36, R112 |
| `speed_test_uses_compact_result_and_opens_provider_details`, `advanced_diagnostics_renders_all_four_roles_and_multi_gpu_list` | UI, mocked IPC | R103, R104 |
| `speed_test_does_not_name_a_gpu_for_a_cpu_only_report` | UI, mocked IPC | R103 |
| `advanced_diagnostics_marks_the_adapter_reported_for_an_active_role`, `advanced_diagnostics_reports_disabled_reranker_and_ocr_explicitly` | UI, mocked IPC | R104 |
| `advanced_diagnostics_does_not_match_independent_linux_inventory_and_vulkan_lists` | UI, mocked IPC | R104 |
| `advanced_diagnostics_are_behind_a_disclosure`, `diagnostic_paths_are_truncated_by_default` | UI, mocked IPC | R42 |
| `desktop_search_limit_defaults_to_24` + `desktop_search_limit_is_saved_and_applied_to_new_searches` + `desktop_search_limit_recovers_from_invalid_storage` + `desktop_search_limit_is_localized_in_portuguese` | UI, mocked IPC | R113 |

#### Preview rendering and highlight tests (v0.26)

| Tests | Level | Requirements |
|---|---|---|
| `preview_adapter_maps_extensions_including_tiff_and_bmp` | unit | R114 |
| `preview_details_header_starts_collapsed_and_toggles_full_metadata` + `preview_text_mode_renders_context_around_the_hit_marker` + `preview_modes_have_english_and_portuguese_strings` | UI, mocked IPC | R115, R116 |
| `preview_page_width_is_clamped_and_bucketed` + `preview_page_request_uses_the_hit_page` + `preview_page_cache_is_bounded_to_two_entries` | unit | R117 |
| `preview_page_controls_are_keyboard_accessible` + `preview_page_image_has_alt_text` + `preview_page_failure_keeps_the_text_preview` + `preview_modes_switch_without_losing_the_hit` + `preview_page_requests_go_through_desktop_api` | UI, mocked IPC | R117 |
| `preview_svg_overlay_uses_theme_tokens_and_survives_highlight_failure` + `preview_page_image_is_themed_without_hardcoded_colours` | UI, mocked IPC | R118 |
| `pdf_and_html_previews_ask_with_the_marks_of_the_search` | UI, mocked IPC | R118, R121 |
| `preview_commands_take_only_ids_and_primitives` + `preview_adds_no_capability_or_csp_source` + `preview_frontend_gzip_growth_stays_within_budget` + `preview_installer_growth_stays_within_budget` | inspection / unit | R119 |
| `preview_adapter_maps_markdown_and_html_extensions` + `markdown_preview_renders_gfm_tables_task_lists_and_code_blocks_safely` + `markdown_preview_renders_github_alerts_and_obsidian_callouts` + `markdown_preview_escapes_raw_html_and_blocks_remote_images` + `markdown_preview_highlights_folded_terms_across_inline_nodes` | UI / unit | R120 |
| `markdown_preview_marks_a_plural_and_no_part_of_a_word` | UI | R120 |
| `html_preview_renders_in_locked_sandbox_iframe_with_blob_fragment_and_revokes_url` + `html_preview_failure_falls_back_to_text_mode` + `html_preview_shows_external_resources_notice_with_open_action` | UI, mocked IPC | R121 |
| `markdown_and_html_modes_switch_to_text_without_losing_hit` + `preview_csp_adds_only_blob_frame_src_and_no_capabilities` + `markdown_and_html_preview_strings_exist_in_en_and_pt` | UI / inspection | R122 |
| `preview_adapter_maps_office_and_odf_extensions` + `office_preview_renders_document_headings_formatting_tables_and_images_safely` + `office_preview_renders_spreadsheet_tabs_sticky_grid_and_matched_row` + `office_preview_renders_presentation_slides_thumbnail_and_notes` + `office_preview_highlights_folded_terms_shows_truncation_and_falls_back_to_text` + `office_preview_strings_exist_in_en_and_pt` | UI / unit | R123 |
| `office_preview_marks_a_plural_and_no_part_of_a_word` | UI | R123 |

#### Typed health issue tests (v0.30)

| Tests | Level | Requirements |
|---|---|---|
| `folders_health_watcher_issue_uses_watcher_copy`, `folders_health_index_issue_uses_index_copy`, `degraded_health_state_is_neutral_and_distinct_from_index_issue`, `health_issue_body_names_the_recovery_action`, `health_issue_clears_after_recovery`, `raw_engine_error_is_not_rendered`, `diagnostics_lists_typed_issues`, `status_bar_distinguishes_watcher_and_index_issues`, `retry_action_restarts_watching`, `health_issue_keys_exist_in_en_and_pt`, `extraction_issue_count_uses_coverage_not_details` | UI, mocked IPC | R36 |

#### Windows GPU preference verification

| Test | Kind | Requirement |
|---|---|---|
| `gpu_picker_lists_detected_names_and_saves_a_pending_choice` | UI, mocked IPC | R124 |
| `linux_gpu_picker_lists_vulkan_names_and_saves_a_pending_choice` | UI, mocked IPC | R124 |
| `gpu_picker_can_reset_a_missing_preference` | UI, mocked IPC | R124 |
| `legacy_webgpu_pack_offers_only_automatic_selection` | UI, mocked IPC | R124 |
| `gpu_picker_rejects_a_stale_choice_token` | engine unit | R124 |
| `gpu_device_choice_omits_absent_inventory_index` | engine unit | R124 |

#### Tests for files without text, copies, and days (v0.45)

| Tests | Level | Requirements |
|---|---|---|
| `a_file_without_text_says_why`, `every_reason_has_a_sentence_in_both_languages`, `the_preview_of_a_file_without_text_shows_the_file` | UI, mocked IPC | R131 |
| `a_result_says_how_many_copies_it_has`, `the_copies_are_listed_with_their_folders`, `a_list_of_copies_says_when_it_is_cut` | UI, mocked IPC | R132 |
| `a_search_sends_the_offset_from_utc`, `a_date_word_without_a_value_holds_the_search` | UI, mocked IPC | R133 |
| `an_index_that_did_not_answer_is_named_once`, `an_exact_search_without_the_full_text_says_why_it_is_empty` | UI, mocked IPC | R134 |

#### Tests of what the screen says (v0.48)

| Tests | Level | Requirements |
|---|---|---|
| `a_better_passage_keeps_selection_and_preview`, `a_quick_list_without_the_document_keeps_its_preview`, `a_document_that_leaves_takes_its_preview_with_it`, `a_selected_copy_moves_to_the_row_that_holds_it` | UI, mocked IPC | R136 |
| `a_status_poll_does_not_scroll_the_preview`, `a_list_with_the_same_passage_does_not_scroll_the_preview`, `the_pdf_preview_asks_for_a_page_once`, `the_html_preview_reloads_only_for_new_marks_of_a_final_list` | UI, mocked IPC | R137 |
| `every_preview_opens_at_the_passage`, `a_markdown_passage_is_found_without_its_syntax`, `without_the_passage_a_preview_opens_at_the_first_mark`, `the_passage_is_found_by_the_shared_examples` | UI, mocked IPC | R138 |
| `a_row_names_the_words_it_lacks`, `a_row_found_by_meaning_says_so`, `a_hit_by_name_does_not_show_an_unrelated_text`, `a_list_without_any_word_says_so_first`, `no_surface_shows_a_score` | UI, mocked IPC | R139 |
| `a_row_has_its_text_line_from_the_first_list_on`, `a_version_number_keeps_the_snippets` | UI, mocked IPC | R140 |
| `a_typed_filter_becomes_a_chip`, `removing_a_typed_chip_removes_its_words`, `a_relative_date_becomes_a_chip_with_its_days` | UI, mocked IPC | R141 |
| `an_invalid_filter_says_so`, `a_valid_filter_applies_at_once`, `a_typed_search_goes_on_with_the_valid_filters`, `date_bounds_are_local_days`, `a_stored_utc_day_is_shown_as_the_same_day` | UI, mocked IPC | R142 |
| `old_rows_are_marked_until_the_first_new_emission`, `no_matches_leaves_with_the_text` | UI, mocked IPC | R143 |
| `a_partial_index_is_announced_with_results`, `a_missing_meaning_is_said_above_results`, `a_failed_meaning_is_said_once` | UI, mocked IPC | R144 |
| `enter_keeps_a_finished_list`, `a_second_enter_searches_again`, `enter_searches_again_after_a_word_counted_by_its_start` | UI, mocked IPC | R145 |
| `enter_does_not_start_a_running_search_again` | UI, mocked IPC | R148 (v0.49) |
| `lane_badge_names_the_processor`, `no_badge_without_a_processor`, `an_unknown_processor_has_no_badge`, `the_badge_stands_alone_without_an_activity`, `the_badge_says_its_sentence_to_a_screen_reader` | UI, mocked IPC | R149 (v0.51) |
| `the_window_is_placed_before_it_is_shown`, `a_window_in_its_place_is_not_touched`, `a_visible_window_is_never_moved`, `a_window_closed_while_minimized_is_shown_before_it_is_restored`, `a_window_that_waits_to_be_maximized_follows_the_screens` | unit (Rust shell) | R151 (v0.53) |
| `the_first_opening_is_the_default_size_in_the_center`, `the_first_opening_leaves_room_on_a_small_screen` | unit (Rust shell) | R152 (v0.53) |
| `a_place_is_always_inside_one_work_area`, `a_change_of_scale_keeps_the_logical_size`, `a_missing_monitor_sends_the_window_to_the_main_screen`, `a_window_snapped_to_an_edge_comes_back_there`, `a_maximized_window_keeps_its_normal_size`, `a_window_maximized_on_another_monitor_opens_there`, `a_move_in_the_middle_of_maximizing_is_not_a_place`, `a_minimized_or_hidden_window_is_not_remembered`, `a_place_made_smaller_does_not_replace_the_remembered_one`, `a_window_that_answers_later_does_not_replace_the_remembered_one` | unit (Rust shell) | R153 (v0.53) |
| `window_state_round_trips`, `a_broken_window_state_is_as_none`, `a_failed_write_does_not_stop_the_window`, `an_unchanged_state_is_not_written`, `the_last_place_is_written_before_the_app_ends` | unit (Rust shell) | R154 (v0.53) |
| `the_tray_adds_a_folder_through_the_folder_dialog`, `a_cancelled_folder_dialog_from_the_tray_changes_nothing`, `a_second_click_does_not_open_a_second_folder_dialog` | UI, mocked IPC | R155 (v0.54) |
| `the_tray_hears_the_language_at_the_start_and_after_a_change` | UI, mocked IPC | R156 (v0.55) |
| `tray_locale_takes_the_names_of_the_catalogs`, `pause_label_follows_the_language_and_the_mode` | unit (Rust shell) | R156 (v0.55) |
| `a_replaced_ocr_pack_shows_no_first_installation_card`, `the_packs_page_shows_the_state_of_the_ocr_update`, `the_update_button_starts_the_update`, `a_failed_ocr_update_shows_no_error` | unit | R157 |
| `show_more_searches_with_the_largest_limit`, `show_more_is_offered_only_for_a_full_list` | UI, mocked IPC | R146 |
| `half_typed_queries_stay_out_of_the_history`, `a_copy_records_the_search`, `an_old_timer_starts_nothing` | UI, mocked IPC | R147 |

#### Tests of the rebuild of a damaged index (v0.52)

| Tests | Level | Requirements |
|---|---|---|
| `startup_gate_names_a_damaged_index`, `startup_gate_starts_again_only_for_a_rebuild`, `a_second_rebuild_call_is_refused`, `a_refused_rebuild_can_be_tried_again`, `a_window_that_reloads_waits_for_the_rebuild`, `an_index_that_opens_after_all_is_not_rebuilt`, `the_rebuild_command_is_refused_unless_the_index_is_damaged`, `every_failure_of_a_rebuild_has_its_code`, `a_panic_while_opening_settles_the_gate` | Rust shell | R150 |
| `a_damaged_index_offers_the_rebuild_in_en_and_pt`, `other_failures_do_not_offer_it`, `the_confirmation_names_the_folders_and_what_is_lost`, `the_confirmation_says_when_the_folders_cannot_be_read`, `cancel_changes_nothing`, `a_refused_rebuild_shows_its_reason`, `the_app_mounts_after_the_rebuild`, `only_the_second_form_agrees_to_start_without_folders` | UI, mocked IPC | R150 |

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| None | UI-only contracts; no S*, I*, R*, D*, O*, V*, or Q* behavior changes | N/A | N/A | N/A |

The implementation PR records the production frontend gzip-size delta for the
chosen i18n approach and catalogs as diagnostic evidence, without claiming a
speed improvement or introducing a locked size budget.

v2 adds no gate and claims no row. Its only measurements are the provisional
UI-side diagnostics of §4.13, recorded in the implementing work package's report:

| Measurement | Dataset | Tier | Threshold | Report |
|---|---|---|---|---|
| P-UI1 received→painted, 50 hits | `sdc-smoke` dev, 45 queries | dev machine | ≤ 16 ms (provisional) | WP-7.3 report |
| P-UI2 reorder, 30 % new hits | same | dev machine | ≤ 8 ms (provisional) | WP-7.3 report |
| P-UI3 longest main-thread task | same | dev machine | ≤ 50 ms (provisional) | WP-7.3 report |
| P-UI4 snippet segmentation | 320-character snippet | dev machine | ≤ 1 ms (provisional) | WP-7.7 report |
| P-UI5 event burst | 1,000 synthetic events | dev machine | ≤ 16 ms total, no queue growth | WP-7.4 report |

A missed provisional target is reported as missed and becomes a follow-up in the
work package row; it never blocks a merge and never becomes a locked budget
without an ADR. S1–S6 remain SPEC-0002 §10.6.2's and are measured headlessly, not
in the webview.

### 6.3 Inspection

- Diff touches only `apps/desktop` and its CI invocation; no engine crate or
  public engine API changes.
- `tauri.conf.json` no longer fixes `Dark`/`#0f1216`; capabilities gain only
  §4.5's narrow core permissions.
- No catalog request, translation service, analytics, telemetry, document
  content, query, filename, or unredacted path enters network/log output.
- Exactly two token sets exist; no raw palette literals are used by components;
  all §4.7 inventory rows are migrated or explicitly covered by §4.6.
- Every raw IPC error/dynamic diagnostic render site is removed or mapped per
  R8, and SPEC-0002 command/payload shapes remain unchanged.
- No production dependency is added under the recommended design. The normal
  TypeScript build, Prettier check, hardware-free Rust tests, and existing
  golden test remain green.

v2 adds:

- No engine crate, no engine API, and no SPEC-0002 payload changes: the diff is
  `apps/desktop/src`, `apps/desktop/src-tauri` (commands, capability file, shell
  tests), `apps/desktop/tests`, `apps/desktop/scripts`, `tauri.conf.json`
  (window/CSP only), and `package.json` only if a test, lint, or dev-only test
  dependency needs one.
- The §4.8.1 addendum is the only new Rust surface: five engine command projections, the
  shell-owned `reveal_document`, and the two channels, each with a unit test and
  each containing no ranking, filtering, snippet, coverage, or path logic. No
  command exists for a surface without an engine accessor (R61–R64 stay blocked).
- `apps/desktop/src-tauri` still imports no ranking, store, or extraction crate
  and holds no query, filter, or snippet logic (SPEC-0002-R46).
- `apps/desktop/src` imports no Tauri API outside `src/api/desktop.ts` (R53) and
  performs no filtering, sorting, scoring, offset conversion, or formatting in a
  component (R54).
- `tauri.conf.json` sets a strict CSP (R57) and the capability file still lists
  only the v1 §4.5 permissions (R18, R52).
- View preferences use the local store described in §4.2. No `fetch`, `XMLHttpRequest`,
  `WebSocket`, or `sendBeacon` call exists in `apps/desktop/src` (R30, P3).
- `npm run i18n:check`, `npm run theme:check`, `npm run test:unit`,
  `npm run build`, and `npm run format:check` pass from `apps/desktop`; the
  workspace §5 Rust checks pass because the shell still compiles without new
  warnings.

### 6.4 v2 UX acceptance criteria (per work package)

A v2 work package is **Verified** only when its automated tests are merged, the
row's manual checks below pass on the reference machine, and the frontend checks
are green. The manual matrix is mandatory before WP-7.8 (v1 §6.1's rule) and
shrinks to native-window and assistive-technology rows afterwards.

| WP | Manual acceptance checks |
|---|---|
| WP-7.3 | Submit a query on a folder whose semantic coverage is partial: `Instant` appears first, the list grows through `Hybrid`/`Refined`, the selected row does not move, typing a new query mid-flight replaces the list without a flash; Escape cancels; a 50-hit list stays smooth; only one search field is reachable by Tab; ArrowUp/Down/Home/End/PageUp/PageDown/Enter all work; both themes and both locales show no clipped stage label or untranslated string |
| WP-7.4 | Fresh profile with no assets: search works while the download runs; the semantic state reads "not ready", not an error or 0 %; a paused download resumes at its offset; a corrupt asset shows a localized reason and offers no repair button until R61 lands; Pause persists across a restart; Full speed reverts when the backlog drains, when the app restarts, and when AC power is lost; no blocking wall exists |
| WP-7.5 | Add one chip per kind and confirm each narrows the list server-side (counts change); an impossible date range and a reversed size range are refused inline; a filter the index cannot serve explains itself and can be removed; FilterReport counts match the visible list; chips are removable by keyboard; filters do not survive a restart |
| WP-7.6 | Settings shows no model name on the default view; the disclosure reveals provider state, measurements, chosen provider, refusal reasons, and the schema-2 snapshot; changing the policy changes the next session only; no code-indexing control is shown while R63 is blocked; notices render offline with no path or timestamp once forwarded; a pack shows size and licence and installs nothing (R64 blocked); the privacy statement has no switch |
| WP-7.7 | Highlights align with the snippet text and survive a reranked reorder; a snippet with a decomposed accent and a CJK snippet render without splitting a cluster; leading/trailing truncation markers appear only with their flags; a PDF shows its page label, a spreadsheet its sheet/cell, a text file its line; Open opens an allowlisted type and reveals a `.py`; Show in folder always reveals; no path is passed to the webview |
| WP-7.8 | Every view renders from the fake transport in both locales; keyboard paths of R28/R41 run in component tests; the WebDriver smoke job (if enabled) passes on Windows; a review of `src` finds no `invoke`/`listen` outside `src/api/desktop.ts` |
| WP-7.9 | CSP: a remote script, a remote stylesheet, and `eval` are all blocked, while the app works; keyboard-only traversal of every v2 surface shows a visible focus ring in both themes; a screen reader announces the result count once per settled emission and the stage change; dialog focus is trapped and restored; reduced motion removes reorder animation; both themes and both locales pass the expanded contrast matrix |
| WP-7.10 | Keyboard-only: open History, move through entries, activate one (the query and filters return and a search runs), delete one, clear with confirm and with cancel, open the turn-off dialog (a search committed while it is open is not recorded) and cancel (entries remain and recording resumes), then confirm and see the list empty; both themes and both locales show the query, the local time, and no untranslated string; the query field offers no history suggestions; Escape closes History before it cancels a search |
| WP-7.13 | On Windows, a search over PDF, DOCX, XLSX, PPTX, HTML, TXT, and an unknown type shows each row's badge, then the icon Explorer shows for that type (the generic glyph for a type with no association); rows do not jump when icons arrive; light and dark both keep the badge legible over normal, hovered, and selected rows; with a screen reader, a row is read without an icon description; the same check on macOS; on Linux the generic glyph stays and nothing errors |
| WP-5.12 (v0.12) | With indexing not paused, after "Test speed (CPU vs GPU)" (no search needed), the embedder's provider reads "In use" as `Auto` chose it; a never-measured accelerator reads "Not measured yet"; an accelerator that won only one workload of the OCR pack lists "… · Indexing: Faster for only one workload …" (the text embedder serves each workload from its own winner, SPEC-0012 R52; D-0208); each refusal line names its model, component, and workload; both themes and both locales. |
| WP-7.14 | After "Test speed (CPU vs GPU)" with the embedder and reranker installed, the provider section shows one "Measured speed" table per model with CPU and WebGPU side by side and one Query line per model; running the test again replaces the values instead of adding lines; after one search following the test, the provider the embedder loaded under `Auto` reads "In use" (a stale refusal shows only as "Last refusal: …"); with no energy counter one sentence says so and no line reads a bare "Not measured"; checked in light and dark and in `en` and `pt`. |

The named manual checks that the requirement rows cite are exercised in the rows
above: `search_stays_usable_while_indexing_and_downloading` (WP-7.4),
`csp_blocks_a_remote_request_and_eval` (WP-7.9), and the v1
`focus_and_control_states_meet_contrast_targets` re-run over the new §4.11
pairs.

A work package that owns a blocked row cannot be reported `Done`: WP-7.4 carries
R61 and WP-7.6 carries R62–R64, so both stay **In progress** with their
unblocked rows `Implemented` and the blocked rows `Open (blocked: …)` recorded in
the plan row. That is the honest state, and it keeps a blocked surface from
looking shipped.

## 7. Risks and open questions

### 7.1 i18n implementation recommendation

**Recommendation: use the small in-house module specified in §4, built on the
webview's `Intl` APIs, with no production i18n library.** V1 needs only two
complete catalogs, one interpolation syntax, two plural categories, locale
resolution, fallback, and formatting. These are small, pure, unit-testable
contracts. This option adds zero third-party runtime dependency bytes, has no
new third-party license/notice surface, and keeps all data local. Its own
module/catalog size must still be measured in the WP-7.1 PR; “small” is not a
measured performance claim.

The library alternative is acceptable under ADR-0022 but is not recommended for
this scope: `i18next` and `react-i18next` are MIT-licensed, mature, and provide
broader plural/context/plugin features. The upstream project reports **17.4 KB
gzip** for `i18next` 27.2.2 with `react-i18next` 18.0.3, measured 2026-11-21 and
excluding application catalogs ([i18next size/license evidence](https://www.i18next.com/)).
That is a third-party published figure, not a Seeky bundle measurement. A
library would reduce custom message logic but add dependencies, notices, API
surface, and unused features; `i18next-cli` could replace part of the parity
script but would be another development dependency. If the maintainer prefers
the library, §4.1/§4.2 and R6 must be revised before H2 acceptance rather than
mixing both message syntaxes.

### 7.2 Risks and decisions

| Risk / question | Mitigation / owner / deadline | Blocking? |
|---|---|---|
| Untyped engine strings cannot be translated reliably | R8 uses operation-specific generic localized UI and never echoes unknown text; richer typed diagnostics belong to WP-7.6. Maintainer confirms this does not change SPEC-0002 before H2. | No; behavior specified |
| Regional Portuguese needs more than one translation or formatting convention | V1 deliberately has one `pt` catalog and `pt-BR` formatting, as §4.2 states. A separate `pt-PT` catalog/formatting policy requires a later spec version and P5 review. Maintainer confirms at H2. | No; v1 scope explicit |
| Intl output differs by webview/ICU version | Pin explicit locales/options, inject timezone in tests, run fixed examples in Node 24, and manually verify WebView2; never depend on the machine's implicit locale. | No |
| Hidden-native-window initialization could fail or delay first paint | Always show in the fallback path, use no network/polling, and test native rejection; record startup/size impact in the implementation PR. | No |
| Translation expansion or a new token pair regresses accessibility | Mandatory two-locale/two-theme manual matrix and exhaustive declared contrast pair matrix; WP-7.8 adds component/E2E coverage. | No |

### 7.3 Forward decisions for v2 (not v1 requirements)

Recorded so v2 starts from them; v1 must not implement them (R16). They
follow [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
(Accepted) and the governor modes in
[SPEC-0007](SPEC-0007-indexing-pipeline.md) §5.1.

- **Full speed (WP-7.4).** Next to the semantic-indexing status, the UI
  offers Pause and Full speed. Full speed is an action, not a stored
  setting: it shows as active until the engine reports a return to the
  default mode (backlog drained, user off, AC power lost, restart), and the
  status line then reverts. While active on battery, the control says so.
  The UI renders state only from the typed governor events (SPEC-0007-R8);
  it never infers mode from strings.
- **Labels describe indexing, not “AI”** (ADR-0012: no AI badges). Proposed
  catalog entries, final keys set in v2:

  | Proposed key | en | pt |
  |---|---|---|
  | `indexing.semantic.label` | “Semantic indexing” | “Indexação semântica” |
  | `indexing.semantic.idle` | “Continues when idle” | “Continua quando ocioso” |
  | `indexing.action.pause` / `indexing.action.resume` | “Pause” / “Resume” | “Pausar” / “Retomar” |
  | `indexing.action.fullSpeed` | “Full speed” | “Velocidade máxima” |
  | `indexing.fullSpeed.active` | “Full speed until done” | “Velocidade máxima até concluir” |
  | `indexing.fullSpeed.onBattery` | “Full speed on battery” | “Velocidade máxima na bateria” |
  | `indexing.fullSpeed.endedPowerLost` | “Back to normal speed: charger disconnected” | “Velocidade normal: carregador desconectado” |

- **Provider override and GPU tier (WP-7.6).** Settings list `Auto`, `CPU`,
  and each validated provider on the machine; `Auto` describes itself as
  “fastest validated option for this computer” rather than naming a fixed
  order. The opt-in GPU quality tier, when it exists, is offered at most
  once after detection, dismissibly, and installed only after the user sees
  its download size and any reindex cost. The current v1 strings
  `settings.backend.cuda.*` describe the frozen PoC CUDA path and are
  replaced in v2.

There are no unresolved technical questions. The maintainer accepted this spec
at gate H2 on 2026-11-27, including the §7.1 recommendation (in-house module, no
production i18n library), the §7.2 confirmations (R8 does not change SPEC-0002;
v1 has one `pt` catalog with `pt-BR` formatting), and the explicit v1 scope.

### 7.4 v2 risks and open questions

The paragraph above is v1's record and remains true for v1. v2 is a Draft and
carries the questions below. Each names its decider and whether it blocks
acceptance; none of them reopens a v1 requirement.

| # | Item | Proposal | Decides | Blocks acceptance? |
|---|---|---|---|---|
| 1 | **Work-package numbering.** The plan §7 and the consumer map at the end of SPEC-0002 §10.3 fix WP-7.4 Folders, WP-7.5 filters, WP-7.6 Settings, WP-7.7 preview, WP-7.8 tests, WP-7.9 CSP. | Keep that numbering, as §2.1 does. A brief or draft that assigns filters to WP-7.4 and the preview to WP-7.5 is the lower-precedence document and must be corrected, not followed (ADR-0029). Record it in the decision log with this row as the citation. | Orchestrator + acceptance reviewer | No |
| 2 | **The transport addendum (resolved at acceptance).** SPEC-0002 v2 exposes `start_search`, `cancel_search`, and `get_capabilities`, publishes `Engine::index_control()` and `Engine::capabilities()`, and defines `Engine::config_snapshot()`; it adds no command for them, and nothing carries `IndexStatus`, `RootCoverage`, the provider snapshot, or the two engine event streams to the webview. | Accept exactly the eight items of §4.8.1 — the five command projections (`config_snapshot`, `get_index_status`, `set_index_mode`, `reindex`, `get_provider_diagnostics`), the shell-owned `reveal_document`, and the `index-event` and `provider-diagnostics` channels — and nothing else. Each is a pass-through of an accepted value. Record the amendment in SPEC-0002 §4.4/§10.4.5 and in the decision log. Surfaces without an engine accessor are **not** part of it and stay blocked below. | Acceptance reviewer + SPEC-0002 owner | No — accepted in principle; §4.8.1 is the record |
| 3 | **The code-indexing setting.** ADR-0024 decision 2 requires an "Index source code" control, but SPEC-0008-R6 (the `index.code_indexing` setting) is still `Open` and no engine accessor reads or writes it, so `get_code_indexing`/`set_code_indexing` are not projections of anything. | Draw no command for it. Keep R63 `Open (blocked: SPEC-0008-R6 + an engine accessor)`. Land R63 with SPEC-0008-R6, or with an accepted SPEC-0002 addendum that adds the accessor; until then Settings shows no code-indexing control rather than an inert one. | SPEC-0008 author + acceptance reviewer | No — R63 is the only row affected |
| 4 | **Provisioner actions in the UI.** `Provisioner::repair`, `plan`, `apply`, and `remove_bundle` exist in SPEC-0013 §4.3 but have no engine or shell transport, and the GPU-tier offer is a push only while the tier is post-1.0 (ADR-0025 item 8). | Keep repair, pack install/removal, and GPU-tier dismissal/acceptance out of the addendum. R61, R62, and R64 stay `Open (blocked: …)` with their blockers named. A later accepted transport (or the Phase 10/pack track) unblocks them; the UI shows only what it can complete. | SPEC-0013 owner + acceptance reviewer | No — three rows, each named |
| 5 | **The notices view's data path.** | Resolved: the typed `get_notices` command forwards the provisioner document. About renders it on disclosure (R45). | Desktop | No |
| 6 | **Per-root exclusions.** SPEC-0006 had an `exclusions` column that no engine surface configured. | Resolved in v0.39: ADR-0101 and SPEC-0007 R69 and R70 define the syntax, the storage, and how a change applies; R128 and R129 are the controls. | Maintainer (2026-12-23) | No |
| 7 | **Open at locator.** Plan WP-7.7 says "open file at locator where supported"; no shell mechanism passes a page or cell to an OS handler, and inventing one would be a new integration and a new risk surface. | Show the locator label always; offer "open at locator" only for a format where the shell has a tested mechanism (a later WP). Default behavior opens the document at the top and reveals a non-allowlisted type (ADR-0024). | WP-7.7 + maintainer | No |
| 8 | **`SearchBusy` under rapid typing.** The engine admits four visible sessions; the desktop creates one at a time, but a submit during supersession can still race admission. | Treat `SearchBusy` as transient (R26): keep the list, no modal, no automatic retry, and the next explicit submit retries. Measure it in the WP-7.3 report with rapid submissions; if it is common, revisit the desktop's submit ordering and session teardown instead of widening the engine limit. | WP-7.3 report | No |
| 9 | **Live-region verbosity.** Four emissions per query can make `aria-live` chatter unusable for screen-reader users. | Announce the stage and the settled count at most once per emission and never the per-row changes (R58); a settle window is allowed for the count but never for the list content. Verify manually in WP-7.9 with NVDA and Narrator. | WP-7.9 reviewer | No |
| 10 | **CSP and Tauri's injected styles.** React style attributes and Tauri's own style injection need `style-src 'unsafe-inline'`; forbidding it would break the UI, allowing it weakens the policy. | Keep `'unsafe-inline'` for **styles only**, forbid it for scripts and never add `unsafe-eval` (R57); record the residual risk and the dev-server exception in the WP-7.9 report. A stricter nonce/hash policy is a later hardening item, not a 1.0 blocker. | WP-7.9 + maintainer | No |
| 11 | **E2E on CI.** A WebDriver suite needs a display-capable runner and can flake, while v1's component tests cover behaviour without a window. | Ship the smoke test dormant (R56) and keep the hardware-free PR suite as the gate; the maintainer decides whether to make it required, as with WP-1.8 (decision log D-0013). | Maintainer | No |
| 12 | **Filter persistence.** Users may expect filters to survive a view switch; persisting them would add stored state with a path or a root id. | Keep filters in memory for v2 (R41) and revisit only with a privacy review of what a persisted folder predicate reveals; a query or path is never persisted (R30). | Maintainer + P3 review | No |
| 13 | **`sdc` dependency of the UI timings.** P-UI1–P-UI5 are measured on a dev machine with `sdc-smoke`, not on T1. | Report them as provisional diagnostics (§6.2) and never as a budget; if a UI regression is suspected later, `seeky-bench perf` remains the authority for engine latency. | WP-7.3 report | No |

A note on where provisioning work sits, because the plan's WP-7.4 and WP-7.6
both touch it: **provisioning progress** (first-run availability, download,
resume, repair) is WP-7.4's R33–R34 and R61, because ADR-0018 makes availability part of
the Folders/indexing surface and the same events drive coverage and capability
state; the **notices view** and the **optional-pack install choices** are
WP-7.6's R45–R46, because SPEC-0013-R26 assigns the notices view to WP-7.6 and
ADR-0023 makes pack installation a setting. No v2 requirement therefore spans two
work packages.

**Document conflict for the orchestrator (not this spec's path).**
[SPEC-0002 §10](SPEC-0002-engine-api.md#10-api-v2-progressive-search-draft)'s
status block still reads "Draft, written 2026-11-29 for WP-4.3" while that
spec's header and §8 changelog record v0.9 as **Accepted (delegated,
ADR-0029)**, and the [specs index](README.md#index) agrees with the header. This
spec relies on the accepted reading (R49, R46, R39, R45). The lower-precedence
inline block should be corrected; this spec's owned path cannot edit it.

### 7.5 v0.7 open questions (WP-7.12 WebGPU pack)

| # | Item | Proposal | Decides | Blocks acceptance? |
|---|---|---|---|---|
| 1 | **Platform-specific prerequisite copy.** Linux needs the system Vulkan loader; Windows may need a current GPU driver; macOS uses Metal. | Show one localized hint derived from `get_webgpu_pack_status` (no hardcoded driver version), and never offer a download or install from the hint itself. | WP-7.12 + WP-6.8 | No |
| 2 | **No vendor terms command.** The MIT plugin has no external terms page to open, so the narrow `open_vendor_terms_url` command from v0.5 is retired with the CUDA pack. | Do not add an opener capability or a terms command; the pack row shows the SPDX `MIT` licence only. | WP-7.12 | No |

### 7.6 v0.6 open questions (WP-7.10 search history)

Nothing here blocks acceptance. The requirements already pick the
conservative option. Storage choices are SPEC-0002 §11.7. The orchestrator
records these in the decision log; this draft does not edit that file.

| # | Item | Chosen in this draft | Decides | Blocks acceptance? |
|---|---|---|---|---|
| 1 | **Where the 2 s dwell lives.** ADR-0045 says the spec fixes the dwell and does not say which process owns the timer. | The desktop commit module owns it (`SEARCH_HISTORY_DWELL_MS = 2000`, injected clock). The engine records only when `record_search` is called (SPEC-0002 R59). A keystroke that never commits is not recorded (R75). | Acceptance reviewer | No |
| 2 | **Clear-all confirmation.** ADR-0045 requires a confirmation only for turning history off. Clearing every entry is the same loss. | Clear asks (`search.history.clear.*`). One-row delete does not. Cancelling either dialog deletes nothing (R76, R77). | Acceptance reviewer | No |
| 3 | **Which actions record immediately.** The current Search view starts a session on submit, retry, filter apply, and (once history exists) replay. ADR-0045 names Enter, open or reveal, and the dwell. | Enter, the Search button, and Retry record on admission. History replay records on admission because decision 4 says a repeated search appends an entry. Filter apply waits for the dwell or for open/reveal (R75). | Acceptance reviewer | No |
| 4 | **List presentation.** ADR-0045 allows grouping if every timestamp stays visible, and forbids counts and dashboards. | No grouping. One row per entry, disclosure collapsed by default, open state not stored (R72). The existing `dateTime` helper formats the local time. | Acceptance reviewer | No |
| 5 | **Escape.** R22 uses Escape to cancel the active search. | When the history list or a history dialog is open, Escape closes that layer first and does not cancel the search (R73). | Acceptance reviewer | No |
| 6 | **When recording stops.** ADR-0045 decision 6: turning history off stops recording immediately, and deletes existing entries only after a confirmation. | Opening the turn-off dialog stops recording immediately and does not delete. Cancel leaves every entry and resumes recording. Only confirm calls `set_search_history_enabled(false)`, which deletes the rows (R76, SPEC-0002 R56). | Acceptance reviewer | No |

### 7.7 v0.10 open questions (WP-7.13 file-type badge and OS icons)

Nothing here blocks acceptance; each row picks the conservative option.

| # | Item | Chosen in this draft | Decides | Blocks acceptance? |
|---|---|---|---|---|
| 1 | **Linux icons.** Linux has no single OS call: it means resolving the MIME type through shared-mime-info and the icon through the user's freedesktop icon theme (SVG or PNG files on disk, desktop-specific). | No lookup in v0.10; the generic glyph stays. A later revision may add it behind the same trait once a bake-off of the theme-resolution approach exists. | Acceptance reviewer | No |
| 2 | **Per-file icons.** Explorer and Finder show an executable's own icon, a shortcut's target icon, and thumbnails. | Out. Each needs the file's path or content, which the shell does not read (ADR-0015), and would send a path over IPC, which §4.8.1 forbids. Type icons need only the extension. | Acceptance reviewer | No |
| 3 | **macOS API.** `iconForContentType:` (macOS 11+) needs `objc2-uniform-type-identifiers`; the older `iconForFileType:` takes the extension directly but is deprecated. | `iconForContentType:`. The bundle's minimum is macOS 12.0 (`tauri.macos.conf.json`), so it is always present. The objc2 crates are `Zlib OR Apache-2.0 OR MIT`, all allowed by `deny.toml` (ADR-0022, R92). | WP-7.13 | No |
| 4 | **New Windows dependency.** The workspace lock already carries `windows` 0.62 through Tauri, but `seeky-desktop` does not name it. | Name it as a Windows-only dependency of `seeky-desktop` with only the `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`, `Win32_UI_Controls`, `Win32_Graphics_Gdi`, `Win32_Storage_FileSystem`, and `Win32_System_Com` features; `MIT OR Apache-2.0`. The PR states the binary-size change. | WP-7.13 | No |
| 5 | **Badge tones.** The tones reuse notice hues (red PDF reads like "danger"). | Reuse them: no new tokens, the pairs are already contrast-checked, and the colours match the formats' familiar ones. New `format*` tokens would be a §4.11 change for no user gain. | Acceptance reviewer | No |
| 6 | **A setting to hide icons.** | None (ADR-0012 keeps Settings minimal); revisit only on user request. | Acceptance reviewer | No |

### 7.8 v0.11 open questions (WP-7.14 readable provider diagnostics)

Nothing here blocks acceptance; each row picks the conservative option.

| # | Item | Chosen in this draft | Decides | Blocks acceptance? |
|---|---|---|---|---|
| 1 | **A "faster" marker or speed-up figure.** It would answer "which is faster" at a glance. | None. `Auto` decides with a margin (`auto_min_improvement`); a marker on any difference would contradict the engine's choice again, which is the confusion this addendum removes. The numbers sit side by side. | Acceptance reviewer | No |
| 2 | **Refusals have no scope.** `ProviderRefused` names no model or workload, and `Auto` emits `not_faster_than_cpu` both after a losing measurement and before any measurement exists. | The UI states the latest refusal as a note on an in-use provider and claims no scope. Scoping the event and a separate "not measured yet" reason are a later SPEC-0012 revision (schema 2). | WP-7.14 / later SPEC-0012 | No |
| 3 | **Friendly component names** ("Embedding model", "Reranker"). | Not in v0.11: component names come from manifests and are identifiers (R48); a fixed mapping would be a guess. Groups show `model_id · variant_id`. | Acceptance reviewer | No |
| 4 | **Records that never had a selection** (for example OCR measured by the speed test before it loads). | Labelled by revision · variant (R93); still grouped and shown. | WP-7.14 | No |
| 5 | **Speed-test loads emit `ProviderSelected`.** The speed test loads each component on CPU and on WebGPU through the normal loaders, which report a selection on every successful load; the engine reloads the reranker and OCR afterwards but the embedder only lazily, so until the next search or indexing the latest embedder selection is the test's last load, not `Auto`'s choice. | The UI states what the event says (the latest load) and claims no more (R95). The engine follow-up, in the later SPEC-0012 revision, is to stop speed-test loads from emitting `ProviderSelected` (or mark them) and to reload the embedder eagerly after the test. The same revision should label WebGPU records with the variant that actually loaded and make the OCR WebGPU branch check that the loaded provider really is WebGPU, so a CPU-fallback timing never lands in the WebGPU column. | Later SPEC-0012 revision | No |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.58 | 2026-12-28 | Adds R158: a search field in the History list when more than 10 searches are saved, with its three texts in §4.17 (plan `2026-12-28-history-search`). Accepted (maintainer direction, 2026-12-28) |
| 0.57 | 2026-12-27 | R46, R157: an OCR pack in use is updated without a click, and Settings shows its state ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), plan `2026-12-27-sumoocr-default`). R157 is Implemented with step S2.5, which adds the command `update_ocr_pack` (§4.8.1) |
| 0.56 | 2026-12-27 | R83: the switch for background indexing on the GPU is off unless the user turned it on, and its note says what the GPU does while it is off ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6). Open until its tests exist. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.55 | 2026-12-27 | Plan `2026-12-27-tray-language`: adds R156 (the tray menu speaks the language of the window) and the command `set_tray_locale` (§4.8.1). |
| 0.54 | 2026-12-27 | Plan `2026-12-27-tray-add-folder`: adds R155 (**Add folder…** in the tray menu). 0.53 is taken by plan `2026-12-27-window-size-and-position`. |
| 0.53 | 2026-12-27 | Plan `2026-12-27-window-size-and-position`, step S1.3 ([ADR-0124](../adr/0124-the-window-is-placed-before-it-is-shown.md)): adds R151 to R154 (the main window is placed while it is hidden, has a first size, and is remembered), Implemented by the same plan. §4.5 says when. |
| 0.52 | 2026-12-27 | Adds R150: a typed reason for a failed start, the command `rebuild_damaged_index`, the confirmation, the refusal codes, and the texts. R125: the surface of a damaged index offers the rebuild. R127: the copy of `database_damaged` says that Seeky then offers to rebuild. §4.8.1 follows (plan `2026-12-26-rebuild-damaged-index`, step S1.1, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md)). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.51 | 2026-12-27 | Plan `2026-12-27-cpu-or-gpu-badge`, step S1.1 ([ADR-0122](../adr/0122-the-screen-says-cpu-or-gpu.md)): adds R149 (a card says CPU or GPU for the work that runs). §4.8.1 says why the lane field is no provider field. |
| 0.50 | 2026-12-26 | R19, R136, §4.9: a list never has two hits of one document, so a row is known by `doc_id` alone; `rowKeys` and the row of a second hit leave (plan `2026-12-25-search-ranking`, step S10.1, finding C61). |
| 0.49 | 2026-12-26 | Plan `2026-12-25-search-ranking`, step S6.1: adds R148 (from step S6.4 on, Enter on a search that still runs and is the same starts no second one; SPEC-0002-R83). Amends R23 and R145. |
| 0.48 | 2026-12-26 | Plan `2026-12-25-search-ranking`, step S5.1 ([ADR-0111](../adr/0111-the-screen-says-what-happened.md)): adds R136 to R147 (a row is a document; when a preview scrolls and where it opens; why a row is there, and no score; a line of text in every list; chips for typed filters; the filter bar shows what is applied, in local days; old rows are marked; missing meaning is said above results; Enter keeps a finished list; "Show more"; the history keeps finished searches). Amends R7, R19, R20, R22, R23, R25, R28, R37, R38, R50, R75, R113, R115, R117, R118, R120, R121, R123, R134, §4.7, §5.6, §5.8, and §5.14 |
| 0.47 | 2026-12-26 | Plan `2026-12-25-search-ranking`, step S3.1 ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)): adds R135 (a search that starts by itself says that the person is still typing), `Open` until its step; R118, R120, R121, and R123 take the words to mark from the update (since step S3.10). |
| 0.46 | 2026-12-26 | Plan `2026-12-25-search-ranking`, step S2.16: R117 opened every image on page 1, which contradicts SPEC-0009-R39 (a hit in a TIFF names its page, and the preview shows it). An image now opens on the page of its hit, with previous and next when there is more than one page. |
| 0.45 | 2026-12-26 | **Every file can be found ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1).** Adds R131 (a result without text says why), R132 (the copies of a result), R133 (the local day and the words for dates), and R134 (an index that did not answer; one that is switched off is not named), all `Open` until their steps. |
| 0.44 | 2026-12-24 | **"Semantic indexing" in the status bar.** R101: the English text said "Embedding" also while copied files only took their embeddings from the cache (SPEC-0007-R24), which read as if they were computed again. The Portuguese text already said "Indexação semântica". |
| 0.43 | 2026-12-24 | **Confirmation before a subfolder is no longer ignored.** R128: one click on the X took the entry off the list and started indexing the subfolder. It now asks first. |
| 0.42 | 2026-12-24 | **The notice after choosing WebGPU.** R82: the notice says where indexing and searches run. Since SPEC-0012-R69 it said "CPU ready" while indexing used the GPU. |
| 0.41 | 2026-12-24 | **One Settings page per subject (plan `2026-12-24-settings-tabs`).** R112 replaces Preferences with General, Search, Indexing, Performance, and Optional packs. R42, R83, R103, R113, and R124 name the new places. R44 (the offer also shows on General, and not after the installation), R46 (an empty or unreadable list of packs), R76 (leaving the page cancels the question), R81 (progress on Performance), and R129 (an unsaved draft stays) say what the split needs. R126 gains a test for background GPU use. Version 0.40 is taken by plan `2026-12-24-busy-gpu`. |
| 0.40 | 2026-12-24 | **The CPU replaces a busy card (ADR-0103, plan `2026-12-24-busy-gpu`).** Adds R130 (the notice in the status bar) and the additive field `cpu_stand_in` of `get_index_status`. |
| 0.39 | 2026-12-23 | **User exclusions (ADR-0101, plan `2026-12-23-user-exclusions`).** Adds R128 (ignored subfolders in Local Files) and R129 ("Ignore by name" in Settings) and three commands; resolves §7.4 Q6. |
| 0.38 | 2026-12-23 | **"Counting" coverage state (ADR-0097, plan `2026-12-22-large-index-responsiveness`, steps S3.1 and S3.6).** R32, R36 and R101: while the engine still counts an upgraded or new index, a folder says so in place of a percentage, the health card leaves out the extraction issues, and the status bar its percentage. |
| 0.37 | 2026-12-23 | **Confirmation before image text is removed (accepted by maintainer direction, 2026-12-23).** R99: turning **Index text in images (OCR)** off deletes the image entries and their recognized text, so it asks first, with the same dialog as **Index source code**. The PDF OCR switch only stops new work and does not ask; its note says that text already read stays searchable. |
| 0.36 | 2026-12-23 | **Folder loading and switch saving states (plan `2026-12-22-large-index-responsiveness`, S1.3 and S1.6).** R31: the folder list no longer waits for the status and coverage reads, and "no folders" is stated only when the engine reports none. Adds R126: a switch acknowledges the click at once and rolls back to the confirmed value on failure. Adds R127 (S2.4): copy for the `verifying` pause and the `database_damaged` issue (ADR-0096), and their two states in the R101 status bar. |
| 0.35 | 2026-12-11 | **Startup gate (ADR-0095, plan `2026-12-11-startup-critical-path`).** Adds R125: the window shows the localized startup surface after the theme is applied, before the engine is open; `<App>` mounts when the new `await_engine_ready` command resolves; a failed open shows the localized failure with the logs action. Amends R13 and §4.5 step 3. `--autostart` and the startup record are unchanged. Additive command; no engine contract change. |
| 0.34 | 2026-12-11 | Cross-platform GPU device preference. R124 shows the picker on Windows and Linux when the installed pack offers at least two selectable named adapters; Linux names come from the runtime's Vulkan enumeration and omit the Windows inventory slot. R104 matches a detected sysfs GPU to the active role only when name and index agree, so the independent lists are never conflated. [ADR-0094](../adr/0094-cross-platform-webgpu-adapter-selection.md), [plan](../plans/2026-12-11-cross-platform-webgpu-adapter-selection/plan.md). Accepted (maintainer direction, 2026-12-11, ADR-0029). |
| 0.33 | 2026-12-10 | R35 retires the desktop Cancel indexing action and keeps Pause, Resume, and Full speed. The v1 engine and IPC contracts remain supported. [Removal plan](../plans/2026-12-10-remove-cancel-indexing/plan.md). |
| 0.32 | 2026-12-10 | Named Windows GPU device preference. [2026-12-10-webgpu-adapter-identity](../plans/2026-12-10-webgpu-adapter-identity/plan.md), ADR-0093. |
| 0.31 | 2026-12-10 | R103–R104 bound benchmark and live routing labels to the engine's reported identity. Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029). Plan [2026-12-10-webgpu-adapter-identity](../plans/2026-12-10-webgpu-adapter-identity/plan.md), S1.1. |
| 0.30 | 2026-12-09 | **R36 amended (ADR-0092, plan `2026-12-09-watcher-safety-and-health-issues`).** The health payload's raw `last_error`, `last_message`, and `details` are replaced by typed `issues`. Watcher degradation gets its own neutral copy, a Retry action, and status-bar wording, distinct from indexing failures; Diagnostics lists the typed issues; the extraction-issue count reads coverage. |
| 0.29 | 2026-12-08 | **v0.29 structured Office and OpenDocument preview (R114/R117/R119 amendments, R123, [ADR-0089](../adr/0089-structured-office-and-odf-preview.md), plan `2026-12-08-structured-office-and-odf-preview`).** Extends `PreviewMode` with `document` (`docx`, `odt`), `spreadsheet` (`xlsx`, `xls`, `ods`), and `presentation` (`pptx`, `odp`), adds narrow IPC command `get_preview_office`, and adds pure-React `OfficePreview.tsx` with zero new Rust crates, npm packages, capabilities, or CSP changes. R123 starts `Planned`. |
| 0.28 | 2026-12-08 | **v0.28 amends R121 (HTML external-resources notice with Open action)**, plan `2026-12-08-html-preview-local-assets-and-notice`. When `PreviewHtml.external_resources_blocked` is true, `HtmlPreview` displays a localized status notice explaining that external styles or scripts were omitted for privacy and offers an Open button wired to `PreviewPane`'s `onOpen`. |
| 0.27 | 2026-12-08 | **v0.27 Markdown and HTML visual preview (R114/R117/R119 amendments, R120–R122, [ADR-0088](../adr/0088-markdown-and-html-preview.md), plan `2026-12-08-markdown-and-html-preview`).** Extends `PreviewMode` with `markdown` and `html`, adds `marked` (MIT) pure-React Markdown preview (GFM, GitHub Alerts, Obsidian Callouts, escaped raw HTML, alt-only images, folded highlights + auto-scroll), adds locked-down `<iframe sandbox="">` Blob URL HTML preview with `#seeky-first-hit`, adds `get_preview_markdown` and `get_preview_html` narrow IPC commands, and adds `frame-src blob:` to `tauri.conf.json` (`csp`/`devCsp`) with zero new capabilities. R120–R122 start `Planned`. |
| 0.26 | 2026-12-08 | **v0.26 preview rendering and in-context highlights (R114–R119, [ADR-0084](../adr/0084-preview-rendering-boundary.md), plan `2026-12-06-preview-rendering-and-highlights`).** Adds extension adapter registry (including TIFF/BMP), backend-projected neighbor-passage text context, collapsible file-details header, PDF/image page navigation and fit/100%/150% zoom with a 2-entry cache, normalized `[0, 1]` SVG highlight overlays, and narrow IPC commands (`get_preview_context`, `get_preview_info`, `get_preview_page`, `get_preview_page_highlights`) with zero new dependencies, capabilities, or CSP changes. R114–R119 start `Planned`. |
| 0.25 | 2026-12-07 | R113 and ADR-0082 add the desktop limit slider from 10 through 50, with the existing default of 24 and a local preference. |
| 0.24 | 2026-12-07 | Settings opens to Preferences and adds Diagnostics and About destinations (R112). Index and speed results link to their diagnostics groups. R36, R42, R45, R47, R103, R104, and R106 specify the new locations. |
| 0.23 | 2026-12-07 | **Accepted (maintainer directive, 2026-12-07), plan `2026-12-07-search-history-dedup`, [ADR-0080](../adr/0080-search-history-deduplication.md).** Amends R74 and §5.14 so replaying a history entry still calls `record_search` on admission while the engine deduplicates `(query, canonical filters)` and promotes the refreshed entry to the top (SPEC-0002 R53). Desktop IPC, commit triggers (R75), and plain one-row-per-entry rendering (R72) are unchanged. |
| 0.22 | 2026-12-06 | **Accepted (maintainer directive, 2026-12-06), plan `2026-12-06-global-shortcut-and-autostart`, [ADR-0076](../adr/0076-global-shortcut-and-autostart.md).** Adds §3.10 and R108–R111: configurable global shortcut activation (default `Alt+Space`, always show-and-focus search, atomic `shell-settings.json`, rollback on failure, Wayland guidance) and opt-in start-at-login (`--autostart` launching minimized in the system tray on Windows and Linux) via five narrow shell commands (`get_global_shortcut`, `set_global_shortcut`, `get_autostart`, `set_autostart`, `get_started_hidden`) and `shortcut-focus-search`. Additive; R1–R107, `capabilities/default.json`, CSP, and `seeky-engine` are unchanged. |
| 0.21 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 6, ADR-0073 decisions 5-10.** Adds §3.9 and R105 (the `calibrate` step sits between `download` and `folder`, appears only when the pack is installed, the platform and GPU are supported, and no current measurement exists, starts `benchmark_providers()` in `Auto` once the download is ready, is skippable at all times, and shows the per-role projection), R106 (**Advanced diagnostics** re-reads routing after reranking, OCR, policy, the background-GPU switch, a pack install or removal, and on expansion), and R107 (a same-query live-search upgrade waits for `Refined`, requests the upgrade once, never regresses the view to `Instant` or `Hybrid`, and renders the final `Reranked` update). Additive and `Open`; R1-R104 are unchanged, onboarding remains non-blocking (ADR-0018), and the desktop still calls only existing engine commands. |
| 0.20 | 2026-12-05 | **Accepted (maintainer direction, 2026-12-05, ADR-0029)**, plan `2026-12-05-adaptive-live-search`. Amends R23 for adaptive intent-aware live search (`inputDraft` with EWMA cadence, paste/drop immediate submit, IME/incomplete-syntax guards, and two-tier `stop_after: "refined"` rerank gating via SPEC-0002-R28) while keeping `setDraft` non-submitting and emission ordering unchanged; amends R75 so `auto` live submissions record in history only after dwell or reveal (`auto_submit_records_history_only_after_dwell_or_reveal`). |
| 0.19 | 2026-12-05 | **Accepted (maintainer direction, 2026-12-05, ADR-0029)**, plan `2026-12-05-provider-routing-and-gpu-diagnostics` step S1.1. Adds §3.8 (R103: complete per-role speed-test summary with model IDs, selected CPU/GPU target, and inline disabled/not-installed status; R104: Advanced Diagnostics Model & device routing table and Detected GPUs list). R103–R104 stay Open until Wave 3. |
| 0.18 | 2026-12-04 | Status only (plan steps S4.4, S5.1-S5.2): R101–R102 Implemented. `statusBarView` projects the v2 status in the fixed order and `App.tsx` holds no state logic for it; the lane cell shows the OCR page or embedding window as a secondary line while keeping the engine's real rate. No requirement text changed. |
| 0.18 | 2026-12-04 | **Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029)**, plan step S1.7 ([review-2](../plans/2026-12-04-indexing-ocr-and-provider-speed/review-2.md)). No text changes at acceptance. R101–R102 stay Open. |
| 0.18 | 2026-12-04 | **Proposed amendment** (plan `2026-12-04-indexing-ocr-and-provider-speed`, step S1.6). Adds §3.7: R101, the v2 status bar as a pure `statusBarView` projection of v2 engine data in a fixed state order (explicit reindex, paused, scanning, fast lane, OCR, embedding with truncated coverage, issue, searchable), replacing the fallback to `index-progress` and `current_file` that kept "Watching · applying changes…" on screen; R102, the lane cell's activity line from SPEC-0007-R49 (OCR pages, embedded passages) with the real rate kept. en/pt strings are named in the rows; §4.9 and §6.1 follow. Accepted in S1.7 (row above). |
| 0.17 | 2026-12-04 | **R36 amended at the maintainer's direction (D-0220).** The Index health card keeps the neutral counts (last indexed, errors, pending, skipped, extraction issues, partially indexed) and no longer renders the per-reason partial-indexing or not-indexed lines in warning colour, where a healthy index read as broken. The active text channel's reason breakdown moves inside Settings › Advanced diagnostics as neutral informational rows from the same `HealthView`, and is absent when there is nothing to report. Tests `health_panel_hides_reason_breakdown` and `health_reasons_are_localized_in_diagnostics`; three new `settings.diagnostics.*` keys in en and pt. No command, storage, or engine change. |
| 0.16 | 2026-12-03 | **R35 amended at the maintainer's direction (D-0218).** The one-shot Cancel action moves out of the Index health header, where it read as cancelling the panel, into the indexing status controls and is labeled "Cancel indexing" (`folders.governor.action.cancel`, pt "Cancelar indexação"). It appears only while `IndexHealth.indexing` is true and calls `cancel_index`: the current file finishes and unfinished work stays pending (SPEC-0002-R10, SPEC-0007-R41). The v1 key `folders.health.action.cancel` stays in the catalogs per §4.10 but is no longer rendered. Test `cancel_indexing_is_grouped_with_the_indexing_controls`; §5.9 item 5 amended. No command, storage, or engine change. |
| 0.15 | 2026-12-03 | **R32/R36 amended at the maintainer's direction (D-0217).** A measurable coverage row always shows its locale-formatted percentage, including `100 %`; the old "percentage only when incomplete" rule is withdrawn. Index health now names the active text channel's not-indexed files by typed reason (`files_skipped`/`skipped_reasons`) and reports the live last-indexed/activity state after a v2 reindex. Tests `complete_coverage_keeps_the_percentage_visible`, `skipped_reasons_are_counted_and_carry_localized_keys`, `skipped_health_reasons_are_localized`, and `reindex_updates_health_without_a_restart`; new en/pt keys for the not-indexed line and each job result. No new command or storage. |
| 0.14 | 2026-12-03 | **R35 amended at the maintainer's direction (D-0211).** Full speed is a toggle, not a one-way action: while the engine reports `full_speed` the control stays enabled and pressing it calls `set_index_mode("default")`, showing the engine's own reply, so a user whose CPU is pegged at full speed goes back to the default mode without waiting for the backlog to drain or unplugging the charger (SPEC-0007-R4 already defines that transition). `folders.governor.note.fullSpeedTemporary` in both locales states the toggle. Tests `full_speed_toggle_requests_default_when_active` and `full_speed_toggle_stays_enabled_while_active`; §5.9 item 5 amended to match. No new command, no new string key, no storage; no other requirement changed. |
| 0.13 | 2026-12-03 | **R32 amended for field bug F3 (maintainer direction, ADR-0029, D-0205).** A root with no passages still reads complete when it holds indexed documents, but a root with no indexed document now reads "no documents indexed yet" with no percentage, bar, or counts, instead of "fully embedded 100 %". SPEC-0013-R19's engine value (`1.0` for `total = 0`) is unchanged; the desktop tells the two apart by the root's document count. Test `unindexed_root_is_not_reported_complete`. No other requirement changed. |
| 0.12 | 2026-12-03 | Doc correction (D-0210), separate from the v0.12 addendum: R52 and its §6.1 row now name the shell unit test as written, `reveal_document_reveals_an_allowlisted_file_without_opening_it`, which R52's status already recorded; R56 and its §6.1 row name the dormant e2e smoke as the script it is, `apps/desktop/tests/e2e/smoke.mjs` (`npm run test:e2e`), not a test function. No requirement text or status changed. |
| 0.12 | 2026-12-03 | **WP-5.12 desktop half implemented.** R98–R100 read Implemented. `src/api/types.ts` mirrors schema 2 (`first_seq`, `RefusalScope`, `not_measured`, `workload_split`); `diagnosticsSupported` accepts schemas 1 and 2; schema 2 merges by sequence number, anchored on the newest held event; provider cards list the latest refusal per scope under "Refusals", replacing the v0.11 "Last refusal" note. The `notFasterThanCpu` string now reads "Measured, but not faster than the CPU" (pt "Medido, mas não mais rápido que a CPU"), since unmeasured providers say `notMeasured`. Tests: `tests/unit/settings-diagnostics-scoped.test.ts`; `settings-view.test.ts` `scoped_refusal_line_is_rendered`. |
| 0.12 | 2026-12-02 | **Accepted v0.12 (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029; D-0197).** Accepted with SPEC-0012 v0.9. No requirement text changed at acceptance. R98–R100 stay Open for WP-5.12. |
| 0.12 | 2026-12-02 | **Draft revised after a returned review.** R98 also covers `mergeProviderDiagnostics`: schema-2 envelopes merge by sequence number (`first_seq`), so a repeated identical event after a rebuild is kept and R95/R100 read the true latest; §6.1 adds that test and maps `provider_state_and_refusals_are_localized` to R99; the §6.4 row needs indexing not paused. |
| 0.12 | 2026-12-02 | **Draft scoped refusals addendum, the desktop half of SPEC-0012 v0.9 / WP-5.12 (D-0193).** Adds §2.6, §3.6 (R98–R100), §4.20, §6.1 v0.12 tests, and a §6.4 row. The desktop reads diagnostics schema 1 and 2, localizes `not_measured` and `workload_split`, and lists each provider's latest refusal per model, component, and workload instead of v0.11's single "Last refusal" note. R1–R97 are unchanged except that R100 replaces R95's note format. Not Accepted. |
| 0.11 | 2026-12-02 | **WP-7.14 implemented.** R93–R97 read Implemented with the §6.1 tests: `src/settings/diagnostics.ts` (speed groups, latest-choice rows, `latencyKey`/`latencyMs`), `SettingsView.tsx` ("Measured speed" tables, "Last refusal" note, per-model chosen lines), the §4.19 `en`/`pt` keys, `tests/unit/settings-diagnostics-speed.test.ts`, and the R43 tests rewritten as §3.5 says (`settings-diagnostics.test.ts`, `settings-view.test.ts`). The §6.4 WP-7.14 manual row is still owed. |
| 0.11 | 2026-12-02 | **Accepted v0.11 (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029; D-0192).** Accepted after one returned review (speed-test loads emit `ProviderSelected`; R95 now states that "In use" is the latest load on schema 1, with the engine follow-up in §7.8 Q5). No requirement text changed at acceptance. R93–R97 stay Open for WP-7.14. R1–R92 are unchanged. |
| 0.11 | 2026-12-02 | **Draft readable provider diagnostics addendum for WP-7.14 (D-0191).** Adds §2.5, §3.5 (R93–R97), §4.19, §5.16, §6.1 v0.11 tests, a §6.4 manual row, and §7.8. The advanced-diagnostics provider section groups measurements by model and variant with providers side by side, shows "In use" over a stale refusal (kept as a labelled note), derives "Chosen for" from the latest choice per model and workload, states unmeasured energy once, and shows query latency in milliseconds. UI only; no engine, shell, or schema change. R1–R92 are unchanged. Not Accepted. Revised after a returned review: R95 states that on schema 1 "In use" is the latest load, which a speed test can set (§2.5, §5.16, §7.8 Q5, engine follow-up recorded); R93 picks the latest selection's `model_id`; R94 pins the column rule; §4.19 pins the chosen-line order; §6.1 adds `several_providers_can_be_in_use_at_once` and maps `unavailable_energy_is_stated_not_estimated` to R96; §6.4 checks after a search. |
| 0.10 | 2026-12-02 | **WP-7.13 implemented.** R87–R92 read Implemented with the §6.1 tests: `apps/desktop/src-tauri/src/file_icon/` (cache, validation, Windows and macOS providers), `src/search/fileIcons.ts`, `src/search/ResultIcon.tsx`, `tests/unit/search-file-icons.test.ts`. Doc corrections, no requirement text changed: §5.15 names the real 30 × 32 px tile (D-0190 note 2), and §4.18 records that Windows lookups are serialised by one lock (the shell's icon cache fails intermittently on concurrent first lookups). The §6.4 WP-7.13 manual row is still owed. |
| 0.10 | 2026-12-02 | **Accepted v0.10 (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029; D-0190).** No requirement text changed at acceptance. R87–R92 stay Open for WP-7.13 (R87's code and tests are in `cb2c9e6`; recording it Implemented is WP-7.13's). Seven non-blocking findings for the implementer are in D-0190: the raw `tauri::ipc::Response` arrives as an `ArrayBuffer` that `desktop.ts` wraps in a `Uint8Array`; the existing tile is 30 × 32 px, not 32 × 32; downscale a lookup larger than 64 px; build RGBA from the icon mask when the colour bitmap has no alpha; draw the macOS icon into its own bitmap context off the main thread; coalesce in-flight lookups past the 256-entry bound too; prove handle release by counting GDI objects. R1–R86 are unchanged. |
| 0.10 | 2026-12-02 | **Draft file-type badge and OS icon addendum for WP-7.13 (D-0189).** Adds §2.4, §3.4 (R87–R92), the `get_file_type_icon` row in §4.8.1, §4.18, §5.15, §6.1 v0.10 tests, a §6.4 manual row, and §7.7. The shell returns the OS default icon for an extension only (Windows `SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES`, macOS `NSWorkspace`; none on Linux), cached per extension; the result row shows it in the existing icon tile after the generic glyph, plus a coloured format badge on existing token pairs. No capability, CSP, engine, or ranking change. R1–R86 are unchanged. Not Accepted. |
| 0.9 | 2026-12-02 | **R81 amended at the maintainer's direction (D-0188).** Installing the WebGPU pack needs no restart (SPEC-0012-R39 v0.8): the "Restart Seeky to use the GPU" notice, its `settings.packs.webgpu.notice.restartToUse` key, and the backend card's "Restart to use" pill are removed; an installed pack the engine still does not offer reads "Unavailable". The test is renamed `webgpu_pack_installed_is_usable_without_restart_and_offers_remove`. |
| 0.8 | 2026-12-02 | **R35 amended at the maintainer's direction (D-0187).** The lane cell shows a time-remaining estimate when, and only when, the engine reports `eta_s` (SPEC-0007 v0.8 R44): a coarse duration rounded up, stated as holding at the current speed (`folders.lane.eta`, `folders.lane.etaSoon`, en and pt); the UI never computes one from `pending` and the rate. Additive: the other R35 behavior is unchanged. |
| 0.7 | 2026-12-01 | Editorial, no requirement text changed: §4.8.1 names `plan_first_run` and `apply_first_run`, which [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) §5.1 declares and the first-run Folders surface uses, so the inventory matches the typed client and `api-boundary.test.ts` (D-0176). |
| 0.7 | 2026-12-01 | Records only, no requirement text changed: R82, R85 and R86 read Implemented with the Settings tests their §6.1 rows name; R80 stays Open because the engine's pack projection carries no installed-size field, and R81, R83 and R84 stay Open. The NPU option and the OpenVINO IR diagnostics row are hidden in a 1.0 build with their wire values kept (D-0175). |
| 0.7 | 2026-12-01 | Records only: R80-R82 and R84-R86 used "In progress", which is not a requirement status, so they read Open with what is still owed; R83 stays Open. No requirement text changed. |
| 0.7 | 2026-11-30 | **Revision for [ADR-0053](../adr/0053-webgpu-replaces-cuda.md) (maintainer direction).** Supersedes v0.5's R65–R71 (CUDA) and adds §2.2, §3.2 (R80–R86), §4.16, §5.13, §6.1 v0.7 tests, and §7.5 for WP-7.12: the WebGPU pack row with size/installed size/MIT licence (no vendor terms), install/remove/restart, `WebGPU` in the provider override, the background-indexing switch, the one-time offer, localized WebGPU refusals and pack errors, and retirement of the PoC CUDA strings. |
| 0.6 | 2026-11-30 | **Accepted v0.6 (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029).** No requirement text changed at acceptance. R72–R79 stay Open for WP-7.10. R65–R71 are unchanged. |
| 0.6 | 2026-11-30 | Review correction (PR #138, still Draft): the history switch shows the boolean `search_history_enabled()` returns, so an unknown `search.history.enabled` value shows off (R76, SPEC-0002 R56). The turn-off dialog rules are unchanged. R65–R71 are unchanged. Not Accepted. |
| 0.6 | 2026-11-30 | Review correction (PR #138, still Draft): opening the turn-off dialog stops recording immediately; cancel keeps every entry and resumes recording; only confirm deletes, through `set_search_history_enabled(false)`. R76, §5.14, and §7.6 Q6. R65–R71 are unchanged. Not Accepted. |
| 0.6 | 2026-11-30 | **Draft search-history addendum for [ADR-0045](../adr/0045-local-search-history.md) / WP-7.10.** Adds §2.3, §3.3 (R72–R79), §4.17 (shell projections and normative `en`/`pt` keys, catalogs not edited here), §5.14 (commit rule, 2 s dwell, Settings switch), §6.1 v0.6 component tests, a §6.4 manual row, and §7.6. Covers the History list on the Search view, keyboard behavior, restore-and-run, delete and clear, and the on-by-default switch whose off path confirms deletion. R1–R71 are unchanged, including the CUDA revision R65–R71. Not Accepted. |
| 0.5 | 2026-11-30 | **Draft v0.5 CUDA revision for [ADR-0050](../adr/0050-opt-in-cuda-acceleration-pack-in-1-0.md) / WP-7.11 (Lane CU1).** Adds §2.2, §3.2 (R65–R71), §4.16 (shell projections, retired PoC keys, and normative `en`/`pt` key table), §5.13 (CUDA pack Settings flow), §6.1 WP-7.11 component tests, and §7.5 open questions. Covers the platform/GPU-gated "GPU acceleration (NVIDIA CUDA)" pack row, size and "results do not change" disclosure, NVIDIA terms acceptance gate, install progress, removal, restart notices, `Cuda` in provider override, background-indexing GPU switch, one-time dismissible offer, localized refusals/errors, and retirement of `settings.backend.cuda.*` PoC strings and "FP16 Gety export" copy. v1 (R1–R17) and v2 (R18–R64) are unchanged. |
| 0.1 | 2026-11-27 | Initial Draft for desktop experience v1 (WP-7.1 localization and WP-7.2 themes); WP-7.3–WP-7.9 deferred to later versions |
| 0.1 | 2026-11-27 | Added §7.3 forward decisions for v2 (Full speed, indexing labels, provider override, opt-in GPU tier) from ADR-0025; no v1 requirement changed |
| 0.1 | 2026-11-27 | Accepted at gate H2 with the §7.1 recommendation and §7.2 confirmations as written; unblocks WP-7.1 then WP-7.2 |
| 0.2 | 2026-11-27 | Addendum accepted by the maintainer: R17 (resizable preview, §5.5) joins v1 scope under WP-7.1; the close control stays visible at every width; no other requirement changed |
| 0.3 | 2026-11-29 | **Draft v2 (WP-7.3–WP-7.9).** Adds §2.1 (scope and WP mapping), §3.1 (R18–R60), §4.8–§4.15 (shell boundary and command inventory, frontend modules, event/schema-2 consumption, i18n policy with two new first segments, two-theme pairs, keyboard contract, provisional UI timings, testability before WP-7.8, CSP and file actions), §5.6–§5.12 (session lifecycle, stale/busy/failed, filters, folders/coverage/provisioning/governor, preview/locators, settings/notices/packs, error recovery), §6.1 v2 tests, §6.2 provisional measurements, §6.4 per-WP UX acceptance, §7.4 open questions. No v1 requirement, status, or section changed; the spec header and version move to the v2 draft state |
| 0.4 | 2026-11-29 | **Reviewer corrections applied (§7.4 Q2/Q3/Q4/Q5).** The transport addendum is now exactly eight items: the five command projections `config_snapshot`, `get_index_status`, `set_index_mode`, `reindex`, `get_provider_diagnostics`, the shell-owned `reveal_document`, and the `index-event`/`provider-diagnostics` channels; the invented `get_code_indexing`/`set_code_indexing` pair is removed. R34, R42, R44, and R46 are narrowed to their implementable halves, and R61 (provisioning repair), R62 (GPU-tier dismissal/acceptance), R63 (source-code control), and R64 (pack install/removal) are added as `Open (blocked: …)` with the missing surface named. R43 gains the `get_provider_diagnostics` initial read and R42 the `config_snapshot` read. R22/R25 now agree on a new session's first non-empty or final update; R35/R28 gain their missing named tests (`pause_and_resume_call_set_index_mode`, `mode_control_shows_the_engine_reply`, `page_up_and_page_down_move_by_the_visible_page`); DOM-level tests are marked `†` and assigned to the WP-7.8 `jsdom` + Testing Library harness with the dev dependencies named (§4.14). §6.2 uses the corpus's 45 dev queries, the consumer map is cited as SPEC-0002 §10.3, and §2.1 states that WP-4.3's session API is merged while its R46 shell commands remain WP-4.3 work. No v1 requirement or section changed |
| 0.4 | 2026-11-30 | Doc correction for [ADR-0045](../adr/0045-local-search-history.md): §2.1 no longer forbids search history; it stays out of v2 and is specified later under WP-7.10. No requirement changed |
