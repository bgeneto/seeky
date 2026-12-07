# Search result context menu and OS file clipboard

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-07
- **Updated:** 2026-12-07
- **Branch:** `plan/2026-12-07-search-result-context-menu`
- **Records:** none

## Current state

- **Next:** none (all waves complete; manual `tauri dev` check queued in `docs/plans/maintainer-queue.md`).
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace` and `npm --prefix apps/desktop run test:unit`
- **Notes for the next agent:** Before branching or committing, note that the local checkout had unrelated uncommitted folder-removal changes in `apps/desktop/src/indexing/*` and `App.tsx`/`App.css`; ensure a clean base or worktree before starting implementation.

## Context and goal

Right-clicking a search result row in the desktop app (`apps/desktop/src/search/SearchView.tsx`) currently opens the WebView's default browser context menu (`Back`, `Refresh`, `Save as`, `Print`, `More tools`), which exposes irrelevant browser actions and none of Seeky's file operations.

Goal: replace the default WebView context menu on non-editable surfaces with a native-feeling, keyboard-accessible custom context menu for search result rows that supports:

1. **Open** (opens the file with the OS default application via `open_document`)
2. **Show in folder** (reveals the file in the OS file manager via `reveal_document`)
3. *(separator)*
4. **Copy file** (places the actual file on the OS clipboard via a new narrow Tauri command `copy_document_file`, so the user can paste it into Explorer/Finder, email, or chat)
5. **Copy path** (copies the cleaned full path as plain text)
6. **Copy file name** (copies the filename as plain text)
7. **Copy snippet** (copies the matched excerpt text; shown only when the hit has non-empty snippet text)

## Scope and non-scope

- In scope:
  - New narrow Tauri command `copy_document_file(id: String)` resolving document IDs through `Engine::document_path` with the same existence and path-normalization checks as `reveal_document`, and writing the file reference to the OS clipboard on Windows, macOS, and Linux using zero new crate dependencies.
  - Typed frontend IPC binding `COMMANDS.copyDocumentFile` / `api.copyDocumentFile(docId)` in `apps/desktop/src/api/desktop.ts`.
  - Pure context-menu view-model and positioning/keyboard logic (`apps/desktop/src/search/contextMenu.ts`) and reusable accessible `ContextMenu` component (`apps/desktop/src/components/ContextMenu.tsx`).
  - Right-click handling on search result rows in `SearchView.tsx` (selecting the row on right-click, opening the menu clamped to the viewport, dismissing on Escape / outside click / scroll / window blur).
  - Suppressing the default WebView context menu on non-editable UI areas while preserving native Cut/Copy/Paste on `<input>`, `<textarea>`, `[contenteditable]`, and non-empty user text selections (e.g. inside the preview pane).
  - Toast feedback for copy actions, localized `en`/`pt` strings, and light/dark theme styling.
  - Unit and component tests (Rust + TypeScript) covering all pure logic, IPC rejection paths, keyboard navigation, and menu actions.
- Not in scope:
  - Context menus for indexed folders, search history items, or preview pane text (keep native text selection menu in the preview pane).
  - Multi-select of search results or destructive file operations (delete/rename/move — Seeky is strictly read-only on user files).
  - Adding any third-party clipboard crate or Tauri clipboard plugin.

## Approach and rejected alternatives

### OS file clipboard (`copy_document_file`)

- **Chosen:** A small, target-gated module `apps/desktop/src-tauri/src/file_clipboard/` using dependencies already in `apps/desktop/src-tauri/Cargo.toml`:
  - **Windows:** `windows` 0.62 (`Win32_System_DataExchange`, `Win32_System_Memory`, `Win32_UI_Shell`) writing a UTF-16 `DROPFILES` + double-null-terminated path buffer as `CF_HDROP` via `OpenClipboard` / `EmptyClipboard` / `SetClipboardData` / `CloseClipboard` (audited `unsafe` with `// SAFETY:` comments, mirroring `file_icon/windows.rs`).
  - **macOS:** `objc2-app-kit` + `objc2-foundation` (`NSPasteboard`, `NSURL`, `NSArray`) calling `clearContents` and `writeObjects` with `[NSURL fileURLWithPath:]` (mirroring `file_icon/macos.rs`).
  - **Linux:** Writing a percent-encoded `file://` URI to `wl-copy --type text/uri-list` (when `WAYLAND_DISPLAY` is set and `wl-copy` is available) or `xclip -selection clipboard -t text/uri-list` (X11 fallback), returning a clean typed error if neither tool is present.
  - Follows the `reveal_document` security boundary (SPEC-0014 §4.15): the frontend passes only `doc_id`; Rust resolves `Engine::document_path(&id)`, rejects unknown/stale IDs before any OS call, strips `\\?\` via `openable_path`, and dispatches through a `FileClipboardActions` trait so unit tests are 100% hardware-free.
- **Rejected alternative 1 — `tauri-plugin-clipboard-manager`:** Only supports text/image/HTML, not file lists (`CF_HDROP` / `NSFilenamesPboardType` / `text/uri-list`), and would add a new dependency and webview capability.
- **Rejected alternative 2 — `arboard` / `clipboard-rs`:** Adds new third-party dependencies for a ~60-line per-platform API we already have native bindings for in `Cargo.toml`.

### Context menu UI & WebView default-menu suppression

- **Chosen:** A lightweight custom HTML/CSS `role="menu"` overlay (`ContextMenu.tsx`) rendered in React with pure positioning/clamping and keyboard navigation (`contextMenu.ts`), styled with existing light/dark theme tokens (`--surface`, `--border`, `--text`, `--accent`). Global `contextmenu` listener in `App.tsx` calls `preventDefault()` unless the target is an editable control (`input`, `textarea`, `isContentEditable`) or the user has a non-collapsed text selection.
- **Rejected alternative — Native OS popup menu via `tauri::menu::Menu::popup`:** Requires round-tripping menu construction and click events through Rust/IPC, loses consistent cross-platform icon/separator styling and unit testability in jsdom, and complicates keeping the menu synchronized with React row selection.

## Waves

### Wave 1 — Shell `copy_document_file` command and OS file clipboard

- [x] S1.1 Add target-gated `apps/desktop/src-tauri/src/file_clipboard/` (`mod.rs`, `windows.rs`, `macos.rs`, `linux.rs`) and Cargo features for `windows`/`objc2-foundation`/`objc2-app-kit` with hardware-free unit tests for `CF_HDROP` buffer encoding and `file://` URI encoding.
- [x] S1.2 Add `copy_document_file` command in `apps/desktop/src-tauri/src/projections.rs` (wired in `lib.rs`) behind a `FileClipboardActions` trait with unit tests for unknown IDs, stale paths, and valid resolution; add `COMMANDS.copyDocumentFile` and `api.copyDocumentFile` in `apps/desktop/src/api/desktop.ts`.

**Acceptance:** `copy_document_file` rejects unknown or missing files before touching the OS clipboard, passes the normalized path to the clipboard adapter for valid documents, compiles cleanly on Windows/macOS/Linux targets, and adds zero new crates.
**Tests:** `dropfiles_buffer_encodes_utf16_path_with_double_null`, `file_uri_percent_encodes_spaces_and_non_ascii`, `copy_document_file_passes_normalized_path_to_clipboard`, `copy_document_file_rejects_an_unknown_id_before_any_os_call`, `copy_document_file_rejects_a_stale_path_before_any_os_call`.

### Wave 2 — Pure context menu model, component, styling, and i18n

- [x] S2.1 Add pure module `apps/desktop/src/search/contextMenu.ts` (menu item construction for `ResultRow`, viewport edge clamping, keyboard index movement, and editable/selection target check for default-menu suppression) and unit tests in `apps/desktop/tests/unit/search-context-menu.test.ts`.
- [x] S2.2 Add `apps/desktop/src/components/ContextMenu.tsx`, required icon glyphs (`copy`, `externalLink`, `fileText`, `clipboard`) in `Icon.tsx`, light/dark styles in `App.css`, and `en`/`pt` catalog keys + operation error keys in `en.json`, `pt.json`, and `operations.ts`.

**Acceptance:** Menu items match the agreed list (omitting `Copy snippet` when snippet is blank), menu coordinates stay inside the viewport, `ArrowUp`/`ArrowDown`/`Home`/`End`/`Enter`/`Escape` behave per WAI-ARIA menu pattern, `en`/`pt` catalogs have parity, and `theme:check` passes.
**Tests:** `builds_all_menu_items_when_snippet_is_present`, `omits_copy_snippet_when_snippet_is_blank`, `clamps_menu_position_within_viewport`, `moves_active_index_across_enabled_items_with_wrap`, `allows_native_context_menu_on_inputs_and_text_selections_only`.

### Wave 3 — SearchView & App integration, verification, and docs

- [x] S3.1 Wire `onContextMenu` on search result rows in `SearchView.tsx` (selecting the right-clicked row and opening `ContextMenu`), connect Open / Show in folder / Copy file / Copy path / Copy file name / Copy snippet handlers with toast confirmations and error handling in `App.tsx`, add global non-editable `contextmenu` suppression, and add component tests in `apps/desktop/tests/unit/search-context-menu-ui.test.ts`.
- [x] S3.2 Update `CHANGELOG.md` (`Unreleased`), queue the manual two-theme × two-locale + OS paste verification in `docs/plans/maintainer-queue.md`, and run the full green verification suite.

**Acceptance:** Right-clicking any search result row opens Seeky's custom menu instead of the browser menu, selects that row, executes every action with appropriate toast/error feedback, and right-clicking blank app chrome never shows the WebView default menu while inputs and selected preview text keep native copy/paste.
**Tests:** `right_click_on_result_selects_row_and_opens_context_menu`, `context_menu_actions_dispatch_ipc_and_clipboard_with_toast`, `context_menu_closes_on_escape_and_outside_click`, `suppresses_default_context_menu_on_non_editable_surfaces`.

## Affected files and modules

- Rust shell (`apps/desktop/src-tauri/`):
  - `Cargo.toml` (additional feature flags on existing `windows`, `objc2-foundation`, `objc2-app-kit` dependencies)
  - `src/file_clipboard/mod.rs`, `windows.rs`, `macos.rs`, `linux.rs` (new)
  - `src/projections.rs` (`FileClipboardActions`, `copy_document_file`)
  - `src/lib.rs` (register `projections::copy_document_file` in `generate_handler!`)
- Desktop frontend (`apps/desktop/`):
  - `src/api/desktop.ts` (public contract addition: `COMMANDS.copyDocumentFile`, `DesktopApi.copyDocumentFile`)
  - `src/search/contextMenu.ts` (new pure module)
  - `src/components/ContextMenu.tsx` (new UI component)
  - `src/components/Icon.tsx` (new icon paths)
  - `src/search/SearchView.tsx` (row `onContextMenu` hook)
  - `src/App.tsx` (menu action handlers, toast notifications, global non-editable `contextmenu` suppression)
  - `src/App.css` (context menu styles in both themes)
  - `src/i18n/operations.ts`, `src/i18n/locales/en.json`, `src/i18n/locales/pt.json`
  - `tests/unit/search-context-menu.test.ts`, `tests/unit/search-context-menu-ui.test.tsx` (new)
- Docs:
  - `CHANGELOG.md`, `docs/plans/maintainer-queue.md`

Compatibility: additive only. No existing Tauri command, event, persisted setting, or SQLite schema changes.

## Risks and rollback

- **Windows `CF_HDROP` unsafe FFI / clipboard contention:** Another process may briefly hold the clipboard (`OpenClipboard` fails). Mitigation: retry briefly (e.g., 3 attempts with short backoff or clean typed error) and never leak `HGLOBAL` (`GlobalFree` on `SetClipboardData` failure; OS owns the handle once `SetClipboardData` succeeds). Rollback: revert Wave 1 commit.
- **macOS / Linux cross-platform compilation:** CI compiles on Windows, macOS, and Linux, so target-gated feature flags (`NSPasteboard`, `NSURL`, `NSArray`) must match `objc2` 0.3 APIs cleanly. Rollback: revert Wave 1 commit.
- **Over-suppressing native context menu:** Blocking `contextmenu` too broadly would break Copy/Paste in the search box or preview pane text selection. Mitigation: unit-tested `shouldAllowNativeContextMenu` predicate that explicitly permits `<input>`, `<textarea>`, `[contenteditable]`, and non-collapsed text selections. Rollback: revert Wave 3 commit.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | None — menu items and UX details were confirmed with the maintainer before drafting. | — | — | — |

## Decisions

## Log

- 2026-12-07 — agent — draft plan written for maintainer approval.
- 2026-12-07 — antigravity — plan approved by maintainer; created worktree `T:/seeky-worktrees/search-result-context-menu` on `plan/2026-12-07-search-result-context-menu` and claimed S1.1.
- 2026-12-07 — antigravity — completed S1.1 (target-gated OS file clipboard module + tests + clippy clean); claimed S1.2.
- 2026-12-07 — antigravity — completed S1.2 (`copy_document_file` Tauri command + `FileClipboardActions` seam + `desktop.ts` API + 91 Rust tests + 520 frontend tests); Wave 1 green; claimed S2.1.
- 2026-12-07 — antigravity — completed S2.1 (`search/contextMenu.ts` pure model + 6 unit tests); claimed S2.2.
- 2026-12-07 — antigravity — completed S2.2 (`ContextMenu.tsx`, `Icon.tsx` glyphs, light/dark `App.css`, `en`/`pt` catalogs, `operations.ts`); Wave 2 green; claimed S3.1.
- 2026-12-07 — antigravity — completed S3.1 (`SearchView.tsx` + `App.tsx` wiring, global non-editable `contextmenu` suppression, 4 UI tests, 530/530 passing); claimed S3.2.
- 2026-12-07 — antigravity — completed S3.2 (`CHANGELOG.md`, `maintainer-queue.md`, full green check: `cargo fmt`, `clippy` with/without `hw-tests`, `cargo test --workspace`, `spec_tests.py`, `plan_status.py`, desktop `format:check`/`theme:check`/`i18n:check`/`build`/`test:unit` 530/530; `cargo deny check` bans/licenses/sources ok, pre-existing `serde_json` advisory); plan closed as `done`.
