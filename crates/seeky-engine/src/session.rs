//! Progressive search sessions (SPEC-0002 §10.4, v2).
//!
//! One [`SearchSession`] is one pull transport over one progressive ranking
//! pass: the worker produces an `Instant`, `Hybrid`, `Refined`, and (when a
//! reranker runs) `Reranked` update, the consumer paces it with
//! [`SearchSession::next`]/[`SearchSession::next_timeout`], and
//! [`SearchSession::cancel`] makes it terminal without waiting for the worker.
//!
//! The hand-off is a bounded queue of two undelivered updates per session
//! (SPEC-0002-R31): a stalled consumer blocks only its own worker, and only
//! after the pass has dropped every engine lock. Admission is capped at four
//! visible sessions and eight live workers (R34). Nothing here holds a store
//! snapshot, an index lock, or an inference lock; the store read snapshot of the
//! pass belongs to the search call and is not reachable from this module.

use crate::EngineError;
use seeky_core::{Emission, SearchUpdate, SessionId, StoreComponent, StoreError};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// Visible sessions one engine admits (SPEC-0002-R34).
pub(crate) const MAX_VISIBLE_SESSIONS: usize = 4;
/// Live session workers, visible plus cancelled-but-retiring (R34).
pub(crate) const MAX_LIVE_WORKERS: usize = 8;
/// Undelivered updates one session buffers (R31).
pub(crate) const HANDOFF_CAPACITY: usize = 2;

/// Allocates the process-local, monotonic session ids (R26).
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh, opaque, monotonic id. Never derived from content or user data.
pub(crate) fn next_session_id() -> SessionId {
    SessionId(NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed))
}

