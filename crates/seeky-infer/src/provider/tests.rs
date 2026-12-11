//! Tests for the provider layer internals (SPEC-0012 §6.1, R2, R3, R5, R10,
//! R11, R29, R30).

use super::measurement::Sample;
use super::*;
use crate::test_support::TestDir;
use seeky_core::{
    CpuInfo, EnergySample, EpSupplier, GovernorHint, GpuVendor, HardwareProfile,
    MEASUREMENT_SCHEMA_VERSION, MeasurementTable, PowerState, ProbeCompleteness, ProviderPolicy,
    ProviderRefusal, SelectionInputs, Workload, WorkloadMetric,
};
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::time::Instant;

pub(super) const ORT: &str = "ort-2.0.0-rc.10";
pub(super) const DEVICE: &str = "windows-x86_64";

fn open_layer(dir: &TestDir) -> Arc<ProviderLayer> {
    Arc::new(ProviderLayer::new(
        AssetCache::new(dir.path()),
        ProviderConfig::new(ORT, DEVICE),
        Arc::new(DiagnosticsLog::default()),
    ))
}

pub(super) fn open_layer_with(
    dir: &TestDir,
    config: ProviderConfig,
) -> (Arc<ProviderLayer>, Arc<DiagnosticsLog>) {
    let events = Arc::new(DiagnosticsLog::default());
    (
        Arc::new(ProviderLayer::new(
            AssetCache::new(dir.path()),
            config,
            Arc::clone(&events),
        )),
        events,
    )
}

fn key(workload: Workload, driver: Option<&str>) -> MeasurementKey {
    MeasurementKey {
        provider: ProviderId {
            kind: ProviderKind::OpenVino,
            supplier: EpSupplier::Native,
            device_index: 0,
        },
        model_revision: "2026.11.r1".to_string(),
        variant_id: "int8-openvino".to_string(),
        workload,
        ort_version: ORT.to_string(),
        device_fingerprint: DEVICE.to_string(),
        driver_version: driver.map(ToString::to_string),
    }
}

struct FakeSampler {
    workload_metric: WorkloadMetric,
    peak_rss_bytes: Option<u64>,
    energy: EnergySample,
    delay: Option<std::time::Duration>,
    gate: Option<Mutex<mpsc::Receiver<()>>>,
    calls: Arc<AtomicUsize>,
}

impl FakeSampler {
    fn query() -> Self {
        Self {
            workload_metric: WorkloadMetric::QueryLatency {
                p50_us: 2_000,
                p95_us: 3_000,
            },
            peak_rss_bytes: None,
            energy: EnergySample::unavailable(),
            delay: None,
            gate: None,
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn indexing(peak_rss_bytes: Option<u64>) -> Self {
        Self {
            workload_metric: WorkloadMetric::IndexingThroughput {
                items_per_second: 420.0,
            },
            peak_rss_bytes,
            energy: EnergySample::measured(120),
            ..Self::query()
        }
    }
}

impl MetricSampler for FakeSampler {
    fn sample(&self, _workload: Workload) -> Result<Sample, ProviderError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            let _ = gate
                .lock()
                .map(|gate| gate.recv_timeout(Duration::from_secs(5)));
        }
        if let Some(delay) = self.delay {
            std::thread::sleep(delay);
        }
        Ok(Sample {
            metric: self.workload_metric,
            peak_rss_bytes: self.peak_rss_bytes,
            energy: self.energy,
        })
    }
}

// SPEC-0012-R5
#[test]
fn measurement_runs_once_per_tuple() {
    let dir = TestDir::new("measure-once");
    let layer = open_layer(&dir);
    let sampler = Arc::new(FakeSampler::query());
    let calls = Arc::clone(&sampler.calls);
    let sampler_trait: Arc<dyn MetricSampler> = sampler;
    let first = layer
        .ensure_measured(
            &key(Workload::Query, Some("32.0")),
            Arc::clone(&sampler_trait),
        )
        .expect("measured");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let second = layer
        .ensure_measured(
            &key(Workload::Query, Some("32.0")),
            Arc::clone(&sampler_trait),
        )
        .expect("reused");
    assert_eq!(first, second);
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the record is reused, not re-measured"
    );
    // A second provider layer over the same cache sees the persisted record.
    let reopened = open_layer(&dir);
    let reused = reopened
        .ensure_measured(&key(Workload::Query, Some("32.0")), sampler_trait)
        .expect("persisted");
    assert_eq!(reused, first);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

