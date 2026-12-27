//! Progressive-search shell surface (SPEC-0002 §10.4.5, v2 / WP-4.3 R46).
//!
//! Three command bodies live here. `start_search` validates, admits, and
//! registers one engine session and then runs the **one declared §4.4 v2
//! transport exception**: a blocking forwarder that moves every
//! [`SessionMessage`] in order onto the Tauri channel and stops on `Finished`.
//! `cancel_search` cancels the session its id names through the shell registry,
//! and `get_capabilities` is one `Engine::capabilities` call.
//!
//! The channel carries an update unchanged and, when a session fails after
//! admission, the engine's one typed terminal control message (D-0103), so the
//! desktop can leave its last list rendered and offer a retry (SPEC-0014-R27).
//!
//! The shell keeps no search, ranking, filtering, or snippet logic (ADR-0015,
//! SPEC-0002-R46): the forwarder compares session ids and hands the payload to
//! a sink. The sink is generic so the whole path is testable without Tauri; the
//! command wraps `Channel::send`.

use seeky_engine::{
    Emission, Engine, EngineError, FolderFilter, MetadataFilter, SearchMode, SearchOptions,
    SearchPoll, SearchRequest, SearchSession, SearchSessionOptions, SessionId, SessionMessage,
    SessionOutcome, Supersession,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Poll bound of one forwarder step, so cancellation and a closed webview are
/// noticed without a blocking wait (SPEC-0002 §10.5.3).
const FORWARD_POLL: Duration = Duration::from_millis(50);

/// What `cancel_search` did (SPEC-0002-R46, R32).
///
/// Cancelling is idempotent: a second call for a session that is still
/// registered reports [`AlreadyFinished`](Self::AlreadyFinished) instead of
/// failing, so a racing UI click is harmless.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CancelOutcome {
    /// The session transitioned to cancelled now.
    Cancelled,
    /// The session was already terminal; nothing changed.
    AlreadyFinished,
}

/// Typed failure of one v2 search command (SPEC-0002 §10.4.5).
#[derive(Debug)]
pub(crate) enum SessionCommandError {
    /// The id is not a session this shell started, or the forwarder already
    /// retired the entry after the session's terminal outcome.
    UnknownSession(SessionId),
    /// The engine refused or failed the call, including `SearchBusy`.
    Engine(EngineError),
    /// The forwarder thread could not start.
    Forwarder(std::io::Error),
}

impl std::fmt::Display for SessionCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSession(id) => write!(formatter, "search session {} is not active", id.0),
            Self::Engine(error) => write!(formatter, "{error}"),
            Self::Forwarder(error) => write!(formatter, "search forwarder failed: {error}"),
        }
    }
}

impl std::error::Error for SessionCommandError {}

impl From<EngineError> for SessionCommandError {
    fn from(error: EngineError) -> Self {
        Self::Engine(error)
    }
}

/// The optional metadata filter argument of `start_search` (SPEC-0002 §9.4.3).
///
/// `MetadataFilter` is a `Serialize`-only engine value, so the command maps the
/// argument instead of deserializing it; nothing here filters anything.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SearchFilters {
    extensions: Vec<String>,
    modified_after_ns: Option<i64>,
    modified_before_ns: Option<i64>,
    folder: Option<SearchFolder>,
    min_bytes: Option<u64>,
    max_bytes: Option<u64>,
}

/// The folder predicate of [`SearchFilters`], root-relative (§5.8).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchFolder {
    root_id: String,
    relative_prefix: String,
}

impl SearchFilters {
    /// The engine value of this argument; a pure mapping.
    pub(crate) fn into_filter(self) -> MetadataFilter {
        MetadataFilter {
            extensions: self.extensions,
            modified_after_ns: self.modified_after_ns,
            modified_before_ns: self.modified_before_ns,
            folder: self.folder.map(|folder| FolderFilter {
                root_id: folder.root_id,
                relative_prefix: folder.relative_prefix,
            }),
            min_bytes: self.min_bytes,
            max_bytes: self.max_bytes,
        }
    }
}

