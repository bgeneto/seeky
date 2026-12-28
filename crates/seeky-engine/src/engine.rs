use crate::Result;
use crate::capability::{DefaultSetPlan, ProvisioningLink, lexical_first_capabilities};
use crate::config_snapshot::EngineConfigSnapshot;
use crate::exclusions::{
    ChangeError, ExclusionChange, ExclusionPreview, Exclusions, ExclusionsSaved, RootExclusions,
    SavedExclusions,
};
use crate::indexer;
use crate::indexing::{
    ChangeKind as IndexChangeKind, Clock, Control, EmbedderSource, EventBus, FileChangeEvent,
    FileLaneExecutor, Governor, HostCpu, IndexControl, IndexerError, InstanceLock,
    InstanceLockError, PowerStatus, Scheduler, SchedulerConfig,
};
use crate::installations::Installations;
use crate::meaning::{Meaning, QueryVector};
use crate::provider::{
    ComponentWorkloads, ProviderEvents, ProviderRuntime, ProviderSettings, SessionDecision,
    backend_policy, cpu_only_availability, parse_policy_or_error, policy_setting, refusal_events,
    session_decision, webgpu_uses_dedicated_gpu,
};
use crate::session::{SearchSession, SessionError, SessionOutcome, SessionRegistry, SessionState};
use crate::shutdown::{Deadline, close_store, join_within};
use crate::text_model_use::TextModelUse;
use crate::watcher::{
    RecoveryAction, Transition, WORKER_RESTART_BACKOFF, Waiting, WatchErrorClass, WatchQueue,
    WatchRecovery, backoff, classify,
};
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use seeky_core::{
    AssetClass, AssetEntry, Backend, CancelToken, CapabilityFailure, CapabilityKind,
    CapabilityState, DeliveryStage, DocId, EngineInfo, EngineStatus, EpSupplier, ExtractionService,
    FileClass, FilterSupport, GovernorCeilings, HardwareProfile, HitSnippet, HitUnit, IndexHealth,
    IndexProgress, IndexSummary, JobErrorKind, Lane, LaneStatus, MAX_MARKS, Mark, MeasurementTable,
    MetadataFilter, MissingMeaning, NoTextReason, PlatformArch, PlatformOs, ProviderAvailability,
    ProviderDiagnostics, ProviderEvent, ProviderEventSink, ProviderId, ProviderKind,
    ProviderPolicy, ProviderRefusal, ProvisionCapabilities, QueryCacheConfig, QueryEmbeddingProbe,
    QueryEmbeddingTiming, RankedOutcome, RankingConfig, ReindexScope, ResolvedFilter, Root,
    RootCoverage, RootId, SearchHit, SearchMode, SearchOptions, SearchOutcome, SearchRequest,
    SearchResponse, SearchSessionOptions, SearchTelemetry, SearchUpdate,
    SequencedProviderEventSink, SessionConfig, SessionId, Supersession, TextEmbedder, TypedFilter,
    Workload, development_variable,
};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
use seeky_infer::{SelectionComponent, SelectionKey, selection_key};
use seeky_provision::{
    BuildKind, InstalledAssets, ProvisionOperation, ProvisionOutcome, ProvisionPlan,
    ProvisionSnapshot, SemanticParity, TargetProfile,
};
use seeky_search::score::measure::ScoreMeasurement;
use seeky_search::{
    DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, FolderNames,
    ProgressiveOptions, QueryEnvironment, RerankWiring, SnippetWiring,
};
use seeky_store::{
    AnalyzerPolicy, AnalyzerRouting, BackendDefaults, GenerationRecipe, NoTextRecord, ReadSnapshot,
    Store, StoreConfig, VectorChoice, VolumeDiskSpace, WriteCommand,
};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

macro_rules! internal {
    ($($argument:tt)*) => {
        EngineError::Internal(format!($($argument)*))
    };
}

fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

/// Why a file without text has none, from what indexing recorded: the table of
/// SPEC-0002 section 10.5.10, first fitting row. Nothing recorded gives no
/// reason.
fn no_text_reason(record: &NoTextRecord, class: Option<FileClass>) -> Option<NoTextReason> {
    let reason = match record.job? {
        JobErrorKind::Empty if class == Some(FileClass::Image) => NoTextReason::PictureTooSmall,
        JobErrorKind::Empty => NoTextReason::Empty,
        // The labels are those of the recorded outcome of recognition.
        JobErrorKind::ImageOnly => match record.recognition.as_deref() {
            Some("failed") => NoTextReason::RecognitionFailed,
            Some("ocred" | "text_only") => NoTextReason::NoTextFound,
            Some("partial_ocred") if !record.pages_left => NoTextReason::NoTextFound,
            _ => NoTextReason::NotRecognized,
        },
        JobErrorKind::Encrypted => NoTextReason::Password,
        JobErrorKind::TooLarge | JobErrorKind::MemoryLimit | JobErrorKind::Timeout => {
            NoTextReason::TooLarge
        }
        JobErrorKind::Corrupt | JobErrorKind::Panic => NoTextReason::Damaged,
        JobErrorKind::Unsupported | JobErrorKind::Binary => NoTextReason::Unsupported,
        JobErrorKind::PermissionDenied
        | JobErrorKind::Vanished
        | JobErrorKind::Io
        | JobErrorKind::Busy
        | JobErrorKind::ModelUnavailable
        | JobErrorKind::Store
        | JobErrorKind::Inference => NoTextReason::NotRead,
    };
    Some(reason)
}

/// Give each file without text of a result list its reason (SPEC-0002-R71),
/// with one query for all of them. A failed read leaves the reasons out, so
/// that the results still arrive.
fn fill_no_text_reasons(store: &Store, hits: &mut [SearchHit], cancel: Option<&CancelToken>) {
    let is_file = |hit: &SearchHit| hit.unit == Some(HitUnit::File);
    let files: Vec<&str> = hits
        .iter()
        .filter(|hit| is_file(hit))
        .map(|hit| hit.doc_id.as_str())
        .collect();
    if files.is_empty() {
        return;
    }
    let records =
        match snapshot_of(store, cancel).and_then(|snapshot| snapshot.no_text_records(&files)) {
            Ok(records) => records,
            // The search was cancelled, and its list is not sent.
            Err(seeky_core::StoreError::Cancelled) => return,
            Err(error) => {
                tracing::warn!(%error, "the reasons of files without text are unavailable");
                return;
            }
        };
    for hit in hits.iter_mut().filter(|hit| is_file(hit)) {
        let class = seeky_core::classify_extension(&hit.ext).map(|(_, class)| class);
        hit.no_text = records
            .get(&hit.doc_id)
            .and_then(|record| no_text_reason(record, class));
    }
}

/// The settings-store spelling of a boolean, matching `index.paused`.
fn flag_setting(enabled: bool) -> &'static str {
    if enabled { "1" } else { "0" }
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
    /// Session admission refused: four visible sessions or eight live workers
    /// are already running (SPEC-0002-R34). Only `start_search` returns it.
    #[error("search busy")]
    SearchBusy,
    /// A UNC or device path was given as a root; reading it would move
    /// document content over the network (ADR-0052, P3). Carries no path.
    #[error("network folder refused")]
    NetworkRoot,
    /// A release build needs an installed asset it cannot resolve
    /// (SPEC-0013-R22): the ONNX Runtime library, a model pack, PDFium, or WebGPU.
    ///
    /// The payload is a stable asset-class token (`runtime`, `model`,
    /// `pdfium`, `webgpu`), never a path, so the shell localizes it and no user path
    /// reaches a log or the webview.
    #[error("asset unavailable: {0}")]
    AssetUnavailable(&'static str),
    /// The provisioner refused or failed a first-run install
    /// (SPEC-0013 §5.6, §6.1).
    ///
    /// The payload is the provisioner's stable kind token (`offline`,
    /// `checksum_mismatch`, `license_refused`, …), never a path or a server
    /// message, so the shell localizes it and nothing user-derived crosses the
    /// boundary.
    #[error("provision failed: {0}")]
    ProvisionFailed(&'static str),
}

/// The asset tokens [`EngineError::AssetUnavailable`] carries
/// (SPEC-0013-R22).
pub const ASSET_RUNTIME: &str = "runtime";
/// The model pack token (SPEC-0013-R22).
pub const ASSET_MODEL: &str = "model";
/// The WebGPU execution provider pack token.
pub const ASSET_WEBGPU: &str = "webgpu";
const KEY_WEBGPU_ADAPTER: &str = "providers.webgpu_adapter";

#[derive(serde::Serialize)]
pub struct GpuDeviceChoice {
    pub token: String,
    pub name: String,
    /// The matching OS inventory slot. Windows only: Linux runtime adapters
    /// are a different list whose order is never assumed to equal sysfs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inventory_index: Option<u8>,
}

#[derive(serde::Serialize)]
pub struct GpuDevicePreferences {
    pub choices: Vec<GpuDeviceChoice>,
    pub saved_token: Option<String>,
    pub unavailable: bool,
    pub restart_required: bool,
    pub active_name: Option<String>,
}

#[derive(Default)]
struct GpuPicker {
    next_token: u64,
    choices: Vec<(String, String)>,
}

/// ADR-0052 §1: whether `path` starts with a UNC or device prefix. Only the
/// `C:` and `\\?\C:` disk forms (and prefix-less paths) are local.
fn is_network_root(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        }
        _ => false,
    }
}

/// ADR-0052 §2: refuse a network root before it reaches the file system, then
/// canonicalize and refuse a local path that resolves to a share.
fn canonical_local_root(path: &Path) -> Result<PathBuf> {
    if is_network_root(path) {
        return Err(EngineError::NetworkRoot);
    }
    let canonical = std::fs::canonicalize(path)?;
    if is_network_root(&canonical) {
        return Err(EngineError::NetworkRoot);
    }
    if !canonical.is_dir() {
        return Err(EngineError::InvalidInput(
            "root path must be a directory".into(),
        ));
    }
    Ok(canonical)
}

impl From<ChangeError> for EngineError {
    fn from(error: ChangeError) -> Self {
        match error {
            ChangeError::UnknownFolder => Self::NotFound("folder not found".into()),
            ChangeError::Unreadable => {
                Self::InvalidInput("the saved exclusions cannot be read".into())
            }
            ChangeError::Io(error) => Self::Io(error),
            ChangeError::Store(error) => error.into(),
        }
    }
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

/// What an engine does by itself from its open on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Background {
    /// As in the application: it indexes, watches, reconciles, checks,
    /// backfills, and resumes builds.
    Run,
    /// Nothing, for a measurement: no folder of the index is read, listed, or
    /// watched, because the folders are the real folders of a person, and a
    /// text model or a recognizer that loads queues no job.
    Off,
}

/// Makes the registry of a test, which tells its events to the engine.
#[doc(hidden)]
pub type MakeRegistry =
    Box<dyn Fn(Arc<dyn seeky_core::InferEventSink>) -> ModelRegistry + Send + Sync>;

/// Measures the parts of the speed test that it is given the folders of: the
/// text model, the reranker, and the OCR pack.
#[doc(hidden)]
pub type MeasureProviders = Box<
    dyn Fn(
            Option<&Path>,
            Option<&Path>,
            Option<&Path>,
        ) -> seeky_infer::Result<seeky_core::ProviderBenchmarkReport>
        + Send
        + Sync,
>;

/// What a hardware-free test puts in the place of the real thing.
#[doc(hidden)]
#[derive(Default)]
pub struct StandIns {
    pub embedder: Option<Arc<dyn TextEmbedder>>,
    /// The folder of the text model, and what makes the registry that loads it.
    pub models: Option<(PathBuf, MakeRegistry)>,
    pub ocr: Option<Arc<crate::indexing::OcrLane>>,
    /// Loads the OCR pack of a folder, for the lane and for the proof of a new
    /// pack (SPEC-0013-R49).
    pub ocr_packs: Option<crate::OpenOcrPack>,
    /// Stands in for the measurements of the speed test (SPEC-0012-R72).
    pub speed_test: Option<MeasureProviders>,
    pub extraction: Option<Arc<dyn ExtractionService>>,
    /// The volume of the index, and the hooks of its store.
    pub volume: Option<(Arc<dyn seeky_store::DiskSpace>, seeky_store::TestHooks)>,
    /// How long an exit waits for a writer that was told to stop.
    pub stop_limit: Option<Duration>,
    /// The processor and how threads ask for a place on it.
    pub cpu: Option<HostCpu>,
    /// Where the governor reads the power source.
    pub power: Option<Arc<dyn PowerStatus>>,
}

/// A test opens the same index again. On a computer whose disk stalls for longer than the
/// shipped limit, the index would stay locked (SPEC-0007-R67).
const STOP_LIMIT_OF_A_TEST: Duration = Duration::from_secs(60);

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
    /// WebGPU EP plugin library; a debug build may name it with
    /// `SEEKY_WEBGPU_LIB`, a release build resolves it from the installed pack
    /// (SPEC-0012-R39). Never loaded from `PATH`.
    pub webgpu_lib: Option<PathBuf>,
    /// Graph-optimization cache root (`<data-dir>/cache/ort/`).
    pub cache_dir: PathBuf,
    /// PDFium bundled with the installer, resolved from the application
    /// directory (SPEC-0013-R24); `None` when no copy exists, in which case PDF
    /// extraction reports a typed `Unsupported` error and lexical search keeps
    /// working.
    pub pdfium_dll: Option<PathBuf>,
    /// Provisioned reranker pack directory (WP-4.8, ADR-0027). A debug build
    /// may name it with `SEEKY_RERANK_DIR`; a release build never does
    /// (SPEC-0013-R22). `None` is the delivered default: no cross-encoder, and
    /// every pass reports `Skipped { reason: NoModel }` (SPEC-0010-R48).
    pub rerank_dir: Option<PathBuf>,
    /// Only the two opens for a measurement change it.
    background: Background,
}

impl EngineConfig {
    /// Resolve the paths this build uses (SPEC-0013-R22).
    ///
    /// The installed asset set is the release path: the ONNX Runtime library,
    /// the model pack, PDFium, the reranker pack, and the WebGPU plugin are
    /// resolved by asset ID from what the provisioner installed under
    /// `<data-dir>/assets`, so a release build needs no environment variable and
    /// discovers nothing in another installation. A debug build may additionally
    /// name any of them with the documented override; a release build ignores
    /// those variables.
    pub fn resolve(&self) -> Result<ResolvedEngineConfig> {
        self.resolve_for(BuildKind::CURRENT)
    }

    /// Resolve for an explicit build kind.
    ///
    /// Additive internal surface: it lets a hardware-free test prove the release
    /// rule (an installed asset set resolves, an override does not) in a debug
    /// test binary, without mutating the process environment (R22).
    #[doc(hidden)]
    pub fn resolve_for(&self, build: BuildKind) -> Result<ResolvedEngineConfig> {
        let allow_overrides = matches!(build, BuildKind::Debug);
        // SPEC-0013-R22: the installed set, by asset ID. Reading it is cheap and
        // never fails: a data directory with no installed set resolves nothing.
        let installed = InstalledAssets::read(&self.data_dir);
        Ok(ResolvedEngineConfig {
            db_path: self.data_dir.join("seeky.db"),
            model_dir: dev_path_override(development_variable("SEEKY_MODEL_DIR"), allow_overrides)
                .or_else(|| installed.embedding_model_dir()),
            ort_lib: dev_path_override(development_variable("SEEKY_ORT_LIB"), allow_overrides)
                .or_else(|| installed.runtime_library()),
            webgpu_lib: dev_path_override(
                development_variable("SEEKY_WEBGPU_LIB"),
                allow_overrides,
            )
            .or_else(|| installed.webgpu_library()),
            cache_dir: self.data_dir.join("cache").join("ort"),
            pdfium_dll: resolve_pdfium(
                self.resource_dir.as_deref(),
                allow_overrides,
                development_variable("SEEKY_PDFIUM_DLL"),
                installed.pdfium_library(),
            ),
            rerank_dir: dev_path_override(
                development_variable("SEEKY_RERANK_DIR"),
                allow_overrides,
            )
            .or_else(|| installed.rerank_model_dir()),
            data_dir: self.data_dir.clone(),
            background: Background::Run,
        })
    }
}

/// The paths of `config`, without everything that a model needs.
fn resolve_without_model(config: &EngineConfig) -> Result<ResolvedEngineConfig> {
    resolve_with_provider_paths(config, None, None, None)
}

/// The paths of `config`, with the model and runtime paths of the caller.
fn resolve_with_provider_paths(
    config: &EngineConfig,
    model_dir: Option<PathBuf>,
    ort_lib: Option<PathBuf>,
    webgpu_lib: Option<PathBuf>,
) -> Result<ResolvedEngineConfig> {
    let mut resolved = config.resolve()?;
    resolved.model_dir = model_dir;
    resolved.ort_lib = ort_lib;
    resolved.webgpu_lib = webgpu_lib;
    Ok(resolved)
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

/// Resolve the PDFium library (SPEC-0013-R22, R24).
///
/// Three sources, in this order: a documented development override, which only
/// a debug build honours; the `pdfium/` asset of the installed asset set, which
/// is how a release build resolves a provisioned PDFium by asset ID
/// (SPEC-0013-R22); and the copy the installer ships as a Tier-0 extraction
/// dependency, looked up under the shell-provided resource directory, never on
/// `PATH`, in the current directory, or in another application's installation
/// (SPEC-0013-R24). With no copy at all the result is `None` and PDF extraction
/// reports its typed error, so filename and lexical search still work on a
/// machine with no provisioned asset (SPEC-0013-R24).
fn resolve_pdfium(
    resource_dir: Option<&Path>,
    allow_overrides: bool,
    override_value: Option<std::ffi::OsString>,
    installed: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(override_path) = dev_path_override(override_value, allow_overrides)
        && override_path.is_file()
    {
        return Some(override_path);
    }
    // The resolver already checks that the installed file exists.
    if installed.is_some() {
        return installed;
    }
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
    None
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
    background: Background,
    /// Applies the source-code and image switches in the background.
    class_changes: crate::class_change::ClassChanges,
    engine: Arc<Mutex<Option<Arc<dyn TextEmbedder>>>>,
    /// Single-flight guard for multi-second ONNX model loading so `engine` is
    /// only locked for nanoseconds when reading or swapping the installed slot.
    engine_load: Mutex<()>,
    /// Monotonic generation bumped whenever `engine` is invalidated (governor
    /// mode change, backend/policy change, calibration discard) so an in-flight
    /// `ensure_engine` load never publishes a stale embedder into `engine`.
    engine_load_gen: AtomicU64,
    /// The providers that the model in `engine` was loaded with; `None` for one
    /// that a test put there.
    text_policies: Mutex<Option<TextPolicies>>,
    /// The mode or the switch for the card changed: the next indexing job
    /// selects the providers of the text model again.
    text_reselect: AtomicBool,
    /// When the text model leaves memory (SPEC-0007-R68); also hears from the
    /// model runtime that an accelerator failed.
    text_model_use: Arc<TextModelUse>,
    /// Single-flight guard for `benchmark_providers` so concurrent speed tests
    /// cannot race each other or overlap session rebuilds.
    benchmark_lock: Mutex<()>,
    /// Monotonic epoch incremented by [`Engine::discard_calibration`] so an
    /// in-flight `benchmark_providers` run cannot persist measurements after
    /// the user skipped calibration (ADR-0073 decision 6).
    calibration_epoch: AtomicU64,
    /// Pre-calibration measurement table snapshot taken at the start of
    /// `benchmark_providers`, restored if `discard_calibration` is called.
    calibration_snapshot: Mutex<Option<MeasurementTable>>,
    /// Typed provisioner refusal token from the most recent first-run WebGPU
    /// companion attempt, cleared on success (ADR-0073 decision 4).
    webgpu_first_run_error: RwLock<Option<String>>,
    backend: Arc<Mutex<Backend>>,
    watcher: Arc<WatchManager>,
    health: Arc<Mutex<IndexHealth>>,
    index_lock: Arc<Mutex<()>>,
    model_dir: Option<PathBuf>,
    ort_lib: Option<PathBuf>,
    webgpu_lib: Option<PathBuf>,
    cache_dir: PathBuf,
    pdfium_dll: Option<PathBuf>,
    db_path: PathBuf,
    events: Arc<dyn EngineEvents>,
    watch_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Runs the store checks that the open deferred (ADR-0096).
    store_checks: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Runs the one-time backfills. Only tests wait for them.
    backfills: Mutex<Option<std::thread::JoinHandle<()>>>,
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
    startup_webgpu_adapter: Option<String>,
    gpu_picker: Mutex<GpuPicker>,
    /// The engine's provider event log and the shell's diagnostics sink
    /// (SPEC-0012 §4.3). Installed on the registry as its sink.
    provider_events: Arc<ProviderEvents>,
    /// The process-scoped provider registry (SPEC-0012-R6, R7): refused
    /// providers and reported fallbacks must survive a policy change, so the
    /// engine creates it once instead of once per model load.
    provider_registry: Mutex<Option<Arc<ModelRegistry>>>,
    /// Only a test has one.
    make_registry: Option<MakeRegistry>,
    /// Written by the registry; empty until it starts (SPEC-0012-R70).
    cpu_stand_in: std::sync::OnceLock<Arc<seeky_core::CpuStandInState>>,
    /// Whether the last load of the text model asked for an accelerator.
    text_asks_accelerator: AtomicBool,
    /// The detected hardware profile, refreshed by
    /// [`Engine::detect_hardware`] (SPEC-0012-R3, §5.2).
    provider_profile: RwLock<Option<HardwareProfile>>,

    /// The ranking configuration that every search runs with
    /// (SPEC-0002-R42, R43, R69).
    ranking_config: RwLock<RankingConfig>,
    /// Process-local query-embedding LRU (SPEC-0002-R44).
    query_cache: Mutex<QueryCache>,
    query_turn: QueryTurn,
    /// The provisioned cross-encoder sessions may use (WP-4.8); `None` keeps
    /// every session at `Refined` and never fabricates a `Reranked` emission
    /// (SPEC-0002-R40).
    reranker: RwLock<Option<Arc<dyn seeky_core::CrossEncoderReranker>>>,
    /// The provisioned reranker pack (WP-4.8). `None` is the delivered default,
    /// updated at runtime when the opt-in reranker pack is installed or removed
    /// (D-0177).
    rerank_dir: RwLock<Option<PathBuf>>,
    /// The engine-owned instance cache (WP-4.8). Construction takes the lock
    /// once at open; a search only clones the installed `Arc`.
    reranker_cache: Mutex<crate::rerank::RerankerCache>,
    /// Single-flight guard for lazy background reranker warm-up on search
    /// (ADR-0071, SPEC-0010-R48).
    reranker_loading: AtomicBool,
    /// Last clock timestamp (ms) at which the reranker served a search, used
    /// for idle eviction (ADR-0071).
    reranker_last_used_ms: std::sync::atomic::AtomicI64,
    /// Process-local reranker score cache, shared across sessions (R47).
    rerank_cache: seeky_search::RerankCache,
    /// The counters of the indexing lanes, for the one the status does not carry.
    index_metrics: Arc<crate::indexing::IndexMetrics>,
    /// Rolling per-pair rerank cost the adaptive budget predicts with (S3.4).
    rerank_cost: RerankCostEstimate,
    /// A rerank time source a test pins; `None` keeps the per-pass clock.
    ///
    /// The engine's own clock ticks in epoch milliseconds, which the reranker's
    /// S6 arithmetic cannot use (it subtracts the pass start from it), so the
    /// stage keeps a monotonic pass clock unless a test names one.
    rerank_clock: RwLock<Option<Arc<dyn seeky_search::RerankTime>>>,
    /// The single `Refined` handoff of two-tier live search (SPEC-0002-R28).
    ///
    /// Keyed by the pinned generations, the store commit sequence, and a SHA-256
    /// digest of `(query, filters, limit, ranking config hash)`, so the plaintext
    /// query is never retained (R44). The value is computed data only: an idle
    /// slot owns no lease and no read transaction (R31), and it is dropped on any
    /// store write, any generation change, memory pressure, and when it would
    /// exceed [`REFINED_HANDOFF_MAX_BYTES`].
    refined_handoff: Mutex<Option<RefinedHandoffSlot>>,
    /// Store snapshots the progressive sessions opened. Hidden, for the
    /// two-tier test that proves an upgrade does not re-read the index.
    session_reads: AtomicUsize,
    /// Session admission and accounting (R34).
    sessions: Arc<SessionRegistry>,
    /// The corpus-language analyzer policy this process serves (WP-3.9).
    /// [`AnalyzerPolicy::Uniform`] is the shipped default (D-0131); a benchmark
    /// may override it for the lifetime of the open.
    analyzer_policy: RwLock<AnalyzerPolicy>,
    /// The engine's clock seam (WP-4.2): the indexing stages and the query
    /// analyzer read the same clock, so a test can freeze the instant a
    /// relative date resolves against (SPEC-0010-R18).
    clock: RwLock<Arc<dyn Clock>>,
    /// The analyzer's extension registry, cached per store commit (WP-4.2).
    ///
    /// The set is the index's own `files.ext` values (R16, P8); a search reads
    /// it from the cache, and any committed write invalidates it by moving the
    /// commit sequence.
    extensions: Mutex<Option<(u64, Arc<Vec<String>>)>>,
    /// Cooldown timestamp after a failed lazy model load, shared with the
    /// semantic lane's `embedder_source` so provisioning or asset installation
    /// can clear it immediately instead of waiting for `MODEL_LOAD_RETRY`.
    model_load_last_failure: Mutex<Option<Instant>>,
    /// The OCR step the semantic lane runs, and the engine a capability
    /// transition installs into it (SPEC-0009-R14, R22).
    ocr: Arc<crate::indexing::OcrLane>,
    /// Whether OCR is enabled (`ocr.enabled`, default on per ADR-0049).
    ocr_enabled: AtomicBool,
    /// Harness-supplied OCR pack override (`Engine::set_ocr_pack_for_test`),
    /// checked before `SEEKY_OCR_DIR` (debug only) and `InstalledAssets`.
    ocr_dir: RwLock<Option<PathBuf>>,
    /// The made-up OCR packs of a test.
    ocr_packs: Option<crate::OpenOcrPack>,
    speed_test: Option<MeasureProviders>,
    /// Who installs, repairs, or removes now (SPEC-0013-R50).
    installations: Arc<Installations>,
    /// Updates of the OCR pack that are under way.
    ocr_updates: AtomicUsize,
    /// Dedicated single-thread preview worker (SPEC-0002-R64, R65, ADR-0084).
    preview: crate::preview::PreviewWorker,
}

/// Bounded process-local LRU of query embeddings (SPEC-0002 §10.5.6).
///
/// The key is the active vector-space identity plus a SHA-256 digest of the
/// query bytes: the plaintext query is never retained. The value is the vector.
struct QueryCache {
    config: QueryCacheConfig,
    entries: std::collections::VecDeque<(String, Vec<f32>)>,
}

impl QueryCache {
    fn new() -> Self {
        Self {
            config: QueryCacheConfig::default(),
            entries: std::collections::VecDeque::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<Vec<f32>> {
        if !self.config.enabled {
            return None;
        }
        let position = self
            .entries
            .iter()
            .position(|(candidate, _)| candidate == key)?;
        let entry = self.entries.remove(position)?;
        let vector = entry.1.clone();
        self.entries.push_back(entry);
        Some(vector)
    }

    fn insert(&mut self, key: String, vector: Vec<f32>) {
        if !self.config.enabled {
            return;
        }
        if let Some(position) = self
            .entries
            .iter()
            .position(|(candidate, _)| *candidate == key)
        {
            self.entries.remove(position);
        }
        self.entries.push_back((key, vector));
        while self.entries.len() > self.config.capacity {
            self.entries.pop_front();
        }
    }

    fn configure(&mut self, config: QueryCacheConfig) {
        if self.config != config {
            self.config = config;
            self.entries.clear();
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Nanoseconds in one millisecond: the clock seam counts milliseconds and
/// SPEC-0010's date bounds count nanoseconds.
const NS_PER_MS: i64 = 1_000_000;

/// How long the semantic lane waits before it retries a failed model load.
const MODEL_LOAD_RETRY: Duration = Duration::from_secs(30);

/// How long the reranker may sit unused before the idle tick evicts it
/// (ADR-0071, SPEC-0007-R59).
///
/// The window is the spec's 120 s, not a setting: a shorter one would reload the
/// model between two queries of the same session, a longer one would keep a
/// cross-encoder's weights resident after the user moved on.
const RERANKER_IDLE_MS: i64 = 120_000;

/// The analyzer's external inputs, resolved once per search (SPEC-0010-R13 to
/// R22; WP-4.2).
///
/// Owns the strings a [`QueryEnvironment`] borrows, so one environment lives
/// exactly one search and carries no ambient state. Three sources, all of them
/// the engine's own:
///
/// - the instant comes from the engine's clock seam, so freezing the clock
///   fixes every relative date (R18) and the analyzer never reads the wall
///   clock;
/// - the extension registry is the `files.ext` set the index holds, never a
///   hardcoded list (R16, P8);
/// - the folders that `in:` can name are those of the index, asked only when a
///   query has an `in:` (R74).
struct QueryEnvironmentSources {
    /// Supplied UTC instant in nanoseconds; `None` leaves relative dates
    /// literal, which is the documented behaviour of a caller with no clock.
    now_ns: Option<i64>,
    /// Distance of the caller from UTC in minutes; zero is UTC.
    utc_offset_minutes: i32,
    /// Lowercase, dotless extensions in the index, in sorted order.
    extensions: Arc<Vec<String>>,
    folders: IndexFolders,
}

impl QueryEnvironmentSources {
    /// The environment of this search.
    fn environment(&self) -> QueryEnvironment<'_> {
        QueryEnvironment {
            now_ns: self.now_ns,
            utc_offset_minutes: self.utc_offset_minutes,
            extensions: self.extensions.as_slice(),
            folders: Some(&self.folders),
        }
    }
}

/// The folders that `in:` can name, from the table of names of the index
/// (SPEC-0010-R74).
struct IndexFolders(Store, Option<CancelToken>);

impl std::fmt::Debug for IndexFolders {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("IndexFolders")
    }
}

impl FolderNames for IndexFolders {
    fn find_folder(&self, names: &[&str]) -> Option<Vec<String>> {
        // A store that cannot answer leaves the words as text, as for a
        // folder that does not exist.
        snapshot_of(&self.0, self.1.as_ref())
            .and_then(|snapshot| snapshot.find_folder(names))
            .unwrap_or_else(|error| {
                // A cancelled search drops what it reads here (SPEC-0006-R78).
                if !matches!(error, seeky_core::StoreError::Cancelled) {
                    tracing::warn!(%error, "the folders of `in:` could not be read");
                }
                None
            })
    }
}

/// A read snapshot that stops when `cancel` is cancelled (SPEC-0006-R78).
fn snapshot_of(
    store: &Store,
    cancel: Option<&CancelToken>,
) -> std::result::Result<ReadSnapshot, seeky_core::StoreError> {
    let snapshot = store.read()?;
    if let Some(cancel) = cancel {
        snapshot.cancel_with(cancel)?;
    }
    Ok(snapshot)
}

/// Resolve the analyzer's external inputs from the engine's own sources.
///
/// One snapshot supplies the commit sequence the extension cache is keyed by;
/// on a cache miss the extensions come from the table of names, which follows
/// each commit by its difference, and no lock is held across it.
/// The offset from UTC is the one input that the caller gives (SPEC-0002-R72).
fn query_environment(
    state: &Inner,
    utc_offset_minutes: Option<i32>,
    cancel: Option<&CancelToken>,
) -> Result<QueryEnvironmentSources> {
    let commit = state.store.read()?.commit_seq().0;
    // A poisoned clock lock is not a search failure: the documented behaviour of
    // a caller without an instant is that relative dates stay literal text.
    let now_ns = state
        .clock
        .read()
        .ok()
        .map(|clock| clock.now_ms().saturating_mul(NS_PER_MS));
    let extensions = corpus_extensions(state, commit, cancel)?;
    Ok(QueryEnvironmentSources {
        now_ns,
        utc_offset_minutes: utc_offset_minutes.unwrap_or(0),
        extensions,
        folders: IndexFolders(state.store.clone(), cancel.cloned()),
    })
}

/// The extension registry of the index, cached per store commit sequence.
///
/// A committed write moves the sequence, so the next search re-reads the set
/// (WP-4.2). The cache keeps the search path off the `files` table: reading the
/// distinct extensions costs one index scan, and no ranking budget pays for it
/// once per search.
fn corpus_extensions(
    state: &Inner,
    commit: u64,
    cancel: Option<&CancelToken>,
) -> Result<Arc<Vec<String>>> {
    {
        let cached = state
            .extensions
            .lock()
            .map_err(|_| internal!("extension cache lock poisoned"))?;
        if let Some((cached_commit, extensions)) = cached.as_ref()
            && *cached_commit == commit
        {
            return Ok(Arc::clone(extensions));
        }
    }
    let extensions = Arc::new(snapshot_of(&state.store, cancel)?.file_extensions()?);
    let mut cached = state
        .extensions
        .lock()
        .map_err(|_| internal!("extension cache lock poisoned"))?;
    *cached = Some((commit, Arc::clone(&extensions)));
    Ok(extensions)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ChangeKind {
    Upsert {
        scan_dir: bool,
    },
    Remove,
    /// The path is the destination of a rename inside its root; `from` is the
    /// source (SPEC-0007-R52).
    Rename {
        from: PathBuf,
    },
    /// The path was the source of a paired rename; the destination's
    /// `Rename` carries it, so it emits nothing of its own.
    MovedAway,
}

/// One raw watcher event for [`Engine::submit_watch_events_for_test`].
#[doc(hidden)]
#[derive(Clone, Debug)]
pub enum TestWatchEvent {
    /// A path appeared.
    Create(PathBuf),
    /// A path's content changed.
    Modify(PathBuf),
    /// A path disappeared.
    Remove(PathBuf),
    /// The source half of a rename.
    RenameFrom(PathBuf),
    /// The destination half of a rename.
    RenameTo(PathBuf),
    /// Events were lost.
    Rescan,
}

impl TestWatchEvent {
    fn into_notify(self) -> Event {
        use notify::event::{CreateKind, DataChange, RemoveKind};
        let (kind, path) = match self {
            Self::Create(path) => (EventKind::Create(CreateKind::Any), path),
            Self::Modify(path) => (
                EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                path,
            ),
            Self::Remove(path) => (EventKind::Remove(RemoveKind::Any), path),
            Self::RenameFrom(path) => (EventKind::Modify(ModifyKind::Name(RenameMode::From)), path),
            Self::RenameTo(path) => (EventKind::Modify(ModifyKind::Name(RenameMode::To)), path),
            Self::Rescan => {
                return Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
            }
        };
        Event::new(kind).add_path(path)
    }
}

#[derive(Clone, Debug)]
struct WatchChange {
    root_id: String,
    path: PathBuf,
    kind: ChangeKind,
}

enum WatchMessage {
    Fs {
        root_id: String,
        event: Event,
        /// Its place in the queue. A test that skips the queue has none.
        _waiting: Option<Waiting>,
    },
    Error {
        root_id: String,
        error: notify::Error,
    },
    /// Test synchronization: acknowledged once the batch holding it, and the
    /// recovery work due after it, are done.
    Barrier(Sender<()>),
    Shutdown,
}

/// One synthetic watcher failure for the test hooks (SPEC-0007-R63).
#[doc(hidden)]
#[derive(Clone, Debug)]
pub enum TestWatchError {
    /// `notify`'s symlink-loop error under this path.
    SymlinkLoop(PathBuf),
    /// A path that vanished.
    PathNotFound(PathBuf),
    /// Permission denied under this path.
    PermissionDenied(PathBuf),
    /// The OS watch limit.
    WatchLimit,
    /// The backend could not start.
    StartFailed,
    /// An unexpected backend failure.
    Internal,
}

impl TestWatchError {
    fn to_notify(&self) -> notify::Error {
        match self {
            Self::SymlinkLoop(path) => {
                notify::Error::generic("symbolic link loop").add_path(path.clone())
            }
            Self::PathNotFound(path) => notify::Error::path_not_found().add_path(path.clone()),
            Self::PermissionDenied(path) => {
                notify::Error::io(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
                    .add_path(path.clone())
            }
            Self::WatchLimit => notify::Error::new(notify::ErrorKind::MaxFilesWatch),
            Self::StartFailed => notify::Error::new(notify::ErrorKind::WatchStartFailed),
            Self::Internal => notify::Error::generic("synthetic backend failure"),
        }
    }
}

/// Why a root's watch could not start (ADR-0092 §2).
#[derive(Clone, Copy, Debug)]
struct WatchStartFailure {
    class: WatchErrorClass,
}

struct WatchManager {
    watchers: Mutex<HashMap<String, RecommendedWatcher>>,
    tx: Sender<WatchMessage>,
    queue: WatchQueue,
    /// Runtime state of degraded roots; `Root.watch_enabled` stays the
    /// user's preference (ADR-0092 §3).
    recovery: Mutex<WatchRecovery>,
    log_throttle: Mutex<crate::diagnostics::LogThrottle>,
    shutting_down: AtomicBool,
    worker_restarts: AtomicU32,
    /// Test hook: added to the monotonic clock the recovery schedule reads.
    clock_offset_ms: AtomicU64,
    /// Test hook: the next watch starts fail with these errors.
    test_start_failures: Mutex<std::collections::VecDeque<TestWatchError>>,
    /// Test hook: the worker panics after its next batch.
    panic_next_batch: AtomicBool,
    /// Test hook: the next batch is not applied and fails.
    fail_next_batch: AtomicBool,
}

impl WatchManager {
    fn new(tx: Sender<WatchMessage>) -> Self {
        Self {
            watchers: Mutex::new(HashMap::new()),
            tx,
            queue: WatchQueue::new(),
            recovery: Mutex::new(WatchRecovery::default()),
            log_throttle: Mutex::new(crate::diagnostics::LogThrottle::default()),
            shutting_down: AtomicBool::new(false),
            worker_restarts: AtomicU32::new(0),
            clock_offset_ms: AtomicU64::new(0),
            test_start_failures: Mutex::new(std::collections::VecDeque::new()),
            panic_next_batch: AtomicBool::new(false),
            fail_next_batch: AtomicBool::new(false),
        }
    }

    /// The recovery schedule's clock.
    fn now(&self) -> Instant {
        Instant::now() + Duration::from_millis(self.clock_offset_ms.load(Ordering::Relaxed))
    }

    /// Wall-clock seconds on the same (offset) clock, for the health payload.
    fn now_unix_s(&self) -> i64 {
        let offset_s = self.clock_offset_ms.load(Ordering::Relaxed) / 1000;
        seeky_core::now_secs().saturating_add(i64::try_from(offset_s).unwrap_or(i64::MAX))
    }

    /// The wall-clock second of a recovery deadline.
    fn unix_at(&self, at: Instant) -> i64 {
        let ahead = at.saturating_duration_since(self.now()).as_secs();
        self.now_unix_s()
            .saturating_add(i64::try_from(ahead).unwrap_or(i64::MAX))
    }

    fn recovery(&self) -> std::sync::MutexGuard<'_, WatchRecovery> {
        self.recovery.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a throttled event may be logged now (SPEC-0017-R17).
    fn throttle(&self, event: &'static str, root_id: &str) -> bool {
        let now = self.now();
        self.log_throttle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .allow(event, root_id, now)
    }

    /// What a root's watcher does with each event and error: hand it to the
    /// worker, and never wait for it.
    fn handler(&self, root_id: &str) -> impl Fn(notify::Result<Event>) + Send + 'static {
        let tx = self.tx.clone();
        let folder = self.queue.folder();
        let root_id = root_id.to_string();
        move |result| {
            let message = match result {
                Ok(event) => {
                    let Some((event, waiting)) = folder.admit(event) else {
                        return;
                    };
                    WatchMessage::Fs {
                        root_id: root_id.clone(),
                        event,
                        _waiting: Some(waiting),
                    }
                }
                Err(error) => WatchMessage::Error {
                    root_id: root_id.clone(),
                    error,
                },
            };
            let _ = tx.send(message);
        }
    }

    /// Install the root's recursive watcher (ADR-0005), built from
    /// [`crate::watcher::watcher_config`] (ADR-0092 §1).
    fn start(
        &self,
        root: &Root,
        exclusions: &RootExclusions,
    ) -> std::result::Result<(), WatchStartFailure> {
        if !root.watch_enabled {
            return Ok(());
        }
        let mut watchers = self.watchers.lock().map_err(|_| WatchStartFailure {
            class: WatchErrorClass::InternalTransient,
        })?;
        if watchers.contains_key(&root.id) {
            return Ok(());
        }
        let root_path = Path::new(&root.path);
        let fail = |error: &notify::Error| WatchStartFailure {
            class: classify(error, root_path, exclusions, true),
        };
        let injected = self
            .test_start_failures
            .lock()
            .ok()
            .and_then(|mut failures| failures.pop_front());
        if let Some(failure) = injected {
            return Err(fail(&failure.to_notify()));
        }

        let mut watcher =
            RecommendedWatcher::new(self.handler(&root.id), crate::watcher::watcher_config())
                .map_err(|error| fail(&error))?;
        watcher
            .watch(root_path, RecursiveMode::Recursive)
            .map_err(|error| fail(&error))?;
        watchers.insert(root.id.clone(), watcher);
        Ok(())
    }

    /// Re-install a root's watcher: a Retry of a partial root (ADR-0092 §3).
    fn restart(
        &self,
        root: &Root,
        exclusions: &RootExclusions,
    ) -> std::result::Result<(), WatchStartFailure> {
        self.stop(&root.id);
        self.start(root, exclusions)
    }

    fn is_watching(&self, root_id: &str) -> bool {
        self.watchers
            .lock()
            .map(|watchers| watchers.contains_key(root_id))
            .unwrap_or(false)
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

/// Install an OCR engine into the step and re-enqueue the files it can now
/// transcribe (SPEC-0009-R14).
fn install_ocr_engine(state: &Arc<Inner>, engine: Arc<dyn seeky_core::OcrEngine>) -> Result<usize> {
    state.ocr.install(engine);
    // As a load of the text model: an engine for a measurement queues no job.
    if state.background == Background::Off {
        return Ok(0);
    }
    let count = reenqueue_ocr_candidates(state)?;
    state.control.wake();
    Ok(count)
}

/// Queue the files that have something left for the active OCR engine
/// (SPEC-0009-R14, R20).
fn reenqueue_ocr_candidates(state: &Arc<Inner>) -> Result<usize> {
    let preprocessing = state
        .ocr
        .active_identity()
        .or_else(|| state.ocr.reading_identity())
        .map(|identity| identity.preprocessing_version);
    state
        .scheduler
        .reenqueue_ocr_candidates(preprocessing, |rel_path| {
            state.ocr.supports_path(Path::new(rel_path))
        })
        .map_err(|error| EngineError::Internal(indexer_error_label(&error)))
}

/// Load the installed CPU OCR pack and install it (ADR-0049, SPEC-0009-R14,
/// R27), re-deciding its provider each time so a settings or governor change
/// takes effect without a restart (SPEC-0012-R55).
fn load_installed_ocr(state: &Arc<Inner>, reload: bool) -> Result<bool> {
    if !state.ocr_enabled.load(std::sync::atomic::Ordering::Acquire)
        || (!reload && state.ocr.active_identity().is_some())
    {
        return Ok(false);
    }
    // The lane holds the only strong reference to the loaded engine, so its
    // release paths (`release_now`, `release_if_idle`, `release_on_pressure`)
    // free the engine's sessions only when the lane can rebuild it: give it
    // that factory before an engine is installed (SPEC-0007-R57, plan S4.4).
    state.ocr.set_engine_factory(ocr_engine_factory(state));
    let changes = state.control.changes();
    let Some(engine) = build_installed_ocr_engine(state)? else {
        return Ok(false);
    };
    install_ocr_engine(state, engine)?;
    // A change during the build found no engine to release.
    if state.control.changes() != changes {
        release_ocr_engine(state);
    }
    Ok(true)
}

/// The factory the OCR lane reloads a released engine through
/// (SPEC-0007-R57).
///
/// Weak on purpose: the factory is stored in the lane, the lane lives in
/// `Inner`, so a strong handle here would keep this engine and its store alive
/// after the last handle dropped.
fn ocr_engine_factory(state: &Arc<Inner>) -> crate::indexing::OcrEngineFactory {
    let state = Arc::downgrade(state);
    Arc::new(move || {
        let state = state.upgrade()?;
        // A pack that is gone, or that cannot load now, is a typed load failure
        // the pass reports once (R27); it never fabricates an engine.
        build_installed_ocr_engine(&state).ok().flatten()
    })
}

/// Build the installed CPU OCR engine without installing it (ADR-0049,
/// SPEC-0009-R14, SPEC-0012-R55).
///
/// Returns `Ok(None)` when no pack is installed; the provider is re-decided on
/// every call, so a reload after a release honors the settings and governor in
/// force by then.
fn build_installed_ocr_engine(
    state: &Arc<Inner>,
) -> Result<Option<Arc<dyn seeky_core::OcrEngine>>> {
    let Some(dir) = named_ocr_dir(state) else {
        return Ok(None);
    };
    match open_ocr_pack(state, &dir, None) {
        Ok(engine) => Ok(Some(engine)),
        // An update can replace the pack between the read of the record and the
        // open of its files (SPEC-0013-R49): read the record again, once.
        Err(error) => match named_ocr_dir(state) {
            Some(now) if now != dir => open_ocr_pack(state, &now, None).map(Some),
            _ => Err(error),
        },
    }
}

/// Load the OCR pack of `dir` on the provider of `policy`, or on the one that the
/// settings and the governor choose when there is none.
fn open_ocr_pack(
    state: &Arc<Inner>,
    dir: &Path,
    policy: Option<ProviderPolicy>,
) -> Result<Arc<dyn seeky_core::OcrEngine>> {
    if let Some(open) = &state.ocr_packs {
        return Ok(open(dir)?);
    }
    let registry = provider_registry(state)?;
    let manifest = registry.inspect_manifest(dir, false)?;
    let policy =
        policy.unwrap_or_else(|| selected_ocr_policy(state, &registry, manifest.manifest()));
    Ok(registry.load_ocr_engine(
        &manifest,
        &session_config_with_hint(policy, state.control.hint()),
    )?)
}

/// The provider policy the OCR step uses now (SPEC-0012-R55).
fn selected_ocr_policy(
    state: &Inner,
    registry: &Arc<ModelRegistry>,
    manifest: &seeky_core::ModelManifest,
) -> ProviderPolicy {
    let settings = state
        .provider_settings
        .read()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    let backend = backend_from_state(state).unwrap_or(Backend::Cpu);
    let key = selection_key(manifest, SelectionComponent::FirstComponent);
    // OCR serves the indexing workload only, so it is measured and selected for
    // `Indexing` and never evaluated as a query component (SPEC-0012-R55): it
    // can no longer refuse an accelerator with `NotMeasured` for a workload it
    // does not serve.
    let decision = session_decision_for(
        state,
        registry,
        &settings,
        backend,
        &key.revision,
        &key.variant_id,
        ComponentWorkloads::IndexingOnly,
    );
    report_provider_refusals(state, &decision.refusals, &key);
    decision.policy
}

/// What the provisioner asks before a new OCR pack takes the place of the
/// installed one (SPEC-0013-R49). Weak, because the engine holds the
/// provisioner.
struct EngineOcrProof(std::sync::Weak<Inner>);

impl seeky_provision::OcrPackProof for EngineOcrProof {
    fn check(&self, new: &Path, installed: &Path) -> seeky_provision::Proof {
        let Some(state) = self.0.upgrade() else {
            return seeky_provision::Proof::CannotTell;
        };
        let processor = ProviderPolicy::Explicit(ProviderKind::Cpu);
        crate::ocr_proof::prove(
            |dir| open_ocr_pack(&state, dir, Some(processor)),
            new,
            installed,
        )
    }
}

/// Let the sessions of the indexing follow a change of mode (SPEC-0012-R55,
/// R56): full speed began or ended, a pause ended, or the power source changed.
/// It may run on a lane thread, so it loads nothing and waits for nothing.
/// Nothing here persists a mode.
fn follow_mode_change(state: &Inner) {
    reselect_text_model(state);
    release_ocr_engine(state);
}

/// A change of the mode or of the switch for the card can move the sessions of
/// the text model. The next indexing job selects the providers again. The
/// indexing session goes now, with its memory and threads; searches keep their
/// model.
fn reselect_text_model(state: &Inner) {
    // Only when an installed model can be loaded again: a test may inject one
    // that cannot.
    if text_model_dir(state).is_err() {
        return;
    }
    state.text_reselect.store(true, Ordering::SeqCst);
    // A load that is under way chose before this change.
    state.engine_load_gen.fetch_add(1, Ordering::SeqCst);
    if let Some(model) = state.engine.lock().ok().and_then(|slot| slot.clone()) {
        // Does not wait for a batch: the next one rebuilds the session anyway.
        model.release_indexing_session();
    }
    state.control.wake();
}

/// Release the OCR engine; the next page or file loads one for the mode in
/// force.
fn release_ocr_engine(state: &Inner) {
    if state.ocr.try_release_now() {
        return;
    }
    // An engine that is loading holds its slot for the whole load. The caller
    // may be a lane, so another thread waits for it.
    let ocr = Arc::clone(&state.ocr);
    let governor = state.control.governor();
    let spawned = std::thread::Builder::new()
        .name("seeky-ocr-release".into())
        .spawn(move || {
            ocr.release_now();
            // A pass may have taken the old engine since the change was counted.
            governor.announce_change();
        });
    if let Err(error) = spawned {
        tracing::warn!(error = %error, "the OCR engine of the mode before stays loaded");
    }
}

/// Empty the slot of the text model, unless a search is under way: it may be
/// about to use the model (ADR-0071). The model is dropped after the lock.
/// Returns whether the slot is empty now.
fn drop_text_model(state: &Inner) -> bool {
    let model = match state.engine.lock() {
        Ok(mut slot) if !state.scheduler.query_active() => slot.take(),
        _ => return false,
    };
    drop(model);
    true
}

/// After an accelerator failed, release every session on it, so that the memory
/// of the lost device goes too. The models load again when needed, on CPU
/// (SPEC-0012-R7). Waits for a search to end: the next job or idle tick calls
/// again. Returns whether there was a loss to handle.
fn release_lost_accelerator(state: &Inner) -> bool {
    if state.scheduler.query_active() || !state.text_model_use.take_loss() {
        return false;
    }
    // Only a model that can be loaded again goes: a test injects one that cannot.
    if text_model_dir(state).is_ok() {
        // A load under way may have opened sessions before the loss.
        state.engine_load_gen.fetch_add(1, Ordering::SeqCst);
        if !drop_text_model(state) {
            state.text_model_use.lost();
            return false;
        }
        // The next job loads the model at once, also after an earlier failure.
        if let Ok(mut last) = state.model_load_last_failure.lock() {
            *last = None;
        }
    }
    tracing::warn!(
        event = "provider.sessions_released",
        "an accelerator failed or was slower; its sessions are released and the models use the CPU"
    );
    if state.ocr.active_identity().is_some() {
        let _ = state.ocr.release_now();
    }
    release_idle_reranker(state);
    true
}

/// The text model for an indexing job. It is loaded when the slot is empty (at
/// open, after a backend or provider-policy change emptied it, or after an idle
/// release), so indexing never depends on a search having loaded it first. A
/// failed load is retried at most every `MODEL_LOAD_RETRY`. After a change of
/// the mode it may be replaced by one on other providers. A load into the empty
/// slot runs at normal speed (SPEC-0007-R77).
fn indexing_model(
    state: &Inner,
    load: impl FnOnce(&Inner) -> Result<()>,
) -> Option<Arc<dyn TextEmbedder>> {
    release_lost_accelerator(state);
    let loaded = || state.engine.lock().ok().and_then(|slot| slot.clone());
    let model = if let Some(model) = loaded() {
        if state.text_reselect.swap(false, Ordering::SeqCst) {
            if let Err(error) = replace_moved_text_model(state) {
                // The flag stays off: the next change tries again.
                tracing::warn!(error = %error, "the change of the providers of the text model did not complete");
            }
            loaded().unwrap_or(model)
        } else {
            model
        }
    } else {
        let last_failure = &state.model_load_last_failure;
        if last_failure
            .lock()
            .ok()?
            .is_some_and(|at| at.elapsed() < MODEL_LOAD_RETRY)
        {
            return None;
        }
        // A search that comes now waits for this load.
        let result = {
            let _normal = state.control.at_normal_speed();
            load(state)
        };
        if let Ok(mut last) = last_failure.lock() {
            *last = result.is_err().then(Instant::now);
        }
        result.ok()?;
        loaded()?
    };
    // Also for a model that this job loaded: its memory has to go again.
    state.text_model_use.indexed();
    indexing_embedder_power(state, model.as_ref());
    Some(model)
}

/// Milliseconds until the idle releases of [`release_reranker_if_idle`] and
/// [`release_indexing_memory`] (SPEC-0007-R72).
fn idle_releases_in_ms(state: &Inner) -> Vec<i64> {
    let now_ms = state.clock.read().map_or(0, |clock| clock.now_ms());
    let reranker = state
        .reranker
        .read()
        .is_ok_and(|slot| slot.is_some())
        .then(|| {
            state
                .reranker_last_used_ms
                .load(Ordering::Relaxed)
                .saturating_add(RERANKER_IDLE_MS)
                .saturating_sub(now_ms)
        });
    reranker
        .into_iter()
        .chain(state.text_model_use.release_in_ms(now_ms))
        .collect()
}

/// Release what indexing left in the text model once no job has needed it for
/// a while, or at once after an accelerator failed (SPEC-0007-R68).
fn release_indexing_memory(state: &Inner) -> bool {
    if release_lost_accelerator(state) {
        return true;
    }
    let now_ms = state.clock.read().map_or(0, |clock| clock.now_ms());
    if !state.text_model_use.release_due(now_ms) {
        return false;
    }
    let Some(model) = state.engine.lock().ok().and_then(|slot| slot.clone()) else {
        state.text_model_use.fresh();
        return false;
    };
    // The memory of an accelerator stays while the query session is on it. A
    // model that found no room there is loaded again, to look once more.
    let whole = model.descriptor().provider != ProviderKind::Cpu
        || state
            .cpu_stand_in
            .get()
            .is_some_and(|stand_in| stand_in.text_lacks_memory());
    if whole && text_model_dir(state).is_ok() {
        drop(model);
        if !drop_text_model(state) {
            return false;
        }
    } else {
        model.release_indexing_session();
    }
    state.text_model_use.fresh();
    true
}

/// A session configuration that carries the governor's indexing hint
/// (SPEC-0012-R55: an `IndexingOnly` component's CPU session takes its thread
/// count from it).
pub(crate) fn session_config_with_hint(
    policy: ProviderPolicy,
    hint: seeky_core::GovernorHint,
) -> SessionConfig {
    SessionConfig {
        provider_policy: policy,
        indexing_intra_op_threads: hint.indexing_threads.max(1),
        indexing_placement: hint.indexing_placement,
        indexing_max_batch_size: hint.indexing_max_batch_size.max(1),
        indexing_max_batch_tokens: hint.indexing_max_batch_tokens.max(1),
        ..SessionConfig::default()
    }
}

/// Identity of the provider a backend selects, for a parity-failure reason
/// (SPEC-0013-R21). Auto resolves to CPU until an accelerator is validated
/// (ADR-0016, ADR-0025).
fn provider_id(backend: Backend) -> ProviderId {
    let kind = match backend {
        Backend::Auto | Backend::Cpu => ProviderKind::Cpu,
        Backend::WebGpu => ProviderKind::WebGpu,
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

/// The analyzer policy this engine serves (WP-3.9); `Uniform` when the lock is
/// poisoned, because the shipped default never routes.
fn analyzer_policy(state: &Inner) -> AnalyzerPolicy {
    state
        .analyzer_policy
        .read()
        .map(|policy| *policy)
        .unwrap_or(AnalyzerPolicy::Uniform)
}

/// The current capability value (SPEC-0013-R17, R18).
///
/// Without a provisioner the engine reports the install-time truth: filename
/// and lexical search are ready, and everything that needs an asset is not.
fn capabilities_of(state: &Inner) -> ProvisionCapabilities {
    provisioning(state).map_or_else(lexical_first_capabilities, |link| link.capabilities())
}

/// The capability value plus path-free installed coverage (SPEC-0013-R17-R19).
///
/// Without a provisioner the engine reports the install-time capability truth
/// and no installed coverage: there is no installed set to cover.
fn provision_snapshot_of(state: &Inner) -> ProvisionSnapshot {
    provisioning(state).map_or_else(
        || ProvisionSnapshot {
            capabilities: lexical_first_capabilities(),
            coverage: Vec::new(),
        },
        |link| link.snapshot(),
    )
}

/// Whether the semantic capability is `Ready`. With no provisioner attached
/// there is no capability model to consult, so the loaded-model checks alone
/// decide (the as-built development mode).
fn semantic_ready(state: &Inner) -> bool {
    provisioning(state).is_none_or(|link| link.capabilities().is_ready(CapabilityKind::Semantic))
}

/// Whether a model makes the query vector of a search: semantic search is
/// neither unavailable nor failed, and a model is loaded or installed. Without
/// one the vectors are not asked, and a missing vector index is not said
/// (SPEC-0010-R77).
fn has_query_model(state: &Inner) -> bool {
    if let Some(link) = provisioning(state)
        && matches!(
            link.capabilities().state(CapabilityKind::Semantic),
            CapabilityState::Unavailable | CapabilityState::Failed(_)
        )
    {
        return false;
    }
    state.engine.lock().is_ok_and(|slot| slot.is_some()) || text_model_dir(state).is_ok()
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

/// The PDFium library this process uses (SPEC-0013-R22).
///
/// The resolved path, or the installed set's `pdfium/` asset when the library
/// arrived after the open. A report only; nothing is loaded here.
fn pdfium_library(state: &Inner) -> Option<PathBuf> {
    state
        .pdfium_dll
        .clone()
        .or_else(|| provisioning(state).and_then(|link| link.pdfium_library()))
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
        let registry = Arc::clone(registry);
        drop(slot);
        attach_installed_webgpu(state, &registry);
        return Ok(registry);
    }
    let events = Arc::clone(&state.text_model_use) as Arc<dyn seeky_core::InferEventSink>;
    let registry = Arc::new(match &state.make_registry {
        Some(make) => make(events),
        None => runtime_registry(state, events)?,
    });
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
    let _ = state.cpu_stand_in.set(registry.cpu_stand_in());
    *slot = Some(Arc::clone(&registry));
    Ok(registry)
}

/// The registry over the installed ONNX Runtime.
fn runtime_registry(
    state: &Inner,
    events: Arc<dyn seeky_core::InferEventSink>,
) -> Result<ModelRegistry> {
    let ort_library_path = state
        .ort_lib
        .clone()
        .or_else(|| provisioning(state).and_then(|link| link.runtime_library()))
        .ok_or(EngineError::AssetUnavailable(ASSET_RUNTIME))?;
    let webgpu_library_path = state
        .webgpu_lib
        .clone()
        .or_else(|| provisioning(state).and_then(|link| link.webgpu_library()));
    Ok(ModelRegistry::init_with_webgpu_preference(
        OrtRuntimeConfig {
            ort_library_path,
            cache_dir: state.cache_dir.clone(),
            webgpu_library_path,
        },
        events,
        state.startup_webgpu_adapter.as_deref(),
    )?)
}

/// Hand a WebGPU pack installed after the registry started to the registry,
/// so the GPU is usable without restarting the app (SPEC-0012-R39).
fn attach_installed_webgpu(state: &Inner, registry: &ModelRegistry) {
    if registry.has_webgpu_library() {
        return;
    }
    let library = state
        .webgpu_lib
        .clone()
        .or_else(|| provisioning(state).and_then(|link| link.webgpu_library()));
    if let Some(library) = library {
        registry.attach_webgpu_library(&library);
    }
}

/// The backends `get_status` offers: CPU always, and WebGPU only when the
/// provider layer reports it usable on this machine (ADR-0025 item 2). With no
/// runtime installed nothing but CPU is offered.
fn available_backends(state: &Inner) -> Vec<String> {
    let mut available = vec!["cpu".to_string()];
    if state.test_lexical {
        return available;
    }
    let Ok(registry) = provider_registry(state) else {
        return available;
    };
    let webgpu_usable = registry
        .provider_availability()
        .iter()
        .any(|provider| provider.id.kind == ProviderKind::WebGpu && provider.state.is_usable());
    if webgpu_usable {
        available.push("webgpu".to_string());
    }
    available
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
    chosen_gpu: Option<seeky_core::GpuInfo>,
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
            chosen_gpu: None,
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
        chosen_gpu: registry.chosen_webgpu_adapter().cloned(),
    }
}

/// Resolve the provider policy for a component about to be loaded
/// (SPEC-0012-R4, R8, R9, R12).
/// The backend a policy puts in force (SPEC-0012-R65).
///
/// An explicit policy names its provider. `Auto` names the provider it resolves
/// to for a session created now, which is CPU while nothing is measured and the
/// measured accelerator afterwards (SPEC-0012-R4, ADR-0061).
fn policy_backend(state: &Inner, policy: ProviderPolicy) -> Backend {
    match policy {
        ProviderPolicy::Auto => match auto_query_provider(state).kind {
            ProviderKind::Cpu => Backend::Cpu,
            ProviderKind::WebGpu => Backend::WebGpu,
            // Every other provider is an NPU-class accelerator in this build.
            _ => Backend::Npu,
        },
        ProviderPolicy::Explicit(ProviderKind::Cpu) => Backend::Cpu,
        ProviderPolicy::Explicit(ProviderKind::WebGpu) => Backend::WebGpu,
        ProviderPolicy::Explicit(_) => Backend::Npu,
    }
}

/// The provider `Auto` selects for a query session created right now.
///
/// The same decision a load takes (SPEC-0012-R4, R8), read without loading
/// anything: no model directory, no registry, or no measurement keeps CPU.
fn auto_query_provider(state: &Inner) -> ProviderId {
    let Ok(registry) = provider_registry(state) else {
        return ProviderId::cpu();
    };
    let Ok(model_dir) = text_model_dir(state) else {
        return ProviderId::cpu();
    };
    let Ok(manifest) = registry.inspect_manifest(&model_dir, false) else {
        return ProviderId::cpu();
    };
    let key = selection_key(manifest.manifest(), SelectionComponent::TextEmbedder);
    let settings = state
        .provider_settings
        .read()
        .map_or_else(|_| ProviderSettings::default(), |settings| settings.clone());
    let backend = backend_from_state(state).unwrap_or(Backend::Auto);
    let decision = session_decision_for_workload(
        state,
        &registry,
        &settings,
        backend,
        &key.revision,
        &key.variant_id,
        ComponentWorkloads::QueryAndIndexing,
    );
    decision_provider_for(&decision, Workload::Query)
}

fn session_decision_for(
    state: &Inner,
    registry: &Arc<ModelRegistry>,
    settings: &ProviderSettings,
    backend: Backend,
    model_revision: &str,
    variant_id: &str,
    workloads: ComponentWorkloads,
) -> SessionDecision {
    session_decision_for_workload(
        state,
        registry,
        settings,
        backend,
        model_revision,
        variant_id,
        workloads,
    )
}

fn effective_power(
    governor_power: seeky_core::PowerSource,
    profile_power: seeky_core::PowerState,
) -> seeky_core::PowerState {
    match governor_power {
        seeky_core::PowerSource::Ac => seeky_core::PowerState::Ac,
        seeky_core::PowerSource::Battery => seeky_core::PowerState::Battery,
        seeky_core::PowerSource::Unknown => profile_power,
    }
}

/// Whether an indexing session on an accelerator may run now (SPEC-0012-R9).
fn indexing_accelerator_allowed(
    status: &seeky_core::GovernorStatus,
    profile: Option<&seeky_core::HardwareProfile>,
    chosen_gpu: Option<&seeky_core::GpuInfo>,
    settings: &ProviderSettings,
) -> bool {
    if status.allow_discrete_gpu || !webgpu_uses_dedicated_gpu(profile, chosen_gpu) {
        return true;
    }
    let profile_power = profile.map_or(seeky_core::PowerState::Unknown, |profile| profile.power);
    let power = effective_power(status.power, profile_power);
    // An unknown power source behaves as AC, exactly as `energy.rs` decides
    // (ADR-0071): a host whose platform reports no power query is not refused a
    // discrete GPU for the whole session.
    power.is_ac_like() && settings.use_gpu_for_background_indexing
}

fn session_decision_for_workload(
    state: &Inner,
    registry: &Arc<ModelRegistry>,
    settings: &ProviderSettings,
    backend: Backend,
    model_revision: &str,
    variant_id: &str,
    workloads: ComponentWorkloads,
) -> SessionDecision {
    let mut snapshot = provider_snapshot(state, Some(registry));
    let governor_status = state.control.mode();
    if let Some(profile) = snapshot.profile.as_mut() {
        profile.power = effective_power(governor_status.power, profile.power);
    }
    let runtime = ProviderRuntime {
        profile: snapshot.profile.as_ref(),
        availability: &snapshot.availability,
        measurements: &snapshot.measurements,
        governor: state.control.hint(),
        chosen_gpu: snapshot.chosen_gpu.as_ref(),
    };
    session_decision(
        &runtime,
        settings,
        settings.policy_for(backend),
        model_revision,
        variant_id,
        workloads,
    )
}

fn indexing_embedder_power(state: &Inner, embedder: &dyn TextEmbedder) {
    embedder.refresh_indexing_power_permission(&|| {
        let status = state.control.mode();
        let profile = state
            .provider_profile
            .read()
            .ok()
            .and_then(|profile| profile.clone());
        let registry = state
            .provider_registry
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        let chosen_gpu = registry
            .as_ref()
            .and_then(|registry| registry.chosen_webgpu_adapter());
        state.provider_settings.read().is_ok_and(|settings| {
            indexing_accelerator_allowed(&status, profile.as_ref(), chosen_gpu, &settings)
        })
    });
}

/// Report the refusals of one load decision, scoped to the component about to
/// load (SPEC-0012-R11, R47). Reported with every load decision, never once
/// per process, so a changed reason or an evicted event is reported again.
fn report_provider_refusals(
    state: &Inner,
    refusals: &[(Workload, ProviderId, ProviderRefusal)],
    key: &SelectionKey,
) {
    state.provider_events.emit_all(refusal_events(
        refusals,
        &key.model_id,
        &key.revision,
        &key.component,
    ));
}

/// The post-measurement rebuild step of the speed test (SPEC-0012-R51).
///
/// Drops the cached text embedder and runs `load`, the same load a search
/// would make next (in production [`ensure_engine`]: same lock, R6 bound,
/// parity check, SPEC-0013-R17 reporting), so the next `ProviderSelected`
/// reflects the configured policy and the new measurements. A failure adds no
/// failure state: it is logged, the report is returned intact, and the next
/// search or indexing job retries the load.
fn rebuild_after_measurement<T>(
    report: T,
    embedder: &Mutex<Option<Arc<dyn TextEmbedder>>>,
    load: impl FnOnce() -> Result<()>,
) -> T {
    if let Ok(mut slot) = embedder.lock() {
        *slot = None;
    }
    if let Err(error) = load() {
        tracing::debug!(
            error_kind = crate::diagnostics::error_kind(&error),
            "post-measurement embedder load failed"
        );
    }
    report
}

#[cfg(test)]
thread_local! {
    /// The phases of the opens on this thread, for a test to read.
    static NAMED_PHASES: std::cell::RefCell<Vec<(&'static str, Duration)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Names every part of `Engine::open` in the startup log. A phase begins where
/// the one before it ended, so no part of the total goes without a name.
struct OpenPhases {
    started: Instant,
    phase_started: Instant,
}

impl OpenPhases {
    fn start() -> Self {
        let started = Instant::now();
        Self {
            started,
            phase_started: started,
        }
    }

    fn end(&mut self, step: &'static str) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.phase_started);
        self.phase_started = now;
        #[cfg(test)]
        NAMED_PHASES.with_borrow_mut(|named| named.push((step, elapsed)));
        tracing::info!(
            target: "seeky::startup",
            step,
            elapsed_ms = elapsed.as_millis() as u64,
        );
    }

    fn finish(self) {
        let total = self.phase_started.duration_since(self.started);
        #[cfg(test)]
        NAMED_PHASES.with_borrow_mut(|named| named.push(("engine.open_total", total)));
        tracing::info!(
            target: "seeky::startup",
            step = "engine.open_total",
            total_ms = total.as_millis() as u64,
        );
    }
}

/// Make the loaded model's text generation the one the lanes fill.
///
/// A restart with a `building` generation resumes it rather than starting over,
/// and fills only what is still missing (SPEC-0006-R38).
fn prepare_text_generation(
    state: &Inner,
    descriptor: &seeky_core::ActiveModelDescriptor,
) -> Result<()> {
    let begun = ensure_semantic_generation(&state.store, descriptor, analyzer_policy(state));
    or_wait_for_room(state, begun)?;
    or_wait_for_room(state, crate::generations::resume_build(&state.store))
}

/// Too little room for a new generation is no failure: the active one serves until
/// there is some (SPEC-0006-R39, SPEC-0007-R33).
fn or_wait_for_room<T>(state: &Inner, step: Result<T>) -> Result<()> {
    if let Some(refused) = refused_for_room(step)? {
        state.scheduler.wait_for_room(&refused);
    }
    Ok(())
}

/// The refusal of a step for which the disk has no room. Somebody has to wait for it.
fn refused_for_room<T>(step: Result<T>) -> Result<Option<seeky_store::StoreError>> {
    match step {
        Ok(_) => Ok(None),
        Err(EngineError::Storage(refused)) if refused.is_out_of_room() => {
            tracing::warn!(error = %refused, "a new generation waits for room on the disk");
            Ok(Some(refused))
        }
        Err(error) => Err(error),
    }
}

/// Do what the open left out while the store's pages were unchecked
/// (SPEC-0007-R64): start the lanes and the reconcile, sweep the classes that were
/// switched, and what [`resume_work`] does.
fn resume_after_page_check(state: &Arc<Inner>) {
    apply_analyzer(state);
    state.scheduler.page_check_passed();
    state.class_changes.page_check_passed();
    resume_work(state);
}

/// Do what an open does, because nobody took note of what a full disk refused
/// (SPEC-0007-R33). The walk of every folder is the scheduler's.
fn resume_after_full_disk(state: &Arc<Inner>) {
    apply_analyzer(state);
    if let Err(error) = state.class_changes.resume_exclusions() {
        tracing::warn!(error = %error, "changed exclusions were not applied");
    }
    resume_work(state);
}

fn apply_analyzer(state: &Inner) {
    let applied = crate::analyzer::apply(&state.store, analyzer_policy(state));
    if let Err(error) = or_wait_for_room(state, applied) {
        tracing::warn!(error = %error, "the analyzer was not applied");
    }
}

/// Resume the build, queue what a model or an OCR engine loaded meanwhile can work
/// on, finish the removals of folders, and run the one-time backfills.
fn resume_work(state: &Arc<Inner>) {
    // A model that is loading prepares its own generation; one of the two does
    // it at a time.
    let loading = state.engine_load.lock();
    if state.scheduler.is_stopping() {
        return;
    }
    let loaded = state.engine.lock().ok().and_then(|slot| slot.clone());
    let has_model = loaded.is_some();
    let prepared = match loaded {
        Some(embedder) => prepare_text_generation(state, embedder.descriptor()),
        None => or_wait_for_room(state, crate::generations::resume_build(&state.store)),
    };
    drop(loading);
    if let Err(error) = prepared {
        tracing::warn!(error = %error, "the build of the vectors was not resumed");
    }
    if has_model {
        let _ = state.scheduler.reenqueue_model_failures();
    }
    if state.ocr.active_identity().is_some()
        && let Err(error) = reenqueue_ocr_candidates(state)
    {
        tracing::warn!(error = %error, "OCR candidates were not queued");
    }
    finish_root_removals(state);
    start_backfills(state);
}

/// Passages that one transaction deletes of a folder whose removal an exit
/// stopped.
const REMOVAL_STEP_PASSAGES: usize = 4_096;

/// Finish the folder removals that an earlier exit recorded, off the caller's
/// thread and in small transactions (SPEC-0007-R66).
fn finish_root_removals(state: &Arc<Inner>) {
    if !matches!(root_removal_pending(state), Ok(true)) {
        return;
    }
    let weak = Arc::downgrade(state);
    let _ = std::thread::Builder::new()
        .name("seeky-root-removals".into())
        .spawn(move || {
            // An exit must not wait for this thread to let go of the engine.
            while let Some(state) = weak.upgrade() {
                if state.scheduler.is_stopping() {
                    return;
                }
                match finish_one_step(&state) {
                    Ok(true) => {}
                    Ok(false) => {
                        // Its files may have been the last without a vector.
                        if let Err(error) = crate::generations::try_promote(&state.store) {
                            tracing::warn!(error = %error, "the new vectors were not taken into use");
                        }
                        // A folder inside the removed one has files that the
                        // removed one held until now.
                        state
                            .scheduler
                            .start_reconcile(crate::indexing::ReconcileScope::All);
                        update_health(&state, |_| {});
                        return;
                    }
                    Err(EngineError::Storage(seeky_store::Error::WriterClosed)) => return,
                    Err(error) => {
                        tracing::warn!(error = %error, "a folder removal was not finished; the next start tries again");
                        return;
                    }
                }
            }
        });
}

fn root_removal_pending(state: &Inner) -> Result<bool> {
    Ok(state.store.read()?.root_removal_pending()?)
}

/// Returns whether more is left to delete.
fn finish_one_step(state: &Inner) -> Result<bool> {
    state
        .store
        .writer()
        .submit(WriteCommand::FinishRootRemovals {
            max_passages: REMOVAL_STEP_PASSAGES,
        })?
        .wait()?;
    root_removal_pending(state)
}

/// Queue what the files of a folder that is added again still miss: their jobs
/// went with its removal (SPEC-0007-R66).
fn resume_added_root(state: &Arc<Inner>) {
    let state = Arc::clone(state);
    // Off the caller's thread: it looks at every file of the index.
    let _ = std::thread::Builder::new()
        .name("seeky-resume-folder".into())
        .spawn(move || {
            // The end of the page check does the same for all folders.
            if !state.scheduler.is_stopping() && !state.store.page_check_pending() {
                queue_missing_work(&state);
            }
        });
}

fn queue_missing_work(state: &Arc<Inner>) {
    // A model that is loading prepares its own generation; one of the two does
    // it at a time.
    let _loading = state.engine_load.lock();
    if let Err(error) = crate::generations::resume_build(&state.store) {
        tracing::warn!(error = %error, "missing vectors were not queued for the added folder");
    }
    if state.ocr.active_identity().is_some()
        && let Err(error) = reenqueue_ocr_candidates(state)
    {
        tracing::warn!(error = %error, "OCR candidates were not queued for the added folder");
    }
    state.control.wake();
}

/// Run the one-time backfills off the caller's thread.
fn start_backfills(state: &Inner) {
    // ADR-0081 / D1: one-shot background backfill of `files.doc_context` for
    // existing OCR-transcribed documents (without re-OCR), and ADR-0087 / D1:
    // one-shot background backfill of legacy text-class files containing
    // `U+FFFD` replacement characters, preserving the R5 cold-start budget.
    let store = state.store.clone();
    let scheduler = state.scheduler.clone();
    let started = std::thread::Builder::new()
        .name("seeky-startup-backfill".into())
        .spawn(move || {
            Engine::run_ocr_doc_context_backfill(&store, || scheduler.is_stopping());
            scheduler.wake();
            let _ = scheduler.reenqueue_encoding_candidates();
            // ADR-0090: one-shot re-enqueue of files skipped as `Empty` under
            // the old short-document floor (SPEC-0008-R35).
            let _ = scheduler.reenqueue_short_document_candidates();
            if let Err(error) = scheduler.repair_file_identities() {
                tracing::warn!(error = %error, "the file identities were not repaired; the next start tries again");
            }
            // Last: the other steps are short, and this one can take a while.
            if let Err(error) = scheduler.remove_data_vectors() {
                tracing::warn!(error = %error, "vectors of data files are left; the next start goes on");
            }
        });
    if let Ok(mut backfills) = state.backfills.lock() {
        *backfills = started.ok();
    }
}

/// The store of the index in `data_dir`, as the open and the rebuild of a
/// damaged index configure it.
pub(crate) fn store_config(data_dir: &Path) -> StoreConfig {
    StoreConfig {
        one_reading: one_reading(),
        ..StoreConfig::new(data_dir)
    }
}

/// The least that one reading of a supported format gives (SPEC-0006-R71).
fn one_reading() -> seeky_store::OneReading {
    seeky_core::SUPPORTED_EXTENSIONS
        .iter()
        .map(|entry| seeky_core::ExtractLimits::for_format(entry.format))
        .fold(seeky_store::OneReading::default(), |least, limits| {
            seeky_store::OneReading {
                max_chars: least.max_chars.min(u64::from(limits.max_chars)),
                max_pages: least.max_pages.min(limits.max_pages_per_pass),
            }
        })
}

/// Put the saved exclusions in force after a folder was added or removed.
fn reload_exclusions(state: &Inner) -> Result<()> {
    let saved = state.scheduler.live_exclusions().reload(&state.store)?;
    show_unreadable_exclusions(state, &saved);
    Ok(())
}

/// Health names every list of exclusions that cannot be read, until a readable
/// one is saved (SPEC-0007-R70).
fn show_unreadable_exclusions(state: &Inner, saved: &SavedExclusions) {
    let kind = seeky_core::HealthIssueKind::ExclusionsUnreadable;
    let unreadable = |list: &seeky_store::SavedList| *list == seeky_store::SavedList::Unreadable;
    let mut broken: Vec<Option<&Root>> = Vec::new();
    if unreadable(&saved.patterns) {
        broken.push(None);
    }
    broken.extend(
        saved
            .roots
            .iter()
            .filter(|saved| unreadable(&saved.subfolders))
            .map(|saved| Some(&saved.root)),
    );
    let shown = state
        .health
        .lock()
        .is_ok_and(|health| health.issues.iter().any(|issue| issue.kind == kind));
    if broken.is_empty() && !shown {
        return;
    }
    if !broken.is_empty() {
        tracing::warn!(lists = broken.len(), "saved exclusions cannot be read");
    }
    update_health(state, |health| {
        crate::health::clear_indexing_kind(&mut health.issues, kind);
        for root in broken {
            crate::health::raise(
                &mut health.issues,
                crate::health::IssueInput {
                    domain: seeky_core::HealthIssueDomain::Indexing,
                    kind,
                    root_id: root.map(|root| root.id.as_str()),
                    root_path: root.map(|root| root.path.as_str()),
                    now_unix_s: seeky_core::now_secs(),
                    retry_at_unix_s: None,
                },
            );
        }
    });
}

/// The page check found damage: indexing ends for this run and health says why
/// (SPEC-0007-R64, ADR-0096 decision 5).
fn stop_for_damage(state: &Inner) {
    state.scheduler.stop_for_damage();
    update_health(state, |health| {
        crate::health::raise(
            &mut health.issues,
            crate::health::IssueInput {
                domain: seeky_core::HealthIssueDomain::Indexing,
                kind: seeky_core::HealthIssueKind::DatabaseDamaged,
                root_id: None,
                root_path: None,
                now_unix_s: seeky_core::now_secs(),
                retry_at_unix_s: None,
            },
        );
    });
}

fn text_model_dir(state: &Inner) -> Result<PathBuf> {
    state
        .model_dir
        .clone()
        .or_else(|| provisioning(state).and_then(|link| link.model_dir()))
        .ok_or(EngineError::AssetUnavailable(ASSET_MODEL))
}

/// The providers of the query session of the text model, and of its indexing
/// session when they differ.
type TextPolicies = (ProviderPolicy, Option<ProviderPolicy>);

/// The providers that the two sessions get: without its own policy, the indexing
/// takes the one of the searches.
fn session_providers((query, indexing): TextPolicies) -> (ProviderPolicy, ProviderPolicy) {
    (query, indexing.unwrap_or(query))
}

/// One load of the text model: the installed pack, and the providers that the
/// mode and the settings in force choose for it.
struct TextSelection {
    registry: Arc<ModelRegistry>,
    manifest: seeky_infer::ValidatedManifest,
    key: SelectionKey,
    backend: Backend,
    decision: SessionDecision,
    policies: TextPolicies,
}

fn select_text_model(state: &Inner) -> Result<TextSelection> {
    let model_dir = text_model_dir(state)?;
    let registry = provider_registry(state)?;
    let manifest = registry.inspect_manifest(&model_dir, false)?;
    let backend = backend_from_state(state)?;
    let settings = state
        .provider_settings
        .read()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    let key = selection_key(manifest.manifest(), SelectionComponent::TextEmbedder);
    let decision = session_decision_for(
        state,
        &registry,
        &settings,
        backend,
        &key.revision,
        &key.variant_id,
        ComponentWorkloads::QueryAndIndexing,
    );
    // Both workloads are selected even while paused, so the diagnostics show the
    // measured winner; the indexing session exists only while the indexer runs
    // (SPEC-0012-R58).
    let paused = state.control.mode().mode == seeky_core::GovernorMode::Paused;
    let policies = decision.session_policies(paused);
    Ok(TextSelection {
        registry,
        manifest,
        key,
        backend,
        decision,
        policies,
    })
}

/// Load what `selection` chose and put it in the slot, also in place of a model
/// that searches use meanwhile. `None` when the choice changed while it loaded:
/// nothing was published, and the caller selects again. The caller holds
/// `engine_load`.
fn load_into_slot(
    state: &Inner,
    selection: &TextSelection,
    load_gen: u64,
) -> Result<Option<seeky_core::ActiveModelDescriptor>> {
    // The text embedder serves each workload from its own session (R52), so
    // a split selection is not a refusal here.
    report_provider_refusals(state, &selection.decision.refusals, &selection.key);
    state
        .text_asks_accelerator
        .store(selection.decision.asks_accelerator(), Ordering::SeqCst);
    let (policy, indexing_policy) = selection.policies;
    let mut config = session_config_with_hint(policy, state.control.hint());
    config.indexing_provider_policy = indexing_policy;
    let embedder = selection
        .registry
        .load_text_embedder(&selection.manifest, &config)
        .map_err(|error| {
            let error = EngineError::from(error);
            crate::diagnostics::model_load_failed(&selection.key.revision, &error);
            error
        })?;
    let descriptor = embedder.descriptor().clone();
    let before = {
        let mut slot = state
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?;
        if state.engine_load_gen.load(Ordering::SeqCst) != load_gen {
            // Governor mode or provider policy changed mid-load; do not
            // publish the stale embedder into `state.engine`.
            return Ok(None);
        }
        if let Ok(mut policies) = state.text_policies.lock() {
            *policies = Some(selection.policies);
        }
        state.text_model_use.fresh();
        slot.replace(embedder)
    };
    // Outside the lock: a search does not wait while its sessions close.
    drop(before);
    crate::diagnostics::model_loaded(&descriptor);
    Ok(Some(descriptor))
}

fn ensure_engine(state: &Inner) -> Result<()> {
    {
        let slot = state
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?;
        if slot.is_some() {
            return Ok(());
        }
    }
    let _load_guard = state
        .engine_load
        .lock()
        .map_err(|_| internal!("engine load lock poisoned"))?;
    loop {
        {
            let slot = state
                .engine
                .lock()
                .map_err(|_| internal!("engine lock poisoned"))?;
            if slot.is_some() {
                return Ok(());
            }
        }
        let load_gen = state.engine_load_gen.load(Ordering::SeqCst);
        let selection = select_text_model(state)?;
        match load_into_slot(state, &selection, load_gen) {
            Ok(Some(descriptor)) => {
                return take_up_text_model(state, &descriptor, selection.backend);
            }
            // Retry with the new mode or policy.
            Ok(None) => {}
            Err(error) => {
                // Parity-on-load rejected the installed assets (SPEC-0005-R17):
                // the semantic capability becomes `Failed` and keeps lexical search
                // (SPEC-0013-R17, R21).
                report_semantic_parity(state, selection.backend, false);
                return Err(error);
            }
        }
    }
}

/// The mode or the switch for the card changed since the text model was loaded.
/// When that moves one of its sessions to another provider, load the model again
/// beside the old one, which serves searches until the new one is ready
/// (SPEC-0012-R56). A load that fails leaves the old one.
fn replace_moved_text_model(state: &Inner) -> Result<()> {
    let _load_guard = state
        .engine_load
        .lock()
        .map_err(|_| internal!("engine load lock poisoned"))?;
    loop {
        // A search that finds the slot empty waits for this load (SPEC-0007-R77).
        let emptied = state.engine.lock().is_ok_and(|slot| slot.is_none());
        let _normal = emptied.then(|| state.control.at_normal_speed());
        let load_gen = state.engine_load_gen.load(Ordering::SeqCst);
        let selection = select_text_model(state)?;
        let loaded = state
            .text_policies
            .lock()
            .map(|policies| *policies)
            .unwrap_or_default();
        // The same providers: the hint of the mode is all that the model needs.
        let wanted = session_providers(selection.policies);
        if loaded.is_none_or(|loaded| session_providers(loaded) == wanted) {
            return Ok(());
        }
        if let Some(descriptor) = load_into_slot(state, &selection, load_gen)? {
            return take_up_text_model(state, &descriptor, selection.backend);
        }
    }
}

/// What follows a load of the text model, once its embedder is in the slot.
fn take_up_text_model(
    state: &Inner,
    descriptor: &seeky_core::ActiveModelDescriptor,
    backend: Backend,
) -> Result<()> {
    // An engine for a measurement queues no job and starts no generation: it
    // searches the generation that the copy has, and has no lanes to wake.
    let fills = state.background == Background::Run;
    // The embedder is in its slot, so the end of a pending page check sees it
    // there and does this instead (SPEC-0007-R64).
    if fills && state.scheduler.pages_sound() {
        prepare_text_generation(state, descriptor)?;
    }
    // Only now can a dense query be answered, so only now does the capability
    // flip to `Ready` (one event; SPEC-0013-R18).
    report_semantic_parity(state, backend, true);
    if fills {
        // Files whose semantic job failed only because no model was loaded get
        // a fresh run now that one is. A failed re-arm leaves them failed; it
        // never fails the load.
        let _ = state.scheduler.reenqueue_model_failures();
        // Wake the lanes so backfill jobs queued by `resume_build` start right
        // away even when there were no prior model-failure rows to re-arm.
        state.scheduler.wake();
    }
    Ok(())
}

/// Register the provisioned reranker pack path without eagerly loading weights
/// into RAM (ADR-0071, SPEC-0010-R48).
///
/// The model is loaded lazily on the first search off the Instant/Refined
/// critical path, keeping startup and bulk indexing free of ~300–450 MB of
/// unused cross-encoder weights and tokenizer state while `ComponentStatus::Ready`
/// remains truthful.
fn register_reranker_pack(state: &Inner) {
    let dir = state.rerank_dir.read().ok().and_then(|slot| slot.clone());
    let pack = crate::rerank::RerankPackConfig { dir: dir.clone() };
    let enabled = state
        .ranking_config
        .read()
        .map(|config| config.rerank.enabled)
        .unwrap_or(false);
    if let Ok(mut cache) = state.reranker_cache.lock() {
        cache.configure(pack);
    }
    if (!enabled || dir.is_none())
        && let Ok(mut slot) = state.reranker.write()
    {
        *slot = None;
    }
}

/// Rolling per-pair cross-encoder cost, in milliseconds (S3.4; SPEC-0010 5.5).
///
/// The adaptive budget reduces whole micro-batches from a *predicted* cost, and
/// before S3.4 the engine always passed `per_pair_ms: None`, so no prediction
/// existed and only the elapsed-time check protected S6. The estimate is an
/// alpha-weighted moving average of what the reranker actually charged per pair,
/// sampled once per pass that ran inference, so batching follows measured cost
/// instead of the configured micro-batch alone.
///
/// A pass the budget skips before inference measures nothing, so on its own
/// the estimate could only rise: one slow pass (a cold model, a contended or
/// small CPU) would keep every later pass skipped for the life of the process.
/// [`Self::for_pass`] therefore drops the prediction for one pass after
/// [`RERANK_COST_PROBE_AFTER`] passes without a sample; that probe pass is
/// bounded by the stage's elapsed-time checks like any pass without an
/// estimate, and its measured cost corrects the estimate.
#[derive(Debug, Default)]
struct RerankCostEstimate {
    /// The rolling estimate; `None` until a pass measured one.
    per_pair_ms: Mutex<Option<f64>>,
    /// Passes handed the estimate since the last sample.
    unsampled_passes: AtomicU32,
}

/// Passes that may predict with an unrefreshed estimate before one pass
/// probes without a prediction (SPEC-0010-R67).
const RERANK_COST_PROBE_AFTER: u32 = 8;

impl RerankCostEstimate {
    /// Weight of the newest sample in the rolling average.
    const ALPHA: f64 = 0.3;

    /// The current estimate, or `None` before the first measurement.
    fn get(&self) -> Option<f64> {
        self.per_pair_ms
            .lock()
            .ok()
            .and_then(|slot| *slot)
            .filter(|estimate| estimate.is_finite() && *estimate >= 0.0)
    }

    /// The estimate one pass predicts with.
    ///
    /// `None` before the first sample, and for one probe pass after
    /// [`RERANK_COST_PROBE_AFTER`] passes without a new sample, so a budget
    /// skip cannot freeze a stale estimate.
    fn for_pass(&self) -> Option<f64> {
        let estimate = self.get()?;
        let passes = self.unsampled_passes.fetch_add(1, Ordering::Relaxed) + 1;
        if passes > RERANK_COST_PROBE_AFTER {
            self.unsampled_passes.store(0, Ordering::Relaxed);
            return None;
        }
        Some(estimate)
    }

    /// Fold one measured per-pair cost into the rolling estimate.
    ///
    /// A non-finite or negative measurement is not a cost and never poisons the
    /// estimate; a zero measurement is a real one (a fast model on a fast host).
    fn record(&self, per_pair_ms: f64) {
        if !per_pair_ms.is_finite() || per_pair_ms < 0.0 {
            return;
        }
        self.unsampled_passes.store(0, Ordering::Relaxed);
        if let Ok(mut slot) = self.per_pair_ms.lock() {
            *slot = Some(match *slot {
                None => per_pair_ms,
                Some(previous) => Self::ALPHA * per_pair_ms + (1.0 - Self::ALPHA) * previous,
            });
        }
    }

    /// Forget the estimate: a different model charges a different cost.
    fn reset(&self) {
        self.unsampled_passes.store(0, Ordering::Relaxed);
        if let Ok(mut slot) = self.per_pair_ms.lock() {
            *slot = None;
        }
    }
}

/// Evict the resident reranker once nothing has needed it for
/// [`RERANKER_IDLE_MS`] (SPEC-0007-R59, ADR-0071).
///
/// The stamp is written by every path that hands the model a pass (enabling
/// reranking, the progressive session, the reranked-only upgrade), so the idle
/// window measures use, not residency. A stamp of `0` means the model was
/// installed and never used, which is idle from the first tick: the next rerank
/// reloads it lazily, and a search already holding its `Arc` is never
/// interrupted. No release happens while a query is being served.
fn release_reranker_if_idle(state: &Inner) -> bool {
    if state.reranker.read().is_ok_and(|slot| slot.is_none()) {
        return false;
    }
    let now_ms = state.clock.read().map_or(0, |clock| clock.now_ms());
    let last_used_ms = state.reranker_last_used_ms.load(Ordering::Relaxed);
    if last_used_ms != 0 && now_ms.saturating_sub(last_used_ms) < RERANKER_IDLE_MS {
        return false;
    }
    release_idle_reranker(state)
}

/// Release a loaded reranker instance under Stage 2 memory pressure or idle
/// eviction while keeping the pack configured for lazy reload on the next
/// search (ADR-0071, SPEC-0007-R50).
fn release_idle_reranker(state: &Inner) -> bool {
    // The retained `Refined` handoff is only useful with a resident model, and
    // memory relief may not keep a second copy of the pool alive
    // (SPEC-0002-R28).
    clear_refined_handoff(state);
    let released = if let Ok(mut slot) = state.reranker.write() {
        slot.take().is_some()
    } else {
        false
    };
    if released {
        if let Ok(mut cache) = state.reranker_cache.lock() {
            cache.invalidate();
        }
        // A reloaded model charges a different cost per pair (S3.4).
        state.rerank_cost.reset();
    }
    released
}

/// Trigger a non-blocking single-flight background warm-up of the provisioned
/// reranker on search when it is not yet resident (ADR-0071, SPEC-0010-R48).
fn spawn_lazy_reranker_warmup(inner: &Arc<Inner>) {
    let has_dir = inner.rerank_dir.read().ok().is_some_and(|d| d.is_some());
    if !has_dir {
        return;
    }
    if inner
        .reranker_loading
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let state = Arc::clone(inner);
    let _ = std::thread::Builder::new()
        .name("seeky-rerank-load".into())
        .spawn(move || {
            install_reranker(&state);
            state.reranker_loading.store(false, Ordering::Release);
        });
}

/// Construct the provisioned reranker once at open (WP-4.8, ADR-0027).
///
/// Every outcome is a typed no-op: no pack, a disabled ranking config, a
/// missing manifest, a non-reranker pack, or a load failure leaves
/// `reranker = None`, so the pass reports `Skipped { NoModel }` (or a typed
/// degrade) and keeps its refined ordering (SPEC-0010-R48). A broken pack never
/// fails the open or a search, and no pack path is logged.
fn install_reranker(state: &Inner) {
    let dir = state.rerank_dir.read().ok().and_then(|slot| slot.clone());
    let Some(dir) = dir else {
        if let Ok(mut slot) = state.reranker.write() {
            *slot = None;
        }
        return;
    };
    install_reranker_pack(state, crate::rerank::RerankPackConfig::new(dir));
}

/// Construct one pack through the process provider registry and install it.
///
/// Runs at open, or from [`Engine::set_reranker_pack_for_test`] when an internal
/// tool names the pack: the bench builds the engine in release, where the
/// development path override is ignored (SPEC-0013-R22).
fn install_reranker_pack(state: &Inner, pack: crate::rerank::RerankPackConfig) {
    let ranking = state
        .ranking_config
        .read()
        .map(|config| config.clone())
        .unwrap_or_default();
    if !ranking.rerank.enabled {
        if let Ok(mut cache) = state.reranker_cache.lock() {
            cache.configure(pack);
        }
        if let Ok(mut slot) = state.reranker.write() {
            *slot = None;
        }
        state.rerank_cost.reset();
        return;
    }
    let Ok(registry) = provider_registry(state) else {
        return;
    };
    let (key, decision) = rerank_session_decision(state, &registry, pack.dir.as_deref());
    if let Some(key) = &key {
        // The reranker serves queries only, so its own refusals are the whole
        // report: no `WorkloadSplit` can arise from one workload (R55).
        report_provider_refusals(state, &decision.refusals, key);
    }
    let loader =
        crate::rerank::RegistryRerankLoader::new(&registry, session_config_for(decision.policy));
    let instance = {
        let Ok(mut cache) = state.reranker_cache.lock() else {
            return;
        };
        cache.configure(pack);
        cache.ensure(ranking.rerank.enabled, &loader).instance()
    };
    let resident = instance.is_some();
    if let Ok(mut slot) = state.reranker.write() {
        *slot = instance;
    }
    if resident {
        stamp_reranker_served(state);
    }
}

/// The provider decision for the pack in `dir`, and the key of its reports.
fn rerank_session_decision(
    state: &Inner,
    registry: &Arc<ModelRegistry>,
    dir: Option<&Path>,
) -> (Option<SelectionKey>, SessionDecision) {
    let settings = state
        .provider_settings
        .read()
        .map(|settings| settings.clone())
        .unwrap_or_default();
    let backend = backend_from_state(state).unwrap_or(Backend::Cpu);
    let key = dir
        .and_then(|dir| registry.inspect_manifest(dir, false).ok())
        .map(|manifest| selection_key(manifest.manifest(), SelectionComponent::FirstComponent));
    let (revision, variant) = key
        .as_ref()
        .map(|key| (key.revision.clone(), key.variant_id.clone()))
        .unwrap_or_default();
    // The reranker serves queries only, so only `Query` is selected (R49).
    let decision = session_decision_for_workload(
        state,
        registry,
        &settings,
        backend,
        &revision,
        &variant,
        ComponentWorkloads::QueryOnly,
    );
    (key, decision)
}

/// The cross-encoder that a search of the present configuration runs with
/// (SPEC-0002-R42); `policy` holds when no provider can be asked.
///
/// A pack that waits for its first search is described from its manifest, as
/// the model that this search loads: whether a model is in memory is not a part
/// of the configuration. A pack that failed to load serves no search.
fn configured_reranker(
    state: &Inner,
    policy: ProviderPolicy,
) -> Option<seeky_core::ActiveModelDescriptor> {
    if !state
        .ranking_config
        .read()
        .is_ok_and(|config| config.rerank.enabled)
    {
        return None;
    }
    if let Some(reranker) = installed_reranker(state) {
        // The live provider, as in the routing (SPEC-0012-R64).
        return Some(seeky_core::ActiveModelDescriptor {
            provider: reranker.active_provider(),
            ..reranker.descriptor().clone()
        });
    }
    let failed = state.reranker_cache.lock().is_ok_and(|cache| {
        matches!(
            cache.status(),
            crate::rerank::RerankStatus::Unavailable { .. }
        )
    });
    if failed {
        return None;
    }
    let dir = installed_rerank_dir(state)?;
    let policy = provider_registry(state).map_or(policy, |registry| {
        rerank_session_decision(state, &registry, Some(&dir))
            .1
            .policy
    });
    seeky_infer::describe_rerank_pack(&dir, policy, &session_config_for(policy))
        .ok()
        .flatten()
}

/// Record that the resident reranker is in use (ADR-0071, SPEC-0007-R50).
///
/// The idle evictor releases a model that has not served within
/// `RERANKER_IDLE_MS`. A model that was just installed has not served yet, so
/// installing it must stamp the clock: without the stamp the first memory
/// sweep reads "never used" and evicts a model that was never allowed to run,
/// and the next search skips the reranked emission while a background warm-up
/// reloads it (S6.4).
fn stamp_reranker_served(state: &Inner) {
    if let Ok(clock) = state.clock.read() {
        state
            .reranker_last_used_ms
            .store(clock.now_ms(), Ordering::Relaxed);
    }
    // The idle lane may sleep past the release of a model that it did not know.
    state.scheduler.wake();
}

/// Start the text channel's semantic generation for this model space.
///
/// This is the lexical-only to first-model transition of SPEC-0006 section
/// 5.3; the full promotion rules are WP-3.7.
fn ensure_semantic_generation(
    store: &Store,
    descriptor: &seeky_core::ActiveModelDescriptor,
    analyzer_policy: AnalyzerPolicy,
) -> Result<()> {
    let Some(space) = descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION) else {
        return Ok(());
    };
    let defaults = BackendDefaults::default();
    // The routed policy applies to the same corpus languages here as at open;
    // `Uniform` renders the as-built recipe unchanged (D-0131).
    let routing = crate::analyzer::select_routing(store, analyzer_policy)?;
    let recipe = GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: seeky_core::ChannelId::text(),
        space: Some(space),
        chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(routing.backend_choice()),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: seeky_core::Modality::Text,
            backend: defaults.vector,
            encoding: "int8".to_string(),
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

/// Record a watcher failure of one root (ADR-0092, SPEC-0007-R63). It never
/// writes `watch_enabled`; the root's runtime state and typed issue carry it.
fn note_watch_failure(state: &Inner, root_id: &str, root_path: &str, class: WatchErrorClass) {
    let Some(kind) = class.issue_kind() else {
        crate::diagnostics::watcher_error_ignored(root_id, class.label());
        return;
    };
    if class.drops_watcher() {
        state.watcher.stop(root_id);
    }
    let now = state.watcher.now();
    let (transition, retry_at) = {
        let mut recovery = state.watcher.recovery();
        let transition = recovery.degrade(root_id, class, now);
        (transition, recovery.retry_at(root_id))
    };
    let changed = transition != Transition::Repeated;
    record_watch_issue(
        state,
        &WatchIssue {
            root_id,
            root_path: Some(root_path),
            kind,
            retry_at,
            class,
        },
        changed,
    );
    if changed {
        // Changes between the failure and now may be lost: catch up once.
        state
            .scheduler
            .start_reconcile(crate::indexing::ReconcileScope::Root(root_id.to_string()));
    }
}

/// One watcher issue to raise or repeat.
struct WatchIssue<'a> {
    root_id: &'a str,
    root_path: Option<&'a str>,
    kind: seeky_core::HealthIssueKind,
    retry_at: Option<Instant>,
    class: WatchErrorClass,
}

/// Raise or repeat a root's watcher issue and log it (SPEC-0017-R17).
fn record_watch_issue(state: &Inner, issue: &WatchIssue<'_>, changed: bool) {
    let now_unix = state.watcher.now_unix_s();
    let retry_unix = issue.retry_at.map(|at| state.watcher.unix_at(at));
    let mut raised = crate::health::Raised::Repeated;
    let mut occurrences = 0;
    update_health(state, |health| {
        raised = crate::health::set_watcher_issue(
            &mut health.issues,
            issue.kind,
            Some(issue.root_id),
            issue.root_path,
            now_unix,
            retry_unix,
        );
        occurrences = crate::health::watcher_occurrences(&health.issues, Some(issue.root_id));
    });
    if changed || raised == crate::health::Raised::New {
        crate::diagnostics::watcher_state_changed(
            issue.root_id,
            issue.class.label(),
            issue.class == WatchErrorClass::Partial,
            occurrences,
        );
    } else {
        crate::diagnostics::watcher_error_repeated(issue.root_id, issue.class.label(), occurrences);
    }
}

/// A root's watcher runs again: forget its degraded state, clear its issue.
fn note_watch_recovered(state: &Inner, root_id: &str) {
    let previous = state.watcher.recovery().recover(root_id);
    update_health(state, |health| {
        crate::health::clear_watcher_issue(&mut health.issues, Some(root_id));
    });
    if let Some(class) = previous {
        crate::diagnostics::watcher_recovered(root_id, class.label());
    }
}

/// A root stops being watched by the user's choice: nothing to recover.
fn forget_watch_state(state: &Inner, root_id: &str) {
    state.watcher.recovery().recover(root_id);
    update_health(state, |health| {
        crate::health::clear_watcher_issue(&mut health.issues, Some(root_id));
    });
}

/// Start (or, for a degraded root, re-install) a root's watcher and record
/// the outcome (ADR-0092 §3). A success reconciles the root (SPEC-0007-R27).
fn try_watch(state: &Inner, root: &Root, restart: bool) -> bool {
    let result = if restart {
        state
            .watcher
            .restart(root, &state.scheduler.exclusions().root(&root.id))
    } else {
        state
            .watcher
            .start(root, &state.scheduler.exclusions().root(&root.id))
    };
    match result {
        Ok(()) => {
            note_watch_recovered(state, &root.id);
            state
                .scheduler
                .start_reconcile(crate::indexing::ReconcileScope::Root(root.id.clone()));
            true
        }
        Err(failure) => {
            let degraded = state.watcher.recovery().is_degraded(&root.id);
            if degraded {
                let now = state.watcher.now();
                let retry_at = {
                    let mut recovery = state.watcher.recovery();
                    recovery.retry_failed(&root.id, failure.class, now);
                    recovery.retry_at(&root.id)
                };
                if let Some(kind) = failure.class.issue_kind() {
                    record_watch_issue(
                        state,
                        &WatchIssue {
                            root_id: &root.id,
                            root_path: Some(&root.path),
                            kind,
                            retry_at,
                            class: failure.class,
                        },
                        false,
                    );
                }
            } else {
                note_watch_failure(state, &root.id, &root.path, failure.class);
            }
            false
        }
    }
}

/// Run the retries and fallback reconciles that are due (ADR-0092 §3, §4).
fn service_watchers(state: &Inner) {
    let now = state.watcher.now();
    let actions = state.watcher.recovery().due(now);
    for action in actions {
        match action {
            RecoveryAction::Retry(root_id) => {
                let root = state
                    .store
                    .read()
                    .ok()
                    .and_then(|snapshot| snapshot.get_root(&root_id).ok().flatten());
                match root {
                    Some(root) if root.watch_enabled => {
                        try_watch(state, &root, false);
                    }
                    _ => forget_watch_state(state, &root_id),
                }
            }
            RecoveryAction::Reconcile(root_id) => {
                if state
                    .watcher
                    .throttle("watcher.fallback_reconcile", &root_id)
                {
                    crate::diagnostics::watcher_fallback_reconcile(&root_id);
                }
                state
                    .scheduler
                    .start_reconcile(crate::indexing::ReconcileScope::Root(root_id));
            }
        }
    }
}

/// Whether any lane has work it can start or is running now. A paused lane
/// keeps its pending jobs but is not indexing.
fn lanes_active(lanes: &[LaneStatus]) -> bool {
    lanes
        .iter()
        .any(|lane| lane.in_flight > 0 || (lane.pending > 0 && lane.paused.is_none()))
}

fn update_health(state: &Inner, update: impl FnOnce(&mut IndexHealth)) {
    // A panic in the watch worker must not freeze the health (ADR-0092 §7).
    let mut health = state.health.lock().unwrap_or_else(PoisonError::into_inner);
    update(&mut health);
    // R14 projection: the health counters come from the scheduler status, never
    // from a second bookkeeping path.
    let lanes = state.control.lanes();
    health.pending = lanes
        .iter()
        .map(|lane| usize::try_from(lane.pending).unwrap_or(usize::MAX))
        .fold(0usize, usize::saturating_add);
    // The v2 scheduler drives every folder scan and reindex; the legacy
    // `indexing` flag only covers `index_path`. Lane activity is the live
    // signal the Folders panel needs.
    health.indexing = state.indexing.load(Ordering::SeqCst) || lanes_active(&lanes);
    if let Ok(snapshot) = state.store.read()
        && let Ok(last_indexed) = snapshot.last_indexed_at()
    {
        health.last_indexed_at = last_indexed.or(health.last_indexed_at);
    }
    health.watched_roots = state.watcher.count();
    health.watching = health.watched_roots > 0;
    let payload = health.clone();
    drop(health);
    state.events.index_health(&payload);
}

/// The hardware-vendor tokens a first-run profile reports (ADR-0073
/// decision 2, SPEC-0013-R46).
///
/// [`seeky_provision::WEBGPU_HARDWARE_VENDOR`] appears only on the platforms
/// 1.0 publishes on x64 and only when the platform probe found at least one GPU
/// the pinned WebGPU provider can run. Every other host reports no vendor, so
/// its plan is exactly the CPU set it plans today; a detected GPU is necessary,
/// never sufficient, to select an accelerator for a workload.
fn webgpu_hardware_vendors(
    os: PlatformOs,
    arch: PlatformArch,
    gpus: &[seeky_core::GpuInfo],
) -> Vec<String> {
    let published = matches!(
        (os, arch),
        (
            PlatformOs::Windows | PlatformOs::Linux,
            PlatformArch::X86_64
        )
    );
    if published && !gpus.is_empty() {
        vec![seeky_provision::WEBGPU_HARDWARE_VENDOR.to_string()]
    } else {
        Vec::new()
    }
}

/// The installed reranker pack, when its manifest is on disk (D-0177).
fn installed_rerank_dir(state: &Inner) -> Option<PathBuf> {
    state
        .rerank_dir
        .read()
        .ok()
        .and_then(|slot| slot.clone())
        .filter(|dir| dir.join("model.json").is_file())
}

/// The installed OCR pack, when its manifest is on disk (SPEC-0009-R14).
fn installed_ocr_dir(state: &Inner) -> Option<PathBuf> {
    named_ocr_dir(state).filter(|dir| dir.join("model.json").is_file())
}

/// The folder that a load of the OCR pack reads.
///
/// A debug build may name the pack with `SEEKY_OCR_DIR` instead of the asset set.
fn named_ocr_dir(state: &Inner) -> Option<PathBuf> {
    let override_dir = state.ocr_dir.read().ok().and_then(|slot| slot.clone());
    let installed = state
        .db_path
        .parent()
        .and_then(|data_dir| InstalledAssets::read(data_dir).ocr_pack_dir());
    override_dir
        .or_else(seeky_infer::dev_ocr_dir_override)
        .or(installed)
}

/// Whether a table holds a current-tuple record for a component role this
/// install serves (ADR-0073 decisions 7 and 9, SPEC-0014-R105).
///
/// Two filters, both required: the record must have been measured in the
/// table's environment — this process's ONNX Runtime build and this device
/// (SPEC-0012-R5) — and it must belong to a role that is installed, because a
/// record for a component this host no longer runs is not a measurement of this
/// host. A table with no environment reads every record, exactly as
/// `MeasurementTable::record` does; the engine always hands it a scoped one.
fn measured_for_current_fingerprint_of(table: &MeasurementTable, workloads: &[Workload]) -> bool {
    if table.records.is_empty() || workloads.is_empty() {
        return false;
    }
    table.records.iter().any(|record| {
        record.schema_version == seeky_core::MEASUREMENT_SCHEMA_VERSION
            && workloads.contains(&record.workload)
            && table
                .environment
                .as_ref()
                .is_none_or(|environment| environment.matches(record))
    })
}

/// Whether the WebGPU pack is there, without which there is nothing to compare.
fn has_webgpu(state: &Inner) -> bool {
    state.webgpu_lib.is_some()
        || provisioning(state)
            .and_then(|link| link.webgpu_library())
            .is_some()
}

/// The parts of the speed test that run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SpeedTest {
    Whole,
    Ocr,
}

/// Persisted provider measurement table path, matching `seeky_infer`'s
/// `AssetCache::from_ort_cache(&cache_dir).measurements_path()`.
fn measurements_path(cache_dir: &Path) -> PathBuf {
    cache_dir
        .parent()
        .map_or_else(|| cache_dir.to_path_buf(), Path::to_path_buf)
        .join("providers")
        .join("measurements.json")
}

/// Read the persisted measurement table from disk; a missing or corrupt file
/// yields an empty table at the current schema version.
fn load_measurements_file(path: &Path) -> MeasurementTable {
    let Ok(bytes) = std::fs::read(path) else {
        return MeasurementTable::empty();
    };
    match serde_json::from_slice::<MeasurementTable>(&bytes) {
        Ok(mut table) if table.schema_version == seeky_core::MEASUREMENT_SCHEMA_VERSION => {
            table
                .records
                .retain(|record| record.schema_version == seeky_core::MEASUREMENT_SCHEMA_VERSION);
            table
        }
        _ => MeasurementTable::empty(),
    }
}

/// Write `table` atomically (temp file + rename) to `path`.
fn save_measurements_file(path: &Path, table: &MeasurementTable) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(table)
        .map_err(|error| internal!("serialize measurement table: {error}"))?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, &bytes)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// Remove records belonging to `environment` (or every record of the current
/// schema when no runtime environment is loaded) from `table` (ADR-0073
/// decision 6).
fn discard_environment_measurements(
    table: &mut MeasurementTable,
    environment: Option<&seeky_core::MeasurementEnvironment>,
) {
    table.records.retain(|record| match environment {
        Some(env) => !env.matches(record),
        None => record.schema_version != seeky_core::MEASUREMENT_SCHEMA_VERSION,
    });
}

/// Split a first-run plan into the CPU set and the WebGPU companion
/// (ADR-0073 decisions 1 and 4, SPEC-0013-R47).
///
/// The second half is `None` when the plan carries no `ep/webgpu/*` asset, which
/// is every CPU-only and unsupported host's plan. The companion's bytes move to
/// its own plan, so the CPU set the download step itemizes is charged only for
/// itself.
fn split_webgpu_companion(plan: &ProvisionPlan) -> (ProvisionPlan, Option<ProvisionPlan>) {
    let is_companion = |asset: &AssetEntry| {
        asset.class == AssetClass::ExecutionProvider
            && asset
                .provider
                .eq_ignore_ascii_case(seeky_provision::WEBGPU_PROVIDER)
    };
    let mut companion = plan.clone();
    companion.to_download.retain(&is_companion);
    companion.already_valid.retain(&is_companion);
    if companion.to_download.is_empty() && companion.already_valid.is_empty() {
        return (plan.clone(), None);
    }
    let companion_bytes = companion
        .to_download
        .iter()
        .flat_map(|asset| asset.files.iter())
        .map(|file| file.bytes)
        .fold(0_u64, u64::saturating_add);
    companion.required_bytes = companion_bytes;
    // The selection's skips belong to the set that reports them, once.
    companion.skipped.clear();

    let mut cpu_set = plan.clone();
    cpu_set.to_download.retain(|asset| !is_companion(asset));
    cpu_set.already_valid.retain(|asset| !is_companion(asset));
    cpu_set.required_bytes = cpu_set.required_bytes.saturating_sub(companion_bytes);
    (cpu_set, Some(companion))
}

fn status_of(state: &Inner) -> Result<EngineStatus> {
    let snapshot = state.store.read()?;
    let roots = snapshot.list_roots()?;
    let counts = snapshot.counts()?;
    // The v2 scheduler commits files without touching `IndexHealth`; read the
    // newest committed file so the panel is current without a restart.
    let last_indexed = snapshot.last_indexed_at()?;
    drop(snapshot);
    let backend = backend_from_state(state)?;
    let engine = state
        .engine
        .lock()
        .map_err(|_| internal!("engine lock poisoned"))?
        .as_ref()
        .map(|engine| engine_info(engine.as_ref()));
    let available = available_backends(state);
    let mut health = state
        .health
        .lock()
        .map_err(|_| internal!("health lock poisoned"))?
        .clone();
    let lanes = state.control.lanes();
    health.pending = lanes
        .iter()
        .map(|lane| usize::try_from(lane.pending).unwrap_or(usize::MAX))
        .fold(0usize, usize::saturating_add);
    health.indexing = state.indexing.load(Ordering::SeqCst) || lanes_active(&lanes);
    health.last_indexed_at = last_indexed;
    health.watched_roots = state.watcher.count();
    health.watching = health.watched_roots > 0;
    let live_model_dir = text_model_dir(state).ok();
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
        model_root: live_model_dir
            .as_ref()
            .map(|path| path.to_string_lossy().to_string()),
        npu_model: String::new(),
        pdfium: pdfium_library(state)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        db_path: state.db_path.to_string_lossy().to_string(),
        model_ready: live_model_dir.is_some(),
        health,
    })
}

/// Record a first-run WebGPU refusal as a typed diagnostics event
/// (ADR-0073 decision 4, SPEC-0013-R47, SPEC-0017).
///
/// The record carries the provisioner's stable failure token and nothing else:
/// no path, no asset file name, and no document content. It is a warning, not
/// an error, because the CPU set stays usable.
fn log_webgpu_refusal(error: &seeky_provision::ProvisionError) {
    tracing::warn!(
        target: "seeky_engine::diagnostics",
        event = "first_run.webgpu_refused",
        reason = error.kind().as_str(),
        "the WebGPU companion could not be installed; the CPU set stays active"
    );
}

impl Engine {
    #[allow(clippy::needless_pass_by_value)] // SPEC-0002 section 4.2 takes the config by value
    pub fn open(config: EngineConfig, events: Arc<dyn EngineEvents>) -> Result<Engine> {
        Self::open_resolved_with(config.resolve()?, events, false, StandIns::default())
    }

    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // matches the production constructor
    pub fn open_lexical_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
    ) -> Result<Engine> {
        Self::open_with_stand_ins_for_test(config, events, StandIns::default())
    }

    /// Open an engine without a model: no text model, no ONNX Runtime, no
    /// `WebGPU`. It reads PDF files as `open` does, with the reader that
    /// `config` resolves.
    ///
    /// `seeky-bench` uses it for a run without a model, because a measurement
    /// has to read what the application reads.
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_without_model(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
    ) -> Result<Engine> {
        let resolved = resolve_without_model(&config)?;
        Self::open_resolved_with(resolved, events, true, StandIns::default())
    }

    /// Open without a model and without a PDF reader, so that a hardware-free
    /// test does not depend on a library of the machine.
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_lexical(config: EngineConfig, events: Arc<dyn EngineEvents>) -> Result<Engine> {
        let mut resolved = resolve_without_model(&config)?;
        resolved.pdfium_dll = None;
        Self::open_resolved_with(resolved, events, true, StandIns::default())
    }

    /// Open a lexical-only engine over an injected extraction service, for
    /// hardware-free tests that count extractions or vary recipe versions
    /// (SPEC-0007-R62). Everything else is the `open_lexical` engine.
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_lexical_with_extraction_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        extraction: Arc<dyn ExtractionService>,
    ) -> Result<Engine> {
        let mut resolved = resolve_without_model(&config)?;
        resolved.pdfium_dll = None;
        let stand_ins = StandIns {
            extraction: Some(extraction),
            ..StandIns::default()
        };
        Self::open_for_test(resolved, events, true, stand_ins)
    }

    /// Open with every stand-in that a hardware-free test brings. Without an embedder
    /// it is the `open_lexical` engine.
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_stand_ins_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        stand_ins: StandIns,
    ) -> Result<Engine> {
        let mut resolved = config.resolve()?;
        let lexical = stand_ins.embedder.is_none() && stand_ins.models.is_none();
        if lexical {
            resolved.model_dir = None;
            resolved.ort_lib = None;
            resolved.webgpu_lib = None;
            resolved.pdfium_dll = None;
        }
        Self::open_for_test(resolved, events, lexical, stand_ins)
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
        let stand_ins = StandIns {
            embedder: Some(embedder),
            ..StandIns::default()
        };
        Self::open_for_test(config.resolve()?, events, false, stand_ins)
    }

    /// Inject the OCR step for hardware-free tests (SPEC-0009-R22).
    ///
    /// The lane carries its own engine slot and page renderer, so the OCR
    /// path is provable with a fake engine and synthetic pages while every
    /// other part of the open — the store, the scheduler, the embedder — is the
    /// production one.
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_ocr_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        embedder: Arc<dyn TextEmbedder>,
        ocr: Arc<crate::indexing::OcrLane>,
    ) -> Result<Engine> {
        let stand_ins = StandIns {
            embedder: Some(embedder),
            ocr: Some(ocr),
            ..StandIns::default()
        };
        Self::open_for_test(config.resolve()?, events, false, stand_ins)
    }

    /// Install the OCR engine a capability transition made available
    /// (SPEC-0009-R14, R27).
    ///
    /// The engine is the capability state: installing it moves the OCR step to
    /// `Ready`, and the files whose OCR was deferred are re-enqueued through the
    /// existing enqueue path with `JobTrigger::OcrBackfill` (SPEC-0007-R46),
    /// behind pending text work, without re-extracting them. Returns the number of files re-enqueued.
    ///
    /// # Errors
    ///
    /// Typed store errors when the re-enqueue cannot be written.
    pub fn install_ocr_engine(&self, engine: Arc<dyn seeky_core::OcrEngine>) -> Result<usize> {
        install_ocr_engine(&self.inner, engine)
    }

    /// Release the OCR engine and let no reload succeed, as when its pack is
    /// gone after a release (SPEC-0009-R26, R27).
    #[doc(hidden)]
    pub fn lose_ocr_engine_for_test(&self) {
        self.inner.ocr.set_engine_factory(Arc::new(|| None));
        self.inner.ocr.release_now();
    }

    /// The OCR settings the step runs with (SPEC-0009 §4.5).
    #[doc(hidden)]
    #[must_use]
    pub fn ocr_config(&self) -> crate::indexing::OcrRunConfig {
        self.inner.ocr.config().clone()
    }

    /// How many actions of the user wait for their turn to install.
    #[doc(hidden)]
    #[must_use]
    pub fn installations_waiting_for_test(&self) -> usize {
        self.inner.installations.users_waiting()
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
        Self::open_for_test(resolved, events, false, StandIns::default())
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
        Self::open_with_provider_paths_for_test(config, events, model_dir, ort_lib, None)
    }

    /// Override manifest, ORT, and WebGPU plugin paths without touching the
    /// process environment (used by `seeky-bench` and the hardware lanes).
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_provider_paths_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        model_dir: Option<PathBuf>,
        ort_lib: Option<PathBuf>,
        webgpu_lib: Option<PathBuf>,
    ) -> Result<Engine> {
        let resolved = resolve_with_provider_paths(&config, model_dir, ort_lib, webgpu_lib)?;
        Self::open_for_test(resolved, events, false, StandIns::default())
    }

    /// The same without a PDF reader, also when `config` resolves one
    /// (`seeky-bench --without-pdf`).
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_with_provider_paths_without_pdf_for_test(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        model_dir: Option<PathBuf>,
        ort_lib: Option<PathBuf>,
        webgpu_lib: Option<PathBuf>,
    ) -> Result<Engine> {
        let mut resolved = resolve_with_provider_paths(&config, model_dir, ort_lib, webgpu_lib)?;
        resolved.pdfium_dll = None;
        Self::open_for_test(resolved, events, false, StandIns::default())
    }

    /// Open the copy of an index to measure it. It takes the paths of
    /// [`Engine::open_with_provider_paths_for_test`], and searches as that
    /// engine does, but starts no background work: no indexing lane, no
    /// watcher, no reconcile, no backfill, no resumed build, and no removal
    /// that an exit stopped. So it reads no file of the indexed folders.
    ///
    /// The open checks the pages of the database itself. It does not defer
    /// that check.
    ///
    /// For a measurement, never a Tauri command.
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_for_measurement(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
        model_dir: Option<PathBuf>,
        ort_lib: Option<PathBuf>,
        webgpu_lib: Option<PathBuf>,
    ) -> Result<Engine> {
        let mut resolved = resolve_with_provider_paths(&config, model_dir, ort_lib, webgpu_lib)?;
        resolved.background = Background::Off;
        Self::open_resolved_with(resolved, events, false, StandIns::default())
    }

    /// [`Engine::open_for_measurement`] without a model, as
    /// [`Engine::open_without_model`] is to [`Engine::open`].
    #[doc(hidden)]
    #[allow(clippy::needless_pass_by_value)] // mirrors `open`
    pub fn open_for_measurement_without_model(
        config: EngineConfig,
        events: Arc<dyn EngineEvents>,
    ) -> Result<Engine> {
        let mut resolved = resolve_without_model(&config)?;
        resolved.background = Background::Off;
        Self::open_resolved_with(resolved, events, true, StandIns::default())
    }

    fn open_for_test(
        config: ResolvedEngineConfig,
        events: Arc<dyn EngineEvents>,
        lexical: bool,
        mut stand_ins: StandIns,
    ) -> Result<Engine> {
        stand_ins.stop_limit.get_or_insert(STOP_LIMIT_OF_A_TEST);
        Self::open_resolved_with(config, events, lexical, stand_ins)
    }

    fn open_resolved_with(
        config: ResolvedEngineConfig,
        events: Arc<dyn EngineEvents>,
        test_lexical: bool,
        stand_ins: StandIns,
    ) -> Result<Engine> {
        let data_dir = config.data_dir.clone();
        // One exit for all steps of the open, so that damage that only the engine
        // meets is reported as the store reports it (SPEC-0006-R82).
        Self::open_steps(config, events, test_lexical, stand_ins).map_err(|error| match error {
            EngineError::Storage(error) => {
                EngineError::Storage(seeky_store::report_open_failure(&data_dir, error))
            }
            other => other,
        })
    }

    fn open_steps(
        mut config: ResolvedEngineConfig,
        events: Arc<dyn EngineEvents>,
        test_lexical: bool,
        stand_ins: StandIns,
    ) -> Result<Engine> {
        let StandIns {
            embedder: injected_embedder,
            models,
            ocr: injected_ocr,
            ocr_packs,
            speed_test,
            extraction: injected_extraction,
            volume,
            stop_limit,
            cpu,
            power,
        } = stand_ins;
        // The memory that other programs leave free decides nothing in a unit test,
        // or in a test with a made-up model.
        let made_up = cfg!(test) || injected_embedder.is_some() || models.is_some();
        let memory: Arc<dyn crate::indexing::MemoryGauge> = if made_up {
            Arc::new(crate::indexing::UnknownMemory)
        } else {
            Arc::new(crate::extraction::ProcessMemory)
        };
        let make_registry = models.map(|(model_dir, make)| {
            config.model_dir = Some(model_dir);
            make
        });
        let mut phases = OpenPhases::start();
        std::fs::create_dir_all(&config.data_dir).ok();
        // R13: the instance lock is taken before the store is opened, so a
        // refused open creates nothing but the lock file.
        std::fs::create_dir_all(&config.data_dir).ok();
        let instance_lock =
            InstanceLock::acquire(&config.data_dir).map_err(|error| map_lock_error(&error))?;
        phases.end("engine.instance_lock");
        let background = config.background;
        let (disk, mut hooks) = volume.unwrap_or_else(|| {
            let disk = VolumeDiskSpace::new(config.data_dir.clone());
            (Arc::new(disk), seeky_store::TestHooks::default())
        });
        hooks.stop_limit = hooks.stop_limit.or(stop_limit);
        // ADR-0096: the checks that read the whole index run after the open.
        let store = Store::open_with(
            StoreConfig {
                defer_checks: background == Background::Run,
                ..store_config(&config.data_dir)
            },
            disk,
            hooks,
        )?;
        let mut opening = OpeningStore {
            store: store.clone(),
            lock: Some(instance_lock),
        };
        let unchecked = store.page_check_pending();
        phases.end("engine.store_open");
        // ADR-0095: a missing or stale high-DF memo is rebuilt on the writer
        // while the window is already usable. This never waits; the search
        // path runs unpruned until the writer publishes the set.
        store.warm_high_df();
        // WP-3.9: the engine owns the corpus-language policy, reads the store's
        // document tags, and asks for the routed analyzer. The default is
        // `Uniform`, whose recipe is unchanged, so this starts no build.
        let analyzer_policy = crate::analyzer::selected_policy()?;
        // What the open may start to change. A measurement reads the index as it
        // is.
        let may_write = background == Background::Run && !unchecked;
        let mut refused = None;
        if may_write {
            refused = refused_for_room(crate::analyzer::apply(&store, analyzer_policy))?;
        }
        phases.end("engine.analyzer_apply");
        // A test-injected embedder and its semantic generation are in place
        // before the lanes start, so no pending job is claimed against an empty
        // slot (which would defer it with `ModelUnavailable`).
        let resume_on_ingest = injected_embedder.is_none() && may_write;
        if let Some(embedder) = &injected_embedder
            && may_write
        {
            ensure_semantic_generation(&store, embedder.descriptor(), analyzer_policy)?;
            crate::generations::resume_build(&store)?;
        }
        let (
            backend,
            provider_settings,
            last_indexed,
            roots,
            start_paused,
            code_indexing,
            image_ocr,
            reranking_enabled,
            ocr_enabled,
            ocr_config,
        ) = {
            let snapshot = store.read()?;
            let backend = snapshot
                .get_setting("backend")?
                .and_then(|value| Backend::parse(&value).ok())
                .unwrap_or(Backend::Auto);
            let provider_settings =
                from_settings(&snapshot, |lookup| ProviderSettings::from_lookup(lookup))?;
            let last_indexed = snapshot.last_indexed_at()?;
            let roots = snapshot.list_roots()?;
            // `index.paused` is a boolean user setting, never a mode string
            // (SPEC-0007-R1, §4.7).
            let start_paused = snapshot
                .get_setting("index.paused")?
                .is_some_and(|value| value == "1" || value == "true");
            // ADR-0024: source code is indexed only when the user opts in.
            let code_indexing = snapshot
                .get_setting("index.code_indexing")?
                .is_some_and(|value| value == "1" || value == "true");
            // ADR-0078: standalone image OCR is opt-in (off by default).
            let image_ocr = snapshot
                .get_setting("index.image_ocr")?
                .is_some_and(|value| value == "1" || value == "true");
            // WP-4.8 / U5 (D-0177): progressive reranking is opt-in (off by default).
            let reranking_enabled = snapshot
                .get_setting("search.reranking_enabled")?
                .is_some_and(|value| value == "1" || value == "true");
            // ADR-0049 decision 2: OCR is on by default (`ocr.enabled = true`).
            let ocr_enabled = snapshot
                .get_setting("ocr.enabled")?
                .is_none_or(|value| value == "1" || value == "true");
            let ocr_config = from_settings(&snapshot, |lookup| {
                crate::indexing::OcrRunConfig::from_lookup(lookup)
            })?;
            (
                backend,
                provider_settings,
                last_indexed,
                roots,
                start_paused,
                code_indexing,
                image_ocr,
                reranking_enabled,
                ocr_enabled,
                ocr_config,
            )
        };
        phases.end("engine.read_settings");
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
        // In force before a lane, a walk, or a watcher starts.
        let saved_exclusions = control_channel.exclusions.reload(&store)?;
        let store_checks_control = control_channel.clone();
        // One clock for the whole open: the indexing stages read it, and so does
        // the query analyzer's `now` (WP-4.2; SPEC-0010-R18). A test replaces it
        // with a `FakeClock`, which both paths then honor.
        let clock: Arc<dyn Clock> = Arc::new(crate::indexing::SystemClock);
        // The benchmark chunking profile is read once, before any file work, so
        // a mistyped profile fails the open instead of the index (WP-2.10).
        let chunk_plan = crate::chunker::selected_plan()?;
        // The structured extraction path is the engine's default for every
        // profile: `SEEKY_CHUNK_PROFILE` selects the chunking plan for a
        // benchmark, never the extractor (SPEC-0008-R2, R6, R8). The hardened
        // seam adds the deadline, the memory cap, and panic isolation around it
        // (SPEC-0008-R10).
        // The OCR step rasterizes through the same PDFium library (R16), so the
        // path is read before the executor takes it.
        let config_pdfium = config.pdfium_dll.clone();
        let extraction: Arc<dyn ExtractionService> = injected_extraction.unwrap_or_else(|| {
            Arc::new(match config.pdfium_dll.clone() {
                Some(pdfium) => seeky_extract::InProcessExtraction::with_pdfium(pdfium),
                None => seeky_extract::InProcessExtraction::new(),
            })
        });
        let cpu = cpu.unwrap_or_else(|| {
            let topology = seeky_infer::cpu_topology().clone();
            // A test with a made-up model places none of its threads.
            if made_up {
                HostCpu::without_placing(topology)
            } else {
                HostCpu {
                    topology,
                    placer: Arc::new(seeky_infer::SystemPlacer),
                }
            }
        });
        let governor = Governor::with_cpu(
            GovernorCeilings::default(),
            power.unwrap_or_else(|| Arc::new(crate::indexing::SystemPower)),
            events_bus.clone(),
            control_channel.clone(),
            clock.clone(),
            start_paused,
            cpu,
        );
        // The engine state is bound below, once it exists.
        let engine_state: Arc<std::sync::OnceLock<std::sync::Weak<Inner>>> =
            Arc::new(std::sync::OnceLock::new());
        let embedder_source: EmbedderSource = {
            let engine_state = engine_state.clone();
            Arc::new(move || {
                let state = engine_state.get()?.upgrade()?;
                indexing_model(&state, ensure_engine)
            })
        };
        let metrics = Arc::new(crate::indexing::IndexMetrics::default());
        let loaded_embedder: EmbedderSource = {
            let slot = engine_slot.clone();
            Arc::new(move || slot.lock().ok().and_then(|slot| slot.clone()))
        };
        let scheduler_config = SchedulerConfig::default();
        let code_indexing = Arc::new(AtomicBool::new(code_indexing));
        let reconcile = crate::indexing::ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events_bus.clone(),
            clock.clone(),
            scheduler_config.reconcile,
            Arc::clone(&code_indexing),
        );
        // The OCR step (SPEC-0009-R22, D-0171): the semantic lane's own work,
        // configured from `ocr.*` and `extract.ocr.*`, gated on the capability
        // state so an absent pack records `ImageOnly` and calls no engine (R14).
        let ocr = injected_ocr.unwrap_or_else(|| {
            Arc::new(crate::indexing::OcrLane::production(
                ocr_config,
                Arc::new(crate::indexing::DocumentRasterizers::new(
                    config_pdfium.clone(),
                )),
                Arc::new(crate::indexing::SystemClock),
                Arc::new(crate::indexing::CeilingPressure::dynamic(
                    memory.clone(),
                    // The governor's dynamic host-RAM ceiling, the same helper
                    // the indexing lanes size their windows with (ADR-0071,
                    // SPEC-0009-R26): read on every check, so the step stops at
                    // the ceiling in force instead of a value captured before
                    // the first memory observation.
                    {
                        let governor = governor.clone();
                        Arc::new(move || governor.effective_memory_ceiling_bytes())
                    },
                )),
                Arc::new({
                    let governor = governor.clone();
                    move || governor.status().mode
                }),
                crate::indexing::OcrPassHooks {
                    yield_to_queries: Arc::new({
                        let control = control_channel.clone();
                        move |cancel: &seeky_core::CancelToken| {
                            control.yield_to_queries(crate::indexing::LANE_POLL, &|| {
                                cancel.is_cancelled()
                            });
                        }
                    }),
                    report_activity: Arc::new({
                        let control = control_channel.clone();
                        move |work| control.set_activity(Lane::Semantic, work)
                    }),
                    benchmark_quiesced: Arc::new({
                        let control = control_channel.clone();
                        move || control.benchmark_quiesced()
                    }),
                    governor_changes: Arc::new({
                        let governor = governor.clone();
                        move || governor.changes()
                    }),
                    place_thread: Arc::new({
                        let governor = governor.clone();
                        move || governor.place_this_thread()
                    }),
                    note_core: Arc::new({
                        let governor = governor.clone();
                        move || governor.note_core(Lane::Semantic)
                    }),
                    page_time: Arc::new({
                        let governor = governor.clone();
                        move || crate::indexing::page_time(&governor)
                    }),
                },
            ))
        });
        // SPEC-0007-R62: the reconcile sweeps each root against the build's
        // extraction recipes.
        reconcile.set_recipe_source(extraction.clone());
        let scheduler = Arc::new(Scheduler::new_unstarted(
            store.clone(),
            governor.clone(),
            Arc::new(
                FileLaneExecutor::new(
                    store.clone(),
                    embedder_source,
                    governor.clone(),
                    metrics.clone(),
                    Arc::new(
                        crate::extraction::GuardedExtraction::new(
                            extraction,
                            clock.clone(),
                            memory.clone(),
                        )
                        .placed_by(governor.clone()),
                    ),
                    test_lexical,
                    chunk_plan,
                    control_channel.clone(),
                    Some(ocr.clone()),
                )
                .with_memory_gauge(memory.clone())
                .with_loaded_embedder(loaded_embedder)
                .with_idle_reranker_evictor({
                    let state = Arc::clone(&engine_state);
                    Arc::new(move || {
                        state
                            .get()
                            .and_then(std::sync::Weak::upgrade)
                            .is_some_and(|inner| release_reranker_if_idle(&inner))
                    })
                })
                .with_indexing_memory_releaser({
                    let state = Arc::clone(&engine_state);
                    Arc::new(move || {
                        state
                            .get()
                            .and_then(std::sync::Weak::upgrade)
                            .is_some_and(|inner| release_indexing_memory(&inner))
                    })
                })
                .with_engine_releases_in_ms({
                    let state = Arc::clone(&engine_state);
                    Arc::new(move || {
                        state
                            .get()
                            .and_then(std::sync::Weak::upgrade)
                            .map_or_else(Vec::new, |inner| idle_releases_in_ms(&inner))
                    })
                })
                .with_reranker_releaser({
                    let state = Arc::clone(&engine_state);
                    Arc::new(move || {
                        state
                            .get()
                            .and_then(std::sync::Weak::upgrade)
                            .is_some_and(|inner| release_idle_reranker(&inner))
                    })
                })
                .with_idle_embedder_releaser({
                    let state = Arc::clone(&engine_state);
                    Arc::new(move || {
                        let Some(inner) = state.get().and_then(std::sync::Weak::upgrade) else {
                            return false;
                        };
                        // Only drop when a model directory is available to reload lazily.
                        if text_model_dir(&inner).is_err() {
                            return false;
                        }
                        if let Ok(mut slot) = inner.engine.lock() {
                            slot.take().is_some()
                        } else {
                            false
                        }
                    })
                }),
            ),
            events_bus.clone(),
            control_channel,
            clock.clone(),
            scheduler_config,
            code_indexing,
            metrics.clone(),
            memory,
            reconcile,
        ));
        scheduler.set_image_ocr(image_ocr);
        if unchecked {
            scheduler.hold_for_page_check();
        }
        let control = IndexControl::new(scheduler.clone(), governor, store.clone());
        let startup_webgpu_adapter = store
            .read()?
            .get_setting(KEY_WEBGPU_ADAPTER)?
            .filter(|value| !value.is_empty());
        let class_changes =
            crate::class_change::ClassChanges::new(store.clone(), scheduler.clone());
        let inner = Arc::new(Inner {
            store,
            background,
            class_changes,
            engine: engine_slot,
            engine_load: Mutex::new(()),
            engine_load_gen: AtomicU64::new(0),
            text_policies: Mutex::new(None),
            text_reselect: AtomicBool::new(false),
            text_model_use: Arc::default(),
            benchmark_lock: Mutex::new(()),
            calibration_epoch: AtomicU64::new(0),
            calibration_snapshot: Mutex::new(None),
            webgpu_first_run_error: RwLock::new(None),
            backend: Arc::new(Mutex::new(backend)),
            watcher,
            health,
            index_lock: Arc::new(Mutex::new(())),
            model_dir: config.model_dir,
            ort_lib: config.ort_lib,
            webgpu_lib: config.webgpu_lib,
            cache_dir: config.cache_dir,
            pdfium_dll: config.pdfium_dll,
            db_path: config.db_path,
            events,
            watch_worker: Mutex::new(None),
            store_checks: Mutex::new(None),
            backfills: Mutex::new(None),
            test_lexical,
            scheduler,
            control,
            provisioning: RwLock::new(None),
            indexing: Arc::new(AtomicBool::new(false)),
            provider_settings: RwLock::new(provider_settings),
            startup_webgpu_adapter,
            gpu_picker: Mutex::default(),
            provider_events: Arc::new(ProviderEvents::default()),
            provider_registry: Mutex::new(None),
            make_registry,
            cpu_stand_in: std::sync::OnceLock::new(),
            text_asks_accelerator: AtomicBool::new(false),
            provider_profile: RwLock::new(None),
            ranking_config: RwLock::new({
                let mut ranking = RankingConfig::default();
                ranking.rerank.enabled = reranking_enabled;
                ranking
            }),
            query_cache: Mutex::new(QueryCache::new()),
            query_turn: QueryTurn::default(),
            reranker: RwLock::new(None),
            rerank_dir: RwLock::new(config.rerank_dir.clone()),
            reranker_cache: Mutex::new(crate::rerank::RerankerCache::new(
                crate::rerank::RerankPackConfig {
                    dir: config.rerank_dir,
                },
            )),
            reranker_loading: AtomicBool::new(false),
            reranker_last_used_ms: std::sync::atomic::AtomicI64::new(0),
            rerank_cache: seeky_search::RerankCache::new(1024),
            index_metrics: metrics,
            rerank_cost: RerankCostEstimate::default(),
            rerank_clock: RwLock::new(None),
            refined_handoff: Mutex::new(None),
            session_reads: AtomicUsize::new(0),
            sessions: Arc::new(SessionRegistry::default()),
            analyzer_policy: RwLock::new(analyzer_policy),
            clock: RwLock::new(clock),
            extensions: Mutex::new(None),
            model_load_last_failure: Mutex::new(None),
            ocr,
            ocr_enabled: AtomicBool::new(ocr_enabled),
            ocr_dir: RwLock::new(None),
            ocr_packs,
            speed_test,
            installations: Arc::new(Installations::default()),
            ocr_updates: AtomicUsize::new(0),
            preview: crate::preview::PreviewWorker::new(),
        });
        let _ = engine_state.set(Arc::downgrade(&inner));
        phases.end("engine.build_pipeline");
        let weak = Arc::downgrade(&inner);
        inner.scheduler.on_room_again(move || {
            let weak = weak.clone();
            // Off the lane's thread: a model that is loading holds it up.
            let _ = std::thread::Builder::new()
                .name("seeky-room-again".into())
                .spawn(move || {
                    if let Some(state) = weak.upgrade() {
                        resume_after_full_disk(&state);
                    }
                });
        });
        // The scheduler listens since it was made, so no upgrade is missed; the
        // search for files that need OCR finds nothing before it (SPEC-0006-R80).
        let weak = Arc::downgrade(&inner);
        inner.scheduler.on_page_versions_ready(move || {
            if let Some(state) = weak.upgrade()
                && state.ocr.reading_identity().is_some()
                && let Err(error) = reenqueue_ocr_candidates(&state)
            {
                tracing::warn!(error = %error, "OCR candidates were not queued after the upgrade");
            }
        });
        if let Some(refused) = &refused {
            inner.scheduler.wait_for_room(refused);
        }
        let engine = Engine {
            inner,
            lock: Arc::new(Mutex::new(opening.lock.take())),
        };
        // SPEC-0012-R55: a change of mode can move a session of the indexing to
        // another provider, whoever made the change.
        {
            let weak = Arc::downgrade(&engine.inner);
            engine.inner.control.set_mode_change_hook(Arc::new(move || {
                if let Some(state) = weak.upgrade() {
                    follow_mode_change(&state);
                }
            }));
        }
        if background == Background::Run
            && let Err(error) = engine.start_background_work(
                watch_rx,
                roots,
                &saved_exclusions,
                store_checks_control,
                resume_on_ingest,
                &mut phases,
            )
        {
            // Lanes, watchers, and workers may run already: they end as at an exit.
            let _ = engine.shutdown();
            return Err(error);
        }
        phases.finish();
        Ok(engine)
    }

    /// Everything that an open engine does by itself: the lanes, the watchers,
    /// the reconcile, the sweeps, the removals and backfills that are left, and
    /// the deferred checks. An engine for a measurement never gets here.
    fn start_background_work(
        &self,
        watch_rx: Receiver<WatchMessage>,
        roots: Vec<Root>,
        saved_exclusions: &SavedExclusions,
        store_checks_control: Control,
        resume_on_ingest: bool,
        phases: &mut OpenPhases,
    ) -> Result<()> {
        // No check has run since the open, so the pages are as it left them.
        let unchecked = self.inner.store.page_check_pending();
        // Start scheduler lanes only after `engine_state` is bound so the
        // semantic lane can never race ahead of initialization and fail with
        // `ModelUnavailable`.
        let startup_store = self.inner.store.clone();
        self.inner.scheduler.start_threads(move || {
            if resume_on_ingest {
                let step = Instant::now();
                match crate::generations::resume_build(&startup_store) {
                    Ok(building) => tracing::info!(
                        target: "seeky::startup",
                        step = "engine.resume_build",
                        building = building.map(|generation| generation.0),
                        elapsed_ms = step.elapsed().as_millis() as u64,
                    ),
                    Err(error) => tracing::warn!(error = %error, "semantic build resume/backfill failed at open"),
                }
            }
        });
        let worker = spawn_watch_worker(self.inner.clone(), watch_rx)?;
        *self
            .inner
            .watch_worker
            .lock()
            .map_err(|_| internal!("watch worker lock poisoned"))? = Some(worker);

        // WP-4.8 / R6 cold start: the provisioned cross-encoder is NOT loaded
        // synchronously inside `Engine::open` — loading an ONNX/WebGPU session
        // here blocked cold start by ~5.6 s. The desktop shell activates it on
        // a background thread via `Engine::activate_installed_reranker()`,
        // matching `activate_installed_ocr()` (ADR-0049); searches before it
        // finishes keep the refined ordering (SPEC-0010-R48).

        phases.end("engine.start_threads");
        let mut has_roots = false;
        for root in roots {
            has_roots = true;
            // ADR-0092 §3: a failure leaves the preference alone; the root
            // retries on its backoff and is reconciled meanwhile.
            if root.watch_enabled
                && let Err(failure) = self
                    .inner
                    .watcher
                    .start(&root, &self.inner.scheduler.exclusions().root(&root.id))
            {
                note_watch_failure(&self.inner, &root.id, &root.path, failure.class);
            }
        }
        phases.end("engine.start_watchers");
        update_health(&self.inner, |_| {});
        show_unreadable_exclusions(&self.inner, saved_exclusions);
        phases.end("engine.first_health");
        // SPEC-0007-R27: reconcile the filesystem against the committed
        // signatures on every open; the walk runs off the caller's thread so
        // `Engine::open` stays cheap. A paused governor defers it to resume, and
        // unchecked pages defer it to the end of their check.
        if has_roots {
            self.inner
                .scheduler
                .start_reconcile(crate::indexing::ReconcileScope::All);
        }
        self.inner.class_changes.resume_exclusions()?;
        if !unchecked {
            finish_root_removals(&self.inner);
            start_backfills(&self.inner);
        }
        let store_checks = {
            let sound = Arc::downgrade(&self.inner);
            let damaged = sound.clone();
            crate::store_checks::spawn(
                self.inner.store.clone(),
                store_checks_control,
                move || {
                    if unchecked && let Some(state) = sound.upgrade() {
                        resume_after_page_check(&state);
                    }
                },
                move || {
                    if let Some(state) = damaged.upgrade() {
                        stop_for_damage(&state);
                    }
                },
            )?
        };
        if let Ok(mut slot) = self.inner.store_checks.lock() {
            *slot = Some(store_checks);
        }
        phases.end("engine.start_background_work");
        Ok(())
    }

    /// Make the dates of the recognized documents of an existing database once
    /// more from their stored text, without OCR (ADR-0081, SPEC-0006-R56).
    fn run_ocr_doc_context_backfill(store: &Store, stop: impl Fn() -> bool) {
        let dates = |recognized: &[seeky_store::OcrPassageRecord]| {
            let passages: Vec<_> = recognized
                .iter()
                .map(|passage| crate::indexing::OcrPassage {
                    page: passage.page,
                    text: passage.text.clone(),
                })
                .collect();
            crate::indexing::ocr_doc_context(&passages)
        };
        match store.repair_ocr_doc_context(stop, dates) {
            Ok(0) => {}
            Ok(updated) => tracing::info!(
                target: "seeky::startup",
                step = "ocr_doc_context_backfill",
                updated,
            ),
            Err(error) => tracing::warn!(
                target: "seeky::startup",
                error = %error,
                "the dates of recognized documents are repaired at the next start"
            ),
        }
    }

    pub fn status(&self) -> Result<EngineStatus> {
        status_of(&self.inner)
    }

    /// The corpus-language analyzer policy this engine serves (WP-3.9).
    #[must_use]
    pub fn analyzer_policy(&self) -> AnalyzerPolicy {
        analyzer_policy(&self.inner)
    }

    /// Apply a corpus-language analyzer policy now (WP-3.9, SPEC-0008-R16).
    ///
    /// Reads the language tags the store records, routes them, and asks the
    /// store to serve the selected analyzer. Returns the routing that now
    /// serves. [`AnalyzerPolicy::Uniform`] on an already-neutral generation
    /// starts no build and leaves the recipe byte-identical (D-0131).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    #[doc(hidden)]
    pub fn apply_analyzer_policy(&self, policy: AnalyzerPolicy) -> Result<AnalyzerRouting> {
        let routing = crate::analyzer::apply(&self.inner.store, policy)?;
        if let Ok(mut slot) = self.inner.analyzer_policy.write() {
            *slot = policy;
        }
        Ok(routing)
    }

    /// The indexing control surface (SPEC-0007 §4.5), published verbatim on
    /// `Engine` (SPEC-0002-R49).
    ///
    /// The behavior, scope, events, and errors stay SPEC-0007's; v2 neither
    /// redefines them nor exposes the surface as a search payload.
    #[must_use]
    pub fn index_control(&self) -> IndexControl {
        self.inner.control.clone()
    }

    /// The one-time repairs that a start runs for an index of an older version.
    #[cfg(test)]
    pub(crate) fn repair_older_index_for_test(
        &self,
    ) -> std::result::Result<(), crate::indexing::IndexerError> {
        self.inner.scheduler.repair_file_identities()?;
        self.inner.scheduler.remove_data_vectors()
    }

    /// Submit one change as the watcher would, for tests that need a
    /// deterministic removal or change without waiting for a filesystem event.
    #[doc(hidden)]
    pub fn submit_index_change_for_test(&self, change: FileChangeEvent) {
        self.inner.scheduler.submit(change);
    }

    /// Feed raw watcher events through the watcher's batch path (pairing,
    /// ignore rules, scheduler hand-off) as one debounced batch, for tests
    /// that must not depend on the OS delivering events (SPEC-0007-R52).
    /// Renames use the Windows shape: `From` then `To`, no tracker.
    ///
    /// # Errors
    ///
    /// Store errors from the batch.
    #[doc(hidden)]
    pub fn submit_watch_events_for_test(
        &self,
        root_id: &str,
        events: Vec<TestWatchEvent>,
    ) -> Result<()> {
        self.submit_watch_batch_for_test(
            events
                .into_iter()
                .map(|event| (root_id.to_string(), event))
                .collect(),
        )
    }

    /// [`Engine::submit_watch_events_for_test`] for events of several roots
    /// in one batch, as cross-root moves arrive (SPEC-0007-R52).
    ///
    /// # Errors
    ///
    /// Store errors from the batch.
    #[doc(hidden)]
    pub fn submit_watch_batch_for_test(&self, events: Vec<(String, TestWatchEvent)>) -> Result<()> {
        let messages = events
            .into_iter()
            .map(|(root_id, event)| WatchMessage::Fs {
                root_id,
                event: event.into_notify(),
                _waiting: None,
            })
            .collect();
        process_watch_batch(&self.inner, messages)
    }

    /// Report events as the watcher of `root_id` does: through the queue, to the
    /// worker, without waiting for it.
    #[doc(hidden)]
    pub fn report_watch_events_for_test(&self, root_id: &str, events: Vec<TestWatchEvent>) {
        let report = self.inner.watcher.handler(root_id);
        for event in events {
            report(Ok(event.into_notify()));
        }
    }

    /// Let only this many watcher events wait (SPEC-0007-R20).
    #[doc(hidden)]
    pub fn limit_watch_queue_for_test(&self, events: usize) {
        self.inner.watcher.queue.set_limit(events);
    }

    /// The store's `FileId` for one root-relative path, so a test can tell a
    /// row that moved from one that was deleted and re-created.
    ///
    /// # Errors
    ///
    /// Store errors.
    #[doc(hidden)]
    pub fn file_id_for_test(&self, root_id: &str, rel_path: &str) -> Result<Option<i64>> {
        Ok(self
            .inner
            .store
            .read()?
            .file_id_by_rel_path(root_id, rel_path)?
            .map(|id| id.0))
    }

    /// Every path of a root that has a row or a waiting job.
    ///
    /// # Errors
    ///
    /// Store errors.
    #[doc(hidden)]
    pub fn known_paths_for_test(&self, root_id: &str) -> Result<Vec<String>> {
        Ok(self.inner.store.read()?.known_rel_paths(root_id)?)
    }

    /// Wait until every watched change handed over so far is applied.
    #[doc(hidden)]
    #[must_use]
    pub fn wait_for_changes_for_test(&self, timeout: Duration) -> bool {
        self.inner.scheduler.wait_for_intake(timeout)
    }

    /// Run the embedding-cache orphan sweep to completion now, as an idle
    /// tick would (SPEC-0007-R51), so a test need not wait for the cadence.
    #[doc(hidden)]
    pub fn sweep_embedding_cache_for_test(&self) {
        self.inner.scheduler.sweep_cache_now();
    }

    /// How often each lane woke up from an idle wait, for tests and
    /// `seeky-bench`.
    #[doc(hidden)]
    #[must_use]
    pub fn lane_wakes(&self) -> [crate::indexing::LaneWakes; 3] {
        self.inner.scheduler.lane_wakes()
    }

    /// Run one idle tick now, as a drained semantic lane would (SPEC-0009-R26,
    /// SPEC-0007-R59), so a test proves the idle releases without waiting for
    /// the poll cadence. Returns whether the tick released anything.
    #[doc(hidden)]
    pub fn idle_tick_for_test(&self) -> bool {
        self.inner.scheduler.idle_tick_now()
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
        // A model or space change clears the query-embedding cache
        // (SPEC-0002-R44).
        self.clear_query_cache();
        prepare_text_generation(&self.inner, &descriptor)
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
        link.set_ocr_pack_proof(Arc::new(EngineOcrProof(Arc::downgrade(&self.inner))));
        // SPEC-0013-R49: what an earlier update could not remove goes now.
        let sweeping = Arc::clone(&link);
        let installations = Arc::clone(&self.inner.installations);
        let opened = self.inner.model_dir.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("seeky-pack-sweep".into())
            .spawn(move || {
                if let Some(_turn) = installations.background(&CancelToken::new()) {
                    sweeping.sweep_left_packs(opened.as_deref());
                }
            })
        {
            tracing::warn!(kind = ?error.kind(), "left packs stay for now");
        }
        match self.inner.provisioning.write() {
            Ok(mut slot) => *slot = Some(link),
            Err(_) => tracing::warn!("provisioning link lock poisoned"),
        }
        self.notify_model_assets_changed();
        // SPEC-0013-R50: once after each start.
        ocr_update::start(&self.inner);
        // SPEC-0012-R72: a test that an earlier run of the app left due.
        ocr_measurement::start(&self.inner);
    }

    /// Where the update of a replaced OCR pack stands (SPEC-0014-R157).
    #[must_use]
    pub fn ocr_update(&self) -> OcrUpdate {
        ocr_update::status(&self.inner)
    }

    /// The button that updates a replaced OCR pack now, also one that this
    /// version of the app has refused (SPEC-0014-R157). Returns when the update
    /// has ended, or at once when there is none to make.
    ///
    /// # Errors
    ///
    /// `ModelUnavailable` when no provisioner is attached, and the
    /// provisioner's typed failure token when the update did not happen.
    pub fn update_ocr_pack(&self) -> Result<()> {
        ocr_update::now(&self.inner)
    }

    /// Clear any lazy-load failure cooldown, re-arm semantic jobs that failed
    /// only because no model was available, and wake the lanes.
    fn notify_model_assets_changed(&self) {
        if let Ok(mut last) = self.inner.model_load_last_failure.lock() {
            *last = None;
        }
        let _ = self.inner.scheduler.reenqueue_model_failures();
        self.inner.scheduler.wake();
    }

    /// The current capability value (SPEC-0013-R17, R18; published by
    /// SPEC-0002-R40).
    ///
    /// Without an attached provisioner this reports filename and lexical
    /// `Ready` and everything else `Unavailable`.
    #[must_use]
    pub fn capabilities(&self) -> ProvisionCapabilities {
        capabilities_of(&self.inner)
    }

    /// Typed provisioner refusal token from the most recent first-run WebGPU
    /// companion attempt, or `None` when no refusal occurred or WebGPU
    /// installed cleanly (ADR-0073 decision 4).
    #[must_use]
    pub fn webgpu_first_run_error(&self) -> Option<String> {
        self.inner
            .webgpu_first_run_error
            .read()
            .ok()
            .and_then(|slot| slot.clone())
    }

    /// The provisioner's capability value plus path-free installed coverage
    /// (SPEC-0013-R17-R19). This is the snapshot the engine consumes: its
    /// `capabilities` half equals [`Engine::capabilities`], and its `coverage`
    /// half reports which asset classes are installed without a path or a user
    /// identifier. Per-root semantic coverage stays
    /// [`Engine::semantic_coverage`].
    #[must_use]
    pub fn provision_snapshot(&self) -> ProvisionSnapshot {
        provision_snapshot_of(&self.inner)
    }

    /// Install the shell's provider diagnostics sink (SPEC-0012 §4.3).
    ///
    /// Additive internal surface: it is not a v1 Tauri event and changes no
    /// `EngineEvents` method. The sink receives every `ProviderEvent` the
    /// provider layer emits; a caller that cannot subscribe polls
    /// [`Engine::provider_diagnostics`].
    ///
    /// Each event arrives with its process-monotonic sequence number, in
    /// sequence order (SPEC-0012-R47).
    #[doc(hidden)]
    pub fn set_provider_event_sink(&self, sink: Arc<dyn SequencedProviderEventSink>) {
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

    /// Hardware for local diagnostics, including before runtime provisioning.
    #[doc(hidden)]
    #[must_use]
    pub fn hardware_for_diagnostics(&self) -> HardwareProfile {
        provider_profile(&self.inner).unwrap_or_else(seeky_infer::probe_platform_hardware)
    }

    /// Complete, path-free per-role component routing snapshot (SPEC-0012-R62).
    ///
    /// Always returns all four roles in fixed order (`QueryEmbedding`,
    /// `IndexingEmbedding`, `Reranking`, `Ocr`) with their status (`Active`,
    /// `Ready`, `Disabled`, or `NotInstalled`), model ID and variant when
    /// installed, effective execution provider, and resolved GPU adapter
    /// metadata when targeting a GPU.
    #[doc(hidden)]
    #[must_use]
    pub fn component_routing(&self) -> Vec<seeky_core::ComponentRoutingEntry> {
        let hardware = self.hardware_for_diagnostics();
        let gpus = &hardware.gpus;
        let registry = provider_registry(&self.inner).ok();
        let backend = backend_from_state(&self.inner).unwrap_or(Backend::Auto);
        let settings = self.provider_settings();

        let (query_entry, indexing_entry) =
            self.embedder_routing_entries(registry.as_ref(), &settings, backend, gpus);
        let rerank_entry = self.reranker_routing_entry(registry.as_ref(), &settings, backend, gpus);
        let ocr_entry = self.ocr_routing_entry(registry.as_ref(), &settings, backend, gpus);

        let mut entries = vec![query_entry, indexing_entry, rerank_entry, ocr_entry];
        let selected = registry
            .as_deref()
            .and_then(ModelRegistry::confirmed_webgpu_adapter);
        if self.inner.startup_webgpu_adapter.is_some() {
            for entry in &mut entries {
                entry.gpu_device = if entry.status == seeky_core::ComponentStatus::Active
                    && entry
                        .provider
                        .is_some_and(|provider| provider.kind == ProviderKind::WebGpu)
                {
                    selected.cloned()
                } else {
                    None
                };
            }
        }
        entries
    }

    fn embedder_routing_entries(
        &self,
        registry: Option<&Arc<ModelRegistry>>,
        settings: &ProviderSettings,
        backend: Backend,
        gpus: &[seeky_core::GpuInfo],
    ) -> (
        seeky_core::ComponentRoutingEntry,
        seeky_core::ComponentRoutingEntry,
    ) {
        // The model answers between two batches; a search needs the slot now.
        let loaded = self.inner.engine.lock().ok().and_then(|slot| slot.clone());
        if let Some(embedder) = loaded {
            let desc = embedder.descriptor();
            let q_provider = provider_id_for_kind(embedder.query_provider());
            let i_provider = provider_id_for_kind(embedder.indexing_provider());
            return (
                seeky_core::ComponentRoutingEntry {
                    role: seeky_core::ComponentRole::QueryEmbedding,
                    status: seeky_core::ComponentStatus::Active,
                    model_id: Some(desc.id.clone()),
                    variant_id: Some(desc.variant_id.clone()),
                    provider: Some(q_provider),
                    gpu_device: resolve_gpu_for_provider(q_provider, gpus),
                },
                seeky_core::ComponentRoutingEntry {
                    role: seeky_core::ComponentRole::IndexingEmbedding,
                    status: seeky_core::ComponentStatus::Active,
                    model_id: Some(desc.id.clone()),
                    variant_id: Some(desc.variant_id.clone()),
                    provider: Some(i_provider),
                    gpu_device: resolve_gpu_for_provider(i_provider, gpus),
                },
            );
        }

        let Ok(model_dir) = text_model_dir(&self.inner) else {
            return (
                not_installed_routing(seeky_core::ComponentRole::QueryEmbedding),
                not_installed_routing(seeky_core::ComponentRole::IndexingEmbedding),
            );
        };
        let manifest_key = registry.and_then(|reg| {
            reg.inspect_manifest(&model_dir, false)
                .ok()
                .map(|m| selection_key(m.manifest(), SelectionComponent::TextEmbedder))
        });
        let (model_id, variant_id, q_provider, i_provider) = match (registry, manifest_key) {
            (Some(reg), Some(key)) => {
                let decision = session_decision_for_workload(
                    &self.inner,
                    reg,
                    settings,
                    backend,
                    &key.revision,
                    &key.variant_id,
                    ComponentWorkloads::QueryAndIndexing,
                );
                let q = decision_provider_for(&decision, Workload::Query);
                let i = decision_provider_for(&decision, Workload::Indexing);
                (Some(key.model_id), Some(key.variant_id), Some(q), Some(i))
            }
            _ => (None, None, Some(ProviderId::cpu()), Some(ProviderId::cpu())),
        };

        (
            seeky_core::ComponentRoutingEntry {
                role: seeky_core::ComponentRole::QueryEmbedding,
                status: seeky_core::ComponentStatus::Ready,
                model_id: model_id.clone(),
                variant_id: variant_id.clone(),
                provider: q_provider,
                gpu_device: q_provider.and_then(|p| resolve_gpu_for_provider(p, gpus)),
            },
            seeky_core::ComponentRoutingEntry {
                role: seeky_core::ComponentRole::IndexingEmbedding,
                status: seeky_core::ComponentStatus::Ready,
                model_id,
                variant_id,
                provider: i_provider,
                gpu_device: i_provider.and_then(|p| resolve_gpu_for_provider(p, gpus)),
            },
        )
    }

    fn reranker_routing_entry(
        &self,
        registry: Option<&Arc<ModelRegistry>>,
        settings: &ProviderSettings,
        backend: Backend,
        gpus: &[seeky_core::GpuInfo],
    ) -> seeky_core::ComponentRoutingEntry {
        let Some(dir) = installed_rerank_dir(&self.inner) else {
            return not_installed_routing(seeky_core::ComponentRole::Reranking);
        };
        let manifest_key = registry.and_then(|reg| {
            reg.inspect_manifest(&dir, false)
                .ok()
                .map(|m| selection_key(m.manifest(), SelectionComponent::FirstComponent))
        });
        if !self.reranking_enabled() {
            return seeky_core::ComponentRoutingEntry {
                role: seeky_core::ComponentRole::Reranking,
                status: seeky_core::ComponentStatus::Disabled,
                model_id: manifest_key.as_ref().map(|k| k.model_id.clone()),
                variant_id: manifest_key.as_ref().map(|k| k.variant_id.clone()),
                provider: None,
                gpu_device: None,
            };
        }
        if let Ok(slot) = self.inner.reranker.read()
            && let Some(reranker) = slot.as_ref()
        {
            let desc = reranker.descriptor();
            // The live provider, not the one the model was loaded for: a
            // WebGPU session that fell back to CPU is serving on CPU
            // (SPEC-0012-R64).
            let provider = provider_id_for_kind(reranker.active_provider());
            return seeky_core::ComponentRoutingEntry {
                role: seeky_core::ComponentRole::Reranking,
                status: seeky_core::ComponentStatus::Active,
                model_id: Some(desc.id.clone()),
                variant_id: Some(desc.variant_id.clone()),
                provider: Some(provider),
                gpu_device: resolve_gpu_for_provider(provider, gpus),
            };
        }
        let provider = match (registry, manifest_key.as_ref()) {
            (Some(reg), Some(key)) => {
                let decision = session_decision_for_workload(
                    &self.inner,
                    reg,
                    settings,
                    backend,
                    &key.revision,
                    &key.variant_id,
                    ComponentWorkloads::QueryOnly,
                );
                decision_provider_for(&decision, Workload::Query)
            }
            _ => ProviderId::cpu(),
        };
        seeky_core::ComponentRoutingEntry {
            role: seeky_core::ComponentRole::Reranking,
            status: seeky_core::ComponentStatus::Ready,
            model_id: manifest_key.as_ref().map(|k| k.model_id.clone()),
            variant_id: manifest_key.as_ref().map(|k| k.variant_id.clone()),
            provider: Some(provider),
            gpu_device: resolve_gpu_for_provider(provider, gpus),
        }
    }

    fn ocr_routing_entry(
        &self,
        registry: Option<&Arc<ModelRegistry>>,
        settings: &ProviderSettings,
        backend: Backend,
        gpus: &[seeky_core::GpuInfo],
    ) -> seeky_core::ComponentRoutingEntry {
        let dir = installed_ocr_dir(&self.inner);
        let manifest_key = dir.as_deref().and_then(|dir| {
            registry.and_then(|reg| {
                reg.inspect_manifest(dir, false)
                    .ok()
                    .map(|m| selection_key(m.manifest(), SelectionComponent::FirstComponent))
            })
        });
        if !self.ocr_enabled() {
            let status = if dir.is_some() || self.inner.ocr.active_identity().is_some() {
                seeky_core::ComponentStatus::Disabled
            } else {
                seeky_core::ComponentStatus::NotInstalled
            };
            return seeky_core::ComponentRoutingEntry {
                role: seeky_core::ComponentRole::Ocr,
                status,
                model_id: manifest_key.as_ref().map(|k| k.model_id.clone()),
                variant_id: manifest_key.as_ref().map(|k| k.variant_id.clone()),
                provider: None,
                gpu_device: None,
            };
        }
        if let Some(desc) = self.inner.ocr.active_descriptor() {
            // The live provider, not the descriptor's: an OCR session that fell
            // back to CPU is serving on CPU (SPEC-0012-R64). A release between
            // the two reads leaves the descriptor as the honest answer.
            let provider =
                provider_id_for_kind(self.inner.ocr.active_provider().unwrap_or(desc.provider));
            return seeky_core::ComponentRoutingEntry {
                role: seeky_core::ComponentRole::Ocr,
                status: seeky_core::ComponentStatus::Active,
                model_id: Some(desc.id),
                variant_id: Some(desc.variant_id),
                provider: Some(provider),
                gpu_device: resolve_gpu_for_provider(provider, gpus),
            };
        }
        if dir.is_none() {
            return not_installed_routing(seeky_core::ComponentRole::Ocr);
        }
        let provider = match (registry, manifest_key.as_ref()) {
            (Some(reg), Some(key)) => {
                let decision = session_decision_for_workload(
                    &self.inner,
                    reg,
                    settings,
                    backend,
                    &key.revision,
                    &key.variant_id,
                    ComponentWorkloads::IndexingOnly,
                );
                decision_provider_for(&decision, Workload::Indexing)
            }
            _ => ProviderId::cpu(),
        };
        seeky_core::ComponentRoutingEntry {
            role: seeky_core::ComponentRole::Ocr,
            status: seeky_core::ComponentStatus::Ready,
            model_id: manifest_key.as_ref().map(|k| k.model_id.clone()),
            variant_id: manifest_key.as_ref().map(|k| k.variant_id.clone()),
            provider: Some(provider),
            gpu_device: resolve_gpu_for_provider(provider, gpus),
        }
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

    /// Whether a measurement for this machine's current runtime tuple already
    /// exists for an installed component role (ADR-0073 decisions 7 and 9,
    /// SPEC-0014-R105).
    ///
    /// The first-run tour reads this to leave out the `calibrate` step when a
    /// calibration has already been taken on this device with this ONNX Runtime.
    /// A record measured under another runtime or on another device is not one
    /// (SPEC-0012-R5), and no path, model identifier, or device string is
    /// exposed: the caller sees one boolean.
    #[doc(hidden)]
    #[must_use]
    pub fn measured_for_current_fingerprint(&self) -> bool {
        measured_for_current_fingerprint_of(
            &self.provider_measurements(),
            &self.installed_component_workloads(),
        )
    }

    /// The workloads the components installed or loaded right now serve
    /// (ADR-0073 decision 7).
    ///
    /// A role counts as installed when it is loaded, or when its pack is on disk
    /// and valid: the tour asks before anything has loaded, so a loaded-only
    /// answer would report "nothing installed" on the very host that just
    /// downloaded the default set.
    fn installed_component_workloads(&self) -> Vec<Workload> {
        let mut workloads = Vec::new();
        let embedder = self.inner.engine.lock().is_ok_and(|slot| slot.is_some())
            || text_model_dir(&self.inner).is_ok();
        if embedder {
            workloads.push(Workload::Query);
            workloads.push(Workload::Indexing);
        }
        let reranker = self.inner.reranker.read().is_ok_and(|slot| slot.is_some())
            || installed_rerank_dir(&self.inner).is_some();
        if reranker && !workloads.contains(&Workload::Query) {
            workloads.push(Workload::Query);
        }
        let ocr =
            self.inner.ocr.active_identity().is_some() || installed_ocr_dir(&self.inner).is_some();
        if ocr && !workloads.contains(&Workload::Indexing) {
            workloads.push(Workload::Indexing);
        }
        workloads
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

    pub fn gpu_device_preferences(&self) -> Result<GpuDevicePreferences> {
        let saved = self
            .inner
            .store
            .read()?
            .get_setting(KEY_WEBGPU_ADAPTER)?
            .filter(|value| !value.is_empty());
        let registry = provider_registry(&self.inner).ok();
        let mut adapters = registry
            .as_deref()
            .map(ModelRegistry::webgpu_adapter_choices)
            .unwrap_or_default();
        // Single-GPU installs use Automatic unless an existing choice needs
        // to be displayed or cleared.
        if adapters.len() < 2 && saved.is_none() {
            adapters.clear();
        }
        let mut picker = self
            .inner
            .gpu_picker
            .lock()
            .map_err(|_| internal!("GPU picker lock poisoned"))?;
        picker.choices.clear();
        let mut choices = Vec::with_capacity(adapters.len());
        let mut saved_token = None;
        for adapter in adapters {
            let Some(name) = adapter.gpu().device_name.clone() else {
                continue;
            };
            picker.next_token = picker.next_token.wrapping_add(1);
            let token = picker.next_token.to_string();
            if saved.as_deref() == Some(adapter.private_key()) {
                saved_token = Some(token.clone());
            }
            picker
                .choices
                .push((token.clone(), adapter.private_key().to_string()));
            choices.push(GpuDeviceChoice {
                token,
                name,
                // The Windows inventory and DXGI list share one order. Linux
                // keeps the runtime list independent; the desktop labels the
                // choice by name and does not pretend it is a sysfs slot.
                #[cfg(windows)]
                inventory_index: Some(adapter.gpu().device_index),
                #[cfg(not(windows))]
                inventory_index: None,
            });
        }
        let restart_required = saved != self.inner.startup_webgpu_adapter
            || (saved_token.is_some()
                && registry
                    .as_deref()
                    .is_some_and(|registry| !registry.resolved_webgpu_preference()));
        drop(picker);
        let active_name = registry
            .as_deref()
            .and_then(ModelRegistry::confirmed_webgpu_adapter)
            .and_then(|gpu| {
                self.component_routing()
                    .iter()
                    .any(|entry| entry.gpu_device.as_ref() == Some(gpu))
                    .then(|| gpu.device_name.clone())
                    .flatten()
            });
        Ok(GpuDevicePreferences {
            choices,
            unavailable: saved.is_some() && saved_token.is_none(),
            saved_token,
            restart_required,
            active_name,
        })
    }

    pub fn set_gpu_device_preference(&self, token: Option<&str>) -> Result<()> {
        let mut value = String::new();
        if let Some(token) = token {
            let picker = self
                .inner
                .gpu_picker
                .lock()
                .map_err(|_| internal!("GPU picker lock poisoned"))?;
            value = picker
                .choices
                .iter()
                .find(|(id, _)| id == token)
                .map(|(_, key)| key.clone())
                .ok_or_else(|| EngineError::InvalidInput("gpu_choice".to_string()))?;
            let choices = provider_registry(&self.inner)?.webgpu_adapter_choices();
            if !choices.iter().any(|adapter| adapter.private_key() == value) {
                return Err(EngineError::InvalidInput("gpu_choice".to_string()));
            }
        }
        self.inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                KEY_WEBGPU_ADAPTER.to_string(),
                value,
            )]))?
            .wait()?;
        Ok(())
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
        self.inner.engine_load_gen.fetch_add(1, Ordering::SeqCst);
        let dropped = self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?
            .take()
            .is_some();
        clear_refined_handoff(&self.inner);
        let reranker_loaded = self
            .inner
            .reranker
            .read()
            .map(|slot| slot.is_some())
            .unwrap_or(false);
        if reranker_loaded {
            release_idle_reranker(&self.inner);
        }
        // Validate the text embedder BEFORE reloading OCR when switching to a
        // non-CPU policy: if the host GPU/driver fails WebGPU shader
        // compilation (e.g. Dawn DXC E_FAIL on Intel iGPUs), `ensure_engine`
        // catches it safely, records a process-wide WebGPU runtime refusal, and
        // falls back to CPU so OCR never enters the broken GPU runtime while
        // working NVIDIA/AMD GPUs keep full WebGPU batching (`batch = 16`).
        if !self.inner.test_lexical && policy != ProviderPolicy::Explicit(ProviderKind::Cpu) {
            let _ = ensure_engine(&self.inner);
        }
        self.reload_ocr();
        // SPEC-0012-R65: synchronize the in-memory backend slot so both the
        // returned status and subsequent `status()` / `component_routing()`
        // calls immediately state the backend the new policy puts in force.
        // Nothing is persisted here beyond `providers.policy` itself
        // (SPEC-0012-R12).
        let backend = policy_backend(&self.inner, policy);
        *self
            .inner
            .backend
            .lock()
            .map_err(|_| internal!("backend lock poisoned"))? = backend;
        // A long file asks for the model again.
        if dropped {
            self.inner.control.announce_change();
        }
        self.status()
    }

    /// Run a quick CPU-vs-WebGPU speed check across installed components
    /// (embedder, plus reranker and OCR when installed), persist the measured
    /// tuples into the provider measurement table so `Auto` uses real hardware
    /// data (SPEC-0012-R4, R5), and return a simple path-free summary.
    ///
    /// # Errors
    ///
    /// `AssetUnavailable` if the default embedder, runtime or WebGPU pack is not
    /// installed, or a typed runtime error if CPU inference fails.
    pub fn benchmark_providers(&self) -> Result<seeky_core::ProviderBenchmarkReport> {
        self.speed_test(SpeedTest::Whole)
    }

    /// The speed test, or its OCR part alone, which loads no other model and
    /// leaves the records of the others (SPEC-0012-R72).
    fn speed_test(&self, parts: SpeedTest) -> Result<seeky_core::ProviderBenchmarkReport> {
        let whole = parts == SpeedTest::Whole;
        let _benchmark_single_flight = self
            .inner
            .benchmark_lock
            .lock()
            .map_err(|_| internal!("benchmark lock poisoned"))?;
        let epoch = self.inner.calibration_epoch.load(Ordering::SeqCst);
        let table_path = measurements_path(&self.inner.cache_dir);
        let pre_table = load_measurements_file(&table_path);
        if let Ok(mut snapshot) = self.inner.calibration_snapshot.lock() {
            *snapshot = Some(pre_table.clone());
        }
        let embedder_dir = whole.then(|| text_model_dir(&self.inner)).transpose()?;
        if !has_webgpu(&self.inner) {
            return Err(EngineError::AssetUnavailable(ASSET_WEBGPU));
        }
        let reranker_dir = self
            .inner
            .rerank_dir
            .read()
            .ok()
            .and_then(|slot| slot.clone())
            .filter(|_| whole);
        let ocr_dir = self
            .ocr_enabled()
            .then(|| named_ocr_dir(&self.inner))
            .flatten();
        let registry = provider_registry(&self.inner)?;
        let min_improvement = self.provider_settings().auto_min_improvement;
        let (benchmark_guard, contended) = self
            .inner
            .scheduler
            .begin_benchmark(crate::indexing::BENCHMARK_QUIESCE_WAIT);
        // The test is the user's retry of a provider that failed (SPEC-0012 §5.6).
        if whole {
            release_lost_accelerator(&self.inner);
            registry.retry_refused_providers();
        }
        let measured = match &self.inner.speed_test {
            Some(measure) => measure(
                embedder_dir.as_deref(),
                reranker_dir.as_deref(),
                ocr_dir.as_deref(),
            ),
            None => registry.benchmark_providers(
                embedder_dir.as_deref(),
                reranker_dir.as_deref(),
                ocr_dir.as_deref(),
                min_improvement,
            ),
        };
        crate::diagnostics::benchmark_contended(contended);
        if self.inner.calibration_epoch.load(Ordering::SeqCst) != epoch {
            // The user discarded calibration while the probes were running
            // (ADR-0073 decision 6). Restore the pre-calibration table so no
            // record written mid-run survives on disk, and leave resident
            // sessions on CPU.
            let _ = save_measurements_file(&table_path, &pre_table);
            if let Ok(mut snapshot) = self.inner.calibration_snapshot.lock() {
                *snapshot = None;
            }
            drop(benchmark_guard);
            return Ok(measured?);
        }
        let report = measured?;
        crate::diagnostics::benchmark_report(&report);
        if !whole {
            self.reload_ocr();
            return Ok(report);
        }
        // Rebuild cached sessions while `benchmark_guard` still quiesces the
        // lanes so no indexing job runs against pre-benchmark sessions.
        let reranker_loaded = self
            .inner
            .reranker
            .read()
            .map(|slot| slot.is_some())
            .unwrap_or(false);
        if reranker_loaded {
            release_idle_reranker(&self.inner);
        }
        self.reload_ocr();
        // Publish the runtime choices after the probe sessions have finished
        // (SPEC-0012-R51).
        let mut final_report =
            rebuild_after_measurement(report, &self.inner.engine, || ensure_engine(&self.inner));
        let hardware = self.hardware_for_diagnostics();
        let benchmark_gpus = registry
            .confirmed_webgpu_adapter()
            .map(std::slice::from_ref)
            .unwrap_or(&hardware.gpus);
        attach_benchmark_context(&mut final_report, benchmark_gpus, self.component_routing());
        drop(benchmark_guard);
        Ok(final_report)
    }

    /// Discard provider calibration measurements for this machine's current
    /// runtime tuple and cancel any in-flight calibration so `Auto` reverts to
    /// CPU with no lingering GPU sessions (ADR-0073 decision 6).
    ///
    /// # Errors
    ///
    /// A typed I/O or lock error if persisting the restored measurement table
    /// fails.
    pub fn discard_calibration(&self) -> Result<()> {
        self.inner.calibration_epoch.fetch_add(1, Ordering::SeqCst);
        let table_path = measurements_path(&self.inner.cache_dir);
        let restored = self
            .inner
            .calibration_snapshot
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        match restored {
            Some(snapshot) => {
                save_measurements_file(&table_path, &snapshot)?;
            }
            None => {
                let mut table = load_measurements_file(&table_path);
                let environment = provider_registry(&self.inner)
                    .ok()
                    .and_then(|registry| registry.provider_measurements().environment);
                discard_environment_measurements(&mut table, environment.as_ref());
                save_measurements_file(&table_path, &table)?;
            }
        }
        self.inner.engine_load_gen.fetch_add(1, Ordering::SeqCst);
        let dropped = self
            .inner
            .engine
            .lock()
            .map_err(|_| internal!("engine lock poisoned"))?
            .take()
            .is_some();
        clear_refined_handoff(&self.inner);
        let reranker_loaded = self
            .inner
            .reranker
            .read()
            .map(|slot| slot.is_some())
            .unwrap_or(false);
        if reranker_loaded {
            release_idle_reranker(&self.inner);
        }
        self.reload_ocr();
        // A long file asks for the model again.
        if dropped {
            self.inner.control.announce_change();
        }
        Ok(())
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

    /// Whether indexing in the default mode may use a dedicated GPU on mains
    /// power (SPEC-0012-R9).
    #[must_use]
    pub fn use_gpu_for_background_indexing(&self) -> bool {
        self.provider_settings().use_gpu_for_background_indexing
    }

    /// Persist `providers.use_gpu_for_background_indexing` (SPEC-0012-R9).
    ///
    /// When the value changes and the policy allows an accelerator, the next
    /// indexing job selects the provider of the text model again. Searches keep
    /// the loaded model meanwhile.
    ///
    /// # Errors
    ///
    /// A typed store write failure.
    pub fn set_use_gpu_for_background_indexing(&self, enabled: bool) -> Result<bool> {
        let changed = self.use_gpu_for_background_indexing() != enabled;
        self.write_provider_flag(
            crate::provider::KEY_USE_GPU_FOR_BACKGROUND_INDEXING,
            enabled,
            |settings| settings.use_gpu_for_background_indexing = enabled,
        )?;
        if changed
            && effective_policy(&self.inner, backend_from_state(&self.inner)?)
                != ProviderPolicy::Explicit(ProviderKind::Cpu)
        {
            reselect_text_model(&self.inner);
        }
        if changed {
            // OCR follows the same rule: the next page loads an engine for it,
            // also when one is loading now (SPEC-0012-R55).
            release_ocr_engine(&self.inner);
            // Last, so that a file that is being read now finds both of them.
            self.inner.control.announce_change();
        }
        Ok(enabled)
    }

    /// Whether the user dismissed the WebGPU pack offer (SPEC-0012-R10, SPEC-0014-R69).
    #[must_use]
    pub fn webgpu_offer_dismissed(&self) -> bool {
        self.provider_settings().webgpu_offer_dismissed
    }

    /// Persist dismissal of the WebGPU pack offer so it is not raised again
    /// (SPEC-0014-R69, SPEC-0012-R10).
    ///
    /// Does not download, install, or reindex. The post-1.0 quality-tier
    /// install is not this setting.
    ///
    /// # Errors
    ///
    /// A typed store write failure.
    pub fn dismiss_webgpu_pack_offer(&self) -> Result<()> {
        self.write_provider_flag(
            crate::provider::KEY_WEBGPU_OFFER_DISMISSED,
            true,
            |settings| settings.webgpu_offer_dismissed = true,
        )
    }

    /// Clear the WebGPU offer dismissal so the offer may be raised again
    /// (SPEC-0012-R10).
    ///
    /// # Errors
    ///
    /// A typed store write failure.
    pub fn reset_webgpu_pack_offer(&self) -> Result<()> {
        self.write_provider_flag(
            crate::provider::KEY_WEBGPU_OFFER_DISMISSED,
            false,
            |settings| settings.webgpu_offer_dismissed = false,
        )
    }

    /// Write one boolean `providers.*` key and the in-memory copy.
    fn write_provider_flag(
        &self,
        key: &str,
        enabled: bool,
        apply: impl FnOnce(&mut ProviderSettings),
    ) -> Result<()> {
        self.inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                key.to_owned(),
                flag_setting(enabled).to_owned(),
            )]))?
            .wait()?;
        if let Ok(mut settings) = self.inner.provider_settings.write() {
            apply(&mut settings);
        }
        Ok(())
    }

    /// The source-code indexing setting (SPEC-0008-R6, ADR-0024). Off by default.
    #[must_use]
    pub fn code_indexing(&self) -> bool {
        self.inner.scheduler.code_indexing()
    }

    /// Persist `index.code_indexing` and apply it (SPEC-0008-R6).
    ///
    /// Turning it on enqueues existing source files at background priority
    /// (SPEC-0007 band 4). Turning it off removes their entries and leaves
    /// documents in place. The scheduler reads the new value on the next
    /// change, so a restart is not required.
    ///
    /// # Errors
    ///
    /// A typed store or indexing failure. The setting is persisted before the
    /// enqueue or removal, so a partial walk can be resumed by setting the
    /// value again.
    pub fn set_code_indexing(&self, enabled: bool) -> Result<bool> {
        self.inner.class_changes.set(
            crate::indexing::FileClass::Code,
            "index.code_indexing",
            enabled,
        )?;
        Ok(enabled)
    }

    /// The standalone image OCR setting (SPEC-0008-R33, ADR-0078). Off by default.
    #[must_use]
    pub fn image_ocr(&self) -> bool {
        self.inner.scheduler.image_ocr()
    }

    /// Persist `index.image_ocr` and apply it (SPEC-0008-R33, ADR-0078).
    ///
    /// Turning it on enqueues existing standalone image files at background
    /// priority (SPEC-0007 band 4). Turning it off removes their entries and
    /// leaves documents and source code in place.
    ///
    /// # Errors
    ///
    /// A typed store or indexing failure.
    pub fn set_image_ocr(&self, enabled: bool) -> Result<bool> {
        self.inner.class_changes.set(
            crate::indexing::FileClass::Image,
            "index.image_ocr",
            enabled,
        )?;
        Ok(enabled)
    }

    /// The exclusions of the user (SPEC-0007-R69).
    ///
    /// # Errors
    ///
    /// A typed store failure. A list that cannot be read is not one: it is
    /// marked in the result.
    pub fn exclusions(&self) -> Result<Exclusions> {
        Ok(SavedExclusions::read(&self.inner.store.read()?)?.view())
    }

    /// What `change` would take out of the index, without saving it and without
    /// reading the files (SPEC-0007-R70).
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown folder, `InvalidInput` for a list that cannot
    /// be read and is not replaced, and typed store and I/O failures.
    pub fn preview_exclusions(&self, change: &ExclusionChange) -> Result<ExclusionPreview> {
        let snapshot = self.inner.store.read()?;
        let saved = SavedExclusions::read(&snapshot)?;
        Ok(match saved.changed(change)? {
            Ok(next) => saved.preview(&next, &snapshot)?,
            Err(refused) => ExclusionPreview {
                refused,
                ..ExclusionPreview::default()
            },
        })
    }

    /// Save `change` and put it in force (SPEC-0007-R70). It returns before the
    /// files leave or enter the index. A change with a refused entry saves
    /// nothing.
    ///
    /// # Errors
    ///
    /// As [`Engine::preview_exclusions`].
    pub fn set_exclusions(&self, change: &ExclusionChange) -> Result<ExclusionsSaved> {
        let (saved, refused) = self.inner.class_changes.set_exclusions(change)?;
        show_unreadable_exclusions(&self.inner, &saved);
        Ok(ExclusionsSaved {
            refused,
            exclusions: saved.view(),
        })
    }

    /// Wait until the index work of the class switches settled; false on
    /// timeout. For measurements and tests: nothing in the product waits.
    #[doc(hidden)]
    #[must_use]
    pub fn wait_for_class_changes(&self, timeout: Duration) -> bool {
        self.inner.class_changes.wait(timeout)
    }

    pub(crate) fn store(&self) -> &Store {
        &self.inner.store
    }

    #[cfg(test)]
    pub(crate) fn class_changes(&self) -> &crate::class_change::ClassChanges {
        &self.inner.class_changes
    }

    /// Whether opt-in progressive reranking is enabled (WP-4.8, D-0177). Off by default.
    #[must_use]
    pub fn reranking_enabled(&self) -> bool {
        self.ranking_config().rerank.enabled
    }

    /// Persist `search.reranking_enabled` and apply it to new searches (WP-4.8, D-0177).
    ///
    /// When turned on, refreshes the reranker session if a reranker pack is installed;
    /// when turned off, unloads the reranker session and skips the rerank stage.
    ///
    /// # Errors
    ///
    /// A typed store or lock failure.
    pub fn set_reranking_enabled(&self, enabled: bool) -> Result<bool> {
        self.inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                "search.reranking_enabled".to_owned(),
                flag_setting(enabled).to_owned(),
            )]))?
            .wait()?;
        {
            let mut ranking = self
                .inner
                .ranking_config
                .write()
                .map_err(|_| internal!("ranking config lock poisoned"))?;
            ranking.rerank.enabled = enabled;
        }
        clear_refined_handoff(&self.inner);
        if enabled {
            // Explicit user opt-in loads the installed reranker immediately so
            // an immediate re-search after toggling the switch runs the
            // Reranked stage instead of skipping it during background warm-up.
            install_reranker(&self.inner);
            stamp_reranker_served(&self.inner);
        } else {
            register_reranker_pack(&self.inner);
        }
        Ok(enabled)
    }

    /// Whether OCR is enabled (ADR-0049 decision 2, SPEC-0009 §4.5).
    ///
    /// On by default (`ocr.enabled = true`). Turning it off stops new OCR work
    /// and leaves text-layer and filename search unchanged.
    #[must_use]
    pub fn ocr_enabled(&self) -> bool {
        self.inner.ocr_enabled.load(Ordering::Acquire)
    }

    /// Persist `ocr.enabled` and apply it to the engine (ADR-0049, WP-3.8 slice 4).
    ///
    /// # Errors
    ///
    /// A typed store failure when persisting the setting.
    pub fn set_ocr_enabled(&self, enabled: bool) -> Result<bool> {
        self.inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                "ocr.enabled".to_owned(),
                flag_setting(enabled).to_owned(),
            )]))?
            .wait()?;
        let was_enabled = self.inner.ocr_enabled.swap(enabled, Ordering::AcqRel);
        self.inner.ocr.set_enabled(enabled);
        if enabled {
            // Loading an engine searches for the files that wait for OCR; one
            // that stayed loaded needs the search too (SPEC-0009-R14).
            let loaded = self.inner.ocr.active_identity().is_some();
            self.activate_installed_ocr();
            if loaded {
                if let Err(error) = reenqueue_ocr_candidates(&self.inner) {
                    tracing::warn!(error = %error, "OCR candidates were not queued");
                }
                self.inner.control.wake();
            }
            if !was_enabled {
                ocr_update::start(&self.inner);
                ocr_measurement::start(&self.inner);
            }
        }
        Ok(enabled)
    }

    /// Load the installed text embedder, create/resume the active semantic
    /// generation, backfill any files indexed before the model arrived, and
    /// report semantic parity (SPEC-0013-R17/R18, ADR-0018).
    ///
    /// A missing asset set is a quiet no-op (clean install before first run);
    /// any load failure is logged and leaves lexical search unaffected.
    pub fn activate_installed_embedder(&self) {
        if self.inner.test_lexical {
            return;
        }
        let step = Instant::now();
        match ensure_engine(&self.inner) {
            Ok(()) => {
                tracing::info!(
                    target: "seeky::startup",
                    step = "bg.activate_installed_embedder",
                    elapsed_ms = step.elapsed().as_millis() as u64,
                );
            }
            Err(EngineError::AssetUnavailable(_)) => {}
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "the installed text embedding model could not be loaded"
                );
            }
        }
    }

    /// Load the provisioned cross-encoder reranker pack off the startup path
    /// (WP-4.8, SPEC-0010-R48, R6 cold start).
    ///
    /// Safe to call from a background thread right after [`Engine::open`]: if
    /// reranking is disabled, no pack is installed, or loading fails, it is a
    /// typed no-op and searches keep their refined ordering.
    pub fn activate_installed_reranker(&self) {
        let step = Instant::now();
        register_reranker_pack(&self.inner);
        tracing::info!(
            target: "seeky::startup",
            step = "bg.activate_installed_reranker",
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
    }

    /// Release any loaded reranker session so its weights and tokenizer memory
    /// return to the OS; the next search reloads it lazily (ADR-0071).
    pub fn release_idle_reranker(&self) -> bool {
        release_idle_reranker(&self.inner)
    }

    /// [`Engine::load_installed_ocr`], logging a failure instead of returning
    /// it: OCR stays `ImageOnly` and every other capability is unaffected
    /// (SPEC-0009-R14). For callers off the request path (startup, first run).
    pub fn activate_installed_ocr(&self) {
        if let Err(error) = self.load_installed_ocr() {
            tracing::warn!(error = %error, "the installed OCR pack could not be loaded");
        }
    }

    /// Load the installed CPU OCR pack and install it into the OCR step
    /// (ADR-0049, SPEC-0009-R14, R27).
    ///
    /// The pack directory comes from the installed asset set by asset class
    /// (SPEC-0013-R22); a debug build may name it with `SEEKY_OCR_DIR`. The
    /// engine is built on the process provider registry, so the ONNX Runtime
    /// the semantic path uses is the one OCR uses. Returns `Ok(false)` when OCR
    /// is disabled, no pack is installed, or an engine is already installed;
    /// `Ok(true)` after installing one (which re-enqueues deferred OCR work).
    ///
    /// # Errors
    ///
    /// A typed runtime or manifest failure when an installed pack cannot load.
    pub fn load_installed_ocr(&self) -> Result<bool> {
        self.load_installed_ocr_inner(false)
    }

    /// The choice of the provider changed: load the OCR engine again. One that is
    /// loading now was chosen before, so it goes when its load ends.
    fn reload_ocr(&self) {
        if self.inner.ocr.active_identity().is_some() {
            let _ = self.load_installed_ocr_inner(true);
        } else {
            release_ocr_engine(&self.inner);
        }
    }

    fn load_installed_ocr_inner(&self, reload: bool) -> Result<bool> {
        load_installed_ocr(&self.inner, reload)
    }

    /// The third-party notices document (SPEC-0013-R26, SPEC-0014-R45).
    ///
    /// Forwards [`seeky_provision::Provisioner::notices`] when a provisioner is
    /// attached. Otherwise the embedded manifest supplies the document, with
    /// no installed assets. `dependencies` are the compiled-in licences the
    /// caller has; this build does not invent them. The document has no path.
    ///
    /// # Errors
    ///
    /// A typed notices failure (no manifest, an uncatalogued asset, or an
    /// ADR-0022 refusal). The message names an identifier, never a path.
    pub fn notices(
        &self,
        dependencies: &[seeky_core::DependencyLicense],
    ) -> Result<seeky_core::ThirdPartyNotices> {
        if let Some(link) = provisioning(&self.inner)
            && link.is_attached()
        {
            return link
                .notices(dependencies)
                .map_err(|error| EngineError::InvalidInput(error.to_string()));
        }
        crate::capability::notices_from_embedded(dependencies)
            .map_err(|error| EngineError::InvalidInput(error.to_string()))
    }

    /// Optional packs with download size and SPDX licence (SPEC-0014-R46).
    ///
    /// An attached provisioner is the source. Otherwise the embedded manifest
    /// is. A pack the manifest does not name is absent. Nothing is downloaded
    /// and the OCR capability is not changed (ADR-0049).
    #[must_use]
    pub fn optional_packs(&self) -> Vec<crate::capability::OptionalPack> {
        let profile = provider_profile(&self.inner).or_else(|| self.detect_hardware().ok());
        let packs = if let Some(link) = provisioning(&self.inner)
            && link.is_attached()
        {
            link.optional_packs()
        } else {
            crate::capability::optional_packs_from_embedded()
        };
        let (os, arch) = profile
            .as_ref()
            .map_or_else(Self::current_platform, |profile| (profile.os, profile.arch));
        packs
            .into_iter()
            .filter(|pack| pack.is_for(os, arch))
            .collect()
    }

    /// Install the opt-in WebGPU pack through the attached provisioner
    /// (SPEC-0013-R39–R41, ADR-0053).
    ///
    /// The pack is usable as soon as it is installed: its path is handed to
    /// the running provider registry, and the plugin is registered on the
    /// first WebGPU session (SPEC-0012-R39). Nothing is installed when no
    /// compatible pack exists for this platform.
    pub fn install_webgpu_pack(&self) -> Result<()> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let _turn = self.inner.installations.user();
        if !self
            .optional_packs()
            .iter()
            .any(|pack| pack.kind == "webgpu" && !pack.installed)
        {
            return Err(EngineError::ModelUnavailable(
                "no WebGPU pack is available for this platform".into(),
            ));
        }
        let profile = self.first_run_profile();
        let plan = link
            .plan_pack(&profile, "webgpu")
            .map_err(|error| EngineError::ModelUnavailable(error.to_string()))?;
        let sink = link.operation_sink(ProvisionOperation::Webgpu);
        link.install_pack(&plan, &sink)
            .map_err(|error| EngineError::ModelUnavailable(error.to_string()))?;
        if let Ok(registry) = provider_registry(&self.inner) {
            attach_installed_webgpu(&self.inner, &registry);
        }
        Ok(())
    }

    /// Download, verify, and install the opt-in CPU reranker pack (WP-4.8,
    /// D-0177) and hot-activate it when progressive reranking is enabled.
    pub fn install_reranker_pack(&self) -> Result<()> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let _turn = self.inner.installations.user();
        if !self
            .optional_packs()
            .iter()
            .any(|pack| pack.kind == "rerank" && !pack.installed)
        {
            return Err(EngineError::ModelUnavailable(
                "no reranker pack is available to install".into(),
            ));
        }
        let profile = self.first_run_profile();
        let plan = link
            .plan_reranker_pack(&profile)
            .map_err(|error| EngineError::ModelUnavailable(error.to_string()))?;
        let sink = link.operation_sink(ProvisionOperation::Rerank);
        link.install_pack(&plan, &sink)
            .map_err(|error| EngineError::ModelUnavailable(error.to_string()))?;
        if let Some(dir) = link.rerank_model_dir()
            && let Ok(mut slot) = self.inner.rerank_dir.write()
        {
            *slot = Some(dir);
        }
        register_reranker_pack(&self.inner);
        Ok(())
    }

    /// Remove the installed opt-in reranker pack (WP-4.8, D-0177) and unload
    /// the in-memory reranker session without affecting default search.
    pub fn remove_reranker_pack(&self) -> Result<()> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let _turn = self.inner.installations.user();
        let pack = self
            .optional_packs()
            .into_iter()
            .find(|pack| pack.kind == "rerank" && pack.installed)
            .ok_or_else(|| {
                EngineError::ModelUnavailable("the reranker pack is not installed".to_string())
            })?;
        link.remove_pack(&seeky_core::AssetId(pack.id))
            .map_err(|error| EngineError::ModelUnavailable(error.to_string()))?;
        if let Ok(mut slot) = self.inner.rerank_dir.write() {
            *slot = None;
        }
        self.inner.rerank_cache.clear();
        let _ = self.set_reranking_enabled(false);
        Ok(())
    }

    /// Plan the first-run default set (SPEC-0013 §5.1, R6, R43).
    ///
    /// The plan says what is missing, its size, and its licence, and it gates
    /// nothing: filename and lexical search are already usable (ADR-0018). It
    /// never initializes ONNX Runtime — that is what the plan installs — so it
    /// works on a machine where nothing has ever been provisioned. A replaced
    /// OCR pack alone is no missing download (SPEC-0014-R157).
    ///
    /// # Errors
    ///
    /// `ModelUnavailable` when no provisioner is attached, and the provisioner's
    /// typed reason (a refused licence, too little free space, no manifest) when
    /// it cannot plan.
    pub fn plan_first_run(&self) -> Result<DefaultSetPlan> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let profile = self.first_run_profile();
        let plan = link
            .plan_default_set_to_show(&profile)
            .map_err(|error| EngineError::ProvisionFailed(error.kind().as_str()))?;
        Ok(crate::capability::default_set_plan_of(&plan))
    }

    /// Download, verify, and install the first-run default set (SPEC-0013 §5.1,
    /// R8-R11, R43).
    ///
    /// The plan is recomputed here, so the call fetches only what is still
    /// missing: a partial install resumes, and a complete one downloads nothing.
    /// A failure leaves the previous state usable — the provisioner keeps the
    /// active set until a new one is verified — so lexical search never stops.
    ///
    /// # Errors
    ///
    /// As [`Engine::plan_first_run`], plus the provisioner's typed download,
    /// checksum, or activation failure.
    pub fn apply_first_run(&self) -> Result<ProvisionOutcome> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let _turn = self.inner.installations.user();
        let profile = self.first_run_profile();
        let plan = link
            .plan_default_set(&profile)
            .map_err(|error| EngineError::ProvisionFailed(error.kind().as_str()))?;
        // ADR-0073 decision 4, SPEC-0013-R47: the CPU set is applied first and
        // on its own, so the companion's fetch, verification, or activation can
        // never fail the runtime, the embedder, or OCR.
        let (cpu_set, companion) = split_webgpu_companion(&plan);
        let sink = link.operation_sink(ProvisionOperation::FirstRun);
        let ocr_before = ocr_measurement::PackInUse::now(&self.inner);
        let outcome = link.apply_default_set(&cpu_set, &sink);
        // SPEC-0013-R49, SPEC-0012-R72. Also after an apply that failed late.
        ocr_before.replaced(&self.inner);
        let outcome =
            outcome.map_err(|error| EngineError::ProvisionFailed(error.kind().as_str()))?;
        if let Some(companion) = companion {
            self.apply_webgpu_companion(&link, &companion);
        }
        // Activate the text embedder first so the active semantic generation
        // exists, any files already indexed lexically are backfilled, and
        // semantic capability flips to `Ready` without a restart (ADR-0018).
        self.activate_installed_embedder();
        // ADR-0049: the default set carries the CPU OCR pack; activate it now
        // so deferred OCR work runs without a restart.
        self.activate_installed_ocr();
        self.notify_model_assets_changed();
        Ok(outcome)
    }

    /// Attempt the WebGPU companion of a first-run plan without ever failing
    /// the CPU set (ADR-0073 decision 4, SPEC-0013-R47).
    ///
    /// A download, checksum, or activation failure is a typed refusal in the
    /// diagnostics log and nothing else: no retry loop, no partial activation,
    /// and the next start runs on CPU until the pack is present and valid.
    fn apply_webgpu_companion(&self, link: &Arc<ProvisioningLink>, plan: &ProvisionPlan) {
        let sink = link.operation_sink(ProvisionOperation::Webgpu);
        match link.install_pack(plan, &sink) {
            Ok(_) => {
                if let Ok(mut slot) = self.inner.webgpu_first_run_error.write() {
                    *slot = None;
                }
                // Usable without a restart, exactly as a Settings install is
                // (SPEC-0012-R39).
                if let Ok(registry) = provider_registry(&self.inner) {
                    attach_installed_webgpu(&self.inner, &registry);
                }
            }
            Err(error) => {
                log_webgpu_refusal(&error);
                let token = error.kind().as_str();
                if let Ok(mut slot) = self.inner.webgpu_first_run_error.write() {
                    *slot = Some(token.to_owned());
                }
                let reason = if token == "license_refused" {
                    ProviderRefusal::LicenceRefused
                } else {
                    ProviderRefusal::NotProvisioned
                };
                self.inner
                    .provider_events
                    .emit(ProviderEvent::ProviderRefused {
                        provider: provider_id(Backend::WebGpu),
                        reason,
                        scope: None,
                    });
            }
        }
    }

    /// Verify installed assets and re-download missing or corrupt files
    /// without touching valid assets and without interrupting search
    /// (SPEC-0013-R12, SPEC-0014-R61).
    ///
    /// # Errors
    ///
    /// `ModelUnavailable` when no provisioner is attached, and the provisioner's
    /// typed failure token when the repair cannot run.
    pub fn repair_assets(&self) -> Result<seeky_provision::RepairOutcome> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let _turn = self.inner.installations.user();
        let sink = link.operation_sink(ProvisionOperation::Repair);
        let outcome = link
            .repair(&sink)
            .map_err(|error| EngineError::ProvisionFailed(error.kind().as_str()))?;
        self.activate_installed_embedder();
        self.activate_installed_ocr();
        self.notify_model_assets_changed();
        Ok(outcome)
    }

    /// The profile the first-run and optional-pack planners use
    /// (SPEC-0013 §5.1 step 2, R39–R41; ADR-0073 decision 2).
    ///
    /// The compile-time host platform, the CPU ISA level a probe has already
    /// reported, and the hardware-vendor tokens the plan reads. It never
    /// initializes ONNX Runtime: first-run installs the runtime, and optional
    /// packs (such as WebGPU) must be installable before the runtime is loaded.
    /// When no probe has run yet, the platform probe answers instead: it reads
    /// device enumeration only, so it downloads nothing and loads no runtime.
    fn first_run_profile(&self) -> TargetProfile {
        let (os, arch) = Self::current_platform();
        let probed = provider_profile(&self.inner);
        let isa = probed
            .as_ref()
            .map_or(seeky_core::CpuIsaLevel::Baseline, |profile| profile.cpu.isa);
        let gpus = match probed {
            Some(profile) => profile.gpus,
            None => seeky_infer::probe_platform_hardware().gpus,
        };
        TargetProfile {
            os,
            arch,
            isa,
            hardware_vendors: webgpu_hardware_vendors(os, arch, &gpus),
        }
    }

    /// Remove the installed WebGPU pack through the attached provisioner
    /// (SPEC-0013-R41, ADR-0053). CPU search is untouched and the next start
    /// returns to CPU.
    pub fn remove_webgpu_pack(&self) -> Result<()> {
        let link = provisioning(&self.inner).ok_or_else(|| {
            EngineError::ModelUnavailable("no provisioner is attached".to_string())
        })?;
        let _turn = self.inner.installations.user();
        let pack = self
            .optional_packs()
            .into_iter()
            .find(|pack| pack.kind == "webgpu" && pack.installed)
            .ok_or_else(|| {
                EngineError::ModelUnavailable("the WebGPU pack is not installed".to_string())
            })?;
        link.remove_pack(&seeky_core::AssetId(pack.id))
            .map_err(|error| EngineError::ModelUnavailable(error.to_string()))?;
        Ok(())
    }

    /// The compile-time host platform, used to filter optional packs before a
    /// hardware profile exists (for example in lexical-only mode).
    fn current_platform() -> (PlatformOs, PlatformArch) {
        let os = if cfg!(target_os = "windows") {
            PlatformOs::Windows
        } else if cfg!(target_os = "macos") {
            PlatformOs::MacOs
        } else if cfg!(target_os = "linux") {
            PlatformOs::Linux
        } else {
            PlatformOs::Other
        };
        let arch = if cfg!(target_arch = "x86_64") {
            PlatformArch::X86_64
        } else if cfg!(target_arch = "aarch64") {
            PlatformArch::Aarch64
        } else {
            PlatformArch::Other
        };
        (os, arch)
    }

    /// Feed one event through the engine's forwarding surface (tests only).
    #[doc(hidden)]
    pub fn emit_provider_event_for_test(&self, event: &ProviderEvent) {
        self.inner.provider_events.emit(event.clone());
    }

    /// Why the CPU replaces an accelerator that could serve again after a
    /// restart (SPEC-0012-R70); `None` when none is missed. A plain read: it
    /// starts no runtime and waits for no load, search, or batch.
    #[must_use]
    pub fn cpu_stand_in(&self) -> Option<seeky_core::CpuStandIn> {
        let reason = self.inner.cpu_stand_in.get()?.reason()?;
        // The other two reasons are about the text model alone. `Auto` may have
        // chosen the CPU for it since, and a restart would not change that.
        if reason != seeky_core::CpuStandIn::Failed
            && !self.inner.text_asks_accelerator.load(Ordering::SeqCst)
        {
            return None;
        }
        let backend = backend_from_state(&self.inner).ok()?;
        let policy = effective_policy(&self.inner, backend);
        (policy != ProviderPolicy::Explicit(ProviderKind::Cpu)).then_some(reason)
    }

    /// Semantic coverage per root of the active generation (SPEC-0013-R19).
    ///
    /// Exact counts from the store; `1.0` for a root with nothing to embed,
    /// `0.0` with no generation (a reading, not an error), and `counting` while
    /// the store counts its files (SPEC-0006-R65).
    ///
    /// # Errors
    ///
    /// A typed store read failure.
    #[doc(hidden)]
    pub fn semantic_coverage(&self) -> Result<Vec<RootCoverage>> {
        Ok(self.inner.store.root_coverage()?)
    }

    /// Committed store sequence for atomicity tests. The one-time backfills have
    /// ended by then: they commit some transactions of their own after the open.
    #[doc(hidden)]
    #[must_use]
    pub fn store_commit_seq_for_test(&self) -> seeky_core::ChangeSeq {
        let backfills = self.inner.backfills.lock().ok();
        if let Some(running) = backfills.and_then(|mut slot| slot.take()) {
            let _ = running.join();
        }
        self.inner.store.commit_seq()
    }

    /// Wait until the one-time backfills of an open have written their marks.
    /// They commit from their own thread, so a test that counts commits must
    /// not read the first number before this.
    #[doc(hidden)]
    #[must_use]
    pub fn wait_for_backfills_for_test(&self, timeout: Duration) -> bool {
        let marked = || -> std::result::Result<bool, seeky_store::Error> {
            // A snapshot shows only commits that the sequence already counts.
            let snapshot = self.inner.store.read()?;
            Ok(!snapshot.ocr_doc_context_backfill_needed()?
                && !snapshot.encoding_backfill_needed()?
                && !snapshot.short_document_backfill_needed()?
                && !snapshot.file_identity_repair_needed()?
                && !self.inner.store.data_vectors_left()?)
        };
        let deadline = Instant::now() + timeout;
        while !matches!(marked(), Ok(true)) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::yield_now();
        }
        true
    }

    /// Wait until the watch worker processed every message sent before this
    /// call, and the recovery work due after it (SPEC-0007-R63 tests).
    ///
    /// # Errors
    ///
    /// The worker stopped or did not answer in time.
    #[doc(hidden)]
    pub fn flush_watcher_for_test(&self) -> Result<()> {
        let (ack, done) = mpsc::channel();
        self.inner
            .watcher
            .tx
            .send(WatchMessage::Barrier(ack))
            .map_err(|_| internal!("watch worker stopped"))?;
        done.recv_timeout(Duration::from_secs(30))
            .map_err(|_| internal!("watch worker did not answer"))
    }

    /// Deliver a watcher error for `root_id` as the backend would, then
    /// [`Engine::flush_watcher_for_test`].
    ///
    /// # Errors
    ///
    /// The worker stopped.
    #[doc(hidden)]
    pub fn inject_watch_error_for_test(&self, root_id: &str, error: &TestWatchError) -> Result<()> {
        self.inner.watcher.handler(root_id)(Err(error.to_notify()));
        self.flush_watcher_for_test()
    }

    /// Deliver a lost-events (rescan) notification for `root_id`, then flush.
    ///
    /// # Errors
    ///
    /// The worker stopped.
    #[doc(hidden)]
    pub fn inject_watch_rescan_for_test(&self, root_id: &str) -> Result<()> {
        self.report_watch_events_for_test(root_id, vec![TestWatchEvent::Rescan]);
        self.flush_watcher_for_test()
    }

    /// Make the next watch starts fail with these errors, in order.
    #[doc(hidden)]
    pub fn fail_next_watch_starts_for_test(&self, failures: &[TestWatchError]) {
        if let Ok(mut queue) = self.inner.watcher.test_start_failures.lock() {
            queue.extend(failures.iter().cloned());
        }
    }

    /// Move the recovery clock forward and run what became due.
    ///
    /// # Errors
    ///
    /// The worker stopped.
    #[doc(hidden)]
    pub fn advance_watch_clock_for_test(&self, by: Duration) -> Result<()> {
        self.inner.watcher.clock_offset_ms.fetch_add(
            u64::try_from(by.as_millis()).unwrap_or(u64::MAX),
            Ordering::SeqCst,
        );
        self.flush_watcher_for_test()
    }

    /// Make the watch worker panic after its next batch (ADR-0092 §7).
    #[doc(hidden)]
    pub fn panic_next_watch_batch_for_test(&self) {
        self.inner
            .watcher
            .panic_next_batch
            .store(true, Ordering::SeqCst);
    }

    /// Make the watch worker's next batch fail before it is applied.
    #[doc(hidden)]
    pub fn fail_next_watch_batch_for_test(&self) {
        self.inner
            .watcher
            .fail_next_batch
            .store(true, Ordering::SeqCst);
    }

    /// How often the watch worker restarted.
    #[doc(hidden)]
    #[must_use]
    pub fn watch_worker_restarts_for_test(&self) -> u32 {
        self.inner.watcher.worker_restarts.load(Ordering::SeqCst)
    }

    /// Whether a watcher runs for `root_id` now.
    #[doc(hidden)]
    #[must_use]
    pub fn is_watching_root_for_test(&self, root_id: &str) -> bool {
        self.inner.watcher.is_watching(root_id)
    }

    /// How many reconcile runs finished.
    #[doc(hidden)]
    #[must_use]
    pub fn reconcile_runs_for_test(&self) -> u64 {
        self.inner.scheduler.reconcile_runs()
    }

    pub fn add_root(&self, path: &Path) -> Result<Root> {
        let canonical = canonical_local_root(path)?;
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
        reload_exclusions(&self.inner)?;
        if root.documents > 0 {
            resume_added_root(&self.inner);
        }

        if root.watch_enabled
            && let Err(failure) = self
                .inner
                .watcher
                .start(&root, &self.inner.scheduler.exclusions().root(&root.id))
        {
            note_watch_failure(&self.inner, &root.id, &root.path, failure.class);
        }
        update_health(&self.inner, |_| {});
        Ok(root)
    }

    pub fn remove_root(&self, id: &RootId) -> Result<()> {
        self.inner.watcher.stop(id);
        // ADR-0092 §5: a removed root keeps no issue of either domain.
        self.inner.watcher.recovery().recover(id);
        update_health(&self.inner, |health| {
            crate::health::clear_root(&mut health.issues, id);
        });
        self.inner
            .store
            .writer()
            .submit(WriteCommand::RemoveRoot { id: id.clone() })?
            .wait()?;
        self.inner.scheduler.on_root_removed(id);
        reload_exclusions(&self.inner)?;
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
            // The Retry action (ADR-0092 §3): a degraded root is re-installed,
            // and a failure stays a typed issue; the preference stays on. A
            // success reconciles the root (SPEC-0007-R27).
            let degraded = self.inner.watcher.recovery().is_degraded(id);
            try_watch(&self.inner, &root, degraded);
        } else {
            self.inner.watcher.stop(id);
            forget_watch_state(&self.inner, id);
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
        let policy = backend_policy(backend);
        let policy_changed = self
            .inner
            .provider_settings
            .read()
            .map(|settings| settings.policy != Some(policy))
            .unwrap_or(true);
        *self
            .inner
            .backend
            .lock()
            .map_err(|_| internal!("backend lock poisoned"))? = backend;
        // SPEC-0012 §4.5: one provider-policy value stays authoritative, so the
        // v1 selector writes `providers.policy` too; a later
        // `set_provider_policy` simply overwrites it.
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
        if policy_changed {
            self.inner.engine_load_gen.fetch_add(1, Ordering::SeqCst);
            *self
                .inner
                .engine
                .lock()
                .map_err(|_| internal!("engine lock poisoned"))? = None;
            // A backend change can load a different model space (SPEC-0002-R44).
            self.clear_query_cache();
            clear_refined_handoff(&self.inner);
            let reranker_loaded = self
                .inner
                .reranker
                .read()
                .map(|slot| slot.is_some())
                .unwrap_or(false);
            if reranker_loaded {
                release_idle_reranker(&self.inner);
            }
            if !self.inner.test_lexical && policy != ProviderPolicy::Explicit(ProviderKind::Cpu) {
                let _ = ensure_engine(&self.inner);
            }
            self.reload_ocr();
        }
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
        // A cancel can come while this call waits for a model or for another call.
        let cancels = self.inner.control.cancels();
        let canonical = canonical_local_root(path)?;
        // SPEC-0013-R17/R24: missing or unusable neural assets cannot block
        // the fast lane. A present model still prepares semantic jobs.
        if !self.inner.test_lexical
            && let Err(error) = ensure_engine(&self.inner)
            && !matches!(
                error,
                EngineError::AssetUnavailable(_)
                    | EngineError::ModelUnavailable(_)
                    | EngineError::Inference(_)
            )
        {
            return Err(error);
        }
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
        reload_exclusions(&self.inner)?;
        // R41: start watching when the root's setting is enabled.
        if root.watch_enabled {
            // A partial root keeps its running watcher and its issue; a root
            // whose watcher was dropped recovers when this start succeeds.
            let was_watching = self.inner.watcher.is_watching(&root.id);
            let exclusions = self.inner.scheduler.exclusions().root(&root.id);
            match self.inner.watcher.start(&root, &exclusions) {
                Ok(()) if !was_watching && self.inner.watcher.recovery().is_degraded(&root.id) => {
                    note_watch_recovered(&self.inner, &root.id);
                }
                Ok(()) => {}
                Err(failure) => {
                    note_watch_failure(&self.inner, &root.id, &root.path, failure.class);
                }
            }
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
            // S3.3: the run's issues clear when it starts; watcher issues stay.
            crate::health::begin_index_run(health, Some(&root.id));
        });
        let result = match self
            .inner
            .control
            .reindex_since(ReindexScope::Root(root.id.clone()), cancels)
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
                    crate::health::finish_index_run(
                        health,
                        Some(&root.id),
                        Some(&root.path),
                        crate::health::IndexRunOutcome::Completed {
                            errors: summary.errors,
                            skipped: summary.skipped,
                        },
                        seeky_core::now_secs(),
                    );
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
            Err(_) => {
                update_health(&self.inner, |health| {
                    health.indexing = false;
                    health.current_file = None;
                    crate::health::finish_index_run(
                        health,
                        Some(&root.id),
                        Some(&root.path),
                        crate::health::IndexRunOutcome::Failed,
                        seeky_core::now_secs(),
                    );
                });
            }
        }
        result
    }

    pub fn cancel_indexing(&self) {
        // R41: cancelling `All` unblocks a waiting `index_path` with
        // `cancelled` set; unfinished jobs stay pending.
        self.inner.control.cancel(&ReindexScope::All);
    }

    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse> {
        Ok(self
            .search_with(request, &SearchOptions::default())?
            .response)
    }

    /// Evaluation and perf entry point; never exposed as a shell command.
    ///
    /// The pass of [`Self::search_ranked`] without its diagnostics.
    pub fn search_with(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<SearchOutcome> {
        Ok(self.search_ranked(request, options)?.outcome)
    }

    /// One blocking pass of the engine's only ranking (SPEC-0002-R69), with the
    /// diagnostics that an evaluation reads (SPEC-0010-R58).
    ///
    /// The pass runs what a session runs: the [`RankingConfig`] that the engine
    /// holds, the same query environment, the same text for the query
    /// embedding, and the installed models. The requested quantity only cuts
    /// the list; the candidate depths are those of the configuration (R17).
    /// `seeky-bench` reads the ablation signals, the dedupe report, the rerank
    /// outcome, the stage events, and the shortfall here without calling a
    /// stage module.
    ///
    /// This is never a Tauri command. The diagnostics carry IDs, scores,
    /// counts, and rule identities only — never query text, a title, a file
    /// name, or a path (R55, R58).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a quantity or a filter that the mode refuses, plus
    /// the typed ranking failures of SPEC-0010 §4.4 (invalid config, non-finite
    /// backend score, cancellation) mapped onto [`EngineError`]. A stage that
    /// panics is `Internal`, as in a session (SPEC-0002-R35).
    pub fn search_ranked(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<RankedOutcome> {
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.run_blocking_pass(request, options, &mut [])
        }))
        .unwrap_or_else(|_| Err(internal!("stage panic")))
    }

    /// [`Self::search_ranked`] that also keeps what the score of its list is
    /// made of, for a fit (SPEC-0003): with the limits of the full text and
    /// without them, in this order. The query is embedded once. The outcome is
    /// that with the limits. The score has to be on.
    ///
    /// For `seeky-bench`; never a Tauri command. The measurements name files by
    /// their paths in memory, and their inputs have numbers only.
    ///
    /// # Errors
    ///
    /// As [`Self::search_ranked`], and `InvalidInput` when the score is off.
    pub fn search_score_inputs(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<(RankedOutcome, [ScoreMeasurement; 2])> {
        let mut measured = [ScoreMeasurement::new(true), ScoreMeasurement::new(false)];
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.run_blocking_pass(request, options, &mut measured)
        }))
        .unwrap_or_else(|_| Err(internal!("stage panic")))?;
        Ok((outcome, measured))
    }

    /// One pass, and one more for each measurement after the first. The list of
    /// the first is returned.
    fn run_blocking_pass(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
        measures: &mut [ScoreMeasurement],
    ) -> Result<RankedOutcome> {
        if options.filters.is_some() && options.mode != SearchMode::Evaluation {
            return Err(EngineError::InvalidInput(
                "metadata filters require evaluation mode".into(),
            ));
        }
        let limit = validate_request(request, options.mode)?;
        let started = Instant::now();
        let _span = tracing::info_span!("search", limit).entered();
        // R6/R18: the query counts as interactive work, so the lanes yield at
        // their next batch window. The guard is an atomic, never a lock: search
        // does not wait for indexing and indexing does not hold search back.
        let _query = self.inner.scheduler.query_guard();
        let ranking = self.ranking_config();
        // WP-4.2: the analyzer's instant, extension registry, and folders come
        // from the engine, so `ext:`, `in:`, and relative dates resolve instead
        // of staying literal text (SPEC-0010-R16, R17, R18), here and in the
        // text that the model reads (SPEC-0002-R69).
        let environment_sources = query_environment(&self.inner, request.utc_offset_minutes, None)?;
        let environment = environment_sources.environment();

        // An embedding failure degrades to lexical search; it never fails the
        // pass (SPEC-0002-R35).
        let semantic = seeky_search::semantic_query(&request.query, &ranking.query, &environment);
        let lease = self.inner.store.lease()?;
        let dense = PassDense {
            inner: &self.inner,
            lease: &lease,
            cancel: None,
            query: &semantic,
            telemetry: options.telemetry,
            // An evaluation reads the time of the embedding, not of the cache.
            cached: false,
            found: &OnceLock::new(),
        }
        .dense_query();
        let (query_vector, usual_difference, query_embedding) = match dense {
            Some(query) => (Some(query.vector), query.usual_difference, query.timing),
            None => (None, None, None),
        };

        let filter = match &options.filters {
            Some(filter) => Some(self.resolve_filter(filter)?),
            None => None,
        };

        // The engine owns the reranker and the process-local score cache (WP-4.8
        // wiring); the default build has no model and reports `NoModel`.
        let reranker = reranker_for_pass(&self.inner, &ranking);
        // S3.4: the pass predicts with the rolling measured cost and reports
        // the cost it measured back to it.
        let rerank_clock = self
            .inner
            .rerank_clock
            .read()
            .ok()
            .and_then(|slot| slot.clone());
        let cost_sink = |per_pair_ms: f64| self.inner.rerank_cost.record(per_pair_ms);
        let wiring = RerankWiring {
            reranker: reranker.as_deref(),
            cache: Some(&self.inner.rerank_cache),
            per_pair_ms: self.inner.rerank_cost.for_pass(),
            clock: rerank_clock.as_deref(),
            cost_sink: Some(&cost_sink),
        };
        let first_parts = {
            // The generation that the vector was made for.
            let snapshot = self.inner.store.read_leased(&lease)?;
            let allowed = filter
                .as_ref()
                .map(|filter| snapshot.filter_file_set(filter))
                .transpose()?;
            let lexical = snapshot.lexical();
            let filename = snapshot.filename();
            let vector = if has_query_model(&self.inner) {
                snapshot.vector(seeky_core::Modality::Text)
            } else {
                Ok(None)
            };
            let parameters = seeky_search::SearchParameters {
                query: &request.query,
                typing: request.typing,
                query_vector: query_vector.as_deref(),
                usual_difference,
                limit,
                filter: filter.as_ref(),
                filter_support: FilterSupport::FULL,
                allowed_files: allowed.as_ref(),
                first_stage: seeky_search::FirstStage {
                    lexical: lexical.as_ref().copied().into(),
                    filename: filename.as_ref().copied().into(),
                    vector: vector.as_ref().copied().into(),
                },
                hydration: &snapshot,
                dedupe_hydration: Some(&snapshot),
                telemetry: options.telemetry,
            };
            let pass = |measure: Option<&mut ScoreMeasurement>| {
                seeky_search::search_until_reranked_in(
                    &parameters,
                    &ranking,
                    &environment,
                    &wiring,
                    measure,
                )
                .map_err(|error| map_search_error(error.into()))
            };
            let mut later = measures.iter_mut();
            let mut first_parts = vec![pass(later.next())?];
            for measure in later {
                first_parts.push(pass(Some(measure))?);
            }
            first_parts
        };
        // R45: the snapshot ended with the block above, and the lease ends
        // here. The reranker reads what the passes hand over.
        drop(lease);
        let mut measures = measures.iter_mut();
        let mut finished = first_parts.into_iter().map(|first| {
            seeky_search::finish_blocking_pass(first, &ranking, &wiring, measures.next())
                .map_err(|error| map_search_error(error.into()))
        });
        let outcome = finished.next().ok_or_else(|| internal!("no pass ran"))??;
        for later in finished {
            later?;
        }

        // SPEC-0010 §4.3: the diagnostics projection drops the query text, the
        // document groups, duplicate clusters, and every path. Build it before
        // the outcome's fields are moved into the v1 shape.
        let ranking_diagnostics = outcome.diagnostics();
        let vectors_missing = outcome.events.iter().any(|event| {
            matches!(
                event,
                seeky_core::RankingEvent::Degraded {
                    reason: seeky_core::DegradeReason::NoVectors,
                    ..
                }
            )
        });
        let mut result = outcome.into_result();
        fill_no_text_reasons(&self.inner.store, &mut result.hits, None);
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
            semantic_used: query_vector.is_some() && !vectors_missing,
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
        Ok(RankedOutcome {
            outcome: SearchOutcome {
                response,
                depth: result.depth,
                filter: result.filter,
                telemetry,
            },
            ranking: ranking_diagnostics,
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
        if text_model_dir(&self.inner).is_ok() {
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
        let mut models = Vec::with_capacity(2);
        if !self.inner.test_lexical
            && let Ok(model_dir) = text_model_dir(&self.inner)
        {
            models.push(
                seeky_infer::describe_model(&model_dir, policy, &session_config_for(policy))
                    .map_err(|_| EngineError::MetadataUnavailable("model.sha256".into()))?,
            );
        }
        models.extend(configured_reranker(&self.inner, policy));
        let threads = std::thread::available_parallelism()
            .map(|value| u32::try_from(value.get()).unwrap_or(u32::MAX))
            .unwrap_or(1);
        EngineConfigSnapshot::build(
            &backend,
            &models,
            threads,
            &self.ranking_config(),
            self.query_cache_config(),
            &self.component_routing(),
        )
    }

    /// The sets that the store derives from the index and that can change the
    /// order of the results, with the version of their rules (SPEC-0002-R70).
    ///
    /// Never a Tauri command, and never a term of the index.
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn derived_sets(&self) -> Result<Vec<seeky_store::DerivedSet>> {
        Ok(self.inner.store.derived_sets()?)
    }

    /// Whether this engine has a reader for the text of PDF files.
    ///
    /// For a measurement, which records it. Never a Tauri command.
    #[must_use]
    pub fn reads_pdf_text(&self) -> bool {
        pdfium_library(&self.inner).is_some()
    }

    /// Wait until the rules of this build have made each derived set at the
    /// present size of the index, so that two indexes of one corpus have equal
    /// sets (SPEC-0002-R70). `false` when `timeout` ends first.
    ///
    /// A measurement calls it before its first query, when indexing has ended.
    /// The application does not: it refreshes a set when the index has changed
    /// by 20% (SPEC-0006-R44). Never a Tauri command.
    ///
    /// # Errors
    ///
    /// A typed read failure, or that of the writer.
    pub fn wait_for_derived_sets(&self, timeout: Duration) -> Result<bool> {
        Ok(self.inner.store.wait_for_derived_sets(timeout)?)
    }

    /// The ranking configuration that every search runs with, and the value
    /// that the snapshot renders (SPEC-0002-R42, R43, R69).
    #[must_use]
    pub fn ranking_config(&self) -> RankingConfig {
        self.inner
            .ranking_config
            .read()
            .map(|config| config.clone())
            .unwrap_or_default()
    }

    /// Validate and apply a ranking configuration.
    ///
    /// The change applies atomically to sessions started afterwards; a running
    /// session keeps the configuration it started with (R43).
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming only the offending field, when validation fails.
    pub fn set_ranking_config(&self, config: RankingConfig) -> Result<()> {
        config
            .validate()
            .map_err(|error| EngineError::InvalidInput(error.field().to_string()))?;
        *self
            .inner
            .ranking_config
            .write()
            .map_err(|_| internal!("ranking config lock poisoned"))? = config;
        clear_refined_handoff(&self.inner);
        Ok(())
    }

    /// The effective query-embedding cache settings (SPEC-0002-R44).
    #[must_use]
    pub fn query_cache_config(&self) -> QueryCacheConfig {
        self.inner
            .query_cache
            .lock()
            .map(|cache| cache.config)
            .unwrap_or_default()
    }

    /// Change the query-embedding cache; it is cleared on a configuration
    /// change (R44).
    ///
    /// # Errors
    ///
    /// `InvalidInput` when an enabled capacity is outside `1..=4096`.
    pub fn set_query_cache(&self, config: QueryCacheConfig) -> Result<()> {
        config
            .validate()
            .map_err(|error| EngineError::InvalidInput(error.to_string()))?;
        self.inner
            .query_cache
            .lock()
            .map_err(|_| internal!("query cache lock poisoned"))?
            .configure(config);
        Ok(())
    }

    /// Drop every cached query embedding (R44).
    pub fn clear_query_cache(&self) {
        if let Ok(mut cache) = self.inner.query_cache.lock() {
            cache.clear();
        }
        clear_refined_handoff(&self.inner);
    }

    /// Drop every cached reranker score; hidden, for benchmark cold-cache runs.
    #[doc(hidden)]
    pub fn clear_rerank_cache_for_test(&self) {
        self.inner.rerank_cache.clear();
    }

    /// Number of cached query embeddings; hidden, for tests and diagnostics.
    #[doc(hidden)]
    #[must_use]
    pub fn query_cache_len_for_test(&self) -> usize {
        self.inner
            .query_cache
            .lock()
            .map(|cache| cache.len())
            .unwrap_or(0)
    }

    /// Passages whose vector the indexing model has returned since this engine
    /// opened, those of files that shared a window included; hidden, for tests
    /// and diagnostics.
    ///
    /// Not counted: a vector from the cache, and a model call that failed or
    /// was cancelled. A counted vector may not be committed yet.
    #[doc(hidden)]
    #[must_use]
    pub fn embedded_passages_for_diagnostics(&self) -> u64 {
        self.inner.index_metrics.embedded.load(Ordering::Relaxed)
    }

    /// Visible session count; hidden, for tests and diagnostics.
    #[doc(hidden)]
    #[must_use]
    pub fn session_visible_for_test(&self) -> usize {
        self.inner.sessions.visible()
    }

    /// Live session worker count; hidden, for tests and diagnostics.
    #[doc(hidden)]
    #[must_use]
    pub fn session_live_workers_for_test(&self) -> usize {
        self.inner.sessions.live_workers()
    }

    /// Searches that wait for their turn at the model; hidden, for tests.
    #[doc(hidden)]
    #[must_use]
    pub fn session_workers_waiting_for_model_for_test(&self) -> usize {
        self.inner.query_turn.waiting.load(Ordering::SeqCst)
    }

    /// The active interactive session; hidden, for tests and diagnostics.
    #[doc(hidden)]
    #[must_use]
    pub fn session_active_interactive_for_test(&self) -> Option<SessionId> {
        self.inner.sessions.active_interactive()
    }

    /// Store snapshots the progressive sessions opened, cumulative.
    ///
    /// Hidden: a two-tier test records it after Tier 1 and asserts the Tier-2
    /// upgrade opened none, which is the observable form of "the upgrade ran no
    /// retrieval" (SPEC-0002-R28, R31).
    #[doc(hidden)]
    #[must_use]
    pub fn session_store_reads_for_test(&self) -> usize {
        self.inner.session_reads.load(Ordering::Relaxed)
    }

    /// Store read snapshots that are open now.
    ///
    /// Hidden: a test reads it while a session waits for its reader or for the
    /// model (SPEC-0002-R31).
    #[doc(hidden)]
    #[must_use]
    pub fn open_snapshots_for_test(&self) -> usize {
        self.inner.store.open_snapshots()
    }

    /// Replace the engine's clock seam (WP-4.2).
    ///
    /// Hidden: the indexing stages and the query analyzer read the same clock,
    /// so a hardware-free test passes a `FakeClock` and gets a deterministic
    /// instant for every relative date (SPEC-0010-R18). The instant is the only
    /// input the analyzer takes from the clock; it never reads the wall clock on
    /// its own.
    #[doc(hidden)]
    pub fn set_clock_for_test(&self, clock: Arc<dyn Clock>) {
        if let Ok(mut slot) = self.inner.clock.write() {
            *slot = clock;
        }
    }

    /// Install a cross-encoder the session path may use (WP-4.8 wiring).
    ///
    /// Hidden: the provisioned-model API is not part of the 1.0 surface; a
    /// deployed build without one never fabricates a `Reranked` emission
    /// (SPEC-0002-R40).
    #[doc(hidden)]
    pub fn set_reranker_for_test(
        &self,
        reranker: Option<Arc<dyn seeky_core::CrossEncoderReranker>>,
    ) {
        let resident = reranker.is_some();
        if let Ok(mut slot) = self.inner.reranker.write() {
            *slot = reranker;
        }
        if resident {
            stamp_reranker_served(&self.inner);
        }
    }

    /// Pin the time source the reranked stage measures with (S3.4).
    ///
    /// Hidden: production counts from the start of the search with a monotonic
    /// clock, because the engine clock ticks in epoch milliseconds and the
    /// reranker's S6 arithmetic reads the time that the search has taken. A
    /// test pins a stepping clock here to assert the measured per-pair cost
    /// without a sleep.
    #[doc(hidden)]
    pub fn set_rerank_clock_for_test(&self, clock: Option<Arc<dyn seeky_search::RerankTime>>) {
        if let Ok(mut slot) = self.inner.rerank_clock.write() {
            *slot = clock;
        }
    }

    /// Construct and install a provisioned reranker pack (WP-4.8).
    ///
    /// Hidden: internal tooling (`seeky-bench`) builds the engine in release,
    /// where `SEEKY_RERANK_DIR` is ignored, so it names the pack here instead.
    /// Every absence and failure is a typed no-op that keeps the refined
    /// ordering; `None` removes the installed instance.
    #[doc(hidden)]
    pub fn set_reranker_pack_for_test(&self, dir: Option<PathBuf>) {
        if let Ok(mut slot) = self.inner.rerank_dir.write() {
            *slot = dir.clone();
        }
        match dir {
            Some(dir) => {
                install_reranker_pack(&self.inner, crate::rerank::RerankPackConfig::new(dir));
            }
            None => {
                if let Ok(mut slot) = self.inner.reranker.write() {
                    *slot = None;
                }
            }
        }
    }

    /// Register a provisioned OCR pack directory and reload the OCR engine
    /// (SPEC-0009-R14).
    ///
    /// Hidden: internal tooling (`seeky-bench`) builds the engine in release,
    /// where `SEEKY_OCR_DIR` is ignored, so it names the pack here instead.
    /// `None` clears the registered override and releases any loaded OCR
    /// engine.
    ///
    /// # Errors
    ///
    /// A typed runtime or manifest failure when the named pack cannot load.
    #[doc(hidden)]
    pub fn set_ocr_pack_for_test(&self, dir: Option<PathBuf>) -> Result<bool> {
        let has_dir = dir.is_some();
        if let Ok(mut slot) = self.inner.ocr_dir.write() {
            *slot = dir;
        }
        if has_dir {
            self.load_installed_ocr_inner(true)
        } else {
            self.inner.ocr.release_now();
            Ok(false)
        }
    }

    /// Start one progressive search session (SPEC-0002-R26).
    ///
    /// Validation runs first: an invalid request creates no session and
    /// cancels nothing (R27). Admission then applies the four-visible /
    /// eight-worker bounds and may return [`EngineError::SearchBusy`] (R34).
    /// `Supersession::CancelActiveInteractive` supersedes the previous
    /// interactive session only after both succeeded (R33).
    ///
    /// # Errors
    ///
    /// The typed `EngineError` of §4.3/§9.4.8 for an invalid request,
    /// `InvalidInput` for evaluation mode with supersession, and `SearchBusy`
    /// when the admission limit is reached.
    pub fn start_search(
        &self,
        request: &SearchRequest,
        options: &SearchSessionOptions,
    ) -> Result<SearchSession> {
        let submitted = Instant::now();
        let (limit, filter) = validate_session_request(self, request, options)?;
        let interactive = options.search.mode == SearchMode::Interactive;
        let crate::session::AdmittedSession {
            id,
            state,
            previous,
        } = self.inner.sessions.admit_session(
            interactive,
            options.supersession == Supersession::CancelActiveInteractive,
        )?;
        if let Some(previous) = previous {
            previous.supersede(id);
        }
        let ranking = self.ranking_config();
        let job = SessionJob {
            id,
            query: request.query.clone(),
            limit,
            utc_offset_minutes: request.utc_offset_minutes,
            typing: request.typing,
            options: options.clone(),
            filter,
            ranking,
            backend: self
                .inner
                .engine
                .lock()
                .ok()
                .and_then(|slot| {
                    slot.as_ref()
                        .map(|engine| engine.descriptor().provider.label().to_ascii_uppercase())
                })
                .unwrap_or_else(|| "BM25".to_string()),
            submitted,
        };
        let inner = Arc::clone(&self.inner);
        let worker_state = Arc::clone(&state);
        let spawn = std::thread::Builder::new()
            .name(format!("seeky-session-{}", id.0))
            .spawn(move || run_session_worker(&inner, &job, &worker_state));
        if spawn.is_err() {
            self.inner.sessions.abandon(id);
            state.terminate(SessionOutcome::Failed {
                last_stage: None,
                emissions: 0,
                error: SessionError::Internal("session worker spawn failed"),
            });
            return Err(EngineError::Internal("session worker spawn failed".into()));
        }
        Ok(SearchSession::new(state))
    }

    pub fn document(&self, id: &DocId) -> Result<Option<seeky_core::DocumentView>> {
        let snapshot = self.inner.store.read()?;
        Ok(snapshot.document(id)?)
    }

    /// Bounded text context around one winning passage without decompressing
    /// the whole document (SPEC-0002-R63, ADR-0084).
    pub fn preview_text_context(
        &self,
        id: &DocId,
        chunk_id: Option<i64>,
        snippet_start_utf8: Option<usize>,
        snippet_end_utf8: Option<usize>,
        max_bytes: Option<usize>,
    ) -> Result<Option<seeky_core::TextContextWindow>> {
        let max_bytes = max_bytes.unwrap_or(seeky_core::DEFAULT_PREVIEW_CONTEXT_MAX_BYTES);
        let snapshot = self.inner.store.read()?;
        Ok(snapshot.preview_text_context(
            id,
            chunk_id,
            snippet_start_utf8,
            snippet_end_utf8,
            max_bytes,
        )?)
    }

    /// Immutable SQLite path, for internal callers (`history.rs`) that do not
    /// need a full status snapshot or engine lock.
    pub(crate) fn db_path(&self) -> PathBuf {
        self.inner.db_path.clone()
    }

    pub fn document_path(&self, id: &DocId) -> Result<Option<PathBuf>> {
        let (path, roots) = {
            let snapshot = self.inner.store.read()?;
            let Some(path) = snapshot.document_path(id)? else {
                return Ok(None);
            };
            (path, snapshot.list_roots()?)
        };
        Ok(roots
            .iter()
            .any(|root| {
                indexer::local_metadata(Path::new(&root.path), &path)
                    .is_ok_and(|metadata| metadata.is_file())
            })
            .then_some(path))
    }

    fn verified_document_meta(&self, id: &DocId) -> Result<Option<(PathBuf, String)>> {
        let (path, ext, roots) = {
            let snapshot = self.inner.store.read()?;
            let Some((path, ext)) = snapshot.document_file_meta(id)? else {
                return Ok(None);
            };
            (path, ext, snapshot.list_roots()?)
        };
        let valid = roots.iter().any(|root| {
            indexer::local_metadata(Path::new(&root.path), &path)
                .is_ok_and(|metadata| metadata.is_file())
        });
        Ok(valid.then_some((path, ext)))
    }

    /// Preview capability and page count for one document without reading its
    /// passages (SPEC-0002-R64, ADR-0084).
    pub fn preview_info(&self, id: &DocId) -> Result<Option<seeky_core::PreviewInfo>> {
        let started = Instant::now();
        let Some((path, ext)) = self.verified_document_meta(id)? else {
            return Ok(None);
        };
        let kind = seeky_extract::preview::preview_kind_for_ext(&ext);
        let info = match kind {
            seeky_core::PreviewKind::Text
            | seeky_core::PreviewKind::Markdown
            | seeky_core::PreviewKind::Html
            | seeky_core::PreviewKind::Document
            | seeky_core::PreviewKind::Spreadsheet
            | seeky_core::PreviewKind::Presentation => {
                Some(seeky_core::PreviewInfo { kind, pages: None })
            }
            seeky_core::PreviewKind::Image => Some(seeky_core::PreviewInfo {
                kind,
                pages: Some(seeky_extract::image_page_count(
                    &path,
                    seeky_extract::ImageDecodeCaps::PROVISIONAL_MAX_BYTES,
                )),
            }),
            seeky_core::PreviewKind::Pdf => {
                let Some(pdfium) = pdfium_library(&self.inner) else {
                    return Ok(None);
                };
                self.inner
                    .preview
                    .pdf_page_count(pdfium, path)
                    .map(|pages| seeky_core::PreviewInfo {
                        kind,
                        pages: Some(pages),
                    })
            }
        };
        tracing::debug!(
            target: "seeky::preview",
            kind = ?kind,
            available = info.is_some(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "preview info resolved"
        );
        Ok(info)
    }

    /// Render one clamped page of a PDF or of an oriented standalone image for
    /// preview (SPEC-0002-R65, ADR-0084).
    pub fn preview_page(
        &self,
        id: &DocId,
        page: u32,
        max_width: u32,
    ) -> Result<Option<seeky_core::PreviewPage>> {
        let started = Instant::now();
        let clamped_width =
            max_width.clamp(seeky_core::PREVIEW_MIN_WIDTH, seeky_core::PREVIEW_MAX_WIDTH);
        let Some((path, ext)) = self.verified_document_meta(id)? else {
            return Ok(None);
        };
        let kind = seeky_extract::preview::preview_kind_for_ext(&ext);
        let rendered = match kind {
            seeky_core::PreviewKind::Text
            | seeky_core::PreviewKind::Markdown
            | seeky_core::PreviewKind::Html
            | seeky_core::PreviewKind::Document
            | seeky_core::PreviewKind::Spreadsheet
            | seeky_core::PreviewKind::Presentation => None,
            seeky_core::PreviewKind::Image => self.inner.preview.render_image(
                path,
                page,
                clamped_width,
                seeky_core::PREVIEW_MAX_PIXELS,
            ),
            seeky_core::PreviewKind::Pdf => {
                let Some(pdfium) = pdfium_library(&self.inner) else {
                    return Ok(None);
                };
                self.inner.preview.render_pdf_page(
                    pdfium,
                    path,
                    page,
                    clamped_width,
                    seeky_core::PREVIEW_MAX_PIXELS,
                )
            }
        };
        tracing::debug!(
            target: "seeky::preview",
            kind = ?kind,
            requested_page = page,
            max_width = clamped_width,
            rendered = rendered.is_some(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "preview page resolved"
        );
        Ok(rendered)
    }

    /// Return normalized `[0.0, 1.0]` top-left highlight rectangles for the
    /// matches of `marks` on one clamped PDF page (SPEC-0002-R66, ADR-0084).
    pub fn preview_page_highlights(
        &self,
        id: &DocId,
        page: u32,
        marks: &[Mark],
    ) -> Result<Option<seeky_core::PreviewPageHighlights>> {
        let started = Instant::now();
        let Some((path, ext)) = self.verified_document_meta(id)? else {
            return Ok(None);
        };
        if seeky_extract::preview::preview_kind_for_ext(&ext) != seeky_core::PreviewKind::Pdf {
            return Ok(None);
        }
        let Some(pdfium) = pdfium_library(&self.inner) else {
            return Ok(None);
        };
        let marks: Vec<Mark> = marks.iter().take(MAX_MARKS).cloned().collect();
        let mark_count = marks.len();
        let highlights = self
            .inner
            .preview
            .pdf_page_highlights(pdfium, path, page, marks);
        tracing::debug!(
            target: "seeky::preview",
            requested_page = page,
            mark_count,
            rect_count = highlights.as_ref().map_or(0, |h| h.rects.len()),
            has_text_layer = highlights.as_ref().is_some_and(|h| h.has_text_layer),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "preview highlights resolved"
        );
        Ok(highlights)
    }

    /// Read bounded Markdown source for visual preview without logging paths
    /// or document text (SPEC-0002-R67, ADR-0088).
    pub fn preview_markdown_source(
        &self,
        id: &DocId,
        max_bytes: Option<usize>,
    ) -> Result<Option<seeky_core::PreviewSource>> {
        let started = Instant::now();
        let Some((path, ext)) = self.verified_document_meta(id)? else {
            return Ok(None);
        };
        if seeky_extract::preview::preview_kind_for_ext(&ext) != seeky_core::PreviewKind::Markdown {
            return Ok(None);
        }
        let source = seeky_extract::preview::markdown::read_markdown_preview(&path, max_bytes);
        tracing::debug!(
            target: "seeky::preview",
            available = source.is_some(),
            truncated = source.as_ref().is_some_and(|s| s.truncated),
            bytes_read = source.as_ref().map_or(0, |s| s.bytes_read),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "preview markdown source resolved"
        );
        Ok(source)
    }

    /// Read, sanitize, and highlight one bounded HTML document for locked-down
    /// iframe preview without logging paths, terms, passage, or content
    /// (SPEC-0002-R67 and R81, ADR-0088).
    pub fn preview_html(
        &self,
        id: &DocId,
        marks: &[Mark],
        passage: Option<&str>,
        max_bytes: Option<usize>,
    ) -> Result<Option<seeky_core::PreviewHtml>> {
        let started = Instant::now();
        let Some((path, ext)) = self.verified_document_meta(id)? else {
            return Ok(None);
        };
        if seeky_extract::preview::preview_kind_for_ext(&ext) != seeky_core::PreviewKind::Html {
            return Ok(None);
        }
        let marks = &marks[..marks.len().min(MAX_MARKS)];
        let mark_count = marks.len();
        let html =
            seeky_extract::preview::html::read_html_preview(&path, marks, passage, max_bytes);
        tracing::debug!(
            target: "seeky::preview",
            available = html.is_some(),
            truncated = html.as_ref().is_some_and(|h| h.truncated),
            bytes_read = html.as_ref().map_or(0, |h| h.bytes_read),
            mark_count,
            match_count = html.as_ref().map_or(0, |h| h.match_count),
            has_first_hit = html.as_ref().is_some_and(|h| h.has_first_hit),
            has_passage = html.as_ref().is_some_and(|h| h.has_passage),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "preview html resolved"
        );
        Ok(html)
    }

    /// Read a bounded structured preview for an indexed Office or OpenDocument
    /// file (`.docx`, `.odt`, `.xlsx`, `.xls`, `.ods`, `.pptx`, `.odp`) without
    /// logging paths or document content (SPEC-0002-R68, ADR-0089).
    pub fn preview_office(
        &self,
        id: &DocId,
        sheet_hint: Option<u32>,
        row_hint: Option<u32>,
        slide_hint: Option<u32>,
    ) -> Result<Option<seeky_core::PreviewOffice>> {
        let started = Instant::now();
        let Some((path, ext)) = self.verified_document_meta(id)? else {
            return Ok(None);
        };
        let kind = seeky_extract::preview::preview_kind_for_ext(&ext);
        if !matches!(
            kind,
            seeky_core::PreviewKind::Document
                | seeky_core::PreviewKind::Spreadsheet
                | seeky_core::PreviewKind::Presentation
        ) {
            return Ok(None);
        }
        let preview =
            seeky_extract::preview::read_office_preview(&path, sheet_hint, row_hint, slide_hint);
        let (truncated, bytes_read) = match preview.as_ref() {
            Some(
                seeky_core::PreviewOffice::Document {
                    truncated,
                    bytes_read,
                    ..
                }
                | seeky_core::PreviewOffice::Spreadsheet {
                    truncated,
                    bytes_read,
                    ..
                }
                | seeky_core::PreviewOffice::Presentation {
                    truncated,
                    bytes_read,
                    ..
                },
            ) => (*truncated, *bytes_read),
            None => (false, 0),
        };
        tracing::debug!(
            target: "seeky::preview",
            kind = ?kind,
            available = preview.is_some(),
            truncated,
            bytes_read,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "preview office resolved"
        );
        Ok(preview)
    }

    /// Whether the checks that the open deferred have ended, and with them the
    /// repair of what they found damaged (tests).
    #[doc(hidden)]
    #[must_use]
    pub fn store_checks_ended_for_test(&self) -> bool {
        let checks = self.inner.store_checks.lock().expect("checks");
        checks
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
    }

    pub fn shutdown(self) -> Result<()> {
        let _ = self.shutdown_with_budget(exit_budget());
        Ok(())
    }

    /// [`Engine::shutdown`] for `seeky-bench`, which opens or deletes the folder
    /// next: it waits for the end of the store also on a slow disk.
    ///
    /// # Errors
    ///
    /// `Io` with `TimedOut` when the store is still in use after five minutes.
    #[doc(hidden)]
    pub fn shutdown_and_wait(self) -> Result<()> {
        if self.shutdown_with_budget(Duration::from_secs(300)) {
            return Ok(());
        }
        Err(EngineError::Io(std::io::Error::from(
            std::io::ErrorKind::TimedOut,
        )))
    }

    /// Every step shares one deadline, and none keeps the next from running
    /// (SPEC-0007-R67). Returns whether the folder is free again.
    fn shutdown_with_budget(&self, budget: Duration) -> bool {
        // SPEC-0002-R48: cancel every session, deliver no update afterwards,
        // and wait for the session workers within the scheduler's shutdown
        // budget. A worker still inside a model call at the deadline is
        // recorded as `ShutdownTimeout` and abandoned.
        let deadline = Deadline::after(budget);
        let mut steps = crate::diagnostics::ShutdownSteps::start();
        self.inner.store.cancel_deferred_checks();
        let sessions = self.inner.sessions.begin_shutdown();
        if !self
            .inner
            .sessions
            .wait_for_workers(Instant::now() + deadline.step())
        {
            for state in &sessions {
                state.shutdown_timed_out();
            }
        }
        self.inner.class_changes.stop();
        // SPEC-0013-R50: a download that runs by itself ends; nothing waits.
        self.inner.installations.close();
        // SPEC-0017-R11: the searches of the last window, before the lanes stop.
        self.inner.sessions.flush_search_summary();
        clear_refined_handoff(&self.inner);
        steps.done("sessions");
        // Stop the filesystem watcher and `watch_worker` before the scheduler
        // and the store, so that no watcher callback submits jobs after teardown
        // begins.
        self.inner
            .watcher
            .shutting_down
            .store(true, Ordering::SeqCst);
        // A folder on a drive that does not answer can hold the watchers.
        let state = Arc::clone(&self.inner);
        if let Ok(stopping) = std::thread::Builder::new()
            .name("seeky-watch-stop".into())
            .spawn(move || state.watcher.stop_all())
        {
            join_within(stopping, deadline.step(), || {});
        }
        let _ = self.inner.watcher.tx.send(WatchMessage::Shutdown);
        if let Some(worker) = taken(&self.inner.watch_worker) {
            join_within(worker, deadline.step(), || {});
        }
        steps.done("watcher");
        // SPEC-0007-R38: cancel the lanes within the budget, then close the
        // writer; unfinished jobs stay pending and replay next session.
        self.inner.preview.shutdown(deadline.step());
        let _ = self.inner.control.shutdown(deadline.step());
        steps.done("lanes");
        // The cancelled checks end at once; a rebuild ends after its batch.
        if let Some(checks) = taken(&self.inner.store_checks) {
            // An interrupt between two statements of a check is lost.
            join_within(checks, deadline.step(), || {
                self.inner.store.cancel_deferred_checks();
            });
        }
        steps.done("store_checks");
        // Last, after watcher, scheduler, and store: the instance lock.
        let lock = close_store(self.inner.store.clone(), deadline, taken(&self.lock));
        let free = lock.is_none();
        if let Some(lock) = lock {
            std::mem::forget(lock);
        }
        steps.done("store");
        free
    }
}

/// The store and the lock of an open that has no [`Engine`] yet. Unless the
/// engine takes the lock, the drop closes the store, with every clone of it, and
/// then releases the lock: an open that fails leaves no file of the index open
/// (SPEC-0006-R82).
struct OpeningStore {
    store: Store,
    lock: Option<InstanceLock>,
}

impl Drop for OpeningStore {
    fn drop(&mut self) {
        if let Some(lock) = self.lock.take()
            && let Some(kept) = close_store(
                self.store.clone(),
                Deadline::after(exit_budget()),
                Some(lock),
            )
        {
            // The writer still runs: only the end of the process may release it.
            std::mem::forget(kept);
        }
    }
}

/// How long an exit, or an open that failed, waits for its threads.
fn exit_budget() -> Duration {
    Duration::from_millis(SchedulerConfig::default().shutdown_budget_ms)
}

/// What `parse` makes of the settings. A parser takes a default for a value that
/// is not there; a setting that cannot be read is an error and not such a value.
fn from_settings<T>(
    snapshot: &ReadSnapshot,
    parse: impl FnOnce(&dyn Fn(&str) -> Option<String>) -> T,
) -> seeky_store::Result<T> {
    let failed = std::cell::RefCell::new(None);
    let parsed = parse(&|key| {
        snapshot.get_setting(key).unwrap_or_else(|error| {
            failed.borrow_mut().get_or_insert(error);
            None
        })
    });
    failed.into_inner().map_or(Ok(parsed), Err)
}

fn taken<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

/// One session's immutable job; everything the worker needs, and no lock.
struct SessionJob {
    id: SessionId,
    query: String,
    limit: usize,
    utc_offset_minutes: Option<i32>,
    typing: bool,
    options: SearchSessionOptions,
    filter: Option<ResolvedFilter>,
    ranking: RankingConfig,
    backend: String,
    /// When the engine took the query: the time of the reranker counts from
    /// it (SPEC-0010-R44).
    submitted: Instant,
}

/// Upper bound on the retained `Refined` handoff (SPEC-0002-R28).
const REFINED_HANDOFF_MAX_BYTES: usize = 6 * 1024 * 1024;
/// Maximum age of a retained `Refined` handoff before it expires.
const REFINED_HANDOFF_TTL_MS: i64 = 10_000;

/// Whether dense retrieval can currently run for a session pass.
fn semantic_available(inner: &Inner) -> bool {
    if !semantic_ready(inner) {
        return false;
    }
    let has_loaded_embedder = inner.engine.lock().ok().is_some_and(|slot| slot.is_some());
    has_loaded_embedder || text_model_dir(inner).is_ok()
}

/// The identity of one retained `Refined` handoff.
///
/// A slot is valid only for the generations it was computed on, the store
/// commit sequence it saw (any committed write moves it), the semantic
/// availability and telemetry flags, and the digest of the normalized request.
/// The digest is a SHA-256: the plaintext query is never stored
/// (SPEC-0002-R44).
#[derive(Clone, PartialEq, Eq)]
struct RefinedHandoffKey {
    generations: Vec<seeky_core::GenerationId>,
    commit_seq: u64,
    semantic_available: bool,
    telemetry: bool,
    digest: String,
}

impl RefinedHandoffKey {
    fn for_job(inner: &Inner, lease: &seeky_store::GenerationLease, job: &SessionJob) -> Self {
        Self {
            generations: lease.generations(),
            commit_seq: lease.commit_seq().0,
            semantic_available: semantic_available(inner),
            telemetry: job.options.search.telemetry,
            digest: refined_request_digest(
                &job.query,
                job.typing,
                job.filter.as_ref(),
                job.limit,
                job.utc_offset_minutes.unwrap_or(0),
                &job.ranking,
            ),
        }
    }
}

/// One retained `Refined` state and the key it is valid for.
struct RefinedHandoffSlot {
    key: RefinedHandoffKey,
    state: seeky_search::RefinedState,
    /// Of the pass that made `state`.
    read: ReadOfQuery,
    stored_at_ms: i64,
}

/// What a pass read in its query and found for it. The upgrade reads no query
/// of its own and says the same (SPEC-0002-R77, R78).
struct ReadOfQuery {
    typed_filters: Vec<TypedFilter>,
    query_vector: QueryVector,
}

/// Publishes a pass's `Refined` state into the engine's single slot.
struct SessionHandoffSink<'a> {
    inner: Arc<Inner>,
    key: RefinedHandoffKey,
    typed_filters: Vec<TypedFilter>,
    query_vector: &'a OnceLock<QueryVector>,
}

impl seeky_search::RefinedHandoffSink for SessionHandoffSink<'_> {
    fn publish(&mut self, state: seeky_search::RefinedState) {
        let mut key = self.key.clone();
        key.semantic_available = semantic_available(&self.inner);
        let read = ReadOfQuery {
            typed_filters: self.typed_filters.clone(),
            query_vector: self.query_vector.get().copied().unwrap_or_default(),
        };
        store_refined_handoff(&self.inner, key, state, read);
    }
}

/// SHA-256 over `(query, typing, filters, limit, offset from UTC, ranking
/// config hash)`.
///
/// Every field is length-prefixed, so two different requests never serialize to
/// the same bytes. The digest is the only form the handoff cache keeps
/// (SPEC-0002-R44).
fn refined_request_digest(
    query: &str,
    typing: bool,
    filter: Option<&ResolvedFilter>,
    limit: usize,
    utc_offset_minutes: i32,
    ranking: &RankingConfig,
) -> String {
    let mut canonical = String::with_capacity(query.len() + 512);
    push_digest_field(&mut canonical, "query", query);
    push_digest_field(&mut canonical, "typing", &typing.to_string());
    push_digest_field(&mut canonical, "limit", &limit.to_string());
    push_digest_field(&mut canonical, "offset", &utc_offset_minutes.to_string());
    push_digest_field(&mut canonical, "ranking", &ranking.config_hash());
    match filter {
        None => push_digest_field(&mut canonical, "filter", "none"),
        Some(filter) => {
            push_digest_field(&mut canonical, "filter", "some");
            for extension in &filter.extensions {
                push_digest_field(&mut canonical, "ext", extension);
            }
            push_digest_field(
                &mut canonical,
                "after",
                &filter
                    .modified_after_ns
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            );
            push_digest_field(
                &mut canonical,
                "before",
                &filter
                    .modified_before_ns
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            );
            push_digest_field(
                &mut canonical,
                "folder",
                filter.folder_absolute_prefix.as_deref().unwrap_or(""),
            );
            push_digest_field(
                &mut canonical,
                "min",
                &filter
                    .min_bytes
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            );
            push_digest_field(
                &mut canonical,
                "max",
                &filter
                    .max_bytes
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            );
        }
    }
    seeky_core::sha256_hex_bytes(canonical.as_bytes())
}

fn push_digest_field(canonical: &mut String, name: &str, value: &str) {
    canonical.push_str(name);
    canonical.push(':');
    canonical.push_str(&value.len().to_string());
    canonical.push(':');
    canonical.push_str(value);
    canonical.push(';');
}

/// Takes the retained state when the slot still matches `key` and has not
/// expired.
///
/// A slot for another generation, another commit, another request, or an
/// expired timestamp is dropped instead of compared again (SPEC-0002-R28).
fn take_refined_handoff(
    inner: &Inner,
    key: &RefinedHandoffKey,
) -> Option<(seeky_search::RefinedState, ReadOfQuery)> {
    let now_ms = inner.clock.read().map(|clock| clock.now_ms()).unwrap_or(0);
    let mut slot = inner.refined_handoff.lock().ok()?;
    let matches = slot.as_ref().is_some_and(|entry| {
        let age_ms = now_ms.saturating_sub(entry.stored_at_ms);
        entry.key == *key && (0..=REFINED_HANDOFF_TTL_MS).contains(&age_ms)
    });
    if !matches {
        *slot = None;
        return None;
    }
    slot.take().map(|entry| (entry.state, entry.read))
}

/// Retains one `Refined` state, unless it is larger than the slot bound.
fn store_refined_handoff(
    inner: &Inner,
    key: RefinedHandoffKey,
    state: seeky_search::RefinedState,
    read: ReadOfQuery,
) {
    if state.estimated_bytes() > REFINED_HANDOFF_MAX_BYTES {
        clear_refined_handoff(inner);
        return;
    }
    let stored_at_ms = inner.clock.read().map(|clock| clock.now_ms()).unwrap_or(0);
    if let Ok(mut slot) = inner.refined_handoff.lock() {
        *slot = Some(RefinedHandoffSlot {
            key,
            state,
            read,
            stored_at_ms,
        });
    }
}

/// Drops the retained handoff; memory relief, a policy change, and a store
/// write all reach it.
fn clear_refined_handoff(inner: &Inner) {
    if let Ok(mut slot) = inner.refined_handoff.lock() {
        *slot = None;
    }
}

/// The installed cross-encoder, when one is resident (SPEC-0002-R40).
fn installed_reranker(inner: &Inner) -> Option<Arc<dyn seeky_core::CrossEncoderReranker>> {
    inner.reranker.read().ok().and_then(|slot| slot.clone())
}

/// The reranker that a pass runs with, the same for a session and for a
/// blocking call (SPEC-0002-R69).
///
/// An installed model is marked as used, so that the idle release leaves it
/// alone. A model that was released starts to load for the next pass; this one
/// does not wait for it.
fn reranker_for_pass(
    inner: &Arc<Inner>,
    ranking: &RankingConfig,
) -> Option<Arc<dyn seeky_core::CrossEncoderReranker>> {
    let reranker = installed_reranker(inner);
    if reranker.is_some() {
        stamp_reranker_served(inner);
    } else if ranking.rerank.enabled {
        spawn_lazy_reranker_warmup(inner);
    }
    reranker
}

/// The widest distance from UTC that a request may carry: one day
/// (SPEC-0002-R72).
const MAX_UTC_OFFSET_MINUTES: u32 = 1_440;

/// What every entry point checks in a request, before it does any work. Returns
/// how many results the request asks for: 1 to 50 for a user, 20 when it does
/// not say, and 1 to 1000 for an evaluation, which has to say (SPEC-0002-R17).
fn validate_request(request: &SearchRequest, mode: SearchMode) -> Result<usize> {
    if request
        .utc_offset_minutes
        .is_some_and(|offset| offset.unsigned_abs() > MAX_UTC_OFFSET_MINUTES)
    {
        return Err(EngineError::InvalidInput(
            "utc offset must be within one day".into(),
        ));
    }
    match mode {
        SearchMode::Interactive => Ok(request.limit.unwrap_or(20).clamp(1, 50)),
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
            Ok(limit)
        }
    }
}

/// Validate a start request without touching any session (SPEC-0002-R27).
fn validate_session_request(
    engine: &Engine,
    request: &SearchRequest,
    options: &SearchSessionOptions,
) -> Result<(usize, Option<ResolvedFilter>)> {
    if options.supersession == Supersession::CancelActiveInteractive
        && options.search.mode == SearchMode::Evaluation
    {
        return Err(EngineError::InvalidInput(
            "evaluation sessions cannot supersede".into(),
        ));
    }
    let limit = validate_request(request, options.search.mode)?;
    // A filter's root must exist before a session is created, in either
    // mode (SPEC-0002-R27, R45). Return it directly so `start_search` does not
    // resolve the same filter twice.
    let filter = match &options.search.filters {
        Some(filter) => Some(engine.resolve_filter(filter)?),
        None => None,
    };
    Ok((limit, filter))
}

/// Run one session worker, mapping its end to exactly one outcome.
fn run_session_worker(inner: &Arc<Inner>, job: &SessionJob, state: &Arc<SessionState>) {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| run_session_pass(inner, job, state)));
    match result {
        Ok(Ok(())) => state.worker_finished(true, None),
        Ok(Err(SessionError::Ranking(seeky_search::RankingError::Cancelled))) => {
            state.worker_cancelled();
        }
        Ok(Err(error)) => state.worker_finished(false, Some(error)),
        // A stage panic never unwinds across the session (SPEC-0002-R35).
        Err(_) => state.worker_finished(false, Some(SessionError::Internal("stage panic"))),
    }
    inner.sessions.worker_exited(state.id());
}

/// The turns in which searches ask the model for their query vectors.
///
/// The model session makes one call at a time in any case. Waiting here, before
/// it, lets a search look at its token when its turn comes and then make no
/// call (SPEC-0002-R83). It guards no data, and no other lock and no read
/// snapshot is held while a search waits for it or has it.
#[derive(Default)]
struct QueryTurn {
    turn: Mutex<()>,
    waiting: AtomicUsize,
}

impl QueryTurn {
    fn wait(&self) -> MutexGuard<'_, ()> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        turn
    }
}

/// Short-lived per-read adapter over a session's pinned [`seeky_store::GenerationLease`]
/// (SPEC-0002-R31).
///
/// Each store call opens a pooled WAL read snapshot for that call alone and
/// drops it before returning, so no SQLite read transaction is ever held across
/// query-embedding or reranker inference while the lease still pins the exact
/// generation for the session's lifetime.
struct LeasedReader<'a> {
    store: &'a Store,
    lease: &'a Arc<seeky_store::GenerationLease>,
    /// The token of the session; every snapshot of the pass takes it
    /// (SPEC-0006-R78).
    cancel: &'a CancelToken,
    // What the first snapshot of the pass said of each index.
    lexical: std::result::Result<Option<seeky_core::BackendDescriptor>, seeky_core::StoreError>,
    filename: std::result::Result<Option<seeky_core::BackendDescriptor>, seeky_core::StoreError>,
    vector: std::result::Result<
        Option<(seeky_core::BackendDescriptor, seeky_core::VectorSpace)>,
        seeky_core::StoreError,
    >,
    /// Snapshots this pass opened; the two-tier test reads it through
    /// `Engine::session_store_reads_for_test` to prove an upgrade reads none.
    reads: &'a AtomicUsize,
    /// The snapshot of the emission phase in progress (SPEC-0002-R31).
    ///
    /// The contiguous non-inference reads of one phase share it instead of
    /// opening a separate WAL transaction each, and the observer drops it at
    /// every emission boundary, so no read transaction is open across an
    /// inference call or while an update is undelivered.
    phase: Mutex<Option<seeky_store::ReadSnapshot>>,
}

struct LeasedLexical<'a> {
    reader: &'a LeasedReader<'a>,
    descriptor: &'a seeky_core::BackendDescriptor,
}

struct LeasedFilename<'a> {
    reader: &'a LeasedReader<'a>,
    descriptor: &'a seeky_core::BackendDescriptor,
}

struct LeasedVector<'a> {
    reader: &'a LeasedReader<'a>,
    descriptor: &'a seeky_core::BackendDescriptor,
    space: &'a seeky_core::VectorSpace,
}

impl LeasedReader<'_> {
    /// One counted read snapshot, dropped before the caller sees a result.
    ///
    /// The index retrievers use this: lexical and filename run concurrently, so
    /// each call opens its own reader instead of serializing on the phase
    /// snapshot.
    fn snapshot(&self) -> std::result::Result<seeky_store::ReadSnapshot, seeky_core::StoreError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let snapshot = self.store.read_leased(self.lease)?;
        snapshot.cancel_with(self.cancel)?;
        Ok(snapshot)
    }

    /// Runs one read of the current emission phase on the phase snapshot,
    /// opening it on first use.
    fn read_phase<T>(
        &self,
        run: impl FnOnce(&seeky_store::ReadSnapshot) -> std::result::Result<T, seeky_core::StoreError>,
    ) -> std::result::Result<T, seeky_core::StoreError> {
        let mut slot = self
            .phase
            .lock()
            .map_err(|_| seeky_core::StoreError::Corrupt {
                component: seeky_core::StoreComponent::Database,
            })?;
        if slot.is_none() {
            *slot = Some(self.snapshot()?);
        }
        let Some(snapshot) = slot.as_ref() else {
            return Err(seeky_core::StoreError::Corrupt {
                component: seeky_core::StoreComponent::Database,
            });
        };
        run(snapshot)
    }

    /// Drops the phase snapshot at an emission boundary (SPEC-0002-R31).
    fn release_phase(&self) {
        if let Ok(mut slot) = self.phase.lock() {
            *slot = None;
        }
    }

    fn open_snapshot(
        &self,
        kind: seeky_core::IndexKind,
    ) -> std::result::Result<seeky_store::ReadSnapshot, seeky_core::IndexError> {
        self.snapshot()
            .map_err(|_| seeky_core::IndexError::Unavailable { kind })
    }

    fn lexical_adapter(
        &self,
    ) -> std::result::Result<Option<LeasedLexical<'_>>, &seeky_core::StoreError> {
        let descriptor = self.lexical.as_ref()?;
        Ok(descriptor.as_ref().map(|descriptor| LeasedLexical {
            reader: self,
            descriptor,
        }))
    }

    fn filename_adapter(
        &self,
    ) -> std::result::Result<Option<LeasedFilename<'_>>, &seeky_core::StoreError> {
        let descriptor = self.filename.as_ref()?;
        Ok(descriptor.as_ref().map(|descriptor| LeasedFilename {
            reader: self,
            descriptor,
        }))
    }

    fn vector_adapter(
        &self,
    ) -> std::result::Result<Option<LeasedVector<'_>>, &seeky_core::StoreError> {
        let instance = self.vector.as_ref()?;
        Ok(instance.as_ref().map(|(descriptor, space)| LeasedVector {
            reader: self,
            descriptor,
            space,
        }))
    }
}

impl seeky_core::LexicalIndex for LeasedLexical<'_> {
    fn descriptor(&self) -> &seeky_core::BackendDescriptor {
        self.descriptor
    }

    fn search(
        &self,
        query: &seeky_core::LexicalQuery,
        filter: seeky_core::UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<seeky_core::LexicalAnswer, seeky_core::IndexError> {
        let snapshot = self.reader.open_snapshot(seeky_core::IndexKind::Lexical)?;
        let index = snapshot
            .lexical()
            .map_err(|_| seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Lexical,
            })?
            .ok_or(seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Lexical,
            })?;
        index.search(query, filter, limit)
    }

    fn matching_files(
        &self,
        expr: &seeky_core::BooleanExpr,
        filter: seeky_core::UnitFilter<'_>,
    ) -> std::result::Result<Option<seeky_core::FileSet>, seeky_core::IndexError> {
        let snapshot = self.reader.open_snapshot(seeky_core::IndexKind::Lexical)?;
        let index = snapshot
            .lexical()
            .map_err(|_| seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Lexical,
            })?
            .ok_or(seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Lexical,
            })?;
        index.matching_files(expr, filter)
    }
}

impl seeky_core::FilenameIndex for LeasedFilename<'_> {
    fn descriptor(&self) -> &seeky_core::BackendDescriptor {
        self.descriptor
    }

    fn search(
        &self,
        query: &seeky_core::FilenameQuery,
        filter: seeky_core::UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<seeky_core::NameAnswer, seeky_core::IndexError> {
        let snapshot = self.reader.open_snapshot(seeky_core::IndexKind::Filename)?;
        let index = snapshot
            .filename()
            .map_err(|_| seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Filename,
            })?
            .ok_or(seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Filename,
            })?;
        index.search(query, filter, limit)
    }
}

impl seeky_core::VectorIndex for LeasedVector<'_> {
    fn descriptor(&self) -> &seeky_core::BackendDescriptor {
        self.descriptor
    }

    fn space(&self) -> &seeky_core::VectorSpace {
        self.space
    }

    fn search(
        &self,
        query: &seeky_core::QueryVector<'_>,
        filter: seeky_core::UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<seeky_core::Scored<seeky_core::UnitRef>>, seeky_core::IndexError>
    {
        let snapshot = self.reader.open_snapshot(seeky_core::IndexKind::Vector)?;
        let index = snapshot
            .vector(seeky_core::Modality::Text)
            .map_err(|_| seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Vector,
            })?
            .ok_or(seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Vector,
            })?;
        index.search(query, filter, limit)
    }

    fn has_vectors(
        &self,
        units: &[seeky_core::UnitRef],
    ) -> std::result::Result<Option<Vec<bool>>, seeky_core::IndexError> {
        let snapshot = self.reader.open_snapshot(seeky_core::IndexKind::Vector)?;
        let index = snapshot
            .vector(seeky_core::Modality::Text)
            .map_err(|_| seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Vector,
            })?
            .ok_or(seeky_core::IndexError::Unavailable {
                kind: seeky_core::IndexKind::Vector,
            })?;
        index.has_vectors(units)
    }
}

impl seeky_core::Hydration for LeasedReader<'_> {
    fn release_reads(&self) {
        self.release_phase();
    }

    fn hydrate(
        &self,
        ids: &[seeky_core::PassageId],
    ) -> std::result::Result<Vec<seeky_core::ChunkContext>, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.hydrate(ids))
    }

    fn hydrate_files(
        &self,
        files: &[seeky_core::FileId],
    ) -> std::result::Result<Vec<seeky_core::ChunkContext>, seeky_core::StoreError> {
        // The snapshot's own `hydrate_files` returns file rows, not contexts.
        self.read_phase(|snapshot| seeky_core::Hydration::hydrate_files(snapshot, files))
    }

    fn matching_files(
        &self,
        filter: &seeky_core::ResolvedFilter,
    ) -> std::result::Result<seeky_core::FileSet, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.filter_file_set(filter))
    }

    fn places(
        &self,
        units: &[seeky_core::UnitRef],
    ) -> std::result::Result<Vec<seeky_core::UnitPlace>, seeky_core::StoreError> {
        self.read_phase(|snapshot| seeky_core::Hydration::places(snapshot, units))
    }

    fn file_passages(
        &self,
        files: &seeky_core::FileSet,
        instance: i64,
    ) -> std::result::Result<Vec<(seeky_core::PassageId, seeky_core::FileId)>, seeky_core::StoreError>
    {
        self.read_phase(|snapshot| snapshot.file_passages(files, instance))
    }

    fn numbered_file_passages(
        &self,
        files: &seeky_core::FileSet,
        instance: i64,
    ) -> std::result::Result<
        Vec<(seeky_core::PassageId, seeky_core::FileId, u32)>,
        seeky_core::StoreError,
    > {
        self.read_phase(|snapshot| snapshot.numbered_file_passages(files, instance))
    }
}

impl seeky_core::DedupeHydration for LeasedReader<'_> {
    fn passage_digests(
        &self,
        passages: &[seeky_core::PassageId],
    ) -> std::result::Result<Vec<seeky_core::PassageDigest>, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.passage_digests(passages))
    }

    fn document_digests(
        &self,
        documents: &[String],
    ) -> std::result::Result<Vec<seeky_core::DocumentDigest>, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.document_digests(documents))
    }

    fn copy_groups(
        &self,
        names: &seeky_core::FilenameQuery,
        units: &[seeky_core::UnitRef],
        files: Option<&seeky_core::FileSet>,
    ) -> std::result::Result<Vec<seeky_core::CopyGroup>, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.copy_groups(names, units, files))
    }

    fn passage_document_frequencies(
        &self,
        hashes: &[[u8; 32]],
    ) -> std::result::Result<Vec<([u8; 32], u32)>, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.passage_document_frequencies(hashes))
    }

    fn passage_vectors(
        &self,
        passages: &[seeky_core::PassageId],
    ) -> std::result::Result<Vec<(seeky_core::PassageId, Vec<f32>)>, seeky_core::StoreError> {
        self.read_phase(|snapshot| snapshot.passage_vectors(passages))
    }
}

/// One progressive pass over the session's pinned generation lease, opening
/// short-lived WAL snapshots per read so no snapshot is held across inference
/// (SPEC-0002-R31).
fn run_session_pass(
    inner: &Arc<Inner>,
    job: &SessionJob,
    state: &Arc<SessionState>,
) -> std::result::Result<(), SessionError> {
    let _span =
        tracing::info_span!("search.session", session = state.id().0, limit = job.limit).entered();
    let query_guard = inner.scheduler.query_guard();
    // A lease pins the generation for the session's whole life; each snapshot
    // opened from it reads that generation even if a writer promotes another
    // one mid-session (SPEC-0002 §10.5.3, R31). The lease is released when the
    // pass ends, so garbage collection can reclaim the generation afterwards.
    let lease = inner
        .store
        .lease()
        .map_err(|error| SessionError::from_store(&error))?;
    let handoff_key = RefinedHandoffKey::for_job(inner, &lease, job);
    // Two-tier live search (SPEC-0002-R28): a full pass for the same normalized
    // request on the same generation and commit runs only the reranked stage
    // over the state Tier 1 already computed — no FTS5, filename, dense,
    // hydration, dedupe, or aggregation work is repeated — and opens no store
    // snapshot at all, so no read transaction exists while it runs (R31).
    if job.options.stop_after.is_none()
        && let Some(reranker) = installed_reranker(inner)
        && let Some((refined, read)) = take_refined_handoff(inner, &handoff_key)
    {
        // Release the outer guard before `run_rerank_only_pass` acquires its
        // own inside `SessionObserver`, so `SessionObserver::emit` actually
        // drops `control.queries` to 0 across `state.push(update)`.
        drop(query_guard);
        return run_rerank_only_pass(inner, job, state, refined, read, &reranker);
    }
    // Open one short-lived snapshot to capture the filter file set and backend
    // metadata, then drop it immediately before any inference can run (R31).
    let (allowed, reader) = {
        inner.session_reads.fetch_add(1, Ordering::Relaxed);
        let snapshot = inner
            .store
            .read_leased(&lease)
            .map_err(|error| SessionError::from_store(&error))?;
        snapshot
            .cancel_with(state.cancel_token())
            .map_err(|error| SessionError::from_store(&error))?;
        let allowed = match &job.filter {
            Some(filter) => Some(
                snapshot
                    .filter_file_set(filter)
                    .map_err(|error| SessionError::from_store(&error))?,
            ),
            None => None,
        };
        let lexical = snapshot
            .lexical()
            .map(|index| index.map(|index| index.descriptor().clone()));
        let filename = snapshot
            .filename()
            .map(|index| index.map(|index| index.descriptor().clone()));
        let vector = snapshot
            .vector(seeky_core::Modality::Text)
            .map(|index| index.map(|index| (index.descriptor().clone(), index.space().clone())));
        (
            allowed,
            LeasedReader {
                store: &inner.store,
                lease: &lease,
                cancel: state.cancel_token(),
                lexical,
                filename,
                vector,
                reads: &inner.session_reads,
                phase: Mutex::new(None),
            },
        )
    };
    let lexical_adapter = reader.lexical_adapter();
    let filename_adapter = reader.filename_adapter();
    let vector_adapter = if has_query_model(inner) {
        reader.vector_adapter()
    } else {
        Ok(None)
    };
    let lexical = lexical_adapter.as_ref().map(|adapter| {
        adapter
            .as_ref()
            .map(|adapter| adapter as &dyn seeky_core::LexicalIndex)
    });
    let filename = filename_adapter.as_ref().map(|adapter| {
        adapter
            .as_ref()
            .map(|adapter| adapter as &dyn seeky_core::FilenameIndex)
    });
    let vector = vector_adapter.as_ref().map(|adapter| {
        adapter
            .as_ref()
            .map(|adapter| adapter as &dyn seeky_core::VectorIndex)
    });
    let params = seeky_search::SearchParameters {
        query: &job.query,
        typing: job.typing,
        query_vector: None,
        usual_difference: None,
        limit: job.limit,
        filter: job.filter.as_ref(),
        filter_support: FilterSupport::FULL,
        allowed_files: allowed.as_ref(),
        first_stage: seeky_search::FirstStage {
            lexical: lexical.map_err(|cause| *cause).into(),
            filename: filename.map_err(|cause| *cause).into(),
            vector: vector.map_err(|cause| *cause).into(),
        },
        hydration: &reader,
        dedupe_hydration: Some(&reader),
        telemetry: job.options.search.telemetry,
    };
    let reranker = reranker_for_pass(inner, &job.ranking);
    let rerank_clock = inner.rerank_clock.read().ok().and_then(|slot| slot.clone());
    let cost_sink = |per_pair_ms: f64| inner.rerank_cost.record(per_pair_ms);
    let wiring = RerankWiring {
        reranker: reranker.as_deref(),
        cache: Some(&inner.rerank_cache),
        per_pair_ms: inner.rerank_cost.for_pass(),
        clock: rerank_clock.as_deref(),
        cost_sink: Some(&cost_sink),
    };
    // WP-4.2: a session analyzes with the same environment as the blocking
    // path, so `ext:`, `in:`, and relative dates resolve here too.
    let environment_sources =
        query_environment(inner, job.utc_offset_minutes, Some(state.cancel_token())).map_err(
            |error| match error {
                EngineError::Storage(error) => SessionError::from_store(&error),
                _ => SessionError::Internal("query environment unavailable"),
            },
        )?;
    let environment = environment_sources.environment();
    // One reading of the query, for the text that the model reads and for the
    // filters that the updates name (SPEC-0002-R77).
    let analysis = seeky_search::analyze(&job.query, &job.ranking.query, &environment);
    let query_vector = OnceLock::new();
    let mut dense = PassDense {
        inner,
        lease: &lease,
        cancel: Some(state.cancel_token()),
        query: &analysis.semantic_text,
        telemetry: job.options.search.telemetry,
        cached: true,
        found: &query_vector,
    };
    let release_phase = || reader.release_phase();
    let mut observer = SessionObserver {
        state: Arc::clone(state),
        job,
        inner,
        started: Instant::now(),
        sequence: 0,
        query_guard: Some(query_guard),
        release_phase: Some(&release_phase),
        typed_filters: analysis.typed_filters.clone(),
        query_vector: &query_vector,
    };
    // Only a pass that can end at `Refined` while a model is installed offers
    // its state to the two-tier handoff (SPEC-0002-R28).
    let mut handoff = SessionHandoffSink {
        inner: Arc::clone(inner),
        key: handoff_key,
        typed_filters: analysis.typed_filters,
        query_vector: &query_vector,
    };
    let handoff_enabled = job.options.stop_after == Some(seeky_core::Emission::Refined)
        && job.ranking.rerank.enabled
        && reranker.is_some();
    // The record of an earlier pass ends here. This pass stores its own, and
    // none when an index did not answer, so that the upgrade never replaces its
    // list and what it lacks with an older one (SPEC-0010-R77).
    if handoff_enabled {
        clear_refined_handoff(inner);
    }
    let mut options = ProgressiveOptions {
        observer: &mut observer,
        dense: &mut dense,
        stop_after: job.options.stop_after,
        started: job.submitted,
        handoff: handoff_enabled
            .then_some(&mut handoff as &mut dyn seeky_search::RefinedHandoffSink),
    };
    seeky_search::search_progressive(
        &params,
        &job.ranking,
        Some(state.cancel_token()),
        &environment,
        &wiring,
        &SnippetWiring::none(),
        &mut options,
    )
    .map_err(SessionError::from)?;
    Ok(())
}

/// Runs only the reranked stage over Tier 1's `Refined` state
/// (SPEC-0002-R28).
///
/// The state carries every passage, group, and ranking the stage reads, so this
/// pass opens no store snapshot, loads no model, and re-runs no retrieval: it
/// emits exactly one update, `Reranked` with `is_final = true`.
fn run_rerank_only_pass(
    inner: &Arc<Inner>,
    job: &SessionJob,
    state: &Arc<SessionState>,
    refined: seeky_search::RefinedState,
    read: ReadOfQuery,
    reranker: &Arc<dyn seeky_core::CrossEncoderReranker>,
) -> std::result::Result<(), SessionError> {
    let _span = tracing::info_span!(
        "search.session.rerank",
        session = state.id().0,
        limit = job.limit
    )
    .entered();
    let query_guard = inner.scheduler.query_guard();
    if let Ok(clock) = inner.clock.read() {
        inner
            .reranker_last_used_ms
            .store(clock.now_ms(), Ordering::Relaxed);
    }
    let rerank_clock = inner.rerank_clock.read().ok().and_then(|slot| slot.clone());
    let cost_sink = |per_pair_ms: f64| inner.rerank_cost.record(per_pair_ms);
    let wiring = RerankWiring {
        reranker: Some(reranker.as_ref()),
        cache: Some(&inner.rerank_cache),
        per_pair_ms: inner.rerank_cost.for_pass(),
        clock: rerank_clock.as_deref(),
        cost_sink: Some(&cost_sink),
    };
    let query_vector = OnceLock::from(read.query_vector);
    let mut observer = SessionObserver {
        state: Arc::clone(state),
        job,
        inner,
        started: Instant::now(),
        sequence: 0,
        query_guard: Some(query_guard),
        release_phase: None,
        typed_filters: read.typed_filters,
        query_vector: &query_vector,
    };
    let mut dense = seeky_search::NoDenseQuery;
    let mut options = ProgressiveOptions {
        observer: &mut observer,
        dense: &mut dense,
        stop_after: None,
        started: job.submitted,
        handoff: None,
    };
    seeky_search::search_reranked_from_refined(
        refined,
        &job.ranking,
        Some(state.cancel_token()),
        &wiring,
        &SnippetWiring::none(),
        &mut options,
    )
    .map_err(SessionError::from)?;
    Ok(())
}

/// The query vector of one pass, for a session and for a blocking call
/// (SPEC-0002-R69). `None` means a search without the semantic channel.
struct PassDense<'a> {
    inner: &'a Arc<Inner>,
    lease: &'a Arc<seeky_store::GenerationLease>,
    cancel: Option<&'a seeky_core::CancelToken>,
    query: &'a str,
    telemetry: bool,
    /// Whether the pass reads and fills the query-embedding cache
    /// (SPEC-0002-R44).
    cached: bool,
    /// Takes what keeps the pass from a query vector, for the update to say
    /// (SPEC-0002-R78).
    found: &'a OnceLock<QueryVector>,
}

impl PassDense<'_> {
    fn is_cancelled(&self) -> bool {
        self.cancel
            .is_some_and(seeky_core::CancelToken::is_cancelled)
    }
}

impl DenseQuerySource for PassDense<'_> {
    fn dense_query(&mut self) -> Option<DenseQuery> {
        if self.is_cancelled() || self.query.trim().is_empty() {
            return None;
        }
        // A missing capability, model, space, or generation is the documented
        // fail-open path: the pass continues lexical-only (SPEC-0002-R35).
        // When assets are installed on disk after a restart (`Provisioning`
        // with `SemanticParity::NotRun`), call `ensure_engine` first so parity
        // runs and transitions Semantic to `Ready` on demand.
        if let Some(link) = provisioning(self.inner) {
            match link.capabilities().state(CapabilityKind::Semantic) {
                CapabilityState::Unavailable | CapabilityState::Failed(_) => return None,
                CapabilityState::Provisioning | CapabilityState::Ready => {}
            }
        }
        if ensure_engine(self.inner).is_err() {
            // Without a model there was nothing to load: that is not a failure.
            if has_query_model(self.inner) {
                let _ = self.found.set(QueryVector::Failed);
            }
            return None;
        }
        if !semantic_ready(self.inner) || self.is_cancelled() {
            return None;
        }
        self.inner.session_reads.fetch_add(1, Ordering::Relaxed);
        let snapshot = self.inner.store.read_leased(self.lease).ok()?;
        if let Some(cancel) = self.cancel {
            snapshot.cancel_with(cancel).ok()?;
        }
        if !dense_space_matches(self.inner, &snapshot) {
            let _ = self.found.set(QueryVector::OtherModel);
            return None;
        }
        if !snapshot.dense_available() {
            return None;
        }
        drop(snapshot);
        let embedder = self.inner.engine.lock().ok()?.clone()?;
        let identity = embedder.descriptor().model_identity();
        let usual_difference = embedder.usual_cosine_range();
        let key = self
            .cached
            .then(|| query_cache_key(embedder.descriptor(), self.query));
        if let Some(vector) = key
            .as_deref()
            .and_then(|key| self.inner.query_cache.lock().ok()?.get(key))
        {
            return Some(DenseQuery {
                vector,
                usual_difference,
                timing: self.telemetry.then_some(QueryEmbeddingTiming {
                    duration_ns: 0,
                    cache_hit: true,
                    model: Some(identity),
                }),
            });
        }
        let turn = self.inner.query_turn.wait();
        // R83: a search that was cancelled while it waited makes no call.
        if self.is_cancelled() {
            return None;
        }
        let started = Instant::now();
        let embedded = embedder.embed_query(self.query);
        drop(turn);
        let Ok(embedded) = embedded else {
            let _ = self.found.set(QueryVector::Failed);
            return None;
        };
        let vector = embedded.values;
        let duration_ns = elapsed_ns(started);
        if let Some(key) = key
            && let Ok(mut cache) = self.inner.query_cache.lock()
        {
            cache.insert(key, vector.clone());
        }
        Some(DenseQuery {
            vector,
            usual_difference,
            timing: self.telemetry.then_some(QueryEmbeddingTiming {
                duration_ns,
                cache_hit: false,
                model: Some(identity),
            }),
        })
    }
}

/// The cache key: active vector-space identity plus a digest of the query.
///
/// The plaintext query never enters the cache (SPEC-0002-R44).
fn query_cache_key(descriptor: &seeky_core::ActiveModelDescriptor, query: &str) -> String {
    format!(
        "{}|{}|{}|{}",
        descriptor.space_id.as_deref().unwrap_or_default(),
        descriptor.sha256,
        descriptor.variant_id,
        seeky_core::sha256_hex_bytes(query.as_bytes()),
    )
}

/// Turn each emitted payload into the session's wire update and hand it off.
struct SessionObserver<'a> {
    state: Arc<SessionState>,
    job: &'a SessionJob,
    inner: &'a Arc<Inner>,
    started: Instant,
    sequence: u32,
    /// Held while actively computing stages so background indexing yields to
    /// search, but released across `state.push()` so a stalled consumer can
    /// never block indexing writes (SPEC-0002-R31).
    query_guard: Option<crate::indexing::QueryGuard>,
    /// Drops the pass's phase read snapshot at every emission boundary, so no
    /// read transaction is open across the next inference call or while this
    /// update is undelivered (SPEC-0002-R31).
    release_phase: Option<&'a dyn Fn()>,
    /// The filters read in this query; every update names them.
    typed_filters: Vec<TypedFilter>,
    query_vector: &'a OnceLock<QueryVector>,
}

impl SessionObserver<'_> {
    /// What the final list `payload` says of the search by meaning
    /// (SPEC-0002-R78). The counts of the store are kept, not made here.
    fn missing_meaning(&self, payload: &EmissionPayload) -> Option<MissingMeaning> {
        // A budget that ends before `Hybrid` ends with `Instant`.
        if payload.emission == seeky_core::Emission::Instant
            || self.job.ranking.candidate.dense == 0
        {
            return None;
        }
        let capability = provisioning(self.inner)
            .map(|link| link.capabilities().state(CapabilityKind::Semantic).clone());
        let vectors_unanswered = payload.events.iter().any(|event| {
            matches!(
                event,
                seeky_core::RankingEvent::Degraded {
                    reason: seeky_core::DegradeReason::NoVectors,
                    ..
                }
            )
        });
        Meaning {
            capability: capability.as_ref(),
            query: self.query_vector.get().copied().unwrap_or_default(),
            vectors_unanswered,
            has_model: has_query_model(self.inner),
        }
        .missing(|| self.inner.store.root_coverage().unwrap_or_default())
    }
}

impl EmissionObserver for SessionObserver<'_> {
    fn emit(&mut self, mut payload: EmissionPayload) -> bool {
        // The phase is over: release its snapshot before this update can be
        // delivered and before the next stage may run inference (R31).
        if let Some(release) = self.release_phase {
            release();
        }
        fill_no_text_reasons(
            &self.inner.store,
            &mut payload.hits,
            Some(self.state.cancel_token()),
        );
        let meaning = payload
            .is_final
            .then(|| self.missing_meaning(&payload))
            .flatten();
        let elapsed_ns = self.started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        let snippets: Vec<HitSnippet> = payload
            .hits
            .iter()
            .enumerate()
            .filter_map(|(index, hit)| {
                let snippet = payload.snippets.get(index)?.as_ref()?;
                (!hit.snippet.is_empty()).then(|| HitSnippet::project(index, snippet))
            })
            .collect();
        let telemetry = self.job.options.search.telemetry.then(|| SearchTelemetry {
            schema_version: SearchTelemetry::SCHEMA_VERSION,
            delivery_stage: delivery_stage(payload.emission),
            total_ns: elapsed_ns,
            query_embedding: payload.query_embedding,
            stages: payload.stages,
            results_requested: self.job.limit,
            results_returned: payload.hits.len(),
        });
        let backend = if payload.semantic_used && self.job.backend == "BM25" {
            self.inner
                .engine
                .lock()
                .ok()
                .and_then(|slot| {
                    slot.as_ref()
                        .map(|engine| engine.descriptor().provider.label().to_ascii_uppercase())
                })
                .unwrap_or_else(|| self.job.backend.clone())
        } else {
            self.job.backend.clone()
        };
        let reasons = payload.reasons;
        let update = SearchUpdate {
            session_id: self.job.id,
            stage: payload.emission,
            sequence: self.sequence,
            is_final: payload.is_final,
            response: SearchResponse {
                hits: payload.hits,
                backend,
                semantic_used: payload.semantic_used,
                took_ms: elapsed_ns / 1_000_000,
            },
            snippets,
            marks: payload.marks,
            typed_filters: self.typed_filters.clone(),
            meaning,
            words: reasons.words,
            why: reasons.why,
            no_word: payload.is_final.then_some(reasons.no_word),
            events: payload.events,
            depth: payload.depth,
            filter: payload.filter,
            telemetry,
            capabilities: capabilities_of(self.inner),
            elapsed_ns,
            config_version: self.job.ranking.version,
            config_hash: self.job.ranking.config_hash(),
        };
        let is_final = update.is_final;
        self.sequence = self.sequence.saturating_add(1);
        drop(self.query_guard.take());
        let pushed = self.state.push(update);
        if pushed && !is_final {
            self.query_guard = Some(self.inner.scheduler.query_guard());
        }
        pushed
    }
}

/// The telemetry delivery stage of one emission.
fn delivery_stage(emission: seeky_core::Emission) -> DeliveryStage {
    match emission {
        seeky_core::Emission::Instant => DeliveryStage::Instant,
        seeky_core::Emission::Hybrid => DeliveryStage::Hybrid,
        seeky_core::Emission::Refined => DeliveryStage::Refined,
        seeky_core::Emission::Reranked => DeliveryStage::Reranked,
    }
}

/// Coalesces one batch of watcher events per path and pairs renames
/// (SPEC-0007-R52). Events are applied in arrival order, so pairing sees the
/// backends' ordering: Windows reports a rename as an adjacent `From` then
/// `To` without a tracker, inotify as `From`/`To` with a cookie tracker and
/// then a `Both`, FSEvents as unpaired single-path `Any` events.
#[derive(Default)]
struct WatchCoalescer {
    changes: HashMap<(String, PathBuf), ChangeKind>,
    /// Unpaired rename sources in arrival order: root, path, tracker, and the
    /// origin when the source is itself the destination of an earlier rename.
    sources: Vec<(String, PathBuf, Option<usize>, Option<PathBuf>)>,
    /// Paired renames by source: `(root, from) -> to`.
    paired: HashMap<(String, PathBuf), PathBuf>,
}

impl WatchCoalescer {
    /// A plain event on `path` breaks any pairing through it: the pair falls
    /// back to a removal of the source and a create of the destination.
    fn touch(&mut self, root: &str, path: &Path) {
        let key = (root.to_string(), path.to_path_buf());
        match self.changes.get(&key).cloned() {
            Some(ChangeKind::Rename { from }) => {
                self.paired.remove(&(root.to_string(), from.clone()));
                self.changes
                    .insert((root.to_string(), from), ChangeKind::Remove);
            }
            Some(ChangeKind::MovedAway) => {
                if let Some(to) = self.paired.remove(&key) {
                    self.changes.insert(
                        (root.to_string(), to),
                        ChangeKind::Upsert { scan_dir: true },
                    );
                }
            }
            _ => {}
        }
        self.sources
            .retain(|(source_root, source, _, _)| !(source_root == root && source == path));
    }

    fn upsert(&mut self, root: &str, path: &Path, scan_dir: bool) {
        self.touch(root, path);
        let key = (root.to_string(), path.to_path_buf());
        let merged = match self.changes.get(&key) {
            Some(ChangeKind::Upsert { scan_dir: previous }) => ChangeKind::Upsert {
                scan_dir: *previous || scan_dir,
            },
            _ => ChangeKind::Upsert { scan_dir },
        };
        self.changes.insert(key, merged);
    }

    fn remove(&mut self, root: &str, path: &Path) {
        self.touch(root, path);
        self.changes
            .insert((root.to_string(), path.to_path_buf()), ChangeKind::Remove);
    }

    /// `path` was renamed away; it stays a removal unless a `To` pairs it.
    fn rename_from(&mut self, root: &str, path: &Path, tracker: Option<usize>) {
        let key = (root.to_string(), path.to_path_buf());
        // A source that is itself a rename destination continues a chain
        // (A -> B -> C becomes A -> C); B is then only removed.
        let origin = match self.changes.get(&key) {
            Some(ChangeKind::Rename { from }) => Some(from.clone()),
            _ => None,
        };
        if let Some(origin) = &origin {
            self.paired.remove(&(root.to_string(), origin.clone()));
        } else {
            self.touch(root, path);
        }
        self.changes.insert(key, ChangeKind::Remove);
        self.sources
            .push((root.to_string(), path.to_path_buf(), tracker, origin));
    }

    /// `path` is a rename destination: pair it with the newest unpaired
    /// source of the same root whose tracker agrees, or treat it as a create.
    fn rename_to(&mut self, root: &str, path: &Path, tracker: Option<usize>) {
        let position = self
            .sources
            .iter()
            .rposition(|(source_root, _, source_tracker, _)| {
                source_root == root
                    && (tracker.is_none() || source_tracker.is_none() || *source_tracker == tracker)
            });
        let Some(position) = position else {
            self.upsert(root, path, true);
            return;
        };
        let (_, source, _, origin) = self.sources.remove(position);
        let from = origin.unwrap_or(source);
        self.pair(root, &from, path);
    }

    /// One event naming both paths (`Both`, or `Any`/`Other` with two).
    fn rename_both(&mut self, root: &str, from: &Path, to: &Path) {
        if self.paired.get(&(root.to_string(), from.to_path_buf())) == Some(&to.to_path_buf()) {
            return; // inotify's `Both` after its `From`/`To` pair
        }
        let key = (root.to_string(), from.to_path_buf());
        let origin = match self.changes.get(&key) {
            Some(ChangeKind::Rename { from: origin }) => Some(origin.clone()),
            _ => None,
        };
        match origin {
            Some(origin) => {
                self.paired.remove(&(root.to_string(), origin.clone()));
                self.changes.insert(key, ChangeKind::Remove);
                self.pair(root, &origin, to);
            }
            None => {
                self.touch(root, from);
                self.pair(root, from, to);
            }
        }
    }

    fn pair(&mut self, root: &str, from: &Path, to: &Path) {
        if from == to {
            self.upsert(root, to, true);
            return;
        }
        self.touch(root, to);
        self.changes.insert(
            (root.to_string(), to.to_path_buf()),
            ChangeKind::Rename {
                from: from.to_path_buf(),
            },
        );
        self.changes.insert(
            (root.to_string(), from.to_path_buf()),
            ChangeKind::MovedAway,
        );
        self.paired
            .insert((root.to_string(), from.to_path_buf()), to.to_path_buf());
    }

    fn finish(mut self) -> Vec<WatchChange> {
        // A chained source left unpaired: its origin was renamed away and is
        // gone too.
        for (root, _, _, origin) in std::mem::take(&mut self.sources) {
            if let Some(origin) = origin {
                self.changes.insert((root, origin), ChangeKind::Remove);
            }
        }
        let mut changes: Vec<WatchChange> = self
            .changes
            .into_iter()
            .filter(|(_, kind)| *kind != ChangeKind::MovedAway)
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
        changes
    }
}

/// The changes, typed watcher errors, and rescan roots of one batch.
type CollectedWatch = (Vec<WatchChange>, Vec<(String, notify::Error)>, Vec<String>);

fn collect_watch_changes(messages: Vec<WatchMessage>) -> CollectedWatch {
    let mut coalescer = WatchCoalescer::default();
    let mut errors = Vec::new();
    let mut rescans: Vec<String> = Vec::new();
    for message in messages {
        match message {
            WatchMessage::Error { root_id, error } => {
                errors.push((root_id, error));
            }
            WatchMessage::Shutdown | WatchMessage::Barrier(_) => {}
            // SPEC-0007-R63: lost events (queue overflow, ERROR_NOTIFY_ENUM_DIR,
            // MustScanSubDirs) are a reconcile of the root, not an update.
            WatchMessage::Fs { root_id, event, .. } if event.need_rescan() => {
                if !rescans.contains(&root_id) {
                    rescans.push(root_id);
                }
            }
            WatchMessage::Fs { root_id, event, .. } => {
                let root = root_id.as_str();
                let tracker = event.attrs.tracker();
                match &event.kind {
                    EventKind::Access(_) => {}
                    EventKind::Create(_) => {
                        for path in &event.paths {
                            coalescer.upsert(root, path, true);
                        }
                    }
                    EventKind::Remove(_) => {
                        for path in &event.paths {
                            coalescer.remove(root, path);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                        for path in &event.paths {
                            coalescer.rename_from(root, path, tracker);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                        for path in &event.paths {
                            coalescer.rename_to(root, path, tracker);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(
                        RenameMode::Both | RenameMode::Any | RenameMode::Other,
                    )) if event.paths.len() >= 2 => {
                        let from = &event.paths[0];
                        for to in event.paths.iter().skip(1) {
                            coalescer.rename_both(root, from, to);
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::Any | RenameMode::Other)) => {
                        for path in &event.paths {
                            if path.exists() {
                                coalescer.upsert(root, path, true);
                            } else {
                                coalescer.remove(root, path);
                            }
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(_)) => {
                        for path in &event.paths {
                            coalescer.upsert(root, path, true);
                        }
                    }
                    EventKind::Modify(_) | EventKind::Any | EventKind::Other => {
                        for path in &event.paths {
                            coalescer.upsert(root, path, false);
                        }
                    }
                }
            }
        }
    }
    (coalescer.finish(), errors, rescans)
}

/// How one paired rename reaches the scheduler (SPEC-0007-R52).
#[derive(Debug, PartialEq, Eq)]
enum RenameMapping {
    /// A rename from this root-relative source path.
    Renamed(seeky_core::RelPath),
    /// The destination is ignored or gone: only the source leaves the index.
    RemoveSource(seeky_core::RelPath),
    /// The source was never indexable: the destination is a create.
    Create,
    /// Neither endpoint is indexable.
    Nothing,
}

/// Each endpoint is checked on its own, so a rename into an ignored path
/// still removes the source, and one out of an ignored path is a create.
fn rename_event(
    root_path: &Path,
    exclusions: &RootExclusions,
    from: &Path,
    to: &Path,
) -> RenameMapping {
    let from_rel = indexer::relative_rel_path(root_path, from);
    let to_rel = indexer::relative_rel_path(root_path, to);
    let from_ok =
        from_rel.is_safe_root_relative() && !exclusions.excludes(from_rel.as_str(), false);
    let to_ok = to_rel.is_safe_root_relative()
        && !exclusions.excludes(to_rel.as_str(), false)
        && !indexer::is_hidden_under(root_path, to);
    match (from_ok, to_ok) {
        (true, true) => {
            let mut path = root_path.to_path_buf();
            path.extend(to_rel.as_str().split('/'));
            let leaves = match indexer::local_metadata(root_path, &path) {
                Ok(metadata) => exclusions.excludes(to_rel.as_str(), metadata.is_dir()),
                Err(error) => indexer::is_gone(&error),
            };
            if leaves {
                RenameMapping::RemoveSource(from_rel)
            } else {
                RenameMapping::Renamed(from_rel)
            }
        }
        (true, false) => RenameMapping::RemoveSource(from_rel),
        (false, true) => RenameMapping::Create,
        (false, false) => RenameMapping::Nothing,
    }
}

/// SPEC-0007-R52: pair a removal in one root with a new file in another
/// root of the same batch when exactly one candidate on each side shares the
/// file name and the new file's signature equals the removed row's stored
/// one. Paired events leave `events` and come back as moves; everything else
/// stays a removal plus a create. Folders are never paired.
fn pair_cross_root_moves(
    state: &Inner,
    events: &mut Vec<FileChangeEvent>,
    roots: &HashMap<String, Option<Root>>,
) -> Result<Vec<crate::indexing::CrossRootMove>> {
    let name_of = |rel_path: &seeky_core::RelPath| {
        rel_path
            .as_str()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let mut removed: HashMap<String, Vec<usize>> = HashMap::new();
    let mut created: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        match event.kind {
            IndexChangeKind::Removed => removed.entry(name_of(&event.rel_path)).or_default(),
            IndexChangeKind::Created | IndexChangeKind::Modified => {
                created.entry(name_of(&event.rel_path)).or_default()
            }
            IndexChangeKind::Renamed { .. } => continue,
        }
        .push(index);
    }
    let mut paired = Vec::new();
    for (name, sources) in &removed {
        let ([source], Some([target])) = (sources.as_slice(), created.get(name).map(Vec::as_slice))
        else {
            continue;
        };
        let (source, target) = (&events[*source], &events[*target]);
        if source.root_id == target.root_id {
            continue;
        }
        let (Some(Some(from_root)), Some(Some(to_root))) =
            (roots.get(&source.root_id), roots.get(&target.root_id))
        else {
            continue;
        };
        let to_root_path = Path::new(&to_root.path);
        let mut to_path = to_root_path.to_path_buf();
        to_path.extend(target.rel_path.as_str().split('/'));
        let Ok(metadata) = indexer::local_metadata(to_root_path, &to_path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let mut from_path = PathBuf::from(&from_root.path);
        from_path.extend(source.rel_path.as_str().split('/'));
        let stored = state.store.read()?.document_signature(&from_path)?;
        if stored != Some(seeky_core::FileSignature::from_metadata(&metadata)) {
            continue;
        }
        paired.push((sources[0], created[name][0]));
    }
    let mut moves = Vec::with_capacity(paired.len());
    let mut taken = std::collections::HashSet::new();
    for (source, target) in paired {
        taken.insert(source);
        taken.insert(target);
        moves.push(crate::indexing::CrossRootMove {
            from_root: events[source].root_id.clone(),
            from: events[source].rel_path.clone(),
            to_root: events[target].root_id.clone(),
            to: events[target].rel_path.clone(),
            observed_at_ms: events[target].observed_at_ms,
        });
    }
    if !taken.is_empty() {
        let mut index = 0;
        events.retain(|_| {
            let keep = !taken.contains(&index);
            index += 1;
            keep
        });
    }
    Ok(moves)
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
    let pending = state.watcher.queue.waiting();
    let (changes, watch_errors, rescans) = collect_watch_changes(messages);
    tracing::Span::current().record("changes", changes.len());
    // ADR-0092 §2: a watcher error is a typed watcher issue of its root, never
    // an indexing error; only a class that loses events reconciles, and only
    // its own root.
    for (root_id, error) in watch_errors {
        let root = state.store.read()?.get_root(&root_id)?;
        let Some(root) = root else {
            continue;
        };
        if !root.watch_enabled {
            continue;
        }
        let exclusions = state.scheduler.exclusions().root(&root.id);
        let class = classify(&error, Path::new(&root.path), &exclusions, false);
        note_watch_failure(state, &root.id, &root.path, class);
    }
    for root_id in &rescans {
        if state.watcher.throttle("watcher.rescan", root_id) {
            crate::diagnostics::watcher_rescan(root_id);
        }
        state
            .scheduler
            .start_reconcile(crate::indexing::ReconcileScope::Root(root_id.clone()));
    }
    if changes.is_empty() {
        return Ok(());
    }

    let now = crate::indexing::now_ms();
    let mut events = Vec::with_capacity(changes.len());
    let mut roots: HashMap<String, Option<Root>> = HashMap::new();
    // One set for the batch.
    let excluded = state.scheduler.exclusions();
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
        let exclusions = excluded.root(&root.id);
        let kind = match change.kind {
            ChangeKind::Rename { from } => {
                match rename_event(root_path, &exclusions, &from, &change.path) {
                    RenameMapping::Renamed(from) => {
                        events.push(FileChangeEvent {
                            root_id: change.root_id.clone(),
                            rel_path: indexer::relative_rel_path(root_path, &change.path),
                            kind: IndexChangeKind::Renamed { from },
                            observed_at_ms: now,
                            file_key: None,
                        });
                        continue;
                    }
                    RenameMapping::RemoveSource(from) => {
                        events.push(FileChangeEvent {
                            root_id: change.root_id.clone(),
                            rel_path: from,
                            kind: IndexChangeKind::Removed,
                            observed_at_ms: now,
                            file_key: None,
                        });
                        continue;
                    }
                    RenameMapping::Create => ChangeKind::Upsert { scan_dir: true },
                    RenameMapping::Nothing => continue,
                }
            }
            ChangeKind::MovedAway => continue,
            other => other,
        };
        if exclusions.excludes_path(root_path, &change.path, false) {
            continue;
        }
        match kind {
            ChangeKind::Rename { .. } | ChangeKind::MovedAway => {}
            ChangeKind::Remove => events.push(FileChangeEvent {
                root_id: change.root_id.clone(),
                rel_path: indexer::relative_rel_path(root_path, &change.path),
                kind: IndexChangeKind::Removed,
                observed_at_ms: now,
                file_key: None,
            }),
            ChangeKind::Upsert { scan_dir } => {
                let rel_path = indexer::relative_rel_path(root_path, &change.path);
                if !rel_path.is_safe_root_relative() {
                    continue;
                }
                let mut path = root_path.to_path_buf();
                path.extend(rel_path.as_str().split('/'));
                if indexer::is_hidden_under(root_path, &path) {
                    continue;
                }
                if indexer::local_metadata(root_path, &path).is_ok_and(|metadata| metadata.is_dir())
                {
                    if scan_dir && !exclusions.excludes(rel_path.as_str(), true) {
                        for file in indexer::scan_root(root_path, &path, &exclusions) {
                            events.push(FileChangeEvent {
                                root_id: change.root_id.clone(),
                                rel_path: indexer::relative_rel_path(root_path, &file),
                                kind: IndexChangeKind::Modified,
                                observed_at_ms: now,
                                file_key: None,
                            });
                        }
                    }
                } else if indexer::is_supported_file(&path) {
                    events.push(FileChangeEvent {
                        root_id: change.root_id.clone(),
                        rel_path,
                        kind: IndexChangeKind::Modified,
                        observed_at_ms: now,
                        file_key: None,
                    });
                }
            }
        }
    }
    let moves = pair_cross_root_moves(state, &mut events, &roots)?;
    for change in moves {
        state.scheduler.submit_move(change);
    }
    // The walks that were just asked for find what arrived or changed.
    events.retain(|event| {
        !rescans.contains(&event.root_id)
            || !matches!(
                event.kind,
                IndexChangeKind::Created | IndexChangeKind::Modified
            )
    });
    state.scheduler.submit_batch(&events);
    update_health(state, |health| {
        health.pending = pending;
        crate::health::clear_indexing_kind(
            &mut health.issues,
            seeky_core::HealthIssueKind::StoreFailed,
        );
    });
    Ok(())
}

/// A typed label for the v1 summary; never user text (SPEC-0007-R39).
fn indexer_error_label(error: &IndexerError) -> String {
    match error {
        IndexerError::InstanceBusy => "instance busy".to_string(),
        IndexerError::ModeRejected => "mode rejected".to_string(),
        IndexerError::InvalidScope => "invalid scope".to_string(),
        IndexerError::InvalidRelPath => "invalid relative path".to_string(),
        IndexerError::ExclusionsUnreadable => "exclusions unreadable".to_string(),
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
        .spawn(move || supervise_watch_worker(&state, &receiver))
        .map_err(Into::into)
}

/// Run the watch worker, restarting it after a panic (ADR-0092 §7): log it,
/// reconcile every root, and resume after a capped backoff, keeping the
/// messages that arrive meanwhile. Shutdown is never followed by a restart.
fn supervise_watch_worker(state: &Inner, receiver: &Receiver<WatchMessage>) {
    let mut carry = Vec::new();
    let mut recovering = false;
    let mut consecutive = 0_u32;
    loop {
        let batch = std::mem::take(&mut carry);
        let started = Instant::now();
        let run = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_watch_worker(state, receiver, batch, recovering);
        }));
        if run.is_ok() || state.watcher.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        if started.elapsed() > Duration::from_secs(60) {
            consecutive = 0;
        }
        let delay = backoff(&WORKER_RESTART_BACKOFF, consecutive);
        consecutive = consecutive.saturating_add(1);
        let restarts = state
            .watcher
            .worker_restarts
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        crate::diagnostics::watcher_worker_restarted(
            restarts,
            u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
        );
        let now_unix = state.watcher.now_unix_s();
        update_health(state, |health| {
            crate::health::set_watcher_issue(
                &mut health.issues,
                seeky_core::HealthIssueKind::Internal,
                None,
                None,
                now_unix,
                None,
            );
        });
        // The batch in flight is lost: the index catches up.
        state
            .scheduler
            .start_reconcile(crate::indexing::ReconcileScope::All);
        let deadline = Instant::now() + delay;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match receiver.recv_timeout(deadline - now) {
                Ok(WatchMessage::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(message) => carry.push(message),
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
        recovering = true;
    }
}

/// How long the worker may block before recovery work is due.
fn watch_wait(state: &Inner, recovering: bool) -> Option<Duration> {
    let now = state.watcher.now();
    let next = state
        .watcher
        .recovery()
        .next_deadline()
        .map(|at| at.saturating_duration_since(now));
    let recovering = recovering.then_some(Duration::from_secs(1));
    match (next, recovering) {
        (Some(next), Some(recovering)) => Some(next.min(recovering)),
        (next, recovering) => next.or(recovering),
    }
}

/// A restarted worker is healthy again: clear the worker's issue.
fn watch_worker_recovered(state: &Inner) {
    update_health(state, |health| {
        crate::health::clear_watcher_issue(&mut health.issues, None);
    });
    crate::diagnostics::watcher_recovered("worker", "internal");
}

/// A batch of watched changes could not be applied: an indexing-domain
/// store issue, never a watcher one (ADR-0092 §2).
fn note_watch_batch_failure(state: &Inner, error: &EngineError) {
    tracing::warn!(
        event = "watcher.batch_failed",
        error_kind = crate::diagnostics::error_kind(error),
        "applying watched changes failed"
    );
    let now_unix = state.watcher.now_unix_s();
    update_health(state, |health| {
        health.indexing = false;
        crate::health::raise(
            &mut health.issues,
            crate::health::IssueInput {
                domain: seeky_core::HealthIssueDomain::Indexing,
                kind: seeky_core::HealthIssueKind::StoreFailed,
                root_id: None,
                root_path: None,
                now_unix_s: now_unix,
                retry_at_unix_s: None,
            },
        );
    });
}

/// The folders that a batch has messages of.
fn watched_roots(messages: &[WatchMessage]) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    for message in messages {
        if let WatchMessage::Fs { root_id, .. } | WatchMessage::Error { root_id, .. } = message
            && !roots.contains(root_id)
        {
            roots.push(root_id.clone());
        }
    }
    roots
}

fn apply_watch_batch(state: &Inner, messages: Vec<WatchMessage>) -> Result<()> {
    if state.watcher.fail_next_batch.swap(false, Ordering::SeqCst) {
        return Err(internal!("synthetic watch batch failure (test hook)"));
    }
    process_watch_batch(state, messages)
}

/// The watch worker: debounce events into batches (ADR-0005), apply them,
/// and run the recovery work that is due (ADR-0092 §3, §4).
fn run_watch_worker(
    state: &Inner,
    receiver: &Receiver<WatchMessage>,
    carry: Vec<WatchMessage>,
    recovering: bool,
) {
    let mut carry = carry;
    let mut recovering = recovering;
    loop {
        let mut messages = std::mem::take(&mut carry);
        if messages.is_empty() {
            let received = match watch_wait(state, recovering) {
                Some(wait) => receiver.recv_timeout(wait),
                None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(message) => messages.push(message),
                Err(RecvTimeoutError::Timeout) => {
                    if recovering {
                        watch_worker_recovered(state);
                        recovering = false;
                    }
                    service_watchers(state);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        let ends_batch = |message: &WatchMessage| {
            matches!(message, WatchMessage::Barrier(_) | WatchMessage::Shutdown)
        };
        let mut ended = messages.iter().any(ends_batch);
        let deadline = Instant::now() + Duration::from_millis(600);
        while !ended {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match receiver.recv_timeout(deadline - now) {
                Ok(message) => {
                    ended = ends_batch(&message);
                    messages.push(message);
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if messages
            .iter()
            .any(|message| matches!(message, WatchMessage::Shutdown))
        {
            return;
        }
        let mut barriers = Vec::new();
        messages.retain(|message| {
            if let WatchMessage::Barrier(ack) = message {
                barriers.push(ack.clone());
                false
            } else {
                true
            }
        });
        let roots = watched_roots(&messages);
        let applied = messages.is_empty()
            || match apply_watch_batch(state, messages) {
                Ok(()) => true,
                Err(err) => {
                    note_watch_batch_failure(state, &err);
                    // The changes of the batch are lost: its folders are walked
                    // by `service_watchers` below.
                    let now = state.watcher.now();
                    let mut recovery = state.watcher.recovery();
                    for root_id in &roots {
                        recovery.owe_walk(root_id, now);
                    }
                    false
                }
            };
        if applied && recovering {
            watch_worker_recovered(state);
            recovering = false;
        }
        service_watchers(state);
        for ack in barriers {
            let _ = ack.send(());
        }
        if state.watcher.panic_next_batch.swap(false, Ordering::SeqCst) {
            std::panic::panic_any("synthetic watch worker panic (test hook)");
        }
    }
}

fn not_installed_routing(role: seeky_core::ComponentRole) -> seeky_core::ComponentRoutingEntry {
    seeky_core::ComponentRoutingEntry {
        role,
        status: seeky_core::ComponentStatus::NotInstalled,
        model_id: None,
        variant_id: None,
        provider: None,
        gpu_device: None,
    }
}

fn provider_id_for_kind(kind: ProviderKind) -> ProviderId {
    match kind {
        ProviderKind::Cpu => ProviderId::cpu(),
        other => ProviderId {
            kind: other,
            supplier: EpSupplier::Native,
            device_index: 0,
        },
    }
}

fn decision_provider_for(decision: &SessionDecision, workload: Workload) -> ProviderId {
    if let Some((_, selection)) = decision
        .selections
        .iter()
        .find(|(entry_workload, _)| *entry_workload == workload)
    {
        return selection.chosen;
    }
    let policy = match workload {
        Workload::Indexing => decision.indexing_policy.unwrap_or(decision.policy),
        Workload::Query => decision.policy,
    };
    match policy {
        ProviderPolicy::Auto => ProviderId::cpu(),
        ProviderPolicy::Explicit(kind) => provider_id_for_kind(kind),
    }
}

fn resolve_gpu_for_provider(
    provider: ProviderId,
    gpus: &[seeky_core::GpuInfo],
) -> Option<seeky_core::GpuInfo> {
    // Dawn's adapter indices cannot identify entries in the OS inventory.
    match gpus {
        [gpu] if provider.kind == ProviderKind::WebGpu && provider.device_index == 0 => {
            Some(gpu.clone())
        }
        _ => None,
    }
}

fn attach_benchmark_context(
    report: &mut seeky_core::ProviderBenchmarkReport,
    gpus: &[seeky_core::GpuInfo],
    routing: Vec<seeky_core::ComponentRoutingEntry>,
) {
    report.gpu_device = if report.components.iter().any(|entry| entry.webgpu.is_some()) {
        resolve_gpu_for_provider(provider_id_for_kind(ProviderKind::WebGpu), gpus)
    } else {
        None
    };
    report.routing = routing;
}

mod ocr_measurement;
mod ocr_update;
pub use ocr_update::OcrUpdate;

#[cfg(test)]
mod exit_tests;

#[cfg(test)]
mod measurement_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexing::outcome_label;
    use notify::event::{CreateKind, RemoveKind};
    use seeky_core::{OcrFailure, OcrFileOutcome, OcrUnavailableReason};

    #[test]
    fn every_recorded_outcome_has_one_reason() {
        // SPEC-0002-R71, section 10.5.10.
        use NoTextReason as Reason;
        let reason = |job, recognition: Option<OcrFileOutcome>, class, pages_left| {
            let record = NoTextRecord {
                job,
                recognition: recognition.map(|outcome| outcome_label(outcome).to_string()),
                pages_left,
            };
            no_text_reason(&record, class)
        };
        let outcomes = [
            OcrFileOutcome::TextOnly,
            OcrFileOutcome::Ocred { pages: 1 },
            OcrFileOutcome::PartialOcred {
                pages: 1,
                pages_skipped: 1,
            },
            OcrFileOutcome::ImageOnly,
            OcrFileOutcome::Unavailable {
                reason: OcrUnavailableReason::Disabled,
            },
            OcrFileOutcome::Failed {
                reason: OcrFailure::Render,
            },
        ];
        for class in [None, Some(FileClass::Document), Some(FileClass::Image)] {
            assert_eq!(reason(None, None, class, false), None);
            for job in JobErrorKind::ALL {
                let expected = match job {
                    JobErrorKind::Empty if class == Some(FileClass::Image) => {
                        Reason::PictureTooSmall
                    }
                    JobErrorKind::Empty => Reason::Empty,
                    // Before any recognition.
                    JobErrorKind::ImageOnly => Reason::NotRecognized,
                    JobErrorKind::Encrypted => Reason::Password,
                    JobErrorKind::TooLarge | JobErrorKind::MemoryLimit | JobErrorKind::Timeout => {
                        Reason::TooLarge
                    }
                    JobErrorKind::Corrupt | JobErrorKind::Panic => Reason::Damaged,
                    JobErrorKind::Unsupported | JobErrorKind::Binary => Reason::Unsupported,
                    JobErrorKind::PermissionDenied
                    | JobErrorKind::Vanished
                    | JobErrorKind::Io
                    | JobErrorKind::Busy
                    | JobErrorKind::ModelUnavailable
                    | JobErrorKind::Store
                    | JobErrorKind::Inference => Reason::NotRead,
                };
                assert_eq!(reason(Some(job), None, class, false), Some(expected));
            }
        }
        for outcome in outcomes {
            let (ended, left) = match outcome {
                OcrFileOutcome::TextOnly | OcrFileOutcome::Ocred { .. } => {
                    (Reason::NoTextFound, Reason::NoTextFound)
                }
                OcrFileOutcome::PartialOcred { .. } => (Reason::NoTextFound, Reason::NotRecognized),
                OcrFileOutcome::ImageOnly | OcrFileOutcome::Unavailable { .. } => {
                    (Reason::NotRecognized, Reason::NotRecognized)
                }
                OcrFileOutcome::Failed { .. } => {
                    (Reason::RecognitionFailed, Reason::RecognitionFailed)
                }
            };
            let job = Some(JobErrorKind::ImageOnly);
            assert_eq!(reason(job, Some(outcome), None, false), Some(ended));
            assert_eq!(reason(job, Some(outcome), None, true), Some(left));
        }
    }

    /// Captured log output plus the buffer it wrote into.
    #[derive(Clone, Default)]
    struct CapturedLog(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLog {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log buffer").extend_from_slice(buffer);
            Ok(buffer.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl CapturedLog {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().expect("log buffer").clone()).expect("utf8 log")
        }
    }

    // SPEC-0013-R47, ADR-0073 decision 4: a first-run WebGPU failure is a typed
    // refusal record that names the provisioner's stable token and nothing a
    // user could not share, and it never escalates to an error.
    #[test]
    fn webgpu_failure_is_a_typed_refusal_and_keeps_the_cpu_set() {
        let captured = CapturedLog::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let error = seeky_provision::ProvisionError::ChecksumMismatch {
            asset: seeky_core::AssetId("ep/webgpu/0.6.0-windows-x64".to_owned()),
            role: seeky_core::FileRole::RuntimeLib,
        };
        tracing::subscriber::with_default(subscriber, || log_webgpu_refusal(&error));
        let text = captured.text();
        assert!(
            text.contains("first_run.webgpu_refused"),
            "the refusal is recorded: {text}"
        );
        assert!(
            text.contains(&format!("reason={}", error.kind().as_str()))
                || text.contains(error.kind().as_str()),
            "the record carries the typed reason: {text}"
        );
        assert!(
            !text.contains("C:\\") && !text.contains("/home/"),
            "the record carries no path: {text}"
        );
    }

    /// A per-test directory under the process temp directory; the caller removes
    /// it. Extends `tag` so two tests in this module never share one.
    fn scratch_dir(tag: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("seeky-engine-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("scratch dir");
        directory
    }

    // SPEC-0017-R17, SPEC-0007-R63: one WARN per transition into a degraded
    // state, debug for repeats and ignored errors, and never a path.
    #[test]
    fn watcher_issue_logs_once_without_paths() {
        use crate::diagnostics::capture::{capture, named};
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = scratch_dir("watch-log-once");
        let folder = dir.join("private-folder-name");
        std::fs::create_dir_all(&folder).expect("folder");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).expect("engine");
        let root = engine.add_root(&folder).expect("root");
        let events = capture(|| {
            for _ in 0..3 {
                note_watch_failure(
                    &engine.inner,
                    &root.id,
                    &root.path,
                    WatchErrorClass::ResourceLimit,
                );
            }
            note_watch_failure(&engine.inner, &root.id, &root.path, WatchErrorClass::Benign);
            note_watch_recovered(&engine.inner, &root.id);
        });
        let warned = named(&events, "watcher.state_changed");
        assert_eq!(warned.len(), 1, "one WARN per transition");
        assert_eq!(warned[0].level, tracing::Level::WARN);
        assert_eq!(warned[0].get("root"), Some(root.id.as_str()));
        assert_eq!(warned[0].get("kind"), Some("resource_limit"));
        assert_eq!(named(&events, "watcher.error_repeated").len(), 2);
        assert_eq!(named(&events, "watcher.error_ignored").len(), 1);
        assert_eq!(named(&events, "watcher.recovered").len(), 1);
        for event in &events {
            for (_, value) in &event.fields {
                assert!(!value.contains("private-folder-name"), "{value}");
            }
        }
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R14: opening an engine and reading its health need the job
    // counts only.
    #[test]
    fn open_health_reads_no_coverage() {
        use crate::indexing::scheduler::coverage_reads;
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = scratch_dir("open-health-coverage");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).expect("engine");
        assert_eq!(coverage_reads::on_this_thread(), 0, "open");
        engine.status().expect("status");
        assert_eq!(coverage_reads::on_this_thread(), 0, "status");
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R57, plan S4.4: the engine gives the OCR lane the factory that
    // rebuilds a released engine, so each release path genuinely frees it
    // instead of leaving the lane's own reference holding its sessions forever.
    #[test]
    fn load_installed_ocr_installs_the_reload_factory() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = scratch_dir("ocr-reload-factory");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        assert!(
            !engine.load_installed_ocr().expect("no pack is installed"),
            "the fixture installs no OCR pack"
        );

        engine
            .install_ocr_engine(crate::indexing::fake_ocr::StandInOcr::installed(
                "ocr/installed",
            ))
            .expect("install the engine a capability transition made available");
        assert!(engine.inner.ocr.active_identity().is_some());
        assert!(
            engine.inner.ocr.release_now(),
            "with a factory installed, a release drops the only strong reference"
        );
        assert!(
            engine.inner.ocr.active_identity().is_none(),
            "the released engine is gone, not merely unhooked from the slot"
        );
        assert!(
            !engine.inner.ocr.release_now(),
            "a second release is an idempotent no-op"
        );

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0012-R56: a pass can take the old engine between the count of a change and the
    // release that waits for a load, so that release counts as a change too.
    #[test]
    fn a_release_that_waited_for_a_load_is_announced() {
        use crate::indexing::{
            OcrProvenanceStore, OcrReadError, OcrWrite, OcrWriteError, RawOcrFileRow,
            RawOcrPageRow, fake_ocr::StandInOcr,
        };
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        struct NoRows;
        impl OcrProvenanceStore for NoRows {
            fn file_version(&self) -> seeky_core::FileSignature {
                seeky_core::FileSignature {
                    size: 7,
                    modified_ns: 1,
                }
            }
            fn read_file_row(
                &self,
                _file: i64,
            ) -> std::result::Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(None)
            }
            fn read_page_rows(
                &self,
                _file: i64,
            ) -> std::result::Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(Vec::new())
            }
            fn commit_ocr(&self, _write: OcrWrite) -> std::result::Result<(), OcrWriteError> {
                Ok(())
            }
        }
        let dir = scratch_dir("ocr-release-announced");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).expect("engine");
        let lane = Arc::clone(&engine.inner.ocr);
        let (reached, load_reached) = std::sync::mpsc::channel();
        let (finish, load_finishes) = std::sync::mpsc::channel::<()>();
        let load_finishes = Mutex::new(load_finishes);
        lane.set_engine_factory(Arc::new(move || {
            reached.send(()).expect("the test waits");
            // The first load waits for the test. A later one finds the sender gone: the pass
            // may load again after the release.
            let _ = load_finishes.lock().expect("gate").recv();
            Some(StandInOcr::installed("ocr/loaded"))
        }));
        // Only a load holds the slot: the install makes the lane ready, and after the
        // release the next page loads.
        lane.install(StandInOcr::installed("ocr/installed"));
        lane.release_now();
        let picture = dir.join("scan.png");
        std::fs::write(&picture, b"made up").expect("picture");
        std::thread::scope(|scope| {
            // Dropped when an assertion fails, so that the load never keeps the test waiting.
            let finish = finish;
            scope.spawn(|| lane.step(1, &picture, &NoRows, &seeky_core::CancelToken::new()));
            load_reached
                .recv_timeout(Duration::from_secs(120))
                .expect("the load started");
            let before = engine.inner.control.changes();
            release_ocr_engine(&engine.inner);
            drop(finish);
            let deadline = Instant::now() + Duration::from_secs(20);
            while engine.inner.control.changes() == before {
                assert!(Instant::now() < deadline, "nobody was told of the release");
                std::thread::yield_now();
            }
        });
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(dir);
    }

    // SPEC-0012-R55: an `IndexingOnly` component's session takes its indexing
    // thread and batch budget from the governor hint, so OCR honors the
    // indexing thread ceiling instead of `available_parallelism() / 2`.
    #[test]
    fn ocr_cpu_session_takes_the_governor_indexing_threads() {
        let hint = seeky_core::GovernorHint {
            indexing_threads: 3,
            indexing_max_batch_size: 5,
            indexing_max_batch_tokens: 4_096,
            ..seeky_core::GovernorHint::default()
        };
        let config = session_config_with_hint(ProviderPolicy::Explicit(ProviderKind::Cpu), hint);
        assert_eq!(config.indexing_intra_op_threads, 3);
        assert_eq!(config.indexing_max_batch_size, 5);
        assert_eq!(config.indexing_max_batch_tokens, 4_096);
        assert_eq!(
            config.provider_policy,
            ProviderPolicy::Explicit(ProviderKind::Cpu)
        );
        // A zeroed hint still asks for one worker rather than none.
        let zeroed = seeky_core::GovernorHint {
            indexing_threads: 0,
            indexing_max_batch_size: 0,
            indexing_max_batch_tokens: 0,
            ..seeky_core::GovernorHint::default()
        };
        let config = session_config_with_hint(ProviderPolicy::Auto, zeroed);
        assert_eq!(config.indexing_intra_op_threads, 1);
        assert_eq!(config.indexing_max_batch_size, 1);
        assert_eq!(config.indexing_max_batch_tokens, 1);
    }

    // SPEC-0013-R46, ADR-0073 decision 2: the WebGPU vendor token appears only
    // for a published platform that reports at least one GPU, so no CPU-only or
    // unsupported host ever plans the pack by default.
    #[test]
    fn first_run_profile_reports_webgpu_vendor_only_for_supported_platform_and_gpu() {
        let gpu = seeky_core::GpuInfo {
            vendor: seeky_core::GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 0,
            device_name: None,
            driver_version: None,
        };
        let token = vec![seeky_provision::WEBGPU_HARDWARE_VENDOR.to_string()];
        assert_eq!(
            webgpu_hardware_vendors(
                PlatformOs::Windows,
                PlatformArch::X86_64,
                std::slice::from_ref(&gpu)
            ),
            token,
            "Windows x64 with a supported GPU plans the companion"
        );
        assert_eq!(
            webgpu_hardware_vendors(
                PlatformOs::Linux,
                PlatformArch::X86_64,
                std::slice::from_ref(&gpu)
            ),
            token,
            "Linux x64 with a supported GPU plans the companion"
        );
        assert!(
            webgpu_hardware_vendors(PlatformOs::Windows, PlatformArch::X86_64, &[]).is_empty(),
            "a host with no GPU plans the CPU set only"
        );
        assert!(
            webgpu_hardware_vendors(
                PlatformOs::MacOs,
                PlatformArch::Aarch64,
                std::slice::from_ref(&gpu)
            )
            .is_empty(),
            "an unpublished platform never plans the pack, even with a GPU"
        );
        assert!(
            webgpu_hardware_vendors(
                PlatformOs::Windows,
                PlatformArch::Aarch64,
                std::slice::from_ref(&gpu)
            )
            .is_empty(),
            "an unpublished architecture never plans the pack"
        );
        assert!(
            webgpu_hardware_vendors(
                PlatformOs::Other,
                PlatformArch::X86_64,
                std::slice::from_ref(&gpu)
            )
            .is_empty(),
            "an unknown platform never plans the pack"
        );
        // The token the plan and `TargetProfile::declares_webgpu` agree on.
        let profile = TargetProfile {
            os: PlatformOs::Windows,
            arch: PlatformArch::X86_64,
            isa: seeky_core::CpuIsaLevel::Avx2,
            hardware_vendors: token,
        };
        assert!(profile.declares_webgpu());
    }

    // SPEC-0007-R77: the load of a model, the OCR one too, asks for the threads
    // and the place of the hint.
    #[test]
    fn a_load_carries_the_placement_of_the_mode() {
        let hint = seeky_core::GovernorHint {
            indexing_threads: 3,
            indexing_placement: seeky_core::ThreadPlacement {
                cores: seeky_core::CoreChoice::Efficient,
                ..seeky_core::ThreadPlacement::default()
            },
            ..seeky_core::GovernorHint::default()
        };
        let config = session_config_with_hint(ProviderPolicy::Auto, hint);
        assert_eq!(config.indexing_intra_op_threads, 3);
        assert_eq!(config.indexing_placement, hint.indexing_placement);
    }

    // SPEC-0012-R9, plan S4.1's leftover at this call site: a host whose power
    // source is unknown behaves as AC, so a Linux discrete-GPU machine is not
    // refused GPU indexing for the whole session.
    #[test]
    fn unknown_power_state_permits_discrete_gpu_indexing_at_the_engine_call_site() {
        let profile = seeky_core::HardwareProfile {
            os: seeky_core::Os::Linux,
            arch: seeky_core::Arch::X86_64,
            cpu: seeky_core::CpuInfo {
                isa: seeky_core::CpuIsaLevel::Avx2,
                physical_cores: 8,
                logical_cores: 16,
            },
            npus: Vec::new(),
            gpus: vec![seeky_core::GpuInfo {
                vendor: seeky_core::GpuVendor::Nvidia,
                is_discrete: true,
                device_index: 0,
                device_name: None,
                driver_version: None,
            }],
            power: seeky_core::PowerState::Unknown,
            probed: seeky_core::ProbeCompleteness::Complete,
        };
        let settings = ProviderSettings {
            use_gpu_for_background_indexing: true,
            ..ProviderSettings::default()
        };
        // The governor observed no power query either, so the profile decides.
        let status = seeky_core::GovernorStatus::default();
        assert!(indexing_accelerator_allowed(
            &status,
            Some(&profile),
            None,
            &settings
        ));

        // On battery background indexing stays on the CPU.
        let battery = seeky_core::HardwareProfile {
            power: seeky_core::PowerState::Battery,
            ..profile.clone()
        };
        assert!(!indexing_accelerator_allowed(
            &status,
            Some(&battery),
            None,
            &settings
        ));
        // Full speed may use the card on battery and with the switch off.
        let full_speed = seeky_core::GovernorStatus {
            mode: seeky_core::GovernorMode::FullSpeed,
            allow_discrete_gpu: true,
            ..status.clone()
        };
        assert!(indexing_accelerator_allowed(
            &full_speed,
            Some(&battery),
            None,
            &ProviderSettings::default()
        ));
        assert!(!indexing_accelerator_allowed(
            &status,
            Some(&profile),
            None,
            &ProviderSettings::default()
        ));
        // The user chose the integrated card of this computer.
        let integrated = seeky_core::GpuInfo {
            is_discrete: false,
            ..profile.gpus[0].clone()
        };
        assert!(indexing_accelerator_allowed(
            &status,
            Some(&battery),
            Some(&integrated),
            &ProviderSettings::default()
        ));
    }

    /// A text embedder that only reports which provider loaded it (R51).
    struct ProviderTaggedEmbedder(seeky_core::ActiveModelDescriptor);

    impl ProviderTaggedEmbedder {
        fn loaded_on(provider: ProviderKind) -> Arc<dyn TextEmbedder> {
            let mut descriptor = crate::test_model::fake_descriptor_for_cache_test();
            descriptor.provider = provider;
            Arc::new(Self(descriptor))
        }
    }

    impl TextEmbedder for ProviderTaggedEmbedder {
        fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
            &self.0
        }
        fn dimension(&self) -> u32 {
            4
        }
        fn embed_query(
            &self,
            _text: &str,
        ) -> std::result::Result<seeky_core::TaggedVector, seeky_core::InferError> {
            Err(seeky_core::InferError::Cancelled)
        }
        fn embed_passages(
            &self,
            _passages: &[&str],
            _cancel: &seeky_core::CancelToken,
        ) -> std::result::Result<Vec<seeky_core::TaggedVector>, seeky_core::InferError> {
            Err(seeky_core::InferError::Cancelled)
        }
        fn apply_governor_hint(
            &self,
            _hint: seeky_core::GovernorHint,
        ) -> std::result::Result<(), seeky_core::InferError> {
            Ok(())
        }
    }

    /// An engine whose text model was loaded on `provider`, can be loaded again,
    /// and was just used for indexing.
    fn engine_after_indexing(
        name: &str,
        provider: ProviderKind,
    ) -> (Engine, Arc<crate::indexing::FakeClock>, PathBuf) {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let directory = scratch_dir(name);
        let mut config = EngineConfig {
            data_dir: directory.join("data"),
            resource_dir: None,
        }
        .resolve()
        .expect("config");
        config.model_dir = Some(directory.join("model"));
        let model = ProviderTaggedEmbedder::loaded_on(provider);
        let engine = {
            let stand_ins = StandIns {
                embedder: Some(model),
                ..StandIns::default()
            };
            Engine::open_for_test(config, Arc::new(NoopEvents), false, stand_ins).expect("open")
        };
        let clock = Arc::new(crate::indexing::FakeClock::new(1_000));
        engine.set_clock_for_test(Arc::clone(&clock) as Arc<dyn Clock>);
        engine.inner.text_model_use.indexed();
        (engine, clock, directory)
    }

    /// Whether the text model is loaded after an idle tick. The semantic lane
    /// ticks by itself too, so a release may be under way on its thread.
    fn model_loaded(engine: &Engine) -> bool {
        engine.idle_tick_for_test();
        engine.inner.engine.lock().expect("slot").is_some()
    }

    fn model_goes(engine: &Engine) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        while model_loaded(engine) {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::yield_now();
        }
        true
    }

    // SPEC-0007-R68: the memory of an accelerator goes only with the whole
    // model, so an idle engine releases that; on CPU searches keep the model.
    #[test]
    fn an_idle_engine_gives_the_accelerator_back() {
        for provider in [ProviderKind::WebGpu, ProviderKind::Cpu] {
            let (engine, clock, directory) = engine_after_indexing("idle-model", provider);
            assert!(model_loaded(&engine));
            clock.set(1_000 + 119_999);
            assert!(model_loaded(&engine), "it may be needed soon");
            let search = engine.inner.scheduler.query_guard();
            clock.set(1_000 + 120_000);
            assert!(model_loaded(&engine), "a search may be about to use it");
            if provider == ProviderKind::Cpu {
                drop(search);
                assert!(model_loaded(&engine));
            } else {
                assert!(!drop_text_model(&engine.inner));
                drop(search);
                assert!(model_goes(&engine));
            }
            engine.shutdown().expect("shutdown");
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    // SPEC-0007-R68, SPEC-0012-R68: the card was full when the model was loaded;
    // the next load looks again.
    #[test]
    fn an_idle_engine_drops_a_model_that_lacked_gpu_memory() {
        let (engine, clock, directory) = engine_after_indexing("full-card", ProviderKind::Cpu);
        let stand_in = Arc::new(seeky_core::CpuStandInState::default());
        stand_in.set_text_lacks_memory(true);
        engine
            .inner
            .cpu_stand_in
            .set(stand_in)
            .expect("no registry yet");
        assert!(model_loaded(&engine));
        clock.set(1_000 + 119_999);
        assert!(model_loaded(&engine), "it may be needed soon");
        clock.set(1_000 + 120_000);
        assert!(model_goes(&engine));
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(directory);
    }

    // SPEC-0012-R70
    #[test]
    fn cpu_stand_in_names_the_reason() {
        use seeky_core::{CpuStandIn, CpuStandInState};
        let (engine, _, directory) = engine_after_indexing("stand-in", ProviderKind::Cpu);
        let with_policy = |policy| {
            let mut settings = engine.inner.provider_settings.write().expect("settings");
            settings.policy = Some(policy);
        };
        with_policy(ProviderPolicy::Auto);
        assert_eq!(engine.cpu_stand_in(), None, "no runtime yet");
        let state = Arc::new(CpuStandInState::default());
        assert!(engine.inner.cpu_stand_in.set(Arc::clone(&state)).is_ok());
        let asks = &engine.inner.text_asks_accelerator;
        asks.store(true, Ordering::SeqCst);
        assert_eq!(engine.cpu_stand_in(), None);

        state.set_text_lacks_memory(true);
        assert_eq!(engine.cpu_stand_in(), Some(CpuStandIn::LowMemory));
        state.stopped(CpuStandIn::Slower);
        state.stopped(CpuStandIn::Failed);
        // It does not wait for a load or a search, which hold this.
        let held = engine.inner.engine.lock().expect("slot");
        assert_eq!(engine.cpu_stand_in(), Some(CpuStandIn::Slower), "the first");
        drop(held);

        // The user followed the advice of the notice, and `Auto` chose the CPU.
        asks.store(false, Ordering::SeqCst);
        assert_eq!(engine.cpu_stand_in(), None);
        asks.store(true, Ordering::SeqCst);
        with_policy(ProviderPolicy::Explicit(ProviderKind::Cpu));
        assert_eq!(engine.cpu_stand_in(), None, "the user chose the CPU");
        with_policy(ProviderPolicy::Auto);
        state.retry();
        assert_eq!(engine.cpu_stand_in(), Some(CpuStandIn::LowMemory));
        state.set_text_lacks_memory(false);
        assert_eq!(engine.cpu_stand_in(), None);
        state.stopped(CpuStandIn::Failed);
        assert_eq!(engine.cpu_stand_in(), Some(CpuStandIn::Failed));
        asks.store(false, Ordering::SeqCst);
        assert_eq!(engine.cpu_stand_in(), Some(CpuStandIn::Failed), "maybe OCR");
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(directory);
    }

    // ADR-0103: the provider of the indexing session is known only between two
    // batches, and a search needs the slot of the model meanwhile.
    #[test]
    fn diagnostics_leave_the_model_to_a_search() {
        struct Busy {
            asked: std::sync::mpsc::SyncSender<()>,
            batch: Mutex<std::sync::mpsc::Receiver<()>>,
            model: Arc<dyn TextEmbedder>,
        }
        impl TextEmbedder for Busy {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                self.model.descriptor()
            }
            fn indexing_provider(&self) -> ProviderKind {
                self.asked.send(()).expect("test waits");
                let _ = self.batch.lock().expect("batch").recv();
                ProviderKind::WebGpu
            }
            fn dimension(&self) -> u32 {
                self.model.dimension()
            }
            fn embed_query(
                &self,
                text: &str,
            ) -> std::result::Result<seeky_core::TaggedVector, seeky_core::InferError> {
                self.model.embed_query(text)
            }
            fn embed_passages(
                &self,
                passages: &[&str],
                cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<seeky_core::TaggedVector>, seeky_core::InferError>
            {
                self.model.embed_passages(passages, cancel)
            }
            fn apply_governor_hint(
                &self,
                hint: seeky_core::GovernorHint,
            ) -> std::result::Result<(), seeky_core::InferError> {
                self.model.apply_governor_hint(hint)
            }
        }

        let (engine, _, directory) = engine_after_indexing("busy-diagnostics", ProviderKind::Cpu);
        let (asked, is_asked) = std::sync::mpsc::sync_channel(1);
        let (batch_ends, batch) = std::sync::mpsc::sync_channel(1);
        *engine.inner.engine.lock().expect("slot") = Some(Arc::new(Busy {
            asked,
            batch: Mutex::new(batch),
            model: ProviderTaggedEmbedder::loaded_on(ProviderKind::Cpu),
        }));
        std::thread::scope(|scope| {
            let routing = scope.spawn(|| engine.component_routing());
            is_asked.recv().expect("the diagnostics ask the model");
            let free = engine.inner.engine.try_lock().is_ok();
            batch_ends.send(()).expect("the model waits");
            let entries = routing.join().expect("routing");
            assert_eq!(
                entries[1].provider.map(|provider| provider.kind),
                Some(ProviderKind::WebGpu)
            );
            assert!(free, "a search would wait for the batch");
        });
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(directory);
    }

    // SPEC-0007-R68: one changed file after a release loads the model for its own
    // job, and that memory goes again too.
    #[test]
    fn a_model_that_a_job_loaded_goes_again() {
        let (engine, clock, directory) = engine_after_indexing("job-model", ProviderKind::WebGpu);
        engine.inner.text_model_use.fresh();
        assert!(drop_text_model(&engine.inner));
        let model = indexing_model(&engine.inner, |state| {
            *state.engine.lock().expect("slot") =
                Some(ProviderTaggedEmbedder::loaded_on(ProviderKind::WebGpu));
            state.text_model_use.fresh();
            Ok(())
        });
        assert!(model.is_some());
        drop(model);
        assert!(model_loaded(&engine));
        clock.set(1_000 + 120_000);
        assert!(model_goes(&engine));
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(directory);
    }

    // SPEC-0007-R68: a load that failed a moment ago does not keep a job from the
    // model that it needs in place of the one on the lost accelerator.
    #[test]
    fn a_job_loads_the_model_again_after_a_loss() {
        let (engine, _clock, directory) = engine_after_indexing("job-loss", ProviderKind::WebGpu);
        // Stops the lanes, whose idle tick would handle the loss too.
        let state = Arc::clone(&engine.inner);
        engine.shutdown().expect("shutdown");
        *state.model_load_last_failure.lock().expect("time") = Some(Instant::now());
        state.text_model_use.lost();
        let model = indexing_model(&state, |state| {
            *state.engine.lock().expect("slot") =
                Some(ProviderTaggedEmbedder::loaded_on(ProviderKind::Cpu));
            Ok(())
        });
        assert_eq!(
            model.map(|model| model.descriptor().provider),
            Some(ProviderKind::Cpu)
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    // SPEC-0007-R68, SPEC-0012-R7: a lost device keeps its memory while any
    // session is on it, so the sessions go without waiting for the idle time.
    #[test]
    fn a_lost_accelerator_is_released_at_once() {
        use seeky_core::InferEventSink as _;
        let (engine, _clock, directory) = engine_after_indexing("lost-gpu", ProviderKind::WebGpu);
        assert!(model_loaded(&engine));
        let search = engine.inner.scheduler.query_guard();
        engine
            .inner
            .text_model_use
            .emit(seeky_core::InferEvent::ProviderFallback {
                model_id: "model".into(),
                revision: "1".into(),
                component: "text".into(),
                from: ProviderKind::WebGpu,
                to: ProviderKind::Cpu,
                reason: seeky_core::FallbackReason::RuntimeFailed,
            });
        assert!(model_loaded(&engine), "a search may be about to use it");
        drop(search);
        assert!(model_goes(&engine));
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(directory);
    }

    // SPEC-0012-R51: after the speed test the cached embedder (built before the
    // new measurements) is dropped and the ordinary load runs, so the embedder
    // in use is the one the configured policy now selects.
    #[test]
    fn post_measurement_rebuild_loads_the_embedder_under_the_policy() {
        let slot: Mutex<Option<Arc<dyn TextEmbedder>>> =
            Mutex::new(Some(ProviderTaggedEmbedder::loaded_on(ProviderKind::Cpu)));
        let mut loads = 0;
        let report = rebuild_after_measurement("report", &slot, || {
            loads += 1;
            let mut held = slot.lock().expect("slot");
            assert!(held.is_none(), "the stale embedder is dropped first");
            // The load under the configured policy, as `ensure_engine` makes it.
            *held = Some(ProviderTaggedEmbedder::loaded_on(ProviderKind::WebGpu));
            Ok(())
        });
        assert_eq!(report, "report");
        assert_eq!(loads, 1, "exactly one rebuild load");
        let held = slot.lock().expect("slot");
        assert_eq!(
            held.as_ref().map(|embedder| embedder.descriptor().provider),
            Some(ProviderKind::WebGpu)
        );
    }

    // SPEC-0012-R51: a failed rebuild adds no failure state; the report is
    // returned intact and the next search retries the load.
    #[test]
    fn speed_test_report_survives_a_failed_rebuild() {
        let slot: Mutex<Option<Arc<dyn TextEmbedder>>> =
            Mutex::new(Some(ProviderTaggedEmbedder::loaded_on(ProviderKind::Cpu)));
        let report = rebuild_after_measurement(vec![1_u8, 2, 3], &slot, || {
            Err(EngineError::ModelUnavailable("parity rejected".into()))
        });
        assert_eq!(report, vec![1, 2, 3], "the report is intact");
        assert!(
            slot.lock().expect("slot").is_none(),
            "nothing stale stays cached; the next search loads again"
        );
    }

    // SPEC-0002-R44: the cache key includes the vector-space identity, so two
    // spaces never share an embedding.
    #[test]
    fn query_cache_key_includes_the_space_identity() {
        let mut model = crate::test_model::fake_descriptor_for_cache_test();
        let first = query_cache_key(&model, "query");
        model.space_id = Some("other/space".into());
        let second = query_cache_key(&model, "query");
        assert_ne!(first, second);
        model.space_id = Some("fake/test".into());
        model.variant_id = "other-variant".into();
        let third = query_cache_key(&model, "query");
        assert_ne!(first, third);
    }

    // SPEC-0002-R44: the cache retains digests only, never the plaintext query.
    #[test]
    fn query_cache_retains_no_plaintext_query() {
        let mut cache = QueryCache::new();
        let model = crate::test_model::fake_descriptor_for_cache_test();
        let key = query_cache_key(&model, "private-query-sentinel");
        cache.insert(key, vec![0.5; 4]);
        assert_eq!(cache.len(), 1);
        let stored: String = {
            let entry = cache.entries.front().expect("one entry");
            entry.0.clone()
        };
        assert!(!stored.contains("private-query-sentinel"));
        assert!(stored.contains(&seeky_core::sha256_hex_bytes(b"private-query-sentinel")));
        assert_eq!(cache.get(&stored), Some(vec![0.5; 4]));
        cache.configure(QueryCacheConfig {
            enabled: true,
            capacity: 4,
        });
        assert_eq!(cache.len(), 0);
    }

    /// Write one fixture asset under `<data_dir>/assets/` and return the
    /// metadata entry the provisioner would record (§4.6).
    fn install_fixture_asset(
        data_dir: &Path,
        class: seeky_core::AssetClass,
        id: &str,
        version: &str,
        files: &[(seeky_core::FileRole, &str, &[u8])],
    ) -> (seeky_provision::InstalledAsset, PathBuf) {
        let paths = seeky_provision::AssetPaths::new(data_dir.to_path_buf());
        let asset_id = seeky_core::AssetId(id.to_owned());
        let directory = paths.asset_dir(class, &asset_id, version);
        std::fs::create_dir_all(&directory).expect("asset directory");
        let mut installed = Vec::with_capacity(files.len());
        for (role, name, bytes) in files {
            std::fs::write(directory.join(name), bytes).expect("asset file");
            installed.push(seeky_provision::InstalledFile {
                role: *role,
                rel_path: (*name).to_owned(),
                bytes: bytes.len() as u64,
                sha256: [0u8; 32],
            });
        }
        let asset = seeky_provision::InstalledAsset {
            id: asset_id,
            class,
            version: version.to_owned(),
            files: installed,
            installed_at_unix_s: 1_764_547_200,
        };
        (asset, directory)
    }

    /// Record the fixture assets as the active installed set.
    fn write_fixture_metadata(data_dir: &Path, assets: Vec<seeky_provision::InstalledAsset>) {
        let paths = seeky_provision::AssetPaths::new(data_dir.to_path_buf());
        std::fs::create_dir_all(paths.root()).expect("cache root");
        let metadata = seeky_provision::ProvisionedMetadata {
            assets,
            ..seeky_provision::ProvisionedMetadata::empty(seeky_provision::DEFAULT_CHANNEL)
        };
        std::fs::write(
            paths.metadata_path(),
            serde_json::to_vec(&metadata).expect("metadata serializes"),
        )
        .expect("write metadata");
    }

    // SPEC-0003-R17: a measurement without a model reads PDF files as the
    // application does.
    #[test]
    fn only_the_lexical_open_has_no_pdf_reader() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        type Open = fn(EngineConfig, Arc<dyn EngineEvents>) -> Result<Engine>;

        let root = scratch_dir("pdf-reader");
        let data_dir = root.join("data");
        let (model, _) = install_fixture_asset(
            &data_dir,
            seeky_core::AssetClass::EmbeddingModel,
            "model/fixture",
            "1.0.0",
            &[(seeky_core::FileRole::ModelJson, "model.json", b"{}")],
        );
        write_fixture_metadata(&data_dir, vec![model]);
        // The reader is loaded when a PDF is read, so its name is enough.
        let resources = root.join("resources");
        std::fs::create_dir_all(&resources).expect("resource dir");
        std::fs::write(resources.join(pdfium_library_name()), b"not a library")
            .expect("the reader");
        let config = EngineConfig {
            data_dir,
            resource_dir: Some(resources),
        };
        assert!(
            config.resolve().expect("paths").model_dir.is_some(),
            "there is a model to leave out"
        );

        let cases: [(&str, Open, bool); 4] = [
            ("without a model", Engine::open_without_model, true),
            ("lexical", Engine::open_lexical, false),
            (
                "with paths",
                |config, events| {
                    Engine::open_with_provider_paths_for_test(config, events, None, None, None)
                },
                true,
            ),
            (
                "with paths, without PDF",
                |config, events| {
                    Engine::open_with_provider_paths_without_pdf_for_test(
                        config, events, None, None, None,
                    )
                },
                false,
            ),
        ];
        for (name, open, reads) in cases {
            let engine = open(config.clone(), Arc::new(NoopEvents)).expect("engine");
            assert_eq!(engine.reads_pdf_text(), reads, "{name}");
            assert!(!engine.status().expect("status").model_ready, "{name}");
            engine.shutdown().expect("shutdown");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC-0013-R22: a release build resolves the ONNX Runtime library and
    // PDFium from the installed asset set by asset ID, with no environment
    // variable, and a provisioned PDFium wins over the installer's copy.
    #[test]
    fn pdfium_and_runtime_load_from_asset_ids_only() {
        assert!(
            std::env::var_os("SEEKY_ORT_LIB").is_none()
                && std::env::var_os("SEEKY_PDFIUM_DLL").is_none(),
            "the test proves resolution without the documented overrides"
        );
        let root = scratch_dir("r22-installed-assets");
        let data_dir = root.join("data");
        let (runtime, runtime_dir) = install_fixture_asset(
            &data_dir,
            seeky_core::AssetClass::Runtime,
            "runtime/onnxruntime/1.32.0-windows-x64",
            "1.32.0",
            &[(
                seeky_core::FileRole::RuntimeLib,
                seeky_provision::onnxruntime_library_name(),
                b"installed runtime",
            )],
        );
        let (pdfium, pdfium_dir) = install_fixture_asset(
            &data_dir,
            seeky_core::AssetClass::Runtime,
            "pdfium/1.0.0-windows-x64",
            "1.0.0",
            &[(
                seeky_core::FileRole::RuntimeLib,
                pdfium_library_name(),
                b"installed pdfium",
            )],
        );
        write_fixture_metadata(&data_dir, vec![runtime, pdfium]);

        // The installer also ships a PDFium copy: the provisioned asset wins.
        let resources = root.join("resources");
        let bundled = resources.join("pdfium").join(pdfium_library_name());
        std::fs::create_dir_all(bundled.parent().expect("parent")).expect("resource dir");
        std::fs::write(&bundled, b"bundled pdfium").expect("bundled copy");

        let config = EngineConfig {
            data_dir: data_dir.clone(),
            resource_dir: Some(resources),
        };
        for build in [BuildKind::Release, BuildKind::Debug] {
            let resolved = config.resolve_for(build).expect("resolution succeeds");
            assert_eq!(
                resolved.ort_lib,
                Some(runtime_dir.join(seeky_provision::onnxruntime_library_name())),
                "{build:?} resolves the runtime by asset ID"
            );
            assert_eq!(
                resolved.pdfium_dll,
                Some(pdfium_dir.join(pdfium_library_name())),
                "{build:?} resolves PDFium by asset ID"
            );
            assert!(resolved.model_dir.is_none(), "no model is installed");
            assert!(resolved.webgpu_lib.is_none(), "no pack is installed");
            assert!(
                resolved
                    .ort_lib
                    .as_ref()
                    .expect("runtime")
                    .starts_with(data_dir.join("assets")),
                "every resolved path stays inside the installed asset cache"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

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
            None,
        );
        assert_eq!(resolved, Some(bundled.clone()));
        std::fs::remove_file(&bundled).expect("remove bundled copy");
        assert_eq!(
            resolve_pdfium(Some(root.as_path()), true, None, None),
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
            resolve_pdfium(None, true, value.clone(), None),
            Some(override_path.clone())
        );
        assert_eq!(resolve_pdfium(None, false, value, None), None);

        // Nothing resolvable is `None`, never a fabricated path: the engine then
        // refuses a PDF with the typed error instead of claiming a library.
        assert_eq!(resolve_pdfium(None, true, None, None), None);
        assert_eq!(
            resolve_pdfium(
                Some(root.as_path()),
                true,
                Some(std::ffi::OsString::from("C:/missing/pdfium")),
                None
            ),
            Some(flat.clone()),
            "the resource copy wins over a missing override"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC-0013-R24: with no PDFium the extractor refuses a PDF with the typed
    // `Unsupported` error, and a non-PDF still extracts.
    #[test]
    fn pdf_extraction_without_pdfium_is_typed_unsupported() {
        let root = scratch_dir("pdfium-absent");
        let path = root.join("sample.pdf");
        std::fs::write(&path, b"%PDF-1.7\n%%EOF").expect("write pdf");
        let service = seeky_extract::InProcessExtraction::new();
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
            _waiting: None,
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
        let (changes, errors, _) = collect_watch_changes(messages);
        assert!(errors.is_empty());
        let find = |path: &str| {
            changes
                .iter()
                .find(|change| change.path == *path)
                .map(|change| change.kind.clone())
        };
        assert_eq!(
            find("C:/docs/new.txt"),
            Some(ChangeKind::Upsert { scan_dir: true })
        );
        assert_eq!(
            find("C:/docs/edited.txt"),
            Some(ChangeKind::Upsert { scan_dir: false })
        );
        assert_eq!(find("C:/docs/deleted.txt"), Some(ChangeKind::Remove));
        // SPEC-0007-R52: two-path renames pair into one `Rename`.
        assert_eq!(find("C:/docs/old.txt"), None);
        assert_eq!(
            find("C:/docs/new-name.txt"),
            Some(ChangeKind::Rename {
                from: PathBuf::from("C:/docs/old.txt")
            })
        );
        assert_eq!(find("C:/docs/old-any.txt"), None);
        assert_eq!(
            find("C:/docs/new-any.txt"),
            Some(ChangeKind::Rename {
                from: PathBuf::from("C:/docs/old-any.txt")
            })
        );
    }

    fn fs(kind: EventKind, paths: &[&str], tracker: Option<usize>) -> WatchMessage {
        let mut event = notify::Event::new(kind);
        for path in paths {
            event = event.add_path(PathBuf::from(path));
        }
        if let Some(tracker) = tracker {
            event = event.set_tracker(tracker);
        }
        WatchMessage::Fs {
            root_id: "r1".into(),
            event,
            _waiting: None,
        }
    }

    fn name(mode: RenameMode) -> EventKind {
        EventKind::Modify(ModifyKind::Name(mode))
    }

    fn kind_of(changes: &[WatchChange], path: &str) -> Option<ChangeKind> {
        changes
            .iter()
            .find(|change| change.path == Path::new(path))
            .map(|change| change.kind.clone())
    }

    fn renamed_from(from: &str) -> Option<ChangeKind> {
        Some(ChangeKind::Rename {
            from: PathBuf::from(from),
        })
    }

    // SPEC-0007-R52: every backend's rename shape becomes one `Rename` keyed by
    // the destination, and the source emits nothing of its own.
    #[test]
    fn watcher_rename_pair_maps_to_renamed() {
        // Windows: adjacent `From` then `To`, no tracker.
        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], None),
            fs(name(RenameMode::To), &["/r/b.txt"], None),
        ]);
        assert_eq!(kind_of(&changes, "/r/b.txt"), renamed_from("/r/a.txt"));
        assert_eq!(kind_of(&changes, "/r/a.txt"), None, "{changes:?}");

        // inotify: `From`/`To` with a cookie, then `Both` for the same pair.
        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], Some(7)),
            fs(name(RenameMode::To), &["/r/sub/a.txt"], Some(7)),
            fs(
                name(RenameMode::Both),
                &["/r/a.txt", "/r/sub/a.txt"],
                Some(7),
            ),
        ]);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(kind_of(&changes, "/r/sub/a.txt"), renamed_from("/r/a.txt"));

        // Trackers keep interleaved pairs apart.
        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], Some(1)),
            fs(name(RenameMode::From), &["/r/b.txt"], Some(2)),
            fs(name(RenameMode::To), &["/r/a2.txt"], Some(1)),
            fs(name(RenameMode::To), &["/r/b2.txt"], Some(2)),
        ]);
        assert_eq!(kind_of(&changes, "/r/a2.txt"), renamed_from("/r/a.txt"));
        assert_eq!(kind_of(&changes, "/r/b2.txt"), renamed_from("/r/b.txt"));

        // A rename over an existing file: Windows reports the removal first.
        let (changes, _, _) = collect_watch_changes(vec![
            fs(
                EventKind::Remove(notify::event::RemoveKind::File),
                &["/r/b.txt"],
                None,
            ),
            fs(name(RenameMode::From), &["/r/a.txt"], None),
            fs(name(RenameMode::To), &["/r/b.txt"], None),
        ]);
        assert_eq!(kind_of(&changes, "/r/b.txt"), renamed_from("/r/a.txt"));

        // Renamed twice in one batch: the chain collapses to the origin, and
        // the intermediate path is only removed.
        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], None),
            fs(name(RenameMode::To), &["/r/b.txt"], None),
            fs(name(RenameMode::From), &["/r/b.txt"], None),
            fs(name(RenameMode::To), &["/r/c.txt"], None),
        ]);
        assert_eq!(kind_of(&changes, "/r/c.txt"), renamed_from("/r/a.txt"));
        assert_eq!(kind_of(&changes, "/r/b.txt"), Some(ChangeKind::Remove));
        assert_eq!(kind_of(&changes, "/r/a.txt"), None);
    }

    // SPEC-0007-R52: a source with no destination in the batch (moved out of
    // the root) is a removal; a destination with no source is a create.
    #[test]
    fn unpaired_rename_from_falls_back_to_remove() {
        let (changes, _, _) =
            collect_watch_changes(vec![fs(name(RenameMode::From), &["/r/gone.txt"], None)]);
        assert_eq!(kind_of(&changes, "/r/gone.txt"), Some(ChangeKind::Remove));

        let (changes, _, _) =
            collect_watch_changes(vec![fs(name(RenameMode::To), &["/r/new.txt"], None)]);
        assert_eq!(
            kind_of(&changes, "/r/new.txt"),
            Some(ChangeKind::Upsert { scan_dir: true })
        );

        // Different trackers never pair.
        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], Some(1)),
            fs(name(RenameMode::To), &["/r/b.txt"], Some(2)),
        ]);
        assert_eq!(kind_of(&changes, "/r/a.txt"), Some(ChangeKind::Remove));
        assert_eq!(
            kind_of(&changes, "/r/b.txt"),
            Some(ChangeKind::Upsert { scan_dir: true })
        );
    }

    // SPEC-0007-R52: a later plain event on either endpoint cancels the pair;
    // both fall back to a removal and a create.
    #[test]
    fn later_remove_cancels_rename_pairing() {
        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], None),
            fs(name(RenameMode::To), &["/r/b.txt"], None),
            fs(
                EventKind::Remove(notify::event::RemoveKind::File),
                &["/r/b.txt"],
                None,
            ),
        ]);
        assert_eq!(kind_of(&changes, "/r/a.txt"), Some(ChangeKind::Remove));
        assert_eq!(kind_of(&changes, "/r/b.txt"), Some(ChangeKind::Remove));

        let (changes, _, _) = collect_watch_changes(vec![
            fs(name(RenameMode::From), &["/r/a.txt"], None),
            fs(name(RenameMode::To), &["/r/b.txt"], None),
            fs(
                EventKind::Create(notify::event::CreateKind::File),
                &["/r/a.txt"],
                None,
            ),
        ]);
        assert_eq!(
            kind_of(&changes, "/r/a.txt"),
            Some(ChangeKind::Upsert { scan_dir: true })
        );
        assert_eq!(
            kind_of(&changes, "/r/b.txt"),
            Some(ChangeKind::Upsert { scan_dir: true })
        );
    }

    // SPEC-0007-R36, R52: a new name that is gone again only takes the old one out.
    // One that cannot be looked at now may still be there.
    #[test]
    fn a_rename_to_a_file_that_cannot_be_looked_at_stays_a_rename() {
        let root = scratch_dir("rename-unreadable");
        let rename_to = |to: &str| {
            let rules = RootExclusions::default();
            rename_event(&root, &rules, &root.join("old.txt"), &root.join(to))
        };
        let old = || seeky_core::RelPath("old.txt".into());
        assert_eq!(rename_to("gone.txt"), RenameMapping::RemoveSource(old()));
        // No system takes a name of this length.
        let unreadable = format!("{}.txt", "a".repeat(300));
        assert_eq!(rename_to(&unreadable), RenameMapping::Renamed(old()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn indexing_power_permission_falls_back_to_profile_and_checks_all_discrete_gpus() {
        let hybrid_profile = |power| seeky_core::HardwareProfile {
            os: seeky_core::Os::Windows,
            arch: seeky_core::Arch::X86_64,
            cpu: seeky_core::CpuInfo {
                isa: seeky_core::CpuIsaLevel::Avx2,
                physical_cores: 8,
                logical_cores: 16,
            },
            gpus: vec![
                seeky_core::GpuInfo {
                    vendor: seeky_core::GpuVendor::Intel,
                    device_index: 0,
                    is_discrete: false,
                    device_name: None,
                    driver_version: None,
                },
                seeky_core::GpuInfo {
                    vendor: seeky_core::GpuVendor::Nvidia,
                    device_index: 1,
                    is_discrete: true,
                    device_name: None,
                    driver_version: None,
                },
            ],
            npus: vec![],
            power,
            probed: seeky_core::ProbeCompleteness::Complete,
        };
        let settings = ProviderSettings {
            use_gpu_for_background_indexing: true,
            ..ProviderSettings::default()
        };
        let unknown_governor = seeky_core::GovernorStatus {
            mode: seeky_core::GovernorMode::Default,
            power: seeky_core::PowerSource::Unknown,
            ..seeky_core::GovernorStatus::default()
        };
        // Unknown governor power falls back to profile.power (AC), matching session_decision.
        assert!(indexing_accelerator_allowed(
            &unknown_governor,
            Some(&hybrid_profile(seeky_core::PowerState::Ac)),
            None,
            &settings,
        ));
        assert!(!indexing_accelerator_allowed(
            &unknown_governor,
            Some(&hybrid_profile(seeky_core::PowerState::Battery)),
            None,
            &settings,
        ));
        // Hybrid laptop on battery must refuse discrete GPU even when device_index == 0 is integrated.
        let battery_governor = seeky_core::GovernorStatus {
            mode: seeky_core::GovernorMode::Default,
            power: seeky_core::PowerSource::Battery,
            ..seeky_core::GovernorStatus::default()
        };
        assert!(!indexing_accelerator_allowed(
            &battery_governor,
            Some(&hybrid_profile(seeky_core::PowerState::Ac)),
            None,
            &settings,
        ));
    }

    #[test]
    fn watcher_error_triggers_reconcile_and_vanished_rename_removes_dir() {
        let dir = std::env::temp_dir().join(format!("seeky-watch-s34-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let existing_dir = dir.join("kept");
        std::fs::create_dir_all(&existing_dir).unwrap();
        let vanished_dir = dir.join("moved_out");

        let messages = vec![
            WatchMessage::Error {
                root_id: "r1".into(),
                error: notify::Error::generic("buffer overflow"),
            },
            WatchMessage::Fs {
                root_id: "r1".into(),
                event: notify::Event {
                    kind: EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
                    paths: vec![vanished_dir.clone()],
                    attrs: Default::default(),
                },
                _waiting: None,
            },
            WatchMessage::Fs {
                root_id: "r1".into(),
                event: notify::Event {
                    kind: EventKind::Modify(ModifyKind::Metadata(
                        notify::event::MetadataKind::WriteTime,
                    )),
                    paths: vec![existing_dir.clone()],
                    attrs: Default::default(),
                },
                _waiting: None,
            },
        ];
        let (changes, errors, _) = collect_watch_changes(messages);
        assert_eq!(errors.len(), 1);
        assert!(
            changes
                .iter()
                .any(|c| c.path == vanished_dir && c.kind == ChangeKind::Remove),
            "vanished single-path RenameMode::Any must map to ChangeKind::Remove: {changes:?}"
        );
        assert!(
            changes.iter().any(|c| {
                c.path == existing_dir && c.kind == ChangeKind::Upsert { scan_dir: false }
            }),
            "directory Modify(Metadata) must not request recursive scan_dir: {changes:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // Plan 2026-12-22-large-index-responsiveness, S2.6: the startup log accounts
    // for the whole open, the first health value included.
    #[test]
    fn every_phase_of_the_open_is_named() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = std::env::temp_dir().join(format!("seeky-open-phases-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let _ = NAMED_PHASES.take();
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let mut phases = NAMED_PHASES.take();
        let total = phases.pop();
        let sum = phases.iter().map(|(_, elapsed)| *elapsed).sum();
        assert_eq!(total, Some(("engine.open_total", sum)));
        assert_eq!(
            phases.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            [
                "engine.instance_lock",
                "engine.store_open",
                "engine.analyzer_apply",
                "engine.read_settings",
                "engine.build_pipeline",
                "engine.start_threads",
                "engine.start_watchers",
                "engine.first_health",
                "engine.start_background_work",
            ]
        );
    }

    #[test]
    fn shutdown_logs_how_long_each_step_took() {
        // SPEC-0007 §5.9: a slow exit names the step that waited.
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = std::env::temp_dir().join(format!("seeky-shutdown-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();

        let events = crate::diagnostics::capture::capture(|| engine.shutdown().unwrap());

        let steps = crate::diagnostics::capture::named(&events, "index.shutdown");
        assert_eq!(
            steps
                .iter()
                .map(|step| step.get("step").unwrap())
                .collect::<Vec<_>>(),
            ["sessions", "watcher", "lanes", "store_checks", "store"]
        );
        for step in steps {
            assert!(step.get("elapsed_ms").unwrap().parse::<u64>().is_ok());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shutdown_joins_watcher_before_store_and_releases_lock_last() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = std::env::temp_dir().join(format!("seeky-shutdown-s34-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg.clone(), Arc::new(NoopEvents)).unwrap();
        assert!(
            Engine::open_lexical_for_test(cfg.clone(), Arc::new(NoopEvents)).is_err(),
            "instance lock must be held while engine is open"
        );
        engine.shutdown().unwrap();
        let reopened = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        reopened.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One measurement record for the tuple a test names (SPEC-0012-R5).
    fn measurement(
        workload: Workload,
        ort_version: &str,
        device_fingerprint: &str,
    ) -> seeky_core::WorkloadMeasurement {
        seeky_core::WorkloadMeasurement {
            schema_version: seeky_core::MEASUREMENT_SCHEMA_VERSION,
            provider: ProviderId::cpu(),
            workload,
            model_revision: "r1".to_string(),
            variant_id: "int8".to_string(),
            ort_version: ort_version.to_string(),
            device_fingerprint: device_fingerprint.to_string(),
            driver_version: None,
            metric: seeky_core::WorkloadMetric::QueryLatency {
                p50_us: 900,
                p95_us: 1_100,
            },
            peak_rss_bytes: None,
            energy: seeky_core::EnergySample::unavailable(),
            measured_at_unix_s: 1_700_000_000,
            spread: None,
            samples: 0,
            capped: false,
        }
    }

    // SPEC-0014-R105, ADR-0073 decisions 7 and 9: the signal the tour reads is
    // false until this exact runtime and device has a record for a role the host
    // runs, and true once one exists.
    #[test]
    fn measured_for_current_fingerprint_is_false_until_the_current_tuple_has_a_record() {
        let current = seeky_core::MeasurementEnvironment::new("1.22.0", "windows-x86_64");
        let roles = [Workload::Query, Workload::Indexing];
        assert!(
            !measured_for_current_fingerprint_of(&MeasurementTable::empty(), &roles),
            "nothing measured is not measured"
        );

        // A record taken under another runtime, or on another device, is not a
        // measurement of this one and is dropped by the table's environment.
        let stale = MeasurementTable {
            schema_version: seeky_core::MEASUREMENT_SCHEMA_VERSION,
            records: vec![measurement(Workload::Query, "1.20.0", "windows-x86_64")],
            environment: None,
        };
        assert!(!measured_for_current_fingerprint_of(
            &stale.clone().in_environment(current.clone()),
            &roles
        ));
        let other_device = MeasurementTable {
            records: vec![measurement(Workload::Query, "1.22.0", "linux-x86_64")],
            ..MeasurementTable::empty()
        };
        assert!(!measured_for_current_fingerprint_of(
            &other_device.in_environment(current.clone()),
            &roles
        ));

        // A measurement for a current role, taken in this environment, counts.
        let fresh = MeasurementTable {
            records: vec![measurement(Workload::Query, "1.22.0", "windows-x86_64")],
            ..MeasurementTable::empty()
        };
        assert!(measured_for_current_fingerprint_of(
            &fresh.clone().in_environment(current.clone()),
            &roles
        ));
        assert!(
            measured_for_current_fingerprint_of(&fresh, &roles),
            "an unscoped table reads every record, as its own lookup does"
        );

        // A host that runs no role has nothing to calibrate, and a record for a
        // workload no installed role serves is not a measurement of this host.
        assert!(!measured_for_current_fingerprint_of(
            &fresh.clone().in_environment(current.clone()),
            &[]
        ));
        assert!(
            !measured_for_current_fingerprint_of(
                &fresh.clone().in_environment(current.clone()),
                &[Workload::Indexing]
            ),
            "a query record does not measure an indexing-only host"
        );

        // A superseded schema version is not a measurement either.
        let superseded = MeasurementTable {
            records: vec![seeky_core::WorkloadMeasurement {
                schema_version: 0,
                ..measurement(Workload::Query, "1.22.0", "windows-x86_64")
            }],
            ..MeasurementTable::empty()
        };
        assert!(!measured_for_current_fingerprint_of(
            &superseded.in_environment(current),
            &roles
        ));
    }

    // SPEC-0012-R65, ADR-0073 decision 10: the status a policy change returns
    // states the backend the new policy puts in force, so the shell never shows
    // the previous policy's backend after the call.
    #[test]
    fn set_provider_policy_keeps_status_backend_in_sync() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = scratch_dir("policy-status-backend");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        // The v1 selector says `Auto`, which is what a stale status would keep
        // reporting after an explicit policy.
        assert_eq!(engine.status().unwrap().backend, "auto");

        let status = engine
            .set_provider_policy(ProviderPolicy::Explicit(ProviderKind::Cpu))
            .unwrap();
        assert_eq!(status.backend, "cpu", "the explicit provider is reported");
        assert_eq!(status.backend_label, "CPU");
        let after_cpu = engine.status().unwrap();
        assert_eq!(after_cpu.backend, "cpu");
        assert_eq!(after_cpu.backend_label, "CPU");

        let status = engine
            .set_provider_policy(ProviderPolicy::Explicit(ProviderKind::WebGpu))
            .unwrap();
        assert_eq!(status.backend, "webgpu");
        let after_webgpu = engine.status().unwrap();
        assert_eq!(after_webgpu.backend, "webgpu");
        assert_eq!(after_webgpu.backend_label, "WebGPU");

        // `Auto` with nothing measured resolves to CPU, and both the returned
        // status and subsequent `status()` calls say so instead of repeating
        // `webgpu` from the previous policy.
        let status = engine.set_provider_policy(ProviderPolicy::Auto).unwrap();
        assert_eq!(status.backend, "cpu");
        assert_eq!(status.backend_label, "CPU");
        let after_auto = engine.status().unwrap();
        assert_eq!(after_auto.backend, "cpu");
        assert_eq!(after_auto.backend_label, "CPU");

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn gpu_picker_test_engine(name: &str) -> (Engine, PathBuf) {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = std::env::temp_dir().join(format!("seeky-picker-{name}-{}", std::process::id()));
        let config = EngineConfig {
            data_dir: dir.clone(),
            resource_dir: None,
        };
        (
            Engine::open_lexical_for_test(config, Arc::new(NoopEvents)).unwrap(),
            dir,
        )
    }

    // SPEC-0006-R78: the reads of a session stop with its token.
    #[test]
    fn the_snapshots_of_a_session_stop_with_its_token() {
        use seeky_core::Hydration as _;
        let (engine, dir) = gpu_picker_test_engine("stopped-session");
        let lease = engine.inner.store.lease().unwrap();
        let token = seeky_core::CancelToken::new();
        let reads = AtomicUsize::new(0);
        let reader = LeasedReader {
            store: &engine.inner.store,
            lease: &lease,
            cancel: &token,
            lexical: Ok(None),
            filename: Ok(None),
            vector: Ok(None),
            reads: &reads,
            phase: Mutex::new(None),
        };
        let ids = [seeky_core::PassageId(1)];
        assert!(reader.hydrate(&ids).is_ok());
        reader.release_phase();

        token.cancel();
        let stopped = reader.hydrate(&ids);
        assert!(
            matches!(stopped, Err(seeky_core::StoreError::Cancelled)),
            "{stopped:?}"
        );
        let stopped = reader.snapshot().unwrap().file_extensions();
        assert!(
            matches!(stopped, Err(seeky_core::StoreError::Cancelled)),
            "{stopped:?}"
        );

        drop(reader);
        drop(lease);
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    // SPEC-0002-R31: what a pass does before it waits for the model.
    #[test]
    fn a_session_lets_go_of_its_read_when_the_pass_asks() {
        use seeky_core::Hydration as _;
        let (engine, dir) = gpu_picker_test_engine("released-session");
        let lease = engine.inner.store.lease().unwrap();
        let token = seeky_core::CancelToken::new();
        let reads = AtomicUsize::new(0);
        let reader = LeasedReader {
            store: &engine.inner.store,
            lease: &lease,
            cancel: &token,
            lexical: Ok(None),
            filename: Ok(None),
            vector: Ok(None),
            reads: &reads,
            phase: Mutex::new(None),
        };
        // Not the count of open snapshots: the engine reads on its own too.
        let kept = || reader.phase.lock().unwrap().is_some();
        assert!(reader.hydrate(&[seeky_core::PassageId(1)]).is_ok());
        assert!(kept());

        reader.release_reads();
        assert!(!kept());

        drop(reader);
        drop(lease);
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn provider_settings_legacy_file_defaults_to_automatic_gpu() {
        let (engine, dir) = gpu_picker_test_engine("legacy");
        let prefs = engine.gpu_device_preferences().unwrap();
        assert!(prefs.saved_token.is_none());
        assert!(!prefs.restart_required);
        assert!(!prefs.unavailable);
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn gpu_picker_rejects_a_stale_choice_token() {
        let (engine, dir) = gpu_picker_test_engine("stale");
        assert!(matches!(
            engine.set_gpu_device_preference(Some("expired")),
            Err(EngineError::InvalidInput(token)) if token == "gpu_choice"
        ));
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn gpu_device_choice_omits_absent_inventory_index() {
        // SPEC-0014-R124: Linux runtime choices have no sysfs inventory slot.
        let linux = GpuDeviceChoice {
            token: "1".to_string(),
            name: "Vulkan adapter".to_string(),
            inventory_index: None,
        };
        let json = serde_json::to_value(&linux).unwrap();
        assert!(json.get("inventory_index").is_none());
        let windows = GpuDeviceChoice {
            token: "2".to_string(),
            name: "DXGI adapter".to_string(),
            inventory_index: Some(1),
        };
        let json = serde_json::to_value(&windows).unwrap();
        assert_eq!(json["inventory_index"], 1);
    }

    #[test]
    fn gpu_picker_ipc_and_diagnostics_omit_private_adapter_identity() {
        let (engine, dir) = gpu_picker_test_engine("private");
        let key = "private-adapter-key";
        engine
            .inner
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                KEY_WEBGPU_ADAPTER.to_string(),
                key.to_string(),
            )]))
            .unwrap()
            .wait()
            .unwrap();
        let prefs = engine.gpu_device_preferences().unwrap();
        assert!(prefs.unavailable);
        assert!(prefs.restart_required);
        assert!(!serde_json::to_string(&prefs).unwrap().contains(key));
        assert!(
            !serde_json::to_string(&engine.component_routing())
                .unwrap()
                .contains(key)
        );
        engine.set_gpu_device_preference(None).unwrap();
        assert!(!engine.gpu_device_preferences().unwrap().unavailable);
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    // SPEC-0012-R62
    #[test]
    fn component_routing_reports_disabled_and_not_installed_reranker_and_ocr() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        let dir = std::env::temp_dir().join(format!("seeky-routing-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();

        let routing = engine.component_routing();
        assert_eq!(routing.len(), 4, "must report all four component roles");
        assert_eq!(routing[0].role, seeky_core::ComponentRole::QueryEmbedding);
        assert_eq!(
            routing[1].role,
            seeky_core::ComponentRole::IndexingEmbedding
        );
        assert_eq!(routing[2].role, seeky_core::ComponentRole::Reranking);
        assert_eq!(routing[3].role, seeky_core::ComponentRole::Ocr);
        assert_eq!(
            routing[2].status,
            seeky_core::ComponentStatus::NotInstalled,
            "reranker pack is absent"
        );
        assert_eq!(
            routing[3].status,
            seeky_core::ComponentStatus::NotInstalled,
            "OCR pack is absent"
        );

        // Simulate an installed reranker pack directory with reranking disabled.
        let fake_rerank_dir = dir.join("rerank-pack");
        std::fs::create_dir_all(&fake_rerank_dir).unwrap();
        std::fs::write(fake_rerank_dir.join("model.json"), "{}").unwrap();
        if let Ok(mut slot) = engine.inner.rerank_dir.write() {
            *slot = Some(fake_rerank_dir);
        }
        let routing_after = engine.component_routing();
        assert_eq!(
            routing_after[2].status,
            seeky_core::ComponentStatus::Disabled,
            "installed reranker with reranking_enabled=false must report Disabled"
        );
        assert_eq!(routing_after[2].provider, None);

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0012-R64: a role that fell back to CPU after it loaded is reported
    // as CPU, not as the accelerator it was requested for.
    #[test]
    fn component_routing_reports_live_fallback_for_reranker_and_ocr() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        /// A cross-encoder loaded for WebGPU whose session fell back to CPU.
        struct FallenBackReranker {
            descriptor: seeky_core::ActiveModelDescriptor,
        }
        impl seeky_core::CrossEncoderReranker for FallenBackReranker {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                &self.descriptor
            }
            fn active_provider(&self) -> ProviderKind {
                ProviderKind::Cpu
            }
            fn score_pairs(
                &self,
                _query: &str,
                passages: &[&str],
                _options: seeky_core::RerankOptions,
                _cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<f32>, seeky_core::InferError> {
                Ok(vec![0.5; passages.len()])
            }
        }

        fn descriptor(role: seeky_core::ModelRole, id: &str) -> seeky_core::ActiveModelDescriptor {
            seeky_core::ActiveModelDescriptor {
                role,
                id: id.to_string(),
                revision: "r1".to_string(),
                component: "text".to_string(),
                modality: seeky_core::Modality::Text,
                variant_id: "fp32-cpu".to_string(),
                precision: seeky_core::Precision::Fp32,
                provider: ProviderKind::WebGpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: Some("tok-v1".to_string()),
                preprocessing: "tok-v1".to_string(),
                sha256: "b".repeat(64),
            }
        }

        let dir = scratch_dir("routing-live-fallback");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        engine.set_reranking_enabled(true).unwrap();
        // An installed reranker pack: the routing entry needs the directory to
        // report an installed model, exactly as the Settings card does.
        let pack = dir.join("rerank-pack");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("model.json"), "{}").unwrap();
        if let Ok(mut slot) = engine.inner.rerank_dir.write() {
            *slot = Some(pack);
        }
        engine.set_reranker_for_test(Some(Arc::new(FallenBackReranker {
            descriptor: descriptor(seeky_core::ModelRole::Rerank, "rerank/fixture"),
        })));
        engine
            .install_ocr_engine(crate::indexing::fake_ocr::StandInOcr::falling_back(
                descriptor(seeky_core::ModelRole::OcrRecognize, "ocr/fixture"),
                ProviderKind::Cpu,
            ))
            .unwrap();

        let routing = engine.component_routing();
        assert_eq!(
            routing[2].status,
            seeky_core::ComponentStatus::Active,
            "the reranker is loaded"
        );
        assert_eq!(
            routing[2].provider.map(|provider| provider.kind),
            Some(ProviderKind::Cpu),
            "the fallen-back reranker reports the provider serving it: {:?}",
            routing[2]
        );
        assert_eq!(
            routing[3].status,
            seeky_core::ComponentStatus::Active,
            "the OCR engine is loaded"
        );
        assert_eq!(
            routing[3].provider.map(|provider| provider.kind),
            Some(ProviderKind::Cpu),
            "the fallen-back OCR engine reports the provider serving it: {:?}",
            routing[3]
        );
        // The descriptor still names the requested provider, which is what the
        // routing entry must not report.
        assert_eq!(
            engine
                .inner
                .ocr
                .active_descriptor()
                .map(|desc| desc.provider),
            Some(ProviderKind::WebGpu)
        );

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0012-R62
    #[test]
    fn component_routing_keeps_physical_gpu_unknown_when_multiple_are_detected() {
        let gpus = [
            seeky_core::GpuInfo {
                vendor: seeky_core::GpuVendor::Nvidia,
                is_discrete: true,
                device_index: 0,
                device_name: Some("NVIDIA GeForce RTX 4090".to_string()),
                driver_version: None,
            },
            seeky_core::GpuInfo {
                vendor: seeky_core::GpuVendor::Intel,
                is_discrete: false,
                device_index: 1,
                device_name: Some("Intel(R) UHD Graphics 770".to_string()),
                driver_version: None,
            },
        ];
        assert_eq!(
            resolve_gpu_for_provider(ProviderId::cpu(), &gpus),
            None,
            "CPU provider must never attach a GPU device"
        );
        let default = provider_id_for_kind(ProviderKind::WebGpu);
        let second = ProviderId {
            device_index: 1,
            ..default
        };
        assert_eq!(resolve_gpu_for_provider(default, &gpus), None);
        assert_eq!(resolve_gpu_for_provider(second, &gpus), None);
        assert_eq!(resolve_gpu_for_provider(default, &[]), None);
        assert_eq!(
            resolve_gpu_for_provider(default, &gpus[..1]).as_ref(),
            gpus.first()
        );
        assert_eq!(resolve_gpu_for_provider(second, &gpus[..1]), None);
    }

    // SPEC-0012-R62
    #[test]
    fn benchmark_report_includes_model_ids_gpu_device_and_routing() {
        let timing = seeky_core::ProbeTiming {
            median_ms: 50.0,
            spread: None,
            samples: 5,
            capped: false,
        };
        let mut report = seeky_core::summarize_provider_benchmark(
            &[(
                seeky_core::BenchmarkComponentKind::Embedder,
                timing,
                Some(seeky_core::ProbeTiming {
                    median_ms: 20.0,
                    ..timing
                }),
            )],
            0.15,
            120,
        );
        report.components[0].model_id = Some("bekko-a8m".to_string());
        let gpus = vec![seeky_core::GpuInfo {
            vendor: seeky_core::GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 0,
            device_name: Some("NVIDIA GeForce RTX 3090".to_string()),
            driver_version: None,
        }];
        let routing = vec![seeky_core::ComponentRoutingEntry {
            role: seeky_core::ComponentRole::QueryEmbedding,
            status: seeky_core::ComponentStatus::Active,
            model_id: Some("bekko-a8m".to_string()),
            variant_id: Some("int8".to_string()),
            provider: Some(ProviderId::cpu()),
            gpu_device: None,
        }];
        attach_benchmark_context(&mut report, &gpus, routing.clone());
        assert_eq!(report.components[0].model_id.as_deref(), Some("bekko-a8m"));
        assert_eq!(
            report
                .gpu_device
                .as_ref()
                .and_then(|gpu| gpu.device_name.as_deref()),
            Some("NVIDIA GeForce RTX 3090")
        );
        assert_eq!(report.routing, routing);

        let mut multiple_gpus = gpus.clone();
        multiple_gpus.push(seeky_core::GpuInfo {
            vendor: seeky_core::GpuVendor::Intel,
            is_discrete: false,
            device_index: 1,
            device_name: Some("Intel Graphics".to_string()),
            driver_version: None,
        });
        let mut cpu_only = report.clone();
        cpu_only.components[0].webgpu = None;
        attach_benchmark_context(&mut report, &multiple_gpus, routing.clone());
        assert!(report.gpu_device.is_none(), "adapter identity is ambiguous");

        attach_benchmark_context(&mut cpu_only, &gpus, routing);
        assert!(cpu_only.gpu_device.is_none(), "the test measured CPU only");
    }

    /// S3.4: the reranked stage folds the per-pair cost it measured into the
    /// engine's rolling estimate, and the following pass predicts with it.
    ///
    /// The time source is a stepping fake, so the measurement is exact: one pair
    /// per micro-batch and one millisecond per clock read make a pass cost
    /// 1.0 ms per pair, and a three-millisecond clock makes the next one cost
    /// 3.0 ms, which the alpha-weighted average turns into 1.6 ms.
    #[test]
    fn engine_updates_rolling_rerank_per_pair_ms_estimate() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        /// A cross-encoder that always answers 0.5 and never touches a model.
        struct FixedReranker {
            descriptor: seeky_core::ActiveModelDescriptor,
        }
        impl FixedReranker {
            fn new() -> Self {
                Self {
                    descriptor: seeky_core::ActiveModelDescriptor {
                        role: seeky_core::ModelRole::Rerank,
                        id: "rerank/test/v1".into(),
                        revision: "r1".into(),
                        component: "text".into(),
                        modality: seeky_core::Modality::Text,
                        variant_id: "fp32-cpu".into(),
                        precision: seeky_core::Precision::Fp32,
                        provider: ProviderKind::Cpu,
                        dimension: None,
                        space_id: None,
                        parity_group: None,
                        tokenizer_revision: Some("tok-v1".into()),
                        preprocessing: "tok-v1/192/right/1/in_graph/true".into(),
                        sha256: "a".repeat(64),
                    },
                }
            }
        }
        impl seeky_core::CrossEncoderReranker for FixedReranker {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                &self.descriptor
            }
            fn score_pairs(
                &self,
                _query: &str,
                passages: &[&str],
                _options: seeky_core::RerankOptions,
                _cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<f32>, seeky_core::InferError> {
                Ok(vec![0.5; passages.len()])
            }
        }

        /// One millisecond per read (or `step`), starting at zero.
        struct StepClock {
            now: std::sync::Mutex<u64>,
            step: u64,
        }
        impl seeky_search::RerankTime for StepClock {
            fn now_ms(&self) -> u64 {
                let mut now = self.now.lock().expect("step clock");
                let value = *now;
                *now = now.saturating_add(self.step);
                value
            }
        }

        let directory =
            std::env::temp_dir().join(format!("seeky-rerank-estimate-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("scratch dir");
        let root = directory.join("corpus");
        std::fs::create_dir_all(&root).expect("corpus dir");
        std::fs::write(
            root.join("a.txt"),
            "The needle and the haystack share one passage so the reranker scores it.              A second sentence keeps the chunker from dropping the document, and the              third gives the pair enough text to be a real cross-encoder input.",
        )
        .expect("corpus file");
        let engine = Engine::open_lexical_for_test(
            EngineConfig {
                data_dir: directory.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("engine");
        engine.index_path(&root).expect("index");
        let mut ranking = engine.ranking_config();
        // SPEC-0010-R44 keeps the ten-pair floor for an enabled stage; the
        // corpus holds one document, so the pass sends one pair per call.
        ranking.rerank.enabled = true;
        ranking.rerank.documents = 10;
        ranking.rerank.passages_per_document = 1;
        ranking.rerank.max_pairs = 10;
        ranking.rerank.micro_batch = 1;
        ranking.rerank.latency_budget_ms = Some(10_000);
        ranking.rerank.skip_margin = None;
        engine.set_ranking_config(ranking).expect("ranking config");
        engine.set_reranker_for_test(Some(Arc::new(FixedReranker::new())));
        engine.set_rerank_clock_for_test(Some(Arc::new(StepClock {
            now: std::sync::Mutex::new(0),
            step: 1,
        })));

        let outcome = engine
            .search_ranked(
                &SearchRequest {
                    query: "needle".into(),
                    limit: Some(5),
                    utc_offset_minutes: None,
                    typing: false,
                },
                &SearchOptions::default(),
            )
            .expect("the first pass reranks");
        assert!(
            matches!(outcome.outcome.response.hits.len(), 1..),
            "the corpus has a hit"
        );
        assert_eq!(engine.inner.rerank_cost.get(), Some(1.0));

        // A different query is a cache miss, so the second pass measures again;
        // a three-millisecond clock makes it 3.0 ms per pair and the rolling
        // average lands at 0.3 * 3.0 + 0.7 * 1.0.
        engine.set_rerank_clock_for_test(Some(Arc::new(StepClock {
            now: std::sync::Mutex::new(0),
            step: 3,
        })));
        engine
            .search_ranked(
                &SearchRequest {
                    query: "haystack".into(),
                    limit: Some(5),
                    utc_offset_minutes: None,
                    typing: false,
                },
                &SearchOptions::default(),
            )
            .expect("the second pass reranks");
        let estimate = engine.inner.rerank_cost.get().expect("an estimate");
        assert!(
            (estimate - 1.6).abs() < 1e-9,
            "the estimate rolls towards the newest sample: {estimate}"
        );

        // Releasing the reranker drops the estimate with it: a different model
        // has a different cost.
        release_idle_reranker(&engine.inner);
        assert_eq!(engine.inner.rerank_cost.get(), None);
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn rerank_cost_estimate_reprobes_after_unsampled_passes() {
        // SPEC-0010-R67: a budget skip runs no inference, so it can never lower
        // the estimate. After `RERANK_COST_PROBE_AFTER` passes without a sample,
        // one pass runs without a prediction so the cost is measured again.
        let estimate = RerankCostEstimate::default();
        assert_eq!(estimate.for_pass(), None, "no estimate before a sample");
        estimate.record(20_000.0);
        for pass in 0..RERANK_COST_PROBE_AFTER {
            assert_eq!(estimate.for_pass(), Some(20_000.0), "pass {pass} predicts");
        }
        assert_eq!(estimate.for_pass(), None, "the next pass probes");
        assert_eq!(estimate.get(), Some(20_000.0), "probing keeps the estimate");
        assert_eq!(estimate.for_pass(), Some(20_000.0), "the count restarts");
        estimate.record(1.0);
        for _ in 0..RERANK_COST_PROBE_AFTER {
            assert!(estimate.for_pass().is_some(), "a sample restarts the count");
        }
        estimate.reset();
        assert_eq!(estimate.for_pass(), None, "a reset forgets the estimate");
    }

    #[test]
    fn budget_skip_does_not_lock_reranking_off() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        /// A cross-encoder that always answers 0.5 and never touches a model.
        struct FixedReranker {
            descriptor: seeky_core::ActiveModelDescriptor,
        }
        impl FixedReranker {
            fn new() -> Self {
                Self {
                    descriptor: seeky_core::ActiveModelDescriptor {
                        role: seeky_core::ModelRole::Rerank,
                        id: "rerank/test/v1".into(),
                        revision: "r1".into(),
                        component: "text".into(),
                        modality: seeky_core::Modality::Text,
                        variant_id: "fp32-cpu".into(),
                        precision: seeky_core::Precision::Fp32,
                        provider: ProviderKind::Cpu,
                        dimension: None,
                        space_id: None,
                        parity_group: None,
                        tokenizer_revision: Some("tok-v1".into()),
                        preprocessing: "tok-v1/192/right/1/in_graph/true".into(),
                        sha256: "a".repeat(64),
                    },
                }
            }
        }
        impl seeky_core::CrossEncoderReranker for FixedReranker {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                &self.descriptor
            }
            fn score_pairs(
                &self,
                _query: &str,
                passages: &[&str],
                _options: seeky_core::RerankOptions,
                _cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<f32>, seeky_core::InferError> {
                Ok(vec![0.5; passages.len()])
            }
        }

        /// One millisecond per read (or `step`), starting at zero.
        struct StepClock {
            now: std::sync::Mutex<u64>,
            step: u64,
        }
        impl seeky_search::RerankTime for StepClock {
            fn now_ms(&self) -> u64 {
                let mut now = self.now.lock().expect("step clock");
                let value = *now;
                *now = now.saturating_add(self.step);
                value
            }
        }

        let directory =
            std::env::temp_dir().join(format!("seeky-rerank-reprobe-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("scratch dir");
        let root = directory.join("corpus");
        std::fs::create_dir_all(&root).expect("corpus dir");
        std::fs::write(
            root.join("a.txt"),
            "The needle and the haystack share one passage so the reranker scores it.              A second sentence keeps the chunker from dropping the document, and the              third gives the pair enough text to be a real cross-encoder input.",
        )
        .expect("corpus file");
        let engine = Engine::open_lexical_for_test(
            EngineConfig {
                data_dir: directory.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("engine");
        engine.index_path(&root).expect("index");
        let mut ranking = engine.ranking_config();
        // SPEC-0010-R44 keeps the ten-pair floor for an enabled stage; the
        // corpus holds one document, so the pass sends one pair per call.
        ranking.rerank.enabled = true;
        ranking.rerank.documents = 10;
        ranking.rerank.passages_per_document = 1;
        ranking.rerank.max_pairs = 10;
        ranking.rerank.micro_batch = 1;
        ranking.rerank.latency_budget_ms = Some(10_000);
        ranking.rerank.skip_margin = None;
        engine.set_ranking_config(ranking).expect("ranking config");
        engine.set_reranker_for_test(Some(Arc::new(FixedReranker::new())));
        engine.set_rerank_clock_for_test(Some(Arc::new(StepClock {
            now: std::sync::Mutex::new(0),
            step: 1,
        })));
        // One slow pass left an estimate far above the budget: 20 s per pair
        // against a 10 s budget, so the ten-pair floor check skips the stage
        // before any inference, and a skipped pass records nothing.
        engine.inner.rerank_cost.record(20_000.0);
        let queries = [
            "needle", "haystack", "passage", "reranker", "sentence", "document", "chunker", "pair",
            "text",
        ];
        assert!(queries.len() > RERANK_COST_PROBE_AFTER as usize);
        for query in &queries[..RERANK_COST_PROBE_AFTER as usize] {
            engine
                .search_ranked(
                    &SearchRequest {
                        query: (*query).into(),
                        limit: Some(5),
                        utc_offset_minutes: None,
                        typing: false,
                    },
                    &SearchOptions::default(),
                )
                .expect("a skipped pass still answers");
            assert_eq!(
                engine.inner.rerank_cost.get(),
                Some(20_000.0),
                "a budget skip measures nothing"
            );
        }
        // The probe pass runs inference again and folds a one-millisecond
        // sample in, so a stale estimate cannot keep reranking off for good.
        engine
            .search_ranked(
                &SearchRequest {
                    query: queries[RERANK_COST_PROBE_AFTER as usize].into(),
                    limit: Some(5),
                    utc_offset_minutes: None,
                    typing: false,
                },
                &SearchOptions::default(),
            )
            .expect("the probe pass answers");
        let estimate = engine.inner.rerank_cost.get().expect("an estimate");
        assert!(
            (estimate - (0.3 * 1.0 + 0.7 * 20_000.0)).abs() < 1e-6,
            "the probe measured the reranker again: {estimate}"
        );
        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_session_counts_the_time_from_the_moment_the_engine_took_the_query() {
        // SPEC-0010-R44: the worker of the session is held back for all of the
        // S6 time before its pass begins, so no reranked list follows.
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        struct UnaskedReranker {
            descriptor: seeky_core::ActiveModelDescriptor,
        }
        impl seeky_core::CrossEncoderReranker for UnaskedReranker {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                &self.descriptor
            }
            fn score_pairs(
                &self,
                _query: &str,
                _passages: &[&str],
                _options: seeky_core::RerankOptions,
                _cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<f32>, seeky_core::InferError> {
                panic!("the search had no time left")
            }
        }

        let dir = scratch_dir("session-time-from-submission");
        let root = dir.join("docs");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("alpha.txt"), "needle in the haystack").unwrap();
        let engine = Engine::open_lexical_for_test(
            EngineConfig {
                data_dir: dir.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .unwrap();
        engine.index_path(&root).unwrap();
        let mut ranking = engine.ranking_config();
        ranking.rerank.enabled = true;
        ranking.rerank.skip_margin = None;
        engine.set_ranking_config(ranking).unwrap();
        engine.set_reranker_for_test(Some(Arc::new(UnaskedReranker {
            descriptor: seeky_core::ActiveModelDescriptor {
                role: seeky_core::ModelRole::Rerank,
                id: "rerank/fixture".to_string(),
                revision: "r1".to_string(),
                component: "text".to_string(),
                modality: seeky_core::Modality::Text,
                variant_id: "fp32-cpu".to_string(),
                precision: seeky_core::Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: Some("tok-v1".to_string()),
                preprocessing: "tok-v1".to_string(),
                sha256: "c".repeat(64),
            },
        })));

        // The worker reads this slot before its pass begins.
        let held = engine.inner.rerank_clock.write().unwrap();
        let session = engine
            .start_search(
                &SearchRequest {
                    query: "needle".into(),
                    limit: Some(5),
                    utc_offset_minutes: None,
                    typing: false,
                },
                &SearchSessionOptions::default(),
            )
            .unwrap();
        // Not a wait for anything: the search takes all of its time here.
        std::thread::sleep(std::time::Duration::from_millis(
            seeky_core::S6_RERANK_BUDGET_MS,
        ));
        drop(held);

        let mut refined = Vec::new();
        loop {
            match session.next() {
                crate::session::SearchPoll::Finished(_) => break,
                crate::session::SearchPoll::Update(update) => {
                    if update.stage == seeky_core::Emission::Refined {
                        refined.push(update.is_final);
                    }
                }
                crate::session::SearchPoll::Timeout => {}
            }
        }
        assert_eq!(refined, [true]);
        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_reranker_pack_for_test_populates_rerank_dir_for_routing_and_benchmark() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        let dir = scratch_dir("reranker-pack-for-test");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        engine.set_reranking_enabled(true).unwrap();

        let pack = dir.join("rerank-pack");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("model.json"), "{}").unwrap();

        engine.set_reranker_pack_for_test(Some(pack.clone()));
        assert_eq!(installed_rerank_dir(&engine.inner), Some(pack));
        let routing = engine.component_routing();
        assert_eq!(routing[2].role, seeky_core::ComponentRole::Reranking);
        assert_eq!(routing[2].status, seeky_core::ComponentStatus::Ready);

        engine.set_reranker_pack_for_test(None);
        assert_eq!(installed_rerank_dir(&engine.inner), None);
        let routing_after = engine.component_routing();
        assert_eq!(
            routing_after[2].status,
            seeky_core::ComponentStatus::NotInstalled
        );

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_ocr_pack_for_test_registers_ocr_dir_without_debug_env_override() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        let dir = scratch_dir("ocr-pack-for-test");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        engine.set_ocr_enabled(true).unwrap();

        let pack = dir.join("ocr-pack");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("model.json"), "{}").unwrap();

        // Loading the placeholder manifest fails, but the override directory is
        // persisted before loading so routing and benchmark_providers see it
        // even in release builds where `SEEKY_OCR_DIR` is ignored.
        let _ = engine.set_ocr_pack_for_test(Some(pack.clone()));
        assert_eq!(installed_ocr_dir(&engine.inner), Some(pack));
        let routing = engine.component_routing();
        assert_eq!(routing[3].role, seeky_core::ComponentRole::Ocr);
        assert_eq!(routing[3].status, seeky_core::ComponentStatus::Ready);

        assert!(!engine.set_ocr_pack_for_test(None).expect("clear ocr pack"));
        assert!(engine.inner.ocr_dir.read().expect("ocr_dir").is_none());

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0012-R65: `set_provider_policy` updates `self.inner.backend` so a
    // subsequent `status()` call observes the new backend without waiting for a
    // session load.
    #[test]
    fn set_provider_policy_updates_stored_backend_for_subsequent_status() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        let dir = scratch_dir("policy-updates-stored-backend");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();

        let returned = engine
            .set_provider_policy(ProviderPolicy::Explicit(ProviderKind::WebGpu))
            .unwrap();
        assert_eq!(returned.backend, "webgpu");
        let subsequent = engine.status().unwrap();
        assert_eq!(subsequent.backend, "webgpu");
        assert_eq!(subsequent.backend_label, "WebGPU");

        let returned = engine
            .set_provider_policy(ProviderPolicy::Explicit(ProviderKind::Cpu))
            .unwrap();
        assert_eq!(returned.backend, "cpu");
        let subsequent = engine.status().unwrap();
        assert_eq!(subsequent.backend, "cpu");
        assert_eq!(subsequent.backend_label, "CPU");

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // `select_backend` releases any resident reranker just as
    // `set_provider_policy` does so no session lingers on the old provider.
    #[test]
    fn select_backend_releases_resident_reranker() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        struct DummyReranker {
            descriptor: seeky_core::ActiveModelDescriptor,
        }
        impl seeky_core::CrossEncoderReranker for DummyReranker {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                &self.descriptor
            }
            fn score_pairs(
                &self,
                _query: &str,
                passages: &[&str],
                _options: seeky_core::RerankOptions,
                _cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<f32>, seeky_core::InferError> {
                Ok(vec![0.5; passages.len()])
            }
        }

        let dir = scratch_dir("select-backend-releases-reranker");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        engine.set_reranker_for_test(Some(Arc::new(DummyReranker {
            descriptor: seeky_core::ActiveModelDescriptor {
                role: seeky_core::ModelRole::Rerank,
                id: "rerank/fixture".to_string(),
                revision: "r1".to_string(),
                component: "text".to_string(),
                modality: seeky_core::Modality::Text,
                variant_id: "fp32-cpu".to_string(),
                precision: seeky_core::Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: Some("tok-v1".to_string()),
                preprocessing: "tok-v1".to_string(),
                sha256: "b".repeat(64),
            },
        })));
        assert!(engine.inner.reranker.read().expect("reranker").is_some());

        let status = engine.set_backend(Backend::WebGpu).unwrap();
        assert_eq!(status.backend, "webgpu");
        assert!(
            engine.inner.reranker.read().expect("reranker").is_none(),
            "select_backend must release any resident reranker"
        );

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Plan S2.1: SettingsView calls `set_provider_policy` followed by
    // `probe_backend` (`select_backend`). When the policy is already in force,
    // `select_backend` must not perform a second engine/OCR teardown.
    #[test]
    fn set_provider_policy_then_select_backend_does_not_double_reset_engine() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        let dir = scratch_dir("no-double-reset-backend");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        let gen_before = engine.inner.engine_load_gen.load(Ordering::SeqCst);

        engine
            .set_provider_policy(ProviderPolicy::Explicit(ProviderKind::WebGpu))
            .unwrap();
        let gen_after_policy = engine.inner.engine_load_gen.load(Ordering::SeqCst);
        assert_eq!(gen_after_policy, gen_before + 1);

        let status = engine.set_backend(Backend::WebGpu).unwrap();
        assert_eq!(status.backend, "webgpu");
        assert_eq!(
            engine.inner.engine_load_gen.load(Ordering::SeqCst),
            gen_after_policy,
            "select_backend for the already-active policy must not trigger a second teardown"
        );

        // Switching to a different policy still resets once.
        let status_cpu = engine.set_backend(Backend::Cpu).unwrap();
        assert_eq!(status_cpu.backend, "cpu");
        assert_eq!(
            engine.inner.engine_load_gen.load(Ordering::SeqCst),
            gen_after_policy + 1
        );

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ADR-0073 decision 6: `discard_calibration` advances the epoch, removes
    // current-fingerprint measurements (or restores a pre-calibration snapshot),
    // and clears resident sessions so `Auto` stays on CPU.
    #[test]
    fn discard_calibration_removes_current_fingerprint_measurements() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }

        // Pure environment-filtering check: current-fingerprint records are
        // removed while records from another runtime/device stay intact.
        let current = seeky_core::MeasurementEnvironment::new("1.22.0", "windows-x86_64");
        let mut table = MeasurementTable {
            records: vec![
                measurement(Workload::Query, "1.22.0", "windows-x86_64"),
                measurement(Workload::Indexing, "1.22.0", "windows-x86_64"),
                measurement(Workload::Query, "1.21.0", "windows-x86_64"),
                measurement(Workload::Query, "1.22.0", "linux-x86_64"),
            ],
            ..MeasurementTable::empty()
        };
        discard_environment_measurements(&mut table, Some(&current));
        assert_eq!(table.records.len(), 2);
        assert!(
            table.records.iter().all(|record| !current.matches(record)),
            "all current-fingerprint records must be removed"
        );

        // Engine-level discard: writes cleared measurements.json, increments
        // calibration_epoch, and restores a snapshot when one was recorded.
        let dir = scratch_dir("discard-calibration");
        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        let path = measurements_path(&engine.inner.cache_dir);
        let seeded = MeasurementTable {
            records: vec![measurement(Workload::Query, "1.22.0", "windows-x86_64")],
            ..MeasurementTable::empty()
        };
        save_measurements_file(&path, &seeded).unwrap();
        assert_eq!(load_measurements_file(&path).records.len(), 1);

        let epoch_before = engine.inner.calibration_epoch.load(Ordering::SeqCst);
        engine.discard_calibration().unwrap();
        assert_eq!(
            engine.inner.calibration_epoch.load(Ordering::SeqCst),
            epoch_before + 1
        );
        assert!(
            load_measurements_file(&path).records.is_empty(),
            "discard_calibration removes current-schema measurements from disk"
        );

        // Snapshot restoration path: a pre-calibration table is restored over
        // records written during an in-flight calibration run.
        let pre_snapshot = MeasurementTable {
            records: vec![measurement(Workload::Query, "1.21.0", "other-host")],
            ..MeasurementTable::empty()
        };
        *engine.inner.calibration_snapshot.lock().unwrap() = Some(pre_snapshot.clone());
        save_measurements_file(&path, &seeded).unwrap();
        engine.discard_calibration().unwrap();
        assert_eq!(load_measurements_file(&path).records, pre_snapshot.records);

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_list_is_not_shared_between_typing_and_not() {
        // SPEC-0002-R75: the two requests have different lists.
        let ranking = RankingConfig::default();
        let digest = |typing| refined_request_digest("contrato", typing, None, 10, 0, &ranking);
        assert_ne!(digest(false), digest(true));
        assert_eq!(digest(true), digest(true));
    }

    #[test]
    fn refined_handoff_respects_semantic_availability_telemetry_and_clear() {
        struct NoopEvents;
        impl EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &IndexProgress) {}
            fn index_health(&self, _health: &IndexHealth) {}
        }
        struct StubReranker {
            descriptor: seeky_core::ActiveModelDescriptor,
        }
        impl seeky_core::CrossEncoderReranker for StubReranker {
            fn descriptor(&self) -> &seeky_core::ActiveModelDescriptor {
                &self.descriptor
            }
            fn score_pairs(
                &self,
                _query: &str,
                passages: &[&str],
                _options: seeky_core::RerankOptions,
                _cancel: &seeky_core::CancelToken,
            ) -> std::result::Result<Vec<f32>, seeky_core::InferError> {
                Ok(vec![0.5; passages.len()])
            }
        }
        fn drain_session(session: &SearchSession) {
            loop {
                match session.next() {
                    crate::session::SearchPoll::Finished(_) => break,
                    crate::session::SearchPoll::Update(_) | crate::session::SearchPoll::Timeout => {
                    }
                }
            }
        }

        let dir = scratch_dir("refined-handoff-hardening");
        let root = dir.join("docs");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("alpha.txt"), "needle in the haystack").unwrap();

        let cfg = EngineConfig {
            data_dir: dir.join("data"),
            resource_dir: None,
        };
        let engine = Engine::open_lexical_for_test(cfg, Arc::new(NoopEvents)).unwrap();
        let clock = Arc::new(crate::indexing::FakeClock::new(100_000));
        engine.set_clock_for_test(clock.clone());
        engine.index_path(&root).unwrap();

        let mut ranking = engine.ranking_config();
        ranking.rerank.enabled = true;
        ranking.rerank.documents = 10;
        ranking.rerank.passages_per_document = 1;
        ranking.rerank.max_pairs = 10;
        ranking.rerank.micro_batch = 1;
        ranking.rerank.latency_budget_ms = Some(10_000);
        ranking.rerank.skip_margin = None;
        engine.set_ranking_config(ranking.clone()).unwrap();

        let reranker: Arc<dyn seeky_core::CrossEncoderReranker> = Arc::new(StubReranker {
            descriptor: seeky_core::ActiveModelDescriptor {
                role: seeky_core::ModelRole::Rerank,
                id: "rerank/fixture".to_string(),
                revision: "r1".to_string(),
                component: "text".to_string(),
                modality: seeky_core::Modality::Text,
                variant_id: "fp32-cpu".to_string(),
                precision: seeky_core::Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: Some("tok-v1".to_string()),
                preprocessing: "tok-v1".to_string(),
                sha256: "c".repeat(64),
            },
        });
        engine.set_reranker_for_test(Some(Arc::clone(&reranker)));

        let request = SearchRequest {
            query: "needle".into(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        };
        let populate_tier1 = |telemetry: bool| {
            let options = SearchSessionOptions {
                search: SearchOptions {
                    telemetry,
                    ..SearchOptions::default()
                },
                stop_after: Some(seeky_core::Emission::Refined),
                ..SearchSessionOptions::default()
            };
            let session = engine.start_search(&request, &options).unwrap();
            drain_session(&session);
        };

        // 1. A full pass (`stop_after: None`) must NOT populate the handoff slot.
        let full_session = engine
            .start_search(&request, &SearchSessionOptions::default())
            .unwrap();
        drain_session(&full_session);
        assert!(
            engine.inner.refined_handoff.lock().unwrap().is_none(),
            "full pass must not populate refined_handoff"
        );

        // 2. Tier 1 populates the slot; a telemetry mismatch must miss and drop it.
        populate_tier1(false);
        let stored_key = engine
            .inner
            .refined_handoff
            .lock()
            .unwrap()
            .as_ref()
            .expect("tier 1 must populate refined_handoff")
            .key
            .clone();
        assert!(!stored_key.semantic_available);
        assert!(!stored_key.telemetry);

        let mut telemetry_mismatch = stored_key.clone();
        telemetry_mismatch.telemetry = true;
        assert!(
            take_refined_handoff(&engine.inner, &telemetry_mismatch).is_none(),
            "handoff must not match when telemetry flag differs"
        );
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());

        // 3. Semantic availability mismatch must miss and drop the slot.
        populate_tier1(false);
        let mut semantic_mismatch = stored_key.clone();
        semantic_mismatch.semantic_available = true;
        assert!(
            take_refined_handoff(&engine.inner, &semantic_mismatch).is_none(),
            "handoff must not match when semantic_available differs"
        );
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());

        // The offset is part of the key: the same words at another offset can
        // name other days (SPEC-0002-R61, R72).
        let elsewhere = SearchRequest {
            utc_offset_minutes: Some(-180),
            ..request.clone()
        };
        let session = engine
            .start_search(
                &elsewhere,
                &SearchSessionOptions {
                    stop_after: Some(seeky_core::Emission::Refined),
                    ..SearchSessionOptions::default()
                },
            )
            .unwrap();
        drain_session(&session);
        let slot = engine.inner.refined_handoff.lock().unwrap();
        let other_digest = slot.as_ref().map(|entry| entry.key.digest.clone());
        drop(slot);
        assert!(other_digest.is_some_and(|digest| digest != stored_key.digest));
        clear_refined_handoff(&engine.inner);

        // So is whether the person is typing (SPEC-0002-R75).
        let while_typing = SearchRequest {
            typing: true,
            ..request.clone()
        };
        let session = engine
            .start_search(
                &while_typing,
                &SearchSessionOptions {
                    stop_after: Some(seeky_core::Emission::Refined),
                    ..SearchSessionOptions::default()
                },
            )
            .unwrap();
        drain_session(&session);
        let slot = engine.inner.refined_handoff.lock().unwrap();
        let other_digest = slot.as_ref().map(|entry| entry.key.digest.clone());
        drop(slot);
        assert!(other_digest.is_some_and(|digest| digest != stored_key.digest));
        // The upgrade of a kept list carries the words to mark too (R76).
        let session = engine
            .start_search(&while_typing, &SearchSessionOptions::default())
            .unwrap();
        let mut marked = Vec::new();
        loop {
            match session.next() {
                crate::session::SearchPoll::Finished(_) => break,
                crate::session::SearchPoll::Update(update) => marked.push(update.marks),
                crate::session::SearchPoll::Timeout => {}
            }
        }
        assert_eq!(marked.len(), 1, "one update: the kept list was used");
        assert!(marked[0][0].text == "needle" && marked[0][0].start);
        clear_refined_handoff(&engine.inner);

        // 4. Advancing the clock past REFINED_HANDOFF_TTL_MS expires the slot.
        populate_tier1(false);
        clock.advance(REFINED_HANDOFF_TTL_MS + 1);
        assert!(
            take_refined_handoff(&engine.inner, &stored_key).is_none(),
            "expired handoff must be dropped"
        );
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());

        // 5. Explicit invalidation entry points clear the handoff slot.
        populate_tier1(false);
        engine.clear_query_cache();
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());

        populate_tier1(false);
        engine.set_ranking_config(ranking).unwrap();
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());

        populate_tier1(false);
        engine.set_reranking_enabled(false).unwrap();
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());
        engine.set_reranking_enabled(true).unwrap();
        engine.set_reranker_for_test(Some(Arc::clone(&reranker)));

        populate_tier1(false);
        engine.set_provider_policy(ProviderPolicy::Auto).unwrap();
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());
        engine.set_reranker_for_test(Some(Arc::clone(&reranker)));

        populate_tier1(false);
        engine.discard_calibration().unwrap();
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());
        engine.set_reranker_for_test(Some(Arc::clone(&reranker)));

        populate_tier1(false);
        engine.set_backend(Backend::Cpu).unwrap();
        assert!(engine.inner.refined_handoff.lock().unwrap().is_none());

        engine.shutdown().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
