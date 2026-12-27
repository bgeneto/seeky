//! Session abstraction: named tensors, the `SessionRunner` trait, and the
//! explicit-path ONNX Runtime implementation (SPEC-0005 §4.3, R6, R18).
//!
//! `SessionRunner` is crate-private so every hardware-free test can substitute
//! a deterministic fake and `ort` never appears in a public signature.

use crate::Result;
use crate::cpu::{PlacedThreads, SystemPlacer};
use half::f16;
use ort::environment::Environment;
use ort::session::{
    Session, SessionInputValue,
    builder::{GraphOptimizationLevel, PrepackedWeights},
};
use ort::value::TensorRef;
use seeky_core::{
    InferError, Precision, ProviderKind, ProviderPolicy, ShapeMode, TensorDtype, TensorSpec,
    ThreadPlacement, Workload,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
};

/// Thread and batching limits of one session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SessionLimits {
    pub intra_op_threads: usize,
    pub inter_op_threads: usize,
    /// Where the threads ask to run.
    pub placement: ThreadPlacement,
}

/// Tensor payload of one named input or output.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TensorValues {
    I64(Vec<i64>),
    F32(Vec<f32>),
    /// Logical `f32` values; the real runner converts on the boundary.
    F16(Vec<f32>),
}

impl TensorValues {}

/// One named tensor with its declared dtype and shape.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NamedTensor {
    pub name: String,
    pub dtype: TensorDtype,
    pub shape: Vec<usize>,
    pub values: TensorValues,
}

impl NamedTensor {
    pub(crate) fn i64(name: &str, shape: Vec<usize>, values: Vec<i64>) -> Self {
        Self {
            name: name.to_string(),
            dtype: TensorDtype::I64,
            shape,
            values: TensorValues::I64(values),
        }
    }

    pub(crate) fn f32(name: &str, shape: Vec<usize>, values: Vec<f32>) -> Self {
        Self {
            name: name.to_string(),
            dtype: TensorDtype::F32,
            shape,
            values: TensorValues::F32(values),
        }
    }

    pub(crate) fn f32_values(&self) -> Result<&[f32]> {
        match &self.values {
            TensorValues::F32(values) | TensorValues::F16(values) => Ok(values),
            _ => Err(InferError::ShapeMismatch {
                expected: "f32".to_string(),
                got: format!("{:?}", self.dtype),
            }),
        }
    }
}

/// Shared weight-sharing handle attached to paired Query/Indexing sessions
/// (ADR-0071, SPEC-0005-R31).
///
/// Carries a deterministic identity for hardware-free tests and lazily
/// initializes an ORT [`PrepackedWeights`] container only inside
/// [`OrtSessionRunner::create`] once the ORT runtime is loaded.
#[derive(Clone)]
pub(crate) struct SharedWeights {
    id: u64,
    container: Arc<OnceLock<PrepackedWeights>>,
}

impl std::fmt::Debug for SharedWeights {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedWeights")
            .field("id", &self.id)
            .finish()
    }
}

impl SharedWeights {
    pub(crate) fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            container: Arc::new(OnceLock::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    fn get_or_init(&self) -> &PrepackedWeights {
        self.container.get_or_init(PrepackedWeights::new)
    }
}

/// Everything needed to create one session.
///
/// `workload`, `precision`, `shape_mode`, `model_id`, and `variant_id` are part
/// of the factory contract: the CPU adapter reads the paths and limits, tests
/// read the rest, and Phase 5 EP registration consumes the hints.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct SessionSpec {
    pub provider: ProviderKind,
    pub workload: Workload,
    pub precision: Precision,
    pub file: PathBuf,
    pub intra_op_threads: usize,
    pub inter_op_threads: usize,
    /// Where the threads that ONNX Runtime creates ask to run. The default
    /// leaves them to the runtime.
    pub placement: ThreadPlacement,
    pub graph_optimization: Option<String>,
    pub cache_path: Option<PathBuf>,
    pub shape_mode: ShapeMode,
    pub model_id: String,
    pub variant_id: String,
    pub shared_weights: Option<SharedWeights>,
}

/// How one session uses its threads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ThreadSettings {
    pub intra_op_threads: usize,
    pub spinning: bool,
}

/// The threads that the session of `spec` really gets. An indexing session on
/// an accelerator only waits on the CPU, so it gets one thread, and no indexing
/// session spins: waiting threads that spin cost energy and gain no speed. The
/// spec keeps the CPU budget, which the CPU stand-in of the session needs.
pub(crate) fn thread_settings(spec: &SessionSpec) -> ThreadSettings {
    let indexing = spec.workload == Workload::Indexing;
    let intra_op_threads = if indexing && spec.provider != ProviderKind::Cpu {
        1
    } else {
        spec.intra_op_threads.max(1)
    };
    ThreadSettings {
        intra_op_threads,
        spinning: !indexing,
    }
}