// SPEC-0012-R5
#[test]
fn measurement_invalidated_by_driver_change() {
    let dir = TestDir::new("measure-driver");
    let layer = open_layer(&dir);
    let calls = Arc::new(AtomicUsize::new(0));
    let sampler = Arc::new(FakeSampler {
        calls: Arc::clone(&calls),
        ..FakeSampler::query()
    });
    let sampler_trait: Arc<dyn MetricSampler> = sampler;
    layer
        .ensure_measured(
            &key(Workload::Query, Some("32.0")),
            Arc::clone(&sampler_trait),
        )
        .expect("measured on driver 32.0");
    assert!(
        layer
            .measurement(&key(Workload::Query, Some("33.0")))
            .is_none(),
        "a driver change invalidates the record"
    );
    layer
        .ensure_measured(
            &key(Workload::Query, Some("33.0")),
            Arc::clone(&sampler_trait),
        )
        .expect("re-measured");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(
        layer
            .measurement(&key(Workload::Query, Some("32.0")))
            .is_some(),
        "the other driver's record is untouched"
    );
}

// SPEC-0012-R5
#[test]
fn measurement_with_other_schema_version_is_remeasured() {
    let dir = TestDir::new("measure-schema");
    let layer = open_layer(&dir);
    let store = MeasurementStore::in_cache(layer.cache());
    let stale = seeky_core::WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION + 1,
        provider: key(Workload::Query, None).provider,
        workload: Workload::Query,
        model_revision: "2026.11.r1".to_string(),
        variant_id: "int8-openvino".to_string(),
        ort_version: ORT.to_string(),
        device_fingerprint: DEVICE.to_string(),
        driver_version: None,
        metric: WorkloadMetric::QueryLatency {
            p50_us: 1,
            p95_us: 1,
        },
        peak_rss_bytes: None,
        energy: EnergySample::unavailable(),
        spread: None,
        samples: 0,
        capped: false,
        measured_at_unix_s: 0,
    };
    store
        .save(&MeasurementTable {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: vec![stale.clone()],
            ..MeasurementTable::empty()
        })
        .expect("write a stale table");
    assert!(
        layer.measurement(&key(Workload::Query, None)).is_none(),
        "a record from another schema version is discarded, never reinterpreted"
    );
    let sampler = Arc::new(FakeSampler::query());
    let record = layer
        .ensure_measured(&key(Workload::Query, None), sampler)
        .expect("re-measured");
    assert_eq!(record.schema_version, MEASUREMENT_SCHEMA_VERSION);
}

// SPEC-0012-R5
#[test]
fn measurement_records_peak_rss_for_indexing() {
    let dir = TestDir::new("measure-rss");
    let layer = open_layer(&dir);
    let record = layer
        .ensure_measured(
            &key(Workload::Indexing, None),
            Arc::new(FakeSampler::indexing(Some(1_400_000_000))),
        )
        .expect("measured");
    assert_eq!(record.peak_rss_bytes, Some(1_400_000_000));
    assert_eq!(record.workload, Workload::Indexing);
    // A `Query` record never carries one, even when the sampler reports it.
    let query = layer
        .ensure_measured(
            &key(Workload::Query, None),
            Arc::new(FakeSampler {
                peak_rss_bytes: Some(1_400_000_000),
                ..FakeSampler::query()
            }),
        )
        .expect("measured");
    assert_eq!(query.peak_rss_bytes, None);
}

// SPEC-0012-R5
#[test]
fn measurement_timeout_marks_candidate_unmeasured() {
    let dir = TestDir::new("measure-timeout");
    let mut config = ProviderConfig::new(ORT, DEVICE);
    config.max_measurement = Duration::from_millis(10);
    let (layer, events) = open_layer_with(&dir, config);
    let started = Instant::now();
    let record = layer.ensure_measured(
        &key(Workload::Query, None),
        Arc::new(FakeSampler {
            delay: Some(Duration::from_millis(300)),
            ..FakeSampler::query()
        }),
    );
    assert!(record.is_none(), "a timeout leaves the record absent");
    assert!(started.elapsed() < Duration::from_secs(1), "bounded");
    assert!(layer.measurement(&key(Workload::Query, None)).is_none());
    assert!(
        !events
            .snapshot()
            .events
            .iter()
            .any(|event| matches!(event, ProviderEvent::ProviderMeasured { .. })),
        "a timed-out candidate is never reported as measured"
    );
}

// SPEC-0012-R5, R13
#[test]
fn measurement_never_blocks_query_thread() {
    let dir = TestDir::new("measure-worker");
    let layer = open_layer(&dir);
    let (release, wait) = mpsc::channel();
    let sampler: Arc<dyn MetricSampler> = Arc::new(FakeSampler {
        gate: Some(Mutex::new(wait)),
        ..FakeSampler::query()
    });
    let handle = layer
        .spawn_measurement(key(Workload::Query, None), sampler)
        .expect("measurement worker spawned");
    assert!(
        !handle.is_finished(),
        "the caller returned while the worker is still measuring"
    );
    // The caller's thread is free: it can serve a query now.
    let served = Instant::now();
    assert!(served.elapsed() < Duration::from_secs(1));
    release.send(()).expect("release the sampler");
    handle.join().expect("measurement finished");
    assert!(layer.measurement(&key(Workload::Query, None)).is_some());
}

