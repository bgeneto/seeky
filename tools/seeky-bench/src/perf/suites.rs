//! Measurement loops for the `perf` suites (SPEC-0003 R25, R26, section 5.5).
//!
//! Every loop takes an injected [`Clock`] and target trait so tests can drive
//! it deterministically; production wires them to the monotonic clock and the
//! SPEC-0002 v1.1 `Engine` API.

use crate::{Failure, Result};
use seeky_engine::SearchStage;
use seeky_eval::IndexingMetrics;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Monotonic nanosecond clock.
pub trait Clock: Send + Sync {
    /// Nanoseconds since an arbitrary fixed origin; never decreases.
    fn now_ns(&self) -> u64;

    /// Wait between two searches; the wait is never inside a measured sample.
    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Production clock backed by [`Instant`].
pub struct MonotonicClock {
    origin: Instant,
}

impl MonotonicClock {
    /// A clock whose origin is now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for MonotonicClock {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// Query-embedding cache condition of one measurement (`--query-cache`).
///
/// The engine keeps a process-local LRU of query embeddings
/// (`QueryCacheConfig.capacity`, 256 by default). A fixed query set repeated
/// over the same engine therefore hits it on every execution after the first,
/// which measures a cache lookup instead of an embedding. A run that reports
/// query-embedding or per-stage latency must say which condition it measured.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QueryCacheMode {
    /// Leave the engine's LRU in place. The v1 behavior and the default.
    #[default]
    Warm,
    /// Evict cached query embeddings before every execution, so each execution
    /// really embeds the query even when the set is at most 256 queries.
    Cold,
}

impl QueryCacheMode {
    /// Parse a `--query-cache` value.
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "warm" => Ok(Self::Warm),
            "cold" => Ok(Self::Cold),
            other => Err(Failure::usage(format!(
                "--query-cache must be cold or warm (got {other:?})"
            ))),
        }
    }

    /// Report label of the condition.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warm => "warm",
            Self::Cold => "cold",
        }
    }
}

/// One executed pipeline stage of one execution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StageSample {
    /// Stage that ran.
    pub stage: SearchStage,
    /// Its duration in nanoseconds.
    pub duration_ns: u64,
}

/// One measured execution: the arrival reading of the requested result, plus
/// the stage records the target reported when it opted into telemetry.
#[derive(Clone, Debug)]
pub struct QueryExecution {
    /// Clock reading at the requested result.
    pub finished_ns: u64,
    /// Per-stage timings of this execution; empty without telemetry.
    pub stages: Vec<StageSample>,
    /// The query-embedding duration when this execution embedded the query.
    pub query_embedding_ns: Option<u64>,
    /// What the reranker did, when the measured stage is the reranked one.
    pub reranker: Option<RerankerUse>,
}

