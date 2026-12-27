//! Diagnostic log events (SPEC-0017 R8, R10, R11, R13; WP-8.6).
//!
//! The engine only emits `tracing` events; the desktop shell's subscriber
//! writes them to the local log (SPEC-0002 §9.5.3). Every field here is a
//! public identifier, an enum token, a count, or a duration: never a path,
//! a file name, document or query text, or an error message (R4). A failure
//! is logged by its error *kind*, because an error's text may carry a path.

use crate::indexing::CoreSamples;
use crate::{EngineError, RebuildFailure};
use seeky_core::{
    ActiveModelDescriptor, Emission, GenerationState, GovernorStatus, JobCounts,
    ProviderBenchmarkReport, ProviderEvent, StorageEvent,
};
use seeky_store::{RebuildError, Rebuilt};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// The stable token of an engine error's kind, for logs (never its text).
pub(crate) fn error_kind(error: &EngineError) -> &'static str {
    match error {
        EngineError::NotFound(_) => "not_found",
        EngineError::InvalidInput(_) => "invalid_input",
        EngineError::ModelUnavailable(_) => "model_unavailable",
        EngineError::Storage(_) => "storage",
        EngineError::Inference(_) => "inference",
        EngineError::Extraction(_) => "extraction",
        EngineError::Watcher(_) => "watcher",
        EngineError::Io(_) => "io",
        EngineError::Internal(_) => "internal",
        EngineError::MetadataUnavailable(_) => "metadata_unavailable",
        EngineError::SearchBusy => "search_busy",
        EngineError::NetworkRoot => "network_root",
        EngineError::AssetUnavailable(_) => "asset_unavailable",
        EngineError::ProvisionFailed(_) => "provision_failed",
    }
}

// ---------------------------------------------------------------------------
// R8: transitions
// ---------------------------------------------------------------------------

/// The governor mode or power state changed (R8).
pub(crate) fn governor_changed(status: &GovernorStatus) {
    tracing::info!(
        event = "governor.changed",
        mode = status.mode.as_str(),
        reason = status.reason.as_str(),
        power = ?status.power,
        allow_discrete_gpu = status.allow_discrete_gpu,
        "governor changed"
    );
}

/// A provider was chosen or refused, or a GPU tier was offered (R8). The
/// other provider events (detection, measurements, compiled-cache reads) are
/// `debug`: the startup record already carries the hardware.
pub(crate) fn provider_event(event: &ProviderEvent) {
    match event {
        ProviderEvent::ProviderSelected {
            model_id,
            revision,
            component,
            workload,
            provider,
        } => tracing::info!(
            event = "provider.selected",
            model = %model_id,
            revision = %revision,
            component = %component,
            workload = ?workload,
            provider = %provider.label(),
            "provider selected"
        ),
        ProviderEvent::ProviderRefused {
            provider,
            reason,
            scope,
        } => tracing::info!(
            event = "provider.refused",
            provider = %provider.label(),
            reason = ?reason,
            refusal_scope = ?scope,
            "provider refused"
        ),
        ProviderEvent::GpuTierOffered { provider } => tracing::info!(
            event = "provider.gpu_tier_offered",
            provider = %provider.label(),
            "GPU tier offered"
        ),
        ProviderEvent::HardwareDetected { .. } => {
            tracing::debug!(event = "provider.hardware_detected", "hardware detected");
        }
        ProviderEvent::ProviderMeasured { measurement } => tracing::debug!(
            event = "provider.measured",
            provider = %measurement.provider.label(),
            variant = %measurement.variant_id,
            "provider measured"
        ),
        ProviderEvent::CompiledCacheHit {
            provider,
            variant_id,
        } => tracing::debug!(
            event = "provider.compiled_cache_hit",
            provider = %provider.label(),
            variant = %variant_id,
            "compiled cache hit"
        ),
        ProviderEvent::CompiledCacheMiss {
            provider,
            variant_id,
        } => tracing::debug!(
            event = "provider.compiled_cache_miss",
            provider = %provider.label(),
            variant = %variant_id,
            "compiled cache miss"
        ),
    }
}

/// One privacy-safe record per speed-test component (SPEC-0012-R57).
/// Counts and timings only: never probe text, a document or query string, a
/// file name, or a path (R29). The verdict is R58's, so the log names exactly
/// what `Auto` will take for the component and, when measured, each text
/// workload.
pub(crate) fn benchmark_report(report: &ProviderBenchmarkReport) {
    for component in &report.components {
        let cpu = component.cpu;
        let cpu_spread = cpu.spread;
        let gpu = component.webgpu;
        let gpu_spread = gpu.and_then(|timing| timing.spread);
        let embedder = report.embedder_winners;
        tracing::info!(
            event = "provider.speed_test",
            component = ?component.component,
            weight = component.weight,
            cpu_median_ms = cpu.median_ms,
            cpu_p25_ms = ?cpu_spread.map(|spread| spread.p25),
            cpu_p75_ms = ?cpu_spread.map(|spread| spread.p75),
            cpu_samples = cpu.samples,
            cpu_capped = cpu.capped,
            webgpu_median_ms = ?gpu.map(|timing| timing.median_ms),
            webgpu_p25_ms = ?gpu_spread.map(|spread| spread.p25),
            webgpu_p75_ms = ?gpu_spread.map(|spread| spread.p75),
            webgpu_samples = ?gpu.map(|timing| timing.samples),
            webgpu_capped = ?gpu.map(|timing| timing.capped),
            speedup_ratio = ?component.speedup_ratio,
            winner = ?component.winner,
            ocr_lines = ?component.ocr_lines,
            embedder_query_winner = ?embedder.map(|winners| winners.query),
            embedder_indexing_winner = ?embedder.map(|winners| winners.indexing),
            elapsed_ms = report.elapsed_ms,
            "provider speed test"
        );
    }
}