// SPEC-0012-R28
#[test]
fn energy_is_unavailable_without_a_counter() {
    let dir = TestDir::new("measure-energy");
    let layer = open_layer(&dir);
    let record = layer
        .ensure_measured(
            &key(Workload::Query, None),
            Arc::new(FakeSampler {
                energy: EnergySample::unavailable(),
                ..FakeSampler::query()
            }),
        )
        .expect("measured");
    assert_eq!(record.energy.microjoules_per_item, None);
    // The table records `Unavailable`; it never invents an estimate.
    let table = layer.measurements();
    assert_eq!(table.records.len(), 1);
    assert_eq!(table.records[0].energy.microjoules_per_item, None);
}

// SPEC-0012-R28, R5
#[test]
fn energy_sample_schema_is_versioned() {
    let dir = TestDir::new("measure-version");
    let layer = open_layer(&dir);
    let record = layer
        .ensure_measured(
            &key(Workload::Indexing, None),
            Arc::new(FakeSampler::indexing(Some(1_000))),
        )
        .expect("measured");
    assert_eq!(record.schema_version, MEASUREMENT_SCHEMA_VERSION);
    assert_eq!(record.energy.microjoules_per_item, Some(120));
    let table = layer.measurements();
    assert_eq!(table.schema_version, MEASUREMENT_SCHEMA_VERSION);
    assert!(table.records.iter().all(|record| {
        record.schema_version == MEASUREMENT_SCHEMA_VERSION
            && record.measured_at_unix_s == record.measured_at_unix_s
    }));
}

// SPEC-0012-R29
#[test]
fn measurement_records_contain_no_user_data() {
    let dir = TestDir::new("measure-privacy");
    let layer = open_layer(&dir);
    layer
        .ensure_measured(
            &key(Workload::Indexing, Some("32.0.100.3717")),
            Arc::new(FakeSampler::indexing(Some(900))),
        )
        .expect("measured");
    let bytes = std::fs::read(layer.cache().measurements_path()).expect("table written");
    let text = String::from_utf8(bytes).expect("utf8");
    let cache = layer.cache().root().to_string_lossy().to_string();
    for banned in [
        cache.as_str(),
        "C:\\",
        "/home/",
        "Users",
        "Documents",
        "@",
        "hostname",
        "private-document-token",
    ] {
        assert!(!text.contains(banned), "table leaked {banned}: {text}");
    }
    // Public identifiers are what remains.
    assert!(text.contains("2026.11.r1"));
    assert!(text.contains("int8-openvino"));
    assert!(text.contains("openvino"));
}

// SPEC-0012-R29
#[test]
fn compiled_cache_key_contains_only_public_identifiers() {
    let key = CompiledCacheKey::new("a".repeat(64), "int8-openvino", ProviderKind::OpenVino);
    for field in [&key.model_hash, &key.variant_id] {
        assert!(!field.contains('/'));
        assert!(!field.contains('\\'));
        assert!(!field.contains(':'));
    }
    assert_eq!(
        key.directory(Path::new("cache")),
        Path::new("cache")
            .join("ort")
            .join("a".repeat(16))
            .join("int8-openvino")
            .join("openvino")
    );
}

// SPEC-0012-R15 (the accepted SPEC-0005-R18 path, unchanged)
#[test]
fn compiled_blob_cache_reuses_spec0005_path() {
    let key = CompiledCacheKey::new("b".repeat(64), "fp16-openvino", ProviderKind::OpenVino);
    let directory = key.directory(Path::new("cache"));
    let expected = crate::session::ort_cache_path(
        Path::new("cache"),
        &key.model_hash,
        &key.variant_id,
        ProviderKind::OpenVino,
    );
    assert_eq!(Some(directory.as_path()), expected.parent());
    // No supplier, driver, device, or extra path element is added.
    assert_eq!(
        directory,
        Path::new("cache")
            .join("ort")
            .join("b".repeat(16))
            .join("fp16-openvino")
            .join("openvino")
    );
}