/// A runnable session. `ort` requires `&mut self`, so every pool holds a lock.
///
/// `inputs` is borrowed so a fallback wrapper never copies a tensor to reach the
/// primary provider; ONNX Runtime reads the caller's buffer for the duration of
/// the run (S4.2, ADR-0071).
pub(crate) trait SessionRunner: Send {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>>;

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()>;

    fn set_accelerator_allowed(&mut self, _allowed: bool) {}

    fn serving_cpu_fallback(&self) -> bool {
        false
    }

    /// Enable or disable per-run ORT memory arena shrinkage (ADR-0071).
    fn set_shrink_arena(&mut self, _shrink: bool) {}
}

/// ONNX Runtime session builder, kept crate-private so no ORT type crosses the
/// crate boundary (SPEC-0005-R8, SPEC-0012-R1). EP loaders register here.
pub(crate) type SessionBuilder = ort::session::builder::SessionBuilder;

/// Creates sessions. Production uses [`OrtFactory`]; tests use fake runners.
pub(crate) trait SessionFactory: Send + Sync {
    fn create(&self, spec: &SessionSpec) -> Result<Box<dyn SessionRunner>>;
}

/// Production factory backed by the real ONNX Runtime.
pub(crate) struct OrtFactory {
    pub(crate) webgpu_selection: std::sync::Arc<crate::webgpu_adapter::WebGpuSelection>,
    pub(crate) webgpu_bound: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl SessionFactory for OrtFactory {
    fn create(&self, spec: &SessionSpec) -> Result<Box<dyn SessionRunner>> {
        let binding = if spec.provider == ProviderKind::WebGpu {
            self.webgpu_selection.binding()?
        } else {
            None
        };
        let runner = OrtSessionRunner::create(spec, binding.as_ref())?;
        if binding.is_some() {
            self.webgpu_bound
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(Box::new(runner))
    }
}

/// Process-wide ORT runtime: the loaded library path, its environment, and the
/// optional WebGPU plugin library (SPEC-0005-R6, SPEC-0012-R39).
pub(crate) struct OrtRuntime {
    path: PathBuf,
    environment: Environment,
    /// Set at init when the pack is already installed, or later when it is
    /// installed while the app runs. The plugin itself is registered lazily, on
    /// the first WebGPU session, so attaching a path never loads anything.
    webgpu_library: OnceLock<PathBuf>,
}

impl OrtRuntime {
    /// The process environment used to create sessions.
    pub(crate) fn environment(&self) -> &Environment {
        &self.environment
    }

    /// The configured WebGPU plugin, if any.
    pub(crate) fn webgpu_library(&self) -> Option<&Path> {
        self.webgpu_library.get().map(PathBuf::as_path)
    }

    /// Record the WebGPU plugin installed after the runtime started. The
    /// first path wins: a process registers one plugin (SPEC-0012-R39).
    pub(crate) fn attach_webgpu_library(&self, library: &Path) {
        let _ = self.webgpu_library.set(library.to_path_buf());
    }
}

/// Process-wide ORT initialization, by explicit absolute path (R6).
static ORT_RUNTIME: OnceLock<OrtRuntime> = OnceLock::new();

/// Initialize ONNX Runtime from an explicit path; idempotent for the same path.
///
/// `webgpu_library` is the absolute path of the WebGPU EP plugin inside the
/// asset cache. It is recorded but not loaded here: a missing or broken plugin
/// must leave CPU search working, so registration happens on the first WebGPU
/// session and a failure becomes a typed provider fallback (SPEC-0012-R7).
pub(crate) fn init_runtime(path: &Path, webgpu_library: Option<&Path>) -> Result<()> {
    if !path.is_file() {
        return Err(InferError::MissingAsset {
            kind: seeky_core::AssetKind::Runtime,
        });
    }
    let canonical = path
        .canonicalize()
        .map_err(|error| InferError::Io(error.kind()))?;
    if let Some(existing) = ORT_RUNTIME.get() {
        return if existing.path == canonical {
            Ok(())
        } else {
            Err(InferError::Io(std::io::ErrorKind::AlreadyExists))
        };
    }
    let environment = ort::init_from(canonical.to_string_lossy().to_string())
        .map_err(|error| {
            log_ort_error("init_from", ProviderKind::Cpu, &error);
            runtime_error(ProviderKind::Cpu, -1)
        })?
        .build()
        .map_err(|error| {
            log_ort_error("env_build", ProviderKind::Cpu, &error);
            runtime_error(ProviderKind::Cpu, -1)
        })?;
    let slot = OnceLock::new();
    if let Some(library) = webgpu_library {
        let _ = slot.set(library.to_path_buf());
    }
    let _ = ORT_RUNTIME.set(OrtRuntime {
        path: canonical,
        environment,
        webgpu_library: slot,
    });
    Ok(())
}

/// The process runtime, once [`init_runtime`] has succeeded.
pub(crate) fn runtime() -> Result<&'static OrtRuntime> {
    ORT_RUNTIME.get().ok_or(InferError::MissingAsset {
        kind: seeky_core::AssetKind::Runtime,
    })
}

/// Real ONNX Runtime session.
pub(crate) struct OrtSessionRunner {
    session: Session,
    limits: SessionLimits,
    provider: ProviderKind,
    shrink_arena: bool,
    shrink_supported: bool,
    /// Keeps the shared prepacked-weights container alive for the session's
    /// lifetime (ADR-0071).
    _shared_weights: Option<SharedWeights>,
}

impl OrtSessionRunner {
    pub(crate) fn create(
        spec: &SessionSpec,
        binding: Option<&crate::webgpu_adapter::AdapterBinding>,
    ) -> Result<Self> {
        if !spec.file.is_file() {
            return Err(InferError::MissingAsset {
                kind: seeky_core::AssetKind::ModelWeights,
            });
        }
        let runtime = runtime()?;
        let _webgpu_guard =
            (spec.provider == ProviderKind::WebGpu).then(crate::webgpu::session_lock);
        let provider = spec.provider;
        let mut builder = Session::builder(runtime.environment()).map_err(|error| {
            log_ort_error("session_builder", provider, &error);
            runtime_error(provider, -1)
        })?;
        let threads = thread_settings(spec);
        builder = builder
            .with_intra_threads(threads.intra_op_threads)
            .map_err(|error| {
                log_ort_error("with_intra_threads", provider, &error);
                runtime_error(provider, -1)
            })?;
        if !threads.spinning {
            builder = builder.with_intra_op_spinning(false).map_err(|error| {
                log_ort_error("with_intra_op_spinning", provider, &error);
                runtime_error(provider, -1)
            })?;
        }
        builder = builder
            .with_inter_threads(spec.inter_op_threads)
            .map_err(|error| {
                log_ort_error("with_inter_threads", provider, &error);
                runtime_error(provider, -1)
            })?;
        // Only a session that asks for a place gets threads of our own.
        if spec.placement != ThreadPlacement::default() {
            let threads = PlacedThreads::new(Arc::new(SystemPlacer), spec.placement);
            builder = builder.with_thread_manager(threads).map_err(|error| {
                log_ort_error("with_thread_manager", provider, &error);
                runtime_error(provider, -1)
            })?;
        }
        if let Some(level) = optimization_level(spec.graph_optimization.as_deref()) {
            builder = builder.with_optimization_level(level).map_err(|error| {
                log_ort_error("with_optimization_level", provider, &error);
                runtime_error(provider, -1)
            })?;
        }
        if let Some(cache_path) = optimization_cache_path(spec.cache_path.as_deref()) {
            if let Some(parent) = cache_path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| InferError::Io(error.kind()))?;
            }
            builder = builder
                .with_optimized_model_path(cache_path)
                .map_err(|error| {
                    log_ort_error("with_optimized_model_path", provider, &error);
                    runtime_error(provider, -1)
                })?;
        }
        match spec.provider {
            ProviderKind::Cpu => {}
            ProviderKind::WebGpu => {
                let library = runtime
                    .webgpu_library()
                    .ok_or(InferError::ProviderUnavailable {
                        provider: ProviderKind::WebGpu,
                    })?;
                builder =
                    crate::webgpu::configure(builder, runtime.environment(), library, binding)?;
            }
            other => {
                // NPU provider kinds are registered by their own work
                // packages; until then they fail closed so the caller falls
                // back to CPU with an event (SPEC-0012-R7).
                return Err(InferError::ProviderUnavailable { provider: other });
            }
        }
        if let Some(shared) = &spec.shared_weights {
            builder = builder
                .with_prepacked_weights(shared.get_or_init())
                .map_err(|error| {
                    log_ort_error("with_prepacked_weights", provider, &error);
                    runtime_error(provider, -1)
                })?;
        }
        let session = builder.commit_from_file(&spec.file).map_err(|error| {
            log_ort_error("commit_from_file", provider, &error);
            runtime_error(provider, -1)
        })?;
        Ok(Self {
            session,
            limits: SessionLimits {
                intra_op_threads: spec.intra_op_threads,
                inter_op_threads: spec.inter_op_threads,
                placement: spec.placement,
            },
            provider: spec.provider,
            shrink_arena: false,
            shrink_supported: true,
            _shared_weights: spec.shared_weights.clone(),
        })
    }
}

