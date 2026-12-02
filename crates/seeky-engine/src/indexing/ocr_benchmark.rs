//! Indexing access to production OCR and page inputs for seeky-bench.

use std::path::Path;
use std::sync::Arc;

pub use seeky_core::{CancelToken, ImageInput, OcrEngine};
use seeky_core::{InferError, NoopEventSink, SessionConfig};
pub use seeky_extract::{
    ImageDecodeCaps, OcrRasterConfig, PageRasterizer, PdfiumRasterizer, decode_image_file,
};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};

/// Load the same CPU OCR session used by the Stage B benchmark.
///
/// # Errors
/// Returns an inference error if the runtime, manifest, or session cannot load.
pub fn load_cpu_ocr(
    ort_library: &Path,
    model_dir: &Path,
    cache_dir: &Path,
) -> Result<Arc<dyn OcrEngine>, InferError> {
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort_library.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            webgpu_library_path: None,
        },
        Arc::new(NoopEventSink),
    )?;
    let manifest = registry.inspect_manifest(model_dir, false)?;
    registry.load_ocr_engine(&manifest, &SessionConfig::default())
}
