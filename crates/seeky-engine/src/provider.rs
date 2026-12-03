//! Engine-side provider surface: the `providers.*` configuration, the pure
//! per-workload provider decision used when sessions are created, and the
//! forwarding of [`ProviderEvent`]s to the shell's diagnostics sink
//! (SPEC-0012 §4.3, §4.5, R4, R8, R9, R11, R12).
//!
//! Everything here is additive to the v1 engine API: no `EngineStatus` field,
//! no `EngineEvents` method, and no `SearchResponse` payload changes
//! (SPEC-0012 §4.3, SPEC-0002-R25). The selection itself is
//! [`seeky_core::select_with`], written once in `seeky-core`; this module only
//! supplies its inputs from the engine and turns the answer into the
//! `SessionConfig` that `seeky-infer` receives.
//!
//! Requirement IDs refer to
//! `docs/specs/SPEC-0012-execution-providers-and-npu.md`.

use crate::{EngineError, Result};
use seeky_core::{
    Backend, GovernorHint, HardwareProfile, MeasurementTable, PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
    PowerState, ProviderAvailability, ProviderDiagnostics, ProviderEvent, ProviderEventSink,
    ProviderId, ProviderKind, ProviderPolicy, ProviderRefusal, ProviderState, Selection,
    SelectionInputs, Workload, select_with,
};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

/// Upper bound on provider events the engine retains for the diagnostics
/// screen; the surface is a status view, not a log file (SPEC-0012-R11).
pub const MAX_RETAINED_PROVIDER_EVENTS: usize = 256;

/// Setting keys owned by SPEC-0012 §4.5.
pub(crate) const KEY_POLICY: &str = "providers.policy";
pub(crate) const KEY_AUTO_MIN_IMPROVEMENT: &str = "providers.auto_min_improvement";
pub(crate) const KEY_MAX_MEASUREMENT_MS: &str = "providers.max_measurement_ms";
pub(crate) const KEY_MEASURE_ON_FIRST_USE: &str = "providers.measure_on_first_use";
pub(crate) const KEY_PROBE_TIMEOUT_MS: &str = "providers.probe_timeout_ms";
pub(crate) const KEY_COMPILE_TIMEOUT_MS: &str = "providers.compile_timeout_ms";
pub(crate) const KEY_COMPILED_CACHE_ENABLED: &str = "providers.compiled_cache_enabled";
pub(crate) const KEY_ENERGY_REPORTING: &str = "providers.energy_reporting";
/// `providers.use_gpu_for_background_indexing` (SPEC-0012-R9, ADR-0050).
pub(crate) const KEY_USE_GPU_FOR_BACKGROUND_INDEXING: &str =
    "providers.use_gpu_for_background_indexing";
/// User dismissal of the WebGPU pack offer (SPEC-0012-R10, SPEC-0014-R69).
pub(crate) const KEY_WEBGPU_OFFER_DISMISSED: &str = "providers.webgpu_offer_dismissed";

/// The effective `providers.*` configuration (SPEC-0012 §4.5).
///
/// Defaults are the spec's, except `compiled_cache_enabled`: WP-5.2 owns the
/// EP-context compile, so this build reports the shipped value (off) and never
/// claims a cache it does not use (decision log D-0067).
#[derive(Clone, Debug, PartialEq)]
pub struct ProviderSettings {
    /// `providers.policy`; `None` when unset, so the v1 [`Backend`] selector
    /// decides (a shell that writes the key takes precedence over it).
    pub policy: Option<ProviderPolicy>,
    /// `providers.auto_min_improvement`, the fraction over CPU that `Auto`
    /// requires before it may leave CPU (SPEC-0012-R4).
    pub auto_min_improvement: f64,
    /// `providers.max_measurement_ms` per candidate (SPEC-0012-R5).
    pub max_measurement_ms: u64,
    /// `providers.measure_on_first_use` (SPEC-0012-R5).
    pub measure_on_first_use: bool,
    /// `providers.probe_timeout_ms` per hardware-probe field (SPEC-0012-R3).
    pub probe_timeout_ms: u64,
    /// `providers.compile_timeout_ms` per EP-context compile (WP-5.2).
    pub compile_timeout_ms: u64,
    /// `providers.compiled_cache_enabled`; off until WP-5.2 owns compiles.
    pub compiled_cache_enabled: bool,
    /// `providers.energy_reporting` (WP-5.2, ADR-0025).
    pub energy_reporting: bool,
    /// `providers.use_gpu_for_background_indexing` (SPEC-0012-R9).
    ///
    /// Default `true`. The value is consulted only once a WebGPU pack is
    /// installed; this build persists it and does not select a GPU from it
    /// (power and full-speed enforcement is WP-5.8).
    pub use_gpu_for_background_indexing: bool,
    /// Whether the user dismissed the WebGPU pack offer (SPEC-0012-R10).
    ///
    /// `false` until [`Engine::dismiss_webgpu_pack_offer`](crate::Engine::dismiss_webgpu_pack_offer).
    /// A reset clears it so the offer may be raised again.
    pub webgpu_offer_dismissed: bool,
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            policy: None,
            auto_min_improvement: 0.10,
            max_measurement_ms: 2_000,
            measure_on_first_use: true,
            probe_timeout_ms: 250,
            compile_timeout_ms: 120_000,
            compiled_cache_enabled: false,
            energy_reporting: true,
            use_gpu_for_background_indexing: true,
            webgpu_offer_dismissed: false,
        }
    }
}

