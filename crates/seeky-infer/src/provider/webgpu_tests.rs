//! Hardware-free WebGPU surface tests (SPEC-0012 §6.1: R39, R41, R42, R44).
//!
//! This file is `#[cfg(test)]` only: it is declared as `#[cfg(test)] mod
//! webgpu_tests;` and carries no production code, so the source inspections
//! that scan `src/provider/` for environment, network, and telemetry access
//! stop at this marker exactly as they do for the `#[cfg(test)]` block of a
//! production module.
//!
//! Every hardware dependency is a double: a [`FakePlugin`] stands in for ONNX
//! Runtime's EP-plugin registration and for Dawn's adapter enumeration, a fake
//! `SessionRunner`/`SessionFactory` stands in for a session built on the GPU,
//! and a `HardwareProfile` fixture stands in for the machine. No ONNX Runtime
//! library, WebGPU plugin, or GPU is loaded, so the whole module runs in CI.

use super::tests::{DEVICE, ORT, hardware_profile, open_layer_with, webgpu_id};
use super::*;
use crate::fake::{CaptureSink, FakeFactory, FakeRunner};
use crate::session::{SessionFactory, SessionSpec};
use crate::test_support::{self, TestDir};
use crate::tokens::{FakeTokenizer, TokenizerBackend, TokenizerFactory};
use seeky_core::{
    CancelToken, CpuStandIn, EnergySample, FallbackReason, GovernorHint, GpuInfo, GpuVendor,
    InferEvent, MEASUREMENT_SCHEMA_VERSION, MeasurementTable, PowerState, ProviderKind,
    ProviderPolicy, ProviderRefusal, ProviderState, SelectionInputs, SessionConfig, TokenizerSpec,
    Workload, WorkloadMetric,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The dimension of the synthetic text-embedder fixture.
const DIMENSION: usize = 8;

/// A discrete GPU that ADR-0053 decision 4 offers the pack to.
fn discrete_gpu() -> GpuInfo {
    GpuInfo {
        vendor: GpuVendor::Intel,
        is_discrete: true,
        device_index: 0,
        device_name: None,
        driver_version: None,
    }
}

/// A synthetic plugin library file: its presence is what the layer checks, and
/// no test loads it.
fn write_plugin(dir: &TestDir) -> PathBuf {
    let path = dir.path().join("onnxruntime_providers_webgpu.dll");
    std::fs::write(&path, b"synthetic-webgpu-plugin").expect("write plugin");
    path
}

/// What the fake plugin does when the first WebGPU session asks for it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Registration {
    /// `RegisterExecutionProviderLibrary` fails (a corrupt plugin, a missing
    /// DXC or Agility file).
    Fails,
    /// Registration succeeds but the plugin exposes no GPU device: Dawn found
    /// no adapter this process may use.
    NoDevice,
}

/// Stands in for `Environment::register_ep_library` plus `Environment::devices`
/// (SPEC-0012 §5.15): the two steps a WebGPU session performs before it can
/// attach a device, with no ONNX Runtime and no GPU.
struct FakePlugin {
    registration: Registration,
}

impl FakePlugin {
    /// Register `library`, using the crate's typed provider error.
    fn register(&self, library: &Path) -> Result<(), ProviderError> {
        if !library.is_file() {
            return Err(ProviderError::Library);
        }
        match self.registration {
            Registration::Fails => Err(ProviderError::Library),
            Registration::NoDevice => Ok(()),
        }
    }

    /// GPU devices the plugin exposes after registration.
    fn gpu_devices(&self) -> usize {
        match self.registration {
            Registration::NoDevice => 0,
            Registration::Fails => 1,
        }
    }

    /// What a session builder sees: the attached device count, or the typed
    /// `ProviderUnavailable` the caller falls back from.
    fn attach(&self, library: &Path) -> Result<usize, crate::Error> {
        self.register(library)
            .map_err(|error| error.into_infer(ProviderKind::WebGpu))?;
        let devices = self.gpu_devices();
        if devices == 0 {
            return Err(seeky_core::InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            });
        }
        Ok(devices)
    }
}

/// Factory whose WebGPU sessions fail exactly as the runtime's do, and whose
/// CPU sessions serve the fake embedder.
fn webgpu_failing_factory() -> Arc<FakeFactory> {
    Arc::new(FakeFactory::new(|spec: &SessionSpec| match spec.provider {
        ProviderKind::WebGpu => Err(seeky_core::InferError::ProviderUnavailable {
            provider: ProviderKind::WebGpu,
        }),
        _ => Ok(Box::new(FakeRunner::embedding(
            ProviderKind::Cpu,
            spec.workload,
            DIMENSION,
        ))),
    }))
}

struct FakeTokenizerFactory {
    tokenizer: Arc<FakeTokenizer>,
}

impl TokenizerFactory for FakeTokenizerFactory {
    fn create(
        &self,
        _spec: &TokenizerSpec,
        _path: &Path,
    ) -> crate::Result<Arc<dyn TokenizerBackend>> {
        Ok(self.tokenizer.clone())
    }
}

