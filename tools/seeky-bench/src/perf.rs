//! `seeky-bench perf`: performance suites (SPEC-0003 R25-R28, sections 4.8,
//! 4.10, and 5.5).
//!
//! Inputs are validated (including the tier declaration against the captured
//! host) before any engine work. Search-only suites run on the existing index;
//! indexing, time-to-searchable, and interference run on a fresh temporary
//! data directory. Every value that was not measured is null with a warning,
//! and `qualifies_for_budget` is false with explicit reasons whenever a sample,
//! tier, quiet-window, or synthetic condition fails. Only the SPEC-0002
//! `Engine` API is used.

pub mod budget;
pub mod platform;
pub mod resources;
pub mod startup;
pub mod stats;
pub mod suites;

use crate::corpus::{BenchPaths, Corpus, PerfDataset};
use crate::engine::{self, EngineAdapter, MeasuredSystem, engine_failure};
use crate::environment::{self, EvaluationSettings};
use crate::{Failure, Result};
use budget::{Eligibility, HostFacts, QuietWindow, TierDeclaration};
use seeky_engine::{
    DegradeReason, Emission, Engine, EngineEvents, GovernorMode, IndexHealth, IndexProgress,
    QueryEmbeddingProbe, RankingConfig, RankingEvent, RankingStage, SearchMode, SearchOptions,
    SearchRequest, SearchSessionOptions, SearchStage,
};
use seeky_eval::{
    Artifacts, Decision, DecisionStatus, PerformanceReport, QueryEmbeddingMetrics, Report,
    ReportKind, ReportMetadata, ResourceMetrics, SCHEMA_VERSION, SearchMeasurement,
    SearchableLatency, Split, StageLatency, TimeToSearchable, ToolInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use suites::{
    Clock, EmbeddingTarget, MonotonicClock, QueryCacheMode, QueryExecution, QueryPlan, RerankerUse,
    SearchTarget, StageSample,
};

/// Longest `--search-gap`, in milliseconds.
pub const MAX_SEARCH_GAP_MS: u64 = 10_000;
/// Maximum dev queries in the fixed set (SPEC-0003 section 4.8).
pub const MAX_QUERIES: usize = 1_000;
/// Default fixed-set repetitions (SPEC-0003 section 4.8).
pub const DEFAULT_REPETITIONS: u64 = 30;
/// Time-to-searchable samples per capability.
pub const TTS_SAMPLES: usize = 5;
/// Search polls before a time-to-searchable sample counts as not reached.
pub const TTS_MAX_POLLS: usize = 200;
/// Idle RSS samples after stabilization.
pub const IDLE_SAMPLES: usize = 10;

/// Suite selection (`--suite`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // one flag per independently selectable suite
pub struct Suites {
    /// Warm-idle search latency.
    pub search: bool,
    /// Batch-1 query-embedding latency.
    pub embedding: bool,
    /// Bulk indexing throughput and time-to-searchable.
    pub indexing: bool,
    /// S5 interference ratio.
    pub interference: bool,
    /// RSS and index size.
    pub resources: bool,
    /// Cold start.
    pub startup: bool,
}

impl Suites {
    /// Parse a comma-separated `--suite` value.
    pub fn parse(value: &str) -> Result<Self> {
        let mut suites = Self::default();
        for name in value.split(',') {
            match name.trim() {
                "all" => {
                    suites = Self {
                        search: true,
                        embedding: true,
                        indexing: true,
                        interference: true,
                        resources: true,
                        startup: true,
                    };
                }
                "search" => suites.search = true,
                "embedding" => suites.embedding = true,
                "indexing" => suites.indexing = true,
                "interference" => suites.interference = true,
                "resources" => suites.resources = true,
                "startup" => suites.startup = true,
                other => {
                    return Err(Failure::usage(format!(
                        "unknown --suite {other:?}; expected search, embedding, indexing, interference, resources, startup, or all"
                    )));
                }
            }
        }
        Ok(suites)
    }
}

/// Parse `--stage`.
pub fn parse_stage(value: &str) -> Result<Option<Emission>> {
    match value {
        "single" => Ok(None),
        "instant" => Ok(Some(Emission::Instant)),
        "hybrid" => Ok(Some(Emission::Hybrid)),
        "refined" => Ok(Some(Emission::Refined)),
        "reranked" => Ok(Some(Emission::Reranked)),
        _ => Err(Failure::usage(
            "--stage must be single, instant, hybrid, refined, or reranked",
        )),
    }
}

fn stage_label(stage: Option<Emission>) -> &'static str {
    match stage {
        None => "single",
        Some(Emission::Instant) => "instant",
        Some(Emission::Hybrid) => "hybrid",
        Some(Emission::Refined) => "refined",
        Some(Emission::Reranked) => "reranked",
    }
}

/// Refuse a `--stage reranked` run whose ranking configuration disables
/// reranking (SPEC-0003-R27, SPEC-0010-R4, ADR-0027).
///
/// Reranking is opt-in (D-0177), so the delivered default never reaches the
/// reranked emission, and a run without `--config ranking` cannot either. That
/// run would spend every query and then report the stage as unavailable, which
/// hides a configuration mistake behind a metric that looks like a defect in
/// the pipeline. The refusal is a usage error: the harness validates its inputs
/// before the engine measures anything.
fn require_rerank_reachable(stage: Option<Emission>, enabled: bool) -> Result<()> {
    if stage == Some(Emission::Reranked) && !enabled {
        return Err(Failure::usage(
            "--stage reranked needs a ranking configuration with `rerank.enabled: true` \
             (`--config ranking`): reranking is opt-in, so the default configuration \
             never reaches the reranked emission",
        ));
    }
    Ok(())
}

/// Parse a positive integer flag.
pub fn parse_positive(flag: &str, value: &str, max: u64) -> Result<u64> {
    let parsed: u64 = value
        .parse()
        .map_err(|_| Failure::usage(format!("{flag} must be a positive integer")))?;
    if parsed == 0 || parsed > max {
        return Err(Failure::usage(format!("{flag} must be in 1..={max}")));
    }
    Ok(parsed)
}

/// Host facts captured for the tier check and `environment.json`.
#[must_use]
pub fn capture_host() -> HostFacts {
    HostFacts {
        logical_cores: std::thread::available_parallelism()
            .ok()
            .map(std::num::NonZeroUsize::get),
        memory_bytes: platform::total_memory_bytes(),
        cpu_features: environment::cpu_feature_names(),
        process_affinity: platform::process_affinity(),
    }
}

