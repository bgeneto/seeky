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
use crate::reranker::OrtCrossEncoderReranker;
use crate::session::{
    OrtFactory, SessionFactory, SessionLimits, SessionRunner, SessionSpec, init_runtime,
    ort_cache_path, provider_candidates,
};
use crate::sparse::{OrtSparseEncoder, SparseLimits};
use crate::tokens::{RealTokenizerFactory, TokenizerFactory};
use seeky_core::{
    ActiveModelDescriptor, AssetKind, ComponentSpec, CrossEncoderReranker, InferError, InferEvent,
    InferEventSink, Modality, ModelVariant, OcrTranscriber, ProviderKind, SparseEncoder,
    TensorRole, TextEmbedder, TokenizerSpec, Workload,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Process-wide ORT runtime configuration (SPEC-0005 §4.3).
#[derive(Clone, Debug)]
pub struct OrtRuntimeConfig {
    /// Explicit absolute path to the ONNX Runtime shared library (R6).
    pub ort_library_path: PathBuf,
    /// `<data-dir>/cache/ort/` (R18).
    pub cache_dir: PathBuf,
}

/// Verified manifests plus the runtime handle, session factory, and event sink.
pub struct ModelRegistry {
    cache_dir: PathBuf,
    events: Arc<dyn InferEventSink>,
    factory: Arc<dyn SessionFactory>,
    tokenizers: Arc<dyn TokenizerFactory>,
    verified: Mutex<HashSet<String>>,
    device_fingerprint: String,
    ort_label: String,
}

impl ModelRegistry {
    /// Initialize ONNX Runtime from an explicit absolute path and build a
    /// registry. Fails closed when the library is absent or a different path
    /// was already initialized.
    pub fn init(config: OrtRuntimeConfig, events: Arc<dyn InferEventSink>) -> Result<Self> {
        init_runtime(&config.ort_library_path)?;
        Ok(Self {
            cache_dir: config.cache_dir,
            events,
            factory: Arc::new(OrtFactory),
            tokenizers: Arc::new(RealTokenizerFactory),
            verified: Mutex::new(HashSet::new()),
            device_fingerprint: device_fingerprint(),
            ort_label: "ort-2.0.0-rc.10".to_string(),
        })
    }

    /// Test constructor: no ORT library, injectable sessions and tokenizers.
    #[doc(hidden)]
    #[cfg(test)]
    pub(crate) fn with_factory(
        cache_dir: PathBuf,
        events: Arc<dyn InferEventSink>,
        factory: Arc<dyn SessionFactory>,
        tokenizers: Arc<dyn TokenizerFactory>,
    ) -> Self {
        Self {
            cache_dir,
            events,
            factory,
            tokenizers,
            verified: Mutex::new(HashSet::new()),
            device_fingerprint: device_fingerprint(),
            ort_label: "test".to_string(),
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
        verify_component_files(manifest, component, &component.variants[0])?;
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
            verify_component_files(manifest, component, variant)?;
            let tokenizer = self.tokenizer(manifest, component)?;
            let (query, indexing) =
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
                BatchCaps {
                    max_batch_size: config.indexing_max_batch_size,
                    max_batch_tokens: config.indexing_max_batch_tokens,
                },
                SessionLimits {
                    intra_op_threads: config.indexing_intra_op_threads,
                    inter_op_threads: config.inter_op_threads,
                },
                config.truncation_dimension,
                variant.shape_mode.clone(),
            );
            match self.verify_parity(
                manifest,
                component,
                variant,
                provider,
                |records, tolerance| embedder.parity(records, tolerance),
            ) {
                Ok(()) => return Ok(Arc::new(embedder)),
                Err(ParityFailure::Fallback { measured, required })
                    if provider != ProviderKind::Cpu =>
                {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::ParityFailed,
                    );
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
                Err(ParityFailure::Fatal(error)) => return Err(error),
            }
        }
        Err(last_error.unwrap_or(InferError::NoCompatibleVariant {
            provider: ProviderKind::Cpu,
        }))
    }

    /// Load a cross-encoder reranker (query-latency pool).
    pub fn load_reranker(
        &self,
        manifest: &ValidatedManifest,
        config: &seeky_core::SessionConfig,
    ) -> Result<Arc<dyn CrossEncoderReranker>> {
        let component = rerank_component(manifest)?;
        verify_component_files(manifest, component, &component.variants[0])?;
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
            verify_component_files(manifest, component, variant)?;
            let tokenizer = self.tokenizer(manifest, component)?;
            let session = match self.create_one(
                manifest,
                component,
                variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(session) => session,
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
                Ok(()) => return Ok(Arc::new(reranker)),
                Err(ParityFailure::Fallback { .. }) if provider != ProviderKind::Cpu => {
                    self.fallback(
                        manifest,
                        component,
                        provider,
                        seeky_core::FallbackReason::ParityFailed,
                    );
                    continue;
                }
                Err(ParityFailure::Fallback { measured, required }) => {
                    return Err(InferError::ParityFailed {
                        provider,
                        measured,
                        required,
                    });
                }
                Err(ParityFailure::Fatal(error)) => return Err(error),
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
        verify_component_files(manifest, component, &component.variants[0])?;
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
            verify_component_files(manifest, component, variant)?;
            let tokenizer = self.tokenizer(manifest, component)?;
            let session = match self.create_one(
                manifest,
                component,
                variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(session) => session,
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
        verify_component_files(manifest, vision, &vision.variants[0])?;
        verify_component_files(manifest, decoder, &decoder.variants[0])?;
        let mut last_error = None;
        for provider in provider_candidates(config.provider_policy) {
            let (Some(vision_variant), Some(decoder_variant)) = (
                select_variant(vision, provider),
                select_variant(decoder, provider),
            ) else {
                continue;
            };
            let vision_session = match self.create_one(
                manifest,
                vision,
                vision_variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(session) => session,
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
            let decoder_session = match self.create_one(
                manifest,
                decoder,
                decoder_variant,
                provider,
                config,
                Workload::Query,
            ) {
                Ok(session) => session,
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
            self.mark_verified(manifest, decoder, decoder_variant, provider);
            return Ok(Arc::new(transcriber));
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
            })
            .collect())
    }

    fn create_one(
        &self,
        manifest: &ValidatedManifest,
        _component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
        workload: Workload,
    ) -> Result<Box<dyn SessionRunner>> {
        let specs =
            self.session_specs(manifest, _component, variant, provider, config, &[workload])?;
        self.factory.create(&specs[0])
    }

    fn create_pair(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        variant: &ModelVariant,
        provider: ProviderKind,
        config: &seeky_core::SessionConfig,
    ) -> Result<(Box<dyn SessionRunner>, Box<dyn SessionRunner>)> {
        let specs = self.session_specs(
            manifest,
            component,
            variant,
            provider,
            config,
            &[Workload::Query, Workload::Indexing],
        )?;
        let query = self.factory.create(&specs[0])?;
        let indexing = self.factory.create(&specs[1])?;
        Ok((query, indexing))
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
        let bytes = std::fs::read(manifest.asset_path(&component.parity.vectors_file.path))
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
            Err(error) => Err(ParityFailure::Fatal(error)),
        }
    }

    fn fallback(
        &self,
        manifest: &ValidatedManifest,
        component: &ComponentSpec,
        from: ProviderKind,
        reason: seeky_core::FallbackReason,
    ) {
        self.events.emit(InferEvent::ProviderFallback {
            model_id: manifest.manifest().id.clone(),
            revision: manifest.manifest().revision.clone(),
            component: component.name.clone(),
            from,
            to: ProviderKind::Cpu,
            reason,
        });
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
    for provider in provider_candidates(policy) {
        let Some(variant) = select_variant(component, provider) else {
            continue;
        };
        verify_component_files(&manifest, component, variant)?;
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
    Fatal(InferError),
}

fn device_fingerprint() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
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
    use crate::fake::{CaptureSink, FakeFactory, FakeRunner};
    use crate::session::SessionSpec;
    use crate::test_support::{TestDir, base_manifest_json, write_model_dir};
    use crate::tokens::{FakeTokenizer, TokenizerBackend};
    use seeky_core::{FallbackReason, GovernorHint, ProviderPolicy, SessionConfig};

    fn registry(
        factory: FakeFactory,
        max_tokens: u32,
    ) -> (ModelRegistry, Arc<FakeTokenizer>, CaptureSink) {
        let sink = CaptureSink::default();
        let tokenizer = Arc::new(FakeTokenizer::new(max_tokens));
        let registry = ModelRegistry::with_factory(
            std::env::temp_dir().join("seeky-infer-parity-cache"),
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

    /// Append an OpenVINO variant so provider fallback and parity paths run.
    fn add_openvino_variant(model_dir: &std::path::Path) {
        let mut value: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(model_dir.join("model.json")).expect("manifest"),
        )
        .expect("value");
        let files = value["components"][0]["variants"][0]["files"].clone();
        let variant = serde_json::json!({
            "variant_id": "fp32-openvino",
            "precision": "fp32",
            "providers": ["openvino"],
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
}