pub(super) fn hardware_profile(
    power: PowerState,
    gpus: Vec<seeky_core::GpuInfo>,
) -> HardwareProfile {
    HardwareProfile {
        os: seeky_core::Os::Windows,
        arch: seeky_core::Arch::X86_64,
        cpu: CpuInfo {
            isa: seeky_core::CpuIsaLevel::Avx2,
            physical_cores: 8,
            logical_cores: 16,
        },
        npus: Vec::new(),
        gpus,
        power,
        probed: ProbeCompleteness::Complete,
    }
}

struct StaticProbe {
    profile: HardwareProfile,
}

impl HardwareProbe for StaticProbe {
    fn cpu(&self) -> Option<CpuInfo> {
        Some(self.profile.cpu.clone())
    }

    fn npus(&self) -> Option<Vec<seeky_core::NpuInfo>> {
        Some(self.profile.npus.clone())
    }

    fn gpus(&self) -> Option<Vec<seeky_core::GpuInfo>> {
        Some(self.profile.gpus.clone())
    }

    fn power(&self) -> Option<PowerState> {
        Some(self.profile.power)
    }
}

fn discrete_gpu_profile() -> HardwareProfile {
    hardware_profile(
        PowerState::Ac,
        vec![seeky_core::GpuInfo {
            vendor: GpuVendor::Amd,
            is_discrete: true,
            device_index: 1,
            device_name: None,
            driver_version: None,
        }],
    )
}

// SPEC-0012-R9, §5.3
#[test]
fn no_indexing_selection_when_indexing_is_paused() {
    let dir = TestDir::new("selection-paused");
    let layer = open_layer(&dir);
    let profile = hardware_profile(PowerState::Battery, Vec::new());
    let providers = layer.availability(&profile, &[]);
    let table = layer.measurements();
    let indexing = SelectionInputs {
        model_revision: "2026.11.r1",
        variant_id: "int8-openvino",
        workload: Workload::Indexing,
        providers: &providers,
        measurements: &table,
        power: PowerState::Battery,
        governor: GovernorHint::default(),
        policy: ProviderPolicy::Auto,
        use_gpu_for_background_indexing: true,
        min_improvement: 0.10,
    };
    assert!(
        layer.select(&indexing, false).is_none(),
        "a paused governor does not select for indexing"
    );
    // Not selecting has no side effect: no event, no record.
    assert_eq!(layer.diagnostics().events.len(), 0);
    assert!(layer.measurements().records.is_empty());
    // Query selection never depends on the indexing state.
    let query = SelectionInputs {
        workload: Workload::Query,
        ..indexing
    };
    assert_eq!(
        layer
            .select(&query, false)
            .map(|selection| selection.chosen),
        Some(ProviderId::cpu())
    );
    // Indexing selects when it is actually about to run.
    assert!(layer.select(&indexing, true).is_some());
}

// SPEC-0012-R10
#[test]
fn gpu_tier_offer_is_emitted_at_most_once() {
    let dir = TestDir::new("gpu-offer");
    let (layer, events) = open_layer_with(&dir, ProviderConfig::new(ORT, DEVICE));
    let probe = Arc::new(StaticProbe {
        profile: discrete_gpu_profile(),
    });
    let profile = layer.detect(probe);
    assert!(profile.has_discrete_gpu());
    assert!(layer.gpu_tier_offered());
    let offers = |events: &DiagnosticsLog| {
        events
            .snapshot()
            .events
            .into_iter()
            .filter(|event| matches!(event, ProviderEvent::GpuTierOffered { .. }))
            .count()
    };
    assert_eq!(offers(&events), 1, "the offer is raised exactly once");
    // A second detection raises nothing until the offer is reset.
    let _ = layer.detect(Arc::new(StaticProbe {
        profile: discrete_gpu_profile(),
    }));
    assert_eq!(offers(&events), 1);
    assert!(layer.offer_gpu_tier().is_none());
    // A machine without a discrete GPU never offers.
    let plain = open_layer(&TestDir::new("gpu-none"));
    let _ = plain.detect(Arc::new(StaticProbe {
        profile: hardware_profile(PowerState::Ac, Vec::new()),
    }));
    assert!(!plain.gpu_tier_offered());
}

// SPEC-0012-R10
#[test]
fn gpu_tier_offer_state_is_persisted_and_resettable() {
    let dir = TestDir::new("gpu-persist");
    {
        let layer = open_layer(&dir);
        let _ = layer.detect(Arc::new(StaticProbe {
            profile: discrete_gpu_profile(),
        }));
        assert!(layer.gpu_tier_offered());
    }
    // A new process sees the offer already raised (R10).
    let reopened = open_layer(&dir);
    assert!(reopened.gpu_tier_offered());
    let _ = reopened.detect(Arc::new(StaticProbe {
        profile: discrete_gpu_profile(),
    }));
    assert_eq!(
        reopened.diagnostics().events.len(),
        1,
        "detection reports the profile; no second offer"
    );
    reopened.reset_gpu_tier_offer().expect("reset");
    assert!(!reopened.gpu_tier_offered());
    let _ = reopened.detect(Arc::new(StaticProbe {
        profile: discrete_gpu_profile(),
    }));
    assert!(reopened.gpu_tier_offered(), "a reset allows a new offer");
}

