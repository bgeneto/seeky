//! WP-4.6 length-bias tests and the one-knob-at-a-time ablation report.
//!
//! The corpus is synthetic and **length-stratified**: two short documents are
//! relevant and four long documents are distractors whose raw dense affinity is
//! high, which is exactly the bias the corrections exist for. The backends are
//! fake but deterministic (the lexical ranking counts query terms, the filename
//! ranking counts them in the title, the dense ranking is a fixed per-passage
//! affinity scaled by the query's term axes), so every number below is
//! reproducible without a store, a model, or PDFium.
//!
//! The pass runs on the dense channel alone: that is the channel whose ranking
//! R35 calibrates, so the fixture isolates the correction instead of hiding it
//! behind the flat rank spread of a three-way RRF fusion. The other retrievers
//! stay in the pipeline and are exercised by the unit tests of their modules.
//!
//! The ablation measures the **document ordering** (`RankingOutcome::documents`)
//! and the per-bucket length profile of that ordering
//! (`RankingOutcome::length`). It uses a fixed dev fixture: the `test` split is
//! never touched.
//!
//! Run the report with:
//! `cargo test -p seeky-search --test length_bias length_bias_ablation_report -- --nocapture`

#![allow(clippy::expect_used, clippy::print_stdout, clippy::unwrap_used)]

use seeky_core::{
    ActiveModelDescriptor, BackendDescriptor, CancelToken, ChunkContext, CrossEncoderReranker,
    FileId, FilenameIndex, FilenameQuery, Hydration, IndexError, IndexKind, InferError,
    LengthBucket, LengthConfig, LexicalAnswer, LexicalIndex, LexicalQuery, Metric, Modality,
    ModelRole, NameAnswer, NameHit, PassageId, Precision, ProviderKind, QueryVector, RankingConfig,
    RerankOptions, Scored, StoreError, UnitFilter, UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::{
    FirstStage, IndexState, RankingOutcome, RerankCache, SearchParameters, length_bias,
    search_with_ranking_in, search_with_ranking_reranked_in,
};

/// Embedding dimension of the synthetic vectors.
const DIM: usize = 4;

/// One synthetic passage.
struct Passage {
    chunk: i64,
    doc: &'static str,
    title: &'static str,
    text: &'static str,
    /// Fixed dense affinity of the passage; scaled by the query-term overlap.
    affinity: f32,
}

struct Corpus {
    passages: Vec<Passage>,
    descriptor: BackendDescriptor,
    space: VectorSpace,
}

impl Corpus {
    fn new() -> Self {
        // Long distractors carry the query terms too, so they win the dense
        // ranking on raw affinity and lose it only when the length factor is
        // applied (R35).
        let long = |words: usize| -> &'static str {
            Box::leak(format!("alpha beta gamma {}", "word ".repeat(words)).into_boxed_str())
        };
        let passages = vec![
            passage(1, "d1", "alpha beta brief", "alpha beta", 1.0),
            passage(2, "d1", "alpha beta brief", "alpha beta gamma", 1.2),
            passage(3, "d2", "alpha gamma brief", "alpha gamma", 1.1),
            passage(4, "d2", "alpha gamma brief", "beta gamma", 1.0),
            passage(5, "d3", "alpha beta notes", long(60), 8.0),
            passage(6, "d3", "alpha beta notes", long(60), 7.5),
            passage(7, "d4", "alpha notes", long(120), 8.5),
            passage(8, "d4", "alpha notes", long(120), 8.0),
            passage(9, "d5", "beta notes", long(80), 7.0),
            passage(10, "d5", "beta notes", long(80), 6.5),
            passage(11, "d6", "gamma notes", long(100), 6.0),
            passage(12, "d6", "gamma notes", long(100), 5.5),
        ];
        Self {
            passages,
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake-text",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: false,
            },
            space: VectorSpace {
                space_key: "fake-space".into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: DIM as u32,
                encoding: "f32le".into(),
                metric: Metric::Dot,
            },
        }
    }

    fn contexts(&self) -> Vec<ChunkContext> {
        self.passages
            .iter()
            .map(|passage| ChunkContext {
                unit: UnitRef::Passage(PassageId(passage.chunk)),
                doc_id: passage.doc.into(),
                title: passage.title.into(),
                path: format!("C:/corpus/{}.txt", passage.doc),
                ext: "txt".into(),
                text: passage.text.into(),
                page: None,
                start: 0,
                end: passage.text.len() as i64,
                size: 100,
                modified_ns: 1_000,
                modality: Modality::Text,
                partial: false,
                partial_reason: None,
                locator: None,
                doc_context: None,
            })
            .collect()
    }

    fn ordinal_zero(&self) -> Vec<(FileId, PassageId)> {
        let mut ordinal: Vec<(String, PassageId)> = Vec::new();
        for passage in &self.passages {
            match ordinal.iter_mut().find(|(doc, _)| doc == passage.doc) {
                Some((_, slot)) => {
                    if passage.chunk < slot.0 {
                        *slot = PassageId(passage.chunk);
                    }
                }
                None => ordinal.push((passage.doc.to_string(), PassageId(passage.chunk))),
            }
        }
        ordinal
            .into_iter()
            .map(|(_, passage)| (FileId(passage.0), passage))
            .collect()
    }
}

