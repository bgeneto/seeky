//! A replaced OCR pack that is in use is updated by itself (SPEC-0013-R50,
//! ADR-0131): after a start and when OCR is turned on, once, with no timer.

use super::{
    Arc, Background, CancelToken, Engine, EngineError, Inner, Ordering, ProvisioningLink, Result,
    load_installed_ocr, named_ocr_dir, provider_profile, provisioning, release_ocr_engine,
};
use seeky_provision::{
    OcrUpdateDue, ProvisionEvent, ProvisionEventSink, ProvisionOperation, TargetProfile,
};
use std::sync::Weak;

/// Where the update of a replaced OCR pack stands (SPEC-0014-R157).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrUpdate {
    /// No replaced pack is in use, OCR is off, or the runtime of the manifest is
    /// not installed.
    None,
    /// The update is under way, or waits for its turn.
    Running,
    /// A newer pack waits for the update; the button starts it.
    Waiting,
}

pub(super) fn status(state: &Inner) -> OcrUpdate {
    if due(state).is_none() {
        OcrUpdate::None
    } else if state.ocr_updates.load(Ordering::SeqCst) > 0 {
        OcrUpdate::Running
    } else {
        OcrUpdate::Waiting
    }
}

/// Start the update on a thread of its own, when one is due and none is under
/// way. A pack that this version of the app has refused waits for the button.
pub(super) fn start(state: &Arc<Inner>) {
    // An engine for a measurement changes no asset.
    if state.background == Background::Off || due(state).is_none_or(|due| due.refused) {
        return;
    }
    let Some(link) = provisioning(state) else {
        return;
    };
    if state
        .ocr_updates
        .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let update = UnderWay::begun(Arc::downgrade(state), link);
    let installations = Arc::clone(&state.installations);
    if let Err(error) = std::thread::Builder::new()
        .name("seeky-ocr-update".into())
        .spawn(move || {
            let cancel = CancelToken::new();
            let Some(turn) = installations.background(&cancel) else {
                return;
            };
            // What ran before may have made the update.
            let wanted = update
                .state
                .upgrade()
                .is_some_and(|state| due(&state).is_some_and(|due| !due.refused));
            if wanted {
                // A failure has its log line; the next start tries again.
                let _ = run(&update.state, &update.link, &cancel);
            }
            drop(update);
            drop(turn);
        })
    {
        tracing::warn!(kind = ?error.kind(), "the update of the OCR pack did not start");
    }
}

/// The action of the button: a user action, which also tries a refused pack.
pub(super) fn now(state: &Arc<Inner>) -> Result<()> {
    let link = provisioning(state)
        .ok_or_else(|| EngineError::ModelUnavailable("no provisioner is attached".to_string()))?;
    let _turn = state.installations.user();
    if due(state).is_none() {
        return Ok(());
    }
    state.ocr_updates.fetch_add(1, Ordering::SeqCst);
    let update = UnderWay::begun(Arc::downgrade(state), link);
    run(&update.state, &update.link, &CancelToken::new())
}

/// An update that the interface hears of, until it is dropped.
struct UnderWay {
    state: Weak<Inner>,
    link: Arc<ProvisioningLink>,
}

impl UnderWay {
    /// The caller has counted it.
    fn begun(state: Weak<Inner>, link: Arc<ProvisioningLink>) -> Self {
        link.operation_sink(ProvisionOperation::OcrUpdate)
            .send(ProvisionEvent::OperationStarted);
        Self { state, link }
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        // Counted off first: whoever hears the event asks for the state.
        if let Some(state) = self.state.upgrade() {
            state.ocr_updates.fetch_sub(1, Ordering::SeqCst);
        }
        self.link
            .operation_sink(ProvisionOperation::OcrUpdate)
            .send(ProvisionEvent::OperationEnded);
    }
}

/// The update that is due, when OCR is on.
fn due(state: &Inner) -> Option<OcrUpdateDue> {
    if !state.ocr_enabled.load(Ordering::Acquire) {
        return None;
    }
    provisioning(state)?.ocr_update_due(&profile(state))
}

/// The computer as far as the runtime and the OCR pack depend on it: nothing is
/// probed for them.
fn profile(state: &Inner) -> TargetProfile {
    let (os, arch) = Engine::current_platform();
    let isa = provider_profile(state)
        .map_or(seeky_core::CpuIsaLevel::Baseline, |profile| profile.cpu.isa);
    TargetProfile::cpu(os, arch, isa)
}

/// Download the OCR pack of the manifest and change to it (SPEC-0013-R49).
/// `cancel` ends the download. The engine is not kept alive by it.
fn run(state: &Weak<Inner>, link: &ProvisioningLink, cancel: &CancelToken) -> Result<()> {
    let Some(engine) = state.upgrade() else {
        return Ok(());
    };
    let before = named_ocr_dir(&engine);
    let profile = profile(&engine);
    drop(engine);
    let sink = NoFailure(link.operation_sink(ProvisionOperation::OcrUpdate));
    let outcome = link
        .plan_ocr_update(&profile)
        .and_then(|plan| link.apply_ocr_update(&plan, &sink, cancel));
    if let Some(engine) = state.upgrade()
        && named_ocr_dir(&engine) != before
    {
        // As after the first run: a running pass ends with the old model.
        release_ocr_engine(&engine);
        if let Err(error) = load_installed_ocr(&engine, false) {
            tracing::warn!(error = %error, "the installed OCR pack could not be loaded");
        }
    }
    match outcome {
        Ok(outcome) => {
            tracing::info!(
                refused = outcome.refused.is_some(),
                unproved = outcome.unproved.is_some(),
                "the update of the OCR pack ran"
            );
            Ok(())
        }
        Err(error) => {
            let kind = error.kind().as_str();
            tracing::warn!(kind, "the update of the OCR pack did not happen");
            Err(EngineError::ProvisionFailed(kind))
        }
    }
}

/// A failed update shows nothing, so no event says that it failed
/// (SPEC-0014-R157).
struct NoFailure<S>(S);

impl<S: ProvisionEventSink> ProvisionEventSink for NoFailure<S> {
    fn send(&self, event: ProvisionEvent) {
        if !matches!(event, ProvisionEvent::ProvisionFailed { .. }) {
            self.0.send(event);
        }
    }
}
