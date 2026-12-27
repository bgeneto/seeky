//! Execution-provider identity, hardware profile, measurement records, the pure
//! selection policy, and the provider diagnostics envelope
//! (SPEC-0012 §4.1–§4.3, R1, R3, R4, R8, R9, R11, R14).
//!
//! This module holds only data and contracts plus one total function; it
//! depends on `std`, `serde`, and `thiserror` like the rest of `seeky-core`
//! (SPEC-0001-R14). Detection, measurement, library loading, parity, and
//! fallback live in `seeky-infer`.
//!
//! Requirement IDs refer to
//! `docs/specs/SPEC-0012-execution-providers-and-npu.md`.

use serde::{Deserialize, Serialize};

use crate::infer::{GovernorHint, ProviderId, ProviderKind, ProviderPolicy, Workload};

/// Operating-system vocabulary of a probed profile.
///
/// Reuses SPEC-0013's `PlatformOs` so provisioning selection
/// (`seeky-provision`) and the hardware profile never grow two OS vocabularies.
pub type Os = crate::provision::PlatformOs;

/// Architecture vocabulary of a probed profile.
///
/// Reuses SPEC-0013's `PlatformArch`, for the same reason as [`Os`].
pub type Arch = crate::provision::PlatformArch;

/// NPU vendor (SPEC-0012 §4.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NpuVendor {
    Intel,
    Qualcomm,
    Amd,
    Apple,
    Other,
}

/// GPU vendor (SPEC-0012 §4.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Intel,
    Nvidia,
    Amd,
    Apple,
    Qualcomm,
    Other,
}

/// One independently probed field of the hardware profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeField {
    Cpu,
    Npu,
    Gpu,
    Power,
}

impl ProbeField {
    /// Every probe field, in the order the profile probes them.
    pub const ALL: [Self; 4] = [Self::Cpu, Self::Npu, Self::Gpu, Self::Power];
}

/// Whether every probe field answered (R3).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeCompleteness {
    /// Every field answered within its bound.
    Complete,
    /// At least one field failed or timed out; the field itself is `Unknown`.
    Partial {
        /// Fields that did not answer.
        missing: Vec<ProbeField>,
    },
}

impl ProbeCompleteness {
    /// Whether the profile is complete.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Complete)
    }

    /// Fields that did not answer, ordered as [`ProbeField::ALL`].
    #[must_use]
    pub fn missing(&self) -> &[ProbeField] {
        match self {
            Self::Complete => &[],
            Self::Partial { missing } => missing,
        }
    }
}

/// CPU description of a hardware profile. Informational only.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CpuInfo {
    /// Instruction-set level; never a selection input (SPEC-0012 §4.1).
    pub isa: crate::provision::CpuIsaLevel,
    /// Physical core count, or the logical count where the OS exposes none.
    pub physical_cores: u16,
    /// Logical core count.
    pub logical_cores: u16,
}

/// One NPU found on the machine (public identifiers only).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpuInfo {
    /// Silicon vendor.
    pub vendor: NpuVendor,
    /// Public device name, for example `"Intel AI Boost"`.
    pub device_name: String,
    /// Driver version string where the platform reports one.
    pub driver_version: Option<String>,
    /// Index distinguishing several NPUs of one kind; `0` for the first.
    pub device_index: u8,
}

/// One GPU found on the machine (public identifiers only).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuInfo {
    /// Silicon vendor.
    pub vendor: GpuVendor,
    /// Whether the adapter is discrete (a separate card or chiplet).
    pub is_discrete: bool,
    /// Index distinguishing several GPUs of one kind; `0` for the first.
    pub device_index: u8,
    /// Public adapter name (for example `"NVIDIA GeForce RTX 3090"`), when reported by the OS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Driver version string where the platform reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
}

/// AC-or-battery state (ADR-0025 item 3, SPEC-0012-R9).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerState {
    Ac,
    Battery,
    Unknown,
}

impl PowerState {
    /// Whether the machine is on battery.
    #[must_use]
    pub fn is_battery(self) -> bool {
        matches!(self, Self::Battery)
    }

    /// Whether the machine is on mains power, or its source is unknown.
    ///
    /// `Unknown` behaves as AC, exactly as the governor's power policy reads it
    /// (SPEC-0007 §5.8): a platform that exposes no power query must not refuse
    /// a discrete GPU in `Default` mode forever (SPEC-0012-R9).
    #[must_use]
    pub fn is_ac_like(self) -> bool {
        !self.is_battery()
    }
}

/// In-process hardware profile; carries no user path, host name, serial number,
/// or account identifier (SPEC-0012-R3).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareProfile {
    /// Operating system.
    pub os: Os,
    /// Architecture.
    pub arch: Arch,
    /// CPU description.
    pub cpu: CpuInfo,
    /// NPUs present, ordered by `device_index`.
    pub npus: Vec<NpuInfo>,
    /// GPUs present, ordered by `device_index`.
    pub gpus: Vec<GpuInfo>,
    /// Power source, `Unknown` when the platform exposes no query.
    pub power: PowerState,
    /// Which probe fields answered.
    pub probed: ProbeCompleteness,
}

