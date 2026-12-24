//! Provider layer internals: EP-library resolution, bounded detection, the
//! measurement table, the versioned diagnostics log, the GPU-tier offer, and
//! the CPU fallback runner (SPEC-0012 §4.2–§4.4, §5.1–§5.11, R2, R3, R5, R7,
//! R10, R11, R30).
//!
//! The layer is crate-private: `EpLoader` and the compiled-cache key never
//! cross the `seeky-infer` boundary (SPEC-0012-R1, §4.4). WP-5.2 wires the
//! measurement and EP-compilation entry points into session creation; the
//! contract and its hardware-free tests land here first.

#![allow(dead_code)] // WP-5.2 wires measurement/compile into session creation.

pub(crate) mod device_memory;
/// The WebGPU 1.0 pack gate (SPEC-0012-R46, ADR-0053 decision 10). WP-5.11's
/// report tool reads [`gate::evaluate`]; the rule lives with the provider whose
/// ship decision it is.
#[allow(dead_code)]
mod gate;
pub(crate) mod gpu_probe;
mod library;
pub(crate) mod measurement;
pub(crate) mod pace;
mod probe;
mod router;

pub(crate) use library::{AssetCache, LibraryPolicy};
pub(crate) use measurement::{
    MeasurementKey, MeasurementStore, MetricSampler, measure_bounded, measurement_record,
};
pub(crate) use probe::{HardwareProbe, PlatformProbe, ProbeBudget, detect_hardware};
pub(crate) use router::ResilientRunner;

use seeky_core::{
    GpuInfo, HardwareProfile, MeasurementEnvironment, MeasurementTable, ProviderAvailability,
    ProviderDiagnostics, ProviderEvent, ProviderEventSink, ProviderId, ProviderKind,
    ProviderRefusal, ProviderState, Selection, SelectionInputs, Workload, WorkloadMeasurement,
    select_with,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

/// Upper bound on retained diagnostics; the surface is a status view, not a log
/// file.
pub(crate) const MAX_RETAINED_EVENTS: usize = 256;

/// Typed provider-layer failure, mapped onto the existing SPEC-0005 §4.4 error
/// variants at the boundary (SPEC-0012 §5.9): no `InferError` variant is added.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum ProviderError {
    /// The library is absent, outside the cache in a release build, or the
    /// runtime refused it.
    #[error("execution-provider library rejected")]
    Library,
    /// An EP-context compile failed or timed out.
    #[error("execution-provider compile failed")]
    Compile,
    /// A measurement failed or timed out.
    #[error("execution-provider measurement failed")]
    Measure,
    /// The EP binary's ADR-0022 status is not `allowed` (R30).
    #[error("execution-provider licence refused")]
    Licence,
}

impl ProviderError {
    /// Map onto the existing public error surface (§5.9).
    pub(crate) fn into_infer(self, provider: ProviderKind) -> crate::Error {
        match self {
            Self::Library | Self::Licence => {
                seeky_core::InferError::ProviderUnavailable { provider }
            }
            Self::Compile | Self::Measure => seeky_core::InferError::Runtime { provider, code: -1 },
        }
    }
}

/// ADR-0022 status of a vendor EP binary (SPEC-0012-R30).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EpLicence {
    /// Redistribution terms recorded and allowed.
    Allowed,
    /// Terms unclear or flagged for review.
    ReviewRequired,
    /// Terms refused.
    Forbidden,
}

/// Gate a vendor EP binary before it is loaded (SPEC-0012-R30).
///
/// A `review_required` EP is refused even when SPEC-0005's
/// `allow_review_required_license` flag is set, because that flag governs model
/// weights and this gate governs shipped vendor runtimes.
pub(crate) fn ep_licence_gate(
    status: EpLicence,
    _allow_review_required_model: bool,
) -> Result<(), ProviderError> {
    match status {
        EpLicence::Allowed => Ok(()),
        EpLicence::ReviewRequired | EpLicence::Forbidden => Err(ProviderError::Licence),
    }
}