/// Validated `perf` options.
#[derive(Clone, Debug)]
pub struct PerfOptions {
    /// Selected suites.
    pub suites: Suites,
    /// Requested search stage.
    pub stage: Option<Emission>,
    /// Query-embedding cache condition of every search measurement.
    pub query_cache: QueryCacheMode,
    /// Read no PDF file, also when the run has a reader.
    pub without_pdf: bool,
    /// An optional independent indexing corpus and its manifest hash.
    pub interference_corpus: Option<(Corpus, String)>,
    /// The governor mode in which the interference suite indexes.
    pub indexing_mode: GovernorMode,
    /// Time between the end of a search and the start of the next one in the
    /// interference suite, idle and while indexing alike.
    pub search_gap: Duration,
    /// Fixed-set repetitions.
    pub repetitions: u64,
    /// Dev queries in the fixed set.
    pub queries: Option<usize>,
    /// Tier declaration (already validated against the host).
    pub declaration: TierDeclaration,
    /// Host facts.
    pub host: HostFacts,
    /// `--config` path (passed to the startup probe).
    pub config_path: PathBuf,
    /// Bootstrap seed.
    pub seed: String,
    /// Report template metadata.
    pub metadata: ReportMetadata,
}

/// Record the tier, emulation, quiet window, memory, and sampling scope in an
/// environment object produced by [`environment::capture`].
pub fn record_environment(
    environment: &mut Value,
    declaration: &TierDeclaration,
    host: &HostFacts,
    quiet: &QuietWindow,
) {
    environment["tier"] = json!(declaration.tier.as_str());
    environment["emulation"] = if declaration.tier == budget::Tier::T1Emulated {
        json!({
            "logical_cpus": declaration.cpus,
            "memory_limit_bytes": declaration.memory_limit_bytes,
        })
    } else {
        Value::Null
    };
    environment["memory_bytes"] = json!(host.memory_bytes);
    environment["quiet_window"] = json!({
        "verified": quiet.verified,
        "heavy_processes": quiet.heavy_processes,
    });
    environment["process"] = json!({
        "scope": resources::SCOPE,
        "sampling_interval_ms": resources::SAMPLING_INTERVAL_MS,
    });
}

/// What the last list of a search says of the reranker (SPEC-0003-R27).
/// `list` is its stage, `events` its events, and `has_text` whether a result
/// has a passage.
fn reranker_use(
    list: Emission,
    events: &[RankingEvent],
    has_text: bool,
    ranking: &RankingConfig,
) -> RerankerUse {
    let failed = events.iter().find_map(|event| match event {
        RankingEvent::Degraded {
            stage: RankingStage::Rerank,
            reason,
            ..
        } => Some(*reason),
        _ => None,
    });
    if let Some(reason) = failed {
        return RerankerUse::Skipped(match reason {
            DegradeReason::RerankerBudget => "time_limit_overrun",
            DegradeReason::RerankerError => "reranker_error",
            DegradeReason::RerankerAbsent => "no_model",
            _ => "cancelled",
        });
    }
    let stage = events.iter().find_map(|event| match event {
        RankingEvent::Stage(stage) if stage.stage == RankingStage::Rerank => Some(stage),
        _ => None,
    });
    if list == Emission::Reranked {
        let config = &ranking.rerank;
        let configured = config
            .max_pairs
            .min(config.documents * config.passages_per_document) as u64;
        let (selected, read) = stage.map_or((None, None), |s| (s.items_in, s.items_out));
        return if read < selected {
            RerankerUse::Fewer("time_limit")
        } else if read.is_some_and(|read| read < configured) {
            RerankerUse::Fewer("few_candidates")
        } else {
            RerankerUse::All
        };
    }
    // A list before the reranked one carries a rerank event only for a class of
    // query that ends before the model. The pipeline sends none when the
    // estimate of the time limit refuses the model, so that is what is left.
    RerankerUse::Skipped(
        if stage.is_some() || matches!(list, Emission::Instant | Emission::Hybrid) {
            "query_class"
        } else if !has_text {
            "nothing_to_read"
        } else if ranking.rerank.skip_margin.is_some() {
            "time_limit_or_confident_name"
        } else {
            "time_limit"
        },
    )
}

struct EngineTarget<'a> {
    adapter: &'a EngineAdapter,
    stage: Option<Emission>,
}

impl SearchTarget for EngineTarget<'_> {
    fn run_query(&self, query: &str, clock: &dyn Clock) -> Result<Option<u64>> {
        Ok(self
            .run_query_detailed(query, clock)?
            .map(|execution| execution.finished_ns))
    }

    /// One search, measured to the requested emission, or to the last one for
    /// `--stage single`. Telemetry is on, so the execution reports its own
    /// per-stage timings instead of the harness guessing them.
    fn run_query_detailed(&self, query: &str, clock: &dyn Clock) -> Result<Option<QueryExecution>> {
        let request = SearchRequest {
            query: query.to_string(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        };
        let options = SearchSessionOptions {
            search: SearchOptions {
                telemetry: true,
                ..SearchOptions::default()
            },
            stop_after: self.stage,
            ..SearchSessionOptions::default()
        };
        let mut received = None;
        let mut stages: Vec<StageSample> = Vec::new();
        let mut query_embedding_ns = None;
        let mut reranker = None;
        self.adapter.run_session(&request, &options, |update| {
            let accepted = self.stage.is_none_or(|stage| update.stage == stage);
            // A pass reports the stages each emission executed, so the
            // breakdown of one execution sums every emission up to the
            // requested one; stages emitted after it are not part of the
            // measured latency.
            if received.is_none() || accepted {
                if let Some(telemetry) = &update.telemetry {
                    for stage in &telemetry.stages {
                        add_stage(&mut stages, stage.stage, stage.duration_ns);
                    }
                    if query_embedding_ns.is_none() {
                        query_embedding_ns = telemetry
                            .query_embedding
                            .as_ref()
                            .map(|embedding| embedding.duration_ns);
                    }
                }
                if accepted {
                    received = Some(clock.now_ns());
                }
            }
            if self.stage == Some(Emission::Reranked) && update.is_final {
                reranker = Some(reranker_use(
                    update.stage,
                    &update.events,
                    update.response.hits.iter().any(|hit| hit.unit.is_none()),
                    &self.adapter.engine().ranking_config(),
                ));
            }
            Ok(())
        })?;
        // A search without the reranker has no `reranked` list; it is counted
        // all the same.
        let finished_ns = received.or_else(|| reranker.map(|_| clock.now_ns()));
        Ok(finished_ns.map(|finished_ns| QueryExecution {
            finished_ns,
            stages,
            query_embedding_ns,
            reranker,
        }))
    }

    fn evict_query_cache(&self) {
        self.adapter.engine().clear_query_cache();
        self.adapter.engine().clear_rerank_cache_for_test();
    }
}

/// Add one stage record to a pass's breakdown, summing repeats of the same
/// stage (a pass that runs `snippets` twice reports one total for it).
pub(crate) fn add_stage(stages: &mut Vec<StageSample>, stage: SearchStage, duration_ns: u64) {
    if let Some(existing) = stages.iter_mut().find(|sample| sample.stage == stage) {
        existing.duration_ns = existing.duration_ns.saturating_add(duration_ns);
    } else {
        stages.push(StageSample { stage, duration_ns });
    }
}