impl HardwareProfile {
    /// Whether a discrete GPU is present (eligible for the SPEC-0014 offer).
    #[must_use]
    pub fn has_discrete_gpu(&self) -> bool {
        self.gpus.iter().any(|gpu| gpu.is_discrete)
    }

    /// The first discrete GPU, if any.
    #[must_use]
    pub fn discrete_gpu(&self) -> Option<&GpuInfo> {
        self.gpus.iter().find(|gpu| gpu.is_discrete)
    }
}

/// Roll-up state of one provider for the variant in use (SPEC-0012 §4.2, §5.1).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderState {
    /// Hardware known, EP library absent.
    Detected,
    /// EP library present and hash-verified.
    Provisioned,
    /// The runtime accepted the library.
    Loaded,
    /// The manifest's parity vectors passed for this component (SPEC-0005-R17).
    ParityChecked,
    /// A workload metric and an energy sample were recorded.
    Measured,
    /// Every precondition for a workload is met.
    Eligible,
    /// Refused, with the reason a consumer shows.
    Refused(ProviderRefusal),
}

impl ProviderState {
    /// Whether the provider can serve a workload in this process.
    #[must_use]
    pub fn is_usable(&self) -> bool {
        matches!(
            self,
            Self::Provisioned
                | Self::Loaded
                | Self::ParityChecked
                | Self::Measured
                | Self::Eligible
        )
    }
}

/// Why a provider is not used (SPEC-0012 §4.2, §5.9).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderRefusal {
    /// The EP library is not in the asset cache.
    NotProvisioned,
    /// The hardware the provider needs is absent.
    NotPresent,
    /// The installed driver is below the provider's declared minimum.
    DriverUnsupported,
    /// SPEC-0005-R17 parity failed for this model.
    ParityFailed,
    /// A recorded budget was exceeded (R3 peak RSS, R6 warm start).
    BudgetExceeded,
    /// Both it and CPU were measured, and it did not beat CPU by
    /// `providers.auto_min_improvement` (R4, R48).
    NotFasterThanCpu,
    /// The power policy forbids it for this workload (R9).
    PowerPolicy,
    /// The library or the runtime refused to load it.
    LoadFailed,
    /// The EP binary's ADR-0022 status is not `allowed` (R30).
    LicenceRefused,
    /// No measurement record exists for its tuple, or the tuple has no CPU
    /// baseline, so nothing can show it faster (R48).
    NotMeasured,
    /// It won one workload of a component whose load selected both, and the
    /// engine serves that component on one provider, so CPU serves it (R49).
    WorkloadSplit,
}

/// What the installed asset set and the process can currently offer (§4.2).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderAvailability {
    /// Identity of the provider.
    pub id: ProviderId,
    /// Roll-up state for the variant in use.
    pub state: ProviderState,
    /// Driver version where the platform reports one.
    pub driver_version: Option<String>,
    /// Size of the EP library in the asset cache; `0` when absent.
    pub library_bytes: u64,
}

/// Energy per item; `None` means the platform exposes no counter (R28).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnergySample {
    /// Microjoules per embedded item, measured, never estimated.
    pub microjoules_per_item: Option<u64>,
}

impl EnergySample {
    /// No counter on this platform: recorded as `Unavailable`, never estimated.
    #[must_use]
    pub const fn unavailable() -> Self {
        Self {
            microjoules_per_item: None,
        }
    }

    /// A measured sample.
    #[must_use]
    pub const fn measured(microjoules_per_item: u64) -> Self {
        Self {
            microjoules_per_item: Some(microjoules_per_item),
        }
    }
}

/// One variant per workload; values are never compared across workloads (§4.2).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadMetric {
    /// Batch-1 query embedding latency in microseconds.
    QueryLatency {
        /// Median latency.
        p50_us: u64,
        /// 95th percentile latency.
        p95_us: u64,
    },
    /// Indexing throughput at the declared batch.
    IndexingThroughput {
        /// Items embedded per second.
        items_per_second: f64,
    },
}

impl WorkloadMetric {
    /// The workload this metric describes.
    #[must_use]
    pub fn workload(&self) -> Workload {
        match self {
            Self::QueryLatency { .. } => Workload::Query,
            Self::IndexingThroughput { .. } => Workload::Indexing,
        }
    }

    /// Higher-is-better score used only to order candidates of one workload.
    #[must_use]
    fn score(&self) -> f64 {
        match self {
            Self::QueryLatency { p50_us, .. } => -(*p50_us as f64),
            Self::IndexingThroughput { items_per_second } => *items_per_second,
        }
    }

