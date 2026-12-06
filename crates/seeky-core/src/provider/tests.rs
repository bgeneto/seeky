//! Tests for the provider types, the selection policy, and the diagnostics
//! envelope (SPEC-0012 §6.1).

use super::*;
use crate::infer::{EpSupplier, ProviderKind, ProviderPolicy, Workload};
use std::collections::HashSet;

const REVISION: &str = "2026.11.r1";
const VARIANT: &str = "int8-openvino";

fn provider(kind: ProviderKind, device_index: u8, state: ProviderState) -> ProviderAvailability {
    ProviderAvailability {
        id: ProviderId {
            kind,
            supplier: EpSupplier::Native,
            device_index,
        },
        state,
        driver_version: Some("32.0.100.3717".to_string()),
        library_bytes: 4096,
    }
}

fn measurement(
    kind: ProviderKind,
    device_index: u8,
    workload: Workload,
    metric: WorkloadMetric,
    energy: EnergySample,
) -> WorkloadMeasurement {
    WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        provider: ProviderId {
            kind,
            supplier: EpSupplier::Native,
            device_index,
        },
        workload,
        model_revision: REVISION.to_string(),
        variant_id: VARIANT.to_string(),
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

fn query_latency(p50_us: u64) -> WorkloadMetric {
    WorkloadMetric::QueryLatency {
        p50_us,
        p95_us: p50_us * 2,
    }
}

fn indexing_throughput(items_per_second: f64) -> WorkloadMetric {
    WorkloadMetric::IndexingThroughput { items_per_second }
}

struct Fixture {
    providers: Vec<ProviderAvailability>,
    table: MeasurementTable,
}

impl Fixture {
    fn new() -> Self {
        Self {
            providers: vec![provider(ProviderKind::Cpu, 0, ProviderState::Measured)],
            table: MeasurementTable::empty(),
        }
    }

    fn with(mut self, availability: ProviderAvailability) -> Self {
        self.providers.push(availability);
        self
    }

    fn measured(mut self, record: WorkloadMeasurement) -> Self {
        self.table.records.push(record);
        self
    }

    fn select(
        &self,
        workload: Workload,
        policy: ProviderPolicy,
        power: PowerState,
        governor: GovernorHint,
    ) -> Selection {
        select_provider(&SelectionInputs {
            model_revision: REVISION,
            variant_id: VARIANT,
            workload,
            providers: &self.providers,
            measurements: &self.table,
            power,
            governor,
            policy,
            use_gpu_for_background_indexing: true,
            min_improvement: 0.10,
        })
    }
}

fn npu() -> ProviderId {
    ProviderId {
        kind: ProviderKind::OpenVino,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

// SPEC-0012-R1
#[test]
fn provider_id_is_ordered_and_hashable() {
    let mut set = HashSet::new();
    let a = ProviderId {
        kind: ProviderKind::OpenVino,
        supplier: EpSupplier::Native,
        device_index: 0,
    };
    let b = ProviderId {
        kind: ProviderKind::OpenVino,
        supplier: EpSupplier::WindowsMl,
        device_index: 0,
    };
    let c = ProviderId {
        kind: ProviderKind::OpenVino,
        supplier: EpSupplier::Native,
        device_index: 1,
    };
    assert!(set.insert(a));
    assert!(!set.insert(a), "equal identities hash equally");
    assert!(a < b, "ordering is stable for sorting");
    assert!(c < b, "supplier orders before the device index");
    assert_eq!(a.label(), "openvino/native/0");
    assert_eq!(ProviderId::cpu().label(), "cpu/native/0");
    assert_eq!(ProviderId::cpu().kind, ProviderKind::Cpu);
}

// SPEC-0012-R1
#[test]
fn provider_refusal_is_ordered_and_hashable() {
    let mut set = HashSet::new();
    for refusal in [
        ProviderRefusal::NotProvisioned,
        ProviderRefusal::NotPresent,
        ProviderRefusal::DriverUnsupported,
        ProviderRefusal::ParityFailed,
        ProviderRefusal::BudgetExceeded,
        ProviderRefusal::NotFasterThanCpu,
        ProviderRefusal::PowerPolicy,
        ProviderRefusal::LoadFailed,
        ProviderRefusal::LicenceRefused,
        ProviderRefusal::NotMeasured,
        ProviderRefusal::WorkloadSplit,
    ] {
        assert!(set.insert(refusal), "{refusal:?} is distinct");
    }
    assert_eq!(set.len(), 11);
}

fn profile(power: PowerState, gpus: Vec<GpuInfo>, npus: Vec<NpuInfo>) -> HardwareProfile {
    HardwareProfile {
        os: Os::Windows,
        arch: Arch::X86_64,
        cpu: CpuInfo {
            isa: crate::provision::CpuIsaLevel::Avx2,
            physical_cores: 8,
            logical_cores: 16,
        },
        npus,
        gpus,
        power,
        probed: ProbeCompleteness::Complete,
    }
}

// SPEC-0012-R3
#[test]
fn hardware_profile_reports_partial_probes() {
    let partial = HardwareProfile {
        probed: ProbeCompleteness::Partial {
            missing: vec![ProbeField::Npu, ProbeField::Power],
        },
        power: PowerState::Unknown,
        ..profile(PowerState::Unknown, Vec::new(), Vec::new())
    };
    assert!(!partial.probed.is_complete());
    assert_eq!(
        partial.probed.missing(),
        &[ProbeField::Npu, ProbeField::Power]
    );
    assert!(partial.discrete_gpu().is_none());
    assert!(!partial.has_discrete_gpu());

    let complete = profile(
        PowerState::Battery,
        vec![GpuInfo {
            vendor: GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 1,
            device_name: None,
            driver_version: None,
        }],
        vec![NpuInfo {
            vendor: NpuVendor::Intel,
            device_name: "Intel AI Boost".to_string(),
            driver_version: Some("32.0.100.3717".to_string()),
            device_index: 0,
        }],
    );
    assert!(complete.probed.is_complete());
    assert_eq!(complete.probed.missing(), &[] as &[ProbeField]);
    assert!(complete.has_discrete_gpu());
    assert_eq!(
        complete.discrete_gpu().map(|gpu| gpu.vendor),
        Some(GpuVendor::Nvidia)
    );
    assert_eq!(complete.npus.len(), 1);
    assert_eq!(complete.power, PowerState::Battery);
}

// SPEC-0012-R4
#[test]
fn auto_is_cpu_only_without_measurements() {
    let fixture = Fixture::new().with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible));
    let selection = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(selection.chosen, ProviderId::cpu());
    // SPEC-0012-R48: never measured is reported as such, not as slower.
    assert!(
        selection
            .refused
            .contains(&(npu(), ProviderRefusal::NotMeasured))
    );
}

fn webgpu_selection(cpu_us: Option<u64>, webgpu_us: Option<u64>) -> Selection {
    let mut fixture =
        Fixture::new().with(provider(ProviderKind::WebGpu, 0, ProviderState::Eligible));
    if let Some(us) = cpu_us {
        fixture = fixture.measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(us),
            EnergySample::unavailable(),
        ));
    }
    if let Some(us) = webgpu_us {
        fixture = fixture.measured(measurement(
            ProviderKind::WebGpu,
            0,
            Workload::Query,
            query_latency(us),
            EnergySample::unavailable(),
        ));
    }
    fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    )
}

