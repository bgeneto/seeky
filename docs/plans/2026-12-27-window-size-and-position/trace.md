# Trace: what makes the first opening so large

Trial builds have their own identifier, so their own data directory, log, and window. The window was measured twice: from outside, with
`GetWindowRect` and `GetClientRect`, and by the log record `window.geometry` (S1.1). Both gave the same numbers.

Machine: Windows 11 (build 26300), one 3840 × 2160 screen at 150%, work area 3840 × 2100.

## Runs of 2026-12-27, build of S1.1

| Run | Before the first show | After it |
|---|---|---|
| Normal start | not recorded, the frontend shows the window; at creation 1920 × 1290 at 949, 382 | the same |
| `--autostart`, opened by a second start | 1920 × 1290 at 949, 382, hidden | the same |
| `--autostart` with the request "show maximized", opened by a second start | 1920 × 1290 at 949, 382, hidden | the same, not maximized |
| `--autostart` with a change of scale before the first opening | not run: it changes the screen of the person at the computer; the forced size below took its place | |

1920 × 1290 is 1280 × 860 at 150%, the size that `tauri.conf.json` asks for.

**The request arrived.** A child process that was started in the same way read `flags=1, show=3` from its start information, which is "show maximized".

**Other programs.** No window manager runs on the machine, and no program that starts at sign-in names Seeky, except its own entry.

## Runs of 2026-12-27, before and after Wave 2

The build of S1.1 against the build of S2.2. The window waits hidden after `--autostart`, and a script changes it from outside. "Seen" is every rectangle of
the visible window in the 1.8 seconds around the opening, read about every millisecond.

| Step | Seen, build of S1.1 | Seen, build of S2.2 |
|---|---|---|
| The hidden window is set to 3840 × 2064 at 0, 0; first opening | 3840 × 2064 at 0, 0: **the giant window of the report** | 1942 × 1346 at 949, 377: the good size, and no other rectangle |
| Moved to 2000 × 1500 at 300, 200, closed to the tray, opened | the same place | the same place |
| Maximized, closed to the tray, opened | maximized | maximized |
| Restored | 2000 × 1500 at 300, 200 | 2000 × 1500 at 300, 200 |
| Minimized, closed, opened | the same place | the same place |

These are outer sizes; 1942 × 1346 is 1920 × 1290 inside. So any change of the hidden window, from whatever cause, is undone before the show. The runs do not
name the cause.

Five normal starts each:

| | Build of S1.1 | Build of S2.2 |
|---|---|---|
| `window.became_visible`, median (lowest to highest) | 493 ms (445 to 508) | 492 ms (454 to 505) |
| `setup.window_placement` | not there | 0.45 to 0.71 ms |

In one of the five starts with S2.2 the window was somewhere else three seconds after the show. The log has it in its place right after the show, and nothing
in Seeky moves a visible window, so it was most likely moved by hand: the computer was in use.

## Runs of 2026-12-27, build of S3.2

Each line is a new start of the program. The one before was stopped hard, not closed. "Seen" is as above, from the start of the process.

| Before the start | Start | Seen |
|---|---|---|
| No file | normal | 1942 × 1346 at 949, 377 |
| Moved to 2000 × 1500 at 300, 200, closed to the tray | normal | 2000 × 1500 at 300, 200 |
| The same | `--autostart`, opened by a second start | 2000 × 1500 at 300, 200 |
| Maximized, closed to the tray | normal | maximized; "restore" gives 2000 × 1500 at 300, 200 |
| The same | `--autostart`, opened by a second start | maximized |
| A broken file | normal | 1942 × 1346 at 949, 377, and one warning in the log |

- No start showed a second rectangle.
- The file is written when the window is closed to the tray, and when it loses the focus: moved with the focus and then minimized, the new place was in the
  file. A window that a script moves while it never had the focus is written at the next of these moments, not at once.
- Maximized, restored, maximized again, and closed: the file was not written again, because nothing changed.
- `setup.window_placement` with the read of the file: 0.9 to 3.4 ms in this debug build. The gate is 5 ms.
- Not run here: the tray's Exit (a test covers the order), a real sign-in, and a second screen. They are in the maintainer queue.