impl ProviderSettings {
    /// Read the `providers.*` keys through `lookup`.
    ///
    /// A value this build cannot parse is ignored and the default is kept: a
    /// persisted setting must never brick startup (the same rule the v1
    /// backend selector follows). Explicit callers get a typed error from
    /// [`parse_policy`] instead.
    pub(crate) fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let mut settings = Self::default();
        if let Some(value) = lookup(KEY_POLICY)
            && let Some(policy) = parse_policy(&value)
        {
            settings.policy = Some(policy);
        }
        if let Some(value) = lookup(KEY_AUTO_MIN_IMPROVEMENT)
            && let Some(improvement) = parse_improvement(&value)
        {
            settings.auto_min_improvement = improvement;
        }
        if let Some(value) = lookup(KEY_MAX_MEASUREMENT_MS)
            && let Some(millis) = parse_millis(&value)
        {
            settings.max_measurement_ms = millis;
        }
        if let Some(value) = lookup(KEY_MEASURE_ON_FIRST_USE)
            && let Some(flag) = parse_bool(&value)
        {
            settings.measure_on_first_use = flag;
        }
        if let Some(value) = lookup(KEY_PROBE_TIMEOUT_MS)
            && let Some(millis) = parse_millis(&value)
        {
            settings.probe_timeout_ms = millis;
        }
        if let Some(value) = lookup(KEY_COMPILE_TIMEOUT_MS)
            && let Some(millis) = parse_millis(&value)
        {
            settings.compile_timeout_ms = millis;
        }
        if let Some(value) = lookup(KEY_COMPILED_CACHE_ENABLED)
            && let Some(flag) = parse_bool(&value)
        {
            settings.compiled_cache_enabled = flag;
        }
        if let Some(value) = lookup(KEY_ENERGY_REPORTING)
            && let Some(flag) = parse_bool(&value)
        {
            settings.energy_reporting = flag;
        }
        if let Some(value) = lookup(KEY_USE_GPU_FOR_BACKGROUND_INDEXING)
            && let Some(flag) = parse_bool(&value)
        {
            settings.use_gpu_for_background_indexing = flag;
        }
        if let Some(value) = lookup(KEY_WEBGPU_OFFER_DISMISSED)
            && let Some(flag) = parse_bool(&value)
        {
            settings.webgpu_offer_dismissed = flag;
        }
        settings
    }

    /// The v1 backend selector's policy, unless `providers.policy` overrides it.
    #[must_use]
    pub(crate) fn policy_for(&self, backend: Backend) -> ProviderPolicy {
        self.policy.unwrap_or_else(|| backend_policy(backend))
    }
}

/// The v1 `Backend` selector mapped onto a provider policy (SPEC-0005 §4.2).
pub(crate) fn backend_policy(backend: Backend) -> ProviderPolicy {
    match backend {
        // ADR-0016/ADR-0025: `Auto` is CPU-only until SPEC-0012 measures an
        // accelerator (WP-0.6 K3, audit A2). `Cpu` is an explicit choice, so a
        // measurement can never move it off CPU (SPEC-0012-R8).
        Backend::Auto => ProviderPolicy::Auto,
        Backend::Cpu => ProviderPolicy::Explicit(ProviderKind::Cpu),
        Backend::WebGpu => ProviderPolicy::Explicit(ProviderKind::WebGpu),
        Backend::Npu => ProviderPolicy::Explicit(ProviderKind::OpenVino),
    }
}

/// The setting value that expresses `policy` in `providers.policy`.
#[must_use]
pub(crate) fn policy_setting(policy: ProviderPolicy) -> &'static str {
    match policy {
        ProviderPolicy::Auto => "auto",
        ProviderPolicy::Explicit(kind) => kind.label(),
    }
}