fn registry_with(dir: &TestDir, factory: &Arc<FakeFactory>) -> (crate::ModelRegistry, CaptureSink) {
    let sink = CaptureSink::default();
    let tokenizer = Arc::new(FakeTokenizer::new(512));
    let registry = crate::ModelRegistry::with_factory(
        dir.path().join("cache"),
        Arc::new(sink.clone()),
        Arc::clone(factory) as Arc<dyn SessionFactory>,
        Arc::new(FakeTokenizerFactory { tokenizer }),
    );
    (registry, sink)
}

/// Rewrite the fixture's single text variant so the same graph lists `webgpu`
/// beside `cpu` (ADR-0053 decision 1: the pack runs the same model).
fn add_webgpu_provider(model_dir: &Path) {
    let path = model_dir.join("model.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("manifest")).expect("json");
    value["components"][0]["variants"][0]["providers"] = serde_json::json!(["cpu", "webgpu"]);
    std::fs::write(&path, serde_json::to_string_pretty(&value).expect("json"))
        .expect("write manifest");
}

/// A model directory whose text variant also serves WebGPU.
fn webgpu_model(dir: &TestDir, name: &str) -> PathBuf {
    let model_dir = test_support::write_fake_parity_model(dir, name);
    add_webgpu_provider(&model_dir);
    model_dir
}

fn session_config(policy: ProviderPolicy) -> SessionConfig {
    SessionConfig {
        provider_policy: policy,
        ..SessionConfig::default()
    }
}

/// `LoadFailed` fallbacks reported for `from`.
fn load_failures(sink: &CaptureSink, from: ProviderKind) -> usize {
    sink.events()
        .iter()
        .filter(|event| {
            matches!(
                event,
                InferEvent::ProviderFallback {
                    from: seen,
                    to: ProviderKind::Cpu,
                    reason: FallbackReason::LoadFailed,
                    ..
                } if *seen == from
            )
        })
        .count()
}

/// The `passed` field of every parity verdict reported for `provider`.
fn parity_verdicts(sink: &CaptureSink, provider: ProviderKind) -> Vec<bool> {
    sink.events()
        .iter()
        .filter_map(|event| match event {
            InferEvent::ParityVerified {
                provider: seen,
                passed,
                ..
            } if *seen == provider => Some(*passed),
            _ => None,
        })
        .collect()
}

fn selection_inputs<'a>(
    providers: &'a [ProviderAvailability],
    measurements: &'a MeasurementTable,
    workload: Workload,
    policy: ProviderPolicy,
) -> SelectionInputs<'a> {
    SelectionInputs {
        model_revision: "2026.11.r1",
        variant_id: "fp32-cpu",
        workload,
        providers,
        measurements,
        power: PowerState::Ac,
        governor: GovernorHint::default(),
        policy,
        use_gpu_for_background_indexing: true,
        min_improvement: 0.10,
    }
}

/// A table with a CPU and a WebGPU record for `workload`; `cpu_score` and
/// `webgpu_score` are µs for a query and passages/s for indexing.
fn measurement_table(workload: Workload, cpu_score: f64, webgpu_score: f64) -> MeasurementTable {
    let metric = |score: f64| match workload {
        Workload::Query => WorkloadMetric::QueryLatency {
            p50_us: score as u64,
            p95_us: score as u64,
        },
        Workload::Indexing => WorkloadMetric::IndexingThroughput {
            items_per_second: score,
        },
    };
    let record = |provider: ProviderId| seeky_core::WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        provider,
        workload,
        model_revision: "2026.11.r1".to_string(),
        variant_id: "fp32-cpu".to_string(),
        ort_version: ORT.to_string(),
        device_fingerprint: DEVICE.to_string(),
        driver_version: None,
        metric: metric(if provider.kind == ProviderKind::Cpu {
            cpu_score
        } else {
            webgpu_score
        }),
        peak_rss_bytes: None,
        energy: EnergySample::unavailable(),
        spread: None,
        samples: 0,
        capped: false,
        measured_at_unix_s: 1_800_000_000,
    };
    MeasurementTable {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        records: vec![record(ProviderId::cpu()), record(webgpu_id())],
        ..MeasurementTable::empty()
    }
}

