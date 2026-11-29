//! `seeky-bench bakeoff` (SPEC-0005 R30, methodology section 8).
//!
//! Stage A screens reference-runtime candidates from their cached TREC runs and
//! scores them exclusively through `seeky-eval`; the Pareto frontier and the
//! deployment-cost table are written atomically with the report. Stages B and C
//! need the WP-2.1 engine and land with that integration; this command already
//! enforces the SPEC-0003-R21 test guard, so the test split can never be opened
//! by a screen or deploy run.

use crate::artifact::ArtifactDir;
use crate::corpus::{self, BenchPaths};
use crate::{DEFAULT_METRICS, Failure, Result, command_display, dataset_info};
use seeky_eval::{Dataset, MetricSelection, Split};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const AREAS: [&str; 6] = ["embedder", "reranker", "sparse", "snippet", "ocr", "visual"];
const STAGES: [&str; 3] = ["screen", "deploy", "confirm"];
const NO_ENGINE_YET: &str =
    "stages B and C need the WP-2.1 engine integration; only --stage screen is available";

/// Budget limits copied from methodology sections 5.1, 5.2, 5.3, and 5.4.
const D2_BYTES: u64 = 250 * 1024 * 1024;
const O3_BYTES: u64 = 150 * 1024 * 1024;
const V3_BYTES: u64 = 250 * 1024 * 1024;
const S2_P95_MS: f64 = 120.0;
const S6_P95_MS: f64 = 1500.0;
const I3_PASSAGES_PER_SECOND: f64 = 56.0;
const R3_PEAK_RSS_BYTES: u64 = 1_500 * 1024 * 1024;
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
struct CandidateResult {
    id: String,
    revision: String,
    variant: String,
    engine: String,
    run_trec_sha256: String,
    quality: Quality,
    cost: Cost,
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
    generated_at: String,
    command: Vec<String>,
    dataset: seeky_eval::DatasetInfo,
    candidates: Vec<CandidateResult>,
    pareto: Vec<String>,
    new_engine_margins: Vec<Margin>,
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
            "--confirmation",
            "--tier",
        ],
    )?;
    let stage = parsed.value("--stage").unwrap_or("screen").to_string();
    if !STAGES.contains(&stage.as_str()) {
        return Err(Failure::usage("--stage must be screen, deploy, or confirm"));
    }
    let candidates_path = PathBuf::from(parsed.required("--candidates")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let split = parsed.value("--split").unwrap_or("dev").to_string();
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

    match stage.as_str() {
        "confirm" => command_confirm(paths, &parsed, &corpus_id, &split),
        "deploy" => Err(Failure::usage(NO_ENGINE_YET)),
        _ => command_screen(
            paths,
            area,
            &corpus_id,
            &document,
            &candidates_path,
            &output,
            args,
        ),
    }
}

fn command_confirm(
    paths: &BenchPaths,
    parsed: &crate::Parsed,
    corpus_id: &str,
    split: &str,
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
    let text = std::fs::read_to_string(confirmation)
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
    Err(Failure::usage(NO_ENGINE_YET))
}

fn load_candidates(path: &Path) -> Result<CandidatesFile> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| Failure::dataset("candidates document cannot be read"))?;
    serde_json::from_str(&text)
        .map_err(|error| Failure::dataset(format!("candidates document is invalid: {error}")))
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