/// The speed test ran before the lanes yielded within the wait bound
/// (SPEC-0012-R60). Counts and a flag only.
pub(crate) fn benchmark_contended(contended: bool) {
    if contended {
        tracing::info!(
            event = "provider.speed_test",
            benchmark_contended = true,
            "speed test ran while indexing was still in flight"
        );
    }
}

/// Times each step of an engine shutdown, so the log of a slow exit names the
/// step that waited (SPEC-0007 §5.9). Step names and durations only.
pub(crate) struct ShutdownSteps(Instant);

impl ShutdownSteps {
    pub(crate) fn start() -> Self {
        Self(Instant::now())
    }

    /// `step` ended now, and the next one begins.
    pub(crate) fn done(&mut self, step: &'static str) {
        let elapsed = std::mem::replace(&mut self.0, Instant::now()).elapsed();
        tracing::info!(
            event = "index.shutdown",
            step,
            elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            "engine shutdown step ended"
        );
    }
}

/// A rebuild of a damaged index ended (SPEC-0006-R82). The counts and the size
/// of the damaged database are known only for a rebuild that was done.
pub(crate) fn index_rebuild(
    outcome: Result<Rebuilt, (RebuildFailure, Option<&RebuildError>)>,
    started: Instant,
) {
    let rebuilt = outcome.ok();
    let (failure, cause) = outcome.err().unzip();
    tracing::info!(
        event = "index.rebuild",
        outcome = failure.map_or("rebuilt", RebuildFailure::code),
        folders = rebuilt.map(|done| done.folders),
        settings = rebuilt.map(|done| done.settings),
        size_bytes = rebuilt.map(|done| done.size),
        // The text of a store error is a kind or a code, never a path (R4).
        cause = cause.flatten().map(tracing::field::display),
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "index rebuild ended"
    );
}

/// The text embedding model loaded (R8).
pub(crate) fn model_loaded(descriptor: &ActiveModelDescriptor) {
    tracing::info!(
        event = "model.loaded",
        role = ?descriptor.role,
        model = %descriptor.id,
        revision = %descriptor.revision,
        variant = %descriptor.variant_id,
        precision = descriptor.precision.label(),
        provider = ?descriptor.provider,
        "model loaded"
    );
}

/// The text embedding model failed to load (R8); the error by kind only.
pub(crate) fn model_load_failed(revision: &str, error: &EngineError) {
    tracing::warn!(
        event = "model.load_failed",
        revision = %revision,
        error_kind = error_kind(error),
        "model load failed"
    );
}

/// A store lifecycle event: a generation begun, promoted, retired, abandoned,
/// or collected (R8), or a disk condition.
pub(crate) fn storage_event(event: &StorageEvent) {
    match event {
        StorageEvent::GenerationStateChanged {
            channel,
            generation,
            state,
        } => {
            let transition = match state {
                GenerationState::Building => "begun",
                GenerationState::Active => "promoted",
                GenerationState::Retired => "retired",
                GenerationState::Abandoned => "abandoned",
                GenerationState::Collected => "collected",
            };
            tracing::info!(
                event = "generation.changed",
                channel = %channel.0,
                generation = generation.0,
                transition,
                "generation {transition}"
            );
        }
        StorageEvent::DiskFull => tracing::warn!(event = "store.disk_full", "disk full"),
        StorageEvent::LowDisk { available } => tracing::warn!(
            event = "store.low_disk",
            available_mb = available / (1024 * 1024),
            "low disk space"
        ),
        StorageEvent::InstanceInvalid { generation, kind } => tracing::warn!(
            event = "store.instance_invalid",
            generation = generation.0,
            kind = ?kind,
            "index instance invalid; it will be rebuilt"
        ),
        StorageEvent::PageVersionsReady => {
            tracing::info!(event = "store.page_versions_ready", "store upgraded");
        }
    }
}

// ---------------------------------------------------------------------------
// R13: a root that never completed a walk
// ---------------------------------------------------------------------------

/// Tracks which roots completed a walk in this process and warns once for a
/// root that has not, five minutes after the check first saw it (R13).
///
/// Every engine open reconciles every root (SPEC-0007-R27), so a root that
/// existed before this run is walked again here; "first seen" is the first
/// check after the root was added or the engine opened.
#[derive(Debug, Default)]
pub(crate) struct UnscannedMonitor {
    first_seen_ms: HashMap<String, i64>,
    reported: HashSet<String>,
}

impl UnscannedMonitor {
    /// How long a root may go without a completed walk.
    pub(crate) const GRACE_MS: i64 = 5 * 60_000;

    /// The roots to warn about at `now_ms`. `walked` says whether a walk of
    /// that root completed in this process; `walking` is true while a walk
    /// runs (a long first walk is progress, not a stall).
    pub(crate) fn observe(
        &mut self,
        now_ms: i64,
        roots: &[String],
        walked: impl Fn(&str) -> bool,
        walking: bool,
    ) -> Vec<String> {
        self.first_seen_ms.retain(|id, _| roots.contains(id));
        self.reported.retain(|id| roots.contains(id));
        let mut due = Vec::new();
        for root in roots {
            let first = *self.first_seen_ms.entry(root.clone()).or_insert(now_ms);
            if walking || walked(root) || self.reported.contains(root) {
                continue;
            }
            if now_ms.saturating_sub(first) >= Self::GRACE_MS {
                self.reported.insert(root.clone());
                due.push(root.clone());
            }
        }
        due
    }
}

