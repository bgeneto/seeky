//! WP-4.4 document-layer tests and the per-signal ablation report.
//!
//! The corpus is synthetic and the backends are fake but text-aware: the
//! lexical ranking counts the query's folded terms per passage, the filename
//! ranking counts them in the file title, and the dense ranking scales a fixed
//! per-passage affinity by the term overlap. No store, model, or PDFium is
//! involved, and every input is fixed, so the ablation numbers are reproducible.
//!
//! The ablation measures the **document-layer ordering** (`outcome.documents`),
//! which is what the layer produces and what WP-4.9's diversity consumes. It is
//! not the v1 hit order: the blocking hit list is still passage-level, so a
//! document-layer signal cannot change it before diversity exists (WP-4.9).
//!
//! Run the report with:
//! `cargo test -p seeky-search --test document_layer document_layer_ablation_report -- --nocapture`

#![allow(clippy::expect_used, clippy::print_stdout, clippy::unwrap_used)]

use seeky_core::{
    BackendDescriptor, ChunkContext, FileId, FilenameIndex, FilenameQuery, Hydration, IndexError,
    IndexKind, LexicalAnswer, LexicalIndex, LexicalQuery, Metric, Modality, NameAnswer, NameHit,
    PassageId, QueryVector, RankingConfig, Scored, StoreError, UnitFilter, UnitRef, VectorIndex,
    VectorSpace,
};
use seeky_search::{
    DocumentSignal, FirstStage, IndexState, RankingOutcome, SearchParameters,
    search_with_ranking_in,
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
        Self {
            passages: vec![
                Passage {
                    chunk: 1,
                    doc: "d1",
                    title: "alpha beta gamma plan",
                    text: "alpha beta gamma",
                    affinity: 3.0,
                },
                Passage {
                    chunk: 2,
                    doc: "d1",
                    title: "alpha beta gamma plan",
                    text: "alpha beta",
                    affinity: 1.2,
                },
                Passage {
                    chunk: 3,
                    doc: "d2",
                    title: "beta notes",
                    text: "beta",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 4,
                    doc: "d2",
                    title: "beta notes",
                    text: "beta",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 5,
                    doc: "d3",
                    title: "gamma summary",
                    text: "gamma alpha",
                    affinity: 2.0,
                },
                Passage {
                    chunk: 6,
                    doc: "d3",
                    title: "gamma summary",
                    text: "gamma",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 7,
                    doc: "d4",
                    title: "alpha overview",
                    text: "alpha",
                    affinity: 0.5,
                },
                Passage {
                    chunk: 8,
                    doc: "d5",
                    title: "misc",
                    text: "alpha beta gamma",
                    affinity: 2.1,
                },
                Passage {
                    chunk: 9,
                    doc: "d5",
                    title: "misc",
                    text: "gamma",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 10,
                    doc: "d6",
                    title: "delta",
                    text: "delta",
                    affinity: 1.0,
                },
            ],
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

    /// The ordinal-0 passage of each file: the first passage of its document.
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

/// Run one document-layer pass over the fixture corpus.
fn run(corpus: &Corpus, query: &str, config: &RankingConfig) -> RankingOutcome {
    let lexical = FakeLexical { corpus };
    let filename = FakeFilename { corpus };
    let vector = FakeVector { corpus };
    let hydration = FakeHydration { corpus };
    let query_vector = query_vector(query);
    search_with_ranking_in(
        &SearchParameters {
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
        },
        config,
        None,
        &seeky_search::QueryEnvironment::default(),
    )
    .expect("document-layer run")
}

/// The base ablation config: only the document layer is on, so a row isolates it.
fn base() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.dedupe.enabled = false;
    config.rerank.enabled = false;
    config.diversity.enabled = false;
    config.snippets.enabled = false;
    config.document.enabled = true;
    config
}

fn all_signals_disabled() -> RankingConfig {
    let mut config = base();
    config.document.weights = seeky_core::DocumentWeights {
        p_max: 0.0,
        p_topk: 0.0,
        coverage: 0.0,
        title: 0.0,
        consensus: 0.0,
        length: 0.0,
    };
    config
}

/// Leave-one-out configs plus the two reference rows.
fn ablation_rows() -> Vec<(String, RankingConfig)> {
    let mut rows: Vec<(String, RankingConfig)> = Vec::new();
    let mut off = base();
    off.document.enabled = false;
    rows.push(("document layer off".to_string(), off));
    rows.push(("all signals".to_string(), base()));
    for signal in DocumentSignal::ALL {
        let mut config = base();
        match signal {
            DocumentSignal::PMax => config.document.weights.p_max = 0.0,
            DocumentSignal::PTopk => config.document.weights.p_topk = 0.0,
            DocumentSignal::Coverage => config.document.weights.coverage = 0.0,
            DocumentSignal::Title => config.document.weights.title = 0.0,
            DocumentSignal::Consensus => config.document.weights.consensus = 0.0,
            DocumentSignal::LengthPrior => config.document.weights.length = 0.0,
        }
        rows.push((format!("without {}", signal.label()), config));
    }
    rows.push(("no signals".to_string(), all_signals_disabled()));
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
///
/// Every evaluation query has at least one grade-2 document, so a row that
/// ranks a grade-1 document first scores 0.5 rather than 1.0.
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

/// The fixed evaluation queries and their document-level judgments.
const QUERIES: [(&str, &[(&str, u32)]); 3] = [
    (
        "alpha beta gamma",
        &[
            ("d1", 2),
            ("d5", 2),
            ("d3", 1),
            ("d2", 1),
            ("d4", 1),
            ("d6", 0),
        ],
    ),
    (
        "beta gamma",
        &[
            ("d2", 2),
            ("d3", 2),
            ("d1", 1),
            ("d5", 1),
            ("d4", 0),
            ("d6", 0),
        ],
    ),
    (
        "alpha delta",
        &[
            ("d6", 2),
            ("d4", 2),
            ("d1", 1),
            ("d3", 1),
            ("d5", 1),
            ("d2", 0),
        ],
    ),
];

#[test]
fn document_layer_ablation_report() {
    // SPEC-0010-R26: one leave-one-out row per signal, same setup, dev fixture.
    // The table is generated, never hand-edited; the committed means below fail
    // if the aggregation changes.
    let corpus = Corpus::new();
    let rows = ablation_rows();
    println!("| setting | mean nDCG@10 | mean MRR | q1 | q2 | q3 |");
    println!("|---|---:|---:|---|---|---|");
    let mut means: Vec<(String, f64, f64)> = Vec::new();
    for (label, config) in &rows {
        let mut ndcg_sum = 0.0;
        let mut mrr_sum = 0.0;
        let mut orders: Vec<String> = Vec::new();
        for (query, judgments) in QUERIES {
            let outcome = run(&corpus, query, config);
            let order = document_order(&outcome);
            let ndcg = ndcg_at(&order, judgments, 10);
            let mrr = reciprocal_rank(&order, judgments);
            assert!((0.0..=1.0).contains(&ndcg), "{label}/{query}: {ndcg}");
            assert!((0.0..=1.0).contains(&mrr), "{label}/{query}: {mrr}");
            ndcg_sum += ndcg;
            mrr_sum += mrr;
            orders.push(format!("{} {ndcg:.3}/{mrr:.3}", order.join(",")));
        }
        let mean_ndcg = ndcg_sum / QUERIES.len() as f64;
        let mean_mrr = mrr_sum / QUERIES.len() as f64;
        println!(
            "| {label} | {mean_ndcg:.4} | {mean_mrr:.4} | {} | {} | {} |",
            orders[0], orders[1], orders[2]
        );
        means.push((label.clone(), mean_ndcg, mean_mrr));
    }
    // Committed means of the fixed fixture (generated by this test; the same
    // numbers are in the WP-4.4 report under docs/benchmarks/results/).
    let expected: [(&str, f64, f64); 9] = [
        ("document layer off", 0.8629, 0.6667),
        ("all signals", 0.9166, 0.8333),
        ("without p_max", 0.9166, 0.8333),
        ("without p_topk", 0.8629, 0.6667),
        ("without coverage", 0.9166, 0.8333),
        ("without title", 0.9166, 0.8333),
        ("without consensus", 0.9166, 0.8333),
        ("without length_prior", 0.9166, 0.8333),
        ("no signals", 0.8367, 0.6111),
    ];
    assert_eq!(means.len(), expected.len());
    for ((label, ndcg, mrr), (expected_label, expected_ndcg, expected_mrr)) in
        means.iter().zip(expected)
    {
        assert_eq!(label, expected_label);
        assert!(
            (ndcg - expected_ndcg).abs() < 1e-4,
            "{label}: nDCG {ndcg} != {expected_ndcg}"
        );
        assert!(
            (mrr - expected_mrr).abs() < 1e-4,
            "{label}: MRR {mrr} != {expected_mrr}"
        );
    }
}

#[test]
fn document_layer_threads_every_signal_from_config() {
    // SPEC-0010-R2, R24, R26: disabling a signal changes its diagnostics field
    // and never another signal, and enabling the length prior is observable.
    let corpus = Corpus::new();
    let query = "alpha beta gamma";
    let signals = |outcome: &RankingOutcome| {
        outcome
            .documents
            .iter()
            .map(|document| (document.doc_id.clone(), document.signals))
            .collect::<Vec<_>>()
    };
    for signal in DocumentSignal::ALL {
        let mut on = base();
        if signal == DocumentSignal::LengthPrior {
            // The length term ships at weight 0 (R38); enable it to observe it.
            on.document.weights.length = 1.0;
        }
        let mut off = on.clone();
        match signal {
            DocumentSignal::PMax => off.document.weights.p_max = 0.0,
            DocumentSignal::PTopk => off.document.weights.p_topk = 0.0,
            DocumentSignal::Coverage => off.document.weights.coverage = 0.0,
            DocumentSignal::Title => off.document.weights.title = 0.0,
            DocumentSignal::Consensus => off.document.weights.consensus = 0.0,
            DocumentSignal::LengthPrior => off.document.weights.length = 0.0,
        }
        let enabled = run(&corpus, query, &on);
        let disabled = run(&corpus, query, &off);
        for (doc_id, values) in signals(&disabled) {
            let value = match signal {
                DocumentSignal::PMax => values.p_max,
                DocumentSignal::PTopk => values.p_topk,
                DocumentSignal::Coverage => values.coverage,
                DocumentSignal::Title => values.title,
                DocumentSignal::Consensus => values.consensus,
                DocumentSignal::LengthPrior => values.length_prior,
            };
            assert_eq!(value, 0.0, "{signal:?} on {doc_id} must be absent");
        }
        assert_ne!(
            signals(&enabled),
            signals(&disabled),
            "{signal:?} must be observable in the diagnostics"
        );
    }
    // The length prior is on when its weight is positive (WP-4.6 owns its value).
    let mut length = base();
    length.document.weights.length = 1.0;
    let scored = run(&corpus, query, &length);
    assert!(
        scored
            .documents
            .iter()
            .all(|document| document.signals.length_prior > 0.0)
    );
}

#[test]
fn truncation_sets_candidate_cap_reached() {
    // SPEC-0010-R23, R27: the cap drops passages and the depth report says so
    // through the SPEC-0002 §9.4.1 flag, not a new one.
    let corpus = Corpus::new();
    let mut config = base();
    config.document.passages_per_document = 1;
    let outcome = run(&corpus, "alpha beta gamma", &config);
    let report = outcome.document.expect("document layer report");
    assert!(report.dropped_by_cap > 0);
    assert!(report.documents > 0);
    assert!(outcome.depth.candidate_cap_reached);
    for document in &outcome.documents {
        assert!(
            document.candidates.len() <= 1,
            "cap exceeded for {}",
            document.doc_id
        );
    }
    // Without a truncation the flag is the retrieval's own.
    let generous = run(&corpus, "alpha beta gamma", &base());
    let report = generous.document.expect("document layer report");
    assert_eq!(report.dropped_by_cap, 0);
}

#[test]
fn document_layer_disabled_scores_by_best_passage() {
    // SPEC-0010-R12: the fail-open form is the as-built v1 document view.
    let corpus = Corpus::new();
    let query = "alpha beta gamma";
    let mut disabled = base();
    disabled.document.enabled = false;
    let outcome = run(&corpus, query, &disabled);
    assert!(outcome.document.is_none());
    let order: Vec<(&str, f64)> = outcome
        .documents
        .iter()
        .map(|document| {
            let best = document
                .candidates
                .iter()
                .map(|candidate| candidate.score)
                .fold(f64::MIN, f64::max);
            assert_eq!(document.score, best);
            (document.doc_id.as_str(), document.score)
        })
        .collect();
    for pair in order.windows(2) {
        assert!(pair[0].1 >= pair[1].1);
    }
    // Every signal is zero without the layer.
    assert!(
        outcome
            .documents
            .iter()
            .all(|document| document.signals == seeky_core::DocumentSignals::default())
    );
}

#[test]
fn document_order_is_deterministic_and_unique() {
    // SPEC-0010-R9, R27: a fixed candidate set orders identically and repeats no
    // document, including across a corpus insertion order change.
    let corpus = Corpus::new();
    let query = "alpha beta gamma";
    let first = run(&corpus, query, &base());
    let second = run(&corpus, query, &base());
    let order = |outcome: &RankingOutcome| {
        outcome
            .documents
            .iter()
            .map(|document| (document.doc_id.clone(), document.score))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&first), order(&second));
    let mut reversed = Corpus::new();
    reversed.passages.reverse();
    let third = run(&reversed, query, &base());
    assert_eq!(
        document_order(&first),
        document_order(&third),
        "corpus insertion order must not change the document order"
    );
    let unique: std::collections::BTreeSet<&String> = first
        .documents
        .iter()
        .map(|document| &document.doc_id)
        .collect();
    assert_eq!(unique.len(), first.documents.len());
    // Equal scores fall back to document ID ascending (R8).
    for pair in first.documents.windows(2) {
        assert!(pair[0].score >= pair[1].score);
        if pair[0].score == pair[1].score {
            assert!(pair[0].doc_id < pair[1].doc_id);
        }
    }
}

#[test]
fn diagnostics_carry_the_document_signals() {
    // SPEC-0010-R25/R27/R58: every ordered document reports its signals, and a
    // disabled signal is absent from the diagnostics.
    let corpus = Corpus::new();
    let outcome = run(&corpus, "alpha beta gamma", &base());
    let diagnostics = outcome.diagnostics();
    assert_eq!(diagnostics.signals.len(), outcome.documents.len());
    assert_eq!(
        diagnostics
            .signals
            .iter()
            .map(|(doc_id, _)| doc_id.clone())
            .collect::<Vec<_>>(),
        document_order(&outcome)
    );
    let report = outcome.document.expect("report");
    assert!(report.enabled_signals.enabled_labels().contains(&"p_max"));
    assert!(
        !report
            .enabled_signals
            .enabled_labels()
            .contains(&"length_prior")
    );
    assert_eq!(
        report.enabled_signals.disabled_labels(),
        vec!["length_prior"]
    );
    for (_, signals) in &diagnostics.signals {
        assert_eq!(signals.length_prior, 0.0);
        assert!((0.0..=1.0).contains(&signals.coverage));
        assert!((0.0..=1.0).contains(&signals.consensus));
    }
}