/// The accepted cache-path elements of SPEC-0005-R18, unchanged (§4.4).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CompiledCacheKey {
    /// Manifest variant digest used by SPEC-0005-R18.
    pub(crate) model_hash: String,
    /// Variant identifier.
    pub(crate) variant_id: String,
    /// Provider kind, lowercase, as R18 specifies.
    pub(crate) provider: ProviderKind,
}

impl CompiledCacheKey {
    /// A key for one variant and provider.
    pub(crate) fn new(
        model_hash: impl Into<String>,
        variant_id: impl Into<String>,
        provider: ProviderKind,
    ) -> Self {
        Self {
            model_hash: model_hash.into(),
            variant_id: variant_id.into(),
            provider,
        }
    }

    /// SPEC-0005-R18's cache directory, delegated rather than restated (§5.7).
    pub(crate) fn directory(&self, cache_dir: &Path) -> PathBuf {
        let file = crate::session::ort_cache_path(
            cache_dir,
            &self.model_hash,
            &self.variant_id,
            self.provider,
        );
        file.parent()
            .map_or_else(|| cache_dir.to_path_buf(), Path::to_path_buf)
    }
}

/// One concrete EP loaded from the asset cache; never public outside the crate
/// (SPEC-0012 §4.4).
pub(crate) trait EpLoader: Send + Sync {
    /// Identity of this EP.
    fn id(&self) -> ProviderId;
    /// Roll-up state for this profile (R3, §5.1).
    fn probe(&self, profile: &HardwareProfile) -> ProviderState;
    /// ADR-0022 status of the binary (R30).
    fn licence(&self) -> EpLicence;
    /// SPEC-0005-R18's cache path, or `None` when the variant is not
    /// `cacheable_compiled_blob` or the cache is disabled.
    fn compiled_cache_dir(&self, key: &CompiledCacheKey) -> Option<PathBuf>;
    /// Register the EP on a session under construction (WP-5.2).
    fn register(&self, session: &mut crate::session::SessionBuilder) -> Result<(), ProviderError>;
}

/// Provider-layer configuration; defaults follow SPEC-0012 §4.5.
#[derive(Clone, Debug)]
pub(crate) struct ProviderConfig {
    /// Release or development library rules (R2).
    pub(crate) library_policy: LibraryPolicy,
    /// Per-field detection bound (`providers.probe_timeout_ms`).
    pub(crate) probe: ProbeBudget,
    /// Per-candidate measurement bound (`providers.max_measurement_ms`).
    pub(crate) max_measurement: Duration,
    /// Explicit EP-library development override, never read from the
    /// environment here (§5.13).
    pub(crate) ep_library_override: Option<PathBuf>,
    /// Absolute WebGPU plugin path when the opt-in pack is installed
    /// (SPEC-0012-R39); `None` means not provisioned.
    pub(crate) webgpu_library: Option<PathBuf>,
    /// `providers.compiled_cache_enabled`; off until WP-5.2 owns compiles.
    pub(crate) compiled_cache_enabled: bool,
    /// ONNX Runtime version, part of SPEC-0005-R17's tuple.
    pub(crate) ort_version: String,
    /// Public device fingerprint, part of the same tuple.
    pub(crate) device_fingerprint: String,
    /// Public fingerprint when calibration uses a private adapter-specific scope.
    pub(crate) public_device_fingerprint: Option<String>,
}

impl ProviderConfig {
    /// Configuration for one process.
    pub(crate) fn new(
        ort_version: impl Into<String>,
        device_fingerprint: impl Into<String>,
    ) -> Self {
        Self {
            library_policy: LibraryPolicy::current(),
            probe: ProbeBudget::default(),
            max_measurement: Duration::from_millis(2_000),
            ep_library_override: None,
            webgpu_library: None,
            // SPEC-0012 §4.5's default is `true`, owned by WP-5.2; WP-5.1 ships
            // no EP compile, so the compiled cache stays off here.
            compiled_cache_enabled: false,
            ort_version: ort_version.into(),
            device_fingerprint: device_fingerprint.into(),
            public_device_fingerprint: None,
        }
    }

