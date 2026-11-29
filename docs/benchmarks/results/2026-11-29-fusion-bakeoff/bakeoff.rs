//! Fusion bake-off harness (WP-4.7, SPEC-0010 R40–R43).
//!
//! This is offline measurement tooling, not part of the workspace build. It
//! replays the committed first-stage TREC runs of `sdc-smoke` dev through the
//! real `seeky-search` ranking pipeline (fake backends implement the SPEC-0006
//! index traits from the run rows, and fake hydration gives every document its
//! ordinal-0 passage), then scores every fusion configuration with
//! `seeky-eval`. No metric is computed here: `evaluate` and `compare_many` own
//! every number.
//!
//! Inputs (committed, never re-ranked):
//! - `docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec`
//!   (lexical / FTS5, document-level, sdc-smoke dev);
//! - `docs/benchmarks/results/2026-11-29-filename-bakeoff/raw/sql.trec`
//!   (filename / `sql-filename`, mapped to document ids by its driver);
//! - `bench/corpora/sdc/sdc-smoke` and `bench/qrels/sdc/sdc-smoke-v1`.
//!
//! Build it as a scratch crate that path-depends on the workspace crates; see
//! `run.ps1` in this directory. It never touches the `test` split.

use seeky_core::{
    BackendDescriptor, CandidateDepths, ChunkContext, ClassWeights, FileId, FilenameIndex,
    FilterSupport, FusionConfig, FusionKind, FusionWeights, Hydration, IndexError, IndexKind,
    LexicalIndex, LexicalQuery, Modality, PassageId, QueryClass, RankingConfig, Scored, StoreError,
    UnitFilter,
};
use seeky_eval::{
    EvaluationConfiguration, EvaluationResult, MetricKind, MetricSelection, MetricSpec, Run,
    RunRow, RunTarget, Split, StatsOptions, compare_many, evaluate, load_sdc, read_trec_run,
    write_trec_run,
};
use seeky_search::{
    FirstStage, QueryEnvironment, SearchParameters, search_with_ranking_in,
};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

/// One named fusion configuration.
struct System {
    id: &'static str,
    label: &'static str,
    config: FusionConfig,
}

fn equal_weights() -> FusionWeights {
    FusionWeights::default()
}

fn weights(filename: f64, lexical: f64, dense: f64) -> FusionWeights {
    FusionWeights {
        filename,
        lexical,
        dense,
        visual: 1.0,
    }
}

fn class_weights() -> ClassWeights {
    ClassWeights {
        navigational: weights(3.0, 0.5, 1.0),
        identifier: weights(3.0, 0.5, 1.0),
        conceptual: weights(0.5, 3.0, 1.0),
        mixed: equal_weights(),
    }
}

