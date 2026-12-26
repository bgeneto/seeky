//! Retrieval orchestration over the SPEC-0006 traits (SPEC-0010 §4.1).
//!
//! The stage is a pure function of the snapshot's backends, the analysis, and
//! the configured depths. It never reads SQLite, a model, or the clock except to
//! stamp its own duration, and it polls cancellation between retriever calls
//! (R11).

mod availability;
pub mod dense;
pub mod filename;
pub mod lexical;

pub use availability::{IndexState, Unanswered};

use crate::RankingError;
use seeky_core::{
    CancelToken, ChannelId, LengthConfig, Modality, NameEvidence, NameHit, PassageId,
    RankingCandidateDepths, RankingTag, RetrieverKind, StoreError, TextEvidence, UnitRef,
};
use std::sync::Arc;
use std::time::Instant;

/// The first-stage backends of one read snapshot (SPEC-0006 §4.4).
///
/// An index that the channel does not have is [`IndexState::Off`], and one that
/// is there and cannot serve is [`IndexState::Unavailable`]. `seeky-search`
/// never names a store type for retrieval (R20).
#[derive(Clone, Copy)]
pub struct FirstStage<'a> {
    /// Lexical backend.
    pub lexical: IndexState<'a, dyn seeky_core::LexicalIndex + 'a>,
    /// Filename backend.
    pub filename: IndexState<'a, dyn seeky_core::FilenameIndex + 'a>,
    /// Dense backend of the query vector's modality.
    pub vector: IndexState<'a, dyn seeky_core::VectorIndex + 'a>,
}

/// One tagged first-stage ranking plus the raw scores needed by the challenger
/// fusion strategies (§5.3).
#[derive(Clone, Debug, PartialEq)]
pub struct FusionRanking {
    /// Retriever, channel, and modality of the ranking.
    pub tag: RankingTag,
    /// Units in rank order, best first.
    pub units: Vec<UnitRef>,
    /// Parallel raw scores; empty when only ranks are available.
    pub scores: Vec<f32>,
    /// The units of this ranking whose name holds every word of the query
    /// (SPEC-0006-R72). Only the ranking of the names fills it.
    pub every_word: Vec<UnitRef>,
}

impl FusionRanking {
    /// A text ranking of passages under the given retriever.
    fn text(retriever: RetrieverKind, hits: &[seeky_core::Scored<PassageId>]) -> Self {
        Self {
            tag: RankingTag {
                retriever,
                channel: ChannelId::text(),
                modality: Modality::Text,
            },
            units: hits.iter().map(|hit| UnitRef::Passage(hit.unit)).collect(),
            scores: hits.iter().map(|hit| hit.score).collect(),
            every_word: Vec::new(),
        }
    }

    /// The ranking of the filename index.
    fn names(hits: &[NameHit]) -> Self {
        Self {
            tag: RankingTag {
                retriever: RetrieverKind::Filename,
                channel: ChannelId::text(),
                modality: Modality::Text,
            },
            units: hits.iter().map(|hit| hit.unit).collect(),
            scores: hits.iter().map(|hit| hit.score).collect(),
            every_word: hits
                .iter()
                .filter(|hit| hit.every_word)
                .map(|hit| hit.unit)
                .collect(),
        }
    }
}

/// One stage's wall-clock duration, stamped for the v1.1 telemetry mapping
/// (§4.5).
#[derive(Clone, Copy, Debug, Default)]
pub struct RetrievalTimings {
    /// Lexical retrieval.
    pub lexical_ns: u64,
    /// Dense retrieval; `None` when the dense stage did not run.
    pub dense_ns: Option<u64>,
    /// Filename retrieval.
    pub filename_ns: u64,
}

/// Everything one retrieval pass produced.
#[derive(Clone, Debug)]
pub struct Retrieval {
    /// Rankings in the fixed fusion order filename, lexical, dense (§5.3).
    pub rankings: Vec<FusionRanking>,
    /// Lexical units, in backend rank order.
    pub lexical: Vec<UnitRef>,
    /// For each concept of the query, whether the full text searched its start
    /// (SPEC-0006-R74). Empty when it was not asked or did not answer.
    pub by_start: Vec<bool>,
    /// Dense units, in backend rank order.
    pub dense: Vec<UnitRef>,
    /// Filename units, one for each file hit, in backend rank order.
    pub filename: Vec<UnitRef>,
    /// True when an enabled retriever returned exactly its requested depth.
    pub candidate_cap_reached: bool,
    /// Stage durations for the v1.1 telemetry records.
    pub timings: RetrievalTimings,
    /// The enabled indexes that did not answer (R77). Their rankings are empty.
    pub unanswered: Unanswered,
    /// Whether any enabled retriever answered.
    pub answered: bool,
    /// What the two word indexes kept of the search, for the score. The pass
    /// takes it out at once: it can hold a read transaction.
    pub evidence: SourceEvidence,
}