    /// The runtime every record this process reads or writes belongs to (R5).
    pub(crate) fn environment(&self) -> MeasurementEnvironment {
        MeasurementEnvironment::new(self.ort_version.clone(), self.device_fingerprint.clone())
    }
}

/// Persisted GPU-tier offer state (R10).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GpuTierState {
    schema_version: u16,
    offered: bool,
    provider: Option<ProviderId>,
}

impl GpuTierState {
    /// Whether a live offer is recorded.
    fn is_offered(&self) -> bool {
        self.offered && self.provider.is_none_or(|id| id.kind != ProviderKind::Cpu)
    }
}

/// Version of the GPU-tier offer state file.
const GPU_TIER_SCHEMA_VERSION: u16 = 1;

/// Retains provider events and pushes them to an optional sink (§4.3).
#[derive(Default)]
pub(crate) struct DiagnosticsLog {
    events: Mutex<Vec<ProviderEvent>>,
    sink: Mutex<Option<Arc<dyn ProviderEventSink>>>,
}

impl DiagnosticsLog {
    /// Record one event and deliver it to the installed sink, if any.
    pub(crate) fn emit(&self, event: ProviderEvent) {
        let sink = self
            .sink
            .lock()
            .ok()
            .and_then(|sink| sink.as_ref().map(Arc::clone));
        if let Some(sink) = sink {
            sink.on_provider_event(&event);
        }
        if let Ok(mut events) = self.events.lock() {
            if events.len() >= MAX_RETAINED_EVENTS {
                events.remove(0);
            }
            events.push(event);
        }
    }

    /// Install the sink the shell provides.
    pub(crate) fn set_sink(&self, sink: Arc<dyn ProviderEventSink>) {
        if let Ok(mut slot) = self.sink.lock() {
            *slot = Some(sink);
        }
    }

    /// The versioned diagnostics envelope.
    pub(crate) fn snapshot(&self) -> ProviderDiagnostics {
        let events = self
            .events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default();
        // The registry's own log is not numbered: the engine numbers the
        // stream it forwards to the shell (SPEC-0012-R47).
        ProviderDiagnostics {
            schema_version: seeky_core::PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
            first_seq: 0,
            events,
        }
    }

    /// Number of retained events.
    pub(crate) fn len(&self) -> usize {
        self.events.lock().map(|events| events.len()).unwrap_or(0)
    }
}

/// The provider layer's state for one process.
pub(crate) struct ProviderLayer {
    cache: AssetCache,
    config: ProviderConfig,
    profile: RwLock<Option<HardwareProfile>>,
    events: Arc<DiagnosticsLog>,
    state: Mutex<()>,
    /// The WebGPU plugin installed after this layer was built (SPEC-0012-R39).
    attached_webgpu: OnceLock<PathBuf>,
}

impl ProviderLayer {
    /// A layer over `cache` with `config`.
    pub(crate) fn new(
        cache: AssetCache,
        config: ProviderConfig,
        events: Arc<DiagnosticsLog>,
    ) -> Self {
        Self {
            cache,
            config,
            profile: RwLock::new(None),
            events,
            state: Mutex::new(()),
            attached_webgpu: OnceLock::new(),
        }
    }

    /// The asset cache this layer writes into.
    pub(crate) fn cache(&self) -> &AssetCache {
        &self.cache
    }

    /// The configured WebGPU plugin, if the opt-in pack is installed.
    pub(crate) fn webgpu_library(&self) -> Option<&Path> {
        self.config
            .webgpu_library
            .as_deref()
            .or_else(|| self.attached_webgpu.get().map(PathBuf::as_path))
    }

    /// Record a WebGPU plugin installed while the process runs, so the pack is
    /// usable without a restart. A configured plugin is never replaced.
    pub(crate) fn attach_webgpu_library(&self, library: &Path) {
        if self.config.webgpu_library.is_none() {
            let _ = self.attached_webgpu.set(library.to_path_buf());
        }
    }

