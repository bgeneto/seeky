//! `seeky-bench bakeoff` (SPEC-0005 R30, methodology section 8).
//!
//! Stage A scores reference-runtime candidates from their cached TREC runs;
//! Stage B runs deployed variants through the `seeky-engine` API on the declared
//! tier; Stage C repeats the measurement on the confirmation-guarded `test`
//! split. Every retrieval metric comes from `seeky-eval`; this module never
//! implements one. The SPEC-0003-R21 guard runs before any engine or test data
//! is opened.

use crate::artifact::ArtifactDir;
use crate::corpus::{self, BenchPaths};
use crate::engine::{self, EngineAdapter};
use crate::environment::EvaluationSettings;
use crate::eval::was_cut_before_filter;
use crate::perf::budget::Tier;
use crate::{DEFAULT_METRICS, DEFAULT_SEED, Failure, Result, command_display};
use seeky_engine::{SearchMode, SearchOptions, SearchRequest};
use seeky_eval::{
    Dataset, DatasetInfo, EvaluationResult, IndexReaders, MetricSelection, Run, RunRow, RunTarget,
    Split, SystemInfo,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

const AREAS: [&str; 8] = [
    "embedder", "reranker", "sparse", "snippet", "lexical", "filename", "ocr", "visual",
];
const STAGES: [&str; 3] = ["screen", "deploy", "confirm"];

/// Budget limits copied from methodology sections 5.1, 5.2, 5.3, and 5.4.
const D2_BYTES: u64 = 250 * 1024 * 1024;
const O3_BYTES: u64 = 150 * 1024 * 1024;
const V3_BYTES: u64 = 250 * 1024 * 1024;
const S1_P95_MS: f64 = 30.0;
const S2_P95_MS: f64 = 120.0;
const S6_P95_MS: f64 = 1500.0;
const I3_PASSAGES_PER_SECOND: f64 = 56.0;
const R3_PEAK_RSS_BYTES: u64 = 1_750_000_000;
const NEW_ENGINE_POINTS: f64 = 3.0;
const NEW_ENGINE_THROUGHPUT: f64 = 2.0;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidatesFile {
    schema_version: u32,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    corpus: Option<String>,
    #[serde(default)]
    split: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    candidates: Vec<CandidateEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CandidateEntry {
    id: String,
    revision: String,
    variant: String,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    new_engine: bool,
    #[serde(default)]
    integration_cost: Option<String>,
    #[serde(default)]
    coverage: Option<String>,
    #[serde(default)]
    model_bytes: Option<u64>,
    #[serde(default)]
    runtime_bytes: Option<u64>,
    #[serde(default)]
    run_trec: Option<String>,
    #[serde(default)]
    config: Option<String>,
    #[serde(default)]
    data_dir: Option<String>,
    #[serde(default)]
    load_ms: Option<f64>,
    #[serde(default)]
    peak_rss_bytes: Option<u64>,
    #[serde(default)]
    query_p95_ms: Option<f64>,
    #[serde(default)]
    passages_per_second: Option<f64>,
}

#[derive(Debug, Serialize)]
struct Quality {
    weighted_primary: Option<f64>,
    ndcg_10: Option<f64>,
    mrr_10: Option<f64>,
    recall_100: Option<f64>,
    success_1: Option<f64>,
    queries_without_positive: usize,
    unavailable_metrics: Vec<String>,
    /// SPEC-0003-R32; a run that does not search has none.
    #[serde(skip_serializing_if = "is_zero")]
    cut_before_filter: u64,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[derive(Debug, Serialize)]
struct Cost {
    new_engine: bool,
    model_bytes: Option<u64>,
    runtime_bytes: Option<u64>,
    total_bytes: Option<u64>,
    load_ms: Option<f64>,
    peak_rss_bytes: Option<u64>,
    query_p95_ms: Option<f64>,
    passages_per_second: Option<f64>,
    integration_cost: Option<String>,
    coverage: Option<String>,
}

#[derive(Debug, Serialize)]
struct Measured {
    /// The search that was measured (SPEC-0003-R43).
    system: SystemInfo,
    config_hash: String,
    queries: usize,
    query_p95_ms: Option<f64>,
    load_ms: Option<f64>,
    /// Methodology section 6: 1,000 query executions or 30 repetitions.
    qualifies_for_budget: bool,
}

#[derive(Debug, Serialize)]
struct Check {
    limit: f64,
    value: Option<f64>,
    status: &'static str,
}

#[derive(Clone, Debug, Serialize)]
struct Margin {
    baseline: Option<String>,
    quality_gap_points: Option<f64>,
    throughput_ratio: Option<f64>,
    required_points: f64,
    required_throughput_ratio: f64,
    met: bool,
    reason: String,
}

#[derive(Debug, Serialize)]
struct ConfirmationSummary {
    confirmation_id: String,
    confirmation_sha256: String,
}

#[derive(Debug, Serialize)]
struct CandidateResult {
    id: String,
    revision: String,
    variant: String,
    engine: String,
    run_trec_sha256: Option<String>,
    quality: Quality,
    cost: Cost,
    measured: Option<Measured>,
    pareto: Option<bool>,
    pareto_reason: Option<String>,
    budget_checks: BTreeMap<String, Check>,
    new_engine_margin: Option<Margin>,
}

#[derive(Debug, Serialize)]
struct BakeoffReport<'a> {
    schema_version: u32,
    kind: &'a str,
    stage: &'a str,
    area: &'a str,
    corpus: String,
    split: &'a str,
    limit: usize,
    tier: Option<String>,
    confirmation: Option<ConfirmationSummary>,
    generated_at: String,
    command: Vec<String>,
    dataset: seeky_eval::DatasetInfo,
    candidates: Vec<CandidateResult>,
    pareto: Vec<String>,
    new_engine_margins: Vec<Margin>,
}

/// Parsed Stage B/C engine inputs.
struct EngineInput {
    config_path: PathBuf,
    data_dir: PathBuf,
    limit: usize,
    confirmation: Option<PathBuf>,
}

struct EngineMeasurement {
    evaluation: EvaluationResult,
    load_ms: f64,
    query_p95_ms: Option<f64>,
    queries: usize,
    cut_before_filter: u64,
    system: SystemInfo,
    exposure: Option<serde_json::Value>,
}

/// Dispatch `seeky-bench bakeoff <area> ...`.
pub fn command(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let Some(area) = args.first().filter(|value| !value.starts_with("--")) else {
        return Err(Failure::usage("bakeoff requires an <area> argument"));
    };
    if !AREAS.contains(&area.as_str()) {
        return Err(Failure::usage(format!(
            "bakeoff area must be one of: {}",
            AREAS.join(", ")
        )));
    }
    let rest = &args[1..];
    let parsed = crate::parse_flags(
        rest,
        &[
            "--stage",
            "--candidates",
            "--corpus",
            "--output",
            "--split",
            "--judgment-set",
            "--confirmation",
            "--tier",
            "--config",
            "--data-dir",
            "--cpus",
            "--memory-limit",
        ],
    )?;
    let stage = parsed.value("--stage").unwrap_or("screen").to_string();
    if !STAGES.contains(&stage.as_str()) {
        return Err(Failure::usage("--stage must be screen, deploy, or confirm"));
    }
    let candidates_path = PathBuf::from(parsed.required("--candidates")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let split = parsed.value("--split").unwrap_or("dev").to_string();
    // SPEC-0004 5.6: the run may name the judged set explicitly, so a bake-off
    // on `sdc-v2` does not silently score the newest inherited set.
    let judgment_set = parsed.value("--judgment-set").map(str::to_string);
    let judgment_set = judgment_set.as_deref();
    // SPEC-0003-R21: the test split is used once, in Stage C, and only with a
    // predeclared confirmation. Check it before any document field.
    if split == "test" && stage != "confirm" {
        return Err(Failure::usage(
            "the test split is allowed only with --stage confirm (SPEC-0003-R21)",
        ));
    }
    let document = load_candidates(&candidates_path)?;
    if document.schema_version != 1 {
        return Err(Failure::dataset(
            "candidates document schema_version must be 1",
        ));
    }
    if let Some(declared) = document.area.as_deref()
        && declared != area
    {
        return Err(Failure::dataset(
            "candidates document area does not match the bakeoff area",
        ));
    }
    let corpus_id = parsed
        .value("--corpus")
        .map(str::to_string)
        .or(document.corpus.clone())
        .ok_or_else(|| Failure::usage("bakeoff requires --corpus"))?;
    if stage != "confirm"
        && let Some(declared) = document.split.as_deref()
        && declared != split
    {
        return Err(Failure::dataset(
            "candidates document split does not match --split",
        ));
    }
    if document.candidates.is_empty() {
        return Err(Failure::dataset("candidates document has no candidates"));
    }
    validate_entries(&document.candidates)?;
    let limit = document.limit.unwrap_or(100);
    if !(1..=1000).contains(&limit) {
        return Err(Failure::usage("--limit must be in 1..=1000"));
    }

    match stage.as_str() {
        "confirm" => command_confirm(
            paths,
            &parsed,
            area,
            &corpus_id,
            &split,
            &document,
            &output,
            judgment_set,
            args,
        ),
        "deploy" => command_deploy(
            paths,
            &parsed,
            area,
            &corpus_id,
            &split,
            &document,
            &candidates_path,
            &output,
            limit,
            judgment_set,
            args,
        ),
        _ => command_screen(
            paths,
            area,
            &corpus_id,
            &document,
            &candidates_path,
            &output,
            limit,
            judgment_set,
            args,
        ),
    }
}

// ---------------------------------------------------------------------------
// Stage A: screen
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn command_screen(
    paths: &BenchPaths,
    area: &str,
    corpus_id: &str,
    document: &CandidatesFile,
    candidates_path: &Path,
    output: &Path,
    limit: usize,
    judgment_set: Option<&str>,
    args: &[String],
) -> Result<()> {
    let corpus = corpus::resolve(paths, corpus_id, false)?;
    let dataset = corpus::load_dataset(
        &corpus,
        Split::Dev,
        corpus.evaluation_configuration(false),
        judgment_set,
    )?;
    let selection = MetricSelection::from_ids(&DEFAULT_METRICS)
        .map_err(|error| Failure::report(error.to_string()))?;
    let base = candidates_path.parent().unwrap_or_else(|| Path::new("."));
    let mut results = Vec::new();
    for entry in &document.candidates {
        let run_path = entry
            .run_trec
            .as_deref()
            .map(|run| resolve_relative(base, run))
            .ok_or_else(|| Failure::dataset("a screen candidate needs run_trec"))?;
        results.push(evaluate_entry(
            entry, &dataset, &selection, &run_path, limit, area,
        )?);
    }
    finish_report(
        paths, area, "screen", None, &corpus, "dev", limit, &dataset, results, None, output, args,
    )
}

fn evaluate_entry(
    entry: &CandidateEntry,
    dataset: &Dataset,
    selection: &MetricSelection,
    run_path: &Path,
    limit: usize,
    area: &str,
) -> Result<CandidateResult> {
    let run = seeky_eval::read_trec_run(run_path, dataset)
        .map_err(|error| Failure::dataset(error.to_string()))?;
    let evaluation = seeky_eval::evaluate(dataset, &run, selection)
        .map_err(|error| Failure::report(error.to_string()))?;
    if selection.max_cutoff() as usize > limit {
        return Err(Failure::report(
            "INSUFFICIENT_DEPTH: --limit is below the metric cutoff",
        ));
    }
    let quality = quality_from(&evaluation);
    let cost = cost_from(entry);
    let checks = budget_checks(area, &cost);
    Ok(CandidateResult {
        id: entry.id.clone(),
        revision: entry.revision.clone(),
        variant: entry.variant.clone(),
        engine: entry
            .engine
            .clone()
            .unwrap_or_else(|| "reference".to_string()),
        run_trec_sha256: Some(crate::environment::sha256_hex(
            &std::fs::read(run_path)
                .map_err(|_| Failure::dataset("candidate run cannot be read"))?,
        )),
        quality,
        cost,
        measured: None,
        pareto: None,
        pareto_reason: None,
        budget_checks: checks,
        new_engine_margin: None,
    })
}

// ---------------------------------------------------------------------------
// Stage B: deploy
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn command_deploy(
    paths: &BenchPaths,
    parsed: &crate::Parsed,
    area: &str,
    corpus_id: &str,
    split: &str,
    document: &CandidatesFile,
    candidates_path: &Path,
    output: &Path,
    limit: usize,
    judgment_set: Option<&str>,
    args: &[String],
) -> Result<()> {
    if split != "dev" {
        return Err(Failure::usage("Stage B measures the dev split"));
    }
    let tier = parse_tier(parsed)?;
    let corpus = corpus::resolve(paths, corpus_id, false)?;
    let dataset = corpus::load_dataset(
        &corpus,
        Split::Dev,
        corpus.evaluation_configuration(false),
        judgment_set,
    )?;
    let base = candidates_path.parent().unwrap_or_else(|| Path::new("."));
    let mut arms = Vec::with_capacity(document.candidates.len());
    for entry in &document.candidates {
        let config = entry
            .config
            .as_deref()
            .map(|path| resolve_relative(base, path))
            .ok_or_else(|| Failure::dataset("a deploy candidate needs config"))?;
        let data_dir = entry
            .data_dir
            .as_deref()
            .map(|path| resolve_relative(base, path))
            .ok_or_else(|| Failure::dataset("a deploy candidate needs data_dir"))?;
        arms.push((entry, config, data_dir));
    }
    require_same_files(&arms)?;
    let mut results = Vec::new();
    for (entry, config, data_dir) in arms {
        let measurement = run_engine_system(
            paths,
            &corpus,
            &dataset,
            &EngineInput {
                config_path: config,
                data_dir,
                limit,
                confirmation: None,
            },
            output,
        )?;
        results.push(deployed_result(entry, area, &measurement));
    }
    finish_report(
        paths,
        area,
        "deploy",
        Some(tier.as_str().to_string()),
        &corpus,
        "dev",
        limit,
        &dataset,
        results,
        None,
        output,
        args,
    )
}

/// Refuse arms whose indexes have read different files, since their quality
/// would differ for that alone. The recognizer can be what is compared, so it
/// may differ.
fn require_same_files(arms: &[(&CandidateEntry, PathBuf, PathBuf)]) -> Result<()> {
    let mut first: Option<(String, IndexReaders)> = None;
    for (entry, _, data_dir) in arms {
        let mut readers = engine::read_sidecar(&engine::sidecar_path(data_dir))?.readers;
        readers.recognizer = None;
        let name = format!("{} {}", entry.id, entry.variant);
        let Some((other, seen)) = &first else {
            first = Some((name, readers));
            continue;
        };
        if let Some(difference) = engine::reader_difference((other, seen), (&name, &readers)) {
            return Err(Failure::engine(format!(
                "INDEX_INCOMPATIBLE: the indexes have read different files: {difference}"
            )));
        }
    }
    Ok(())
}

fn deployed_result(
    entry: &CandidateEntry,
    area: &str,
    measurement: &EngineMeasurement,
) -> CandidateResult {
    let mut cost = cost_from(entry);
    if cost.query_p95_ms.is_none() {
        cost.query_p95_ms = measurement.query_p95_ms;
    }
    if cost.load_ms.is_none() {
        cost.load_ms = Some(measurement.load_ms);
    }
    let checks = budget_checks(area, &cost);
    CandidateResult {
        id: entry.id.clone(),
        revision: entry.revision.clone(),
        variant: entry.variant.clone(),
        engine: entry
            .engine
            .clone()
            .unwrap_or_else(|| "seeky-engine".to_string()),
        run_trec_sha256: None,
        quality: Quality {
            cut_before_filter: measurement.cut_before_filter,
            ..quality_from(&measurement.evaluation)
        },
        cost,
        measured: Some(Measured {
            system: measurement.system.clone(),
            config_hash: measurement.system.config_hash.clone(),
            queries: measurement.queries,
            query_p95_ms: measurement.query_p95_ms,
            load_ms: Some(measurement.load_ms),
            qualifies_for_budget: crate::perf::budget::sample_criteria_met(
                measurement.queries as u64,
                1,
            ),
        }),
        pareto: None,
        pareto_reason: None,
        budget_checks: checks,
        new_engine_margin: None,
    }
}

// ---------------------------------------------------------------------------
// Stage C: confirm
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn command_confirm(
    paths: &BenchPaths,
    parsed: &crate::Parsed,
    area: &str,
    corpus_id: &str,
    split: &str,
    document: &CandidatesFile,
    output: &Path,
    judgment_set: Option<&str>,
    args: &[String],
) -> Result<()> {
    if split != "test" {
        return Err(Failure::usage(
            "--stage confirm evaluates the test split; pass --split test",
        ));
    }
    let confirmation = parsed
        .value("--confirmation")
        .map(Path::new)
        .ok_or_else(|| Failure::usage("the test split requires --confirmation"))?;
    crate::gate::require_clean_tree(&paths.root)?;
    validate_confirmation(confirmation, corpus_id)?;
    let config_path = parsed
        .value("--config")
        .map(Path::new)
        .ok_or_else(|| Failure::usage("--stage confirm needs --config"))?;
    let data_dir = parsed
        .value("--data-dir")
        .map(Path::new)
        .ok_or_else(|| Failure::usage("--stage confirm needs --data-dir"))?;
    let limit = document.limit.unwrap_or(100);
    let corpus = corpus::resolve(paths, corpus_id, false)?;
    let dataset = corpus::load_dataset(
        &corpus,
        Split::Test,
        corpus.evaluation_configuration(false),
        judgment_set,
    )?;
    let measurement = run_engine_system(
        paths,
        &corpus,
        &dataset,
        &EngineInput {
            config_path: config_path.to_path_buf(),
            data_dir: data_dir.to_path_buf(),
            limit,
            confirmation: Some(confirmation.to_path_buf()),
        },
        output,
    )?;
    let entry = matching_entry(document)
        .ok_or_else(|| Failure::dataset("a confirm candidate needs a matching config"))?;
    let mut result = deployed_result(entry, area, &measurement);
    // Stage C is a quality confirmation: cost fields are metadata only.
    result.cost = cost_from(entry);
    let confirmation_summary = measurement
        .exposure
        .as_ref()
        .and_then(|exposure| {
            Some(ConfirmationSummary {
                confirmation_id: exposure.get("confirmation_id")?.as_str()?.to_string(),
                confirmation_sha256: exposure.get("confirmation_sha256")?.as_str()?.to_string(),
            })
        })
        .ok_or_else(|| Failure::dataset("the exposure record is missing its confirmation"))?;
    finish_report(
        paths,
        area,
        "confirm",
        None,
        &corpus,
        "test",
        limit,
        &dataset,
        vec![result],
        Some((confirmation_summary, measurement.exposure.clone())),
        output,
        args,
    )
}

fn matching_entry(document: &CandidatesFile) -> Option<&CandidateEntry> {
    if document.candidates.len() == 1 {
        return document.candidates.first();
    }
    document
        .candidates
        .iter()
        .find(|entry| entry.config.is_some())
}

/// Early SPEC-0003-R21 checks so a stale confirmation fails before engine work.
/// `gate::begin_test_run` repeats the full validation, including the ledger.
fn validate_confirmation(path: &Path, corpus_id: &str) -> Result<()> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| Failure::dataset("confirmation manifest cannot be read"))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| Failure::dataset("confirmation manifest is not valid JSON"))?;
    if value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(1)
    {
        return Err(Failure::dataset(
            "confirmation manifest schema_version must be 1",
        ));
    }
    if value.get("split").and_then(serde_json::Value::as_str) != Some("test") {
        return Err(Failure::dataset(
            "confirmation manifest must declare the test split",
        ));
    }
    let declared = value
        .get("dataset")
        .and_then(|dataset| dataset.get("id"))
        .and_then(serde_json::Value::as_str);
    if declared != Some(corpus_id) {
        return Err(Failure::dataset(
            "confirmation manifest dataset does not match --corpus",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Engine execution shared by Stage B and Stage C
// ---------------------------------------------------------------------------

fn run_engine_system(
    paths: &BenchPaths,
    corpus: &corpus::Corpus,
    dataset: &Dataset,
    input: &EngineInput,
    output: &Path,
) -> Result<EngineMeasurement> {
    let sidecar = engine::sidecar_path(&input.data_dir);
    if !sidecar.is_file() {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: no index metadata; run `seeky-bench index` first",
        ));
    }
    let config = crate::environment::load_run_config(&input.config_path)?;
    let started = Instant::now();
    let adapter = EngineAdapter::open(&input.data_dir, &config)?;
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    let index = engine::verify_index(
        adapter.engine(),
        &sidecar,
        corpus,
        &dataset.corpus_hash,
        false,
    )?;
    let settings = EvaluationSettings {
        split: dataset.split,
        configuration: dataset.configuration,
        limit: input.limit,
        metrics: crate::metric_ids(),
        seed: DEFAULT_SEED.to_string(),
    };
    let mut system = adapter
        .measured_system(&config, Some(&settings), index.readers)?
        .info;
    let mut exposure_started = None;
    if let Some(confirmation) = input.confirmation.as_deref() {
        let began = crate::gate::begin_test_run(
            paths,
            corpus,
            dataset,
            confirmation,
            &input.config_path,
            &system.config_hash,
            &settings,
            output,
        )?;
        system.system_id = began.system_id().to_string();
        exposure_started = Some(began);
    }

    let roots = adapter.corpus_roots(corpus)?;
    let selection = crate::selection()?;
    let max_cutoff = selection.max_cutoff() as usize;
    let query_filters = corpus::query_filters(corpus, dataset.split)?;

    let mut document_rows: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
    let mut samples_ms = Vec::new();
    let mut cut_before_filter = 0_u64;
    for query in dataset.queries() {
        let filter = match query
            .filters
            .as_ref()
            .or_else(|| query_filters.get(&query.id))
        {
            Some(value) => Some(
                engine::parse_query_filter(value, &roots.ids)
                    .map_err(|error| Failure::dataset(error.to_string()))?,
            ),
            None => None,
        };
        let declared_filter = filter.is_some();
        let began = Instant::now();
        let outcome = adapter.final_list(
            &SearchRequest {
                query: query.text.clone(),
                limit: Some(input.limit),
                utc_offset_minutes: None,
                typing: false,
            },
            SearchOptions {
                mode: SearchMode::Evaluation,
                filters: filter,
                telemetry: false,
            },
        )?;
        samples_ms.push(began.elapsed().as_secs_f64() * 1000.0);
        cut_before_filter += u64::from(was_cut_before_filter(&outcome, max_cutoff));
        if engine::depth_is_insufficient(
            &outcome.depth,
            outcome.filter.as_ref(),
            max_cutoff,
            declared_filter,
        ) {
            return Err(Failure::report(format!(
                "INSUFFICIENT_DEPTH: query {} returned {} hits below the {max_cutoff} cutoff",
                query.id, outcome.depth.returned_hits
            )));
        }
        let mut seen = BTreeSet::new();
        for (index, hit) in outcome.response.hits.iter().enumerate() {
            let document_id = engine::hit_document(dataset, hit, &roots.prefixes)
                .map_err(|error| Failure::dataset(error.to_string()))?;
            if seen.insert(document_id.clone()) {
                document_rows
                    .entry(query.id.clone())
                    .or_default()
                    .push((document_id, hit.score));
            }
            let _ = index;
        }
    }

    let run_id = format!("seekybench{}", &system.config_hash[..12]);
    let mut rows = Vec::new();
    for (query_id, documents) in &document_rows {
        for (index, (document_id, score)) in documents.iter().enumerate() {
            rows.push(RunRow {
                query_id: query_id.clone(),
                target: RunTarget::Document(document_id.clone()),
                rank: u32::try_from(index + 1).unwrap_or(u32::MAX),
                score: *score,
            });
        }
    }
    let document_run = Run {
        run_id,
        system_id: system.system_id.clone(),
        rows,
    };
    let evaluation = seeky_eval::evaluate(dataset, &document_run, &selection)
        .map_err(|error| Failure::report(error.to_string()))?;
    let exposure = match exposure_started.as_ref() {
        Some(began) => Some(crate::gate::complete_test_run(
            paths,
            began,
            &system.config_hash,
        )?),
        None => None,
    };
    adapter.shutdown()?;
    Ok(EngineMeasurement {
        evaluation,
        cut_before_filter,
        load_ms,
        query_p95_ms: percentile95(&samples_ms),
        queries: samples_ms.len(),
        system,
        exposure,
    })
}

fn percentile95(samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let index = ((sorted.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    Some(sorted[index])
}

// ---------------------------------------------------------------------------
// Report assembly
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn finish_report(
    paths: &BenchPaths,
    area: &str,
    stage: &str,
    tier: Option<String>,
    corpus: &corpus::Corpus,
    split: &str,
    limit: usize,
    dataset: &Dataset,
    mut results: Vec<CandidateResult>,
    confirmation: Option<(ConfirmationSummary, Option<serde_json::Value>)>,
    output: &Path,
    args: &[String],
) -> Result<()> {
    results.sort_by(|left, right| left.id.cmp(&right.id));
    let pareto = mark_pareto(&mut results);
    let margins = new_engine_margins(&results);
    let mut assigned = margins.iter();
    for result in &mut results {
        if result.cost.new_engine
            && let Some(margin) = assigned.next()
        {
            result.new_engine_margin = Some(margin.clone());
        }
    }
    let (confirmation_summary, exposure) = match confirmation {
        Some((summary, exposure)) => (Some(summary), exposure),
        None => (None, None),
    };
    let report = BakeoffReport {
        schema_version: 1,
        kind: "bakeoff",
        stage,
        area,
        corpus: corpus.id.clone(),
        split,
        limit,
        tier,
        confirmation: confirmation_summary,
        generated_at: crate::environment::rfc3339_now(),
        command: command_display(paths, &[], args),
        dataset: DatasetInfo::of(dataset, &corpus.visibility),
        candidates: results,
        pareto,
        new_engine_margins: margins,
    };
    let artifacts = ArtifactDir::new(output)?;
    artifacts.write_json("results.json", &report)?;
    artifacts.write_json(
        "pareto.json",
        &serde_json::json!({
            "schema_version": 1,
            "area": area,
            "stage": stage,
            "objective": "maximise weighted nDCG@10 at the smallest total bytes",
            "frontier": &report.pareto,
            "rows": report.candidates.iter().map(|candidate| serde_json::json!({
                "id": candidate.id,
                "quality": quality_value(&candidate.quality),
                "total_bytes": candidate.cost.total_bytes,
                "query_p95_ms": candidate.cost.query_p95_ms,
                "pareto": candidate.pareto,
                "reason": candidate.pareto_reason,
            })).collect::<Vec<_>>(),
        }),
    )?;
    artifacts.write_json(
        "deployment-costs.json",
        &serde_json::json!({
            "schema_version": 1,
            "area": area,
            "stage": stage,
            "tier": report.tier,
            "methodology": "section 8.5",
            "rows": report.candidates.iter().map(|candidate| serde_json::json!({
                "id": candidate.id,
                "revision": candidate.revision,
                "variant": candidate.variant,
                "engine": candidate.engine,
                "deployment_variant": format!("{}/{}", candidate.engine, candidate.variant),
                "new_engine": candidate.cost.new_engine,
                "runtime_bytes": candidate.cost.runtime_bytes,
                "model_bytes": candidate.cost.model_bytes,
                "load_ms": candidate.cost.load_ms,
                "peak_rss_bytes": candidate.cost.peak_rss_bytes,
                "query_p95_ms": candidate.cost.query_p95_ms,
                "passages_per_second": candidate.cost.passages_per_second,
                "integration_cost": candidate.cost.integration_cost.as_deref(),
                "coverage": candidate.cost.coverage.as_deref(),
                "qualifies_for_budget": candidate
                    .measured
                    .as_ref()
                    .is_some_and(|measured| measured.qualifies_for_budget),
                "checks": &candidate.budget_checks,
            })).collect::<Vec<_>>(),
        }),
    )?;
    if let Some(exposure) = &exposure {
        artifacts.write_json("exposure.json", exposure)?;
    }
    artifacts.write_text("summary.md", &render_summary(&report))?;
    artifacts.commit()?;
    println!(
        "bakeoff {} {}: {} candidates, Pareto frontier {:?}",
        area,
        stage,
        report.candidates.len(),
        report.pareto
    );
    Ok(())
}

fn quality_from(evaluation: &EvaluationResult) -> Quality {
    let macro_metric = |id: &str| evaluation.macro_metrics.get(id).copied();
    Quality {
        weighted_primary: evaluation.weighted_primary,
        ndcg_10: macro_metric("ndcg_10"),
        mrr_10: macro_metric("mrr_10"),
        recall_100: macro_metric("recall_100"),
        success_1: macro_metric("success_1"),
        queries_without_positive: evaluation.queries_without_positive,
        unavailable_metrics: evaluation.unavailable_metrics.iter().cloned().collect(),
        cut_before_filter: 0,
    }
}

fn cost_from(entry: &CandidateEntry) -> Cost {
    let total_bytes = match (entry.model_bytes, entry.runtime_bytes) {
        (Some(model), Some(runtime)) => Some(model + runtime),
        (Some(model), None) => Some(model),
        (None, Some(runtime)) => Some(runtime),
        (None, None) => None,
    };
    Cost {
        new_engine: entry.new_engine,
        model_bytes: entry.model_bytes,
        runtime_bytes: entry.runtime_bytes,
        total_bytes,
        load_ms: entry.load_ms,
        peak_rss_bytes: entry.peak_rss_bytes,
        query_p95_ms: entry.query_p95_ms,
        passages_per_second: entry.passages_per_second,
        integration_cost: entry.integration_cost.clone(),
        coverage: entry.coverage.clone(),
    }
}

// ---------------------------------------------------------------------------
// Candidate document validation
// ---------------------------------------------------------------------------

fn load_candidates(path: &Path) -> Result<CandidatesFile> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| Failure::dataset("candidates document cannot be read"))?;
    serde_json::from_str(&text)
        .map_err(|error| Failure::dataset(format!("candidates document is invalid: {error}")))
}

fn resolve_relative(base: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn parse_tier(parsed: &crate::Parsed) -> Result<Tier> {
    let tier = parsed
        .value("--tier")
        .ok_or_else(|| Failure::usage("Stage B requires --tier"))?;
    let tier = Tier::parse(tier)?;
    let cpus = parsed
        .value("--cpus")
        .map(crate::perf::platform::parse_cpu_list)
        .transpose()
        .map_err(|error| Failure::usage(format!("--cpus: {error}")))?;
    let memory_limit_bytes = parsed
        .value("--memory-limit")
        .map(|value| crate::perf::parse_positive("--memory-limit", value, u64::MAX))
        .transpose()?;
    let declaration = crate::perf::budget::TierDeclaration {
        tier,
        cpus,
        memory_limit_bytes,
    };
    crate::perf::budget::validate_tier(&declaration, &crate::perf::capture_host())?;
    Ok(tier)
}

fn validate_entries(entries: &[CandidateEntry]) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for entry in entries {
        if entry.id.is_empty() || entry.revision.is_empty() || entry.variant.is_empty() {
            return Err(Failure::dataset(
                "candidate id, revision, and variant are required",
            ));
        }
        if !seen.insert((
            entry.id.clone(),
            entry.revision.clone(),
            entry.variant.clone(),
        )) {
            return Err(Failure::dataset(
                "candidate (id, revision, variant) tuples must be unique",
            ));
        }
        for value in [entry.load_ms, entry.query_p95_ms, entry.passages_per_second]
            .into_iter()
            .flatten()
        {
            if !value.is_finite() || value < 0.0 {
                return Err(Failure::dataset(
                    "candidate measurements must be finite and non-negative",
                ));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Checks, frontier, margins, summary
// ---------------------------------------------------------------------------

fn check(value: Option<f64>, limit: f64, at_most: bool) -> Check {
    let status = match value {
        None => "not_measured",
        Some(value) if at_most && value <= limit => "pass",
        Some(value) if !at_most && value >= limit => "pass",
        Some(_) => "fail",
    };
    Check {
        limit,
        value,
        status,
    }
}

fn budget_checks(area: &str, cost: &Cost) -> BTreeMap<String, Check> {
    let mut checks = BTreeMap::new();
    let bytes = cost.total_bytes.map(|value| value as f64);
    let rss = cost.peak_rss_bytes.map(|value| value as f64);
    match area {
        "embedder" => {
            checks.insert("D2".into(), check(bytes, D2_BYTES as f64, true));
            checks.insert("S2".into(), check(cost.query_p95_ms, S2_P95_MS, true));
            checks.insert(
                "I3".into(),
                check(cost.passages_per_second, I3_PASSAGES_PER_SECOND, false),
            );
        }
        "reranker" => {
            checks.insert("S6".into(), check(cost.query_p95_ms, S6_P95_MS, true));
        }
        "sparse" | "snippet" => {
            checks.insert("S2".into(), check(cost.query_p95_ms, S2_P95_MS, true));
            checks.insert(
                "I3".into(),
                check(cost.passages_per_second, I3_PASSAGES_PER_SECOND, false),
            );
        }
        "lexical" => {
            // S1 is the Instant stage (filename + lexical); the lexical
            // candidate is measured against the same p95 ceiling.
            checks.insert("S1".into(), check(cost.query_p95_ms, S1_P95_MS, true));
            checks.insert(
                "I3".into(),
                check(cost.passages_per_second, I3_PASSAGES_PER_SECOND, false),
            );
        }
        "filename" => {
            // S1 is the Instant stage and the filename channel is part of it,
            // so the same p95 ceiling applies. I3 is not: it counts passages
            // per second, and a filename component indexes files.
            checks.insert("S1".into(), check(cost.query_p95_ms, S1_P95_MS, true));
        }
        "ocr" => {
            checks.insert("O3".into(), check(bytes, O3_BYTES as f64, true));
        }
        "visual" => {
            checks.insert("V3".into(), check(bytes, V3_BYTES as f64, true));
            checks.insert("S2".into(), check(cost.query_p95_ms, S2_P95_MS, true));
        }
        _ => {}
    }
    checks.insert("R3".into(), check(rss, R3_PEAK_RSS_BYTES as f64, true));
    checks
}

fn quality_value(quality: &Quality) -> Option<f64> {
    // The weighted primary needs all four language slices; small or synthetic
    // screening sets fall back to macro nDCG@10 so the frontier stays defined.
    quality.weighted_primary.or(quality.ndcg_10)
}

fn dominates(left: &CandidateResult, right: &CandidateResult) -> bool {
    let (Some(left_quality), Some(right_quality)) =
        (quality_value(&left.quality), quality_value(&right.quality))
    else {
        return false;
    };
    let (Some(left_cost), Some(right_cost)) = (left.cost.total_bytes, right.cost.total_bytes)
    else {
        return false;
    };
    left_quality >= right_quality
        && left_cost <= right_cost
        && (left_quality > right_quality || left_cost < right_cost)
}

fn mark_pareto(results: &mut [CandidateResult]) -> Vec<String> {
    for index in 0..results.len() {
        let dominated = results
            .iter()
            .enumerate()
            .any(|(other, candidate)| other != index && dominates(candidate, &results[index]));
        let known = quality_value(&results[index].quality).is_some()
            && results[index].cost.total_bytes.is_some();
        results[index].pareto = if known { Some(!dominated) } else { None };
        results[index].pareto_reason = if known {
            None
        } else {
            Some("quality or cost is not measured".to_string())
        };
    }
    results
        .iter()
        .filter(|candidate| candidate.pareto == Some(true))
        .map(|candidate| candidate.id.clone())
        .collect()
}

fn new_engine_margins(results: &[CandidateResult]) -> Vec<Margin> {
    let baseline = results
        .iter()
        .filter(|candidate| !candidate.cost.new_engine)
        .filter_map(|candidate| {
            quality_value(&candidate.quality).map(|quality| {
                (
                    candidate.id.clone(),
                    quality,
                    candidate.cost.passages_per_second,
                )
            })
        })
        .max_by(|left, right| left.1.total_cmp(&right.1));
    let mut margins = Vec::new();
    for candidate in results.iter().filter(|candidate| candidate.cost.new_engine) {
        let Some((baseline_id, baseline_quality, baseline_throughput)) = &baseline else {
            margins.push(Margin {
                baseline: None,
                quality_gap_points: None,
                throughput_ratio: None,
                required_points: NEW_ENGINE_POINTS,
                required_throughput_ratio: NEW_ENGINE_THROUGHPUT,
                met: false,
                reason: "no ONNX Runtime candidate to compare against".to_string(),
            });
            continue;
        };
        let quality_gap =
            quality_value(&candidate.quality).map(|quality| 100.0 * (quality - baseline_quality));
        let throughput_ratio = match (candidate.cost.passages_per_second, baseline_throughput) {
            (Some(candidate), Some(baseline)) if *baseline > 0.0 => Some(candidate / baseline),
            _ => None,
        };
        let quality_met = quality_gap.is_some_and(|gap| gap >= NEW_ENGINE_POINTS);
        let throughput_met = throughput_ratio.is_some_and(|ratio| ratio >= NEW_ENGINE_THROUGHPUT)
            && quality_gap.is_some_and(|gap| gap >= 0.0);
        margins.push(Margin {
            baseline: Some(baseline_id.clone()),
            quality_gap_points: quality_gap,
            throughput_ratio,
            required_points: NEW_ENGINE_POINTS,
            required_throughput_ratio: NEW_ENGINE_THROUGHPUT,
            met: quality_met || throughput_met,
            reason: if quality_met || throughput_met {
                "clears the methodology section 8.6 new-engine margin".to_string()
            } else {
                "below the section 8.6 new-engine margin".to_string()
            },
        });
    }
    margins
}

fn format_option(value: Option<f64>, digits: usize) -> String {
    value.map_or_else(|| "—".to_string(), |value| format!("{value:.digits$}"))
}

fn render_summary(report: &BakeoffReport<'_>) -> String {
    let mut text = String::new();
    text.push_str(&format!(
        "# {} bake-off — stage {:?}\n\n",
        report.area, report.stage
    ));
    text.push_str("| Field | Value |\n|---|---|\n");
    text.push_str("| Work package / spec | WP-2.2 / SPEC-0005-R30 |\n");
    text.push_str(&format!("| Stage | {} |\n", report.stage));
    text.push_str(&format!(
        "| Tier | {} |\n",
        report.tier.as_deref().unwrap_or("not declared")
    ));
    if let Some(confirmation) = &report.confirmation {
        text.push_str(&format!(
            "| Confirmation | {} (`{}`) |\n",
            confirmation.confirmation_id, confirmation.confirmation_sha256
        ));
    }
    text.push_str(&format!(
        "| Dataset | {} ({:?}, limit {}) |\n",
        report.dataset.id, report.dataset.split, report.limit
    ));
    text.push_str(&format!(
        "| Corpus hash | `{}` |\n",
        report.dataset.corpus_hash
    ));
    text.push_str(&format!("| Generated | {} |\n\n", report.generated_at));
    text.push_str(
        "No model is selected by this report. Stage A ranks reference-runtime candidates; \
         Stage B measures deployed variants on the declared tier; Stage C confirms on the \
         test split under a predeclared confirmation. Metrics come from `seeky-eval` only.\n\n",
    );
    text.push_str("## 1. Setup\n\n");
    text.push_str(&format!("- Candidates: {}.\n", report.candidates.len()));
    let recognizers: Vec<_> = report
        .candidates
        .iter()
        .filter_map(|candidate| {
            let pipeline = candidate.measured.as_ref()?.system.pipeline.as_ref()?;
            Some((&candidate.id, pipeline.readers.recognizer.as_deref()))
        })
        .collect();
    if recognizers.iter().any(|(_, name)| name.is_some()) {
        for (id, name) in recognizers {
            let name = name.map_or_else(|| "none".to_string(), |name| format!("`{name}`"));
            text.push_str(&format!("- Recognizer of the index of {id}: {name}.\n"));
        }
    }
    text.push_str(&format!("- Command: `{}`\n\n", report.command.join(" ")));
    text.push_str("## 2. Results\n\n### Quality\n\n");
    text.push_str("| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |\n");
    text.push_str("|---|---:|---:|---:|---:|---:|\n");
    for candidate in &report.candidates {
        let quality = &candidate.quality;
        text.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            candidate.id,
            format_option(quality.weighted_primary, 4),
            format_option(quality.ndcg_10, 4),
            format_option(quality.mrr_10, 4),
            format_option(quality.recall_100, 4),
            format_option(quality.success_1, 4),
        ));
    }
    text.push_str("\n### Deployment costs\n\n");
    text.push_str(
        "| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |\n",
    );
    text.push_str("|---|---|---:|---:|---:|---:|---:|---:|---|\n");
    for candidate in &report.candidates {
        let cost = &candidate.cost;
        text.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            candidate.id,
            cost.new_engine,
            cost.model_bytes
                .map_or_else(|| "—".to_string(), |value| value.to_string()),
            cost.runtime_bytes
                .map_or_else(|| "—".to_string(), |value| value.to_string()),
            format_option(cost.load_ms, 1),
            cost.peak_rss_bytes
                .map_or_else(|| "—".to_string(), |value| value.to_string()),
            format_option(cost.query_p95_ms, 2),
            format_option(cost.passages_per_second, 2),
            candidate
                .measured
                .as_ref()
                .map_or("not applicable", |measured| {
                    if measured.qualifies_for_budget {
                        "yes"
                    } else {
                        "no"
                    }
                }),
        ));
    }
    text.push_str("\n### Pareto view\n\n");
    text.push_str(&format!(
        "Frontier: {}\n\n",
        if report.pareto.is_empty() {
            "none".to_string()
        } else {
            report.pareto.join(", ")
        }
    ));
    text.push_str("## 3. Analysis\n\n### Budget checks\n\n");
    for candidate in &report.candidates {
        text.push_str(&format!("- {}: ", candidate.id));
        if candidate.budget_checks.is_empty() {
            text.push_str("no applicable check\n");
            continue;
        }
        let mut first = true;
        for (gate, check) in &candidate.budget_checks {
            if !first {
                text.push_str("; ");
            }
            first = false;
            text.push_str(&format!("{gate} {}", check.status));
        }
        if !candidate
            .measured
            .as_ref()
            .is_none_or(|measured| measured.qualifies_for_budget)
        {
            text.push_str(" (not budget-eligible: fewer than 1,000 query samples)");
        }
        text.push('\n');
    }
    text.push_str("\n### New-engine margins (methodology section 8.6)\n\n");
    if report.new_engine_margins.is_empty() {
        text.push_str("No candidate needs an engine beyond ONNX Runtime.\n");
    } else {
        for margin in &report.new_engine_margins {
            text.push_str(&format!(
                "- against {}: {} (gap {} points, throughput {}x)\n",
                margin.baseline.as_deref().unwrap_or("none"),
                margin.reason,
                format_option(margin.quality_gap_points, 2),
                format_option(margin.throughput_ratio, 2),
            ));
        }
    }
    text.push_str("\n## 4. Decision and follow-ups\n\n");
    text.push_str(match report.stage {
        "screen" => {
            "Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) \
             with a confirmation manifest.\n\n"
        }
        "deploy" => {
            "Stage B evidence. A measured difference inside the confidence interval is a tie; \
             Stage C confirms the finalists on the test split.\n\n"
        }
        _ => {
            "Stage C confirmation. The exposure ledger records every system that saw test data.\n\n"
        }
    });
    text.push_str("## 5. Reproduction\n\n");
    text.push_str(
        "- Raw runs and candidate outputs stay outside the repository and are referenced by hash.\n",
    );
    text
}