    /// Relative improvement of `self` over `cpu`, or `None` when incomparable.
    #[must_use]
    pub fn improvement_over(&self, cpu: &Self) -> Option<f64> {
        match (self, cpu) {
            (
                Self::QueryLatency { p50_us, .. },
                Self::QueryLatency {
                    p50_us: cpu_p50, ..
                },
            ) => {
                if *cpu_p50 == 0 {
                    Some(if *p50_us == 0 { 0.0 } else { -1.0 })
                } else {
                    Some((*cpu_p50 as f64 - *p50_us as f64) / *cpu_p50 as f64)
                }
            }
            (
                Self::IndexingThroughput { items_per_second },
                Self::IndexingThroughput {
                    items_per_second: cpu_ips,
                },
            ) if *cpu_ips > 0.0 => Some((*items_per_second - *cpu_ips) / *cpu_ips),
            _ => None,
        }
    }
}

/// Schema version of [`WorkloadMeasurement`]; bumped on any *breaking* field
/// change (R5).
///
/// The spread, sample count, and cap flag added by ADR-0061 are additive with
/// `serde` defaults: a record written before them still loads and is judged by
/// the improvement threshold alone. Bumping here would discard every user's
/// measurements on upgrade for fields that only refine a tie, so the version
/// stays.
pub const MEASUREMENT_SCHEMA_VERSION: u16 = 1;

/// The spread of the sample a [`WorkloadMetric`] was taken from (ADR-0061).
///
/// In the metric's own unit: microseconds for `QueryLatency`, items per second
/// for `IndexingThroughput`. A record written before spreads were measured has
/// none, and is judged by the improvement threshold alone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricSpread {
    /// 25th percentile.
    pub p25: f64,
    /// 75th percentile.
    pub p75: f64,
}

impl MetricSpread {
    /// Whether this span and `other` share any value, so the two providers
    /// cannot be told apart at this sample size (ADR-0061: a tie, and CPU keeps
    /// a tie).
    #[must_use]
    pub fn overlaps(self, other: Self) -> bool {
        self.p25.max(other.p25) <= self.p75.min(other.p75)
    }
}

/// One measured (model revision, variant, provider, device, driver) record (R5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkloadMeasurement {
    /// Equals [`MEASUREMENT_SCHEMA_VERSION`] when current.
    pub schema_version: u16,
    /// Provider and device the record belongs to.
    pub provider: ProviderId,
    /// Workload measured; one record per workload.
    pub workload: Workload,
    /// Model revision (part of the parity tuple).
    pub model_revision: String,
    /// Variant identifier.
    pub variant_id: String,
    /// ONNX Runtime version (part of SPEC-0005-R17's tuple).
    pub ort_version: String,
    /// Public device fingerprint, never a path or a host name (R29).
    pub device_fingerprint: String,
    /// Driver version where the platform reports one.
    pub driver_version: Option<String>,
    /// The measured metric for this workload.
    pub metric: WorkloadMetric,
    /// Peak resident bytes over the timed `Indexing` window; `None` for `Query`
    /// records and when the OS exposes no counter (R5, R25).
    pub peak_rss_bytes: Option<u64>,
    /// Energy per item, or `Unavailable`.
    pub energy: EnergySample,
    /// Unix seconds of the measurement.
    pub measured_at_unix_s: u64,
    /// Spread of the measured sample (ADR-0061); `None` for a record written
    /// before spreads were recorded.
    #[serde(default)]
    pub spread: Option<MetricSpread>,
    /// Samples behind the metric; `0` when unknown.
    #[serde(default)]
    pub samples: u16,
    /// Whether a time budget ended the measurement before it reached its sample
    /// target, so the spread is wider than a settled one (ADR-0061).
    #[serde(default)]
    pub capped: bool,
}

/// The runtime a persisted measurement belongs to (R5, SPEC-0005-R17's tuple).
///
/// An ONNX Runtime upgrade or a device change makes every record describe a
/// runtime this process is not running, so a record from another tuple is not a
/// measurement of *this* runtime: `Auto` ignores it instead of trusting a stale
/// number forever. The driver version is not part of this value because one
/// table serves every provider; [`select_with`] matches it against the current
/// availability list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MeasurementEnvironment {
    /// ONNX Runtime version label, part of the parity tuple.
    pub ort_version: String,
    /// Public device fingerprint, part of the same tuple.
    pub device_fingerprint: String,
}

impl MeasurementEnvironment {
    /// The environment one process measures in.
    #[must_use]
    pub fn new(ort_version: impl Into<String>, device_fingerprint: impl Into<String>) -> Self {
        Self {
            ort_version: ort_version.into(),
            device_fingerprint: device_fingerprint.into(),
        }
    }

    /// Whether `record` was measured in this environment.
    #[must_use]
    pub fn matches(&self, record: &WorkloadMeasurement) -> bool {
        record.ort_version == self.ort_version
            && record.device_fingerprint == self.device_fingerprint
    }
}