fn webgpu_id() -> ProviderId {
    ProviderId {
        kind: ProviderKind::WebGpu,
        supplier: EpSupplier::Native,
        device_index: 0,
    }
}

// SPEC-0012-R48
#[test]
fn unmeasured_accelerator_is_refused_as_not_measured() {
    let selection = webgpu_selection(Some(10_000), None);
    assert_eq!(selection.chosen, ProviderId::cpu());
    assert_eq!(
        selection.refused,
        vec![(webgpu_id(), ProviderRefusal::NotMeasured)]
    );
}

// SPEC-0012-R48
#[test]
fn missing_cpu_baseline_is_refused_as_not_measured() {
    let selection = webgpu_selection(None, Some(1_000));
    assert_eq!(selection.chosen, ProviderId::cpu());
    assert_eq!(
        selection.refused,
        vec![(webgpu_id(), ProviderRefusal::NotMeasured)]
    );
}

// SPEC-0012-R48
#[test]
fn slower_measured_accelerator_is_refused_as_not_faster() {
    let selection = webgpu_selection(Some(874), Some(3_238));
    assert_eq!(selection.chosen, ProviderId::cpu());
    assert_eq!(
        selection.refused,
        vec![(webgpu_id(), ProviderRefusal::NotFasterThanCpu)]
    );
}

// SPEC-0012-R4
#[test]
fn auto_selection_is_per_workload() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::measured(500),
        ))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Indexing,
            indexing_throughput(100.0),
            EnergySample::measured(500),
        ))
        // The NPU wins on query latency but loses on indexing throughput.
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Query,
            query_latency(2_000),
            EnergySample::measured(900),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Indexing,
            indexing_throughput(105.0),
            EnergySample::measured(400),
        ));
    let query = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(query.chosen, npu(), "query takes the faster provider");
    let indexing = fixture.select(
        Workload::Indexing,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(
        indexing.chosen,
        ProviderId::cpu(),
        "indexing takes CPU: +5% is below the 10% floor"
    );
}

// SPEC-0012-R4, R14
#[test]
fn auto_never_selects_a_slower_provider_than_cpu() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    for _ in 0..64 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let cpu_latency = 1_000 + state % 9_000;
        let npu_latency = 1_000 + (state >> 17) % 9_000;
        let fixture = Fixture::new()
            .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
            .measured(measurement(
                ProviderKind::Cpu,
                0,
                Workload::Query,
                query_latency(cpu_latency),
                EnergySample::unavailable(),
            ))
            .measured(measurement(
                ProviderKind::OpenVino,
                0,
                Workload::Query,
                query_latency(npu_latency),
                EnergySample::unavailable(),
            ));
        let selection = fixture.select(
            Workload::Query,
            ProviderPolicy::Auto,
            PowerState::Ac,
            GovernorHint::default(),
        );
        // 10% of the CPU latency is the floor: below it, CPU stays.
        let improvement = (cpu_latency as f64 - npu_latency as f64) / cpu_latency as f64;
        let expected = if improvement >= 0.10 {
            npu()
        } else {
            ProviderId::cpu()
        };
        assert_eq!(
            selection.chosen, expected,
            "cpu {cpu_latency}us vs {npu_latency}us"
        );
    }
}

// SPEC-0012-R14
#[test]
fn selection_is_total_and_deterministic() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .with(provider(ProviderKind::Qnn, 0, ProviderState::Measured))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::measured(500),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Query,
            query_latency(5_000),
            EnergySample::measured(500),
        ))
        .measured(measurement(
            ProviderKind::Qnn,
            0,
            Workload::Query,
            query_latency(5_000),
            EnergySample::measured(500),
        ));
    let first = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    for _ in 0..16 {
        let again = fixture.select(
            Workload::Query,
            ProviderPolicy::Auto,
            PowerState::Ac,
            GovernorHint::default(),
        );
        assert_eq!(first, again, "repeated evaluation is identical");
    }
    // Equal metrics and equal energy: the lowest identity wins, never nothing.
    assert_eq!(first.chosen.kind, ProviderKind::OpenVino);
    assert_ne!(first.chosen, ProviderId::cpu());
}

