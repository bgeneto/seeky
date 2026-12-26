//! An index that does not answer takes only its own hits away
//! (SPEC-0010-R77, ADR-0106 decision 3), with fake indexes that fail.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    ActiveModelDescriptor, BackendDescriptor, BooleanExpr, CancelToken, ChunkContext,
    CrossEncoderReranker, DegradeReason, Emission, FileId, FileSet, FilenameIndex, FilenameQuery,
    FilterSupport, Hydration, IndexError, IndexKind, InferError, LexicalAnswer, LexicalIndex,
    LexicalQuery, Metric, Modality, ModelRole, NameAnswer, NameHit, PassageId, Precision,
    ProviderKind, QueryVector, RankingConfig, RankingEvent, RerankConfig, RerankOptions,
    ResolvedFilter, Scored, StoreError, UnitFilter, UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::{
    DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, FirstStage, IndexState,
    ProgressiveOptions, QueryEnvironment, RankingError, RankingOutcome, RefinedHandoffSink,
    RefinedState, RerankWiring, SearchParameters, SnippetWiring, search_progressive,
    search_with_ranking,
};
use std::collections::BTreeSet;
use std::time::Instant;

/// What one fake index does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    /// Returns its two hits.
    Answer,
    /// Fails each search with a backend error of this code.
    Fail(i32),
    /// Cannot be opened: the snapshot says so.
    Closed,
    /// The generation does not have it.
    Absent,
    /// Cancels the search and fails.
    Cancel,
    /// Returns a score that is not a number.
    NotANumber,
}

struct Fake {
    descriptor: BackendDescriptor,
    space: VectorSpace,
    does: Does,
    token: CancelToken,
}

impl Fake {
    fn new(kind: IndexKind, does: Does, token: &CancelToken) -> Self {
        Self {
            descriptor: BackendDescriptor {
                kind,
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
            does,
            token: token.clone(),
        }
    }

    /// The two files of this index that the filter lets through.
    fn hits(&self, ids: [i64; 2], filter: UnitFilter<'_>) -> Result<Vec<(i64, f32)>, IndexError> {
        let failure = |code| IndexError::Backend {
            backend: "fake",
            code,
        };
        let score = match self.does {
            Does::Fail(code) => return Err(failure(code)),
            Does::Cancel => {
                self.token.cancel();
                return Err(failure(9));
            }
            Does::NotANumber => f32::NAN,
            Does::Answer => 1.0,
            Does::Closed | Does::Absent => unreachable!("never searched"),
        };
        Ok(ids
            .into_iter()
            .filter(|id| match filter {
                UnitFilter::Files(files) => files.contains(FileId(*id)),
                _ => true,
            })
            .zip([score, score / 2.0])
            .collect())
    }
}

/// Passage and file `id` are one thing: each file has one passage. The full
/// text holds 1 and 2, the names 2 and 3, the vectors 4 and 5.
const LEXICAL: [i64; 2] = [1, 2];
const NAMES: [i64; 2] = [2, 3];
const VECTORS: [i64; 2] = [4, 5];

impl LexicalIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        _query: &LexicalQuery,
        filter: UnitFilter<'_>,
        _limit: usize,
    ) -> Result<LexicalAnswer, IndexError> {
        let passages = self
            .hits(LEXICAL, filter)?
            .into_iter()
            .map(|(id, score)| Scored {
                unit: PassageId(id),
                score,
            })
            .collect();
        Ok(LexicalAnswer {
            passages,
            by_start: Vec::new(),
            evidence: None,
        })
    }

    fn matching_files(
        &self,
        _expr: &BooleanExpr,
        _filter: UnitFilter<'_>,
    ) -> Result<Option<FileSet>, IndexError> {
        self.hits(LEXICAL, UnitFilter::All)?;
        Ok(Some(FileSet::new(vec![FileId(1), FileId(2)])))
    }
}

