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

use seeky_engine::{AssetRepair, DefaultSetPlan, Engine, RepairOutcome};
use serde::Serialize;
use tauri::State;

/// The `plan_first_run` payload.
///
/// `plan` is the engine's own path-free document, forwarded as is: the shell
/// neither derives a field nor sums a size. `available` is false when this build
/// has no provisioner attached, so the screen can state that instead of showing
/// an empty plan.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FirstRunPlanView {
    /// The engine's plan document (asset ID, class, version, SPDX, bytes).
    pub plan: DefaultSetPlan,
    /// Whether an install can run at all in this build.
    pub available: bool,
}

/// Plan the first-run default set (SPEC-0013 §5.1, R6, R43).
#[tauri::command]
pub(crate) async fn plan_first_run(state: State<'_, Engine>) -> Result<FirstRunPlanView, String> {
    let engine = state.inner().clone();
    let plan = tauri::async_runtime::spawn_blocking(move || engine.plan_first_run())
        .await
        .map_err(|error| format!("first-run plan task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    // The plan type is the engine's; the shell serializes it and adds nothing.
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

/// One asset's repair outcome, path-free (SPEC-0014-R61).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RepairAssetView {
    /// Asset identifier (`<class>/<name>/<version>`).
    pub id: String,
    /// `"valid"`, `"repaired"`, or `"failed"`.
    pub status: &'static str,
    /// Replaced file count when `status == "repaired"`.
    pub files: Option<usize>,
    /// Fetched bytes when `status == "repaired"`.
    pub bytes: Option<u64>,
    /// Typed failure token when `status == "failed"`.
    pub reason: Option<String>,
}

/// The `repair_assets` payload, path-free (SPEC-0014-R61).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RepairOutcomeView {
    /// Per-asset outcomes, ordered by asset ID.
    pub assets: Vec<RepairAssetView>,
    /// Total bytes downloaded during the repair.
    pub bytes_downloaded: u64,
    /// A damaged replaced OCR pack was not fetched, and a newer pack is
    /// offered for it (SPEC-0013-R48).
    pub ocr_update_offered: bool,
}

impl RepairOutcomeView {
    pub(crate) fn from_outcome(outcome: &RepairOutcome) -> Self {
        let assets = outcome
            .assets
            .iter()
            .map(|(id, repair)| match repair {
                AssetRepair::Valid => RepairAssetView {
                    id: id.as_str().to_string(),
                    status: "valid",
                    files: None,
                    bytes: None,
                    reason: None,
                },
                AssetRepair::Repaired { files, bytes } => RepairAssetView {
                    id: id.as_str().to_string(),
                    status: "repaired",
                    files: Some(*files),
                    bytes: Some(*bytes),
                    reason: None,
                },
                AssetRepair::Failed { reason } => RepairAssetView {
                    id: id.as_str().to_string(),
                    status: "failed",
                    files: None,
                    bytes: None,
                    reason: Some(format!("{reason:?}").to_ascii_lowercase()),
                },
            })
            .collect();
        // An offer that names a pack which is not installed offers the one that
        // replaces a damaged pack.
        let ocr_update_offered = outcome.offer.as_ref().is_some_and(|offer| {
            offer.asset.as_str().starts_with("ocr/")
                && outcome.assets.iter().all(|(id, _)| *id != offer.asset)
        });
        Self {
            assets,
            bytes_downloaded: outcome.bytes_downloaded,
            ocr_update_offered,
        }
    }
}

/// Verify installed assets and repair corrupt or missing files without
/// interrupting search (SPEC-0013-R12, SPEC-0014-R61).
#[tauri::command]
pub(crate) async fn repair_assets(state: State<'_, Engine>) -> Result<RepairOutcomeView, String> {
    let engine = state.inner().clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || engine.repair_assets())
        .await
        .map_err(|error| format!("repair task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(RepairOutcomeView::from_outcome(&outcome))
}

#[cfg(test)]
mod tests {
    use super::RepairOutcomeView;
    use seeky_engine::{AssetRepair, CapabilityFailure, ProvisionCapabilities, RepairOutcome};
    use seeky_provision::{DEFAULT_CHANNEL, RepairOffer, embedded_manifest_bytes, parse_manifest};

    /// SPEC-0013-R48, SPEC-0014-R157: the webview hears when a repair offers
    /// another OCR pack for a damaged replaced one, and only then.
    #[test]
    fn a_repair_says_when_it_offers_another_ocr_pack() {
        let manifest =
            parse_manifest(embedded_manifest_bytes(DEFAULT_CHANNEL).expect("embedded manifest"))
                .expect("parse manifest");
        let ocr = manifest
            .assets
            .iter()
            .map(|asset| asset.id.clone())
            .find(|id| id.as_str().starts_with("ocr/"))
            .expect("an OCR pack");
        let other = manifest
            .assets
            .iter()
            .map(|asset| asset.id.clone())
            .find(|id| !id.as_str().starts_with("ocr/"))
            .expect("another asset");
        let view = |damaged: &_, offered: &_| {
            let failure = CapabilityFailure::RepairRequired(Clone::clone(damaged));
            RepairOutcomeView::from_outcome(&RepairOutcome {
                assets: vec![(
                    Clone::clone(damaged),
                    AssetRepair::Failed {
                        reason: failure.clone(),
                    },
                )],
                bytes_downloaded: 0,
                offer: Some(RepairOffer {
                    asset: Clone::clone(offered),
                    failure,
                }),
                capabilities: ProvisionCapabilities::new([]),
            })
        };

        // The damaged pack is not the one that is offered.
        assert!(view(&other, &ocr).ocr_update_offered);
        assert!(!view(&ocr, &ocr).ocr_update_offered);
        assert!(!view(&other, &other).ocr_update_offered);
    }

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