// SPEC-0012-R14
#[test]
fn selection_never_panics_on_arbitrary_tables() {
    let kinds = [
        ProviderKind::Cpu,
        ProviderKind::OpenVino,
        ProviderKind::Qnn,
        ProviderKind::VitisAi,
        ProviderKind::CoreMl,
        ProviderKind::WebGpu,
    ];
    let states = [
        ProviderState::Detected,
        ProviderState::Provisioned,
        ProviderState::Loaded,
        ProviderState::ParityChecked,
        ProviderState::Measured,
        ProviderState::Eligible,
        ProviderState::Refused(ProviderRefusal::PowerPolicy),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..200 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let mut fixture = Fixture::new();
        let mut table = MeasurementTable::empty();
        for index in 0..(seed % 4) {
            let kind = kinds[(seed >> (index * 3)) as usize % kinds.len()];
            let state = states[(seed >> (index * 5)) as usize % states.len()].clone();
            fixture.providers.push(provider(kind, index as u8, state));
            let workload = if seed & (1 << index) == 0 {
                Workload::Query
            } else {
                Workload::Indexing
            };
            let metric = if workload == Workload::Query {
                query_latency((seed >> index) % 5_000 + 1)
            } else {
                indexing_throughput(((seed >> index) % 500) as f64 + 0.5)
            };
            table.records.push(measurement(
                kind,
                index as u8,
                workload,
                metric,
                EnergySample::unavailable(),
            ));
            table.records.push(measurement(
                kind,
                index as u8,
                if workload == Workload::Query {
                    Workload::Indexing
                } else {
                    Workload::Query
                },
                if workload == Workload::Query {
                    indexing_throughput(1.0)
                } else {
                    query_latency(1)
                },
                EnergySample::unavailable(),
            ));
        }
        fixture.table = table;
        for policy in [
            ProviderPolicy::Auto,
            ProviderPolicy::Explicit(ProviderKind::Cpu),
            ProviderPolicy::Explicit(ProviderKind::OpenVino),
            ProviderPolicy::Explicit(ProviderKind::WebGpu),
        ] {
            for power in [PowerState::Ac, PowerState::Battery, PowerState::Unknown] {
                for workload in [Workload::Query, Workload::Indexing] {
                    let selection =
                        fixture.select(workload, policy, power, GovernorHint::default());
                    // Total: a provider always comes back.
                    assert!(matches!(
                        selection.chosen.kind,
                        ProviderKind::Cpu
                            | ProviderKind::OpenVino
                            | ProviderKind::Qnn
                            | ProviderKind::VitisAi
                            | ProviderKind::CoreMl
                            | ProviderKind::WebGpu
                    ));
                }
            }
        }
    }
}

// SPEC-0012-R8
#[test]
fn default_policy_is_auto() {
    assert_eq!(
        crate::infer::SessionConfig::default().provider_policy,
        ProviderPolicy::Auto
    );
}

// SPEC-0012-R8
#[test]
fn explicit_provider_is_honoured() {
    let fixture = Fixture::new().with(provider(
        ProviderKind::OpenVino,
        0,
        ProviderState::Provisioned,
    ));
    let selection = fixture.select(
        Workload::Query,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(
        selection.chosen,
        npu(),
        "explicit wins without a measurement"
    );
}

// SPEC-0012-R8
#[test]
fn explicit_unavailable_provider_falls_back_to_cpu() {
    let fixture = Fixture::new().with(provider(ProviderKind::OpenVino, 0, ProviderState::Detected));
    let selection = fixture.select(
        Workload::Query,
        ProviderPolicy::Explicit(ProviderKind::OpenVino),
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(selection.chosen, ProviderId::cpu());
    assert!(
        selection
            .refused
            .contains(&(npu(), ProviderRefusal::NotProvisioned))
    );

    let absent = Fixture::new().select(
        Workload::Query,
        ProviderPolicy::Explicit(ProviderKind::Qnn),
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(absent.chosen, ProviderId::cpu());
}

// SPEC-0012-R8
#[test]
fn explicit_cpu_disables_every_accelerator() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::unavailable(),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Query,
            query_latency(1_000),
            EnergySample::unavailable(),
        ));
    let selection = fixture.select(
        Workload::Query,
        ProviderPolicy::Explicit(ProviderKind::Cpu),
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(selection.chosen, ProviderId::cpu());
    assert!(
        selection.refused.is_empty(),
        "explicit CPU considers no accelerator at all"
    );
}

// SPEC-0012-R9
#[test]
fn default_mode_never_selects_discrete_gpu_for_indexing() {
    let gpu = ProviderAvailability {
        id: ProviderId {
            kind: ProviderKind::OpenVino,
            supplier: EpSupplier::Native,
            device_index: 1,
        },
        state: ProviderState::Eligible,
        driver_version: None,
        library_bytes: 4096,
    };
    let fixture = Fixture {
        providers: vec![
            provider(ProviderKind::Cpu, 0, ProviderState::Measured),
            gpu.clone(),
        ],
        table: {
            let mut table = MeasurementTable::empty();
            table.records.push(measurement(
                ProviderKind::Cpu,
                0,
                Workload::Indexing,
                indexing_throughput(100.0),
                EnergySample::measured(100),
            ));
            table.records.push(measurement(
                ProviderKind::OpenVino,
                1,
                Workload::Indexing,
                indexing_throughput(900.0),
                EnergySample::measured(10),
            ));
            table
        },
    };
    let inputs = SelectionInputs {
        model_revision: REVISION,
        variant_id: VARIANT,
        workload: Workload::Indexing,
        providers: &fixture.providers,
        measurements: &fixture.table,
        power: PowerState::Ac,
        governor: GovernorHint::default(),
        policy: ProviderPolicy::Auto,
        // No pack / switch off: the default governor refuses the GPU. The
        // installed-pack + AC case is covered by the WebGPU test below.
        use_gpu_for_background_indexing: false,
        min_improvement: 0.10,
    };
    let selection = select_with(&inputs, |id| id.device_index == 1);
    assert_eq!(
        selection.chosen,
        ProviderId::cpu(),
        "a discrete GPU never indexes in the default mode"
    );
    assert!(
        selection
            .refused
            .contains(&(gpu.id, ProviderRefusal::PowerPolicy))
    );
    // Full-speed indexing may use it, on any power source (ADR-0025 item 3).
    let full_speed = select_with(
        &SelectionInputs {
            governor: GovernorHint {
                allow_discrete_gpu: true,
                ..GovernorHint::default()
            },
            ..inputs
        },
        |id| id.device_index == 1,
    );
    assert_eq!(full_speed.chosen, gpu.id);
}

// SPEC-0012-R9
#[test]
fn full_speed_may_select_discrete_gpu_for_indexing_on_battery() {
    let gpu = ProviderAvailability {
        id: ProviderId {
            kind: ProviderKind::OpenVino,
            supplier: EpSupplier::Native,
            device_index: 1,
        },
        state: ProviderState::Eligible,
        driver_version: None,
        library_bytes: 4096,
    };
    let mut table = MeasurementTable::empty();
    table.records.push(measurement(
        ProviderKind::Cpu,
        0,
        Workload::Indexing,
        indexing_throughput(100.0),
        EnergySample::measured(900),
    ));
    table.records.push(measurement(
        ProviderKind::OpenVino,
        1,
        Workload::Indexing,
        indexing_throughput(500.0),
        EnergySample::measured(800),
    ));
    let providers = vec![
        provider(ProviderKind::Cpu, 0, ProviderState::Measured),
        gpu.clone(),
    ];
    let inputs = SelectionInputs {
        model_revision: REVISION,
        variant_id: VARIANT,
        workload: Workload::Indexing,
        providers: &providers,
        measurements: &table,
        power: PowerState::Battery,
        governor: GovernorHint {
            allow_discrete_gpu: true,
            ..GovernorHint::default()
        },
        policy: ProviderPolicy::Auto,
        use_gpu_for_background_indexing: true,
        min_improvement: 0.10,
    };
    let selection = select_with(&inputs, |id| id.device_index == 1);
    assert_eq!(
        selection.chosen, gpu.id,
        "full-speed indexing may use a prepared discrete GPU, even on battery"
    );
}

// SPEC-0012-R9
#[test]
fn battery_prefers_lower_energy_provider_for_indexing() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .with(provider(ProviderKind::Qnn, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Indexing,
            indexing_throughput(100.0),
            EnergySample::measured(900),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Indexing,
            indexing_throughput(400.0),
            EnergySample::measured(300),
        ))
        .measured(measurement(
            ProviderKind::Qnn,
            0,
            Workload::Indexing,
            indexing_throughput(150.0),
            EnergySample::measured(100),
        ));
    let battery = fixture.select(
        Workload::Indexing,
        ProviderPolicy::Auto,
        PowerState::Battery,
        GovernorHint::default(),
    );
    assert_eq!(
        battery.chosen.kind,
        ProviderKind::Qnn,
        "on battery, the lowest measured energy wins over throughput"
    );
    let ac = fixture.select(
        Workload::Indexing,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(
        ac.chosen.kind,
        ProviderKind::OpenVino,
        "on AC, the fastest provider wins"
    );
}

// SPEC-0012-R9
#[test]
fn battery_prefers_cpu_over_an_unmeasured_energy_provider() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Indexing,
            indexing_throughput(100.0),
            EnergySample::measured(900),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Indexing,
            indexing_throughput(400.0),
            EnergySample::unavailable(),
        ));
    let battery = fixture.select(
        Workload::Indexing,
        ProviderPolicy::Auto,
        PowerState::Battery,
        GovernorHint::default(),
    );
    assert_eq!(
        battery.chosen,
        ProviderId::cpu(),
        "an unavailable energy sample is never preferred over a measured one"
    );
}