/// A registered root never completed a walk (R13). `root` is the engine's
/// opaque root id, never its path.
pub(crate) fn root_unscanned(root: &str) {
    tracing::warn!(
        event = "index.root_unscanned",
        root = %root,
        minutes = UnscannedMonitor::GRACE_MS / 60_000,
        "folder added but never scanned"
    );
}

// ---------------------------------------------------------------------------
// R17: watcher state (ADR-0092). `root` is the opaque root id, never a path.

/// A root's watcher entered a degraded state, or changed kind (R17).
pub(crate) fn watcher_state_changed(root: &str, kind: &str, partial: bool, occurrences: u32) {
    tracing::warn!(
        event = "watcher.state_changed",
        root = %root,
        kind = %kind,
        partial,
        occurrences,
        "live updates degraded for a folder"
    );
}

/// The same watcher failure again: debug only (R17).
pub(crate) fn watcher_error_repeated(root: &str, kind: &str, occurrences: u32) {
    tracing::debug!(
        event = "watcher.error_repeated",
        root = %root,
        kind = %kind,
        occurrences,
        "watcher error repeated"
    );
}

/// A benign or ignored watcher error: debug only (R17).
pub(crate) fn watcher_error_ignored(root: &str, kind: &str) {
    tracing::debug!(
        event = "watcher.error_ignored",
        root = %root,
        kind = %kind,
        "watcher error ignored"
    );
}

/// A degraded root's watcher is back (R17).
pub(crate) fn watcher_recovered(root: &str, kind: &str) {
    tracing::info!(
        event = "watcher.recovered",
        root = %root,
        kind = %kind,
        "live updates restored for a folder"
    );
}

/// A degraded root is reconciled instead of watched (R17; throttled).
pub(crate) fn watcher_fallback_reconcile(root: &str) {
    tracing::info!(
        event = "watcher.fallback_reconcile",
        root = %root,
        "reconciling a folder whose live updates are degraded"
    );
}

/// The OS reported lost events for a root (R17; throttled).
pub(crate) fn watcher_rescan(root: &str) {
    tracing::info!(
        event = "watcher.rescan",
        root = %root,
        "watcher lost events; reconciling the folder"
    );
}

/// The watch worker panicked and restarts (R17).
pub(crate) fn watcher_worker_restarted(restarts: u32, delay_ms: u64) {
    tracing::warn!(
        event = "watcher.worker_restarted",
        restarts,
        delay_ms,
        "watch worker restarted after a failure"
    );
}

/// At most one event per `(event, root)` per minute (R17).
#[derive(Debug, Default)]
pub(crate) struct LogThrottle {
    last: HashMap<(&'static str, String), std::time::Instant>,
}

impl LogThrottle {
    const INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

    /// Whether `event` for `root` may be logged at `now`; records it if so.
    pub(crate) fn allow(
        &mut self,
        event: &'static str,
        root: &str,
        now: std::time::Instant,
    ) -> bool {
        let key = (event, root.to_string());
        match self.last.get(&key) {
            Some(at) if now.saturating_duration_since(*at) < Self::INTERVAL => false,
            _ => {
                self.last.insert(key, now);
                true
            }
        }
    }
}

// ---------------------------------------------------------------------------
// R10: periodic indexing summary
// ---------------------------------------------------------------------------

/// What one lane did in a summary interval.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LaneSummary {
    pub pending: u64,
    pub in_flight: u64,
    pub failed: u64,
    /// Jobs that reached `done`, `skipped`, or `failed` in the interval.
    pub settled: u64,
    /// `settled` per second over the interval.
    pub rate_per_s: f64,
    /// The share of the lane's work on efficient cores in the interval, in
    /// percent; `None` without a sample (R18).
    pub efficient_cores: Option<u8>,
}

/// One `index.summary` event's values (R10).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IndexSummary {
    pub interval_s: f64,
    pub lanes: [LaneSummary; 3],
    /// Passages that gained a vector in the active text generation; `None` when
    /// the interval starts or ends while the store counts.
    pub passages_settled: Option<u64>,
    /// Embedded and all passages; `None` while the store counts them.
    pub coverage: Option<(u64, u64)>,
    pub mode: &'static str,
    pub power: String,
    pub rss_mb: u64,
}

/// Inputs one summary check reads (all already computed by the scheduler).
pub(crate) struct SummaryInput<'a> {
    pub now_ms: i64,
    pub counts: &'a [JobCounts; 3],
    pub in_flight: [u64; 3],
    /// Embedded and all passages; `None` while the store counts them.
    pub coverage: Option<(u64, u64)>,
    pub mode: &'static str,
    pub power: String,
    pub rss_bytes: u64,
    /// Of each lane since the engine started (SPEC-0007-R78).
    pub cores: [CoreSamples; 3],
}

/// Cadence and interval baseline of the R10 summary.
#[derive(Debug, Default)]
pub(crate) struct SummaryMonitor {
    next_check_ms: i64,
    baseline: Option<Baseline>,
}

#[derive(Clone, Copy, Debug)]
struct Baseline {
    at_ms: i64,
    settled: [u64; 3],
    passages_embedded: Option<u64>,
    cores: [CoreSamples; 3],
}

fn settled(counts: &JobCounts) -> u64 {
    counts
        .done
        .saturating_add(counts.skipped)
        .saturating_add(counts.failed)
}

impl SummaryMonitor {
    /// The shortest time between two summaries.
    pub(crate) const INTERVAL_MS: i64 = 60_000;

    /// Whether a check is due at `now_ms`; a due check arms the next one.
    pub(crate) fn due(&mut self, now_ms: i64) -> bool {
        if now_ms < self.next_check_ms {
            return false;
        }
        self.next_check_ms = now_ms.saturating_add(Self::INTERVAL_MS);
        true
    }

