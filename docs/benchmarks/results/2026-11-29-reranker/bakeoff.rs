//! Reranker bake-off harness (WP-4.8, SPEC-0010 R44-R49; ADR-0027).
//!
//! Offline measurement tooling, not part of the workspace build. No ONNX
//! cross-encoder is provisioned in this tree (WP-2.3 is not triggered), so the
//! harness measures the two things that are measurable without a model:
//!
//! 1. **Fail-open identity.** The committed `sdc-smoke` dev first-stage runs are
//!    replayed through the real `seeky-search` pipeline twice - once with
//!    reranking enabled and no model wired (`RerankWiring::none`, the deployed
//!    path) and once with reranking disabled by config - and both runs are
//!    scored with `seeky-eval`. The paired difference must be exactly zero,
//!    which is the S48 guarantee that an absent model never changes the order.
//! 2. **Seam cost at depth 50.** With a zero-cost in-process scorer (not a
//!    model) the harness measures the integration overhead of pair selection,
//!    the score-cache key, micro-batching, and the re-aggregation bookkeeping:
//!    the share of S6 the mechanism consumes before any inference. The
//!    fail-open call is timed too.
//!
//! No quality claim is made about a reranker: there is none in this tree. Q6
//! stays pending; see the report.
//!
//! It never touches the `test` split: `load_sdc(..., Split::Dev, ...)` is the
//! only dataset call.

use seeky_core::{
    ActiveModelDescriptor, BackendDescriptor, CancelToken, CandidateDepths, ChunkContext,
    CrossEncoderReranker, DocumentSignals, FileId, FilenameIndex, FilterSupport, Hydration,
    IndexError, IndexKind, InferError, LexicalIndex, Modality, ModelRole, PassageId, Precision, ProviderKind,
    QueryClass, RankingConfig, RerankConfig, RerankOptions, RerankOutcome, Scored,
    SkipReason, StoreError, UnitFilter,
};
use seeky_eval::{
    EvaluationConfiguration, EvaluationResult, MetricKind, MetricSelection, MetricSpec, Run,
    RunRow, RunTarget, Split, StatsOptions, compare_many, evaluate, load_sdc, read_trec_run,
    write_trec_run,
};
use seeky_search::{
    FirstStage, QueryEnvironment, RerankCache, RerankRequest, RerankTime, RerankWiring,
    SearchParameters, search_with_ranking_reranked_in,
};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Depth of the timed pair selection (ADR-0027 decision 3: depth 50).
const DEPTH: usize = 50;

// ---------------------------------------------------------------------------
// Quality: fail-open identity on committed first-stage runs
// ---------------------------------------------------------------------------

struct QueryInput {
    id: String,
    text: String,
    lexical: Vec<(i64, f32)>,
    filename: Vec<(i64, f32)>,
}

struct FakeStore {
    chunks: Vec<ChunkContext>,
    lexical: Vec<(i64, f32)>,
    filename: Vec<(i64, f32)>,
    lexical_descriptor: BackendDescriptor,
    filename_descriptor: BackendDescriptor,
}

impl FakeStore {
    fn new(chunks: Vec<ChunkContext>, lexical: Vec<(i64, f32)>, filename: Vec<(i64, f32)>) -> Self {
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
        _query: &seeky_core::LexicalQuery,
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

/// One row of the quality comparison.
struct System {
    id: &'static str,
    rerank_enabled: bool,
    wiring: bool,
}

fn systems() -> [System; 2] {
    [
        System {
            id: "rerank-absent",
            rerank_enabled: true,
            wiring: true,
        },
        System {
            id: "rerank-disabled",
            rerank_enabled: false,
            wiring: false,
        },
    ]
}

fn ranking_config(rerank_enabled: bool) -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 200;
    config.candidate.lexical = 200;
    config.candidate.dense = 0;
    config.candidate.visual = 0;
    config.document.enabled = false;
    config.dedupe.enabled = false;
    config.rerank.enabled = rerank_enabled;
    config.diversity.enabled = false;
    config.snippets.enabled = false;
    config
}

fn run_rows_for_query(
    input: &QueryInput,
    doc_index: &BTreeMap<String, i64>,
    config: &RankingConfig,
    environment: &QueryEnvironment<'_>,
    wiring: &RerankWiring<'_>,
) -> Result<(Vec<RunRow>, QueryClass, RerankOutcome), Box<dyn Error>> {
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
    let outcome = search_with_ranking_reranked_in(&params, config, None, environment, wiring)?;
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
    Ok((rows, outcome.analysis.class, outcome.rerank))
}

fn run_for_system(
    system: &System,
    inputs: &[QueryInput],
    doc_index: &BTreeMap<String, i64>,
    environment: &QueryEnvironment<'_>,
) -> Result<(Run, BTreeMap<String, QueryClass>, BTreeMap<String, u32>), Box<dyn Error>> {
    let config = ranking_config(system.rerank_enabled);
    let cache = RerankCache::new(config.rerank.cache_capacity);
    let wiring = if system.wiring {
        RerankWiring {
            reranker: None,
            cache: Some(&cache),
            per_pair_ms: None,
            clock: None,
        }
    } else {
        RerankWiring::none()
    };
    let mut rows = Vec::new();
    let mut classes = BTreeMap::new();
    let mut outcomes: BTreeMap<String, u32> = BTreeMap::new();
    for input in inputs {
        let (mut query_rows, class, rerank) =
            run_rows_for_query(input, doc_index, &config, environment, &wiring)?;
        classes.insert(input.id.clone(), class);
        *outcomes.entry(outcome_label(rerank)).or_default() += 1;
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
        outcomes,
    ))
}

