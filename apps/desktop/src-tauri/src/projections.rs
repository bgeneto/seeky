//! The six shell projections of the v2 transport addendum (SPEC-0014 §4.8.1,
//! WP-7.4, WP-7.6, WP-7.7).
//!
//! Each command body is one engine call plus argument mapping and a typed error
//! translation: the shell keeps no indexing, ranking, filtering, coverage,
//! provider-selection, or path logic (ADR-0015, SPEC-0002-R46). The values that
//! cross the IPC boundary are the engine's own, unchanged; a thin shell DTO
//! exists only where an engine value is not `Serialize` (`get_index_status`
//! returns the union §4.8.1 declares, `config_snapshot` carries the engine's
//! canonical document and its digest).
//!
//! `reveal_document` is the one shell-owned member: it resolves a document id
//! through `Engine::document_path`, rejects an unknown or stale id before any OS
//! call, and reveals; it never opens, for any extension (R52, ADR-0024 decision
//! 4).
//!
//! The `provider-diagnostics` channel is a `ProviderEventSink` that emits one
//! versioned envelope per provider event (§4.8.2); it is additive to the frozen
//! v1 `index-progress`/`index-health` sink and duplicates neither.

use crate::{ensure_document_exists, openable_path, resolve_document_path};
use seeky_engine::{
    Engine, EngineConfigSnapshot, GovernorMode, GovernorStatus, IndexStatus,
    PROVIDER_DIAGNOSTICS_SCHEMA_VERSION, ProviderDiagnostics, ProviderEvent, ProviderEventSink,
    ReindexScope, RootCoverage,
};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, Emitter, State};

/// A malformed argument of a projected command.
///
/// The message never echoes the input: the webview renders a localized message
/// and never shows engine or user text (v1 R8).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ArgumentError {
    /// `set_index_mode` received a name outside the three modes of SPEC-0007-R1.
    UnknownIndexMode,
    /// `reindex` received an empty scope: neither `all` nor a root id.
    EmptyReindexScope,
}

impl std::fmt::Display for ArgumentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownIndexMode => write!(formatter, "unknown index mode"),
            Self::EmptyReindexScope => write!(formatter, "reindex scope is empty"),
        }
    }
}

impl std::error::Error for ArgumentError {}

/// The `get_index_status` payload: exactly the two published values of
/// SPEC-0014 §4.8.1, with no new engine type and no capability or provider field
/// (those have their own single source).
#[derive(Clone, Debug, Serialize)]
pub(crate) struct IndexStatusView {
    /// The cheap status snapshot (SPEC-0007 §4.4).
    pub status: IndexStatus,
    /// Per-root semantic coverage of the active generation (SPEC-0013-R19).
    pub coverage: Vec<RootCoverage>,
}

/// The `config_snapshot` payload.
///
/// `EngineConfigSnapshot` is not `Serialize`, so the shell carries its canonical
/// document verbatim plus the digest the engine computed. The shell never
/// derives a hash or a field of its own (SPEC-0014 §4.8.2), and the document's
/// own `schema_version` is not restated here.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ConfigSnapshotView {
    /// The engine's canonical schema-2 document, unchanged.
    pub document: serde_json::Value,
    /// Lowercase SHA-256 of the document's canonical bytes (engine-computed).
    pub sha256: String,
}

impl ConfigSnapshotView {
    /// The view of one engine snapshot; a pure framing step.
    fn new(snapshot: &EngineConfigSnapshot) -> Result<Self, String> {
        let document = serde_json::from_str(&snapshot.canonical_json())
            .map_err(|error| format!("config snapshot is not JSON: {error}"))?;
        Ok(Self {
            document,
            sha256: snapshot.sha256(),
        })
    }
}

/// Map a `set_index_mode` argument onto the engine's governor mode (R35).
///
/// The three names are the engine's own `GovernorMode::as_str` labels, matched
/// against `GovernorMode::ALL`, so the shell owns no second mode vocabulary.
pub(crate) fn parse_index_mode(mode: &str) -> Result<GovernorMode, ArgumentError> {
    GovernorMode::ALL
        .into_iter()
        .find(|candidate| candidate.as_str() == mode)
        .ok_or(ArgumentError::UnknownIndexMode)
}

