//! Engine provider-surface tests (SPEC-0012 §6.1: R4, R8, R9, R11, §4.5).

use super::*;
use seeky_core::{
    CpuInfo, EnergySample, EpSupplier, GpuInfo, GpuVendor, MEASUREMENT_SCHEMA_VERSION,
    MetricSpread, ProbeCompleteness, WorkloadMeasurement, WorkloadMetric,
};
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

fn settings_with(pairs: &[(&str, &str)]) -> ProviderSettings {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    ProviderSettings::from_lookup(|key| map.get(key).cloned())
}

fn npu() -> ProviderId {
    ProviderId {
        kind: ProviderKind::OpenVino,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

fn availability(provider: ProviderId, state: ProviderState) -> ProviderAvailability {
    ProviderAvailability {
        id: provider,
        state,
        driver_version: Some("32.0.100.3717".to_string()),
        library_bytes: 1_024,
    }
}

fn profile(gpus: Vec<GpuInfo>, power: PowerState) -> HardwareProfile {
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

fn cpu_profile() -> HardwareProfile {
    profile(Vec::new(), PowerState::Ac)
}

fn discrete_intel() -> GpuInfo {
    GpuInfo {
        vendor: GpuVendor::Intel,
        is_discrete: true,
        device_index: 0,
        device_name: None,
        driver_version: None,
    }
}

fn record(
    provider: ProviderId,
    workload: Workload,
    metric: WorkloadMetric,
    energy: EnergySample,
) -> WorkloadMeasurement {
    WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        provider,
        workload,
        model_revision: "r1".to_string(),
        variant_id: "fp32-cpu".to_string(),
        ort_version: "ort-2.0.0-rc.10".to_string(),
        device_fingerprint: "windows-x86_64".to_string(),
        driver_version: Some("32.0.100.3717".to_string()),
        metric,
        peak_rss_bytes: None,
        energy,
        spread: None,
        samples: 0,
        capped: false,
        measured_at_unix_s: 1_800_000_000,
    }
}

fn faster_table() -> MeasurementTable {
    MeasurementTable {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        records: vec![
            record(
                ProviderId::cpu(),
                Workload::Query,
                WorkloadMetric::QueryLatency {
                    p50_us: 10_000,
                    p95_us: 15_000,
                },
                EnergySample::unavailable(),
            ),
            record(
                npu(),
                Workload::Query,
                WorkloadMetric::QueryLatency {
                    p50_us: 2_000,
                    p95_us: 3_000,
                },
                EnergySample::measured(80),
            ),
            record(
                ProviderId::cpu(),
                Workload::Indexing,
                WorkloadMetric::IndexingThroughput {
                    items_per_second: 100.0,
                },
                EnergySample::unavailable(),
            ),
            record(
                npu(),
                Workload::Indexing,
                WorkloadMetric::IndexingThroughput {
                    items_per_second: 500.0,
                },
                EnergySample::measured(120),
            ),
        ],
        ..MeasurementTable::empty()
    }
}

/// The settings of a user who allows background indexing on the card.
fn switch_on() -> ProviderSettings {
    ProviderSettings {
        use_gpu_for_background_indexing: true,
        ..ProviderSettings::default()
    }
}

fn decide(
    settings: &ProviderSettings,
    requested: ProviderPolicy,
    profile: &HardwareProfile,
    providers: &[ProviderAvailability],
    measurements: &MeasurementTable,
    governor: GovernorHint,
    workloads: ComponentWorkloads,
) -> SessionDecision {
    let runtime = ProviderRuntime {
        profile: Some(profile),
        availability: providers,
        measurements,
        governor,
        chosen_gpu: None,
    };
    session_decision(&runtime, settings, requested, "r1", "fp32-cpu", workloads)
}

fn measured_npu() -> Vec<ProviderAvailability> {
    vec![
        availability(npu(), ProviderState::Provisioned),
        availability(ProviderId::cpu(), ProviderState::Loaded),
    ]
}

// SPEC-0012 §4.5: the spec's defaults, with the compiled cache off until
// WP-5.2 owns compilation (D-0067).
#[test]
fn provider_settings_defaults_follow_the_spec() {
    let settings = ProviderSettings::default();
    assert_eq!(settings.policy, None);
    assert!((settings.auto_min_improvement - 0.10).abs() < f64::EPSILON);
    assert_eq!(settings.max_measurement_ms, 2_000);
    assert!(settings.measure_on_first_use);
    assert_eq!(settings.probe_timeout_ms, 250);
    assert_eq!(settings.compile_timeout_ms, 120_000);
    assert!(!settings.compiled_cache_enabled);
    assert!(settings.energy_reporting);
    // SPEC-0012-R9: the background-GPU switch defaults off. SPEC-0012-R10: the
    // WebGPU pack offer has not been dismissed.
    assert!(!settings.use_gpu_for_background_indexing);
    assert!(!settings.webgpu_offer_dismissed);
}

// SPEC-0012 §4.5: every key is read from the settings store.
#[test]
fn provider_settings_read_every_key() {
    let settings = settings_with(&[
        (KEY_POLICY, "openvino"),
        (KEY_AUTO_MIN_IMPROVEMENT, "0.25"),
        (KEY_MAX_MEASUREMENT_MS, "1500"),
        (KEY_MEASURE_ON_FIRST_USE, "false"),
        (KEY_PROBE_TIMEOUT_MS, "500"),
        (KEY_COMPILE_TIMEOUT_MS, "90000"),
        (KEY_COMPILED_CACHE_ENABLED, "true"),
        (KEY_ENERGY_REPORTING, "0"),
        (KEY_USE_GPU_FOR_BACKGROUND_INDEXING, "false"),
        (KEY_WEBGPU_OFFER_DISMISSED, "1"),
    ]);
    assert_eq!(
        settings.policy,
        Some(ProviderPolicy::Explicit(ProviderKind::OpenVino))
    );
    assert!((settings.auto_min_improvement - 0.25).abs() < f64::EPSILON);
    assert_eq!(settings.max_measurement_ms, 1_500);
    assert!(!settings.measure_on_first_use);
    assert_eq!(settings.probe_timeout_ms, 500);
    assert_eq!(settings.compile_timeout_ms, 90_000);
    assert!(settings.compiled_cache_enabled);
    assert!(!settings.energy_reporting);
    assert!(!settings.use_gpu_for_background_indexing);
    assert!(settings.webgpu_offer_dismissed);
}

// SPEC-0012 §4.5: a persisted value this build cannot parse never bricks
// startup; the default stays.
#[test]
fn invalid_provider_settings_keep_the_defaults() {
    let settings = settings_with(&[
        (KEY_POLICY, "definitely-not-a-provider"),
        (KEY_AUTO_MIN_IMPROVEMENT, "-1"),
        (KEY_MAX_MEASUREMENT_MS, "0"),
        (KEY_MEASURE_ON_FIRST_USE, "maybe"),
        (KEY_PROBE_TIMEOUT_MS, "NaN"),
        (KEY_COMPILED_CACHE_ENABLED, ""),
    ]);
    assert_eq!(settings, ProviderSettings::default());
}

// SPEC-0012 §4.5: `auto`, `cpu`, and every provider name parse; `npu` is the
// v1 alias for the OpenVINO EP.
#[test]
fn provider_policy_names_parse() {
    assert_eq!(parse_policy("auto"), Some(ProviderPolicy::Auto));
    assert_eq!(
        parse_policy(" CPU "),
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
    );
    assert_eq!(
        parse_policy("openvino"),
        Some(ProviderPolicy::Explicit(ProviderKind::OpenVino))
    );
    assert_eq!(
        parse_policy("npu"),
        Some(ProviderPolicy::Explicit(ProviderKind::OpenVino))
    );
    assert_eq!(
        parse_policy("qnn"),
        Some(ProviderPolicy::Explicit(ProviderKind::Qnn))
    );
    assert_eq!(
        parse_policy("vitisai"),
        Some(ProviderPolicy::Explicit(ProviderKind::VitisAi))
    );
    assert_eq!(
        parse_policy("coreml"),
        Some(ProviderPolicy::Explicit(ProviderKind::CoreMl))
    );
    assert_eq!(
        parse_policy("webgpu"),
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
    );
    assert_eq!(parse_policy("bogus"), None);
}

// SPEC-0012 §4.5: the configured policy overrides the v1 backend selector.
#[test]
fn provider_policy_setting_overrides_the_backend_selector() {
    let mut settings = ProviderSettings::default();
    assert_eq!(
        settings.policy_for(Backend::Npu),
        backend_policy(Backend::Npu)
    );
    settings.policy = Some(ProviderPolicy::Explicit(ProviderKind::Cpu));
    assert_eq!(
        settings.policy_for(Backend::Npu),
        ProviderPolicy::Explicit(ProviderKind::Cpu)
    );
}

// SPEC-0012-R8: the v1 `Cpu` selector is an explicit CPU choice, so a
// measurement can never move it onto an accelerator.
#[test]
fn cpu_backend_is_an_explicit_cpu_choice() {
    assert_eq!(
        backend_policy(Backend::Cpu),
        ProviderPolicy::Explicit(ProviderKind::Cpu)
    );
    assert_eq!(backend_policy(Backend::Auto), ProviderPolicy::Auto);
    let settings = ProviderSettings::default();
    let decision = decide(
        &settings,
        backend_policy(Backend::Cpu),
        &cpu_profile(),
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
}

// SPEC-0012-R4: no measurement for the tuple keeps `Auto` exactly CPU-only.
#[test]
fn auto_is_cpu_only_without_measurements() {
    let settings = ProviderSettings::default();
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &MeasurementTable::empty(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
    assert_eq!(decision.selections.len(), 2);
    assert!(
        decision
            .refusals
            .contains(&(Workload::Query, npu(), ProviderRefusal::NotMeasured)),
        "the unmeasured provider is reported: {:?}",
        decision.refusals
    );
}

// SPEC-0012-R4: a measured provider that is faster for both workloads is
// selected by the pure policy, per workload.
#[test]
fn auto_selects_the_measured_provider_per_workload() {
    let settings = ProviderSettings::default();
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino)
    );
    let chosen: Vec<(Workload, ProviderId)> = decision
        .selections
        .iter()
        .map(|(workload, selection)| (*workload, selection.chosen))
        .collect();
    assert_eq!(
        chosen,
        vec![(Workload::Query, npu()), (Workload::Indexing, npu())]
    );
}

// SPEC-0012-R52: the text embedder serves both workloads from independent
// sessions, so each takes its own provider and no split is reported.
#[test]
fn auto_divergent_workloads_keep_independent_sessions() {
    let mut table = faster_table();
    // Make the NPU slower than CPU at indexing: Query still prefers it.
    for record in &mut table.records {
        if record.provider == npu() && record.workload == Workload::Indexing {
            record.metric = WorkloadMetric::IndexingThroughput {
                items_per_second: 100.0,
            };
        }
    }
    let settings = ProviderSettings::default();
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &table,
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino)
    );
    assert_eq!(
        decision.indexing_policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
    );
    assert_eq!(
        decision.selections[0].1.chosen,
        npu(),
        "query still prefers the measured provider"
    );
    assert_eq!(
        decision.selections[1].1.chosen,
        ProviderId::cpu(),
        "indexing keeps CPU"
    );
}