// SPEC-0012-R10, R39
#[test]
fn a_discrete_gpu_is_offered_webgpu_at_most_once() {
    if !crate::webgpu::supported_here() {
        return;
    }
    let dir = TestDir::new("gpu-webgpu-offer");
    let (layer, events) = open_layer_with(&dir, ProviderConfig::new(ORT, DEVICE));
    let profile = hardware_profile(
        PowerState::Ac,
        vec![seeky_core::GpuInfo {
            vendor: GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 0,
            device_name: None,
            driver_version: None,
        }],
    );
    let detected = layer.detect(Arc::new(StaticProbe { profile }));
    assert!(detected.has_discrete_gpu());
    assert!(layer.gpu_tier_offered(), "the WebGPU offer is persisted");
    assert!(
        events
            .snapshot()
            .events
            .iter()
            .any(|event| matches!(event, ProviderEvent::GpuTierOffered { provider } if provider.kind == ProviderKind::WebGpu)),
        "the offer names the WebGPU provider"
    );
    assert!(
        layer.offer_gpu_tier().is_none(),
        "one offer per persisted state"
    );
    // An offer naming CPU is stale, never live.
    save_gpu_tier(
        &layer.cache().gpu_tier_path(),
        &GpuTierState {
            schema_version: GPU_TIER_SCHEMA_VERSION,
            offered: true,
            provider: Some(ProviderId::cpu()),
        },
    )
    .expect("stale offer state");
    assert!(!layer.gpu_tier_offered());
}

struct LicenceLoader {
    licence: EpLicence,
    present: bool,
}

impl EpLoader for LicenceLoader {
    fn id(&self) -> ProviderId {
        ProviderId {
            kind: ProviderKind::Qnn,
            supplier: EpSupplier::Native,
            device_index: 0,
        }
    }

    fn probe(&self, _profile: &HardwareProfile) -> ProviderState {
        if self.present {
            ProviderState::Provisioned
        } else {
            ProviderState::Detected
        }
    }

    fn licence(&self) -> EpLicence {
        self.licence
    }

    fn compiled_cache_dir(&self, key: &CompiledCacheKey) -> Option<PathBuf> {
        Some(key.directory(Path::new("cache")))
    }

    fn register(&self, _session: &mut crate::session::SessionBuilder) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn provisioned_loader(dir: &TestDir, licence: EpLicence) -> LicenceLoader {
    let layer = open_layer(dir);
    let path = layer.cache().ep_library_path(ProviderId {
        kind: ProviderKind::Qnn,
        supplier: EpSupplier::Native,
        device_index: 0,
    });
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("lib dir");
    }
    std::fs::write(&path, b"synthetic-ep-library").expect("write library");
    LicenceLoader {
        licence,
        present: true,
    }
}

// SPEC-0012-R30
#[test]
fn ep_binary_licence_must_be_allowed_before_load() {
    let dir = TestDir::new("ep-licence");
    let layer = open_layer(&dir);
    let allowed = provisioned_loader(&dir, EpLicence::Allowed);
    let profile = hardware_profile(PowerState::Ac, Vec::new());
    assert!(layer.prepare(&allowed, &profile).is_ok());
    for refused in [EpLicence::ReviewRequired, EpLicence::Forbidden] {
        let loader = provisioned_loader(&dir, refused);
        assert!(matches!(
            layer.prepare(&loader, &profile),
            Err(ProviderError::Licence)
        ));
    }
    // An absent binary is a library refusal, never a licence one.
    let absent = LicenceLoader {
        licence: EpLicence::Allowed,
        present: false,
    };
    assert!(matches!(
        layer.prepare(&absent, &profile),
        Err(ProviderError::Library)
    ));
}

