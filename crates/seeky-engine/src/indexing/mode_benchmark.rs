//! What `seeky-bench modes` needs of the indexing (plan
//! 2026-12-27-economical-and-full-speed-modes, S2.4): the sessions that the
//! lanes use, with an explicit provider, thread count, and placement, and the
//! description of the processor. No product code path calls this.

use std::path::Path;
use std::sync::Arc;

pub use seeky_core::{
    CancelToken, CoreChoice, CpuTopology, ImageInput, LogicalCpu, OcrEngine, ProviderKind,
    TextEmbedder, ThreadPlacement, ThreadPlacer, ThreadQuality,
};
use seeky_core::{GovernorHint, InferError, NoopEventSink, ProviderPolicy, SessionConfig};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
pub use seeky_infer::{SystemPlacer, cpu_topology, speed_test_page};

/// How the sessions of one measurement are made.
#[derive(Clone, Copy, Debug)]
pub struct SessionOptions<'a> {
    pub ort_library: &'a Path,
    /// Without it the WebGPU provider cannot load, and the CPU serves.
    pub webgpu_library: Option<&'a Path>,
    pub model_dir: &'a Path,
    pub cache_dir: &'a Path,
    pub provider: ProviderKind,
    /// The CPU budget of the indexing sessions.
    pub threads: usize,
    pub placement: ThreadPlacement,
}

impl SessionOptions<'_> {
    fn hint(&self) -> GovernorHint {
        GovernorHint {
            indexing_threads: self.threads,
            allow_discrete_gpu: true,
            ..GovernorHint::default()
        }
    }

    /// The configuration that the engine gives a component, for this provider.
    fn config(&self) -> SessionConfig {
        SessionConfig {
            indexing_placement: self.placement,
            // A benchmark load is a probe: it reports no `ProviderSelected`
            // (SPEC-0012-R50).
            measurement: true,
            ..crate::engine::session_config_with_hint(
                ProviderPolicy::Explicit(self.provider),
                self.hint(),
            )
        }
    }

    fn registry(&self) -> Result<ModelRegistry, InferError> {
        ModelRegistry::init(
            OrtRuntimeConfig {
                ort_library_path: self.ort_library.to_path_buf(),
                cache_dir: self.cache_dir.to_path_buf(),
                webgpu_library_path: self.webgpu_library.map(Path::to_path_buf),
            },
            Arc::new(NoopEventSink),
        )
    }
}

/// Load the text model as the semantic lane uses it, with the micro-batch of
/// the provider that serves (SPEC-0007 §4.3).
///
/// # Errors
///
/// The runtime, the manifest, or a session cannot load.
pub fn load_text(options: &SessionOptions<'_>) -> Result<Arc<dyn TextEmbedder>, InferError> {
    let registry = options.registry()?;
    let manifest = registry.inspect_manifest(options.model_dir, false)?;
    let embedder = registry.load_text_embedder(&manifest, &options.config())?;
    let mut hint = options.hint();
    if let Some((size, tokens)) = embedder.recommended_indexing_batch() {
        hint.indexing_max_batch_size = hint.indexing_max_batch_size.min(size);
        hint.indexing_max_batch_tokens = hint.indexing_max_batch_tokens.min(tokens);
    }
    embedder.apply_governor_hint(hint)?;
    Ok(embedder)
}

/// Load the OCR models as the OCR step uses them.
///
/// # Errors
///
/// The runtime, the manifest, or a session cannot load.
pub fn load_ocr(options: &SessionOptions<'_>) -> Result<Arc<dyn OcrEngine>, InferError> {
    let registry = options.registry()?;
    let manifest = registry.inspect_manifest(options.model_dir, false)?;
    registry.load_ocr_engine(&manifest, &options.config())
}