// SPEC-0012-R39 — with no pack installed, every CPU-only session is unchanged:
// the provider is refused as unprovisioned, it counts no library bytes, both
// workloads stay on CPU, and nothing reports a WebGPU session.
#[test]
fn webgpu_pack_absent_leaves_cpu_sessions_unchanged() {
    let dir = TestDir::new("webgpu-pack-absent");
    let (layer, events) = open_layer_with(&dir, ProviderConfig::new(ORT, DEVICE));
    assert!(layer.webgpu_library().is_none(), "no pack is configured");

    let profile = hardware_profile(PowerState::Ac, vec![discrete_gpu()]);
    let loader = WebGpuLoader { library: None };
    let loaders: Vec<Arc<dyn EpLoader>> = vec![Arc::new(WebGpuLoader { library: None })];
    let availability = layer.availability(&profile, &loaders);
    let entry = availability
        .iter()
        .find(|entry| entry.id == webgpu_id())
        .expect("the WebGPU provider is reported");
    assert_eq!(
        entry.state,
        ProviderState::Refused(ProviderRefusal::NotProvisioned)
    );
    assert_eq!(entry.library_bytes, 0, "no library bytes are counted");
    assert_eq!(
        availability.last().map(|entry| entry.id),
        Some(ProviderId::cpu()),
        "CPU is always the last, always-usable provider"
    );
    assert!(matches!(
        layer.resolve_library(webgpu_id()),
        Err(ProviderError::Library)
    ));
    assert_eq!(
        loader.probe(&profile),
        ProviderState::Refused(ProviderRefusal::NotProvisioned)
    );
    assert!(
        matches!(
            layer.prepare(&loader, &profile),
            Err(ProviderError::Library)
        ),
        "an unprovisioned pack cannot be prepared for load"
    );

    // Even a stale measurement cannot move a workload off CPU: `Explicit(WebGpu)`
    // is refused and the answer is CPU.
    let measurements = measurement_table(Workload::Indexing, 100.0, 900.0);
    for workload in [Workload::Query, Workload::Indexing] {
        let inputs = selection_inputs(
            &availability,
            &measurements,
            workload,
            ProviderPolicy::Explicit(ProviderKind::WebGpu),
        );
        let selection = layer
            .select(&inputs, true)
            .expect("a selection is always produced");
        assert_eq!(selection.chosen, ProviderId::cpu());
        assert!(
            selection.refused.iter().any(
                |(id, reason)| *id == webgpu_id() && *reason == ProviderRefusal::NotProvisioned
            ),
            "the refusal names the WebGPU provider and its reason"
        );
    }

    assert!(
        events.snapshot().events.is_empty(),
        "no session was created and no provider was reported"
    );
}

// SPEC-0012-R41, §5.9 — the plugin is present but fails to register: the
// provider layer produces the typed refusal and the component is served on CPU
// with one `LoadFailed` fallback, never a panic or a search error.
#[test]
fn webgpu_registration_failure_falls_back_to_cpu() {
    let dir = TestDir::new("webgpu-registration-fails");
    let plugin = write_plugin(&dir);
    let mut config = ProviderConfig::new(ORT, DEVICE);
    config.webgpu_library = Some(plugin.clone());
    let (layer, _) = open_layer_with(&dir, config);
    let profile = hardware_profile(PowerState::Ac, vec![discrete_gpu()]);

    // The pack is installed, so the layer reports it as provisioned...
    assert_eq!(
        layer
            .resolve_library(webgpu_id())
            .expect("configured plugin"),
        plugin
    );
    let loader = WebGpuLoader {
        library: Some(plugin.clone()),
    };
    assert_eq!(
        layer.prepare(&loader, &profile).expect("provisioned"),
        ProviderState::Provisioned
    );

    // ...and the registration itself fails: the typed refusal the caller falls
    // back from (no new `InferError` variant, SPEC-0012 §5.9).
    let fake = FakePlugin {
        registration: Registration::Fails,
    };
    assert!(matches!(
        fake.register(&plugin),
        Err(ProviderError::Library)
    ));
    let typed = fake
        .register(&plugin)
        .expect_err("registration fails")
        .into_infer(ProviderKind::WebGpu);
    assert!(matches!(
        typed,
        seeky_core::InferError::ProviderUnavailable {
            provider: ProviderKind::WebGpu
        }
    ));

    // Session creation turns that into a CPU component and one fallback event.
    let model_dir = webgpu_model(&dir, "model");
    let (registry, sink) = registry_with(&dir, &webgpu_failing_factory());
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("manifest");
    let embedder = registry
        .load_text_embedder(
            &manifest,
            &session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        )
        .expect("the component is served on CPU");
    assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
    assert_eq!(load_failures(&sink, ProviderKind::WebGpu), 1);
    assert_eq!(
        embedder
            .embed_query("hello world")
            .expect("search still works")
            .values
            .len(),
        DIMENSION
    );
}

// SPEC-0012-R41, §5.9 — the plugin registers but exposes no GPU device: the
// same typed refusal, the same CPU fallback, still no panic or search error.
#[test]
fn webgpu_no_device_falls_back_to_cpu() {
    let dir = TestDir::new("webgpu-no-device");
    let plugin = write_plugin(&dir);
    let fake = FakePlugin {
        registration: Registration::NoDevice,
    };
    assert!(fake.register(&plugin).is_ok(), "the plugin registers");
    assert_eq!(fake.gpu_devices(), 0, "but exposes no GPU device");
    assert!(matches!(
        fake.attach(&plugin),
        Err(seeky_core::InferError::ProviderUnavailable {
            provider: ProviderKind::WebGpu
        })
    ));

    let model_dir = webgpu_model(&dir, "model");
    let (registry, sink) = registry_with(&dir, &webgpu_failing_factory());
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("manifest");
    let embedder = registry
        .load_text_embedder(
            &manifest,
            &session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        )
        .expect("the component is served on CPU");
    assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
    assert_eq!(load_failures(&sink, ProviderKind::WebGpu), 1);
    assert_eq!(
        embedder
            .embed_passages(&["hello passage"], &CancelToken::new())
            .expect("indexing still works")
            .len(),
        1
    );
}