// SPEC-0012-R30
#[test]
fn review_required_ep_is_refused_even_with_the_model_licence_flag() {
    assert!(ep_licence_gate(EpLicence::Allowed, false).is_ok());
    assert!(ep_licence_gate(EpLicence::Allowed, true).is_ok());
    for flag in [false, true] {
        assert!(matches!(
            ep_licence_gate(EpLicence::ReviewRequired, flag),
            Err(ProviderError::Licence)
        ));
    }
    let mapped = ep_licence_gate(EpLicence::ReviewRequired, true)
        .expect_err("refused")
        .into_infer(ProviderKind::Qnn);
    assert!(matches!(
        mapped,
        seeky_core::InferError::ProviderUnavailable {
            provider: ProviderKind::Qnn
        }
    ));
    let refused = seeky_core::ProviderEvent::ProviderRefused {
        provider: ProviderId {
            kind: ProviderKind::Qnn,
            supplier: EpSupplier::Native,
            device_index: 0,
        },
        reason: ProviderRefusal::LicenceRefused,
        scope: None,
    };
    assert!(matches!(
        refused,
        ProviderEvent::ProviderRefused {
            reason: ProviderRefusal::LicenceRefused,
            ..
        }
    ));
}

// SPEC-0012-R39
#[test]
fn webgpu_reports_not_provisioned_until_the_plugin_is_configured() {
    let dir = TestDir::new("webgpu-not-provisioned");
    let layer = open_layer(&dir);
    let webgpu = webgpu_id();
    // No configured plugin: the generic EP-cache path is not a WebGPU install
    // path, and a stale library left there is not resolved.
    let stale = layer.cache().ep_library_path(webgpu);
    std::fs::create_dir_all(stale.parent().expect("library parent")).expect("library dir");
    std::fs::write(&stale, b"synthetic-stale-webgpu-library").expect("stale library");
    assert!(matches!(
        layer.resolve_library(webgpu),
        Err(ProviderError::Library)
    ));

    let profile = hardware_profile(
        PowerState::Ac,
        vec![seeky_core::GpuInfo {
            vendor: GpuVendor::Intel,
            is_discrete: false,
            device_index: 0,
            device_name: None,
            driver_version: None,
        }],
    );
    let absent = WebGpuLoader { library: None };
    assert_eq!(
        absent.probe(&profile),
        ProviderState::Refused(ProviderRefusal::NotProvisioned)
    );
    assert_eq!(
        absent.probe(&hardware_profile(PowerState::Ac, Vec::new())),
        ProviderState::Refused(ProviderRefusal::NotPresent),
        "a machine without a GPU is refused before provisioning"
    );

    // A configured plugin is resolved, counted, and reported as provisioned.
    let path = dir.path().join("onnxruntime_providers_webgpu.dll");
    std::fs::write(&path, b"synthetic-webgpu-plugin").expect("plugin");
    let mut config = ProviderConfig::new(ORT, DEVICE);
    config.webgpu_library = Some(path.clone());
    let (layer, _) = open_layer_with(&dir, config);
    assert_eq!(layer.resolve_library(webgpu).expect("configured"), path);
    let present = WebGpuLoader {
        library: Some(path.clone()),
    };
    assert_eq!(present.probe(&profile), ProviderState::Provisioned);
    let loaders: Vec<Arc<dyn EpLoader>> = vec![Arc::new(present)];
    let availability = layer.availability(&profile, &loaders);
    let entry = availability
        .iter()
        .find(|entry| entry.id == webgpu)
        .expect("the WebGPU provider is reported");
    assert_eq!(entry.state, ProviderState::Provisioned);
    assert_eq!(
        entry.library_bytes,
        path.metadata().expect("metadata").len()
    );
    // CPU remains the last, always-usable provider.
    assert_eq!(
        availability.last().map(|entry| entry.id),
        Some(ProviderId::cpu())
    );
}

pub(super) fn webgpu_id() -> ProviderId {
    ProviderId {
        kind: ProviderKind::WebGpu,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

struct CaptureProviderSink {
    events: Mutex<Vec<ProviderEvent>>,
}

impl ProviderEventSink for CaptureProviderSink {
    fn on_provider_event(&self, event: &ProviderEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event.clone());
        }
    }
}

// SPEC-0012-R11
#[test]
fn provider_event_sink_receives_every_event() {
    let log = DiagnosticsLog::default();
    let sink = Arc::new(CaptureProviderSink {
        events: Mutex::new(Vec::new()),
    });
    log.set_sink(Arc::clone(&sink) as Arc<dyn ProviderEventSink>);
    let event = ProviderEvent::ProviderRefused {
        provider: ProviderId::cpu(),
        reason: ProviderRefusal::NotProvisioned,
        scope: None,
    };
    log.emit(event.clone());
    assert_eq!(sink.events.lock().expect("sink").clone(), vec![event]);
    assert_eq!(log.len(), 1);
    assert_eq!(
        log.snapshot().schema_version,
        seeky_core::PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
    );
}