/// The desktop's session options (SPEC-0002 §10.4.5).
///
/// Interactive mode with the engine's supersession, telemetry off, and no
/// `stop_after`: the engine, not the shell, supersedes the previous query
/// (R33) and validates the request before it does (R27).
#[cfg(test)]
pub(crate) fn session_options(filters: Option<MetadataFilter>) -> SearchSessionOptions {
    session_options_with_stop_after(filters, None)
}

/// Parses an optional wire stage name for `stop_after` (SPEC-0002-R28).
/// Unknown values are ignored (`None`) so a newer client never breaks search.
pub(crate) fn parse_stop_after(stage: Option<&str>) -> Option<Emission> {
    match stage {
        Some("instant") => Some(Emission::Instant),
        Some("hybrid") => Some(Emission::Hybrid),
        Some("refined") => Some(Emission::Refined),
        Some("reranked") => Some(Emission::Reranked),
        _ => None,
    }
}

/// Interactive desktop session options with an optional stage ceiling
/// (`stop_after`, SPEC-0002-R28) for two-tier adaptive live search.
pub(crate) fn session_options_with_stop_after(
    filters: Option<MetadataFilter>,
    stop_after: Option<Emission>,
) -> SearchSessionOptions {
    SearchSessionOptions {
        search: SearchOptions {
            mode: SearchMode::Interactive,
            filters,
            telemetry: false,
        },
        supersession: Supersession::CancelActiveInteractive,
        stop_after,
    }
}

/// The sessions this shell can cancel (SPEC-0002-R46).
///
/// At most one interactive session is active per engine (R33), so the registry
/// records the active id: the forwarder forwards only an update of that id and
/// discards a racing update of a session a newer query already superseded
/// (§10.5.4). An entry is removed when its forwarder sees `Finished`; until
/// then `cancel_search` can reach the live session.
#[derive(Debug, Default)]
pub(crate) struct SessionRegistry {
    state: Mutex<RegistryState>,
}

#[derive(Debug, Default)]
struct RegistryState {
    sessions: HashMap<SessionId, Arc<SearchSession>>,
    active: Option<SessionId>,
    highest_admitted: u64,
}

impl SessionRegistry {
    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Make `session` the active one; the engine already superseded the
    /// previous interactive session inside `start_search` (R27, R33).
    ///
    /// Monotonic `highest_admitted` prevents an out-of-order `admit` from an
    /// older session ID clobbering a newer active session or resurrecting
    /// `active` after the newer session already retired.
    fn admit(&self, session: &Arc<SearchSession>) {
        let id = session.id();
        let mut state = self.lock();
        state.sessions.insert(id, Arc::clone(session));
        if id.0 > state.highest_admitted {
            state.highest_admitted = id.0;
            state.active = Some(id);
        }
    }

    /// Whether updates of `id` are still the ones the UI waits for (R46).
    fn is_active(&self, id: SessionId) -> bool {
        self.lock().active == Some(id)
    }

    /// Forget a session once its forwarder saw the terminal outcome.
    fn retire(&self, id: SessionId) {
        let mut state = self.lock();
        state.sessions.remove(&id);
        if state.active == Some(id) {
            state.active = None;
        }
    }

    /// Cancel one session by id (SPEC-0002-R46, R32).
    ///
    /// Idempotent while the session is registered. An id the registry does not
    /// hold — never started here, or already retired after `Finished` — is a
    /// typed [`SessionCommandError::UnknownSession`], never a silent success:
    /// after its terminal outcome the session no longer exists to cancel.
    pub(crate) fn cancel(&self, id: SessionId) -> Result<CancelOutcome, SessionCommandError> {
        let session = {
            let state = self.lock();
            let Some(session) = state.sessions.get(&id) else {
                return Err(SessionCommandError::UnknownSession(id));
            };
            Arc::clone(session)
        };
        // `cancel` is non-blocking and idempotent (R32); it publishes
        // `Finished(Cancelled)` itself, so the forwarder follows within one poll.
        Ok(if session.cancel() {
            CancelOutcome::Cancelled
        } else {
            CancelOutcome::AlreadyFinished
        })
    }

    /// Number of registered sessions; the forwarder retires every one.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().sessions.len()
    }

    /// Whether no session is registered, which is where every one ends.
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.lock().sessions.is_empty()
    }
}