impl EmbeddingTarget for EngineTarget<'_> {
    fn embed_ns(&self, query: &str) -> Result<Option<u64>> {
        match self
            .adapter
            .engine()
            .probe_query_embedding(query)
            .map_err(engine_failure)?
        {
            QueryEmbeddingProbe::Available { duration_ns, .. } => Ok(Some(duration_ns)),
            QueryEmbeddingProbe::Unavailable => Ok(None),
        }
    }
}

/// Counts extraction progress events so perf can confirm indexing is active.
#[derive(Default)]
struct ProgressCounter {
    events: AtomicUsize,
}

impl EngineEvents for ProgressCounter {
    fn index_progress(&self, progress: &IndexProgress) {
        if progress.phase != "done" {
            self.events.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn index_health(&self, _health: &IndexHealth) {}
}

/// Accumulates report values and warnings.
struct Collected {
    performance: PerformanceReport,
    eligibility: Eligibility,
    indexing_progress: Option<IndexingProgress>,
}

impl Collected {
    fn warn(&mut self, warning: impl Into<String>) {
        self.performance.warnings.push(warning.into());
    }
}

/// Run the requested suites and write the report artifacts.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn run(
    paths: &BenchPaths,
    corpus: &Corpus,
    dataset: &PerfDataset,
    config: &environment::RunConfig,
    data_dir: &Path,
    output: &Path,
    options: &PerfOptions,
    command: &[String],
    stand_in: Option<crate::StandIn<'_>>,
) -> Result<()> {
    let sidecar = engine::sidecar_path(data_dir);
    if !sidecar.is_file() {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: no index metadata; run `seeky-bench index` first",
        ));
    }
    // Validate the tier and quiet window before measurement (section 5.5 step 8).
    budget::validate_tier(&options.declaration, &options.host)?;
    let quiet = budget::quiet_window(&budget::SystemProcesses);
    let mut environment = environment::capture(options.declaration.tier.as_str(), None, None);
    record_environment(
        &mut environment,
        &options.declaration,
        &options.host,
        &quiet,
    );
    if let Some((background, hash)) = &options.interference_corpus {
        environment["interference_corpus"] = json!({ "id": background.id, "hash": hash });
    }
    if options.suites.interference {
        environment["indexing_mode"] = json!(options.indexing_mode);
    }
    // A search latency is only comparable when the report names the query-cache
    // condition it was measured under (warm hits versus cold embeddings).
    environment["search"] =
        search_environment(options.query_cache, options.stage, options.search_gap);

    let adapter = EngineAdapter::open_choosing_pdf(data_dir, config, options.without_pdf)?;
    require_rerank_reachable(
        options.stage,
        adapter.engine().ranking_config().rerank.enabled,
    )?;
    let index = engine::verify_index(
        adapter.engine(),
        &sidecar,
        corpus,
        &dataset.info.corpus_hash,
        corpus.code_enabled,
    )?;
    // After the configuration is read, as `index` does it.
    if let Some(install) = stand_in {
        install(adapter.engine()).map_err(engine::engine_failure)?;
    }
    // These suites make indexes of their own. The record names one reading, so
    // theirs has to be that of the searched index; refuse before any time.
    let images = index.readers.images;
    if options.suites.indexing || options.suites.interference {
        let mut roots = corpus.roots.clone();
        if let Some((background, _)) = &options.interference_corpus {
            roots.extend_from_slice(&background.roots);
        }
        let run = seeky_eval::IndexReaders {
            images,
            ..adapter.readers()
        };
        engine::require_pdf_reader(&roots, run.pdf, options.without_pdf)?;
        if images {
            engine::require_recognizer(None, config, stand_in.is_some())?;
        }
        engine::require_same_readers(&index.readers, run)?;
    }
    let settings = EvaluationSettings {
        split: Split::Dev,
        configuration: dataset.info.configuration,
        limit: crate::DEFAULT_LIMIT,
        metrics: crate::metric_ids(),
        seed: options.seed.clone(),
    };
    let MeasuredSystem {
        snapshot_json,
        info: system,
    } = adapter.measured_system(config, Some(&settings), index.readers)?;
    let commit = crate::commit_info(&paths.root)?;
    let dataset_info = dataset.info.clone();

    // Perf only ever reads dev queries (the dataset was loaded with Split::Dev).
    let limit = options.queries.unwrap_or(MAX_QUERIES).min(MAX_QUERIES);
    let plan = QueryPlan {
        queries: dataset.queries.iter().take(limit).cloned().collect(),
        repetitions: options.repetitions,
    };

    let clock = MonotonicClock::new();
    let sampler: Arc<dyn resources::RssSampler> = Arc::new(resources::ProcessRss);
    let monitor = resources::RssMonitor::start(
        Arc::clone(&sampler),
        Duration::from_millis(resources::SAMPLING_INTERVAL_MS),
    );
    let mut collected = Collected {
        performance: empty_performance(options.declaration.tier.as_str()),
        eligibility: Eligibility::new(options.declaration.tier, &quiet, false),
        indexing_progress: None,
    };

    // Warm-idle search and query embedding on the existing index.
    let target = EngineTarget {
        adapter: &adapter,
        stage: options.stage,
    };
    if options.suites.search {
        let samples = suites::measure_search_with(
            &clock,
            &target,
            &plan,
            options.query_cache,
            Duration::ZERO,
        )?;
        record_latency_samples(
            &mut collected,
            &samples,
            target.stage,
            "warm_idle",
            &options.seed,
        )?;
    } else {
        collected.warn("search not measured: suite not requested");
    }
    if options.suites.embedding {
        embedding_suite(&mut collected, &target, &plan, &options.seed)?;
    } else {
        collected.warn("query_embedding not measured: suite not requested");
    }
    let mut idle_rss = None;
    let mut index_passages = None;
    if options.suites.resources {
        idle_rss = resources::idle_rss(
            sampler.as_ref(),
            IDLE_SAMPLES,
            Duration::from_millis(resources::SAMPLING_INTERVAL_MS),
        );
        index_passages = Some(
            adapter
                .engine()
                .status()
                .map_err(|error| Failure::engine(error.to_string()))?
                .counts
                .chunks,
        );
    }
    // An installed OCR pack is exercised by the indexing suite (the OCR step
    // runs during bulk indexing); this suite does not time its pages. Ask the
    // engine, so the report never claims no pack is installed when one is
    // (SPEC-0012-R62, SPEC-0009-R14).
    let ocr_installed = engine::recognizes_text(adapter.engine());
    adapter.shutdown()?;
    // R4 (SPEC-0003 section 4.10): walk the data directory only after the
    // store has checkpointed its WAL, and skip the runtime artifact caches.
    // The ORT compiled graph is regenerated on first use and is not index
    // content; counting it made the dense B0 report 103 GB/1M instead of the
    // index's 7.77 GB/1M.
    let index_resources = match index_passages {
        Some(passages) => {
            let index_bytes =
                resources::directory_bytes(data_dir, &[engine::SIDECAR_NAME, "cache"])?;
            let per_1k = resources::disk_bytes_per_1k_passages(
                index_bytes,
                u64::try_from(passages).unwrap_or(0),
            )?;
            Some((index_bytes, per_1k))
        }
        None => None,
    };

    if options.suites.startup {
        startup_suite(&mut collected, &clock, data_dir, &options.config_path);
    } else {
        collected.warn("startup not measured: suite not requested");
    }
    if options.suites.indexing || options.suites.interference {
        fresh_index_suites(
            &mut collected,
            &clock,
            corpus,
            config,
            &plan,
            options,
            &system.provider,
            images,
            stand_in,
        )?;
    }
    if !options.suites.indexing {
        collected.warn("indexing and time_to_searchable not measured: suite not requested");
    }
    if !options.suites.interference {
        collected.warn("interference_ratio not measured: suite not requested");
    }

    let samples = monitor.finish();
    if let Some((index_bytes, per_1k)) = index_resources {
        let peak = resources::peak_rss(&samples, idle_rss);
        if idle_rss.is_none() {
            collected.warn("resources.idle_rss_bytes unavailable: process RSS cannot be sampled on this platform");
        }
        if peak.is_none() {
            collected.warn("resources.peak_rss_bytes unavailable: process RSS cannot be sampled on this platform");
        }
        collected.warn(
            "resources.page_cache_bytes unavailable: the OS exposes no per-index page-cache figure to the harness",
        );
        collected.performance.resources = Some(ResourceMetrics {
            idle_rss_bytes: idle_rss,
            peak_rss_bytes: peak,
            page_cache_bytes: None,
            index_bytes,
            disk_bytes_per_1k_passages: per_1k,
            scope: resources::SCOPE.to_string(),
            sampling_interval_ms: resources::SAMPLING_INTERVAL_MS,
        });
    } else {
        collected.warn("resources not measured: suite not requested");
    }
    let ocr_reason = if ocr_installed {
        "the perf suite does not time OCR pages; run `seeky-bench ocr`"
    } else {
        "no OCR pack is installed"
    };
    for (field, reason) in [
        ("distribution", "no installer package is part of this run"),
        ("ocr", ocr_reason),
        ("visual", "no visual pack is installed"),
        ("energy", "energy is not measurable by the harness"),
    ] {
        collected.warn(format!("{field} unavailable: {reason}"));
    }

    let Collected {
        mut performance,
        eligibility,
        indexing_progress,
    } = collected;
    performance.qualifies_for_budget = eligibility.qualifies();
    performance
        .warnings
        .extend(eligibility.reasons().iter().cloned());
    let decision_text = if performance.qualifies_for_budget {
        "Budget-eligible performance evidence".to_string()
    } else {
        format!(
            "Not budget-eligible: {} reason(s) listed in performance.warnings",
            eligibility.reasons().len()
        )
    };

    let report = Report {
        schema_version: SCHEMA_VERSION,
        run_id: crate::run_id("perf"),
        kind: ReportKind::Performance,
        generated_at: environment::rfc3339_now(),
        report: options.metadata.clone(),
        tool: ToolInfo {
            name: "seeky-bench".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            eval_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        commit,
        environment,
        dataset: dataset_info,
        system,
        command: crate::command_display(
            paths,
            &[(data_dir, "<data-dir>"), (output, "<output>")],
            command,
        ),
        quality: None,
        performance: Some(performance),
        comparisons: Vec::new(),
        gates: Vec::new(),
        decision: Decision {
            status: DecisionStatus::NotApplicable,
            text: decision_text,
        },
        artifacts: Artifacts {
            run: None,
            passage_run: None,
            config_snapshot: Some("config.snapshot.json".to_string()),
            environment: Some("environment.json".to_string()),
            checksums: Some("checksums.sha256".to_string()),
            index: None,
            exposure: None,
            pareto: None,
        },
    };
    report
        .validate()
        .map_err(|error| Failure::report(error.to_string()))?;

    let artifacts = crate::artifact::ArtifactDir::new(output)?;
    // `write_json` does not validate the report; the call above did.
    match indexing_progress {
        Some(progress) if ratio_of(&report).is_some() => {
            let mut record = serde_json::to_value(&report)
                .map_err(|error| Failure::report(format!("results.json: {error}")))?;
            add_indexing_progress(&mut record, progress)?;
            artifacts.write_json("results.json", &record)?;
        }
        _ => artifacts.write_report("results.json", &report)?,
    }
    artifacts.write_text("summary.md", &seeky_eval::render_markdown(&report))?;
    artifacts.write_text("config.snapshot.json", &snapshot_json)?;
    artifacts.write_json("environment.json", &report.environment)?;
    artifacts.commit()?;

    let qualifies = report
        .performance
        .as_ref()
        .is_some_and(|performance| performance.qualifies_for_budget);
    println!(
        "perf {} at tier {}: {}",
        corpus.id,
        options.declaration.tier.as_str(),
        if qualifies {
            "budget-eligible"
        } else {
            "not budget-eligible (see performance.warnings)"
        }
    );
    Ok(())
}