fn runtime_error(provider: ProviderKind, code: i32) -> InferError {
    InferError::Runtime { provider, code }
}

/// Emit a redacted, single-line warning for an ONNX Runtime error so operator
/// logs preserve the underlying failure cause (such as DXC shader compilation
/// errors) without leaking filesystem paths (SPEC-0017).
pub(crate) fn log_ort_error(
    stage: &'static str,
    provider: ProviderKind,
    error: &impl std::fmt::Display,
) {
    let summary = redact_ort_error(&error.to_string());
    tracing::warn!(stage, ?provider, detail = %summary, "onnx runtime call failed");
}

/// Collapse an ORT error to its first non-empty line, redact any drive-letter
/// or POSIX-style filesystem path tokens, and bound its length.
fn redact_ort_error(message: &str) -> String {
    const MAX_LEN: usize = 240;
    let first = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("unknown runtime error");
    let mut out = String::with_capacity(first.len().min(MAX_LEN));
    for (idx, token) in first.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let looks_like_path = token.contains('\\')
            || token.starts_with('/')
            || (token.len() >= 3
                && token.as_bytes()[0].is_ascii_alphabetic()
                && token.as_bytes()[1] == b':'
                && (token.as_bytes()[2] == b'\\' || token.as_bytes()[2] == b'/'));
        if looks_like_path {
            out.push_str("<path>");
        } else {
            out.push_str(token);
        }
        if out.len() >= MAX_LEN {
            out.truncate(out.floor_char_boundary(MAX_LEN));
            break;
        }
    }
    out
}

