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
//! The `provider-diagnostics` channel is a `SequencedProviderEventSink` that
//! emits one versioned envelope per provider event (§4.8.2); it is additive to
//! the frozen v1 `index-progress`/`index-health` sink and duplicates neither.

use crate::{
    SettingsLane, ensure_document_exists, openable_path, resolve_document_path, run_blocking,
    run_settings_change,
};
use seeky_engine::{
    ASSET_MODEL, ASSET_RUNTIME, ASSET_WEBGPU, ComponentRoutingEntry, CpuStandIn, DependencyLicense,
    Engine, EngineConfigSnapshot, EngineError, ExclusionChange, ExclusionPreview, Exclusions,
    ExclusionsSaved, GovernorMode, GovernorStatus, GpuInfo, IndexStatus, OcrUpdate, OptionalPack,
    PROVIDER_DIAGNOSTICS_SCHEMA_VERSION, ProviderAvailability, ProviderDiagnostics, ProviderEvent,
    ProviderKind, ProviderPolicy, ProvisionCapabilities, ReindexScope, RootCoverage,
    SequencedProviderEventSink, ThirdPartyNotices,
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
    /// `set_provider_policy` received a name other than `auto`, `cpu`, or `webgpu`.
    UnknownProviderPolicy,
}

impl std::fmt::Display for ArgumentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownIndexMode => write!(formatter, "unknown index mode"),
            Self::EmptyReindexScope => write!(formatter, "reindex scope is empty"),
            Self::UnknownProviderPolicy => write!(formatter, "unknown provider policy"),
        }
    }
}

impl std::error::Error for ArgumentError {}

