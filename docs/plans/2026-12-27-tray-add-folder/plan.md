# Add a folder from the tray menu

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-27
- **Updated:** 2026-12-27
- **Branch:** `main` (the maintainer asked for it in chat, 2026-12-27)
- **Records:** SPEC-0014 (R155)

## Current state

- **Next:** nothing. The check in the application is in the maintainer queue.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-desktop --lib tray::`
- **Notes for the next agent:** plan `2026-12-27-window-size-and-position` also changes `tray.rs`, in other lines.

## Context and goal

The maintainer reported that the tray menu has no item to add a folder. Today it takes three steps: open the window, go to **Local Files**, and click
**Add folder**. The goal: one click in the tray menu opens the folder dialog of the system, and the chosen folder is added and indexed.

## Scope and non-scope

- In scope: the menu item in en and pt, the event to the window, and one dialog at a time.
- Not in scope: the language of the tray menu. It follows the environment (`LANG`), not the language chosen in Settings, for every item.

## Approach and rejected alternatives

The new item **Add folder…** ("Adicionar pasta…") stands after **Open Seeky**. A click shows the main window and emits `tray-add-folder`, as **Settings**
does with `tray-open-settings`. The UI then runs the same `addFolder` as the button in **Local Files**: the same dialog, the same `add_root`, the same
messages, and the same view at the end.

While a folder dialog is open, the window is blocked but the tray is not, so a second click could open a second dialog. `addFolder` ignores a call while
its dialog is open.

| Rejected | Why |
|---|---|
| Open the dialog from the shell with the window hidden | A second path to add a folder, with its own errors and texts, and no place to show a refused folder (ADR-0052) |
| A new command | Nothing new to ask the engine |

Before the engine is ready the UI is not mounted, so the click only shows the window with the startup surface, as with **Settings**.

## Waves

### Wave 1 — The menu item

- [x] S1.1 The item, the event, the listener, the guard, SPEC-0014-R155, the changelog, and the manual check in the queue

**Acceptance:** a click opens the dialog once; a chosen folder is added and **Local Files** shows; a cancelled dialog changes nothing.
**Tests:**

| Test | It proves |
|---|---|
| `tray_actions_parse_all_declared_menu_ids`, `tray_labels_differ_between_english_and_portuguese` | The item and its two labels |
| `the_tray_adds_a_folder_through_the_folder_dialog` | Dialog, `add_root`, and view, in en and pt |
| `a_cancelled_folder_dialog_from_the_tray_changes_nothing` | No `add_root`, same view |
| `a_second_click_does_not_open_a_second_folder_dialog` | One dialog at a time, and the next click works again |

## Affected files and modules

- `apps/desktop/src-tauri/src/tray.rs`; `apps/desktop/src/api/desktop.ts`, `apps/desktop/src/App.tsx`; `apps/desktop/tests/unit/`
- `docs/`: SPEC-0014, its index, `maintainer-queue.md`, this folder; `CHANGELOG.md`

**Public contracts (AGENTS.md §4.2):** one more tray item and one more event from the shell to its own window. Nothing is stored, and no command,
setting, or permission changes.

## Risks and rollback

The dialog could open behind another window. The window is shown and focused first, and the dialog belongs to it; the manual check looks for it.
Rollback: revert the commit.

## Open questions

None.

## Decisions

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written, from a request of the maintainer.
- 2026-12-27 — llm:claude-opus-5-6 — S1.1 landed with its tests. The native menu and the dialog were not checked by hand; that is in the maintainer queue.