fn passage(
    chunk: i64,
    doc: &'static str,
    title: &'static str,
    text: &'static str,
    affinity: f32,
) -> Passage {
    Passage {
        chunk,
        doc,
        title,
        text,
        affinity,
    }
}

fn terms(text: &str) -> Vec<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|term| term.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect()
}

/// The words the fake looks for: the word of each concept as typed, folded, and
/// the function words.
fn wanted_of(query: &LexicalQuery) -> Vec<String> {
    let words: Vec<&str> = query
        .concepts
        .iter()
        .filter_map(|concept| concept.forms.first())
        .chain(&query.function_words)
        .map(String::as_str)
        .collect();
    terms(&words.join(" "))
}

struct FakeLexical<'a> {
    corpus: &'a Corpus,
}

impl LexicalIndex for FakeLexical<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn search(
        &self,
        query: &LexicalQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<LexicalAnswer, IndexError> {
        let wanted = wanted_of(query);
        let mut hits: Vec<Scored<PassageId>> = self
            .corpus
            .passages
            .iter()
            .filter_map(|passage| {
                let haystack = passage.text.to_lowercase();
                let score = wanted
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                (score > 0).then_some(Scored {
                    unit: PassageId(passage.chunk),
                    score: score as f32,
                })
            })
            .collect();
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(LexicalAnswer {
            passages: hits,
            by_start: Vec::new(),
            evidence: None,
        })
    }
}

struct FakeFilename<'a> {
    corpus: &'a Corpus,
}

impl FilenameIndex for FakeFilename<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<NameAnswer, IndexError> {
        let wanted = terms(&query.text);
        let ordinal = self.corpus.ordinal_zero();
        let mut seen: Vec<FileId> = Vec::new();
        let mut hits: Vec<NameHit> = Vec::new();
        for passage in &self.corpus.passages {
            let file = FileId(passage.chunk);
            if seen.contains(&file) {
                continue;
            }
            seen.push(file);
            let haystack = passage.title.to_lowercase();
            let score = wanted
                .iter()
                .filter(|term| haystack.contains(term.as_str()))
                .count();
            let first = ordinal.iter().find(|(id, _)| *id == file);
            if let Some((_, passage)) = first
                && score > 0
            {
                hits.push(NameHit {
                    file,
                    unit: UnitRef::Passage(*passage),
                    score: score as f32,
                    every_word: false,
                });
            }
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.file.cmp(&right.file))
        });
        hits.truncate(limit);
        Ok(hits.into())
    }
}

struct FakeVector<'a> {
    corpus: &'a Corpus,
}

