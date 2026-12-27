//! What the score of SPEC-0010-R85 asks of the store and of the indexes
//! (R84, R86), what it does when one of them fails (R77), and what the reranker
//! adds to it (R91). The counts and the orders over a real store are tested in
//! `seeky-engine`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    ActiveModelDescriptor, BackendDescriptor, BooleanExpr, CancelToken, ChunkContext,
    CrossEncoderReranker, DegradeReason, Emission, FileId, FileSet, FilenameIndex, FilenameQuery,
    FilterSupport, Hydration, IndexError, IndexKind, InferError, LexicalAnswer, LexicalIndex,
    LexicalQuery, Metric, Modality, ModelRole, NameAnswer, NameCounts, NameEvidence, NameHit,
    OutputActivation, PassageId, Precision, ProviderKind, QueryVector, RankingConfig, RankingEvent,
    RerankOptions, ResolvedFilter, Scored, StoreError, TextCounts, TextEvidence, UnitFilter,
    UnitPlace, UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::score::measure::ScoreMeasurement;
use seeky_search::score::with_reranker;
use seeky_search::{
    DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, FirstStage, IndexState,
    ProgressiveOptions, QueryEnvironment, RankingOutcome, RerankWiring, SearchParameters,
    SnippetWiring, search_progressive, search_with_ranking, search_with_ranking_measured_in,
    search_with_ranking_reranked,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// How often each read was asked for.
#[derive(Default)]
struct Reads {
    text: AtomicUsize,
    names: AtomicUsize,
    hydrate: AtomicUsize,
    places: AtomicUsize,
    vectors: AtomicUsize,
    /// How many passages the counts of the text were asked for.
    counted: AtomicUsize,
}

impl Reads {
    fn all(&self) -> [usize; 5] {
        [
            &self.text,
            &self.names,
            &self.hydrate,
            &self.places,
            &self.vectors,
        ]
        .map(|count| count.load(Ordering::Relaxed))
    }
}

/// The file that has a name and no passage.
const BARE: i64 = 1_000;

/// `passages` passages, one for each file, that the text finds; the names find
/// those of the first quarter and the vectors those of the first half.
struct Fake {
    passages: i64,
    query: &'static str,
    /// Passages of each file, in the order of the IDs.
    per_file: i64,
    /// Passages with one and the same text.
    equal: &'static [i64],
    reads: Arc<Reads>,
    text_fails: bool,
    /// The names also find a file without text, whose name has every word.
    bare: bool,
    /// The text read only its first two passages of a search for common words
    /// (R95).
    left_unread: bool,
    /// The text and the names find no passage, as for a query without a word.
    wordless: bool,
    descriptor: BackendDescriptor,
    space: VectorSpace,
}

impl Fake {
    fn new(passages: i64) -> Self {
        Self {
            passages,
            query: "alpha beta",
            per_file: 1,
            equal: &[],
            reads: Arc::default(),
            text_fails: false,
            bare: false,
            left_unread: false,
            wordless: false,
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: true,
            },
            space: VectorSpace {
                space_key: "fake-space".into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: 2,
                encoding: "f32le".into(),
                metric: Metric::Dot,
            },
        }
    }

    fn params<'a>(&'a self, vector: Option<&'a [f32]>) -> SearchParameters<'a> {
        SearchParameters {
            query: self.query,
            typing: false,
            query_vector: vector,
            usual_difference: None,
            limit: 10,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Ready(self),
                filename: IndexState::Ready(self),
                vector: IndexState::Ready(self),
            },
            hydration: self,
            dedupe_hydration: None,
            telemetry: false,
        }
    }

    fn file_of(&self, passage: i64) -> i64 {
        (passage - 1) / self.per_file + 1
    }

    /// One blocking search with a query vector.
    fn search(&self, config: &RankingConfig) -> RankingOutcome {
        search_with_ranking(&self.params(Some(&[1.0, 0.0])), config, None).expect("search")
    }

    /// One search with all its lists: what it returns, and the lists.
    fn progressive(&self, config: &RankingConfig) -> (RankingOutcome, Vec<EmissionPayload>) {
        self.progressive_with(config, &mut Embeds(None))
    }

    /// The same with `dense` as the model.
    fn progressive_with(
        &self,
        config: &RankingConfig,
        dense: &mut Embeds,
    ) -> (RankingOutcome, Vec<EmissionPayload>) {
        let mut observer = Payloads(Vec::new());
        let outcome = search_progressive(
            &self.params(None),
            config,
            None,
            &QueryEnvironment::default(),
            &RerankWiring {
                reranker: None,
                cache: None,
                per_pair_ms: None,
                clock: None,
                cost_sink: None,
            },
            &SnippetWiring::none(),
            &mut ProgressiveOptions {
                observer: &mut observer,
                dense,
                stop_after: None,
                started: Instant::now(),
                handoff: None,
            },
        )
        .expect("search");
        (outcome, observer.0)
    }
}

