//! Model registry: ORT initialization, fail-closed loading, provider selection
//! with CPU parity/fallback, and component construction (SPEC-0005 §4.3, §5.5,
//! R6, R16, R17).

use crate::Result;
use crate::embedder::{BatchCaps, OrtTextEmbedder};
use crate::manifest::{
    ValidatedManifest, component_descriptor, inspect_manifest, parse_parity_jsonl, select_variant,
    variant_digest, verify_component_files,
};
use crate::ocr::OrtOcrTranscriber;
use crate::ocr_detrec::{CharacterTable, DetRecOcrEngine, OcrStage};
use crate::provider::device_memory::{CardReader, lacks_room};
use crate::provider::pace::{PaceWatch, Paces, system_clock};
use crate::provider::{
    AssetCache, DiagnosticsLog, HardwareProbe, PlatformProbe, ProviderConfig, ProviderLayer,
    ResilientRunner,
};
use crate::reranker::{OrtCrossEncoderReranker, RerankPackLoad};
use crate::session::{
    OrtFactory, SessionFactory, SessionLimits, SessionRunner, SessionSpec, init_runtime,
    ort_cache_path, provider_candidates,
};
use crate::sparse::{OrtSparseEncoder, SparseLimits};
use crate::tokens::{RealTokenizerFactory, TokenizerFactory};
use crate::vision::OrtVisionEmbedder;
use seeky_core::{
    ActiveModelDescriptor, AssetKind, ComponentSpec, CpuStandIn, CpuStandInState,
    CrossEncoderReranker, EpSupplier, FallbackReason, HardwareProfile, InferError, InferEvent,
    InferEventSink, Modality, ModelRole, ModelVariant, OcrComponentSpec, OcrEngine, OcrTranscriber,
    ProviderAvailability, ProviderDiagnostics, ProviderEvent, ProviderEventSink, ProviderId,
    ProviderKind, ShapeMode, SparseEncoder, TensorRole, TextEmbedder, TokenizerSpec,
    VisionEmbedder, Workload,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The ONNX Runtime binding label used in measurement tuples (SPEC-0005-R17)
/// and the startup record (SPEC-0017-R7): the `ort` crate version in the lock.
pub const ORT_LABEL: &str = "ort-2.0.0-rc.15";

/// Process-wide ORT runtime configuration (SPEC-0005 §4.3).
#[derive(Clone, Debug)]
pub struct OrtRuntimeConfig {
    /// Explicit absolute path to the ONNX Runtime shared library (R6).
    pub ort_library_path: PathBuf,
    /// `<data-dir>/cache/ort/` (R18).
    pub cache_dir: PathBuf,
    /// Absolute path to the WebGPU EP plugin when the opt-in pack is installed
    /// (SPEC-0012-R39); `None` leaves the CPU runtime untouched.
    pub webgpu_library_path: Option<PathBuf>,
}

/// Verified manifests plus the runtime handle, session factory, and event sink.
pub struct ModelRegistry {
    cache_dir: PathBuf,
    events: Arc<dyn InferEventSink>,
    factory: Arc<dyn SessionFactory>,
    tokenizers: Arc<dyn TokenizerFactory>,
    verified: Mutex<HashSet<String>>,
    /// Providers refused for this process, keyed by SPEC-0005-R17's tuple
    /// (SPEC-0012-R6, §5.1).
    refused: Arc<Mutex<HashSet<String>>>,
    /// Non-CPU providers refused process-wide after a load-time runtime failure
    /// (such as Dawn `CompileShaderDXC: E_FAIL`), preventing other models in
    /// the same process from entering a broken GPU runtime (SPEC-0012-R7).
    refused_runtime: Arc<Mutex<HashSet<ProviderKind>>>,
    /// Fallback events already reported, keyed per (component, provider,
    /// reason), so one state change is reported once (SPEC-0012-R7).
    fallbacks: Arc<Mutex<HashSet<String>>>,
    /// How fast the text models index on the accelerator and on the CPU
    /// (SPEC-0012-R67).
    paces: Arc<Paces>,
    /// The memory of the card that a session would use (SPEC-0012-R68).
    card: CardReader,
    probe: Arc<dyn HardwareProbe>,
    stand_in: Arc<CpuStandInState>,
    provider: Arc<ProviderLayer>,
    provider_events: Arc<DiagnosticsLog>,
    device_fingerprint: String,
    ort_label: String,
    webgpu_selection: Arc<crate::webgpu_adapter::WebGpuSelection>,
    webgpu_bound: Arc<AtomicBool>,
}

impl ModelRegistry {
    /// Initialize ONNX Runtime from an explicit absolute path and build a
    /// registry. Fails closed when the library is absent or a different path
    /// was already initialized.
    pub fn init(config: OrtRuntimeConfig, events: Arc<dyn InferEventSink>) -> Result<Self> {
        Self::init_with_webgpu_preference(config, events, None)
    }

    /// Initialize a registry with the explicit adapter preference captured at
    /// engine startup. A missing adapter preserves CPU fallback.
    pub fn init_with_webgpu_preference(
        config: OrtRuntimeConfig,
        events: Arc<dyn InferEventSink>,
        preferred_adapter: Option<&str>,
    ) -> Result<Self> {
        init_runtime(
            &config.ort_library_path,
            config.webgpu_library_path.as_deref(),
        )?;
        let ort_label = ORT_LABEL.to_string();
        let candidates = preferred_adapter
            .map(|_| crate::webgpu_adapter::choices(config.webgpu_library_path.as_deref()))
            .unwrap_or_default();
        let selection = Arc::new(crate::webgpu_adapter::WebGpuSelection::resolve(
            preferred_adapter,
            candidates,
        ));
        let webgpu_bound = Arc::new(AtomicBool::new(false));
        let public_fingerprint = device_fingerprint();
        let device_fingerprint = selection.measurement_fingerprint(public_fingerprint.clone());
        let provider_events = Arc::new(DiagnosticsLog::default());
        let mut provider_config =
            ProviderConfig::new(ort_label.clone(), device_fingerprint.clone());
        provider_config.public_device_fingerprint = preferred_adapter.map(|_| public_fingerprint);
        provider_config.webgpu_library = config.webgpu_library_path.clone();
        let provider = Arc::new(ProviderLayer::new(
            AssetCache::from_ort_cache(&config.cache_dir),
            provider_config,
            Arc::clone(&provider_events),
        ));
        let card: CardReader = Arc::new({
            let selection = Arc::clone(&selection);
            move || selection.card_memory()
        });
        Ok(Self {
            cache_dir: config.cache_dir,
            events,
            factory: Arc::new(OrtFactory {
                webgpu_selection: Arc::clone(&selection),
                webgpu_bound: Arc::clone(&webgpu_bound),
            }),
            tokenizers: Arc::new(RealTokenizerFactory),
            verified: Mutex::new(HashSet::new()),
            refused: Arc::new(Mutex::new(HashSet::new())),
            refused_runtime: Arc::new(Mutex::new(HashSet::new())),
            fallbacks: Arc::new(Mutex::new(HashSet::new())),
            paces: Arc::new(Paces::new(system_clock())),
            card,
            probe: Arc::new(PlatformProbe),
            stand_in: Arc::default(),
            provider,
            provider_events,
            device_fingerprint,
            ort_label,
            webgpu_selection: selection,
            webgpu_bound,
        })
    }

    /// Test constructor: no ORT library, injectable sessions and tokenizers.
    #[doc(hidden)]
    #[cfg(any(test, feature = "made-up-sessions"))]
    pub(crate) fn with_factory(
        cache_dir: PathBuf,
        events: Arc<dyn InferEventSink>,
        factory: Arc<dyn SessionFactory>,
        tokenizers: Arc<dyn TokenizerFactory>,
    ) -> Self {
        let provider_events = Arc::new(DiagnosticsLog::default());
        let provider = Arc::new(ProviderLayer::new(
            AssetCache::from_ort_cache(&cache_dir),
            ProviderConfig::new("test", device_fingerprint()),
            Arc::clone(&provider_events),
        ));
        Self {
            cache_dir,
            events,
            factory,
            tokenizers,
            verified: Mutex::new(HashSet::new()),
            refused: Arc::new(Mutex::new(HashSet::new())),
            refused_runtime: Arc::new(Mutex::new(HashSet::new())),
            fallbacks: Arc::new(Mutex::new(HashSet::new())),
            paces: Arc::new(Paces::new(system_clock())),
            card: Arc::new(|| None),
            probe: Arc::new(PlatformProbe),
            stand_in: Arc::default(),
            provider,
            provider_events,
            device_fingerprint: device_fingerprint(),
            ort_label: "test".to_string(),
            webgpu_selection: Arc::default(),
            webgpu_bound: Arc::default(),
        }
    }

    /// Parse, validate, and license-check a manifest directory without loading
    /// any session (SPEC-0005-R1–R3).
    pub fn inspect_manifest(
        &self,
        model_dir: &Path,
        allow_review_required: bool,
    ) -> Result<ValidatedManifest> {
        inspect_manifest(model_dir, allow_review_required)
    }

    /// Install the shell's provider diagnostics sink (SPEC-0012 §4.3).
    pub fn set_provider_event_sink(&self, sink: Arc<dyn ProviderEventSink>) {
        self.provider_events.set_sink(sink);
    }

    /// The versioned provider diagnostics envelope (SPEC-0012 §4.3).
    #[must_use]
    pub fn provider_diagnostics(&self) -> ProviderDiagnostics {
        self.provider.diagnostics()
    }

    /// Probe the hardware profile in-process (SPEC-0012-R3).
    pub fn detect_hardware(&self) -> HardwareProfile {
        self.provider.detect(Arc::clone(&self.probe))
    }

    /// Make a WebGPU plugin installed after this registry started usable
    /// without a restart (SPEC-0012-R39).
    ///
    /// Only the path is recorded; the plugin is registered on the first WebGPU
    /// session, exactly as for a pack present at start, so a broken plugin
    /// still falls back to CPU with an event (R7). The first plugin wins.
    pub fn attach_webgpu_library(&self, library: &Path) {
        self.provider.attach_webgpu_library(library);
        if let Ok(runtime) = crate::session::runtime() {
            runtime.attach_webgpu_library(library);
        }
    }

    /// Whether a WebGPU plugin is configured for this registry.
    #[must_use]
    pub fn has_webgpu_library(&self) -> bool {
        self.provider.webgpu_library().is_some()
    }

    /// Named choices advertised by the adapter-aware pack: the Windows OS
    /// inventory gated by the LUID capability, or the Linux runtime Vulkan
    /// list. A stock pack returns no choices.
    pub fn webgpu_adapter_choices(&self) -> Vec<crate::WebGpuAdapterChoice> {
        let library = self.provider.webgpu_library();
        crate::webgpu_adapter::choices(library)
    }

    /// The adapter the user chose, when the system has it; known before any
    /// session.
    #[must_use]
    pub fn chosen_webgpu_adapter(&self) -> Option<&seeky_core::GpuInfo> {
        self.webgpu_selection.selected_gpu()
    }

    /// The explicit adapter after the first native session confirmed its identity.
    pub fn confirmed_webgpu_adapter(&self) -> Option<&seeky_core::GpuInfo> {
        if self.webgpu_bound.load(Ordering::Acquire) {
            self.webgpu_selection.selected_gpu()
        } else {
            None
        }
    }

    /// Whether the saved target was selectable when this registry started.
    pub fn resolved_webgpu_preference(&self) -> bool {
        self.webgpu_selection.selected_gpu().is_some()
    }

    /// Providers the process can currently offer (SPEC-0012 §4.2).
    ///
    /// The CPU baseline plus the WebGPU loader when the opt-in pack is
    /// configured; NPU loaders arrive with their own work packages.
    #[must_use]
    pub fn provider_availability(&self) -> Vec<ProviderAvailability> {
        let profile = self
            .provider
            .profile()
            .unwrap_or_else(|| self.detect_hardware());
        let loaders: Vec<Arc<dyn crate::provider::EpLoader>> =
            vec![Arc::new(crate::provider::WebGpuLoader {
                library: self
                    .provider
                    .webgpu_library()
                    .map(std::path::Path::to_path_buf),
            })];
        let mut available = self.provider.availability(&profile, &loaders);
        if let Some(selected) = self.webgpu_selection.selected_gpu()
            && let Some(webgpu) = available
                .iter_mut()
                .find(|entry| entry.id.kind == ProviderKind::WebGpu)
        {
            webgpu.driver_version.clone_from(&selected.driver_version);
        }
        available
    }

    /// The persisted measurement table (SPEC-0012-R5).
    #[must_use]
    pub fn provider_measurements(&self) -> seeky_core::MeasurementTable {
        self.provider.measurements()
    }

    /// Persist one workload measurement into the provider cache (SPEC-0012-R5).
    pub fn record_measurement(&self, record: seeky_core::WorkloadMeasurement) -> Result<()> {
        self.provider
            .record_measurement(record)
            .map_err(|_| InferError::Runtime {
                provider: ProviderKind::Cpu,
                code: -2,
            })
    }

    /// ONNX Runtime version label used in measurement tuples.
    #[must_use]
    pub fn ort_version(&self) -> &str {
        &self.ort_label
    }

    /// Public hardware device fingerprint used in measurement tuples.
    #[must_use]
    pub fn device_fingerprint(&self) -> &str {
        &self.device_fingerprint
    }

    /// Run a quick CPU-vs-WebGPU speed check across installed components and
    /// persist the measured tuples into the provider cache (SPEC-0012-R4, R5).
    pub fn benchmark_providers(
        &self,
        embedder_dir: Option<&Path>,
        reranker_dir: Option<&Path>,
        ocr_dir: Option<&Path>,
        min_improvement: f64,
    ) -> Result<seeky_core::ProviderBenchmarkReport> {
        crate::benchmark::run_provider_benchmark(
            self,
            embedder_dir,
            reranker_dir,
            ocr_dir,
            min_improvement,
            crate::cpu::cpu_topology(),
            &crate::cpu::SystemPlacer,
        )
    }

    #[cfg(test)]
    pub(crate) fn set_card_reader(&mut self, card: CardReader) {
        self.card = card;
    }

    #[cfg(feature = "made-up-sessions")]
    pub(crate) fn set_probe(&mut self, probe: Arc<dyn HardwareProbe>) {
        self.probe = probe;
    }

    /// Load only the text component; never opens or stats vision assets (R22).
    pub fn load_text_embedder(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn TextEmbedder>> {
        let _span = tracing::info_span!(
            "infer.model.load",
            model_id = %manifest.manifest().id,
            component = "text"
        )
        .entered();
        let component = manifest
            .text_component()
            .ok_or(InferError::ComponentNotFound { component: "text" })?;
        if !config.measurement {
            self.stand_in.set_text_lacks_memory(false);
        }
        if let Some(indexing_policy) = config.indexing_provider_policy
            && indexing_policy != config.provider_policy
        {
            return self.load_split_text_embedder(manifest, component, config, indexing_policy);
        }
        // SPEC-0005-R4 verifies exactly the variant the request selects,
        // which is chosen per provider inside the loop; a variant this
        // process will not load (for example an undeployed GPU pack listed
        // first) is never stat'ed or hashed.
        let mut last_error: Option<InferError> = None;
        for provider in provider_candidates(config.provider_policy) {
            let Some(variant) = select_variant(component, provider) else {
                if provider != ProviderKind::Cpu {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::Unsupported,
                    );
                }
                continue;
            };
            if let Some(reason) = self.refusal(manifest, &[variant], provider, config) {
                self.note_text_refusal(reason);
                self.fallback(manifest, component, provider, reason);
                continue;
            }
            verify_component_files(manifest, component, variant)?;
            let tokenizer = self.tokenizer(manifest, component)?;
            let (query, indexing, armed, rebuild) =
                match self.create_pair(manifest, component, variant, provider, config) {
                    Ok(sessions) => sessions,
                    Err(error) if provider != ProviderKind::Cpu => {
                        self.fallback(
                            manifest,
                            component,
                            provider,
                            seeky_core::FallbackReason::LoadFailed,
                        );
                        last_error = Some(error);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
            let descriptor = self.descriptor(manifest, component, variant, provider, config)?;
            let embedder = OrtTextEmbedder::new(
                descriptor,
                component.io.clone(),
                component.prompts.clone(),
                tokenizer,
                query,
                indexing,
                rebuild,
                BatchCaps {
                    max_batch_size: config.indexing_max_batch_size,
                    max_batch_tokens: config.indexing_max_batch_tokens,
                },
                SessionLimits {
                    intra_op_threads: config.indexing_intra_op_threads,
                    inter_op_threads: config.inter_op_threads,
                    placement: config.indexing_placement,
                },
                config.truncation_dimension,
                variant.shape_mode.clone(),
                manifest.manifest().usual_cosine_range,
            );
            match self.verify_parity(
                manifest,
                component,
                variant,
                provider,
                |records, tolerance| embedder.parity(records, tolerance),
            ) {
                Ok(()) => {
                    // Only a provider that reproduced the reference output may
                    // serve; its CPU fallback is armed only for serving loads
                    // (not during measurement/speed-test probes).
                    armed.store(!config.measurement, Ordering::SeqCst);
                    self.selected(config, manifest, component, provider, Workload::Query);
                    self.selected(config, manifest, component, provider, Workload::Indexing);
                    return Ok(Arc::new(embedder));
                }
                Err(ParityFailure::Fallback { measured, required })
                    if provider != ProviderKind::Cpu =>
                {
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::ParityFailed);
                    let _ = (measured, required);
                    continue;
                }
                Err(ParityFailure::Fallback { measured, required }) => {
                    return Err(InferError::ParityFailed {
                        provider,
                        measured,
                        required,
                    });
                }
                Err(ParityFailure::RuntimeFallback(error)) if provider != ProviderKind::Cpu => {
                    self.refuse_runtime(provider);
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::LoadFailed);
                    last_error = Some(error);
                    continue;
                }
                Err(ParityFailure::RuntimeFallback(error) | ParityFailure::Fatal(error)) => {
                    return Err(error);
                }
            }
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    fn load_split_text_embedder(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        config: &seeky_core::SessionConfig,
        indexing_policy: seeky_core::ProviderPolicy,
    ) -> Result<Arc<dyn TextEmbedder>> {
        let variant = select_variant(component, ProviderKind::Cpu).ok_or(
            InferError::NoCompatibleVariant {
                provider: ProviderKind::Cpu,
            },
        )?;
        verify_component_files(manifest, component, variant)?;
        let tokenizer = self.tokenizer(manifest, component)?;
        let load = |policy, workload| {
            let provider = match policy {
                seeky_core::ProviderPolicy::Auto => ProviderKind::Cpu,
                seeky_core::ProviderPolicy::Explicit(provider) => provider,
            };
            let reason = if provider == ProviderKind::Cpu
                || provider == ProviderKind::WebGpu
                || variant.providers.contains(&provider)
            {
                if let Some(reason) = self.refusal(manifest, &[variant], provider, config) {
                    self.note_text_refusal(reason);
                    reason
                } else {
                    match self.create_one(manifest, component, variant, provider, config, workload)
                    {
                        Ok((runner, armed)) => return Ok((provider, runner, armed)),
                        Err(error) if provider == ProviderKind::Cpu => return Err(error),
                        Err(_) => FallbackReason::LoadFailed,
                    }
                }
            } else {
                FallbackReason::Unsupported
            };
            self.fallback(manifest, component, provider, reason);
            let (runner, armed) = self.create_one(
                manifest,
                component,
                variant,
                ProviderKind::Cpu,
                config,
                workload,
            )?;
            Ok((ProviderKind::Cpu, runner, armed))
        };
        let (query_provider, query, query_armed) = load(config.provider_policy, Workload::Query)?;
        let (indexing_provider, indexing, indexing_armed) =
            load(indexing_policy, Workload::Indexing)?;
        let initial_specs = self.session_specs(
            manifest,
            component,
            variant,
            indexing_provider,
            config,
            &[Workload::Indexing],
        )?;
        let initial_rebuild = self.indexing_rebuild(
            manifest,
            component,
            initial_specs[0].clone(),
            Arc::clone(&indexing_armed),
            config.measurement,
        );
        let descriptor = self.descriptor(manifest, component, variant, query_provider, config)?;
        let mut embedder = OrtTextEmbedder::new(
            descriptor,
            component.io.clone(),
            component.prompts.clone(),
            tokenizer,
            query,
            indexing,
            initial_rebuild,
            BatchCaps {
                max_batch_size: config.indexing_max_batch_size,
                max_batch_tokens: config.indexing_max_batch_tokens,
            },
            SessionLimits {
                intra_op_threads: config.indexing_intra_op_threads,
                inter_op_threads: config.inter_op_threads,
                placement: config.indexing_placement,
            },
            config.truncation_dimension,
            variant.shape_mode.clone(),
            manifest.manifest().usual_cosine_range,
        );
        embedder.set_indexing_provider(indexing_provider);
        for (workload, provider, armed) in [
            (Workload::Query, query_provider, query_armed),
            (
                Workload::Indexing,
                indexing_provider,
                Arc::clone(&indexing_armed),
            ),
        ] {
            let check = |embedder: &OrtTextEmbedder, provider| {
                self.verify_parity(
                    manifest,
                    component,
                    variant,
                    provider,
                    |records, tolerance| embedder.parity_for(workload, records, tolerance),
                )
            };
            match check(&embedder, provider) {
                Ok(()) => armed.store(!config.measurement, Ordering::SeqCst),
                Err(ParityFailure::Fallback { .. }) if provider != ProviderKind::Cpu => {
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::ParityFailed);
                    let (_, cpu, _) = load(
                        seeky_core::ProviderPolicy::Explicit(ProviderKind::Cpu),
                        workload,
                    )?;
                    embedder.replace_session(workload, ProviderKind::Cpu, cpu);
                    check(&embedder, ProviderKind::Cpu)
                        .map_err(|error| error.into_infer(ProviderKind::Cpu))?;
                }
                Err(ParityFailure::RuntimeFallback(_)) if provider != ProviderKind::Cpu => {
                    self.refuse_runtime(provider);
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::LoadFailed);
                    let (_, cpu, _) = load(
                        seeky_core::ProviderPolicy::Explicit(ProviderKind::Cpu),
                        workload,
                    )?;
                    embedder.replace_session(workload, ProviderKind::Cpu, cpu);
                    check(&embedder, ProviderKind::Cpu)
                        .map_err(|error| error.into_infer(ProviderKind::Cpu))?;
                }
                Err(error) => return Err(error.into_infer(provider)),
            }
        }
        // Parity may have replaced the indexing session with the CPU fallback;
        // install the rebuild closure for the provider that actually serves it.
        let final_specs = self.session_specs(
            manifest,
            component,
            variant,
            embedder.indexing_provider(),
            config,
            &[Workload::Indexing],
        )?;
        let final_rebuild = self.indexing_rebuild(
            manifest,
            component,
            final_specs[0].clone(),
            Arc::clone(&indexing_armed),
            config.measurement,
        );
        embedder.set_indexing_rebuild(final_rebuild);
        self.selected(
            config,
            manifest,
            component,
            embedder.descriptor().provider,
            Workload::Query,
        );
        self.selected(
            config,
            manifest,
            component,
            embedder.indexing_provider(),
            Workload::Indexing,
        );
        Ok(Arc::new(embedder))
    }

    /// Load only the vision component, lazily, with its own session (R21, R22).
    ///
    /// The text loaders never call this: a unified multimodal manifest serves
    /// text queries with the text component alone (ADR-0023 decision 1.6).
    pub fn load_vision_embedder(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn VisionEmbedder>> {
        let not_found = || InferError::ComponentNotFound {
            component: "vision",
        };
        if manifest.manifest().role != ModelRole::Embedding {
            return Err(not_found());
        }
        let component = manifest
            .component_by_modality(Modality::Image)
            .ok_or_else(not_found)?;
        let preprocessing = component
            .image_preprocessing
            .clone()
            .ok_or_else(not_found)?;
        let _span = tracing::info_span!(
            "infer.model.load",
            model_id = %manifest.manifest().id,
            component = %component.name
        )
        .entered();
        let mut last_error: Option<InferError> = None;
        for provider in provider_candidates(config.provider_policy) {
            let Some(variant) = select_variant(component, provider) else {
                if provider != ProviderKind::Cpu {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::Unsupported,
                    );
                }
                continue;
            };
            if let Some(reason) = self.refusal(manifest, &[variant], provider, config) {
                self.fallback(manifest, component, provider, reason);
                continue;
            }
            verify_component_files(manifest, component, variant)?;
            let (session, armed) = match self.create_one(
                manifest,
                component,
                variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(created) => created,
                Err(error) if provider != ProviderKind::Cpu => {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::LoadFailed,
                    );
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let descriptor = self.descriptor(manifest, component, variant, provider, config)?;
            let embedder = OrtVisionEmbedder::new(
                descriptor,
                preprocessing.clone(),
                component.io.clone(),
                manifest.clone(),
                component.name.clone(),
                variant.clone(),
                provider,
                Arc::clone(&self.factory),
                Arc::clone(&self.events),
                self.cache_dir.clone(),
                SessionLimits {
                    intra_op_threads: config.query_intra_op_threads,
                    inter_op_threads: config.inter_op_threads,
                    placement: seeky_core::ThreadPlacement::default(),
                },
                config.truncation_dimension,
                session,
            );
            match self.verify_parity(
                manifest,
                component,
                variant,
                provider,
                |records, tolerance| embedder.parity(records, tolerance),
            ) {
                Ok(()) => {
                    armed.store(!config.measurement, Ordering::SeqCst);
                    self.selected(config, manifest, component, provider, Workload::Query);
                    return Ok(Arc::new(embedder));
                }
                Err(ParityFailure::Fallback { .. }) if provider != ProviderKind::Cpu => {
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::ParityFailed);
                    continue;
                }
                Err(ParityFailure::Fallback { measured, required }) => {
                    return Err(InferError::ParityFailed {
                        provider,
                        measured,
                        required,
                    });
                }
                Err(ParityFailure::RuntimeFallback(error)) if provider != ProviderKind::Cpu => {
                    self.refuse_runtime(provider);
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::LoadFailed);
                    last_error = Some(error);
                    continue;
                }
                Err(ParityFailure::RuntimeFallback(error) | ParityFailure::Fatal(error)) => {
                    return Err(error);
                }
            }
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    /// Look for a reranker pack at `dir` and load it (WP-4.8).
    ///
    /// This is the one construction entry point the engine's reranker cache
    /// uses. A directory without `model.json`, or with a manifest that declares
    /// no cross-encoder, is a typed no-op ([`RerankPackLoad`]) rather than an
    /// inference error, so the delivered build (no pack) and a misconfigured
    /// path both keep the refined ordering instead of failing the search.
    pub fn load_rerank_pack(
        &self,
        dir: &Path,
        config: &seeky_core::SessionConfig,
    ) -> Result<RerankPackLoad> {
        if !dir.join("model.json").is_file() {
            return Ok(RerankPackLoad::NoManifest);
        }
        let manifest = self.inspect_manifest(dir, false)?;
        if !declares_reranker(&manifest) {
            return Ok(RerankPackLoad::NotAReranker);
        }
        Ok(RerankPackLoad::Loaded(
            self.load_reranker(&manifest, config)?,
        ))
    }

    /// Load a cross-encoder reranker (query-latency pool).
    pub fn load_reranker(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn CrossEncoderReranker>> {
        let component = rerank_component(manifest)?;
        let mut last_error = None;
        for provider in provider_candidates(config.provider_policy) {
            let Some(variant) = select_variant(component, provider) else {
                if provider != ProviderKind::Cpu {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::Unsupported,
                    );
                }
                continue;
            };
            if let Some(reason) = self.refusal(manifest, &[variant], provider, config) {
                self.fallback(manifest, component, provider, reason);
                continue;
            }
            verify_component_files(manifest, component, variant)?;
            let tokenizer = self.tokenizer(manifest, component)?;
            let (session, armed) = match self.create_one(
                manifest,
                component,
                variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(created) => created,
                Err(error) if provider != ProviderKind::Cpu => {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::LoadFailed,
                    );
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let descriptor = self.descriptor(manifest, component, variant, provider, config)?;
            let reranker = OrtCrossEncoderReranker::new(
                descriptor,
                component.io.clone(),
                component.prompts.clone(),
                tokenizer,
                session,
            );
            match self.verify_parity(
                manifest,
                component,
                variant,
                provider,
                |records, tolerance| reranker.parity(records, tolerance),
            ) {
                Ok(()) => {
                    armed.store(!config.measurement, Ordering::SeqCst);
                    self.selected(config, manifest, component, provider, Workload::Query);
                    return Ok(Arc::new(reranker));
                }
                Err(ParityFailure::Fallback { .. }) if provider != ProviderKind::Cpu => {
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::ParityFailed);
                    continue;
                }
                Err(ParityFailure::Fallback { measured, required }) => {
                    return Err(InferError::ParityFailed {
                        provider,
                        measured,
                        required,
                    });
                }
                Err(ParityFailure::RuntimeFallback(error)) if provider != ProviderKind::Cpu => {
                    self.refuse_runtime(provider);
                    self.refuse_parity(manifest, variant, provider);
                    self.fallback(manifest, component, provider, FallbackReason::LoadFailed);
                    last_error = Some(error);
                    continue;
                }
                Err(ParityFailure::RuntimeFallback(error) | ParityFailure::Fatal(error)) => {
                    return Err(error);
                }
            }
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    /// Load a learned sparse encoder.
    pub fn load_sparse_encoder(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn SparseEncoder>> {
        let component = sparse_component(manifest)?;
        let mut last_error = None;
        for provider in provider_candidates(config.provider_policy) {
            let Some(variant) = select_variant(component, provider) else {
                if provider != ProviderKind::Cpu {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::Unsupported,
                    );
                }
                continue;
            };
            if let Some(reason) = self.refusal(manifest, &[variant], provider, config) {
                self.fallback(manifest, component, provider, reason);
                continue;
            }
            verify_component_files(manifest, component, variant)?;
            let tokenizer = self.tokenizer(manifest, component)?;
            let (session, armed) = match self.create_one(
                manifest,
                component,
                variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(created) => created,
                Err(error) if provider != ProviderKind::Cpu => {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::LoadFailed,
                    );
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            // A sparse encoder has no parity contract yet: its fallback is
            // armed immediately for serving loads (never for measurement).
            armed.store(!config.measurement, Ordering::SeqCst);
            self.selected(config, manifest, component, provider, Workload::Query);
            let descriptor = self.descriptor(manifest, component, variant, provider, config)?;
            return Ok(Arc::new(OrtSparseEncoder::new(
                descriptor,
                component.io.clone(),
                component.prompts.clone(),
                tokenizer,
                session,
                SparseLimits::default(),
            )));
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    /// Load the gated split-graph OCR transcriber (vision + decoder).
    pub fn load_ocr_transcriber(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn OcrTranscriber>> {
        let vision = manifest.component_by_modality(Modality::Image).ok_or(
            InferError::ComponentNotFound {
                component: "vision",
            },
        )?;
        let decoder = manifest
            .text_component()
            .ok_or(InferError::ComponentNotFound {
                component: "decoder",
            })?;
        let decode = decoder.decode.clone().ok_or(InferError::ManifestInvalid {
            reason: seeky_core::ManifestViolation::DecodeMissing,
            field: "decode",
        })?;
        let mut last_error = None;
        for provider in provider_candidates(config.provider_policy) {
            let (Some(vision_variant), Some(decoder_variant)) = (
                select_variant(vision, provider),
                select_variant(decoder, provider),
            ) else {
                continue;
            };
            if let Some(reason) = self.refusal(
                manifest,
                &[vision_variant, decoder_variant],
                provider,
                config,
            ) {
                self.fallback(manifest, vision, provider, reason);
                continue;
            }
            // SPEC-0005-R4: verify the two selected variants (and their
            // tokenizer/parity files) before either session exists.
            verify_component_files(manifest, vision, vision_variant)?;
            verify_component_files(manifest, decoder, decoder_variant)?;
            let (vision_session, vision_armed) = match self.create_one(
                manifest,
                vision,
                vision_variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(created) => created,
                Err(error) if provider != ProviderKind::Cpu => {
                    self.fallback(
                        manifest,
                        vision,
                        provider,
                        seeky_core::FallbackReason::LoadFailed,
                    );
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let (decoder_session, decoder_armed) = match self.create_one(
                manifest,
                decoder,
                decoder_variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(created) => created,
                Err(error) if provider != ProviderKind::Cpu => {
                    self.fallback(
                        manifest,
                        decoder,
                        provider,
                        seeky_core::FallbackReason::LoadFailed,
                    );
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let tokenizer = self.tokenizer(manifest, decoder)?;
            let descriptor =
                self.descriptor(manifest, decoder, decoder_variant, provider, config)?;
            let transcriber = OrtOcrTranscriber::new(
                descriptor,
                vision.io.clone(),
                decoder.io.clone(),
                vision_session,
                decoder_session,
                tokenizer,
                decode.clone(),
                decoder
                    .prompts
                    .as_ref()
                    .and_then(|prompts| prompts.fixed_transcription_prompt.clone()),
            );
            // OCR parity-on-load needs a deployed transcriber model and the
            // image pipeline (WP-3.8, WP-2.13); v1 verifies hashes and records
            // the load, and the CPU parity contract applies to text roles.
            vision_armed.store(!config.measurement, Ordering::SeqCst);
            decoder_armed.store(!config.measurement, Ordering::SeqCst);
            self.selected(config, manifest, decoder, provider, Workload::Query);
            self.mark_verified(manifest, decoder, decoder_variant, provider);
            return Ok(Arc::new(transcriber));
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    /// Load a detection + recognition OCR engine from an `ocr-rec` manifest
    /// (SPEC-0009-R2, R7): exactly the one detector and one recognizer the
    /// manifest names, on indexing-workload sessions.
    pub fn load_ocr_engine(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn OcrEngine>> {
        if manifest.manifest().role != ModelRole::OcrRecognize {
            return Err(InferError::ManifestInvalid {
                reason: seeky_core::ManifestViolation::RoleInvariant,
                field: "role",
            });
        }
        let find = |detector: bool| {
            manifest.manifest().components.iter().find(|component| {
                matches!(
                    (&component.ocr, detector),
                    (Some(OcrComponentSpec::DbDetector(_)), true)
                        | (Some(OcrComponentSpec::CtcRecognizer(_)), false)
                )
            })
        };
        let det = find(true).ok_or(InferError::ComponentNotFound { component: "det" })?;
        let rec = find(false).ok_or(InferError::ComponentNotFound { component: "rec" })?;
        let (Some(OcrComponentSpec::DbDetector(det_spec)), Some(det_pre)) =
            (&det.ocr, &det.image_preprocessing)
        else {
            return Err(InferError::ComponentNotFound { component: "det" });
        };
        let (Some(OcrComponentSpec::CtcRecognizer(rec_spec)), Some(rec_pre)) =
            (&rec.ocr, &rec.image_preprocessing)
        else {
            return Err(InferError::ComponentNotFound { component: "rec" });
        };
        let mut last_error = None;
        for provider in provider_candidates(config.provider_policy) {
            let (Some(det_variant), Some(rec_variant)) =
                (select_variant(det, provider), select_variant(rec, provider))
            else {
                if provider != ProviderKind::Cpu {
                    self.fallback(manifest, rec, provider, FallbackReason::Unsupported);
                }
                continue;
            };
            if let Some(reason) =
                self.refusal(manifest, &[det_variant, rec_variant], provider, config)
            {
                self.fallback(manifest, rec, provider, reason);
                continue;
            }
            // SPEC-0005-R4: verify both variants and the dictionary first.
            verify_component_files(manifest, det, det_variant)?;
            verify_component_files(manifest, rec, rec_variant)?;
            let dictionary = manifest
                .assets()
                .read(&manifest.asset_path(&rec_spec.dictionary.path))
                .map_err(|error| InferError::Io(error.kind()))?;
            let table = CharacterTable::from_dictionary(&dictionary, rec_spec)?;
            let mut sessions = Vec::with_capacity(2);
            let mut failed = None;
            for (component, variant) in [(det, det_variant), (rec, rec_variant)] {
                match self.create_one(
                    manifest,
                    component,
                    variant,
                    provider,
                    config,
                    Workload::Indexing,
                ) {
                    Ok(created) => sessions.push(created),
                    Err(error) if provider != ProviderKind::Cpu => {
                        self.fallback(manifest, component, provider, FallbackReason::LoadFailed);
                        failed = Some(error);
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            if let Some(error) = failed {
                last_error = Some(error);
                continue;
            }
            let (rec_session, rec_armed) = sessions
                .pop()
                .ok_or(InferError::ComponentNotFound { component: "rec" })?;
            let (det_session, det_armed) = sessions
                .pop()
                .ok_or(InferError::ComponentNotFound { component: "det" })?;
            let descriptor = self.descriptor(manifest, rec, rec_variant, provider, config)?;
            let engine = DetRecOcrEngine::new(
                seeky_core::OcrCapabilityIdentity::Asset {
                    asset_id: manifest.manifest().id.clone(),
                    revision: manifest.manifest().revision.clone(),
                },
                descriptor,
                manifest.manifest().languages.clone(),
                OcrStage {
                    io: det.io.clone(),
                    preprocessing: det_pre.clone(),
                    session: det_session,
                },
                det_spec.clone(),
                OcrStage {
                    io: rec.io.clone(),
                    preprocessing: rec_pre.clone(),
                    session: rec_session,
                },
                rec_spec.clone(),
                table,
            );
            // Probe BOTH `det` and `rec` non-CPU OCR sessions on load:
            // execution providers such as WebGPU/Dawn compile shaders lazily on
            // the first run, and a blank page alone never invokes `rec`
            // (SPEC-0012-R7).
            if provider != ProviderKind::Cpu {
                let probe_key = self.parity_key(manifest, rec_variant, provider);
                let already_verified = self
                    .verified
                    .lock()
                    .map(|verified| verified.contains(&probe_key))
                    .unwrap_or(false);
                if !already_verified && let Err(error) = engine.probe_sessions() {
                    self.refuse_runtime(provider);
                    self.refuse_parity(manifest, det_variant, provider);
                    self.refuse_parity(manifest, rec_variant, provider);
                    self.fallback(manifest, rec, provider, FallbackReason::LoadFailed);
                    last_error = Some(error);
                    continue;
                }
            }
            // OCR parity-on-load (exact text on the manifest's parity pages)
            // arrives with the provisioning slice; v1 verifies hashes and
            // records the load, as the transcriber does.
            det_armed.store(!config.measurement, Ordering::SeqCst);
            rec_armed.store(!config.measurement, Ordering::SeqCst);
            self.selected(config, manifest, rec, provider, Workload::Indexing);
            self.mark_verified(manifest, rec, rec_variant, provider);
            return Ok(Arc::new(engine));
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    fn tokenizer(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
    ) -> Result<Arc<dyn crate::tokens::TokenizerBackend>> {
        let spec: &TokenizerSpec =
            component
                .tokenizer
                .as_ref()
                .ok_or(InferError::ComponentNotFound {
                    component: "tokenizer",
                })?;
        let file = spec
            .files
            .iter()
            .find(|file| file.path == "tokenizer.json")
            .ok_or(InferError::MissingAsset {
                kind: AssetKind::Tokenizer,
            })?;
        self.tokenizers
            .create(spec, &manifest.asset_path(&file.path))
    }

    fn session_specs(
        &self,
        manifest: &ValidatedManifest,
        _component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
        workloads: &[Workload],
    ) -> Result<Vec<SessionSpec>> {
        let primary = variant
            .files
            .iter()
            .find(|file| file.path.ends_with(".onnx") && !file.path.ends_with(".onnx.data"))
            .ok_or(InferError::MissingAsset {
                kind: AssetKind::ModelWeights,
            })?;
        let digest = variant_digest(variant);
        Ok(workloads
            .iter()
            .map(|workload| SessionSpec {
                provider,
                workload: *workload,
                precision: variant.precision,
                file: manifest.asset_path(&primary.path),
                intra_op_threads: match workload {
                    Workload::Query => config.query_intra_op_threads,
                    Workload::Indexing => config.indexing_intra_op_threads,
                },
                inter_op_threads: config.inter_op_threads,
                placement: match workload {
                    Workload::Query => seeky_core::ThreadPlacement::default(),
                    Workload::Indexing => config.indexing_placement,
                },
                graph_optimization: variant
                    .ep_hints
                    .as_ref()
                    .and_then(|hints| hints.graph_optimization.clone()),
                cache_path: Some(ort_cache_path(
                    &self.cache_dir,
                    &digest,
                    &variant.variant_id,
                    provider,
                )),
                shape_mode: variant.shape_mode.clone(),
                model_id: manifest.manifest().id.clone(),
                variant_id: variant.variant_id.clone(),
                shared_weights: None,
            })
            .collect())
    }

    fn create_one(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
        workload: Workload,
    ) -> Result<(Box<dyn SessionRunner>, Arc<AtomicBool>)> {
        let specs =
            self.session_specs(manifest, component, variant, provider, config, &[workload])?;
        let runner = self.factory.create(&specs[0])?;
        self.wrap_runner(manifest, component, specs[0].clone(), runner)
    }

    fn create_pair(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
    ) -> Result<ComponentSessions> {
        let mut specs = self.session_specs(
            manifest,
            component,
            variant,
            provider,
            config,
            &[Workload::Query, Workload::Indexing],
        )?;
        // Share prepacked weights between Query, Indexing, and lazy rebuilds
        // on CPU (ADR-0071, SPEC-0005-R31). Non-CPU execution providers manage
        // their own device buffers and must not share CPU prepacked weights.
        if provider == ProviderKind::Cpu {
            let shared = crate::session::SharedWeights::new();
            specs[0].shared_weights = Some(shared.clone());
            specs[1].shared_weights = Some(shared);
        }
        let query = self.factory.create(&specs[0])?;
        let indexing = self.factory.create(&specs[1])?;
        let (query, armed) = self.wrap_runner(manifest, component, specs[0].clone(), query)?;
        let (indexing, _) = self.wrap_runner_with(
            manifest,
            component,
            specs[1].clone(),
            indexing,
            Arc::clone(&armed),
        )?;
        let rebuild = self.indexing_rebuild(
            manifest,
            component,
            specs[1].clone(),
            Arc::clone(&armed),
            config.measurement,
        );
        Ok((query, indexing, armed, rebuild))
    }

    /// The lazy rebuild closure for one indexing session (ADR-0064). It keeps
    /// the model, variant, provider, fallback wrapper, and fallback state.
    fn indexing_rebuild(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        spec: SessionSpec,
        armed: Arc<AtomicBool>,
        measurement: bool,
    ) -> crate::embedder::IndexingRebuild {
        let factory = Arc::clone(&self.factory);
        let notifier = self.notifier(manifest, component, spec.provider);
        let paces = Arc::clone(&self.paces);
        let card = Arc::clone(&self.card);
        let stand_in = Arc::clone(&self.stand_in);
        Arc::new(move |limits| {
            let mut spec = spec.clone();
            spec.intra_op_threads = limits.intra_op_threads.max(1);
            spec.inter_op_threads = limits.inter_op_threads;
            spec.placement = limits.placement;
            // No new session on a device that failed (SPEC-0012-R7) or that is
            // full now (R68).
            let refused = notifier.refused();
            let is_full = !refused && !measurement && lacks_room(&card, spec.provider);
            if !measurement && spec.provider != ProviderKind::Cpu {
                stand_in.set_text_lacks_memory(is_full);
            }
            if is_full {
                notifier.emit(FallbackReason::DeviceMemoryLow);
            }
            let runner = if refused || is_full {
                None
            } else {
                Some(factory.create(&spec)?)
            };
            let pace = pace_watch(&paces, &notifier, &spec);
            Ok(wrap_resilient_runner(
                Arc::clone(&factory),
                notifier.clone(),
                spec,
                runner,
                &armed,
                pace,
            ))
        })
    }

    /// Wrap a non-CPU session so a runtime failure is redone on CPU, armed only
    /// after parity passes (SPEC-0012-R7, R13).
    fn wrap_runner(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        spec: SessionSpec,
        runner: Box<dyn SessionRunner>,
    ) -> Result<(Box<dyn SessionRunner>, Arc<AtomicBool>)> {
        self.wrap_runner_with(
            manifest,
            component,
            spec,
            runner,
            Arc::new(AtomicBool::new(false)),
        )
    }

    fn wrap_runner_with(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        spec: SessionSpec,
        runner: Box<dyn SessionRunner>,
        armed: Arc<AtomicBool>,
    ) -> Result<(Box<dyn SessionRunner>, Arc<AtomicBool>)> {
        let notifier = self.notifier(manifest, component, spec.provider);
        let pace = (manifest.manifest().role == ModelRole::Embedding)
            .then(|| pace_watch(&self.paces, &notifier, &spec))
            .flatten();
        let runner = wrap_resilient_runner(
            Arc::clone(&self.factory),
            notifier,
            spec,
            Some(runner),
            &armed,
            pace,
        );
        Ok((runner, armed))
    }

    fn descriptor(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
    ) -> Result<ActiveModelDescriptor> {
        let descriptor = component_descriptor(
            manifest.manifest(),
            component,
            variant,
            provider,
            config,
            variant_digest(variant),
        )?;
        if let Some(requested) = config.truncation_dimension
            && !component.io.truncatable_to.contains(&requested)
        {
            return Err(InferError::InvalidTruncationDimension { requested });
        }
        Ok(descriptor)
    }

    fn parity_key(
        &self,
        manifest: &ValidatedManifest,
        variant: &ModelVariant,
        provider: ProviderKind,
    ) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}",
            manifest.manifest().id,
            manifest.manifest().revision,
            variant.variant_id,
            provider.label(),
            self.ort_label,
            self.device_fingerprint
        )
    }

    fn mark_verified(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
    ) {
        if let Ok(mut verified) = self.verified.lock() {
            verified.insert(self.parity_key(manifest, variant, provider));
        }
        self.events.emit(InferEvent::ParityVerified {
            model_id: manifest.manifest().id.clone(),
            revision: manifest.manifest().revision.clone(),
            component: component.name.clone(),
            variant_id: variant.variant_id.clone(),
            provider,
            passed: true,
        });
    }

    fn verify_parity(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        check: impl Fn(&[crate::manifest::ParityRecord], f64) -> Result<f64>,
    ) -> std::result::Result<(), ParityFailure> {
        let tolerance = component.parity.load_check_tolerance;
        if tolerance <= 0.0 {
            // A non-positive tolerance cannot be met; treat as a CPU failure.
            return Err(ParityFailure::Fatal(InferError::ParityFailed {
                provider,
                measured: 0.0,
                required: tolerance,
            }));
        }
        let key = self.parity_key(manifest, variant, provider);
        if self
            .verified
            .lock()
            .map(|verified| verified.contains(&key))
            .unwrap_or(false)
        {
            return Ok(());
        }
        let bytes = manifest
            .assets()
            .read(&manifest.asset_path(&component.parity.vectors_file.path))
            .map_err(|_| {
                ParityFailure::Fatal(InferError::MissingAsset {
                    kind: AssetKind::ParityVectors,
                })
            })?;
        let records = parse_parity_jsonl(&bytes).map_err(ParityFailure::Fatal)?;
        match check(&records, tolerance) {
            Ok(_) => {
                self.mark_verified(manifest, component, variant, provider);
                Ok(())
            }
            Err(InferError::ParityFailed {
                measured, required, ..
            }) => {
                self.events.emit(InferEvent::ParityVerified {
                    model_id: manifest.manifest().id.clone(),
                    revision: manifest.manifest().revision.clone(),
                    component: component.name.clone(),
                    variant_id: variant.variant_id.clone(),
                    provider,
                    passed: false,
                });
                Err(ParityFailure::Fallback { measured, required })
            }
            Err(error @ (InferError::Runtime { .. } | InferError::ProviderUnavailable { .. }))
                if provider != ProviderKind::Cpu =>
            {
                Err(ParityFailure::RuntimeFallback(error))
            }
            Err(error) => Err(ParityFailure::Fatal(error)),
        }
    }

    fn fallback(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        from: ProviderKind,
        reason: FallbackReason,
    ) {
        self.notifier(manifest, component, from).emit(reason);
    }

    fn notifier(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        from: ProviderKind,
    ) -> FallbackNotifier {
        FallbackNotifier {
            events: Arc::clone(&self.events),
            seen: Arc::clone(&self.fallbacks),
            refused_runtime: Arc::clone(&self.refused_runtime),
            stand_in: Arc::clone(&self.stand_in),
            model_id: manifest.manifest().id.clone(),
            revision: manifest.manifest().revision.clone(),
            component: component.name.clone(),
            from,
        }
    }

    /// Report a success that is not a fallback: which provider serves what
    /// (SPEC-0012 §4.3, R11).
    ///
    /// A measurement-purpose load (the speed test) reports nothing: its
    /// sessions are probes, not the provider that serves (SPEC-0012-R50).
    fn selected(
        &self,
        config: &seeky_core::SessionConfig,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        provider: ProviderKind,
        workload: Workload,
    ) {
        if config.measurement {
            return;
        }
        self.provider_events.emit(ProviderEvent::ProviderSelected {
            model_id: manifest.manifest().id.clone(),
            revision: manifest.manifest().revision.clone(),
            component: component.name.clone(),
            workload,
            provider: provider_id(provider),
        });
    }

    /// Whether this provider was refused for this model in this process (R6).
    fn parity_refused(
        &self,
        manifest: &ValidatedManifest,
        variant: &ModelVariant,
        provider: ProviderKind,
    ) -> bool {
        self.refused
            .lock()
            .map(|refused| refused.contains(&self.parity_key(manifest, variant, provider)))
            .unwrap_or(false)
    }

    /// Disable one provider for one model and tuple (SPEC-0005-R17, R6).
    fn refuse_parity(
        &self,
        manifest: &ValidatedManifest,
        variant: &ModelVariant,
        provider: ProviderKind,
    ) {
        if let Ok(mut refused) = self.refused.lock() {
            refused.insert(self.parity_key(manifest, variant, provider));
        }
    }

    /// Whether a non-CPU provider failed at runtime earlier in this process and
    /// is refused process-wide (SPEC-0012-R7).
    fn runtime_refused(&self, provider: ProviderKind) -> bool {
        provider != ProviderKind::Cpu
            && self
                .refused_runtime
                .lock()
                .map(|refused| refused.contains(&provider))
                .unwrap_or(false)
    }

    /// Why no session of `variants` may be created on `provider` now
    /// (SPEC-0012 R6, R7, R68).
    fn refusal(
        &self,
        manifest: &ValidatedManifest,
        variants: &[&ModelVariant],
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
    ) -> Option<FallbackReason> {
        if provider == ProviderKind::Cpu {
            None
        } else if self.runtime_refused(provider) {
            Some(FallbackReason::LoadFailed)
        } else if variants
            .iter()
            .any(|variant| self.parity_refused(manifest, variant, provider))
        {
            Some(FallbackReason::ParityFailed)
        } else if !config.measurement && lacks_room(&self.card, provider) {
            Some(FallbackReason::DeviceMemoryLow)
        } else {
            None
        }
    }

    fn note_text_refusal(&self, reason: FallbackReason) {
        if reason == FallbackReason::DeviceMemoryLow {
            self.stand_in.set_text_lacks_memory(true);
        }
    }

    /// Why the CPU stands in for an accelerator, now and later (SPEC-0012-R70).
    #[must_use]
    pub fn cpu_stand_in(&self) -> Arc<CpuStandInState> {
        Arc::clone(&self.stand_in)
    }

    /// Let the providers that failed at runtime be tried again: the explicit
    /// retry of SPEC-0012 §5.6. A new failure is then reported again.
    pub fn retry_refused_providers(&self) {
        self.paces.forget();
        self.stand_in.retry();
        if let Ok(mut refused) = self.refused_runtime.lock()
            && !std::mem::take(&mut *refused).is_empty()
            && let Ok(mut reported) = self.fallbacks.lock()
        {
            reported.clear();
        }
    }

    /// Refuse a non-CPU provider process-wide after a runtime failure.
    fn refuse_runtime(&self, provider: ProviderKind) {
        if provider != ProviderKind::Cpu
            && let Ok(mut refused) = self.refused_runtime.lock()
        {
            refused.insert(provider);
        }
    }
}

/// Deterministic, path-free descriptor of the text component that would load,
/// without creating a session (SPEC-0002 `config_snapshot`, SPEC-0005-R7).
pub fn describe_model(
    model_dir: &Path,
    policy: seeky_core::ProviderPolicy,
    config: &seeky_core::SessionConfig,
) -> Result<ActiveModelDescriptor> {
    let manifest = inspect_manifest(model_dir, config.allow_review_required_license)?;
    let component = manifest
        .text_component()
        .ok_or(InferError::ComponentNotFound { component: "text" })?;
    describe_component(&manifest, component, policy, config)
}

/// As [`describe_model`], for the cross-encoder of the reranker pack in `dir`.
/// `None` when the folder holds no reranker.
pub fn describe_rerank_pack(
    dir: &Path,
    policy: seeky_core::ProviderPolicy,
    config: &seeky_core::SessionConfig,
) -> Result<Option<ActiveModelDescriptor>> {
    if !dir.join("model.json").is_file() {
        return Ok(None);
    }
    let manifest = inspect_manifest(dir, config.allow_review_required_license)?;
    if !declares_reranker(&manifest) {
        return Ok(None);
    }
    describe_component(&manifest, rerank_component(&manifest)?, policy, config).map(Some)
}

fn describe_component(
    manifest: &ValidatedManifest,
    component: &ComponentSpec,
    policy: seeky_core::ProviderPolicy,
    config: &seeky_core::SessionConfig,
) -> Result<ActiveModelDescriptor> {
    for provider in provider_candidates(policy) {
        let Some(variant) = select_variant(component, provider) else {
            continue;
        };
        verify_component_files(manifest, component, variant)?;
        if let Some(requested) = config.truncation_dimension
            && !component.io.truncatable_to.contains(&requested)
        {
            return Err(InferError::InvalidTruncationDimension { requested });
        }
        return component_descriptor(
            manifest.manifest(),
            component,
            variant,
            provider,
            config,
            variant_digest(variant),
        );
    }
    Err(InferError::NoCompatibleVariant {
        provider: ProviderKind::Cpu,
    })
}

enum ParityFailure {
    Fallback { measured: f64, required: f64 },
    RuntimeFallback(InferError),
    Fatal(InferError),
}

impl ParityFailure {
    fn into_infer(self, provider: ProviderKind) -> InferError {
        match self {
            Self::Fallback { measured, required } => InferError::ParityFailed {
                provider,
                measured,
                required,
            },
            Self::RuntimeFallback(error) | Self::Fatal(error) => error,
        }
    }
}

/// Reports one `ProviderFallback` per (component, provider, reason) per process
/// (SPEC-0012-R7). Cloneable so the fallback runner can own one.
#[derive(Clone)]
struct FallbackNotifier {
    events: Arc<dyn InferEventSink>,
    seen: Arc<Mutex<HashSet<String>>>,
    refused_runtime: Arc<Mutex<HashSet<ProviderKind>>>,
    stand_in: Arc<CpuStandInState>,
    model_id: String,
    revision: String,
    component: String,
    from: ProviderKind,
}

impl FallbackNotifier {
    /// Whether the provider failed while serving earlier in this process.
    fn refused(&self) -> bool {
        self.refused_runtime
            .lock()
            .is_ok_and(|refused| refused.contains(&self.from))
    }

    /// A session stopped serving: it failed, and its device may be gone for the
    /// whole process, or the CPU is faster. No later load of any model tries the
    /// provider again (SPEC-0012 R7, R67);
    /// [`ModelRegistry::retry_refused_providers`] lifts that.
    fn stopped_serving(&self, reason: FallbackReason) {
        if let Ok(mut refused) = self.refused_runtime.lock() {
            refused.insert(self.from);
        }
        self.stand_in.stopped(match reason {
            FallbackReason::SlowerThanCpu => CpuStandIn::Slower,
            _ => CpuStandIn::Failed,
        });
        self.emit(reason);
    }

    fn emit(&self, reason: FallbackReason) {
        let key = format!(
            "{}|{}|{}|{}|{:?}",
            self.model_id,
            self.revision,
            self.component,
            self.from.label(),
            reason
        );
        if let Ok(mut seen) = self.seen.lock()
            && !seen.insert(key)
        {
            // Already reported for this tuple.
            return;
        }
        self.events.emit(InferEvent::ProviderFallback {
            model_id: self.model_id.clone(),
            revision: self.revision.clone(),
            component: self.component.clone(),
            from: self.from,
            to: ProviderKind::Cpu,
            reason,
        });
    }
}

/// What times a new session against the CPU (SPEC-0012-R67); `None` when it
/// cannot be compared. Only batches of token ids are timed, so the image
/// sessions of a multimodal model never are.
fn pace_watch(paces: &Paces, notifier: &FallbackNotifier, spec: &SessionSpec) -> Option<PaceWatch> {
    let comparable = spec.provider != ProviderKind::Cpu
        && spec.workload == Workload::Indexing
        && spec.shape_mode == ShapeMode::Dynamic;
    if !comparable {
        return None;
    }
    paces.watch(format!(
        "{}|{}|{}|{}|{}",
        notifier.model_id,
        notifier.revision,
        spec.variant_id,
        spec.provider.label(),
        spec.intra_op_threads
    ))
}

/// Wrap a non-CPU session so a runtime failure is redone on CPU, armed only
/// after parity passes (SPEC-0012-R6, R7). Shared by the initial load and the
/// lazy indexing rebuild (ADR-0064). Without a session its provider failed
/// already, and the CPU serves from the start.
fn wrap_resilient_runner(
    factory: Arc<dyn SessionFactory>,
    notifier: FallbackNotifier,
    spec: SessionSpec,
    runner: Option<Box<dyn SessionRunner>>,
    armed: &Arc<AtomicBool>,
    pace: Option<PaceWatch>,
) -> Box<dyn SessionRunner> {
    let runner = match runner {
        Some(runner) if spec.provider == ProviderKind::Cpu => {
            armed.store(true, Ordering::SeqCst);
            return runner;
        }
        runner => runner,
    };
    let cpu_cache_path = spec
        .cache_path
        .as_ref()
        .and_then(|path| path.parent()?.parent())
        .map(|dir| dir.join(ProviderKind::Cpu.label()).join("optimized.onnx"));
    let cpu_spec = SessionSpec {
        provider: ProviderKind::Cpu,
        cache_path: cpu_cache_path,
        shared_weights: None,
        ..spec
    };
    let armed_for_runner = Arc::clone(armed);
    let fallback_factory = Box::new(move || factory.create(&cpu_spec));
    let on_fallback = Box::new(move |reason| notifier.stopped_serving(reason));
    Box::new(match runner {
        Some(runner) => {
            ResilientRunner::new(runner, fallback_factory, on_fallback, armed_for_runner)
                .timed_by(pace)
        }
        None => ResilientRunner::on_cpu(fallback_factory, on_fallback, armed_for_runner),
    })
}

/// The two sessions of one component plus the flag that arms their CPU
/// fallback once parity passes (SPEC-0012-R6, R7) and the lazy indexing
/// rebuild closure (ADR-0064).
type ComponentSessions = (
    Box<dyn SessionRunner>,
    Box<dyn SessionRunner>,
    Arc<AtomicBool>,
    crate::embedder::IndexingRebuild,
);

/// Provider identity of one provider kind on the first device.
fn provider_id(kind: ProviderKind) -> ProviderId {
    ProviderId {
        kind,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

fn device_fingerprint() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Whether the manifest is that of a reranker with a cross-encoder.
fn declares_reranker(manifest: &ValidatedManifest) -> bool {
    manifest.manifest().role == seeky_core::ModelRole::Rerank
        && manifest.manifest().components.iter().any(|component| {
            component
                .io
                .outputs
                .iter()
                .any(|tensor| tensor.role == TensorRole::Logits)
        })
}

fn rerank_component(manifest: &ValidatedManifest) -> Result<&ComponentSpec> {
    let by_name = manifest
        .manifest()
        .components
        .iter()
        .find(|component| component.name == "cross_encoder");
    let by_role = manifest.manifest().components.iter().find(|component| {
        component
            .io
            .outputs
            .iter()
            .any(|tensor| tensor.role == TensorRole::Logits)
    });
    by_name.or(by_role).ok_or(InferError::ComponentNotFound {
        component: "cross_encoder",
    })
}

fn sparse_component(manifest: &ValidatedManifest) -> Result<&ComponentSpec> {
    manifest
        .manifest()
        .components
        .iter()
        .find(|component| {
            component
                .io
                .outputs
                .iter()
                .any(|tensor| tensor.role == TensorRole::SparseLogits)
        })
        .ok_or(InferError::ComponentNotFound {
            component: "sparse",
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{CaptureSink, FakeFactory, FakeRunner, Micros, TimedRunner};
    use crate::session::{SessionSpec, thread_settings};
    use crate::test_support::{TestDir, base_manifest_json, write_model_dir};
    use crate::tokens::{FakeTokenizer, TokenizerBackend};
    use seeky_core::{
        CancelToken, CoreChoice, FallbackReason, GovernorHint, ProviderPolicy, ProviderState,
        SessionConfig, ThreadPlacement, ThreadPlacer, ThreadQuality,
    };
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use std::thread::ThreadId;

    /// Rewrite the first variant's `providers` list in a generated model dir.
    fn rewrite_variant_providers(model_dir: &Path, providers: &[&str]) {
        let path = model_dir.join("model.json");
        let mut value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("manifest")).expect("json");
        value["components"][0]["variants"][0]["providers"] = serde_json::json!(providers);
        std::fs::write(&path, serde_json::to_string_pretty(&value).expect("json"))
            .expect("write manifest");
    }

    fn registry(
        factory: FakeFactory,
        max_tokens: u32,
    ) -> (ModelRegistry, Arc<FakeTokenizer>, CaptureSink) {
        registry_in(
            &std::env::temp_dir().join("seeky-infer-parity-cache"),
            factory,
            max_tokens,
        )
    }

    fn registry_in(
        cache_dir: &Path,
        factory: FakeFactory,
        max_tokens: u32,
    ) -> (ModelRegistry, Arc<FakeTokenizer>, CaptureSink) {
        let sink = CaptureSink::default();
        let tokenizer = Arc::new(FakeTokenizer::new(max_tokens));
        let registry = ModelRegistry::with_factory(
            cache_dir.to_path_buf(),
            Arc::new(sink.clone()),
            Arc::new(factory),
            Arc::new(FakeTokenizerFactory {
                tokenizer: Arc::clone(&tokenizer),
            }),
        );
        (registry, tokenizer, sink)
    }

    struct FakeTokenizerFactory {
        tokenizer: Arc<FakeTokenizer>,
    }

    impl TokenizerFactory for FakeTokenizerFactory {
        fn create(
            &self,
            _spec: &TokenizerSpec,
            _path: &std::path::Path,
        ) -> Result<Arc<dyn TokenizerBackend>> {
            Ok(self.tokenizer.clone())
        }
    }

    fn parity_manifest(dir: &TestDir, name: &str) -> ValidatedManifest {
        let model_dir = crate::test_support::write_fake_parity_model(dir, name);
        add_openvino_variant(&model_dir);
        inspect_manifest(&model_dir, false).expect("manifest")
    }

    fn split_text_config() -> SessionConfig {
        SessionConfig {
            provider_policy: ProviderPolicy::Explicit(ProviderKind::Cpu),
            indexing_provider_policy: Some(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
            ..SessionConfig::default()
        }
    }

    fn embedding_factory() -> FakeFactory {
        FakeFactory::new(|spec| {
            Ok(Box::new(FakeRunner::embedding(
                spec.provider,
                spec.workload,
                8,
            )))
        })
    }

    // SPEC-0010-R86
    #[test]
    fn both_ways_of_loading_give_the_usual_cosine_range_of_the_manifest() {
        let dir = TestDir::new("usual-cosine-range");
        let (registry, _, _) = registry_in(&dir.path().join("ort"), embedding_factory(), 512);
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        add_openvino_variant(&model_dir);
        let path = model_dir.join("model.json");
        let text = std::fs::read_to_string(&path).expect("manifest");
        let mut value: serde_json::Value = serde_json::from_str(&text).expect("json");
        value["usual_cosine_range"] = serde_json::json!(0.2);
        std::fs::write(&path, value.to_string()).expect("write manifest");
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");
        for config in [SessionConfig::default(), split_text_config()] {
            let embedder = registry
                .load_text_embedder(&manifest, &config)
                .expect("load");
            assert_eq!(embedder.usual_cosine_range(), Some(0.2));
        }
    }

    // SPEC-0012-R53
    #[test]
    fn split_text_sessions_share_one_vector_space() {
        let dir = TestDir::new("split-text-space");
        let factory = embedding_factory();
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry_in(&dir.path().join("ort"), factory, 512);
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(&manifest, &split_text_config())
            .expect("split load");
        assert_eq!(embedder.indexing_provider(), ProviderKind::WebGpu);
        let query = embedder.embed_query("text").expect("query vector");
        let passages = embedder
            .embed_passages(&["text"], &CancelToken::new())
            .expect("index vectors");
        assert_eq!(query.space_id, passages[0].space_id);
        assert_eq!(query.parity_group, passages[0].parity_group);
        let specs = specs.lock().expect("specs");
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].variant_id, specs[1].variant_id);
        assert_eq!(specs[0].file, specs[1].file);
    }

    // SPEC-0012-R53
    #[test]
    fn split_text_indexing_fallback_preserves_query_session() {
        let dir = TestDir::new("split-text-fallback");
        let factory = FakeFactory::new(|spec| {
            if spec.provider == ProviderKind::WebGpu {
                Ok(Box::new(FakeRunner::scripted(
                    spec.provider,
                    spec.workload,
                    vec![vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]],
                    vec![1, 8],
                )))
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, sink) = registry_in(&dir.path().join("ort"), factory, 512);
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(&manifest, &split_text_config())
            .expect("fallback load");
        assert_eq!(embedder.indexing_provider(), ProviderKind::Cpu);
        assert!(embedder.embed_query("text").is_ok());
        let specs = specs.lock().expect("specs");
        assert_eq!(
            specs
                .iter()
                .filter(|spec| spec.workload == Workload::Query)
                .count(),
            1
        );
        assert!(sink.events().iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                from: ProviderKind::WebGpu,
                to: ProviderKind::Cpu,
                reason: FallbackReason::ParityFailed,
                ..
            }
        )));
    }

    fn placed_config() -> SessionConfig {
        SessionConfig {
            indexing_placement: ThreadPlacement {
                cores: CoreChoice::Efficient,
                quality: ThreadQuality::Eco,
                cpu_sets: false,
            },
            ..SessionConfig::default()
        }
    }

    /// The sessions of one load with `config`.
    fn loaded_specs(name: &str, config: &SessionConfig) -> Vec<SessionSpec> {
        let dir = TestDir::new(name);
        let factory = embedding_factory();
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry_in(&dir.path().join("ort"), factory, 512);
        let manifest = parity_manifest(&dir, "model");
        registry
            .load_text_embedder(&manifest, config)
            .expect("load");
        specs.lock().expect("specs").clone()
    }

    /// Both ways of loading: one policy for both sessions, and one for each.
    fn placed_loads() -> [SessionConfig; 2] {
        [
            placed_config(),
            SessionConfig {
                indexing_placement: placed_config().indexing_placement,
                ..split_text_config()
            },
        ]
    }

    #[test]
    fn an_indexing_session_carries_the_placement() {
        for config in placed_loads() {
            let specs = loaded_specs("indexing-placement", &config);
            let indexing: Vec<_> = specs
                .iter()
                .filter(|spec| spec.workload == Workload::Indexing)
                .collect();
            assert!(!indexing.is_empty());
            for spec in indexing {
                assert_eq!(spec.placement, config.indexing_placement);
            }
        }
    }

    #[test]
    fn a_query_session_carries_no_placement() {
        for config in placed_loads() {
            let specs = loaded_specs("query-placement", &config);
            let query: Vec<_> = specs
                .iter()
                .filter(|spec| spec.workload == Workload::Query)
                .collect();
            assert!(!query.is_empty());
            for spec in query {
                assert_eq!(spec.placement, ThreadPlacement::default());
            }
        }
    }

    /// A made-up processor: 2 performance cores with 2 threads each and 8
    /// efficient ones.
    fn made_up_hybrid() -> seeky_core::CpuTopology {
        let cpu = |number: u8, core: u32, class: u8| seeky_core::LogicalCpu {
            id: u32::from(number),
            group: 0,
            number,
            core,
            class,
        };
        let performance = (0..4).map(|number| cpu(number, u32::from(number / 2), 1));
        let efficient = (4..12).map(|number| cpu(number, u32::from(number), 0));
        seeky_core::CpuTopology::new(performance.chain(efficient).collect())
    }

    /// A configuration as the engine makes it in `mode` on that processor.
    fn planned_config(mode: seeky_core::GovernorMode) -> SessionConfig {
        let plan = seeky_core::thread_plan(&made_up_hybrid(), mode, seeky_core::Processor::Cpu);
        SessionConfig {
            indexing_intra_op_threads: plan.threads,
            indexing_placement: plan.placement,
            ..SessionConfig::default()
        }
    }

    /// The indexing sessions of the text model carry the plan of `mode`, also
    /// after they were released and built again.
    fn assert_text_indexing_follows_the_plan(mode: seeky_core::GovernorMode, threads: usize) {
        let planned = planned_config(mode);
        assert_eq!(planned.indexing_intra_op_threads, threads);
        let split = SessionConfig {
            indexing_provider_policy: split_text_config().indexing_provider_policy,
            provider_policy: split_text_config().provider_policy,
            ..planned.clone()
        };
        for config in [planned, split] {
            let dir = TestDir::new("planned-indexing");
            let factory = embedding_factory();
            let specs = Arc::clone(&factory.specs);
            let (registry, _, _) = registry_in(&dir.path().join("ort"), factory, 512);
            let manifest = parity_manifest(&dir, "model");
            let embedder = registry
                .load_text_embedder(&manifest, &config)
                .expect("load");
            embedder.release_indexing_session();
            let loaded = specs.lock().expect("specs").len();
            embedder
                .embed_passages(&["passage"], &CancelToken::new())
                .expect("embed");
            let specs = specs.lock().expect("specs");
            assert!(specs.len() > loaded, "the session is built again");
            for spec in specs
                .iter()
                .filter(|spec| spec.workload == Workload::Indexing)
            {
                assert_eq!(spec.intra_op_threads, threads);
                assert_eq!(spec.placement, config.indexing_placement);
            }
        }
    }

    // SPEC-0007-R77
    #[test]
    fn default_mode_places_indexing_threads() {
        assert_text_indexing_follows_the_plan(seeky_core::GovernorMode::Default, 4);
    }

    // SPEC-0007-R77, R3
    #[test]
    fn full_speed_places_indexing_threads() {
        assert_text_indexing_follows_the_plan(seeky_core::GovernorMode::FullSpeed, 10);
    }

    // SPEC-0007-R77: a search keeps its threads, without a place, in both modes.
    #[test]
    fn query_threads_are_never_placed() {
        use seeky_core::GovernorMode::{Default, FullSpeed};
        for mode in [Default, FullSpeed] {
            for split in [false, true] {
                let mut config = planned_config(mode);
                if split {
                    config.provider_policy = split_text_config().provider_policy;
                    config.indexing_provider_policy = split_text_config().indexing_provider_policy;
                }
                let specs = loaded_specs("planned-query", &config);
                let query: Vec<_> = specs
                    .iter()
                    .filter(|spec| spec.workload == Workload::Query)
                    .collect();
                assert!(!query.is_empty());
                for spec in query {
                    assert_eq!(spec.placement, ThreadPlacement::default());
                    assert_eq!(
                        spec.intra_op_threads,
                        SessionConfig::default().query_intra_op_threads
                    );
                }
            }
        }
    }

    // SPEC-0012-R7: the card waits on one thread, the CPU that stands in for it
    // does not.
    #[test]
    fn cpu_stand_in_keeps_the_cpu_threads() {
        let dir = TestDir::new("stand-in-threads");
        let fail = Arc::new(AtomicBool::new(false));
        let fail_flag = Arc::clone(&fail);
        let factory = FakeFactory::new(move |spec: &SessionSpec| {
            let inner = FakeRunner::embedding(spec.provider, spec.workload, 8);
            if spec.provider == ProviderKind::WebGpu {
                Ok(Box::new(FaultyRunner {
                    inner,
                    fail: Arc::clone(&fail_flag),
                    failed: Arc::default(),
                }))
            } else {
                Ok(Box::new(inner))
            }
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry_in(&dir.path().join("ort"), factory, 512);
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    indexing_intra_op_threads: 12,
                    ..split_text_config()
                },
            )
            .expect("split load");
        assert_eq!(embedder.indexing_provider(), ProviderKind::WebGpu);
        fail.store(true, Ordering::SeqCst);
        let embed = || {
            embedder
                .embed_passages(&["text"], &CancelToken::new())
                .expect("served on CPU");
        };
        let cpu_indexing = || -> Vec<SessionSpec> {
            specs
                .lock()
                .expect("specs")
                .iter()
                .filter(|spec| {
                    spec.provider == ProviderKind::Cpu && spec.workload == Workload::Indexing
                })
                .cloned()
                .collect()
        };
        assert!(cpu_indexing().is_empty());
        embed();
        assert_eq!(cpu_indexing().len(), 1, "stands in after the failure");
        // The session that is created again later, too.
        embedder.release_indexing_session();
        embed();
        let stand_ins = cpu_indexing();
        assert_eq!(stand_ins.len(), 2);
        for spec in &stand_ins {
            assert_eq!(spec.intra_op_threads, 12);
            assert_eq!(thread_settings(spec).intra_op_threads, 12);
        }
    }

    // SPEC-0012-R54
    #[test]
    fn split_text_sessions_report_actual_workload_providers() {
        let dir = TestDir::new("split-text-diagnostics");
        let (registry, _, _) = registry_in(&dir.path().join("ort"), embedding_factory(), 512);
        let sink = Arc::new(CaptureProviderSink::default());
        registry.set_provider_event_sink(sink.clone());
        let manifest = parity_manifest(&dir, "model");
        registry
            .load_text_embedder(&manifest, &split_text_config())
            .expect("split load");
        let chosen: Vec<_> = sink
            .events()
            .into_iter()
            .filter_map(|event| match event {
                ProviderEvent::ProviderSelected {
                    workload, provider, ..
                } => Some((workload, provider.kind)),
                _ => None,
            })
            .collect();
        assert_eq!(
            chosen,
            [
                (Workload::Query, ProviderKind::Cpu),
                (Workload::Indexing, ProviderKind::WebGpu)
            ]
        );
    }

    /// The place that each thread asked for.
    #[derive(Default)]
    struct NotingPlacer(Mutex<Vec<(ThreadId, ThreadPlacement)>>);

    impl ThreadPlacer for NotingPlacer {
        fn place(&self, placement: ThreadPlacement) -> bool {
            self.0
                .lock()
                .expect("asked")
                .push((std::thread::current().id(), placement));
            true
        }

        fn current_core(&self) -> Option<CoreChoice> {
            None
        }
    }

    type Runs = Arc<Mutex<Vec<(Workload, ThreadId)>>>;

    /// Notes the thread of each run.
    struct NotingRunner {
        inner: FakeRunner,
        workload: Workload,
        runs: Runs,
    }

    impl SessionRunner for NotingRunner {
        fn run(
            &mut self,
            inputs: &[crate::session::NamedTensor],
            outputs: &[seeky_core::TensorSpec],
        ) -> Result<Vec<crate::session::NamedTensor>> {
            self.runs
                .lock()
                .expect("runs")
                .push((self.workload, std::thread::current().id()));
            self.inner.run(inputs, outputs)
        }

        fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
            self.inner.reconfigure(limits)
        }
    }

    // SPEC-0012-R71
    #[test]
    fn the_speed_test_measures_the_cpu_at_full_speed() {
        use crate::ocr_detrec::tests::{ocr_manifest_value, write_ocr_dir};

        let runs = Runs::default();
        let factory = FakeFactory::new({
            let runs = Arc::clone(&runs);
            move |spec: &SessionSpec| {
                Ok(Box::new(NotingRunner {
                    inner: FakeRunner::embedding(spec.provider, spec.workload, 8),
                    workload: spec.workload,
                    runs: Arc::clone(&runs),
                }))
            }
        });
        let specs = Arc::clone(&factory.specs);
        let dir = TestDir::new("speed-test-threads");
        let (registry, _, _) = registry_in(&dir.path().join("ort"), factory, 512);
        let model = crate::test_support::write_fake_parity_model(&dir, "model");
        // The fake sessions cannot read a page, so OCR is loaded and tried on
        // the CPU only.
        let ocr = write_ocr_dir(&dir, &ocr_manifest_value());

        // 2 performance cores with 2 threads each and 8 efficient ones.
        let topology = made_up_hybrid();
        let full = seeky_core::thread_plan(
            &topology,
            seeky_core::GovernorMode::FullSpeed,
            seeky_core::Processor::Cpu,
        );
        assert_eq!(full.threads, 10);
        let placer = NotingPlacer::default();
        crate::benchmark::run_provider_benchmark(
            &registry,
            Some(&model),
            None,
            Some(&ocr),
            0.15,
            &topology,
            &placer,
        )
        .expect("speed test");

        let specs = specs.lock().expect("specs");
        for spec in specs.iter() {
            match spec.workload {
                Workload::Indexing => {
                    assert_eq!(spec.intra_op_threads, full.threads);
                    assert_eq!(spec.placement, full.placement);
                }
                Workload::Query => {
                    let search = SessionConfig::default().query_intra_op_threads;
                    assert_eq!(spec.intra_op_threads, search);
                    assert_eq!(spec.placement, ThreadPlacement::default());
                }
            }
        }
        let cpu_indexing = specs
            .iter()
            .filter(|spec| {
                spec.provider == ProviderKind::Cpu && spec.workload == Workload::Indexing
            })
            .count();
        assert_eq!(cpu_indexing, 3, "the text model, and both sessions of OCR");

        // The thread that measures indexing is placed, and no other one.
        let asked = placer.0.lock().expect("asked");
        assert!(asked.iter().all(|(thread, placement)| {
            *thread != std::thread::current().id() && *placement == full.placement
        }));
        let runs = runs.lock().expect("runs");
        for workload in [Workload::Query, Workload::Indexing] {
            let mut of_workload = runs.iter().filter(|run| run.0 == workload).peekable();
            assert!(of_workload.peek().is_some());
            assert!(of_workload.all(|run| {
                asked.iter().any(|(thread, _)| *thread == run.1) == (workload == Workload::Indexing)
            }));
        }
    }

    // SPEC-0012-R50: the speed test's probe sessions are not the provider that
    // serves, so a measurement-purpose load reports no `ProviderSelected`.
    #[test]
    fn measurement_loads_emit_no_provider_selected() {
        let dir = TestDir::new("measurement-no-selected");
        let (registry, _, _) = registry_in(&dir.path().join("ort"), embedding_factory(), 512);
        let sink = Arc::new(CaptureProviderSink::default());
        registry.set_provider_event_sink(sink.clone());
        let manifest = parity_manifest(&dir, "model");
        for provider in [ProviderKind::Cpu, ProviderKind::WebGpu] {
            registry
                .load_text_embedder(
                    &manifest,
                    &SessionConfig {
                        provider_policy: ProviderPolicy::Explicit(provider),
                        measurement: true,
                        ..SessionConfig::default()
                    },
                )
                .expect("measurement load");
        }
        assert!(
            !sink
                .events()
                .iter()
                .any(|event| matches!(event, ProviderEvent::ProviderSelected { .. })),
            "a measurement load reports no choice"
        );
        registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("serving load");
        assert!(
            sink.events()
                .iter()
                .any(|event| matches!(event, ProviderEvent::ProviderSelected { .. })),
            "a serving load still reports its choice"
        );
    }

    #[test]
    fn speed_test_rejects_silent_cpu_fallback_for_reranker_and_ocr() {
        struct FlakyWebGpuRunner {
            is_webgpu: bool,
            fail_webgpu: Arc<AtomicBool>,
            inner: Box<dyn SessionRunner>,
        }
        impl SessionRunner for FlakyWebGpuRunner {
            fn run(
                &mut self,
                inputs: &[crate::session::NamedTensor],
                outputs: &[seeky_core::TensorSpec],
            ) -> Result<Vec<crate::session::NamedTensor>> {
                if self.is_webgpu && self.fail_webgpu.load(Ordering::SeqCst) {
                    return Err(InferError::Runtime {
                        provider: ProviderKind::WebGpu,
                        code: -1,
                    });
                }
                self.inner.run(inputs, outputs)
            }
            fn reconfigure(&mut self, limits: crate::session::SessionLimits) -> Result<()> {
                self.inner.reconfigure(limits)
            }
        }

        let dir = TestDir::new("measurement-no-silent-fallback");
        let fail_webgpu = Arc::new(AtomicBool::new(false));
        let fail_flag = Arc::clone(&fail_webgpu);
        let base_factory = embedding_factory();
        let factory = FakeFactory::new(move |spec| {
            let inner = base_factory.create(spec)?;
            Ok(Box::new(FlakyWebGpuRunner {
                is_webgpu: spec.provider == ProviderKind::WebGpu,
                fail_webgpu: Arc::clone(&fail_flag),
                inner,
            }))
        });
        let (registry, _, _) = registry_in(&dir.path().join("ort"), factory, 512);
        let manifest = parity_manifest(&dir, "model");

        // Measurement load: ResilientRunner must NOT be armed, so a WebGPU
        // runtime failure surfaces as Err instead of silently falling back to CPU.
        let measured = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                    measurement: true,
                    ..SessionConfig::default()
                },
            )
            .expect("measurement load");
        fail_webgpu.store(true, Ordering::SeqCst);
        let result = measured.embed_query("probe query");
        assert!(
            result.is_err(),
            "measurement session must fail closed on WebGPU error instead of silently falling back to CPU"
        );

        // Serving load: ResilientRunner IS armed, so WebGPU runtime failure falls back to CPU.
        fail_webgpu.store(false, Ordering::SeqCst);
        let serving = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                    measurement: false,
                    ..SessionConfig::default()
                },
            )
            .expect("serving load");
        fail_webgpu.store(true, Ordering::SeqCst);
        assert!(
            serving.embed_query("live query").is_ok(),
            "serving session must still fall back to CPU on WebGPU runtime error"
        );
    }

    /// Append an OpenVINO variant so provider fallback and parity paths run.
    fn add_openvino_variant(model_dir: &std::path::Path) {
        let mut value: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(model_dir.join("model.json")).expect("manifest"),
        )
        .expect("value");
        let files = value["components"][0]["variants"][0]["files"].clone();
        let parity_group = value["components"][0]["variants"][0]["parity_group"].clone();
        let variant = serde_json::json!({
            "variant_id": "fp32-openvino",
            "precision": "fp32",
            "providers": ["openvino"],
            "shape_mode": {"kind": "dynamic"},
            "files": files,
            "parity_group": parity_group,
            "ep_hints": null
        });
        value["components"][0]["variants"]
            .as_array_mut()
            .expect("variants")
            .push(variant);
        std::fs::write(
            model_dir.join("model.json"),
            serde_json::to_string_pretty(&value).expect("json"),
        )
        .expect("write manifest");
    }

    // SPEC-0005-R16
    #[test]
    fn ep_failure_falls_back_to_cpu_and_emits_event() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            if spec.provider == ProviderKind::OpenVino {
                Err(InferError::ProviderUnavailable {
                    provider: ProviderKind::OpenVino,
                })
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    spec.workload,
                    8,
                )))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("fallback-ep");
        let manifest = parity_manifest(&dir, "model");
        let config = SessionConfig {
            provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
            ..SessionConfig::default()
        };
        let embedder = registry
            .load_text_embedder(&manifest, &config)
            .expect("loaded on CPU");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        let events = sink.events();
        assert!(events.iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                from: ProviderKind::OpenVino,
                to: ProviderKind::Cpu,
                reason: FallbackReason::LoadFailed,
                ..
            }
        )));
    }

    // SPEC-0005-R17
    #[test]
    fn npu_parity_failure_falls_back_to_cpu() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            if spec.provider == ProviderKind::OpenVino {
                Ok(Box::new(FakeRunner::scripted(
                    ProviderKind::OpenVino,
                    spec.workload,
                    vec![vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]],
                    vec![1, 8],
                )))
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    spec.workload,
                    8,
                )))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("fallback-parity");
        let manifest = parity_manifest(&dir, "model");
        let config = SessionConfig {
            provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
            ..SessionConfig::default()
        };
        let embedder = registry
            .load_text_embedder(&manifest, &config)
            .expect("CPU after parity miss");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        let events = sink.events();
        assert!(events.iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                reason: FallbackReason::ParityFailed,
                ..
            }
        )));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, InferEvent::ParityVerified { passed: false, .. }))
        );
    }

    // SPEC-0005-R17
    #[test]
    fn cpu_parity_failure_refuses_load() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::scripted(
                ProviderKind::Cpu,
                spec.workload,
                vec![vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]],
                vec![1, 8],
            )))
        });
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("parity-cpu");
        let manifest = parity_manifest(&dir, "model");
        assert!(matches!(
            registry.load_text_embedder(&manifest, &SessionConfig::default()),
            Err(InferError::ParityFailed {
                provider: ProviderKind::Cpu,
                ..
            })
        ));
    }

    // SPEC-0005-R16, SPEC-0005-R11
    #[test]
    fn loading_uses_separate_query_and_indexing_sessions() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                spec.workload,
                8,
            )))
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("dual");
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("loaded");
        let specs = specs.lock().expect("specs").clone();
        assert_eq!(specs.len(), 2);
        assert!(specs.iter().any(|spec| spec.workload == Workload::Query));
        assert!(specs.iter().any(|spec| spec.workload == Workload::Indexing));
        assert!(specs.iter().all(|spec| {
            spec.cache_path
                .as_ref()
                .is_some_and(|path| path.to_string_lossy().contains("ort"))
        }));
        embedder
            .apply_governor_hint(GovernorHint::default())
            .expect("hint");
    }

    // SPEC-0005-R4, SPEC-0005-R2
    #[test]
    fn inspection_never_touches_vision_or_weights_beyond_metadata() {
        let (registry, _, _) = registry(
            FakeFactory::new(|spec: &SessionSpec| {
                Ok(Box::new(FakeRunner::embedding(
                    ProviderKind::Cpu,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let dir = TestDir::new("inspect");
        let model_dir = write_model_dir(&dir, "model", &base_manifest_json());
        let manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("inspect");
        assert_eq!(manifest.manifest().id, "embed/fixture-mini/v1");
        assert!(
            registry
                .inspect_manifest(&dir.path().join("absent"), false)
                .is_err()
        );
    }

    /// Asset loader that records every path a load touches (R22).
    #[derive(Clone, Default)]
    struct CountedAssets {
        touched: Arc<Mutex<Vec<String>>>,
    }

    impl CountedAssets {
        fn record(&self, path: &Path) {
            if let Ok(mut touched) = self.touched.lock() {
                touched.push(path.to_string_lossy().to_string());
            }
        }

        fn paths(&self) -> Vec<String> {
            self.touched
                .lock()
                .map(|paths| paths.clone())
                .unwrap_or_default()
        }

        fn vision_paths(&self) -> Vec<String> {
            self.paths()
                .into_iter()
                .filter(|path| {
                    std::path::Path::new(path)
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with("vision"))
                })
                .collect()
        }
    }

    impl crate::manifest::AssetLoader for CountedAssets {
        fn metadata_len(&self, path: &Path) -> std::io::Result<u64> {
            self.record(path);
            std::fs::metadata(path).map(|metadata| metadata.len())
        }

        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            self.record(path);
            std::fs::read(path)
        }

        fn sha256(&self, path: &Path) -> std::io::Result<String> {
            self.record(path);
            <crate::manifest::RealAssets as crate::manifest::AssetLoader>::sha256(
                &crate::manifest::RealAssets,
                path,
            )
        }
    }

    fn is_vision_file(path: &Path) -> bool {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("vision"))
    }

    fn embedding_runner(spec: &SessionSpec) -> Result<Box<dyn SessionRunner>> {
        if is_vision_file(&spec.file) {
            Ok(Box::new(FakeRunner::vision(
                ProviderKind::Cpu,
                spec.workload,
                8,
            )))
        } else {
            Ok(Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                spec.workload,
                8,
            )))
        }
    }

    // SPEC-0005-R22
    #[test]
    fn text_query_never_opens_vision_component() {
        let factory = FakeFactory::new(embedding_runner);
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("text-only");
        let model_dir = crate::test_support::write_multimodal_model_dir(&dir, "model", true);
        let count = CountedAssets::default();
        let manifest =
            crate::manifest::inspect_manifest_with(&model_dir, false, Arc::new(count.clone()))
                .expect("manifest");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("text loads");
        let query = embedder.embed_query("hello").expect("query");
        assert_eq!(query.modality, seeky_core::Modality::Text);
        embedder
            .embed_passages(&["hello passage"], &CancelToken::new())
            .expect("passages");
        assert_eq!(
            count.vision_paths(),
            Vec::<String>::new(),
            "text load touched vision assets"
        );
        let specs = specs.lock().expect("specs").clone();
        assert!(!specs.is_empty());
        for spec in specs {
            assert!(
                !is_vision_file(&spec.file),
                "text load created a vision session"
            );
        }
    }

    // SPEC-0005-R22
    #[test]
    fn text_loads_even_when_vision_pack_absent() {
        let (registry, _, _) = registry(FakeFactory::new(embedding_runner), 512);
        let dir = TestDir::new("no-pack");
        let model_dir = crate::test_support::write_multimodal_model_dir(&dir, "model", false);
        let manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("manifest validates without vision files");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("text component loads alone");
        assert_eq!(embedder.descriptor().modality, seeky_core::Modality::Text);
        assert!(matches!(
            registry.load_vision_embedder(&manifest, &SessionConfig::default()),
            Err(InferError::MissingAsset {
                kind: AssetKind::ModelWeights
            })
        ));
    }

    // SPEC-0005-R22
    #[test]
    fn vision_unload_keeps_text_session_serving() {
        let text_live = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let vision_live = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let text_counter = Arc::clone(&text_live);
        let vision_counter = Arc::clone(&vision_live);
        let factory = FakeFactory::new(move |spec: &SessionSpec| {
            if is_vision_file(&spec.file) {
                Ok(Box::new(
                    FakeRunner::vision(ProviderKind::Cpu, spec.workload, 8)
                        .counting_live(Arc::clone(&vision_counter)),
                ))
            } else {
                Ok(Box::new(
                    FakeRunner::embedding(ProviderKind::Cpu, spec.workload, 8)
                        .counting_live(Arc::clone(&text_counter)),
                ))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("unload");
        let model_dir = crate::test_support::write_multimodal_model_dir(&dir, "model", true);
        let manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("manifest");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("text");
        let vision = registry
            .load_vision_embedder(&manifest, &SessionConfig::default())
            .expect("vision");
        assert_eq!(text_live.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(vision_live.load(std::sync::atomic::Ordering::SeqCst), 1);
        let image = crate::test_support::VISION_PIXELS;
        let vector = vision
            .embed_image_query(seeky_core::ImageInput::Rgb8 {
                width: 2,
                height: 2,
                bytes: &image,
            })
            .expect("image query");
        assert_eq!(vector.values.len(), 8);

        vision.unload();
        assert_eq!(
            vision_live.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "unload drops the vision session"
        );
        assert_eq!(text_live.load(std::sync::atomic::Ordering::SeqCst), 2);
        // Text keeps serving after the vision session is gone.
        embedder
            .embed_query("hello")
            .expect("text query after unload");
        embedder
            .embed_passages(&["hello passage"], &CancelToken::new())
            .expect("text passages after unload");
        assert_eq!(text_live.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(
            sink.events()
                .iter()
                .any(|event| matches!(event, InferEvent::VisionComponentUnloaded { .. }))
        );
        // A later vision call reloads lazily from the verified manifest.
        let vector = vision
            .embed_image_query(seeky_core::ImageInput::Rgb8 {
                width: 2,
                height: 2,
                bytes: &image,
            })
            .expect("reloaded image query");
        assert_eq!(vector.values.len(), 8);
        assert_eq!(vision_live.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(vision.descriptor().modality, seeky_core::Modality::Image);
    }

    // SPEC-0005-R21
    #[test]
    fn vision_embedder_tags_image_modality_and_space() {
        let (registry, _, _) = registry(FakeFactory::new(embedding_runner), 512);
        let dir = TestDir::new("image-tags");
        let model_dir = crate::test_support::write_multimodal_model_dir(&dir, "model", true);
        let manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("manifest");
        let vision = registry
            .load_vision_embedder(&manifest, &SessionConfig::default())
            .expect("vision");
        assert_eq!(vision.descriptor().modality, seeky_core::Modality::Image);
        assert_eq!(
            vision.descriptor().space_id.as_deref(),
            Some("fixture-mini/2026.11.r1")
        );
        assert!(vision.descriptor().parity_group.is_some());
        assert_eq!(vision.dimension(), 8);
        let image = crate::test_support::VISION_PIXELS;
        for input in [
            seeky_core::ImageInput::Rgb8 {
                width: 2,
                height: 2,
                bytes: &image,
            },
            seeky_core::ImageInput::Encoded {
                format: seeky_core::EncodedImageFormat::Png,
                bytes: &png_bytes(2, 2, &image),
            },
        ] {
            let vector = vision.embed_image_query(input).expect("embed image");
            assert_eq!(vector.modality, seeky_core::Modality::Image);
            assert_eq!(vector.space_id, "fixture-mini/2026.11.r1");
            assert_eq!(vector.parity_group.as_deref(), Some("pg-v1-fp32ref"));
            assert_eq!(vector.values.len(), 8);
            assert!(vector.values.iter().all(|value| value.is_finite()));
            let norm = vector
                .values
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt();
            assert!((norm - 1.0).abs() < 1e-5, "normalized, norm={norm}");
        }
        // The batch path tags every row and rejects a cancelled call.
        let vectors = vision
            .embed_images(
                &[seeky_core::ImageInput::Rgb8 {
                    width: 2,
                    height: 2,
                    bytes: &image,
                }; 2],
                &CancelToken::new(),
            )
            .expect("batch");
        assert_eq!(vectors.len(), 2);
        assert!(vectors.iter().all(|vector| {
            vector.modality == seeky_core::Modality::Image && vector.values.len() == 8
        }));
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert!(matches!(
            vision.embed_images(
                &[seeky_core::ImageInput::Rgb8 {
                    width: 2,
                    height: 2,
                    bytes: &image,
                }],
                &cancelled
            ),
            Err(InferError::Cancelled)
        ));
    }

    // ------------------------------------------------------------------
    // WP-5.1: provider identity, parity on load, fallback, diagnostics.
    // ------------------------------------------------------------------

    /// A runner that delegates to a fake until `fail` is set, then fails once
    /// and serves again (so the CPU rerun is the only recovery path).
    struct FaultyRunner {
        inner: crate::fake::FakeRunner,
        fail: Arc<AtomicBool>,
        failed: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl SessionRunner for FaultyRunner {
        fn run(
            &mut self,
            inputs: &[crate::session::NamedTensor],
            outputs: &[seeky_core::TensorSpec],
        ) -> Result<Vec<crate::session::NamedTensor>> {
            if self.fail.load(Ordering::SeqCst)
                && self
                    .failed
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    == 0
            {
                return Err(InferError::Runtime {
                    provider: ProviderKind::OpenVino,
                    code: 7,
                });
            }
            self.inner.run(inputs, outputs)
        }

        fn reconfigure(&mut self, limits: crate::session::SessionLimits) -> Result<()> {
            self.inner.reconfigure(limits)
        }
    }

    fn openvino_id() -> ProviderId {
        ProviderId {
            kind: ProviderKind::OpenVino,
            supplier: EpSupplier::Native,
            device_index: 0,
        }
    }

    /// Append a QNN variant next to the OpenVINO one.
    fn add_qnn_variant(model_dir: &Path) {
        let mut value: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(model_dir.join("model.json")).expect("manifest"),
        )
        .expect("value");
        let files = value["components"][0]["variants"][0]["files"].clone();
        let variant = serde_json::json!({
            "variant_id": "fp32-qnn",
            "precision": "fp32",
            "providers": ["qnn"],
            "shape_mode": {"kind": "dynamic"},
            "files": files,
            "parity_group": null,
            "ep_hints": null
        });
        value["components"][0]["variants"]
            .as_array_mut()
            .expect("variants")
            .push(variant);
        std::fs::write(
            model_dir.join("model.json"),
            serde_json::to_string_pretty(&value).expect("json"),
        )
        .expect("write manifest");
    }

    /// Counts every session run, so a reused parity verdict is observable.
    struct CountingRunner {
        inner: crate::fake::FakeRunner,
        runs: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl SessionRunner for CountingRunner {
        fn run(
            &mut self,
            inputs: &[crate::session::NamedTensor],
            outputs: &[seeky_core::TensorSpec],
        ) -> Result<Vec<crate::session::NamedTensor>> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.inner.run(inputs, outputs)
        }

        fn reconfigure(&mut self, limits: crate::session::SessionLimits) -> Result<()> {
            self.inner.reconfigure(limits)
        }
    }

    // SPEC-0012-R6
    #[test]
    fn parity_on_load_reuses_spec0005_tuple() {
        let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        let factory = FakeFactory::new(move |spec: &SessionSpec| {
            Ok(Box::new(CountingRunner {
                inner: FakeRunner::embedding(spec.provider, spec.workload, 8),
                runs: Arc::clone(&counted),
            }))
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("parity-tuple");
        let manifest = parity_manifest(&dir, "model");
        let config = SessionConfig {
            provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
            ..SessionConfig::default()
        };
        let first = registry
            .load_text_embedder(&manifest, &config)
            .expect("loaded on openvino");
        assert_eq!(first.descriptor().provider, ProviderKind::OpenVino);
        let sessions_after_first = runs.load(Ordering::SeqCst);
        let second = registry
            .load_text_embedder(&manifest, &config)
            .expect("loaded again");
        assert_eq!(second.descriptor().provider, ProviderKind::OpenVino);
        assert_eq!(
            runs.load(Ordering::SeqCst),
            sessions_after_first,
            "the same (model, revision, variant, provider, ort, device) tuple reuses the verdict"
        );
        // The verdict is reported once, when it is actually checked.
        let passed = sink
            .events()
            .into_iter()
            .filter(|event| matches!(event, InferEvent::ParityVerified { passed: true, .. }))
            .count();
        assert_eq!(passed, 1, "a reused verdict is not re-checked");
    }

    // SPEC-0012-R6
    #[test]
    fn parity_failure_disables_only_that_provider_for_that_model() {
        let specs = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&specs);
        let factory = FakeFactory::new(move |spec: &SessionSpec| {
            if let Ok(mut specs) = recorded.lock() {
                specs.push(spec.provider);
            }
            if spec.provider == ProviderKind::OpenVino {
                Ok(Box::new(FakeRunner::scripted(
                    ProviderKind::OpenVino,
                    spec.workload,
                    vec![vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]],
                    vec![1, 8],
                )))
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }
        });
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("parity-scope");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        add_openvino_variant(&model_dir);
        add_qnn_variant(&model_dir);
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");

        let openvino = SessionConfig {
            provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
            ..SessionConfig::default()
        };
        let embedder = registry
            .load_text_embedder(&manifest, &openvino)
            .expect("CPU after parity miss");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        let attempts_after_failure = specs
            .lock()
            .map(|specs| {
                specs
                    .iter()
                    .filter(|p| **p == ProviderKind::OpenVino)
                    .count()
            })
            .unwrap_or(0);
        assert!(attempts_after_failure > 0);

        // A second request does not retry the refused provider in this process.
        let again = registry
            .load_text_embedder(&manifest, &openvino)
            .expect("CPU again");
        assert_eq!(again.descriptor().provider, ProviderKind::Cpu);
        assert_eq!(
            specs
                .lock()
                .map(|specs| specs
                    .iter()
                    .filter(|p| **p == ProviderKind::OpenVino)
                    .count())
                .unwrap_or(0),
            attempts_after_failure,
            "the refused provider is not re-attempted for this model"
        );

        // Another provider for the same model is still attempted and used.
        let qnn = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::Qnn),
                    ..SessionConfig::default()
                },
            )
            .expect("qnn loads");
        assert_eq!(qnn.descriptor().provider, ProviderKind::Qnn);
    }

    // SPEC-0012-R6
    #[test]
    fn parity_vectors_are_read_from_the_verified_manifest() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                spec.provider,
                spec.workload,
                8,
            )))
        });
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("parity-path");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        add_openvino_variant(&model_dir);
        let counted = CountedAssets::default();
        let manifest =
            crate::manifest::inspect_manifest_with(&model_dir, false, Arc::new(counted.clone()))
                .expect("manifest");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("loaded");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        let declared = manifest
            .text_component()
            .expect("text")
            .parity
            .vectors_file
            .path
            .clone();
        assert!(
            counted.paths().iter().any(|path| path.ends_with(&declared)),
            "parity vectors come from the verified manifest: {:?}",
            counted.paths()
        );
    }

    // SPEC-0012-R6
    #[test]
    fn parity_result_is_reported_through_infer_events_only() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            if spec.provider == ProviderKind::OpenVino {
                Ok(Box::new(FakeRunner::scripted(
                    ProviderKind::OpenVino,
                    spec.workload,
                    vec![vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
                    vec![1, 8],
                )))
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("parity-events");
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
                    ..SessionConfig::default()
                },
            )
            .expect("CPU after parity miss");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        assert!(
            sink.events()
                .iter()
                .any(|event| matches!(event, InferEvent::ParityVerified { passed: false, .. }))
        );
        assert!(sink.events().iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                reason: FallbackReason::ParityFailed,
                ..
            }
        )));
        // The provider diagnostics surface carries no parity verdict (R6).
        let diagnostics = registry.provider_diagnostics();
        for event in &diagnostics.events {
            let json = serde_json::to_string(event).expect("serialize event");
            assert!(
                !json.to_ascii_lowercase().contains("parity"),
                "parity belongs to InferEvent: {json}"
            );
        }
    }

    // SPEC-0012-R7
    #[test]
    fn load_failure_falls_back_to_cpu() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            if spec.provider == ProviderKind::OpenVino {
                Err(InferError::ProviderUnavailable {
                    provider: ProviderKind::OpenVino,
                })
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("load-fallback");
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
                    ..SessionConfig::default()
                },
            )
            .expect("CPU after load failure");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        assert!(sink.events().iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                reason: FallbackReason::LoadFailed,
                ..
            }
        )));
    }

    // SPEC-0012-R7
    #[test]
    fn runtime_failure_mid_batch_is_all_or_nothing() {
        let fail = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let fail_flag = Arc::clone(&fail);
        let failed_count = Arc::clone(&failed);
        let factory = FakeFactory::new(move |spec: &SessionSpec| {
            let inner = FakeRunner::embedding(spec.provider, spec.workload, 8);
            if spec.provider == ProviderKind::OpenVino {
                Ok(Box::new(FaultyRunner {
                    inner,
                    fail: Arc::clone(&fail_flag),
                    failed: Arc::clone(&failed_count),
                }))
            } else {
                Ok(Box::new(inner))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("runtime-fallback");
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
                    ..SessionConfig::default()
                },
            )
            .expect("openvino passes parity");
        assert_eq!(embedder.descriptor().provider, ProviderKind::OpenVino);
        // The accelerator now fails mid-batch.
        fail.store(true, Ordering::SeqCst);
        let vectors = embedder
            .embed_passages(&["one", "two", "three", "four"], &CancelToken::new())
            .expect("served on CPU");
        assert_eq!(vectors.len(), 4, "every row comes back, none half-done");
        assert!(vectors.iter().all(|vector| vector.values.len() == 8));
        assert_eq!(failed.load(Ordering::SeqCst), 1, "one failure observed");
        assert!(
            sink.events().iter().any(|event| matches!(
                event,
                InferEvent::ProviderFallback {
                    reason: FallbackReason::RuntimeFailed,
                    ..
                }
            )),
            "the state change is reported"
        );
        // Later calls go straight to CPU, without a second event.
        let before = sink.events().len();
        embedder
            .embed_query("after the fallback")
            .expect("cpu query");
        assert_eq!(sink.events().len(), before);
    }

    // SPEC-0012-R7: the device of a session that failed while serving may be
    // gone, so a model loaded after that starts on CPU until an explicit retry.
    #[test]
    fn a_runtime_failure_keeps_later_loads_off_the_provider() {
        let fail = Arc::new(AtomicBool::new(false));
        let fail_flag = Arc::clone(&fail);
        let factory = FakeFactory::new(move |spec: &SessionSpec| {
            let inner = FakeRunner::embedding(spec.provider, spec.workload, 8);
            if spec.provider == ProviderKind::OpenVino {
                Ok(Box::new(FaultyRunner {
                    inner,
                    fail: Arc::clone(&fail_flag),
                    failed: Arc::default(),
                }))
            } else {
                Ok(Box::new(inner))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("runtime-refusal");
        let manifest = parity_manifest(&dir, "model");
        let load = || {
            registry
                .load_text_embedder(
                    &manifest,
                    &SessionConfig {
                        provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
                        ..SessionConfig::default()
                    },
                )
                .expect("loads")
        };
        let failures = || {
            sink.events()
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        InferEvent::ProviderFallback {
                            reason: FallbackReason::RuntimeFailed,
                            ..
                        }
                    )
                })
                .count()
        };
        let embed = |embedder: &Arc<dyn TextEmbedder>| {
            embedder
                .embed_passages(&["one"], &CancelToken::new())
                .expect("served");
        };
        let embedder = load();
        fail.store(true, Ordering::SeqCst);
        embed(&embedder);
        fail.store(false, Ordering::SeqCst);
        assert_eq!(load().descriptor().provider, ProviderKind::Cpu);
        // The indexing session that the same model creates again, too.
        embedder.release_indexing_session();
        embed(&embedder);
        assert_eq!(embedder.indexing_provider(), ProviderKind::Cpu);
        let stand_in = registry.cpu_stand_in();
        assert_eq!(stand_in.reason(), Some(CpuStandIn::Failed));

        registry.retry_refused_providers();
        assert_eq!(stand_in.reason(), None);
        let embedder = load();
        assert_eq!(embedder.descriptor().provider, ProviderKind::OpenVino);
        assert_eq!(failures(), 1);
        fail.store(true, Ordering::SeqCst);
        embed(&embedder);
        assert_eq!(failures(), 2, "a failure after the retry is reported");
    }

    /// A model on OpenVINO and on the CPU whose runs take time on a fake clock.
    struct Timed {
        registry: ModelRegistry,
        sink: CaptureSink,
        manifest: ValidatedManifest,
        accelerator: Arc<AtomicU64>,
        cpu: Arc<AtomicU64>,
        cpu_sessions: Arc<AtomicUsize>,
        cpu_fails: Arc<AtomicBool>,
        /// Every session that was asked for.
        specs: Arc<Mutex<Vec<SessionSpec>>>,
        _dir: TestDir,
    }

    impl Timed {
        /// Speeds in tokens per millisecond.
        fn new(name: &str, accelerator: u64, cpu: u64) -> Self {
            let micros = Micros::default();
            let accelerator = Arc::new(AtomicU64::new(accelerator));
            let cpu = Arc::new(AtomicU64::new(cpu));
            let cpu_sessions = Arc::new(AtomicUsize::new(0));
            let cpu_fails = Arc::new(AtomicBool::new(false));
            let factory = FakeFactory::new({
                let (clock, accelerator) = (micros.clone(), Arc::clone(&accelerator));
                let cpu = Arc::clone(&cpu);
                let (sessions, fails) = (Arc::clone(&cpu_sessions), Arc::clone(&cpu_fails));
                move |spec: &SessionSpec| {
                    let on_cpu = spec.provider == ProviderKind::Cpu;
                    if on_cpu && spec.workload == Workload::Indexing {
                        sessions.fetch_add(1, Ordering::SeqCst);
                        if fails.load(Ordering::SeqCst) {
                            return Err(InferError::Runtime {
                                provider: ProviderKind::Cpu,
                                code: 1,
                            });
                        }
                    }
                    Ok(Box::new(TimedRunner {
                        micros: clock.clone(),
                        tokens_per_ms: Arc::clone(if on_cpu { &cpu } else { &accelerator }),
                        inner: FakeRunner::embedding(spec.provider, spec.workload, 8),
                    }))
                }
            });
            let specs = Arc::clone(&factory.specs);
            let (mut registry, _, sink) = registry(factory, 512);
            registry.paces = Arc::new(crate::provider::pace::Paces::new(micros.clock()));
            let dir = TestDir::new(name);
            Self {
                registry,
                sink,
                manifest: parity_manifest(&dir, "model"),
                accelerator,
                cpu,
                cpu_sessions,
                cpu_fails,
                specs,
                _dir: dir,
            }
        }

        fn load(&self) -> Arc<dyn TextEmbedder> {
            self.load_with(SessionConfig::default().indexing_intra_op_threads)
        }

        fn load_with(&self, indexing_intra_op_threads: usize) -> Arc<dyn TextEmbedder> {
            self.registry
                .load_text_embedder(
                    &self.manifest,
                    &SessionConfig {
                        provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
                        indexing_intra_op_threads,
                        ..SessionConfig::default()
                    },
                )
                .expect("loads")
        }

        fn taken_over(&self) -> usize {
            self.sink
                .events()
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        InferEvent::ProviderFallback {
                            reason: FallbackReason::SlowerThanCpu,
                            ..
                        }
                    )
                })
                .count()
        }
    }

    /// 16 passages of 512 tokens: one batch, and one part of the CPU.
    fn embed_window(embedder: &Arc<dyn TextEmbedder>) -> Vec<Vec<f32>> {
        let passages: Vec<String> = (0..16)
            .map(|index| format!("word{index} ").repeat(600))
            .collect();
        let passages: Vec<&str> = passages.iter().map(String::as_str).collect();
        embedder
            .embed_passages(&passages, &CancelToken::new())
            .expect("served")
            .into_iter()
            .map(|vector| vector.values)
            .collect()
    }

    /// The window after which the CPU serves, of at most `limit`.
    fn windows_until_the_cpu(embedder: &Arc<dyn TextEmbedder>, limit: usize) -> Option<usize> {
        (1..=limit).find(|_| {
            embed_window(embedder);
            embedder.indexing_provider() == ProviderKind::Cpu
        })
    }

    // SPEC-0012-R67: another program was busy while the CPU was measured.
    #[test]
    fn a_busy_moment_of_the_cpu_does_not_decide_for_good() {
        let model = Timed::new("busy-moment", 2, 1);
        let embedder = model.load();
        assert_eq!(windows_until_the_cpu(&embedder, 12), None);
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 1, "compared");
        model.cpu.store(40, Ordering::SeqCst);
        assert!(windows_until_the_cpu(&embedder, 90).is_some());
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 2);
        assert_eq!(model.taken_over(), 1);
    }

    // SPEC-0012-R67: the card waits on one thread, the CPU it is compared with
    // does not.
    #[test]
    fn pace_compares_with_the_cpu_threads() {
        let model = Timed::new("comparison-threads", 2, 1);
        let embedder = model.load_with(12);
        assert_eq!(windows_until_the_cpu(&embedder, 12), None);
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 1, "compared");
        let specs = model.specs.lock().expect("specs");
        let compared = specs
            .iter()
            .find(|spec| spec.provider == ProviderKind::Cpu && spec.workload == Workload::Indexing)
            .expect("the CPU session of the comparison");
        assert_eq!(compared.intra_op_threads, 12);
        assert_eq!(thread_settings(compared).intra_op_threads, 12);
    }

    // SPEC-0012-R67: full speed gives the CPU more threads, so it is another CPU.
    #[test]
    fn another_number_of_threads_is_compared_again() {
        let model = Timed::new("threads", 2, 1);
        let embedder = model.load();
        let hint = |indexing_threads| GovernorHint {
            indexing_threads,
            ..GovernorHint::default()
        };
        for (threads, sessions) in [(2, 1), (4, 2), (2, 2), (4, 2)] {
            embedder.apply_governor_hint(hint(threads)).expect("hint");
            embedder.release_indexing_session();
            assert_eq!(windows_until_the_cpu(&embedder, 12), None);
            assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), sessions);
        }
    }

    // SPEC-0012-R67: a full card does not fail, it is slow. A window takes 4 s
    // here: 3 warm up, 3 are measured, and 4 run on the CPU.
    #[test]
    fn a_slow_accelerator_gives_way_to_the_cpu() {
        let model = Timed::new("slow-accelerator", 2, 40);
        let embedder = model.load();
        assert_eq!(embedder.indexing_provider(), ProviderKind::OpenVino);
        let first = embed_window(&embedder);
        assert_eq!(windows_until_the_cpu(&embedder, 60), Some(9));
        assert_eq!(embed_window(&embedder), first, "the vectors stay the same");
        assert_eq!(model.taken_over(), 1);
        // The provider is refused for the process, as after a failure (R7).
        assert_eq!(model.load().descriptor().provider, ProviderKind::Cpu);
        model.registry.retry_refused_providers();
        let embedder = model.load();
        assert_eq!(embedder.descriptor().provider, ProviderKind::OpenVino);
        assert_eq!(windows_until_the_cpu(&embedder, 60), Some(10));
        assert_eq!(model.taken_over(), 2, "reported again after the retry");
    }

    // SPEC-0012-R67: each call clears the CPU session that stands in on battery;
    // the one of the comparison stays.
    #[test]
    fn a_comparison_goes_on_over_several_calls() {
        let model = Timed::new("comparison-calls", 40, 40);
        let embedder = model.load();
        for _ in 0..200 {
            embed_window(&embedder);
        }
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 1);
        assert_eq!(embedder.indexing_provider(), ProviderKind::OpenVino);
        // The card becomes slow later: it is compared again.
        model.accelerator.store(2, Ordering::SeqCst);
        assert!(windows_until_the_cpu(&embedder, 60).is_some());
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 2);
    }

    // SPEC-0012-R67, R9: on battery the CPU serves anyway, so the comparison
    // ends without a result.
    #[test]
    fn battery_power_ends_a_comparison() {
        let model = Timed::new("comparison-battery", 2, 40);
        let embedder = model.load();
        for _ in 0..7 {
            embed_window(&embedder);
        }
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 1, "comparing");
        embedder.refresh_indexing_power_permission(&|| false);
        for _ in 0..20 {
            embed_window(&embedder);
        }
        embedder.refresh_indexing_power_permission(&|| true);
        assert_eq!(model.taken_over(), 0);
        assert_eq!(windows_until_the_cpu(&embedder, 60), Some(7));
    }

    // SPEC-0012-R67: rests and memory pressure drop the session every few
    // seconds; the time that was measured before counts.
    #[test]
    fn a_rebuilt_session_keeps_the_measured_time() {
        let model = Timed::new("rebuilt-session", 2, 40);
        let embedder = model.load();
        for _ in 0..5 {
            embed_window(&embedder);
        }
        embedder.release_indexing_session();
        // 3 warm up again, 1 fills the window, 4 run on the CPU.
        assert_eq!(windows_until_the_cpu(&embedder, 60), Some(8));
    }

    // SPEC-0012-R67
    #[test]
    fn small_batches_never_cause_a_change() {
        let model = Timed::new("small-batches", 1, 1_000);
        let embedder = model.load();
        let passage = "word ".repeat(400);
        for _ in 0..200 {
            embedder
                .embed_passages(&[&passage], &CancelToken::new())
                .expect("served");
        }
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 0);
        assert_eq!(embedder.indexing_provider(), ProviderKind::OpenVino);
    }

    // SPEC-0012-R67
    #[test]
    fn a_failed_comparison_keeps_the_accelerator() {
        let model = Timed::new("failed-comparison", 2, 40);
        let embedder = model.load();
        model.cpu_fails.store(true, Ordering::SeqCst);
        let first = embed_window(&embedder);
        for _ in 0..60 {
            assert_eq!(embed_window(&embedder), first);
        }
        assert_eq!(embedder.indexing_provider(), ProviderKind::OpenVino);
        assert_eq!(model.taken_over(), 0);
        assert_eq!(model.cpu_sessions.load(Ordering::SeqCst), 3, "the limit");
    }

    // SPEC-0012-R7
    #[test]
    fn fallback_event_is_emitted_once_per_tuple() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            if spec.provider == ProviderKind::OpenVino {
                Err(InferError::ProviderUnavailable {
                    provider: ProviderKind::OpenVino,
                })
            } else {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }
        });
        let (registry, _, sink) = registry(factory, 512);
        let dir = TestDir::new("fallback-once");
        let manifest = parity_manifest(&dir, "model");
        let config = SessionConfig {
            provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
            ..SessionConfig::default()
        };
        for _ in 0..3 {
            registry
                .load_text_embedder(&manifest, &config)
                .expect("CPU");
        }
        let fallbacks = sink
            .events()
            .into_iter()
            .filter(|event| {
                matches!(
                    event,
                    InferEvent::ProviderFallback {
                        from: ProviderKind::OpenVino,
                        reason: FallbackReason::LoadFailed,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(fallbacks, 1, "one event per (component, provider, reason)");
    }

    // SPEC-0012-R8, R12
    #[test]
    fn policy_change_applies_to_new_sessions() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                spec.provider,
                spec.workload,
                8,
            )))
        });
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("policy-change");
        let manifest = parity_manifest(&dir, "model");
        let cpu = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("cpu");
        assert_eq!(cpu.descriptor().provider, ProviderKind::Cpu);
        let openvino = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::OpenVino),
                    ..SessionConfig::default()
                },
            )
            .expect("openvino");
        assert_eq!(openvino.descriptor().provider, ProviderKind::OpenVino);
        // The recipe a vector would be written with is unchanged (R12).
        assert_eq!(
            cpu.descriptor().space_recipe(1),
            openvino.descriptor().space_recipe(1)
        );
        assert_eq!(
            cpu.descriptor().parity_group,
            openvino.descriptor().parity_group
        );
        // The already-loaded handle keeps its own provider.
        assert_eq!(cpu.descriptor().provider, ProviderKind::Cpu);
    }

    // SPEC-0005-R4: only the selected component variant is verified.
    #[test]
    fn loader_verifies_only_the_selected_variant() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                spec.workload,
                8,
            )))
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("selected-variant");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        let mut value: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(model_dir.join("model.json")).expect("manifest"),
        )
        .expect("value");
        let cpu = value["components"][0]["variants"][0].clone();
        let mut gpu = cpu.clone();
        gpu["variant_id"] = serde_json::json!("fp16-webgpu");
        gpu["precision"] = serde_json::json!("fp16");
        gpu["providers"] = serde_json::json!(["webgpu"]);
        gpu["files"][0]["path"] = serde_json::json!("text_fp16_webgpu.onnx");
        gpu["files"][1]["path"] = serde_json::json!("text_fp16_webgpu.onnx.data");
        // The GPU pack is not deployed in this fixture, so its files are
        // deliberately absent; the CPU request never selects it.
        value["components"][0]["variants"] = serde_json::json!([gpu, cpu]);
        std::fs::write(
            model_dir.join("model.json"),
            serde_json::to_string_pretty(&value).expect("json"),
        )
        .expect("write manifest");
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("the selected CPU variant loads");
        assert_eq!(embedder.descriptor().variant_id, "fp32-cpu");
        assert_eq!(specs.lock().expect("specs").len(), 2);
    }

    // SPEC-0012-R39
    #[test]
    fn explicit_webgpu_selects_the_webgpu_variant() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                spec.provider,
                spec.workload,
                8,
            )))
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("webgpu-only");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        rewrite_variant_providers(&model_dir, &["webgpu"]);
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");
        let embedder = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                    ..SessionConfig::default()
                },
            )
            .expect("the WebGPU variant loads through the injected factory");
        assert_eq!(embedder.descriptor().provider, ProviderKind::WebGpu);
        let created = specs.lock().expect("specs");
        assert_eq!(created.len(), 2, "query and indexing sessions");
        assert!(
            created
                .iter()
                .all(|spec| spec.provider == ProviderKind::WebGpu),
            "both sessions target WebGPU"
        );
    }

    // SPEC-0012-R8
    #[test]
    fn cpu_refuses_a_webgpu_only_variant() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                spec.provider,
                spec.workload,
                8,
            )))
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("webgpu-only-cpu");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        rewrite_variant_providers(&model_dir, &["webgpu"]);
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");
        assert!(matches!(
            registry.load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::Cpu),
                    ..SessionConfig::default()
                }
            ),
            Err(InferError::NoCompatibleVariant { .. })
        ));
        assert!(
            specs.lock().map(|specs| specs.is_empty()).unwrap_or(false),
            "no session is created for a variant CPU cannot load"
        );
    }

    // ADR-0053 decision 1 & 6, SPEC-0012-R39: WebGPU accelerates the same
    // shipped CPU graph without requiring a separate GPU-only variant; parity
    // on load decides per component.
    #[test]
    fn explicit_webgpu_reuses_cpu_variant_without_manifest_edit() {
        let factory = FakeFactory::new(|spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::embedding(
                spec.provider,
                spec.workload,
                8,
            )))
        });
        let specs = Arc::clone(&factory.specs);
        let (registry, _, _) = registry(factory, 512);
        let dir = TestDir::new("webgpu-reuses-cpu");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");
        let embedder = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                    ..SessionConfig::default()
                },
            )
            .expect("WebGPU must reuse the shipped CPU graph");
        assert_eq!(embedder.descriptor().provider, ProviderKind::WebGpu);
        let created = specs.lock().expect("specs");
        assert_eq!(created.len(), 2);
        assert!(
            created
                .iter()
                .all(|spec| spec.provider == ProviderKind::WebGpu),
            "both sessions target WebGPU"
        );
    }

    // SPEC-0012-R10
    #[test]
    fn hardware_detection_triggers_no_download_or_reindex() {
        let dir = TestDir::new("detect-noop");
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(|spec: &SessionSpec| {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        let before: Vec<(String, u64)> = std::fs::read_dir(&model_dir)
            .expect("model dir")
            .map(|entry| {
                let entry = entry.expect("entry");
                (
                    entry.file_name().to_string_lossy().to_string(),
                    std::fs::metadata(entry.path())
                        .map(|meta| meta.len())
                        .unwrap_or(0),
                )
            })
            .collect();
        let profile = registry.detect_hardware();
        assert!(
            profile
                .probed
                .missing()
                .contains(&seeky_core::ProbeField::Power)
        );
        let after: Vec<(String, u64)> = std::fs::read_dir(&model_dir)
            .expect("model dir")
            .map(|entry| {
                let entry = entry.expect("entry");
                (
                    entry.file_name().to_string_lossy().to_string(),
                    std::fs::metadata(entry.path())
                        .map(|meta| meta.len())
                        .unwrap_or(0),
                )
            })
            .collect();
        assert_eq!(before, after, "detection touched no model asset");
        assert!(
            registry.provider_measurements().records.is_empty(),
            "detection measured nothing"
        );
        assert!(
            registry
                .provider_diagnostics()
                .events
                .iter()
                .any(|event| matches!(event, ProviderEvent::HardwareDetected { .. }))
        );
        // Availability is the CPU baseline plus the WebGPU loader, refused
        // until the opt-in plugin is configured (R39, R41).
        let availability = registry.provider_availability();
        assert!(
            availability
                .iter()
                .any(|entry| entry.id == ProviderId::cpu())
        );
        assert!(
            availability
                .iter()
                .filter(|entry| entry.id.kind != ProviderKind::Cpu)
                .all(|entry| matches!(entry.state, ProviderState::Refused(_))),
            "an unconfigured WebGPU pack is reported refused, not usable"
        );
        // A profile with a capable discrete GPU offers the tier, once (R10).
        let offered = registry.provider.detect(Arc::new(StaticProbe {
            profile: gpu_profile(),
        }));
        assert!(offered.has_discrete_gpu());
        assert!(registry.provider.gpu_tier_offered());
    }

    // SPEC-0012-R11
    #[test]
    fn provider_diagnostics_are_retained_and_forwarded() {
        let (registry, _, _) = registry(
            FakeFactory::new(|spec: &SessionSpec| {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let sink = Arc::new(CaptureProviderSink::default());
        registry.set_provider_event_sink(Arc::clone(&sink) as Arc<dyn ProviderEventSink>);
        // Not the machine of the test: its graphics card can be a second event (R10).
        let mut profile = gpu_profile();
        profile.gpus.clear();
        registry.provider.detect(Arc::new(StaticProbe { profile }));
        let diagnostics = registry.provider_diagnostics();
        assert_eq!(
            diagnostics.schema_version,
            seeky_core::PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
        );
        assert_eq!(diagnostics.events.len(), 1);
        assert_eq!(sink.events().len(), 1);
        assert!(matches!(
            sink.events().first(),
            Some(ProviderEvent::HardwareDetected { .. })
        ));
    }

    // SPEC-0012-R11, R10
    #[test]
    fn a_gpu_tier_offer_is_retained_and_forwarded() {
        // A folder of its own: the offer of the tier is remembered on disk.
        let dir = TestDir::new("provider-events");
        let (registry, _, _) = registry_in(
            &dir.path().join("ort"),
            FakeFactory::new(|spec: &SessionSpec| {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let sink = Arc::new(CaptureProviderSink::default());
        registry.set_provider_event_sink(Arc::clone(&sink) as Arc<dyn ProviderEventSink>);
        registry.provider.detect(Arc::new(StaticProbe {
            profile: gpu_profile(),
        }));
        for events in [registry.provider_diagnostics().events, sink.events()] {
            assert!(
                matches!(
                    events.as_slice(),
                    [
                        ProviderEvent::HardwareDetected { .. },
                        ProviderEvent::GpuTierOffered { .. }
                    ]
                ),
                "{events:?}"
            );
        }
    }

    /// A probe that blocks until the test releases it.
    struct BlockingProbe {
        gate: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl HardwareProbe for BlockingProbe {
        fn cpu(&self) -> Option<seeky_core::CpuInfo> {
            None
        }

        fn npus(&self) -> Option<Vec<seeky_core::NpuInfo>> {
            None
        }

        fn gpus(&self) -> Option<Vec<seeky_core::GpuInfo>> {
            if let Ok(gate) = self.gate.lock() {
                let _ = gate.recv_timeout(std::time::Duration::from_secs(5));
            }
            Some(vec![seeky_core::GpuInfo {
                vendor: seeky_core::GpuVendor::Amd,
                is_discrete: true,
                device_index: 0,
                device_name: None,
                driver_version: None,
            }])
        }

        fn power(&self) -> Option<seeky_core::PowerState> {
            Some(seeky_core::PowerState::Ac)
        }
    }

    struct StaticProbe {
        profile: seeky_core::HardwareProfile,
    }

    impl HardwareProbe for StaticProbe {
        fn cpu(&self) -> Option<seeky_core::CpuInfo> {
            Some(self.profile.cpu.clone())
        }

        fn npus(&self) -> Option<Vec<seeky_core::NpuInfo>> {
            Some(self.profile.npus.clone())
        }

        fn gpus(&self) -> Option<Vec<seeky_core::GpuInfo>> {
            Some(self.profile.gpus.clone())
        }

        fn power(&self) -> Option<seeky_core::PowerState> {
            Some(self.profile.power)
        }
    }

    fn gpu_profile() -> seeky_core::HardwareProfile {
        seeky_core::HardwareProfile {
            os: seeky_core::Os::Windows,
            arch: seeky_core::Arch::X86_64,
            cpu: seeky_core::CpuInfo {
                isa: seeky_core::CpuIsaLevel::Avx2,
                physical_cores: 4,
                logical_cores: 8,
            },
            npus: Vec::new(),
            gpus: vec![seeky_core::GpuInfo {
                vendor: seeky_core::GpuVendor::Amd,
                is_discrete: true,
                device_index: 0,
                device_name: None,
                driver_version: None,
            }],
            power: seeky_core::PowerState::Ac,
            probed: seeky_core::ProbeCompleteness::Complete,
        }
    }

    #[derive(Default)]
    struct CaptureProviderSink {
        events: Mutex<Vec<ProviderEvent>>,
    }

    impl CaptureProviderSink {
        fn events(&self) -> Vec<ProviderEvent> {
            self.events
                .lock()
                .map(|events| events.clone())
                .unwrap_or_default()
        }
    }

    impl ProviderEventSink for CaptureProviderSink {
        fn on_provider_event(&self, event: &ProviderEvent) {
            if let Ok(mut events) = self.events.lock() {
                events.push(event.clone());
            }
        }
    }

    /// Sampler that blocks until released, for the concurrency tests.
    struct GatedSampler {
        gate: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl crate::provider::MetricSampler for GatedSampler {
        fn sample(
            &self,
            _workload: Workload,
        ) -> std::result::Result<crate::provider::measurement::Sample, crate::provider::ProviderError>
        {
            if let Ok(gate) = self.gate.lock() {
                let _ = gate.recv_timeout(std::time::Duration::from_secs(5));
            }
            Ok(crate::provider::measurement::Sample {
                metric: seeky_core::WorkloadMetric::QueryLatency {
                    p50_us: 2_000,
                    p95_us: 3_000,
                },
                peak_rss_bytes: None,
                energy: seeky_core::EnergySample::unavailable(),
            })
        }
    }

    fn measurement_key(workload: Workload) -> crate::provider::MeasurementKey {
        crate::provider::MeasurementKey {
            provider: openvino_id(),
            model_revision: "2026.11.r1".to_string(),
            variant_id: "fp32-openvino".to_string(),
            workload,
            ort_version: "test".to_string(),
            device_fingerprint: device_fingerprint(),
            driver_version: Some("32.0".to_string()),
        }
    }

    // SPEC-0012-R13
    #[test]
    fn query_during_cold_compile_is_served_by_cpu() {
        let (registry, _, _) = registry(
            FakeFactory::new(|spec: &SessionSpec| {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let registry = Arc::new(registry);
        let dir = TestDir::new("cold-provider-work");
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("cpu embedder");
        let (release, gate) = std::sync::mpsc::channel();
        let probe = Arc::new(BlockingProbe {
            gate: Mutex::new(gate),
        });
        let worker = {
            let registry = Arc::clone(&registry);
            std::thread::spawn(move || {
                let _ = registry.provider.detect(probe);
            })
        };
        // The provider is busy; queries keep being served by the ready CPU
        // session and never wait for provider work.
        let vector = embedder.embed_query("served while the provider works");
        assert!(vector.is_ok());
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        release.send(()).expect("release the provider work");
        worker.join().expect("provider work finished");
    }

    // SPEC-0012-R13
    #[test]
    fn provider_work_never_holds_query_session_mutex() {
        let dir = TestDir::new("provider-lock");
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(|spec: &SessionSpec| {
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let registry = Arc::new(registry);
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("cpu embedder");
        let (release, gate) = std::sync::mpsc::channel();
        let sampler: Arc<dyn crate::provider::MetricSampler> = Arc::new(GatedSampler {
            gate: Mutex::new(gate),
        });
        let job = registry
            .provider
            .spawn_measurement(measurement_key(Workload::Query), sampler)
            .expect("measurement job");
        assert!(!job.is_finished(), "provider work is in flight");
        // The query session is free: a real query completes while the provider
        // work is still blocked on its gate.
        let vectors = embedder
            .embed_passages(&["passage one", "passage two"], &CancelToken::new())
            .expect("query session not held by provider work");
        assert_eq!(vectors.len(), 2);
        release.send(()).expect("release");
        job.join().expect("measurement finished");
        assert!(
            registry
                .provider
                .measurement(&measurement_key(Workload::Query))
                .is_some()
        );
    }

    // SPEC-0005-R31, ADR-0071
    #[test]
    fn text_embedder_shares_prepacked_weights_across_sessions_and_rebuilds() {
        type CapturedSpecs = Arc<Mutex<Vec<(Workload, Option<u64>)>>>;
        let dir = TestDir::new("shared-prepacked-weights");
        let captured: CapturedSpecs = Arc::new(Mutex::new(Vec::new()));
        let captured_in = Arc::clone(&captured);
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(move |spec: &SessionSpec| {
                captured_in.lock().expect("lock").push((
                    spec.workload,
                    spec.shared_weights
                        .as_ref()
                        .map(crate::session::SharedWeights::id),
                ));
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let manifest = parity_manifest(&dir, "model");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("load embedder");

        // Release the indexing session and force a lazy rebuild via embed_passages.
        embedder.release_indexing_session();
        let vectors = embedder
            .embed_passages(&["rebuilt passage"], &CancelToken::new())
            .expect("rebuild and embed");
        assert_eq!(vectors.len(), 1);

        // Second independent embedder load must get a distinct container.
        let _second = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("load second embedder");

        let log = captured.lock().expect("lock");
        assert_eq!(log.len(), 5, "query + indexing + rebuild + second pair");
        let first_id = log[0].1.expect("query session has shared weights");
        assert_eq!(log[0].0, Workload::Query);
        assert_eq!(log[1], (Workload::Indexing, Some(first_id)));
        assert_eq!(log[2], (Workload::Indexing, Some(first_id)));
        let second_id = log[3].1.expect("second embedder has shared weights");
        assert_ne!(first_id, second_id, "distinct loads do not collide");
        assert_eq!(log[4], (Workload::Indexing, Some(second_id)));
    }

    // SPEC-0012-R7: a non-CPU session that succeeds at creation but fails on
    // its first run (e.g. Dawn lazy DXC shader compilation during verify_parity)
    // must fall back cleanly to CPU and cache the refusal for the process.
    #[test]
    fn non_cpu_runtime_error_during_parity_falls_back_to_cpu_and_caches_refusal() {
        struct AlwaysFailRun;
        impl SessionRunner for AlwaysFailRun {
            fn run(
                &mut self,
                _inputs: &[crate::session::NamedTensor],
                _outputs: &[seeky_core::TensorSpec],
            ) -> Result<Vec<crate::session::NamedTensor>> {
                Err(InferError::Runtime {
                    provider: ProviderKind::WebGpu,
                    code: -1,
                })
            }

            fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
                Ok(())
            }
        }

        let dir = TestDir::new("webgpu-parity-runtime-fallback");
        let webgpu_creates = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let webgpu_creates_in = Arc::clone(&webgpu_creates);
        let (registry, _, sink) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(move |spec: &SessionSpec| {
                if spec.provider == ProviderKind::WebGpu {
                    webgpu_creates_in.fetch_add(1, Ordering::SeqCst);
                    return Ok(Box::new(AlwaysFailRun));
                }
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let manifest = parity_manifest(&dir, "model");
        let config = SessionConfig {
            provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
            ..SessionConfig::default()
        };
        let embedder = registry
            .load_text_embedder(&manifest, &config)
            .expect("falls back to CPU when WebGPU fails during parity");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        assert_eq!(
            webgpu_creates.load(Ordering::SeqCst),
            2,
            "Query + Indexing WebGPU sessions were created once before failing parity"
        );
        assert!(
            sink.events().iter().any(|event| matches!(
                event,
                InferEvent::ProviderFallback {
                    from: ProviderKind::WebGpu,
                    to: ProviderKind::Cpu,
                    reason: FallbackReason::LoadFailed,
                    ..
                }
            )),
            "must emit ProviderFallback(LoadFailed)"
        );

        // A second load in the same process must skip WebGPU completely because
        // the refusal was cached.
        let second = registry
            .load_text_embedder(&manifest, &config)
            .expect("second load serves CPU directly");
        assert_eq!(second.descriptor().provider, ProviderKind::Cpu);
        assert_eq!(
            webgpu_creates.load(Ordering::SeqCst),
            2,
            "refused WebGPU provider must not be re-entered on subsequent loads"
        );
    }

    // SPEC-0012-R7: split text embedder falls back to CPU when the WebGPU
    // workload fails on its first run during verify_parity.
    #[test]
    fn split_embedder_runtime_error_during_parity_falls_back_to_cpu() {
        struct FailRun;
        impl SessionRunner for FailRun {
            fn run(
                &mut self,
                _inputs: &[crate::session::NamedTensor],
                _outputs: &[seeky_core::TensorSpec],
            ) -> Result<Vec<crate::session::NamedTensor>> {
                Err(InferError::Runtime {
                    provider: ProviderKind::WebGpu,
                    code: -1,
                })
            }

            fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
                Ok(())
            }
        }

        let dir = TestDir::new("split-webgpu-parity-runtime-fallback");
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(|spec: &SessionSpec| {
                if spec.provider == ProviderKind::WebGpu {
                    return Ok(Box::new(FailRun));
                }
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let manifest = parity_manifest(&dir, "model");
        let config = SessionConfig {
            provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::Cpu),
            indexing_provider_policy: Some(seeky_core::ProviderPolicy::Explicit(
                ProviderKind::WebGpu,
            )),
            ..SessionConfig::default()
        };
        let embedder = registry
            .load_text_embedder(&manifest, &config)
            .expect("split embedder falls back to CPU on WebGPU runtime error");
        assert_eq!(embedder.query_provider(), ProviderKind::Cpu);
        assert_eq!(embedder.indexing_provider(), ProviderKind::Cpu);
    }

    #[test]
    fn create_pair_only_attaches_shared_weights_for_cpu() {
        type Captured = Arc<Mutex<Vec<(ProviderKind, bool)>>>;
        let dir = TestDir::new("shared-weights-cpu-only");
        let captured: Captured = Arc::new(Mutex::new(Vec::new()));
        let captured_in = Arc::clone(&captured);
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(move |spec: &SessionSpec| {
                captured_in
                    .lock()
                    .expect("lock")
                    .push((spec.provider, spec.shared_weights.is_some()));
                Ok(Box::new(FakeRunner::embedding(
                    spec.provider,
                    spec.workload,
                    8,
                )))
            }),
            512,
        );
        let manifest = parity_manifest(&dir, "model");
        let _webgpu = registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
                    ..SessionConfig::default()
                },
            )
            .expect("load webgpu embedder");
        let log = captured.lock().expect("lock");
        assert_eq!(log.len(), 2);
        assert!(
            log.iter()
                .all(|(provider, has_shared)| *provider == ProviderKind::WebGpu && !*has_shared),
            "WebGPU sessions must not attach CPU prepacked weights: {log:?}"
        );
    }

    // SPEC-0012-R7: vision embedder also falls back to CPU when a non-CPU
    // session fails on its first run inside verify_parity.
    #[test]
    fn vision_and_reranker_runtime_error_during_parity_fall_back_to_cpu() {
        struct FailRun;
        impl SessionRunner for FailRun {
            fn run(
                &mut self,
                _inputs: &[crate::session::NamedTensor],
                _outputs: &[seeky_core::TensorSpec],
            ) -> Result<Vec<crate::session::NamedTensor>> {
                Err(InferError::Runtime {
                    provider: ProviderKind::WebGpu,
                    code: -1,
                })
            }

            fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
                Ok(())
            }
        }

        let dir = TestDir::new("vision-webgpu-fallback");
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(|spec: &SessionSpec| {
                if spec.provider == ProviderKind::WebGpu {
                    return Ok(Box::new(FailRun));
                }
                if is_vision_file(&spec.file) {
                    Ok(Box::new(FakeRunner::vision(
                        spec.provider,
                        spec.workload,
                        8,
                    )))
                } else {
                    Ok(Box::new(FakeRunner::embedding(
                        spec.provider,
                        spec.workload,
                        8,
                    )))
                }
            }),
            512,
        );
        let config = SessionConfig {
            provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
            ..SessionConfig::default()
        };

        let model_dir = crate::test_support::write_multimodal_model_dir(&dir, "vision", true);
        let vision_manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("vision manifest");
        let vision = registry
            .load_vision_embedder(&vision_manifest, &config)
            .expect("vision falls back to CPU");
        assert_eq!(vision.descriptor().provider, ProviderKind::Cpu);
    }

    // SPEC-0012-R7: once any model hits a non-CPU runtime failure (such as Dawn
    // DXC shader compilation failure), the broken provider is refused
    // process-wide so other models never enter the broken GPU runtime either.
    #[test]
    fn runtime_refusal_on_one_model_prevents_other_models_from_entering_webgpu() {
        struct FailRun;
        impl SessionRunner for FailRun {
            fn run(
                &mut self,
                _inputs: &[crate::session::NamedTensor],
                _outputs: &[seeky_core::TensorSpec],
            ) -> Result<Vec<crate::session::NamedTensor>> {
                Err(InferError::Runtime {
                    provider: ProviderKind::WebGpu,
                    code: -1,
                })
            }

            fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
                Ok(())
            }
        }

        let dir = TestDir::new("webgpu-process-wide-runtime-refusal");
        let webgpu_creates = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let webgpu_creates_in = Arc::clone(&webgpu_creates);
        let (registry, _, _) = registry_in(
            &dir.path().join("cache"),
            FakeFactory::new(move |spec: &SessionSpec| {
                if spec.provider == ProviderKind::WebGpu {
                    webgpu_creates_in.fetch_add(1, Ordering::SeqCst);
                    return Ok(Box::new(FailRun));
                }
                if is_vision_file(&spec.file) {
                    Ok(Box::new(FakeRunner::vision(
                        spec.provider,
                        spec.workload,
                        8,
                    )))
                } else {
                    Ok(Box::new(FakeRunner::embedding(
                        spec.provider,
                        spec.workload,
                        8,
                    )))
                }
            }),
            512,
        );
        let config = SessionConfig {
            provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
            ..SessionConfig::default()
        };

        let text_manifest = parity_manifest(&dir, "text-model");
        let text = registry
            .load_text_embedder(&text_manifest, &config)
            .expect("text falls back to CPU");
        assert_eq!(text.descriptor().provider, ProviderKind::Cpu);
        let creates_after_text = webgpu_creates.load(Ordering::SeqCst);
        assert_eq!(creates_after_text, 2);

        // Loading a different model on the same registry must not touch WebGPU.
        let vision_dir =
            crate::test_support::write_multimodal_model_dir(&dir, "vision-model", true);
        let vision_manifest = registry
            .inspect_manifest(&vision_dir, false)
            .expect("vision manifest");
        let vision = registry
            .load_vision_embedder(&vision_manifest, &config)
            .expect("vision skips refused WebGPU and serves CPU");
        assert_eq!(vision.descriptor().provider, ProviderKind::Cpu);
        assert_eq!(
            webgpu_creates.load(Ordering::SeqCst),
            creates_after_text,
            "second model must never create a WebGPU session after process-wide runtime refusal"
        );
    }

    /// Encode a raw RGB buffer as PNG in memory (test-only fixture).
    fn png_bytes(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
        let image = image::RgbImage::from_raw(width, height, rgb.to_vec()).expect("rgb image");
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("encode png");
        bytes
    }
}