// SPEC-0012-R4: `measure_on_first_use = false` behaves as no measurements.
#[test]
fn measurement_opt_out_keeps_auto_on_cpu() {
    let settings = ProviderSettings {
        measure_on_first_use: false,
        ..ProviderSettings::default()
    };
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
}

// SPEC-0012-R4: `providers.auto_min_improvement` gates the move off CPU.
#[test]
fn auto_min_improvement_is_applied() {
    let settings = ProviderSettings {
        auto_min_improvement: 0.99,
        ..ProviderSettings::default()
    };
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
}

// SPEC-0012-R8: an explicit policy is passed through unchanged; `seeky-infer`
// owns the attempt, the fallback, and its events.
#[test]
fn explicit_policy_is_passed_through() {
    let settings = ProviderSettings::default();
    let decision = decide(
        &settings,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        &cpu_profile(),
        &[],
        &MeasurementTable::empty(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino)
    );
    assert!(decision.refusals.is_empty());
    assert!(decision.selections.is_empty());
}

// SPEC-0012-R9: the default governor mode never selects a discrete GPU for
// indexing, so the embedder's indexing session stays on CPU while its query
// session keeps the measured provider (R52).
#[test]
fn default_mode_never_selects_discrete_gpu_for_indexing() {
    let settings = ProviderSettings::default();
    let profile = profile(vec![discrete_intel()], PowerState::Ac);
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &profile,
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    let indexing = decision
        .selections
        .iter()
        .find(|(workload, _)| *workload == Workload::Indexing)
        .map(|(_, selection)| selection)
        .expect("indexing selection");
    assert!(
        indexing
            .refused
            .contains(&(npu(), ProviderRefusal::PowerPolicy)),
        "the discrete GPU is refused for indexing: {:?}",
        indexing.refused
    );
    assert_eq!(
        decision.indexing_policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu)),
        "indexing keeps CPU in the default mode"
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        "the query session keeps the provider it measured faster"
    );
}