struct Payloads(Vec<EmissionPayload>);

impl EmissionObserver for Payloads {
    fn emit(&mut self, payload: EmissionPayload) -> bool {
        self.0.push(payload);
        true
    }
}

/// A model with this usual difference.
struct Embeds(Option<f64>);

impl DenseQuerySource for Embeds {
    fn dense_query(&mut self) -> Option<DenseQuery> {
        Some(DenseQuery {
            vector: vec![1.0, 0.0],
            timing: None,
            usual_difference: self.0,
        })
    }
}

/// Counts of one word in each asked passage and file.
struct Counts(Arc<Reads>, bool, bool);

impl TextEvidence for Counts {
    fn left_unread(&self) -> bool {
        self.2
    }

    fn counts(
        &self,
        passages: &[PassageId],
        files: &[FileId],
        _reader: &dyn Hydration,
    ) -> Result<TextCounts, IndexError> {
        self.0.text.fetch_add(1, Ordering::Relaxed);
        self.0.counted.fetch_add(passages.len(), Ordering::Relaxed);
        if self.1 {
            return Err(IndexError::Backend {
                backend: "fake",
                code: 1,
            });
        }
        Ok(TextCounts {
            passages: 1_000,
            average_tokens: 10.0,
            with: vec![Some(100), Some(100)],
            tokens: passages
                .iter()
                .map(|passage| (!self.2 || passage.0 <= 2).then_some(10))
                .collect(),
            in_passages: passages
                .iter()
                .flat_map(|passage| [u32::from(!self.2 || passage.0 <= 2), 0])
                .collect(),
            file_passages: files.iter().map(|f| u32::from(f.0 != BARE)).collect(),
            in_files: files
                .iter()
                .flat_map(|f| [u32::from(f.0 != BARE), 0])
                .collect(),
        })
    }
}

impl NameEvidence for Counts {
    fn counts(&self, files: &[FileId]) -> Result<NameCounts, IndexError> {
        self.0.names.fetch_add(1, Ordering::Relaxed);
        Ok(NameCounts {
            files: 1_000,
            average_words: 2.0,
            files_with_text: 1_000,
            with: vec![0, 0],
            words: vec![2; files.len()],
            in_names: files
                .iter()
                .flat_map(|f| [u32::from(f.0 == BARE); 2])
                .collect(),
            in_folders: vec![0; files.len() * 2],
        })
    }
}

impl LexicalIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        _query: &LexicalQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<LexicalAnswer, IndexError> {
        Ok(LexicalAnswer {
            passages: (1..=if self.left_unread { 2 } else { self.passages })
                .take(if self.wordless { 0 } else { limit })
                .map(|id| Scored {
                    unit: PassageId(id),
                    score: 1.0 / id as f32,
                })
                .collect(),
            by_start: Vec::new(),
            evidence: Some(Arc::new(Counts(
                Arc::clone(&self.reads),
                self.text_fails,
                self.left_unread,
            ))),
        })
    }

    fn matching_files(
        &self,
        _expr: &BooleanExpr,
        _filter: UnitFilter<'_>,
    ) -> Result<Option<FileSet>, IndexError> {
        Ok(None)
    }
}

impl FilenameIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        _query: &FilenameQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<NameAnswer, IndexError> {
        let bare = self.bare.then_some(NameHit {
            file: FileId(BARE),
            unit: UnitRef::File(FileId(BARE)),
            score: 2.0,
        });
        let passages = if self.wordless { 0 } else { self.passages / 4 };
        Ok(NameAnswer {
            files: bare
                .into_iter()
                .chain((1..=passages).map(|id| NameHit {
                    file: FileId(id),
                    unit: UnitRef::Passage(PassageId(id)),
                    score: 1.0,
                }))
                .take(limit)
                .collect(),
            evidence: Some(Arc::new(Counts(Arc::clone(&self.reads), false, false))),
        })
    }
}