/// The persisted measurement table (§4.2, §5.4).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasurementTable {
    /// Schema version of the table itself.
    pub schema_version: u16,
    /// One record per measured tuple and workload.
    pub records: Vec<WorkloadMeasurement>,
    /// The runtime lookup is scoped to (R5); `None` reads every record, which
    /// is what a table this process did not load in an environment keeps doing.
    ///
    /// Never persisted: the file stays bit-identical to what earlier builds
    /// write, and every earlier file still loads.
    #[serde(skip)]
    pub environment: Option<MeasurementEnvironment>,
}

impl MeasurementTable {
    /// An empty table at the current schema version.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: Vec::new(),
            environment: None,
        }
    }

    /// The table scoped to `environment`: only records measured with that ONNX
    /// Runtime build, on that device, are its measurements (R5).
    #[must_use]
    pub fn in_environment(mut self, environment: MeasurementEnvironment) -> Self {
        self.environment = Some(environment);
        self
    }

    /// The newest record matching this tuple and workload, if present and
    /// current.
    ///
    /// A table scoped with [`Self::in_environment`] only matches records of that
    /// runtime, so an ORT or device change drops to `NotMeasured` (and CPU)
    /// instead of returning a stale number forever. Of the records that match,
    /// the newest `measured_at` wins (R5).
    #[must_use]
    pub fn record(
        &self,
        provider: ProviderId,
        model_revision: &str,
        variant_id: &str,
        workload: Workload,
    ) -> Option<&WorkloadMeasurement> {
        self.record_for_driver(provider, model_revision, variant_id, workload, None)
    }

    /// The newest record matching this tuple, workload, and optional driver
    /// version, if present and current.
    ///
    /// Filtering by `driver_version` before selecting the newest timestamp
    /// ensures a newer measurement from a different driver never shadows a
    /// valid record for the provider's current driver (SPEC-0012-R5, R48).
    /// When `driver_version` is `None`, any driver version matches.
    #[must_use]
    pub fn record_for_driver(
        &self,
        provider: ProviderId,
        model_revision: &str,
        variant_id: &str,
        workload: Workload,
        driver_version: Option<&str>,
    ) -> Option<&WorkloadMeasurement> {
        self.records
            .iter()
            .filter(|record| {
                record.schema_version == MEASUREMENT_SCHEMA_VERSION
                    && record.provider == provider
                    && record.workload == workload
                    && record.model_revision == model_revision
                    && record.variant_id == variant_id
            })
            .filter(|record| {
                self.environment
                    .as_ref()
                    .is_none_or(|environment| environment.matches(record))
            })
            .filter(|record| {
                driver_version.is_none() || record.driver_version.as_deref() == driver_version
            })
            .max_by_key(|record| record.measured_at_unix_s)
    }
}

/// Everything the selection function reads (SPEC-0012 §4.2, §5.3).
#[derive(Clone, Copy, Debug)]
pub struct SelectionInputs<'a> {
    /// Model revision the component belongs to.
    pub model_revision: &'a str,
    /// Variant identifier the component would load.
    pub variant_id: &'a str,
    /// Workload about to run.
    pub workload: Workload,
    /// Providers the process can offer right now.
    pub providers: &'a [ProviderAvailability],
    /// Persisted measurements.
    pub measurements: &'a MeasurementTable,
    /// Current power source.
    pub power: PowerState,
    /// Governor hint (SPEC-0005 §4.2), consumed but never redefined.
    pub governor: GovernorHint,
    /// Configured policy.
    pub policy: ProviderPolicy,
    /// `providers.use_gpu_for_background_indexing` (ADR-0125 decision 4).
    pub use_gpu_for_background_indexing: bool,
    /// `providers.auto_min_improvement`, for example `0.10`.
    pub min_improvement: f64,
}

/// The chosen provider and every refusal that led there; never empty (§4.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    /// The provider to use for this call.
    pub chosen: ProviderId,
    /// Providers considered and refused, with the reason.
    pub refused: Vec<(ProviderId, ProviderRefusal)>,
}

/// One ranked candidate of the selection function.
struct Ranked {
    id: ProviderId,
    metric: Option<f64>,
    energy: Option<u64>,
    is_cpu: bool,
}

/// A total order on `f64` where a NaN sorts below every number.
fn total(value: Option<f64>) -> f64 {
    match value {
        Some(value) if value.is_nan() => f64::NEG_INFINITY,
        Some(value) => value,
        None => f64::NEG_INFINITY,
    }
}

/// Whether `provider` may serve `workload` under the power policy (§5.3 step 2).
fn power_refused(
    provider: &ProviderAvailability,
    inputs: &SelectionInputs<'_>,
    profile_gpu_discrete: impl Fn(ProviderId) -> bool,
) -> bool {
    // A discrete GPU under the default governor mode is refused for indexing
    // unless the opt-in pack is installed (the provider is usable), the machine
    // is on mains power or its power source is unknown, and the user turned the
    // background-indexing switch on (R9, ADR-0125 decision 4). Full-speed
    // indexing overrides the rule.
    inputs.workload == Workload::Indexing
        && !inputs.governor.allow_discrete_gpu
        && profile_gpu_discrete(provider.id)
        && !(provider.id.kind == ProviderKind::WebGpu
            && provider.state.is_usable()
            && inputs.power.is_ac_like()
            && inputs.use_gpu_for_background_indexing)
}