fn outcome_label(outcome: RerankOutcome) -> String {
    match outcome {
        RerankOutcome::Disabled => "disabled".to_string(),
        RerankOutcome::Skipped { reason } => format!("skipped:{}", skip_label(reason)),
        RerankOutcome::Applied {
            pairs,
            reduced_by_budget,
            degraded,
        } => format!(
            "applied:pairs={pairs}:reduced={reduced_by_budget}:degraded={}",
            degraded.map_or_else(|| "none".to_string(), |reason| format!("{reason:?}"))
        ),
    }
}

fn skip_label(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::QueryClass => "query_class",
        SkipReason::ConfidentFilename => "confident_filename",
        SkipReason::NoPairs => "no_pairs",
        SkipReason::NoModel => "no_model",
        SkipReason::Budget => "budget",
    }
}

// ---------------------------------------------------------------------------
// Latency: seam cost at depth 50
// ---------------------------------------------------------------------------

/// In-process zero-cost scorer. It is not a model: its scores are a fixed
/// function of the passage length, and only the seam around it is measured.
struct SeamScorer {
    descriptor: ActiveModelDescriptor,
    calls: AtomicUsize,
}

impl SeamScorer {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Rerank,
                id: "seam/probe/v0".into(),
                revision: "r0".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "probe".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: None,
                preprocessing: "seam-probe".into(),
                sha256: "0".repeat(64),
            },
            calls: AtomicUsize::new(0),
        }
    }
}

impl CrossEncoderReranker for SeamScorer {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| 1.0 / (text.len() as f32 + 1.0))
            .collect())
    }
}

/// Fixed-step clock so the timing run is deterministic in its decisions.
struct StepClock {
    now: std::sync::Mutex<u64>,
}

impl StepClock {
    fn new() -> Self {
        Self {
            now: std::sync::Mutex::new(0),
        }
    }
}

impl RerankTime for StepClock {
    fn now_ms(&self) -> u64 {
        let mut now = self
            .now
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let value = *now;
        *now = now.saturating_add(1);
        value
    }
}

/// `depth` pairs from documents of 2 passages each, with passage text of
/// roughly the deployed token budget.
fn seam_fixture(
    depth: usize,
) -> Result<(Vec<seeky_search::DocumentGroup>, BTreeMap<i64, String>), Box<dyn Error>> {
    let mut documents = Vec::new();
    let mut texts = BTreeMap::new();
    let per_document = 2;
    let documents_needed = depth / per_document;
    let filler: String = (0..180)
        .map(|index| format!("term{index} "))
        .collect::<Vec<_>>()
        .join("");
    for index in 0..documents_needed {
        let mut candidates = Vec::new();
        for slot in 0..per_document {
            let passage = i64::try_from(index * per_document + slot + 1)?;
            let text = format!("passage {passage} {filler}");
            let score = 1.0 / (index + slot + 1) as f64;
            candidates.push(seeky_search::Candidate {
                passage: PassageId(passage),
                doc_id: format!("doc-{index:02}"),
                score,
                ranks: Vec::new(),
                content_hash: None,
            });
            texts.insert(passage, text);
        }
        documents.push(seeky_search::DocumentGroup {
            doc_id: format!("doc-{index:02}"),
            candidates,
            score: 1.0 / (index as f64 + 1.0),
            signals: DocumentSignals::default(),
            dropped: 0,
        });
    }
    Ok((documents, texts))
}

fn percentile(sorted: &[u64], fraction: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    // Nearest-rank: index = ceil(fraction * n) - 1, clamped.
    let rank = (fraction * sorted.len() as f64).ceil() as usize;
    let index = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[index]
}