impl FilenameIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        _query: &FilenameQuery,
        filter: UnitFilter<'_>,
        _limit: usize,
    ) -> Result<NameAnswer, IndexError> {
        Ok(self
            .hits(NAMES, filter)?
            .into_iter()
            .map(|(id, score)| NameHit {
                file: FileId(id),
                unit: UnitRef::Passage(PassageId(id)),
                score,
                every_word: false,
            })
            .collect::<Vec<_>>()
            .into())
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
        filter: UnitFilter<'_>,
        _limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
        Ok(self
            .hits(VECTORS, filter)?
            .into_iter()
            .map(|(id, score)| Scored {
                unit: UnitRef::Passage(PassageId(id)),
                score,
            })
            .collect())
    }
}

struct Texts;

impl Hydration for Texts {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(ids
            .iter()
            .map(|id| ChunkContext {
                unit: UnitRef::Passage(*id),
                doc_id: format!("d{}", id.0),
                title: format!("title {}", id.0),
                path: format!("corpus/{}.txt", id.0),
                ext: "txt".into(),
                text: format!("alpha beta passage {}", id.0),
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
            })
            .collect())
    }

    fn hydrate_files(&self, _files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        unreachable!("each file has a passage")
    }

    fn matching_files(&self, _filter: &ResolvedFilter) -> Result<FileSet, StoreError> {
        Ok(FileSet::default())
    }
}

/// The three fake indexes of one search.
struct Indexes {
    lexical: Fake,
    names: Fake,
    vectors: Fake,
    closed: StoreError,
    token: CancelToken,
}

impl Indexes {
    fn new(lexical: Does, names: Does, vectors: Does) -> Self {
        let token = CancelToken::new();
        Self {
            lexical: Fake::new(IndexKind::Lexical, lexical, &token),
            names: Fake::new(IndexKind::Filename, names, &token),
            vectors: Fake::new(IndexKind::Vector, vectors, &token),
            closed: StoreError::Index(IndexError::Unavailable {
                kind: IndexKind::Lexical,
            }),
            token,
        }
    }

    fn state<'a, I: ?Sized>(&'a self, does: Does, index: &'a I) -> IndexState<'a, I> {
        match does {
            Does::Closed => IndexState::Unavailable(&self.closed),
            Does::Absent => IndexState::Off,
            _ => IndexState::Ready(index),
        }
    }

    fn params<'a>(&'a self, query: &'a str, vector: Option<&'a [f32]>) -> SearchParameters<'a> {
        SearchParameters {
            query,
            typing: false,
            query_vector: vector,
            usual_difference: None,
            limit: 10,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: self.state(self.lexical.does, &self.lexical),
                filename: self.state(self.names.does, &self.names),
                vector: self.state(self.vectors.does, &self.vectors),
            },
            hydration: &Texts,
            dedupe_hydration: None,
            telemetry: false,
        }
    }

    /// One blocking search of `query` with a query vector.
    fn search(&self, query: &str) -> Result<RankingOutcome, RankingError> {
        search_with_ranking(
            &self.params(query, Some(&[1.0, 0.0])),
            &RankingConfig::default(),
            Some(&self.token),
        )
    }
}

fn found(outcome: &RankingOutcome) -> BTreeSet<i64> {
    outcome.hits.iter().map(|hit| hit.chunk_id).collect()
}

fn missing(events: &[RankingEvent], emission: Emission) -> Vec<DegradeReason> {
    events
        .iter()
        .filter_map(|event| match event {
            RankingEvent::Degraded {
                emission: owner,
                reason,
                ..
            } if *owner == emission => matches!(
                reason,
                DegradeReason::NoLexical | DegradeReason::NoNames | DegradeReason::NoVectors
            )
            .then_some(*reason),
            _ => None,
        })
        .collect()
}

fn set(ids: &[i64]) -> BTreeSet<i64> {
    ids.iter().copied().collect()
}

