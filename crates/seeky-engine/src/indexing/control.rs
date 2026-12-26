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
use std::sync::atomic::{AtomicU64, Ordering};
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
    mode_change_rebuilds: Arc<AtomicU64>,
}

impl IndexControl {
    pub(crate) fn new(scheduler: Arc<Scheduler>, governor: Arc<Governor>, store: Store) -> Self {
        Self {
            scheduler,
            governor,
            store,
            on_mode_change: Arc::new(Mutex::new(None)),
            mode_change_rebuilds: Arc::new(AtomicU64::new(0)),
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
        let previous_mode = self.governor.status().mode;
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
        // SPEC-0012-R55, R56: a component that reads the governor hint for its
        // provider rebuilds when it changes. Entering or leaving full speed
        // changes the hint; resuming from `Paused` must rebuild too, because the
        // sessions built while paused hold only R56's CPU placeholder for
        // `Indexing`, so without this a resume would keep indexing on CPU even
        // though `Auto` measured the pack faster. The hook itself is lazy: it
        // drops the session and wakes the lanes, so pausing never reloads ONNX
        // models and resuming never blocks the caller on one.
        let previous_was_paused = previous_mode == GovernorMode::Paused;
        let full_speed_changed = previous_mode != mode
            && mode != GovernorMode::Paused
            && (previous_mode == GovernorMode::FullSpeed || mode == GovernorMode::FullSpeed);
        let resumed = previous_mode != mode && previous_was_paused && mode != GovernorMode::Paused;
        if full_speed_changed || resumed {
            self.mode_change_rebuilds.fetch_add(1, Ordering::SeqCst);
            let hook = self
                .on_mode_change
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().map(Arc::clone));
            if let Some(hook) = hook {
                hook();
            }
        }
        Ok(status)
    }

    /// How many mode changes asked their components to rebuild their sessions
    /// (SPEC-0012-R56).
    ///
    /// Hidden: the governor-mode tests read it to prove that a resume rebuilds
    /// and a pause does not, without loading a model.
    #[doc(hidden)]
    #[must_use]
    pub fn mode_change_rebuilds(&self) -> u64 {
        self.mode_change_rebuilds.load(Ordering::SeqCst)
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

    /// The lanes alone: backlog and activity without the coverage scan that
    /// [`Self::status`] runs.
    pub(crate) fn lanes(&self) -> [seeky_core::LaneStatus; 3] {
        self.scheduler.lanes()
    }

    /// Enqueue a reindex scope and return its completion handle.
    ///
    /// # Errors
    ///
    /// `InvalidScope`, `Io` when no folder of the scope can be read (their
    /// entries stay, SPEC-0007-R73), and typed store errors.
    pub fn reindex(&self, scope: ReindexScope) -> Result<JobHandle, IndexerError> {
        self.scheduler.reindex(scope)
    }

    /// How often everything was cancelled so far (SPEC-0007-R41).
    pub(crate) fn cancels(&self) -> u64 {
        self.scheduler.cancels()
    }

    /// [`Self::reindex`] for a caller that read [`Self::cancels`] before it had to
    /// wait: a cancel since then is for this scope too.
    pub(crate) fn reindex_since(
        &self,
        scope: ReindexScope,
        cancels: u64,
    ) -> Result<JobHandle, IndexerError> {
        self.scheduler.reindex_since(scope, cancels)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexing::{
        Control, CpuOnlyProvider, EventBus, FakeClock, IndexMetrics, JobExecution, LaneExecutor,
        ReconcileConfig, ReconcileCoordinator, SchedulerConfig, SystemPower, UnknownMemory,
    };
    use seeky_core::{GovernorCeilings, IndexJob, JobOutcome};
    use seeky_store::{StoreConfig, VolumeDiskSpace};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct NoopExecutor;
    impl LaneExecutor for NoopExecutor {
        fn execute(&self, _job: &IndexJob) -> JobExecution {
            JobExecution::uncommitted(JobOutcome::Done {
                passages: 0,
                embedded: 0,
                cached: 0,
            })
        }
    }

    // SPEC-0012-R56: a pause reloads nothing, and a resume asks for the rebuild
    // the paused placeholder sessions need.
    #[test]
    fn pause_does_not_reload_sessions_and_resume_rebuilds_them() {
        let dir =
            std::env::temp_dir().join(format!("seeky-control-pause-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.clone())),
        )
        .unwrap();
        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let clock: Arc<dyn crate::indexing::Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            Arc::new(CpuOnlyProvider),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Arc::new(Scheduler::new_unstarted(
            store.clone(),
            governor.clone(),
            Arc::new(NoopExecutor),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        ));
        let index_control = IndexControl::new(scheduler, governor, store.clone());
        let hook_calls = Arc::new(AtomicUsize::new(0));
        let hook_ref = Arc::clone(&hook_calls);
        index_control.set_mode_change_hook(Arc::new(move || {
            hook_ref.fetch_add(1, Ordering::SeqCst);
        }));

        // Pausing must NOT invoke the session rebuild hook: a pause changes no
        // `SessionConfig` and must not synchronously reload ONNX models
        // (SPEC-0012-R56).
        index_control.set_mode(GovernorMode::Paused).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 0);
        // Resuming DOES: the sessions built while paused hold only the CPU
        // placeholder for `Indexing`, so the next job must rebuild them
        // (SPEC-0012-R56, plan S4.1). The hook is lazy — it drops the session
        // and wakes the lanes — so no ONNX reload happens here.
        index_control.set_mode(GovernorMode::Default).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        // A second Default is no transition and rebuilds nothing.
        index_control.set_mode(GovernorMode::Default).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);

        // Default -> FullSpeed and FullSpeed -> Default DO invoke the rebuild hook.
        index_control.set_mode(GovernorMode::FullSpeed).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 2);
        index_control.set_mode(GovernorMode::Default).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 3);

        // FullSpeed -> Paused must NOT synchronously reload ONNX models;
        // resuming from it rebuilds once, through the full-speed transition.
        index_control.set_mode(GovernorMode::FullSpeed).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 4);
        index_control.set_mode(GovernorMode::Paused).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 4);
        index_control.set_mode(GovernorMode::FullSpeed).unwrap();
        assert_eq!(hook_calls.load(Ordering::SeqCst), 5);
        assert_eq!(index_control.mode_change_rebuilds(), 5);

        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
