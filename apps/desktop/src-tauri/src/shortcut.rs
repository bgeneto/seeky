//! Global keyboard shortcut registration, atomic shell-settings persistence,
//! and narrow Tauri commands (ADR-0076, SPEC-0014 R108–R109).
//!
//! All hotkey handling lives in the desktop shell so `seeky-engine` stays
//! headless (ADR-0015) and `capabilities/default.json` stays unchanged
//! (ADR-0006).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

/// Default global shortcut (ADR-0076).
pub(crate) const DEFAULT_GLOBAL_SHORTCUT: &str = "Alt+Space";

/// Tauri event emitted when the global shortcut fires so the UI switches to
/// Search and focuses the query input.
pub(crate) const SHORTCUT_FOCUS_SEARCH_EVENT: &str = "shortcut-focus-search";

/// Stable command error codes localized by the frontend.
pub(crate) const ERR_SHORTCUT_INVALID: &str = "shortcut-invalid";
pub(crate) const ERR_SHORTCUT_CONFLICT: &str = "shortcut-conflict";
pub(crate) const ERR_SHORTCUT_UNSUPPORTED: &str = "shortcut-unsupported";
pub(crate) const ERR_SHORTCUT_FAILED: &str = "shortcut-failed";

const SHELL_SETTINGS_FILE: &str = "shell-settings.json";
const SHELL_SETTINGS_VERSION: u32 = 1;

fn default_version() -> u32 {
    SHELL_SETTINGS_VERSION
}

fn default_global_shortcut() -> Option<String> {
    Some(DEFAULT_GLOBAL_SHORTCUT.to_string())
}

/// Shell-owned preferences persisted in `app_data_dir/shell-settings.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ShellSettings {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_global_shortcut")]
    pub global_shortcut: Option<String>,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            version: SHELL_SETTINGS_VERSION,
            global_shortcut: default_global_shortcut(),
        }
    }
}

/// Registration state reported to the Settings UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShortcutRegistrationStatus {
    Registered,
    Disabled,
    Conflict,
    UnsupportedWayland,
    Error,
}

/// Wire DTO returned by `get_global_shortcut` and `set_global_shortcut`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct GlobalShortcutStatus {
    pub shortcut: Option<String>,
    pub default_shortcut: &'static str,
    pub status: ShortcutRegistrationStatus,
}

struct ShortcutRuntime {
    configured: Option<String>,
    registered: Option<Shortcut>,
    status: ShortcutRegistrationStatus,
}

/// Managed shell state for global shortcut persistence and rollback.
pub(crate) struct GlobalShortcutState {
    data_dir: PathBuf,
    inner: Mutex<ShortcutRuntime>,
}

impl GlobalShortcutState {
    fn snapshot(&self) -> GlobalShortcutStatus {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        GlobalShortcutStatus {
            shortcut: guard.configured.clone(),
            default_shortcut: DEFAULT_GLOBAL_SHORTCUT,
            status: guard.status,
        }
    }
}

/// Load `shell-settings.json`, falling back to defaults if missing or corrupt.
pub(crate) fn load_shell_settings(data_dir: &Path) -> ShellSettings {
    let path = data_dir.join(SHELL_SETTINGS_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return ShellSettings::default();
    };
    match serde_json::from_slice::<ShellSettings>(&bytes) {
        Ok(mut settings) => {
            if let Some(ref raw) = settings.global_shortcut {
                match normalize_shortcut(raw) {
                    Ok((_, canonical)) => settings.global_shortcut = Some(canonical),
                    Err(_) => {
                        tracing::warn!(
                            target: "seeky::shell",
                            event = "shortcut.invalid_persisted",
                            "persisted global shortcut is invalid; falling back to default"
                        );
                        settings.global_shortcut = default_global_shortcut();
                    }
                }
            }
            settings
        }
        Err(_) => {
            tracing::warn!(
                target: "seeky::shell",
                event = "shortcut.corrupt_settings",
                "shell-settings.json could not be parsed; falling back to default"
            );
            ShellSettings::default()
        }
    }
}