// SPEC-0012-R9: full speed may select the discrete GPU for indexing.
#[test]
fn full_speed_may_select_discrete_gpu_for_indexing() {
    let settings = ProviderSettings::default();
    let profile = profile(vec![discrete_intel()], PowerState::Battery);
    let governor = GovernorHint {
        allow_discrete_gpu: true,
        ..GovernorHint::default()
    };
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &profile,
        &measured_npu(),
        &faster_table(),
        governor,
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino)
    );
}

// SPEC-0012-R9: a paused governor does not select for indexing; only the query
// workload is evaluated.
#[test]
fn no_indexing_selection_when_indexing_is_paused() {
    let settings = ProviderSettings::default();
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryOnly,
    );
    assert_eq!(decision.selections.len(), 1);
    assert_eq!(decision.selections[0].0, Workload::Query);
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino)
    );
}

struct CaptureProviderSink {
    events: StdMutex<Vec<(u64, ProviderEvent)>>,
}

impl CaptureProviderSink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            events: StdMutex::new(Vec::new()),
        })
    }

    fn events(&self) -> Vec<(u64, ProviderEvent)> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }
}

impl SequencedProviderEventSink for CaptureProviderSink {
    fn on_provider_event(&self, seq: u64, event: &ProviderEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push((seq, event.clone()));
        }
    }
}

fn unscoped_refusal(reason: ProviderRefusal) -> ProviderEvent {
    ProviderEvent::ProviderRefused {
        provider: npu(),
        reason,
        scope: None,
    }
}

// SPEC-0012-R11: every forwarded event reaches the shell sink and the
// diagnostics envelope carries the schema version.
#[test]
fn forwarded_events_reach_the_shell_sink() {
    let log = ProviderEvents::default();
    let sink = CaptureProviderSink::new();
    log.install(Arc::clone(&sink) as Arc<dyn SequencedProviderEventSink>);
    log.emit(unscoped_refusal(ProviderRefusal::NotProvisioned));
    assert_eq!(
        sink.events(),
        vec![(0, unscoped_refusal(ProviderRefusal::NotProvisioned))]
    );
    let diagnostics = log.diagnostics();
    assert_eq!(
        diagnostics.schema_version,
        PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
    );
    assert_eq!(diagnostics.events.len(), 1);
}