#[test]
fn one_index_that_fails_takes_only_its_own_hits_away() {
    use DegradeReason::{NoLexical, NoNames, NoVectors};
    for broken in [Does::Fail(1), Does::Closed] {
        for (indexes, hits, reason) in [
            (
                Indexes::new(broken, Does::Answer, Does::Answer),
                set(&[2, 3, 4, 5]),
                NoLexical,
            ),
            (
                Indexes::new(Does::Answer, broken, Does::Answer),
                set(&[1, 2, 4, 5]),
                NoNames,
            ),
            (
                Indexes::new(Does::Answer, Does::Answer, broken),
                set(&[1, 2, 3]),
                NoVectors,
            ),
        ] {
            let outcome = indexes.search("alpha").unwrap();
            assert_eq!(found(&outcome), hits, "{broken:?} {reason:?}");
            assert_eq!(missing(&outcome.events, Emission::Hybrid), [reason]);
        }
    }
}

#[test]
fn two_indexes_that_fail_leave_the_third() {
    for (indexes, hits) in [
        (
            Indexes::new(Does::Fail(1), Does::Closed, Does::Answer),
            set(&[4, 5]),
        ),
        (
            Indexes::new(Does::Closed, Does::Answer, Does::Fail(3)),
            set(&[2, 3]),
        ),
        (
            Indexes::new(Does::Answer, Does::Fail(2), Does::Closed),
            set(&[1, 2]),
        ),
    ] {
        let outcome = indexes.search("alpha").unwrap();
        assert_eq!(found(&outcome), hits);
        assert_eq!(missing(&outcome.events, Emission::Hybrid).len(), 2);
    }
}

#[test]
fn a_search_that_no_index_can_answer_fails_with_the_error_of_the_first() {
    let code_of = |indexes: Indexes| match indexes.search("alpha") {
        Err(RankingError::Index(IndexError::Backend { code, .. })) => code,
        other => panic!("{:?}", other.map(|outcome| found(&outcome))),
    };
    assert_eq!(
        code_of(Indexes::new(Does::Fail(1), Does::Fail(2), Does::Fail(3))),
        1
    );
    assert_eq!(
        code_of(Indexes::new(Does::Absent, Does::Fail(2), Does::Fail(3))),
        2
    );
    assert_eq!(
        code_of(Indexes::new(Does::Absent, Does::Absent, Does::Fail(3))),
        3
    );
    assert!(matches!(
        Indexes::new(Does::Closed, Does::Closed, Does::Closed).search("alpha"),
        Err(RankingError::Index(IndexError::Unavailable { .. }))
    ));
}

#[test]
fn a_search_that_asks_no_index_is_not_a_failure() {
    let outcome = Indexes::new(Does::Absent, Does::Absent, Does::Absent)
        .search("alpha")
        .unwrap();
    assert!(outcome.hits.is_empty());
    assert!(missing(&outcome.events, Emission::Hybrid).is_empty());
}

#[test]
fn a_retriever_of_depth_zero_is_not_missed() {
    let indexes = Indexes::new(Does::Answer, Does::Closed, Does::Closed);
    let mut config = RankingConfig::default();
    config.candidate.filename = 0;
    config.candidate.dense = 0;
    let outcome =
        search_with_ranking(&indexes.params("alpha", Some(&[1.0, 0.0])), &config, None).unwrap();
    assert_eq!(found(&outcome), set(&[1, 2]));
    assert!(missing(&outcome.events, Emission::Hybrid).is_empty());
}

#[test]
fn a_cancelled_search_stays_cancelled() {
    for indexes in [
        Indexes::new(Does::Cancel, Does::Answer, Does::Answer),
        Indexes::new(Does::Answer, Does::Answer, Does::Cancel),
        // No index is left to answer, and the cancellation still wins.
        Indexes::new(Does::Cancel, Does::Closed, Does::Absent),
    ] {
        assert!(matches!(
            indexes.search("alpha"),
            Err(RankingError::Cancelled)
        ));
    }
}

#[test]
fn a_score_that_is_not_finite_is_still_an_error() {
    for indexes in [
        Indexes::new(Does::NotANumber, Does::Answer, Does::Answer),
        Indexes::new(Does::Answer, Does::NotANumber, Does::Answer),
        Indexes::new(Does::Answer, Does::Answer, Does::NotANumber),
    ] {
        assert!(matches!(
            indexes.search("alpha"),
            Err(RankingError::NonFiniteScore { .. })
        ));
    }
}