// SPEC-0012-R42, R6 — WebGPU parity reuses SPEC-0005-R17 unchanged: the same
// `(model_id, revision, variant_id, provider, ort_version, device_fingerprint)`
// tuple is verified once per process, a different tuple is verified again, and
// the tolerance is the manifest's `parity.load_check_tolerance`.
#[test]
fn webgpu_parity_reuses_spec0005_tuple_and_tolerance() {
    let dir = TestDir::new("webgpu-parity-tuple");
    let model_dir = webgpu_model(&dir, "model");
    let (registry, sink) = registry_with(&dir, &webgpu_factory(1.0));
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("manifest");

    // First load on WebGPU: parity runs and passes.
    registry
        .load_text_embedder(
            &manifest,
            &session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        )
        .expect("parity passes");
    assert_eq!(
        parity_verdicts(&sink, ProviderKind::WebGpu),
        vec![true],
        "one verdict for the tuple"
    );

    // The same tuple on a second load reuses the verdict: no second check.
    registry
        .load_text_embedder(
            &manifest,
            &session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        )
        .expect("parity is reused");
    assert_eq!(
        parity_verdicts(&sink, ProviderKind::WebGpu),
        vec![true],
        "the tuple is verified once per process"
    );

    // A different provider is a different tuple, and is verified on its own.
    registry
        .load_text_embedder(
            &manifest,
            &session_config(ProviderPolicy::Explicit(ProviderKind::Cpu)),
        )
        .expect("CPU parity runs");
    assert_eq!(parity_verdicts(&sink, ProviderKind::Cpu), vec![true]);

    // A different revision is a different tuple too.
    let revised_dir = webgpu_model(&dir, "revised");
    set_manifest_field(&revised_dir, &["revision"], serde_json::json!("2026.12.r2"));
    let revised = registry
        .inspect_manifest(&revised_dir, false)
        .expect("revised manifest");
    registry
        .load_text_embedder(
            &revised,
            &session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        )
        .expect("the revised tuple is verified");
    assert_eq!(
        parity_verdicts(&sink, ProviderKind::WebGpu),
        vec![true, true],
        "a new revision is a new tuple"
    );

    // The tolerance is the manifest's committed value, not a WebGPU constant:
    // an output at cosine 0.995 passes at 0.99 and a failure disables WebGPU
    // for that component only, leaving search on CPU.
    let near = TestDir::new("webgpu-parity-tolerance");
    let strict_dir = webgpu_model(&near, "strict");
    set_manifest_field(
        &strict_dir,
        &["components", "0", "parity", "load_check_tolerance"],
        serde_json::json!(0.999),
    );
    let (near_registry, near_sink) = registry_with(&near, &webgpu_factory(0.995));
    let strict = near_registry
        .inspect_manifest(&strict_dir, false)
        .expect("strict manifest");
    let embedder = near_registry
        .load_text_embedder(
            &strict,
            &session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        )
        .expect("served on CPU after the parity failure");
    assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
    assert_eq!(
        parity_verdicts(&near_sink, ProviderKind::WebGpu),
        vec![false],
        "the same output fails the tighter manifest tolerance"
    );
    assert!(
        near_sink.events().iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                from: ProviderKind::WebGpu,
                reason: FallbackReason::ParityFailed,
                ..
            }
        )),
        "a parity miss is a fallback, not a failed search"
    );
}

/// Set one field of the fixture's `model.json` by its JSON path (a numeric
/// segment is an array index).
fn set_manifest_field(model_dir: &Path, path: &[&str], value: serde_json::Value) {
    let file = model_dir.join("model.json");
    let mut document: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("manifest")).expect("json");
    let mut cursor = &mut document;
    for (index, segment) in path.iter().enumerate() {
        let last = index + 1 == path.len();
        cursor = match segment.parse::<usize>() {
            Ok(position) => &mut cursor[position],
            Err(_) if last => {
                cursor[*segment] = value;
                break;
            }
            Err(_) => &mut cursor[*segment],
        };
    }
    std::fs::write(
        &file,
        serde_json::to_string_pretty(&document).expect("json"),
    )
    .expect("write manifest");
}

/// Factory whose WebGPU runner returns unit vectors at `cosine` from each
/// reference record, and whose CPU runner reproduces the reference exactly.
fn webgpu_factory(cosine: f64) -> Arc<FakeFactory> {
    let query = test_support::fake_embedding("hello world", DIMENSION);
    let passage = test_support::fake_embedding("hello passage", DIMENSION);
    let measured = |expected: &[f32]| {
        if cosine >= 1.0 {
            expected.to_vec()
        } else {
            blend(expected, cosine)
        }
    };
    let script = vec![measured(&query), measured(&passage)];
    Arc::new(FakeFactory::new(move |spec: &SessionSpec| {
        match spec.provider {
            ProviderKind::WebGpu => Ok(Box::new(FakeRunner::scripted(
                ProviderKind::WebGpu,
                spec.workload,
                script.clone(),
                vec![1, DIMENSION],
            ))),
            _ => Ok(Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                spec.workload,
                DIMENSION,
            ))),
        }
    }))
}