impl VectorIndex for FakeVector<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.corpus.space
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
        if query.space_key != self.corpus.space.space_key {
            return Err(IndexError::SpaceMismatch);
        }
        if query.values.len() != DIM {
            return Err(IndexError::DimensionMismatch {
                expected: DIM as u32,
                got: u32::try_from(query.values.len()).unwrap_or(u32::MAX),
            });
        }
        let mut hits: Vec<Scored<UnitRef>> = self
            .corpus
            .passages
            .iter()
            .filter_map(|passage| {
                let score = passage.affinity
                    * passage
                        .text
                        .split_whitespace()
                        .filter(|term| axis(term).is_some_and(|axis| query.values[axis] > 0.0))
                        .count() as f32;
                (score > 0.0).then_some(Scored {
                    unit: UnitRef::Passage(PassageId(passage.chunk)),
                    score,
                })
            })
            .collect();
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

/// Axis of one indexed term in the synthetic vector space.
fn axis(term: &str) -> Option<usize> {
    match term {
        "alpha" => Some(0),
        "beta" => Some(1),
        "gamma" => Some(2),
        "delta" => Some(3),
        _ => None,
    }
}

/// The query vector: one axis per recognized query term.
fn query_vector(query: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIM];
    for term in terms(query) {
        if let Some(axis) = axis(&term) {
            values[axis] = 1.0;
        }
    }
    values
}

struct FakeHydration<'a> {
    corpus: &'a Corpus,
}

impl Hydration for FakeHydration<'_> {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(self
            .corpus
            .contexts()
            .into_iter()
            .filter(|context| ids.iter().any(|id| id.0 == context.unit.id()))
            .collect())
    }

    fn hydrate_files(&self, _files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(Vec::new())
    }

    fn matching_files(
        &self,
        _filter: &seeky_core::ResolvedFilter,
    ) -> Result<seeky_core::FileSet, StoreError> {
        Ok(seeky_core::FileSet::default())
    }
}

/// A deterministic cross-encoder double that mildly rewards long passages: the
/// score is `0.5 + tokens / 600`. That is the length bias a cross-encoder shows
/// on a short-query corpus, and it is what R36's bucket calibration corrects.
struct LengthReranker {
    descriptor: ActiveModelDescriptor,
}

impl LengthReranker {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Rerank,
                id: "rerank/length-probe/v1".into(),
                revision: "r1".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fp32-cpu".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: None,
                preprocessing: "tok/192/right/1/in_graph/true".into(),
                sha256: "a".repeat(64),
            },
        }
    }
}

impl CrossEncoderReranker for LengthReranker {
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
        Ok(passages
            .iter()
            .map(|text| 0.5 + length_bias::tokens(text) as f32 / 600.0)
            .collect())
    }
}

/// Run one pass over the fixture corpus; `reranker` enables the reranked
/// emission (WP-4.8 wiring) and `None` leaves it out.
fn run(
    corpus: &Corpus,
    query: &str,
    config: &RankingConfig,
    reranker: Option<&LengthReranker>,
) -> RankingOutcome {
    let lexical = FakeLexical { corpus };
    let filename = FakeFilename { corpus };
    let vector = FakeVector { corpus };
    let hydration = FakeHydration { corpus };
    let query_vector = query_vector(query);
    let parameters = SearchParameters {
        query,
        typing: false,
        query_vector: Some(&query_vector),
        usual_difference: None,
        limit: 50,
        filter: None,
        filter_support: seeky_core::FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Ready(&lexical),
            filename: IndexState::Ready(&filename),
            vector: IndexState::Ready(&vector),
        },
        hydration: &hydration,
        dedupe_hydration: None,
        telemetry: false,
    };
    let environment = seeky_query_environment();
    match reranker {
        Some(reranker) => {
            let cache = RerankCache::new(256);
            let wiring = seeky_search::RerankWiring {
                reranker: Some(reranker),
                cache: Some(&cache),
                per_pair_ms: None,
                clock: None,
                cost_sink: None,
            };
            search_with_ranking_reranked_in(&parameters, config, None, &environment, &wiring)
                .expect("reranked run")
        }
        None => search_with_ranking_in(&parameters, config, None, &environment).expect("run"),
    }
}

fn seeky_query_environment() -> seeky_search::QueryEnvironment<'static> {
    seeky_search::QueryEnvironment::default()
}