/// Atomically persist `shell-settings.json` via write-temp + rename.
pub(crate) fn save_shell_settings(
    data_dir: &Path,
    settings: &ShellSettings,
) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let target = data_dir.join(SHELL_SETTINGS_FILE);
    let tmp = data_dir.join(format!("{SHELL_SETTINGS_FILE}.tmp.{}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &target)?;
    Ok(())
}

/// Format a validated `Shortcut` in deterministic, human-readable canonical form
/// (`Ctrl+Alt+Shift+Super+<Key>`) that round-trips through `Shortcut::from_str`.
fn format_canonical(shortcut: &Shortcut) -> Option<String> {
    let key = canonical_code_name(shortcut.key)?;
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if shortcut.mods.contains(Modifiers::CONTROL) {
        parts.push("Ctrl");
    }
    if shortcut.mods.contains(Modifiers::ALT) {
        parts.push("Alt");
    }
    if shortcut.mods.contains(Modifiers::SHIFT) {
        parts.push("Shift");
    }
    if shortcut.mods.contains(Modifiers::SUPER) || shortcut.mods.contains(Modifiers::META) {
        parts.push("Super");
    }
    parts.push(key);
    Some(parts.join("+"))
}

fn canonical_code_name(code: Code) -> Option<&'static str> {
    let name = match code {
        Code::KeyA => "A",
        Code::KeyB => "B",
        Code::KeyC => "C",
        Code::KeyD => "D",
        Code::KeyE => "E",
        Code::KeyF => "F",
        Code::KeyG => "G",
        Code::KeyH => "H",
        Code::KeyI => "I",
        Code::KeyJ => "J",
        Code::KeyK => "K",
        Code::KeyL => "L",
        Code::KeyM => "M",
        Code::KeyN => "N",
        Code::KeyO => "O",
        Code::KeyP => "P",
        Code::KeyQ => "Q",
        Code::KeyR => "R",
        Code::KeyS => "S",
        Code::KeyT => "T",
        Code::KeyU => "U",
        Code::KeyV => "V",
        Code::KeyW => "W",
        Code::KeyX => "X",
        Code::KeyY => "Y",
        Code::KeyZ => "Z",
        Code::Digit0 => "0",
        Code::Digit1 => "1",
        Code::Digit2 => "2",
        Code::Digit3 => "3",
        Code::Digit4 => "4",
        Code::Digit5 => "5",
        Code::Digit6 => "6",
        Code::Digit7 => "7",
        Code::Digit8 => "8",
        Code::Digit9 => "9",
        Code::Space => "Space",
        Code::Tab => "Tab",
        Code::Enter => "Enter",
        Code::Backspace => "Backspace",
        Code::Delete => "Delete",
        Code::Insert => "Insert",
        Code::Home => "Home",
        Code::End => "End",
        Code::PageUp => "PageUp",
        Code::PageDown => "PageDown",
        Code::ArrowUp => "Up",
        Code::ArrowDown => "Down",
        Code::ArrowLeft => "Left",
        Code::ArrowRight => "Right",
        Code::Minus => "Minus",
        Code::Equal => "Equal",
        Code::BracketLeft => "BracketLeft",
        Code::BracketRight => "BracketRight",
        Code::Backslash => "Backslash",
        Code::Semicolon => "Semicolon",
        Code::Quote => "Quote",
        Code::Backquote => "Backquote",
        Code::Comma => "Comma",
        Code::Period => "Period",
        Code::Slash => "Slash",
        Code::F1 => "F1",
        Code::F2 => "F2",
        Code::F3 => "F3",
        Code::F4 => "F4",
        Code::F5 => "F5",
        Code::F6 => "F6",
        Code::F7 => "F7",
        Code::F8 => "F8",
        Code::F9 => "F9",
        Code::F10 => "F10",
        Code::F11 => "F11",
        Code::F12 => "F12",
        _ => return None,
    };
    Some(name)
}

/// Validate and normalize a user-supplied shortcut string.
///
/// Requires at least one modifier key (`Ctrl`, `Alt`, `Shift`, or `Super`) and
/// a supported non-modifier key so single keys are never globally hijacked.
pub(crate) fn normalize_shortcut(raw: &str) -> Result<(Shortcut, String), &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ERR_SHORTCUT_INVALID);
    }
    let shortcut = Shortcut::from_str(trimmed).map_err(|_| ERR_SHORTCUT_INVALID)?;
    if shortcut.mods.is_empty() {
        return Err(ERR_SHORTCUT_INVALID);
    }
    let canonical = format_canonical(&shortcut).ok_or(ERR_SHORTCUT_INVALID)?;
    // Verify canonical form round-trips through the parser.
    let reparsed = Shortcut::from_str(&canonical).map_err(|_| ERR_SHORTCUT_INVALID)?;
    Ok((reparsed, canonical))
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE")
        .map(|v| v.eq_ignore_ascii_case("wayland"))
        .unwrap_or(false)
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[cfg(not(target_os = "linux"))]
fn is_wayland_session() -> bool {
    false
}