impl VectorIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.space
    }

    fn search(
        &self,
        _query: &QueryVector<'_>,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
        Ok((1..=self.passages / 2)
            .take(limit)
            .map(|id| Scored {
                unit: UnitRef::Passage(PassageId(id)),
                score: 1.0 - id as f32 / 1_000.0,
            })
            .collect())
    }

    fn has_vectors(&self, units: &[UnitRef]) -> Result<Option<Vec<bool>>, IndexError> {
        self.reads.vectors.fetch_add(1, Ordering::Relaxed);
        Ok(Some(vec![true; units.len()]))
    }
}

impl Hydration for Fake {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        self.reads.hydrate.fetch_add(1, Ordering::Relaxed);
        Ok(ids
            .iter()
            .map(|id| ChunkContext {
                doc_id: format!("d{:04}", self.file_of(id.0)),
                ..context(UnitRef::Passage(*id))
            })
            .collect())
    }

    fn hydrate_files(&self, files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(files.iter().map(|&id| context(UnitRef::File(id))).collect())
    }

    fn matching_files(&self, _filter: &ResolvedFilter) -> Result<FileSet, StoreError> {
        Ok(FileSet::default())
    }

    fn places(&self, units: &[UnitRef]) -> Result<Vec<UnitPlace>, StoreError> {
        self.reads.places.fetch_add(1, Ordering::Relaxed);
        Ok(units
            .iter()
            .map(|&unit| {
                let id = unit.id();
                UnitPlace {
                    unit,
                    file: FileId(self.file_of(id)),
                    ordinal: 0,
                    rel_path: format!("{id:04}.txt"),
                    text_hash: self.equal.contains(&id).then_some([7; 32]),
                }
            })
            .collect())
    }
}

/// The passage of `unit`, or the file without text. The number of the passage
/// ends its text, for a fake reranker to read.
fn context(unit: UnitRef) -> ChunkContext {
    let id = unit.id();
    ChunkContext {
        unit,
        doc_id: format!("d{id:04}"),
        title: format!("title {id}"),
        path: format!("corpus/{id:04}.txt"),
        ext: "txt".into(),
        text: if unit.file().is_some() {
            String::new()
        } else {
            format!("alpha beta passage {id}")
        },
        page: None,
        start: 0,
        end: 0,
        size: 10,
        modified_ns: 1,
        modality: Modality::Text,
        partial: false,
        partial_reason: None,
        locator: None,
        doc_context: None,
    }
}

/// SPEC-0010-R84: what the score reads is asked once for all candidates, never
/// once for each.
#[test]
fn the_reads_of_the_score_do_not_grow_with_the_candidates() {
    let reads: Vec<[usize; 5]> = [20, 200]
        .into_iter()
        .map(|passages| {
            let fake = Fake::new(passages);
            let outcome = fake.search(&RankingConfig::default());
            assert_eq!(outcome.hits.len(), 10);
            assert_eq!(outcome.score[0].results.len(), 10);
            fake.reads.all()
        })
        .collect();
    assert_eq!(reads[0], reads[1]);
    // The places are read once for the cut of each of the two lists (R94) and
    // once for the candidates.
    assert_eq!(reads[0], [1, 1, 1, 3, 1]);
}

/// Lists of `lexical` and `dense` places, no names, and `per_document` places
/// for one file.
fn lists(lexical: usize, dense: usize, per_document: usize) -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    config.candidate.lexical = lexical;
    config.candidate.dense = dense;
    config.candidate.passages_per_document = per_document;
    config
}

/// The documents of the results, sorted.
fn documents(outcome: &RankingOutcome) -> Vec<&str> {
    let mut documents: Vec<&str> = outcome.hits.iter().map(|hit| hit.doc_id.as_str()).collect();
    documents.sort_unstable();
    documents
}

/// SPEC-0010-R94, R14, R61: a quoted phrase or a strict operator takes away
/// the limit of one file.
#[test]
fn an_exact_search_has_no_limit_for_one_document() {
    let mut fake = Fake::new(12);
    fake.per_file = 3;
    let config = lists(3, 0, 1);
    for (query, found) in [
        // Six passages are asked for: those of two files.
        ("alpha beta", &["d0001", "d0002"][..]),
        ("\"alpha beta\"", &["d0001"]),
        ("+alpha beta", &["d0001"]),
        ("alpha AND beta", &["d0001"]),
    ] {
        fake.query = query;
        assert_eq!(documents(&fake.search(&config)), found, "{query}");
    }
}

