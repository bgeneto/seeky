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
| `--autostart` with a change of scale before the first opening | waits: it changes the screen of the person at the computer | |

1920 × 1290 is 1280 × 860 at 150%, the size that `tauri.conf.json` asks for.

**The request arrived.** A child process that was started in the same way read `flags=1, show=3` from its start information, which is "show maximized".

**Other programs.** No window manager runs on the machine, and no program that starts at sign-in names Seeky, except its own entry.