fn systems() -> Vec<System> {
    vec![
        System {
            id: "rrf-k60",
            label: "RRF k=60, equal weights (ADR-0003 baseline)",
            config: FusionConfig {
                kind: FusionKind::Rrf,
                k: 60.0,
                ..FusionConfig::default()
            },
        },
        System {
            id: "rrf-k10",
            label: "RRF k=10, equal weights",
            config: FusionConfig {
                kind: FusionKind::Rrf,
                k: 10.0,
                ..FusionConfig::default()
            },
        },
        System {
            id: "rrf-k30",
            label: "RRF k=30, equal weights",
            config: FusionConfig {
                kind: FusionKind::Rrf,
                k: 30.0,
                ..FusionConfig::default()
            },
        },
        System {
            id: "rrf-k100",
            label: "RRF k=100, equal weights",
            config: FusionConfig {
                kind: FusionKind::Rrf,
                k: 100.0,
                ..FusionConfig::default()
            },
        },
        System {
            id: "wr-fname-low",
            label: "weighted RRF, filename 0.25 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::WeightedRrf,
                k: 60.0,
                weights: weights(0.25, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "wr-fname-010",
            label: "sensitivity: weighted RRF, filename 0.1 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::WeightedRrf,
                k: 60.0,
                weights: weights(0.1, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "wr-fname-050",
            label: "sensitivity: weighted RRF, filename 0.5 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::WeightedRrf,
                k: 60.0,
                weights: weights(0.5, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "wr-fname-high",
            label: "weighted RRF, filename 2.0 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::WeightedRrf,
                k: 60.0,
                weights: weights(2.0, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "convex-equal",
            label: "convex, per-ranking min-max, equal weights",
            config: FusionConfig {
                kind: FusionKind::Convex,
                k: 60.0,
                ..FusionConfig::default()
            },
        },
        System {
            id: "convex-fname-low",
            label: "convex, filename 0.25 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::Convex,
                k: 60.0,
                weights: weights(0.25, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "convex-fname-010",
            label: "sensitivity: convex, filename 0.1 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::Convex,
                k: 60.0,
                weights: weights(0.1, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "convex-fname-050",
            label: "sensitivity: convex, filename 0.5 / lexical 1.0",
            config: FusionConfig {
                kind: FusionKind::Convex,
                k: 60.0,
                weights: weights(0.5, 1.0, 1.0),
                ..FusionConfig::default()
            },
        },
        System {
            id: "qcw",
            label: "query-class weighted RRF (nav/ident filename 3.0, conceptual lexical 3.0)",
            config: FusionConfig {
                kind: FusionKind::QueryClassWeighted,
                k: 60.0,
                class_weights: class_weights(),
                ..FusionConfig::default()
            },
        },
    ]
}

fn class_name(class: QueryClass) -> &'static str {
    match class {
        QueryClass::Navigational => "navigational",
        QueryClass::Identifier => "identifier",
        QueryClass::Conceptual => "conceptual",
        QueryClass::Mixed => "mixed",
    }
}

/// The two first-stage rankings of one query, as the pipeline receives them.
struct QueryInput {
    id: String,
    text: String,
    lexical: Vec<(i64, f32)>,
    filename: Vec<(i64, f32)>,
}

/// In-memory stand-in for the store: one ordinal-0 passage per document.
struct FakeStore {
    chunks: Vec<ChunkContext>,
    lexical: Vec<(i64, f32)>,
    filename: Vec<(i64, f32)>,
    lexical_descriptor: BackendDescriptor,
    filename_descriptor: BackendDescriptor,
}

impl FakeStore {
    fn new(
        chunks: Vec<ChunkContext>,
        lexical: Vec<(i64, f32)>,
        filename: Vec<(i64, f32)>,
    ) -> Self {
        Self {
            chunks,
            lexical,
            filename,
            lexical_descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fts5 (bake-off run)",
                backend_version: 1,
                build_key: "sdc-smoke-dev".to_string(),
                supports_pushdown: false,
            },
            filename_descriptor: BackendDescriptor {
                kind: IndexKind::Filename,
                backend: "sql-filename (bake-off run)",
                backend_version: 1,
                build_key: "sdc-smoke-dev".to_string(),
                supports_pushdown: false,
            },
        }
    }
}

struct FakeLexical<'a>(&'a FakeStore);

impl LexicalIndex for FakeLexical<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.0.lexical_descriptor
    }

    fn search(
        &self,
        _query: &LexicalQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<PassageId>>, IndexError> {
        Ok(self
            .0
            .lexical
            .iter()
            .take(limit)
            .map(|(id, score)| Scored {
                unit: PassageId(*id),
                score: *score,
            })
            .collect())
    }
}

struct FakeFilename<'a>(&'a FakeStore);

impl FilenameIndex for FakeFilename<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.0.filename_descriptor
    }

    fn search(
        &self,
        _query: &seeky_core::FilenameQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<FileId>>, IndexError> {
        Ok(self
            .0
            .filename
            .iter()
            .take(limit)
            .map(|(id, score)| Scored {
                unit: FileId(*id),
                score: *score,
            })
            .collect())
    }
}

impl Hydration for FakeStore {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(ids
            .iter()
            .filter_map(|id| self.chunks.iter().find(|chunk| chunk.chunk_id == id.0))
            .cloned()
            .collect())
    }

    fn ordinal_zero_passages(
        &self,
        files: &[FileId],
    ) -> Result<Vec<Option<PassageId>>, StoreError> {
        Ok(files
            .iter()
            .map(|file| {
                self.chunks
                    .iter()
                    .find(|chunk| chunk.chunk_id == file.0)
                    .map(|chunk| PassageId(chunk.chunk_id))
            })
            .collect())
    }
}

fn chunk(index: i64, doc_id: &str) -> ChunkContext {
    ChunkContext {
        chunk_id: index,
        doc_id: doc_id.to_string(),
        title: doc_id.to_string(),
        path: format!("corpus/{doc_id}"),
        ext: "txt".to_string(),
        text: doc_id.to_string(),
        page: None,
        start: 0,
        end: 0,
        size: 0,
        modified_ns: 0,
        modality: Modality::Text,
        locator: None,
    }
}