/// SPEC-0010-R94 with R43 and R85: the passages of one place stay candidates
/// with the rank of the place.
#[test]
fn the_places_hold_with_the_score() {
    let mut fake = Fake::new(12);
    fake.equal = &[1, 2, 3];
    let outcome = fake.search(&lists(3, 0, 8));
    assert_eq!(
        documents(&outcome),
        ["d0001", "d0002", "d0003", "d0004", "d0005"]
    );
    let mut ranks: Vec<(i64, u32)> = outcome
        .diagnostics()
        .hits
        .iter()
        .map(|hit| (hit.passage_id.0, hit.ranks[0].rank))
        .collect();
    ranks.sort_unstable();
    assert_eq!(ranks, [(1, 1), (2, 1), (3, 1), (4, 2), (5, 3)]);
    assert!(outcome.depth.candidate_cap_reached);
}

/// SPEC-0010-R94: a candidate that the list by meaning cut keeps its cosine;
/// one below the lowest of the kept ones has meaning 0.
#[test]
fn a_passage_cut_by_meaning_keeps_its_cosine() {
    // The text keeps the passages 1 to 6, meaning 2 places of the passages 1
    // to 4 that it returns.
    let meanings = |equal: &'static [i64]| {
        let mut fake = Fake::new(12);
        fake.equal = equal;
        let outcome = fake.search(&lists(6, 2, 8));
        let mut meanings: Vec<(i64, f64)> = outcome.score[0]
            .results
            .iter()
            .map(|result| (result.passage_id.0, result.meaning))
            .collect();
        meanings.sort_unstable_by_key(|&(passage, _)| passage);
        meanings
            .into_iter()
            .map(|(_, meaning)| meaning)
            .collect::<Vec<_>>()
    };
    // Meaning keeps 1 and 2: what it cut is below them.
    let below = meanings(&[]);
    assert!(below[0] > below[1]);
    assert_eq!(below[2..], [0.0; 4]);
    // Passage 4 joins the place of 1, so it is the lowest kept one, and the
    // cut passage 3 stands above it.
    let between = meanings(&[1, 4]);
    assert!(between[2] > 0.0 && between[2] < between[1], "{between:?}");
    assert_eq!(between[3..], [0.0; 4]);
}

/// SPEC-0010-R94: a measurement calls the list by meaning full when it holds as
/// many places as its depth, not as many passages.
#[test]
fn a_measured_list_by_meaning_is_full_by_its_places() {
    let mut fake = Fake::new(12);
    fake.equal = &[1, 2, 3];
    let full = |dense| {
        let mut measure = ScoreMeasurement::new(true);
        search_with_ranking_measured_in(
            &fake.params(Some(&[1.0, 0.0])),
            &lists(3, dense, 8),
            &QueryEnvironment::default(),
            &RerankWiring {
                reranker: None,
                cache: None,
                per_pair_ms: None,
                clock: None,
                cost_sink: None,
            },
            &mut measure,
        )
        .expect("search");
        measure.input.full_list
    };
    // Five passages in three places.
    assert!(full(3));
    // Six passages in four places of six.
    assert!(!full(6));
}

/// SPEC-0010-R95: a search that read only the newest passages says that a cap
/// was reached and that no word was searched in the whole text, and a candidate
/// that it did not read has its words from the matcher of the highlights.
#[test]
fn the_cut_for_common_words_is_reported() {
    let mut fake = Fake::new(12);
    let config = lists(40, 40, 8);
    let whole_text = |fake: &Fake| -> Vec<bool> {
        let (_, payloads) = fake.progressive(&config);
        let last = payloads.last().expect("an emission");
        let words = last.reasons.words.iter();
        words.map(|word| word.whole_text).collect()
    };
    let whole = fake.search(&config);
    assert!(!whole.depth.candidate_cap_reached);
    assert_eq!(whole_text(&fake), [true, true]);

    fake.left_unread = true;
    let outcome = fake.search(&config);
    assert!(outcome.depth.candidate_cap_reached);
    assert_eq!(whole_text(&fake), [false, false]);
    // The text read passages 1 and 2; meaning brought 3 to 6, which have both
    // words.
    let text = |passage: i64| {
        outcome.score[0]
            .results
            .iter()
            .find(|result| result.passage_id.0 == passage)
            .expect("a result")
            .text
    };
    for passage in 3..=6 {
        assert!(text(passage) > text(1), "passage {passage}");
    }
}