    /// Detected profile, if detection has run.
    pub(crate) fn profile(&self) -> Option<HardwareProfile> {
        self.profile.read().ok().and_then(|slot| slot.clone())
    }

    /// The retained provider diagnostics envelope (SPEC-0012 §4.3).
    pub(crate) fn diagnostics(&self) -> ProviderDiagnostics {
        self.events.snapshot()
    }

    /// Probe the hardware profile, retain it, and report it (R3, R10).
    ///
    /// Detection never downloads an asset, changes the active variant, or
    /// starts an index build; its only side effect is the persisted GPU-tier
    /// offer state when a capable discrete GPU is present.
    pub(crate) fn detect(&self, probe: Arc<dyn HardwareProbe>) -> HardwareProfile {
        let profile = detect_hardware(probe, self.config.probe);
        if let Ok(mut slot) = self.profile.write() {
            *slot = Some(profile.clone());
        }
        self.events.emit(ProviderEvent::HardwareDetected {
            profile: profile.clone(),
        });
        if profile.has_discrete_gpu() {
            let _ = self.offer_gpu_tier();
        }
        profile
    }

    /// The persisted measurement table (§5.4), scoped to this process's
    /// runtime.
    ///
    /// A record measured under another ONNX Runtime build or on another device
    /// is not a measurement of this one (R5): selection reads it as
    /// `NotMeasured` instead of trusting a stale number forever after an
    /// upgrade.
    pub(crate) fn measurements(&self) -> MeasurementTable {
        MeasurementStore::in_cache(&self.cache)
            .load()
            .in_environment(self.config.environment())
    }

    /// Persist one completed workload measurement and emit a diagnostic event
    /// (SPEC-0012-R5).
    pub(crate) fn record_measurement(
        &self,
        record: WorkloadMeasurement,
    ) -> Result<(), ProviderError> {
        let _guard = self.state.lock().map_err(|_| ProviderError::Measure)?;
        MeasurementStore::in_cache(&self.cache).upsert(record.clone())?;
        self.emit_measurement(record);
        Ok(())
    }

    fn emit_measurement(&self, mut measurement: WorkloadMeasurement) {
        if let Some(fingerprint) = &self.config.public_device_fingerprint {
            measurement.device_fingerprint.clone_from(fingerprint);
        }
        self.events
            .emit(ProviderEvent::ProviderMeasured { measurement });
    }

    /// The record for `key`, if present and current.
    pub(crate) fn measurement(&self, key: &MeasurementKey) -> Option<WorkloadMeasurement> {
        MeasurementStore::in_cache(&self.cache).lookup(key)
    }

    /// Measure one candidate once per tuple, reusing an existing record (R5).
    ///
    /// A timeout, a failure, or a mismatch leaves the record absent, so CPU
    /// remains the choice; no partial or estimated record is ever written.
    pub(crate) fn ensure_measured(
        &self,
        key: &MeasurementKey,
        sampler: Arc<dyn MetricSampler>,
    ) -> Option<WorkloadMeasurement> {
        if let Some(existing) = self.measurement(key) {
            return Some(existing);
        }
        let sample = measure_bounded(sampler, key.workload, self.config.max_measurement)?;
        let measured_at = u64::try_from(seeky_core::now_secs()).unwrap_or(0);
        let record = measurement_record(key, sample, measured_at);
        let _guard = self.state.lock().ok()?;
        MeasurementStore::in_cache(&self.cache)
            .upsert(record.clone())
            .ok()?;
        self.emit_measurement(record.clone());
        Some(record)
    }

    /// Measure on a dedicated worker so the query thread never waits (R5,
    /// R13).
    pub(crate) fn spawn_measurement(
        self: &Arc<Self>,
        key: MeasurementKey,
        sampler: Arc<dyn MetricSampler>,
    ) -> Option<std::thread::JoinHandle<()>> {
        let layer = Arc::clone(self);
        std::thread::Builder::new()
            .name("seeky-provider-measure-job".to_string())
            .spawn(move || {
                let _ = layer.ensure_measured(&key, sampler);
            })
            .ok()
    }