/// Map a `reindex` argument onto the engine's scope (addendum).
///
/// `all` is the whole index; every other non-empty string is a root id, and the
/// engine is the one that rejects an id it does not know (`InvalidScope`).
pub(crate) fn parse_reindex_scope(scope: &str) -> Result<ReindexScope, ArgumentError> {
    if scope.trim().is_empty() {
        return Err(ArgumentError::EmptyReindexScope);
    }
    if scope == "all" {
        Ok(ReindexScope::All)
    } else {
        Ok(ReindexScope::Root(scope.to_string()))
    }
}

/// `get_index_status`: one status read plus one coverage read (SPEC-0014-R35).
fn index_status_view(engine: &Engine) -> Result<IndexStatusView, String> {
    let coverage = engine
        .semantic_coverage()
        .map_err(|error| error.to_string())?;
    Ok(IndexStatusView {
        status: engine.index_control().status(),
        coverage,
    })
}

/// `reindex`: enqueue the scope, then report the status the queue shows.
///
/// `IndexControl::reindex` returns a `JobHandle` with no cross-IPC identity and
/// no non-blocking read, so the command cannot hand the webview a job handle;
/// it answers with the status the enqueue left behind, and progress keeps coming
/// through `get_index_status`/`index-event` (SPEC-0007 §4.4). The call walks the
/// scope's roots, so it runs off the caller's thread.
fn reindex_blocking(engine: &Engine, scope: &str) -> Result<IndexStatus, String> {
    let scope = parse_reindex_scope(scope).map_err(|error| error.to_string())?;
    let control = engine.index_control();
    let _handle = control.reindex(scope).map_err(|error| error.to_string())?;
    Ok(control.status())
}

/// The one OS file action `reveal_document` may take (SPEC-0014 §4.15, R52).
///
/// There is deliberately no `open` here: the reveal path has no way to open a
/// source file, and a test can assert that a reveal of an allowlisted type still
/// only reveals.
pub(crate) trait FileActions {
    /// Show the item in the platform's file manager.
    fn reveal(&self, path: &Path) -> Result<(), String>;
}

/// The real action, through the opener plugin's Rust API.
pub(crate) struct OpenerActions;

impl FileActions for OpenerActions {
    fn reveal(&self, path: &Path) -> Result<(), String> {
        tauri_plugin_opener::reveal_item_in_dir(path).map_err(|error| error.to_string())
    }
}

/// Resolve one document id and reveal it; never open (R52).
///
/// An unknown id, an id with no indexed path, and a path that no longer exists
/// are all rejected before any OS call (§4.15).
fn reveal_document_with(
    actions: &impl FileActions,
    engine: &Engine,
    id: &str,
) -> Result<(), String> {
    let path = engine
        .document_path(&id.to_owned())
        .map_err(|error| error.to_string())?;
    let path = resolve_document_path(path)?;
    ensure_document_exists(&path)?;
    actions.reveal(&openable_path(&path))
}

/// The versioned envelope of one provider event (§4.8.2).
///
/// The channel's payload is `ProviderDiagnostics`, so one event rides as a
/// one-event envelope carrying the engine's schema version; the shell never
/// invents a version.
#[must_use]
pub(crate) fn diagnostics_envelope(event: &ProviderEvent) -> ProviderDiagnostics {
    ProviderDiagnostics {
        schema_version: PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
        events: vec![event.clone()],
    }
}

/// The `provider-diagnostics` sink: one envelope per provider event.
pub(crate) struct ProviderDiagnosticsSink<F> {
    emit: F,
}

impl<F> ProviderEventSink for ProviderDiagnosticsSink<F>
where
    F: Fn(ProviderDiagnostics) + Send + Sync,
{
    fn on_provider_event(&self, event: &ProviderEvent) {
        (self.emit)(diagnostics_envelope(event));
    }
}

/// The shell's sink, bound to one app handle.
pub(crate) fn tauri_provider_sink(
    app: AppHandle,
) -> ProviderDiagnosticsSink<impl Fn(ProviderDiagnostics) + Send + Sync> {
    ProviderDiagnosticsSink {
        emit: move |diagnostics| {
            let _ = app.emit("provider-diagnostics", &diagnostics);
        },
    }
}

/// SPEC-0014-R35: the indexing surface's status, lane counts, and coverage.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_index_status(state: State<'_, Engine>) -> Result<IndexStatusView, String> {
    index_status_view(state.inner())
}

/// SPEC-0014-R35: Pause, Resume, and Full speed; the engine's reply is returned.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn set_index_mode(
    state: State<'_, Engine>,
    mode: String,
) -> Result<GovernorStatus, String> {
    let mode = parse_index_mode(&mode).map_err(|error| error.to_string())?;
    state
        .index_control()
        .set_mode(mode)
        .map_err(|error| error.to_string())
}