/// The counts that the two word indexes can give of any candidate (R84).
#[derive(Clone, Default)]
pub struct SourceEvidence {
    /// Of the full text; `None` when it did not answer or cannot give them.
    pub text: Option<Arc<dyn TextEvidence>>,
    /// Of the names; `None` when they did not answer or cannot give them.
    pub names: Option<Arc<dyn NameEvidence>>,
}

/// Only which of the two are there (SPEC-0017).
impl std::fmt::Debug for SourceEvidence {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SourceEvidence")
            .field("text", &self.text.is_some())
            .field("names", &self.names.is_some())
            .finish()
    }
}

/// Inputs of one retrieval pass.
pub struct RetrievalRequest<'a> {
    /// Analyzed query.
    pub analysis: &'a seeky_core::QueryAnalysis,
    /// Query embedding when the semantic channel runs.
    pub query_vector: Option<&'a [f32]>,
    /// Effective per-retriever depths (dense already zeroed without a vector).
    pub depths: RankingCandidateDepths,
    /// First-stage backends of the snapshot.
    pub first_stage: FirstStage<'a>,
    /// Hydration seam of the dense retriever's length calibration.
    pub hydration: &'a dyn seeky_core::Hydration,
    /// Length configuration of the pass (WP-4.6): the dense bucket calibration
    /// and its gate (R35).
    pub length: &'a LengthConfig,
    /// Scoring mode forwarded to the filename backend (SPEC-0006-R23, R57).
    pub filename_scoring: seeky_core::FilenameScoring,
    /// Identifier lexical clause mode (SPEC-0010-R70).
    pub identifier_context: seeky_core::IdentifierContext,
    /// The score of R85 orders the results, so the two word indexes cut at
    /// their depth with more codes of the query first (R88).
    pub codes_first: bool,
    /// The full text keeps every word, also one that a limit of ADR-0070 or
    /// ADR-0104 leaves out. For a measurement only.
    pub every_word: bool,
    /// Unit restriction derived from the request filter.
    pub unit_filter: seeky_core::UnitFilter<'a>,
}