// SPEC-0012-R9
#[test]
fn query_selection_ignores_power_state() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::measured(10),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Query,
            query_latency(2_000),
            EnergySample::measured(900),
        ));
    let ac = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    let battery = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Battery,
        GovernorHint::default(),
    );
    assert_eq!(ac, battery);
    assert_eq!(ac.chosen, npu(), "query always takes the fastest provider");
}

// SPEC-0012-R14
#[test]
fn tie_prefers_lower_energy_then_cpu() {
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .with(provider(ProviderKind::Qnn, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::measured(100),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Query,
            query_latency(5_000),
            EnergySample::measured(300),
        ))
        .measured(measurement(
            ProviderKind::Qnn,
            0,
            Workload::Query,
            query_latency(5_000),
            EnergySample::measured(200),
        ));
    let selection = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(
        selection.chosen.kind,
        ProviderKind::Qnn,
        "equal metrics: lower energy wins"
    );

    // Equal metric and equal energy: CPU wins.
    let fixture = Fixture::new()
        .with(provider(ProviderKind::OpenVino, 0, ProviderState::Eligible))
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::unavailable(),
        ))
        .measured(measurement(
            ProviderKind::OpenVino,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::unavailable(),
        ));
    let selection = select_with(
        &SelectionInputs {
            model_revision: REVISION,
            variant_id: VARIANT,
            workload: Workload::Query,
            providers: &fixture.providers,
            measurements: &fixture.table,
            power: PowerState::Ac,
            governor: GovernorHint::default(),
            policy: ProviderPolicy::Auto,
            use_gpu_for_background_indexing: true,
            min_improvement: 0.0,
        },
        |_| false,
    );
    assert_eq!(selection.chosen, ProviderId::cpu());
}

// SPEC-0012-R4, R39
#[test]
fn auto_selects_webgpu_only_when_measured_faster_than_cpu() {
    let webgpu = provider(ProviderKind::WebGpu, 0, ProviderState::Eligible);
    let measured = Fixture::new()
        .with(webgpu.clone())
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::unavailable(),
        ))
        .measured(measurement(
            ProviderKind::WebGpu,
            0,
            Workload::Query,
            query_latency(1_000),
            EnergySample::unavailable(),
        ));
    let selection = measured.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(selection.chosen, webgpu.id, "10x faster is selected");

    // A provisioned provider without a measurement never leaves CPU.
    let unmeasured = Fixture::new().with(webgpu).measured(measurement(
        ProviderKind::Cpu,
        0,
        Workload::Query,
        query_latency(10_000),
        EnergySample::unavailable(),
    ));
    assert_eq!(
        unmeasured
            .select(
                Workload::Query,
                ProviderPolicy::Auto,
                PowerState::Ac,
                GovernorHint::default()
            )
            .chosen,
        ProviderId::cpu()
    );
}