    /// Advance the baseline; `Some` when a lane has pending or in-flight work
    /// and a previous check gives an interval to measure.
    pub(crate) fn observe(&mut self, input: &SummaryInput<'_>) -> Option<IndexSummary> {
        let now = Baseline {
            at_ms: input.now_ms,
            settled: [0, 1, 2].map(|index| settled(&input.counts[index])),
            passages_embedded: input.coverage.map(|(embedded, _)| embedded),
            cores: input.cores,
        };
        let previous = self.baseline.replace(now)?;
        let busy =
            (0..3).any(|index| input.counts[index].pending > 0 || input.in_flight[index] > 0);
        if !busy {
            return None;
        }
        let interval_ms = input.now_ms.saturating_sub(previous.at_ms).max(1);
        let interval_s = interval_ms as f64 / 1000.0;
        let lanes = [0, 1, 2].map(|index| {
            let done = now.settled[index].saturating_sub(previous.settled[index]);
            LaneSummary {
                pending: input.counts[index].pending,
                in_flight: input.in_flight[index],
                failed: input.counts[index].failed,
                settled: done,
                rate_per_s: done as f64 / interval_s,
                efficient_cores: now.cores[index].since(previous.cores[index]).percent(),
            }
        });
        Some(IndexSummary {
            interval_s,
            lanes,
            passages_settled: now
                .passages_embedded
                .zip(previous.passages_embedded)
                .map(|(now, before)| now.saturating_sub(before)),
            coverage: input.coverage,
            mode: input.mode,
            power: input.power.clone(),
            rss_mb: input.rss_bytes / (1024 * 1024),
        })
    }
}

/// Emit one `index.summary` event (R10).
pub(crate) fn index_summary(summary: &IndexSummary) {
    let [fast, semantic, visual] = summary.lanes;
    let coverage = summary.coverage.map_or_else(
        || "counting".to_owned(),
        |(embedded, total)| format!("{embedded}/{total}"),
    );
    tracing::info!(
        event = "index.summary",
        interval_s = summary.interval_s.round() as u64,
        fast_pending = fast.pending,
        fast_in_flight = fast.in_flight,
        fast_failed = fast.failed,
        fast_settled = fast.settled,
        fast_rate = format_args!("{:.2}", fast.rate_per_s),
        semantic_pending = semantic.pending,
        semantic_in_flight = semantic.in_flight,
        semantic_failed = semantic.failed,
        semantic_settled = semantic.settled,
        semantic_rate = format_args!("{:.2}", semantic.rate_per_s),
        visual_pending = visual.pending,
        visual_in_flight = visual.in_flight,
        visual_failed = visual.failed,
        visual_settled = visual.settled,
        visual_rate = format_args!("{:.2}", visual.rate_per_s),
        fast_efficient_cores = fast.efficient_cores,
        semantic_efficient_cores = semantic.efficient_cores,
        visual_efficient_cores = visual.efficient_cores,
        passages_settled = summary.passages_settled,
        coverage = %coverage,
        mode = summary.mode,
        power = %summary.power,
        rss_mb = summary.rss_mb,
        "indexing summary"
    );
}

/// The engine names the efficient cores with CPU Sets, because too little of
/// the work ran on them (R18, SPEC-0007-R78).
pub(crate) fn cpu_sets_named(efficient_cores: u8) {
    tracing::info!(
        event = "index.cpu_sets",
        efficient_cores,
        "the indexing names its efficient cores"
    );
}

// ---------------------------------------------------------------------------
// R11: search summary
// ---------------------------------------------------------------------------

/// The stages a search summary reports, in emission order.
const STAGES: [Emission; 4] = [
    Emission::Instant,
    Emission::Hybrid,
    Emission::Refined,
    Emission::Reranked,
];

/// The most latency samples kept per stage and window.
const MAX_SAMPLES: usize = 10_000;

/// Search counts and per-stage latencies over one window (R11).
#[derive(Debug, Default)]
pub(crate) struct SearchStats {
    window_start_ms: Option<i64>,
    searches: u64,
    failures: u64,
    stage_ms: [Vec<u32>; 4],
}

/// One `search.summary` event's values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchSummary {
    pub searches: u64,
    pub failures: u64,
    /// `(stage, count, p50_ms, p95_ms)` for each stage that was emitted.
    pub stages: Vec<(&'static str, usize, u32, u32)>,
}

/// Nearest-rank percentile of sorted samples.
fn percentile(sorted: &[u32], percent: usize) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank.min(sorted.len()) - 1]
}

fn stage_slot(stage: Emission) -> usize {
    STAGES.iter().position(|known| *known == stage).unwrap_or(0)
}

fn stage_name(slot: usize) -> &'static str {
    ["instant", "hybrid", "refined", "reranked"][slot]
}

impl SearchStats {
    /// How long one summary window lasts.
    pub(crate) const WINDOW_MS: i64 = 15 * 60_000;

    /// One emission of `stage`, `elapsed_ns` after its session started.
    pub(crate) fn record_stage(&mut self, now_ms: i64, stage: Emission, elapsed_ns: u64) {
        self.window_start_ms.get_or_insert(now_ms);
        let samples = &mut self.stage_ms[stage_slot(stage)];
        if samples.len() < MAX_SAMPLES {
            let ms = u32::try_from(elapsed_ns / 1_000_000).unwrap_or(u32::MAX);
            samples.push(ms);
        }
    }

    /// One session reached its outcome. Returns a summary when the window
    /// has run its course.
    pub(crate) fn record_outcome(&mut self, now_ms: i64, failed: bool) -> Option<SearchSummary> {
        let start = *self.window_start_ms.get_or_insert(now_ms);
        self.searches = self.searches.saturating_add(1);
        if failed {
            self.failures = self.failures.saturating_add(1);
        }
        (now_ms.saturating_sub(start) >= Self::WINDOW_MS).then(|| self.take())
    }

