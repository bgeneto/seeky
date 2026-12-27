# The tray menu speaks the language of the window

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-27
- **Updated:** 2026-12-27
- **Branch:** `main` (the maintainer asked for it in this session, 2026-12-27)
- **Records:** SPEC-0014 (R156, §4.8.1)

## Current state

- **Next:** nothing. The check in the application is in the maintainer queue.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-desktop --lib tray::`
- **Notes for the next agent:** plan `2026-12-27-window-size-and-position` also changes `tray.rs`, in other lines.

## Context and goal

The tray menu read its language from `LC_ALL`, `LC_MESSAGES`, and `LANG`. Windows does not set them, so the menu was in English, whatever the person chose
in Settings. The goal: the menu has the language of the window, and changes with it.

## Scope and non-scope

- In scope: the five items of the menu.
- Not in scope: a new place to store the language. It stays in the storage of the window (SPEC-0014-R4).

## Approach and rejected alternatives

The window owns the language and resolves "System default". It sends the result to the shell with one new command, `set_tray_locale`, when it loads and
after each change. It loads before the engine is ready and also when it stays hidden, so the menu is right from the start of the page.

The shell keeps the language and the indexing mode in one state. Each change writes the menu on the main thread from the newest state, so a change of
language and a pause at the same moment cannot undo each other. The environment decides only until the window speaks.

| Rejected | Why |
|---|---|
| Ask the system for its language in the shell | It ignores the choice in Settings |
| Store the language in `shell-settings.json` | A second copy of one setting, for the short time before the page loads |
| Send the texts from the catalogs | The menu needs its text before the page exists, so the shell has to keep its own |

## Waves

### Wave 1 — The language of the menu

- [x] S1.1 The command, the shared state, the call from the language provider, SPEC-0014-R156, the changelog, and the manual check in the queue

**Acceptance:** every item follows the language at the start and after a change, and a paused Seeky still offers to resume.
**Tests:** `the_tray_hears_the_language_at_the_start_and_after_a_change`, `tray_locale_takes_the_names_of_the_catalogs`,
`pause_label_follows_the_language_and_the_mode`, `pause_label_follows_a_mode_changed_outside_the_tray`.

## Affected files and modules

- `apps/desktop/src-tauri/src/`: `tray.rs`, `lib.rs`, a test in `projections.rs`
- `apps/desktop/src/`: `api/desktop.ts`, `i18n/I18nProvider.tsx`, `main.tsx`; `apps/desktop/tests/unit/`
- `docs/`: SPEC-0014, its index, `maintainer-queue.md`, this folder; `CHANGELOG.md`

**Public contracts (AGENTS.md §4.2):** one new command of the shell for its own window. Nothing is stored, and no permission changes.

## Risks and rollback

If the call fails, the menu keeps its text, as before this plan. Rollback: revert the commit.

## Open questions

None.

## Decisions

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written and S1.1 landed, at the request of the maintainer. The native menu was not checked by hand; that is in
  the maintainer queue.