// SPEC-0012-R9, R34
#[test]
fn webgpu_indexing_respects_the_power_policy() {
    let webgpu = provider(ProviderKind::WebGpu, 0, ProviderState::Eligible);
    let fixture = Fixture::new()
        .with(webgpu.clone())
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Indexing,
            indexing_throughput(10.0),
            EnergySample::unavailable(),
        ))
        .measured(measurement(
            ProviderKind::WebGpu,
            0,
            Workload::Indexing,
            indexing_throughput(1_000.0),
            EnergySample::unavailable(),
        ));
    let select = |governor, policy, power, setting| {
        select_with(
            &SelectionInputs {
                model_revision: REVISION,
                variant_id: VARIANT,
                workload: Workload::Indexing,
                providers: &fixture.providers,
                measurements: &fixture.table,
                power,
                governor,
                policy,
                use_gpu_for_background_indexing: setting,
                min_improvement: 0.10,
            },
            |id| id.kind == ProviderKind::WebGpu,
        )
    };
    let default = GovernorHint::default();
    // Installed pack + AC + switch on: background indexing may use the GPU.
    assert_eq!(
        select(default, ProviderPolicy::Auto, PowerState::Ac, true).chosen,
        webgpu.id
    );
    // Switch off: the default governor refuses the discrete GPU.
    let refused = select(default, ProviderPolicy::Auto, PowerState::Ac, false);
    assert_eq!(refused.chosen, ProviderId::cpu());
    assert!(
        refused
            .refused
            .contains(&(webgpu.id, ProviderRefusal::PowerPolicy)),
        "the default governor refuses a discrete GPU for indexing"
    );
    // On battery the setting does not override the power rule.
    assert_eq!(
        select(default, ProviderPolicy::Auto, PowerState::Battery, true).chosen,
        ProviderId::cpu()
    );
    let full_speed = GovernorHint {
        allow_discrete_gpu: true,
        ..GovernorHint::default()
    };
    assert_eq!(
        select(full_speed, ProviderPolicy::Auto, PowerState::Battery, false).chosen,
        webgpu.id,
        "full speed may index on the GPU on battery"
    );
    assert_eq!(
        select(
            default,
            ProviderPolicy::Explicit(ProviderKind::WebGpu),
            PowerState::Ac,
            false
        )
        .chosen,
        ProviderId::cpu(),
        "explicit WebGPU still honours the power policy"
    );
}

// SPEC-0012-R9, SPEC-0007 §5.8: an unreadable power source behaves as AC, so a
// discrete-GPU machine whose platform exposes no power query (Linux) is not
// refused in `Default` mode under `Auto` forever.
#[test]
fn unknown_power_state_permits_discrete_gpu_indexing_in_default_mode() {
    let webgpu = provider(ProviderKind::WebGpu, 0, ProviderState::Eligible);
    let fixture = Fixture::new()
        .with(webgpu.clone())
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Indexing,
            indexing_throughput(10.0),
            EnergySample::unavailable(),
        ))
        .measured(measurement(
            ProviderKind::WebGpu,
            0,
            Workload::Indexing,
            indexing_throughput(1_000.0),
            EnergySample::unavailable(),
        ));
    let select = |power| {
        select_with(
            &SelectionInputs {
                model_revision: REVISION,
                variant_id: VARIANT,
                workload: Workload::Indexing,
                providers: &fixture.providers,
                measurements: &fixture.table,
                power,
                governor: GovernorHint::default(),
                policy: ProviderPolicy::Auto,
                use_gpu_for_background_indexing: true,
                min_improvement: 0.10,
            },
            |id| id.kind == ProviderKind::WebGpu,
        )
    };
    assert_eq!(
        select(PowerState::Unknown).chosen,
        webgpu.id,
        "an unknown power source behaves as AC"
    );
    assert_eq!(
        select(PowerState::Ac).chosen,
        webgpu.id,
        "mains power keeps the measured pack"
    );
    let battery = select(PowerState::Battery);
    assert_eq!(
        battery.chosen,
        ProviderId::cpu(),
        "battery still refuses the discrete GPU in the default mode"
    );
    assert!(
        battery
            .refused
            .contains(&(webgpu.id, ProviderRefusal::PowerPolicy))
    );
}

fn every_event() -> Vec<ProviderEvent> {
    let profile = profile(
        PowerState::Ac,
        vec![GpuInfo {
            vendor: GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 0,
            device_name: None,
            driver_version: None,
        }],
        Vec::new(),
    );
    let record = measurement(
        ProviderKind::OpenVino,
        0,
        Workload::Query,
        query_latency(2_000),
        EnergySample::unavailable(),
    );
    vec![
        ProviderEvent::HardwareDetected { profile },
        ProviderEvent::ProviderMeasured {
            measurement: record,
        },
        ProviderEvent::ProviderSelected {
            model_id: "embed/fixture-mini/v1".to_string(),
            revision: REVISION.to_string(),
            component: "text".to_string(),
            workload: Workload::Query,
            provider: npu(),
        },
        ProviderEvent::ProviderRefused {
            provider: npu(),
            reason: ProviderRefusal::ParityFailed,
            scope: Some(RefusalScope {
                model_id: "embed/fixture-mini/v1".to_string(),
                revision: REVISION.to_string(),
                component: "text".to_string(),
                workload: Workload::Indexing,
            }),
        },
        ProviderEvent::ProviderRefused {
            provider: npu(),
            reason: ProviderRefusal::NotProvisioned,
            scope: None,
        },
        ProviderEvent::GpuTierOffered {
            provider: ProviderId {
                kind: ProviderKind::WebGpu,
                supplier: EpSupplier::Native,
                device_index: 0,
            },
        },
        ProviderEvent::CompiledCacheHit {
            provider: npu(),
            variant_id: VARIANT.to_string(),
        },
        ProviderEvent::CompiledCacheMiss {
            provider: npu(),
            variant_id: VARIANT.to_string(),
        },
    ]
}