/// Ranking configuration of a bake-off pass: every optional stage is off so
/// the row isolates fusion from the document layer, dedupe, reranking, and
/// diversity (WP-4.4's report does the same).
fn ranking_config(fusion: FusionConfig) -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 200;
    config.candidate.lexical = 200;
    config.candidate.dense = 0;
    config.candidate.visual = 0;
    config.document.enabled = false;
    config.dedupe.enabled = false;
    config.rerank.enabled = false;
    config.diversity.enabled = false;
    config.snippets.enabled = false;
    config.fusion = fusion;
    config
}

fn run_rows_for_query(
    input: &QueryInput,
    doc_index: &BTreeMap<String, i64>,
    config: &RankingConfig,
    environment: &QueryEnvironment<'_>,
) -> Result<(Vec<RunRow>, QueryClass), Box<dyn Error>> {
    let doc_ids: Vec<String> = doc_index.keys().cloned().collect();
    let chunks: Vec<ChunkContext> = doc_ids
        .iter()
        .map(|doc_id| chunk(doc_index[doc_id], doc_id))
        .collect();
    let store = FakeStore::new(chunks, input.lexical.clone(), input.filename.clone());
    let lexical = FakeLexical(&store);
    let filename = FakeFilename(&store);
    let first_stage = FirstStage {
        lexical: Some(&lexical),
        filename: Some(&filename),
        vector: None,
    };
    let params = SearchParameters {
        query: &input.text,
        query_vector: None,
        limit: doc_ids.len(),
        candidate_depths: CandidateDepths {
            filename: 0,
            lexical: 0,
            dense: 0,
        },
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage,
        hydration: &store,
        telemetry: false,
    };
    let outcome = search_with_ranking_in(&params, config, None, environment)?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut rows = Vec::new();
    for hit in &outcome.hits {
        if seen.insert(hit.doc_id.clone()) {
            rows.push(RunRow {
                query_id: input.id.clone(),
                target: RunTarget::Document(hit.doc_id.clone()),
                rank: u32::try_from(rows.len() + 1)?,
                score: hit.score,
            });
        }
    }
    Ok((rows, outcome.analysis.class))
}

fn run_for_system(
    system: &System,
    inputs: &[QueryInput],
    doc_index: &BTreeMap<String, i64>,
    environment: &QueryEnvironment<'_>,
) -> Result<(Run, BTreeMap<String, QueryClass>), Box<dyn Error>> {
    let config = ranking_config(system.config.clone());
    let mut rows = Vec::new();
    let mut classes = BTreeMap::new();
    for input in inputs {
        let (mut query_rows, class) =
            run_rows_for_query(input, doc_index, &config, environment)?;
        classes.insert(input.id.clone(), class);
        rows.append(&mut query_rows);
    }
    rows.sort_by(|left, right| {
        left.query_id
            .cmp(&right.query_id)
            .then_with(|| left.rank.cmp(&right.rank))
    });
    Ok((
        Run {
            run_id: system.id.to_string(),
            system_id: system.id.to_string(),
            rows,
        },
        classes,
    ))
}

fn corpus_extensions(root: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    fn walk(dir: &Path, out: &mut BTreeSet<String>) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
                out.insert(extension.to_ascii_lowercase());
            }
        }
        Ok(())
    }
    let mut extensions = BTreeSet::new();
    walk(root, &mut extensions)?;
    Ok(extensions.into_iter().collect())
}

fn metric_selection() -> Result<MetricSelection, Box<dyn Error>> {    Ok(MetricSelection {
        metrics: vec![
            MetricSpec::new(MetricKind::Ndcg, 10)?,
            MetricSpec::new(MetricKind::Mrr, 10)?,
            MetricSpec::new(MetricKind::Recall, 10)?,
            MetricSpec::new(MetricKind::Recall, 100)?,
            MetricSpec::new(MetricKind::Success, 1)?,
        ],
    })
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

fn per_class(
    result: &EvaluationResult,
    classes: &BTreeMap<String, QueryClass>,
    metric: &str,
) -> BTreeMap<&'static str, (usize, f64)> {
    let mut values: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    for (query_id, metrics) in &result.per_query {
        if let (Some(class), Some(value)) = (classes.get(query_id), metrics.get(metric)) {
            values.entry(class_name(*class)).or_default().push(*value);
        }
    }
    values
        .into_iter()
        .map(|(class, values)| (class, (values.len(), mean(&values))))
        .collect()
}