/// What the reranker did in one search (SPEC-0003-R27).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RerankerUse {
    /// It read as many pairs as configured.
    All,
    /// It read fewer, for this reason.
    Fewer(&'static str),
    /// The list has no score of the model, for this reason.
    Skipped(&'static str),
}

/// The [`RerankerUse`] of all measured searches.
#[derive(Clone, Debug, Default)]
pub struct RerankerTally {
    searches: u64,
    skipped: BTreeMap<&'static str, u64>,
    fewer: BTreeMap<&'static str, u64>,
}

impl RerankerTally {
    pub(crate) fn count(&mut self, used: RerankerUse) {
        self.searches += 1;
        match used {
            RerankerUse::All => {}
            RerankerUse::Fewer(reason) => *self.fewer.entry(reason).or_default() += 1,
            RerankerUse::Skipped(reason) => *self.skipped.entry(reason).or_default() += 1,
        }
    }

    /// The counts in words; `None` when no search asked for the reranker.
    #[must_use]
    pub fn summary(&self) -> Option<String> {
        let counted = |reasons: &BTreeMap<&str, u64>| {
            let total: u64 = reasons.values().sum();
            let each: Vec<String> = reasons
                .iter()
                .map(|(reason, count)| format!("{reason} {count}"))
                .collect();
            let each = if each.is_empty() {
                String::new()
            } else {
                format!(" ({})", each.join(", "))
            };
            (total, each)
        };
        let (skipped, why_skipped) = counted(&self.skipped);
        let (fewer, why_fewer) = counted(&self.fewer);
        (self.searches > 0).then(|| {
            format!(
                "reranker skipped by {skipped} of {} searches{why_skipped}; read fewer pairs than \
                 configured in {fewer}{why_fewer}",
                self.searches
            )
        })
    }
}

/// One end-to-end search execution.
pub trait SearchTarget {
    /// Execute `query` and return the clock reading when its requested result
    /// arrives, or `None` if the query completes without that stage.
    fn run_query(&self, query: &str, clock: &dyn Clock) -> Result<Option<u64>>;

    /// Execute `query` and also report its stage timings and query-embedding
    /// duration (the opt-in telemetry of SPEC-0002 §10.4.4).
    ///
    /// The default delegates to [`SearchTarget::run_query`] and reports no
    /// stages, which is what a target without telemetry measures.
    fn run_query_detailed(&self, query: &str, clock: &dyn Clock) -> Result<Option<QueryExecution>> {
        Ok(self
            .run_query(query, clock)?
            .map(|finished_ns| QueryExecution {
                finished_ns,
                stages: Vec::new(),
                query_embedding_ns: None,
                reranker: None,
            }))
    }

    /// Evict cached query-embedding state before the next execution.
    ///
    /// The default does nothing (a target without a cache). A target backed by
    /// the engine's `QueryCache` clears it, which is what
    /// [`QueryCacheMode::Cold`] requires.
    fn evict_query_cache(&self) {}
}

/// One uncached batch-1 query embedding.
pub trait EmbeddingTarget {
    /// Embedding duration in nanoseconds, or `None` when no semantic model is
    /// active (not an error).
    fn embed_ns(&self, query: &str) -> Result<Option<u64>>;
}

/// Fixed query set and repetition count.
#[derive(Clone, Debug)]
pub struct QueryPlan {
    /// Fixed dev query texts, in dataset order (kept in memory only).
    pub queries: Vec<String>,
    /// Measured repetitions of the fixed set (warm-up excluded).
    pub repetitions: u64,
}

impl QueryPlan {
    /// Measured executions per stage.
    #[must_use]
    pub fn executions(&self) -> u64 {
        self.queries.len() as u64 * self.repetitions
    }
}

/// Measured search samples.
#[derive(Clone, Debug)]
pub struct SearchSamples {
    /// One latency sample per measured query execution, in milliseconds.
    pub samples_ms: Vec<f64>,
    /// Measured query executions.
    pub queries: u64,
    /// Measured repetitions.
    pub repetitions: u64,
    /// Executions that completed without emitting the requested stage.
    pub missing: u64,
    /// What the reranker did in the executions that asked for it.
    pub reranker: RerankerTally,
    /// Per-stage durations in milliseconds, keyed by the SPEC-0002 §10.4.4
    /// stage label. Empty when the target reported no telemetry.
    pub stages_ms: BTreeMap<&'static str, Vec<f64>>,
    /// Query-embedding durations in milliseconds, one per execution that
    /// embedded the query. Empty when the engine served no embedding.
    pub query_embedding_ms: Vec<f64>,
}

impl SearchSamples {
    fn empty(repetitions: u64, capacity: usize) -> Self {
        Self {
            samples_ms: Vec::with_capacity(capacity),
            queries: 0,
            repetitions,
            missing: 0,
            reranker: RerankerTally::default(),
            stages_ms: BTreeMap::new(),
            query_embedding_ms: Vec::new(),
        }
    }

    /// Keep one execution, or count it as missing the requested stage.
    fn record(&mut self, start_ns: u64, execution: Option<QueryExecution>) {
        let Some(execution) = execution else {
            self.missing += 1;
            return;
        };
        if let Some(used) = execution.reranker {
            self.reranker.count(used);
            // A search without the reranker is not a fast reranked one.
            if matches!(used, RerankerUse::Skipped(_)) {
                self.missing += 1;
                return;
            }
        }
        self.samples_ms
            .push(elapsed_ms(start_ns, execution.finished_ns));
        for stage in &execution.stages {
            self.stages_ms
                .entry(stage_label(stage.stage))
                .or_default()
                .push(stage.duration_ns as f64 / 1_000_000.0);
        }
        if let Some(duration_ns) = execution.query_embedding_ns {
            self.query_embedding_ms
                .push(duration_ns as f64 / 1_000_000.0);
        }
    }

    fn finish(self) -> Self {
        Self {
            queries: self.samples_ms.len() as u64,
            ..self
        }
    }
}

fn elapsed_ms(start: u64, end: u64) -> f64 {
    end.saturating_sub(start) as f64 / 1_000_000.0
}

fn require_queries(plan: &QueryPlan) -> Result<()> {
    if plan.queries.is_empty() {
        return Err(Failure::dataset("perf needs at least one dev query"));
    }
    if plan.repetitions == 0 {
        return Err(Failure::usage("--repetitions must be at least 1"));
    }
    Ok(())
}

/// Execute one warm-up query and discard its measurement.
fn warm_up(
    target: &dyn SearchTarget,
    query: &str,
    clock: &dyn Clock,
    cache: QueryCacheMode,
) -> Result<()> {
    if cache == QueryCacheMode::Cold {
        target.evict_query_cache();
    }
    target.run_query_detailed(query, clock)?;
    Ok(())
}

/// Execute one measured query.
fn measure_one(
    target: &dyn SearchTarget,
    query: &str,
    clock: &dyn Clock,
    cache: QueryCacheMode,
    samples: &mut SearchSamples,
) -> Result<()> {
    if cache == QueryCacheMode::Cold {
        target.evict_query_cache();
    }
    let start = clock.now_ns();
    let execution = target.run_query_detailed(query, clock)?;
    samples.record(start, execution);
    Ok(())
}

/// Warm-up pass over the fixed set (discarded), then `repetitions` timed
/// passes: one sample per query execution around the engine call, with the
/// engine's query cache left as it is ([`QueryCacheMode::Warm`]).
pub fn measure_search(
    clock: &dyn Clock,
    target: &dyn SearchTarget,
    plan: &QueryPlan,
) -> Result<SearchSamples> {
    measure_search_with(clock, target, plan, QueryCacheMode::Warm, Duration::ZERO)
}

/// Warm-up pass (discarded), then `repetitions` timed passes under `cache`.
///
/// In [`QueryCacheMode::Cold`] every execution, warm-up included, evicts the
/// engine's cached query embeddings first, so a fixed set of at most 256
/// queries measures an embedding per execution instead of a cache hit.
///
/// `gap` is the time between the end of a search and the start of each
/// measured one (SPEC-0003-R25).
pub fn measure_search_with(
    clock: &dyn Clock,
    target: &dyn SearchTarget,
    plan: &QueryPlan,
    cache: QueryCacheMode,
    gap: Duration,
) -> Result<SearchSamples> {
    require_queries(plan)?;
    for query in &plan.queries {
        warm_up(target, query, clock, cache)?;
    }
    let mut samples = SearchSamples::empty(
        plan.repetitions,
        usize::try_from(plan.executions()).unwrap_or(0),
    );
    for _ in 0..plan.repetitions {
        for query in &plan.queries {
            pause(clock, gap);
            measure_one(target, query, clock, cache, &mut samples)?;
        }
    }
    Ok(samples.finish())
}

/// Time the fixed set while `active()` holds (warm-indexing condition). Only
/// executions that both start and finish while active are kept; the loop
/// stops after `repetitions` passes or as soon as the condition ends.
pub fn measure_search_while(
    clock: &dyn Clock,
    target: &dyn SearchTarget,
    plan: &QueryPlan,
    active: &dyn Fn() -> bool,
) -> Result<SearchSamples> {
    measure_search_while_with(
        clock,
        target,
        plan,
        active,
        QueryCacheMode::Warm,
        Duration::ZERO,
    )
}

/// [`measure_search_while`] under an explicit query-cache condition, with
/// `gap` between the end of a search and the start of the next one.
pub fn measure_search_while_with(
    clock: &dyn Clock,
    target: &dyn SearchTarget,
    plan: &QueryPlan,
    active: &dyn Fn() -> bool,
    cache: QueryCacheMode,
    gap: Duration,
) -> Result<SearchSamples> {
    require_queries(plan)?;
    let mut samples = SearchSamples::empty(0, 0);
    let mut repetitions = 0;
    let mut searched = false;
    'outer: for _ in 0..plan.repetitions {
        for query in &plan.queries {
            // Indexing may end during the gap, so ask after it.
            if searched {
                pause(clock, gap);
            }
            searched = true;
            if !active() {
                break 'outer;
            }
            if cache == QueryCacheMode::Cold {
                target.evict_query_cache();
            }
            let start = clock.now_ns();
            let execution = target.run_query_detailed(query, clock)?;
            if !active() {
                break 'outer;
            }
            samples.record(start, execution);
        }
        repetitions += 1;
    }
    Ok(SearchSamples {
        repetitions,
        ..samples.finish()
    })
}

