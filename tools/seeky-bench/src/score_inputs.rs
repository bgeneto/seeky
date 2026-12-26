//! `score-inputs` and `usual-range` (step S4.8, ADR-0110 decisions 11 and 13):
//! what the score of each question of a judged set is made of, for a fit.
//!
//! The files have numbers and the IDs of questions and documents of the set.
//! They have no text, no path, and no word of a query.

use crate::artifact::ArtifactDir;
use crate::corpus::{self, BenchPaths};
use crate::engine::{self, EngineAdapter};
use crate::environment::{self, EvaluationSettings};
use crate::ranking::NO_TIME_LIMIT_MS;
use crate::{Failure, Result, parse_flags};
use seeky_engine::{RankingConfig, ScoreInput, SearchMode, SearchOptions, SearchRequest};
use seeky_eval::{CommitInfo, DatasetInfo, Split, SystemInfo};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const META: &str = "meta.json";
const LINES: &str = "inputs.jsonl";
const SCHEMA: u32 = 1;

/// What the files of one run of `score-inputs` measured.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct InputsMeta {
    schema_version: u32,
    program: String,
    version: String,
    pub(crate) commit: CommitInfo,
    pub(crate) command: Vec<String>,
    pub(crate) corpus: String,
    pub(crate) code_enabled: bool,
    pub(crate) limit: usize,
    pub(crate) dataset: DatasetInfo,
    /// The search, with the ranking with which the inputs were made.
    pub(crate) system: SystemInfo,
    /// The output of the reranker, `sigmoid` or `none`, when one read the
    /// questions.
    pub(crate) reranker: Option<String>,
}

/// One question in one variant of the full text.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct InputLine {
    pub(crate) query: String,
    /// With the limits of the full text (ADR-0070, ADR-0104).
    pub(crate) limits: bool,
    /// The ID of each document of the input, by its number.
    pub(crate) documents: Vec<String>,
    /// The documents in the order in which the engine showed them by the score.
    pub(crate) order: Vec<u32>,
    /// `r` of each document that the reranker read (ADR-0110, decision 12).
    #[serde(default, rename = "r")]
    pub(crate) reranker: Vec<(u32, f64)>,
    pub(crate) input: ScoreInput,
}

/// The files of one run of `score-inputs`, of the `dev` split only.
pub(crate) fn read(dir: &Path) -> Result<(InputsMeta, Vec<InputLine>)> {
    let invalid = |what: &str| Failure::report(format!("SCORE_INPUT_INVALID: {what}"));
    let meta = std::fs::read_to_string(dir.join(META))
        .map_err(|error| invalid(&format!("{META}: {}", error.kind())))?;
    let meta: InputsMeta = serde_json::from_str(&meta)
        .map_err(|error| invalid(&format!("{META}: line {}", error.line())))?;
    if meta.schema_version != SCHEMA {
        return Err(invalid("another version of the files"));
    }
    if meta.dataset.split != Split::Dev {
        return Err(Failure::usage("a fit never reads the test split"));
    }
    let file = std::fs::File::open(dir.join(LINES))
        .map_err(|error| invalid(&format!("{LINES}: {}", error.kind())))?;
    let mut lines = Vec::new();
    for (number, line) in (1..).zip(std::io::BufReader::new(file).lines()) {
        let line = line.map_err(|error| invalid(&format!("{LINES}: {}", error.kind())))?;
        let line: InputLine =
            serde_json::from_str(&line).map_err(|_| invalid(&format!("{LINES}: line {number}")))?;
        let documents = line.input.documents as usize;
        let numbers = line
            .order
            .iter()
            .chain(line.reranker.iter().map(|(d, _)| d));
        if line.documents.len() != documents
            || numbers.into_iter().any(|&d| d as usize >= documents)
        {
            return Err(invalid(&format!("{LINES}: line {number}")));
        }
        lines.push(line);
    }
    let asked = |limits| lines.iter().filter(|line| line.limits == limits).count() as u64;
    if asked(true) != meta.dataset.query_count || asked(false) != meta.dataset.query_count {
        return Err(invalid("not one line for each question and variant"));
    }
    Ok((meta, lines))
}

/// The ranking of the run with the score on, and with or without the reranker.
fn measured_ranking(mut ranking: RankingConfig, reranker: bool) -> Result<RankingConfig> {
    ranking.score.enabled = true;
    ranking.rerank.enabled = reranker;
    if reranker {
        ranking.rerank.latency_budget_ms = Some(NO_TIME_LIMIT_MS);
    }
    // A replay orders as the document layer of the application does.
    let refused = [
        (!ranking.document.enabled, "document.enabled = false"),
        (ranking.diversity.enabled, "diversity.enabled"),
        (
            ranking.dedupe.simhash_hamming_threshold.is_some(),
            "dedupe.simhash_hamming_threshold",
        ),
        (
            ranking.dedupe.passage_cosine_threshold.is_some(),
            "dedupe.passage_cosine_threshold",
        ),
    ];
    match refused.iter().find(|(set, _)| *set) {
        Some((_, knob)) => Err(Failure::usage(format!(
            "score-inputs does not replay `{knob}`"
        ))),
        None => Ok(ranking),
    }
}