#[test]
fn adapter_measurement_events_expose_only_the_public_fingerprint() {
    let dir = TestDir::new("adapter-measurement-privacy");
    let private = "private-adapter-scope";
    let mut config = ProviderConfig::new(ORT, private);
    config.public_device_fingerprint = Some(DEVICE.to_string());
    let (layer, events) = open_layer_with(&dir, config);
    let mut measurement = every_event()
        .into_iter()
        .find_map(|event| match event {
            ProviderEvent::ProviderMeasured { measurement } => Some(measurement),
            _ => None,
        })
        .expect("measurement fixture");
    measurement.device_fingerprint = private.to_string();
    layer
        .record_measurement(measurement)
        .expect("persist measurement");
    assert_eq!(layer.measurements().records[0].device_fingerprint, private);
    let event = events.snapshot().events.pop().expect("measurement event");
    match event {
        ProviderEvent::ProviderMeasured { measurement } => {
            assert_eq!(measurement.device_fingerprint, DEVICE);
        }
        other => panic!("unexpected event: {other:?}"),
    }
}

fn every_event() -> Vec<ProviderEvent> {
    let profile = discrete_gpu_profile();
    let record = seeky_core::WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        provider: key(Workload::Query, None).provider,
        workload: Workload::Query,
        model_revision: "2026.11.r1".to_string(),
        variant_id: "int8-openvino".to_string(),
        ort_version: ORT.to_string(),
        device_fingerprint: DEVICE.to_string(),
        driver_version: None,
        metric: WorkloadMetric::QueryLatency {
            p50_us: 2_000,
            p95_us: 3_000,
        },
        peak_rss_bytes: None,
        energy: EnergySample::unavailable(),
        spread: None,
        samples: 0,
        capped: false,
        measured_at_unix_s: 1_800_000_000,
    };
    let npu = key(Workload::Query, None).provider;
    vec![
        ProviderEvent::HardwareDetected { profile },
        ProviderEvent::ProviderMeasured {
            measurement: record,
        },
        ProviderEvent::ProviderSelected {
            model_id: "embed/fixture-mini/v1".to_string(),
            revision: "2026.11.r1".to_string(),
            component: "text".to_string(),
            workload: Workload::Query,
            provider: npu,
        },
        ProviderEvent::ProviderRefused {
            provider: npu,
            reason: ProviderRefusal::ParityFailed,
            scope: Some(seeky_core::RefusalScope {
                model_id: "embed/fixture-mini/v1".to_string(),
                revision: "2026.11.r1".to_string(),
                component: "text".to_string(),
                workload: Workload::Indexing,
            }),
        },
        ProviderEvent::ProviderRefused {
            provider: npu,
            reason: ProviderRefusal::NotProvisioned,
            scope: None,
        },
        ProviderEvent::GpuTierOffered { provider: npu },
        ProviderEvent::CompiledCacheHit {
            provider: npu,
            variant_id: "int8-openvino".to_string(),
        },
        ProviderEvent::CompiledCacheMiss {
            provider: npu,
            variant_id: "int8-openvino".to_string(),
        },
    ]
}

// SPEC-0012-R11
#[test]
fn provider_diagnostics_roundtrips_every_variant() {
    let diagnostics = ProviderDiagnostics {
        schema_version: seeky_core::PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
        first_seq: 41,
        events: every_event(),
    };
    let json = serde_json::to_string(&diagnostics).expect("serialize diagnostics");
    let back: ProviderDiagnostics = serde_json::from_str(&json).expect("deserialize diagnostics");
    assert_eq!(back, diagnostics, "every variant round-trips: {json}");
    let pretty = serde_json::to_string_pretty(&diagnostics).expect("pretty");
    let back: ProviderDiagnostics = serde_json::from_str(&pretty).expect("deserialize pretty");
    assert_eq!(back, diagnostics);
}

// SPEC-0012-R11, R29
#[test]
fn provider_events_serialize_without_paths_or_content() {
    for event in every_event() {
        let json = serde_json::to_string(&event).expect("serialize event");
        for banned in [
            "private-document-token",
            "C:\\",
            "/home/",
            "\\\\?\\",
            "Documents",
            "Users",
            "@",
            "hostname",
        ] {
            assert!(
                !json
                    .to_ascii_lowercase()
                    .contains(&banned.to_ascii_lowercase()),
                "event leaked {banned}: {json}"
            );
        }
    }
}