fn time_path(
    request: &RerankRequest<'_>,
    reranker: Option<&dyn CrossEncoderReranker>,
    cache: &RerankCache,
    clock: &StepClock,
    repeats: usize,
) -> Vec<u64> {
    let mut samples = Vec::with_capacity(repeats);
    for _ in 0..repeats {
        cache.clear();
        let started = Instant::now();
        let report = seeky_search::run_rerank(request, reranker, None, cache, clock)
            .expect("the seam probe is never cancelled");
        assert!(!report.applied || reranker.is_some());
        samples.push(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
    }
    samples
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
    fs::create_dir_all(output.join("raw"))?;
    let mut results: Vec<(&'static str, EvaluationResult)> = Vec::new();
    let mut outcome_lines = String::new();
    for system in systems() {
        let (run, _classes, outcomes) = run_for_system(&system, &inputs, &doc_index, &environment)?;
        write_trec_run(&run, &output.join("raw").join(format!("{}.trec", system.id)))?;
        for (label, count) in outcomes {
            outcome_lines.push_str(&format!("{}.{label}={count}\n", system.id));
        }
        results.push((system.id, evaluate(&dataset, &run, &selection)?));
    }

    // Paired difference of the two runs (must be exactly zero).
    let options = StatsOptions::default();
    let comparisons = compare_many(
        &results[0].1,
        &[("rerank-disabled", &results[1].1)],
        &options,
        "rerank-absent",
    )?;
    let mut paired = String::from(
        "fail-open identity: rerank-absent (no model wired) vs rerank-disabled\n",
    );
    for comparison in &comparisons {
        for metric in ["ndcg_10", "mrr_10", "recall_10", "recall_100", "success_1"] {
            if let Some(statistic) = comparison.metrics.get(metric) {
                paired.push_str(&format!(
                    "| {} | {metric} | {:+.6} | {:+.6} | {:+.6} | {:?} |\n",
                    comparison.candidate_system_ids.join(","),
                    statistic.delta,
                    statistic.ci95_low,
                    statistic.ci95_high,
                    statistic.significance,
                ));
            }
        }
    }

    // ------------------------------------------------------------------
    // Latency: seam cost at depth 50, fail-open vs a zero-cost scorer.
    // ------------------------------------------------------------------
    let (documents, texts) = seam_fixture(DEPTH).expect("fixture");
    let text_refs: BTreeMap<i64, &str> = texts
        .iter()
        .map(|(id, text)| (*id, text.as_str()))
        .collect();
    let config = RerankConfig {
        documents: DEPTH / 2,
        passages_per_document: 2,
        max_pairs: DEPTH,
        latency_budget_ms: Some(1_500),
        ..RerankConfig::default()
    };
    let request = RerankRequest {
        config: &config,
        query: "the timed seam probe query",
        class: QueryClass::Conceptual,
        documents: &documents,
        texts: &text_refs,
        per_pair_ms: None,
        skip: None,
    };
    let cache = RerankCache::new(config.cache_capacity);
    let clock = StepClock::new();
    let scorer = SeamScorer::new();
    let repeats = 200;

    let mut samples_fail_open = time_path(&request, None, &cache, &clock, repeats);
    let mut samples_scorer = time_path(
        &request,
        Some(&scorer as &dyn CrossEncoderReranker),
        &cache,
        &clock,
        repeats,
    );
    // A cold cache per sample: the seam includes the key and the model handoff.
    samples_fail_open.sort_unstable();
    samples_scorer.sort_unstable();

    let mut latency = String::new();
    latency.push_str(&format!(
        "depth={DEPTH} pairs={} documents={} micro_batch={} repeats={repeats} unit=us\n",
        documents.len() * 2,
        documents.len(),
        config.micro_batch
    ));
    latency.push_str(&format!(
        "seam-fail-open p50={} p95={}\n",
        percentile(&samples_fail_open, 0.50),
        percentile(&samples_fail_open, 0.95)
    ));
    latency.push_str(&format!(
        "seam-zero-cost-scorer p50={} p95={} calls={}\n",
        percentile(&samples_scorer, 0.50),
        percentile(&samples_scorer, 0.95),
        scorer.calls.load(Ordering::SeqCst)
    ));
    fs::write(
        output.join("raw").join("latency-samples.txt"),
        samples_scorer
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    )?;

    let mut setup = String::new();
    setup.push_str(&format!("corpus={}\n", dataset.id));
    setup.push_str(&format!("corpus_hash={}\n", dataset.corpus_hash));
    setup.push_str(&format!("judgment_set={}\n", dataset.judgment_set_id));
    setup.push_str(&format!("judgment_hash={}\n", dataset.judgment_set_hash));
    setup.push_str("split=dev\n");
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
    setup.push_str("reranker=none (no ONNX cross-encoder is provisioned in this tree)\n");
    setup.push_str(&outcome_lines);
    fs::write(output.join("raw").join("setup.txt"), &setup)?;

    let mut table = String::new();
    table.push_str(
        "| system | nDCG@10 | MRR@10 | Recall@10 | Recall@100 | Success@1 |\n|---|---:|---:|---:|---:|---:|\n",
    );
    for (id, result) in &results {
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
    fs::write(output.join("raw").join("metrics.txt"), &table)?;
    fs::write(output.join("raw").join("paired.txt"), &paired)?;
    fs::write(output.join("raw").join("latency.txt"), &latency)?;

    print!("{table}\n{paired}\n{latency}");
    Ok(())
}

fn metric_selection() -> Result<MetricSelection, Box<dyn Error>> {
    Ok(MetricSelection {
        metrics: vec![
            MetricSpec::new(MetricKind::Ndcg, 10)?,
            MetricSpec::new(MetricKind::Mrr, 10)?,
            MetricSpec::new(MetricKind::Recall, 10)?,
            MetricSpec::new(MetricKind::Recall, 100)?,
            MetricSpec::new(MetricKind::Success, 1)?,
        ],
    })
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