/// Select the provider for one workload (SPEC-0012-R4, R8, R9, R14).
///
/// The function is pure, total, and deterministic for its inputs, and never
/// returns an empty selection: `Cpu` is the baseline and the last resort.
#[must_use]
pub fn select_provider(inputs: &SelectionInputs<'_>) -> Selection {
    select_with(inputs, |_| false)
}

/// The same policy with the discrete-GPU predicate supplied by the caller.
///
/// `seeky-infer` builds availability from a [`HardwareProfile`] and knows which
/// provider indexes which GPU, so it passes the predicate; the public entry
/// point stays total on its own.
#[must_use]
pub fn select_with(
    inputs: &SelectionInputs<'_>,
    is_discrete_gpu: impl Fn(ProviderId) -> bool,
) -> Selection {
    let cpu = ProviderId::cpu();
    let mut refused = Vec::new();
    let cpu_record = inputs.measurements.record(
        cpu,
        inputs.model_revision,
        inputs.variant_id,
        inputs.workload,
    );

    let mut ranked = vec![Ranked {
        id: cpu,
        metric: cpu_record.map(|record| record.metric.score()),
        energy: cpu_record.and_then(|record| record.energy.microjoules_per_item),
        is_cpu: true,
    }];

    match inputs.policy {
        ProviderPolicy::Explicit(ProviderKind::Cpu) => {
            // `Explicit(Cpu)` uses no accelerator at all (R8).
        }
        ProviderPolicy::Explicit(kind) => {
            let mut candidates: Vec<&ProviderAvailability> = inputs
                .providers
                .iter()
                .filter(|provider| provider.id.kind == kind)
                .collect();
            candidates.sort_by_key(|provider| (provider.id.supplier, provider.id.device_index));
            for provider in candidates {
                if let ProviderState::Refused(reason) = provider.state {
                    refused.push((provider.id, reason));
                    continue;
                }
                if !provider.state.is_usable() {
                    refused.push((provider.id, ProviderRefusal::NotProvisioned));
                    continue;
                }
                if power_refused(provider, inputs, &is_discrete_gpu) {
                    refused.push((provider.id, ProviderRefusal::PowerPolicy));
                    continue;
                }
                // `Explicit(kind)` is honoured for every workload, measured
                // or not; only availability and the power policy can stop
                // it (R8).
                return Selection {
                    chosen: provider.id,
                    refused,
                };
            }
        }
        ProviderPolicy::Auto => {
            for provider in inputs.providers {
                if provider.id.kind == ProviderKind::Cpu {
                    continue;
                }
                if let ProviderState::Refused(reason) = provider.state {
                    refused.push((provider.id, reason));
                    continue;
                }
                if !provider.state.is_usable() {
                    refused.push((provider.id, ProviderRefusal::NotProvisioned));
                    continue;
                }
                if power_refused(provider, inputs, &is_discrete_gpu) {
                    refused.push((provider.id, ProviderRefusal::PowerPolicy));
                    continue;
                }
                // Match the provider's current driver version before taking the
                // newest timestamp so a newer record from another driver never
                // shadows a valid measurement for this runtime (R5, R48). A
                // probe that reports no driver keeps the record usable.
                let Some(record) = inputs.measurements.record_for_driver(
                    provider.id,
                    inputs.model_revision,
                    inputs.variant_id,
                    inputs.workload,
                    provider.driver_version.as_deref(),
                ) else {
                    // No measurement for this tuple and driver: CPU-only until
                    // one exists (R4, R5, §5.3 step 3), reported as not
                    // measured (R48).
                    refused.push((provider.id, ProviderRefusal::NotMeasured));
                    continue;
                };
                let Some(cpu_record) = cpu_record else {
                    // Without a CPU baseline nothing can be shown faster (R48).
                    refused.push((provider.id, ProviderRefusal::NotMeasured));
                    continue;
                };
                let improvement = record.metric.improvement_over(&cpu_record.metric);
                let improves = improvement.is_some_and(|improvement| {
                    improvement.is_finite() && improvement >= inputs.min_improvement
                });
                if !improves {
                    refused.push((provider.id, ProviderRefusal::NotFasterThanCpu));
                    continue;
                }
                // ADR-0061: a difference inside the spread is a tie, and CPU
                // keeps a tie (P1). A record without a spread is judged by the
                // threshold alone.
                if let (Some(candidate), Some(cpu)) = (record.spread, cpu_record.spread)
                    && candidate.overlaps(cpu)
                {
                    refused.push((provider.id, ProviderRefusal::NotFasterThanCpu));
                    continue;
                }
                ranked.push(Ranked {
                    id: provider.id,
                    metric: Some(record.metric.score()),
                    energy: record.energy.microjoules_per_item,
                    is_cpu: false,
                });
            }
        }
    }

    // §5.3 step 5–6: order the survivors for this request.
    let energy_first = inputs.workload == Workload::Indexing
        && inputs.power == PowerState::Battery
        && !inputs.governor.allow_discrete_gpu;
    ranked.sort_by(|a, b| {
        let energy = |candidate: &Ranked| candidate.energy;
        let by_energy = |a: &Ranked, b: &Ranked| match (energy(a), energy(b)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        let by_metric = |a: &Ranked, b: &Ranked| total(b.metric).total_cmp(&total(a.metric));
        // CPU wins a full tie (R14).
        let by_cpu = |a: &Ranked, b: &Ranked| b.is_cpu.cmp(&a.is_cpu);
        let by_id = |a: &Ranked, b: &Ranked| a.id.cmp(&b.id);
        let primary = if energy_first {
            by_energy(a, b).then_with(|| by_metric(a, b))
        } else {
            by_metric(a, b).then_with(|| by_energy(a, b))
        };
        primary.then_with(|| by_cpu(a, b)).then_with(|| by_id(a, b))
    });
    let chosen = ranked.first().map_or(cpu, |best| best.id);
    Selection { chosen, refused }
}

/// Schema version of [`ProviderDiagnostics`]; a new event variant bumps it
/// (SPEC-0012-R11).
pub const PROVIDER_DIAGNOSTICS_SCHEMA_VERSION: u16 = 2;

/// The versioned diagnostic surface: one value a consumer may persist or show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderDiagnostics {
    /// Equals [`PROVIDER_DIAGNOSTICS_SCHEMA_VERSION`] when current.
    pub schema_version: u16,
    /// Process-monotonic sequence number of `events[0]`; each later event is
    /// `first_seq + index` (R47). A consumer drops overlap by sequence.
    pub first_seq: u64,
    /// Retained provider events, oldest first.
    pub events: Vec<ProviderEvent>,
}