/// What one progressive pass gave.
struct Pass {
    payloads: Vec<EmissionPayload>,
    handoffs: usize,
    outcome: Result<RankingOutcome, RankingError>,
}

struct Payloads(Vec<EmissionPayload>);

impl EmissionObserver for Payloads {
    fn emit(&mut self, payload: EmissionPayload) -> bool {
        self.0.push(payload);
        true
    }
}

struct Handoffs(usize);

impl RefinedHandoffSink for Handoffs {
    fn publish(&mut self, _state: RefinedState) {
        self.0 += 1;
    }
}

struct Embeds;

impl DenseQuerySource for Embeds {
    fn dense_query(&mut self) -> Option<DenseQuery> {
        Some(DenseQuery {
            vector: vec![1.0, 0.0],
            timing: None,
            usual_difference: None,
        })
    }
}

fn progressive(
    indexes: &Indexes,
    query: &str,
    config: &RankingConfig,
    reranker: Option<&dyn CrossEncoderReranker>,
) -> Pass {
    let mut observer = Payloads(Vec::new());
    let mut handoffs = Handoffs(0);
    let mut dense = Embeds;
    let outcome = search_progressive(
        &indexes.params(query, None),
        config,
        Some(&indexes.token),
        &QueryEnvironment::default(),
        &RerankWiring {
            reranker,
            cache: None,
            per_pair_ms: None,
            clock: None,
            cost_sink: None,
        },
        &SnippetWiring::none(),
        &mut ProgressiveOptions {
            observer: &mut observer,
            dense: &mut dense,
            stop_after: None,
            started: Instant::now(),
            handoff: Some(&mut handoffs),
        },
    );
    Pass {
        payloads: observer.0,
        handoffs: handoffs.0,
        outcome,
    }
}

struct EqualReranker(ActiveModelDescriptor);

impl EqualReranker {
    fn new() -> Self {
        Self(ActiveModelDescriptor {
            role: ModelRole::Rerank,
            id: "rerank/fake/v1".into(),
            revision: "r1".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fp32-cpu".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: None,
            space_id: None,
            parity_group: None,
            tokenizer_revision: Some("tok-v1".into()),
            preprocessing: "fake".into(),
            sha256: "b".repeat(64),
        })
    }
}

impl CrossEncoderReranker for EqualReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        Ok(vec![0.5; passages.len()])
    }
}

#[test]
fn an_index_that_fails_in_the_second_search_of_a_session_is_said_from_there_on() {
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            latency_budget_ms: Some(60_000),
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let reranker = EqualReranker::new();
    for broken in [Does::Fail(3), Does::Closed] {
        let indexes = Indexes::new(Does::Answer, Does::Answer, broken);
        let pass = progressive(&indexes, "alpha", &config, Some(&reranker));
        let emissions: Vec<Emission> = pass.payloads.iter().map(|p| p.emission).collect();
        assert_eq!(
            emissions,
            [
                Emission::Instant,
                Emission::Hybrid,
                Emission::Refined,
                Emission::Reranked
            ]
        );
        for payload in &pass.payloads {
            let expected: &[DegradeReason] = if payload.emission == Emission::Instant {
                &[]
            } else {
                &[DegradeReason::NoVectors]
            };
            assert_eq!(
                missing(&payload.events, payload.emission),
                expected,
                "{:?}",
                payload.emission
            );
            assert!(!payload.semantic_used);
        }
        assert_eq!(found(&pass.outcome.unwrap()), set(&[1, 2, 3]));
    }
}

