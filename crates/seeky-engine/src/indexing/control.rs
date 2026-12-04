//! The control surface: modes, status, reindex scopes, cancellation, and the
//! event subscription (SPEC-0007 §4.5).
//!
//! Phase 3 adds no public `Engine` method and no `EngineError` variant: this
//! type lives inside `seeky-engine`, and the v1 methods are façades over it
//! (R41). SPEC-0002 v2 §10 publishes it verbatim when the progressive API lands.

use super::scheduler::Scheduler;
use super::{Governor, IndexerError, JobHandle};
use seeky_core::{GovernorMode, GovernorStatus, IndexStatus, IndexerEventReceiver, ReindexScope};
use seeky_store::{Store, WriteCommand};
use std::sync::{Arc, Mutex};

/// What the engine asks for after a mode change persisted (SPEC-0012-R55): a
/// component whose provider depends on the governor hint rebuilds its session.
type ModeChangeHook = Arc<dyn Fn() + Send + Sync>;

/// The indexing control surface.
#[derive(Clone)]
pub struct IndexControl {
    scheduler: Arc<Scheduler>,
    governor: Arc<Governor>,
    store: Store,
    on_mode_change: Arc<Mutex<Option<ModeChangeHook>>>,
}

impl IndexControl {
    pub(crate) fn new(scheduler: Arc<Scheduler>, governor: Arc<Governor>, store: Store) -> Self {
        Self {
            scheduler,
            governor,
            store,
            on_mode_change: Arc::new(Mutex::new(None)),
        }
    }

    /// Install the hook that runs after a mode change persisted (SPEC-0012-R55).
    pub(crate) fn set_mode_change_hook(&self, hook: ModeChangeHook) {
        if let Ok(mut slot) = self.on_mode_change.lock() {
            *slot = Some(hook);
        }
    }

    /// Set the governor mode and persist the user's pause (SPEC-0007-R1).
    ///
    /// `full_speed` is never persisted (ADR-0025 item 4); `paused` is a boolean
    /// user setting, not a mode string.
    ///
    /// # Errors
    ///
    /// `ModeRejected` for a mode this build does not support, plus typed store
    /// errors when the setting cannot be written.
    pub fn set_mode(&self, mode: GovernorMode) -> Result<GovernorStatus, IndexerError> {
        let status = self.governor.set_mode(mode)?;
        let paused = if mode == GovernorMode::Paused {
            "1"
        } else {
            "0"
        };
        self.store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                "index.paused".to_string(),
                paused.to_string(),
            )]))?
            .wait()?;
        if mode != GovernorMode::Paused {
            // SPEC-0007 §5.6: a reconcile deferred by the pause resumes.
            self.scheduler.resume_reconcile();
        }
        // SPEC-0012-R55: entering or leaving full speed changes the governor
        // hint, so a component that reads it for its provider rebuilds.
        let hook = self
            .on_mode_change
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(Arc::clone));
        if let Some(hook) = hook {
            hook();
        }
        Ok(status)
    }

    /// The governor's current state.
    #[must_use]
    pub fn mode(&self) -> GovernorStatus {
        self.governor.status()
    }

    /// The cheap status snapshot (SPEC-0007-R14).
    #[must_use]
    pub fn status(&self) -> IndexStatus {
        self.scheduler.status()
    }

    /// Enqueue a reindex scope and return its completion handle.
    ///
    /// # Errors
    ///
    /// `InvalidScope` and typed store errors.
    pub fn reindex(&self, scope: ReindexScope) -> Result<JobHandle, IndexerError> {
        self.scheduler.reindex(scope)
    }

    /// Subscribe to the typed indexer events (SPEC-0007-R35).
    #[must_use]
    pub fn subscribe(&self) -> IndexerEventReceiver {
        self.scheduler.subscribe()
    }

    /// Wake the lanes after a write that added rows outside a scope
    /// (SPEC-0009-R14's capability re-enqueue).
    pub(crate) fn wake(&self) {
        self.scheduler.wake();
    }

    /// Cancel a scope cooperatively (SPEC-0007-R12).
    pub fn cancel(&self, scope: &ReindexScope) {
        self.scheduler.cancel(scope);
    }

    /// Run one reconcile synchronously (SPEC-0007-R27).
    ///
    /// The production path starts this from `Engine::open` and a watcher
    /// resume; this hidden accessor exists so workspace tests can drive the
    /// walk deterministically.
    #[doc(hidden)]
    #[must_use]
    #[allow(clippy::needless_pass_by_value)] // an ergonomic façade over the scheduler
    pub fn reconcile(&self, scope: super::ReconcileScope) -> seeky_core::ReconcileReport {
        self.scheduler.reconcile_blocking(&scope)
    }

    /// Wait for the running startup reconcile, or the next one that starts.
    #[doc(hidden)]
    #[must_use]
    pub fn wait_for_reconcile(
        &self,
        timeout: std::time::Duration,
    ) -> Option<seeky_core::ReconcileReport> {
        self.scheduler.wait_for_reconcile(timeout)
    }

    /// Cancel the active reconcile at its next batch boundary.
    #[doc(hidden)]
    pub fn cancel_reconcile(&self) {
        self.scheduler.cancel_reconcile();
    }

    /// Interrupt the next reconcile after N committed batches (R30 test).
    #[doc(hidden)]
    pub fn set_reconcile_cancel_after(&self, batches: Option<u64>) {
        self.scheduler.set_reconcile_cancel_after(batches);
    }

    /// Pause the next reconcile walk after N scanned entries (isolation test).
    #[doc(hidden)]
    pub fn set_reconcile_pause_after_scanned(&self, after: Option<u64>) {
        self.scheduler.set_reconcile_pause_after_scanned(after);
    }

    /// Wait until the reconcile walk reached its pause point.
    #[doc(hidden)]
    pub fn wait_for_reconcile_pause(&self, timeout: std::time::Duration) -> bool {
        self.scheduler.wait_for_reconcile_pause(timeout)
    }

    /// Whether the reconcile walk is paused at its test point.
    #[doc(hidden)]
    #[must_use]
    pub fn reconcile_is_paused(&self) -> bool {
        self.scheduler.reconcile_is_paused()
    }

    /// Release the paused reconcile walk.
    #[doc(hidden)]
    pub fn release_reconcile_pause(&self) {
        self.scheduler.release_reconcile_pause();
    }

    /// Stop the lanes within `budget` (SPEC-0007-R38).
    pub(crate) fn shutdown(&self, budget: std::time::Duration) -> super::ShutdownReport {
        self.scheduler.shutdown(budget)
    }
}