/// The addendum's `reindex`: `all`, or one root id.
#[tauri::command]
pub(crate) async fn reindex(
    state: State<'_, Engine>,
    scope: String,
) -> Result<IndexStatus, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || reindex_blocking(&engine, &scope))
        .await
        .map_err(|error| format!("reindex task failed: {error}"))?
}

/// SPEC-0014-R42: the schema-2 configuration snapshot, read only on demand.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn config_snapshot(state: State<'_, Engine>) -> Result<ConfigSnapshotView, String> {
    let snapshot = state.config_snapshot().map_err(|error| error.to_string())?;
    ConfigSnapshotView::new(&snapshot)
}

/// SPEC-0014-R43: the initial provider diagnostics read; the channel follows.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_provider_diagnostics(state: State<'_, Engine>) -> ProviderDiagnostics {
    state.provider_diagnostics()
}

/// SPEC-0014-R52: the preview's secondary action; reveals, never opens.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn reveal_document(state: State<'_, Engine>, id: String) -> Result<(), String> {
    reveal_document_with(&OpenerActions, state.inner(), &id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::{
        EngineConfig, EngineEvents, IndexHealth, IndexProgress, ProviderId, ProviderRefusal,
        SearchRequest,
    };
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const NEEDLE: &str =
        "The needle appears in this shell projection document so lexical retrieval finds it. ";

    /// A per-test directory under the process temp directory.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("seeky-projection-{tag}-{}", std::process::id()));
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
        let engine = open_lexical(scratch, "data");
        let corpus = scratch.join("corpus");
        std::fs::create_dir_all(&corpus).expect("corpus dir");
        std::fs::write(corpus.join("note.txt"), NEEDLE).expect("corpus file");
        engine.index_path(&corpus).expect("index corpus");
        engine
    }

    /// A lexical-only engine with no root at all.
    fn open_lexical(scratch: &Scratch, tag: &str) -> Engine {
        Engine::open_lexical(
            EngineConfig {
                data_dir: scratch.join(tag),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("lexical engine")
    }

    /// SPEC-0014-R35: the three names the UI sends are the engine's own labels,
    /// and every engine mode round-trips through them.
    #[test]
    fn index_mode_names_map_to_governor_modes() {
        assert_eq!(parse_index_mode("default"), Ok(GovernorMode::Default));
        assert_eq!(parse_index_mode("full_speed"), Ok(GovernorMode::FullSpeed));
        assert_eq!(parse_index_mode("paused"), Ok(GovernorMode::Paused));
        assert_eq!(GovernorMode::ALL.len(), 3);
        for mode in GovernorMode::ALL {
            assert_eq!(parse_index_mode(mode.as_str()), Ok(mode));
        }
    }

    /// SPEC-0014-R35: anything else is a typed error whose message never echoes
    /// the argument.
    #[test]
    fn unknown_index_mode_is_typed_and_never_echoed() {
        for name in ["", "Default", "full speed", "fullspeed", "turbo", "0"] {
            let error = parse_index_mode(name).expect_err("not a mode name");
            assert_eq!(error, ArgumentError::UnknownIndexMode);
            assert_eq!(error.to_string(), "unknown index mode");
            if !name.is_empty() {
                assert!(
                    !error.to_string().contains(name),
                    "the input is never echoed"
                );
            }
        }
    }

    /// Addendum: `all` is the whole index and any other id is one root; an
    /// empty scope never reaches the engine.
    #[test]
    fn reindex_scope_names_map_to_all_or_one_root() {
        assert_eq!(parse_reindex_scope("all"), Ok(ReindexScope::All));
        assert_eq!(
            parse_reindex_scope("root-7"),
            Ok(ReindexScope::Root("root-7".to_string()))
        );
        assert_eq!(
            parse_reindex_scope("0a1b2c"),
            Ok(ReindexScope::Root("0a1b2c".to_string()))
        );
        for empty in ["", "   ", "\t"] {
            let error = parse_reindex_scope(empty).expect_err("no scope");
            assert_eq!(error, ArgumentError::EmptyReindexScope);
            assert_eq!(error.to_string(), "reindex scope is empty");
        }
    }

    /// SPEC-0014-R35: Pause/Resume/Full speed reach the governor and the reply
    /// the command returns is the engine's own `GovernorStatus`.
    #[test]
    fn set_index_mode_returns_the_engine_reply() {
        let scratch = Scratch::new("set-mode");
        let engine = engine_with_corpus(&scratch);
        for (name, expected) in [
            ("paused", GovernorMode::Paused),
            ("full_speed", GovernorMode::FullSpeed),
            ("default", GovernorMode::Default),
        ] {
            let mode = parse_index_mode(name).expect("known mode");
            let status = engine
                .index_control()
                .set_mode(mode)
                .expect("the engine accepts it");
            assert_eq!(status.mode, expected);
            // Full speed ends by itself once both backlogs drain (SPEC-0007),
            // which a one-file corpus can do between the two calls.
            let current = engine.index_control().mode();
            let drained =
                expected == GovernorMode::FullSpeed && current.mode == GovernorMode::Default;
            assert!(
                current.mode == expected || drained,
                "read back {:?} ({:?}) after setting {expected:?}",
                current.mode,
                current.reason
            );
        }
        engine.shutdown().expect("shutdown");
    }

    /// Addendum: a reindex reaches the engine, and an unknown root or an empty
    /// index is the engine's typed refusal, not a shell success.
    #[test]
    fn reindex_enqueues_and_reports_the_status() {
        let scratch = Scratch::new("reindex");
        // A fresh engine knows no root, so `all` is the engine's `InvalidScope`.
        let bare = open_lexical(&scratch, "data-bare");
        let error = reindex_blocking(&bare, "all").expect_err("no root is known yet");
        assert!(!error.is_empty());
        bare.shutdown().expect("shutdown");

        let engine = engine_with_corpus(&scratch);
        let root = engine
            .list_roots()
            .expect("roots")
            .into_iter()
            .next()
            .expect("the corpus root");

        let status = reindex_blocking(&engine, "all").expect("reindex all");
        assert_eq!(status.lanes.len(), 3, "every lane reports");

        let status = reindex_blocking(&engine, &root.id).expect("reindex one root");
        assert_eq!(status.lanes.len(), 3);

        let error = reindex_blocking(&engine, "not-a-root").expect_err("unknown root id");
        assert!(!error.is_empty());
        let error = reindex_blocking(&engine, " ").expect_err("empty scope");
        assert_eq!(error, "reindex scope is empty");
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0014-R35, §4.8.1: the payload is exactly the status plus the
    /// coverage, and neither repeats a capability or provider field.
    #[test]
    fn index_status_view_carries_status_and_coverage() {
        let scratch = Scratch::new("status");
        let engine = engine_with_corpus(&scratch);
        let corpus = scratch.join("corpus");
        let root = engine.add_root(&corpus).expect("add root");

        let view = index_status_view(&engine).expect("status view");
        assert_eq!(view.status.lanes.len(), 3);
        assert_eq!(view.coverage.len(), 1);
        assert_eq!(view.coverage[0].root_id, root.id);

        let json = serde_json::to_value(&view).expect("serializes");
        let object = json.as_object().expect("an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["coverage", "status"]);
        assert!(json["status"]["governor"]["mode"].is_string());
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0014-R42, §4.8.2: the snapshot is the engine's schema-2 document and
    /// digest, with no path and no shell-derived field.
    #[test]
    fn config_snapshot_is_schema_2_and_path_free() {
        let scratch = Scratch::new("snapshot");
        let engine = engine_with_corpus(&scratch);
        let snapshot = engine.config_snapshot().expect("snapshot");
        let view = ConfigSnapshotView::new(&snapshot).expect("view");

        assert_eq!(view.document["schema_version"], 2);
        assert_eq!(view.sha256, snapshot.sha256());
        assert_eq!(view.sha256.len(), 64);
        assert!(
            view.sha256
                .chars()
                .all(|character| character.is_ascii_hexdigit() && !character.is_ascii_uppercase())
        );
        assert!(view.document["ranking"].is_object());
        assert!(view.document["search"].is_object());
        let rendered = serde_json::to_string(&view).expect("serializes");
        assert!(!rendered.contains(&scratch.0.display().to_string()));
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0014-R43, §4.8.2: one provider event rides as a one-event envelope
    /// carrying the engine's schema version, identifiers only.
    #[test]
    fn provider_diagnostics_event_is_the_engine_envelope() {
        let event = ProviderEvent::ProviderRefused {
            provider: ProviderId::cpu(),
            reason: ProviderRefusal::NotFasterThanCpu,
        };
        let envelope = diagnostics_envelope(&event);
        assert_eq!(envelope.schema_version, PROVIDER_DIAGNOSTICS_SCHEMA_VERSION);
        assert_eq!(envelope.events, vec![event]);
        // Identifiers only: the envelope repeats no document, path, or content
        // field (SPEC-0012 §4.3, SPEC-0002-R25).
        let json = serde_json::to_value(&envelope).expect("serializes");
        let mut keys: Vec<&str> = json
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["events", "schema_version"]);
        assert!(json["events"][0].get("path").is_none());
        assert!(json["events"][0].get("document").is_none());
    }

    /// SPEC-0014-R43: the installed sink sees one envelope per provider event,
    /// and the command's initial read sees the same stream.
    #[test]
    fn provider_sink_forwards_one_envelope_per_event() {
        let scratch = Scratch::new("provider-sink");
        let engine = engine_with_corpus(&scratch);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let seen = Arc::clone(&seen);
            ProviderDiagnosticsSink {
                emit: move |diagnostics: ProviderDiagnostics| {
                    seen.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(diagnostics);
                },
            }
        };
        engine.set_provider_event_sink(Arc::new(sink));

        let refused = ProviderEvent::ProviderRefused {
            provider: ProviderId::cpu(),
            reason: ProviderRefusal::NotFasterThanCpu,
        };
        let compiled = ProviderEvent::CompiledCacheMiss {
            provider: ProviderId::cpu(),
            variant_id: "variant-1".to_string(),
        };
        engine.emit_provider_event_for_test(&refused);
        engine.emit_provider_event_for_test(&compiled);

        let seen = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(seen.len(), 2, "one emission per provider event");
        assert!(seen.iter().all(|envelope| {
            envelope.schema_version == PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
                && envelope.events.len() == 1
        }));
        assert_eq!(seen[0].events, vec![refused]);
        assert_eq!(seen[1].events, vec![compiled]);

        let diagnostics = engine.provider_diagnostics();
        assert_eq!(
            diagnostics.schema_version,
            PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
        );
        assert_eq!(diagnostics.events.len(), 2);
        engine.shutdown().expect("shutdown");
    }

    #[derive(Default)]
    struct RecordingActions {
        revealed: RefCell<Vec<PathBuf>>,
    }

    impl FileActions for RecordingActions {
        fn reveal(&self, path: &Path) -> Result<(), String> {
            self.revealed.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }

    fn only_document_id(engine: &Engine) -> String {
        let response = engine
            .search(&SearchRequest {
                query: "needle".to_string(),
                limit: None,
            })
            .expect("search");
        let hit = response.hits.first().expect("one hit");
        hit.doc_id.clone()
    }

    /// SPEC-0014-R52: a document that is in the open allowlist, and every other
    /// one, is revealed — the reveal path has no open and no allowlist.
    #[test]
    fn reveal_document_reveals_an_allowlisted_file_without_opening_it() {
        let scratch = Scratch::new("reveal");
        let engine = engine_with_corpus(&scratch);
        let actions = RecordingActions::default();
        let id = only_document_id(&engine);

        reveal_document_with(&actions, &engine, &id).expect("reveal");
        let revealed = actions.revealed.borrow();
        assert_eq!(revealed.len(), 1);
        assert!(revealed[0].ends_with("note.txt"));
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0014-R52, §4.15: an unknown id is rejected before any OS call.
    #[test]
    fn reveal_document_rejects_an_unknown_id_before_any_os_call() {
        let scratch = Scratch::new("reveal-unknown");
        let engine = engine_with_corpus(&scratch);
        let actions = RecordingActions::default();

        assert!(reveal_document_with(&actions, &engine, "no-such-document").is_err());
        assert!(actions.revealed.borrow().is_empty());
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0014-R52, §4.15: a stale indexed path is rejected before any OS call.
    #[test]
    fn reveal_document_rejects_a_stale_path_before_any_os_call() {
        let scratch = Scratch::new("reveal-stale");
        let engine = engine_with_corpus(&scratch);
        let actions = RecordingActions::default();
        let id = only_document_id(&engine);

        std::fs::remove_file(scratch.join("corpus").join("note.txt")).expect("remove the file");
        assert!(reveal_document_with(&actions, &engine, &id).is_err());
        assert!(actions.revealed.borrow().is_empty());
        engine.shutdown().expect("shutdown");
    }
}