    /// Select a provider for one call (SPEC-0012-R4, R8, R9, R14).
    ///
    /// `indexing_running` is the caller's knowledge that indexing is actually
    /// about to run: a paused governor simply does not select for `Indexing`
    /// (§5.3). `Query` selection never reads it.
    pub(crate) fn select(
        &self,
        inputs: &SelectionInputs<'_>,
        indexing_running: bool,
    ) -> Option<Selection> {
        if inputs.workload == Workload::Indexing && !indexing_running {
            return None;
        }
        let discrete: Vec<u8> = self
            .profile()
            .map(|profile| {
                profile
                    .gpus
                    .iter()
                    .filter(|gpu| gpu.is_discrete)
                    .map(|gpu| gpu.device_index)
                    .collect()
            })
            .unwrap_or_default();
        Some(select_with(inputs, |id| {
            id.kind != ProviderKind::Cpu && discrete.contains(&id.device_index)
        }))
    }

    /// Offer the GPU tier at most once; the offer persists until reset (R10).
    pub(crate) fn offer_gpu_tier(&self) -> Option<ProviderId> {
        // An installed pack means the opt-in already happened; no second offer.
        if self.webgpu_library().is_some() {
            return None;
        }
        let profile = self.profile()?;
        let gpu = profile.discrete_gpu()?;
        let provider = gpu_provider(gpu)?;
        let _guard = self.state.lock().ok()?;
        let path = self.cache.gpu_tier_path();
        if load_gpu_tier(&path).is_offered() {
            return None;
        }
        let state = GpuTierState {
            schema_version: GPU_TIER_SCHEMA_VERSION,
            offered: true,
            provider: Some(provider),
        };
        save_gpu_tier(&path, &state).ok()?;
        self.events.emit(ProviderEvent::GpuTierOffered { provider });
        Some(provider)
    }

    /// Whether the offer was already raised and persisted.
    pub(crate) fn gpu_tier_offered(&self) -> bool {
        load_gpu_tier(&self.cache.gpu_tier_path()).is_offered()
    }

    /// Clear the persisted offer so the next detection may raise it again.
    pub(crate) fn reset_gpu_tier_offer(&self) -> Result<(), ProviderError> {
        let _guard = self.state.lock().map_err(|_| ProviderError::Measure)?;
        save_gpu_tier(&self.cache.gpu_tier_path(), &GpuTierState::default())
    }

    /// Resolve an EP library under the configured policy (R2).
    pub(crate) fn resolve_library(&self, id: ProviderId) -> Result<PathBuf, ProviderError> {
        if id.kind == ProviderKind::WebGpu {
            return self
                .webgpu_library()
                .map(Path::to_path_buf)
                .ok_or(ProviderError::Library);
        }
        self.cache.resolve_library(
            id,
            self.config.ep_library_override.as_deref(),
            self.config.library_policy,
        )
    }

    /// Load-time preconditions: licence, library presence, and probe state.
    pub(crate) fn prepare(
        &self,
        loader: &dyn EpLoader,
        profile: &HardwareProfile,
    ) -> Result<ProviderState, ProviderError> {
        ep_licence_gate(loader.licence(), false)?;
        let library = self.resolve_library(loader.id())?;
        if !library.is_file() {
            return Err(ProviderError::Library);
        }
        match loader.probe(profile) {
            ProviderState::Refused(_) | ProviderState::Detected => Err(ProviderError::Library),
            state => Ok(state),
        }
    }