fn optimization_level(value: Option<&str>) -> Option<GraphOptimizationLevel> {
    match value.unwrap_or("all") {
        "disable" => Some(GraphOptimizationLevel::Level1),
        "basic" => Some(GraphOptimizationLevel::Level1),
        "extended" => Some(GraphOptimizationLevel::Level2),
        "all" => Some(GraphOptimizationLevel::Level3),
        _ => None,
    }
}

impl SessionRunner for OrtSessionRunner {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>> {
        // F16 inputs need a widened buffer; keep it alive for the run so every
        // tensor below can borrow its payload instead of owning a copy.
        let widened: Vec<Option<Vec<f16>>> = inputs
            .iter()
            .map(|input| match &input.values {
                TensorValues::F16(values) => {
                    Some(values.iter().map(|value| f16::from_f32(*value)).collect())
                }
                _ => None,
            })
            .collect();
        // Per-run arena shrinkage is a CPU-session option only until the WebGPU
        // EP's allocator name is validated (ADR-0071, S4.2): a rejected option
        // would cost a GPU run for no benefit.
        let mut supported = self.shrink_supported;
        let target = arena_shrink_target(self.provider, self.shrink_arena && supported);
        let options = target.and_then(|target| {
            match ort::session::RunOptions::new().and_then(|mut options| {
                options.set(ARENA_SHRINK_OPTION, target)?;
                Ok(options)
            }) {
                Ok(options) => Some(options),
                Err(_) => {
                    // Fail open: the runtime build does not know the option.
                    supported = false;
                    None
                }
            }
        });
        // A runtime that rejects the option at run time must not fail the call
        // nor fail the provider over: shrink is switched off for this session
        // and the same run is repeated without it (ADR-0071).
        let provider = self.provider;
        let rows = run_fail_open(&mut supported, options.as_ref(), |options| {
            let available = match options {
                Some(options) => self
                    .session
                    .run_with_options(feeds(inputs, &widened, provider)?, options),
                None => self.session.run(feeds(inputs, &widened, provider)?),
            }
            .map_err(|error| {
                log_ort_error("session_run", provider, &error);
                runtime_error(provider, -1)
            })?;
            extract_outputs(&available, outputs)
        });
        self.shrink_supported = supported;
        rows
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        if limits == self.limits {
            return Ok(());
        }
        // ORT session thread counts are fixed at creation; the caller rebuilds
        // the indexing session lazily instead (SPEC-0005 §5.4). Only the
        // bookkeeping changes here so a no-op reconfigure is not an error.
        self.limits = limits;
        Ok(())
    }

    fn set_shrink_arena(&mut self, shrink: bool) {
        self.shrink_arena = shrink;
    }
}