/// Run the retrievers in their v1 order and build the ranked lists to fuse.
///
/// The two Instant retrievers are independent, so on a query where both are
/// enabled they run concurrently, each on its own pooled reader, and their
/// results join in the fixed v1 order (filename, lexical, dense). Neither
/// retriever can observe the other's state, so every order, score, and
/// tie-break is exactly the sequential result's (§5.3, R41). The dense channel
/// of the Hybrid stage runs after them, as before.
///
/// # Errors
///
/// [`RankingError::Cancelled`] when the token is set, a typed index failure, or
/// [`RankingError::NonFiniteScore`] when a backend violates its contract.
pub fn retrieve(
    request: &RetrievalRequest<'_>,
    cancel: Option<&CancelToken>,
) -> Result<Retrieval, RankingError> {
    poll(cancel)?;
    let lexical_index = request.first_stage.lexical.ready();
    let filename_index = request.first_stage.filename.ready();
    let analysis = request.analysis;
    let unit_filter = request.unit_filter;
    let length = request.length;
    let lexical_depth = request.depths.lexical;
    let filename_depth = request.depths.filename;
    let filename_scoring = request.filename_scoring;
    let identifier_context = request.identifier_context;
    let codes_first = request.codes_first;
    let modes = lexical::LexicalModes {
        codes_first,
        every_word: request.every_word,
    };
    let both_enabled = lexical_depth > 0
        && lexical_index.is_some()
        && filename_depth > 0
        && filename_index.is_some();
    let (lexical_run, filename_run) = if both_enabled {
        // One stage, two readers: the Instant retrievers share no state, so
        // they run concurrently and join before anything reads their output.
        std::thread::scope(|scope| {
            let lexical_thread = scope.spawn(|| {
                timed(|| {
                    lexical::retrieve(
                        lexical_index,
                        analysis,
                        lexical_depth,
                        identifier_context,
                        modes,
                        unit_filter,
                        length,
                    )
                })
            });
            let filename_thread = scope.spawn(|| {
                timed(|| {
                    filename::search(
                        filename_index,
                        analysis,
                        filename_depth,
                        filename_scoring,
                        codes_first,
                        unit_filter,
                    )
                })
            });
            (join(lexical_thread), join(filename_thread))
        })
    } else {
        // One retriever is disabled or absent: a thread would only add
        // latency, so the enabled one runs here.
        (
            timed(|| {
                lexical::retrieve(
                    lexical_index,
                    analysis,
                    lexical_depth,
                    identifier_context,
                    modes,
                    unit_filter,
                    length,
                )
            }),
            timed(|| {
                filename::search(
                    filename_index,
                    analysis,
                    filename_depth,
                    filename_scoring,
                    codes_first,
                    unit_filter,
                )
            }),
        )
    };
    let (lexical, lexical_ns) = lexical_run;
    let (filename, filename_ns) = filename_run;

    poll(cancel)?;
    let started = Instant::now();
    let dense_ran = request.query_vector.is_some();
    let dense = dense::retrieve(
        request.first_stage.vector.ready(),
        request.query_vector,
        request.depths.dense,
        request.unit_filter,
        request.hydration,
        request.length,
    );
    let dense_ns = dense_ran.then(|| elapsed_ns(started));
    // A cancelled search stops here, before anything is said of its indexes.
    poll(cancel)?;

    let mut unanswered = Unanswered::default();
    let first_stage = request.first_stage;
    let depths = request.depths;
    let states = [
        (
            RetrieverKind::Lexical,
            depths.lexical,
            unavailable(first_stage.lexical),
        ),
        (
            RetrieverKind::Filename,
            depths.filename,
            unavailable(first_stage.filename),
        ),
        (
            RetrieverKind::Dense,
            depths.dense,
            unavailable(first_stage.vector),
        ),
    ];
    for (retriever, depth, cause) in states {
        if let Some(cause) = cause
            && depth > 0
        {
            unanswered.record(retriever, cause);
        }
    }
    // The lexical failure keeps its v1 precedence over a filename one.
    let mut by_start = Vec::new();
    let mut evidence = SourceEvidence::default();
    let lexical = lexical.map(|answer| {
        by_start = answer.by_start;
        evidence.text = answer.evidence;
        answer.passages
    });
    let lexical = unanswered.settle(RetrieverKind::Lexical, lexical)?;
    let filename = filename.map(|answer| {
        evidence.names = answer.evidence;
        answer.files
    });
    let filename = unanswered.settle(RetrieverKind::Filename, filename)?;
    let dense = unanswered.settle(RetrieverKind::Dense, dense)?;

    let answered = (lexical_index.is_some()
        && depths.lexical > 0
        && !unanswered.contains(RetrieverKind::Lexical))
        || (filename_index.is_some()
            && depths.filename > 0
            && !unanswered.contains(RetrieverKind::Filename))
        || (first_stage.vector.ready().is_some()
            && dense_ran
            && depths.dense > 0
            && !unanswered.contains(RetrieverKind::Dense));

    let candidate_cap_reached = cap_reached(
        &request.depths,
        request.query_vector,
        lexical.len(),
        dense.len(),
        filename.len(),
    );

    let filename = FusionRanking::names(&filename);
    let lexical = FusionRanking::text(RetrieverKind::Lexical, &lexical);
    let rankings = vec![
        filename,
        lexical,
        FusionRanking {
            tag: RankingTag {
                retriever: RetrieverKind::Dense,
                channel: ChannelId::text(),
                modality: Modality::Text,
            },
            units: dense.iter().map(|hit| hit.unit).collect(),
            scores: dense.iter().map(|hit| hit.score).collect(),
            every_word: Vec::new(),
        },
    ];

    Ok(Retrieval {
        lexical: rankings[1].units.clone(),
        by_start,
        dense: rankings[2].units.clone(),
        filename: rankings[0].units.clone(),
        rankings,
        candidate_cap_reached,
        timings: RetrievalTimings {
            lexical_ns,
            dense_ns,
            filename_ns,
        },
        unanswered,
        answered,
        evidence,
    })
}

