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
    Backend, GovernorHint, GpuInfo, HardwareProfile, MeasurementTable,
    PROVIDER_DIAGNOSTICS_SCHEMA_VERSION, PowerState, ProviderAvailability, ProviderDiagnostics,
    ProviderEvent, ProviderEventSink, ProviderId, ProviderKind, ProviderPolicy, ProviderRefusal,
    ProviderState, RefusalScope, Selection, SelectionInputs, SequencedProviderEventSink, Workload,
    select_with,
};
use std::collections::VecDeque;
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
    /// Off unless the user turned it on: the default mode then leaves a
    /// dedicated card to the searches (ADR-0125 decision 4). On, it allows the
    /// card for indexing on mains power. Full speed does not read it.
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
            use_gpu_for_background_indexing: false,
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
    /// The graphics card the user chose in Settings, if any.
    pub(crate) chosen_gpu: Option<&'a GpuInfo>,
}

/// Whether the card that WebGPU would use is a dedicated one. Without a choice
/// of the user it takes the fastest card, which is a dedicated one if there is
/// one.
pub(crate) fn webgpu_uses_dedicated_gpu(
    profile: Option<&HardwareProfile>,
    chosen: Option<&GpuInfo>,
) -> bool {
    chosen.map_or_else(
        || profile.is_some_and(|profile| profile.gpus.iter().any(|gpu| gpu.is_discrete)),
        |gpu| gpu.is_discrete,
    )
}

/// Which workloads a component's sessions serve (SPEC-0012-R49).
///
/// A component is measured and selected for the workloads it actually runs, so
/// nothing is selected for a workload it never serves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ComponentWorkloads {
    /// Queries only: the reranker. `Indexing` is never evaluated, so a
    /// query-only component never reports an indexing refusal.
    QueryOnly,
    /// Indexing only: OCR. `Query` is never evaluated, so a component whose
    /// workload was never measured no longer refuses the accelerator with
    /// `NotMeasured` for a workload it does not serve.
    IndexingOnly,
    /// Both, from independent sessions (R52): the text embedder.
    QueryAndIndexing,
}

impl ComponentWorkloads {
    /// Whether the `Query` workload belongs to this component.
    fn includes_query(self) -> bool {
        matches!(self, Self::QueryOnly | Self::QueryAndIndexing)
    }

    /// Whether the `Indexing` workload belongs to this component.
    fn includes_indexing(self) -> bool {
        matches!(self, Self::IndexingOnly | Self::QueryAndIndexing)
    }
}

/// What one component load should use, and why (SPEC-0012-R4, R8, R9, R12).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionDecision {
    /// The policy handed to `seeky-infer` for this component's sessions.
    pub(crate) policy: ProviderPolicy,
    pub(crate) indexing_policy: Option<ProviderPolicy>,
    /// The pure selection for each workload that was evaluated.
    pub(crate) selections: Vec<(Workload, Selection)>,
    /// Refusals worth reporting through [`ProviderEvent::ProviderRefused`],
    /// each with the workload whose selection refused it (SPEC-0012-R47).
    pub(crate) refusals: Vec<(Workload, ProviderId, ProviderRefusal)>,
}

impl SessionDecision {
    /// Whether a session of this component belongs on an accelerator, also when
    /// it cannot be there now (SPEC-0012-R70).
    pub(crate) fn asks_accelerator(&self) -> bool {
        [Some(self.policy), self.indexing_policy]
            .into_iter()
            .flatten()
            .any(|policy| policy != ProviderPolicy::Explicit(ProviderKind::Cpu))
    }

    /// The policies a component's session configuration takes, given whether the
    /// indexer is running (SPEC-0012-R56).
    ///
    /// `Auto` selects both workloads even while the indexer is paused, so the
    /// diagnostics show the provider the measurement really chose. A paused
    /// indexer still builds the `Indexing` session, but on CPU: R56's placeholder
    /// keeps the workload ready while the embedder holds no accelerator memory.
    /// Without it a paused `Query = WebGpu` component would build its indexing
    /// session on the pack — the very session the pause exists to avoid — and a
    /// resume would keep indexing there. Resuming, or a governor mode change,
    /// re-decides and rebuilds the session with the indexing policy this returns.
    pub(crate) fn session_policies(
        &self,
        paused: bool,
    ) -> (ProviderPolicy, Option<ProviderPolicy>) {
        if paused {
            (
                self.policy,
                Some(ProviderPolicy::Explicit(ProviderKind::Cpu)),
            )
        } else {
            (self.policy, self.indexing_policy)
        }
    }
}