/// ORT session option that shrinks the memory arena after one run (ADR-0071).
const ARENA_SHRINK_OPTION: &str = "memory.enable_memory_arena_shrinkage";
/// The allocator list a CPU session shrinks.
///
/// The WebGPU EP's allocator name is not validated yet, so no GPU session asks
/// for shrinkage: an EP that rejects the name would cost a GPU run.
const CPU_ARENA_SHRINK_TARGET: &str = "cpu:0";

/// The arena-shrink target a session may ask for, if any (ADR-0071).
fn arena_shrink_target(provider: ProviderKind, enabled: bool) -> Option<&'static str> {
    (enabled && provider == ProviderKind::Cpu).then_some(CPU_ARENA_SHRINK_TARGET)
}

/// Run `attempt` with `options`, and again without them when the runtime
/// rejects the option.
///
/// A rejected per-run arena shrink is an option problem, never a provider
/// failure: clearing `supported` keeps every later run away from the option,
/// and repeating the run on the same session keeps the primary provider
/// serving instead of failing the workload over to CPU (ADR-0071).
fn run_fail_open<T, E, O: ?Sized>(
    supported: &mut bool,
    options: Option<&O>,
    mut attempt: impl FnMut(Option<&O>) -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    let Some(options) = options else {
        return attempt(None);
    };
    match attempt(Some(options)) {
        Ok(value) => Ok(value),
        Err(_) => {
            *supported = false;
            attempt(None)
        }
    }
}

/// The named ORT feeds for one run, borrowing the caller's payloads.
///
/// ONNX Runtime reads the buffer for the duration of the run, so nothing is
/// copied to reach it and a retry can build the same feeds again for free.
fn feeds<'a>(
    inputs: &'a [NamedTensor],
    widened: &'a [Option<Vec<f16>>],
    provider: ProviderKind,
) -> Result<Vec<(String, SessionInputValue<'a>)>> {
    let mut feeds = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let value = match &input.values {
            TensorValues::I64(values) => {
                TensorRef::from_array_view((input.shape.clone(), values.as_slice()))
                    .map_err(|_| runtime_error(provider, -1))?
                    .into_dyn()
            }
            TensorValues::F32(values) => {
                TensorRef::from_array_view((input.shape.clone(), values.as_slice()))
                    .map_err(|_| runtime_error(provider, -1))?
                    .into_dyn()
            }
            TensorValues::F16(_) => match widened.get(index) {
                Some(Some(values)) => {
                    TensorRef::from_array_view((input.shape.clone(), values.as_slice()))
                        .map_err(|_| runtime_error(provider, -1))?
                        .into_dyn()
                }
                _ => {
                    return Err(InferError::ShapeMismatch {
                        expected: input.name.clone(),
                        got: "f16".to_string(),
                    });
                }
            },
        };
        feeds.push((input.name.clone(), SessionInputValue::from(value)));
    }
    Ok(feeds)
}

/// The declared outputs of one run, in the order the caller asked for them.
fn extract_outputs(
    available: &ort::session::SessionOutputs<'_>,
    outputs: &[TensorSpec],
) -> Result<Vec<NamedTensor>> {
    let mut result = Vec::with_capacity(outputs.len());
    for output in outputs {
        let value = available
            .get(&output.name)
            .ok_or_else(|| InferError::ShapeMismatch {
                expected: output.name.clone(),
                got: "missing output".to_string(),
            })?;
        result.push(extract_tensor(&output.name, output.dtype, value)?);
    }
    Ok(result)
}

fn extract_tensor(
    name: &str,
    dtype: TensorDtype,
    value: &ort::value::DynValue,
) -> Result<NamedTensor> {
    if dtype == TensorDtype::F16 {
        let (shape, data) =
            value
                .try_extract_tensor::<f16>()
                .map_err(|_| InferError::ShapeMismatch {
                    expected: name.to_string(),
                    got: "f16".to_string(),
                })?;
        let shape: Vec<usize> = shape.iter().map(|dim| (*dim).max(0) as usize).collect();
        let values = data.iter().map(|value| value.to_f32()).collect();
        return Ok(NamedTensor {
            name: name.to_string(),
            dtype: TensorDtype::F16,
            shape,
            values: TensorValues::F16(values),
        });
    }
    let (shape, data) =
        value
            .try_extract_tensor::<f32>()
            .map_err(|_| InferError::ShapeMismatch {
                expected: name.to_string(),
                got: "f32".to_string(),
            })?;
    let shape: Vec<usize> = shape.iter().map(|dim| (*dim).max(0) as usize).collect();
    Ok(NamedTensor {
        name: name.to_string(),
        dtype: TensorDtype::F32,
        shape,
        values: TensorValues::F32(data.to_vec()),
    })
}

