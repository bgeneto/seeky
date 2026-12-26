//! Progressive search sessions (SPEC-0002 §10.4, v2).
//!
//! One [`SearchSession`] is one pull transport over one progressive ranking
//! pass: the worker produces an `Instant`, `Hybrid`, `Refined`, and (when a
//! reranker runs) `Reranked` update, the consumer paces it with
//! [`SearchSession::next`]/[`SearchSession::next_timeout`], and
//! [`SearchSession::cancel`] makes it terminal without waiting for the worker.
//!
//! The pull handle is the only session primitive. A push transport (the
//! desktop's Tauri channel) projects the same stream onto [`SessionMessage`]:
//! each update unchanged, and, only when the pass fails after admission, one
//! typed [`SessionFailure`] after the updates it kept (D-0103).
//!
//! The hand-off is a bounded queue of two undelivered updates per session
//! (SPEC-0002-R31): a stalled consumer blocks only its own worker, and only
//! after the pass has dropped every engine lock. Admission is capped at four
//! visible sessions and eight live workers, not counting those of replaced
//! searches, and at 32 workers in all (R34, R83). Nothing here holds a store
//! snapshot, an index lock, or an inference lock; the store read snapshot of the
//! pass belongs to the search call and is not reachable from this module.

use crate::EngineError;
use seeky_core::{Emission, SearchUpdate, SessionId, StoreComponent, StoreError};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// Visible sessions one engine admits (SPEC-0002-R34).
pub(crate) const MAX_VISIBLE_SESSIONS: usize = 4;
/// Live session workers, visible plus cancelled-but-retiring (R34). The worker
/// of a replaced search does not count (R83).
pub(crate) const MAX_LIVE_WORKERS: usize = 8;
/// Live session workers of every kind (R83).
const MAX_WORKERS_OF_ANY_KIND: usize = 32;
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
    /// Map a store failure to its typed session error. A read that was stopped
    /// is the cancellation of the search (SPEC-0006-R78).
    pub(crate) fn from_store(error: &StoreError) -> Self {
        match error {
            StoreError::Cancelled | StoreError::Index(seeky_core::IndexError::Cancelled) => {
                Self::Ranking(seeky_search::RankingError::Cancelled)
            }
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

/// One message of a session's channel transport (SPEC-0002 §10.4.5, D-0103).
///
/// The pull handle reports the terminal outcome as
/// [`SearchPoll::Finished`]; a push transport such as the shell's channel has
/// no place for it. A session that fails **after** admission therefore ends its
/// channel with one typed [`SessionFailure`] control message, so the failure is
/// observable instead of looking like a stalled stream.
///
/// A successful session sends no control message (`is_final` already closes
/// it), and neither do cancellation and supersession, which are the caller's own
/// transitions (SPEC-0002-R32, R33). The message is process-local and carries no
/// path, query, document text, or user identity (SPEC-0002-R36).
///
/// Serialized **untagged**, so an update's wire form is exactly
/// [`SearchUpdate`], unchanged (SPEC-0002-R41).
///
/// The update stays boxed: [`SearchPoll::Update`] already hands one out, so
/// wrapping it costs no allocation, and the enum itself stays pointer-sized.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum SessionMessage {
    /// One emission, unchanged.
    Update(Box<SearchUpdate>),
    /// The one terminal control message of a failed session.
    Failed(SessionFailure),
}

impl SessionMessage {
    /// The terminal control message of `outcome`, if the session failed.
    ///
    /// `Completed`, `Cancelled`, and `Superseded` are not failures and produce
    /// no message; a forwarder calls this once, on `Finished`, so a session can
    /// never report the failure twice or after a success or cancel (R35).
    #[must_use]
    pub fn terminal(session_id: SessionId, outcome: &SessionOutcome) -> Option<Self> {
        match outcome {
            SessionOutcome::Failed { error, .. } => Some(Self::Failed(SessionFailure {
                session_id,
                cause: SessionFailureCause::from(error),
            })),
            SessionOutcome::Completed { .. }
            | SessionOutcome::Cancelled { .. }
            | SessionOutcome::Superseded { .. } => None,
        }
    }
}

/// The typed terminal failure a session reports on its channel (D-0103).
///
/// It is a category, never the [`SessionError`] itself: the error's message can
/// carry a store component or a ranking detail, and the desktop must never
/// display either (SPEC-0014-R27). The session id keeps a racing control message
/// attributable to the session that produced it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct SessionFailure {
    /// The session that failed.
    pub session_id: SessionId,
    /// Category of the failure; never a message, path, query, or content.
    pub cause: SessionFailureCause,
}