/// Bucket table of the calibration rows: short passages are neutral and the
/// long bucket is strongly discounted. Illustrative, not tuned; the shipped
/// table stays neutral (R38).
fn bucket_table() -> LengthConfig {
    LengthConfig {
        buckets: vec![
            LengthBucket {
                tokens: 64,
                factor: 1.0,
            },
            LengthBucket {
                tokens: 256,
                factor: 0.1,
            },
            LengthBucket {
                tokens: 4_096,
                factor: 0.01,
            },
        ],
        ..LengthConfig::default()
    }
}

/// The reference configuration: dense retrieval only (so the calibration is not
/// hidden behind a flat three-way rank spread), the document layer on with weak
/// signals, every optional stage off, and every length correction at its
/// shipped value (all off).
fn baseline() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    config.candidate.lexical = 0;
    config.dedupe.enabled = false;
    config.rerank.enabled = false;
    config.diversity.enabled = false;
    config.snippets.enabled = false;
    config.document.enabled = true;
    config.document.weights = seeky_core::DocumentWeights {
        p_max: 0.1,
        p_topk: 0.1,
        coverage: 0.1,
        title: 0.1,
        consensus: 0.1,
        length: 0.0,
    };
    config
}

/// The ablation rows: the reference plus one correction each.
fn rows() -> Vec<(&'static str, RankingConfig, bool)> {
    let mut rows: Vec<(&'static str, RankingConfig, bool)> = Vec::new();
    rows.push(("corrections off", baseline(), false));

    let mut dense = baseline();
    dense.length.dense_min_tokens = Some(1);
    dense.length.buckets = bucket_table().buckets;
    rows.push(("dense calibration on", dense, false));

    let mut prior = baseline();
    prior.document.weights.length = 1.0;
    prior.length.reference_tokens = 64;
    prior.length.prior_gamma = 1.0;
    rows.push(("document length prior on", prior, false));

    // The rerank rows share one model: the control is the same call with a
    // neutral bucket table, so the pair isolates the calibration alone.
    let mut rerank_neutral = baseline();
    rerank_neutral.rerank.enabled = true;
    rows.push(("rerank on, buckets neutral", rerank_neutral, true));

    let mut rerank_calibrated = baseline();
    rerank_calibrated.rerank.enabled = true;
    rerank_calibrated.length.buckets = bucket_table().buckets;
    rows.push(("rerank calibration on", rerank_calibrated, true));

    let mut all = baseline();
    all.length.dense_min_tokens = Some(1);
    all.length.buckets = bucket_table().buckets;
    all.document.weights.length = 1.0;
    all.length.reference_tokens = 64;
    all.length.prior_gamma = 1.0;
    rows.push(("all corrections on", all, false));
    rows
}

fn document_order(outcome: &RankingOutcome) -> Vec<String> {
    outcome
        .documents
        .iter()
        .map(|document| document.doc_id.clone())
        .collect()
}

/// Discounted cumulative gain with exponential gains `2^rel - 1`.
fn dcg(order: &[String], judgments: &[(&str, u32)], k: usize) -> f64 {
    let mut total = 0.0;
    for (index, doc) in order.iter().take(k).enumerate() {
        let relevance = judgments
            .iter()
            .find(|(id, _)| id == doc)
            .map_or(0, |(_, relevance)| *relevance);
        let gain = 2_f64.powi(i32::try_from(relevance).unwrap_or(i32::MAX)) - 1.0;
        total += gain / (index as f64 + 2.0).log2();
    }
    total
}

fn ndcg_at(order: &[String], judgments: &[(&str, u32)], k: usize) -> f64 {
    let mut ideal: Vec<u32> = judgments.iter().map(|(_, relevance)| *relevance).collect();
    ideal.sort_unstable_by(|left, right| right.cmp(left));
    let ideal_gain: f64 = ideal
        .iter()
        .take(k)
        .enumerate()
        .map(|(index, relevance)| {
            let gain = 2_f64.powi(i32::try_from(*relevance).unwrap_or(i32::MAX)) - 1.0;
            gain / (index as f64 + 2.0).log2()
        })
        .sum();
    if ideal_gain == 0.0 {
        return 0.0;
    }
    dcg(order, judgments, k) / ideal_gain
}

/// Reciprocal rank of the first highly relevant (grade 2) document.
fn reciprocal_rank(order: &[String], judgments: &[(&str, u32)]) -> f64 {
    order
        .iter()
        .position(|doc| {
            judgments
                .iter()
                .any(|(id, relevance)| id == doc && *relevance >= 2)
        })
        .map_or(0.0, |index| 1.0 / (index as f64 + 1.0))
}

/// The fixed dev queries and their document-level judgments.
const QUERIES: [(&str, &[(&str, u32)]); 4] = [
    (
        "alpha beta",
        &[
            ("d1", 2),
            ("d2", 1),
            ("d3", 0),
            ("d4", 0),
            ("d5", 0),
            ("d6", 0),
        ],
    ),
    (
        "alpha gamma",
        &[
            ("d2", 2),
            ("d1", 1),
            ("d3", 0),
            ("d4", 0),
            ("d5", 0),
            ("d6", 0),
        ],
    ),
    (
        "beta gamma",
        &[
            ("d1", 2),
            ("d2", 2),
            ("d3", 0),
            ("d4", 0),
            ("d5", 0),
            ("d6", 0),
        ],
    ),
    (
        "alpha beta gamma",
        &[
            ("d1", 2),
            ("d2", 2),
            ("d3", 1),
            ("d4", 0),
            ("d5", 0),
            ("d6", 0),
        ],
    ),
];

/// One row's per-query metrics and its mean length profile.
struct Row {
    label: &'static str,
    ndcg: Vec<f64>,
    mrr: Vec<f64>,
    orders: Vec<String>,
    profile: Vec<(usize, usize, f64)>, // (bucket tokens, documents, bias)
}

impl Row {
    fn mean_ndcg(&self) -> f64 {
        self.ndcg.iter().sum::<f64>() / self.ndcg.len() as f64
    }

    fn mean_mrr(&self) -> f64 {
        self.mrr.iter().sum::<f64>() / self.mrr.len() as f64
    }
}

/// Deterministic bootstrap of the mean per-query delta against the baseline.
///
/// With four dev queries the interval is coarse but honest; a difference whose
/// interval straddles zero is a tie (methodology §6).
fn bootstrap_ci(sample: &[f64], seed: u64) -> (f64, f64) {
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 11
        }
    }
    let mut rng = Lcg(seed);
    let mut means = Vec::with_capacity(4_096);
    for _ in 0..4_096 {
        let mut sum = 0.0;
        for _ in 0..sample.len() {
            let index = (rng.next() as usize) % sample.len();
            sum += sample[index];
        }
        means.push(sum / sample.len() as f64);
    }
    means.sort_by(f64::total_cmp);
    let low = means[means.len() * 25 / 1_000];
    let high = means[means.len() * 975 / 1_000];
    (low, high)
}