// SPEC-0012-R11
#[test]
fn diagnostics_schema_version_covers_every_variant() {
    let events = every_event();
    // One arm per variant: adding a variant without bumping the constant
    // fails to compile here.
    for event in &events {
        match event {
            ProviderEvent::HardwareDetected { .. }
            | ProviderEvent::ProviderMeasured { .. }
            | ProviderEvent::ProviderSelected { .. }
            | ProviderEvent::ProviderRefused { .. }
            | ProviderEvent::GpuTierOffered { .. }
            | ProviderEvent::CompiledCacheHit { .. }
            | ProviderEvent::CompiledCacheMiss { .. } => {}
        }
    }
    assert_eq!(
        events.len(),
        8,
        "every variant, and a scoped and unscoped refusal"
    );
    // SPEC-0012-R47: the refusal scope and `first_seq` are schema 2.
    assert_eq!(PROVIDER_DIAGNOSTICS_SCHEMA_VERSION, 2);
    assert_eq!(
        ProviderDiagnostics::default().schema_version,
        PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
    );
}

// SPEC-0012-R5
#[test]
fn measurement_record_is_keyed_by_tuple() {
    let mut table = MeasurementTable::empty();
    let mut record = measurement(
        ProviderKind::OpenVino,
        0,
        Workload::Query,
        query_latency(2_000),
        EnergySample::unavailable(),
    );
    table.records.push(record.clone());
    assert!(
        table
            .record(npu(), REVISION, VARIANT, Workload::Query)
            .is_some()
    );
    assert!(
        table
            .record(npu(), REVISION, "fp16-openvino", Workload::Query)
            .is_none(),
        "a variant change invalidates the record"
    );
    assert!(
        table
            .record(npu(), "2026.11.r2", VARIANT, Workload::Query)
            .is_none(),
        "a revision change invalidates the record"
    );
    record.schema_version = MEASUREMENT_SCHEMA_VERSION + 1;
    let mut table = MeasurementTable::empty();
    table.records.push(record);
    assert!(
        table
            .record(npu(), REVISION, VARIANT, Workload::Query)
            .is_none(),
        "a schema change invalidates the record"
    );
}

// SPEC-0012-R5: a record is only a measurement of the runtime it was taken in.
// An ONNX Runtime, device, or driver change therefore drops `Auto` to
// `NotMeasured` (and CPU) instead of returning a stale number forever, and of
// the records that still match, the newest wins.
#[test]
fn measurement_record_matches_current_ort_driver_and_fingerprint() {
    let current = MeasurementEnvironment::new("ort-2.0.0-rc.10", "windows-x86_64");
    let stale_ort = {
        let mut record = measurement(
            ProviderKind::WebGpu,
            0,
            Workload::Indexing,
            indexing_throughput(9_000.0),
            EnergySample::unavailable(),
        );
        record.ort_version = "ort-1.20.0".to_string();
        record
    };
    let stale_fingerprint = {
        let mut record = stale_ort.clone();
        record.ort_version = current.ort_version.clone();
        record.device_fingerprint = "linux-x86_64".to_string();
        record
    };
    let older_matching = {
        let mut record = stale_ort.clone();
        record.ort_version = current.ort_version.clone();
        record.device_fingerprint = current.device_fingerprint.clone();
        record.measured_at_unix_s = 1_700_000_000;
        record
    };
    let newest_matching = {
        let mut record = older_matching.clone();
        record.measured_at_unix_s = 1_800_000_000;
        record
    };
    let table = MeasurementTable {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        records: vec![
            stale_ort,
            stale_fingerprint,
            older_matching,
            newest_matching.clone(),
        ],
        ..MeasurementTable::empty()
    };
    // Unscoped, the table keeps reading every record: an earlier build's table
    // still loads and a caller without an environment is unchanged.
    assert!(
        table
            .record(webgpu_id(), REVISION, VARIANT, Workload::Indexing)
            .is_some(),
        "an unscoped table reads every record"
    );

    let scoped = table.clone().in_environment(current.clone());
    assert_eq!(
        scoped
            .record(webgpu_id(), REVISION, VARIANT, Workload::Indexing)
            .map(|record| record.measured_at_unix_s),
        Some(1_800_000_000),
        "the newest record of this runtime wins"
    );
    let upgraded = table.clone().in_environment(MeasurementEnvironment::new(
        "ort-2.0.0-rc.11",
        current.device_fingerprint.clone(),
    ));
    assert!(
        upgraded
            .record(webgpu_id(), REVISION, VARIANT, Workload::Indexing)
            .is_none(),
        "an ORT update invalidates every record"
    );
    // A record is matched per device, so a lookup on the other device never
    // returns this device's number.
    let other_device = table.clone().in_environment(MeasurementEnvironment::new(
        current.ort_version.clone(),
        "linux-x86_64",
    ));
    assert_eq!(
        other_device
            .record(webgpu_id(), REVISION, VARIANT, Workload::Indexing)
            .map(|record| record.device_fingerprint.as_str()),
        Some("linux-x86_64"),
        "records are matched per device"
    );

    // The driver version is matched where the current one is known: the
    // provider's availability entry. A record from another driver is not a
    // measurement of this tuple, so the accelerator stays refused.
    let gpu = provider(ProviderKind::WebGpu, 0, ProviderState::Eligible);
    let mut stale_driver = newest_matching.clone();
    stale_driver.provider = gpu.id;
    stale_driver.driver_version = Some("31.0.100.1000".to_string());
    let cpu_baseline = measurement(
        ProviderKind::Cpu,
        0,
        Workload::Indexing,
        indexing_throughput(10.0),
        EnergySample::unavailable(),
    );
    let providers = vec![
        provider(ProviderKind::Cpu, 0, ProviderState::Measured),
        gpu.clone(),
    ];
    let select = |record: WorkloadMeasurement| {
        let table = MeasurementTable {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: vec![cpu_baseline.clone(), record],
            ..MeasurementTable::empty()
        };
        select_with(
            &SelectionInputs {
                model_revision: REVISION,
                variant_id: VARIANT,
                workload: Workload::Indexing,
                providers: &providers,
                measurements: &table,
                power: PowerState::Ac,
                governor: GovernorHint::default(),
                policy: ProviderPolicy::Auto,
                use_gpu_for_background_indexing: true,
                min_improvement: 0.10,
            },
            |id| id.kind == ProviderKind::WebGpu,
        )
    };
    let refused = select(stale_driver);
    assert_eq!(
        refused.chosen,
        ProviderId::cpu(),
        "a record from another driver is not this runtime's measurement"
    );
    assert!(
        refused
            .refused
            .contains(&(gpu.id, ProviderRefusal::NotMeasured))
    );
    assert_eq!(
        select(newest_matching).chosen,
        gpu.id,
        "the record of the driver in use still selects the pack"
    );
}

