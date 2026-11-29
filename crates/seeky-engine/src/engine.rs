use crate::Result;
use crate::capability::{ProvisioningLink, lexical_first_capabilities};
use crate::config_snapshot::EngineConfigSnapshot;
use crate::indexer;
use crate::indexing::{
    ChangeKind as IndexChangeKind, Control, EmbedderSource, EventBus, FileChangeEvent,
    FileLaneExecutor, Governor, IndexControl, IndexerError, InstanceLock, InstanceLockError,
    Scheduler, SchedulerConfig,
};
use crate::provider::{
    ProviderEvents, ProviderRuntime, ProviderSettings, SessionDecision, backend_policy,
    cpu_only_availability, parse_policy_or_error, policy_setting, session_decision,
};
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use seeky_core::{
    Backend, CandidateDepths, CapabilityFailure, CapabilityKind, CapabilityState, DeliveryStage,
    DocId, EngineInfo, EngineStatus, EpSupplier, ExtractionService, FilterSupport,
    GovernorCeilings, HardwareProfile, IndexHealth, IndexProgress, IndexSummary, MeasurementTable,
    MetadataFilter, ProviderAvailability, ProviderDiagnostics, ProviderEvent, ProviderEventSink,
    ProviderId, ProviderKind, ProviderPolicy, ProvisionCapabilities, QueryEmbeddingProbe,
    QueryEmbeddingTiming, ReindexScope, Root, RootCoverage, RootId, SearchMode, SearchOptions,
    SearchOutcome, SearchRequest, SearchResponse, SearchTelemetry, SessionConfig, TextEmbedder,
};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
use seeky_provision::SemanticParity;
use seeky_store::{
    BackendDefaults, GenerationRecipe, ReadSnapshot, Store, StoreConfig, VectorChoice,
    VolumeDiskSpace, WriteCommand,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

macro_rules! internal {
    ($($argument:tt)*) => {
        EngineError::Internal(format!($($argument)*))
    };
}

fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

fn map_search_error(error: seeky_search::Error) -> EngineError {
    match error {
        seeky_search::Error::Storage(error) => EngineError::Storage(error),
        seeky_search::Error::Index(error) => EngineError::Storage(error.into()),
        seeky_search::Error::Internal(message) => EngineError::Internal(message),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("model unavailable: {0}")]
    ModelUnavailable(String),
    #[error("storage error: {0}")]
    Storage(#[from] seeky_store::Error),
    #[error("inference error: {0}")]
    Inference(#[from] seeky_infer::Error),
    #[error("extraction error: {0}")]
    Extraction(#[from] seeky_extract::Error),
    #[error("watcher error: {0}")]
    Watcher(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("internal error: {0}")]
    Internal(String),
    #[error("metadata unavailable: {0}")]
    MetadataUnavailable(String),
}

impl From<seeky_core::Error> for EngineError {
    fn from(error: seeky_core::Error) -> Self {
        Self::InvalidInput(error.to_string())
    }
}

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub resource_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct ResolvedEngineConfig {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    /// Model Manifest directory; a debug build may name it with
    /// `SEEKY_MODEL_DIR`, a release build never does (SPEC-0013-R22). Nothing
    /// is discovered from another installation.
    pub model_dir: Option<PathBuf>,
    /// ONNX Runtime library; a debug build may name it with `SEEKY_ORT_LIB`, a
    /// release build never does (SPEC-0013-R22). Never loaded from `PATH`.
    pub ort_lib: Option<PathBuf>,
    /// Graph-optimization cache root (`<data-dir>/cache/ort/`).
    pub cache_dir: PathBuf,
    /// PDFium bundled with the installer, resolved from the application
    /// directory (SPEC-0013-R24); `None` when no copy exists, in which case PDF
    /// extraction reports a typed `Unsupported` error and lexical search keeps
    /// working.
    pub pdfium_dll: Option<PathBuf>,
}

/// Development path overrides are compiled into debug builds only
/// (SPEC-0013-R22): a release build resolves assets from its own directories.
const DEV_PATH_OVERRIDES: bool = cfg!(debug_assertions);

impl EngineConfig {
    pub fn resolve(&self) -> Result<ResolvedEngineConfig> {
        Ok(ResolvedEngineConfig {
            db_path: self.data_dir.join("seeky.db"),
            model_dir: dev_path_override(std::env::var_os("SEEKY_MODEL_DIR"), DEV_PATH_OVERRIDES),
            ort_lib: dev_path_override(std::env::var_os("SEEKY_ORT_LIB"), DEV_PATH_OVERRIDES),
            cache_dir: self.data_dir.join("cache").join("ort"),
            pdfium_dll: resolve_pdfium(
                self.resource_dir.as_deref(),
                DEV_PATH_OVERRIDES,
                std::env::var_os("SEEKY_PDFIUM_DLL"),
            ),
            data_dir: self.data_dir.clone(),
        })
    }
}

/// A documented development override, honoured only where `allow` is true.
///
/// The value is the resolved environment value, passed in rather than read here,
/// so the release-build rule is unit-testable without mutating the process
/// environment (SPEC-0013-R22).
fn dev_path_override(value: Option<std::ffi::OsString>, allow: bool) -> Option<PathBuf> {
    if !allow {
        return None;
    }
    value.map(PathBuf::from)
}

/// PDFium's shared-library file name on this platform (SPEC-0013-R24).
///
/// Public so packaging and the installer can name the file they ship.
#[must_use]
pub fn pdfium_library_name() -> &'static str {
    if cfg!(windows) {
        "pdfium.dll"
    } else if cfg!(target_os = "macos") {
        "libpdfium.dylib"
    } else {
        "libpdfium.so"
    }
}

/// Resolve the PDFium library next to the application binary (SPEC-0013-R24).
///
/// The installer ships PDFium as a Tier-0 extraction dependency, so the library
/// is looked up under the shell-provided resource directory, never on `PATH`,
/// in the current directory, or in another application's installation. A debug
/// build may point at a copy with `SEEKY_PDFIUM_DLL`; a release build ignores
/// that override (SPEC-0013-R22). With no copy at all the result is `None` and
/// PDF extraction reports its typed error, so filename and lexical search still
/// work on a machine with no provisioned asset (SPEC-0013-R24).
fn resolve_pdfium(
    resource_dir: Option<&Path>,
    allow_overrides: bool,
    override_value: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let name = pdfium_library_name();
    if let Some(directory) = resource_dir {
        // Tauri keeps a listed bundle resource under `resources/` on Windows and
        // Linux; macOS resolves the same relative path inside `Contents/Resources`.
        for candidate in [
            directory.join("resources").join("pdfium").join(name),
            directory.join("pdfium").join(name),
            directory.join(name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    dev_path_override(override_value, allow_overrides).filter(|path| path.is_file())
}

pub trait EngineEvents: Send + Sync + 'static {
    fn index_progress(&self, progress: &IndexProgress);
    fn index_health(&self, health: &IndexHealth);
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
    /// The instance lock, released when the last engine handle drops or on
    /// `shutdown` (SPEC-0007-R13). It is kept beside `Inner` because the
    /// scheduler threads keep `Inner` alive.
    lock: Arc<Mutex<Option<InstanceLock>>>,
}

struct Inner {
    store: Store,
    engine: Arc<Mutex<Option<Arc<dyn TextEmbedder>>>>,
    backend: Arc<Mutex<Backend>>,
    watcher: Arc<WatchManager>,
    health: Arc<Mutex<IndexHealth>>,
    index_lock: Arc<Mutex<()>>,
    cancel_index: Arc<AtomicBool>,
    model_dir: Option<PathBuf>,
    ort_lib: Option<PathBuf>,
    cache_dir: PathBuf,
    pdfium_dll: Option<PathBuf>,
    db_path: PathBuf,
    events: Arc<dyn EngineEvents>,
    watch_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    test_lexical: bool,

    scheduler: Arc<Scheduler>,
    control: IndexControl,
    /// The provisioning link, when the shell attached one (SPEC-0013-R17,
    /// R18). Read on every search to gate the dense stage; replaced once at
    /// startup.
    provisioning: RwLock<Option<Arc<ProvisioningLink>>>,
    /// True while a v1 `index_path` session holds the single-flight gate; the v1
    /// health payload projects it.
    indexing: Arc<AtomicBool>,

    /// `providers.*` settings (SPEC-0012 §4.5), read at open and updated by
    /// [`Engine::set_provider_policy`].
    provider_settings: RwLock<ProviderSettings>,
    /// The engine's provider event log and the shell's diagnostics sink
    /// (SPEC-0012 §4.3). Installed on the registry as its sink.
    provider_events: Arc<ProviderEvents>,
    /// The process-scoped provider registry (SPEC-0012-R6, R7): refused
    /// providers and reported fallbacks must survive a policy change, so the
    /// engine creates it once instead of once per model load.
    provider_registry: Mutex<Option<Arc<ModelRegistry>>>,
    /// The detected hardware profile, refreshed by
    /// [`Engine::detect_hardware`] (SPEC-0012-R3, §5.2).
    provider_profile: RwLock<Option<HardwareProfile>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ChangeKind {
    Upsert,
    Remove,
}

#[derive(Clone, Debug)]
struct WatchChange {
    root_id: String,
    path: PathBuf,
    kind: ChangeKind,
}

enum WatchMessage {
    Fs { root_id: String, event: Event },
    Error { root_id: String, message: String },
    Shutdown,
}

struct WatchManager {
    watchers: Mutex<HashMap<String, RecommendedWatcher>>,
    tx: Sender<WatchMessage>,
    pending: Arc<AtomicUsize>,
}

impl WatchManager {
    fn new(tx: Sender<WatchMessage>) -> Self {
        Self {
            watchers: Mutex::new(HashMap::new()),
            tx,
            pending: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn start(&self, root: &Root) -> Result<()> {
        if !root.watch_enabled {
            return Ok(());
        }
        let mut watchers = self
            .watchers
            .lock()
            .map_err(|_| internal!("watcher lock poisoned"))?;
        if watchers.contains_key(&root.id) {
            return Ok(());
        }

        let tx = self.tx.clone();
        let pending = self.pending.clone();
        let root_id = root.id.clone();
        let root_id_for_error = root_id.clone();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<Event>| match result {
                Ok(event) => {
                    pending.fetch_add(1, Ordering::Relaxed);
                    let _ = tx.send(WatchMessage::Fs {
                        root_id: root_id.clone(),
                        event,
                    });
                }
                Err(err) => {
                    let _ = tx.send(WatchMessage::Error {
                        root_id: root_id_for_error.clone(),
                        message: err.to_string(),
                    });
                }
            })
            .map_err(|error| EngineError::Watcher(format!("create filesystem watcher: {error}")))?;
        watcher
            .watch(Path::new(&root.path), RecursiveMode::Recursive)
            .map_err(|error| EngineError::Watcher(format!("watch {}: {error}", root.path)))?;
        watchers.insert(root.id.clone(), watcher);
        Ok(())
    }

    fn stop(&self, root_id: &str) {
        if let Ok(mut watchers) = self.watchers.lock() {
            watchers.remove(root_id);
        }
    }

    fn stop_all(&self) {
        if let Ok(mut watchers) = self.watchers.lock() {
            watchers.clear();
        }
    }

    fn count(&self) -> usize {
        self.watchers
            .lock()
            .map(|watchers| watchers.len())
            .unwrap_or(0)
    }
}

fn backend_from_state(state: &Inner) -> Result<Backend> {
    Ok(*state
        .backend
        .lock()
        .map_err(|_| internal!("backend lock poisoned"))?)
}

/// The configured provider policy: the `providers.policy` setting when the
/// shell wrote one, otherwise the v1 backend selector (SPEC-0012 §4.5, R12).
fn effective_policy(state: &Inner, backend: Backend) -> ProviderPolicy {
    state.provider_settings.read().map_or_else(
        |_| backend_policy(backend),
        |settings| settings.policy_for(backend),
    )
}

fn session_config_for(policy: ProviderPolicy) -> SessionConfig {
    SessionConfig {
        provider_policy: policy,
        ..SessionConfig::default()
    }
}

/// Identity of the provider a backend selects, for a parity-failure reason
/// (SPEC-0013-R21). Auto resolves to CPU until an accelerator is validated
/// (ADR-0016, ADR-0025).
fn provider_id(backend: Backend) -> ProviderId {
    let kind = match backend {
        Backend::Auto | Backend::Cpu => ProviderKind::Cpu,
        Backend::Cuda => ProviderKind::Cuda,
        Backend::Npu => ProviderKind::OpenVino,
    };
    ProviderId {
        kind,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

fn provisioning(state: &Inner) -> Option<Arc<ProvisioningLink>> {
    state.provisioning.read().ok().and_then(|link| link.clone())
}

/// The current capability value (SPEC-0013-R17, R18).
///
/// Without a provisioner the engine reports the install-time truth: filename
/// and lexical search are ready, and everything that needs an asset is not.
fn capabilities_of(state: &Inner) -> ProvisionCapabilities {
    provisioning(state).map_or_else(lexical_first_capabilities, |link| link.capabilities())
}

/// Whether the semantic capability is `Ready`. With no provisioner attached
/// there is no capability model to consult, so the loaded-model checks alone
/// decide (the as-built development mode).
fn semantic_ready(state: &Inner) -> bool {
    provisioning(state).is_none_or(|link| link.capabilities().is_ready(CapabilityKind::Semantic))
}

/// Whether the loaded model is the one the active generation's recipe names
/// (SPEC-0013-R20). A different model, variant, or embedding space never
/// serves a dense query.
fn dense_space_matches(state: &Inner, snapshot: &ReadSnapshot) -> bool {
    let Ok(slot) = state.engine.lock() else {
        return false;
    };
    let Some(embedder) = slot.as_ref() else {
        return false;
    };
    crate::capability::model_matches_generation(embedder.descriptor(), snapshot.text())
}

/// Tell the provisioner what parity-on-load found, so the capability follows
/// the model that is actually serving (SPEC-0005-R17, SPEC-0013-R17, R21).
fn report_semantic_parity(state: &Inner, backend: Backend, passed: bool) {
    let Some(link) = provisioning(state) else {
        return;
    };
    if passed {
        link.report_semantic_parity(SemanticParity::Passed);
        return;
    }
    // Nothing installed is `Unavailable`, not a failure: only an installed set
    // that cannot activate turns into `Failed`.
    if link.capabilities().state(CapabilityKind::Semantic) == &CapabilityState::Unavailable {
        return;
    }
    link.report_semantic_parity(SemanticParity::Failed(CapabilityFailure::ParityRejected {
        provider: provider_id(backend),
    }));
}

/// The process-scoped provider registry (SPEC-0012 §4.3, R6, R7).
///
/// The registry is created once because its refused-provider and
/// reported-fallback sets are process state: recreating it on every model load
/// would re-report events and retry a provider the process already refused.
/// The engine's [`ProviderEvents`] is installed as its sink before detection
/// runs, so the shell sees every event from the first probe on.
fn provider_registry(state: &Inner) -> Result<Arc<ModelRegistry>> {
    if let Ok(slot) = state.provider_registry.lock()
        && let Some(registry) = slot.as_ref()
    {
        return Ok(Arc::clone(registry));
    }
    let ort_lib = state.ort_lib.as_ref().ok_or_else(|| {
        EngineError::ModelUnavailable("ONNX Runtime not configured; set SEEKY_ORT_LIB".into())
    })?;
    let registry = Arc::new(ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort_lib.clone(),
            cache_dir: state.cache_dir.clone(),
        },
        Arc::new(seeky_core::NoopEventSink),
    )?);
    registry
        .set_provider_event_sink(Arc::clone(&state.provider_events) as Arc<dyn ProviderEventSink>);
    // SPEC-0012-R3, §5.2: probe once when the provider layer comes up. A failed
    // or timed-out field is `Unknown`; it never aborts the load.
    let profile = registry.detect_hardware();
    if let Ok(mut slot) = state.provider_profile.write() {
        *slot = Some(profile);
    }
    let mut slot = state
        .provider_registry
        .lock()
        .map_err(|_| internal!("provider registry lock poisoned"))?;
    if let Some(existing) = slot.as_ref() {
        return Ok(Arc::clone(existing));
    }
    *slot = Some(Arc::clone(&registry));
    Ok(registry)
}

/// The cached hardware profile, if detection has run (SPEC-0012-R3).
fn provider_profile(state: &Inner) -> Option<HardwareProfile> {
    state
        .provider_profile
        .read()
        .ok()
        .and_then(|slot| slot.clone())
}

/// One provider view for a selection call: profile, availability, measurements.
struct ProviderSnapshot {
    profile: Option<HardwareProfile>,
    availability: Vec<ProviderAvailability>,
    measurements: MeasurementTable,
}

/// Build the provider view for one decision.
///
/// Without a provider registry the honest answer is the CPU-only install-time
/// truth: no measured accelerator exists, so `Auto` stays on CPU
/// (SPEC-0012-R4).
fn provider_snapshot(state: &Inner, registry: Option<&Arc<ModelRegistry>>) -> ProviderSnapshot {
    let Some(registry) = registry else {
        return ProviderSnapshot {
            profile: provider_profile(state),
            availability: cpu_only_availability(),
            measurements: MeasurementTable::empty(),
        };
    };
    let profile = provider_profile(state).unwrap_or_else(|| {
        let profile = registry.detect_hardware();
        if let Ok(mut slot) = state.provider_profile.write() {
            *slot = Some(profile.clone());
        }
        profile
    });
    ProviderSnapshot {
        profile: Some(profile),
        availability: registry.provider_availability(),
        measurements: registry.provider_measurements(),
    }
}

/// Resolve the provider policy for a component about to be loaded
/// (SPEC-0012-R4, R8, R9, R12).
fn session_decision_for(
    state: &Inner,
    registry: &Arc<ModelRegistry>,
    settings: &ProviderSettings,
    backend: Backend,
    model_revision: &str,
    variant_id: &str,
) -> SessionDecision {
    let snapshot = provider_snapshot(state, Some(registry));
    let governor_status = state.control.mode();
    let runtime = ProviderRuntime {
        profile: snapshot.profile.as_ref(),
        availability: &snapshot.availability,
        measurements: &snapshot.measurements,
        governor: governor_status.hint(),
    };
    // A paused governor does not run indexing, so it does not select for it
    // (SPEC-0012-R9, §5.3).
    let indexing_running = governor_status.mode != seeky_core::GovernorMode::Paused;
    session_decision(
        &runtime,
        settings,
        settings.policy_for(backend),
        model_revision,
        variant_id,
        indexing_running,
    )
}

/// Report the engine-side refusals that kept a component on CPU (SPEC-0012-R11).
fn report_provider_refusals(state: &Inner, decision: &SessionDecision) {
    for (provider, reason) in &decision.refusals {
        state.provider_events.emit_refusal_once(*provider, *reason);
    }
}

fn ensure_engine(state: &Inner) -> Result<()> {
    let mut slot = state
        .engine
        .lock()
        .map_err(|_| internal!("engine lock poisoned"))?;
    if slot.is_some() {
        return Ok(());
    }
    let model_dir = state.model_dir.as_ref().ok_or_else(|| {
        EngineError::ModelUnavailable("no model manifest configured; set SEEKY_MODEL_DIR".into())
    })?;
    let registry = provider_registry(state)?;
    let manifest = registry.inspect_manifest(model_dir, false)?;
    let backend = backend_from_state(state)?;
    let settings = state
        .provider_settings
        .read()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    let revision = manifest.manifest().revision.clone();
    let variant_id = manifest
        .text_component()
        .and_then(|component| component.variants.first())
        .map(|variant| variant.variant_id.clone())
        .unwrap_or_default();
    let decision =
        session_decision_for(state, &registry, &settings, backend, &revision, &variant_id);
    report_provider_refusals(state, &decision);
    let embedder =
        match registry.load_text_embedder(&manifest, &session_config_for(decision.policy)) {
            Ok(embedder) => embedder,
            Err(error) => {
                // Parity-on-load rejected the installed assets (SPEC-0005-R17):
                // the semantic capability becomes `Failed` and keeps lexical search
                // (SPEC-0013-R17, R21).
                report_semantic_parity(state, backend, false);
                return Err(error.into());
            }
        };
    let descriptor = embedder.descriptor().clone();
    *slot = Some(embedder);
    drop(slot);
    ensure_semantic_generation(&state.store, &descriptor)?;
    // A restart with a `building` generation resumes it rather than starting
    // over, and fills only what is still missing (SPEC-0006-R38).
    crate::generations::resume_build(&state.store)?;
    // Only now can a dense query be answered, so only now does the capability
    // flip to `Ready` (one event; SPEC-0013-R18).
    report_semantic_parity(state, backend, true);
    Ok(())
}

/// Start the text channel's semantic generation for this model space.
///
/// This is the lexical-only to first-model transition of SPEC-0006 section
/// 5.3; the full promotion rules are WP-3.7.
fn ensure_semantic_generation(
    store: &Store,
    descriptor: &seeky_core::ActiveModelDescriptor,
) -> Result<()> {
    let Some(space) = descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION) else {
        return Ok(());
    };
    let defaults = BackendDefaults::default();
    let recipe = GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: seeky_core::ChannelId::text(),
        space: Some(space),
        chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: seeky_core::Modality::Text,
            backend: defaults.vector,
            encoding: "f32le".to_string(),
            metric: seeky_core::Metric::Dot,
        }],
    };
    store.ensure_text_generation(recipe)?;
    Ok(())
}

fn engine_info(embedder: &dyn TextEmbedder) -> EngineInfo {
    let descriptor = embedder.descriptor();
    EngineInfo {
        backend: descriptor.provider.label().to_ascii_uppercase(),
        model: format!("{} · {}", descriptor.id, descriptor.variant_id),
        device: format!("ONNX Runtime · {}", descriptor.provider.label()),
        detail: format!("{}-d", descriptor.dimension.unwrap_or(0)),
    }
}

fn disable_watching(state: &Inner, root_id: &str) -> Result<()> {
    state
        .store
        .writer()
        .submit(WriteCommand::SetRootWatching {
            id: root_id.to_string(),
            enabled: false,
        })?
        .wait()?;
    Ok(())
}

fn update_health(state: &Inner, update: impl FnOnce(&mut IndexHealth)) {
    let Ok(mut health) = state.health.lock() else {
        return;
    };
    update(&mut health);
    // R14 projection: the health counters come from the scheduler status, never
    // from a second bookkeeping path.
    let status = state.control.status();
    health.pending = status
        .lanes
        .iter()
        .map(|lane| usize::try_from(lane.pending).unwrap_or(usize::MAX))
        .fold(0usize, usize::saturating_add);
    health.indexing = state.indexing.load(Ordering::SeqCst);
    health.watched_roots = state.watcher.count();
    health.watching = health.watched_roots > 0;
    let payload = health.clone();
    drop(health);
    state.events.index_health(&payload);
}

fn status_of(state: &Inner) -> Result<EngineStatus> {
    let snapshot = state.store.read()?;
    let roots = snapshot.list_roots()?;
    let counts = snapshot.counts()?;
    drop(snapshot);
    let backend = backend_from_state(state)?;
    let engine = state
        .engine
        .lock()
        .map_err(|_| internal!("engine lock poisoned"))?
        .as_ref()
        .map(|engine| engine_info(engine.as_ref()));
    let available = vec!["cpu".to_string()];
    let mut health = state
        .health
        .lock()
        .map_err(|_| internal!("health lock poisoned"))?
        .clone();
    let status = state.control.status();
    health.pending = status
        .lanes
        .iter()
        .map(|lane| usize::try_from(lane.pending).unwrap_or(usize::MAX))
        .fold(0usize, usize::saturating_add);
    health.indexing = state.indexing.load(Ordering::SeqCst);
    health.watched_roots = state.watcher.count();
    health.watching = health.watched_roots > 0;
    Ok(EngineStatus {
        roots,
        counts,
        backend: backend.label().to_ascii_lowercase(),
        backend_label: engine
            .as_ref()
            .map(|engine| engine.backend.clone())
            .unwrap_or_else(|| backend.label().to_string()),
        available_backends: available,
        engine,
        model_root: state
            .model_dir
            .as_ref()
            .map(|path| path.to_string_lossy().to_string()),
        npu_model: String::new(),
        pdfium: state
            .pdfium_dll
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        db_path: state.db_path.to_string_lossy().to_string(),
        model_ready: state.model_dir.is_some(),
        health,
    })
}

impl Engine {
    #[allow(clippy::needless_pass_by_value)] // SPEC-0002 section 4.2 takes the config by value
    pub fn open(config: EngineConfig, events: Arc<dyn EngineEvents>) -> Result<Engine> {
        Self::open_resolved(config.resolve()?, events, false, None)
    }

    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // matches the production constructor
    pub fn open_lexical_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
    ) -> Result<Engine> {
        Self::open_lexical(config, events)
    }

    /// Open a lexical-only engine: no semantic model, PDFium disabled.
    ///
    /// This is the supported headless lexical mode used by `seeky-bench` and by
    /// hardware-free tests. It is additive and does not change `open`.
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_lexical(config: EngineConfig, events: Arc<dyn EngineEvents>) -> Result<Engine> {
        let mut resolved = config.resolve()?;
        resolved.model_dir = None;
        resolved.ort_lib = None;
        resolved.pdfium_dll = None;
        Self::open_resolved(resolved, events, true, None)
    }

    /// Inject a deterministic embedder for hardware-free tests.
    ///
    /// The embedder and its semantic generation are installed **before** the
    /// scheduler starts, so a pending semantic job can never be claimed while
    /// the slot is still empty (which would defer it with `ModelUnavailable`
    /// and reorder it behind later work).
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_embedder_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        embedder: Arc<dyn TextEmbedder>,
    ) -> Result<Engine> {
        Self::open_resolved(config.resolve()?, events, false, Some(embedder))
    }

    /// Override the manifest directory for tests that need a controlled model.
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_model_root_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        model_dir: Option<PathBuf>,
    ) -> Result<Engine> {
        let mut resolved = config.resolve()?;
        resolved.model_dir = model_dir;
        Self::open_resolved(resolved, events, false, None)
    }

    /// Override manifest and ORT library paths without touching the process
    /// environment (used by the SPEC-0005-R19 golden fixture).
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_paths_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        model_dir: Option<PathBuf>,
        ort_lib: Option<PathBuf>,
    ) -> Result<Engine> {
        let mut resolved = config.resolve()?;
        resolved.model_dir = model_dir;
        resolved.ort_lib = ort_lib;
        Self::open_resolved(resolved, events, false, None)
    }

    fn open_resolved(
        config: ResolvedEngineConfig,
        events: Arc<dyn EngineEvents>,
        test_lexical: bool,
        injected_embedder: Option<Arc<dyn TextEmbedder>>,
    ) -> Result<Engine> {
        std::fs::create_dir_all(&config.data_dir).ok();
        // R13: the instance lock is taken before the store is opened, so a
        // refused open creates nothing but the lock file.
        std::fs::create_dir_all(&config.data_dir).ok();
        let instance_lock =
            InstanceLock::acquire(&config.data_dir).map_err(|error| map_lock_error(&error))?;
        let store = Store::open(
            StoreConfig::new(config.data_dir.clone()),
            Arc::new(VolumeDiskSpace::new(config.data_dir.clone())),
        )?;
        // A test-injected embedder and its semantic generation are in place
        // before the lanes start, so no pending job is claimed against an empty
        // slot (which would defer it with `ModelUnavailable`).
        if let Some(embedder) = &injected_embedder {
            ensure_semantic_generation(&store, embedder.descriptor())?;
            // A build that a previous run left behind resumes here (R38).
            crate::generations::resume_build(&store)?;
        }
        let (backend, provider_settings, last_indexed, roots, start_paused, code_indexing) = {
            let snapshot = store.read()?;
            let backend = snapshot
                .get_setting("backend")?
                .and_then(|value| Backend::parse(&value).ok())
                .unwrap_or(Backend::Auto);
            let provider_settings =
                ProviderSettings::from_lookup(|key| snapshot.get_setting(key).ok().flatten());
            let last_indexed = snapshot.last_indexed_at().unwrap_or(None);
            let roots = snapshot.list_roots().unwrap_or_default();
            // `index.paused` is a boolean user setting, never a mode string
            // (SPEC-0007-R1, §4.7).
            let start_paused = snapshot
                .get_setting("index.paused")?
                .is_some_and(|value| value == "1" || value == "true");
            // ADR-0024: source code is indexed only when the user opts in.
            let code_indexing = snapshot
                .get_setting("index.code_indexing")?
                .is_some_and(|value| value == "1" || value == "true");
            (
                backend,
                provider_settings,
                last_indexed,
                roots,
                start_paused,
                code_indexing,
            )
        };
        let (watch_tx, watch_rx) = mpsc::channel();
        let watcher = Arc::new(WatchManager::new(watch_tx));
        let health = Arc::new(Mutex::new(IndexHealth {
            last_indexed_at: last_indexed,
            ..IndexHealth::default()
        }));
        let engine_slot: Arc<Mutex<Option<Arc<dyn TextEmbedder>>>> =
            Arc::new(Mutex::new(injected_embedder));
        let events_bus = Arc::new(EventBus::default());
        let control_channel = Control::new();
        // The benchmark chunking profile is read once, before any file work, so
        // a mistyped profile fails the open instead of the index (WP-2.10). A
        // structured plan needs blocks, so it runs behind the hardened seam
        // with the in-process extractor rather than the as-built text façade.
        let chunk_plan = crate::chunker::resolve_plan(
            std::env::var(crate::chunker::PROFILE_ENV).ok().as_deref(),
        )?;
        let extraction: Arc<dyn ExtractionService> = if chunk_plan.is_some() {
            Arc::new(match config.pdfium_dll.clone() {
                Some(pdfium) => seeky_extract::InProcessExtraction::with_pdfium(pdfium),
                None => seeky_extract::InProcessExtraction::new(),
            })
        } else {
            Arc::new(crate::extraction::AsBuiltExtraction::new(
                config.pdfium_dll.clone(),
            ))
        };
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            Arc::new(crate::indexing::CpuOnlyProvider),
            events_bus.clone(),
            control_channel.clone(),
            Arc::new(crate::indexing::SystemClock),
            start_paused,
        );
        let embedder_source: EmbedderSource = {
            let slot = engine_slot.clone();
            Arc::new(move || slot.lock().ok().and_then(|slot| slot.clone()))
        };
        let metrics = Arc::new(crate::indexing::IndexMetrics::default());
        let scheduler_config = SchedulerConfig::default();
        let reconcile = crate::indexing::ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events_bus.clone(),
            Arc::new(crate::indexing::SystemClock),
            scheduler_config.reconcile,
            code_indexing,
        );
        let scheduler = Arc::new(Scheduler::start(
            store.clone(),
            governor.clone(),
            Arc::new(FileLaneExecutor::new(
                store.clone(),
                embedder_source,
                governor.clone(),
                metrics.clone(),
                Arc::new(crate::extraction::GuardedExtraction::new(
                    extraction,
                    Arc::new(crate::indexing::SystemClock),
                    Arc::new(crate::extraction::ProcessMemory),
                )),
                test_lexical,
                chunk_plan,
                control_channel.clone(),
            )),
            events_bus.clone(),
            control_channel,
            Arc::new(crate::indexing::SystemClock),
            scheduler_config,
            code_indexing,
            metrics,
            Arc::new(crate::indexing::UnknownMemory),
            reconcile,
        ));
        let control = IndexControl::new(scheduler.clone(), governor, store.clone());
        let inner = Arc::new(Inner {
            store,
            engine: engine_slot,
            backend: Arc::new(Mutex::new(backend)),
            watcher,
            health,
            index_lock: Arc::new(Mutex::new(())),
            cancel_index: Arc::new(AtomicBool::new(false)),
            model_dir: config.model_dir,
            ort_lib: config.ort_lib,
            cache_dir: config.cache_dir,
            pdfium_dll: config.pdfium_dll,
            db_path: config.db_path,
            events,
            watch_worker: Mutex::new(None),
            test_lexical,
            scheduler,
            control,
            provisioning: RwLock::new(None),
            indexing: Arc::new(AtomicBool::new(false)),
            provider_settings: RwLock::new(provider_settings),
            provider_events: Arc::new(ProviderEvents::default()),
            provider_registry: Mutex::new(None),
            provider_profile: RwLock::new(None),
        });
        let engine = Engine {
            inner,
            lock: Arc::new(Mutex::new(Some(instance_lock))),
        };
        let worker = spawn_watch_worker(engine.inner.clone(), watch_rx)?;
        *engine
            .inner
            .watch_worker
            .lock()
            .map_err(|_| internal!("watch worker lock poisoned"))? = Some(worker);

        let mut watcher_errors = Vec::new();
        let mut has_roots = false;
        for root in roots {
            has_roots = true;
            if root.watch_enabled
                && let Err(err) = engine.inner.watcher.start(&root)
            {
                watcher_errors.push(format!("{}: {err}", root.path));
                let _ = disable_watching(&engine.inner, &root.id);
            }
        }
        update_health(&engine.inner, |health| {
            health.last_message = Some(if watcher_errors.is_empty() {
                "Watcher ready".into()
            } else {
                "Some folders could not be watched".into()
            });
            if let Some(error) = watcher_errors.first() {
                health.last_error = Some(error.clone());
                health.details = watcher_errors.iter().take(12).cloned().collect();
            }
        });
        // SPEC-0007-R27: reconcile the filesystem against the committed
        // signatures on every open; the walk runs off the caller's thread so
        // `Engine::open` stays cheap. A paused governor defers it to resume.
        if has_roots {
            engine
                .inner
                .scheduler
                .start_reconcile(crate::indexing::ReconcileScope::All);
        }
        Ok(engine)
    }

    pub fn status(&self) -> Result<EngineStatus> {
        status_of(&self.inner)
    }

    /// The indexing control surface (SPEC-0007 §4.5).
    ///
    /// Phase 3 adds no public `Engine` method and no `EngineError` variant: the
    /// surface lives on `IndexControl` inside `seeky-engine` (F4 option b). This
    /// hidden accessor exists so workspace tests can assert the status snapshot
    /// and the mode matrix without publishing the surface on `Engine`.
    #[doc(hidden)]
    #[must_use]
    pub fn index_control(&self) -> IndexControl {
        self.inner.control.clone()
    }

    /// Submit one change as the watcher would, for tests that need a
    /// deterministic removal or change without waiting for a filesystem event.
    #[doc(hidden)]
    pub fn submit_index_change_for_test(&self, change: FileChangeEvent) {
        self.inner.scheduler.submit(change);
    }

    /// Install a model and request its generation, as a model swap does
    /// (SPEC-0006-R40). Hidden: the public model-selection API is SPEC-0002 v2.
    ///
    /// The request is a no-op when the active generation already records the
    /// same space, which is why a provider or precision change inside one
    /// parity group never starts a rebuild.
    #[doc(hidden)]
    pub fn install_embedder_for_test(&self, embedder: Arc<dyn TextEmbedder>) -> Result<()> {
        let descriptor = embedder.descriptor().clone();
        *self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))? = Some(embedder);
        ensure_semantic_generation(&self.inner.store, &descriptor)?;
        crate::generations::resume_build(&self.inner.store)?;
        Ok(())
    }

    /// Per-channel generation status, for the WP-3.7 lifecycle tests.
    #[doc(hidden)]
    pub fn generation_status_for_test(&self) -> Result<Vec<seeky_store::GenerationStatus>> {
        Ok(self.inner.store.generation_status()?)
    }

    /// Promote the building generation when its build is complete (R35).
    #[doc(hidden)]
    pub fn promote_generation_for_test(&self) -> Result<Option<seeky_core::GenerationId>> {
        crate::generations::try_promote(&self.inner.store)
    }

    /// Attach the provisioning link the shell built (SPEC-0013-R17, R18).
    ///
    /// Additive internal surface: no v1 method, `EngineStatus` field, or
    /// `EngineEvents` method changes. The shell creates one
    /// [`ProvisioningLink`], hands its sink to the provisioner, and attaches
    /// the open provisioner and then the link here.
    #[doc(hidden)]
    pub fn attach_provisioning(&self, link: Arc<ProvisioningLink>) {
        match self.inner.provisioning.write() {
            Ok(mut slot) => *slot = Some(link),
            Err(_) => tracing::warn!("provisioning link lock poisoned"),
        }
    }

    /// The current capability value (SPEC-0013-R17, R18).
    ///
    /// Additive internal surface for the app's provisioning status; the public
    /// engine-level `Capabilities` accessor is API v2 (SPEC-0013-R31). Without
    /// an attached provisioner this reports filename and lexical `Ready` and
    /// everything else `Unavailable`.
    #[doc(hidden)]
    #[must_use]
    pub fn capabilities(&self) -> ProvisionCapabilities {
        capabilities_of(&self.inner)
    }

    /// Install the shell's provider diagnostics sink (SPEC-0012 §4.3).
    ///
    /// Additive internal surface: it is not a v1 Tauri event and changes no
    /// `EngineEvents` method. The sink receives every `ProviderEvent` the
    /// provider layer emits; a caller that cannot subscribe polls
    /// [`Engine::provider_diagnostics`].
    #[doc(hidden)]
    pub fn set_provider_event_sink(&self, sink: Arc<dyn ProviderEventSink>) {
        self.inner.provider_events.install(sink);
        if let Some(registry) = self
            .inner
            .provider_registry
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            registry.set_provider_event_sink(
                Arc::clone(&self.inner.provider_events) as Arc<dyn ProviderEventSink>
            );
        }
    }

    /// The versioned provider diagnostics (SPEC-0012 §4.3, R11).
    ///
    /// Bounded to [`crate::MAX_RETAINED_PROVIDER_EVENTS`] newest events.
    #[doc(hidden)]
    #[must_use]
    pub fn provider_diagnostics(&self) -> ProviderDiagnostics {
        self.inner.provider_events.diagnostics()
    }

    /// Probe the hardware profile in-process and refresh the cached one
    /// (SPEC-0012-R3, §5.2).
    ///
    /// Detection reads device APIs only: no user file, no network, no asset
    /// download, and no index build.
    ///
    /// # Errors
    ///
    /// `ModelUnavailable` when no ONNX Runtime is configured, because the
    /// provider layer owns the probe.
    #[doc(hidden)]
    pub fn detect_hardware(&self) -> Result<HardwareProfile> {
        let registry = provider_registry(&self.inner)?;
        let profile = registry.detect_hardware();
        if let Ok(mut slot) = self.inner.provider_profile.write() {
            *slot = Some(profile.clone());
        }
        Ok(profile)
    }

    /// Providers this process can currently offer (SPEC-0012 §4.2).
    ///
    /// Without a configured runtime this is the CPU baseline, which is also
    /// what `Auto` uses while nothing has been measured (R4).
    #[doc(hidden)]
    #[must_use]
    pub fn provider_availability(&self) -> Vec<ProviderAvailability> {
        match provider_registry(&self.inner) {
            Ok(registry) => registry.provider_availability(),
            Err(_) => cpu_only_availability(),
        }
    }

    /// The persisted measurement table (SPEC-0012-R5).
    #[doc(hidden)]
    #[must_use]
    pub fn provider_measurements(&self) -> MeasurementTable {
        match provider_registry(&self.inner) {
            Ok(registry) => registry.provider_measurements(),
            Err(_) => MeasurementTable::empty(),
        }
    }

    /// The effective `providers.*` configuration (SPEC-0012 §4.5).
    #[doc(hidden)]
    #[must_use]
    pub fn provider_settings(&self) -> ProviderSettings {
        self.inner
            .provider_settings
            .read()
            .map(|settings| settings.clone())
            .unwrap_or_default()
    }

    /// Change the provider policy; it applies to sessions created afterwards
    /// without a restart (SPEC-0012-R12).
    ///
    /// Additive internal surface for the SPEC-0014 / WP-7.6 provider control.
    #[doc(hidden)]
    pub fn set_provider_policy(&self, policy: ProviderPolicy) -> Result<EngineStatus> {
        self.inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                crate::provider::KEY_POLICY.to_string(),
                policy_setting(policy).to_string(),
            )]))?
            .wait()?;
        if let Ok(mut settings) = self.inner.provider_settings.write() {
            settings.policy = Some(policy);
        }
        *self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))? = None;
        self.status()
    }

    /// Change the provider policy from its setting string
    /// (`auto`, `cpu`, or a provider name).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a name this build does not know.
    #[doc(hidden)]
    pub fn set_provider_policy_from_str(&self, policy: &str) -> Result<EngineStatus> {
        self.set_provider_policy(parse_policy_or_error(policy)?)
    }

    /// Feed one event through the engine's forwarding surface (tests only).
    #[doc(hidden)]
    pub fn emit_provider_event_for_test(&self, event: &ProviderEvent) {
        self.inner.provider_events.emit(event.clone());
    }

    /// Semantic coverage per root of the active generation (SPEC-0013-R19).
    ///
    /// Exact counts from the store; `1.0` for a root with nothing to embed,
    /// `0.0` with no generation (a reading, not an error).
    ///
    /// # Errors
    ///
    /// A typed store read failure.
    #[doc(hidden)]
    pub fn semantic_coverage(&self) -> Result<Vec<RootCoverage>> {
        Ok(self.inner.store.root_coverage()?)
    }

    pub fn add_root(&self, path: &Path) -> Result<Root> {
        let canonical = std::fs::canonicalize(path)?;
        let path = canonical
            .to_str()
            .ok_or_else(|| EngineError::InvalidInput("root path is not UTF-8".into()))?;
        self.inner
            .store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: path.to_string(),
            })?
            .wait()?;
        let mut root = {
            let snapshot = self.inner.store.read()?;
            snapshot
                .get_root_by_path(path)?
                .ok_or_else(|| EngineError::NotFound("folder not found".into()))?
        };

        if root.watch_enabled
            && let Err(err) = self.inner.watcher.start(&root)
        {
            let _ = disable_watching(&self.inner, &root.id);
            root.watch_enabled = false;
            update_health(&self.inner, |health| {
                health.last_error = Some(format!("watching {}: {err}", root.path));
            });
        }
        update_health(&self.inner, |_| {});
        Ok(root)
    }

    pub fn remove_root(&self, id: &RootId) -> Result<()> {
        self.inner.watcher.stop(id);
        self.inner
            .store
            .writer()
            .submit(WriteCommand::RemoveRoot { id: id.clone() })?
            .wait()?;
        update_health(&self.inner, |_| {});
        Ok(())
    }

    pub fn list_roots(&self) -> Result<Vec<Root>> {
        let snapshot = self.inner.store.read()?;
        Ok(snapshot.list_roots()?)
    }

    pub fn set_root_watching(&self, id: &RootId, enabled: bool) -> Result<Root> {
        self.inner
            .store
            .writer()
            .submit(WriteCommand::SetRootWatching {
                id: id.clone(),
                enabled,
            })?
            .wait()?;
        let root = {
            let snapshot = self.inner.store.read()?;
            snapshot
                .get_root(id)?
                .ok_or_else(|| EngineError::NotFound("folder not found".into()))?
        };

        if enabled {
            if let Err(err) = self.inner.watcher.start(&root) {
                let _ = disable_watching(&self.inner, id);
                update_health(&self.inner, |health| {
                    health.last_error = Some(format!("watching {}: {err}", root.path));
                });
                return Err(err);
            }
            // SPEC-0007-R27: a watched root that resumes reconciles.
            self.inner
                .scheduler
                .start_reconcile(crate::indexing::ReconcileScope::Root(id.clone()));
        } else {
            self.inner.watcher.stop(id);
        }
        update_health(&self.inner, |_| {});
        let snapshot = self.inner.store.read()?;
        snapshot
            .get_root(id)?
            .ok_or_else(|| EngineError::NotFound("folder not found".into()))
    }

    pub fn set_backend(&self, backend: Backend) -> Result<EngineStatus> {
        self.select_backend(backend, &backend.label().to_ascii_lowercase())
    }

    pub fn set_backend_from_str(&self, backend: &str) -> Result<EngineStatus> {
        let parsed = Backend::parse(backend)?;
        self.select_backend(parsed, backend)
    }

    fn select_backend(&self, backend: Backend, setting: &str) -> Result<EngineStatus> {
        *self
            .inner
            .backend
            .lock()
            .map_err(|_| internal!("backend lock poisoned"))? = backend;
        *self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))? = None;
        // SPEC-0012 §4.5: one provider-policy value stays authoritative, so the
        // v1 selector writes `providers.policy` too; a later
        // `set_provider_policy` simply overwrites it.
        let policy = backend_policy(backend);
        if let Ok(mut settings) = self.inner.provider_settings.write() {
            settings.policy = Some(policy);
        }
        self.inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![
                ("backend".to_string(), setting.to_string()),
                (
                    crate::provider::KEY_POLICY.to_string(),
                    policy_setting(policy).to_string(),
                ),
            ]))?
            .wait()?;
        self.status()
    }

    pub fn probe_backend(&self, backend: Backend) -> Result<EngineInfo> {
        self.select_backend(backend, &backend.label().to_ascii_lowercase())?;
        self.probe_selected_backend()
    }

    pub fn probe_backend_from_str(&self, backend: &str) -> Result<EngineInfo> {
        let parsed = Backend::parse(backend)?;
        self.select_backend(parsed, backend)?;
        self.probe_selected_backend()
    }

    fn probe_selected_backend(&self) -> Result<EngineInfo> {
        ensure_engine(&self.inner)?;
        self.inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?
            .as_ref()
            .map(|engine| engine_info(engine.as_ref()))
            .ok_or_else(|| internal!("engine not initialized"))
    }

    pub fn index_path(&self, path: &Path) -> Result<IndexSummary> {
        // SPEC-0007-R41: the v1 method is a façade over the scheduler.
        let _span = tracing::info_span!("index.path").entered();
        self.inner.cancel_index.store(false, Ordering::SeqCst);
        if !self.inner.test_lexical {
            ensure_engine(&self.inner)?;
        }
        let canonical = std::fs::canonicalize(path)?;
        let path = canonical
            .to_str()
            .ok_or_else(|| EngineError::InvalidInput("root path is not UTF-8".into()))?;
        self.inner
            .store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: path.to_string(),
            })?
            .wait()?;
        let root = {
            let snapshot = self.inner.store.read()?;
            snapshot
                .get_root_by_path(path)?
                .ok_or_else(|| EngineError::NotFound("folder not found".into()))?
        };
        // R41: start watching when the root's setting is enabled.
        if root.watch_enabled
            && let Err(err) = self.inner.watcher.start(&root)
        {
            update_health(&self.inner, |health| {
                health.last_error = Some(format!("watching {}: {err}", root.path));
            });
        }

        // Single flight: a second call waits; it never starts a second pipeline.
        let _index_guard = self
            .inner
            .index_lock
            .lock()
            .map_err(|_| internal!("index lock poisoned"))?;
        self.inner.indexing.store(true, Ordering::SeqCst);
        update_health(&self.inner, |health| {
            health.indexing = true;
            health.current_file = None;
            health.last_error = None;
            health.last_message = Some("Queued the root reindex".into());
        });
        let result = match self
            .inner
            .control
            .reindex(ReindexScope::Root(root.id.clone()))
        {
            Ok(handle) => {
                // Emitted after the scope exists, so a cancel triggered from a
                // progress sink resolves this scope (SPEC-0002-R10, R41).
                self.inner.events.index_progress(&IndexProgress {
                    phase: "queued".into(),
                    current: 0,
                    total: 0,
                    file: String::new(),
                    message: "Queued the root reindex".into(),
                });
                Ok(handle.wait())
            }
            Err(error) => Err(EngineError::Internal(indexer_error_label(&error))),
        };
        self.inner.indexing.store(false, Ordering::SeqCst);

        match &result {
            Ok(summary) => {
                update_health(&self.inner, |health| {
                    health.indexing = false;
                    health.current_file = None;
                    health.last_indexed_at = Some(seeky_core::now_secs());
                    health.last_message = Some(if summary.cancelled {
                        format!(
                            "Index cancelled after {} files / {} chunks",
                            summary.files, summary.chunks
                        )
                    } else {
                        format!(
                            "Indexed {} files / {} unchanged / {} chunks / {} removed",
                            summary.files, summary.unchanged, summary.chunks, summary.removed
                        )
                    });
                    health.skipped = summary.skipped;
                    health.errors = summary.errors;
                    health.details = summary.details.iter().take(12).cloned().collect();
                    if health.errors > 0 {
                        health.last_error = summary.details.first().cloned();
                    }
                });
                self.inner.events.index_progress(&IndexProgress {
                    phase: "done".into(),
                    current: summary.files,
                    total: summary.scanned,
                    file: String::new(),
                    message: if summary.cancelled {
                        "Index cancelled".into()
                    } else {
                        "Index finished".into()
                    },
                });
            }
            Err(err) => {
                update_health(&self.inner, |health| {
                    health.indexing = false;
                    health.current_file = None;
                    health.last_error = Some(err.to_string());
                    health.last_message = Some("Index failed".into());
                });
            }
        }
        result
    }

    pub fn cancel_indexing(&self) {
        // R41: cancelling `All` unblocks a waiting `index_path` with
        // `cancelled` set; unfinished jobs stay pending.
        self.inner.cancel_index.store(true, Ordering::SeqCst);
        self.inner.control.cancel(&ReindexScope::All);
    }

    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse> {
        Ok(self
            .search_with(request, &SearchOptions::default())?
            .response)
    }

    /// Evaluation and perf entry point; never exposed as a shell command.
    pub fn search_with(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<SearchOutcome> {
        if options.filters.is_some() && options.mode != SearchMode::Evaluation {
            return Err(EngineError::InvalidInput(
                "metadata filters require evaluation mode".into(),
            ));
        }
        let limit = match options.mode {
            SearchMode::Interactive => request.limit.unwrap_or(20).clamp(1, 50),
            SearchMode::Evaluation => {
                let Some(limit) = request.limit else {
                    return Err(EngineError::InvalidInput(
                        "evaluation search requires an explicit limit".into(),
                    ));
                };
                if !(1..=1000).contains(&limit) {
                    return Err(EngineError::InvalidInput(
                        "evaluation limit must be in 1..=1000".into(),
                    ));
                }
                limit
            }
        };
        let started = Instant::now();
        let _span = tracing::info_span!("search", limit).entered();
        // R6/R18: the query counts as interactive work, so the lanes yield at
        // their next batch window. The guard is an atomic, never a lock: search
        // does not wait for indexing and indexing does not hold search back.
        let _query = self.inner.scheduler.query_guard();

        let semantic_used = ensure_engine(&self.inner).is_ok()
            && semantic_ready(&self.inner)
            && self
                .inner
                .store
                .read()
                .map(|snapshot| {
                    snapshot.dense_available() && dense_space_matches(&self.inner, &snapshot)
                })
                .unwrap_or(false);
        let mut query_embedding = None;
        let query_vector = if semantic_used {
            let embed_started = Instant::now();
            let embedded = {
                let embedder = self
                    .inner
                    .engine
                    .lock()
                    .map_err(|_| internal!("engine lock poisoned"))?
                    .clone();
                match embedder {
                    Some(embedder) => {
                        let identity = embedder.descriptor().model_identity();
                        embedder
                            .embed_query(&request.query)
                            .map(|vector| (Some(vector.values), Some(identity)))
                    }
                    None => Ok((None, None)),
                }
            };
            match embedded {
                Ok((vector, identity)) => {
                    if options.telemetry && vector.is_some() {
                        query_embedding = Some(QueryEmbeddingTiming {
                            duration_ns: elapsed_ns(embed_started),
                            cache_hit: false,
                            model: identity,
                        });
                    }
                    vector
                }
                // v1 behavior: an embedding failure degrades to lexical search.
                Err(_) => None,
            }
        } else {
            None
        };

        let filter = match &options.filters {
            Some(filter) => Some(self.resolve_filter(filter)?),
            None => None,
        };

        let candidate_depths = match options.mode {
            SearchMode::Interactive => CandidateDepths {
                filename: 40,
                lexical: 80,
                dense: if query_vector.is_some() { 80 } else { 0 },
            },
            SearchMode::Evaluation => CandidateDepths {
                filename: limit.max(40),
                lexical: limit.max(80),
                dense: if query_vector.is_some() {
                    limit.max(80)
                } else {
                    0
                },
            },
        };

        let result = {
            let snapshot = self.inner.store.read()?;
            let allowed = filter
                .as_ref()
                .map(|filter| snapshot.filter_file_set(filter))
                .transpose()?;
            let lexical = snapshot.lexical()?;
            let filename = snapshot.filename()?;
            let vector = snapshot.vector(seeky_core::Modality::Text)?;
            seeky_search::search_first_stage(&seeky_search::SearchParameters {
                query: &request.query,
                query_vector: query_vector.as_deref(),
                limit,
                candidate_depths,
                filter: filter.as_ref(),
                filter_support: FilterSupport::FULL,
                allowed_files: allowed.as_ref(),
                first_stage: seeky_search::FirstStage {
                    lexical,
                    filename,
                    vector,
                },
                hydration: &snapshot,
                dedupe_hydration: Some(&snapshot),
                telemetry: options.telemetry,
            })
            .map_err(map_search_error)?
        };

        let backend = self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?
            .as_ref()
            .map(|engine| engine.descriptor().provider.label().to_ascii_uppercase())
            .unwrap_or_else(|| "BM25".to_string());
        let response = SearchResponse {
            hits: result.hits,
            backend,
            semantic_used: query_vector.is_some(),
            took_ms: started.elapsed().as_millis() as u64,
        };
        let telemetry = if options.telemetry {
            Some(SearchTelemetry {
                schema_version: SearchTelemetry::SCHEMA_VERSION,
                delivery_stage: DeliveryStage::Single,
                total_ns: elapsed_ns(started),
                query_embedding,
                stages: result.stages,
                results_requested: limit,
                results_returned: response.hits.len(),
            })
        } else {
            None
        };
        Ok(SearchOutcome {
            response,
            depth: result.depth,
            filter: result.filter,
            telemetry,
        })
    }

    fn resolve_filter(&self, filter: &MetadataFilter) -> Result<seeky_core::ResolvedFilter> {
        let snapshot = self.inner.store.read()?;
        let folder_root = match &filter.folder {
            Some(folder) => {
                let root = snapshot.get_root(&folder.root_id)?.ok_or_else(|| {
                    EngineError::NotFound(format!("filter root: {}", folder.root_id))
                })?;
                Some(root.path)
            }
            None => None,
        };
        let resolved = filter
            .resolve(folder_root.as_deref())
            .map_err(|error| EngineError::InvalidInput(error.to_string()))?;
        if let Some(field) = snapshot.missing_filter_metadata(&resolved)? {
            return Err(EngineError::MetadataUnavailable(field.to_string()));
        }
        Ok(resolved)
    }

    /// One uncached batch-1 query embedding. The vector and text are dropped.
    pub fn probe_query_embedding(&self, text: &str) -> Result<QueryEmbeddingProbe> {
        if self.inner.test_lexical {
            return Ok(QueryEmbeddingProbe::Unavailable);
        }
        // A test embedder can be injected without a deployed model. Only ask
        // the real loader when a manifest directory exists; otherwise the slot
        // itself decides availability.
        if self.inner.model_dir.is_some() {
            match ensure_engine(&self.inner) {
                Ok(()) => {}
                Err(EngineError::ModelUnavailable(_)) => {
                    return Ok(QueryEmbeddingProbe::Unavailable);
                }
                Err(error) => return Err(error),
            }
        }
        let started = Instant::now();
        let embedder = self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?
            .clone();
        let Some(embedder) = embedder else {
            return Ok(QueryEmbeddingProbe::Unavailable);
        };
        let identity = embedder.descriptor().model_identity();
        let mut vector = embedder.embed_query(text)?;
        // The vector is intentionally dropped: only duration and identity leave.
        vector.values.clear();
        Ok(QueryEmbeddingProbe::Available {
            model: identity,
            duration_ns: elapsed_ns(started),
        })
    }

    /// Canonical, privacy-safe semantic configuration for hashing.
    pub fn config_snapshot(&self) -> Result<EngineConfigSnapshot> {
        let backend = backend_from_state(&self.inner)?;
        let policy = effective_policy(&self.inner, backend);
        let model = if self.inner.test_lexical {
            None
        } else {
            match &self.inner.model_dir {
                Some(model_dir) => Some(
                    seeky_infer::describe_model(model_dir, policy, &session_config_for(policy))
                        .map_err(|_| EngineError::MetadataUnavailable("model.sha256".into()))?,
                ),
                None => None,
            }
        };
        let threads = std::thread::available_parallelism()
            .map(|value| u32::try_from(value.get()).unwrap_or(u32::MAX))
            .unwrap_or(1);
        EngineConfigSnapshot::build(&backend, model.as_ref(), threads)
    }

    pub fn document(&self, id: &DocId) -> Result<Option<seeky_core::DocumentView>> {
        let snapshot = self.inner.store.read()?;
        Ok(snapshot.document(id)?)
    }

    pub fn document_path(&self, id: &DocId) -> Result<Option<PathBuf>> {
        let snapshot = self.inner.store.read()?;
        Ok(snapshot.document_path(id)?)
    }

    pub fn shutdown(self) -> Result<()> {
        // SPEC-0007-R38: cancel the lanes within the budget, then drain the
        // writer; unfinished jobs stay pending and replay next session.
        let budget = Duration::from_millis(SchedulerConfig::default().shutdown_budget_ms);
        let _ = self.inner.control.shutdown(budget);
        // Release the instance lock now rather than when the last clone of this
        // engine drops, so the same process can reopen the directory.
        if let Ok(mut slot) = self.lock.lock() {
            let _ = slot.take();
        }
        self.inner.watcher.stop_all();
        let store = self.inner.store.clone();
        let _ = store.shutdown();
        let _ = self.inner.watcher.tx.send(WatchMessage::Shutdown);
        let worker = self
            .inner
            .watch_worker
            .lock()
            .map_err(|_| internal!("watch worker lock poisoned"))?
            .take();
        if let Some(worker) = worker {
            worker
                .join()
                .map_err(|_| internal!("watcher worker panicked"))?;
        }
        Ok(())
    }
}

