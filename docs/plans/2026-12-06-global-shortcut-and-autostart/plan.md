# Global shortcut activation and start-at-login (autostart)

- **Status:** done
- **Owner:** agent:antigravity
- **Approved:** maintainer (in session, 2026-12-06)
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-global-shortcut-and-autostart`
- **Records:** [ADR-0076](../../adr/0076-global-shortcut-and-autostart.md), [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) v0.22 (R108–R111)

## Current state

- **Next:** none — all waves complete; manual OS verification queued in `docs/plans/maintainer-queue.md`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace && cd apps/desktop && npm run test:unit`
- **Notes for the next agent:** Maintainer approved all four design decisions on 2026-12-06: default shortcut `Alt+Space` (editable/disableable in Settings), always show-and-focus search on press (never hide), autostart off by default and launches minimized in the system tray (`--autostart`), implemented on this plan branch.

## Context and goal

Seeky is a local desktop search engine that lives in the system tray when closed (`apps/desktop/src-tauri/src/tray.rs`), but it currently lacks two fundamental desktop-integration features on Windows and Linux:

1. **Global shortcut activation:** Users cannot summon Seeky's search bar from any application using a keyboard shortcut, nor configure or disable that shortcut in Settings.
2. **Start at login (autostart):** Users cannot configure Seeky to launch automatically after OS login (Windows Registry `HKCU\...\Run` / Linux XDG `~/.config/autostart/*.desktop`) so background indexing and instant hotkey search are immediately available.

The goal of this plan is to add both features cleanly within Seeky's narrow-shell architecture (ADR-0006, ADR-0015), with zero engine changes, zero new webview permissions, full `en`/`pt` localization, two-theme compliance, and hardware-free unit tests.

## Scope and non-scope

- **In scope:**
  - `tauri-plugin-global-shortcut` and `tauri-plugin-autostart` (official Tauri v2 plugins, `Apache-2.0 OR MIT`) added as Rust-only desktop dependencies in `apps/desktop/src-tauri/Cargo.toml` and workspace `Cargo.toml`.
  - Shell-owned atomic JSON persistence (`shell-settings.json` in `app_data_dir`) for the configured global shortcut (`version: 1`, default `"Alt+Space"`, `null` when disabled).
  - Global shortcut registration on startup (non-fatal on conflict or Wayland restriction), live re-registration with rollback on failure, and always-show-and-focus-search behavior (`tray::show_and_focus_main` + `"shortcut-focus-search"` event).
  - Honest Linux Wayland detection/reporting (`unsupported_wayland`) when the compositor does not allow X11 global hotkey grabs.
  - Autostart management via `tauri-plugin-autostart` passing `--autostart`, off by default.
  - `--autostart` launch detection in the shell: suppresses initial window show (`spawn_startup_show_fallback` and frontend `initializeWindow` via `get_started_hidden`) so Seeky starts silently in the system tray while still initializing the theme and activating installed models in the background.
  - Five narrow Tauri commands (`get_global_shortcut`, `set_global_shortcut`, `get_autostart`, `set_autostart`, `get_started_hidden`) and one event (`shortcut-focus-search`).
  - Settings UI controls (shortcut recorder with Reset/Clear + Start-at-login `<Switch>`) in `SettingsView.tsx`, pure formatting/validation module `src/settings/shortcut.ts`, `SettingsController` integration, `en`/`pt` catalogs, and hardware-free Rust + frontend unit tests.
  - ADR-0076 and SPEC-0014 v0.22 (R108–R111), `CHANGELOG.md`, and manual verification queued in `docs/plans/maintainer-queue.md`.