/// Parse `providers.policy`: `auto`, `cpu`, a provider name, or the v1 `npu`
/// alias (which selects the OpenVINO EP).
#[must_use]
pub(crate) fn parse_policy(value: &str) -> Option<ProviderPolicy> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(ProviderPolicy::Auto),
        "cpu" => Some(ProviderPolicy::Explicit(ProviderKind::Cpu)),
        "openvino" | "npu" => Some(ProviderPolicy::Explicit(ProviderKind::OpenVino)),
        "qnn" => Some(ProviderPolicy::Explicit(ProviderKind::Qnn)),
        "vitisai" => Some(ProviderPolicy::Explicit(ProviderKind::VitisAi)),
        "coreml" => Some(ProviderPolicy::Explicit(ProviderKind::CoreMl)),
        "webgpu" | "gpu" => Some(ProviderPolicy::Explicit(ProviderKind::WebGpu)),
        _ => None,
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_millis(value: &str) -> Option<u64> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|millis| *millis > 0)
}

fn parse_improvement(value: &str) -> Option<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|improvement| improvement.is_finite() && (0.0..=1.0).contains(improvement))
}

/// The engine's view of one selection call (SPEC-0012 §4.2, §5.3).
pub(crate) struct ProviderRuntime<'a> {
    /// Detected profile; `None` before the provider layer has probed.
    pub(crate) profile: Option<&'a HardwareProfile>,
    /// Providers this process can offer right now.
    pub(crate) availability: &'a [ProviderAvailability],
    /// Persisted measurements.
    pub(crate) measurements: &'a MeasurementTable,
    /// Governor hint, consumed but never redefined (SPEC-0005 §4.2).
    pub(crate) governor: GovernorHint,
}

/// What one component load should use, and why (SPEC-0012-R4, R8, R9, R12).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionDecision {
    /// The policy handed to `seeky-infer` for this component's sessions.
    pub(crate) policy: ProviderPolicy,
    pub(crate) indexing_policy: Option<ProviderPolicy>,
    /// The pure selection for each workload that was evaluated.
    pub(crate) selections: Vec<(Workload, Selection)>,
    /// Refusals worth reporting through [`ProviderEvent::ProviderRefused`].
    pub(crate) refusals: Vec<(ProviderId, ProviderRefusal)>,
}

impl SessionDecision {
    /// Non-text components still use a shared provider when serving both workloads.
    pub(crate) fn shared_policy(&self) -> ProviderPolicy {
        match self.selections.as_slice() {
            [(_, query), (_, indexing)] if query.chosen.kind != indexing.chosen.kind => {
                ProviderPolicy::Explicit(ProviderKind::Cpu)
            }
            _ => self.policy,
        }
    }
}

/// Resolve the provider policy for a component about to be loaded.
///
/// `requested` is the configured policy (the `providers.policy` override or the
/// v1 backend selector). Under `Auto` the pure selector is consulted per
/// workload; with no measurement for the tuple it answers CPU, which is passed
/// on as `Explicit(Cpu)` so an unmeasured provider can never reach a session
/// (SPEC-0012-R4). An explicit policy is passed through unchanged, because
/// `seeky-infer` owns the attempt, the parity gate, the fallback, and the
/// `InferEvent`s that report it (SPEC-0012-R6, R7, R8).
///
/// The caller applies the independent policies to text sessions (R52) or uses
/// `shared_policy` for a component with a shared session configuration.
pub(crate) fn session_decision(
    runtime: &ProviderRuntime<'_>,
    settings: &ProviderSettings,
    requested: ProviderPolicy,
    model_revision: &str,
    variant_id: &str,
    indexing_running: bool,
) -> SessionDecision {
    if let ProviderPolicy::Explicit(kind) = requested {
        // Explicit policies are honoured for every workload; only availability
        // and the power policy can stop them, and `seeky-infer` reports the
        // CPU fallback for those (SPEC-0012-R8).
        return SessionDecision {
            policy: ProviderPolicy::Explicit(kind),
            indexing_policy: None,
            selections: Vec::new(),
            refusals: Vec::new(),
        };
    }

    // `measure_on_first_use = false` behaves as an empty table: nothing has
    // been measured, so `Auto` stays on CPU (SPEC-0012-R4, §4.5).
    let empty;
    let measurements = if settings.measure_on_first_use {
        runtime.measurements
    } else {
        empty = MeasurementTable::empty();
        &empty
    };

    let query = select_for(
        runtime,
        settings,
        measurements,
        Workload::Query,
        model_revision,
        variant_id,
    );
    let indexing = indexing_running.then(|| {
        select_for(
            runtime,
            settings,
            measurements,
            Workload::Indexing,
            model_revision,
            variant_id,
        )
    });

    let policy = ProviderPolicy::Explicit(query.chosen.kind);
    let indexing_policy = ProviderPolicy::Explicit(
        indexing
            .as_ref()
            .map_or(ProviderKind::Cpu, |selection| selection.chosen.kind),
    );

    let mut refusals: Vec<(ProviderId, ProviderRefusal)> = Vec::new();
    for selection in std::iter::once(&query).chain(indexing.iter()) {
        for (provider, reason) in &selection.refused {
            let entry = (*provider, *reason);
            if !refusals.contains(&entry) {
                refusals.push(entry);
            }
        }
    }

    let mut selections = vec![(Workload::Query, query)];
    selections.extend(indexing.map(|selection| (Workload::Indexing, selection)));

    SessionDecision {
        policy,
        indexing_policy: Some(indexing_policy),
        selections,
        refusals,
    }
}