/// The output activation of the reranker pack of the run.
fn activation() -> Result<String> {
    let unknown = || Failure::usage("--reranker needs SEEKY_RERANK_DIR with a model.json");
    let dir = std::env::var_os("SEEKY_RERANK_DIR").ok_or_else(unknown)?;
    let text =
        std::fs::read_to_string(PathBuf::from(dir).join("model.json")).map_err(|_| unknown())?;
    let manifest: serde_json::Value = serde_json::from_str(&text).map_err(|_| unknown())?;
    fn find(value: &serde_json::Value) -> Option<&str> {
        match value {
            serde_json::Value::Object(map) => map
                .get("output_activation")
                .and_then(serde_json::Value::as_str)
                .or_else(|| map.values().find_map(find)),
            serde_json::Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    match find(&manifest) {
        Some(known @ ("sigmoid" | "none")) => Ok(known.to_string()),
        _ => Err(unknown()),
    }
}

pub(crate) fn command(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let parsed = parse_flags(
        args,
        &[
            "--corpus",
            "--split",
            "--config",
            "--data-dir",
            "--output",
            "--judgment-set",
            "--limit",
            "--seed",
            "--code-enabled",
            "--reranker",
        ],
    )?;
    if crate::parse_split(parsed.required("--split")?)? != Split::Dev {
        return Err(Failure::usage("a fit never reads the test split"));
    }
    let corpus_id = parsed.required("--corpus")?.to_string();
    let data_dir = PathBuf::from(parsed.required("--data-dir")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let limit = match parsed.value("--limit") {
        Some(value) => crate::parse_limit(value)?,
        None => crate::DEFAULT_LIMIT,
    };
    let code_enabled = parsed.flag("--code-enabled");
    let reranker = parsed.flag("--reranker").then(activation).transpose()?;
    let mut config = environment::load_run_config(&PathBuf::from(parsed.required("--config")?))?;
    config.ranking = Some(measured_ranking(
        config.ranking.take().unwrap_or_default(),
        reranker.is_some(),
    )?);

    let corpus = corpus::resolve(paths, &corpus_id, code_enabled)?;
    let configuration = corpus.evaluation_configuration(code_enabled);
    let dataset = corpus::load_dataset(
        &corpus,
        Split::Dev,
        configuration,
        parsed.value("--judgment-set"),
    )?;
    let sidecar = engine::sidecar_path(&data_dir);
    if !sidecar.is_file() {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: no index metadata; run `seeky-bench index` first",
        ));
    }
    let adapter = EngineAdapter::open(&data_dir, &config)?;
    let index = engine::verify_index(
        adapter.engine(),
        &sidecar,
        &corpus,
        &dataset.corpus_hash,
        code_enabled,
    )?;
    let settings = EvaluationSettings {
        split: Split::Dev,
        configuration: dataset.configuration,
        limit,
        metrics: crate::metric_ids(),
        seed: crate::seed_of(&parsed),
    };
    let system = adapter
        .measured_system(&config, Some(&settings), index.readers)?
        .info;
    let roots = adapter.corpus_roots(&corpus)?;
    let query_filters = corpus::query_filters(&corpus, Split::Dev)?;

    let mut written = Vec::new();
    for (number, query) in (1..).zip(dataset.queries()) {
        let filters = crate::eval::filter_of(query, &query_filters, &roots.ids)?;
        let (outcome, measured) = adapter.score_inputs(
            &SearchRequest {
                query: query.text.clone(),
                limit: Some(limit),
                utc_offset_minutes: None,
                typing: false,
            },
            &SearchOptions {
                mode: SearchMode::Evaluation,
                filters,
                telemetry: false,
            },
        )?;
        if config.semantic && !outcome.response.semantic_used {
            return Err(Failure::engine(format!(
                "{}: a search had no list by meaning",
                engine::INDEX_UNANSWERED
            )));
        }
        for one in measured {
            let documents = one
                .paths
                .iter()
                .map(|path| engine::path_document(&dataset, path, &roots.prefixes))
                .collect::<Result<Vec<_>>>()?;
            let line = InputLine {
                query: query.id.clone(),
                limits: one.limits,
                documents,
                order: one.order,
                reranker: one.reranked,
                input: one.input,
            };
            let json = serde_json::to_vec(&line)
                .map_err(|error| Failure::report(format!("cannot write an input: {error}")))?;
            written.push(json);
        }
        if number % 100 == 0 {
            println!("score-inputs: {number} questions");
        }
    }
    adapter.shutdown()?;

    let meta = InputsMeta {
        schema_version: SCHEMA,
        program: "seeky-bench score-inputs".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit: crate::commit_info(&paths.root)?,
        command: crate::command_display(
            paths,
            &[(&data_dir, "<data-dir>"), (&output, "<output>")],
            args,
        ),
        corpus: corpus.id.clone(),
        code_enabled,
        limit,
        dataset: DatasetInfo::of(&dataset, &corpus.visibility),
        system,
        reranker,
    };
    let artifacts = ArtifactDir::new(&output)?;
    let failed = |error: std::io::Error| {
        Failure::report(format!("cannot write the inputs: {}", error.kind()))
    };
    let mut file =
        std::io::BufWriter::new(std::fs::File::create(artifacts.path(LINES)).map_err(failed)?);
    for line in &written {
        file.write_all(line).map_err(failed)?;
        file.write_all(b"\n").map_err(failed)?;
    }
    file.flush().map_err(failed)?;
    drop(file);
    artifacts.write_json(META, &meta)?;
    artifacts.commit()?;
    println!(
        "score-inputs {}: {} questions, with and without the limits of the full text",
        corpus_id,
        dataset.queries().len()
    );
    Ok(())
}

/// The median of `values` and an interval of 95% from the order of the values
/// (ranks `n/2 ∓ 1.96·√n/2`), which assumes no distribution.
fn median_with_interval(values: &mut [f64]) -> Option<(f64, f64, f64)> {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n == 0 {
        return None;
    }
    let median = f64::midpoint(values[(n - 1) / 2], values[n / 2]);
    let half = 1.96 * (n as f64).sqrt() / 2.0;
    let rank = |rank: f64| values[(rank.max(1.0) as usize).min(n) - 1];
    Some((
        median,
        rank((n as f64 / 2.0 - half).floor()),
        rank((n as f64 / 2.0 + half).ceil() + 1.0),
    ))
}

/// Highest minus lowest cosine of each list by meaning that is full.
fn full_differences(lines: &[&InputLine]) -> Vec<f64> {
    lines
        .iter()
        .filter(|line| line.input.full_list)
        .filter_map(|line| line.input.range.map(|(lowest, highest)| highest - lowest))
        .collect()
}

#[derive(Debug, Serialize)]
struct UsualRange {
    program: String,
    commit: CommitInfo,
    dataset: DatasetInfo,
    system: SystemInfo,
    /// Questions of the set, and those whose list by meaning was full.
    questions: usize,
    full_lists: usize,
    median: f64,
    interval_95: (f64, f64),
}

pub(crate) fn usual_range(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let parsed = parse_flags(args, &["--inputs", "--output"])?;
    let (meta, lines) = read(Path::new(parsed.required("--inputs")?))?;
    let output = PathBuf::from(parsed.required("--output")?);
    let asked: Vec<&InputLine> = lines.iter().filter(|line| line.limits).collect();
    let mut differences = full_differences(&asked);
    let (median, low, high) = median_with_interval(&mut differences)
        .ok_or_else(|| Failure::report("NO_FULL_LIST: no question has a full list by meaning"))?;
    let record = UsualRange {
        program: "seeky-bench usual-range".to_string(),
        commit: crate::commit_info(&paths.root)?,
        questions: asked.len(),
        full_lists: differences.len(),
        dataset: meta.dataset,
        system: meta.system,
        median,
        interval_95: (low, high),
    };
    let artifacts = ArtifactDir::new(&output)?;
    artifacts.write_json("usual-range.json", &record)?;
    artifacts.commit()?;
    println!(
        "usual-range: median {median:.6} (95% {low:.6} to {high:.6}), {} full lists of {} questions",
        record.full_lists, record.questions
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_has_an_interval_from_the_order_of_the_values() {
        let mut values: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        assert_eq!(median_with_interval(&mut values), Some((50.5, 40.0, 61.0)));
        assert_eq!(
            median_with_interval(&mut [3.0, 1.0, 2.0]),
            Some((2.0, 1.0, 3.0))
        );
        assert_eq!(median_with_interval(&mut []), None);
    }

    /// Step S4.8: a list that is not full says nothing about the usual range.
    #[test]
    fn only_full_lists_count() {
        let line = |full_list, range| InputLine {
            query: "q1".to_string(),
            limits: true,
            documents: Vec::new(),
            order: Vec::new(),
            reranker: Vec::new(),
            input: ScoreInput {
                full_list,
                range,
                ..ScoreInput::default()
            },
        };
        let lines = [
            line(true, Some((0.2, 0.7))),
            line(false, Some((0.1, 0.9))),
            line(true, None),
        ];
        let found = full_differences(&lines.iter().collect::<Vec<_>>());
        assert_eq!(found, [0.7 - 0.2]);
    }
}
