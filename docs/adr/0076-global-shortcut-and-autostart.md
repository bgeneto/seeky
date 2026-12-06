# ADR-0076 — Global shortcut activation and start-at-login (autostart)

- **Status:** Accepted (maintainer directive, 2026-12-06)
- **Date:** 2026-12-06
- **Renumbered:** from ADR-0075 on 2026-12-06, after ADR-0075 (code semantic distillation) merged first.
- **Related:** [ADR-0006](0006-narrow-webview-capabilities.md),
  [ADR-0012](0012-two-themes-minimal-ui-en-pt.md),
  [ADR-0015](0015-engine-first-architecture.md),
  [ADR-0022](0022-permissive-license-gate.md),
  [ADR-0072](0072-linux-packages-and-tag-releases.md),
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) v0.22 (R108–R111)
- **Amends:** None (additive shell capability and Settings controls).

## Context

Seeky runs in the background via close-to-tray so real-time file watching and
indexing continue uninterrupted, but users on Windows and Linux had no way to:

1. Summon Seeky's search bar from any application with a global keyboard
   shortcut, or customize/disable that shortcut in Settings.
2. Start Seeky automatically at user login so background indexing and instant
   global search are ready after boot.

Both capabilities are OS-level desktop-shell integrations that must respect
Seeky's architecture: the engine (`seeky-engine`) stays headless and
UI-independent (ADR-0015), webview capabilities stay narrow (ADR-0006),
dependencies obey the permissive license gate (ADR-0022), and startup remains
non-blocking with no flash or broken window state (SPEC-0014-R13).

## Decision

1. **Dependencies (Rust-only, desktop-only):** Add the official Tauri v2
   plugins `tauri-plugin-global-shortcut` and `tauri-plugin-autostart`
   (`Apache-2.0 OR MIT`, ADR-0022 allowed) to `seeky-desktop` only. Do not add
   their JS packages or expand `capabilities/default.json`; expose all controls
   through narrow Rust Tauri commands (`get_global_shortcut`,
   `set_global_shortcut`, `get_autostart`, `set_autostart`,
   `get_started_hidden`) and one event (`shortcut-focus-search`).
2. **Global shortcut default and behavior:**
   - The default global shortcut is `Alt+Space`, configurable or disableable
     (`null`) in Settings.
   - Pressing the registered shortcut always restores, shows, and focuses the
     main window and focuses the search input (switching to the Search view if
     needed). It never hides the window.
   - Custom shortcuts must include at least one modifier key (`Ctrl`, `Alt`,
     `Shift`, or `Super`) and a non-modifier key.
   - Configuration persists atomically in `shell-settings.json` (version 1)
     inside `app_data_dir`, owned exclusively by `seeky-desktop`. Missing or
     corrupt files fall back to the default without failing startup.
   - Registration failures (such as a conflict with another application or
     Linux Wayland compositor restrictions) never crash or block startup; they
     are surfaced as typed statuses (`conflict`, `unsupported_wayland`,
     `error`) in Settings, and changing a shortcut rolls back to the previous
     working registration on failure.
3. **Start at login (autostart) default and behavior:**
   - Autostart is **off by default** (opt-in in Settings).
   - Enabling autostart registers the executable with `--autostart` through
     `tauri-plugin-autostart` (Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`;
     Linux `~/.config/autostart/*.desktop`). The OS registration is the single
     source of truth.
   - When launched with `--autostart`, Seeky initializes its theme and
     background engine/models as normal, keeps the main window hidden in the
     system tray (suppressing both the frontend initial `show()` and the shell
     startup show fallback), and reveals the window only when the user clicks
     the tray icon, triggers the global shortcut, or launches a second instance.
   - If `get_started_hidden` fails on the frontend, startup fails open and
     shows the window (preserving SPEC-0014-R13).

## Consequences

- **Positive:** Instant global search from any app on Windows and Linux X11,
  silent login-time readiness in the system tray, zero engine changes, zero
  webview capability expansion, and no drift between Seeky Settings and OS
  startup managers.
- **Negative:** Linux Wayland sessions do not support X11 global hotkey grabs
  universally; Settings detects Wayland failure and explains how to bind
  `seeky` in the desktop environment's shortcut settings (which focuses the
  running instance via `tauri-plugin-single-instance`).
- **Follow-up:** Revisit native Wayland `org.freedesktop.portal.GlobalShortcuts`
  support once upstream `tauri-plugin-global-shortcut` / `global-hotkey`
  exposes it cleanly.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Expose `@tauri-apps/plugin-global-shortcut` and `@tauri-apps/plugin-autostart` directly to the webview | Widens `capabilities/default.json` (contrary to ADR-0006 and SPEC-0014-R18) and delays hotkey registration until the webview loads |
| Store the shortcut in SQLite via `seeky-engine` | Violates ADR-0015 (engine is headless and UI-independent) and adds an unnecessary schema/API surface |
| Toggle (hide when already focused) on shortcut press | Maintainer chose always-show-and-focus so pressing the shortcut predictably lands the user in the search bar |
| Enable autostart by default | Opt-in respects user control and matches Seeky's conservative defaults |
