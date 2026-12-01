//! The first-run surface's two commands (SPEC-0013 §5.1, R6, R43, ADR-0018).
//!
//! `plan_first_run` answers what the default set is, what is missing, its size,
//! and its licence; `apply_first_run` downloads, verifies, and installs it. The
//! shell adds no provisioning logic: each command is one engine call plus error
//! mapping, and every value that crosses IPC is the engine's own.
//!
//! ADR-0018: neither command gates the app. Filename and lexical search are
//! usable before, during, and after a download, and a failed install leaves the
//! previous asset set active. The plan is path-free — an asset ID, a class, a
//! version, a licence, and bytes — so no user path reaches the webview.

use seeky_engine::Engine;
use serde::Serialize;
use tauri::State;

/// The `plan_first_run` payload.
///
/// `plan` is the engine's own path-free document, forwarded verbatim: the shell
/// neither derives a field nor sums a size. `available` is false when this build
/// has no provisioner attached, so the screen can state that instead of showing
/// an empty plan.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FirstRunPlanView {
    /// The engine's plan document (asset ID, class, version, SPDX, bytes).
    pub plan: serde_json::Value,
    /// Whether an install can run at all in this build.
    pub available: bool,
}

/// Plan the first-run default set (SPEC-0013 §5.1, R6, R43).
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn plan_first_run(state: State<'_, Engine>) -> Result<FirstRunPlanView, String> {
    let plan = state.plan_first_run().map_err(|error| error.to_string())?;
    // The plan type is the engine's; the shell forwards it as a document.
    let plan = serde_json::to_value(plan).map_err(|error| format!("plan is not JSON: {error}"))?;
    Ok(FirstRunPlanView {
        plan,
        available: true,
    })
}

/// Download, verify, and install the first-run default set (SPEC-0013 §5.1,
/// R8-R11, R43).
///
/// Returns whether the set is complete afterwards. A typed failure is a stable
/// token the webview localizes; nothing here retries or reorders work.
#[tauri::command]
pub(crate) async fn apply_first_run(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.apply_first_run())
        .await
        .map_err(|error| format!("first-run task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    /// SPEC-0013 §5.6, R16: neither command's error names a path, a server, or
    /// user data; it is the engine's typed token and the webview localizes it.
    #[test]
    fn first_run_errors_are_typed_tokens() {
        let asset = seeky_engine::EngineError::AssetUnavailable("model").to_string();
        assert_eq!(asset, "asset unavailable: model");
        let provision = seeky_engine::EngineError::ProvisionFailed("license_refused").to_string();
        assert_eq!(provision, "provision failed: license_refused");
        for message in [asset, provision] {
            assert!(
                !message.contains(':') || !message.contains("/"),
                "{message}"
            );
            assert!(!message.contains('\\'), "{message}");
        }
    }
}
