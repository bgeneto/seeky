//! Indexing access to production OCR and page inputs for seeky-bench.

use std::path::Path;
use std::sync::Arc;

pub use seeky_core::{
    CancelToken, EnergySample, EpSupplier, ImageInput, MEASUREMENT_SCHEMA_VERSION,
    MeasurementTable, OcrEngine, ProviderAvailability, ProviderId, ProviderKind, ProviderPolicy,
    ProviderState, Workload, WorkloadMeasurement, WorkloadMetric,
};
use seeky_core::{
    GovernorHint, InferError, NoopEventSink, PowerState, SelectionInputs, SessionConfig,
    select_with,
};
pub use seeky_extract::{PageImage, PageRasterizer, RasterError, RasterRequest};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig, SelectionComponent, selection_key};

/// Resolve a benchmark OCR provider policy against a persisted
/// [`MeasurementTable`] and the providers available in this process
/// (SPEC-0009-R14, SPEC-0012-R4/R55).
///
/// Explicit policies pass through unchanged. `ProviderPolicy::Auto` evaluates
/// `select_with` for `Workload::Indexing` (the only workload OCR serves) and
/// turns the winner into `ProviderPolicy::Explicit(chosen.kind)` so
/// `ModelRegistry::load_ocr_engine` never receives raw `ProviderPolicy::Auto`
/// (which always resolves to CPU). Without measurements or a usable
/// accelerator, `Auto` resolves to `ProviderPolicy::Explicit(ProviderKind::Cpu)`.
#[must_use]
pub fn resolve_ocr_policy(
    policy: ProviderPolicy,
    model_revision: &str,
    variant_id: &str,
    providers: &[ProviderAvailability],
    measurements: &MeasurementTable,
) -> ProviderPolicy {
    match policy {
        ProviderPolicy::Explicit(kind) => ProviderPolicy::Explicit(kind),
        ProviderPolicy::Auto => {
            let settings = crate::provider::ProviderSettings::default();
            let selection = select_with(
                &SelectionInputs {
                    model_revision,
                    variant_id,
                    workload: Workload::Indexing,
                    providers,
                    measurements,
                    power: PowerState::Ac,
                    governor: GovernorHint {
                        indexing_threads: 1,
                        indexing_max_batch_size: 1,
                        indexing_max_batch_tokens: 1,
                        allow_discrete_gpu: true,
                        ..GovernorHint::default()
                    },
                    policy: ProviderPolicy::Auto,
                    use_gpu_for_background_indexing: settings.use_gpu_for_background_indexing,
                    min_improvement: settings.auto_min_improvement,
                },
                |_| false,
            );
            ProviderPolicy::Explicit(selection.chosen.kind)
        }
    }
}

/// Load the production OCR session for one provider policy (SPEC-0009-R14,
/// SPEC-0012-R55).
///
/// The same `ModelRegistry::load_ocr_engine` path the OCR step uses builds the
/// det and rec sessions, so a benchmark measures the deployed graph and
/// provider selection rather than a harness-only variant. `webgpu_library` is
/// required only for a policy that can select WebGPU; without it the registry
/// falls back to CPU and reports that refusal, which the caller records.
///
/// When `policy` is `ProviderPolicy::Auto`, the policy is resolved through
/// [`resolve_ocr_policy`] against `measurements` (when supplied, e.g. from
/// `--data-dir`) or the registry's own measurement table, so `load_ocr_engine`
/// receives an explicit provider decision instead of defaulting blindly to CPU.
///
/// # Errors
/// Returns an inference error if the runtime, manifest, or session cannot load.
pub fn load_ocr(
    ort_library: &Path,
    webgpu_library: Option<&Path>,
    model_dir: &Path,
    cache_dir: &Path,
    policy: ProviderPolicy,
    measurements: Option<&MeasurementTable>,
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
    let resolved_policy = match policy {
        ProviderPolicy::Explicit(kind) => ProviderPolicy::Explicit(kind),
        ProviderPolicy::Auto => {
            let key = selection_key(manifest.manifest(), SelectionComponent::FirstComponent);
            let providers = registry.provider_availability();
            let owned_table;
            let table = match measurements {
                Some(table) => table,
                None => {
                    owned_table = registry.provider_measurements();
                    &owned_table
                }
            };
            resolve_ocr_policy(
                ProviderPolicy::Auto,
                &key.revision,
                &key.variant_id,
                &providers,
                table,
            )
        }
    };
    registry.load_ocr_engine(
        &manifest,
        &SessionConfig {
            provider_policy: resolved_policy,
            // A benchmark load is a probe: it reports no `ProviderSelected`
            // (SPEC-0012-R50).
            measurement: true,
            ..SessionConfig::default()
        },
    )
}