fn select_for(
    runtime: &ProviderRuntime<'_>,
    settings: &ProviderSettings,
    measurements: &MeasurementTable,
    workload: Workload,
    model_revision: &str,
    variant_id: &str,
) -> Selection {
    let power = runtime
        .profile
        .map_or(PowerState::Unknown, |profile| profile.power);
    let inputs = SelectionInputs {
        model_revision,
        variant_id,
        workload,
        providers: runtime.availability,
        measurements,
        power,
        governor: runtime.governor,
        policy: ProviderPolicy::Auto,
        use_gpu_for_background_indexing: settings.use_gpu_for_background_indexing,
        min_improvement: settings.auto_min_improvement,
    };
    let discrete = runtime
        .profile
        .map(|profile| {
            profile
                .gpus
                .iter()
                .filter(|gpu| gpu.is_discrete)
                .map(|gpu| gpu.device_index)
                .collect::<Vec<u8>>()
        })
        .unwrap_or_default();
    select_with(&inputs, |id| {
        id.kind != ProviderKind::Cpu && discrete.contains(&id.device_index)
    })
}

/// The CPU-only availability list used before the provider layer exists.
#[must_use]
pub(crate) fn cpu_only_availability() -> Vec<ProviderAvailability> {
    vec![ProviderAvailability {
        id: ProviderId::cpu(),
        state: ProviderState::Loaded,
        driver_version: None,
        library_bytes: 0,
    }]
}

/// Retains the engine's provider events and forwards them to the shell.
///
/// The engine installs one of these on the `seeky-infer` registry, so the
/// shell's sink and the engine's diagnostics see the same stream
/// (SPEC-0012 §4.3, R11).
#[derive(Default)]
pub(crate) struct ProviderEvents {
    events: Mutex<VecDeque<ProviderEvent>>,
    sink: Mutex<Option<Arc<dyn ProviderEventSink>>>,
    refusals: Mutex<HashSet<(ProviderId, ProviderRefusal)>>,
}

impl ProviderEvents {
    /// Install the sink the shell provides; events emitted afterwards reach it.
    pub(crate) fn install(&self, sink: Arc<dyn ProviderEventSink>) {
        if let Ok(mut slot) = self.sink.lock() {
            *slot = Some(sink);
        }
    }

    /// Record one event, forward it to the shell sink, and bound the history.
    pub(crate) fn emit(&self, event: ProviderEvent) {
        // SPEC-0017-R8: selections and refusals reach the local log.
        crate::diagnostics::provider_event(&event);
        let sink = self
            .sink
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(Arc::clone));
        if let Some(sink) = sink {
            sink.on_provider_event(&event);
        }
        if let Ok(mut events) = self.events.lock() {
            if events.len() >= MAX_RETAINED_PROVIDER_EVENTS {
                events.pop_front();
            }
            events.push_back(event);
        }
    }

    /// Report one engine-side refusal once per process (§5.1: a refused state
    /// is cached for the process, so one event per tuple is enough).
    pub(crate) fn emit_refusal_once(&self, provider: ProviderId, reason: ProviderRefusal) {
        if let Ok(mut seen) = self.refusals.lock()
            && !seen.insert((provider, reason))
        {
            return;
        }
        self.emit(ProviderEvent::ProviderRefused { provider, reason });
    }

    /// The versioned diagnostics envelope (SPEC-0012 §4.3).
    pub(crate) fn diagnostics(&self) -> ProviderDiagnostics {
        let events = self
            .events
            .lock()
            .map(|events| events.iter().cloned().collect())
            .unwrap_or_default();
        ProviderDiagnostics {
            schema_version: PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
            events,
        }
    }

    /// Number of retained events.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.events.lock().map(|events| events.len()).unwrap_or(0)
    }
}

impl ProviderEventSink for ProviderEvents {
    fn on_provider_event(&self, event: &ProviderEvent) {
        self.emit(event.clone());
    }
}

/// Parse a shell-supplied policy string, or a typed input error.
pub(crate) fn parse_policy_or_error(value: &str) -> Result<ProviderPolicy> {
    parse_policy(value)
        .ok_or_else(|| EngineError::InvalidInput(format!("unknown provider policy: {value}")))
}

#[cfg(test)]
mod tests;
