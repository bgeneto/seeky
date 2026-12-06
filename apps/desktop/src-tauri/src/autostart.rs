//! Start-at-login (autostart) management and `--autostart` tray-launch
//! detection (ADR-0076, SPEC-0014-R110).
//!
//! Uses the OS registration (`HKCU\...\Run` on Windows,
//! `~/.config/autostart/*.desktop` on Linux) as the single source of truth via
//! `tauri-plugin-autostart`, exposed through narrow Rust shell commands so
//! `capabilities/default.json` stays unchanged.

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

/// CLI flag passed by the OS autostart entry so Seeky starts minimized in the
/// system tray instead of popping its window on every login.
pub(crate) const AUTOSTART_ARG: &str = "--autostart";

/// Managed startup launch mode resolved once from process arguments.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StartupMode {
    pub started_hidden: bool,
}

/// Wire DTO returned by `get_autostart` and `set_autostart`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct AutostartStatus {
    pub enabled: bool,
    pub supported: bool,
}

/// Returns true when the process was launched with `--autostart`.
pub(crate) fn launched_with_autostart<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == AUTOSTART_ARG)
}

/// Build the Tauri autostart plugin configured to pass `--autostart`.
pub(crate) fn plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![AUTOSTART_ARG]))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri command extractor
pub(crate) fn get_started_hidden(state: State<'_, StartupMode>) -> bool {
    state.started_hidden
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri command extractor
pub(crate) fn get_autostart(app: AppHandle) -> Result<AutostartStatus, String> {
    let enabled = app.autolaunch().is_enabled().map_err(|err| {
        tracing::warn!(
            target: "seeky::shell",
            event = "autostart.read_failed",
            error = %err,
            "failed to query OS autostart state"
        );
        "autostart-failed".to_string()
    })?;
    Ok(AutostartStatus {
        enabled,
        supported: true,
    })
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri command extractor
pub(crate) fn set_autostart(app: AppHandle, enabled: bool) -> Result<AutostartStatus, String> {
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    if let Err(err) = result {
        tracing::warn!(
            target: "seeky::shell",
            event = "autostart.write_failed",
            requested = enabled,
            error = %err,
            "failed to update OS autostart state"
        );
        return Err("autostart-failed".to_string());
    }
    let actual = manager.is_enabled().map_err(|err| {
        tracing::warn!(
            target: "seeky::shell",
            event = "autostart.verify_failed",
            error = %err,
            "failed to verify OS autostart state after update"
        );
        "autostart-failed".to_string()
    })?;
    Ok(AutostartStatus {
        enabled: actual,
        supported: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SPEC-0014-R110: `--autostart` in process arguments is detected cleanly;
    /// normal launches or unrelated flags stay visible.
    #[test]
    fn autostart_flag_is_detected_from_launch_args() {
        assert!(!launched_with_autostart(Vec::<&str>::new()));
        assert!(!launched_with_autostart(["--verbose", "--data-dir=/tmp"]));
        assert!(!launched_with_autostart(["--autostart=false"]));
        assert!(launched_with_autostart(["--autostart"]));
        assert!(launched_with_autostart(["--other", "--autostart"]));
    }
}
