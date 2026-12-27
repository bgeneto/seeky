use anyhow::Context;
use seeky_engine::{
    Engine, EngineConfig, EngineEvents, EngineInfo, EngineStatus, IndexHealth, IndexProgress,
    IndexSummary, MetadataFilter, ProvisioningLink, Root, SearchHistoryEntry, SearchHistoryId,
    SearchRequest, SearchResponse, SessionId, SessionMessage,
};
use seeky_provision::{
    DEFAULT_CHANNEL, ProvisionConfig, Provisioner, SystemClock, UreqOptions, UreqTransport,
    embedded_manifest_bytes, parse_manifest,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};

mod autostart;
mod diagnostics;
mod file_clipboard;
mod file_icon;
mod first_run;
mod log_commands;
#[cfg(test)]
mod log_privacy_tests;
mod logging;
mod main_window;
mod preview;
mod projections;
mod sessions;
mod shortcut;
mod system_info;
mod tray;
mod window_geometry;
mod window_placement;
mod window_state;

use main_window::MainWindow;
use sessions::{CancelOutcome, SearchFilters, SessionRegistry};
use window_geometry::{FirstShow, Point};
use window_state::WindowStateFile;

struct TauriEvents {
    app: AppHandle,
}

impl EngineEvents for TauriEvents {
    fn index_progress(&self, progress: &IndexProgress) {
        let _ = self.app.emit("index-progress", progress);
    }

    fn index_health(&self, health: &IndexHealth) {
        let _ = self.app.emit("index-health", health);
    }
}

async fn run_blocking<T: Send + 'static>(
    command: &'static str,
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(run)
        .await
        .map_err(|error| format!("{command} task failed: {error}"))?
}

/// The settings that share runtime state, and so must change one at a time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SettingsLane {
    /// Pause, Resume, and Full speed. Never behind a model that is loading.
    Mode,
    /// The file classes the index covers.
    FileClasses,
    /// Everything that can rebuild an inference session: the provider policy,
    /// background GPU use, OCR, and reranking.
    Models,
    /// The physical GPU list and the choice saved for the next launch.
    GpuDevice,
    /// Values nothing in the engine rebuilds for.
    Preferences,
}

/// Run one settings command. Async commands can overlap, so those that publish
/// the same persisted setting run in order and an older write cannot win in
/// memory. Settings that share nothing never wait for each other.
pub(crate) async fn run_settings_change<T: Send + 'static>(
    lane: SettingsLane,
    command: &'static str,
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    use tauri::async_runtime::Mutex;
    static LANES: [Mutex<()>; 5] = [const { Mutex::const_new(()) }; 5];
    let _guard = LANES[lane as usize].lock().await;
    run_blocking(command, run).await
}

#[tauri::command]
async fn get_status(state: State<'_, Engine>) -> Result<EngineStatus, String> {
    static FIRST_CALL: AtomicBool = AtomicBool::new(true);
    let engine = state.inner().clone();
    let started = Instant::now();
    let result = tauri::async_runtime::spawn_blocking(move || engine.status())
        .await
        .map_err(|error| format!("status task failed: {error}"))?
        .map_err(|error| error.to_string());
    if FIRST_CALL.swap(false, Ordering::Relaxed) {
        tracing::info!(
            target: "seeky::startup",
            step = "ipc.first_get_status",
            elapsed_ms = started.elapsed().as_millis() as u64,
        );
    }
    result
}

#[tauri::command]
async fn add_root(state: State<'_, Engine>, path: String) -> Result<Root, String> {
    let engine = state.inner().clone();
    run_blocking("add_root", move || {
        // Field bug F1: adding a folder also starts its first scan.
        projections::add_folder(&engine, Path::new(&path)).map_err(root_command_error)
    })
    .await
}

/// ADR-0052: the stable command error for a refused network root. The
/// frontend maps it to a localized message and never shows it.
const NETWORK_ROOT_ERROR: &str = "network-root-refused";

/// Root commands report a refused network root as a stable code; every other
/// engine error keeps its `Display` text (SPEC-0002-R12).
#[allow(clippy::needless_pass_by_value)] // used as a `map_err` callback
fn root_command_error(error: seeky_engine::EngineError) -> String {
    match error {
        seeky_engine::EngineError::NetworkRoot => NETWORK_ROOT_ERROR.to_string(),
        other => other.to_string(),
    }
}