impl Default for ProviderDiagnostics {
    fn default() -> Self {
        Self {
            schema_version: PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
            first_seq: 0,
            events: Vec::new(),
        }
    }
}

/// The component load and workload a refusal is about (SPEC-0012-R47).
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefusalScope {
    /// Model identifier.
    pub model_id: String,
    /// Model revision.
    pub revision: String,
    /// Component name, as the selection key names it (§5.16).
    pub component: String,
    /// The workload the selection was for.
    pub workload: Workload,
}

/// Provider diagnostics (SPEC-0012 §4.3). Carries public identifiers only.
///
/// A parity verdict is deliberately absent: it stays
/// `InferEvent::ParityVerified` / `InferEvent::ProviderFallback` (R6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderEvent {
    /// Detection ran; public profile fields only.
    HardwareDetected {
        /// The probed profile.
        profile: HardwareProfile,
    },
    /// One measurement record was written.
    ProviderMeasured {
        /// The record.
        measurement: WorkloadMeasurement,
    },
    /// A provider was chosen for a component and workload.
    ProviderSelected {
        /// Model identifier.
        model_id: String,
        /// Model revision.
        revision: String,
        /// Component name.
        component: String,
        /// Workload served.
        workload: Workload,
        /// Chosen provider.
        provider: ProviderId,
    },
    /// A provider was refused, with the reason.
    ProviderRefused {
        /// Refused provider.
        provider: ProviderId,
        /// Why.
        reason: ProviderRefusal,
        /// The component load and workload the refusal is about; `None` is
        /// reserved for a refusal not tied to one component, and is omitted
        /// from the JSON (R47).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<RefusalScope>,
    },
    /// A capable discrete GPU was offered once (R10).
    GpuTierOffered {
        /// Provider the offer is about.
        provider: ProviderId,
    },
    /// A compiled EP-context blob was reused (WP-5.2).
    CompiledCacheHit {
        /// Provider whose compiled blob was read.
        provider: ProviderId,
        /// Variant the blob belongs to.
        variant_id: String,
    },
    /// A compiled EP-context blob was absent or unusable (WP-5.2).
    CompiledCacheMiss {
        /// Provider that must compile.
        provider: ProviderId,
        /// Variant to compile.
        variant_id: String,
    },
}

/// Push surface for provider diagnostics, additive to `InferEventSink`
/// (SPEC-0012 §4.3).
pub trait ProviderEventSink: Send + Sync {
    /// Receive one provider event.
    fn on_provider_event(&self, event: &ProviderEvent);
}

/// The engine-to-shell push surface (SPEC-0012-R47, §4.6): each event comes
/// with the sequence number the engine's retained store gave it, so a pushed
/// envelope and a command read agree. [`ProviderEventSink`] (from
/// `seeky-infer` to the engine) is unchanged.
pub trait SequencedProviderEventSink: Send + Sync {
    /// Receive one provider event and its sequence number.
    fn on_provider_event(&self, seq: u64, event: &ProviderEvent);
}