/// Validate, admit, and register one session (SPEC-0002 §10.4.5, R27).
///
/// Returns as soon as the engine admitted the session; validation and
/// supersession are the engine's (`Engine::start_search`) and happen before
/// this function registers the new active id.
pub(crate) fn begin(
    engine: &Engine,
    registry: &SessionRegistry,
    request: &SearchRequest,
    options: &SearchSessionOptions,
) -> Result<Arc<SearchSession>, SessionCommandError> {
    let session = Arc::new(engine.start_search(request, options)?);
    registry.admit(&session);
    Ok(session)
}

/// The §4.4 v2 transport exception: move every message to `sink`, then stop.
///
/// It only compares session ids (R46) and never inspects a hit, a score, a
/// stage list, a filter report, a snippet, or a failure category. The one
/// terminal control message of a failed session is the engine's typed value
/// (`SessionMessage::terminal`, D-0103); the forwarder sends it unchanged so a
/// post-admission failure is observable instead of looking like a stall.
///
/// Returns the terminal outcome, so a test can assert which outcome ended the
/// stream.
fn forward(
    registry: &SessionRegistry,
    session: &SearchSession,
    mut sink: impl FnMut(SessionMessage) -> bool,
) -> Arc<SessionOutcome> {
    let id = session.id();
    loop {
        match session.next_timeout(FORWARD_POLL) {
            SearchPoll::Update(update) => {
                // A newer query already superseded this session: the racing
                // update is discarded, never forwarded (§10.5.4, R46).
                if update.session_id != id || !registry.is_active(update.session_id) {
                    continue;
                }
                if !sink(SessionMessage::Update(update)) {
                    // The receiver is gone (the webview was replaced or
                    // closed). Cancelling releases the worker and its
                    // admission slot instead of leaving it blocked on the
                    // bounded hand-off; the next poll is the terminal outcome.
                    session.cancel();
                }
            }
            SearchPoll::Timeout => {}
            SearchPoll::Finished(outcome) => {
                // Only the active session reports a terminal failure: a
                // superseded session's control message belongs to a query the
                // UI already closed.
                if registry.is_active(id)
                    && let Some(message) = SessionMessage::terminal(id, &outcome)
                {
                    let _ = sink(message);
                }
                registry.retire(id);
                return outcome;
            }
        }
    }
}