/// A performance payload with every measurement still null.
#[must_use]
pub fn empty_performance(tier: &str) -> PerformanceReport {
    PerformanceReport {
        tier: tier.to_string(),
        qualifies_for_budget: false,
        search: Vec::new(),
        query_embedding: None,
        indexing: None,
        time_to_searchable: None,
        interference_ratio: None,
        resources: None,
        startup: None,
        distribution: None,
        ocr: None,
        visual: None,
        energy: None,
        warnings: Vec::new(),
    }
}

fn record_latency_samples(
    collected: &mut Collected,
    samples: &suites::SearchSamples,
    stage: Option<Emission>,
    condition: &str,
    seed: &str,
) -> Result<()> {
    let stage = stage_label(stage);
    if samples.missing > 0 {
        collected.eligibility.reject(format!(
            "not budget-eligible: search {stage} {condition} skipped by {} query executions",
            samples.missing,
        ));
    }
    collected.eligibility.check_samples(
        &format!("search {stage} {condition}"),
        samples.queries,
        samples.repetitions,
    );
    if let Some(summary) = samples.reranker.summary() {
        collected.warn(format!("search {stage} {condition}: {summary}"));
    }
    if samples.samples_ms.is_empty() {
        collected.warn(format!(
            "search {stage} {condition} unavailable: no results received",
        ));
        return Ok(());
    }
    let stage_latency_ms = stage_latency_breakdown(samples);
    if stage_latency_ms.is_none() {
        collected.warn(format!(
            "search {stage} {condition} stage latencies unavailable: the engine reported no telemetry"
        ));
    }
    collected.performance.search.push(SearchMeasurement {
        stage: stage.to_string(),
        condition: condition.to_string(),
        queries: samples.queries,
        repetitions: samples.repetitions,
        latency_ms: stats::latency_metrics(&samples.samples_ms, seed, stats::RESAMPLES)?,
        stage_latency_ms,
    });
    Ok(())
}