/// The `get_index_status` payload: exactly the published values of SPEC-0014
/// §4.8.1, with no new engine type and no capability or provider field (those
/// have their own single source).
#[derive(Clone, Debug, Serialize)]
pub(crate) struct IndexStatusView {
    /// The cheap status snapshot (SPEC-0007 §4.4).
    pub status: IndexStatus,
    /// Per-root semantic coverage of the active generation (SPEC-0013-R19).
    pub coverage: Vec<RootCoverage>,
    /// Why the CPU replaces the accelerator (SPEC-0012-R70, SPEC-0014-R130).
    pub cpu_stand_in: Option<CpuStandIn>,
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

/// The Folders view's "Add folder": register the folder, then start its first
/// scan (field bug F1, plan §16, D-0196).
///
/// `Engine::add_root` only registers and watches (SPEC-0002), and the watcher
/// reports later changes only, so the files already in the folder were never
/// indexed. The scan is the Reindex button's `reindex(Root)`: it walks the
/// folder and queues every file for the whole pipeline (keyword, semantic,
/// OCR). It runs on its own thread because the walk is proportional to the
/// folder, and the folder card must appear at once; progress arrives through
/// the indexing events like any other reindex. A scan that cannot start
/// leaves the folder registered, and Reindex still starts it.
pub(crate) fn add_folder(
    engine: &Engine,
    path: &Path,
) -> Result<seeky_engine::Root, seeky_engine::EngineError> {
    let root = engine.add_root(path)?;
    let worker = engine.clone();
    let scope = ReindexScope::Root(root.id.clone());
    // The returned handle is not needed: the scan's progress and end are
    // published through the index status and events. The command runs on the
    // UI thread, so a failed spawn never falls back to scanning inline; the
    // folder stays registered and Reindex starts the scan.
    let _ = std::thread::Builder::new()
        .name("seeky-first-scan".into())
        .spawn(move || {
            let _ = worker.index_control().reindex(scope);
        });
    Ok(root)
}

/// `get_index_status`: plain reads of the engine (SPEC-0014-R35).
fn index_status_view(engine: &Engine) -> Result<IndexStatusView, String> {
    let coverage = engine
        .semantic_coverage()
        .map_err(|error| error.to_string())?;
    Ok(IndexStatusView {
        status: engine.index_control().status(),
        coverage,
        cpu_stand_in: engine.cpu_stand_in(),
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

/// The one OS clipboard action `copy_document_file` may take.
pub(crate) trait FileClipboardActions {
    /// Copy a single resolved local file reference to the OS clipboard.
    fn copy_file(&self, path: &Path) -> Result<(), String>;
}

/// The real file-clipboard action, backed by `crate::file_clipboard`.
pub(crate) struct SystemFileClipboard;

impl FileClipboardActions for SystemFileClipboard {
    fn copy_file(&self, path: &Path) -> Result<(), String> {
        crate::file_clipboard::copy_file_to_clipboard(path)
    }
}

/// Resolve one document id and copy its file reference to the OS clipboard.
///
/// An unknown id, an id with no indexed path, and a path that no longer exists
/// are all rejected before any OS clipboard call.
fn copy_document_file_with(
    actions: &impl FileClipboardActions,
    engine: &Engine,
    id: &str,
) -> Result<(), String> {
    let path = engine
        .document_path(&id.to_owned())
        .map_err(|error| error.to_string())?;
    let path = resolve_document_path(path)?;
    ensure_document_exists(&path)?;
    actions.copy_file(&openable_path(&path))
}

/// The versioned envelope of one provider event (§4.8.2).
///
/// The channel's payload is `ProviderDiagnostics`, so one event rides as a
/// one-event envelope carrying the engine's schema version and the engine's
/// sequence number of that event as `first_seq` (SPEC-0012-R47); the shell
/// never invents a version or a number.
#[must_use]
pub(crate) fn diagnostics_envelope(seq: u64, event: &ProviderEvent) -> ProviderDiagnostics {
    ProviderDiagnostics {
        schema_version: PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
        first_seq: seq,
        events: vec![event.clone()],
    }
}

/// The `provider-diagnostics` sink: one envelope per provider event.
pub(crate) struct ProviderDiagnosticsSink<F> {
    emit: F,
}

impl<F> SequencedProviderEventSink for ProviderDiagnosticsSink<F>
where
    F: Fn(ProviderDiagnostics) + Send + Sync,
{
    fn on_provider_event(&self, seq: u64, event: &ProviderEvent) {
        (self.emit)(diagnostics_envelope(seq, event));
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

/// Tauri event name for live `IndexerEvent` push updates (SPEC-0014 §4.8.2).
pub(crate) const INDEX_EVENT: &str = "index-event";

/// Forward `IndexerEvent` values from `receiver` until the channel closes on
/// engine shutdown.
pub(crate) fn forward_index_events<F>(receiver: &seeky_engine::IndexerEventReceiver, mut emit: F)
where
    F: FnMut(&seeky_engine::IndexerEvent),
{
    while let Ok(event) = receiver.recv() {
        emit(&event);
    }
}

/// Spawn the background thread that forwards `IndexerEvent` values onto the
/// Tauri `"index-event"` channel (SPEC-0014 §4.8.2).
pub(crate) fn spawn_index_event_forwarder(engine: &Engine, app: AppHandle) {
    let receiver = engine.index_control().subscribe();
    let _ = std::thread::Builder::new()
        .name("seeky-index-events".into())
        .spawn(move || {
            forward_index_events(&receiver, |event| {
                let _ = app.emit(INDEX_EVENT, event);
                crate::tray::follow_index_event(&app, event);
            });
        });
}

/// SPEC-0014-R35: the indexing surface's status, lane counts, and coverage.
///
/// Runs off the UI thread, so that a slow disk never stalls `window.show()` or
/// UI responsiveness on Windows.
#[tauri::command]
pub(crate) async fn get_index_status(state: State<'_, Engine>) -> Result<IndexStatusView, String> {
    static FIRST_CALL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    let engine = state.inner().clone();
    let started = std::time::Instant::now();
    let result = tauri::async_runtime::spawn_blocking(move || index_status_view(&engine))
        .await
        .map_err(|error| format!("index status task failed: {error}"))?;
    if FIRST_CALL.swap(false, std::sync::atomic::Ordering::Relaxed) {
        tracing::info!(
            target: "seeky::startup",
            step = "ipc.first_get_index_status",
            elapsed_ms = started.elapsed().as_millis() as u64,
        );
    }
    result
}

/// SPEC-0014-R35: Pause, Resume, and Full speed; the engine's reply is returned.
#[tauri::command]
pub(crate) async fn set_index_mode(
    state: State<'_, Engine>,
    mode: String,
) -> Result<GovernorStatus, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::Mode, "set_index_mode", move || {
        let mode = parse_index_mode(&mode).map_err(|error| error.to_string())?;
        engine
            .index_control()
            .set_mode(mode)
            .map_err(|error| error.to_string())
    })
    .await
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
pub(crate) async fn config_snapshot(
    state: State<'_, Engine>,
) -> Result<ConfigSnapshotView, String> {
    let engine = state.inner().clone();
    crate::run_blocking("config_snapshot", move || {
        let snapshot = engine
            .config_snapshot()
            .map_err(|error| error.to_string())?;
        ConfigSnapshotView::new(&snapshot)
    })
    .await
}

/// `get_capabilities` with the optional-pack size and licence fields
/// (SPEC-0014-R46). The capability list itself is unchanged.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CapabilitiesProjection {
    /// The provisioner's capability value (SPEC-0013 §4.4).
    pub capabilities: ProvisionCapabilities,
    /// Optional packs the installed manifest names. Empty when it names none.
    pub packs: Vec<OptionalPack>,
    /// The update of a replaced OCR pack (SPEC-0014-R157): `"running"` or
    /// `"waiting"`. Absent reads as none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr_update: Option<&'static str>,
}

/// The capabilities projection. Reads only; it does not download.
pub(crate) fn capabilities_projection(engine: &Engine) -> CapabilitiesProjection {
    CapabilitiesProjection {
        capabilities: engine.capabilities(),
        packs: engine.optional_packs(),
        ocr_update: ocr_update_token(engine.ocr_update()),
    }
}

fn ocr_update_token(update: OcrUpdate) -> Option<&'static str> {
    match update {
        OcrUpdate::None => None,
        OcrUpdate::Running => Some("running"),
        OcrUpdate::Waiting => Some("waiting"),
    }
}

/// SPEC-0014-R157: start the update of a replaced OCR pack now. The reply comes
/// when the update has ended.
#[tauri::command]
pub(crate) async fn update_ocr_pack(state: State<'_, Engine>) -> Result<(), String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.update_ocr_pack())
        .await
        .map_err(|error| format!("update task failed: {error}"))?
        .map_err(|error| error.to_string())
}

/// Whether the webview has to read `get_capabilities` again: a capability
/// changed, or the update of the OCR pack began or ended (SPEC-0014-R157).
fn changes_the_projection(event: &seeky_provision::ProvisionEvent) -> bool {
    use seeky_provision::ProvisionEvent;
    matches!(
        event,
        ProvisionEvent::CapabilityChanged { .. }
            | ProvisionEvent::OperationStarted
            | ProvisionEvent::OperationEnded
    )
}

/// `get_provider_diagnostics` plus the provider list (SPEC-0014-R43, SPEC-0012 §4.2).
///
/// `providers` carries state, driver version, and library bytes. No path.
/// The `provider-diagnostics` channel stays a one-event envelope; this view is
/// the command's initial read.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ProviderDiagnosticsView {
    /// The engine's diagnostics schema version.
    pub schema_version: u16,
    /// The engine's sequence number of `events[0]` (SPEC-0012-R47), so the
    /// desktop drops overlap with the channel by number (SPEC-0014-R98).
    pub first_seq: u64,
    /// Retained provider events, oldest first.
    pub events: Vec<ProviderEvent>,
    /// Providers this process can offer.
    pub providers: Vec<ProviderAvailability>,
    /// Physical GPUs detected in-process, ordered by preference (SPEC-0012-R61).
    pub gpus: Vec<GpuInfo>,
    /// Complete per-role component routing snapshot (SPEC-0012-R62).
    pub routing: Vec<ComponentRoutingEntry>,
    /// The share of the indexing work on efficient cores since the default mode
    /// began (SPEC-0007-R78). Left out when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efficient_core_share_percent: Option<u8>,
    /// Whether a measurement for this machine's current runtime tuple already
    /// exists for an installed component role (ADR-0073 decisions 7 and 9,
    /// SPEC-0014-R105).
    ///
    /// Additive: a bundle that ignores the key keeps working, and the first-run
    /// tour reads it to leave the `calibrate` step out. No path, model
    /// identifier, or device string is exposed.
    pub measured_for_current_fingerprint: bool,
}

/// The diagnostics command payload.
#[must_use]
pub(crate) fn provider_diagnostics_view(engine: &Engine) -> ProviderDiagnosticsView {
    let diagnostics = engine.provider_diagnostics();
    let hardware = engine.hardware_for_diagnostics();
    ProviderDiagnosticsView {
        schema_version: diagnostics.schema_version,
        first_seq: diagnostics.first_seq,
        events: diagnostics.events,
        providers: engine.provider_availability(),
        gpus: hardware.gpus,
        routing: engine.component_routing(),
        efficient_core_share_percent: engine.index_control().efficient_core_share_percent(),
        measured_for_current_fingerprint: engine.measured_for_current_fingerprint(),
    }
}

/// `set_provider_policy` accepts `auto`, `cpu`, and `webgpu` only (SPEC-0012-R8, R12).
///
/// Other provider names stay on the engine's internal parser. This command
/// does not register a WebGPU execution provider.
pub(crate) fn parse_provider_policy(value: &str) -> Result<ProviderPolicy, ArgumentError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(ProviderPolicy::Auto),
        "cpu" => Ok(ProviderPolicy::Explicit(ProviderKind::Cpu)),
        "webgpu" => Ok(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        _ => Err(ArgumentError::UnknownProviderPolicy),
    }
}

/// The policy name the shell returns. Path-free.
#[must_use]
pub(crate) fn policy_name(policy: ProviderPolicy) -> &'static str {
    match policy {
        ProviderPolicy::Auto => "auto",
        ProviderPolicy::Explicit(ProviderKind::Cpu) => "cpu",
        ProviderPolicy::Explicit(ProviderKind::WebGpu) => "webgpu",
        ProviderPolicy::Explicit(_) => "explicit",
    }
}