/// Spawn the one blocking forwarder of a session (SPEC-0002 §10.4.5).
///
/// The closure owns an [`Arc<SearchSession>`] until `Finished`, so retiring the
/// registry entry never drops the last handle and never cancels a session the
/// UI still expects to finish.
pub(crate) fn spawn_forwarder(
    registry: Arc<SessionRegistry>,
    session: Arc<SearchSession>,
    sink: impl FnMut(SessionMessage) -> bool + Send + 'static,
) -> Result<(), SessionCommandError> {
    // Clones used only when the thread cannot start: the command has already
    // returned no id, so nothing could ever poll or cancel that session, and a
    // forgotten worker would hold an admission slot until shutdown.
    let orphan = Arc::clone(&session);
    let orphan_registry = Arc::clone(&registry);
    let name = format!("seeky-forward-{}", session.id().0);
    std::thread::Builder::new()
        .name(name)
        .spawn(move || {
            let _ = forward(&registry, &session, sink);
        })
        .map(|_detached| ())
        .map_err(|error| {
            let _ = orphan.cancel();
            orphan_registry.retire(orphan.id());
            SessionCommandError::Forwarder(error)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::{
        EngineConfig, EngineEvents, IndexHealth, IndexProgress, SearchUpdate, SessionError,
    };
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::Instant;

    const NEEDLE: &str =
        "The needle appears in this shell test document so lexical retrieval finds it. ";

    /// A generous bound for a hardware-free session.
    const DEADLINE: Duration = Duration::from_secs(20);

    /// A per-test directory under the process temp directory.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("seeky-shell-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).expect("scratch dir");
            Self(directory)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct NoopEvents;

    impl EngineEvents for NoopEvents {
        fn index_progress(&self, _progress: &IndexProgress) {}

        fn index_health(&self, _health: &IndexHealth) {}
    }

    /// A lexical-only engine over a one-document corpus: no ONNX assets, no
    /// network, a per-test temporary directory.
    fn engine_with_corpus(scratch: &Scratch) -> Engine {
        let corpus = scratch.join("corpus");
        std::fs::create_dir_all(&corpus).expect("corpus dir");
        std::fs::write(corpus.join("a.txt"), NEEDLE).expect("corpus file");
        let engine = Engine::open_lexical(
            EngineConfig {
                data_dir: scratch.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("lexical engine");
        engine.index_path(Path::new(&corpus)).expect("index corpus");
        engine
    }

    fn request(query: &str) -> SearchRequest {
        SearchRequest {
            query: query.to_string(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        }
    }

    /// Independent sessions, for the scenarios where the engine must not
    /// supersede the previous one.
    fn independent_options() -> SearchSessionOptions {
        SearchSessionOptions {
            supersession: Supersession::None,
            ..session_options(None)
        }
    }

    /// Run the forwarder to `Finished`, collecting every message it sent.
    fn forward_collect_messages(
        registry: &SessionRegistry,
        session: &SearchSession,
    ) -> (Vec<SessionMessage>, Arc<SessionOutcome>) {
        let collected = Rc::new(RefCell::new(Vec::new()));
        let sink = {
            let collected = Rc::clone(&collected);
            move |message: SessionMessage| {
                collected.borrow_mut().push(message);
                true
            }
        };
        let outcome = forward(registry, session, sink);
        let messages = Rc::try_unwrap(collected)
            .expect("the sink is dropped")
            .into_inner();
        (messages, outcome)
    }

    /// The updates of a stream; every existing scenario is non-failing, so a
    /// terminal control message here would be a defect.
    fn forward_collect(
        registry: &SessionRegistry,
        session: &SearchSession,
    ) -> (Vec<SearchUpdate>, Arc<SessionOutcome>) {
        let (messages, outcome) = forward_collect_messages(registry, session);
        let mut updates = Vec::new();
        for message in messages {
            match message {
                SessionMessage::Update(update) => updates.push(*update),
                SessionMessage::Failed(failure) => {
                    panic!("unexpected terminal failure message: {failure:?}")
                }
            }
        }
        (updates, outcome)
    }

    /// The emission names of a stream, in order. `Emission` is not re-exported
    /// by `seeky-engine`, so the shell's tests name it by its debug label.
    fn stages(updates: &[SearchUpdate]) -> Vec<String> {
        updates
            .iter()
            .map(|update| format!("{:?}", update.stage))
            .collect()
    }

    /// SPEC-0002-R46: every update reaches the sink once, in emission order,
    /// and the forwarder stops on `Finished`.
    #[test]
    fn forwarder_sends_every_update_in_order() {
        let scratch = Scratch::new("forward-order");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let (updates, outcome) = forward_collect(&registry, &session);

        assert_eq!(
            stages(&updates),
            ["Instant", "Hybrid", "Refined"],
            "the lexical path emits Instant, Hybrid, Refined"
        );
        let sequences: Vec<u32> = updates.iter().map(|update| update.sequence).collect();
        let mut sorted = sequences.clone();
        sorted.sort_unstable();
        assert_eq!(sequences, sorted, "sequence is strictly increasing");
        assert_eq!(sequences.first(), Some(&0));
        let finals: Vec<usize> = updates
            .iter()
            .enumerate()
            .filter(|(_, update)| update.is_final)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(finals, vec![updates.len() - 1], "is_final marks the last");
        for update in &updates {
            assert_eq!(update.session_id, session.id(), "one session per channel");
        }
        assert!(
            matches!(*outcome, SessionOutcome::Completed { .. }),
            "{outcome:?}"
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46: `Finished` ends the stream — the handle only repeats its
    /// terminal outcome afterwards.
    #[test]
    fn forwarder_stops_on_finished() {
        let scratch = Scratch::new("forward-stop");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let (updates, outcome) = forward_collect(&registry, &session);

        let SearchPoll::Finished(again) = session.next() else {
            panic!("no update follows the terminal outcome");
        };
        assert!(Arc::ptr_eq(&outcome, &again), "the outcome is created once");
        assert_eq!(updates.len(), 3);
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R35, D-0103: a successful forwarder sends no control message;
    /// the stream ends on the update with `is_final`.
    #[test]
    fn successful_forwarder_sends_no_terminal_message() {
        let scratch = Scratch::new("forward-success");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let (messages, outcome) = forward_collect_messages(&registry, &session);

        assert!(
            matches!(*outcome, SessionOutcome::Completed { .. }),
            "{outcome:?}"
        );
        assert!(
            messages
                .iter()
                .all(|message| matches!(message, SessionMessage::Update(_))),
            "a completed session sends no control message"
        );
        let last = messages.last().expect("the stream is not empty");
        assert!(
            matches!(last, SessionMessage::Update(update) if update.is_final),
            "is_final already closes the stream"
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R32, D-0103: cancellation is the caller's own terminal, so the
    /// forwarder sends no control message for it.
    #[test]
    fn cancelled_forwarder_sends_no_terminal_message() {
        let scratch = Scratch::new("forward-cancel-message");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let id = session.id();
        registry.cancel(id).expect("cancel");
        let (messages, outcome) = forward_collect_messages(&registry, &session);

        assert!(
            matches!(*outcome, SessionOutcome::Cancelled { .. }),
            "{outcome:?}"
        );
        assert!(messages.is_empty(), "cancellation drains the stream");
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R35, D-0103: a post-admission failure maps to exactly one
    /// typed control message that carries the session id and a category, never
    /// the error text a store or ranking failure can hold (SPEC-0014-R27).
    #[test]
    fn failed_outcome_maps_to_one_terminal_message() {
        let id = SessionId(9);
        let failed = SessionOutcome::Failed {
            last_stage: None,
            emissions: 0,
            error: SessionError::Internal("stage panic"),
        };
        let message = SessionMessage::terminal(id, &failed).expect("a failure ends the channel");
        match message {
            SessionMessage::Failed(failure) => {
                assert_eq!(failure.session_id, id, "identity is preserved");
                assert_eq!(
                    failure.cause,
                    seeky_engine::SessionFailureCause::Internal,
                    "the category is typed, not the error text"
                );
            }
            SessionMessage::Update(_) => panic!("a failure is not an update"),
        }
    }

    /// SPEC-0002-R46, R32: cancelling through the registry cancels once,
    /// delivers `Cancelled` once, and a second cancel is a no-op.
    #[test]
    fn cancel_search_cancels_once_and_is_idempotent() {
        let scratch = Scratch::new("cancel-once");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let id = session.id();

        assert_eq!(
            registry.cancel(id).expect("the first cancel transitions"),
            CancelOutcome::Cancelled,
            "the first cancel transitions the session"
        );
        assert_eq!(
            registry.cancel(id).expect("the second cancel is a no-op"),
            CancelOutcome::AlreadyFinished,
            "the second cancel is a no-op"
        );

        let (updates, outcome) = forward_collect(&registry, &session);
        assert!(updates.is_empty(), "cancellation drains the queue");
        assert!(
            matches!(*outcome, SessionOutcome::Cancelled { .. }),
            "{outcome:?}"
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46, R33: a second interactive start supersedes the first; the
    /// superseded session forwards nothing and the new one forwards in order.
    #[test]
    fn new_query_supersedes_the_previous_session() {
        let scratch = Scratch::new("supersede");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let first = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("first");
        let second = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("second");
        let second_id = second.id();
        assert_ne!(first.id(), second.id());

        let (stale, first_outcome) = forward_collect(&registry, &first);
        assert!(stale.is_empty(), "a superseded session forwards nothing");
        assert!(
            matches!(*first_outcome, SessionOutcome::Superseded { by, .. } if by == second_id),
            "{first_outcome:?}"
        );

        let (updates, outcome) = forward_collect(&registry, &second);
        assert_eq!(stages(&updates), ["Instant", "Hybrid", "Refined"]);
        assert!(
            matches!(*outcome, SessionOutcome::Completed { .. }),
            "{outcome:?}"
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46: an update whose session id is not the active one is
    /// discarded even while that session is still running.
    #[test]
    fn stale_session_updates_are_discarded() {
        let scratch = Scratch::new("stale-discard");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let stale = begin(
            &engine,
            &registry,
            &request("needle"),
            &independent_options(),
        )
        .expect("stale");
        let active = begin(
            &engine,
            &registry,
            &request("needle"),
            &independent_options(),
        )
        .expect("active");

        let (stale_updates, stale_outcome) = forward_collect(&registry, &stale);
        assert!(
            stale_updates.is_empty(),
            "each of the stale session's updates is discarded"
        );
        assert!(
            matches!(*stale_outcome, SessionOutcome::Completed { .. }),
            "the session still runs and completes: {stale_outcome:?}"
        );

        let (active_updates, _) = forward_collect(&registry, &active);
        assert_eq!(
            stages(&active_updates),
            ["Instant", "Hybrid", "Refined"],
            "the active session's updates are forwarded"
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46: a sink that reports the receiver is gone cancels the
    /// session instead of leaving its worker blocked on the hand-off.
    #[test]
    fn closed_sink_cancels_the_session() {
        let scratch = Scratch::new("closed-sink");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        // On a busy machine the worker can hand over its last stage before the
        // forwarder has asked the sink. Then nothing is left to cancel.
        let cancelled = (0..100).any(|_| {
            let session = begin(
                &engine,
                &registry,
                &request("needle"),
                &session_options(None),
            )
            .expect("start");
            let outcome = forward(&registry, &session, |_update| false);
            assert_eq!(registry.len(), 0, "the forwarder retired the entry");
            match *outcome {
                SessionOutcome::Cancelled { .. } => true,
                SessionOutcome::Completed { .. } => false,
                _ => panic!("{outcome:?}"),
            }
        });
        assert!(cancelled, "no session was cancelled");
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46: the registry forgets a session after `Finished`, and an
    /// id it never tracked is a typed error, never a silent success.
    #[test]
    fn registry_is_cleared_after_finished_and_unknown_ids_are_typed() {
        let scratch = Scratch::new("registry-cleanup");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let id = session.id();
        assert_eq!(registry.len(), 1);
        let _ = forward_collect(&registry, &session);
        assert_eq!(registry.len(), 0, "a finished session is retired");

        let error = registry.cancel(id).expect_err("a retired id is unknown");
        assert!(
            matches!(error, SessionCommandError::UnknownSession(retired) if retired == id),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!("search session {} is not active", id.0)
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46: an id the shell never started is the same typed error.
    #[test]
    fn unknown_session_is_a_typed_error() {
        let registry = SessionRegistry::default();
        let error = registry
            .cancel(SessionId(7_000_000))
            .expect_err("unknown id");
        assert!(matches!(
            error,
            SessionCommandError::UnknownSession(SessionId(7_000_000))
        ));
        assert_eq!(error.to_string(), "search session 7000000 is not active");
    }

    /// SPEC-0002-R46, R34: a refused admission keeps the engine's typed
    /// `SearchBusy` and starts no session.
    #[test]
    fn search_busy_maps_to_a_typed_command_error() {
        let scratch = Scratch::new("busy");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let mut visible = Vec::new();
        for _ in 0..4 {
            visible.push(
                begin(
                    &engine,
                    &registry,
                    &request("needle"),
                    &independent_options(),
                )
                .expect("four visible sessions"),
            );
        }
        let error = begin(
            &engine,
            &registry,
            &request("needle"),
            &independent_options(),
        )
        .expect_err("the fifth visible session is busy");
        assert!(
            matches!(error, SessionCommandError::Engine(EngineError::SearchBusy)),
            "{error:?}"
        );
        assert_eq!(error.to_string(), "search busy");
        assert_eq!(registry.len(), 4, "the refused start registers nothing");
        drop(visible);
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002-R46: the spawned forwarder delivers the session and retires
    /// its registry entry on its own thread.
    #[test]
    fn spawned_forwarder_delivers_and_retires() {
        let scratch = Scratch::new("spawned");
        let engine = engine_with_corpus(&scratch);
        let registry = Arc::new(SessionRegistry::default());
        let session = begin(
            &engine,
            &registry,
            &request("needle"),
            &session_options(None),
        )
        .expect("start");
        let collected = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let collected = Arc::clone(&collected);
            move |message: SessionMessage| {
                collected
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(message);
                true
            }
        };
        spawn_forwarder(Arc::clone(&registry), Arc::clone(&session), sink).expect("spawn");

        let deadline = Instant::now() + DEADLINE;
        while !registry.is_empty() {
            assert!(Instant::now() < deadline, "the forwarder did not retire");
            std::thread::yield_now();
        }
        let messages = collected
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let updates: Vec<SearchUpdate> = messages
            .iter()
            .filter_map(|message| match message {
                SessionMessage::Update(update) => Some((**update).clone()),
                SessionMessage::Failed(_) => None,
            })
            .collect();
        assert_eq!(stages(&updates), ["Instant", "Hybrid", "Refined"]);
        assert_eq!(
            messages.len(),
            updates.len(),
            "no control message on success"
        );
        drop(messages);
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0002 §10.4.5: the desktop's options are interactive with
    /// supersession on, telemetry off, no `stop_after`, and the filter argument
    /// mapped one to one into the engine value.
    #[test]
    fn interactive_options_carry_filters_and_supersession() {
        let filters = SearchFilters {
            extensions: vec!["pdf".to_string()],
            modified_after_ns: Some(10),
            modified_before_ns: Some(20),
            folder: Some(SearchFolder {
                root_id: "root-1".to_string(),
                relative_prefix: "docs/".to_string(),
            }),
            min_bytes: Some(1),
            max_bytes: Some(9),
        };
        let options = session_options(Some(filters.into_filter()));
        assert_eq!(options.search.mode, SearchMode::Interactive);
        assert!(!options.search.telemetry);
        assert_eq!(options.supersession, Supersession::CancelActiveInteractive);
        assert!(options.stop_after.is_none());
        let filter = options.search.filters.expect("the filter is carried");
        assert_eq!(filter.extensions, vec!["pdf".to_string()]);
        assert_eq!(filter.modified_after_ns, Some(10));
        assert_eq!(filter.modified_before_ns, Some(20));
        let folder = filter.folder.expect("the folder predicate is carried");
        assert_eq!(folder.root_id, "root-1");
        assert_eq!(folder.relative_prefix, "docs/");
        assert_eq!(filter.min_bytes, Some(1));
        assert_eq!(filter.max_bytes, Some(9));
    }

    /// SPEC-0002 §10.4.5: an absent filter stays absent.
    #[test]
    fn absent_filter_is_no_filter() {
        assert!(session_options(None).search.filters.is_none());
    }

    #[test]
    fn session_options_accepts_optional_stop_after() {
        assert_eq!(parse_stop_after(None), None);
        assert_eq!(parse_stop_after(Some("instant")), Some(Emission::Instant));
        assert_eq!(parse_stop_after(Some("hybrid")), Some(Emission::Hybrid));
        assert_eq!(parse_stop_after(Some("refined")), Some(Emission::Refined));
        assert_eq!(parse_stop_after(Some("reranked")), Some(Emission::Reranked));
        assert_eq!(parse_stop_after(Some("unknown")), None);

        let gated = session_options_with_stop_after(None, parse_stop_after(Some("refined")));
        assert_eq!(gated.stop_after, Some(Emission::Refined));
        assert_eq!(gated.supersession, Supersession::CancelActiveInteractive);
    }

    #[test]
    fn out_of_order_admit_cannot_clobber_newer_active_or_retired_session() {
        let scratch = Scratch::new("ooo-admit");
        let engine = engine_with_corpus(&scratch);
        let registry = SessionRegistry::default();
        let older = Arc::new(
            engine
                .start_search(&request("needle"), &session_options(None))
                .expect("older"),
        );
        let newer = Arc::new(
            engine
                .start_search(&request("needle"), &session_options(None))
                .expect("newer"),
        );
        assert!(newer.id().0 > older.id().0);

        // Newer reaches registry.admit first, then older arrives late.
        registry.admit(&newer);
        registry.admit(&older);
        assert!(registry.is_active(newer.id()));
        assert!(!registry.is_active(older.id()));

        // Even after newer retires, a late admit of older must not resurrect active.
        registry.retire(newer.id());
        registry.admit(&older);
        assert!(!registry.is_active(older.id()));

        registry.retire(older.id());
        engine.shutdown().expect("shutdown");
    }
}