/// A unit vector at exactly `cosine` from the unit vector `expected`.
///
/// `cosine * expected + sine * orthogonal` keeps the angle, so the parity check
/// sees the requested similarity instead of a perturbed approximation.
fn blend(expected: &[f32], cosine: f64) -> Vec<f32> {
    let n = expected.len();
    // Orthogonalize the first basis vector against `expected`.
    let dot = f64::from(expected[0]) * f64::from(expected[0]);
    let mut orthogonal: Vec<f64> = Vec::with_capacity(n);
    orthogonal.push(1.0 - dot);
    for value in &expected[1..] {
        orthogonal.push(-f64::from(expected[0]) * f64::from(*value));
    }
    let norm = orthogonal
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    let sine = (1.0 - cosine * cosine).sqrt();
    (0..n)
        .map(|index| (cosine * f64::from(expected[index]) + sine * orthogonal[index] / norm) as f32)
        .collect()
}

// SPEC-0012-R44 — the EP options are the platform Dawn backend and a
// high-performance preference only; they change no model, precision, or parity
// tolerance, so the same variant and precision load on both providers.
#[test]
fn webgpu_ep_options_do_not_change_precision_or_parity() {
    let Some(options) = crate::webgpu::options(0) else {
        return;
    };
    let allowed = [
        "WebGpuExecutionProvider.dawnBackendType".to_string(),
        "WebGpuExecutionProvider.powerPreference".to_string(),
        "WebGpuExecutionProvider.adapterIndex".to_string(),
    ];
    for (key, value) in &options {
        assert!(
            allowed.contains(key),
            "`{key}` is not one of the 1.0 EP options"
        );
        let lowered = format!("{key}={value}").to_ascii_lowercase();
        for banned in [
            "precision",
            "fp16",
            "fp32",
            "autotune",
            "exhaustive",
            "validation",
            "graph",
            "tolerance",
        ] {
            assert!(
                !lowered.contains(banned),
                "`{key}` must not set `{banned}`: an option may not change the model, precision, or parity"
            );
        }
    }

    // The same component loads with the same variant and precision on both
    // providers: the options do not redirect the model selection.
    let dir = TestDir::new("webgpu-ep-options");
    let model_dir = webgpu_model(&dir, "model");
    let factory = Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        Ok(Box::new(FakeRunner::embedding(
            spec.provider,
            spec.workload,
            DIMENSION,
        )))
    }));
    let (registry, _) = registry_with(&dir, &factory);
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("manifest");
    for policy in [
        ProviderPolicy::Explicit(ProviderKind::Cpu),
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
    ] {
        registry
            .load_text_embedder(&manifest, &session_config(policy))
            .expect("the same graph loads on both providers");
    }
    let specs = factory.specs();
    let cpu = specs
        .iter()
        .find(|spec| spec.provider == ProviderKind::Cpu)
        .expect("a CPU session");
    let webgpu = specs
        .iter()
        .find(|spec| spec.provider == ProviderKind::WebGpu)
        .expect("a WebGPU session");
    assert_eq!(cpu.variant_id, webgpu.variant_id);
    assert_eq!(cpu.precision, webgpu.precision);
    assert_eq!(cpu.file, webgpu.file);
    assert_eq!(cpu.shape_mode, webgpu.shape_mode);
    assert_eq!(cpu.graph_optimization, webgpu.graph_optimization);
    assert_eq!(cpu.model_id, webgpu.model_id);
}