// SPEC-0012-R47: a load decision's refusals name the component about to load
// and the workload whose selection refused the provider.
#[test]
fn refusal_from_selection_names_component_and_workload() {
    let decision = decide(
        &ProviderSettings::default(),
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &MeasurementTable::empty(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    let events = refusal_events(&decision.refusals, "embed/model", "r1", "text");
    let scoped: Vec<(Workload, ProviderRefusal, String)> = events
        .iter()
        .filter_map(|event| match event {
            ProviderEvent::ProviderRefused {
                provider,
                reason,
                scope: Some(scope),
            } if *provider == npu() => {
                assert_eq!(scope.model_id, "embed/model");
                assert_eq!(scope.revision, "r1");
                Some((scope.workload, *reason, scope.component.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        scoped,
        vec![
            (Workload::Query, ProviderRefusal::NotMeasured, "text".into()),
            (
                Workload::Indexing,
                ProviderRefusal::NotMeasured,
                "text".into()
            ),
        ],
        "one scoped refusal per workload: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| matches!(event, ProviderEvent::ProviderRefused { scope: Some(_), .. })),
        "every selection refusal is scoped"
    );
}

// SPEC-0012-R47: refusals are reported with every load decision, never once
// per process, so a repeated or changed reason reaches the shell again.
#[test]
fn refusals_are_reported_with_every_load_decision() {
    let log = ProviderEvents::default();
    let refusals = [(Workload::Query, npu(), ProviderRefusal::NotMeasured)];
    log.emit_all(refusal_events(&refusals, "m", "r1", "text"));
    log.emit_all(refusal_events(&refusals, "m", "r1", "text"));
    let changed = [(Workload::Query, npu(), ProviderRefusal::NotFasterThanCpu)];
    log.emit_all(refusal_events(&changed, "m", "r1", "text"));
    assert_eq!(log.len(), 3, "each load decision reports its refusals");
}

// SPEC-0012-R47: events are numbered under the retention lock, forwarded in
// order, and the envelope's `first_seq` names the oldest retained event.
#[test]
fn diagnostics_events_carry_monotonic_sequence_numbers() {
    let log = ProviderEvents::default();
    assert_eq!(log.diagnostics().first_seq, 0, "an empty log starts at 0");
    let sink = CaptureProviderSink::new();
    log.install(Arc::clone(&sink) as Arc<dyn SequencedProviderEventSink>);
    let total = MAX_RETAINED_PROVIDER_EVENTS + 4;
    for index in 0..total {
        log.emit(ProviderEvent::CompiledCacheMiss {
            provider: npu(),
            variant_id: format!("variant-{index}"),
        });
    }
    let seqs: Vec<u64> = sink.events().iter().map(|(seq, _)| *seq).collect();
    let expected: Vec<u64> = (0..total as u64).collect();
    assert_eq!(seqs, expected, "forwarded in sequence order, never reused");
    let diagnostics = log.diagnostics();
    assert_eq!(diagnostics.first_seq, 4, "four oldest events were evicted");
    match &diagnostics.events[0] {
        ProviderEvent::CompiledCacheMiss { variant_id, .. } => {
            assert_eq!(variant_id, "variant-4", "events[0] has number first_seq");
        }
        other => panic!("unexpected first event: {other:?}"),
    }
}

// SPEC-0012-R55: OCR is an `IndexingOnly` component, so `Auto` selects it for
// the indexing workload it serves and reports neither `NotMeasured` for the
// query workload it does not serve nor a `WorkloadSplit`.
#[test]
fn ocr_indexing_only_auto_selects_webgpu_when_measured_faster() {
    let decision = decide(
        &switch_on(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::IndexingOnly,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
        "the pack is faster per passage, so indexing selects it: {:?}",
        decision.refusals
    );
    assert_eq!(
        decision
            .selections
            .iter()
            .map(|(workload, _)| *workload)
            .collect::<Vec<_>>(),
        vec![Workload::Indexing],
        "only the workload OCR serves is evaluated"
    );
    assert_eq!(
        decision.indexing_policy,
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        "both policies serve the one workload OCR runs"
    );
    assert!(
        !decision
            .refusals
            .iter()
            .any(|(_, _, reason)| *reason == ProviderRefusal::NotMeasured),
        "no `NotMeasured` for a workload OCR never serves: {:?}",
        decision.refusals
    );
    assert!(
        !decision
            .refusals
            .iter()
            .any(|(_, _, reason)| *reason == ProviderRefusal::WorkloadSplit),
        "one workload cannot split: {:?}",
        decision.refusals
    );
}

// SPEC-0012-R55: an `IndexingOnly` component obeys R9's power and
// background-indexing rules, because it evaluates the indexing workload and
// nothing else.
#[test]
fn ocr_indexing_only_auto_respects_battery_and_background_gpu_policy() {
    let battery = profile(vec![discrete_intel()], PowerState::Battery);
    let backgrounds_off = ProviderSettings {
        use_gpu_for_background_indexing: false,
        ..ProviderSettings::default()
    };
    let decision = decide(
        &backgrounds_off,
        ProviderPolicy::Auto,
        &battery,
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::IndexingOnly,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::Cpu),
        "background indexing keeps CPU on battery"
    );
    assert!(
        decision
            .refusals
            .iter()
            .any(|(workload, provider, reason)| {
                *workload == Workload::Indexing
                    && *provider == webgpu()
                    && *reason == ProviderRefusal::PowerPolicy
            }),
        "the refusal names the power policy for indexing: {:?}",
        decision.refusals
    );

    // The same machine on AC with background GPU use on may take the pack.
    let on_ac = decide(
        &switch_on(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::IndexingOnly,
    );
    assert_eq!(on_ac.policy, ProviderPolicy::Explicit(ProviderKind::WebGpu));

    // Full speed lifts the battery rule for indexing (R9).
    let full_speed = GovernorHint {
        allow_discrete_gpu: true,
        ..GovernorHint::default()
    };
    let lifted = decide(
        &backgrounds_off,
        ProviderPolicy::Auto,
        &battery,
        &measured_webgpu(),
        &mixed_webgpu_table(),
        full_speed,
        ComponentWorkloads::IndexingOnly,
    );
    assert_eq!(
        lifted.policy,
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
        "full speed allows the discrete GPU for indexing"
    );
}

// SPEC-0012-R55: the reranker is `QueryOnly`, so `Indexing` is never evaluated,
// never measured for it, and never refused on its behalf.
#[test]
fn reranker_query_only_auto_never_evaluates_indexing() {
    let decision = decide(
        &ProviderSettings::default(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryOnly,
    );
    assert_eq!(
        decision
            .selections
            .iter()
            .map(|(workload, _)| *workload)
            .collect::<Vec<_>>(),
        vec![Workload::Query]
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::Cpu),
        "batch-1 queries are slower on the pack, so CPU keeps them"
    );
    assert_eq!(
        decision.indexing_policy, None,
        "a query-only component builds no indexing session"
    );
    assert!(
        !decision
            .refusals
            .iter()
            .any(|(workload, _, _)| *workload == Workload::Indexing),
        "no refusal is reported for a workload the reranker does not serve: {:?}",
        decision.refusals
    );
}

// SPEC-0012-R55: a change of the GPU policy must reload a loaded OCR session
// whose provider the new decision changes, so the decision is what moves.
#[test]
fn ocr_reloads_when_the_gpu_policy_changes_its_provider() {
    let before = ProviderSettings {
        use_gpu_for_background_indexing: false,
        ..ProviderSettings::default()
    };
    let on_ac = profile(vec![discrete_intel()], PowerState::Ac);
    let off = decide(
        &before,
        ProviderPolicy::Auto,
        &on_ac,
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::IndexingOnly,
    );
    let on = decide(
        &ProviderSettings {
            use_gpu_for_background_indexing: true,
            ..ProviderSettings::default()
        },
        ProviderPolicy::Auto,
        &on_ac,
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::IndexingOnly,
    );
    assert_ne!(
        off.policy, on.policy,
        "the policy change moves OCR's provider, so the loaded session is rebuilt"
    );
    assert_eq!(off.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
    assert_eq!(on.policy, ProviderPolicy::Explicit(ProviderKind::WebGpu));

    // An unchanged policy is not a reload: the decision is identical.
    let again = decide(
        &ProviderSettings {
            use_gpu_for_background_indexing: true,
            ..ProviderSettings::default()
        },
        ProviderPolicy::Auto,
        &on_ac,
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::IndexingOnly,
    );
    assert_eq!(again.policy, on.policy);
}

// SPEC-0012-R56: a paused indexer keeps a CPU placeholder for `Indexing`, never
// the accelerator session `Auto` decided on, so a paused embedder holds no
// accelerator memory. A paused `Query = WebGpu` component is the case the
// placeholder exists for: its same-provider load would otherwise build the
// indexing session on the pack.
#[test]
fn paused_indexing_builds_no_accelerator_session() {
    let decision = decide(
        &switch_on(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.session_policies(false),
        (
            ProviderPolicy::Explicit(ProviderKind::Cpu),
            Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
        ),
        "running, the indexing session takes the measured pack"
    );
    assert_eq!(
        decision.session_policies(true),
        (
            ProviderPolicy::Explicit(ProviderKind::Cpu),
            Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
        ),
        "paused, indexing keeps a CPU placeholder and never the pack"
    );

    // The pack wins the query workload here; paused, only the query session may
    // be on it, so the split load keeps indexing on the CPU placeholder.
    let mut pack_query = mixed_webgpu_table();
    pack_query.records[1].metric = WorkloadMetric::QueryLatency {
        p50_us: 500,
        p95_us: 750,
    };
    let pack_query_decision = decide(
        &switch_on(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &pack_query,
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        pack_query_decision.policy,
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
        "query stays on the measured pack"
    );
    assert_eq!(
        pack_query_decision.session_policies(true),
        (
            ProviderPolicy::Explicit(ProviderKind::WebGpu),
            Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
        ),
        "a paused pack query never drags its indexing session onto the pack"
    );
}

// SPEC-0012-R56: a speed test run while paused takes effect on resume. The
// selection is not hidden by the pause (the diagnostics show the measured
// winner), and the resumed session carries the measured provider, so no restart
// is needed.
#[test]
fn paused_speed_test_followed_by_resume_uses_measured_webgpu_for_indexing() {
    let measured = decide(
        &switch_on(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    // While paused the indexing workload is still selected and reported.
    let indexing = measured
        .selections
        .iter()
        .find(|(workload, _)| *workload == Workload::Indexing)
        .map(|(_, selection)| selection.chosen)
        .expect("the paused decision still selects indexing");
    assert_eq!(indexing, webgpu(), "the measurement says the pack wins");
    assert_eq!(
        measured.session_policies(true).1,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu)),
        "but the paused indexing session is only a CPU placeholder"
    );

    // Resuming asks the same decision for its running policies; this is what the
    // rebuilt session takes, with no new measurement and no restart.
    let (_, resumed) = measured.session_policies(false);
    assert_eq!(
        resumed,
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        "the resumed session serves indexing on the measured pack"
    );

    // A decision made while paused is identical: the pause never enters the
    // measurement or the selection.
    assert_eq!(measured.selections.len(), 2);
    assert!(
        !measured
            .refusals
            .iter()
            .any(|(_, _, reason)| *reason == ProviderRefusal::NotMeasured),
        "a measurement exists, so nothing is refused for want of one: {:?}",
        measured.refusals
    );
}

// ADR-0061: medians that differ by more than the threshold are still a tie when
// their interquartile spans overlap, and CPU keeps a tie (P1).
#[test]
fn auto_treats_overlapping_iqrs_as_a_cpu_tie() {
    let mut table = faster_table();
    // Every record gets the same wide span, so no two providers can be told
    // apart whatever their medians are.
    for record in &mut table.records {
        record.spread = Some(MetricSpread {
            p25: 10.0,
            p75: 1_000_000.0,
        });
    }
    let decision = decide(
        &ProviderSettings::default(),
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &table,
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::Cpu),
        "overlapping spreads are a tie, and CPU keeps it"
    );
    assert!(
        decision
            .refusals
            .iter()
            .any(|(_, provider, reason)| *provider == npu()
                && *reason == ProviderRefusal::NotFasterThanCpu),
        "the tie is reported as not faster than CPU: {:?}",
        decision.refusals
    );
}

// ADR-0061: a record without a spread (written before spreads were measured) is
// judged by the improvement threshold alone.
#[test]
fn record_without_spread_is_judged_by_threshold_only() {
    let mut table = faster_table();
    for record in &mut table.records {
        record.spread = None;
    }
    let decision = decide(
        &ProviderSettings::default(),
        ProviderPolicy::Auto,
        &cpu_profile(),
        &measured_npu(),
        &table,
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        "without a spread the measured improvement alone decides"
    );
    assert!(
        !decision
            .refusals
            .iter()
            .any(|(_, _, reason)| *reason == ProviderRefusal::NotFasterThanCpu),
        "nothing is a tie without spreads: {:?}",
        decision.refusals
    );
}

// SPEC-0012-R11: diagnostics are bounded, newest kept, oldest dropped.
#[test]
fn provider_diagnostics_are_bounded() {
    let log = ProviderEvents::default();
    for index in 0..MAX_RETAINED_PROVIDER_EVENTS + 5 {
        log.emit(ProviderEvent::CompiledCacheMiss {
            provider: npu(),
            variant_id: format!("variant-{index}"),
        });
    }
    let diagnostics = log.diagnostics();
    assert_eq!(diagnostics.events.len(), MAX_RETAINED_PROVIDER_EVENTS);
    match &diagnostics.events[0] {
        ProviderEvent::CompiledCacheMiss { variant_id, .. } => {
            assert_eq!(variant_id, "variant-5", "the oldest events were dropped");
        }
        other => panic!("unexpected first event: {other:?}"),
    }
    match diagnostics.events.last() {
        Some(ProviderEvent::CompiledCacheMiss { variant_id, .. }) => {
            assert_eq!(variant_id, "variant-260");
        }
        other => panic!("unexpected last event: {other:?}"),
    }
}

// SPEC-0012-R11, R29: engine-emitted events stay free of paths and content.
#[test]
fn engine_events_carry_no_paths_or_content() {
    let log = ProviderEvents::default();
    log.emit_all(refusal_events(
        &[(Workload::Indexing, npu(), ProviderRefusal::PowerPolicy)],
        "embed/model",
        "r1",
        "text",
    ));
    let json = serde_json::to_string(&log.diagnostics()).expect("serialize diagnostics");
    for banned in ["C:\\", "/home/", "\\\\?\\", "Documents", "Users"] {
        assert!(
            !json.contains(banned),
            "diagnostics leaked {banned}: {json}"
        );
    }
}

fn webgpu() -> ProviderId {
    ProviderId {
        kind: ProviderKind::WebGpu,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

fn measured_webgpu() -> Vec<ProviderAvailability> {
    vec![
        availability(webgpu(), ProviderState::Provisioned),
        availability(ProviderId::cpu(), ProviderState::Loaded),
    ]
}

fn refused_webgpu(reason: ProviderRefusal) -> Vec<ProviderAvailability> {
    vec![
        availability(webgpu(), ProviderState::Refused(reason)),
        availability(ProviderId::cpu(), ProviderState::Loaded),
    ]
}

/// Batch-1 query against CPU, and indexing throughput in the same direction:
/// the pack is slower per query and faster per passage, which is the measured
/// reality ADR-0025 exists for.
fn mixed_webgpu_table() -> MeasurementTable {
    MeasurementTable {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        records: vec![
            record(
                ProviderId::cpu(),
                Workload::Query,
                WorkloadMetric::QueryLatency {
                    p50_us: 2_000,
                    p95_us: 3_000,
                },
                EnergySample::unavailable(),
            ),
            record(
                webgpu(),
                Workload::Query,
                WorkloadMetric::QueryLatency {
                    p50_us: 8_000,
                    p95_us: 12_000,
                },
                EnergySample::measured(60),
            ),
            record(
                ProviderId::cpu(),
                Workload::Indexing,
                WorkloadMetric::IndexingThroughput {
                    items_per_second: 100.0,
                },
                EnergySample::unavailable(),
            ),
            record(
                webgpu(),
                Workload::Indexing,
                WorkloadMetric::IndexingThroughput {
                    items_per_second: 500.0,
                },
                EnergySample::measured(140),
            ),
        ],
        ..MeasurementTable::empty()
    }
}

// SPEC-0012-R52
#[test]
fn auto_selects_cpu_for_query_and_webgpu_for_indexing_when_measurements_diverge() {
    let decision = decide(
        &ProviderSettings {
            use_gpu_for_background_indexing: true,
            ..ProviderSettings::default()
        },
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
    assert_eq!(
        decision.indexing_policy,
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
    );
}

// SPEC-0012-R52
#[test]
fn battery_policy_keeps_indexing_on_cpu_without_blocking_query_provider() {
    let mut table = mixed_webgpu_table();
    table.records[1].metric = WorkloadMetric::QueryLatency {
        p50_us: 500,
        p95_us: 750,
    };
    let decision = decide(
        &ProviderSettings {
            use_gpu_for_background_indexing: true,
            ..ProviderSettings::default()
        },
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Battery),
        &measured_webgpu(),
        &table,
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::WebGpu)
    );
    assert_eq!(
        decision.indexing_policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
    );
}

// SPEC-0012-R43, R4: `Auto` has no GPU-first order. When the pack's measured
// batch-1 query latency is worse than CPU, the query workload keeps CPU even
// though the same provider is faster for indexing, and the refusal says why.
#[test]
fn auto_keeps_cpu_for_query_when_webgpu_is_slower_on_batch1() {
    let settings = switch_on();
    let providers = measured_webgpu();
    let decision = decide(
        &settings,
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &providers,
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    let query = decision
        .selections
        .iter()
        .find(|(workload, _)| *workload == Workload::Query)
        .map(|(_, selection)| selection)
        .expect("the query workload was evaluated");
    assert_eq!(
        query.chosen,
        ProviderId::cpu(),
        "a slower batch-1 query must not move off CPU"
    );
    assert!(
        query
            .refused
            .iter()
            .any(|(id, reason)| *id == webgpu() && *reason == ProviderRefusal::NotFasterThanCpu),
        "the refusal records why the pack is not used for queries"
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));

    // The same table does select the pack for the workload it is faster at.
    let indexing = decision
        .selections
        .iter()
        .find(|(workload, _)| *workload == Workload::Indexing)
        .map(|(_, selection)| selection)
        .expect("the indexing workload was evaluated");
    assert_eq!(
        indexing.chosen,
        webgpu(),
        "measured-faster indexing is offered the pack"
    );

    // A table whose batch-1 query is faster selects WebGPU for both.
    let mut faster = mixed_webgpu_table();
    faster.records[1].metric = WorkloadMetric::QueryLatency {
        p50_us: 1_000,
        p95_us: 1_500,
    };
    let selected = decide(
        &settings,
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &providers,
        &faster,
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        selected.policy,
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
        "a measured-faster provider is selected per workload"
    );
}

// SPEC-0012-R43, R7, R8: an explicit WebGPU request — the `Backend::WebGpu`
// selector or `providers.policy = webgpu` — targets WebGPU and is handed to
// `seeky-infer` unchanged, which owns the attempt and the CPU fallback. With
// no pack or no supported GPU the engine's `Auto` answer is CPU with a
// reported refusal, never a failed search.
#[test]
fn explicit_webgpu_and_backend_webgpu_resolve_to_webgpu_with_cpu_fallback() {
    assert_eq!(
        backend_policy(Backend::WebGpu),
        ProviderPolicy::Explicit(ProviderKind::WebGpu)
    );
    assert_eq!(
        parse_policy("webgpu"),
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
    );
    assert_eq!(
        parse_policy("gpu"),
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
    );
    assert_eq!(
        policy_setting(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        "webgpu"
    );

    // The stored policy wins over the v1 selector, and both reach the decision.
    let explicit = settings_with(&[
        (KEY_POLICY, "webgpu"),
        (KEY_USE_GPU_FOR_BACKGROUND_INDEXING, "true"),
    ]);
    for backend in [Backend::Auto, Backend::Cpu, Backend::WebGpu] {
        assert_eq!(
            explicit.policy_for(backend),
            ProviderPolicy::Explicit(ProviderKind::WebGpu)
        );
    }
    for (providers, label) in [
        (measured_webgpu(), "measured"),
        (
            refused_webgpu(ProviderRefusal::NotProvisioned),
            "not provisioned",
        ),
        (refused_webgpu(ProviderRefusal::NotPresent), "no usable GPU"),
    ] {
        for workloads in [
            ComponentWorkloads::QueryAndIndexing,
            ComponentWorkloads::QueryOnly,
            ComponentWorkloads::IndexingOnly,
        ] {
            let decision = decide(
                &explicit,
                ProviderPolicy::Explicit(ProviderKind::WebGpu),
                &profile(vec![discrete_intel()], PowerState::Ac),
                &providers,
                &mixed_webgpu_table(),
                GovernorHint::default(),
                workloads,
            );
            assert_eq!(
                decision.indexing_policy.unwrap_or(decision.policy),
                ProviderPolicy::Explicit(ProviderKind::WebGpu),
                "an explicit request reaches `seeky-infer` with {label}"
            );
            assert!(
                decision.refusals.is_empty(),
                "`seeky-infer` reports an explicit request's fallback, not the engine"
            );
        }
    }

    // Under `Auto` the same refusals keep the component on CPU and are
    // reported, so the diagnostics explain the CPU answer.
    let decision = decide(
        &ProviderSettings::default(),
        ProviderPolicy::Auto,
        &profile(vec![discrete_intel()], PowerState::Ac),
        &refused_webgpu(ProviderRefusal::NotProvisioned),
        &mixed_webgpu_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(decision.policy, ProviderPolicy::Explicit(ProviderKind::Cpu));
    assert!(
        decision
            .refusals
            .iter()
            .any(|(_, id, reason)| *id == webgpu() && *reason == ProviderRefusal::NotProvisioned)
    );
}

fn decide_explicit_webgpu(
    settings: &ProviderSettings,
    table: &MeasurementTable,
    workloads: ComponentWorkloads,
) -> (ProviderPolicy, Option<ProviderPolicy>) {
    let decision = decide(
        settings,
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
        &profile(vec![discrete_intel()], PowerState::Ac),
        &measured_webgpu(),
        table,
        GovernorHint::default(),
        workloads,
    );
    decision.session_policies(false)
}

/// The mixed table with the batch-1 latency of the GPU replaced.
fn table_with_webgpu_query(p50_us: u64) -> MeasurementTable {
    let mut table = mixed_webgpu_table();
    table.records[1].metric = WorkloadMetric::QueryLatency {
        p50_us,
        p95_us: p50_us,
    };
    table
}

// SPEC-0012-R69
#[test]
fn explicit_accelerator_searches_on_a_faster_cpu() {
    let cpu = ProviderPolicy::Explicit(ProviderKind::Cpu);
    let gpu = ProviderPolicy::Explicit(ProviderKind::WebGpu);
    let settings = switch_on();
    for webgpu_us in [8_000, 2_000] {
        assert_eq!(
            decide_explicit_webgpu(
                &settings,
                &table_with_webgpu_query(webgpu_us),
                ComponentWorkloads::QueryAndIndexing
            ),
            (cpu, Some(gpu)),
            "the CPU takes 2,000 us"
        );
    }
    // The other components follow the setting (R8).
    for workloads in [
        ComponentWorkloads::QueryOnly,
        ComponentWorkloads::IndexingOnly,
    ] {
        assert_eq!(
            decide_explicit_webgpu(&settings, &mixed_webgpu_table(), workloads),
            (gpu, None)
        );
    }
}

// SPEC-0012-R70: only then can a restart bring an accelerator back.
#[test]
fn a_decision_for_the_cpu_asks_for_no_accelerator() {
    let cpu = ProviderPolicy::Explicit(ProviderKind::Cpu);
    let gpu = ProviderPolicy::Explicit(ProviderKind::WebGpu);
    for (policy, indexing_policy, asks) in [
        (cpu, None, false),
        (cpu, Some(cpu), false),
        (cpu, Some(gpu), true),
        (gpu, Some(cpu), true),
        (gpu, None, true),
    ] {
        let decision = SessionDecision {
            policy,
            indexing_policy,
            selections: Vec::new(),
            refusals: Vec::new(),
        };
        assert_eq!(
            decision.asks_accelerator(),
            asks,
            "{policy:?} {indexing_policy:?}"
        );
    }
}

// SPEC-0012-R69
#[test]
fn explicit_accelerator_without_records_serves_both() {
    let both = (ProviderPolicy::Explicit(ProviderKind::WebGpu), None);
    let settings = switch_on();
    let mut without_cpu = mixed_webgpu_table();
    without_cpu.records.remove(0);
    let mut other_driver = mixed_webgpu_table();
    other_driver.records[1].driver_version = Some("1.0".to_string());
    for (label, table) in [
        ("no record", MeasurementTable::empty()),
        ("no record of the CPU", without_cpu),
        ("a record of another driver", other_driver),
        ("a faster accelerator", table_with_webgpu_query(1_999)),
    ] {
        assert_eq!(
            decide_explicit_webgpu(&settings, &table, ComponentWorkloads::QueryAndIndexing),
            both,
            "{label}"
        );
    }
    let opted_out = ProviderSettings {
        measure_on_first_use: false,
        ..settings
    };
    assert_eq!(
        decide_explicit_webgpu(
            &opted_out,
            &mixed_webgpu_table(),
            ComponentWorkloads::QueryAndIndexing
        ),
        both,
        "measuring is off"
    );
}

// ADR-0038 decisions 1 and 3: 1.0 offers no NPU, but an explicit NPU request
// still parses and still reaches a typed refusal instead of a silent CPU swap
// (SPEC-0012-R8, §5.9). Settings hides the option; the engine keeps the alias.
#[test]
fn explicit_npu_request_keeps_a_typed_refusal() {
    assert_eq!(
        parse_policy("npu"),
        Some(ProviderPolicy::Explicit(ProviderKind::OpenVino))
    );
    assert_eq!(
        backend_policy(Backend::Npu),
        ProviderPolicy::Explicit(ProviderKind::OpenVino)
    );
    let settings = settings_with(&[(KEY_POLICY, "npu")]);
    let decision = decide(
        &settings,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        &cpu_profile(),
        &measured_npu(),
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        decision.policy,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        "`seeky-infer` receives the request and refuses it with a typed error"
    );
    // Nothing selects an NPU on its own in 1.0: the runtime registers a loader
    // for WebGPU and CPU only, so the availability `Auto` reads names no NPU
    // and the answer is CPU even with a faster NPU table (ADR-0038 decision 1).
    let installed = cpu_only_availability();
    assert_eq!(
        installed
            .iter()
            .filter(|entry| entry.id.kind != ProviderKind::Cpu)
            .count(),
        0,
        "1.0 provisions no NPU execution provider"
    );
    let auto = decide(
        &ProviderSettings::default(),
        ProviderPolicy::Auto,
        &cpu_profile(),
        &installed,
        &faster_table(),
        GovernorHint::default(),
        ComponentWorkloads::QueryAndIndexing,
    );
    assert_eq!(
        auto.policy,
        ProviderPolicy::Explicit(ProviderKind::Cpu),
        "`Auto` stays CPU-only in 1.0 (ADR-0038 decision 1)"
    );
}

fn integrated_intel() -> GpuInfo {
    GpuInfo {
        is_discrete: false,
        ..discrete_intel()
    }
}

/// The card answers a search and fills the index faster than the CPU.
fn faster_webgpu_table() -> MeasurementTable {
    table_with_webgpu_query(500)
}

/// What one load would use for indexing.
fn indexing_of(decision: &SessionDecision) -> ProviderPolicy {
    decision.indexing_policy.unwrap_or(decision.policy)
}

// SPEC-0012-R8, R9, ADR-0125 decision 4
#[test]
fn default_mode_leaves_the_dedicated_card_alone() {
    let cpu = ProviderPolicy::Explicit(ProviderKind::Cpu);
    let card = ProviderPolicy::Explicit(ProviderKind::WebGpu);
    let full_speed = GovernorHint {
        allow_discrete_gpu: true,
        ..GovernorHint::default()
    };
    let refusal = [(Workload::Indexing, webgpu(), ProviderRefusal::PowerPolicy)];
    for requested in [ProviderPolicy::Auto, card, backend_policy(Backend::WebGpu)] {
        let load = |gpu: GpuInfo, governor, workloads| {
            decide(
                &ProviderSettings::default(),
                requested,
                &profile(vec![gpu], PowerState::Ac),
                &measured_webgpu(),
                &faster_webgpu_table(),
                governor,
                workloads,
            )
        };
        let default = GovernorHint::default();

        // A pack that cannot serve is not a matter of power: `seeky-infer`
        // still gets the explicit request and reports why it fell back (R8).
        if requested != ProviderPolicy::Auto {
            let absent = decide(
                &ProviderSettings::default(),
                requested,
                &profile(vec![discrete_intel()], PowerState::Ac),
                &refused_webgpu(ProviderRefusal::NotProvisioned),
                &faster_webgpu_table(),
                default,
                ComponentWorkloads::IndexingOnly,
            );
            assert_eq!(absent.policy, card);
            assert!(absent.refusals.is_empty());
        }

        let text = load(
            discrete_intel(),
            default,
            ComponentWorkloads::QueryAndIndexing,
        );
        assert_eq!(text.policy, card, "a search still uses the card");
        assert_eq!(text.indexing_policy, Some(cpu), "{requested:?}");
        assert_eq!(text.refusals, refusal, "{requested:?}");

        let ocr = load(discrete_intel(), default, ComponentWorkloads::IndexingOnly);
        assert_eq!(ocr.policy, cpu, "{requested:?}");
        assert_eq!(ocr.indexing_policy, Some(cpu), "{requested:?}");
        assert_eq!(ocr.refusals, refusal, "{requested:?}");
        assert!(
            !ocr.asks_accelerator(),
            "no sign that the CPU replaces the GPU"
        );

        for workloads in [
            ComponentWorkloads::QueryAndIndexing,
            ComponentWorkloads::IndexingOnly,
        ] {
            for decision in [
                load(discrete_intel(), full_speed, workloads),
                load(integrated_intel(), default, workloads),
            ] {
                assert_eq!(indexing_of(&decision), card, "{requested:?}");
                assert!(decision.refusals.is_empty(), "{requested:?}");
            }
        }
    }
}

// SPEC-0012-R9
#[test]
fn a_stored_switch_is_kept() {
    let switch = |pairs: &[(&str, &str)]| settings_with(pairs).use_gpu_for_background_indexing;
    assert!(switch(&[(KEY_USE_GPU_FOR_BACKGROUND_INDEXING, "true")]));
    assert!(!switch(&[(KEY_USE_GPU_FOR_BACKGROUND_INDEXING, "false")]));
    assert!(!switch(&[]), "off unless the user turned it on");
}

/// What text and OCR would index with in the default mode on a computer with a
/// dedicated card, under `Auto` and under an explicit WebGPU.
fn default_mode_indexing(enabled: bool, power: PowerState) -> Vec<ProviderPolicy> {
    let settings = ProviderSettings {
        use_gpu_for_background_indexing: enabled,
        ..ProviderSettings::default()
    };
    let mut policies = Vec::new();
    for requested in [
        ProviderPolicy::Auto,
        ProviderPolicy::Explicit(ProviderKind::WebGpu),
    ] {
        for workloads in [
            ComponentWorkloads::QueryAndIndexing,
            ComponentWorkloads::IndexingOnly,
        ] {
            let decision = decide(
                &settings,
                requested,
                &profile(vec![discrete_intel()], power),
                &measured_webgpu(),
                &faster_webgpu_table(),
                GovernorHint::default(),
                workloads,
            );
            policies.push(indexing_of(&decision));
        }
    }
    policies
}

// SPEC-0012-R9
#[test]
fn webgpu_pack_allows_gpu_for_indexing_on_ac_when_enabled() {
    let card = ProviderPolicy::Explicit(ProviderKind::WebGpu);
    assert_eq!(default_mode_indexing(true, PowerState::Ac), [card; 4]);
}

// SPEC-0012-R9
#[test]
fn webgpu_pack_refuses_gpu_for_indexing_on_battery_in_default_mode() {
    let cpu = ProviderPolicy::Explicit(ProviderKind::Cpu);
    assert_eq!(default_mode_indexing(true, PowerState::Battery), [cpu; 4]);
}

// SPEC-0012-R9
#[test]
fn webgpu_pack_refuses_gpu_for_indexing_when_setting_off() {
    let cpu = ProviderPolicy::Explicit(ProviderKind::Cpu);
    assert_eq!(default_mode_indexing(false, PowerState::Ac), [cpu; 4]);
}

// SPEC-0012-R9, ADR-0125 decision 4: the rule is about the card that WebGPU
// would use, and the user may have chosen the integrated one.
#[test]
fn a_chosen_integrated_adapter_is_not_a_dedicated_card() {
    let integrated = integrated_intel();
    let both = profile(vec![discrete_intel(), integrated_intel()], PowerState::Ac);
    let load = |chosen_gpu| {
        let runtime = ProviderRuntime {
            profile: Some(&both),
            availability: &measured_webgpu(),
            measurements: &faster_webgpu_table(),
            governor: GovernorHint::default(),
            chosen_gpu,
        };
        indexing_of(&session_decision(
            &runtime,
            &ProviderSettings::default(),
            ProviderPolicy::Explicit(ProviderKind::WebGpu),
            "r1",
            "fp32-cpu",
            ComponentWorkloads::IndexingOnly,
        ))
    };
    assert_eq!(load(None), ProviderPolicy::Explicit(ProviderKind::Cpu));
    assert_eq!(
        load(Some(&integrated)),
        ProviderPolicy::Explicit(ProviderKind::WebGpu)
    );
}