#[test]
fn a_session_with_no_answer_at_all_gives_no_list() {
    let indexes = Indexes::new(Does::Fail(1), Does::Closed, Does::Closed);
    let pass = progressive(&indexes, "alpha", &RankingConfig::default(), None);
    assert!(pass.payloads.is_empty());
    assert!(matches!(pass.outcome, Err(RankingError::Index(_))));

    // While the vectors can still answer, the Instant list is empty and says
    // what it lacks.
    let indexes = Indexes::new(Does::Fail(1), Does::Closed, Does::Answer);
    let pass = progressive(&indexes, "alpha", &RankingConfig::default(), None);
    assert!(pass.payloads[0].hits.is_empty());
    assert_eq!(found(&pass.outcome.unwrap()), set(&[4, 5]));

    // Vectors that fail then leave nothing.
    let indexes = Indexes::new(Does::Fail(1), Does::Closed, Does::Fail(3));
    let pass = progressive(&indexes, "alpha", &RankingConfig::default(), None);
    assert!(matches!(pass.outcome, Err(RankingError::Index(_))));
}

#[test]
fn an_exact_query_whose_set_cannot_be_read_is_empty() {
    for (lexical, names, vectors) in [
        (Does::Fail(1), Does::Answer, Does::Answer),
        (Does::Closed, Does::Answer, Does::Answer),
        // The vectors are there, and an empty set gives them nothing to do.
        (Does::Closed, Does::Closed, Does::Answer),
    ] {
        for query in ["\"alpha beta\"", "+alpha", "alpha -gamma", "alpha AND beta"] {
            let indexes = Indexes::new(lexical, names, vectors);
            let outcome = indexes.search(query).unwrap();
            assert!(outcome.hits.is_empty(), "{query} {lexical:?}");
            let pass = progressive(
                &Indexes::new(lexical, names, vectors),
                query,
                &RankingConfig::default(),
                None,
            );
            for payload in &pass.payloads {
                assert!(payload.hits.is_empty(), "{query} {:?}", payload.emission);
                assert!(
                    missing(&payload.events, payload.emission).contains(&DegradeReason::NoLexical),
                    "{query} {:?}",
                    payload.emission
                );
            }
            pass.outcome.unwrap();
        }
    }
    // With the full text there, the same query finds its set.
    let outcome = Indexes::new(Does::Answer, Does::Answer, Does::Answer)
        .search("+alpha")
        .unwrap();
    assert_eq!(found(&outcome), set(&[1, 2]));
}

/// The store of these tests knows no file for any filter.
#[test]
fn a_filter_that_no_file_passes_needs_no_index() {
    for does in [Does::Answer, Does::Closed] {
        let outcome = Indexes::new(does, does, does)
            .search("ext:pdf alpha")
            .unwrap();
        assert!(outcome.hits.is_empty(), "{does:?}");
        assert!(missing(&outcome.events, Emission::Hybrid).is_empty());
    }
}

#[test]
fn a_list_that_lacks_an_index_is_not_kept_for_the_next_search() {
    let config = RankingConfig::default();
    let healthy = Indexes::new(Does::Answer, Does::Answer, Does::Answer);
    assert_eq!(progressive(&healthy, "alpha", &config, None).handoffs, 1);
    for (lexical, names, vectors) in [
        (Does::Fail(1), Does::Answer, Does::Answer),
        (Does::Answer, Does::Closed, Does::Answer),
        (Does::Answer, Does::Answer, Does::Fail(3)),
    ] {
        let indexes = Indexes::new(lexical, names, vectors);
        assert_eq!(progressive(&indexes, "alpha", &config, None).handoffs, 0);
    }
}

#[test]
fn consensus_counts_only_the_indexes_that_answered() {
    // Passage 2 is in the full text and in the names.
    let consensus = |indexes: Indexes| {
        let outcome = indexes.search("alpha").unwrap();
        outcome
            .diagnostics()
            .signals
            .iter()
            .find(|(document, _)| document == "d2")
            .map(|(_, signals)| signals.consensus)
            .unwrap()
    };
    let healthy = consensus(Indexes::new(Does::Answer, Does::Answer, Does::Answer));
    assert!((healthy - 2.0 / 3.0).abs() < 1e-6, "{healthy}");
    let without = consensus(Indexes::new(Does::Answer, Does::Answer, Does::Closed));
    assert!((without - 1.0).abs() < 1e-6, "{without}");
}