fn collect_watch_changes(messages: Vec<WatchMessage>) -> (Vec<WatchChange>, Vec<String>) {
    let mut changes: HashMap<(String, PathBuf), ChangeKind> = HashMap::new();
    let mut errors = Vec::new();
    for message in messages {
        match message {
            WatchMessage::Error { root_id, message } => {
                errors.push(format!("{root_id}: {message}"));
            }
            WatchMessage::Shutdown => {}
            WatchMessage::Fs { root_id, event } => {
                let upsert = |path: &PathBuf, changes: &mut HashMap<_, _>| {
                    changes.insert((root_id.clone(), path.clone()), ChangeKind::Upsert);
                };
                let remove = |path: &PathBuf, changes: &mut HashMap<_, _>| {
                    changes.insert((root_id.clone(), path.clone()), ChangeKind::Remove);
                };
                match &event.kind {
                    EventKind::Access(_) => {}
                    EventKind::Create(_) => {
                        for path in &event.paths {
                            upsert(path, &mut changes);
                        }
                    }
                    EventKind::Remove(_) => {
                        for path in &event.paths {
                            remove(path, &mut changes);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                        if let Some(old) = event.paths.first() {
                            remove(old, &mut changes);
                        }
                        for path in event.paths.iter().skip(1) {
                            upsert(path, &mut changes);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                        for path in &event.paths {
                            remove(path, &mut changes);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::Any | RenameMode::Other)) => {
                        if event.paths.len() >= 2 {
                            if let Some(old) = event.paths.first() {
                                remove(old, &mut changes);
                            }
                            for path in event.paths.iter().skip(1) {
                                upsert(path, &mut changes);
                            }
                        } else {
                            for path in &event.paths {
                                upsert(path, &mut changes);
                            }
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(_)) => {
                        for path in &event.paths {
                            upsert(path, &mut changes);
                        }
                    }
                    EventKind::Modify(_) | EventKind::Any | EventKind::Other => {
                        for path in &event.paths {
                            upsert(path, &mut changes);
                        }
                    }
                }
            }
        }
    }
    let mut changes: Vec<WatchChange> = changes
        .into_iter()
        .map(|((root_id, path), kind)| WatchChange {
            root_id,
            path,
            kind,
        })
        .collect();
    changes.sort_by(|left, right| {
        left.root_id
            .cmp(&right.root_id)
            .then_with(|| left.path.cmp(&right.path))
    });
    (changes, errors)
}

/// Hand the watcher's batch to the scheduler (SPEC-0007 §4.2, R27, R42).
///
/// The watcher owns debounce and path dedupe (ADR-0005); the scheduler owns the
/// job rows. A removed path bypasses the ingress gate (R42) because the
/// scheduler treats `Removed` as a deletion, never as a job.
fn process_watch_batch(state: &Inner, messages: Vec<WatchMessage>) -> Result<()> {
    let _span = tracing::info_span!(
        "watch.batch",
        messages = messages.len(),
        changes = tracing::field::Empty
    )
    .entered();
    let pending = state.watcher.pending.swap(0, Ordering::Relaxed);
    let (changes, watch_errors) = collect_watch_changes(messages);
    tracing::Span::current().record("changes", changes.len());
    if !watch_errors.is_empty() {
        update_health(state, |health| {
            health.last_error = watch_errors.first().cloned();
            health.errors += watch_errors.len();
            health.details.extend(watch_errors.iter().take(6).cloned());
            health.details.truncate(12);
        });
    }
    if changes.is_empty() {
        return Ok(());
    }

    let now = crate::indexing::now_ms();
    let mut events = Vec::with_capacity(changes.len());
    let mut roots: HashMap<String, Option<Root>> = HashMap::new();
    for change in changes {
        let root = match roots.entry(change.root_id.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let snapshot = state.store.read()?;
                entry.insert(snapshot.get_root(&change.root_id)?)
            }
        };
        let Some(root) = root else {
            continue;
        };
        let root_path = Path::new(&root.path);
        if indexer::is_ignored_under(root_path, &change.path) {
            continue;
        }
        match change.kind {
            ChangeKind::Remove => events.push(FileChangeEvent {
                root_id: change.root_id.clone(),
                rel_path: indexer::relative_rel_path(root_path, &change.path),
                kind: IndexChangeKind::Removed,
                observed_at_ms: now,
                file_key: None,
            }),
            ChangeKind::Upsert if change.path.is_dir() => {
                for file in indexer::scan_root(&change.path) {
                    events.push(FileChangeEvent {
                        root_id: change.root_id.clone(),
                        rel_path: indexer::relative_rel_path(root_path, &file),
                        kind: IndexChangeKind::Modified,
                        observed_at_ms: now,
                        file_key: None,
                    });
                }
            }
            ChangeKind::Upsert => {
                if indexer::is_supported_file(&change.path) {
                    events.push(FileChangeEvent {
                        root_id: change.root_id.clone(),
                        rel_path: indexer::relative_rel_path(root_path, &change.path),
                        kind: IndexChangeKind::Modified,
                        observed_at_ms: now,
                        file_key: None,
                    });
                }
            }
        }
    }
    state.scheduler.submit_batch(&events);
    update_health(state, |health| {
        health.last_message = Some(format!("Queued {} watched changes", events.len()));
        health.pending = pending;
    });
    Ok(())
}

/// A typed label for the v1 summary; never user text (SPEC-0007-R39).
fn indexer_error_label(error: &IndexerError) -> String {
    match error {
        IndexerError::InstanceBusy => "instance busy".to_string(),
        IndexerError::ModeRejected => "mode rejected".to_string(),
        IndexerError::InvalidScope => "invalid scope".to_string(),
        IndexerError::Store(_) => "store error".to_string(),
        IndexerError::Inference(_) => "inference error".to_string(),
        IndexerError::Extraction(_) => "extraction error".to_string(),
        IndexerError::Io(kind) => format!("io error: {kind:?}"),
    }
}

/// F5/Q6: a busy data directory surfaces through the existing v1 error surface,
/// so no exhaustive match breaks (SPEC-0007 §4.5).
fn map_lock_error(error: &InstanceLockError) -> EngineError {
    match error {
        InstanceLockError::Held => {
            EngineError::Io(std::io::Error::from(std::io::ErrorKind::WouldBlock))
        }
        InstanceLockError::Io(kind) => EngineError::Io(std::io::Error::from(*kind)),
    }
}

fn spawn_watch_worker(
    state: Arc<Inner>,
    receiver: Receiver<WatchMessage>,
) -> Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("seeky-watcher".into())
        .spawn(move || {
            loop {
                let first = match receiver.recv() {
                    Ok(WatchMessage::Shutdown) | Err(_) => break,
                    Ok(message) => message,
                };
                let mut messages = vec![first];
                let deadline = Instant::now() + Duration::from_millis(600);
                loop {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    match receiver.recv_timeout(deadline - now) {
                        Ok(WatchMessage::Shutdown) => return,
                        Ok(message) => messages.push(message),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                if let Err(err) = process_watch_batch(&state, messages) {
                    update_health(&state, |health| {
                        health.indexing = false;
                        health.last_error = Some(err.to_string());
                        health.last_message = Some("Watcher batch failed".into());
                    });
                }
            }
        })
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, RemoveKind};

    /// A per-test directory under the process temp directory; the caller removes
    /// it. Extends `tag` so two tests in this module never share one.
    fn scratch_dir(tag: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("seeky-engine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("scratch dir");
        directory
    }

    // SPEC-0013-R22: a release build ignores a path override from the
    // environment; a debug build honours the same documented value.
    #[test]
    fn release_build_ignores_path_env_overrides() {
        let value = Some(std::ffi::OsString::from("C:/models/override"));
        assert_eq!(dev_path_override(value.clone(), false), None);
        assert_eq!(
            dev_path_override(value, true),
            Some(PathBuf::from("C:/models/override"))
        );
        // No value at all stays absent in either build.
        assert_eq!(dev_path_override(None, true), None);
    }

    // SPEC-0013-R24: PDFium is resolved from the application directory, not
    // from `PATH`, the current directory, or a path environment variable of a
    // release build.
    #[test]
    fn pdfium_loads_from_app_dir_not_path() {
        let root = scratch_dir("pdfium-app-dir");
        let name = pdfium_library_name();
        let bundled = root.join("resources").join("pdfium").join(name);
        std::fs::create_dir_all(bundled.parent().expect("parent")).expect("pdfium dir");
        std::fs::write(&bundled, b"not a real library").expect("write pdfium");
        // A second copy under the resource root is only used when the installer
        // directory does not hold one; the installer layout wins.
        let flat = root.join(name);
        std::fs::write(&flat, b"flat copy").expect("write flat copy");

        let resolved = resolve_pdfium(
            Some(root.as_path()),
            true,
            Some(std::ffi::OsString::from(
                std::env::temp_dir().join("elsewhere-pdfium"),
            )),
        );
        assert_eq!(resolved, Some(bundled.clone()));
        std::fs::remove_file(&bundled).expect("remove bundled copy");
        assert_eq!(
            resolve_pdfium(Some(root.as_path()), true, None),
            Some(flat.clone()),
            "the resource root is the fallback the installer layout implies"
        );

        // Without a bundled copy the documented development override is used in
        // a debug build, while a release build never reads it.
        let override_path = root.join("dev").join(name);
        std::fs::create_dir_all(override_path.parent().expect("parent")).expect("dev dir");
        std::fs::write(&override_path, b"dev").expect("write dev pdfium");
        let value = Some(override_path.clone().into_os_string());
        assert_eq!(
            resolve_pdfium(None, true, value.clone()),
            Some(override_path.clone())
        );
        assert_eq!(resolve_pdfium(None, false, value), None);

        // Nothing resolvable is `None`, never a fabricated path: the engine then
        // refuses a PDF with the typed error instead of claiming a library.
        assert_eq!(resolve_pdfium(None, true, None), None);
        assert_eq!(
            resolve_pdfium(
                Some(root.as_path()),
                true,
                Some(std::ffi::OsString::from("C:/missing/pdfium"))
            ),
            Some(flat.clone()),
            "the resource copy wins over a missing override"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC-0013-R24: with no PDFium the facade refuses a PDF with the typed
    // `Unsupported` error, and a non-PDF still extracts.
    #[test]
    fn pdf_extraction_without_pdfium_is_typed_unsupported() {
        let root = scratch_dir("pdfium-absent");
        let path = root.join("sample.pdf");
        std::fs::write(&path, b"%PDF-1.7\n%%EOF").expect("write pdf");
        let service = crate::extraction::AsBuiltExtraction::new(None);
        let limits = seeky_core::ExtractLimits::for_format(seeky_core::DocumentFormat::Pdf);
        let input = seeky_core::ExtractInput {
            path: &path,
            format: seeky_core::DocumentFormat::Pdf,
            class: seeky_core::FileClass::Document,
        };
        let error = service
            .extract(&input, &limits, &seeky_core::CancelToken::new())
            .expect_err("no PDFium");
        assert_eq!(
            error,
            seeky_core::ExtractError::Unsupported {
                format: seeky_core::DocumentFormat::Pdf
            }
        );

        let text_path = root.join("notes.txt");
        std::fs::write(&text_path, "Renewal terms").expect("write text");
        let input = seeky_core::ExtractInput {
            path: &text_path,
            format: seeky_core::DocumentFormat::PlainText,
            class: seeky_core::FileClass::Document,
        };
        let document = service
            .extract(
                &input,
                &seeky_core::ExtractLimits::for_format(seeky_core::DocumentFormat::PlainText),
                &seeky_core::CancelToken::new(),
            )
            .expect("text without PDFium");
        assert!(document.text.contains("Renewal terms"));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn message(kind: EventKind, paths: &[&str]) -> WatchMessage {
        let mut event = Event::new(kind);
        for path in paths {
            event = event.add_path(PathBuf::from(path));
        }
        WatchMessage::Fs {
            root_id: "root".into(),
            event,
        }
    }

    #[test]
    fn maps_watch_events_to_upserts_and_removes() {
        let messages = vec![
            message(EventKind::Create(CreateKind::File), &["C:/docs/new.txt"]),
            message(
                EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Content)),
                &["C:/docs/edited.txt"],
            ),
            message(
                EventKind::Remove(RemoveKind::File),
                &["C:/docs/deleted.txt"],
            ),
            message(
                EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
                &["C:/docs/old.txt", "C:/docs/new-name.txt"],
            ),
            message(
                EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
                &["C:/docs/old-any.txt", "C:/docs/new-any.txt"],
            ),
        ];
        let (changes, errors) = collect_watch_changes(messages);
        assert!(errors.is_empty());
        let find = |path: &str| {
            changes
                .iter()
                .find(|change| change.path == *path)
                .map(|change| change.kind.clone())
        };
        assert_eq!(find("C:/docs/new.txt"), Some(ChangeKind::Upsert));
        assert_eq!(find("C:/docs/edited.txt"), Some(ChangeKind::Upsert));
        assert_eq!(find("C:/docs/deleted.txt"), Some(ChangeKind::Remove));
        assert_eq!(find("C:/docs/old.txt"), Some(ChangeKind::Remove));
        assert_eq!(find("C:/docs/new-name.txt"), Some(ChangeKind::Upsert));
        assert_eq!(find("C:/docs/old-any.txt"), Some(ChangeKind::Remove));
        assert_eq!(find("C:/docs/new-any.txt"), Some(ChangeKind::Upsert));
    }
}