// SPEC-0012-R42, R6 — a component that fails parity disables WebGPU for that
// component only: the text embedder keeps serving on WebGPU while the vision
// component falls back to CPU on its own tuple, and the model, variant, space,
// and tolerance are unchanged.
#[test]
fn webgpu_parity_failure_disables_only_failing_component() {
    let dir = TestDir::new("webgpu-parity-per-component");
    let model_dir = test_support::write_multimodal_model_dir(&dir, "model", true);
    // The same pack libraries serve both graphs (ADR-0053 decision 1). The
    // vision variant gets its own id, as a deployed manifest names one variant
    // per component: SPEC-0005-R17's tuple carries the variant, not the
    // component, so two components that share a variant id would share one
    // verdict.
    for component in ["0", "1"] {
        set_manifest_field(
            &model_dir,
            &["components", component, "variants", "0", "providers"],
            serde_json::json!(["cpu", "webgpu"]),
        );
    }
    set_manifest_field(
        &model_dir,
        &["components", "1", "variants", "0", "variant_id"],
        serde_json::json!("fp32-vision"),
    );
    let reference = test_support::fake_image_embedding(DIMENSION);
    let factory = Arc::new(FakeFactory::new(move |spec: &SessionSpec| {
        let vision = spec
            .file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("vision"));
        match (spec.provider, vision) {
            // The vision graph reproduces the reference on CPU and returns its
            // negation on WebGPU, so only that component misses parity.
            (ProviderKind::Cpu, true) => Ok(Box::new(FakeRunner::vision(
                ProviderKind::Cpu,
                spec.workload,
                DIMENSION,
            ))),
            (ProviderKind::WebGpu, true) => Ok(Box::new(FakeRunner::scripted(
                ProviderKind::WebGpu,
                spec.workload,
                vec![reference.iter().map(|value| -value).collect()],
                vec![1, DIMENSION],
            ))),
            (provider, _) => Ok(Box::new(FakeRunner::embedding(
                provider,
                spec.workload,
                DIMENSION,
            ))),
        }
    }));
    let (registry, sink) = registry_with(&dir, &factory);
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("manifest");
    let policy = || session_config(ProviderPolicy::Explicit(ProviderKind::WebGpu));

    // The text component passes parity and serves on the pack.
    let text = registry
        .load_text_embedder(&manifest, &policy())
        .expect("the text component loads");
    assert_eq!(text.descriptor().provider, ProviderKind::WebGpu);
    let space = text.descriptor().space_id.clone();
    let variant = text.descriptor().variant_id.clone();

    // The vision component misses parity and is served on CPU.
    let vision = registry
        .load_vision_embedder(&manifest, &policy())
        .expect("the vision component still loads");
    assert_eq!(
        vision.descriptor().provider,
        ProviderKind::Cpu,
        "only the failing component moves to CPU"
    );
    assert!(
        sink.events().iter().any(|event| matches!(
            event,
            InferEvent::ProviderFallback {
                component,
                from: ProviderKind::WebGpu,
                reason: FallbackReason::ParityFailed,
                ..
            } if component != "text"
        )),
        "the miss is reported for the vision component"
    );

    // The refusal is per tuple: the text component still serves on the pack.
    let again = registry
        .load_text_embedder(&manifest, &policy())
        .expect("text still loads");
    assert_eq!(
        again.descriptor().provider,
        ProviderKind::WebGpu,
        "a sibling's parity miss does not disable the text component"
    );
    assert_eq!(again.descriptor().space_id, space, "the space is unchanged");
    assert_eq!(
        again.descriptor().variant_id,
        variant,
        "the variant and its tolerance are unchanged"
    );
}

// SPEC-0012-R39, R2 — the WebGPU path reads and mutates no process
// environment: the plugin is named by an absolute path inside the asset cache,
// and no `PATH`, `ORT_DYLIB_PATH`, `LD_LIBRARY_PATH`, or `DYLD_LIBRARY_PATH`
// entry is read or written.
#[test]
fn webgpu_init_never_mutates_process_environment() {
    fn snapshot() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        let mut entries: Vec<(std::ffi::OsString, std::ffi::OsString)> =
            std::env::vars_os().collect();
        entries.sort();
        entries
    }

    let dir = TestDir::new("webgpu-env");
    let plugin = write_plugin(&dir);
    let mut config = ProviderConfig::new(ORT, DEVICE);
    config.webgpu_library = Some(plugin.clone());
    let (layer, _) = open_layer_with(&dir, config);
    let profile = hardware_profile(PowerState::Ac, vec![discrete_gpu()]);
    let before = snapshot();

    // Every provider-layer entry point a WebGPU session reaches.
    let library = layer
        .resolve_library(webgpu_id())
        .expect("configured plugin");
    assert_eq!(library, plugin);
    let loader = WebGpuLoader {
        library: Some(library),
    };
    assert_eq!(loader.id(), webgpu_id());
    assert_eq!(loader.licence(), EpLicence::Allowed);
    assert_eq!(loader.probe(&profile), ProviderState::Provisioned);
    let loaders: Vec<Arc<dyn EpLoader>> = vec![Arc::new(loader)];
    let availability = layer.availability(&profile, &loaders);
    assert_eq!(availability.len(), 2);
    assert!(crate::webgpu::options(0).is_some());
    crate::webgpu::refusal(profile.os, profile.arch, true);
    let measurements = measurement_table(Workload::Query, 2_000.0, 1_000.0);
    let inputs = selection_inputs(
        &availability,
        &measurements,
        Workload::Query,
        ProviderPolicy::Auto,
    );
    let _ = layer.select(&inputs, true);

    assert_eq!(
        before,
        snapshot(),
        "the WebGPU provider path left the process environment untouched"
    );
}

// SPEC-0012-R40, R41 — the default probe has no GPU query, so its GPU field is
// `Unknown`. An unknown field must not refuse WebGPU as "no GPU" (that hid an
// RTX 3090 behind "No compatible GPU"); the EP's own adapter enumeration
// decides at session creation. A field that answered with no GPU still
// refuses.
#[test]
fn webgpu_unknown_gpu_field_is_not_a_missing_gpu() {
    let dir = TestDir::new("webgpu-unknown-gpu");
    let plugin = write_plugin(&dir);
    let loader = WebGpuLoader {
        library: Some(plugin),
    };

    let mut unknown = hardware_profile(PowerState::Ac, Vec::new());
    unknown.probed = seeky_core::ProbeCompleteness::Partial {
        missing: vec![seeky_core::ProbeField::Gpu],
    };
    assert_eq!(
        loader.probe(&unknown),
        ProviderState::Provisioned,
        "an unknown GPU field defers to the EP"
    );

    let none = hardware_profile(PowerState::Ac, Vec::new());
    assert_eq!(
        loader.probe(&none),
        ProviderState::Refused(ProviderRefusal::NotPresent),
        "a GPU field that answered with no GPU refuses"
    );
}

