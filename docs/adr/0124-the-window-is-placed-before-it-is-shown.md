# ADR-0124 — The window gets its place before it is shown, and the shell remembers it

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-27
- **Related:** [ADR-0006](0006-narrow-webview-capabilities.md), [ADR-0012](0012-two-themes-minimal-ui-en-pt.md), [ADR-0015](0015-engine-first-architecture.md), [ADR-0076](0076-global-shortcut-and-autostart.md), [ADR-0095](0095-startup-critical-path.md), SPEC-0014 R13, R110, R125, R151 to R154 and §4.5, plan `2026-12-27-window-size-and-position`

## Context

Seeky opens its window at the same size every time and does not remember what a person
did with it. After a start with Windows, when Seeky waits in the tray, the first opening
covers the whole work area of a 4K screen, although the window asks for 1280 × 860
(report of the maintainer, 2026-12-27).

A start with `--autostart` makes the window seconds after sign-in and shows it minutes or
hours later. What was right for the screen at the start can be wrong at the opening: the
scale, the resolution, or the monitors may be others.

The usual cure is a plugin that restores the window. The maintainer asked that no cure show a
window that opens first and then moves or changes size.

## Decision

1. **The window is placed while it is hidden.** The shell sets the size, the position, and
   the maximized state, and then shows the window. It never moves or sizes a visible window.
2. **It is placed for the screens of that moment.** Once in `setup`, for every start, and
   again before each show that the shell does: tray, shortcut, second start, and the
   fallback of SPEC-0014-R13. A window that is already in its place is not touched. One that
   was closed to the tray while minimized is shown minimized and restored by the system.
3. **The first opening is 1280 × 860 logical**, centered on the main screen, with at most
   85% of the work area on each axis, and never below the minimum size.
4. **After that, the window opens where the person left it**, with its size in logical units.
   It is made smaller or moved only as far as the screen needs. A maximized window comes back
   maximized, on the monitor where it was maximized, and restores to its size. There is no
   setting for this.
5. **The shell keeps it in a file of its own**, `window-state.json` in the data directory. It
   writes when the window loses the focus, is closed to the tray, or the app exits, and only
   when something changed. The app ends only after the last write. No timer, no polling. A
   broken file means that nothing is remembered.
6. **No plugin and no new webview permission.**

## Consequences

- A person sees one window, in its final place, on every way to open it.
- A monitor that leaves, or a change of scale, cannot put the window out of reach.
- A shutdown of the computer loses at most a move made since the window last had the focus.
- With Wayland the compositor decides the position, and what the shell sets or keeps for it has
  no effect. The size and the maximized state are still remembered.
- On macOS the system maximizes a window a moment after it is asked to. When the shell shows a
  window that was maximized, it may be seen at its restored size first. This was read in the
  source of `tao` 0.38.0 and not run.
- A window at the corner of a screen that is too small for it stays on that screen, although a
  neighbour may show more of it. Otherwise each opening would move it again.
- The shell owns about 250 lines of geometry that a plugin would have had. They are a pure
  function with tests.
- Forbidden: moving or sizing the visible main window from the shell; showing it from the shell
  without placing it (except the minimized one of decision 2); keeping the window in the store of the engine (ADR-0015).

## Alternatives considered

| Option | Why not chosen |
|---|---|
| `tauri-plugin-window-state` 2.5.0 | It restores when the window is created, at sign-in, not at the opening. It keeps pixels without their scale. With its default flags it also restores visibility, against ADR-0076. It writes to disk only at exit. The rule that fits the window to the screen would still be ours |
| Always the same size | It forgets what the person chose. It stays as the first opening |
| Show, then correct | The person sees the jump |
| Fields in `shell-settings.json` | An older Seeky rewrites that file without fields that it does not know, and two parts of the shell would write one file |
| Create the window at the first opening | The theme, the frontend, and the first paint would start at the click |

## Evidence

Runs of a trial build, in `docs/plans/2026-12-27-window-size-and-position/trace.md`: a request
to show the window maximized, given at the start of the process, does not change it. The cause
of the large window at sign-in is not reproduced yet; the log record `window.geometry` is meant
to show it. Decisions 1 and 2 hold for any change that happens while the window is hidden.
No budget changes. The plan measures the time to the first window before and after.