/// Typed terminal failure of one session (SPEC-0002 §10.4.3).
///
/// Every variant is path-, content-, and query-free. `Cancelled` and
/// `Superseded` are outcomes, not errors.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// A store read failed; the component is a typed label.
    #[error("store error: {component:?}")]
    Store {
        /// Affected component.
        component: StoreComponent,
    },
    /// The pinned generation is no longer available.
    #[error("generation unavailable")]
    GenerationUnavailable,
    /// The worker was still inside a non-preemptible model call at the
    /// shutdown deadline (SPEC-0002-R48).
    #[error("shutdown timeout")]
    ShutdownTimeout,
    /// The ranking pipeline returned a typed failure.
    #[error("ranking error: {0}")]
    Ranking(#[from] seeky_search::RankingError),
    /// A stage panicked; the engine stays usable.
    #[error("internal error: {0}")]
    Internal(&'static str),
}

impl SessionError {
    /// Map a store failure to its typed session error.
    pub(crate) fn from_store(error: &StoreError) -> Self {
        match error {
            StoreError::Corrupt { component } => Self::Store {
                component: *component,
            },
            _ => Self::Store {
                component: StoreComponent::Database,
            },
        }
    }
}

/// Exactly one terminal result of a session (SPEC-0002-R28, R35).
#[derive(Debug)]
pub enum SessionOutcome {
    /// The pass delivered its last emission and completed.
    Completed {
        /// Emission of the last update.
        last_stage: Emission,
        /// Updates delivered.
        emissions: u32,
        /// Monotonic session duration.
        total_ns: u64,
    },
    /// The caller cancelled; never reported as a failure.
    Cancelled {
        /// Emission of the last delivered update, if any.
        last_stage: Option<Emission>,
        /// Updates delivered before cancellation.
        emissions: u32,
        /// Monotonic session duration.
        total_ns: u64,
    },
    /// A newer interactive query superseded this session.
    Superseded {
        /// Session that superseded it.
        by: SessionId,
        /// Emission of the last delivered update, if any.
        last_stage: Option<Emission>,
        /// Updates delivered before supersession.
        emissions: u32,
    },
    /// A required stage failed.
    Failed {
        /// Emission of the last delivered update, if any.
        last_stage: Option<Emission>,
        /// Updates delivered before the failure.
        emissions: u32,
        /// Typed cause.
        error: SessionError,
    },
}

/// One poll result (SPEC-0002 §10.4.2).
#[derive(Debug)]
pub enum SearchPoll {
    /// One emission, the complete ordered list of its stage.
    Update(Box<SearchUpdate>),
    /// Only from [`SearchSession::next_timeout`]; not a state change.
    Timeout,
    /// Terminal, created once and repeated on every later poll.
    Finished(Arc<SessionOutcome>),
}

#[derive(Debug, Default)]
struct Shared {
    queue: VecDeque<SearchUpdate>,
    terminal: Option<Arc<SessionOutcome>>,
    cancelled: bool,
    /// A shutdown invalidated the session before its outcome was published.
    shutdown: bool,
    emissions: u32,
    last_stage: Option<Emission>,
}

/// The state behind one handle and its worker.
pub(crate) struct SessionState {
    id: SessionId,
    started: Instant,
    shared: Mutex<Shared>,
    changed: Condvar,
    cancel: seeky_core::CancelToken,
    registry: Arc<SessionRegistry>,
}

impl SessionState {
    pub(crate) fn new(id: SessionId, registry: Arc<SessionRegistry>) -> Arc<Self> {
        Arc::new(Self {
            id,
            started: Instant::now(),
            shared: Mutex::new(Shared::default()),
            changed: Condvar::new(),
            cancel: seeky_core::CancelToken::new(),
            registry,
        })
    }

    pub(crate) fn id(&self) -> SessionId {
        self.id
    }

    pub(crate) fn cancel_token(&self) -> &seeky_core::CancelToken {
        &self.cancel
    }

    pub(crate) fn elapsed_ns(&self) -> u64 {
        self.started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Publish the one terminal outcome; later attempts are no-ops.
    ///
    /// Queued updates stay: a completed or failed session still delivers the
    /// updates it produced before its terminal outcome (SPEC-0002-R35). Only
    /// cancellation and shutdown discard them (R32, R48).
    pub(crate) fn terminate(&self, outcome: SessionOutcome) -> bool {
        let published = {
            let mut shared = self.lock();
            if shared.terminal.is_some() {
                false
            } else {
                shared.terminal = Some(Arc::new(outcome));
                true
            }
        };
        self.changed.notify_all();
        self.registry.release(self.id);
        published
    }

    /// Whether a terminal outcome was published.
    pub(crate) fn is_terminal(&self) -> bool {
        self.lock().terminal.is_some()
    }

    /// Queue one update, blocking while the bounded hand-off is full.
    ///
    /// Returns `false` when the session became terminal (cancel, supersede,
    /// shutdown), which stops the pass.
    pub(crate) fn push(&self, update: SearchUpdate) -> bool {
        let stage = update.stage;
        let mut shared = self.lock();
        loop {
            if shared.terminal.is_some() || shared.cancelled || shared.shutdown {
                return false;
            }
            if shared.queue.len() < HANDOFF_CAPACITY {
                shared.emissions = shared.emissions.saturating_add(1);
                shared.last_stage = Some(stage);
                shared.queue.push_back(update);
                drop(shared);
                self.changed.notify_all();
                return true;
            }
            shared = self
                .changed
                .wait(shared)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    /// The worker's terminal path: complete or fail.
    pub(crate) fn worker_finished(&self, completed: bool, error: Option<SessionError>) {
        let (emissions, last_stage) = {
            let shared = self.lock();
            (shared.emissions, shared.last_stage)
        };
        let total_ns = self.elapsed_ns();
        let outcome = if completed {
            SessionOutcome::Completed {
                last_stage: last_stage.unwrap_or(Emission::Instant),
                emissions,
                total_ns,
            }
        } else {
            SessionOutcome::Failed {
                last_stage,
                emissions,
                error: error.unwrap_or(SessionError::Internal("session worker failed")),
            }
        };
        self.terminate(outcome);
    }

    /// The worker's cancellation path (SPEC-0002-R48): `Cancelled` within the
    /// shutdown budget.
    pub(crate) fn worker_cancelled(&self) {
        let (emissions, last_stage) = {
            let shared = self.lock();
            (shared.emissions, shared.last_stage)
        };
        self.terminate(SessionOutcome::Cancelled {
            last_stage,
            emissions,
            total_ns: self.elapsed_ns(),
        });
    }

    /// A newer interactive query superseded this session (SPEC-0002-R33).
    pub(crate) fn supersede(&self, by: SessionId) -> bool {
        let first = self.request_cancel();
        if !first {
            return false;
        }
        let (emissions, last_stage) = {
            let shared = self.lock();
            (shared.emissions, shared.last_stage)
        };
        self.terminate(SessionOutcome::Superseded {
            by,
            last_stage,
            emissions,
        })
    }

    /// Cancellation requested by the caller or by the engine's shutdown.
    pub(crate) fn request_cancel(&self) -> bool {
        let first = {
            let mut shared = self.lock();
            let first = !shared.cancelled;
            shared.cancelled = true;
            shared.queue.clear();
            first
        };
        self.cancel.cancel();
        self.changed.notify_all();
        first
    }

    /// Shutdown begins: no update may be delivered and no `Cancelled` outcome
    /// is published yet, so the shutdown path can record `ShutdownTimeout`
    /// when a worker is still inside a model call at the deadline (R48).
    pub(crate) fn begin_shutdown(&self) {
        {
            let mut shared = self.lock();
            shared.cancelled = true;
            shared.shutdown = true;
            shared.queue.clear();
        }
        self.cancel.cancel();
        self.changed.notify_all();
    }

    /// Publish `Failed { ShutdownTimeout }` when a worker did not retire.
    pub(crate) fn shutdown_timed_out(&self) {
        let (emissions, last_stage) = {
            let shared = self.lock();
            (shared.emissions, shared.last_stage)
        };
        self.terminate(SessionOutcome::Failed {
            last_stage,
            emissions,
            error: SessionError::ShutdownTimeout,
        });
    }

    /// One poll with an optional bound.
    fn poll(&self, timeout: Option<Duration>) -> SearchPoll {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        let mut shared = self.lock();
        loop {
            if let Some(update) = shared.queue.pop_front() {
                drop(shared);
                // A consumer makes room for the worker's next update.
                self.changed.notify_all();
                return SearchPoll::Update(Box::new(update));
            }
            if let Some(terminal) = &shared.terminal {
                return SearchPoll::Finished(Arc::clone(terminal));
            }
            if shared.shutdown {
                // No update may follow shutdown; wait for the outcome the
                // shutdown path publishes.
                shared = self
                    .changed
                    .wait(shared)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            }
            match deadline {
                Some(deadline) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return SearchPoll::Timeout;
                    }
                    shared = self
                        .changed
                        .wait_timeout(shared, deadline - now)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                None => {
                    shared = self
                        .changed
                        .wait(shared)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
        }
    }
}

/// One session handle (SPEC-0002 §10.4.2).
///
/// Not `Clone`: one session has one handle, shared as `Arc<SearchSession>`
/// where a second owner is needed. Dropping the last owner cancels the session.
pub struct SearchSession {
    inner: Arc<SessionState>,
}

impl std::fmt::Debug for SearchSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("SearchSession")
            .field(&self.inner.id)
            .finish()
    }
}

impl SearchSession {
    pub(crate) fn new(inner: Arc<SessionState>) -> Self {
        Self { inner }
    }

    /// The session's opaque id.
    #[must_use]
    pub fn id(&self) -> SessionId {
        self.inner.id
    }

    /// Blocking receive; `Finished` repeats on every poll after the last update.
    pub fn next(&self) -> SearchPoll {
        self.inner.poll(None)
    }

    /// Bounded receive; `Timeout` is not a state change.
    pub fn next_timeout(&self, timeout: Duration) -> SearchPoll {
        self.inner.poll(Some(timeout))
    }

    /// Non-blocking, idempotent; true when it transitioned to cancelled.
    pub fn cancel(&self) -> bool {
        if !self.inner.request_cancel() {
            return false;
        }
        let (emissions, last_stage) = {
            let shared = self.inner.lock();
            (shared.emissions, shared.last_stage)
        };
        // `terminate` is first-wins: if the worker completed between the
        // request and this publish, the session is already terminal and cancel
        // did not transition it (SPEC-0002-R32). Returning the publish result
        // keeps "true means Cancelled" true under that race.
        self.inner.terminate(SessionOutcome::Cancelled {
            last_stage,
            emissions,
            total_ns: self.inner.elapsed_ns(),
        })
    }
}

impl Drop for SearchSession {
    fn drop(&mut self) {
        if !self.inner.is_terminal() {
            let _ = self.cancel();
        }
    }
}

/// Admission and accounting of every session of one engine (SPEC-0002-R34).
#[derive(Debug, Default)]
pub(crate) struct SessionRegistry {
    state: Mutex<RegistryState>,
    idle: Condvar,
}

#[derive(Debug, Default)]
struct RegistryState {
    visible: Vec<Visible>,
    active_interactive: Option<SessionId>,
    live_workers: usize,
}

#[derive(Debug)]
struct Visible {
    id: SessionId,
    state: Weak<SessionState>,
}

impl SessionRegistry {
    /// Admit one session, or report the engine as busy.
    pub(crate) fn admit(
        &self,
        id: SessionId,
        interactive: bool,
        state: &Arc<SessionState>,
    ) -> Result<(), EngineError> {
        let mut registry = self.lock();
        if registry.visible.len() >= MAX_VISIBLE_SESSIONS
            || registry.live_workers >= MAX_LIVE_WORKERS
        {
            return Err(EngineError::SearchBusy);
        }
        registry.visible.push(Visible {
            id,
            state: Arc::downgrade(state),
        });
        if interactive {
            registry.active_interactive = Some(id);
        }
        registry.live_workers += 1;
        Ok(())
    }

    /// Undo an admission whose worker could not start.
    pub(crate) fn abandon(&self, id: SessionId) {
        let mut registry = self.lock();
        registry.visible.retain(|visible| visible.id != id);
        if registry.active_interactive == Some(id) {
            registry.active_interactive = None;
        }
        registry.live_workers = registry.live_workers.saturating_sub(1);
        self.idle.notify_all();
    }

    /// Release the visible slot of a terminal session.
    pub(crate) fn release(&self, id: SessionId) {
        let mut registry = self.lock();
        registry.visible.retain(|visible| visible.id != id);
        if registry.active_interactive == Some(id) {
            registry.active_interactive = None;
        }
    }

    /// A worker thread exited.
    pub(crate) fn worker_exited(&self) {
        let mut registry = self.lock();
        registry.live_workers = registry.live_workers.saturating_sub(1);
        drop(registry);
        self.idle.notify_all();
    }

    /// Number of visible sessions (tests and diagnostics).
    pub(crate) fn visible(&self) -> usize {
        self.lock().visible.len()
    }

    /// Number of live session workers (tests and diagnostics).
    pub(crate) fn live_workers(&self) -> usize {
        self.lock().live_workers
    }

    /// The active interactive session's state, for supersession.
    pub(crate) fn active_state(&self) -> Option<Arc<SessionState>> {
        let registry = self.lock();
        let active = registry.active_interactive?;
        registry
            .visible
            .iter()
            .find(|visible| visible.id == active)
            .and_then(|visible| visible.state.upgrade())
    }

    /// The active interactive session, if any.
    pub(crate) fn active_interactive(&self) -> Option<SessionId> {
        self.lock().active_interactive
    }

    /// Stop admitting and cancel every visible session (SPEC-0002-R48).
    pub(crate) fn begin_shutdown(&self) -> Vec<Arc<SessionState>> {
        let states: Vec<Arc<SessionState>> = self
            .lock()
            .visible
            .iter()
            .filter_map(|visible| visible.state.upgrade())
            .collect();
        for state in &states {
            state.begin_shutdown();
        }
        states
    }

    /// Wait until every worker exited or the deadline passes.
    pub(crate) fn wait_for_workers(&self, deadline: Instant) -> bool {
        let mut registry = self.lock();
        while registry.live_workers > 0 {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, timeout) = self
                .idle
                .wait_timeout(registry, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            registry = guard;
            if timeout.timed_out() && registry.live_workers > 0 && Instant::now() >= deadline {
                return false;
            }
        }
        true
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn update(stage: Emission, sequence: u32) -> SearchUpdate {
        SearchUpdate {
            session_id: SessionId(1),
            stage,
            sequence,
            is_final: false,
            response: seeky_core::SearchResponse {
                hits: Vec::new(),
                backend: "BM25".into(),
                semantic_used: false,
                took_ms: 0,
            },
            snippets: Vec::new(),
            events: Vec::new(),
            depth: seeky_core::DepthReport::default(),
            filter: None,
            telemetry: None,
            capabilities: seeky_core::ProvisionCapabilities::new([]),
            elapsed_ns: 0,
            config_version: 2,
            config_hash: String::new(),
        }
    }

    /// SPEC-0002-R31: at most two undelivered updates per session.
    #[test]
    fn handoff_buffer_is_bounded_to_two_updates() {
        let registry = Arc::new(SessionRegistry::default());
        let state = SessionState::new(SessionId(1), Arc::clone(&registry));
        assert!(state.push(update(Emission::Instant, 0)));
        assert!(state.push(update(Emission::Hybrid, 1)));
        // A third push blocks until the consumer makes room.
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let producer = Arc::clone(&state);
        let handle = std::thread::spawn(move || {
            let pushed = producer.push(update(Emission::Refined, 2));
            let _ = done_tx.send(pushed);
        });
        assert!(
            done_rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "the hand-off is full"
        );
        assert!(matches!(
            state.poll(Some(Duration::from_millis(10))),
            SearchPoll::Update(_)
        ));
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(true));
        handle.join().unwrap();
    }

    /// SPEC-0002-R35: a required failure is typed and keeps earlier updates.
    #[test]
    fn required_failure_is_typed_and_keeps_earlier_updates() {
        let registry = Arc::new(SessionRegistry::default());
        let state = SessionState::new(SessionId(2), Arc::clone(&registry));
        assert!(state.push(update(Emission::Instant, 0)));
        state.worker_finished(false, Some(SessionError::GenerationUnavailable));
        let session = SearchSession::new(Arc::clone(&state));
        assert!(matches!(session.next(), SearchPoll::Update(_)));
        match session.next() {
            SearchPoll::Finished(outcome) => match &*outcome {
                SessionOutcome::Failed {
                    error, emissions, ..
                } => {
                    assert!(matches!(error, SessionError::GenerationUnavailable));
                    assert_eq!(*emissions, 1);
                }
                other => panic!("expected Failed, got {other:?}"),
            },
            other => panic!("expected Finished, got {other:?}"),
        }
    }

    /// SPEC-0002-R34: eight live workers are the hard bound.
    #[test]
    fn registry_caps_live_workers_at_eight() {
        let registry = Arc::new(SessionRegistry::default());
        for index in 0..8 {
            let id = SessionId(100 + index);
            let state = SessionState::new(id, Arc::clone(&registry));
            registry
                .admit(id, false, &state)
                .expect("within the bounds");
            // Releasing the visible slot leaves the worker live.
            registry.release(id);
        }
        assert_eq!(registry.live_workers(), 8);
        let state = SessionState::new(SessionId(999), Arc::clone(&registry));
        let error = registry
            .admit(SessionId(999), false, &state)
            .expect_err("the ninth worker is refused");
        assert!(matches!(error, EngineError::SearchBusy));
    }

    /// SPEC-0002-R33: a superseded session terminates with its superseder.
    #[test]
    fn supersede_records_the_new_session_id() {
        let registry = Arc::new(SessionRegistry::default());
        let state = SessionState::new(SessionId(10), Arc::clone(&registry));
        let session = SearchSession::new(Arc::clone(&state));
        assert!(state.push(update(Emission::Instant, 0)));
        assert!(state.supersede(SessionId(11)));
        match session.next() {
            SearchPoll::Finished(outcome) => match &*outcome {
                SessionOutcome::Superseded { by, emissions, .. } => {
                    assert_eq!(*by, SessionId(11));
                    assert_eq!(*emissions, 1);
                }
                other => panic!("expected Superseded, got {other:?}"),
            },
            other => panic!("expected Finished, got {other:?}"),
        }
    }
}