/// SPEC-0010-R77: counts that cannot be read take away only themselves.
#[test]
fn counts_that_fail_are_said_and_the_search_answers() {
    let mut fake = Fake::new(20);
    fake.text_fails = true;
    let outcome = fake.search(&RankingConfig::default());
    assert_eq!(outcome.hits.len(), 10);
    let missing = outcome
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                RankingEvent::Degraded {
                    emission: Emission::Hybrid,
                    reason: DegradeReason::NoLexical,
                    ..
                }
            )
        })
        .count();
    assert_eq!(missing, 1);
    // No passage has a count, so the text part is 0 and meaning orders.
    assert!(
        outcome.score[0]
            .results
            .iter()
            .all(|result| result.text == 0.0)
    );
}

/// SPEC-0010-R90, R84: what the quick list read is not read again for the list
/// with meaning, which asks only for the candidates that it adds.
#[test]
fn nothing_is_counted_twice() {
    let fake = Fake::new(20);
    let (outcome, lists) = fake.progressive(&RankingConfig::default());
    // R92: each list that the score ordered has its parts.
    let noted: Vec<Emission> = outcome.score.iter().map(|list| list.emission).collect();
    let shown: Vec<Emission> = lists.iter().map(|list| list.emission).collect();
    assert_eq!(noted, shown);
    assert_eq!(lists[0].emission, Emission::Instant);
    // The quick list has the 20 passages of the text, and those of the names
    // and of meaning are among them.
    assert!(lists.len() > 1);
    assert_eq!(fake.reads.counted.load(Ordering::Relaxed), 20);
    assert_eq!(fake.reads.text.load(Ordering::Relaxed), 1);
}

/// SPEC-0010-R85: a query without a letter or digit has no concept. Every
/// candidate is still scored: meaning orders them, and without a list by
/// meaning they are equal.
#[test]
fn a_query_without_a_word_is_ordered_by_meaning() {
    let mut fake = Fake::new(8);
    fake.wordless = true;
    fake.bare = true;
    let config = RankingConfig::default();
    let vector = [1.0, 0.0];
    let without_a_word = |vector| {
        let params = SearchParameters {
            query: "???",
            ..fake.params(vector)
        };
        search_with_ranking(&params, &config, None).expect("search")
    };

    let outcome = without_a_word(Some(&vector));
    // The cosines fall with the number of the passage. The last passage and
    // the file without a vector both score 0, and their paths order them.
    assert_eq!(
        shown(&outcome),
        ["d0001", "d0002", "d0003", "d0004", "d1000"]
    );
    let list = &outcome.score[0];
    assert_eq!(list.cover, 0.0);
    assert_eq!(list.meaning_share, config.score.share_max);
    assert!(list.results.iter().all(|result| result.text == 0.0));
    let meaning: Vec<f64> = list.results.iter().map(|result| result.meaning).collect();
    assert_eq!(meaning[0], config.score.meaning_height);
    assert!(meaning[..4].windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(meaning[3..], [0.0, 0.0]);
    assert!(outcome.hits.iter().all(|hit| hit.score.is_finite()));

    // Without a vector of the query only the name brings a candidate here.
    let outcome = without_a_word(None);
    assert_eq!(shown(&outcome), ["d1000"]);
    assert_eq!(outcome.score[0].meaning_list, None);
    assert!(outcome.hits.iter().all(|hit| hit.score.is_finite()));
}

/// A reranker that says for each passage what `of` says for its number.
struct ByNumber {
    descriptor: ActiveModelDescriptor,
    activation: OutputActivation,
    of: fn(i64) -> f32,
}

impl ByNumber {
    fn new(activation: OutputActivation, of: fn(i64) -> f32) -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Rerank,
                id: "fake-reranker".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            activation,
            of,
        }
    }
}

impl CrossEncoderReranker for ByNumber {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn output_activation(&self) -> OutputActivation {
        self.activation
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
            .map(|text| (self.of)(text.rsplit(' ').next().unwrap().parse().unwrap()))
            .collect())
    }
}

/// How many documents the reranker reads with the default configuration.
const READ: usize = 10;

/// The same search without and with the reranker, over all its results.
fn without_and_with(
    fake: &Fake,
    weight: f64,
    reranker: &ByNumber,
) -> (RankingOutcome, RankingOutcome) {
    let mut params = fake.params(Some(&[1.0, 0.0]));
    params.limit = 30;
    let mut config = RankingConfig::default();
    let without = search_with_ranking(&params, &config, None).expect("without");
    config.rerank.enabled = true;
    config.rerank.weight = weight;
    assert_eq!(config.rerank.documents, READ);
    let wiring = RerankWiring {
        reranker: Some(reranker),
        ..RerankWiring::none()
    };
    let with = search_with_ranking_reranked(&params, &config, None, &wiring).expect("with");
    (without, with)
}