/// Category of a [`SessionFailure`] (SPEC-0002 §10.4.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionFailureCause {
    /// A store read failed.
    Store,
    /// The pinned generation is no longer available.
    GenerationUnavailable,
    /// A worker was still inside a model call at the shutdown deadline.
    ShutdownTimeout,
    /// The ranking pipeline returned a typed failure.
    Ranking,
    /// A stage panicked; the engine stays usable.
    Internal,
}

impl From<&SessionError> for SessionFailureCause {
    fn from(error: &SessionError) -> Self {
        match error {
            SessionError::Store { .. } => Self::Store,
            SessionError::GenerationUnavailable => Self::GenerationUnavailable,
            SessionError::ShutdownTimeout => Self::ShutdownTimeout,
            SessionError::Ranking(_) => Self::Ranking,
            SessionError::Internal(_) => Self::Internal,
        }
    }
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
        let failed = matches!(outcome, SessionOutcome::Failed { .. });
        let published = {
            let mut shared = self.lock();
            if shared.terminal.is_some() {
                false
            } else {
                shared.terminal = Some(Arc::new(outcome));
                true
            }
        };
        if published {
            self.registry.record_outcome(failed);
        }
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
                self.registry.record_stage(stage, update.elapsed_ns);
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

    /// Atomically cancel and terminate a non-terminal session without wiping
    /// queued updates of an already-terminal session.
    fn cancel_with(
        &self,
        make_outcome: impl FnOnce(u32, Option<Emission>) -> SessionOutcome,
    ) -> bool {
        let outcome = {
            let mut shared = self.lock();
            if shared.terminal.is_some() || shared.cancelled {
                return false;
            }
            shared.cancelled = true;
            shared.queue.clear();
            let outcome = Arc::new(make_outcome(shared.emissions, shared.last_stage));
            shared.terminal = Some(Arc::clone(&outcome));
            outcome
        };
        self.cancel.cancel();
        self.registry.release(self.id);
        self.registry
            .record_outcome(matches!(*outcome, SessionOutcome::Failed { .. }));
        self.changed.notify_all();
        true
    }

    /// A newer interactive query superseded this session (SPEC-0002-R33).
    pub(crate) fn supersede(&self, by: SessionId) -> bool {
        let superseded = self.cancel_with(|emissions, last_stage| SessionOutcome::Superseded {
            by,
            last_stage,
            emissions,
        });
        if superseded {
            self.registry.replaced(self.id);
        }
        superseded
    }