    /// Close the window: the summary of what it saw, or `None` when no
    /// search ran. Used at shutdown and when the window expires.
    pub(crate) fn take(&mut self) -> SearchSummary {
        let stats = std::mem::take(self);
        let mut stages = Vec::new();
        for (slot, mut samples) in stats.stage_ms.into_iter().enumerate() {
            if samples.is_empty() {
                continue;
            }
            samples.sort_unstable();
            stages.push((
                stage_name(slot),
                samples.len(),
                percentile(&samples, 50),
                percentile(&samples, 95),
            ));
        }
        SearchSummary {
            searches: stats.searches,
            failures: stats.failures,
            stages,
        }
    }

    /// Whether any search ran in this window.
    pub(crate) fn is_empty(&self) -> bool {
        self.searches == 0 && self.stage_ms.iter().all(Vec::is_empty)
    }
}

/// Emit one `search.summary` event (R11).
pub(crate) fn search_summary(summary: &SearchSummary) {
    let stage = |name: &str| {
        summary
            .stages
            .iter()
            .find(|(stage, ..)| *stage == name)
            .map_or_else(
                || "-".to_string(),
                |(_, count, p50, p95)| format!("{count}/{p50}/{p95}"),
            )
    };
    tracing::info!(
        event = "search.summary",
        searches = summary.searches,
        failures = summary.failures,
        instant = %stage("instant"),
        hybrid = %stage("hybrid"),
        refined = %stage("refined"),
        reranked = %stage("reranked"),
        "search summary (per stage: count/p50 ms/p95 ms)"
    );
}

#[cfg(test)]
pub(crate) mod capture {
    //! A thread-local `tracing` capture for unit tests.
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::{Event, Level, Subscriber};
    use tracing_subscriber::layer::{Context, Layer};
    use tracing_subscriber::prelude::*;

    /// One captured event: its level and `name=value` fields, in order.
    #[derive(Clone, Debug)]
    pub(crate) struct Captured {
        pub level: Level,
        pub fields: Vec<(String, String)>,
    }

    impl Captured {
        pub(crate) fn get(&self, name: &str) -> Option<&str> {
            self.fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value.as_str())
        }