// SPEC-0012-R39 — a pack installed while the app runs is usable without a
// restart: attaching its plugin path makes the layer resolve and offer it,
// and a plugin configured at start is never replaced.
#[test]
fn webgpu_pack_installed_after_start_is_usable_without_restart() {
    let dir = TestDir::new("webgpu-attach-late");
    let (layer, _) = open_layer_with(&dir, ProviderConfig::new(ORT, DEVICE));
    assert!(layer.webgpu_library().is_none());

    let plugin = write_plugin(&dir);
    layer.attach_webgpu_library(&plugin);
    assert_eq!(layer.webgpu_library(), Some(plugin.as_path()));
    assert_eq!(
        layer.resolve_library(webgpu_id()).expect("attached plugin"),
        plugin
    );
    let profile = hardware_profile(PowerState::Ac, vec![discrete_gpu()]);
    let loader = WebGpuLoader {
        library: layer.webgpu_library().map(Path::to_path_buf),
    };
    assert_eq!(loader.probe(&profile), ProviderState::Provisioned);
    assert!(
        layer.offer_gpu_tier().is_none(),
        "an installed pack is never offered again"
    );

    let mut config = ProviderConfig::new(ORT, DEVICE);
    config.webgpu_library = Some(plugin.clone());
    let other = TestDir::new("webgpu-attach-configured");
    let (configured, _) = open_layer_with(&other, config);
    configured.attach_webgpu_library(Path::new("elsewhere.dll"));
    assert_eq!(configured.webgpu_library(), Some(plugin.as_path()));
}

const GIB: u64 = 1 << 30;

/// A registry whose only card has 8 GiB, of which other programs use `used`.
fn registry_on_card(
    dir: &TestDir,
    factory: &Arc<FakeFactory>,
    used: &Arc<AtomicU64>,
) -> (crate::ModelRegistry, CaptureSink) {
    let (mut registry, sink) = registry_with(dir, factory);
    let used = Arc::clone(used);
    registry.set_card_reader(Arc::new(move || {
        Some(crate::provider::device_memory::CardMemory {
            vendor: GpuVendor::Nvidia,
            dedicated: 8 * GIB,
            used: used.load(Ordering::SeqCst),
            own: 0,
        })
    }));
    (registry, sink)
}

/// Both sessions on the card, and only the indexing session on it (R69).
fn configs_on_card() -> [SessionConfig; 2] {
    let webgpu = ProviderPolicy::Explicit(ProviderKind::WebGpu);
    [
        session_config(webgpu),
        SessionConfig {
            indexing_provider_policy: Some(webgpu),
            ..session_config(ProviderPolicy::Explicit(ProviderKind::Cpu))
        },
    ]
}

fn card_sessions(factory: &FakeFactory) -> usize {
    factory
        .specs()
        .iter()
        .filter(|spec| spec.provider == ProviderKind::WebGpu)
        .count()
}

fn low_memory_events(sink: &CaptureSink) -> usize {
    sink.events()
        .iter()
        .filter(|event| {
            matches!(
                event,
                InferEvent::ProviderFallback {
                    from: ProviderKind::WebGpu,
                    reason: FallbackReason::DeviceMemoryLow,
                    ..
                }
            )
        })
        .count()
}

fn embedding_on_any() -> Arc<FakeFactory> {
    Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        Ok(Box::new(FakeRunner::embedding(
            spec.provider,
            spec.workload,
            8,
        )))
    }))
}

// SPEC-0012-R68: a session on a full card would run from system memory.
#[test]
fn a_full_card_is_not_loaded() {
    for (index, config) in configs_on_card().iter().enumerate() {
        let dir = TestDir::new(&format!("full-card-{index}"));
        let model_dir = webgpu_model(&dir, "model");
        let factory = embedding_on_any();
        let used = Arc::new(AtomicU64::new(7 * GIB));
        let (registry, sink) = registry_on_card(&dir, &factory, &used);
        let manifest = registry.inspect_manifest(&model_dir, false).expect("ok");
        let embedder = registry
            .load_text_embedder(&manifest, config)
            .expect("the CPU serves");
        assert_eq!(embedder.descriptor().provider, ProviderKind::Cpu);
        assert_eq!(embedder.indexing_provider(), ProviderKind::Cpu);
        embedder
            .embed_passages(&["one"], &CancelToken::new())
            .expect("served");
        assert_eq!(card_sessions(&factory), 0);
        assert_eq!(low_memory_events(&sink), 1);
        assert!(registry.cpu_stand_in().text_lacks_memory());
    }
}

// SPEC-0012-R68: too little memory is a matter of the moment, not a failure.
#[test]
fn the_next_load_checks_the_memory_again() {
    for (index, config) in configs_on_card().iter().enumerate() {
        let dir = TestDir::new(&format!("card-again-{index}"));
        let model_dir = webgpu_model(&dir, "model");
        let factory = embedding_on_any();
        let used = Arc::new(AtomicU64::new(7 * GIB));
        let (registry, _) = registry_on_card(&dir, &factory, &used);
        let manifest = registry.inspect_manifest(&model_dir, false).expect("ok");
        let load = || registry.load_text_embedder(&manifest, config).expect("ok");
        assert_eq!(load().indexing_provider(), ProviderKind::Cpu);
        used.store(GIB, Ordering::SeqCst);
        assert_eq!(load().indexing_provider(), ProviderKind::WebGpu);
        assert!(!registry.cpu_stand_in().text_lacks_memory());
    }
}