fn command_screen(
    paths: &BenchPaths,
    area: &str,
    corpus_id: &str,
    document: &CandidatesFile,
    candidates_path: &Path,
    output: &Path,
    args: &[String],
) -> Result<()> {
    let corpus = corpus::resolve(paths, corpus_id, false)?;
    let dataset = corpus::load_dataset(
        &corpus,
        Split::Dev,
        corpus.evaluation_configuration(false),
        None,
    )?;
    let selection = MetricSelection::from_ids(&DEFAULT_METRICS)
        .map_err(|error| Failure::report(error.to_string()))?;
    let limit = document.limit.unwrap_or(100);
    if !(1..=1000).contains(&limit) {
        return Err(Failure::usage("--limit must be in 1..=1000"));
    }
    let base = candidates_path.parent().unwrap_or_else(|| Path::new("."));
    let mut results = Vec::new();
    for entry in &document.candidates {
        let run_path = entry
            .run_trec
            .as_deref()
            .map(|run| {
                let path = Path::new(run);
                if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    base.join(path)
                }
            })
            .ok_or_else(|| Failure::dataset("a screen candidate needs run_trec"))?;
        results.push(evaluate_entry(
            entry, &dataset, &selection, &run_path, limit, area,
        )?);
    }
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
    let report = BakeoffReport {
        schema_version: 1,
        kind: "bakeoff",
        stage: "screen",
        area,
        corpus: corpus.id.clone(),
        split: "dev",
        limit,
        generated_at: crate::environment::rfc3339_now(),
        command: command_display(paths, &[], args),
        dataset: dataset_info(&dataset, &corpus.visibility),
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
            "objective": "maximise weighted nDCG@10 at the smallest total bytes",
            "frontier": &report.pareto,
            "rows": report.candidates.iter().map(|candidate| serde_json::json!({
                "id": candidate.id,
                "quality": candidate.quality.weighted_primary,
                "total_bytes": candidate.cost.total_bytes,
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
                "checks": &candidate.budget_checks,
            })).collect::<Vec<_>>(),
        }),
    )?;
    artifacts.write_text("summary.md", &render_summary(&report))?;
    artifacts.commit()?;
    println!(
        "bakeoff {} screen: {} candidates, Pareto frontier {:?}",
        area,
        report.candidates.len(),
        report.pareto
    );
    Ok(())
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
    let macro_metric = |id: &str| evaluation.macro_metrics.get(id).copied();
    let total_bytes = match (entry.model_bytes, entry.runtime_bytes) {
        (Some(model), Some(runtime)) => Some(model + runtime),
        (Some(model), None) => Some(model),
        (None, Some(runtime)) => Some(runtime),
        (None, None) => None,
    };
    let quality = Quality {
        weighted_primary: evaluation.weighted_primary,
        ndcg_10: macro_metric("ndcg_10"),
        mrr_10: macro_metric("mrr_10"),
        recall_100: macro_metric("recall_100"),
        success_1: macro_metric("success_1"),
        queries_without_positive: evaluation.queries_without_positive,
        unavailable_metrics: evaluation.unavailable_metrics.iter().cloned().collect(),
    };
    let cost = Cost {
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
    };
    let checks = budget_checks(area, &cost);
    Ok(CandidateResult {
        id: entry.id.clone(),
        revision: entry.revision.clone(),
        variant: entry.variant.clone(),
        engine: entry
            .engine
            .clone()
            .unwrap_or_else(|| "reference".to_string()),
        run_trec_sha256: crate::environment::sha256_hex(
            &std::fs::read(run_path)
                .map_err(|_| Failure::dataset("candidate run cannot be read"))?,
        ),
        quality,
        cost,
        pareto: None,
        pareto_reason: None,
        budget_checks: checks,
        new_engine_margin: None,
    })
}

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
    text.push_str(&format!("# {} bake-off — stage A screen\n\n", report.area));
    text.push_str("| Field | Value |\n|---|---|\n");
    text.push_str("| Work package / spec | WP-2.2 / SPEC-0005-R30 |\n");
    text.push_str(&format!("| Stage | {} |\n", report.stage));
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
         Stage B deployment costs and Stage C confirmation follow the funnel.\n\n",
    );
    text.push_str("## 1. Setup\n\n");
    text.push_str(&format!(
        "- Candidates: {}; metrics computed by `seeky-eval` only.\n",
        report.candidates.len()
    ));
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
        "| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s |\n",
    );
    text.push_str("|---|---|---:|---:|---:|---:|---:|---:|\n");
    for candidate in &report.candidates {
        let cost = &candidate.cost;
        text.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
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
    text.push_str(
        "Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) \
         after the WP-2.1 engine integration; the test split requires a confirmation manifest.\n\n",
    );
    text.push_str("## 5. Reproduction\n\n");
    text.push_str(
        "- Raw runs and candidate outputs stay outside the repository and are referenced by hash.\n",
    );
    text
}