fn pause(clock: &dyn Clock, gap: Duration) {
    if !gap.is_zero() {
        clock.pause(gap);
    }
}

/// Batch-1 query-embedding latency over the fixed set: a discarded warm-up
/// pass, then `repetitions` passes. `None` when no semantic model is active.
pub fn measure_embedding(
    target: &dyn EmbeddingTarget,
    plan: &QueryPlan,
) -> Result<Option<SearchSamples>> {
    require_queries(plan)?;
    for query in &plan.queries {
        if target.embed_ns(query)?.is_none() {
            return Ok(None);
        }
    }
    let mut samples_ms = Vec::with_capacity(usize::try_from(plan.executions()).unwrap_or(0));
    for _ in 0..plan.repetitions {
        for query in &plan.queries {
            let Some(duration_ns) = target.embed_ns(query)? else {
                return Ok(None);
            };
            samples_ms.push(duration_ns as f64 / 1_000_000.0);
        }
    }
    Ok(Some(SearchSamples {
        queries: samples_ms.len() as u64,
        repetitions: plan.repetitions,
        samples_ms,
        missing: 0,
        reranker: RerankerTally::default(),
        stages_ms: BTreeMap::new(),
        query_embedding_ms: Vec::new(),
    }))
}

/// Milliseconds from `start_ns` to the first poll whose search found the
/// target; `None` when no poll within `max_polls` matched.
pub fn time_to_searchable(
    clock: &dyn Clock,
    start_ns: u64,
    max_polls: usize,
    poll: &mut dyn FnMut() -> Result<bool>,
) -> Result<Option<f64>> {
    for _ in 0..max_polls {
        if poll()? {
            return Ok(Some(elapsed_ms(start_ns, clock.now_ns())));
        }
    }
    Ok(None)
}