/// Per-stage p50/p95 of one measured search, keyed by the SPEC-0002 §10.4.4
/// stage label, with the query embedding as its own `query_embed` row.
///
/// `None` when the target reported no telemetry at all: an unavailable value is
/// null with a warning, never zero.
fn stage_latency_breakdown(
    samples: &suites::SearchSamples,
) -> Option<BTreeMap<String, StageLatency>> {
    if samples.stages_ms.is_empty() && samples.query_embedding_ms.is_empty() {
        return None;
    }
    let mut breakdown = BTreeMap::new();
    let mut insert = |label: &str, values: &[f64]| {
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        if sorted.is_empty() {
            return;
        }
        breakdown.insert(
            label.to_string(),
            StageLatency {
                samples: sorted.len() as u64,
                p50: stats::percentile_type7(&sorted, 0.50),
                p95: stats::percentile_type7(&sorted, 0.95),
            },
        );
    };
    for (label, values) in &samples.stages_ms {
        insert(label, values);
    }
    insert("query_embed", &samples.query_embedding_ms);
    Some(breakdown)
}

fn embedding_suite(
    collected: &mut Collected,
    target: &dyn EmbeddingTarget,
    plan: &QueryPlan,
    seed: &str,
) -> Result<()> {
    match suites::measure_embedding(target, plan)? {
        Some(samples) => {
            collected.eligibility.check_samples(
                "query_embedding",
                samples.queries,
                samples.repetitions,
            );
            collected.performance.query_embedding = Some(QueryEmbeddingMetrics {
                batch: 1,
                samples: samples.queries,
                latency_ms: stats::latency_metrics(&samples.samples_ms, seed, stats::RESAMPLES)?,
            });
        }
        None => collected.warn("query_embedding unavailable: no semantic model is active"),
    }
    Ok(())
}

fn startup_suite(collected: &mut Collected, clock: &dyn Clock, data_dir: &Path, config: &Path) {
    let Some(executable) = startup::bench_executable() else {
        collected.warn("startup unavailable: the seeky-bench executable was not found");
        return;
    };
    match startup::measure_cold_start(clock, &executable, data_dir, config) {
        Ok(metrics) => {
            if metrics.semantic_capable_ms.is_none() {
                collected
                    .warn("startup.semantic_capable_ms unavailable: no semantic model is active");
            }
            collected.warn("startup.os_cache uncontrolled: the OS page cache was not flushed");
            collected.performance.startup = Some(metrics);
        }
        Err(_) => collected.warn("startup unavailable: the startup probe failed"),
    }
}

/// Temporary workspace removed on drop.
struct Workspace(PathBuf);