    /// Availability of every registered EP for `profile` (§4.2).
    pub(crate) fn availability(
        &self,
        profile: &HardwareProfile,
        loaders: &[Arc<dyn EpLoader>],
    ) -> Vec<ProviderAvailability> {
        let mut availability = Vec::with_capacity(loaders.len() + 1);
        for loader in loaders {
            let id = loader.id();
            let library_bytes = self.resolve_library(id).map_or(0, |path| {
                std::fs::metadata(&path).map_or(0, |metadata| metadata.len())
            });
            availability.push(ProviderAvailability {
                id,
                state: loader.probe(profile),
                driver_version: if id.kind == ProviderKind::WebGpu {
                    profile
                        .gpus
                        .iter()
                        .find(|gpu| gpu.device_index == id.device_index)
                        .and_then(|gpu| gpu.driver_version.clone())
                } else {
                    profile
                        .npus
                        .iter()
                        .find(|npu| npu.device_index == id.device_index)
                        .and_then(|npu| npu.driver_version.clone())
                },
                library_bytes,
            });
        }
        availability.push(ProviderAvailability {
            id: ProviderId::cpu(),
            state: ProviderState::Loaded,
            driver_version: None,
            library_bytes: 0,
        });
        availability
    }
}

/// The provider a capable discrete GPU belongs to, for the tier offer (R10).
///
/// WebGPU is vendor-neutral: any discrete GPU on a supported platform can be
/// offered the same opt-in pack (ADR-0051).
fn gpu_provider(gpu: &GpuInfo) -> Option<ProviderId> {
    if !crate::webgpu::supported_here() {
        return None;
    }
    let _ = gpu.vendor;
    Some(ProviderId {
        kind: ProviderKind::WebGpu,
        supplier: seeky_core::EpSupplier::Native,
        device_index: gpu.device_index,
    })
}

/// The WebGPU provider as the availability layer sees it (SPEC-0012-R39).
///
/// Registration and device attachment happen when the first WebGPU session is
/// created (`crate::webgpu::configure`); this loader only reports whether the
/// platform, GPU, and plugin are present, so detection never loads a runtime.
pub(crate) struct WebGpuLoader {
    pub(crate) library: Option<PathBuf>,
}

impl EpLoader for WebGpuLoader {
    fn id(&self) -> ProviderId {
        ProviderId {
            kind: ProviderKind::WebGpu,
            supplier: seeky_core::EpSupplier::Native,
            device_index: 0,
        }
    }

    fn probe(&self, profile: &HardwareProfile) -> ProviderState {
        // The default probe has no GPU query, so its GPU field is `Unknown`,
        // not "none": only a GPU field that answered with no GPU refuses here.
        // An unknown field defers to the WebGPU EP's own adapter enumeration
        // at session creation, which fails closed to CPU with an event (R7).
        let gpu_possible = !profile.gpus.is_empty()
            || profile
                .probed
                .missing()
                .contains(&seeky_core::ProbeField::Gpu);
        if let Some(reason) = crate::webgpu::refusal(profile.os, profile.arch, gpu_possible) {
            return ProviderState::Refused(reason);
        }
        let Some(library) = &self.library else {
            return ProviderState::Refused(ProviderRefusal::NotProvisioned);
        };
        if !library.is_file() {
            return ProviderState::Refused(ProviderRefusal::NotProvisioned);
        }
        ProviderState::Provisioned
    }

    fn licence(&self) -> EpLicence {
        // ONNX Runtime and the WebGPU plugin are MIT (ADR-0022 allowed).
        EpLicence::Allowed
    }

    fn compiled_cache_dir(&self, _key: &CompiledCacheKey) -> Option<PathBuf> {
        None
    }

    fn register(&self, _session: &mut crate::session::SessionBuilder) -> Result<(), ProviderError> {
        // The plugin API attaches devices instead of appending a provider by
        // name; session creation owns that step (R39).
        Err(ProviderError::Library)
    }
}

fn load_gpu_tier(path: &Path) -> GpuTierState {
    let Ok(bytes) = std::fs::read(path) else {
        return GpuTierState::default();
    };
    match serde_json::from_slice::<GpuTierState>(&bytes) {
        Ok(state) if state.schema_version == GPU_TIER_SCHEMA_VERSION => state,
        _ => GpuTierState::default(),
    }
}

fn save_gpu_tier(path: &Path, state: &GpuTierState) -> Result<(), ProviderError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| ProviderError::Measure)?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|_| ProviderError::Measure)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, &bytes).map_err(|_| ProviderError::Measure)?;
    std::fs::rename(&temporary, path).map_err(|_| ProviderError::Measure)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod webgpu_tests;