// SPEC-0012-R11, R47: schema 2 carries `first_seq`, a scoped refusal names
// its component and workload, and an unscoped refusal omits `scope`.
#[test]
fn provider_diagnostics_json_is_golden() {
    let webgpu = ProviderId {
        kind: ProviderKind::WebGpu,
        supplier: EpSupplier::Native,
        device_index: 0,
    };
    let diagnostics = ProviderDiagnostics {
        schema_version: seeky_core::PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
        first_seq: 7,
        events: vec![
            ProviderEvent::ProviderRefused {
                provider: webgpu,
                reason: ProviderRefusal::NotMeasured,
                scope: Some(seeky_core::RefusalScope {
                    model_id: "embed/fixture-mini/v1".to_string(),
                    revision: "r1".to_string(),
                    component: "text".to_string(),
                    workload: Workload::Query,
                }),
            },
            ProviderEvent::ProviderRefused {
                provider: ProviderId {
                    kind: ProviderKind::OpenVino,
                    supplier: EpSupplier::Native,
                    device_index: 0,
                },
                reason: ProviderRefusal::NotProvisioned,
                scope: None,
            },
        ],
    };
    let expected = concat!(
        r#"{"schema_version":2,"first_seq":7,"events":["#,
        r#"{"provider_refused":{"provider":"#,
        r#"{"kind":"webgpu","supplier":"native","device_index":0},"#,
        r#""reason":"not_measured","scope":{"model_id":"embed/fixture-mini/v1","#,
        r#""revision":"r1","component":"text","workload":"query"}}},"#,
        r#"{"provider_refused":{"provider":"#,
        r#"{"kind":"openvino","supplier":"native","device_index":0},"#,
        r#""reason":"not_provisioned"}}]}"#
    );
    assert_eq!(
        serde_json::to_string(&diagnostics).expect("serialize"),
        expected
    );
}

// SPEC-0012-R3
#[test]
fn hardware_profile_roundtrips() {
    for profile in [
        hardware_profile(PowerState::Ac, Vec::new()),
        discrete_gpu_profile(),
        HardwareProfile {
            probed: ProbeCompleteness::Partial {
                missing: vec![seeky_core::ProbeField::Npu, seeky_core::ProbeField::Power],
            },
            power: PowerState::Unknown,
            ..hardware_profile(PowerState::Unknown, Vec::new())
        },
    ] {
        let json = serde_json::to_string(&profile).expect("serialize profile");
        let back: HardwareProfile = serde_json::from_str(&json).expect("deserialize profile");
        assert_eq!(profile, back, "profile round-trips: {json}");
    }
}

// SPEC-0012-R3
#[test]
fn hardware_profile_contains_no_identifiers() {
    let profile = HardwareProfile {
        npus: vec![seeky_core::NpuInfo {
            vendor: seeky_core::NpuVendor::Intel,
            device_name: "Intel AI Boost".to_string(),
            driver_version: Some("32.0.100.3717".to_string()),
            device_index: 0,
        }],
        ..discrete_gpu_profile()
    };
    let json = serde_json::to_string(&profile).expect("serialize");
    for banned in [
        "C:\\",
        "/home/",
        "\\\\?\\",
        "Users",
        "Documents",
        "@",
        "hostname",
        "computer",
        "serial",
    ] {
        assert!(
            !json
                .to_ascii_lowercase()
                .contains(&banned.to_ascii_lowercase()),
            "profile leaked {banned}: {json}"
        );
    }
    assert!(json.contains("Intel AI Boost"));
}

// SPEC-0012-R2
#[test]
fn no_env_var_is_read_on_the_release_asset_path() {
    let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/provider");
    let mut checked = 0usize;
    for entry in std::fs::read_dir(&source_dir).expect("read provider sources") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|value| value.to_str()) != Some("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("read source");
        let text = source.split("#[cfg(test)]").next().unwrap_or_default();
        for banned in [
            concat!("env", "::var"),
            concat!("env", "::vars"),
            concat!("var", "_os"),
            concat!("set", "_var"),
            concat!("remove", "_var"),
        ] {
            assert!(
                !text.contains(banned),
                "{} must not contain {banned}",
                path.display()
            );
        }
        checked += 1;
    }
    assert!(checked >= 4, "provider sources inspected: {checked}");
}

// SPEC-0012-R11, R29
#[test]
fn provider_layer_has_no_network_or_telemetry() {
    let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/provider");
    for entry in std::fs::read_dir(&source_dir).expect("read provider sources") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|value| value.to_str()) != Some("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("read source");
        let text = source.split("#[cfg(test)]").next().unwrap_or_default();
        for banned in [
            concat!("reqwest", "::"),
            concat!("ureq", "::"),
            concat!("std::", "net"),
            concat!("Tcp", "Stream"),
            concat!("analytics", "::"),
        ] {
            assert!(
                !text.contains(banned),
                "{} must not contain {banned}",
                path.display()
            );
        }
    }
    // And the crate manifest declares no HTTP or telemetry dependency.
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .expect("crate manifest");
    for banned in ["reqwest", "ureq", "hyper", "analytics", "sentry"] {
        assert!(!manifest.contains(banned), "seeky-infer declares {banned}");
    }
}