/// Sink that drops every provider event.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopProviderEventSink;

impl ProviderEventSink for NoopProviderEventSink {
    fn on_provider_event(&self, _event: &ProviderEvent) {}
}

/// Logical neural component and workload role reported in diagnostics (SPEC-0012-R62).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentRole {
    /// Text embedding for live search queries.
    QueryEmbedding,
    /// Text embedding for background document indexing.
    IndexingEmbedding,
    /// Cross-encoder reranker for search queries.
    Reranking,
    /// Optical character recognition for scanned documents and images.
    Ocr,
}

/// Effective lifecycle status of a neural component role (SPEC-0012-R62).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentStatus {
    /// Session is currently loaded and serving.
    Active,
    /// Enabled and installed; will load lazily with the reported provider.
    Ready,
    /// Installed or available, but disabled by user setting.
    Disabled,
    /// Optional asset pack or model is not installed.
    NotInstalled,
}

/// Complete, path-free routing entry for one neural component role (SPEC-0012-R62).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentRoutingEntry {
    /// Logical role (`query_embedding`, `indexing_embedding`, `reranking`, `ocr`).
    pub role: ComponentRole,
    /// Whether the role is active, ready, disabled, or not installed.
    pub status: ComponentStatus,
    /// Model identifier when installed (for example `"bekko-a8m"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Variant identifier when installed (for example `"int8"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    /// Effective execution provider (`cpu/native/0`, `webgpu/native/0`, etc.), when enabled & installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderId>,
    /// Resolved physical GPU metadata when `provider` targets a GPU and the OS reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_device: Option<GpuInfo>,
}

/// One component benchmarked in the quick CPU-vs-WebGPU speed check.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkComponentKind {
    /// Text embedding model (`bekko-a8m`).
    Embedder,
    /// Cross-encoder reranker (`hs-rerank-1`), when installed.
    Reranker,
    /// Optical character recognition (`ppocrv6-tiny`), when installed.
    Ocr,
}

impl BenchmarkComponentKind {
    /// Default relative weight before renormalizing over installed components.
    #[must_use]
    pub const fn default_weight(self) -> f64 {
        match self {
            Self::Embedder => 0.60,
            Self::Reranker => 0.25,
            Self::Ocr => 0.15,
        }
    }
}

/// Which provider won the quick CPU-vs-WebGPU speed check.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkWinner {
    /// WebGPU beat CPU by at least the improvement threshold.
    WebGpu,
    /// CPU beat WebGPU by at least the improvement threshold (or WebGPU failed).
    #[default]
    Cpu,
    /// Within the improvement threshold; `Auto` stays on CPU.
    Tie,
}

/// One provider's probe sample for a component (ADR-0061): the median, the
/// interquartile span the tie rule reads, and how the sample was taken.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeTiming {
    /// Median sample, in milliseconds.
    pub median_ms: f64,
    /// 25th–75th percentile span; `None` when no spread was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<MetricSpread>,
    /// Samples behind the median; `0` when unknown.
    #[serde(default)]
    pub samples: u16,
    /// Whether a time budget ended the sample before its target.
    #[serde(default)]
    pub capped: bool,
}

/// Which provider serves one component under `Auto` (R58): a provider wins
/// only by at least `min_improvement` **and** only when the two interquartile
/// spans do not overlap, and CPU keeps a tie (P1).
///
/// The selection itself uses the same rule, so the report cannot name a winner
/// `Auto` did not take. A span that was not recorded leaves the comparison to
/// the threshold alone.
#[must_use]
pub fn judge_provider_speed(
    cpu: ProbeTiming,
    webgpu: Option<ProbeTiming>,
    min_improvement: f64,
) -> BenchmarkWinner {
    let Some(gpu) = webgpu else {
        return BenchmarkWinner::Cpu;
    };
    let (cpu_ms, gpu_ms) = (cpu.median_ms, gpu.median_ms);
    if !(cpu_ms > 0.0 && gpu_ms > 0.0 && cpu_ms.is_finite() && gpu_ms.is_finite()) {
        return BenchmarkWinner::Cpu;
    }
    if let (Some(cpu_span), Some(gpu_span)) = (cpu.spread, gpu.spread)
        && cpu_span.overlaps(gpu_span)
    {
        return BenchmarkWinner::Tie;
    }
    let threshold = 1.0 + min_improvement.clamp(0.0, 1.0);
    let ratio = cpu_ms / gpu_ms;
    if ratio >= threshold {
        BenchmarkWinner::WebGpu
    } else if ratio <= 1.0 / threshold {
        BenchmarkWinner::Cpu
    } else {
        BenchmarkWinner::Tie
    }
}