// SPEC-0012-R68, ADR-0064
#[test]
fn a_rebuild_on_a_full_card_uses_the_cpu() {
    for (index, config) in configs_on_card().iter().enumerate() {
        let dir = TestDir::new(&format!("card-rebuild-{index}"));
        let model_dir = webgpu_model(&dir, "model");
        let factory = embedding_on_any();
        let used = Arc::new(AtomicU64::new(GIB));
        let (registry, sink) = registry_on_card(&dir, &factory, &used);
        let manifest = registry.inspect_manifest(&model_dir, false).expect("ok");
        let embedder = registry.load_text_embedder(&manifest, config).expect("ok");
        let query_provider = embedder.descriptor().provider;
        for (now_used, provider) in [
            (7 * GIB, ProviderKind::Cpu),
            (GIB, ProviderKind::WebGpu),
            (7 * GIB, ProviderKind::Cpu),
        ] {
            used.store(now_used, Ordering::SeqCst);
            embedder.release_indexing_session();
            embedder
                .embed_passages(&["one"], &CancelToken::new())
                .expect("served");
            assert_eq!(embedder.indexing_provider(), provider);
            assert_eq!(
                registry.cpu_stand_in().text_lacks_memory(),
                provider == ProviderKind::Cpu
            );
        }
        assert_eq!(embedder.query_provider(), query_provider, "not touched");
        assert_eq!(low_memory_events(&sink), 1, "reported once");
    }
}

// SPEC-0012-R70: R7 reports a fallback once per process, but the state goes on.
#[test]
fn a_second_low_memory_load_is_still_known() {
    let dir = TestDir::new("card-stand-in");
    let model_dir = webgpu_model(&dir, "model");
    let factory = embedding_on_any();
    let used = Arc::new(AtomicU64::new(GIB));
    let (registry, sink) = registry_on_card(&dir, &factory, &used);
    let manifest = registry.inspect_manifest(&model_dir, false).expect("ok");
    let [config, _] = configs_on_card();
    let stand_in = registry.cpu_stand_in();
    let low = Some(CpuStandIn::LowMemory);
    for (now_used, reason) in [(7 * GIB, low), (GIB, None), (7 * GIB, low)] {
        used.store(now_used, Ordering::SeqCst);
        registry.load_text_embedder(&manifest, &config).expect("ok");
        assert_eq!(stand_in.reason(), reason);
    }
    assert_eq!(low_memory_events(&sink), 1, "reported once");
    // A model that asks for no accelerator misses none.
    let cpu = session_config(ProviderPolicy::Explicit(ProviderKind::Cpu));
    registry.load_text_embedder(&manifest, &cpu).expect("ok");
    assert_eq!(stand_in.reason(), None);
}

// SPEC-0012-R70: a restart would not bring back a card that never worked.
#[test]
fn a_failed_load_is_no_stand_in() {
    let dir = TestDir::new("failed-load-stand-in");
    let model_dir = webgpu_model(&dir, "model");
    let factory = Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        if spec.provider == ProviderKind::WebGpu {
            return Err(seeky_core::InferError::ProviderUnavailable {
                provider: spec.provider,
            });
        }
        Ok(Box::new(FakeRunner::embedding(
            spec.provider,
            spec.workload,
            8,
        )))
    }));
    let used = Arc::new(AtomicU64::new(GIB));
    let (registry, _) = registry_on_card(&dir, &factory, &used);
    let manifest = registry.inspect_manifest(&model_dir, false).expect("ok");
    for config in configs_on_card() {
        let embedder = registry.load_text_embedder(&manifest, &config).expect("ok");
        assert_eq!(embedder.indexing_provider(), ProviderKind::Cpu);
        assert_eq!(registry.cpu_stand_in().reason(), None);
    }
}

// SPEC-0012-R68: the test has to measure the card, whatever uses it.
#[test]
fn the_speed_test_ignores_the_memory_check() {
    for (index, config) in configs_on_card().into_iter().enumerate() {
        let dir = TestDir::new(&format!("card-speed-test-{index}"));
        let model_dir = webgpu_model(&dir, "model");
        let factory = embedding_on_any();
        let used = Arc::new(AtomicU64::new(8 * GIB));
        let (registry, sink) = registry_on_card(&dir, &factory, &used);
        let manifest = registry.inspect_manifest(&model_dir, false).expect("ok");
        let config = SessionConfig {
            measurement: true,
            ..config
        };
        let embedder = registry.load_text_embedder(&manifest, &config).expect("ok");
        embedder.release_indexing_session();
        embedder
            .embed_passages(&["one"], &CancelToken::new())
            .expect("served");
        assert_eq!(embedder.indexing_provider(), ProviderKind::WebGpu);
        assert_eq!(low_memory_events(&sink), 0);
        assert!(!registry.cpu_stand_in().text_lacks_memory());
    }
}
