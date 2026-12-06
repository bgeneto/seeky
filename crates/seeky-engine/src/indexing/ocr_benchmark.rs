//! Indexing access to production OCR and page inputs for seeky-bench.

use std::path::Path;
use std::sync::Arc;

pub use seeky_core::{CancelToken, ImageInput, OcrEngine};
use seeky_core::{InferError, NoopEventSink, ProviderPolicy, SessionConfig};
pub use seeky_extract::{
    ImageDecodeCaps, OcrRasterConfig, PageRasterizer, PdfiumRasterizer, decode_image_file,
};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};

/// Load the production OCR session for one provider policy (SPEC-0009-R14,
/// SPEC-0012-R55).
///
/// The same `ModelRegistry::load_ocr_engine` path the OCR step uses builds the
/// det and rec sessions, so a benchmark measures the deployed graph and
/// provider selection rather than a harness-only variant. `webgpu_library` is
/// required only for a policy that can select WebGPU; without it the registry
/// falls back to CPU and reports that refusal, which the caller records.
///
/// # Errors
/// Returns an inference error if the runtime, manifest, or session cannot load.
pub fn load_ocr(
    ort_library: &Path,
    webgpu_library: Option<&Path>,
    model_dir: &Path,
    cache_dir: &Path,
    policy: ProviderPolicy,
) -> Result<Arc<dyn OcrEngine>, InferError> {
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort_library.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            webgpu_library_path: webgpu_library.map(Path::to_path_buf),
        },
        Arc::new(NoopEventSink),
    )?;
    let manifest = registry.inspect_manifest(model_dir, false)?;
    registry.load_ocr_engine(
        &manifest,
        &SessionConfig {
            provider_policy: policy,
            // A benchmark load is a probe: it reports no `ProviderSelected`
            // (SPEC-0012-R50).
            measurement: true,
            ..SessionConfig::default()
        },
    )
}