fn paired_table(
    baseline_name: &str,
    baseline: &EvaluationResult,
    candidates: &[(&str, &EvaluationResult)],
) -> Result<String, Box<dyn Error>> {
    let options = StatsOptions::default();
    let comparisons = compare_many(baseline, candidates, &options, baseline_name)?;
    let mut text = format!(
        "paired vs {baseline_name}; seed={} resamples={} alpha={}\n",
        options.seed, options.resamples, options.alpha
    );
    text.push_str(
        "| system | metric | delta | ci95 low | ci95 high | p | holm p | verdict |\n|---|---|---:|---:|---:|---:|---:|---|\n",
    );
    for comparison in &comparisons {
        for metric in [
            "ndcg_10",
            "mrr_10",
            "recall_10",
            "recall_100",
            "success_1",
        ] {
            if let Some(statistic) = comparison.metrics.get(metric) {
                text.push_str(&format!(
                    "| {} | {metric} | {:+.4} | {:+.4} | {:+.4} | {:.4} | {:.4} | {:?} |\n",
                    comparison.candidate_system_ids.join(","),
                    statistic.delta,
                    statistic.ci95_low,
                    statistic.ci95_high,
                    statistic.p_value,
                    statistic.holm_p.unwrap_or(f64::NAN),
                    statistic.significance,
                ));
            }
        }
    }
    Ok(text)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut repo_root = None;
    let mut output = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--repo-root" => repo_root = args.next(),
            "--output" => output = args.next(),
            other => return Err(format!("unexpected argument: {other}").into()),
        }
    }
    let repo_root = PathBuf::from(repo_root.ok_or("--repo-root is required")?);
    let output = PathBuf::from(output.ok_or("--output is required")?);
    let corpus = repo_root.join("bench/corpora/sdc/sdc-smoke");
    let judgments = repo_root.join("bench/qrels/sdc/sdc-smoke-v1");
    let lexical_path = repo_root
        .join("docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec");
    let filename_path = repo_root
        .join("docs/benchmarks/results/2026-11-29-filename-bakeoff/raw/sql.trec");

    let dataset = load_sdc(
        &corpus,
        &judgments,
        Split::Dev,
        EvaluationConfiguration::Default,
    )?;
    let lexical = read_trec_run(&lexical_path, &dataset)?;
    let filename = read_trec_run(&filename_path, &dataset)?;

    let mut lexical_by_query: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
    for row in &lexical.rows {
        lexical_by_query
            .entry(row.query_id.clone())
            .or_default()
            .push((row.target.id().to_string(), row.score));
    }
    let mut filename_by_query: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
    for row in &filename.rows {
        filename_by_query
            .entry(row.query_id.clone())
            .or_default()
            .push((row.target.id().to_string(), row.score));
    }

    // One unit per document, in a stable order. Both runs are document-level,
    // so the fusion unit space is the document set.
    let mut documents: BTreeSet<String> = BTreeSet::new();
    for rows in lexical_by_query.values().chain(filename_by_query.values()) {
        for (doc_id, _) in rows {
            documents.insert(doc_id.clone());
        }
    }
    let doc_index: BTreeMap<String, i64> = documents
        .iter()
        .enumerate()
        .map(|(index, doc_id)| (doc_id.clone(), i64::try_from(index).unwrap_or(i64::MAX)))
        .collect();

    // The analyzer's extension registry is a documented external input
    // (SPEC-0010-R18). The corpus supplies it, never a hardcoded list (P8).
    // The engine path supplies it from WP-4.3 on; the harness supplies it here
    // so the navigational class can be measured (see the report).
    let extensions = corpus_extensions(&corpus.join("files/documents"))?;
    let environment = QueryEnvironment {
        now_ns: None,
        extensions: &extensions,
        roots: &[],
    };

    let mut inputs = Vec::new();
    for query in dataset.queries() {
        let lexical_rows = lexical_by_query
            .get(&query.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let filename_rows = filename_by_query
            .get(&query.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut lexical_seen = BTreeSet::new();
        let lexical_ranking: Vec<(i64, f32)> = lexical_rows
            .iter()
            .filter(|(doc_id, _)| lexical_seen.insert(doc_id.clone()))
            .map(|(doc_id, score)| (doc_index[doc_id], *score as f32))
            .collect();
        let mut filename_seen = BTreeSet::new();
        let filename_ranking: Vec<(i64, f32)> = filename_rows
            .iter()
            .filter(|(doc_id, _)| filename_seen.insert(doc_id.clone()))
            .map(|(doc_id, score)| (doc_index[doc_id], *score as f32))
            .collect();
        inputs.push(QueryInput {
            id: query.id.clone(),
            text: query.text.clone(),
            lexical: lexical_ranking,
            filename: filename_ranking,
        });
    }

    let selection = metric_selection()?;
    let mut results: Vec<(&'static str, EvaluationResult, BTreeMap<String, QueryClass>)> =
        Vec::new();
    fs::create_dir_all(output.join("raw"))?;
    for system in systems() {
        let (run, classes) = run_for_system(&system, &inputs, &doc_index, &environment)?;
        write_trec_run(&run, &output.join("raw").join(format!("{}.trec", system.id)))?;
        let result = evaluate(&dataset, &run, &selection)?;
        results.push((system.id, result, classes));
    }
    // Reference rows: each first-stage ranking scored on its own, so the
    // report can say whether fusion recovers or beats the lexical channel.
    let mut references: Vec<(&'static str, EvaluationResult)> = Vec::new();
    for (id, run) in [("lexical-only", &lexical), ("filename-only", &filename)] {
        references.push((id, evaluate(&dataset, run, &selection)?));
    }

    let labels: BTreeMap<&str, &str> = systems()
        .into_iter()
        .map(|system| (system.id, system.label))
        .collect();

    let mut setup = String::new();
    setup.push_str(&format!("corpus={}\n", dataset.id));
    setup.push_str(&format!("corpus_hash={}\n", dataset.corpus_hash));
    setup.push_str(&format!("judgment_set={}\n", dataset.judgment_set_id));
    setup.push_str(&format!("judgment_hash={}\n", dataset.judgment_set_hash));
    setup.push_str(&format!("split=dev\n"));
    setup.push_str(&format!("queries={}\n", dataset.queries().len()));
    setup.push_str(&format!("documents={}\n", documents.len()));
    setup.push_str(&format!(
        "lexical_run={} rows={}\n",
        lexical_path
            .strip_prefix(&repo_root)
            .unwrap_or(&lexical_path)
            .display(),
        lexical.rows.len()
    ));
    setup.push_str(&format!(
        "filename_run={} rows={}\n",
        filename_path
            .strip_prefix(&repo_root)
            .unwrap_or(&filename_path)
            .display(),
        filename.rows.len()
    ));
    fs::write(output.join("raw").join("setup.txt"), &setup)?;

    let mut table = String::new();
    table.push_str(
        "| system | nDCG@10 | MRR@10 | Recall@10 | Recall@100 | Success@1 |\n|---|---:|---:|---:|---:|---:|\n",
    );
    for (id, result, _) in &results {
        let metric = |name: &str| result.macro_metrics.get(name).copied().unwrap_or(0.0);
        table.push_str(&format!(
            "| {id} | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} |\n",
            metric("ndcg_10"),
            metric("mrr_10"),
            metric("recall_10"),
            metric("recall_100"),
            metric("success_1"),
        ));
    }
    for (id, result) in &references {
        let metric = |name: &str| result.macro_metrics.get(name).copied().unwrap_or(0.0);
        table.push_str(&format!(
            "| {id} (reference) | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} |\n",
            metric("ndcg_10"),
            metric("mrr_10"),
            metric("recall_10"),
            metric("recall_100"),
            metric("success_1"),
        ));
    }
    table.push_str("\nlabels:\n");
    for (id, label) in &labels {
        table.push_str(&format!("{id}: {label}\n"));
    }
    fs::write(output.join("raw").join("metrics.txt"), &table)?;

    let (baseline_id, baseline, _) = results
        .first()
        .ok_or("no systems were evaluated")?;
    let candidates: Vec<(&str, &EvaluationResult)> = results
        .iter()
        .skip(1)
        .map(|(id, result, _)| (*id, result))
        .collect();
    let paired = paired_table(baseline_id, baseline, &candidates)?;
    fs::write(output.join("raw").join("paired.txt"), &paired)?;

    let lexical_reference = references
        .iter()
        .find(|(id, _)| *id == "lexical-only")
        .map(|(_, result)| result)
        .ok_or("the lexical-only reference is missing")?;
    let fusion_candidates: Vec<(&str, &EvaluationResult)> = results
        .iter()
        .map(|(id, result, _)| (*id, result))
        .collect();
    let lexical_table = paired_table("lexical-only", lexical_reference, &fusion_candidates)?;
    fs::write(
        output.join("raw").join("paired-vs-lexical.txt"),
        &lexical_table,
    )?;

    let result_of = |id: &str| {
        results
            .iter()
            .find(|(name, _, _)| *name == id)
            .map(|(_, result, _)| result)
    };
    let leader = result_of("convex-fname-low").ok_or("the leader is missing")?;
    let runner_up = result_of("wr-fname-low").ok_or("the runner-up is missing")?;
    let head_to_head = paired_table(
        "convex-fname-low",
        leader,
        &[("wr-fname-low", runner_up)],
    )?;
    fs::write(
        output.join("raw").join("paired-leader-vs-weighted.txt"),
        &head_to_head,
    )?;

    let mut classes_text = String::new();
    classes_text.push_str(
        "| system | query class | n | nDCG@10 | MRR@10 | Recall@10 |\n|---|---|---:|---:|---:|---:|\n",
    );
    for (id, result, classes) in &results {
        let ndcg = per_class(result, classes, "ndcg_10");
        let mrr = per_class(result, classes, "mrr_10");
        let recall = per_class(result, classes, "recall_10");
        for (class, (count, ndcg_value)) in ndcg {
            classes_text.push_str(&format!(
                "| {id} | {class} | {count} | {ndcg_value:.4} | {:.4} | {:.4} |\n",
                mrr.get(class).map_or(0.0, |(_, value)| *value),
                recall.get(class).map_or(0.0, |(_, value)| *value),
            ));
        }
    }
    let baseline_classes = &results
        .first()
        .ok_or("no systems were evaluated")?
        .2;
    for (id, result) in &references {
        let ndcg = per_class(result, baseline_classes, "ndcg_10");
        let mrr = per_class(result, baseline_classes, "mrr_10");
        let recall = per_class(result, baseline_classes, "recall_10");
        for (class, (count, ndcg_value)) in ndcg {
            classes_text.push_str(&format!(
                "| {id} (reference) | {class} | {count} | {ndcg_value:.4} | {:.4} | {:.4} |\n",
                mrr.get(class).map_or(0.0, |(_, value)| *value),
                recall.get(class).map_or(0.0, |(_, value)| *value),
            ));
        }
    }
    fs::write(output.join("raw").join("classes.txt"), &classes_text)?;

    let slice_table = |key: &str| -> String {
        let names: BTreeSet<String> = results
            .first()
            .map(|(_, result, _)| result)
            .map(|result| match key {
                "category" => result.category_metrics.keys().cloned().collect(),
                _ => result.language_metrics.keys().cloned().collect(),
            })
            .unwrap_or_default();
        let lookup = |result: &EvaluationResult, name: &str| match key {
            "category" => result
                .category_metrics
                .get(name)
                .and_then(|values| values.get("ndcg_10"))
                .copied()
                .unwrap_or(f64::NAN),
            _ => result
                .language_metrics
                .get(name)
                .and_then(|values| values.get("ndcg_10"))
                .copied()
                .unwrap_or(f64::NAN),
        };
        let mut text = String::new();
        text.push_str("| system |");
        for name in &names {
            text.push_str(&format!(" {name} |"));
        }
        text.push('\n');
        text.push_str("|---|");
        for _ in &names {
            text.push_str("---:|");
        }
        text.push('\n');
        for (id, result, _) in &results {
            text.push_str(&format!("| {id} |"));
            for name in &names {
                text.push_str(&format!(" {:.4} |", lookup(result, name)));
            }
            text.push('\n');
        }
        for (id, result) in &references {
            text.push_str(&format!("| {id} (reference) |"));
            for name in &names {
                text.push_str(&format!(" {:.4} |", lookup(result, name)));
            }
            text.push('\n');
        }
        text
    };
    let categories_text = slice_table("category");
    let languages_text = slice_table("language");
    fs::write(
        output.join("raw").join("categories.txt"),
        &categories_text,
    )?;
    fs::write(output.join("raw").join("languages.txt"), &languages_text)?;

    println!("{setup}");
    println!("{table}");
    println!("{paired}");
    println!("{lexical_table}");
    println!("{head_to_head}");
    println!("{classes_text}");
    println!("{categories_text}");
    println!("{languages_text}");
    Ok(())
}