#[test]
fn summarize_provider_benchmark_weights_geometric_mean_and_renormalizes() {
    fn timing(median_ms: f64) -> ProbeTiming {
        ProbeTiming {
            median_ms,
            spread: None,
            samples: 5,
            capped: false,
        }
    }

    // Embedder only: weight renormalizes to 1.0, 5.0x -> WebGpu winner.
    let embed_only = summarize_provider_benchmark(
        &[(
            BenchmarkComponentKind::Embedder,
            timing(50.0),
            Some(timing(10.0)),
        )],
        0.15,
        250,
    );
    assert_eq!(embed_only.winner, BenchmarkWinner::WebGpu);
    assert!((embed_only.weighted_speedup - 5.0).abs() < 1e-6);
    assert!((embed_only.components[0].weight - 1.0).abs() < 1e-6);

    // Slow iGPU (0.5x on embedder, 0.7x on OCR) -> Cpu winner.
    let slow_igpu = summarize_provider_benchmark(
        &[
            (
                BenchmarkComponentKind::Embedder,
                timing(40.0),
                Some(timing(80.0)),
            ),
            (
                BenchmarkComponentKind::Ocr,
                timing(14.0),
                Some(timing(20.0)),
            ),
        ],
        0.15,
        300,
    );
    assert_eq!(slow_igpu.winner, BenchmarkWinner::Cpu);
    assert!(slow_igpu.weighted_speedup < 0.87);

    // Within 15% margin -> Tie.
    let tie = summarize_provider_benchmark(
        &[(
            BenchmarkComponentKind::Embedder,
            timing(100.0),
            Some(timing(95.0)),
        )],
        0.15,
        150,
    );
    assert_eq!(tie.winner, BenchmarkWinner::Tie);

    // WebGPU unavailable for all components -> Cpu winner with 0.0 ratio.
    let failed = summarize_provider_benchmark(
        &[(BenchmarkComponentKind::Embedder, timing(50.0), None)],
        0.15,
        100,
    );
    assert_eq!(failed.winner, BenchmarkWinner::Cpu);
    assert_eq!(failed.weighted_speedup, 0.0);
}

// SPEC-0012-R58: the report marks a tie per component and workload. A median
// lead beyond the threshold is still a tie when the interquartile spans
// overlap; a spread-less record falls back to the threshold alone.
#[test]
fn provider_report_marks_a_tie_per_workload() {
    fn timing(median_ms: f64, p25: f64, p75: f64) -> ProbeTiming {
        ProbeTiming {
            median_ms,
            spread: Some(MetricSpread { p25, p75 }),
            samples: 5,
            capped: false,
        }
    }
    let min_improvement = 0.15;

    // Indexing: 25% median lead, but the spans overlap -> Tie.
    let indexing_cpu = timing(100.0, 80.0, 120.0);
    let indexing_gpu = timing(80.0, 70.0, 95.0);
    let indexing = summarize_provider_benchmark(
        &[(
            BenchmarkComponentKind::Embedder,
            indexing_cpu,
            Some(indexing_gpu),
        )],
        min_improvement,
        10,
    );
    assert_eq!(indexing.components[0].winner, BenchmarkWinner::Tie);

    // Query: the same 25% median lead with disjoint spans -> WebGpu.
    let query_cpu = timing(100.0, 90.0, 110.0);
    let query_gpu = timing(80.0, 60.0, 75.0);
    let mut report = summarize_provider_benchmark(
        &[(BenchmarkComponentKind::Embedder, query_cpu, Some(query_gpu))],
        min_improvement,
        10,
    );
    assert_eq!(report.components[0].winner, BenchmarkWinner::WebGpu);
    report.embedder_winners = Some(EmbedderWorkloadWinners {
        query: judge_provider_speed(query_cpu, Some(query_gpu), min_improvement),
        indexing: judge_provider_speed(indexing_cpu, Some(indexing_gpu), min_improvement),
    });
    let winners = report
        .embedder_winners
        .expect("both workloads carry a verdict");
    assert_eq!(winners.query, BenchmarkWinner::WebGpu);
    assert_eq!(winners.indexing, BenchmarkWinner::Tie);

    // A record without a spread is judged by the threshold alone.
    let no_spread = ProbeTiming {
        median_ms: 100.0,
        spread: None,
        samples: 3,
        capped: true,
    };
    let gpu_no_spread = ProbeTiming {
        median_ms: 80.0,
        spread: None,
        samples: 3,
        capped: true,
    };
    assert_eq!(
        judge_provider_speed(no_spread, Some(gpu_no_spread), min_improvement),
        BenchmarkWinner::WebGpu
    );
}