/// Candidate provider order for a policy (SPEC-0005 §5.5 step 1).
///
/// `Auto` is resolved by the engine's measured selection before it reaches a
/// session; this layer receives an explicit provider or CPU. Every explicit
/// accelerator kind keeps CPU as the last candidate so a refused or failed
/// provider still serves the call (SPEC-0012-R7, R8).
#[must_use]
pub(crate) fn provider_candidates(policy: ProviderPolicy) -> Vec<ProviderKind> {
    match policy {
        ProviderPolicy::Auto | ProviderPolicy::Explicit(ProviderKind::Cpu) => {
            vec![ProviderKind::Cpu]
        }
        ProviderPolicy::Explicit(kind) => vec![kind, ProviderKind::Cpu],
    }
}

/// Versioned, isolated ORT graph-optimization cache path (SPEC-0005-R18).
#[must_use]
pub(crate) fn ort_cache_path(
    cache_dir: &Path,
    model_sha256: &str,
    variant_id: &str,
    provider: ProviderKind,
) -> PathBuf {
    let model = if model_sha256.len() > 16 {
        &model_sha256[..16]
    } else {
        model_sha256
    };
    let base = if cache_dir.file_name().is_some_and(|name| name == "ort") {
        cache_dir.to_path_buf()
    } else {
        cache_dir.join("ort")
    };
    base.join(model)
        .join(sanitize_segment(variant_id))
        .join(provider.label())
        .join("optimized.onnx")
}

/// The offline-optimization cache path to hand ORT, if any (SPEC-0005-R18).
///
/// `with_optimized_model_path` makes ORT *write* the optimized graph; it never
/// reads the file back. The query and indexing sessions share one path, so
/// setting it on every load re-optimizes and rewrites a shared `optimized.onnx`
/// while another session may be writing it. The first load that finds no file
/// writes it once; later loads skip the option and optimize in memory.
#[must_use]
fn optimization_cache_path(cache_path: Option<&Path>) -> Option<&Path> {
    cache_path.filter(|path| !path.is_file())
}

fn sanitize_segment(value: &str) -> String {
    value
        .chars()
        .map(|value| {
            if value.is_ascii_alphanumeric() || matches!(value, '.' | '_' | '-') {
                value
            } else {
                '_'
            }
        })
        .collect()
}

/// Smallest declared sequence bucket that fits `token_count`.
///
/// Returns `(bucket, truncated)`: `truncated` is true when `token_count`
/// exceeds the largest bucket and the input is cut at `max_tokens`.
#[must_use]
pub(crate) fn select_bucket(
    seq_lengths: &[u32],
    token_count: u32,
    max_tokens: u32,
) -> Option<(u32, bool)> {
    let mut buckets = seq_lengths.to_vec();
    buckets.sort_unstable();
    if buckets.is_empty() {
        return None;
    }
    let capped = token_count.min(max_tokens);
    let truncated = token_count > max_tokens || token_count > *buckets.last().unwrap_or(&0);
    let bucket = buckets
        .iter()
        .copied()
        .find(|bucket| *bucket >= capped)
        .unwrap_or(*buckets.last()?);
    Some((bucket, truncated))
}