/// The scoped `ProviderRefused` events of one load decision (SPEC-0012-R47).
///
/// `model_id`, `revision`, and `component` name the component about to load
/// (its §5.16 selection key); each refusal keeps the workload its selection
/// was for.
pub(crate) fn refusal_events(
    refusals: &[(Workload, ProviderId, ProviderRefusal)],
    model_id: &str,
    revision: &str,
    component: &str,
) -> Vec<ProviderEvent> {
    refusals
        .iter()
        .map(
            |(workload, provider, reason)| ProviderEvent::ProviderRefused {
                provider: *provider,
                reason: *reason,
                scope: Some(RefusalScope {
                    model_id: model_id.to_string(),
                    revision: revision.to_string(),
                    component: component.to_string(),
                    workload: *workload,
                }),
            },
        )
        .collect()
}

/// Resolve the provider policy for a component about to be loaded.
///
/// `requested` is the configured policy (the `providers.policy` override or the
/// v1 backend selector). Under `Auto` the pure selector is consulted for the
/// workloads `workloads` says the component serves; with no measurement for the
/// tuple it answers CPU, which is passed on as `Explicit(Cpu)` so an unmeasured
/// provider can never reach a session (SPEC-0012-R4). An explicit policy is
/// passed through, because `seeky-infer` owns the attempt, the parity gate, the
/// fallback, and the `InferEvent`s that report it (SPEC-0012-R6, R7, R8). Only
/// the power rule can turn its indexing into CPU here (R9).
///
/// The caller applies the independent policies to text sessions (R52) or uses
/// `policy` for a component with a single workload (R49).
pub(crate) fn session_decision(
    runtime: &ProviderRuntime<'_>,
    settings: &ProviderSettings,
    requested: ProviderPolicy,
    model_revision: &str,
    variant_id: &str,
    workloads: ComponentWorkloads,
) -> SessionDecision {
    if let ProviderPolicy::Explicit(kind) = requested {
        // Explicit policies are honoured for every workload; only availability
        // and the power policy can stop them (SPEC-0012-R8). `seeky-infer`
        // reports the CPU fallback of a provider that is not available. The
        // exception is a search that the CPU answers at least as fast (R69).
        let searches_on_cpu = workloads == ComponentWorkloads::QueryAndIndexing
            && settings.measure_on_first_use
            && cpu_searches_as_fast(runtime, kind, model_revision, variant_id);
        // The same power rule as under `Auto` (R9). It is about a graphics
        // card, so no other provider is asked.
        let refusals: Vec<(Workload, ProviderId, ProviderRefusal)> =
            if kind == ProviderKind::WebGpu && workloads.includes_indexing() {
                select_for(
                    runtime,
                    settings,
                    runtime.measurements,
                    requested,
                    Workload::Indexing,
                    model_revision,
                    variant_id,
                )
                .refused
                .into_iter()
                .filter(|(_, reason)| *reason == ProviderRefusal::PowerPolicy)
                .map(|(provider, reason)| (Workload::Indexing, provider, reason))
                .collect()
            } else {
                Vec::new()
            };
        let cpu = ProviderPolicy::Explicit(ProviderKind::Cpu);
        let (policy, indexing_policy) = if !refusals.is_empty() {
            let no_search_on_it = searches_on_cpu || workloads == ComponentWorkloads::IndexingOnly;
            (if no_search_on_it { cpu } else { requested }, Some(cpu))
        } else if searches_on_cpu {
            (cpu, Some(requested))
        } else {
            (requested, None)
        };
        return SessionDecision {
            policy,
            indexing_policy,
            selections: Vec::new(),
            refusals,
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

    let query = workloads.includes_query().then(|| {
        select_for(
            runtime,
            settings,
            measurements,
            ProviderPolicy::Auto,
            Workload::Query,
            model_revision,
            variant_id,
        )
    });
    let indexing = workloads.includes_indexing().then(|| {
        select_for(
            runtime,
            settings,
            measurements,
            ProviderPolicy::Auto,
            Workload::Indexing,
            model_revision,
            variant_id,
        )
    });

    let chosen = |selection: &Option<Selection>| {
        selection
            .as_ref()
            .map_or(ProviderKind::Cpu, |selection| selection.chosen.kind)
    };
    // A component with one workload serves that workload's choice from both
    // policies, so no caller can matter-of-factly build a second session (R49).
    let query_kind = chosen(&query);
    let indexing_kind = chosen(&indexing);
    let (policy, indexing_policy) = match workloads {
        ComponentWorkloads::QueryOnly => (ProviderPolicy::Explicit(query_kind), None),
        ComponentWorkloads::IndexingOnly => (
            ProviderPolicy::Explicit(indexing_kind),
            Some(ProviderPolicy::Explicit(indexing_kind)),
        ),
        ComponentWorkloads::QueryAndIndexing => (
            ProviderPolicy::Explicit(query_kind),
            Some(ProviderPolicy::Explicit(indexing_kind)),
        ),
    };

    let mut selections = Vec::with_capacity(2);
    selections.extend(query.map(|selection| (Workload::Query, selection)));
    selections.extend(indexing.map(|selection| (Workload::Indexing, selection)));

    let mut refusals: Vec<(Workload, ProviderId, ProviderRefusal)> = Vec::new();
    for (workload, selection) in &selections {
        for (provider, reason) in &selection.refused {
            let entry = (*workload, *provider, *reason);
            if !refusals.contains(&entry) {
                refusals.push(entry);
            }
        }
    }

    SessionDecision {
        policy,
        indexing_policy,
        selections,
        refusals,
    }
}

/// Whether valid records of both show that `kind` does not answer a query
/// faster than the CPU (SPEC-0012-R69).
fn cpu_searches_as_fast(
    runtime: &ProviderRuntime<'_>,
    kind: ProviderKind,
    model_revision: &str,
    variant_id: &str,
) -> bool {
    if kind == ProviderKind::Cpu {
        return false;
    }
    let query = |provider: ProviderId, driver_version: Option<&str>| {
        runtime.measurements.record_for_driver(
            provider,
            model_revision,
            variant_id,
            Workload::Query,
            driver_version,
        )
    };
    let Some(cpu) = query(ProviderId::cpu(), None) else {
        return false;
    };
    runtime
        .availability
        .iter()
        .filter(|provider| provider.id.kind == kind)
        .find_map(|provider| query(provider.id, provider.driver_version.as_deref()))
        .and_then(|accelerator| accelerator.metric.improvement_over(&cpu.metric))
        .is_some_and(|improvement| improvement <= 0.0)
}

fn select_for(
    runtime: &ProviderRuntime<'_>,
    settings: &ProviderSettings,
    measurements: &MeasurementTable,
    policy: ProviderPolicy,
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
        policy,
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
    select_with(&inputs, |id| match id.kind {
        ProviderKind::Cpu => false,
        ProviderKind::WebGpu => webgpu_uses_dedicated_gpu(runtime.profile, runtime.chosen_gpu),
        _ => discrete.contains(&id.device_index),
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
/// (SPEC-0012 §4.3, R11). Every event gets a process-monotonic sequence
/// number when it is recorded (SPEC-0012-R47).
#[derive(Default)]
pub(crate) struct ProviderEvents {
    log: Mutex<EventLog>,
    sink: Mutex<Option<Arc<dyn SequencedProviderEventSink>>>,
}

/// The retained events, each with its sequence number, and the next number.
#[derive(Default)]
struct EventLog {
    events: VecDeque<(u64, ProviderEvent)>,
    next_seq: u64,
}

impl ProviderEvents {
    /// Install the sink the shell provides; events emitted afterwards reach it.
    pub(crate) fn install(&self, sink: Arc<dyn SequencedProviderEventSink>) {
        if let Ok(mut slot) = self.sink.lock() {
            *slot = Some(sink);
        }
    }

    /// Number one event, record it, bound the history, and forward it.
    ///
    /// The number is assigned under the retention lock and the event is
    /// forwarded while that lock is held, so the shell receives events in
    /// sequence order and a sequence number is never reused (SPEC-0012-R47).
    /// The sink must not call back into this log.
    pub(crate) fn emit(&self, event: ProviderEvent) {
        // SPEC-0017-R8: selections and refusals reach the local log.
        crate::diagnostics::provider_event(&event);
        let sink = self
            .sink
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(Arc::clone));
        let Ok(mut log) = self.log.lock() else {
            return;
        };
        let seq = log.next_seq;
        log.next_seq = seq.saturating_add(1);
        if let Some(sink) = sink {
            sink.on_provider_event(seq, &event);
        }
        if log.events.len() >= MAX_RETAINED_PROVIDER_EVENTS {
            log.events.pop_front();
        }
        log.events.push_back((seq, event));
    }

    /// Report every refusal of one load decision (SPEC-0012-R47).
    ///
    /// Called with each load decision, never deduplicated per process, so a
    /// changed reason or an evicted event is reported again.
    pub(crate) fn emit_all(&self, events: Vec<ProviderEvent>) {
        for event in events {
            self.emit(event);
        }
    }

    /// The versioned diagnostics envelope (SPEC-0012 §4.3, R47).
    pub(crate) fn diagnostics(&self) -> ProviderDiagnostics {
        let Ok(log) = self.log.lock() else {
            return ProviderDiagnostics::default();
        };
        ProviderDiagnostics {
            schema_version: PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
            first_seq: log.events.front().map_or(log.next_seq, |(seq, _)| *seq),
            events: log.events.iter().map(|(_, event)| event.clone()).collect(),
        }
    }

    /// Number of retained events.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.log.lock().map(|log| log.events.len()).unwrap_or(0)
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