fn measure(corpus: &Corpus, label: &'static str, config: &RankingConfig, reranked: bool) -> Row {
    let reranker = LengthReranker::new();
    let model = reranked.then_some(&reranker);
    let mut ndcg = Vec::with_capacity(QUERIES.len());
    let mut mrr = Vec::with_capacity(QUERIES.len());
    let mut orders = Vec::with_capacity(QUERIES.len());
    let mut profile: Option<Vec<(usize, usize, f64)>> = None;
    for (query, judgments) in QUERIES {
        let outcome = run(corpus, query, config, model);
        let order = document_order(&outcome);
        let value = ndcg_at(&order, judgments, 10);
        assert!((0.0..=1.0).contains(&value), "{label}/{query}: {value}");
        ndcg.push(value);
        mrr.push(reciprocal_rank(&order, judgments));
        orders.push(order.join(","));
        let report = outcome.length.as_ref().expect("document layer ran");
        let rows = report
            .rows
            .iter()
            .map(|row| (row.tokens, row.documents, row.bias))
            .collect::<Vec<_>>();
        match &mut profile {
            Some(accumulated) => {
                for (slot, row) in accumulated.iter_mut().zip(rows) {
                    slot.1 += row.1;
                    slot.2 += row.2;
                }
            }
            None => profile = Some(rows),
        }
    }
    let mut profile = profile.expect("one query");
    for row in &mut profile {
        row.1 /= QUERIES.len();
        row.2 /= QUERIES.len() as f64;
    }
    Row {
        label,
        ndcg,
        mrr,
        orders,
        profile,
    }
}