impl Workspace {
    fn create() -> Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("seeky-bench-perf-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path)
            .map_err(|error| Failure::engine(format!("cannot create a perf workspace: {error}")))?;
        Ok(Self(path))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` adapter
fn io_failure(error: std::io::Error) -> Failure {
    Failure::engine(format!("perf workspace I/O failed: {error}"))
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(io_failure)?;
    for entry in std::fs::read_dir(from).map_err(io_failure)? {
        let entry = entry.map_err(io_failure)?;
        let kind = entry.file_type().map_err(io_failure)?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target).map_err(io_failure)?;
        }
    }
    Ok(())
}

fn add_unwatched_root(engine: &Engine, path: &Path) -> Result<()> {
    let root = engine.add_root(path).map_err(engine_failure)?;
    engine
        .set_root_watching(&root.id, false)
        .map_err(engine_failure)?;
    Ok(())
}

/// Bulk indexing, time-to-searchable, and interference on a fresh data dir.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn fresh_index_suites(
    collected: &mut Collected,
    clock: &dyn Clock,
    corpus: &Corpus,
    config: &environment::RunConfig,
    plan: &QueryPlan,
    options: &PerfOptions,
    provider: &str,
    images: bool,
    stand_in: Option<crate::StandIn<'_>>,
) -> Result<()> {
    let workspace = Workspace::create()?;
    let progress = Arc::new(ProgressCounter::default());
    let events: Arc<dyn EngineEvents> = progress.clone();
    let adapter = EngineAdapter::open_with_events(
        &workspace.0.join("data"),
        config,
        events,
        options.without_pdf,
    )?;
    let engine = adapter.engine();
    if let Some(install) = stand_in {
        install(engine).map_err(engine::engine_failure)?;
    }
    adapter.set_classes(corpus.code_enabled, images)?;

    // Bulk indexing throughput over the corpus roots.
    let mut source_bytes = 0_u64;
    for root in &corpus.roots {
        add_unwatched_root(engine, root)?;
        source_bytes = source_bytes.saturating_add(resources::directory_bytes(root, &[])?);
    }
    let started = clock.now_ns();
    let (mut files, mut passages) = (0_u64, 0_u64);
    for root in &corpus.roots {
        let summary = engine.index_path(root).map_err(engine_failure)?;
        files += summary.files as u64;
        passages += summary.chunks as u64;
    }
    let elapsed = clock.now_ns().saturating_sub(started);
    if options.suites.indexing {
        collected.performance.indexing = Some(suites::indexing_throughput(
            files,
            source_bytes,
            passages,
            elapsed,
            provider,
        )?);
        collected.warn(
            "indexing.samples is 1: one bulk run; extraction and embedding share one timed pass",
        );
        time_to_searchable_suite(collected, clock, &adapter, &workspace.0, config.semantic)?;
    }

    if options.suites.interference {
        adapter.wait_for_derived_sets()?;
        interference_suite(
            collected,
            clock,
            &adapter,
            options
                .interference_corpus
                .as_ref()
                .map(|(corpus, _)| corpus),
            options.indexing_mode,
            &corpus.roots,
            plan,
            &options.seed,
            options.stage.map(|_| Emission::Hybrid),
            options.query_cache,
            options.search_gap,
            config.semantic,
            &progress,
            &workspace.0,
        )?;
    }
    adapter.shutdown()?;
    drop(workspace);
    Ok(())
}

fn probe_matches(
    adapter: &EngineAdapter,
    token: &str,
    file_name: &str,
    channel: &str,
) -> Result<bool> {
    let outcome = adapter.final_list(
        &SearchRequest {
            query: token.to_string(),
            limit: Some(100),
            utc_offset_minutes: None,
            typing: false,
        },
        SearchOptions {
            mode: SearchMode::Evaluation,
            filters: None,
            telemetry: false,
        },
    )?;
    Ok(outcome.response.hits.iter().any(|hit| {
        hit.path
            .replace('\\', "/")
            .ends_with(&format!("/{file_name}"))
            && hit.matched.iter().any(|matched| matched == channel)
    }))
}

fn searchable_latency(values: &mut [f64]) -> SearchableLatency {
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        return SearchableLatency {
            samples: 0,
            p50: 0.0,
            p95: 0.0,
        };
    }
    SearchableLatency {
        samples: values.len() as u64,
        p50: stats::percentile_type7(values, 0.50),
        p95: stats::percentile_type7(values, 0.95),
    }
}

/// Unique search token of time-to-searchable probe `sample`.
#[must_use]
pub fn tts_probe_token(sample: usize) -> String {
    format!("seekyperfprobe{sample:04}")
}

/// Contents of time-to-searchable probe `sample`.
///
/// The engine treats a file whose size and modification time are unchanged
/// as unchanged. Within the filesystem timestamp resolution (notably on
/// Windows) consecutive rewrites can keep the same mtime, so every sample has
/// a distinct byte length: the rewrite is always detected as a change.
#[must_use]
pub fn tts_probe_contents(sample: usize) -> String {
    format!(
        "{}\nSynthetic time-to-searchable probe document number {sample}.\n{}\n",
        tts_probe_token(sample),
        "x".repeat(sample + 1)
    )
}

fn time_to_searchable_suite(
    collected: &mut Collected,
    clock: &dyn Clock,
    adapter: &EngineAdapter,
    workspace: &Path,
    semantic: bool,
) -> Result<()> {
    let engine = adapter.engine();
    let probe_root = workspace.join("tts");
    std::fs::create_dir_all(&probe_root).map_err(io_failure)?;
    add_unwatched_root(engine, &probe_root)?;
    let file_name = "seeky-perf-probe.txt";
    let (mut lexical, mut dense) = (Vec::new(), Vec::new());
    for sample in 0..TTS_SAMPLES {
        let token = tts_probe_token(sample);
        let start = clock.now_ns();
        std::fs::write(probe_root.join(file_name), tts_probe_contents(sample))
            .map_err(io_failure)?;
        engine.index_path(&probe_root).map_err(engine_failure)?;
        let mut poll = || probe_matches(adapter, &token, file_name, "bm25");
        if let Some(value) = suites::time_to_searchable(clock, start, TTS_MAX_POLLS, &mut poll)? {
            lexical.push(value);
        }
        if semantic {
            let mut poll = || probe_matches(adapter, &token, file_name, "semantic");
            if let Some(value) = suites::time_to_searchable(clock, start, TTS_MAX_POLLS, &mut poll)?
            {
                dense.push(value);
            }
        }
    }
    if lexical.len() < TTS_SAMPLES {
        collected.warn("time_to_searchable.lexical_ms: some probes were never found");
    }
    if dense.is_empty() {
        collected.warn(if semantic {
            "time_to_searchable.semantic_ms unavailable: the semantic channel never returned the probe"
        } else {
            "time_to_searchable.semantic_ms unavailable: no semantic model is active"
        });
    }
    collected.warn(
        "time_to_searchable measures a single changed file indexed explicitly (watching off, no debounce)",
    );
    collected.performance.time_to_searchable = Some(TimeToSearchable {
        lexical_ms: searchable_latency(&mut lexical),
        semantic_ms: searchable_latency(&mut dense),
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn interference_suite(
    collected: &mut Collected,
    clock: &dyn Clock,
    adapter: &EngineAdapter,
    background: Option<&Corpus>,
    mode: GovernorMode,
    search_roots: &[PathBuf],
    plan: &QueryPlan,
    seed: &str,
    stage: Option<Emission>,
    cache: QueryCacheMode,
    gap: Duration,
    semantic: bool,
    progress: &ProgressCounter,
    workspace: &Path,
) -> Result<()> {
    let engine = adapter.engine();
    let target = EngineTarget { adapter, stage };
    let idle = suites::measure_search_with(clock, &target, plan, cache, gap)?;
    let mut copies = Vec::new();
    let roots = if let Some(background) = background {
        &background.roots
    } else {
        for (index, root) in search_roots.iter().enumerate() {
            let copy = workspace.join(format!("interference-{index}"));
            copy_tree(root, &copy)?;
            copies.push(copy);
        }
        &copies
    };
    for root in roots {
        add_unwatched_root(engine, root)?;
    }
    let control = engine.index_control();
    control
        .set_mode(mode)
        .map_err(|error| Failure::engine(format!("the indexing mode: {error}")))?;
    let before = progress.events.load(Ordering::SeqCst);
    let done = AtomicBool::new(false);
    let cache_misses_before = if semantic {
        engine.index_control().status().cache.misses
    } else {
        0
    };
    let (indexing, indexed) = std::thread::scope(|scope| -> Result<_> {
        let worker = scope.spawn(|| {
            let result = roots
                .iter()
                .try_for_each(|copy| engine.index_path(copy).map(drop));
            done.store(true, Ordering::SeqCst);
            result
        });
        // Confirm that bulk indexing is active before timing any query.
        while progress.events.load(Ordering::SeqCst) == before && !done.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        let active = || !done.load(Ordering::SeqCst);
        let embedded = || engine.embedded_passages_for_diagnostics();
        let (first_ns, first_passages) = (clock.now_ns(), embedded());
        let samples = suites::measure_search_while_with(clock, &target, plan, &active, cache, gap);
        // Read before the cancel: only what was indexed beside the searches.
        let indexed = IndexingProgress {
            indexing_seconds: Some(
                clock.now_ns().saturating_sub(first_ns) as f64 / 1_000_000_000.0,
            ),
            embedded_passages: semantic.then(|| embedded().saturating_sub(first_passages)),
        };
        engine.cancel_indexing();
        let joined = worker
            .join()
            .map_err(|_| Failure::engine("interference indexing thread panicked"))?;
        joined.map_err(engine_failure)?;
        Ok((samples?, indexed))
    })?;
    collected.warn(indexed.summary());
    collected.indexing_progress = Some(indexed);
    if control.status().governor.mode != mode {
        collected.eligibility.reject(
            "not budget-eligible: the indexing mode changed while the searches were measured",
        );
    }
    if semantic && engine.index_control().status().cache.misses == cache_misses_before {
        collected.eligibility.reject(
            "not budget-eligible: interference indexing reused embeddings without cache misses",
        );
    }
    if indexing.samples_ms.is_empty() && indexing.missing == 0 {
        collected.eligibility.check_samples(
            &format!("search {} warm_indexing", stage_label(stage)),
            0,
            0,
        );
        collected.warn(
            "interference_ratio unavailable: bulk indexing finished before any query completed",
        );
        return Ok(());
    }
    record_latency_samples(collected, &indexing, stage, "warm_indexing", seed)?;
    if idle.missing > 0 || indexing.missing > 0 {
        collected.eligibility.reject(
            "not budget-eligible: interference comparison lacks a common set of stage results",
        );
        collected.warn("interference_ratio unavailable: some queries skipped the measured stage");
        return Ok(());
    }
    match stats::interference_ratio(
        &idle.samples_ms,
        &indexing.samples_ms,
        seed,
        stats::RESAMPLES,
    ) {
        Ok(ratio) => collected.performance.interference_ratio = Some(ratio),
        Err(_) => collected.warn("interference_ratio unavailable: idle p95 is 0"),
    }
    Ok(())
}

/// The `search` block of the environment: what a search latency was measured
/// under. `gap_ms` is the gap of the interference suite only: the searches of
/// the `search` suite always run back to back. A gap of 0 is not written.
fn search_environment(cache: QueryCacheMode, stage: Option<Emission>, gap: Duration) -> Value {
    let mut search = json!({
        "query_cache": cache.as_str(),
        "stage": stage_label(stage),
    });
    if !gap.is_zero() {
        search["gap_ms"] = json!(u64::try_from(gap.as_millis()).unwrap_or(u64::MAX));
    }
    search
}

/// What was indexed while the searches of the S5 indexing part ran
/// (SPEC-0003-R25): a ratio near 1 says little if almost nothing was indexed.
///
/// Written into `performance.interference_ratio`, beside the ratio. The keys
/// are additive, as those of the run record: `seeky-eval` ignores them, and a
/// result file from before has neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexingProgress {
    /// Seconds from the first to the last search of the indexing part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexing_seconds: Option<f64>,
    /// Passages whose vector the model returned in that time; a vector from
    /// the cache is none of them. Absent without a semantic model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded_passages: Option<u64>,
}

impl IndexingProgress {
    /// The line under the performance table of `summary.md`.
    fn summary(&self) -> String {
        let seconds = self.indexing_seconds.unwrap_or(0.0);
        let embedded = self.embedded_passages.map_or_else(
            || "no semantic model".to_string(),
            |count| format!("{count} passages embedded"),
        );
        format!("indexing beside the searches: {embedded} in {seconds:.1} s")
    }
}

fn ratio_of(report: &Report) -> Option<&seeky_eval::InterferenceRatio> {
    report.performance.as_ref()?.interference_ratio.as_ref()
}

/// Put `progress` beside the ratio of a serialized report, if it has one.
fn add_indexing_progress(record: &mut Value, progress: IndexingProgress) -> Result<()> {
    let fields = serde_json::to_value(progress)
        .map_err(|error| Failure::report(format!("results.json: {error}")))?;
    if let (Some(Value::Object(ratio)), Value::Object(fields)) = (
        record.pointer_mut("/performance/interference_ratio"),
        fields,
    ) {
        ratio.extend(fields);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_result_without_indexing_progress_still_loads() {
        // SPEC-0003-R25: the two fields are optional beside the ratio.
        let old = json!({
            "value": 1.5, "idle_p95_ms": 2.0, "indexing_p95_ms": 3.0, "ci95": [1.0, 2.0],
        });
        let ratio: seeky_eval::InterferenceRatio =
            serde_json::from_value(old.clone()).expect("an old ratio");
        assert!((ratio.value - 1.5).abs() < f64::EPSILON);
        let progress: IndexingProgress = serde_json::from_value(old.clone()).expect("progress");
        assert_eq!(progress, IndexingProgress::default());

        let measured = IndexingProgress {
            indexing_seconds: Some(12.5),
            embedded_passages: Some(40),
        };
        let mut record = json!({ "performance": { "interference_ratio": old } });
        add_indexing_progress(&mut record, measured).expect("add");
        let written = &record["performance"]["interference_ratio"];
        assert_eq!(written["indexing_seconds"], 12.5);
        assert_eq!(written["embedded_passages"], 40);
        serde_json::from_value::<seeky_eval::InterferenceRatio>(written.clone())
            .expect("the added fields are ignored");
        let read: IndexingProgress = serde_json::from_value(written.clone()).expect("read");
        assert_eq!(read, measured);

        // Without a ratio there is nothing to put them beside.
        let mut none = json!({ "performance": { "interference_ratio": null } });
        add_indexing_progress(&mut none, measured).expect("add");
        assert!(none["performance"]["interference_ratio"].is_null());
    }

    #[test]
    fn the_search_gap_is_recorded_only_when_set() {
        // SPEC-0003-R25.
        let block = |gap| search_environment(QueryCacheMode::Cold, None, gap);
        assert_eq!(
            block(Duration::ZERO),
            json!({ "query_cache": "cold", "stage": "single" })
        );
        assert_eq!(block(Duration::from_millis(400))["gap_ms"], 400);
    }

    #[test]
    fn perf_accepts_reranked_stage_and_ranking_config() {
        // SPEC-0003-R27: `perf` measures the progressive path, so the reranked
        // stage and a ranking variant are ordinary perf inputs. `single` keeps
        // working, and an unknown stage still fails before any engine work.
        assert_eq!(
            parse_stage("reranked").expect("reranked stage"),
            Some(Emission::Reranked)
        );
        assert_eq!(stage_label(Some(Emission::Reranked)), "reranked");
        assert_eq!(parse_stage("single").expect("single stage"), None);
        assert_eq!(stage_label(None), "single");
        assert!(parse_stage("rerank").is_err());
        // The query-cache condition is additive to the CLI and defaults to the
        // v1 warm behavior.
        assert_eq!(QueryCacheMode::default(), QueryCacheMode::Warm);
        assert_eq!(
            QueryCacheMode::parse("cold").expect("cold"),
            QueryCacheMode::Cold
        );
        assert_eq!(
            QueryCacheMode::parse("warm").expect("warm"),
            QueryCacheMode::Warm
        );
        assert!(QueryCacheMode::parse("lukewarm").is_err());
    }

    #[test]
    fn reranked_stage_without_reranking_is_a_usage_error() {
        // S6.4: `sdc-smoke` with the default configuration reported the stage as
        // "no results received" after every query, because reranking is opt-in
        // and the run never enabled it. That reads like a pipeline defect; the
        // harness must refuse the arm before measuring instead.
        let refusal = require_rerank_reachable(Some(Emission::Reranked), false)
            .expect_err("reranking disabled");
        assert_eq!(refusal.code, 2, "a usage error, not an engine failure");
        assert!(
            refusal.message.contains("rerank.enabled"),
            "the refusal names the field to set: {}",
            refusal.message
        );
        require_rerank_reachable(Some(Emission::Reranked), true).expect("enabled reranking");
        // Every other stage is measured whether or not reranking is enabled.
        for stage in [None, Some(Emission::Instant), Some(Emission::Refined)] {
            require_rerank_reachable(stage, false).expect("stage does not need reranking");
        }
    }

    #[test]
    fn the_last_list_says_what_the_reranker_did() {
        // SPEC-0003-R27: how often a search is left without the reranker.
        let stage = |switch: &str, items_in: u64, items_out: u64| -> RankingEvent {
            serde_json::from_value(json!({
                "kind": "stage", "emission": "reranked", "stage": "rerank", "switch": switch,
                "items_in": items_in, "items_out": items_out, "duration_ns": 0,
            }))
            .expect("an event")
        };
        let degraded = |reason| RankingEvent::Degraded {
            emission: Emission::Reranked,
            stage: RankingStage::Rerank,
            reason,
        };
        let mut ranking = seeky_engine::RankingConfig::default();
        let used =
            |list, events: &[RankingEvent], ranking: &_| reranker_use(list, events, true, ranking);
        let reranked = Emission::Reranked;
        assert_eq!(
            used(reranked, &[stage("enabled", 10, 10)], &ranking),
            RerankerUse::All
        );
        assert_eq!(
            used(reranked, &[stage("enabled", 10, 4)], &ranking),
            RerankerUse::Fewer("time_limit")
        );
        assert_eq!(
            used(reranked, &[stage("enabled", 3, 3)], &ranking),
            RerankerUse::Fewer("few_candidates")
        );
        // A call that failed still ends in a `reranked` list, with the order
        // that the search had.
        for (reason, name) in [
            (DegradeReason::RerankerBudget, "time_limit_overrun"),
            (DegradeReason::RerankerError, "reranker_error"),
        ] {
            let events = [stage("skipped_by_query_class", 0, 0), degraded(reason)];
            assert_eq!(
                used(reranked, &events, &ranking),
                RerankerUse::Skipped(name)
            );
        }
        let refined = Emission::Refined;
        assert_eq!(
            used(refined, &[stage("skipped_by_query_class", 9, 9)], &ranking),
            RerankerUse::Skipped("query_class")
        );
        assert_eq!(
            used(Emission::Hybrid, &[], &ranking),
            RerankerUse::Skipped("query_class")
        );
        // No event says that the estimate of the time limit refused the model.
        assert_eq!(
            used(refined, &[], &ranking),
            RerankerUse::Skipped("time_limit")
        );
        assert_eq!(
            reranker_use(refined, &[], false, &ranking),
            RerankerUse::Skipped("nothing_to_read")
        );
        ranking.rerank.skip_margin = Some(0.5);
        assert_eq!(
            used(refined, &[], &ranking),
            RerankerUse::Skipped("time_limit_or_confident_name")
        );
    }

    #[test]
    fn perf_report_says_how_often_the_reranker_was_left_out() {
        // Also when no search of the run was reranked, so that there is no
        // latency to report.
        let mut samples = suites::SearchSamples {
            samples_ms: Vec::new(),
            queries: 0,
            repetitions: 1,
            missing: 2,
            stages_ms: BTreeMap::new(),
            query_embedding_ms: Vec::new(),
            reranker: suites::RerankerTally::default(),
        };
        samples.reranker.count(RerankerUse::Skipped("time_limit"));
        samples.reranker.count(RerankerUse::Skipped("time_limit"));
        let mut collected = Collected {
            performance: empty_performance("T2"),
            eligibility: Eligibility::new(
                budget::Tier::T2,
                &QuietWindow {
                    verified: true,
                    heavy_processes: Vec::new(),
                },
                false,
            ),
            indexing_progress: None,
        };
        record_latency_samples(
            &mut collected,
            &samples,
            Some(Emission::Reranked),
            "warm_idle",
            "seeky-eval-v1",
        )
        .expect("recorded");
        assert!(collected.performance.search.is_empty());
        assert!(
            collected.performance.warnings.contains(
                &"search reranked warm_idle: reranker skipped by 2 of 2 searches \
                  (time_limit 2); read fewer pairs than configured in 0"
                    .to_string()
            ),
            "{:?}",
            collected.performance.warnings
        );
    }

    #[test]
    fn perf_report_includes_per_stage_latency_breakdown() {
        // SPEC-0003-R27: results.json carries p50/p95 per executed stage, with
        // the query embedding as its own row; a target without telemetry leaves
        // the breakdown null with a warning instead of zero.
        let mut samples = suites::SearchSamples {
            samples_ms: vec![10.0, 20.0, 30.0],
            queries: 3,
            repetitions: 1,
            missing: 0,
            stages_ms: BTreeMap::from([
                ("lexical", vec![1.0, 2.0, 3.0]),
                ("rerank", vec![1.0, 2.0, 3.0]),
            ]),
            query_embedding_ms: vec![4.0, 4.0, 4.0],
            reranker: suites::RerankerTally::default(),
        };
        let mut collected = Collected {
            performance: empty_performance("T2"),
            eligibility: Eligibility::new(
                budget::Tier::T2,
                &QuietWindow {
                    verified: true,
                    heavy_processes: Vec::new(),
                },
                false,
            ),
            indexing_progress: None,
        };
        record_latency_samples(
            &mut collected,
            &samples,
            Some(Emission::Reranked),
            "warm_idle",
            "seeky-eval-v1",
        )
        .expect("recorded");
        let measurement = &collected.performance.search[0];
        assert_eq!(measurement.stage, "reranked");
        let breakdown = measurement
            .stage_latency_ms
            .as_ref()
            .expect("stage breakdown");
        assert_eq!(breakdown["lexical"].samples, 3);
        assert!((breakdown["lexical"].p50 - 2.0).abs() < 1e-9);
        assert!((breakdown["rerank"].p95 - 2.9).abs() < 1e-9);
        assert_eq!(breakdown["query_embed"].samples, 3);
        assert!((breakdown["query_embed"].p50 - 4.0).abs() < 1e-9);

        // No telemetry at all: null, plus a warning naming the stage/condition.
        samples.stages_ms.clear();
        samples.query_embedding_ms.clear();
        let mut collected = Collected {
            performance: empty_performance("T2"),
            eligibility: Eligibility::new(
                budget::Tier::T2,
                &QuietWindow {
                    verified: true,
                    heavy_processes: Vec::new(),
                },
                false,
            ),
            indexing_progress: None,
        };
        record_latency_samples(
            &mut collected,
            &samples,
            Some(Emission::Instant),
            "warm_idle",
            "seeky-eval-v1",
        )
        .expect("recorded");
        assert!(collected.performance.search[0].stage_latency_ms.is_none());
        assert!(
            collected
                .performance
                .warnings
                .iter()
                .any(|warning| warning.starts_with("search instant warm_idle stage latencies"))
        );
    }
}