/// Smallest declared batch bucket that fits `batch_size`.
#[must_use]
pub(crate) fn select_batch_bucket(batch_sizes: &[u32], batch_size: usize) -> Option<u32> {
    let mut buckets = batch_sizes.to_vec();
    buckets.sort_unstable();
    buckets
        .iter()
        .copied()
        .find(|bucket| *bucket as usize >= batch_size)
        .or_else(|| buckets.last().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0005-R16, SPEC-0012-R39
    #[test]
    fn auto_provider_resolves_to_cpu_and_explicit_keeps_cpu_fallback() {
        assert_eq!(
            provider_candidates(ProviderPolicy::Auto),
            vec![ProviderKind::Cpu]
        );
        assert_eq!(
            provider_candidates(ProviderPolicy::Explicit(ProviderKind::Cpu)),
            vec![ProviderKind::Cpu]
        );
        assert_eq!(
            provider_candidates(ProviderPolicy::Explicit(ProviderKind::OpenVino)),
            vec![ProviderKind::OpenVino, ProviderKind::Cpu]
        );
        assert_eq!(
            provider_candidates(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
            vec![ProviderKind::WebGpu, ProviderKind::Cpu]
        );
    }

    // SPEC-0005-R18
    #[test]
    fn static_bucket_picks_smallest_fitting_length() {
        let buckets = [512, 64, 128, 256];
        assert_eq!(select_bucket(&buckets, 1, 512), Some((64, false)));
        assert_eq!(select_bucket(&buckets, 64, 512), Some((64, false)));
        assert_eq!(select_bucket(&buckets, 65, 512), Some((128, false)));
        assert_eq!(select_bucket(&buckets, 300, 512), Some((512, false)));
        assert_eq!(select_bucket(&[], 1, 512), None);
        assert_eq!(select_batch_bucket(&[8, 1], 1), Some(1));
        assert_eq!(select_batch_bucket(&[1, 8], 5), Some(8));
        assert_eq!(select_batch_bucket(&[1, 8], 9), Some(8));
    }

    fn threaded_spec(provider: ProviderKind, workload: Workload) -> SessionSpec {
        SessionSpec {
            provider,
            workload,
            precision: Precision::Fp32,
            file: PathBuf::from("model.onnx"),
            intra_op_threads: 12,
            inter_op_threads: 1,
            placement: ThreadPlacement::default(),
            graph_optimization: None,
            cache_path: None,
            shape_mode: ShapeMode::Dynamic,
            model_id: "m".into(),
            variant_id: "v".into(),
            shared_weights: None,
        }
    }

    #[test]
    fn accelerator_session_runs_on_one_thread() {
        let spec = threaded_spec(ProviderKind::WebGpu, Workload::Indexing);
        assert_eq!(thread_settings(&spec).intra_op_threads, 1);
    }

    #[test]
    fn indexing_session_does_not_spin() {
        let cpu = thread_settings(&threaded_spec(ProviderKind::Cpu, Workload::Indexing));
        assert!(!cpu.spinning);
        assert_eq!(cpu.intra_op_threads, 12);
        let card = thread_settings(&threaded_spec(ProviderKind::WebGpu, Workload::Indexing));
        assert!(!card.spinning);
    }

    #[test]
    fn query_session_is_unchanged() {
        for provider in [ProviderKind::Cpu, ProviderKind::WebGpu] {
            assert_eq!(
                thread_settings(&threaded_spec(provider, Workload::Query)),
                ThreadSettings {
                    intra_op_threads: 12,
                    spinning: true,
                }
            );
        }
    }

    // SPEC-0005-R18
    #[test]
    fn static_bucket_reports_truncation_at_max_tokens() {
        let (bucket, truncated) = select_bucket(&[64, 128, 256], 300, 512).expect("bucket");
        assert_eq!(bucket, 256);
        assert!(truncated, "input longer than the largest bucket truncates");
        let (_, truncated) = select_bucket(&[64, 128, 256], 300, 200).expect("bucket");
        assert!(truncated, "max_tokens caps the input");
        let (_, truncated) = select_bucket(&[512], 100, 512).expect("bucket");
        assert!(!truncated);
    }

    // SPEC-0005-R18
    #[test]
    fn ort_cache_path_is_versioned_and_isolated() {
        let sha = "a".repeat(64);
        let path = ort_cache_path(Path::new("cache"), &sha, "fp32-cpu", ProviderKind::Cpu);
        assert_eq!(
            path,
            Path::new("cache")
                .join("ort")
                .join("a".repeat(16))
                .join("fp32-cpu")
                .join("cpu")
                .join("optimized.onnx")
        );
        let other = ort_cache_path(
            Path::new("cache"),
            &sha,
            "int8-dynamic-cpu",
            ProviderKind::Cpu,
        );
        assert_ne!(path, other);
        let npu = ort_cache_path(Path::new("cache"), &sha, "fp32-cpu", ProviderKind::OpenVino);
        assert_ne!(path, npu);
        assert!(path.to_string_lossy().contains("ort"));
        assert!(
            !path
                .to_string_lossy()
                .contains('/'.to_string().repeat(3).as_str())
        );
    }

    // SPEC-0005-R6
    #[test]
    fn explicit_ort_path_missing_returns_typed_error() {
        let missing = std::env::temp_dir().join("seeky-missing-ort-library-xyz.dll");
        let _ = std::fs::remove_file(&missing);
        assert!(matches!(
            init_runtime(&missing, None),
            Err(InferError::MissingAsset {
                kind: seeky_core::AssetKind::Runtime
            })
        ));
        assert!(matches!(
            OrtSessionRunner::create(
                &SessionSpec {
                    provider: ProviderKind::Cpu,
                    workload: Workload::Query,
                    precision: Precision::Fp32,
                    file: missing.clone(),
                    intra_op_threads: 1,
                    inter_op_threads: 1,
                    placement: ThreadPlacement::default(),
                    graph_optimization: None,
                    cache_path: None,
                    shape_mode: ShapeMode::Dynamic,
                    model_id: "m".into(),
                    variant_id: "v".into(),
                    shared_weights: None,
                },
                None
            ),
            Err(InferError::MissingAsset { .. })
        ));
    }

    // SPEC-0005-R6, SPEC-0005 §6.3
    #[test]
    fn inference_sources_have_no_unsafe_env_or_gety_discovery() {
        let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut checked = 0;
        for entry in std::fs::read_dir(&source_dir).expect("read src") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|value| value.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            let banned = [
                concat!("unsafe", " {"),
                concat!("set", "_var"),
                concat!("remove", "_var"),
                concat!("ai", ".gety"),
                concat!("gety", "_data_dir"),
            ];
            for banned in banned {
                assert!(
                    !text.contains(banned),
                    "{} must not contain {banned}",
                    path.display()
                );
            }
            checked += 1;
        }
        assert!(checked >= 1);
    }

    #[test]
    fn compiled_cache_path_does_not_double_ort_segment() {
        let already_ort = Path::new("data").join("cache").join("ort");
        let path = ort_cache_path(
            &already_ort,
            "abcdef0123456789ffff",
            "v1",
            ProviderKind::Cpu,
        );
        let rendered = path.to_string_lossy().replace('\\', "/");
        assert!(
            !rendered.contains("/ort/ort/"),
            "cache path must not double the ort directory: {rendered}"
        );
    }
    // ADR-0071, plan S4.2: a runtime or EP that rejects the per-run arena
    // shrink is an option problem, not a provider failure. The flag is cleared,
    // the same run is repeated without the option, and the primary provider
    // keeps serving — a returned error would fail the workload over to CPU for
    // the rest of the process.
    #[test]
    fn arena_shrinkage_run_error_disables_shrink_and_keeps_primary_provider() {
        let mut supported = true;
        let attempts = std::cell::RefCell::new(Vec::new());
        let rows = run_fail_open(&mut supported, Some("cpu:0"), |target| {
            // Record whether the option was present; the borrow cannot escape.
            attempts.borrow_mut().push(target.is_some());
            match target {
                // The EP rejects the option exactly as a shrunken GPU arena would.
                Some(_) => Err("arena shrinkage unsupported".to_string()),
                None => Ok(vec![1, 0]),
            }
        })
        .expect("the retry serves the call");
        assert_eq!(rows, vec![1, 0]);
        assert_eq!(
            attempts.borrow().as_slice(),
            [true, false],
            "one rejected attempt, then the same run without the option"
        );
        assert!(!supported, "shrink stays off for the rest of the session");

        // Every later run skips the option: no second rejection.
        let later = run_fail_open(
            &mut supported,
            None::<&'static str>,
            |target| -> std::result::Result<Vec<i32>, String> {
                assert_eq!(target, None);
                Ok(vec![2, 0])
            },
        );
        assert_eq!(later.expect("served"), vec![2, 0]);
        assert!(!supported);
    }

    // Plan S4.2: only a CPU session asks for `cpu:0` shrinkage until the WebGPU
    // EP's allocator name is validated.
    #[test]
    fn arena_shrinkage_target_is_restricted_to_cpu_sessions() {
        assert_eq!(
            arena_shrink_target(ProviderKind::Cpu, true),
            Some(CPU_ARENA_SHRINK_TARGET)
        );
        assert_eq!(arena_shrink_target(ProviderKind::Cpu, false), None);
        assert_eq!(arena_shrink_target(ProviderKind::WebGpu, true), None);
        assert_eq!(arena_shrink_target(ProviderKind::OpenVino, true), None);
    }

    // SPEC-0005-R18, plan S4.2: the optimized-graph cache file is written once,
    // never rewritten by every session load that shares it.
    #[test]
    fn optimization_cache_path_is_written_once() {
        let dir = std::env::temp_dir().join(format!(
            "seeky-session-optimized-{}-{}",
            std::process::id(),
            std::line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let cache = dir.join("optimized.onnx");

        // Absent: ORT may write it.
        assert_eq!(optimization_cache_path(Some(&cache)), Some(cache.as_path()));
        std::fs::write(&cache, b"optimized graph").expect("write the cache");
        // Present: no load rewrites the shared file.
        assert_eq!(optimization_cache_path(Some(&cache)), None);
        assert_eq!(optimization_cache_path(None), None);
        assert_eq!(
            std::fs::read(&cache).expect("read the cache"),
            b"optimized graph"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redact_ort_error_strips_paths_and_collapses_lines() {
        let raw = "Non-zero status code at C:\\Users\\Alice\\model.onnx and /home/bob/lib.so\nsecond line ignored";
        let redacted = redact_ort_error(raw);
        assert!(redacted.contains("Non-zero status code"));
        assert!(!redacted.contains("Alice"));
        assert!(!redacted.contains("bob"));
        assert!(!redacted.contains("second line"));
        assert!(redacted.contains("<path>"));
    }
}