#[tauri::command]
async fn remove_root(state: State<'_, Engine>, id: String) -> Result<(), String> {
    let engine = state.inner().clone();
    run_blocking("remove_root", move || {
        engine.remove_root(&id).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
async fn list_roots(state: State<'_, Engine>) -> Result<Vec<Root>, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.list_roots())
        .await
        .map_err(|error| format!("list_roots task failed: {error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn set_root_watching(
    state: State<'_, Engine>,
    id: String,
    enabled: bool,
) -> Result<Root, String> {
    let engine = state.inner().clone();
    run_blocking("set_root_watching", move || {
        engine
            .set_root_watching(&id, enabled)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
async fn set_backend(state: State<'_, Engine>, backend: String) -> Result<EngineStatus, String> {
    let engine = state.inner().clone();
    run_settings_change(SettingsLane::Models, "set_backend", move || {
        engine
            .set_backend_from_str(&backend)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
async fn probe_backend(state: State<'_, Engine>, backend: String) -> Result<EngineInfo, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.probe_backend_from_str(&backend))
        .await
        .map_err(|error| format!("probe task failed: {error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
fn cancel_index(state: State<'_, Engine>) -> Result<(), String> {
    state.cancel_indexing();
    Ok(())
}

#[tauri::command]
async fn start_index(state: State<'_, Engine>, path: String) -> Result<IndexSummary, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.index_path(Path::new(&path)))
        .await
        .map_err(|error| format!("index task failed: {error}"))?
        .map_err(root_command_error)
}

#[tauri::command]
async fn search_documents(
    state: State<'_, Engine>,
    query: String,
    limit: Option<usize>,
) -> Result<SearchResponse, String> {
    let engine = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        engine.search(&SearchRequest {
            query,
            limit,
            utc_offset_minutes: None,
            typing: false,
        })
    })
    .await
    .map_err(|error| format!("search task failed: {error}"))?
    .map_err(|error| error.to_string())
}

/// SPEC-0002-R46: start one interactive session and return its id as soon as
/// the engine admitted it. The engine validates first and supersedes the
/// previous interactive session (SPEC-0002-R27, R33); the shell only maps the
/// arguments, registers the session, and runs the forwarding loop of §10.4.5
/// on one blocking thread per session.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
#[allow(clippy::too_many_arguments)] // The arguments are the command's wire shape.
fn start_search(
    state: State<'_, Engine>,
    registry: State<'_, Arc<SessionRegistry>>,
    query: String,
    limit: Option<usize>,
    filters: Option<SearchFilters>,
    stop_after: Option<String>,
    utc_offset_minutes: Option<i32>,
    typing: Option<bool>,
    channel: Channel<SessionMessage>,
) -> Result<SessionId, String> {
    let options = sessions::session_options_with_stop_after(
        filters.map(SearchFilters::into_filter),
        sessions::parse_stop_after(stop_after.as_deref()),
    );
    let session = sessions::begin(
        state.inner(),
        registry.inner().as_ref(),
        &SearchRequest {
            query,
            limit,
            utc_offset_minutes,
            typing: typing.unwrap_or(false),
        },
        &options,
    )
    .map_err(|error| error.to_string())?;
    let id = session.id();
    // The forwarder owns the handle until `Finished`, so the registry entry is
    // never the last owner of a session the UI still expects to finish.
    sessions::spawn_forwarder(Arc::clone(registry.inner()), session, move |update| {
        channel.send(update).is_ok()
    })
    .map_err(|error| error.to_string())?;
    Ok(id)
}

/// SPEC-0002-R46: cancel the session the id names through the shell registry.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri passes command arguments by value
fn cancel_search(
    registry: State<'_, Arc<SessionRegistry>>,
    session_id: u64,
) -> Result<CancelOutcome, String> {
    registry
        .cancel(SessionId(session_id))
        .map_err(|error| error.to_string())
}

/// ADR-0073 decision 6: discard calibration measurements for this machine's
/// current runtime tuple and cancel any in-flight calibration so `Auto` stays
/// on CPU.
#[tauri::command]
async fn discard_calibration(state: State<'_, Engine>) -> Result<(), String> {
    let engine = state.inner().clone();
    run_blocking("discard_calibration", move || {
        engine
            .discard_calibration()
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0002-R46 and SPEC-0014-R46: the capability value plus pack size and
/// licence. The capability list is the provisioner's, unchanged.
///
/// The pack list depends on the hardware profile, whose first read probes the
/// machine for seconds, so this never runs on the UI thread.
#[tauri::command]
async fn get_capabilities(
    state: State<'_, Engine>,
) -> Result<projections::CapabilitiesProjection, String> {
    let engine = state.inner().clone();
    run_blocking("get_capabilities", move || {
        Ok(projections::capabilities_projection(&engine))
    })
    .await
}

// -------------------------------------------------------------- WP-7.10
// Search history (SPEC-0014 §4.17, SPEC-0002 §11.4.5, ADR-0045). Each command
// is exactly one engine call: the shell stores nothing, trims nothing, filters
// nothing, and never logs a query (SPEC-0014-R78). The engine owns the table,
// the retention, and the enabled flag.

/// The stored filters in the wire shape `start_search` already uses
/// (SPEC-0002 §11.4.4): one field per predicate, the engine's names and values.
/// `MetadataFilter` is not a `serde::Serialize` type, so this is the shell's
/// projection of it — a mapping, never a transformation.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
struct HistoryFiltersView {
    extensions: Vec<String>,
    modified_after_ns: Option<i64>,
    modified_before_ns: Option<i64>,
    folder: Option<HistoryFolderView>,
    min_bytes: Option<u64>,
    max_bytes: Option<u64>,
}

/// The folder predicate of [`HistoryFiltersView`], root-relative.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
struct HistoryFolderView {
    root_id: String,
    relative_prefix: String,
}

impl From<MetadataFilter> for HistoryFiltersView {
    fn from(filter: MetadataFilter) -> Self {
        Self {
            extensions: filter.extensions,
            modified_after_ns: filter.modified_after_ns,
            modified_before_ns: filter.modified_before_ns,
            folder: filter.folder.map(|folder| HistoryFolderView {
                root_id: folder.root_id,
                relative_prefix: folder.relative_prefix,
            }),
            min_bytes: filter.min_bytes,
            max_bytes: filter.max_bytes,
        }
    }
}

/// One recorded search as the webview reads it (SPEC-0002 §11.4.2).
#[derive(Debug, serde::Serialize)]
struct SearchHistoryEntryView {
    /// Decimal string of the row id (`AUTOINCREMENT`, never reused).
    id: String,
    /// The query text, byte for byte.
    query: String,
    /// The stored filters, in the `start_search` wire shape.
    filters: HistoryFiltersView,
    /// UTC Unix milliseconds.
    recorded_at_ms: i64,
}

impl From<SearchHistoryEntry> for SearchHistoryEntryView {
    fn from(entry: SearchHistoryEntry) -> Self {
        Self {
            id: entry.id.to_decimal(),
            query: entry.query,
            filters: HistoryFiltersView::from(entry.filters),
            recorded_at_ms: entry.recorded_at_ms,
        }
    }
}

/// A history id that is not a positive decimal string is `InvalidInput` before
/// any store call (SPEC-0002 §11.4.5). The text is diagnostic only: the
/// desktop shows its own localized message and never this string (R78).
fn history_id(text: &str) -> Result<SearchHistoryId, String> {
    SearchHistoryId::from_decimal(text).ok_or_else(|| {
        seeky_engine::EngineError::InvalidInput("history id".to_string()).to_string()
    })
}

/// SPEC-0014-R75: record one committed search. `null` means nothing was
/// written (empty query, history off, or an unknown enabled value).
#[tauri::command]
async fn record_search(
    state: State<'_, Engine>,
    query: String,
    filters: Option<SearchFilters>,
) -> Result<Option<String>, String> {
    let engine = state.inner().clone();
    run_blocking("record_search", move || {
        let filters = filters.map(SearchFilters::into_filter);
        let id = engine
            .record_search(&query, filters.as_ref())
            .map_err(|error| error.to_string())?;
        Ok(id.map(SearchHistoryId::to_decimal))
    })
    .await
}

/// SPEC-0014-R72: the engine's entries, in the engine's order.
#[tauri::command]
async fn list_search_history(
    state: State<'_, Engine>,
) -> Result<Vec<SearchHistoryEntryView>, String> {
    let engine = state.inner().clone();
    run_blocking("list_search_history", move || {
        let entries = engine
            .list_search_history()
            .map_err(|error| error.to_string())?;
        Ok(entries
            .into_iter()
            .map(SearchHistoryEntryView::from)
            .collect())
    })
    .await
}

/// SPEC-0014-R77: delete one entry. An unknown id deletes nothing else.
#[tauri::command]
async fn delete_search_history(state: State<'_, Engine>, id: String) -> Result<(), String> {
    let engine = state.inner().clone();
    run_blocking("delete_search_history", move || {
        let id = history_id(&id)?;
        engine
            .delete_search_history(id)
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0014-R77: delete every entry; the enabled flag is unchanged.
#[tauri::command]
async fn clear_search_history(state: State<'_, Engine>) -> Result<(), String> {
    let engine = state.inner().clone();
    run_blocking("clear_search_history", move || {
        engine
            .clear_search_history()
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0014-R75/R76: `true` only when the engine reports history enabled.
#[tauri::command]
async fn search_history_enabled(state: State<'_, Engine>) -> Result<bool, String> {
    let engine = state.inner().clone();
    run_blocking("search_history_enabled", move || {
        engine
            .search_history_enabled()
            .map_err(|error| error.to_string())
    })
    .await
}

/// SPEC-0014-R76: `false` stops recording and deletes every entry.
#[tauri::command]
async fn set_search_history_enabled(state: State<'_, Engine>, enabled: bool) -> Result<(), String> {
    let engine = state.inner().clone();
    run_settings_change(
        SettingsLane::Preferences,
        "set_search_history_enabled",
        move || {
            engine
                .set_search_history_enabled(enabled)
                .map_err(|error| error.to_string())
        },
    )
    .await
}

#[tauri::command]
async fn get_document(
    state: State<'_, Engine>,
    id: String,
) -> Result<Option<seeky_engine::DocumentView>, String> {
    let engine = state.inner().clone();
    run_blocking("get_document", move || {
        engine.document(&id).map_err(|error| error.to_string())
    })
    .await
}

const OPEN_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "rst", "log", "pdf", "docx", "xlsx", "xls", "pptx", "csv", "json",
    "jsonl", "xml", "yaml", "yml", "toml", "html", "htm",
];

fn is_open_allowlisted(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            let extension = extension.to_ascii_lowercase();
            OPEN_EXTENSIONS.contains(&extension.as_str())
        })
}

fn resolve_document_path(path: Option<PathBuf>) -> Result<PathBuf, String> {
    path.ok_or_else(|| "document is not in the index".to_string())
}

fn ensure_document_exists(path: &Path) -> Result<(), String> {
    if path.is_file() {
        Ok(())
    } else {
        Err("indexed document no longer exists".to_string())
    }
}

/// Strips the `\\?\` verbatim prefix from a local disk path (`\\?\C:\…`) so
/// the opener receives a plain path. Network roots are refused (ADR-0052), so
/// no path is rewritten into a UNC form; any other prefix passes unchanged.
fn openable_path(path: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    let verbatim_disk = matches!(
        path.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_))
    );
    if verbatim_disk && let Some(rest) = path.to_string_lossy().strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[tauri::command]
async fn open_document(state: State<'_, Engine>, id: String) -> Result<(), String> {
    let engine = state.inner().clone();
    run_blocking("open_document", move || {
        let path = engine
            .document_path(&id)
            .map_err(|error| error.to_string())?;
        let path = resolve_document_path(path)?;
        ensure_document_exists(&path)?;
        let path = openable_path(&path);
        if is_open_allowlisted(&path) {
            tauri_plugin_opener::open_path(&path, None::<&str>)
        } else {
            tauri_plugin_opener::reveal_item_in_dir(&path)
        }
        .map_err(|error| error.to_string())
    })
    .await
}

/// Fixed project links the About page may ask the shell to open in the user's
/// default browser. The webview passes an enum tag rather than a URL so no
/// arbitrary destination can cross the IPC boundary (ADR-0006).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExternalLink {
    Repository,
    Website,
    Releases,
    Issues,
    Documentation,
    License,
    Author,
}

fn external_link_url(link: ExternalLink) -> &'static str {
    match link {
        ExternalLink::Repository => "https://github.com/bgeneto/seeky",
        ExternalLink::Website => "https://bgeneto.github.io/seeky/",
        ExternalLink::Releases => "https://github.com/bgeneto/seeky/releases",
        ExternalLink::Issues => "https://github.com/bgeneto/seeky/issues",
        ExternalLink::Documentation => "https://github.com/bgeneto/seeky/tree/main/docs",
        ExternalLink::License => "https://github.com/bgeneto/seeky/blob/main/LICENSE",
        ExternalLink::Author => "https://github.com/bgeneto",
    }
}

#[tauri::command]
async fn open_external_link(link: ExternalLink) -> Result<(), String> {
    let url = external_link_url(link);
    run_blocking("open_external_link", move || {
        tauri_plugin_opener::open_url(url, None::<&str>).map_err(|error| error.to_string())
    })
    .await
}

/// The startup gate's phase (ADR-0095).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum StartupPhase {
    /// The engine thread is still opening the store and models.
    #[default]
    Starting,
    /// `Engine` is managed; every command state is available.
    Ready,
    /// The engine open failed; the frontend shows the localized error.
    Failed,
}

/// ADR-0095: the shell returns from `setup` before the engine is open, so the
/// window can paint. The frontend waits here before mounting the application.
#[derive(Clone, Default)]
struct StartupGate {
    phase: Arc<(Mutex<StartupPhase>, Condvar)>,
}

impl StartupGate {
    fn set(&self, phase: StartupPhase) {
        let (lock, ready) = &*self.phase;
        if let Ok(mut current) = lock.lock() {
            // Terminal: a late event never moves a settled gate.
            if *current == StartupPhase::Starting {
                *current = phase;
            }
            ready.notify_all();
        }
    }

    /// Block until the engine thread settles; `Failed` rejects the command.
    fn wait(&self) -> Result<(), String> {
        let (lock, ready) = &*self.phase;
        let mut current = lock.lock().map_err(|_| "startup gate poisoned")?;
        while *current == StartupPhase::Starting {
            current = ready.wait(current).map_err(|_| "startup gate poisoned")?;
        }
        match *current {
            StartupPhase::Ready => Ok(()),
            StartupPhase::Failed => Err("the search engine could not start".to_string()),
            StartupPhase::Starting => unreachable!("the loop leaves Starting"),
        }
    }
}

/// ADR-0095: resolve when the background engine open is ready.
#[tauri::command]
async fn await_engine_ready(state: State<'_, StartupGate>) -> Result<(), String> {
    let gate = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || gate.wait())
        .await
        .map_err(|_| "the startup task was cancelled".to_string())?
}

/// SPEC-0014-R13: the main window starts hidden and the frontend shows it
/// once the theme is applied. If the frontend never gets that far (for
/// example its bundle fails to load), the shell shows it after this delay
/// so the window is never left hidden.
const STARTUP_SHOW_FALLBACK: Duration = Duration::from_secs(5);

/// The two window calls the startup fallback needs (fakes in tests).
trait StartupWindow {
    fn is_visible(&self) -> bool;
    fn show(&self);
}

impl StartupWindow for tauri::WebviewWindow {
    fn is_visible(&self) -> bool {
        // An unknown visibility is treated as hidden: showing twice is harmless.
        tauri::WebviewWindow::is_visible(self).unwrap_or(false)
    }

    fn show(&self) {
        let _ = tauri::WebviewWindow::show(self);
    }
}

/// Shows the window if it is still hidden; returns whether it did.
fn show_if_hidden(window: &impl StartupWindow) -> bool {
    if window.is_visible() {
        return false;
    }
    window.show();
    true
}

/// Shows the window if it is still hidden and not started in tray-only mode;
/// returns whether it did.
fn show_if_hidden_for_launch(window: &impl StartupWindow, started_hidden: bool) -> bool {
    if started_hidden {
        return false;
    }
    show_if_hidden(window)
}

/// Places and shows a window that the frontend never showed: only one that is
/// still hidden, and not after a launch into the tray. Main thread only.
fn force_startup_show(app: &AppHandle, app_started: Instant, started_hidden: bool) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if started_hidden || StartupWindow::is_visible(&window) {
        return;
    }
    // An unknown visibility is not claimed: it may not be the first show.
    let first_show = !window.is_visible().unwrap_or(true) && tray::claim_first_show(app);
    if first_show {
        window_geometry::record_webview_window(Point::BeforeFirstShow, &window);
    }
    if let Some(main) = app.try_state::<MainWindow>() {
        main.place(&window);
    }
    let forced = show_if_hidden_for_launch(&window, started_hidden);
    if first_show {
        window_geometry::record_webview_window(Point::AfterFirstShow, &window);
    }
    tracing::info!(
        target: "seeky::startup",
        step = "window.fallback_show",
        forced,
        since_run_ms = app_started.elapsed().as_millis() as u64,
    );
}

fn spawn_startup_show_fallback(app: AppHandle, app_started: Instant, started_hidden: bool) {
    std::thread::spawn(move || {
        if started_hidden {
            tracing::info!(
                target: "seeky::startup",
                step = "window.autostart_hidden",
                since_run_ms = app_started.elapsed().as_millis() as u64,
            );
            return;
        }
        let deadline = Instant::now() + STARTUP_SHOW_FALLBACK;
        let mut shown_by_frontend = false;
        while Instant::now() < deadline {
            if let Some(window) = app.get_webview_window("main")
                && window.is_visible().unwrap_or(false)
            {
                shown_by_frontend = true;
                tracing::info!(
                    target: "seeky::startup",
                    step = "window.became_visible",
                    since_run_ms = app_started.elapsed().as_millis() as u64,
                );
                if tray::claim_first_show(&app) {
                    window_geometry::record_webview_window(Point::AfterFirstShow, &window);
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !shown_by_frontend {
            // Placing and showing belong to the main thread (SPEC-0014-R151).
            let shell = app.clone();
            let _ = app.run_on_main_thread(move || {
                force_startup_show(&shell, app_started, started_hidden);
            });
        }
    });
}

/// ADR-0049 / R6 cold start: activate installed embedder, reranker, and OCR
/// packs only after the main window is visible (or immediately when started
/// hidden in the tray) so WebGPU/D3D12 shader compilation never competes with
/// WebView2's first paint.
fn spawn_post_show_activation(
    app: AppHandle,
    app_started: Instant,
    engine: Engine,
    started_hidden: bool,
) {
    std::thread::spawn(move || {
        if !started_hidden {
            let deadline = Instant::now() + STARTUP_SHOW_FALLBACK;
            while Instant::now() < deadline {
                if let Some(window) = app.get_webview_window("main")
                    && window.is_visible().unwrap_or(false)
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let step = Instant::now();
        engine.activate_installed_embedder();
        tracing::info!(
            target: "seeky::startup",
            step = "bg.activate_installed_embedder",
            elapsed_ms = step.elapsed().as_millis() as u64,
            since_run_ms = app_started.elapsed().as_millis() as u64,
        );
        let step = Instant::now();
        engine.activate_installed_reranker();
        tracing::info!(
            target: "seeky::startup",
            step = "bg.activate_installed_reranker",
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        let step = Instant::now();
        engine.activate_installed_ocr();
        tracing::info!(
            target: "seeky::startup",
            step = "bg.activate_installed_ocr",
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
    });
}

/// The version this build reports to the asset manifest (SPEC-0015-R18):
/// `SEEKY_RELEASE_VERSION` when set by a release pipeline, otherwise the
/// workspace `CARGO_PKG_VERSION`.
const PROVISION_APP_VERSION: &str = match option_env!("SEEKY_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// An open provisioner and the link that will attach it to the engine.
struct OpenedProvisioning {
    provisioner: Provisioner,
    link: Arc<ProvisioningLink>,
}

/// Open the provisioner over the embedded manifest (SPEC-0013-R17–R19,
/// WP-6.8). The provisioner never runs until the user installs a pack or the
/// first-run plan is applied.
///
/// This runs before [`Engine::open`] so the provisioner can compact an older
/// cache layout before the engine resolves any model path from it.
fn open_provisioning(data_dir: &Path, app: tauri::AppHandle) -> anyhow::Result<OpenedProvisioning> {
    let bytes = embedded_manifest_bytes(DEFAULT_CHANNEL)
        .context("the embedded asset manifest is missing")?;
    let manifest = parse_manifest(bytes).context("the embedded asset manifest is invalid")?;
    let source = format!(
        "https://github.com/bgeneto/seeky/releases/download/assets-{}",
        manifest.manifest_id
    );
    let config = ProvisionConfig::new(
        data_dir.to_path_buf(),
        source,
        PROVISION_APP_VERSION,
        DEFAULT_CHANNEL,
    );
    let link = Arc::new(ProvisioningLink::new(Arc::new(
        projections::tauri_provision_sink(app),
    )));
    let provisioner = Provisioner::open(
        config,
        Arc::new(UreqTransport::new(UreqOptions::default())),
        Arc::new(SystemClock) as Arc<dyn seeky_provision::Clock>,
    )
    .context("open the provisioner")?
    // SPEC-0013-R17/R18: the link is the provisioner's sink, so every pack
    // event reaches the shell exactly once.
    .with_sink(link.sink());
    provisioner
        .load_manifest()
        .context("load the embedded asset manifest")?;
    Ok(OpenedProvisioning { provisioner, link })
}

/// Attach an open provisioner to the engine.
fn attach_provisioning(engine: &Engine, opened: OpenedProvisioning) {
    opened.link.attach(Arc::new(opened.provisioner));
    engine.attach_provisioning(opened.link);
}

/// ADR-0095: open provisioning and the engine off the Tauri main thread.
///
/// The setup hook has already returned, so the window can paint the startup
/// surface while this runs. A provisioning failure is non-fatal and keeps its
/// existing `provisioning-unavailable` event; only the engine open fails the
/// gate.
fn open_engine(app: &AppHandle, data_dir: &Path) -> anyhow::Result<Engine> {
    // Debug-only seam for the manual startup matrix: prove the localized
    // failure surface without touching the real data directory. Never
    // compiled into a release binary.
    #[cfg(debug_assertions)]
    if std::env::var_os("SEEKY_FORCE_ENGINE_OPEN_FAILURE").is_some() {
        anyhow::bail!("forced engine-open failure (debug test seam)");
    }
    let config = EngineConfig {
        data_dir: data_dir.to_path_buf(),
        resource_dir: app.path().resource_dir().ok(),
    };
    let events = Arc::new(TauriEvents { app: app.clone() });
    let step = Instant::now();
    let provisioning = match open_provisioning(data_dir, app.clone()) {
        Ok(opened) => Some(opened),
        Err(error) => {
            let _ = app.emit("provisioning-unavailable", error.to_string());
            None
        }
    };
    tracing::info!(
        target: "seeky::startup",
        step = "setup.open_provisioning",
        elapsed_ms = step.elapsed().as_millis() as u64,
    );
    let engine = Engine::open(config, events).context("open seeky engine")?;
    if let Some(opened) = provisioning {
        attach_provisioning(&engine, opened);
    }
    Ok(engine)
}

/// ADR-0095: open the engine on a background thread and publish it when ready.
fn spawn_engine_open(
    app: AppHandle,
    data_dir: PathBuf,
    gate: &StartupGate,
    app_started: Instant,
    started_hidden: bool,
) {
    let thread_gate = gate.clone();
    let spawn = std::thread::Builder::new()
        .name("seeky-engine-open".to_string())
        .spawn(move || {
            let step = Instant::now();
            let engine = match open_engine(&app, &data_dir) {
                Ok(engine) => engine,
                Err(error) => {
                    tracing::error!(
                        target: "seeky::startup",
                        error = %error,
                        "engine open failed"
                    );
                    // An autostart launch would otherwise leave the failure
                    // hidden in the tray; surface it (R125).
                    if started_hidden {
                        tray::show_and_focus_main(&app);
                    }
                    logging::flush(Duration::from_secs(2));
                    thread_gate.set(StartupPhase::Failed);
                    return;
                }
            };
            tracing::info!(
                target: "seeky::startup",
                step = "setup.engine_open",
                elapsed_ms = step.elapsed().as_millis() as u64,
                since_run_ms = app_started.elapsed().as_millis() as u64,
            );
            // SPEC-0014 §4.8.2: the `provider-diagnostics` and `index-event`
            // channels. Additive to the frozen v1 `index-progress`/`index-health`
            // sink above, which they neither replace nor duplicate.
            engine.set_provider_event_sink(Arc::new(projections::tauri_provider_sink(app.clone())));
            projections::spawn_index_event_forwarder(&engine, app.clone());
            // SPEC-0017-R7: what this run is on, off the setup thread.
            diagnostics::spawn_startup_record(engine.clone(), data_dir.clone());
            app.manage(engine.clone());
            // The tray exists before the engine; align its Pause/Resume label
            // with the governor the engine just loaded.
            tray::refresh_pause_label(&app);
            tracing::info!(
                target: "seeky::startup",
                step = "setup.engine_ready",
                since_run_ms = app_started.elapsed().as_millis() as u64,
            );
            thread_gate.set(StartupPhase::Ready);
            spawn_post_show_activation(app, app_started, engine, started_hidden);
        });
    if let Err(error) = spawn {
        tracing::error!(
            target: "seeky::startup",
            error = %error,
            "could not spawn the engine-open thread"
        );
        gate.set(StartupPhase::Failed);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // SPEC-0017-R1: the log file is in place before Tauri and the engine.
    logging::init();
    let app_started = Instant::now();
    tracing::info!(target: "seeky::startup", step = "app.run_enter");
    let started_hidden = autostart::launched_with_autostart(std::env::args().skip(1));
    let mut builder = tauri::Builder::default();
    // Register the single-instance plugin first so secondary launches exit
    // before any other plugin or `setup()` runs, restoring the primary window
    // from the tray or taskbar instead.
    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                tray::show_and_focus_main(app);
            }))
            .plugin(autostart::plugin())
            .plugin(shortcut::plugin());
    }
    let app = builder
        .manage(tray::AppExit::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let setup_started = Instant::now();
            tracing::info!(
                target: "seeky::startup",
                step = "setup.enter",
                since_run_ms = app_started.elapsed().as_millis() as u64,
            );
            let data_dir = app.path().app_data_dir().context("resolve app data dir")?;
            // ADR-0095: register every state the frontend may touch before the
            // engine exists, so `get_started_hidden` and `await_engine_ready`
            // can answer while the engine thread is opening the store.
            let gate = StartupGate::default();
            app.manage(gate.clone());
            app.manage(autostart::StartupMode { started_hidden });
            app.manage(Arc::new(SessionRegistry::default()));
            app.manage(FirstShow::default());
            let window = app.get_webview_window("main");
            if let Some(window) = &window {
                window_geometry::record_webview_window(Point::Created, window);
            }
            // SPEC-0014-R151/R154: what the last run wrote down places the
            // window; the frontend cannot show it before setup ends.
            let step = Instant::now();
            let window_state = WindowStateFile::new(data_dir.clone());
            app.manage(MainWindow::new(window_state.load()));
            app.manage(window_state);
            if let Some(window) = &window {
                app.state::<MainWindow>().place(window);
                tracing::info!(
                    target: "seeky::startup",
                    step = "setup.window_placement",
                    elapsed_ms = step.elapsed().as_secs_f64() * 1000.0,
                );
            }
            spawn_startup_show_fallback(app.handle().clone(), app_started, started_hidden);
            // SPEC-0014-R88/R89: OS file-type icons, cached per extension.
            let step = Instant::now();
            app.manage(Arc::new(file_icon::FileTypeIcons::system()));
            tracing::info!(
                target: "seeky::startup",
                step = "setup.file_type_icons",
                elapsed_ms = step.elapsed().as_millis() as u64,
            );
            let step = Instant::now();
            tray::setup_tray(app.handle()).context("set up system tray")?;
            tracing::info!(
                target: "seeky::startup",
                step = "setup.tray",
                elapsed_ms = step.elapsed().as_millis() as u64,
            );
            let step = Instant::now();
            let shortcut_state = shortcut::setup_global_shortcut(app.handle(), data_dir.clone());
            app.manage(shortcut_state);
            tracing::info!(
                target: "seeky::startup",
                step = "setup.global_shortcut",
                elapsed_ms = step.elapsed().as_millis() as u64,
            );
            // ADR-0095: the engine opens off this thread. The window can paint
            // the startup surface as soon as the theme is applied, and the
            // frontend mounts <App> when `await_engine_ready` resolves.
            spawn_engine_open(
                app.handle().clone(),
                data_dir,
                &gate,
                app_started,
                started_hidden,
            );
            tracing::info!(
                target: "seeky::startup",
                step = "setup.done",
                setup_ms = setup_started.elapsed().as_millis() as u64,
                since_run_ms = app_started.elapsed().as_millis() as u64,
            );
            Ok(())
        })
        .on_window_event(tray::handle_window_event)
        .invoke_handler(tauri::generate_handler![
            get_status,
            add_root,
            remove_root,
            list_roots,
            set_root_watching,
            set_backend,
            probe_backend,
            start_index,
            cancel_index,
            search_documents,
            start_search,
            cancel_search,
            record_search,
            list_search_history,
            delete_search_history,
            clear_search_history,
            search_history_enabled,
            set_search_history_enabled,
            get_capabilities,
            get_document,
            preview::get_preview_context,
            preview::get_preview_info,
            preview::get_preview_page,
            preview::get_preview_page_highlights,
            preview::get_preview_markdown,
            preview::get_preview_html,
            preview::get_preview_office,
            open_document,
            open_external_link,
            projections::get_index_status,
            projections::set_index_mode,
            projections::reindex,
            projections::config_snapshot,
            projections::get_provider_diagnostics,
            projections::get_gpu_device_preferences,
            projections::reveal_document,
            projections::copy_document_file,
            projections::get_notices,
            projections::get_code_indexing,
            projections::set_code_indexing,
            projections::get_exclusions,
            projections::preview_exclusions,
            projections::set_exclusions,
            projections::get_image_ocr,
            projections::set_image_ocr,
            projections::get_reranking_enabled,
            projections::set_reranking_enabled,
            projections::get_ocr_enabled,
            projections::set_ocr_enabled,
            projections::set_provider_policy,
            projections::set_gpu_device_preference,
            projections::dismiss_webgpu_pack_offer,
            projections::reset_webgpu_pack_offer,
            projections::get_use_gpu_for_background_indexing,
            projections::set_use_gpu_for_background_indexing,
            projections::install_webgpu_pack,
            projections::remove_webgpu_pack,
            projections::benchmark_providers,
            discard_calibration,
            projections::install_reranker_pack,
            projections::remove_reranker_pack,
            first_run::plan_first_run,
            first_run::apply_first_run,
            first_run::repair_assets,
            file_icon::get_file_type_icon,
            // SPEC-0017 R6, R14, R15: the log's desktop surface.
            log_commands::log_ui_event,
            log_commands::get_diagnostics_text,
            log_commands::open_logs_folder,
            log_commands::get_detailed_logging,
            log_commands::set_detailed_logging,
            // SPEC-0014 R108-R110 / ADR-0076: global shortcut & autostart.
            shortcut::get_global_shortcut,
            shortcut::set_global_shortcut,
            autostart::get_autostart,
            autostart::set_autostart,
            autostart::get_started_hidden,
            // ADR-0095: the frontend waits here before mounting the app.
            await_engine_ready,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the tauri application");
    // SPEC-0002-R55 and ADR-0095: a normal process exit checkpoints the store
    // and writes the clean-shutdown stamp, so the next launch skips
    // quick_check. The tray's Exit and the event loop's share one shutdown.
    app.run(|app, event| {
        if matches!(
            event,
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
        ) {
            app.state::<tray::AppExit>()
                .close_once(|| tray::close_app(app));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeWindow {
        visible: Cell<bool>,
        shows: Cell<u32>,
    }

    impl StartupWindow for FakeWindow {
        fn is_visible(&self) -> bool {
            self.visible.get()
        }

        fn show(&self) {
            self.shows.set(self.shows.get() + 1);
            self.visible.set(true);
        }
    }

    // SPEC-0014-R35: the engine answers a pause at once, so a model that is
    // loading for another setting must not hold it back.
    #[test]
    fn pause_does_not_wait_for_a_settings_change() {
        use std::sync::mpsc;
        let (started, running) = mpsc::channel::<()>();
        let (release, held) = mpsc::channel::<()>();
        let slow = tauri::async_runtime::spawn(run_settings_change(
            SettingsLane::Models,
            "slow",
            move || {
                started.send(()).expect("announce");
                held.recv().map_err(|error| error.to_string())
            },
        ));
        running.recv().expect("the slow change is running");
        let (answered, answer) = mpsc::channel();
        tauri::async_runtime::spawn(async move {
            let reply = run_settings_change(SettingsLane::Mode, "pause", || Ok("paused")).await;
            answered.send(reply).expect("answer");
        });
        assert_eq!(
            answer.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(Ok("paused"))
        );
        release.send(()).expect("release");
        tauri::async_runtime::block_on(slow)
            .expect("join")
            .expect("slow change");
    }

    // The reason the lanes exist: two writes of one setting keep their order.
    #[test]
    fn changes_of_one_lane_run_one_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        let changes: Vec<_> = (0..8)
            .map(|_| {
                tauri::async_runtime::spawn(run_settings_change(
                    SettingsLane::GpuDevice,
                    "exclusive",
                    || {
                        let others = ACTIVE.fetch_add(1, Ordering::SeqCst);
                        std::thread::yield_now();
                        ACTIVE.fetch_sub(1, Ordering::SeqCst);
                        Ok(others)
                    },
                ))
            })
            .collect();
        for change in changes {
            let others = tauri::async_runtime::block_on(change).expect("join");
            assert_eq!(others, Ok(0));
        }
    }

    /// SPEC-0014-R13: a window the frontend never showed is shown by the
    /// shell fallback; one the frontend already showed is left alone.
    #[test]
    fn startup_fallback_shows_only_a_hidden_window() {
        let hidden = FakeWindow {
            visible: Cell::new(false),
            shows: Cell::new(0),
        };
        assert!(show_if_hidden(&hidden));
        assert!(hidden.visible.get());
        assert!(!show_if_hidden(&hidden));
        assert_eq!(hidden.shows.get(), 1);

        let shown = FakeWindow {
            visible: Cell::new(true),
            shows: Cell::new(0),
        };
        assert!(!show_if_hidden(&shown));
        assert_eq!(shown.shows.get(), 0);
    }

    /// SPEC-0014-R110: when launched with `--autostart`, the shell startup
    /// fallback leaves the window hidden in the system tray.
    #[test]
    fn startup_fallback_skips_show_when_started_hidden() {
        let hidden = FakeWindow {
            visible: Cell::new(false),
            shows: Cell::new(0),
        };
        assert!(!show_if_hidden_for_launch(&hidden, true));
        assert!(!hidden.visible.get());
        assert_eq!(hidden.shows.get(), 0);
    }

    /// ADR-0052 §3: a refused network root reaches the webview as a stable
    /// code it localizes; other engine errors keep their `Display` text.
    #[test]
    fn network_root_maps_to_a_stable_command_error() {
        assert_eq!(
            root_command_error(seeky_engine::EngineError::NetworkRoot),
            NETWORK_ROOT_ERROR
        );
        assert_eq!(
            root_command_error(seeky_engine::EngineError::NotFound("x".into())),
            "not found: x"
        );
    }

    /// ADR-0052: only the `\\?\C:` verbatim-disk prefix is stripped; a UNC or
    /// device path is never rewritten into a network path.
    #[cfg(windows)]
    #[test]
    fn openable_path_strips_only_the_verbatim_disk_prefix() {
        assert_eq!(
            openable_path(Path::new(r"\\?\C:\docs\a.pdf")),
            PathBuf::from(r"C:\docs\a.pdf")
        );
        for unchanged in [
            r"C:\docs\a.pdf",
            r"\\?\UNC\server\share\a.pdf",
            r"\\server\share\a.pdf",
            r"\\.\pipe\a",
        ] {
            assert_eq!(
                openable_path(Path::new(unchanged)),
                PathBuf::from(unchanged)
            );
        }
    }

    /// SPEC-0002-R7: only document formats are opened; code and unknown types
    /// are revealed instead.
    #[test]
    fn open_allowlist_reveals_code_and_unknown_types() {
        for extension in [
            "txt", "md", "markdown", "rst", "log", "pdf", "docx", "xlsx", "xls", "pptx", "csv",
            "json", "jsonl", "xml", "yaml", "yml", "toml", "html", "htm",
        ] {
            let path = Path::new("document").with_extension(extension);
            assert!(is_open_allowlisted(&path), "{extension} should open");
        }
        for extension in [
            "py", "js", "ts", "rs", "go", "java", "c", "cpp", "cs", "sh", "ps1", "sql", "exe",
            "bin", "dll", "",
        ] {
            let path = Path::new("document").with_extension(extension);
            assert!(!is_open_allowlisted(&path), "{extension} should reveal");
        }
        assert!(is_open_allowlisted(Path::new("REPORT.PDF")));
    }

    /// SPEC-0002-R6: an ID with no indexed path fails before any file action.
    #[test]
    fn unknown_document_path_opens_nothing() {
        assert!(resolve_document_path(None).is_err());
        let expected = std::env::temp_dir().join("seeky-known-document.pdf");
        assert_eq!(
            resolve_document_path(Some(expected.clone())).unwrap(),
            expected
        );
    }

    /// SPEC-0002 §5.4: a stale indexed path is rejected before any file action.
    #[test]
    fn missing_document_path_is_rejected() {
        let path =
            std::env::temp_dir().join(format!("seeky-missing-document-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(ensure_document_exists(&path).is_err());
    }

    /// SPEC-0014-R72: the shell projects an entry as the webview reads it —
    /// a decimal id, the query byte for byte, the stored filters, and the UTC
    /// timestamp — and it transforms nothing else.
    #[test]
    fn history_entry_view_keeps_the_decimal_id_and_stored_filters() {
        let filters = MetadataFilter {
            extensions: vec!["pdf".to_string()],
            min_bytes: Some(1024),
            ..MetadataFilter::default()
        };
        let entry = SearchHistoryEntry {
            id: SearchHistoryId::from_decimal("42").expect("a canonical id"),
            query: " quarterly  report ".to_string(),
            filters: filters.clone(),
            recorded_at_ms: 1_766_000_000_000,
        };
        let view = SearchHistoryEntryView::from(entry);
        assert_eq!(view.id, "42");
        assert_eq!(view.query, " quarterly  report ", "no trimming");
        assert_eq!(view.filters, HistoryFiltersView::from(filters));
        assert_eq!(view.recorded_at_ms, 1_766_000_000_000);
    }

    /// SPEC-0002 §11.4.5: an id that is not a canonical positive decimal is
    /// refused before any store call, with the engine's typed text.
    #[test]
    fn history_id_refuses_a_non_canonical_id() {
        assert_eq!(
            history_id("7").map(SearchHistoryId::to_decimal),
            Ok("7".to_string())
        );
        for text in ["", "0", "-1", "+1", "01", "1.0", "1e3", "abc"] {
            assert!(history_id(text).is_err(), "{text:?} is not a history id");
        }
    }

    /// SPEC-0014: every settings command this lane adds is on the invoke
    /// allowlist. The webview capability file and the CSP are not touched.
    #[test]
    fn settings_commands_are_on_the_invoke_allowlist() {
        let source = include_str!("lib.rs");
        for command in [
            "get_notices",
            "get_code_indexing",
            "set_code_indexing",
            "get_exclusions",
            "preview_exclusions",
            "set_exclusions",
            "get_image_ocr",
            "set_image_ocr",
            "get_reranking_enabled",
            "set_reranking_enabled",
            "get_ocr_enabled",
            "set_ocr_enabled",
            "set_provider_policy",
            "set_gpu_device_preference",
            "dismiss_webgpu_pack_offer",
            "reset_webgpu_pack_offer",
            "get_use_gpu_for_background_indexing",
            "set_use_gpu_for_background_indexing",
            "install_webgpu_pack",
            "remove_webgpu_pack",
            "benchmark_providers",
            "discard_calibration",
            "install_reranker_pack",
            "remove_reranker_pack",
            "plan_first_run",
            "apply_first_run",
            "repair_assets",
            "get_capabilities",
            "get_provider_diagnostics",
            "get_gpu_device_preferences",
            // SPEC-0014 §4.17 / R72-R77: the six search-history commands.
            "record_search",
            "list_search_history",
            "delete_search_history",
            "clear_search_history",
            "search_history_enabled",
            "set_search_history_enabled",
            // SPEC-0014 R108-R111 / ADR-0076: global shortcut & autostart.
            "get_global_shortcut",
            "set_global_shortcut",
            "get_autostart",
            "set_autostart",
            "get_started_hidden",
            "open_external_link",
        ] {
            // A command is registered when the handler list names it, either
            // through a projection module or from this file.
            assert!(
                source.contains(&format!("::{command},"))
                    || source.contains(&format!("fn {command}(")),
                "{command} is not registered"
            );
        }
        let capabilities = include_str!("../capabilities/default.json");
        assert!(!capabilities.contains("opener"));
        let config = include_str!("../tauri.conf.json");
        assert!(config.contains("default-src 'self'"));
        assert!(!config.contains("unsafe-eval"));
    }

    /// `tauri-plugin-single-instance` must be registered before every other
    /// plugin so a secondary launch hands control to the primary instance and
    /// exits before `setup()` or other plugins initialize.
    #[test]
    fn single_instance_plugin_is_registered_first() {
        let source = include_str!("lib.rs");
        let run_fn = source
            .split("pub fn run()")
            .nth(1)
            .expect("run() definition exists");
        let single_instance = run_fn
            .find("tauri_plugin_single_instance::init")
            .expect("single-instance plugin is registered");
        let opener = run_fn
            .find("tauri_plugin_opener::init")
            .expect("opener plugin is registered");
        let dialog = run_fn
            .find("tauri_plugin_dialog::init")
            .expect("dialog plugin is registered");
        assert!(single_instance < opener);
        assert!(single_instance < dialog);
    }

    #[test]
    fn external_links_resolve_only_allowlisted_project_urls() {
        let cases = [
            ("\"repository\"", "https://github.com/bgeneto/seeky"),
            ("\"website\"", "https://bgeneto.github.io/seeky/"),
            ("\"releases\"", "https://github.com/bgeneto/seeky/releases"),
            ("\"issues\"", "https://github.com/bgeneto/seeky/issues"),
            (
                "\"documentation\"",
                "https://github.com/bgeneto/seeky/tree/main/docs",
            ),
            (
                "\"license\"",
                "https://github.com/bgeneto/seeky/blob/main/LICENSE",
            ),
            ("\"author\"", "https://github.com/bgeneto"),
        ];
        for (raw, expected) in cases {
            let link: ExternalLink = serde_json::from_str(raw).expect("valid external link id");
            let url = external_link_url(link);
            assert!(url.starts_with("https://"), "must be https: {url}");
            assert_eq!(url, expected);
        }
        assert!(serde_json::from_str::<ExternalLink>("\"https://evil.example\"").is_err());
        assert!(serde_json::from_str::<ExternalLink>("\"file:///etc/passwd\"").is_err());
    }

    /// ADR-0095: the gate resolves for a waiter that starts before or after
    /// the engine thread settles, and a failure is visible to the frontend.
    #[test]
    fn startup_gate_reports_ready_and_failure() {
        let gate = StartupGate::default();
        let waiter = gate.clone();
        let handle = std::thread::spawn(move || waiter.wait());
        gate.set(StartupPhase::Ready);
        assert!(handle.join().expect("waiter thread").is_ok());
        // A late event cannot move a terminal gate.
        gate.set(StartupPhase::Failed);
        assert!(gate.wait().is_ok());

        let failed = StartupGate::default();
        failed.set(StartupPhase::Failed);
        assert!(failed.wait().is_err());
    }
}