        pub(crate) fn names(&self) -> Vec<&str> {
            self.fields.iter().map(|(name, _)| name.as_str()).collect()
        }
    }

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<Captured>>>);

    struct Fields(Vec<(String, String)>);

    impl Visit for Fields {
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.push((field.name().to_string(), value.to_string()));
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0
                .push((field.name().to_string(), format!("{value:?}")));
        }
    }

    impl<S: Subscriber> Layer<S> for Recorder {
        fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
            let mut fields = Fields(Vec::new());
            event.record(&mut fields);
            if let Ok(mut events) = self.0.lock() {
                events.push(Captured {
                    level: *event.metadata().level(),
                    fields: fields.0,
                });
            }
        }
    }

    /// Run `body` with a capture installed on this thread.
    pub(crate) fn capture(body: impl FnOnce()) -> Vec<Captured> {
        // With a single subscriber, `tracing` asks only the thread that first meets a
        // log line whether anybody listens, and another test can be the first.
        let _second = tracing::Dispatch::new(tracing_subscriber::registry());
        let recorder = Recorder::default();
        let subscriber = tracing_subscriber::registry().with(recorder.clone());
        tracing::subscriber::with_default(subscriber, body);
        recorder
            .0
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }

    /// The captured events whose `event` field is `name`.
    pub(crate) fn named<'a>(events: &'a [Captured], name: &str) -> Vec<&'a Captured> {
        events
            .iter()
            .filter(|event| event.get("event") == Some(name))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::capture::{capture, named};
    use super::*;
    use crate::indexing::CoreShare;
    use seeky_core::{
        BenchmarkComponentKind, BenchmarkWinner, ChannelId, ComponentBenchmarkResult,
        EmbedderWorkloadWinners, EpSupplier, GenerationId, GovernorMode, Lane, MetricSpread,
        Modality, ModeChangeReason, ModelRole, PowerSource, Precision, ProbeTiming,
        ProviderBenchmarkReport, ProviderId, ProviderKind, ProviderRefusal, RefusalScope,
    };

    fn descriptor() -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "vendor/model".into(),
            revision: "r1".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "int8-cpu".into(),
            precision: Precision::Int8Dynamic,
            provider: ProviderKind::Cpu,
            dimension: Some(8),
            space_id: Some("space".into()),
            parity_group: None,
            tokenizer_revision: None,
            preprocessing: "none".into(),
            sha256: "0".repeat(64),
        }
    }

    // SPEC-0017-R8: each transition emits exactly one `info` event naming
    // the change with public identifiers only.
    #[test]
    fn transition_events_are_emitted_once() {
        let npu = ProviderId {
            kind: ProviderKind::OpenVino,
            supplier: EpSupplier::Native,
            device_index: 0,
        };
        let events = capture(|| {
            model_loaded(&descriptor());
            provider_event(&ProviderEvent::ProviderSelected {
                model_id: "vendor/model".into(),
                revision: "r1".into(),
                component: "text".into(),
                workload: seeky_core::Workload::Indexing,
                provider: ProviderId::cpu(),
            });
            provider_event(&ProviderEvent::ProviderRefused {
                provider: npu,
                reason: ProviderRefusal::NotProvisioned,
                scope: Some(RefusalScope {
                    model_id: "vendor/model".into(),
                    revision: "r1".into(),
                    component: "text".into(),
                    workload: seeky_core::Workload::Indexing,
                }),
            });
            governor_changed(&GovernorStatus {
                mode: GovernorMode::FullSpeed,
                reason: ModeChangeReason::User,
                power: PowerSource::Ac,
                ..GovernorStatus::default()
            });
            for state in [
                GenerationState::Building,
                GenerationState::Active,
                GenerationState::Collected,
            ] {
                storage_event(&StorageEvent::GenerationStateChanged {
                    channel: ChannelId::text(),
                    generation: GenerationId(4),
                    state,
                });
            }
        });
        for name in [
            "model.loaded",
            "provider.selected",
            "provider.refused",
            "governor.changed",
        ] {
            let found = named(&events, name);
            assert_eq!(found.len(), 1, "{name}: {events:?}");
            assert_eq!(found[0].level, tracing::Level::INFO, "{name}");
        }
        let loaded = named(&events, "model.loaded")[0];
        assert_eq!(loaded.get("model"), Some("vendor/model"));
        assert_eq!(loaded.get("variant"), Some("int8-cpu"));
        assert_eq!(
            named(&events, "provider.refused")[0].get("reason"),
            Some("NotProvisioned")
        );
        let refusal_scope = named(&events, "provider.refused")[0]
            .get("refusal_scope")
            .unwrap_or_default();
        assert!(refusal_scope.contains("vendor/model"));
        assert!(refusal_scope.contains("text"));
        assert!(refusal_scope.contains("Indexing"));
        assert_eq!(
            named(&events, "governor.changed")[0].get("mode"),
            Some("full_speed")
        );
        let generations: Vec<&str> = named(&events, "generation.changed")
            .iter()
            .filter_map(|event| event.get("transition"))
            .collect();
        assert_eq!(generations, ["begun", "promoted", "collected"]);
    }

    // SPEC-0012-R57: one record per component with the medians, spans, sample
    // counts, speedup, verdict, and (for OCR) the line count; counts and timings
    // only, never a probe string or a path.
    #[test]
    fn speed_test_log_carries_counts_and_timings_only() {
        let report = ProviderBenchmarkReport {
            winner: BenchmarkWinner::WebGpu,
            weighted_speedup: 1.4,
            components: vec![
                ComponentBenchmarkResult {
                    component: BenchmarkComponentKind::Embedder,
                    weight: 0.8,
                    cpu: ProbeTiming {
                        median_ms: 100.0,
                        spread: Some(MetricSpread {
                            p25: 90.0,
                            p75: 110.0,
                        }),
                        samples: 5,
                        capped: false,
                    },
                    webgpu: Some(ProbeTiming {
                        median_ms: 75.0,
                        spread: Some(MetricSpread {
                            p25: 70.0,
                            p75: 80.0,
                        }),
                        samples: 6,
                        capped: true,
                    }),
                    speedup_ratio: Some(100.0 / 75.0),
                    winner: BenchmarkWinner::WebGpu,
                    ocr_lines: None,
                    model_id: None,
                },
                ComponentBenchmarkResult {
                    component: BenchmarkComponentKind::Ocr,
                    weight: 0.2,
                    cpu: ProbeTiming {
                        median_ms: 1_340.0,
                        spread: None,
                        samples: 3,
                        capped: true,
                    },
                    webgpu: None,
                    speedup_ratio: None,
                    winner: BenchmarkWinner::Cpu,
                    ocr_lines: Some(24),
                    model_id: None,
                },
            ],
            elapsed_ms: 1_234,
            embedder_winners: Some(EmbedderWorkloadWinners {
                query: BenchmarkWinner::Cpu,
                indexing: BenchmarkWinner::WebGpu,
            }),
            gpu_device: None,
            routing: Vec::new(),
        };
        let events = capture(|| benchmark_report(&report));
        let logged = named(&events, "provider.speed_test");
        assert_eq!(logged.len(), 2, "{events:?}");

        let embedder = logged[0];
        assert_eq!(embedder.get("component"), Some("Embedder"));
        assert_eq!(embedder.get("cpu_median_ms"), Some("100.0"));
        assert_eq!(embedder.get("cpu_p25_ms"), Some("Some(90.0)"));
        assert_eq!(embedder.get("cpu_samples"), Some("5"));
        assert_eq!(embedder.get("webgpu_median_ms"), Some("Some(75.0)"));
        assert_eq!(embedder.get("webgpu_capped"), Some("Some(true)"));
        assert_eq!(embedder.get("winner"), Some("WebGpu"));
        assert_eq!(embedder.get("embedder_query_winner"), Some("Some(Cpu)"));
        assert_eq!(
            embedder.get("embedder_indexing_winner"),
            Some("Some(WebGpu)")
        );

        let ocr = logged[1];
        assert_eq!(ocr.get("component"), Some("Ocr"));
        assert_eq!(ocr.get("webgpu_median_ms"), Some("None"));
        assert_eq!(ocr.get("ocr_lines"), Some("Some(24)"));

        let all = format!("{events:?}");
        assert!(!all.contains("quarterly"), "{all}");
        assert!(!all.contains("synthetic"), "{all}");
        assert!(!all.contains("C:\\"), "{all}");
    }

    // SPEC-0017-R4/R8: a failed load is logged by kind; the error's text,
    // which may name a path, never reaches the event.
    #[test]
    fn model_load_failure_logs_the_kind_not_the_text() {
        let error = EngineError::ModelUnavailable("C:\\Users\\someone\\model".into());
        let events = capture(|| model_load_failed("r1", &error));
        let failed = named(&events, "model.load_failed");
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].level, tracing::Level::WARN);
        assert_eq!(failed[0].get("error_kind"), Some("model_unavailable"));
        let all = format!("{events:?}");
        assert!(!all.contains("someone"), "{all}");
    }

    // SPEC-0017-R13: one warning per root that has not completed a walk five
    // minutes after it was first seen; none while a walk runs.
    #[test]
    fn unscanned_root_warns_once_after_the_grace_period() {
        let mut monitor = UnscannedMonitor::default();
        let roots = vec!["root-a".to_string(), "root-b".to_string()];
        let walked = |root: &str| root == "root-b";
        assert!(monitor.observe(0, &roots, walked, false).is_empty());
        let grace = UnscannedMonitor::GRACE_MS;
        assert!(monitor.observe(grace - 1, &roots, walked, false).is_empty());
        assert!(
            monitor.observe(grace, &roots, walked, true).is_empty(),
            "a running walk is progress"
        );
        assert_eq!(monitor.observe(grace, &roots, walked, false), ["root-a"]);
        assert!(
            monitor.observe(grace * 3, &roots, walked, false).is_empty(),
            "warned once"
        );
        // A root added later gets its own grace period.
        let more = vec!["root-a".into(), "root-b".into(), "root-c".into()];
        assert!(monitor.observe(grace * 3, &more, walked, false).is_empty());
        assert_eq!(monitor.observe(grace * 4, &more, walked, false), ["root-c"]);

        let events = capture(|| root_unscanned("root-a"));
        let warned = named(&events, "index.root_unscanned");
        assert_eq!(warned.len(), 1);
        assert_eq!(warned[0].level, tracing::Level::WARN);
        assert_eq!(warned[0].get("root"), Some("root-a"));
    }

    fn counts(pending: u64, done: u64, failed: u64) -> JobCounts {
        JobCounts {
            pending,
            done,
            failed,
            ..JobCounts::default()
        }
    }

    // SPEC-0017-R10: a summary at most every 60 s while work is pending,
    // with per-lane settled counts and rates over the interval.
    #[test]
    fn summary_cadence_and_fields() {
        let mut monitor = SummaryMonitor::default();
        assert!(monitor.due(0));
        assert!(!monitor.due(SummaryMonitor::INTERVAL_MS - 1));
        assert!(monitor.due(SummaryMonitor::INTERVAL_MS));

        let first = [counts(100, 0, 0), counts(100, 0, 0), JobCounts::default()];
        fn input(now_ms: i64, counts: &[JobCounts; 3], embedded: u64) -> SummaryInput<'_> {
            SummaryInput {
                now_ms,
                counts,
                in_flight: [1, 2, 0],
                coverage: Some((embedded, 1_000)),
                mode: "default",
                power: "Ac".into(),
                rss_bytes: 300 * 1024 * 1024,
                cores: Default::default(),
            }
        }
        assert_eq!(
            monitor.observe(&input(0, &first, 0)),
            None,
            "the first check only sets the baseline"
        );
        let later = [counts(40, 58, 2), counts(70, 30, 0), JobCounts::default()];
        let summary = monitor
            .observe(&input(60_000, &later, 240))
            .expect("a summary while work is pending");
        assert_eq!(summary.lanes[0].settled, 60);
        assert!((summary.lanes[0].rate_per_s - 1.0).abs() < 1e-9);
        assert_eq!(summary.lanes[0].failed, 2);
        assert_eq!(summary.lanes[1].settled, 30);
        assert_eq!(summary.lanes[1].in_flight, 2);
        assert_eq!(summary.passages_settled, Some(240));
        assert_eq!(summary.rss_mb, 300);

        let idle = [counts(0, 98, 2), counts(0, 100, 0), JobCounts::default()];
        let mut quiet = SummaryInput {
            in_flight: [0; 3],
            ..input(120_000, &idle, 1_000)
        };
        assert_eq!(monitor.observe(&quiet), None, "no summary when idle");
        quiet.now_ms = 180_000;
        assert_eq!(monitor.observe(&quiet), None);

        let events = capture(|| index_summary(&summary));
        let found = named(&events, "index.summary");
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].names(),
            [
                "message",
                "event",
                "interval_s",
                "fast_pending",
                "fast_in_flight",
                "fast_failed",
                "fast_settled",
                "fast_rate",
                "semantic_pending",
                "semantic_in_flight",
                "semantic_failed",
                "semantic_settled",
                "semantic_rate",
                "visual_pending",
                "visual_in_flight",
                "visual_failed",
                "visual_settled",
                "visual_rate",
                "passages_settled",
                "coverage",
                "mode",
                "power",
                "rss_mb",
            ]
        );
        assert_eq!(found[0].get("coverage"), Some("240/1000"));
        assert_eq!(found[0].get("fast_rate"), Some("1.00"));
    }

    // SPEC-0017-R18: each lane's share on efficient cores in the interval, and
    // nothing for a lane without a sample.
    #[test]
    fn summary_carries_the_share_on_efficient_cores() {
        let mut monitor = SummaryMonitor::default();
        let busy = [counts(10, 0, 0), JobCounts::default(), JobCounts::default()];
        let mut count = CoreShare::default();
        let mut at = |now_ms, work: &[(Lane, bool)]| {
            for &(lane, efficient) in work {
                count.add(lane, efficient);
            }
            monitor.observe(&SummaryInput {
                now_ms,
                counts: &busy,
                in_flight: [0; 3],
                coverage: None,
                mode: "default",
                power: "Ac".into(),
                rss_bytes: 0,
                cores: count.lanes(),
            })
        };
        // Before the first check: part of no interval.
        assert_eq!(at(0, &[(Lane::Fast, false), (Lane::Semantic, true)]), None);
        let work = [
            (Lane::Fast, true),
            (Lane::Fast, true),
            (Lane::Fast, true),
            (Lane::Fast, false),
            (Lane::Semantic, false),
        ];
        let summary = at(60_000, &work).expect("a summary");
        assert_eq!(
            summary.lanes.map(|lane| lane.efficient_cores),
            [Some(75), Some(0), None]
        );
        let quiet = at(120_000, &[]).expect("a summary");

        let events = capture(|| {
            index_summary(&summary);
            index_summary(&quiet);
        });
        let found = named(&events, "index.summary");
        assert_eq!(found[0].get("fast_efficient_cores"), Some("75"));
        assert_eq!(found[0].get("semantic_efficient_cores"), Some("0"));
        assert_eq!(found[0].get("visual_efficient_cores"), None);
        for field in ["fast_efficient_cores", "semantic_efficient_cores"] {
            assert_eq!(found[1].get(field), None, "{field}");
        }
    }

    // SPEC-0017-R10, SPEC-0006-R65: zeros that mean "not counted yet" are never
    // logged as a coverage, nor is the jump at the end of the count as progress.
    #[test]
    fn summary_names_an_index_that_is_being_counted() {
        let mut monitor = SummaryMonitor::default();
        let busy = [counts(10, 0, 0), JobCounts::default(), JobCounts::default()];
        let mut at = |now_ms, coverage| {
            monitor.observe(&SummaryInput {
                now_ms,
                counts: &busy,
                in_flight: [0; 3],
                coverage,
                mode: "default",
                power: "Ac".into(),
                rss_bytes: 0,
                cores: Default::default(),
            })
        };
        assert_eq!(at(0, Some((500, 1_000))), None);
        let starts = at(60_000, None).expect("a summary");
        let ends = at(120_000, Some((600, 1_000))).expect("a summary");
        let after = at(180_000, Some((640, 1_000))).expect("a summary");
        assert_eq!(
            (starts.passages_settled, ends.passages_settled),
            (None, None)
        );
        assert_eq!(after.passages_settled, Some(40));

        let events = capture(|| index_summary(&starts));
        let found = named(&events, "index.summary");
        assert_eq!(found[0].get("coverage"), Some("counting"));
        assert_eq!(found[0].get("passages_settled"), None);
    }

    // SPEC-0017-R11: counts and nearest-rank p50/p95 per emitted stage; the
    // window closes after 15 minutes of a session with searches.
    #[test]
    fn search_summary_percentiles() {
        let mut stats = SearchStats::default();
        assert!(stats.is_empty());
        for ms in 1..=100_u64 {
            stats.record_stage(0, Emission::Instant, ms * 1_000_000);
            if ms % 2 == 0 {
                stats.record_stage(0, Emission::Refined, ms * 10_000_000);
            }
            assert_eq!(stats.record_outcome(0, ms == 7), None);
        }
        let closing = stats.record_outcome(SearchStats::WINDOW_MS, false);
        let summary = closing.expect("the window closed");
        assert_eq!(summary.searches, 101);
        assert_eq!(summary.failures, 1);
        assert_eq!(
            summary.stages,
            [("instant", 100, 50, 95), ("refined", 50, 500, 960)]
        );
        assert!(stats.is_empty(), "a closed window starts over");

        let events = capture(|| search_summary(&summary));
        let found = named(&events, "search.summary");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("instant"), Some("100/50/95"));
        assert_eq!(found[0].get("hybrid"), Some("-"));
    }

    #[test]
    fn percentile_of_one_sample_is_that_sample() {
        assert_eq!(percentile(&[7], 50), 7);
        assert_eq!(percentile(&[7], 95), 7);
        assert_eq!(percentile(&[], 95), 0);
    }

    // SPEC-0017-R17: every watcher event names the root by id and its kind
    // by token; none carries a path.
    #[test]
    fn watcher_events_carry_no_paths() {
        let events = capture(|| {
            watcher_state_changed("root-a", "resource_limit", false, 1);
            watcher_error_repeated("root-a", "resource_limit", 2);
            watcher_error_ignored("root-a", "benign");
            watcher_recovered("root-a", "resource_limit");
            watcher_fallback_reconcile("root-a");
            watcher_rescan("root-a");
            watcher_worker_restarted(1, 100);
        });
        assert_eq!(events.len(), 7);
        for event in &events {
            for (_, value) in &event.fields {
                assert!(!value.contains('/') && !value.contains('\\'), "{value}");
            }
        }
        let changed = named(&events, "watcher.state_changed");
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].level, tracing::Level::WARN);
        assert_eq!(changed[0].get("root"), Some("root-a"));
        assert_eq!(changed[0].get("kind"), Some("resource_limit"));
        assert_eq!(
            named(&events, "watcher.recovered")[0].level,
            tracing::Level::INFO
        );
        assert_eq!(
            named(&events, "watcher.error_repeated")[0].level,
            tracing::Level::DEBUG
        );
        assert_eq!(
            named(&events, "watcher.worker_restarted")[0].level,
            tracing::Level::WARN
        );
    }

    // SPEC-0017-R17: the rescan and fallback events log at most once a minute
    // per root.
    #[test]
    fn watcher_log_throttle_allows_one_event_per_minute_per_root() {
        let start = std::time::Instant::now();
        let mut throttle = LogThrottle::default();
        assert!(throttle.allow("watcher.rescan", "r1", start));
        assert!(!throttle.allow(
            "watcher.rescan",
            "r1",
            start + std::time::Duration::from_secs(59)
        ));
        assert!(throttle.allow("watcher.rescan", "r2", start));
        assert!(throttle.allow("watcher.fallback_reconcile", "r1", start));
        assert!(throttle.allow(
            "watcher.rescan",
            "r1",
            start + std::time::Duration::from_secs(60)
        ));
    }
}