    /// Shutdown begins: no update may be delivered and no `Cancelled` outcome
    /// is published yet, so the shutdown path can record `ShutdownTimeout`
    /// when a worker is still inside a model call at the deadline (R48).
    pub(crate) fn begin_shutdown(&self) {
        {
            let mut shared = self.lock();
            if shared.terminal.is_none() {
                shared.cancelled = true;
                shared.shutdown = true;
                shared.queue.clear();
            }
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

    /// Updates that wait to be taken. A test waits for a full hand-off with
    /// it.
    #[doc(hidden)]
    #[must_use]
    pub fn waiting_updates_for_test(&self) -> usize {
        self.inner.lock().queue.len()
    }

    /// Non-blocking, idempotent; true when it transitioned to cancelled.
    pub fn cancel(&self) -> bool {
        self.inner
            .cancel_with(|emissions, last_stage| SessionOutcome::Cancelled {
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
    /// SPEC-0017-R11: search counts and stage latencies for the log.
    stats: Mutex<crate::diagnostics::SearchStats>,
}

/// Wall-clock milliseconds, for the search-summary window only.
fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

#[derive(Debug, Default)]
struct RegistryState {
    visible: Vec<Visible>,
    active_interactive: Option<SessionId>,
    /// Every live worker, and whether a newer search replaced its own.
    workers: HashMap<SessionId, bool>,
}

impl RegistryState {
    /// Whether one more session may not be admitted (R34, R83).
    fn is_full(&self) -> bool {
        let counted = self.workers.values().filter(|&&replaced| !replaced).count();
        self.visible.len() >= MAX_VISIBLE_SESSIONS
            || counted >= MAX_LIVE_WORKERS
            || self.workers.len() >= MAX_WORKERS_OF_ANY_KIND
    }
}

/// Atomic admission result returned by [`SessionRegistry::admit_session`].
pub(crate) struct AdmittedSession {
    pub(crate) id: SessionId,
    pub(crate) state: Arc<SessionState>,
    pub(crate) previous: Option<Arc<SessionState>>,
}

#[derive(Debug)]
struct Visible {
    id: SessionId,
    state: Weak<SessionState>,
}

impl SessionRegistry {
    /// One emission reached the hand-off (SPEC-0017-R11).
    fn record_stage(&self, stage: Emission, elapsed_ns: u64) {
        if let Ok(mut stats) = self.stats.lock() {
            stats.record_stage(wall_ms(), stage, elapsed_ns);
        }
    }

    /// One session published its outcome; a full window is logged.
    fn record_outcome(&self, failed: bool) {
        let summary = self
            .stats
            .lock()
            .ok()
            .and_then(|mut stats| stats.record_outcome(wall_ms(), failed));
        if let Some(summary) = summary {
            crate::diagnostics::search_summary(&summary);
        }
    }

    /// Log the open window at shutdown, when any search ran (R11).
    pub(crate) fn flush_search_summary(&self) {
        let summary = self
            .stats
            .lock()
            .ok()
            .filter(|stats| !stats.is_empty())
            .map(|mut stats| stats.take());
        if let Some(summary) = summary {
            crate::diagnostics::search_summary(&summary);
        }
    }

    /// Atomically allocate a monotonic `SessionId`, capture any active
    /// interactive session to supersede, and admit the new session under one
    /// lock so concurrent `start_search` calls never invert active identity.
    pub(crate) fn admit_session(
        self: &Arc<Self>,
        interactive: bool,
        supersede_active: bool,
    ) -> Result<AdmittedSession, EngineError> {
        let mut registry = self.lock();
        if registry.is_full() {
            return Err(EngineError::SearchBusy);
        }
        let id = next_session_id();
        let previous = if supersede_active {
            registry.active_interactive.and_then(|active| {
                registry
                    .visible
                    .iter()
                    .find(|visible| visible.id == active)
                    .and_then(|visible| visible.state.upgrade())
            })
        } else {
            None
        };
        let state = SessionState::new(id, Arc::clone(self));
        registry.visible.push(Visible {
            id,
            state: Arc::downgrade(&state),
        });
        if interactive {
            registry.active_interactive = Some(id);
        }
        registry.workers.insert(id, false);
        Ok(AdmittedSession {
            id,
            state,
            previous,
        })
    }

    /// Admit one session, or report the engine as busy.
    #[cfg(test)]
    pub(crate) fn admit(
        &self,
        id: SessionId,
        interactive: bool,
        state: &Arc<SessionState>,
    ) -> Result<(), EngineError> {
        let mut registry = self.lock();
        if registry.is_full() {
            return Err(EngineError::SearchBusy);
        }
        registry.visible.push(Visible {
            id,
            state: Arc::downgrade(state),
        });
        if interactive {
            registry.active_interactive = Some(id);
        }
        registry.workers.insert(id, false);
        Ok(())
    }

    /// Undo an admission whose worker could not start.
    pub(crate) fn abandon(&self, id: SessionId) {
        let mut registry = self.lock();
        registry.visible.retain(|visible| visible.id != id);
        if registry.active_interactive == Some(id) {
            registry.active_interactive = None;
        }
        registry.workers.remove(&id);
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

    /// A newer search replaced that of this worker, if it is still live.
    fn replaced(&self, id: SessionId) {
        if let Some(replaced) = self.lock().workers.get_mut(&id) {
            *replaced = true;
        }
    }

    /// A worker thread exited.
    pub(crate) fn worker_exited(&self, id: SessionId) {
        let mut registry = self.lock();
        registry.workers.remove(&id);
        drop(registry);
        self.idle.notify_all();
    }

    /// Number of visible sessions (tests and diagnostics).
    pub(crate) fn visible(&self) -> usize {
        self.lock().visible.len()
    }

    /// Number of live session workers (tests and diagnostics).
    pub(crate) fn live_workers(&self) -> usize {
        self.lock().workers.len()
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
        while !registry.workers.is_empty() {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, timeout) = self
                .idle
                .wait_timeout(registry, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            registry = guard;
            if timeout.timed_out() && !registry.workers.is_empty() && Instant::now() >= deadline {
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
    use proptest::prelude::*;
    use proptest::test_runner::{Config as ProptestConfig, RngSeed};

    fn update(stage: Emission, sequence: u32) -> SearchUpdate {
        update_for(SessionId(1), stage, sequence)
    }

    fn update_for(session_id: SessionId, stage: Emission, sequence: u32) -> SearchUpdate {
        SearchUpdate {
            marks: Vec::new(),
            typed_filters: Vec::new(),
            meaning: None,
            words: Vec::new(),
            why: Vec::new(),
            no_word: None,
            session_id,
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

    /// The messages a channel forwarder would send: every update, then the one
    /// terminal control message of a failed session (D-0103).
    fn drain_messages(session: &SearchSession) -> Vec<SessionMessage> {
        let mut messages = Vec::new();
        loop {
            match session.next_timeout(Duration::from_millis(10)) {
                SearchPoll::Update(update) => messages.push(SessionMessage::Update(update)),
                SearchPoll::Timeout => break,
                SearchPoll::Finished(outcome) => {
                    if let Some(message) = SessionMessage::terminal(session.id(), &outcome) {
                        messages.push(message);
                    }
                    break;
                }
            }
        }
        messages
    }

    fn failures(messages: &[SessionMessage]) -> Vec<SessionFailure> {
        messages
            .iter()
            .filter_map(|message| match message {
                SessionMessage::Failed(failure) => Some(*failure),
                SessionMessage::Update(_) => None,
            })
            .collect()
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

    /// SPEC-0002-R83: a worker of a replaced search does not count for the
    /// eight; a worker of a cancelled one does.
    #[test]
    fn live_workers_never_exceed_thirty_two() {
        let registry = Arc::new(SessionRegistry::default());
        let mut states = Vec::new();
        for index in 0..32 {
            let admitted = registry
                .admit_session(true, true)
                .unwrap_or_else(|_| panic!("worker {index} is admitted"));
            if let Some(previous) = admitted.previous {
                previous.supersede(admitted.id);
            }
            states.push(admitted.state);
        }
        assert_eq!(registry.live_workers(), 32);
        assert!(matches!(
            registry.admit_session(true, true),
            Err(EngineError::SearchBusy)
        ));

        // A replaced worker that ends makes room under the hard limit.
        registry.worker_exited(states[0].id());
        assert!(registry.admit_session(true, true).is_ok());
        assert_eq!(registry.live_workers(), 32);
    }

    /// SPEC-0002-R83: a worker that ends before its search is replaced leaves
    /// no trace in the count.
    #[test]
    fn a_worker_that_ended_is_not_counted_as_replaced() {
        let registry = Arc::new(SessionRegistry::default());
        let gone = registry.admit_session(true, true).expect("admitted");
        registry.worker_exited(gone.id);
        gone.state.supersede(SessionId(gone.id.0 + 1));
        let mut kept = Vec::new();
        for _ in 0..8 {
            let admitted = registry.admit_session(false, false).expect("admitted");
            registry.release(admitted.id);
            kept.push(admitted.state);
        }
        assert_eq!(registry.live_workers(), 8, "the ended one is gone");
        assert!(matches!(
            registry.admit_session(false, false),
            Err(EngineError::SearchBusy)
        ));
    }

    /// SPEC-0006-R78: a read that was stopped is a cancellation, never a
    /// failed session.
    #[test]
    fn a_stopped_read_is_a_cancellation() {
        for error in [
            StoreError::Cancelled,
            StoreError::Index(seeky_core::IndexError::Cancelled),
        ] {
            assert!(
                matches!(
                    SessionError::from_store(&error),
                    SessionError::Ranking(seeky_search::RankingError::Cancelled)
                ),
                "{error:?}"
            );
        }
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

    /// SPEC-0002-R35, D-0103: a post-admission failure ends the channel with
    /// exactly one typed control message, after the updates it kept.
    #[test]
    fn failed_session_ends_the_channel_with_one_terminal_message() {
        let registry = Arc::new(SessionRegistry::default());
        let state = SessionState::new(SessionId(2), Arc::clone(&registry));
        let session = SearchSession::new(Arc::clone(&state));
        assert!(state.push(update_for(SessionId(2), Emission::Instant, 0)));
        state.worker_finished(false, Some(SessionError::GenerationUnavailable));

        let messages = drain_messages(&session);
        assert!(
            matches!(messages.first(), Some(SessionMessage::Update(update)) if update.sequence == 0)
        );
        let failures = failures(&messages);
        assert_eq!(failures.len(), 1, "exactly one control message");
        assert!(matches!(messages.last(), Some(SessionMessage::Failed(_))));
        assert_eq!(
            failures[0].session_id,
            SessionId(2),
            "identity is preserved"
        );
        assert_eq!(
            failures[0].cause,
            SessionFailureCause::GenerationUnavailable
        );

        // `Finished` repeats, and re-deriving the message never adds a second
        // one: the outcome is created once (R35).
        let SearchPoll::Finished(outcome) = session.next() else {
            panic!("no terminal outcome");
        };
        assert!(SessionMessage::terminal(session.id(), &outcome).is_some());
        assert_eq!(
            drain_messages(&session).len(),
            1,
            "no message after Finished"
        );
    }

    /// D-0103: a successful, cancelled, or superseded session sends no control
    /// message; those outcomes are already visible to the caller.
    #[test]
    fn completed_cancelled_and_superseded_send_no_terminal_message() {
        for (label, finish) in [("completed", 0u8), ("cancelled", 1), ("superseded", 2)] {
            let registry = Arc::new(SessionRegistry::default());
            let state = SessionState::new(SessionId(20), Arc::clone(&registry));
            let session = SearchSession::new(Arc::clone(&state));
            assert!(
                state.push(update_for(SessionId(20), Emission::Instant, 0)),
                "{label}"
            );
            match finish {
                0 => state.worker_finished(true, None),
                1 => {
                    let _ = session.cancel();
                }
                _ => {
                    let _ = state.supersede(SessionId(21));
                }
            }
            let messages = drain_messages(&session);
            assert!(
                failures(&messages).is_empty(),
                "{label} sends no control message"
            );
            // Cancellation and supersession drain the hand-off; completion
            // delivers the updates it produced.
            let expected = usize::from(finish == 0);
            assert_eq!(messages.len(), expected, "{label}: only its updates");
        }
    }

    /// SPEC-0002-R36, D-0103: the control message is a category and a session
    /// id — never an error message, a component label, a path, or content — and
    /// an update's wire form is unchanged by the untagged union (R41).
    #[test]
    fn terminal_message_is_a_path_free_category() {
        let outcome = SessionOutcome::Failed {
            last_stage: Some(Emission::Hybrid),
            emissions: 2,
            error: SessionError::Store {
                component: StoreComponent::Database,
            },
        };
        let message = SessionMessage::terminal(SessionId(7), &outcome).expect("a failure");
        let value = serde_json::to_value(&message).unwrap();
        assert_eq!(value["session_id"], serde_json::json!(7));
        assert_eq!(value["cause"], serde_json::json!("store"));
        let object = value.as_object().expect("an object");
        let mut keys: Vec<&String> = object.keys().collect();
        keys.sort_unstable();
        assert_eq!(keys, ["cause", "session_id"], "no error text or component");

        let update = update_for(SessionId(7), Emission::Refined, 3);
        assert_eq!(
            serde_json::to_value(SessionMessage::Update(Box::new(update.clone()))).unwrap(),
            serde_json::to_value(&update).unwrap(),
            "an update keeps its exact wire form"
        );

        for (error, cause) in [
            (
                SessionError::GenerationUnavailable,
                SessionFailureCause::GenerationUnavailable,
            ),
            (
                SessionError::ShutdownTimeout,
                SessionFailureCause::ShutdownTimeout,
            ),
            (
                SessionError::Internal("stage panic"),
                SessionFailureCause::Internal,
            ),
            (
                SessionError::Ranking(seeky_search::RankingError::NonFiniteScore {
                    retriever: "test",
                }),
                SessionFailureCause::Ranking,
            ),
        ] {
            let outcome = SessionOutcome::Failed {
                last_stage: None,
                emissions: 0,
                error,
            };
            let message = SessionMessage::terminal(SessionId(7), &outcome).expect("a failure");
            assert_eq!(failures(std::slice::from_ref(&message))[0].cause, cause);
        }
    }

    /// One step of a randomized session lifecycle: the worker's emissions and
    /// terminal paths interleaved with the caller's polls, cancel, and
    /// supersession.
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Emit,
        Poll,
        Cancel,
        Supersede,
        Complete,
        Fail(u8),
        ShutdownCancel,
        ShutdownTimeout,
    }

    fn step_strategy() -> impl Strategy<Value = Step> {
        prop_oneof![
            5 => Just(Step::Emit),
            3 => Just(Step::Poll),
            2 => Just(Step::Cancel),
            1 => Just(Step::Supersede),
            1 => Just(Step::Complete),
            1 => (0u8..4).prop_map(Step::Fail),
            1 => Just(Step::ShutdownCancel),
            1 => Just(Step::ShutdownTimeout),
        ]
    }

    fn terminal_step_strategy() -> impl Strategy<Value = Step> {
        prop_oneof![
            Just(Step::Cancel),
            Just(Step::Supersede),
            Just(Step::Complete),
            Just(Step::ShutdownCancel),
        ]
    }

    fn cause(index: u8) -> SessionError {
        match index {
            0 => SessionError::Store {
                component: StoreComponent::Database,
            },
            1 => SessionError::GenerationUnavailable,
            2 => SessionError::ShutdownTimeout,
            _ => SessionError::Internal("stage panic"),
        }
    }

    /// One executed op sequence.
    struct Run {
        delivered: Vec<SearchUpdate>,
        pushes: u32,
        outcome: Arc<SessionOutcome>,
    }

    const SESSION: SessionId = SessionId(4_242);
    const SUPERSEDER: SessionId = SessionId(4_243);
    const EMISSION_ORDER: [Emission; 4] = [
        Emission::Instant,
        Emission::Hybrid,
        Emission::Refined,
        Emission::Reranked,
    ];

    fn proptest_config() -> ProptestConfig {
        ProptestConfig {
            cases: 96,
            // A fixed seed: the same op sequences on every run (AGENTS §6).
            rng_seed: RngSeed::Fixed(0x5e_3a_7c_11_02_9d_44_b8),
            ..ProptestConfig::default()
        }
    }

    /// Take one message for the consumer; `Some` is the terminal outcome.
    fn poll_once(
        session: &SearchSession,
        delivered: &mut Vec<SearchUpdate>,
        pending: &mut usize,
    ) -> Option<Arc<SessionOutcome>> {
        match session.next_timeout(Duration::ZERO) {
            SearchPoll::Update(update) => {
                *pending = pending.saturating_sub(1);
                delivered.push(*update);
                None
            }
            SearchPoll::Timeout => None,
            SearchPoll::Finished(outcome) => Some(outcome),
        }
    }

    /// Execute one randomized lifecycle on a fresh session.
    fn run(steps: &[Step]) -> (SearchSession, Run) {
        let registry = Arc::new(SessionRegistry::default());
        let state = SessionState::new(SESSION, Arc::clone(&registry));
        registry.admit(SESSION, true, &state).expect("admitted");
        let session = SearchSession::new(Arc::clone(&state));
        let mut delivered = Vec::new();
        let mut pushes = 0u32;
        let mut pending = 0usize;
        let mut stage = 0usize;
        for step in steps {
            match step {
                Step::Emit => {
                    if pending == HANDOFF_CAPACITY {
                        assert!(
                            poll_once(&session, &mut delivered, &mut pending).is_none(),
                            "a full hand-off still yields its queue"
                        );
                    }
                    let update = update_for(SESSION, EMISSION_ORDER[stage.min(3)], pushes);
                    if state.push(update) {
                        pushes += 1;
                        pending += 1;
                        stage += 1;
                    }
                }
                Step::Poll => {
                    let _ = poll_once(&session, &mut delivered, &mut pending);
                }
                Step::Cancel => {
                    let _ = session.cancel();
                    pending = 0;
                }
                Step::Supersede => {
                    let _ = state.supersede(SUPERSEDER);
                    pending = 0;
                }
                Step::Complete => state.worker_finished(true, None),
                Step::Fail(index) => state.worker_finished(false, Some(cause(*index))),
                Step::ShutdownCancel => {
                    state.begin_shutdown();
                    state.worker_cancelled();
                    pending = 0;
                }
                Step::ShutdownTimeout => {
                    state.begin_shutdown();
                    state.shutdown_timed_out();
                    pending = 0;
                }
            }
        }
        // A pass that has no terminal yet ends normally, as its worker would.
        let outcome = loop {
            match session.next_timeout(Duration::ZERO) {
                SearchPoll::Update(update) => {
                    pending = pending.saturating_sub(1);
                    delivered.push(*update);
                }
                SearchPoll::Finished(outcome) => break outcome,
                SearchPoll::Timeout => state.worker_finished(true, None),
            }
        };
        assert_eq!(pending, 0, "every queued update is delivered or discarded");
        assert_eq!(
            registry.visible(),
            0,
            "a terminal session releases its slot"
        );
        assert_eq!(registry.active_interactive(), None);
        (
            session,
            Run {
                delivered,
                pushes,
                outcome,
            },
        )
    }

    /// The invariants every lifecycle interleaving must preserve.
    fn assert_lifecycle(session: &SearchSession, run: &Run) {
        // Exactly one terminal outcome, created once and repeated afterwards.
        let SearchPoll::Finished(again) = session.next_timeout(Duration::ZERO) else {
            panic!("no terminal outcome");
        };
        assert!(
            Arc::ptr_eq(&run.outcome, &again),
            "the terminal outcome is created once"
        );
        assert!(
            matches!(
                session.next_timeout(Duration::ZERO),
                SearchPoll::Finished(_)
            ),
            "no update after the terminal outcome"
        );

        // At most one control message, only for a failure, and always last.
        let mut messages: Vec<SessionMessage> = run
            .delivered
            .iter()
            .cloned()
            .map(|update| SessionMessage::Update(Box::new(update)))
            .collect();
        if let Some(message) = SessionMessage::terminal(session.id(), &run.outcome) {
            messages.push(message);
        }
        let failures = failures(&messages);
        assert_eq!(
            failures.len(),
            usize::from(matches!(*run.outcome, SessionOutcome::Failed { .. })),
            "one control message, and only for a failure"
        );
        if let Some(failure) = failures.first() {
            assert!(
                matches!(messages.last(), Some(SessionMessage::Failed(_))),
                "the control message follows every update"
            );
            assert_eq!(failure.session_id, session.id(), "identity is preserved");
        }

        // Identity: one session, gap-free sequences, non-decreasing stages.
        for (index, update) in run.delivered.iter().enumerate() {
            assert_eq!(update.session_id, session.id(), "identity is preserved");
            assert_eq!(
                update.sequence, index as u32,
                "sequence is a gap-free prefix"
            );
            if index > 0 {
                assert!(
                    run.delivered[index - 1].stage <= update.stage,
                    "emissions never regress"
                );
            }
        }

        // Accounting: the outcome counts every successful push exactly once.
        let reported = match &*run.outcome {
            SessionOutcome::Completed { emissions, .. }
            | SessionOutcome::Cancelled { emissions, .. }
            | SessionOutcome::Superseded { emissions, .. }
            | SessionOutcome::Failed { emissions, .. } => *emissions,
        };
        assert_eq!(
            reported, run.pushes,
            "every successful push is counted once"
        );
        assert!(
            run.delivered.len() as u32 <= run.pushes,
            "a terminal outcome never invents an update"
        );
    }

    proptest! {
        #![proptest_config(proptest_config())]

        /// SPEC-0002-R28, R35, D-0103: every interleaving of emissions, polls,
        /// cancellation, supersession, completion, shutdown, and failure ends
        /// with exactly one terminal outcome and at most one control message.
        #[test]
        fn lifecycle_interleavings_keep_one_terminal_outcome(
            steps in prop::collection::vec(step_strategy(), 0..24),
        ) {
            let (session, run) = run(&steps);
            assert_lifecycle(&session, &run);
        }

        /// SPEC-0002-R35, D-0103: a failure that arrives after a terminal
        /// success or cancel changes nothing and adds no control message.
        #[test]
        fn failure_after_a_terminal_outcome_adds_no_message(
            prefix in prop::collection::vec(terminal_step_strategy(), 1..6),
            failure in 0u8..4,
        ) {
            let mut steps = prefix;
            steps.push(Step::Fail(failure));
            let (session, run) = run(&steps);
            prop_assert!(
                !matches!(*run.outcome, SessionOutcome::Failed { .. }),
                "a terminal outcome is never replaced: {:?}",
                run.outcome
            );
            prop_assert!(
                SessionMessage::terminal(session.id(), &run.outcome).is_none(),
                "no control message after a success or cancel"
            );
            assert_lifecycle(&session, &run);
        }
    }

    #[test]
    fn cancel_after_completed_preserves_queued_final_update() {
        let registry = Arc::new(SessionRegistry::default());
        let state = SessionState::new(SessionId(1), Arc::clone(&registry));
        registry
            .admit(SessionId(1), true, &state)
            .expect("admitted");
        let session = SearchSession::new(Arc::clone(&state));
        assert!(state.push(update_for(SessionId(1), Emission::Refined, 0)));
        state.worker_finished(true, None);
        // Cancel races after worker_finished but before the consumer polled the
        // final queued update: cancel must return false AND preserve the queue.
        assert!(!session.cancel());
        match session.next() {
            SearchPoll::Update(update) => assert_eq!(update.stage, Emission::Refined),
            other => panic!("expected queued final update, got {other:?}"),
        }
        match session.next() {
            SearchPoll::Finished(outcome) => {
                assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
            }
            other => panic!("expected Completed, got {other:?}"),
        }
    }
}
