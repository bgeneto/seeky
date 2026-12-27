# Open the window at a good size, and remember where it was

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer, 2026-12-27
- **Updated:** 2026-12-27
- **Branch:** plan/2026-12-27-window-size-and-position
- **Records:** ADR-0124, SPEC-0014 (R151 to R154, §4.5)

## Current state

- **Next:** nothing in this plan. The check after a real sign-in is in the maintainer queue; it says whether the large first opening is gone (D1).
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-desktop --lib window`
- **Notes for the next agent:**
  - The cause of the giant window is **not known**. Wave 2 cures any change of the hidden window (`trace.md`), but it was not seen after a real sign-in: do
    not call the giant window fixed before D1 or the manual check says so.
  - `changed_while_hidden` in the log is also written for the shell's own placing. Read it together with `before_first_show`.
  - `set_size` and `set_position` take effect at once only on the main thread. From another thread Windows queues them (`SWP_ASYNCWINDOWPOS` in
    `tao`), and `show` could come first. `show_and_focus_main` is also called from the thread that opens the engine.

## Context and goal

The maintainer reported two things on a 27-inch 4K screen at 150%:

1. Seeky does not remember the size and the position of its window.
2. When Seeky starts with Windows and waits in the tray, the **first** opening covers the whole work area. The window is not maximized, only that large.

The maintainer also asked that a cure must not show a window that opens and then moves or changes size.

What the code does today:

| Fact | Where |
|---|---|
| The window is created hidden, centered, 1280 × 860 logical. At 150% that is 1920 × 1290 pixels, half the width of a 4K screen | `apps/desktop/src-tauri/tauri.conf.json` |
| Nothing in Seeky changes the size or the position, and nothing stores them | search of `apps/desktop` |
| A normal start is shown by the frontend, once the theme is applied | `apps/desktop/src/theme/theme.ts`, `initializeWindow` |
| A start with `--autostart` stays hidden. The tray, the shortcut, or a second start shows it | `show_and_focus_main` in `tray.rs` |

So something outside our code makes the window large, between its creation and the end of the first `show`. Two suspects:

| Suspect | For it | Against it |
|---|---|---|
| **A. The screen is not ready.** The window is created seconds after sign-in, and a later change of scale or resolution changes its size | In the last session Seeky started about 4 seconds after Explorer | The scale at that sign-in was already 150%, as now |
| **B. The start instruction.** Windows can hand a program a "show maximized" request, which replaces the first `show` | It touches only the first opening, as reported | Not seen yet for programs that start at sign-in |

**The goal:** the first opening has a good size, later openings return to where the person left the window, and the window is never seen moving or changing
size by itself.

## Scope and non-scope

- In scope: the size, the position, and the maximized state of the main window, on every way to open it; the giant first opening.
- Not in scope:
  - A setting for this. Moving the window is the setting.
  - The layout inside the window: widths of panels, the last view, the last search.
  - The minimum size, 1000 × 680.
  - The position on Linux with Wayland: the compositor decides it. The size is still remembered.

## Approach and rejected alternatives

**One rule: the window gets its final place while it is hidden, and is shown after that.**

**Where the window opens.** A pure function takes the remembered state, the monitors, and the size of the window frame, and gives a place:

1. Nothing remembered: 1280 × 860 logical, but at most 85% of the work area and at least the minimum size, in the center of the main screen.
2. Something remembered: that size and position, on the monitor that holds most of it.
3. It does not fit, because a monitor left or its scale changed: it shrinks to the work area and moves until it is all visible. If no monitor holds any of
   it, it goes to the center of the main screen. A work area below the minimum size cannot hold the window: then its top left corner stays visible.
4. It was maximized: it opens maximized, and "restore" goes back to the remembered size.

The size is kept in logical units, so it stays right when the scale changes. The position is in the pixels of the desktop, which is how systems place
windows across monitors.

**When it is applied.**

- In `setup`, for every start. Tauri creates the window just before `setup`, and the frontend cannot show it before `setup` ends. A normal start needs
  nothing else, and the frontend does not change.
- Again before each `show` from the tray, the shortcut, a second start, or the fallback of SPEC-0014-R13. The function runs with the monitors of that moment.
  It changes the window only when the place is different, so the usual opening does no work.
- Both on the main thread, together with `show`.

**When it is remembered.** Move and resize events of a visible window, not minimized and not maximized, update the state in memory. It goes to disk when the
window loses the focus, is closed to the tray, or the app exits, and only when it changed. There is no timer and no polling. A shutdown of Windows loses at
most a move made since the window last had the focus.

A place that the shell had to shrink for a small screen does not replace the remembered one. When the large screen is back, so is the size.

**The file.** `window-state.json` in the data directory, written with a temporary file and a rename as `shell-settings.json` is:

```json
{ "version": 1, "width": 1280, "height": 860, "x": 960, "y": 380, "maximized": false }
```

It is a file of its own because an older Seeky rewrites `shell-settings.json` without the fields it does not know, and because the shortcut and the window
would write the same file from two places. A missing, broken, or absurd file means "nothing remembered".

**Costs (P4).** One read of about 100 bytes and a few window calls at the start. The gate is in Wave 2. No engine crate, model, or index is touched.

**Rejected:**

| Option | Why not |
|---|---|
| The plugin `tauri-plugin-window-state` 2.5.0 | It restores when the window is created, at sign-in, and not when the person opens it. It stores pixels without the scale, so a change of scale gives a wrong size. By default it also restores visibility and can open the window at sign-in. It writes to disk only at exit. We would still need the rule that fits the window to the screen, plus a dependency |
| Always the same size | Simple, and it needs no file, but it throws away the size a person chose. It stays as the first opening |
| Show first, then correct | This is the jump that the maintainer does not want |
| Remember only, without finding the cause | The giant window could be what gets remembered |
| Create the window only when it is first opened | The theme, the frontend, and the first paint would start at the click, and the first opening would be slow |

## Waves

### Wave 1 — Find the cause

- [x] S1.1 A log record `window.geometry` at three points: `created`, `before_first_show`, `after_first_show`. Each has the size, the position, the scale,
  the maximized flag, and the work area. Only numbers (SPEC-0017-R4). A fourth point, `changed_while_hidden`, catches what sizes a window nobody sees
- [x] S1.2 Reproduce it with a trial build that has its own identifier, so it has its own data directory and no model or index. Four runs: a normal start;
  `--autostart`; `--autostart` started with a "maximized" request (`Start-Process -WindowStyle Maximized`); `--autostart` with a change of scale before the
  first opening. Write `trace.md` in this folder and D1 with the cause and the cure. The fourth run was replaced (D1)
- [x] S1.3 Write the ADR and the SPEC-0014 requirements as `Open`; update the two indexes; get them accepted by a delegated review (ADR-0029)

How the three points decide:

| Before the first show | After it | Cause |
|---|---|---|
| Already large | Large | A: something changed the hidden window |
| 1280 × 860 | Large | B: the first `show` did it |
| 1280 × 860 | 1280 × 860 | Not reproduced |

For A, the place that is applied before each `show` is the cure. For B it is not enough, because the first `show` itself changes the window. D1 then picks a
way to use up that first `show` out of sight, and the trial build proves it.

If no run reproduces it, the record goes into the next build that the maintainer installs, and the maintainer queue asks for one sign-in and one opening from
the tray. Wave 2 can go on meanwhile. Wave 3 waits, so that a giant window is never remembered.

The change of scale in the fourth run changes the screen of the person at the computer: ask before it. `logging.rs` has the identifier as a constant, so the
trial build changes it there too, without a commit. Use one target folder and delete it at the end.

**Acceptance:** D1 names the cause with the numbers of a run, or says that it was not reproduced and the queue has the check.
**Tests:** `window_geometry_record_has_only_numbers`; `python tools/spec-tests/spec_tests.py --check`.

### Wave 2 — The first opening has a good size

- [x] S2.1 The pure function in a new module, `apps/desktop/src-tauri/src/window_placement.rs`, with its tests
- [x] S2.2 Apply it in `setup` and before each `show` of the shell, on the main thread, and follow the moves in memory, or a window that a person
  resized would open at the first size again

**Acceptance:** in the trial build, every run of S1.2 opens at 1280 × 860 logical, centered, and `before_first_show` equals `after_first_show`. The place costs
at most 5 ms in `setup`, and the median of `window.became_visible` over five starts stays within the spread of five starts without the change. A miss is
reported.
**Tests** (written first):

| Test | It proves |
|---|---|
| `the_first_opening_is_the_default_size_in_the_center` | 4K at 150% and full HD at 100% |
| `the_first_opening_leaves_room_on_a_small_screen` | The 85% limit, and the minimum size below it |
| `a_place_is_always_inside_one_work_area` | Property test: any state, any monitors, any scale, for a work area that holds the minimum size; below it, the title bar is visible |
| `a_change_of_scale_keeps_the_logical_size` | 100% to 150% and back |
| `a_missing_monitor_sends_the_window_to_the_main_screen` | Rule 3 |
| `the_window_is_placed_before_it_is_shown` | The order of the calls, with a fake window |
| `a_window_in_its_place_is_not_touched` | No call when nothing changes |
| `a_visible_window_is_never_moved` | The tray click on an open window |
| `a_window_closed_while_minimized_is_shown_before_it_is_restored` | It does not flash |
| `a_window_that_waits_to_be_maximized_follows_the_screens` | A maximize request made at sign-in is not taken for a maximized window |
| `a_move_in_the_middle_of_maximizing_is_not_a_place` | Windows tells the new rectangle before the new state |
| `a_window_maximized_on_another_monitor_opens_there` | Win+Shift+Arrow |

`startup_fallback_shows_only_a_hidden_window`, `startup_fallback_skips_show_when_started_hidden`, and
`restore_and_focus_unminimizes_shows_then_focuses` stay green.

### Wave 3 — It remembers

- [x] S3.1 `window-state.json`: read, check, write
- [x] S3.2 Read the file at the start, and write it on loss of focus, close, and exit, off the main thread
- [x] S3.3 The requirements become Implemented; `CHANGELOG.md`; the manual check in the maintainer queue

**Acceptance:** in the trial build, a window that is moved and resized comes back the same after a close to the tray, after Exit, and after a start with
`--autostart`; a maximized one comes back maximized and restores to its size. An idle Seeky writes nothing.
**Tests** (written first):

| Test | It proves |
|---|---|
| `window_state_round_trips` | Write and read |
| `a_broken_window_state_is_as_none` | Missing, cut, not JSON, zero, negative, and huge sizes, an unknown version: no panic, and the default place |
| `a_failed_write_does_not_stop_the_window` | A data directory that refuses the write |
| `a_maximized_window_keeps_its_normal_size` | The remembered size is the one before maximizing |
| `a_minimized_or_hidden_window_is_not_remembered` | No absurd position, and no place that the shell set |
| `a_place_made_smaller_does_not_replace_the_remembered_one` | The large screen comes back |
| `a_window_that_answers_later_does_not_replace_the_remembered_one` | Linux: the window takes the place of the shell after the show |
| `an_unchanged_state_is_not_written` | No write on each loss of focus |
| `the_last_place_is_written_before_the_app_ends` | Both ways out write first, and the engine closes after it |
| `a_window_state_from_the_file_places_the_window` | The next start uses the file |

**Manual check** (maintainer queue): sign out and in with "Start at login" on, open from the tray, and see the good size with no jump; move and resize, then
repeat; with a second monitor, unplug it and open.

## Affected files and modules

- `apps/desktop/src-tauri/src/`: `window_geometry.rs` (the log record), `window_placement.rs` (the pure function), `main_window.rs` (what applies it and
  follows the moves), `window_state.rs` (the file), all new; `lib.rs`, `tray.rs`
- `docs/`: the ADR, SPEC-0014, the two indexes, `maintainer-queue.md`, this folder; `CHANGELOG.md`

`tauri.conf.json`, `capabilities/default.json`, the frontend, and every engine crate stay as they are. D1 can add a file for the cure of B. If that cure needs
`unsafe`, SPEC-0001 §5.3 lists it, and that change goes back through review.

**Public contracts (AGENTS.md §4.2):** a new persisted file, `window-state.json`, and a new log record. An existing install has no such file and opens at the
default size once. An older Seeky ignores the file. No command, event, setting, or permission changes.

## Risks and rollback

| Risk | How it shows | What the plan does |
|---|---|---|
| The cause is neither A nor B | No run reproduces it | The record of S1.1 stays in the build and shows the numbers at the next sign-in |
| The content paints late at a new size | A short empty area at the first opening | The place is set in `setup`, long before most openings, and the background already has the color of the theme. The manual check looks for it |
| Two monitors with different scales: the move between them changes the size | A wrong size on the second screen | Position first, then size; the record compares the two. One monitor is available here, so the maintainer check covers it |
| The window opens where nobody can reach it | The person sees nothing | `a_place_is_always_inside_one_work_area` |

Rollback: each wave is a revert. A `window-state.json` that stays behind does nothing.

## Open questions

None. Approving the plan approves the three choices in it: 1280 × 860 with a limit of 85% for the first opening, a maximized window that comes back
maximized, and no setting.

## Decisions

### D5 — What the code review found (2026-12-27)

- By: llm:claude-opus-5-6, on a review by llm:claude-sonnet-5-6 with no blocking finding for Windows
- Linux: a window answers a request for a place later, so the shell took its own place for the person's. Fixed: `asked` in `main_window.rs`
- macOS: maximizing takes effect after the show, so the restored size may be seen for a moment. Left as it is and written in ADR-0124: a cure would delay the
  show there, and no Mac is at hand to see it
- A visible window that the system moves because its screen left is remembered where the system put it. R153 allows this, and Windows moves it back when the
  screen returns, which is remembered too. Left as it is; the manual check has this case
- Revert: none needed

### D4 — Wave 3 does not wait for the cause (2026-12-27)

- By: llm:claude-opus-5-6
- Options: wait for the fourth run or the next sign-in, as Wave 1 says; go on
- Chosen: go on. Wave 3 waited so that a giant window is never remembered. Now nothing that happens to a hidden window is remembered, and such a window opens
  in its place (`trace.md`). What is left is a cause that sizes the window after it is visible, which no evidence points to. The person would then size it once
- Revert: leave out Wave 3; Wave 2 works without it

### D3 — The numbers of the ADR and the requirements (2026-12-27)

- By: llm:claude-opus-5-6
- Options: the next free numbers on `main`; numbers that no open branch uses
- Chosen: ADR-0124, SPEC-0014-R151 to R154, version 0.53, because the branch of `2026-12-26-rebuild-damaged-index` has ADR-0123, R150, and 0.52
- Revert: renumber before the merge

### D2 — What the pure function does where the plan is silent (2026-12-27)

- By: llm:claude-opus-5-6
- Options: "the monitor that holds most of it" by area; by share of the window
- Chosen: by share. A neighbour with a larger scale would make the same window larger, cover more pixels, and pull over a window that lies wholly on another
  screen. The invisible resize border of Windows may lie outside the work area, or a window that was snapped to an edge would come back a little moved. A
  work area that cannot hold the minimum size gets the window at its corner, and the window stays there at the next opening
- Revert: `holder` in `window_placement.rs`

### D1 — The cause of the giant window (2026-12-27): not reproduced

- By: llm:claude-opus-5-6
- Options: A, the screen changes while the window is hidden; B, the start instruction
- Chosen: not B. The request "show maximized" reached the process and changed nothing (`trace.md`). A is left and not proven: no run made a window large by
  itself. The fourth run, a change of the scale of the maintainer's screen, was not made. A run that forces the size of the hidden window took its place: it
  shows the reported window before Wave 2 and the right one after it, for any cause that acts while the window is hidden, and it leaves the screen alone
- What stays open: a cause that sizes the window after it is visible. The check after a sign-in and the record `window.geometry` answer that
- Revert: none needed

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written, from a report of the maintainer, a read of the code, of `tao` 0.38.0, `tauri` 2.13.0, and
  `tauri-plugin-window-state` 2.5.0, and the logs of the last week. The giant window was not reproduced.
- 2026-12-27 — llm:claude-opus-5-6 — approved by the maintainer, with the three choices under Open questions. Work starts at S1.1.
- 2026-12-27 — llm:claude-opus-5-6 — S1.1: the log record. A normal start has no `before_first_show`, because the frontend shows the window. Next: S1.2.
- 2026-12-27 — llm:claude-opus-5-6 — S1.2, three of four runs: none is giant, and the start instruction is excluded (D1).
- 2026-12-27 — llm:claude-opus-5-6 — S1.3: ADR-0124 and R151 to R154, accepted by a delegated reviewer (llm:claude-sonnet-5-6) after one round with five
  findings: a window closed while minimized, one maximized on another monitor, a screen that is too small, Wayland, and the write at exit. Next: S2.1.
- 2026-12-27 — llm:claude-opus-5-6 — S2.1 and S2.2: the window is placed before each show. A hidden window that is made giant from outside opens at the good
  size and is never seen larger; before the change it opened giant. The place costs under 1 ms, and the start is as fast as before. Next: S3.1.
- 2026-12-27 — llm:claude-opus-5-6 — S3.1 and S3.2: the place is read at the start and written on loss of focus, close, and exit. Six starts in the trial build
  opened in the right place, with no other rectangle seen (`trace.md`). Next: S3.3.
- 2026-12-27 — llm:claude-opus-5-6 — S3.3: R151 to R154 are Implemented, the changelog and the manual check are written. The plan stays in progress: S1.2 has
  one run left, and the check after a real sign-in is in the maintainer queue.
- 2026-12-27 — llm:claude-opus-5-6 — code review by llm:claude-sonnet-5-6: nothing blocks on Windows; one defect on Linux fixed (D5). All checks of
  AGENTS.md §5 without hardware pass on this branch with `main` merged in.
- 2026-12-27 — llm:claude-opus-5-6 — done. The cause was not reproduced; the queue has the check after a sign-in (D1). Evidence: `trace.md`, 139 tests of the
  shell, and every check of AGENTS.md §5 without hardware, with `main` merged in.
