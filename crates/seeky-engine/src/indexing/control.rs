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
use std::sync::Arc;

/// The indexing control surface.
#[derive(Clone)]
pub struct IndexControl {
    scheduler: Arc<Scheduler>,
    governor: Arc<Governor>,
    store: Store,
}

impl IndexControl {
    pub(crate) fn new(scheduler: Arc<Scheduler>, governor: Arc<Governor>, store: Store) -> Self {
        Self {
            scheduler,
            governor,
            store,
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

    /// Cancel a scope cooperatively (SPEC-0007-R12).
    pub fn cancel(&self, scope: &ReindexScope) {
        self.scheduler.cancel(scope);
    }

    /// Stop the lanes within `budget` (SPEC-0007-R38).
    pub(crate) fn shutdown(&self, budget: std::time::Duration) -> super::ShutdownReport {
        self.scheduler.shutdown(budget)
    }
}