- **Not in scope:**
  - Any change to `seeky-engine`, `seeky-core`, SQLite schema, ranking, indexing, or benchmarks.
  - New webview permissions in `capabilities/default.json` or CSP changes in `tauri.conf.json`.
  - Custom Linux XDG Desktop Portal D-Bus implementation for Wayland global shortcuts (deferred until upstream `global-hotkey` / `tauri-plugin-global-shortcut` supports it natively; Wayland users get a clear localized note pointing to their desktop environment's shortcut settings).
  - macOS-specific packaging or testing (per ADR-0072, Windows and Linux are the public targets; macOS code still compiles cleanly).

## Approach and rejected alternatives

- **Rust-only Tauri plugins behind narrow shell commands** (chosen) vs **JS plugin packages (`@tauri-apps/plugin-global-shortcut`, `@tauri-apps/plugin-autostart`) + webview capabilities** (rejected): ADR-0006 and SPEC-0014-R18 forbid widening webview capabilities unnecessarily. Handling registration, persistence, and OS autostart exclusively in Rust keeps `capabilities/default.json` unchanged, enables hotkey registration before the webview loads (critical for `--autostart`), and keeps every IPC boundary typed and testable.
- **Shell-owned `shell-settings.json` for shortcut preference** (chosen) vs **SQLite engine settings** (rejected): ADR-0015 keeps `seeky-engine` UI-independent and headless; OS hotkeys are strictly a desktop-shell concern.
- **OS registry / XDG `.desktop` as the single source of truth for autostart** (chosen) vs **duplicating a boolean in `shell-settings.json`** (rejected): Users can disable startup apps via Windows Task Manager or GNOME Tweaks; reading directly from `tauri-plugin-autostart` avoids state drift.
- **Default `Alt+Space`, always show-and-focus, autostart off by default with `--autostart` tray launch** (chosen by maintainer directive on 2026-12-06).

## Waves

### Wave 1 — Governance, dependencies, and shell modules

- [x] S1.1 Write ADR-0076, amend SPEC-0014 (v0.22, R108–R111), and add this plan
- [x] S1.2 Add `tauri-plugin-global-shortcut` and `tauri-plugin-autostart` to workspace/desktop `Cargo.toml` and `deny.toml` (`tauri` wrapper list), verifying `cargo deny check`
- [x] S1.3 Implement `apps/desktop/src-tauri/src/shortcut.rs` (atomic `shell-settings.json`, validation/normalization, registration with rollback, Wayland detection, commands) and unit tests
- [x] S1.4 Implement `apps/desktop/src-tauri/src/autostart.rs` (`--autostart` detection, `get_autostart`/`set_autostart`/`get_started_hidden`, tray-start suppression in `lib.rs`) and wire both plugins/commands into `lib.rs`

**Acceptance:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, and `cargo deny check` pass; `capabilities/default.json` and CSP are unchanged.
**Tests:** `shell_settings_defaults_and_round_trips_atomically`, `shortcut_validation_requires_modifier_and_normalizes`, `autostart_flag_is_detected_from_launch_args`, `startup_fallback_skips_show_when_started_hidden`, `settings_commands_are_on_the_invoke_allowlist`.

### Wave 2 — Frontend IPC, controller, Settings UI, and closeout

- [x] S2.1 Wire `DesktopApi` (`src/api/desktop.ts`, `src/api/types.ts`), `main.tsx` (`shouldShow` via `getStartedHidden` fail-open), and `App.tsx` (`shortcut-focus-search` switches to Search and focuses the query input)
- [x] S2.2 Add pure `src/settings/shortcut.ts`, extend `SettingsController` and `SettingsView.tsx` with Global Shortcut recorder + Start at login switch, and add `en`/`pt` i18n keys
- [x] S2.3 Add frontend unit tests (`settings-shortcut.test.ts`, `settings-autostart.test.ts`, `api-boundary.test.ts`, `theme.test.ts`), mark SPEC-0014 R108–R111 Implemented, update `CHANGELOG.md` and `docs/plans/maintainer-queue.md`, and run the full green suite

**Acceptance:** All hardware-free Rust and frontend checks pass (`cargo fmt`, `cargo clippy`, `cargo test`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, `npm run build`, `format:check`, `theme:check`, `i18n:check`, `test:unit`).
**Tests:** `global_shortcut_recorder_formats_and_validates_key_combos`, `settings_shortcut_control_saves_resets_clears_and_shows_conflicts`, `settings_autostart_switch_reflects_shell_reply_and_handles_errors`, `shortcut_focus_event_switches_to_search_and_focuses_input`, `initialize_window_skips_show_when_started_hidden_and_fails_open`.

## Affected files and modules

- `docs/plans/2026-12-06-global-shortcut-and-autostart/plan.md`
- `docs/adr/0076-global-shortcut-and-autostart.md`, `docs/adr/README.md`
- `docs/specs/SPEC-0014-desktop-experience.md`, `docs/specs/README.md`
- `Cargo.toml`, `Cargo.lock`, `deny.toml`
- `apps/desktop/src-tauri/Cargo.toml`
- `apps/desktop/src-tauri/src/lib.rs`, `shortcut.rs`, `autostart.rs`
- `apps/desktop/src/api/desktop.ts`, `apps/desktop/src/api/types.ts`
- `apps/desktop/src/main.tsx`, `apps/desktop/src/App.tsx`, `apps/desktop/src/App.css`, `apps/desktop/src/theme/theme.ts`
- `apps/desktop/src/settings/shortcut.ts`, `apps/desktop/src/settings/controller.ts`, `apps/desktop/src/settings/SettingsView.tsx`
- `apps/desktop/src/i18n/locales/en.json`, `apps/desktop/src/i18n/locales/pt.json`
- `apps/desktop/tests/unit/api-boundary.test.ts`, `desktop-fixtures.ts`, `theme.test.ts`, `settings-shortcut.test.ts`, `settings-autostart.test.ts`, `settings-view.test.ts`
- `CHANGELOG.md`, `docs/plans/maintainer-queue.md`

**Public contracts changed (§4.2):**
- Adds 5 Tauri commands (`get_global_shortcut`, `set_global_shortcut`, `get_autostart`, `set_autostart`, `get_started_hidden`) and 1 event (`shortcut-focus-search`); existing commands/events are unchanged.
- Adds `shell-settings.json` (version 1) in `app_data_dir`; existing installs without it default seamlessly to `Alt+Space`.
- Adds `--autostart` CLI flag recognized by the desktop binary.

## Risks and rollback

- **Shortcut conflict with another OS app (e.g., PowerToys Run, Albert, Ulauncher):** Startup registration is non-fatal and surfaces a clear `conflict` status in Settings; updating rolls back to the previous working shortcut.
- **Linux Wayland global shortcut restrictions:** Handled gracefully without crashing; reported as `unsupported_wayland` with localized instructions to bind `seeky` via the desktop environment's shortcut settings (which leverages `tauri-plugin-single-instance`).
- **Window stuck hidden on normal launch:** `get_started_hidden()` defaults to `false` unless `--autostart` is explicitly present in `argv`, and `initializeWindow` fails open (shows the window) if the IPC call rejects.
- **Rollback:** Revert the branch commits; existing `shell-settings.json` is ignored by older builds, and users can toggle off autostart in OS settings if needed.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| — | All design questions resolved by maintainer on 2026-12-06. | — | — | None |

## Decisions

### D1 — Global shortcut and autostart defaults (2026-12-06)

- By: maintainer (in session)
- Options: `Alt+Space` / `Ctrl+Alt+Space` / `Ctrl+Shift+Space` / off; toggle vs always-show; autostart off-in-tray vs on-in-tray vs off-visible
- Chosen: Default `Alt+Space` (editable/disableable in Settings); always show and focus search on press; autostart off by default and launches minimized in the system tray (`--autostart`)
- Revert: Supersede ADR-0076 and update defaults in `shortcut.rs` / `autostart.rs`

## Log

- 2026-12-06 — agent:antigravity — plan written and approved by maintainer in session; starting Wave 1.
- 2026-12-06 — agent:antigravity — S1.1 landed: ADR-0076 and SPEC-0014 v0.22 (R108–R111) written and indexed. Next: S1.2.
- 2026-12-06 — agent:antigravity — S1.2 landed: `tauri-plugin-global-shortcut` (2.4.1) and `tauri-plugin-autostart` (2.7.0) added to workspace/desktop Cargo.toml and `deny.toml` `tauri` wrappers; `cargo check` and `cargo deny check` green. Next: S1.3.
- 2026-12-06 — agent:antigravity — S1.3 & S1.4 landed: `shortcut.rs`, `autostart.rs`, and `lib.rs` wiring + 86 desktop unit tests and clippy green. Next: S2.1.
- 2026-12-06 — agent:antigravity — Wave 2 (S2.1–S2.3) landed: frontend IPC, shortcut recorder, start-at-login switch, `en`/`pt` catalogs, 514 frontend unit tests, SPEC-0014 R108–R111 Implemented, CHANGELOG + maintainer-queue updated. Plan complete.
- 2026-12-06 — agent — ADR renumbered 0075 -> 0076 after main merged ADR-0075 (code semantic distillation); ADR index, SPEC-0014, plan, code comments, and CHANGELOG references updated while merging `main`.