#[test]
fn length_bias_ablation_report() {
    // SPEC-0010-R38: one knob at a time on a fixed dev fixture, nDCG@10 and MRR
    // with a bootstrap interval for each delta, and the per-bucket length
    // profile for every row.
    let corpus = Corpus::new();
    let rows = rows();
    let mut measured = Vec::with_capacity(rows.len());
    for (label, config, reranked) in &rows {
        config.validate().expect("valid ablation config");
        measured.push(measure(&corpus, label, config, *reranked));
    }
    let baseline = &measured[0];
    assert_eq!(baseline.label, "corrections off");

    println!("| setting | mean nDCG@10 | mean MRR | ΔnDCG [95% CI] | ΔMRR [95% CI] |");
    println!("|---|---:|---:|---|---|");
    for row in &measured {
        let ndcg_delta: Vec<f64> = row
            .ndcg
            .iter()
            .zip(&baseline.ndcg)
            .map(|(value, reference)| value - reference)
            .collect();
        let mrr_delta: Vec<f64> = row
            .mrr
            .iter()
            .zip(&baseline.mrr)
            .map(|(value, reference)| value - reference)
            .collect();
        let (ndcg_low, ndcg_high) = bootstrap_ci(&ndcg_delta, 0x4c45_4e47);
        let (mrr_low, mrr_high) = bootstrap_ci(&mrr_delta, 0x4d52_5200);
        println!(
            "| {} | {:.4} | {:.4} | {:+.4} [{:+.4}, {:+.4}] | {:+.4} [{:+.4}, {:+.4}] |",
            row.label,
            row.mean_ndcg(),
            row.mean_mrr(),
            row.mean_ndcg() - baseline.mean_ndcg(),
            ndcg_low,
            ndcg_high,
            row.mean_mrr() - baseline.mean_mrr(),
            mrr_low,
            mrr_high
        );
    }
    println!();
    println!("Per-query document order:");
    println!("|---|---|---|---|---|");
    for row in &measured {
        println!(
            "| {} | {} | {} | {} | {} |",
            row.label, row.orders[0], row.orders[1], row.orders[2], row.orders[3]
        );
    }
    println!();
    println!("Per-bucket length profile (documents / mean bias vs the row's own pool):");
    println!("| setting | bucket tokens | documents | bias |");
    println!("|---|---:|---:|---:|");
    for row in &measured {
        for (tokens, documents, bias) in &row.profile {
            println!("| {} | {tokens} | {documents} | {bias:+.4} |", row.label);
        }
    }

    // Committed means of the fixed fixture (generated by this test; the same
    // numbers are in the WP-4.6 report under docs/benchmarks/results/).
    let expected: [(&str, f64, f64); 6] = [
        ("corrections off", 0.4511, 0.1917),
        ("dense calibration on", 0.6440, 0.4375),
        ("document length prior on", 0.8243, 0.7083),
        ("rerank on, buckets neutral", 0.4419, 0.1917),
        ("rerank calibration on", 0.6885, 0.4583),
        ("all corrections on", 0.9402, 0.8750),
    ];
    assert_eq!(measured.len(), expected.len());
    for (row, (label, ndcg, mrr)) in measured.iter().zip(expected) {
        assert_eq!(row.label, label);
        let tolerance = 1e-4;
        assert!(
            (row.mean_ndcg() - ndcg).abs() < tolerance,
            "{}: nDCG {} != {ndcg}",
            row.label,
            row.mean_ndcg()
        );
        assert!(
            (row.mean_mrr() - mrr).abs() < tolerance,
            "{}: MRR {} != {mrr}",
            row.label,
            row.mean_mrr()
        );
    }
    // Every row reports one profile row per configured bucket (R38).
    for (row, (_, config, _)) in measured.iter().zip(&rows) {
        assert_eq!(row.profile.len(), config.length.buckets.len());
    }
}