/// The `set_provider_policy` reply.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ProviderPolicyView {
    /// `auto`, `cpu`, or `webgpu`.
    pub policy: String,
}

/// SPEC-0014-R43: the initial provider diagnostics read; the channel follows.
///
/// The first read probes the hardware and can wait for a model that is
/// loading, so it never runs on the UI thread.
#[tauri::command]
pub(crate) async fn get_provider_diagnostics(
    state: State<'_, Engine>,
) -> Result<ProviderDiagnosticsView, String> {
    let engine = state.inner().clone();
    crate::run_blocking("get_provider_diagnostics", move || {
        Ok(provider_diagnostics_view(&engine))
    })
    .await
}

/// SPEC-0014-R45: the notices document, forwarded unchanged.
#[tauri::command]
pub(crate) async fn get_notices(state: State<'_, Engine>) -> Result<ThirdPartyNotices, String> {
    let engine = state.inner().clone();
    crate::run_blocking("get_notices", move || {
        // Compiled-in dependency licences are supplied by the caller of
        // `Engine::notices`. The shell has no second catalogue, so it forwards
        // an empty slice and the engine covers installed assets.
        engine
            .notices(&[] as &[DependencyLicense])
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0014-R63: the engine's `index.code_indexing` value. Off by default.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_code_indexing(state: State<'_, Engine>) -> bool {
    state.code_indexing()
}

/// SPEC-0014-R63, SPEC-0008-R6: persist the setting and enqueue or remove.
#[tauri::command]
pub(crate) async fn set_code_indexing(
    state: State<'_, Engine>,
    enabled: bool,
) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::FileClasses, "set_code_indexing", move || {
        engine
            .set_code_indexing(enabled)
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0014-R128, R129 (ADR-0101): the excluded subfolders and patterns.
#[tauri::command]
pub(crate) async fn get_exclusions(state: State<'_, Engine>) -> Result<Exclusions, String> {
    let engine = state.inner().clone();
    run_blocking("get_exclusions", move || {
        engine.exclusions().map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0007-R70: what a change would take out of the index. Saves nothing.
#[tauri::command]
pub(crate) async fn preview_exclusions(
    state: State<'_, Engine>,
    change: ExclusionChange,
) -> Result<ExclusionPreview, String> {
    let engine = state.inner().clone();
    run_blocking("preview_exclusions", move || {
        engine
            .preview_exclusions(&change)
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0007-R70: save a change. The index follows in the background.
#[tauri::command]
pub(crate) async fn set_exclusions(
    state: State<'_, Engine>,
    change: ExclusionChange,
) -> Result<ExclusionsSaved, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::FileClasses, "set_exclusions", move || {
        engine
            .set_exclusions(&change)
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0014-R99 (ADR-0078): the engine's `index.image_ocr` value. Off by default.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_image_ocr(state: State<'_, Engine>) -> bool {
    state.image_ocr()
}

/// SPEC-0014-R99, SPEC-0008-R33 (ADR-0078): persist `index.image_ocr` and enqueue or remove.
#[tauri::command]
pub(crate) async fn set_image_ocr(state: State<'_, Engine>, enabled: bool) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::FileClasses, "set_image_ocr", move || {
        engine
            .set_image_ocr(enabled)
            .map_err(|error| error.to_string())
    })
    .await
}

/// WP-4.8 / U5 (D-0177): the engine's `search.reranking_enabled` value. Off by default.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_reranking_enabled(state: State<'_, Engine>) -> bool {
    state.reranking_enabled()
}

/// WP-4.8 / U5 (D-0177): persist the opt-in progressive reranking toggle (10x1).
#[tauri::command]
pub(crate) async fn set_reranking_enabled(
    state: State<'_, Engine>,
    enabled: bool,
) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::Models, "set_reranking_enabled", move || {
        engine
            .set_reranking_enabled(enabled)
            .map_err(|error| error.to_string())
    })
    .await
}

/// WP-3.8 slice 4 (ADR-0049): read the `ocr.enabled` toggle (on by default).
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_ocr_enabled(state: State<'_, Engine>) -> bool {
    state.ocr_enabled()
}

/// WP-3.8 slice 4 (ADR-0049): persist the `ocr.enabled` toggle.
#[tauri::command]
pub(crate) async fn set_ocr_enabled(
    state: State<'_, Engine>,
    enabled: bool,
) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::Models, "set_ocr_enabled", move || {
        engine
            .set_ocr_enabled(enabled)
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0012-R12, SPEC-0014-R67: `auto`, `cpu`, or `webgpu` for new sessions.
#[tauri::command]
pub(crate) async fn set_provider_policy(
    state: State<'_, Engine>,
    policy: String,
) -> Result<ProviderPolicyView, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::Models, "set_provider_policy", move || {
        let parsed = parse_provider_policy(&policy).map_err(|error| error.to_string())?;
        engine
            .set_provider_policy(parsed)
            .map_err(|error| error.to_string())?;
        Ok(ProviderPolicyView {
            policy: policy_name(parsed).to_owned(),
        })
    })
    .await
}

/// SPEC-0014-R69, SPEC-0012-R10: persist dismissal of the WebGPU pack offer.
#[tauri::command]
pub(crate) async fn dismiss_webgpu_pack_offer(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(
        SettingsLane::Preferences,
        "dismiss_webgpu_pack_offer",
        move || {
            engine
                .dismiss_webgpu_pack_offer()
                .map_err(|error| error.to_string())?;
            Ok(engine.webgpu_offer_dismissed())
        },
    )
    .await
}

/// SPEC-0012-R10: clear the dismissal so the offer may be raised again.
#[tauri::command]
pub(crate) async fn reset_webgpu_pack_offer(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(
        SettingsLane::Preferences,
        "reset_webgpu_pack_offer",
        move || {
            engine
                .reset_webgpu_pack_offer()
                .map_err(|error| error.to_string())?;
            Ok(engine.webgpu_offer_dismissed())
        },
    )
    .await
}

/// Named WebGPU devices and the saved preference for the next launch.
#[tauri::command]
pub(crate) async fn get_gpu_device_preferences(
    state: State<'_, Engine>,
) -> Result<seeky_engine::GpuDevicePreferences, String> {
    let engine = state.inner().clone();
    run_settings_change(
        SettingsLane::GpuDevice,
        "get_gpu_device_preferences",
        move || {
            engine
                .gpu_device_preferences()
                .map_err(|error| error.to_string())
        },
    )
    .await
}

#[tauri::command]
pub(crate) async fn set_gpu_device_preference(
    state: State<'_, Engine>,
    token: Option<String>,
) -> Result<(), String> {
    let engine = state.inner().clone();
    run_settings_change(
        SettingsLane::GpuDevice,
        "set_gpu_device_preference",
        move || {
            engine
                .set_gpu_device_preference(token.as_deref())
                .map_err(|error| error.to_string())
        },
    )
    .await
}

/// SPEC-0012-R9, SPEC-0014-R83: read the background-indexing GPU switch.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
pub(crate) fn get_use_gpu_for_background_indexing(state: State<'_, Engine>) -> bool {
    state.use_gpu_for_background_indexing()
}

/// SPEC-0012-R9, SPEC-0014-R68, R83: persist the background-indexing GPU switch.
#[tauri::command]
pub(crate) async fn set_use_gpu_for_background_indexing(
    state: State<'_, Engine>,
    enabled: bool,
) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_settings_change(
        SettingsLane::Models,
        "set_use_gpu_for_background_indexing",
        move || {
            engine
                .set_use_gpu_for_background_indexing(enabled)
                .map_err(|error| error.to_string())
        },
    )
    .await
}

/// Event name for byte-level provisioning progress (SPEC-0014 §4.16, R81).
pub(crate) const PROVISIONING_PROGRESS_EVENT: &str = "provisioning-progress";
/// Event name emitted when provisioning changes a capability state (SPEC-0013-R18).
pub(crate) const CAPABILITIES_CHANGED_EVENT: &str = "capabilities-changed";

/// Path-free progress payload forwarded on `provisioning-progress` (SPEC-0014-R81).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct ProvisionProgressView {
    /// Manifest asset identifier. Never a filesystem path.
    pub asset_id: String,
    /// The phase of the operation or asset.
    pub stage: &'static str,
    /// Bytes received so far during `"downloading"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received: Option<u64>,
    /// Total declared bytes during `"downloading"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// Which user action produced this progress.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<&'static str>,
    /// Typed failure token, with no free-form error text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<&'static str>,
}

impl ProvisionProgressView {
    /// Translate one provisioner event into the shell progress payload, if it
    /// carries user-visible progress (SPEC-0014-R81).
    pub(crate) fn from_event(event: &seeky_provision::ProvisionEvent) -> Option<Self> {
        use seeky_provision::ProvisionEvent;
        match event {
            ProvisionEvent::DownloadPlanned { bytes } => Some(Self {
                asset_id: String::new(),
                stage: "planned",
                received: None,
                total: Some(*bytes),
                operation: None,
                error: None,
            }),
            ProvisionEvent::AssetDownloadStarted { id, bytes } => Some(Self {
                asset_id: id.to_string(),
                stage: "downloading",
                received: Some(0),
                total: Some(*bytes),
                operation: None,
                error: None,
            }),
            ProvisionEvent::AssetDownloadProgress {
                id,
                received,
                total,
            } => Some(Self {
                asset_id: id.to_string(),
                stage: "downloading",
                received: Some(*received),
                total: Some(*total),
                operation: None,
                error: None,
            }),
            ProvisionEvent::AssetVerified { id, .. } => Some(Self {
                asset_id: id.to_string(),
                stage: "verifying",
                received: None,
                total: None,
                operation: None,
                error: None,
            }),
            ProvisionEvent::AssetInstalled { id, .. } => Some(Self {
                asset_id: id.to_string(),
                stage: "installed",
                received: None,
                total: None,
                operation: None,
                error: None,
            }),
            ProvisionEvent::ProvisionFailed { id, error } => Some(Self {
                asset_id: id.as_ref().map_or_else(String::new, ToString::to_string),
                stage: "failed",
                received: None,
                total: None,
                operation: None,
                error: Some(error.as_str()),
            }),
            _ => None,
        }
    }
}

/// Provisioning sink that forwards byte-level progress and capability
/// transitions to the Tauri webview (SPEC-0013-R18, SPEC-0014-R81).
pub(crate) struct TauriProvisionSink {
    app: AppHandle,
}

pub(crate) fn tauri_provision_sink(app: AppHandle) -> TauriProvisionSink {
    TauriProvisionSink { app }
}

impl seeky_provision::ProvisionEventSink for TauriProvisionSink {
    fn send(&self, event: seeky_provision::ProvisionEvent) {
        self.emit(&event, None);
    }

    fn send_for(
        &self,
        operation: seeky_provision::ProvisionOperation,
        event: seeky_provision::ProvisionEvent,
    ) {
        self.emit(&event, Some(operation.as_str()));
    }
}

impl TauriProvisionSink {
    fn emit(&self, event: &seeky_provision::ProvisionEvent, operation: Option<&'static str>) {
        if let Some(mut view) = ProvisionProgressView::from_event(event) {
            view.operation = operation;
            let _ = self.app.emit(PROVISIONING_PROGRESS_EVENT, view);
        }
        if changes_the_projection(event) {
            let _ = self.app.emit(CAPABILITIES_CHANGED_EVENT, ());
        }
    }
}

/// SPEC-0013-R39–R41, SPEC-0014-R80–R81: install the opt-in WebGPU pack.
#[tauri::command]
pub(crate) async fn install_webgpu_pack(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.install_webgpu_pack())
        .await
        .map_err(|error| format!("install task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(true)
}

/// SPEC-0013-R41, SPEC-0014-R81: remove the installed WebGPU pack.
#[tauri::command]
pub(crate) async fn remove_webgpu_pack(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.remove_webgpu_pack())
        .await
        .map_err(|error| format!("remove task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(false)
}

/// SPEC-0012-R4, R5: run the quick CPU-vs-WebGPU speed check across installed
/// models and persist the measured tuples for `Auto`.
#[tauri::command]
pub(crate) async fn benchmark_providers(
    state: State<'_, Engine>,
) -> Result<seeky_engine::ProviderBenchmarkReport, &'static str> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.benchmark_providers())
        .await
        .map_err(|_| benchmark_failure("task_failed"))?
        .map_err(|error| {
            benchmark_failure(match error {
                EngineError::AssetUnavailable(ASSET_MODEL) => "model_unavailable",
                EngineError::AssetUnavailable(ASSET_WEBGPU) => "webgpu_unavailable",
                EngineError::AssetUnavailable(ASSET_RUNTIME) => "runtime_unavailable",
                EngineError::Inference(_) => "inference_failed",
                _ => "benchmark_failed",
            })
        })
}

fn benchmark_failure(reason: &'static str) -> &'static str {
    tracing::warn!(
        event = "provider.benchmark_failed",
        reason,
        "speed test failed"
    );
    reason
}

/// WP-4.8 / D-0177: install the opt-in CPU reranker pack.
#[tauri::command]
pub(crate) async fn install_reranker_pack(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.install_reranker_pack())
        .await
        .map_err(|error| format!("install task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(true)
}

/// WP-4.8 / D-0177: remove the installed opt-in CPU reranker pack.
#[tauri::command]
pub(crate) async fn remove_reranker_pack(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.remove_reranker_pack())
        .await
        .map_err(|error| format!("remove task failed: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(false)
}

/// SPEC-0014-R52: the preview's secondary action; reveals, never opens.
#[tauri::command]
pub(crate) async fn reveal_document(state: State<'_, Engine>, id: String) -> Result<(), String> {
    let engine = state.inner().clone();
    crate::run_blocking("reveal_document", move || {
        reveal_document_with(&OpenerActions, &engine, &id)
    })
    .await
}

/// Copy an indexed document's file reference to the OS clipboard.
#[tauri::command]
pub(crate) async fn copy_document_file(state: State<'_, Engine>, id: String) -> Result<(), String> {
    let engine = state.inner().clone();
    crate::run_blocking("copy_document_file", move || {
        copy_document_file_with(&SystemFileClipboard, &engine, &id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_engine::{
        EngineConfig, EngineEvents, IndexHealth, IndexProgress, ProviderId, ProviderKind,
        ProviderPolicy, ProviderRefusal, SearchRequest,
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

    /// Field bug F1 (plan §16): adding a folder from the UI indexes the files
    /// already in it, with no Reindex and no restart. Before the fix the
    /// command only registered and watched the folder, which stayed at
    /// "0 documents · ready to index" because the watcher reports only later
    /// changes.
    #[test]
    fn adding_a_folder_indexes_the_files_already_in_it() {
        let scratch = Scratch::new("add-folder");
        let engine = open_lexical(&scratch, "data");
        let corpus = scratch.join("corpus");
        std::fs::create_dir_all(corpus.join("nested")).expect("corpus dirs");
        std::fs::write(corpus.join("first.txt"), NEEDLE).expect("first file");
        std::fs::write(corpus.join("second.txt"), NEEDLE).expect("second file");
        std::fs::write(corpus.join("nested").join("third.txt"), NEEDLE).expect("third file");

        add_folder(&engine, &corpus).expect("add folder");

        // The engine holds this one folder, so the text channel's file total
        // is the folder's.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let indexed = || {
            engine
                .index_control()
                .status()
                .coverage
                .first()
                .map(|coverage| coverage.files_total)
        };
        while indexed() != Some(3) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            indexed(),
            Some(3),
            "every file already in the folder is indexed with no further call"
        );
        engine.shutdown().expect("shutdown");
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

    /// SPEC-0014-R35, §4.8.1: the payload is exactly the published values, and
    /// none repeats a capability or provider field.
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
        assert_eq!(keys, ["coverage", "cpu_stand_in", "status"]);
        assert!(json["status"]["governor"]["mode"].is_string());
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0014-R130, §4.8.1: the names that the status bar knows.
    #[test]
    fn index_status_view_carries_the_stand_in() {
        let scratch = Scratch::new("stand-in");
        let engine = engine_with_corpus(&scratch);
        let mut view = index_status_view(&engine).expect("status view");
        assert_eq!(view.cpu_stand_in, None, "no model was loaded");
        for (reason, name) in [
            (None, serde_json::Value::Null),
            (Some(CpuStandIn::Failed), "failed".into()),
            (Some(CpuStandIn::Slower), "slower".into()),
            (Some(CpuStandIn::LowMemory), "low_memory".into()),
        ] {
            view.cpu_stand_in = reason;
            let json = serde_json::to_value(&view).expect("serializes");
            assert_eq!(json["cpu_stand_in"], name);
        }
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
            scope: None,
        };
        let envelope = diagnostics_envelope(3, &event);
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
        assert_eq!(keys, ["events", "first_seq", "schema_version"]);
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
            scope: None,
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
        assert_eq!(
            seen[1].first_seq,
            seen[0].first_seq + 1,
            "each envelope carries its event's engine sequence number"
        );

        let diagnostics = engine.provider_diagnostics();
        assert_eq!(
            diagnostics.schema_version,
            PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
        );
        assert_eq!(diagnostics.events.len(), 2);
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0012-R47: a channel envelope carries the engine's sequence number
    /// of its one event, the same number the diagnostics read gives it, so the
    /// desktop can drop overlap between the read and the stream by number.
    #[test]
    fn channel_envelope_carries_the_engine_sequence_number() {
        let scratch = Scratch::new("provider-seq");
        let engine = engine_with_corpus(&scratch);
        let before = engine.provider_diagnostics();
        let next = before.first_seq + before.events.len() as u64;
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
        let event = ProviderEvent::CompiledCacheMiss {
            provider: ProviderId::cpu(),
            variant_id: "variant-seq".to_string(),
        };
        engine.emit_provider_event_for_test(&event);
        let seen = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].first_seq, next,
            "the engine's number, not the shell's"
        );
        let after = engine.provider_diagnostics();
        let index = usize::try_from(next - after.first_seq).expect("index");
        assert_eq!(after.events[index], event, "same number in the read");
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
                utc_offset_minutes: None,
                typing: false,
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

    #[derive(Default)]
    struct RecordingClipboard {
        copied: std::cell::RefCell<Vec<std::path::PathBuf>>,
    }

    impl FileClipboardActions for RecordingClipboard {
        fn copy_file(&self, path: &Path) -> Result<(), String> {
            self.copied.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }

    #[test]
    fn copy_document_file_passes_normalized_path_to_clipboard() {
        let scratch = Scratch::new("copy-file");
        let engine = engine_with_corpus(&scratch);
        let clipboard = RecordingClipboard::default();
        let id = only_document_id(&engine);

        copy_document_file_with(&clipboard, &engine, &id).expect("copy file");
        let copied = clipboard.copied.borrow();
        assert_eq!(copied.len(), 1);
        assert!(copied[0].ends_with("note.txt"));
        assert!(!copied[0].to_string_lossy().starts_with(r"\\?\"));
        engine.shutdown().expect("shutdown");
    }

    #[test]
    fn copy_document_file_rejects_an_unknown_id_before_any_os_call() {
        let scratch = Scratch::new("copy-file-unknown");
        let engine = engine_with_corpus(&scratch);
        let clipboard = RecordingClipboard::default();

        assert!(copy_document_file_with(&clipboard, &engine, "no-such-document").is_err());
        assert!(clipboard.copied.borrow().is_empty());
        engine.shutdown().expect("shutdown");
    }

    #[test]
    fn copy_document_file_rejects_a_stale_path_before_any_os_call() {
        let scratch = Scratch::new("copy-file-stale");
        let engine = engine_with_corpus(&scratch);
        let clipboard = RecordingClipboard::default();
        let id = only_document_id(&engine);

        std::fs::remove_file(scratch.join("corpus").join("note.txt")).expect("remove the file");
        assert!(copy_document_file_with(&clipboard, &engine, &id).is_err());
        assert!(clipboard.copied.borrow().is_empty());
        engine.shutdown().expect("shutdown");
    }

    fn golden(name: &str) -> serde_json::Value {
        let text = match name {
            "capabilities-projection.json" => {
                include_str!(
                    "../../../../crates/seeky-engine/tests/golden/capabilities-projection.json"
                )
            }
            "provider-diagnostics-view.json" => {
                include_str!(
                    "../../../../crates/seeky-engine/tests/golden/provider-diagnostics-view.json"
                )
            }
            "notices-shell.json" => {
                include_str!("../../../../crates/seeky-engine/tests/golden/notices-shell.json")
            }
            "provider-policy.json" => {
                include_str!("../../../../crates/seeky-engine/tests/golden/provider-policy.json")
            }
            other => panic!("unknown golden {other}"),
        };
        serde_json::from_str(text).expect(name)
    }

    /// SPEC-0014-R46, R45, R43: the new projections match the golden JSON and
    /// carry no path.
    #[test]
    fn settings_projections_match_the_golden_json() {
        let scratch = Scratch::new("settings-golden");
        let engine = open_lexical(&scratch, "data");
        let mut capabilities =
            serde_json::to_value(capabilities_projection(&engine)).expect("json");
        // The WebGPU pack is platform-specific; the golden keeps the stable
        // capability shape, and the pack list is asserted separately below.
        assert_eq!(
            engine
                .optional_packs()
                .iter()
                .filter(|pack| pack.kind == "webgpu")
                .count(),
            1
        );
        capabilities["packs"] = serde_json::json!([]);
        assert_eq!(capabilities, golden("capabilities-projection.json"));
        let mut diagnostics =
            serde_json::to_value(provider_diagnostics_view(&engine)).expect("json");
        // Detected GPUs depend on the host hardware; routing is asserted here
        // while the base fields stay pinned to the shared golden.
        assert!(diagnostics["gpus"].is_array());
        assert_eq!(diagnostics["routing"].as_array().map(Vec::len), Some(4));
        // ADR-0073 decisions 7 and 9: the additive calibration signal is part of
        // the payload and is false before anything has been measured, which is
        // what a lexical engine with no runtime reports. The shared golden is
        // the engine's own envelope, so the view-only key is asserted here.
        assert_eq!(
            diagnostics["measured_for_current_fingerprint"],
            serde_json::json!(false)
        );
        if let Some(obj) = diagnostics.as_object_mut() {
            obj.remove("gpus");
            obj.remove("routing");
            obj.remove("measured_for_current_fingerprint");
        }
        assert_eq!(diagnostics, golden("provider-diagnostics-view.json"));
        let notices = engine.notices(&[]).expect("notices");
        assert_eq!(
            serde_json::to_value(&notices).expect("json"),
            golden("notices-shell.json")
        );
        for value in [&capabilities, &diagnostics] {
            let rendered = value.to_string();
            assert!(!rendered.contains("license_file"));
            assert!(!rendered.contains(&scratch.0.display().to_string()));
        }
        assert!(!engine.code_indexing());
        engine
            .set_provider_policy(parse_provider_policy("cpu").expect("cpu"))
            .expect("policy");
        assert_eq!(
            serde_json::json!({ "policy": "cpu" }),
            golden("provider-policy.json")
        );
        engine.dismiss_webgpu_pack_offer().expect("dismiss");
        assert!(engine.webgpu_offer_dismissed());
        engine.reset_webgpu_pack_offer().expect("reset");
        assert!(!engine.webgpu_offer_dismissed());
        assert!(
            !engine
                .set_use_gpu_for_background_indexing(false)
                .expect("gpu")
        );
        engine.shutdown().expect("shutdown");
    }

    /// SPEC-0012-R12: the shell command accepts auto, cpu, and webgpu only.
    #[test]
    fn provider_policy_names_are_auto_cpu_and_webgpu() {
        assert_eq!(parse_provider_policy("auto"), Ok(ProviderPolicy::Auto));
        assert_eq!(
            parse_provider_policy(" CPU "),
            Ok(ProviderPolicy::Explicit(ProviderKind::Cpu))
        );
        assert_eq!(
            parse_provider_policy("webgpu"),
            Ok(ProviderPolicy::Explicit(ProviderKind::WebGpu))
        );
        assert_eq!(
            parse_provider_policy("npu"),
            Err(ArgumentError::UnknownProviderPolicy)
        );
        assert_eq!(
            parse_provider_policy("gpu"),
            Err(ArgumentError::UnknownProviderPolicy)
        );
        assert_eq!(
            policy_name(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
            "webgpu"
        );
    }

    /// SPEC-0014-R81: provisioner byte-level progress events translate to
    /// path-free shell payloads.
    #[test]
    fn provision_progress_view_maps_download_and_verify_events() {
        use seeky_provision::{
            DEFAULT_CHANNEL, ProvisionEvent, embedded_manifest_bytes, parse_manifest,
        };
        let manifest =
            parse_manifest(embedded_manifest_bytes(DEFAULT_CHANNEL).expect("embedded manifest"))
                .expect("parse manifest");
        let id = manifest.assets[0].id.clone();
        let started = ProvisionProgressView::from_event(&ProvisionEvent::AssetDownloadStarted {
            id: id.clone(),
            bytes: 20_000_000,
        })
        .expect("started");
        assert_eq!(started.stage, "downloading");
        assert_eq!(started.received, Some(0));
        assert_eq!(started.total, Some(20_000_000));

        let progress = ProvisionProgressView::from_event(&ProvisionEvent::AssetDownloadProgress {
            id: id.clone(),
            received: 5_000_000,
            total: 20_000_000,
        })
        .expect("progress");
        assert_eq!(progress.stage, "downloading");
        assert_eq!(progress.received, Some(5_000_000));
        assert_eq!(progress.total, Some(20_000_000));

        let verified = ProvisionProgressView::from_event(&ProvisionEvent::AssetVerified {
            id: id.clone(),
            sha256: [0u8; 32],
        })
        .expect("verified");
        assert_eq!(verified.stage, "verifying");

        let installed = ProvisionProgressView::from_event(&ProvisionEvent::AssetInstalled {
            id,
            version: "0.6.0".to_string(),
        })
        .expect("installed");
        assert_eq!(installed.stage, "installed");
    }

    /// SPEC-0014-R157: the webview reads the state of the OCR update again when
    /// it begins and ends, and the state has three values.
    #[test]
    fn the_ocr_update_reloads_the_capabilities_at_both_ends() {
        use seeky_provision::ProvisionEvent;
        assert!(changes_the_projection(&ProvisionEvent::OperationStarted));
        assert!(changes_the_projection(&ProvisionEvent::OperationEnded));
        assert!(!changes_the_projection(&ProvisionEvent::DownloadPlanned {
            bytes: 1
        }));
        assert_eq!(ocr_update_token(OcrUpdate::None), None);
        assert_eq!(ocr_update_token(OcrUpdate::Running), Some("running"));
        assert_eq!(ocr_update_token(OcrUpdate::Waiting), Some("waiting"));
    }

    /// SPEC-0014 §4.8.2: `index-event` forwards live `IndexerEvent` payloads
    /// with the externally tagged wire shape expected by the desktop UI.
    #[test]
    fn index_event_forwarder_emits_mode_changed_payload() {
        let dir = Scratch::new("index-event");
        let engine = Engine::open(
            EngineConfig {
                data_dir: dir.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("open engine");
        let receiver = engine.index_control().subscribe();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            forward_index_events(&receiver, |event| {
                let _ = tx.send(serde_json::to_value(event).expect("serialize IndexerEvent"));
            });
        });

        let paused = engine
            .index_control()
            .set_mode(GovernorMode::Paused)
            .expect("pause indexing");
        // The scheduler can publish its initial backlog events before the
        // governor processes the pause. Match the event this test triggered.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let change = loop {
            let payload = rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("mode_changed event forwarded");
            if let Some(change) = payload.get("mode_changed") {
                break change.clone();
            }
        };
        assert_eq!(
            change["status"],
            serde_json::to_value(paused).expect("serialize governor status")
        );

        engine.shutdown().expect("shutdown engine");
        handle.join().expect("forwarder thread exits on shutdown");
    }

    /// The label stayed at "Pause indexing" after a pause from the window.
    #[test]
    fn pause_label_follows_a_mode_changed_outside_the_tray() {
        use crate::tray::{TrayLocale, TrayText};
        use std::time::{Duration, Instant};

        let dir = Scratch::new("tray-pause-label");
        let engine = Engine::open(
            EngineConfig {
                data_dir: dir.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("open engine");
        let events = engine.index_control().subscribe();
        let mut text = TrayText {
            locale: TrayLocale::En,
            mode: GovernorMode::Default,
        };
        let mut label_after = |mode| {
            engine.index_control().set_mode(mode).expect("set the mode");
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let event = events
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("the engine reports the change");
                if text.follow(&event) {
                    break text.toggle_pause();
                }
            }
        };

        assert_eq!(label_after(GovernorMode::Paused), "Resume indexing");
        assert_eq!(label_after(GovernorMode::Default), "Pause indexing");
        assert_eq!(label_after(GovernorMode::Paused), "Resume indexing");
        assert_eq!(label_after(GovernorMode::FullSpeed), "Pause indexing");
        engine.shutdown().expect("shutdown engine");
    }

    /// SPEC-0012-R61/R62: `provider_diagnostics_view` carries detected GPUs and
    /// all four component routing entries.
    #[test]
    fn diagnostics_projection_includes_gpus_and_routing() {
        let dir = Scratch::new("diagnostics-routing");
        let engine = Engine::open(
            EngineConfig {
                data_dir: dir.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("open engine");
        let view = provider_diagnostics_view(&engine);
        assert_eq!(view.routing.len(), 4, "all four roles must be reported");
        let json = serde_json::to_value(&view).expect("serialize diagnostics view");
        assert!(json.get("gpus").is_some());
        assert!(json.get("routing").is_some());
        engine.shutdown().expect("shutdown engine");
    }

    /// SPEC-0007-R78: the diagnostics carry the share on efficient cores under
    /// this name, and no field without one.
    #[test]
    fn diagnostics_projection_carries_the_share_on_efficient_cores() {
        let scratch = Scratch::new("diagnostics-cores");
        let engine = open_lexical(&scratch, "data");
        let mut view = provider_diagnostics_view(&engine);
        let share = |view: &ProviderDiagnosticsView| {
            let json = serde_json::to_value(view).expect("serialize diagnostics view");
            json.get("efficient_core_share_percent").cloned()
        };
        assert_eq!(share(&view), None, "nothing has been indexed");
        view.efficient_core_share_percent = Some(92);
        assert_eq!(share(&view), Some(serde_json::json!(92)));
        engine.shutdown().expect("shutdown engine");
    }
}