fn score_of(outcome: &RankingOutcome, doc: &str) -> f64 {
    let found = outcome
        .documents
        .iter()
        .find(|document| document.doc_id == doc);
    found.expect("the document").score
}

fn shown(outcome: &RankingOutcome) -> Vec<&str> {
    outcome.hits.iter().map(|hit| hit.doc_id.as_str()).collect()
}

/// SPEC-0010-R91: each document that the reranker read gets its score plus the
/// weighted probability, every other keeps its score, and the final score orders
/// them.
#[test]
fn the_reranker_adds_to_the_score() {
    let fake = Fake::new(20);
    let reranker = ByNumber::new(OutputActivation::Sigmoid, |id| (id % 3) as f32 / 2.0);
    let (without, with) = without_and_with(&fake, 0.5, &reranker);
    assert_eq!(with.documents.len(), 20);
    for (place, document) in without.documents.iter().enumerate() {
        let id: i64 = document.doc_id[1..].parse().unwrap();
        let expected = if place < READ {
            with_reranker(document.score, 0.5, (id % 3) as f64 / 2.0)
        } else {
            document.score
        };
        let found = score_of(&with, &document.doc_id);
        assert_eq!(found.to_bits(), expected.to_bits(), "{}", document.doc_id);
    }
    let scores: Vec<f64> = with
        .documents
        .iter()
        .map(|document| document.score)
        .collect();
    assert!(
        scores.windows(2).all(|pair| pair[0] >= pair[1]),
        "{scores:?}"
    );
    let order: Vec<&str> = with
        .documents
        .iter()
        .map(|document| document.doc_id.as_str())
        .collect();
    assert_eq!(shown(&with), order);
    assert_ne!(shown(&with), shown(&without));
    assert_eq!(with.score[0].emission, Emission::Reranked);
}

/// SPEC-0010-R91: the manifest says whether the model gave a probability or a
/// logit. A value that could be either is read as the manifest says.
#[test]
fn a_logit_becomes_a_probability() {
    let fake = Fake::new(20);
    for (activation, r) in [
        (OutputActivation::Sigmoid, 0.5),
        (OutputActivation::None, 1.0 / (1.0 + (-0.5_f64).exp())),
    ] {
        let reranker = ByNumber::new(activation, |_| 0.5);
        let (without, with) = without_and_with(&fake, 1.0, &reranker);
        let added = score_of(&with, "d0001") - score_of(&without, "d0001");
        assert!((added - r).abs() < 1e-6, "{activation:?}: {added}");
    }
}

/// SPEC-0010-R91: the read documents and the others are not mapped into two
/// ranges. A file without text is not read; it keeps its score and stays above
/// the read ones that got little, and one that got much passes it.
#[test]
fn a_document_outside_the_reranked_ones_can_stay_above() {
    let mut fake = Fake::new(20);
    fake.bare = true;
    let reranker = ByNumber::new(
        OutputActivation::None,
        |id| if id == 7 { 40.0 } else { -40.0 },
    );
    let (without, with) = without_and_with(&fake, 1.0, &reranker);
    assert_eq!(shown(&without)[0], "d1000");
    assert_eq!(shown(&with)[..2], ["d0007", "d1000"]);
    for doc in ["d1000", "d0001", "d0015"] {
        assert!(
            (score_of(&with, doc) - score_of(&without, doc)).abs() < 1e-12,
            "{doc}"
        );
    }
}

// SPEC-0002-R82, SPEC-0010-R84: the vector brings the usual difference of its
// model from the thread of the embedding to the score.
#[test]
fn the_usual_difference_of_the_model_reaches_the_score() {
    let fake = Fake::new(8);
    let config = RankingConfig::default();
    let scores = |outcome: RankingOutcome| -> Vec<(String, f64)> {
        outcome
            .hits
            .into_iter()
            .map(|hit| (hit.doc_id.clone(), hit.score))
            .collect()
    };
    // Far above the difference of the list, so that meaning counts less.
    let usual = Some(100.0);
    let vector = [1.0, 0.0];
    let params = SearchParameters {
        usual_difference: usual,
        ..fake.params(Some(&vector))
    };
    let blocking = scores(search_with_ranking(&params, &config, None).expect("search"));

    let progressive = scores(fake.progressive_with(&config, &mut Embeds(usual)).0);

    assert_eq!(progressive, blocking);
    assert_ne!(progressive, scores(fake.progressive(&config).0));
}