/// The cause of an index that has to answer and cannot.
fn unavailable<'a, I: ?Sized>(index: IndexState<'a, I>) -> Option<&'a StoreError> {
    match index {
        IndexState::Unavailable(cause) => Some(cause),
        IndexState::Off | IndexState::Ready(_) => None,
    }
}

/// One retriever's result with its own wall-clock duration.
fn timed<T>(run: impl FnOnce() -> Result<T, RankingError>) -> (Result<T, RankingError>, u64) {
    let started = Instant::now();
    let result = run();
    (result, elapsed_ns(started))
}

/// Joins one retriever thread, resuming a panic on the calling thread so the
/// session's panic boundary still sees it.
fn join<T>(handle: std::thread::ScopedJoinHandle<'_, (T, u64)>) -> (T, u64) {
    match handle.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Poll cancellation at a stage boundary (R11).
pub(crate) fn poll(cancel: Option<&CancelToken>) -> Result<(), RankingError> {
    match cancel {
        Some(token) if token.is_cancelled() => Err(RankingError::Cancelled),
        _ => Ok(()),
    }
}

/// Monotonic duration in nanoseconds, saturating for the event record.
pub(crate) fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
}

fn cap_reached(
    depths: &RankingCandidateDepths,
    query_vector: Option<&[f32]>,
    lexical_len: usize,
    dense_len: usize,
    filename_len: usize,
) -> bool {
    let lexical_capped = depths.lexical > 0 && lexical_len == depths.lexical;
    let dense_capped = query_vector.is_some() && depths.dense > 0 && dense_len == depths.dense;
    let filename_capped = depths.filename > 0 && filename_len == depths.filename;
    lexical_capped || dense_capped || filename_capped
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{
        BackendDescriptor, ChunkContext, FileId, FilenameIndex, FilenameQuery, Hydration,
        IndexError, IndexKind, LengthBucket, LengthConfig, LexicalAnswer, LexicalIndex,
        LexicalQuery, Modality, NameAnswer, NameHit, Scored, StoreError, UnitFilter, UnitRef,
        VectorIndex, VectorSpace,
    };
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant as StdInstant;

    const SPACE: &str = "fake-space";

    fn descriptor(kind: IndexKind) -> BackendDescriptor {
        BackendDescriptor {
            kind,
            backend: "fake",
            backend_version: 1,
            build_key: "bk".into(),
            supports_pushdown: false,
        }
    }

    fn analysis() -> seeky_core::QueryAnalysis {
        seeky_core::QueryAnalysis {
            normalized: "alpha".into(),
            semantic_text: "alpha".into(),
            concepts: seeky_core::LexicalQuery::of_words("alpha", seeky_core::WordStart::Never)
                .concepts,
            function_words: Vec::new(),
            phrases: Vec::new(),
            boolean: None,
            filename_like: false,
            filters: None,
            filter_syntax: Vec::new(),
            typed_filters: Vec::new(),
            class: seeky_core::QueryClass::Conceptual,
            stage_budget: seeky_core::StageBudget::full(),
            rules: Vec::new(),
        }
    }

    /// Returns passage 1 (10 tokens, score 4.0) then passage 2 (300 tokens,
    /// score 5.0) and records the order it returned them in.
    struct FakeVector {
        descriptor: BackendDescriptor,
        space: VectorSpace,
        returned: Mutex<Vec<i64>>,
    }

    impl VectorIndex for FakeVector {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn space(&self) -> &VectorSpace {
            &self.space
        }

        fn search(
            &self,
            _query: &seeky_core::QueryVector<'_>,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
            let hits = vec![
                Scored {
                    unit: UnitRef::Passage(PassageId(2)),
                    score: 5.0,
                },
                Scored {
                    unit: UnitRef::Passage(PassageId(1)),
                    score: 4.0,
                },
            ];
            *self
                .returned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                hits.iter().map(|hit| hit.unit.id()).collect();
            Ok(hits)
        }
    }

    struct FakeLexical {
        descriptor: BackendDescriptor,
    }

    impl LexicalIndex for FakeLexical {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &seeky_core::LexicalQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<LexicalAnswer, IndexError> {
            Ok(LexicalAnswer {
                by_start: Vec::new(),
                evidence: None,
                passages: vec![
                    Scored {
                        unit: PassageId(3),
                        score: 9.0,
                    },
                    Scored {
                        unit: PassageId(1),
                        score: 7.0,
                    },
                ],
            })
        }
    }

    struct FakeFilename {
        descriptor: BackendDescriptor,
    }

    impl FilenameIndex for FakeFilename {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &seeky_core::FilenameQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<NameAnswer, IndexError> {
            Ok(name_hits(&[(4, 2.0), (1, 1.0)]).into())
        }
    }

    /// Hits of files whose first passage has the ID of the file.
    fn name_hits(files: &[(i64, f32)]) -> Vec<NameHit> {
        files
            .iter()
            .map(|&(file, score)| NameHit {
                file: FileId(file),
                unit: UnitRef::Passage(PassageId(file)),
                score,
                every_word: false,
            })
            .collect()
    }

    struct TokenHydration;

    impl Hydration for TokenHydration {
        fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
            Ok(ids
                .iter()
                .map(|id| {
                    let tokens = if id.0 == 1 { 10 } else { 300 };
                    ChunkContext {
                        unit: UnitRef::Passage(*id),
                        doc_id: "doc".into(),
                        title: "doc".into(),
                        path: "C:/corpus/doc.txt".into(),
                        ext: "txt".into(),
                        text: std::iter::repeat_n("word", tokens)
                            .collect::<Vec<_>>()
                            .join(" "),
                        page: None,
                        start: 0,
                        end: 0,
                        size: 100,
                        modified_ns: 1_000,
                        modality: Modality::Text,
                        partial: false,
                        partial_reason: None,
                        locator: None,
                        doc_context: None,
                    }
                })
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

    fn length() -> LengthConfig {
        LengthConfig {
            dense_min_tokens: Some(1),
            buckets: vec![
                LengthBucket {
                    tokens: 32,
                    factor: 2.0,
                },
                LengthBucket {
                    tokens: 4_096,
                    factor: 1.0,
                },
            ],
            ..LengthConfig::default()
        }
    }

    #[test]
    fn dense_calibration_precedes_ranking_and_spares_the_other_retrievers() {
        // SPEC-0010-R35: the factor is applied to the raw dense score before the
        // ranking fusion consumes is formed (so the order flips), and lexical and
        // filename scores are never rescaled by it.
        let vector = FakeVector {
            descriptor: descriptor(IndexKind::Vector),
            space: VectorSpace {
                space_key: SPACE.into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: 2,
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            },
            returned: Mutex::new(Vec::new()),
        };
        let lexical = FakeLexical {
            descriptor: descriptor(IndexKind::Lexical),
        };
        let filename = FakeFilename {
            descriptor: descriptor(IndexKind::Filename),
        };
        let hydration = TokenHydration;
        let query_vector = [1.0_f32, 0.0];
        let analysis = analysis();
        let length = length();
        let request = RetrievalRequest {
            analysis: &analysis,
            query_vector: Some(&query_vector),
            depths: RankingCandidateDepths {
                filename: 10,
                lexical: 10,
                dense: 10,
                visual: 0,
            },
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Ready(&vector),
            },
            hydration: &hydration,
            length: &length,
            filename_scoring: seeky_core::FilenameScoring::Substring,
            identifier_context: seeky_core::IdentifierContext::Required,
            codes_first: false,
            every_word: false,
            unit_filter: UnitFilter::All,
        };
        let retrieval = retrieve(&request, None).expect("retrieval");
        // The backend returned long, short; the calibrated ranking is short first.
        assert_eq!(
            *vector
                .returned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            vec![2, 1]
        );
        assert_eq!(
            retrieval.dense,
            vec![
                UnitRef::Passage(PassageId(1)),
                UnitRef::Passage(PassageId(2))
            ]
        );
        // The dense ranking's raw scores are the calibrated ones, but the other
        // two rankings keep exactly the scores their backends returned.
        let dense = retrieval
            .rankings
            .iter()
            .find(|ranking| ranking.tag.retriever == RetrieverKind::Dense)
            .expect("dense ranking");
        assert_eq!(dense.scores, vec![8.0, 5.0]);
        let lexical_ranking = retrieval
            .rankings
            .iter()
            .find(|ranking| ranking.tag.retriever == RetrieverKind::Lexical)
            .expect("lexical ranking");
        assert_eq!(lexical_ranking.scores, vec![9.0, 7.0]);
        let filename_ranking = retrieval
            .rankings
            .iter()
            .find(|ranking| ranking.tag.retriever == RetrieverKind::Filename)
            .expect("filename ranking");
        assert_eq!(filename_ranking.scores, vec![2.0, 1.0]);
        assert_eq!(
            retrieval.lexical,
            vec![
                UnitRef::Passage(PassageId(3)),
                UnitRef::Passage(PassageId(1))
            ]
        );
        assert_eq!(
            retrieval.filename,
            vec![
                UnitRef::Passage(PassageId(4)),
                UnitRef::Passage(PassageId(1))
            ]
        );
    }

    #[test]
    fn dense_calibration_is_off_without_the_gate() {
        // SPEC-0010-R38: an unset `dense_min_tokens` leaves the backend ranking
        // and its raw scores untouched even when the bucket table is not neutral.
        let vector = FakeVector {
            descriptor: descriptor(IndexKind::Vector),
            space: VectorSpace {
                space_key: SPACE.into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: 2,
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            },
            returned: Mutex::new(Vec::new()),
        };
        let lexical = FakeLexical {
            descriptor: descriptor(IndexKind::Lexical),
        };
        let filename = FakeFilename {
            descriptor: descriptor(IndexKind::Filename),
        };
        let hydration = TokenHydration;
        let query_vector = [1.0_f32, 0.0];
        let analysis = analysis();
        let mut length = length();
        length.dense_min_tokens = None;
        let request = RetrievalRequest {
            analysis: &analysis,
            query_vector: Some(&query_vector),
            depths: RankingCandidateDepths {
                filename: 10,
                lexical: 10,
                dense: 10,
                visual: 0,
            },
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Ready(&vector),
            },
            hydration: &hydration,
            length: &length,
            filename_scoring: seeky_core::FilenameScoring::Substring,
            identifier_context: seeky_core::IdentifierContext::Required,
            codes_first: false,
            every_word: false,
            unit_filter: UnitFilter::All,
        };
        let retrieval = retrieve(&request, None).expect("retrieval");
        assert_eq!(
            retrieval.dense,
            vec![
                UnitRef::Passage(PassageId(2)),
                UnitRef::Passage(PassageId(1))
            ]
        );
        let dense = retrieval
            .rankings
            .iter()
            .find(|ranking| ranking.tag.retriever == RetrieverKind::Dense)
            .expect("dense ranking");
        assert_eq!(dense.scores, vec![5.0, 4.0]);
    }

    /// Records the largest number of retriever bodies that were inside their
    /// search call at the same time.
    ///
    /// Each caller stays inside until the peer joins it or the deadline ends, so
    /// the peak is exactly 2 for a concurrent pass and 1 for a sequential one.
    /// No wall-clock assertion is made; the peak is an observable of the calls
    /// themselves.
    #[derive(Default)]
    struct Rendezvous {
        inside: AtomicUsize,
        peak: AtomicUsize,
    }

    impl Rendezvous {
        fn meet(&self) {
            let entered = self.inside.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(entered, Ordering::SeqCst);
            let deadline = StdInstant::now() + MEET_DEADLINE;
            while StdInstant::now() < deadline && self.peak.load(Ordering::SeqCst) < 2 {
                std::thread::yield_now();
            }
            self.inside.fetch_sub(1, Ordering::SeqCst);
        }

        fn peak(&self) -> usize {
            self.peak.load(Ordering::SeqCst)
        }
    }

    /// Ample for two spawned threads to overlap; a sequential pass runs out.
    const MEET_DEADLINE: std::time::Duration = std::time::Duration::from_millis(500);

    /// Lexical hits with a repeated score, recording whether it met its peer.
    struct MeetingLexical<'a> {
        descriptor: BackendDescriptor,
        rendezvous: &'a Rendezvous,
    }

    impl LexicalIndex for MeetingLexical<'_> {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &LexicalQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<LexicalAnswer, IndexError> {
            self.rendezvous.meet();
            Ok(LexicalAnswer {
                by_start: Vec::new(),
                evidence: None,
                passages: vec![
                    Scored {
                        unit: PassageId(3),
                        score: 9.0,
                    },
                    Scored {
                        unit: PassageId(1),
                        score: 9.0,
                    },
                ],
            })
        }
    }

    /// Filename hits that also surface passage 1, so both retrievers produce
    /// candidates for the same unit.
    struct MeetingFilename<'a> {
        descriptor: BackendDescriptor,
        rendezvous: &'a Rendezvous,
    }

    impl FilenameIndex for MeetingFilename<'_> {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &FilenameQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<NameAnswer, IndexError> {
            self.rendezvous.meet();
            Ok(name_hits(&[(1, 2.0), (2, 2.0)]).into())
        }
    }

    /// The lexical hits without a meeting point, for the reference.
    struct PlainLexical {
        descriptor: BackendDescriptor,
    }

    impl LexicalIndex for PlainLexical {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &LexicalQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<LexicalAnswer, IndexError> {
            Ok(LexicalAnswer {
                by_start: Vec::new(),
                evidence: None,
                passages: vec![
                    Scored {
                        unit: PassageId(3),
                        score: 9.0,
                    },
                    Scored {
                        unit: PassageId(1),
                        score: 9.0,
                    },
                ],
            })
        }
    }

    /// The filename hits without a meeting point, for the reference.
    struct PlainFilename {
        descriptor: BackendDescriptor,
    }

    impl FilenameIndex for PlainFilename {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &FilenameQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<NameAnswer, IndexError> {
            Ok(name_hits(&[(1, 2.0), (2, 2.0)]).into())
        }
    }

    /// SPEC-0010-R41, S3.3: the Instant retrievers run concurrently and their
    /// joined result is exactly the sequential result.
    #[test]
    fn instant_retrieval_runs_lexical_and_filename_in_parallel_and_preserves_order() {
        let analysis = analysis();
        let length = LengthConfig::default();
        let depths = RankingCandidateDepths {
            filename: 10,
            lexical: 10,
            dense: 0,
            visual: 0,
        };
        let hydration = TokenHydration;

        // Reference: each retriever runs alone, in the v1 order.
        let reference_lexical = PlainLexical {
            descriptor: descriptor(IndexKind::Lexical),
        };
        let reference_filename = PlainFilename {
            descriptor: descriptor(IndexKind::Filename),
        };
        let expected_lexical = lexical::retrieve(
            Some(&reference_lexical),
            &analysis,
            depths.lexical,
            seeky_core::IdentifierContext::Required,
            lexical::LexicalModes::default(),
            UnitFilter::All,
            &length,
        )
        .expect("reference lexical")
        .passages;
        let expected_filename = filename::search(
            Some(&reference_filename),
            &analysis,
            depths.filename,
            seeky_core::FilenameScoring::Substring,
            false,
            UnitFilter::All,
        )
        .expect("reference filename")
        .files;

        // One pass where each retriever waits for the other.
        let rendezvous = Rendezvous::default();
        let lexical = MeetingLexical {
            descriptor: descriptor(IndexKind::Lexical),
            rendezvous: &rendezvous,
        };
        let filename = MeetingFilename {
            descriptor: descriptor(IndexKind::Filename),
            rendezvous: &rendezvous,
        };
        let request = RetrievalRequest {
            analysis: &analysis,
            query_vector: None,
            depths,
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
            },
            hydration: &hydration,
            length: &length,
            filename_scoring: seeky_core::FilenameScoring::Substring,
            identifier_context: seeky_core::IdentifierContext::Required,
            codes_first: false,
            every_word: false,
            unit_filter: UnitFilter::All,
        };
        let retrieval = retrieve(&request, None).expect("retrieval");

        assert_eq!(
            rendezvous.peak(),
            2,
            "lexical and filename were inside their retriever at the same time"
        );
        assert_eq!(
            retrieval.lexical,
            expected_lexical
                .iter()
                .map(|hit| UnitRef::Passage(hit.unit))
                .collect::<Vec<_>>(),
            "the lexical order and its repeated score keep the v1 tie-break"
        );
        assert_eq!(
            retrieval.filename,
            expected_filename
                .iter()
                .map(|hit| hit.unit)
                .collect::<Vec<_>>()
        );
        // Both retrievers surfaced passage 1, and the fused input keeps both.
        assert!(retrieval.lexical.contains(&UnitRef::Passage(PassageId(1))));
        assert!(retrieval.filename.contains(&UnitRef::Passage(PassageId(1))));
        assert_eq!(retrieval.rankings.len(), 3);
        assert_eq!(
            retrieval.rankings[0],
            FusionRanking::names(&expected_filename)
        );
        assert_eq!(
            retrieval.rankings[1],
            FusionRanking::text(RetrieverKind::Lexical, &expected_lexical)
        );
        assert!(retrieval.rankings[2].units.is_empty());
        assert!(!retrieval.candidate_cap_reached);
    }
}