/// Every executed pipeline stage, in SPEC-0002 §10.4.4 canonical order.
pub const ALL_STAGES: [SearchStage; 10] = [
    SearchStage::Filename,
    SearchStage::Lexical,
    SearchStage::Dense,
    SearchStage::Fuse,
    SearchStage::Hydrate,
    SearchStage::Document,
    SearchStage::Dedupe,
    SearchStage::Rerank,
    SearchStage::Reaggregate,
    SearchStage::Snippets,
];

/// Report label of one executed stage: the SPEC-0002 §10.4.4 name, which is
/// also the telemetry schema-2 serialization of [`SearchStage`].
#[must_use]
pub fn stage_label(stage: SearchStage) -> &'static str {
    match stage {
        SearchStage::Filename => "filename",
        SearchStage::Lexical => "lexical",
        SearchStage::Dense => "dense",
        SearchStage::Fuse => "fuse",
        SearchStage::Hydrate => "hydrate",
        SearchStage::Document => "document",
        SearchStage::Dedupe => "dedupe",
        SearchStage::Rerank => "rerank",
        SearchStage::Reaggregate => "reaggregate",
        SearchStage::Snippets => "snippets",
    }
}

/// Bulk indexing throughput over one timed run.
pub fn indexing_throughput(
    files: u64,
    source_bytes: u64,
    passages: u64,
    elapsed_ns: u64,
    provider: &str,
) -> Result<IndexingMetrics> {
    if elapsed_ns == 0 {
        return Err(Failure::report(
            "indexing throughput is undefined for a zero duration",
        ));
    }
    let seconds = elapsed_ns as f64 / 1e9;
    Ok(IndexingMetrics {
        files_per_s: files as f64 / seconds,
        extract_mb_per_s: source_bytes as f64 / 1e6 / seconds,
        passages_per_s: passages as f64 / seconds,
        provider: provider.to_string(),
        samples: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    const MS: u64 = 1_000_000;

    /// Clock that only moves when a target advances it.
    #[derive(Default)]
    struct FakeClock {
        now: AtomicU64,
    }

    impl FakeClock {
        fn advance(&self, ns: u64) {
            self.now.fetch_add(ns, Ordering::SeqCst);
        }
    }

    impl Clock for FakeClock {
        fn now_ns(&self) -> u64 {
            self.now.load(Ordering::SeqCst)
        }

        fn pause(&self, duration: Duration) {
            self.advance(u64::try_from(duration.as_nanos()).expect("short pause"));
        }
    }

    /// Target whose every search takes 4 ms; it records when each one starts.
    #[derive(Default)]
    struct RecordingTarget {
        clock: FakeClock,
        starts_ms: Mutex<Vec<u64>>,
    }

    impl SearchTarget for RecordingTarget {
        fn run_query(&self, _query: &str, clock: &dyn Clock) -> Result<Option<u64>> {
            self.starts_ms
                .lock()
                .expect("starts")
                .push(clock.now_ns() / MS);
            self.clock.advance(4 * MS);
            Ok(Some(clock.now_ns()))
        }
    }

    #[test]
    fn the_gap_between_searches_is_not_measured() {
        // SPEC-0003-R25: the searches of the S5 ratio can be spaced, and the
        // space is no part of a sample.
        let gap = Duration::from_millis(300);
        let idle = RecordingTarget::default();
        let samples =
            measure_search_with(&idle.clock, &idle, &plan(2, 2), QueryCacheMode::Warm, gap)
                .expect("idle");
        assert_eq!(samples.samples_ms, vec![4.0; 4]);
        // Two warm-up searches back to back, then a gap before each sample.
        assert_eq!(
            *idle.starts_ms.lock().expect("starts"),
            [0, 4, 308, 612, 916, 1220]
        );

        let busy = RecordingTarget::default();
        let samples = measure_search_while_with(
            &busy.clock,
            &busy,
            &plan(2, 2),
            &|| true,
            QueryCacheMode::Warm,
            gap,
        )
        .expect("while indexing");
        assert_eq!(samples.samples_ms, vec![4.0; 4]);
        assert_eq!(*busy.starts_ms.lock().expect("starts"), [0, 304, 608, 912]);

        // Indexing that ends during a gap ends the loop: no further search.
        let ended = RecordingTarget::default();
        let samples = measure_search_while_with(
            &ended.clock,
            &ended,
            &plan(2, 2),
            &|| ended.clock.now_ns() < 100 * MS,
            QueryCacheMode::Warm,
            gap,
        )
        .expect("ended");
        assert_eq!(samples.samples_ms, vec![4.0]);
        assert_eq!(*ended.starts_ms.lock().expect("starts"), [0]);
    }

    /// Target with the engine's query-cache semantics: the first execution of a
    /// query embeds it, every later execution of a cached query is a hit that
    /// takes no measurable time.
    #[derive(Default)]
    struct CachingTarget {
        clock: FakeClock,
        cached: AtomicBool,
        evictions: AtomicU64,
        executions: Mutex<Vec<bool>>,
    }

    impl CachingTarget {
        fn evictions(&self) -> u64 {
            self.evictions.load(Ordering::SeqCst)
        }

        fn executions(&self) -> Vec<bool> {
            self.executions.lock().expect("executions").clone()
        }
    }

    impl SearchTarget for CachingTarget {
        fn run_query(&self, query: &str, clock: &dyn Clock) -> Result<Option<u64>> {
            Ok(self
                .run_query_detailed(query, clock)?
                .map(|execution| execution.finished_ns))
        }

        fn run_query_detailed(
            &self,
            _query: &str,
            clock: &dyn Clock,
        ) -> Result<Option<QueryExecution>> {
            let hit = self.cached.swap(true, Ordering::SeqCst);
            self.executions.lock().expect("executions").push(hit);
            let duration_ns = if hit { 0 } else { 4 * MS };
            self.clock.advance(duration_ns);
            Ok(Some(QueryExecution {
                finished_ns: clock.now_ns(),
                stages: vec![StageSample {
                    stage: SearchStage::Lexical,
                    duration_ns,
                }],
                query_embedding_ns: Some(duration_ns),
                reranker: None,
            }))
        }

        fn evict_query_cache(&self) {
            self.cached.store(false, Ordering::SeqCst);
            self.evictions.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn plan(queries: usize, repetitions: u64) -> QueryPlan {
        QueryPlan {
            queries: (0..queries).map(|index| format!("q{index}")).collect(),
            repetitions,
        }
    }

    #[test]
    fn stage_labels_match_the_serialized_names() {
        for stage in ALL_STAGES {
            let serialized = serde_json::to_value(stage).expect("stage serializes");
            assert_eq!(
                serde_json::Value::String(stage_label(stage).to_string()),
                serialized
            );
        }
    }

    #[test]
    fn perf_query_cache_mode_defaults_to_warm() {
        // SPEC-0003-R36: `warm` stays the default, so an existing invocation
        // measures exactly what it measured before this amendment.
        assert_eq!(QueryCacheMode::default(), QueryCacheMode::Warm);
        assert_eq!(
            QueryCacheMode::parse("warm").expect("warm"),
            QueryCacheMode::Warm
        );
        assert_eq!(
            QueryCacheMode::parse("cold").expect("cold"),
            QueryCacheMode::Cold
        );
        assert!(
            QueryCacheMode::parse("").is_err(),
            "an empty mode is refused"
        );
        assert_eq!(QueryCacheMode::Warm.as_str(), "warm");
        assert_eq!(QueryCacheMode::Cold.as_str(), "cold");
    }

    #[test]
    fn perf_cold_query_cache_measures_uncached_embedding() {
        // SPEC-0003-R25: a warm engine reports cache hits for a set of at most
        // 256 queries; `--query-cache cold` must evict before every execution
        // so the sample is the uncached embedding, never a 0 ms hit.
        let target = CachingTarget::default();
        let warm = measure_search_with(
            &target.clock,
            &target,
            &plan(3, 2),
            QueryCacheMode::Warm,
            Duration::ZERO,
        )
        .expect("warm");
        // Warm-up fills the cache, so every measured execution of the fixed set
        // is a hit: exactly the blind spot.
        assert!(warm.samples_ms.iter().all(|ms| *ms == 0.0));
        assert_eq!(target.evictions(), 0);
        assert!(warm.query_embedding_ms.iter().all(|ms| *ms == 0.0));

        // Cold evicts before the discarded warm-up and before every measured
        // execution, so each sample is a real embedding.
        target.cached.store(false, Ordering::SeqCst);
        target.executions.lock().expect("executions").clear();
        let cold = measure_search_with(
            &target.clock,
            &target,
            &plan(3, 2),
            QueryCacheMode::Cold,
            Duration::ZERO,
        )
        .expect("cold");
        assert_eq!(cold.samples_ms.len(), 6);
        // Three warm-up executions plus six measured ones, every one a miss.
        assert_eq!(target.evictions(), 9);
        assert!(target.executions().iter().all(|hit| !hit));
        for ms in &cold.samples_ms {
            assert!((ms - 4.0).abs() < f64::EPSILON, "{ms}");
        }
        assert_eq!(cold.query_embedding_ms.len(), 6);
        for ms in &cold.query_embedding_ms {
            assert!((ms - 4.0).abs() < f64::EPSILON, "{ms}");
        }
        // The per-stage breakdown is recorded under the SPEC-0002 stage label.
        assert_eq!(cold.stages_ms["lexical"].len(), 6);
        assert_eq!(cold.queries, 6);
    }

    #[test]
    fn uncached_executions_report_a_missing_stage_without_a_sample() {
        struct AbsentStage;
        impl SearchTarget for AbsentStage {
            fn run_query(&self, _query: &str, _clock: &dyn Clock) -> Result<Option<u64>> {
                Ok(None)
            }
        }
        let clock = FakeClock::default();
        let samples = measure_search_with(
            &clock,
            &AbsentStage,
            &plan(2, 3),
            QueryCacheMode::Cold,
            Duration::ZERO,
        )
        .expect("samples");
        assert_eq!(samples.queries, 0);
        assert_eq!(samples.missing, 6);
        assert!(samples.stages_ms.is_empty());
    }

    #[test]
    fn a_search_without_the_reranker_is_counted_and_not_timed() {
        // SPEC-0003-R25: it is not a fast reranked search.
        struct Scripted(Mutex<Vec<RerankerUse>>);
        impl SearchTarget for Scripted {
            fn run_query(&self, _query: &str, _clock: &dyn Clock) -> Result<Option<u64>> {
                unreachable!("the detailed run is measured")
            }

            fn run_query_detailed(
                &self,
                _query: &str,
                clock: &dyn Clock,
            ) -> Result<Option<QueryExecution>> {
                Ok(Some(QueryExecution {
                    finished_ns: clock.now_ns(),
                    stages: Vec::new(),
                    query_embedding_ns: None,
                    reranker: self.0.lock().expect("script").pop(),
                }))
            }
        }
        // Taken from the end; the first one taken is the warm-up.
        let script = Scripted(Mutex::new(vec![
            RerankerUse::Skipped("time_limit"),
            RerankerUse::Fewer("few_candidates"),
            RerankerUse::Skipped("reranker_error"),
            RerankerUse::Skipped("time_limit"),
            RerankerUse::Fewer("time_limit"),
            RerankerUse::All,
            RerankerUse::Skipped("warm_up"),
        ]));
        let clock = FakeClock::default();
        let samples = measure_search_with(
            &clock,
            &script,
            &plan(1, 6),
            QueryCacheMode::Warm,
            Duration::ZERO,
        )
        .expect("samples");
        assert_eq!(samples.queries, 3, "only the searches that the model read");
        assert_eq!(samples.samples_ms.len(), 3);
        assert_eq!(samples.missing, 3);
        assert_eq!(
            samples.reranker.summary().expect("asked"),
            "reranker skipped by 3 of 6 searches (reranker_error 1, time_limit 2); \
             read fewer pairs than configured in 2 (few_candidates 1, time_limit 1)"
        );
        assert_eq!(RerankerTally::default().summary(), None);
    }

    #[test]
    fn perf_cold_query_cache_evicts_rerank_cache_between_runs() {
        // SPEC-0003-R25: `--stage reranked --query-cache cold` must evict both
        // query-embedding and reranker score caches before every execution so
        // repeated queries measure uncached cross-encoder work instead of 0 ms
        // LRU hits.
        #[derive(Default)]
        struct RerankCachingTarget {
            clock: FakeClock,
            query_cached: AtomicBool,
            rerank_cached: AtomicBool,
            evictions: AtomicU64,
        }

        impl SearchTarget for RerankCachingTarget {
            fn run_query(&self, query: &str, clock: &dyn Clock) -> Result<Option<u64>> {
                Ok(self
                    .run_query_detailed(query, clock)?
                    .map(|execution| execution.finished_ns))
            }

            fn run_query_detailed(
                &self,
                _query: &str,
                clock: &dyn Clock,
            ) -> Result<Option<QueryExecution>> {
                let query_hit = self.query_cached.swap(true, Ordering::SeqCst);
                let rerank_hit = self.rerank_cached.swap(true, Ordering::SeqCst);
                let embed_ns = if query_hit { 0 } else { 4 * MS };
                let rerank_ns = if rerank_hit { 0 } else { 12 * MS };
                self.clock.advance(embed_ns + rerank_ns);
                Ok(Some(QueryExecution {
                    finished_ns: clock.now_ns(),
                    stages: vec![StageSample {
                        stage: SearchStage::Rerank,
                        duration_ns: rerank_ns,
                    }],
                    query_embedding_ns: Some(embed_ns),
                    reranker: None,
                }))
            }

            fn evict_query_cache(&self) {
                self.query_cached.store(false, Ordering::SeqCst);
                self.rerank_cached.store(false, Ordering::SeqCst);
                self.evictions.fetch_add(1, Ordering::SeqCst);
            }
        }

        let target = RerankCachingTarget::default();
        let warm = measure_search_with(
            &target.clock,
            &target,
            &plan(2, 2),
            QueryCacheMode::Warm,
            Duration::ZERO,
        )
        .expect("warm");
        assert!(warm.stages_ms["rerank"].iter().all(|ms| *ms == 0.0));
        assert_eq!(target.evictions.load(Ordering::SeqCst), 0);

        target.query_cached.store(false, Ordering::SeqCst);
        target.rerank_cached.store(false, Ordering::SeqCst);
        let cold = measure_search_with(
            &target.clock,
            &target,
            &plan(2, 2),
            QueryCacheMode::Cold,
            Duration::ZERO,
        )
        .expect("cold");
        assert_eq!(target.evictions.load(Ordering::SeqCst), 6);
        assert_eq!(cold.stages_ms["rerank"].len(), 4);
        for ms in &cold.stages_ms["rerank"] {
            assert!((ms - 12.0).abs() < f64::EPSILON, "{ms}");
        }
        for ms in &cold.samples_ms {
            assert!((ms - 16.0).abs() < f64::EPSILON, "{ms}");
        }
    }
}