fn classify_register_error(err: &str, wayland: bool) -> (ShortcutRegistrationStatus, &'static str) {
    if wayland {
        return (
            ShortcutRegistrationStatus::UnsupportedWayland,
            ERR_SHORTCUT_UNSUPPORTED,
        );
    }
    let lower = err.to_ascii_lowercase();
    if lower.contains("already") || lower.contains("registered") || lower.contains("in use") {
        (ShortcutRegistrationStatus::Conflict, ERR_SHORTCUT_CONFLICT)
    } else {
        (ShortcutRegistrationStatus::Error, ERR_SHORTCUT_FAILED)
    }
}

/// Build the Tauri global-shortcut plugin with Seeky's always-show-and-focus
/// handler (ADR-0076 decision 2).
pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                crate::tray::show_and_focus_main(app);
                let _ = app.emit(SHORTCUT_FOCUS_SEARCH_EVENT, ());
            }
        })
        .build()
}

/// Load persisted shortcut settings and perform non-fatal startup registration.
pub(crate) fn setup_global_shortcut(app: &AppHandle, data_dir: PathBuf) -> GlobalShortcutState {
    let settings = load_shell_settings(&data_dir);
    let (registered, status) = match settings.global_shortcut.as_deref() {
        None => (None, ShortcutRegistrationStatus::Disabled),
        Some(raw) => match normalize_shortcut(raw) {
            Ok((shortcut, _)) => match app.global_shortcut().register(shortcut) {
                Ok(()) => (Some(shortcut), ShortcutRegistrationStatus::Registered),
                Err(err) => {
                    let (status, _) =
                        classify_register_error(&err.to_string(), is_wayland_session());
                    tracing::warn!(
                        target: "seeky::shell",
                        event = "shortcut.startup_register_failed",
                        status = ?status,
                        "global shortcut could not be registered at startup"
                    );
                    (None, status)
                }
            },
            Err(_) => (None, ShortcutRegistrationStatus::Error),
        },
    };

    GlobalShortcutState {
        data_dir,
        inner: Mutex::new(ShortcutRuntime {
            configured: settings.global_shortcut,
            registered,
            status,
        }),
    }
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri command extractor
pub(crate) fn get_global_shortcut(state: State<'_, GlobalShortcutState>) -> GlobalShortcutStatus {
    state.snapshot()
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri command extractor
pub(crate) fn set_global_shortcut(
    app: AppHandle,
    state: State<'_, GlobalShortcutState>,
    shortcut: Option<String>,
) -> Result<GlobalShortcutStatus, String> {
    let next = match shortcut {
        Some(raw) if !raw.trim().is_empty() => {
            let (parsed, canonical) = normalize_shortcut(&raw).map_err(str::to_string)?;
            Some((parsed, canonical))
        }
        _ => None,
    };

    let mut guard = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous_registered = guard.registered;

    if let Some(prev) = previous_registered {
        let _ = app.global_shortcut().unregister(prev);
    }

    match next {
        None => {
            let settings = ShellSettings {
                version: SHELL_SETTINGS_VERSION,
                global_shortcut: None,
            };
            if let Err(err) = save_shell_settings(&state.data_dir, &settings) {
                tracing::warn!(
                    target: "seeky::shell",
                    event = "shortcut.save_failed",
                    error = %err,
                    "failed to persist disabled global shortcut"
                );
                if let Some(prev) = previous_registered {
                    let _ = app.global_shortcut().register(prev);
                }
                return Err(ERR_SHORTCUT_FAILED.to_string());
            }
            guard.configured = None;
            guard.registered = None;
            guard.status = ShortcutRegistrationStatus::Disabled;
        }
        Some((parsed, canonical)) => {
            if let Err(err) = app.global_shortcut().register(parsed) {
                let (status, code) =
                    classify_register_error(&err.to_string(), is_wayland_session());
                tracing::warn!(
                    target: "seeky::shell",
                    event = "shortcut.register_failed",
                    status = ?status,
                    "failed to register requested global shortcut; rolling back"
                );
                // Roll back to the previously working shortcut.
                if let Some(prev) = previous_registered {
                    if app.global_shortcut().register(prev).is_ok() {
                        guard.registered = Some(prev);
                        guard.status = ShortcutRegistrationStatus::Registered;
                    } else {
                        guard.registered = None;
                        guard.status = status;
                    }
                } else {
                    guard.status = status;
                }
                return Err(code.to_string());
            }
            let settings = ShellSettings {
                version: SHELL_SETTINGS_VERSION,
                global_shortcut: Some(canonical.clone()),
            };
            if let Err(err) = save_shell_settings(&state.data_dir, &settings) {
                tracing::warn!(
                    target: "seeky::shell",
                    event = "shortcut.save_failed",
                    error = %err,
                    "failed to persist global shortcut; rolling back registration"
                );
                let _ = app.global_shortcut().unregister(parsed);
                if let Some(prev) = previous_registered {
                    let _ = app.global_shortcut().register(prev);
                }
                return Err(ERR_SHORTCUT_FAILED.to_string());
            }
            guard.configured = Some(canonical);
            guard.registered = Some(parsed);
            guard.status = ShortcutRegistrationStatus::Registered;
        }
    }

    Ok(GlobalShortcutStatus {
        shortcut: guard.configured.clone(),
        default_shortcut: DEFAULT_GLOBAL_SHORTCUT,
        status: guard.status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SPEC-0014-R108: missing file defaults to `Alt+Space`, explicit `null`
    /// stays disabled, corrupt JSON falls back cleanly, and atomic saves
    /// round-trip without leaving a temporary file behind.
    #[test]
    fn shell_settings_defaults_and_round_trips_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "seeky-shortcut-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        // Missing file -> default Alt+Space
        assert_eq!(
            load_shell_settings(&dir),
            ShellSettings {
                version: 1,
                global_shortcut: Some(DEFAULT_GLOBAL_SHORTCUT.to_string()),
            }
        );

        // Save custom shortcut -> round-trips
        let custom = ShellSettings {
            version: 1,
            global_shortcut: Some("Ctrl+Shift+K".to_string()),
        };
        save_shell_settings(&dir, &custom).expect("save custom");
        assert_eq!(load_shell_settings(&dir), custom);

        // Save disabled (null) -> stays None (does not fall back to default)
        let disabled = ShellSettings {
            version: 1,
            global_shortcut: None,
        };
        save_shell_settings(&dir, &disabled).expect("save disabled");
        assert_eq!(load_shell_settings(&dir), disabled);

        // Corrupt JSON -> falls back to default without panicking
        std::fs::write(dir.join(SHELL_SETTINGS_FILE), "{ not json").expect("write corrupt");
        assert_eq!(
            load_shell_settings(&dir).global_shortcut.as_deref(),
            Some(DEFAULT_GLOBAL_SHORTCUT)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// SPEC-0014-R108: shortcuts must include at least one modifier and a
    /// non-modifier key, and normalize to canonical modifier order.
    #[test]
    fn shortcut_validation_requires_modifier_and_normalizes() {
        let (_, canonical) = normalize_shortcut("alt+space").expect("alt+space valid");
        assert_eq!(canonical, "Alt+Space");

        let (_, canonical) = normalize_shortcut("shift+ctrl+k").expect("shift+ctrl+k valid");
        assert_eq!(canonical, "Ctrl+Shift+K");

        for invalid in [
            "",
            "   ",
            "Space",
            "A",
            "F1",
            "Ctrl",
            "Alt+Shift",
            "NotAKey",
        ] {
            assert_eq!(
                normalize_shortcut(invalid).unwrap_err(),
                ERR_SHORTCUT_INVALID,
                "{invalid:?} must be rejected"
            );
        }
    }

    #[test]
    fn register_error_classification_distinguishes_wayland_and_conflict() {
        assert_eq!(
            classify_register_error("failed", true),
            (
                ShortcutRegistrationStatus::UnsupportedWayland,
                ERR_SHORTCUT_UNSUPPORTED
            )
        );
        assert_eq!(
            classify_register_error("HotKey already registered", false),
            (ShortcutRegistrationStatus::Conflict, ERR_SHORTCUT_CONFLICT)
        );
        assert_eq!(
            classify_register_error("unexpected os error", false),
            (ShortcutRegistrationStatus::Error, ERR_SHORTCUT_FAILED)
        );
    }
}