#[test]
fn length_corrections_are_off_by_default_in_a_full_pass() {
    // SPEC-0010-R38: the shipped values produce the same pass as an explicitly
    // neutral length configuration, hit for hit and score for score.
    let corpus = Corpus::new();
    let shipped = baseline();
    let mut explicit = baseline();
    explicit.length = LengthConfig::default();
    for (query, _) in QUERIES {
        let first = run(&corpus, query, &shipped, None);
        let second = run(&corpus, query, &explicit, None);
        assert_eq!(first.hits.len(), second.hits.len());
        for (left, right) in first.hits.iter().zip(&second.hits) {
            assert_eq!(left.chunk_id, right.chunk_id);
            assert_eq!(left.score, right.score);
        }
        assert_eq!(document_order(&first), document_order(&second));
        assert_eq!(first.length, second.length);
    }
}

#[test]
fn length_report_has_one_row_per_bucket_in_the_outcome() {
    // SPEC-0010-R38: the evaluation sees the per-bucket profile of the ordered
    // document list, and the long buckets carry the positive bias of a list that
    // ranks long documents last.
    let corpus = Corpus::new();
    let config = baseline();
    let outcome = run(&corpus, "alpha beta", &config, None);
    let report = outcome.length.as_ref().expect("document layer ran");
    assert_eq!(report.rows.len(), config.length.buckets.len());
    assert_eq!(
        report.rows.iter().map(|row| row.tokens).collect::<Vec<_>>(),
        vec![32, 64, 128, 256, 512, 1_024, 2_048]
    );
    assert_eq!(report.documents, 6, "every document of the fixture");
    let short = report
        .rows
        .iter()
        .find(|row| row.tokens == 32)
        .expect("short bucket");
    let long = report
        .rows
        .iter()
        .find(|row| row.tokens == 256)
        .expect("long bucket");
    assert_eq!(short.documents, 2);
    assert_eq!(long.documents, 3);
    // The reference pipeline ranks the long distractors first, so the short
    // bucket ranks worse than the pool average (positive bias) and the long one
    // better (negative bias).
    assert!(short.bias > 0.0, "short bucket bias: {}", short.bias);
    assert!(long.bias < 0.0, "long bucket bias: {}", long.bias);
}

#[test]
fn dense_calibration_does_not_rescale_lexical_or_filename() {
    // SPEC-0010-R35: the dense length calibration rescales dense scores only.
    // With the dense retriever off, a strongly discounting bucket table and the
    // dense gate on leave a lexical + filename pass identical, hit for hit and
    // score for score; with the dense retriever on, the same table moves the
    // dense ranking (so the control is not vacuous).
    let corpus = Corpus::new();
    let shipped = RankingConfig::default();
    let mut neutral = baseline();
    neutral.candidate.lexical = shipped.candidate.lexical;
    neutral.candidate.filename = shipped.candidate.filename;
    neutral.candidate.dense = 0;
    let mut calibrated = neutral.clone();
    calibrated.length.dense_min_tokens = Some(1);
    calibrated.length.buckets = bucket_table().buckets;
    assert!(neutral.candidate.lexical > 0 && neutral.candidate.filename > 0);

    let mut dense_moved = false;
    for (query, _) in QUERIES {
        let first = run(&corpus, query, &neutral, None);
        let second = run(&corpus, query, &calibrated, None);
        assert!(
            !first.hits.is_empty(),
            "{query}: lexical/filename find hits"
        );
        assert_eq!(first.hits.len(), second.hits.len(), "{query}");
        for (left, right) in first.hits.iter().zip(&second.hits) {
            assert_eq!(left.chunk_id, right.chunk_id, "{query}");
            assert_eq!(left.score, right.score, "{query}");
        }

        let dense_only = baseline();
        let mut dense_calibrated = baseline();
        dense_calibrated.length.dense_min_tokens = Some(1);
        dense_calibrated.length.buckets = bucket_table().buckets;
        let plain = run(&corpus, query, &dense_only, None);
        let moved = run(&corpus, query, &dense_calibrated, None);
        dense_moved |= plain
            .hits
            .iter()
            .zip(&moved.hits)
            .any(|(left, right)| left.chunk_id != right.chunk_id || left.score != right.score);
    }
    assert!(dense_moved, "the same table does rescale the dense ranking");
}