// SPEC-0012-R47
#[test]
fn unscoped_refusal_omits_scope_in_json() {
    let unscoped = ProviderEvent::ProviderRefused {
        provider: npu(),
        reason: ProviderRefusal::NotProvisioned,
        scope: None,
    };
    let json = serde_json::to_string(&unscoped).expect("serializes");
    assert!(
        !json.contains("scope"),
        "an absent scope is omitted: {json}"
    );
    let back: ProviderEvent = serde_json::from_str(&json).expect("parses");
    assert_eq!(back, unscoped);

    let scoped = ProviderEvent::ProviderRefused {
        provider: npu(),
        reason: ProviderRefusal::WorkloadSplit,
        scope: Some(RefusalScope {
            model_id: "m".to_string(),
            revision: "r".to_string(),
            component: "text".to_string(),
            workload: Workload::Indexing,
        }),
    };
    let json = serde_json::to_string(&scoped).expect("serializes");
    assert!(json.contains("\"workload\":\"indexing\""), "{json}");
    assert!(json.contains("\"workload_split\""), "{json}");
    assert_eq!(
        serde_json::from_str::<ProviderEvent>(&json).expect("parses"),
        scoped
    );
}

#[test]
fn overall_winner_is_not_webgpu_when_all_components_tie() {
    // Both components have medians > 1.25x faster on WebGPU, but overlapping
    // IQR spreads cause every component's individual verdict to be Tie.
    let cpu = ProbeTiming {
        median_ms: 100.0,
        spread: Some(MetricSpread {
            p25: 50.0,
            p75: 150.0,
        }),
        samples: 5,
        capped: false,
    };
    let gpu = ProbeTiming {
        median_ms: 70.0,
        spread: Some(MetricSpread {
            p25: 40.0,
            p75: 90.0,
        }),
        samples: 5,
        capped: false,
    };
    let report = summarize_provider_benchmark(
        &[
            (BenchmarkComponentKind::Embedder, cpu, Some(gpu)),
            (BenchmarkComponentKind::Reranker, cpu, Some(gpu)),
        ],
        0.25,
        500,
    );
    assert!(
        report
            .components
            .iter()
            .all(|component| component.winner == BenchmarkWinner::Tie),
        "each component should be Tie due to overlapping IQR"
    );
    assert_ne!(
        report.winner,
        BenchmarkWinner::WebGpu,
        "overall report must not headline WebGpu when zero components won WebGpu"
    );
}

// SPEC-0012-R61
#[test]
fn gpu_info_deserializes_without_optional_name_and_driver() {
    let legacy = r#"{"vendor":"nvidia","is_discrete":true,"device_index":0}"#;
    let parsed: GpuInfo = serde_json::from_str(legacy).expect("legacy GpuInfo");
    assert_eq!(parsed.vendor, GpuVendor::Nvidia);
    assert!(parsed.is_discrete);
    assert_eq!(parsed.device_index, 0);
    assert_eq!(parsed.device_name, None);
    assert_eq!(parsed.driver_version, None);

    let named = GpuInfo {
        vendor: GpuVendor::Nvidia,
        is_discrete: true,
        device_index: 0,
        device_name: Some("NVIDIA GeForce RTX 3090".to_string()),
        driver_version: Some("566.36".to_string()),
    };
    let roundtrip: GpuInfo =
        serde_json::from_str(&serde_json::to_string(&named).expect("serialize"))
            .expect("deserialize");
    assert_eq!(roundtrip, named);
}

// SPEC-0012-R62
#[test]
fn benchmark_report_deserializes_legacy_payload_without_routing() {
    let legacy = r#"{
        "winner":"web_gpu",
        "weighted_speedup":2.5,
        "components":[{
            "component":"embedder",
            "weight":1.0,
            "cpu":{"median_ms":100.0,"samples":5,"capped":false},
            "webgpu":{"median_ms":40.0,"samples":5,"capped":false},
            "speedup_ratio":2.5,
            "winner":"web_gpu"
        }],
        "elapsed_ms":500
    }"#;
    let parsed: ProviderBenchmarkReport =
        serde_json::from_str(legacy).expect("legacy ProviderBenchmarkReport");
    assert_eq!(parsed.winner, BenchmarkWinner::WebGpu);
    assert_eq!(parsed.gpu_device, None);
    assert!(parsed.routing.is_empty());
    assert_eq!(parsed.components[0].model_id, None);
}

#[test]
fn measurement_record_prefers_matching_driver_over_newer_other_driver() {
    let mut matching = measurement(
        ProviderKind::WebGpu,
        0,
        Workload::Query,
        query_latency(2_000),
        EnergySample::unavailable(),
    );
    matching.driver_version = Some("566.36".to_string());
    matching.measured_at_unix_s = 1_800_000_100;

    let mut newer_other_driver = measurement(
        ProviderKind::WebGpu,
        0,
        Workload::Query,
        query_latency(1_500),
        EnergySample::unavailable(),
    );
    newer_other_driver.driver_version = Some("570.00".to_string());
    newer_other_driver.measured_at_unix_s = 1_800_000_200;

    let gpu_id = matching.provider;
    let fixture = Fixture::new()
        .with(ProviderAvailability {
            id: gpu_id,
            state: ProviderState::Measured,
            driver_version: Some("566.36".to_string()),
            library_bytes: 4096,
        })
        .measured(measurement(
            ProviderKind::Cpu,
            0,
            Workload::Query,
            query_latency(10_000),
            EnergySample::unavailable(),
        ))
        .measured(matching)
        .measured(newer_other_driver);

    let chosen = fixture
        .table
        .record_for_driver(gpu_id, REVISION, VARIANT, Workload::Query, Some("566.36"))
        .expect("matching driver record must not be shadowed");
    assert_eq!(chosen.driver_version.as_deref(), Some("566.36"));
    assert_eq!(chosen.measured_at_unix_s, 1_800_000_100);

    let selection = fixture.select(
        Workload::Query,
        ProviderPolicy::Auto,
        PowerState::Ac,
        GovernorHint::default(),
    );
    assert_eq!(selection.chosen, gpu_id);
    assert!(
        selection.refused.is_empty(),
        "valid matching-driver measurement must not be refused as NotMeasured: {:?}",
        selection.refused
    );
}