/// One component's CPU vs WebGPU measurement in the quick speed check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentBenchmarkResult {
    /// Which component was measured.
    pub component: BenchmarkComponentKind,
    /// Normalized weight used in the overall score (sums to 1.0 across
    /// measured components).
    pub weight: f64,
    /// CPU's probe sample.
    pub cpu: ProbeTiming,
    /// WebGPU's probe sample (`None` if WebGPU could not load or failed parity
    /// for this component).
    pub webgpu: Option<ProbeTiming>,
    /// `cpu.median_ms / webgpu.median_ms` when WebGPU succeeded (`> 1.0` means
    /// WebGPU is faster).
    pub speedup_ratio: Option<f64>,
    /// R58's verdict for this component; the Settings breakdown shows
    /// [`BenchmarkWinner::Tie`] as "about the same".
    #[serde(default)]
    pub winner: BenchmarkWinner,
    /// Lines the OCR probe recognized, for the R57 log record; `None` for
    /// every other component and when OCR did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_lines: Option<u32>,
    /// Model identifier tested for this component, when known (SPEC-0012-R62).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
}

/// Result of the quick CPU vs WebGPU speed check.
///
/// Path-free and privacy-safe: carries only component kinds, timings, ratios,
/// and the recommended winner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderBenchmarkReport {
    /// Recommended provider based on the weighted geometric mean across
    /// installed components.
    pub winner: BenchmarkWinner,
    /// Weighted geometric-mean speedup ratio (`cpu / webgpu`; `> 1.0` means
    /// WebGPU is faster, `< 1.0` means CPU is faster).
    pub weighted_speedup: f64,
    /// Per-component breakdown (embedder, plus reranker/OCR when installed).
    pub components: Vec<ComponentBenchmarkResult>,
    /// Total wall time spent running the speed check, in milliseconds.
    pub elapsed_ms: u64,
    /// Measured winners for the text embedder's two separate workloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedder_winners: Option<EmbedderWorkloadWinners>,
    /// Physical GPU device tested by WebGPU, when detected (SPEC-0012-R62).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_device: Option<GpuInfo>,
    /// Post-benchmark effective routing for all four roles (SPEC-0012-R62).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routing: Vec<ComponentRoutingEntry>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EmbedderWorkloadWinners {
    pub query: BenchmarkWinner,
    pub indexing: BenchmarkWinner,
}

/// Combine per-component [`ProbeTiming`] samples into a
/// [`ProviderBenchmarkReport`] using renormalized weights and geometric mean.
///
/// `min_improvement` is the fractional margin (e.g. `0.15` for 15%) required
/// for either side to be declared the winner instead of [`BenchmarkWinner::Tie`];
/// each component also carries R58's verdict, which adds the interquartile-span
/// condition and keeps CPU on a tie.
#[must_use]
pub fn summarize_provider_benchmark(
    samples: &[(BenchmarkComponentKind, ProbeTiming, Option<ProbeTiming>)],
    min_improvement: f64,
    elapsed_ms: u64,
) -> ProviderBenchmarkReport {
    let total_weight: f64 = samples
        .iter()
        .map(|(kind, _, _)| kind.default_weight())
        .sum();
    let mut components = Vec::with_capacity(samples.len());
    let mut log_sum = 0.0_f64;
    let mut gpu_weight_sum = 0.0_f64;

    for &(component, cpu, webgpu) in samples {
        let weight = if total_weight > 0.0 {
            component.default_weight() / total_weight
        } else {
            0.0
        };
        let speedup_ratio = webgpu.and_then(|gpu| {
            let (cpu_ms, gpu_ms) = (cpu.median_ms, gpu.median_ms);
            if cpu_ms > 0.0 && gpu_ms > 0.0 && cpu_ms.is_finite() && gpu_ms.is_finite() {
                Some(cpu_ms / gpu_ms)
            } else {
                None
            }
        });
        if let Some(ratio) = speedup_ratio {
            log_sum += weight * ratio.ln();
            gpu_weight_sum += weight;
        }
        let winner = judge_provider_speed(cpu, webgpu, min_improvement);
        components.push(ComponentBenchmarkResult {
            component,
            weight,
            cpu,
            webgpu,
            speedup_ratio,
            winner,
            ocr_lines: None,
            model_id: None,
        });
    }

    let threshold = 1.0 + min_improvement.clamp(0.0, 1.0);
    let (winner, weighted_speedup) = if gpu_weight_sum <= 0.0 {
        (BenchmarkWinner::Cpu, 0.0)
    } else {
        let geo = (log_sum / gpu_weight_sum).exp();
        let any_component_webgpu = components
            .iter()
            .any(|component| component.winner == BenchmarkWinner::WebGpu);
        let winner = if geo >= threshold && any_component_webgpu {
            BenchmarkWinner::WebGpu
        } else if geo <= 1.0 / threshold {
            BenchmarkWinner::Cpu
        } else {
            BenchmarkWinner::Tie
        };
        (winner, geo)
    };

    ProviderBenchmarkReport {
        winner,
        weighted_speedup,
        components,
        elapsed_ms,
        embedder_winners: None,
        gpu_device: None,
        routing: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
