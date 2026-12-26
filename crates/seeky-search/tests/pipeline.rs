//! Ranking pipeline behavior and the SPEC-0010 §6.1 invariants at WP-4.1.
//!
//! Retrieval uses fake backends implementing the SPEC-0006 traits, so no store,
//! model, or PDFium is involved. Fixtures are synthetic and built in code, and
//! every property test is deterministic (no clock, no network, no sleeps).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::S6_RERANK_BUDGET_MS;
use seeky_core::{
    ActiveModelDescriptor, BackendDescriptor, CancelToken, CandidateDepths, ChunkContext,
    CopyGroup, CrossEncoderReranker, DedupeConfig, DedupeHydration, DiversityConfig,
    DocumentConfig, DocumentDigest, Emission, FileId, FileSet, FilenameIndex, FilterKind,
    FilterSupport, Hydration, IndexError, IndexKind, InferError, LexicalAnswer, LexicalIndex,
    LexicalQuery, Metric, Modality, ModelRole, NameAnswer, NameHit, OutputActivation, PassageId,
    Precision, ProviderKind, QueryVector, RankingConfig, RankingEvent, RankingStage, RerankConfig,
    RerankOptions, RerankOutcome, ResolvedFilter, Scored, SkipReason, StageEvent, StageSwitch,
    StoreError, UnitFilter, UnitPlace, UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::{
    BlockingPass, FirstStage, IndexState, QueryEnvironment, RankingError, RankingOutcome,
    RerankCache, RerankWiring, SearchParameters, SearchResult, finish_blocking_pass,
    search_until_reranked_in, search_with_ranking, search_with_ranking_in,
    search_with_ranking_progressive_in, search_with_ranking_reranked,
};
use seeky_search::{
    EmissionObserver, EmissionPayload, NoDenseQuery, ProgressiveOptions, RefinedHandoffSink,
    RefinedState, RerankTime, SnippetWiring, search_progressive, search_reranked_from_refined,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Embedding dimension of the synthetic test vectors.
const TEST_DIM: usize = 384;

/// In-memory corpus with full metadata.
struct FakeStore {
    chunks: Vec<ChunkContext>,
    lexical: Vec<(i64, f64)>,
    filename: Vec<(i64, i64)>,
    embeddings: Vec<(i64, Vec<f32>)>,
    supports_pushdown: bool,
    lexical_descriptor: BackendDescriptor,
    filename_descriptor: BackendDescriptor,
    vector_descriptor: BackendDescriptor,
    space: VectorSpace,
    lexical_calls: AtomicUsize,
    filename_calls: AtomicUsize,
    dense_calls: AtomicUsize,
    hydrate_calls: AtomicUsize,
    lexical_limits: Mutex<Vec<usize>>,
    filename_limits: Mutex<Vec<usize>>,
    dense_limits: Mutex<Vec<usize>>,
    cancel: Option<CancelToken>,
    cancel_on: Option<CancelPoint>,
    digests: std::collections::HashMap<String, DocumentDigest>,
    copies: Vec<CopyGroup>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CancelPoint {
    Lexical,
    Filename,
    Hydrate,
    Digests,
}

impl FakeStore {
    fn new(
        chunks: Vec<ChunkContext>,
        lexical: Vec<(i64, f64)>,
        filename: Vec<(i64, i64)>,
        embeddings: Vec<(i64, Vec<f32>)>,
        supports_pushdown: bool,
    ) -> Self {
        let descriptor = |kind, backend| BackendDescriptor {
            kind,
            backend,
            backend_version: 1,
            build_key: "bk".into(),
            supports_pushdown,
        };
        Self {
            chunks,
            lexical,
            filename,
            embeddings,
            supports_pushdown,
            lexical_descriptor: descriptor(IndexKind::Lexical, "fake-lexical"),
            filename_descriptor: descriptor(IndexKind::Filename, "fake-filename"),
            vector_descriptor: descriptor(IndexKind::Vector, "fake-vector"),
            space: VectorSpace {
                space_key: "fake-space".into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: TEST_DIM as u32,
                encoding: "f32le".into(),
                metric: Metric::Dot,
            },
            lexical_calls: AtomicUsize::new(0),
            filename_calls: AtomicUsize::new(0),
            dense_calls: AtomicUsize::new(0),
            hydrate_calls: AtomicUsize::new(0),
            lexical_limits: Mutex::new(Vec::new()),
            filename_limits: Mutex::new(Vec::new()),
            dense_limits: Mutex::new(Vec::new()),
            cancel: None,
            cancel_on: None,
            digests: std::collections::HashMap::new(),
            copies: Vec::new(),
        }
    }

    fn with_digests(mut self, digests: std::collections::HashMap<String, DocumentDigest>) -> Self {
        self.digests = digests;
        self
    }

    fn with_cancel(mut self, token: CancelToken, point: CancelPoint) -> Self {
        self.cancel = Some(token);
        self.cancel_on = Some(point);
        self
    }

    fn arms_cancel(&self, point: CancelPoint) {
        if self.cancel_on == Some(point)
            && let Some(token) = &self.cancel
        {
            token.cancel();
        }
    }

    fn calls(&self) -> (usize, usize, usize) {
        (
            self.lexical_calls.load(Ordering::SeqCst),
            self.dense_calls.load(Ordering::SeqCst),
            self.filename_calls.load(Ordering::SeqCst),
        )
    }

    fn allowed_ids(&self, filter: UnitFilter<'_>) -> Option<Vec<i64>> {
        let UnitFilter::Files(files) = filter else {
            return None;
        };
        if !self.supports_pushdown {
            return None;
        }
        Some(
            self.chunks
                .iter()
                .filter(|chunk| files.contains(FileId(chunk.unit.id())))
                .map(|chunk| chunk.unit.id())
                .collect(),
        )
    }
}

struct FakeLexical<'a> {
    store: &'a FakeStore,
}

impl LexicalIndex for FakeLexical<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.store.lexical_descriptor
    }

    fn search(
        &self,
        _query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<LexicalAnswer, IndexError> {
        self.store.lexical_calls.fetch_add(1, Ordering::SeqCst);
        self.store
            .lexical_limits
            .lock()
            .expect("limits")
            .push(limit);
        self.store.arms_cancel(CancelPoint::Lexical);
        let allowed = self.store.allowed_ids(filter);
        let passages = self
            .store
            .lexical
            .iter()
            .filter(|(id, _)| allowed.as_ref().is_none_or(|allowed| allowed.contains(id)))
            .take(limit)
            .map(|(id, score)| Scored {
                unit: PassageId(*id),
                score: *score as f32,
            })
            .collect();
        Ok(LexicalAnswer {
            passages,
            by_start: Vec::new(),
            evidence: None,
        })
    }
}

struct FakeFilename<'a> {
    store: &'a FakeStore,
}

impl FilenameIndex for FakeFilename<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.store.filename_descriptor
    }

    fn search(
        &self,
        _query: &seeky_core::FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<NameAnswer, IndexError> {
        self.store.filename_calls.fetch_add(1, Ordering::SeqCst);
        self.store
            .filename_limits
            .lock()
            .expect("limits")
            .push(limit);
        self.store.arms_cancel(CancelPoint::Filename);
        let allowed = match filter {
            UnitFilter::Files(files) if self.store.supports_pushdown => Some(files),
            _ => None,
        };
        Ok(self
            .store
            .filename
            .iter()
            .filter(|(file, _)| allowed.is_none_or(|allowed| allowed.contains(FileId(*file))))
            .take(limit)
            .enumerate()
            .map(|(index, (file, passage))| NameHit {
                file: FileId(*file),
                // The passage 0 stands for a file without a passage.
                unit: match *passage {
                    0 => UnitRef::File(FileId(*file)),
                    id => UnitRef::Passage(PassageId(id)),
                },
                score: 1.0 / (index as f32 + 1.0),
            })
            .collect::<Vec<_>>()
            .into())
    }
}

struct FakeVector<'a> {
    store: &'a FakeStore,
}

impl VectorIndex for FakeVector<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.store.vector_descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.store.space
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        self.store.dense_calls.fetch_add(1, Ordering::SeqCst);
        self.store.dense_limits.lock().expect("limits").push(limit);
        if query.space_key != self.store.space.space_key {
            return Err(IndexError::SpaceMismatch);
        }
        if query.values.len() != TEST_DIM {
            return Err(IndexError::DimensionMismatch {
                expected: TEST_DIM as u32,
                got: u32::try_from(query.values.len()).unwrap_or(u32::MAX),
            });
        }
        let allowed = self.store.allowed_ids(filter);
        let mut scored: Vec<Scored<UnitRef>> = self
            .store
            .embeddings
            .iter()
            .filter(|(id, _)| allowed.as_ref().is_none_or(|allowed| allowed.contains(id)))
            .map(|(id, vector)| {
                let score: f32 = vector
                    .iter()
                    .zip(query.values.iter())
                    .map(|(left, right)| left * right)
                    .sum();
                Scored {
                    unit: UnitRef::Passage(PassageId(*id)),
                    score,
                }
            })
            .collect();
        scored.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        scored.truncate(limit);
        Ok(scored)
    }
}

impl Hydration for FakeStore {
    fn hydrate(&self, ids: &[PassageId]) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.hydrate_calls.fetch_add(1, Ordering::SeqCst);
        self.arms_cancel(CancelPoint::Hydrate);
        Ok(ids
            .iter()
            .filter_map(|id| {
                self.chunks
                    .iter()
                    .find(|chunk| chunk.unit.id() == id.0)
                    .cloned()
            })
            .collect())
    }

    fn hydrate_files(
        &self,
        files: &[FileId],
    ) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        Ok(files
            .iter()
            .filter_map(|file| {
                self.chunks
                    .iter()
                    .find(|chunk| chunk.unit == UnitRef::File(*file))
                    .cloned()
            })
            .collect())
    }

    fn matching_files(&self, filter: &ResolvedFilter) -> std::result::Result<FileSet, StoreError> {
        Ok(FileSet::new(
            self.chunks
                .iter()
                .filter(|chunk| context_matches(filter, chunk))
                .map(|chunk| FileId(chunk.unit.id()))
                .collect(),
        ))
    }
}

impl DedupeHydration for FakeStore {
    fn copy_groups(
        &self,
        _names: &seeky_core::FilenameQuery,
        _units: &[UnitRef],
        _files: Option<&FileSet>,
    ) -> std::result::Result<Vec<CopyGroup>, StoreError> {
        Ok(self.copies.clone())
    }

    fn document_digests(
        &self,
        documents: &[String],
    ) -> std::result::Result<Vec<DocumentDigest>, StoreError> {
        self.arms_cancel(CancelPoint::Digests);
        Ok(documents
            .iter()
            .filter_map(|document| self.digests.get(document).cloned())
            .collect())
    }
}

fn context(chunk_id: i64, doc: &str, start: i64, end: i64, ext: &str) -> ChunkContext {
    ChunkContext {
        unit: UnitRef::Passage(PassageId(chunk_id)),
        doc_id: doc.into(),
        title: doc.into(),
        path: format!("C:/corpus/{doc}.{ext}"),
        ext: ext.into(),
        text: format!("chunk {chunk_id} text"),
        page: None,
        start,
        end,
        size: 100,
        modified_ns: 1_000,
        modality: Modality::Text,
        partial: false,
        partial_reason: None,
        locator: None,
        doc_context: None,
    }
}

/// Run the default ranking over a fake corpus, with the depths of the case.
#[allow(clippy::too_many_arguments)]
fn run(
    store: &FakeStore,
    query: &str,
    query_vector: Option<&[f32]>,
    limit: usize,
    depths: CandidateDepths,
    filter: Option<&ResolvedFilter>,
    filter_support: FilterSupport,
    telemetry: bool,
) -> Result<SearchResult, RankingError> {
    let mut config = RankingConfig::default();
    config.candidate.filename = depths.filename;
    config.candidate.lexical = depths.lexical;
    config.candidate.dense = depths.dense;
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let vector = FakeVector { store };
    let allowed_files = if filter.is_some() {
        Some(FileSet::new(
            store
                .chunks
                .iter()
                .filter(|chunk| filter.is_none_or(|filter| context_matches(filter, chunk)))
                .map(|chunk| FileId(chunk.unit.id()))
                .collect(),
        ))
    } else {
        None
    };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Ready(&vector),
    };
    search_with_ranking(
        &SearchParameters {
            query,
            typing: false,
            query_vector,
            usual_difference: None,
            limit,
            filter,
            filter_support,
            allowed_files: allowed_files.as_ref(),
            first_stage,
            hydration: store,
            dedupe_hydration: None,
            telemetry,
        },
        &config,
        None,
    )
    .map(RankingOutcome::into_result)
}

fn context_matches(filter: &ResolvedFilter, context: &ChunkContext) -> bool {
    seeky_core::document_matches(
        filter,
        &seeky_core::DocumentMetadata {
            ext: &context.ext,
            size: context.size,
            modified_ns: context.modified_ns,
            path: &context.path,
        },
    )
}

/// Run the ranking pipeline with an explicit config.
fn run_ranking(
    store: &FakeStore,
    query: &str,
    query_vector: Option<&[f32]>,
    limit: usize,
    config: &RankingConfig,
    cancel: Option<&CancelToken>,
) -> Result<RankingOutcome, RankingError> {
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let vector = FakeVector { store };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Ready(&vector),
    };
    search_with_ranking(
        &SearchParameters {
            query,
            typing: false,
            query_vector,
            usual_difference: None,
            limit,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage,
            hydration: store,
            dedupe_hydration: Some(store),
            telemetry: false,
        },
        config,
        cancel,
    )
}

/// Run the progressive ranking pipeline with a post filter and a config.
fn run_ranking_filtered(
    store: &FakeStore,
    query: &str,
    limit: usize,
    config: &RankingConfig,
    filter: &ResolvedFilter,
) -> Result<RankingOutcome, RankingError> {
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let vector = FakeVector { store };
    let allowed = FileSet::new(
        store
            .chunks
            .iter()
            .filter(|chunk| context_matches(filter, chunk))
            .map(|chunk| FileId(chunk.unit.id()))
            .collect(),
    );
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Ready(&vector),
    };
    search_with_ranking(
        &SearchParameters {
            query,
            typing: false,
            query_vector: None,
            usual_difference: None,
            limit,
            filter: Some(filter),
            filter_support: FilterSupport::NONE,
            allowed_files: Some(&allowed),
            first_stage,
            hydration: store,
            dedupe_hydration: Some(store),
            telemetry: false,
        },
        config,
        None,
    )
}

/// Run the ranking pipeline with an explicit config and analyzer environment.
fn run_ranking_in(
    store: &FakeStore,
    query: &str,
    query_vector: Option<&[f32]>,
    limit: usize,
    config: &RankingConfig,
    environment: &seeky_search::QueryEnvironment<'_>,
) -> Result<RankingOutcome, RankingError> {
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let vector = FakeVector { store };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Ready(&vector),
    };
    search_with_ranking_in(
        &SearchParameters {
            query,
            typing: false,
            query_vector,
            usual_difference: None,
            limit,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage,
            hydration: store,
            dedupe_hydration: None,
            telemetry: false,
        },
        config,
        None,
        environment,
    )
}

fn dense_vec(len: usize) -> Vec<f32> {
    let mut values = vec![0.0_f32; TEST_DIM];
    for slot in values.iter_mut().take(len.min(TEST_DIM)) {
        *slot = 1.0;
    }
    values
}

fn small_store() -> FakeStore {
    let chunks = vec![
        context(1, "a", 0, 10, "txt"),
        context(2, "a", 10, 20, "txt"),
        context(3, "b", 0, 10, "txt"),
        context(4, "c", 0, 10, "md"),
    ];
    FakeStore::new(
        chunks,
        vec![(1, 3.0), (3, 2.0), (4, 1.0)],
        vec![(1, 1), (3, 3)],
        vec![
            (1, dense_vec(3)),
            (2, dense_vec(2)),
            (3, dense_vec(1)),
            (4, dense_vec(1)),
        ],
        true,
    )
}

/// A four-passage corpus with two short and two long passages (WP-4.6).
///
/// A bucket factor can only be observed on a corpus whose passages differ in
/// length: the short passages fall in the first configured bucket and the long
/// ones in the 512-token bucket, so scaling one bucket changes the relative
/// dense order and every stage downstream of it.
fn length_probe_store() -> FakeStore {
    let long = "word ".repeat(300);
    let chunks = vec![
        ChunkContext {
            text: "chunk 1 text".into(),
            ..context(1, "a", 0, 10, "txt")
        },
        ChunkContext {
            text: long.clone(),
            ..context(2, "b", 0, 10, "txt")
        },
        ChunkContext {
            text: "chunk 3 text".into(),
            ..context(3, "c", 0, 10, "txt")
        },
        ChunkContext {
            text: long,
            ..context(4, "d", 0, 10, "txt")
        },
    ];
    FakeStore::new(
        chunks,
        Vec::new(),
        Vec::new(),
        vec![
            (1, dense_vec(4)),
            (2, dense_vec(2)),
            (3, dense_vec(3)),
            (4, dense_vec(1)),
        ],
        true,
    )
}

// ---------------------------------------------------------------------------
// Order, filters, and missing indexes under the default ranking
// ---------------------------------------------------------------------------

#[test]
fn post_filter_examines_pool_before_limit_truncation() {
    // SPEC-0002-R22
    let chunks: Vec<ChunkContext> = (1..=10)
        .map(|id| {
            context(
                id,
                &format!("doc{id:02}"),
                0,
                10,
                if id % 2 == 0 { "txt" } else { "md" },
            )
        })
        .collect();
    let store = FakeStore::new(
        chunks,
        (1..=10).map(|id| (id, id as f64)).collect(),
        Vec::new(),
        Vec::new(),
        false,
    );
    let filter = ResolvedFilter {
        extensions: vec!["txt".into()],
        ..ResolvedFilter::default()
    };
    let result = run(
        &store,
        "any",
        None,
        2,
        CandidateDepths {
            filename: 40,
            lexical: 80,
            dense: 0,
        },
        Some(&filter),
        FilterSupport::NONE,
        false,
    )
    .expect("search");
    let report = result.filter.expect("filter report");
    assert_eq!(report.mode, seeky_core::FilterMode::Post);
    assert_eq!(report.examined, 10);
    assert_eq!(report.matched, 5);
    assert_eq!(report.returned, 2);
    // Survivors keep the unfiltered ranking order: doc02 then doc04.
    let ids: Vec<&str> = result.hits.iter().map(|hit| hit.doc_id.as_str()).collect();
    assert_eq!(ids, vec!["doc02", "doc04"]);
}

#[test]
fn non_pushdown_backend_reports_post() {
    // SPEC-0006-R22: a backend without push-down forces a Post report.
    let chunks = vec![context(1, "a", 0, 10, "txt")];
    let store = FakeStore::new(chunks, vec![(1, 1.0)], Vec::new(), Vec::new(), false);
    let filter = ResolvedFilter {
        extensions: vec!["txt".into()],
        ..ResolvedFilter::default()
    };
    let result = run(
        &store,
        "any",
        None,
        10,
        CandidateDepths {
            filename: 40,
            lexical: 80,
            dense: 0,
        },
        Some(&filter),
        FilterSupport::FULL,
        false,
    )
    .expect("search");
    let report = result.filter.expect("filter report");
    assert_eq!(report.mode, seeky_core::FilterMode::Post);
    assert_eq!(report.applications[0].mode, seeky_core::FilterMode::Post);
}

#[test]
fn post_filter_at_configured_depth_is_possibly_incomplete() {
    // SPEC-0002-R22
    let chunks: Vec<ChunkContext> = (1..=4)
        .map(|id| {
            context(
                id,
                &format!("doc{id:02}"),
                0,
                10,
                if id == 1 { "txt" } else { "md" },
            )
        })
        .collect();
    let store = FakeStore::new(
        chunks,
        (1..=4).map(|id| (id, id as f64)).collect(),
        Vec::new(),
        Vec::new(),
        false,
    );
    let filter = ResolvedFilter {
        extensions: vec!["txt".into()],
        ..ResolvedFilter::default()
    };
    let result = run(
        &store,
        "any",
        None,
        4,
        CandidateDepths {
            filename: 40,
            lexical: 4,
            dense: 0,
        },
        Some(&filter),
        FilterSupport::NONE,
        false,
    )
    .expect("search");
    let report = result.filter.expect("filter report");
    assert_eq!(report.returned, 1);
    // The cap was reached and the filter matched only one candidate.
    assert!(result.depth.candidate_cap_reached);
    assert!(report.possibly_incomplete);
}

#[test]
fn filter_report_records_pushdown_mode_per_predicate() {
    // SPEC-0002-R22
    let chunks = vec![context(1, "a", 0, 10, "txt")];
    let store = FakeStore::new(chunks, vec![(1, 1.0)], Vec::new(), Vec::new(), true);
    let filter = ResolvedFilter {
        extensions: vec!["txt".into()],
        modified_after_ns: Some(0),
        ..ResolvedFilter::default()
    };
    let result = run(
        &store,
        "any",
        None,
        10,
        CandidateDepths {
            filename: 40,
            lexical: 80,
            dense: 0,
        },
        Some(&filter),
        FilterSupport::FULL,
        false,
    )
    .expect("search");
    let report = result.filter.expect("filter report");
    assert_eq!(report.mode, seeky_core::FilterMode::Pushdown);
    assert_eq!(
        report.applications,
        vec![
            seeky_core::FilterApplication {
                kind: FilterKind::Extension,
                mode: seeky_core::FilterMode::Pushdown,
            },
            seeky_core::FilterApplication {
                kind: FilterKind::Modified,
                mode: seeky_core::FilterMode::Pushdown,
            },
        ]
    );
    assert_eq!(report.examined, report.matched);
    assert!(!report.possibly_incomplete);
}

/// Property (SPEC-0002-R18): the ranking does not depend on the
/// order in which a backend yields its candidates.
#[test]
fn candidate_insertion_order_does_not_change_ranking() {
    let ids = [7_i64, 3, 9, 1, 5];
    let contexts: Vec<ChunkContext> = ids
        .iter()
        .map(|id| context(*id, &format!("doc{id}"), 0, 10, "txt"))
        .collect();
    let query_vector = vec![1.0_f32; TEST_DIM];
    let mut previous: Option<Vec<(i64, f64)>> = None;
    for reversed in [false, true] {
        let mut embeddings: Vec<(i64, Vec<f32>)> = ids
            .iter()
            .map(|id| (*id, vec![1.0_f32; TEST_DIM]))
            .collect();
        if reversed {
            embeddings.reverse();
        }
        let store = FakeStore::new(contexts.clone(), Vec::new(), Vec::new(), embeddings, true);
        let result = run(
            &store,
            "any",
            Some(&query_vector),
            10,
            CandidateDepths {
                filename: 40,
                lexical: 80,
                dense: 80,
            },
            None,
            FilterSupport::FULL,
            false,
        )
        .expect("search");
        let ranking: Vec<(i64, f64)> = result
            .hits
            .iter()
            .map(|hit| (hit.chunk_id, hit.score))
            .collect();
        if let Some(previous) = &previous {
            assert_eq!(previous, &ranking);
        }
        previous = Some(ranking);
    }
}

#[test]
fn empty_store_returns_empty_result() {
    let store = FakeStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), true);
    let result = run(
        &store,
        "none",
        None,
        20,
        CandidateDepths {
            filename: 40,
            lexical: 80,
            dense: 0,
        },
        None,
        FilterSupport::FULL,
        true,
    )
    .expect("search");
    assert!(result.hits.is_empty());
    assert_eq!(result.depth.returned_hits, 0);
    assert_eq!(result.stages.len(), 3);
}

#[test]
fn missing_indexes_leave_the_other_channels_serving() {
    // A generation without a lexical component still answers with filename.
    let store = FakeStore::new(
        vec![context(1, "a", 0, 10, "txt")],
        Vec::new(),
        vec![(1, 1)],
        Vec::new(),
        true,
    );
    let filename = FakeFilename { store: &store };
    let result = search_with_ranking(
        &SearchParameters {
            query: "a",
            typing: false,
            query_vector: None,
            usual_difference: None,
            limit: 10,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Off,
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
            },
            hydration: &store,
            dedupe_hydration: None,
            telemetry: false,
        },
        &RankingConfig::default(),
        None,
    )
    .expect("search");
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].matched, vec!["filename".to_string()]);
}

#[test]
fn query_without_a_matching_space_degrades_to_lexical() {
    // SPEC-0006-R24: the instance rejects; v1 search stays available.
    let store = FakeStore::new(
        vec![context(1, "a", 0, 10, "txt")],
        vec![(1, 1.0)],
        Vec::new(),
        Vec::new(),
        true,
    );
    let short = vec![1.0_f32; TEST_DIM - 1];
    let result = run(
        &store,
        "any",
        Some(&short),
        10,
        CandidateDepths {
            filename: 40,
            lexical: 80,
            dense: 80,
        },
        None,
        FilterSupport::FULL,
        false,
    )
    .expect("search");
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].matched, vec!["bm25".to_string()]);
}

// ---------------------------------------------------------------------------
// Stage pipeline invariants (SPEC-0010 R5-R12)
// ---------------------------------------------------------------------------

/// Stage events of one pass, without the fail-open signals.
fn stage_events(outcome: &RankingOutcome) -> Vec<(Emission, RankingStage)> {
    outcome
        .events
        .iter()
        .filter_map(|event| match event {
            RankingEvent::Stage(stage) => Some((stage.emission, stage.stage)),
            RankingEvent::Degraded { .. } => None,
        })
        .collect()
}

#[test]
fn stages_run_in_canonical_order_once_per_emission() {
    // SPEC-0010-R5.
    let store = small_store();
    let vector = dense_vec(3);
    let outcome = run_ranking(
        &store,
        "any",
        Some(&vector),
        10,
        &RankingConfig::default(),
        None,
    )
    .expect("ranking");
    let events = stage_events(&outcome);
    assert_eq!(
        events,
        vec![
            (Emission::Instant, RankingStage::Analyze),
            (Emission::Instant, RankingStage::Retrieve),
            (Emission::Hybrid, RankingStage::Retrieve),
            (Emission::Hybrid, RankingStage::Fuse),
            (Emission::Hybrid, RankingStage::Document),
            (Emission::Hybrid, RankingStage::Dedupe),
            (Emission::Hybrid, RankingStage::Length),
            (Emission::Refined, RankingStage::Diversify),
            (Emission::Refined, RankingStage::Snippets),
        ]
    );
    for emission in Emission::ALL {
        let canonical = emission.stages();
        let mut seen = Vec::new();
        for (event_emission, stage) in &events {
            if *event_emission != emission {
                continue;
            }
            assert!(
                !seen.contains(stage),
                "{emission:?} reports {stage:?} twice"
            );
            seen.push(*stage);
        }
        // Each emission's sequence is a subsequence of the §5.1 canonical order.
        let mut cursor = 0;
        for stage in &seen {
            let position = canonical
                .iter()
                .skip(cursor)
                .position(|candidate| candidate == stage)
                .expect("stage preserved in canonical order");
            cursor += position + 1;
        }
    }
    // Every executed stage reports its output size and a duration (R55).
    for event in &outcome.events {
        if let RankingEvent::Stage(stage) = event {
            if stage.stage != RankingStage::Analyze {
                assert!(stage.items_out.is_some(), "{stage:?}");
            }
            assert!(stage.duration_ns < u64::MAX);
        }
    }
}

#[test]
fn stages_never_invent_units() {
    // SPEC-0010-R6: every returned unit comes from a retriever's ranking.
    // Passage 4 of the corpus is surfaced by no retriever, so it may not appear.
    let store = FakeStore::new(
        vec![
            context(1, "a", 0, 10, "txt"),
            context(2, "b", 0, 10, "txt"),
            context(3, "c", 0, 10, "txt"),
            context(4, "d", 0, 10, "txt"),
        ],
        vec![(1, 3.0), (3, 2.0)],
        vec![(3, 3)],
        vec![(1, dense_vec(3)), (2, dense_vec(2))],
        true,
    );
    let produced: std::collections::BTreeSet<i64> = store
        .lexical
        .iter()
        .map(|(id, _)| *id)
        .chain(store.filename.iter().map(|(_, passage)| *passage))
        .chain(store.embeddings.iter().map(|(id, _)| *id))
        .collect();
    assert!(!produced.contains(&4));
    let outcome = run_ranking(
        &store,
        "any",
        Some(&dense_vec(3)),
        10,
        &RankingConfig::default(),
        None,
    )
    .expect("ranking");
    let corpus: std::collections::BTreeSet<i64> =
        store.chunks.iter().map(|chunk| chunk.unit.id()).collect();
    for hit in &outcome.hits {
        assert!(
            corpus.contains(&hit.chunk_id),
            "unknown passage {}",
            hit.chunk_id
        );
        assert!(
            produced.contains(&hit.chunk_id),
            "passage {} was never retrieved",
            hit.chunk_id
        );
    }
    for document in &outcome.documents {
        for candidate in &document.candidates {
            assert!(
                produced.contains(&candidate.unit.id()),
                "document layer invented passage {}",
                candidate.unit.id()
            );
        }
    }
    for ranked in &outcome.ranked_hits {
        assert!(produced.contains(&ranked.passage_id.0));
    }
}

#[test]
fn ranking_is_deterministic_given_fixed_component_outcomes() {
    // SPEC-0010-R7: same index, config, and outcomes -> byte-identical result.
    let config = RankingConfig::default();
    let vector = dense_vec(3);
    let first =
        run_ranking(&small_store(), "any", Some(&vector), 10, &config, None).expect("first run");
    let second =
        run_ranking(&small_store(), "any", Some(&vector), 10, &config, None).expect("second run");
    let describe = |outcome: &RankingOutcome| {
        (
            outcome
                .hits
                .iter()
                .map(|hit| (hit.chunk_id, hit.doc_id.clone(), hit.score))
                .collect::<Vec<_>>(),
            outcome
                .ranked_hits
                .iter()
                .map(|hit| (hit.passage_id.0, hit.score))
                .collect::<Vec<_>>(),
            outcome.candidate_depths,
            outcome.dedupe,
            outcome.rerank,
            outcome.shortfall,
            outcome
                .events
                .iter()
                .filter_map(|event| match event {
                    RankingEvent::Stage(stage) => Some((
                        stage.emission,
                        stage.stage,
                        stage.switch,
                        stage.items_in,
                        stage.items_out,
                    )),
                    RankingEvent::Degraded { .. } => None,
                })
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(describe(&first), describe(&second));
    // Reversing a backend's yield order cannot change the ranking.
    let mut reversed = small_store();
    reversed.embeddings.reverse();
    reversed.lexical.reverse();
    let third =
        run_ranking(&reversed, "any", Some(&vector), 10, &config, None).expect("reversed run");
    assert_eq!(
        first
            .hits
            .iter()
            .map(|hit| hit.chunk_id)
            .collect::<Vec<_>>(),
        third
            .hits
            .iter()
            .map(|hit| hit.chunk_id)
            .collect::<Vec<_>>()
    );
}

#[test]
fn ties_are_broken_by_stable_ids() {
    // SPEC-0010-R8, R89: no passage has a count and there is no list by
    // meaning, so every score is equal; the path, then the place in the file
    // order them, whatever order the passages come in.
    let mut expected: Option<Vec<(String, i64)>> = None;
    for rotation in 0..4 {
        let mut chunks = vec![
            context(5, "c", 0, 10, "txt"),
            context(2, "a", 0, 10, "txt"),
            context(9, "b", 0, 10, "txt"),
            context(1, "b", 10, 20, "txt"),
        ];
        chunks.rotate_left(rotation);
        let store = FakeStore::new(
            chunks,
            vec![(5, 1.0), (2, 1.0), (1, 1.0)],
            vec![(9, 9)],
            Vec::new(),
            true,
        );
        let config = RankingConfig {
            // The diversity stage's selection is exercised by its own tests.
            diversity: DiversityConfig {
                enabled: false,
                ..DiversityConfig::default()
            },
            ..RankingConfig::default()
        };
        let outcome = run_ranking(&store, "any", None, 10, &config, None).expect("ranking");
        let scores: Vec<f32> = outcome.ranked_hits.iter().map(|hit| hit.score).collect();
        assert_eq!(scores, vec![scores[0]; 3], "every document must tie");
        let order: Vec<(String, i64)> = outcome
            .ranked_hits
            .iter()
            .map(|hit| (hit.doc_id.clone(), hit.passage_id.0))
            .collect();
        // One hit per document (R9); of `b` the passage that starts first.
        assert_eq!(
            order,
            vec![
                ("a".to_string(), 2),
                ("b".to_string(), 9),
                ("c".to_string(), 5),
            ]
        );
        let b_passages: Vec<i64> = outcome
            .documents
            .iter()
            .find(|document| document.doc_id == "b")
            .expect("doc b group")
            .candidates
            .iter()
            .map(|candidate| candidate.unit.id())
            .collect();
        assert_eq!(b_passages, vec![9, 1], "ties inside a file follow its text");
        if let Some(expected) = &expected {
            assert_eq!(expected, &order);
        }
        expected = Some(order);
    }
}

#[test]
fn tie_break_is_total_and_ascending() {
    // SPEC-0010-R8: no two ranked items compare equal. In this store the path
    // grows with the document, so equal scores order by document ascending.
    let store = small_store();
    let outcome = run_ranking(
        &store,
        "any",
        Some(&dense_vec(3)),
        10,
        &RankingConfig::default(),
        None,
    )
    .expect("ranking");
    let keys: Vec<(String, i64)> = outcome
        .ranked_hits
        .iter()
        .map(|hit| (hit.doc_id.clone(), hit.passage_id.0))
        .collect();
    let unique: std::collections::BTreeSet<(String, i64)> = keys.iter().cloned().collect();
    assert_eq!(unique.len(), keys.len());
    for pair in outcome.ranked_hits.windows(2) {
        assert!(
            pair[0].score >= pair[1].score,
            "ranked list is not score-descending"
        );
        if pair[0].score == pair[1].score {
            let left = (&pair[0].doc_id, pair[0].passage_id.0);
            let right = (&pair[1].doc_id, pair[1].passage_id.0);
            assert!(
                left < right,
                "tie-break is not ascending: {left:?} {right:?}"
            );
        }
    }
}

#[test]
fn diversity_floor_reports_shortfall() {
    // SPEC-0010-R52: an exhausted diverse pool is a short list with `shortfall`,
    // never padding, and it contains no duplicate document.
    let store = long_store();
    let config = RankingConfig {
        diversity: DiversityConfig {
            enabled: true,
            lambda: 1.0,
            // Only the top document survives: the other two normalize below it.
            min_rel_ratio: 0.75,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let outcome = run_ranking_in(
        &store,
        "orçamento",
        Some(&dense_vec(3)),
        3,
        &config,
        &QueryEnvironment::default(),
    )
    .expect("search");
    assert!(outcome.hits.len() < 3, "a short list, not padding");
    assert_eq!(outcome.shortfall, Some(3 - outcome.hits.len()));
    let mut documents = std::collections::BTreeSet::new();
    for hit in &outcome.hits {
        assert!(documents.insert(hit.doc_id.clone()), "duplicate document");
    }
}

#[test]
fn diversity_floor_zero_candidate_keeps_the_requested_depth() {
    // SPEC-0010-R52, R57: the WP-4.9 report's floor-0 candidate fills the
    // requested depth from the same pool the initial 0.75 floor shortens.
    let store = long_store();
    let config = RankingConfig {
        diversity: DiversityConfig {
            enabled: true,
            lambda: 1.0,
            ..DiversityConfig::floor_zero_candidate()
        },
        ..RankingConfig::default()
    };
    assert_eq!(config.diversity.min_rel_ratio, 0.0);
    let outcome = run_ranking_in(
        &store,
        "orçamento",
        Some(&dense_vec(3)),
        3,
        &config,
        &QueryEnvironment::default(),
    )
    .expect("search");
    assert_eq!(outcome.hits.len(), 3);
    assert_eq!(outcome.shortfall, None);
}

#[test]
fn no_duplicate_documents_or_passages() {
    // SPEC-0010-R9.
    let store = small_store();
    let outcome = run_ranking(
        &store,
        "any",
        Some(&dense_vec(3)),
        10,
        &RankingConfig::default(),
        None,
    )
    .expect("ranking");
    let mut pairs = std::collections::BTreeSet::new();
    let mut hit_documents = std::collections::BTreeSet::new();
    for hit in &outcome.hits {
        assert!(
            pairs.insert((hit.doc_id.clone(), hit.chunk_id)),
            "duplicate (document, passage) pair"
        );
        assert!(
            hit_documents.insert(hit.doc_id.clone()),
            "duplicate document in hits: {}",
            hit.doc_id
        );
    }
    let mut documents = std::collections::BTreeSet::new();
    for document in &outcome.documents {
        assert!(
            documents.insert(document.doc_id.clone()),
            "duplicate document"
        );
        let mut passages = std::collections::BTreeSet::new();
        for candidate in &document.candidates {
            assert!(
                passages.insert(candidate.unit.id()),
                "duplicate passage in one document"
            );
        }
    }
}

#[test]
fn dedupe_and_mmr_preserve_uniqueness() {
    // SPEC-0010-R9: dedupe and the diversity seam never duplicate a unit.
    let store = small_store();
    let config = RankingConfig {
        dedupe: DedupeConfig {
            enabled: true,
            ..DedupeConfig::default()
        },
        diversity: DiversityConfig {
            enabled: true,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let outcome =
        run_ranking(&store, "any", Some(&dense_vec(3)), 10, &config, None).expect("ranking");
    let unique: std::collections::BTreeSet<(String, i64)> = outcome
        .hits
        .iter()
        .map(|hit| (hit.doc_id.clone(), hit.chunk_id))
        .collect();
    assert_eq!(unique.len(), outcome.hits.len());
    let unique_docs: std::collections::BTreeSet<&str> =
        outcome.hits.iter().map(|hit| hit.doc_id.as_str()).collect();
    assert_eq!(unique_docs.len(), outcome.hits.len());
}

#[test]
fn stage_work_is_bounded_by_config() {
    // SPEC-0010-R10: retrieval depth, passage cap, and the empty rerank bound.
    let store = small_store();
    let config = RankingConfig {
        candidate: seeky_core::RankingCandidateDepths {
            filename: 1,
            lexical: 2,
            dense: 2,
            visual: 0,
            passages_per_document: 8,
        },
        document: DocumentConfig {
            passages_per_document: 1,
        },
        rerank: RerankConfig {
            enabled: true,
            // R44/ADR-0027: an enabled rerank stage keeps the ten-pair floor;
            // no model is wired here, so the bound stays empty (R10, R48).
            max_pairs: seeky_core::RERANK_PAIR_FLOOR,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let outcome =
        run_ranking(&store, "any", Some(&dense_vec(3)), 10, &config, None).expect("ranking");
    assert_eq!(
        *store.lexical_limits.lock().expect("limits"),
        vec![4],
        "twice the places of the text (R94)"
    );
    assert_eq!(
        *store.filename_limits.lock().expect("limits"),
        vec![1],
        "filename depth"
    );
    assert_eq!(
        *store.dense_limits.lock().expect("limits"),
        vec![4],
        "twice the places of meaning (R94)"
    );
    assert!(outcome.hits.len() <= 10);
    for document in &outcome.documents {
        assert!(
            document.candidates.len() <= 1,
            "passage cap exceeded for {}",
            document.doc_id
        );
    }
    // No reranker is wired at WP-4.1, so no rerank work runs (R10, R44).
    assert!(!outcome.rerank.is_applied());
    assert_eq!(outcome.diagnostics().hits.len(), outcome.ranked_hits.len());
}

#[test]
fn zero_depth_disables_the_retriever_and_is_reported() {
    // SPEC-0010-R3: a zero depth is the disabled form, not a one-item depth.
    let store = small_store();
    let config = RankingConfig {
        candidate: seeky_core::RankingCandidateDepths {
            filename: 40,
            lexical: 0,
            dense: 0,
            visual: 0,
            passages_per_document: 8,
        },
        ..RankingConfig::default()
    };
    let outcome = run_ranking(&store, "any", None, 10, &config, None).expect("ranking");
    assert_eq!(outcome.candidate_depths.lexical, 0);
    assert_eq!(outcome.candidate_depths.dense, 0);
    assert_eq!(store.calls(), (0, 0, 1));
    assert!(
        outcome
            .hits
            .iter()
            .all(|hit| hit.matched == vec!["filename".to_string()])
    );
}

#[test]
fn cancel_is_polled_at_every_stage_boundary() {
    // SPEC-0010-R11: cancellation is observed before any stage work.
    for point in [
        None,
        Some(CancelPoint::Lexical),
        Some(CancelPoint::Filename),
        Some(CancelPoint::Hydrate),
        Some(CancelPoint::Digests),
    ] {
        let token = CancelToken::new();
        if point.is_none() {
            token.cancel();
        }
        let store = match point {
            None => small_store(),
            Some(point) => small_store().with_cancel(token.clone(), point),
        };
        let error = run_ranking(
            &store,
            "any",
            Some(&dense_vec(3)),
            10,
            &RankingConfig::default(),
            Some(&token),
        )
        .expect_err("cancellation must be reported");
        assert!(matches!(error, RankingError::Cancelled), "{point:?}");
        // Work after the first boundary that saw the token never ran. The two
        // Instant retrievers are one stage that runs concurrently (S3.3), so a
        // token armed inside either of them is observed at the boundary before
        // the dense channel: the lexical and filename counts are the same.
        let (lexical, dense, filename) = store.calls();
        match point {
            None => assert_eq!((lexical, dense, filename), (0, 0, 0)),
            Some(CancelPoint::Lexical) => {
                assert_eq!((lexical, dense, filename), (1, 0, 1));
                assert_eq!(store.hydrate_calls.load(Ordering::SeqCst), 0);
            }
            Some(CancelPoint::Filename) => {
                assert_eq!((lexical, dense, filename), (1, 0, 1));
                assert_eq!(store.hydrate_calls.load(Ordering::SeqCst), 0);
            }
            Some(CancelPoint::Hydrate | CancelPoint::Digests) => {
                assert_eq!((lexical, dense, filename), (1, 1, 1));
                assert_eq!(store.hydrate_calls.load(Ordering::SeqCst), 1);
            }
        }
    }
}

#[test]
fn disabling_each_stage_restores_previous_order() {
    // SPEC-0010-R12: dedupe, length, and rerank are inert on this fixture (no
    // digests, no enabled correction, no model), so their enabled path equals
    // the previous stage's order. Diversity gets an own fixture below where
    // MMR is the identity, because on a score-stratified set it deliberately
    // changes the selection (R51-R53) and the identity claim is R54's.
    let store = small_store();
    let vector = dense_vec(3);
    let base = RankingConfig {
        dedupe: DedupeConfig {
            enabled: false,
            ..DedupeConfig::default()
        },
        rerank: RerankConfig {
            enabled: false,
            ..RerankConfig::default()
        },
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let reference = run_ranking(&store, "any", Some(&vector), 10, &base, None).expect("reference");
    let expected: Vec<(String, i64)> = reference
        .hits
        .iter()
        .map(|hit| (hit.doc_id.clone(), hit.chunk_id))
        .collect();
    let variants = [
        RankingConfig {
            dedupe: DedupeConfig {
                enabled: true,
                ..DedupeConfig::default()
            },
            ..base.clone()
        },
        RankingConfig {
            rerank: RerankConfig {
                enabled: true,
                ..RerankConfig::default()
            },
            ..base.clone()
        },
        // The length corrections are off by default (R38); re-enabling the
        // default corrections is the same ordering by construction.
        RankingConfig {
            length: seeky_core::LengthConfig::default(),
            ..base.clone()
        },
    ];
    for variant in variants {
        let outcome =
            run_ranking(&store, "any", Some(&vector), 10, &variant, None).expect("variant");
        let order: Vec<(String, i64)> = outcome
            .hits
            .iter()
            .map(|hit| (hit.doc_id.clone(), hit.chunk_id))
            .collect();
        assert_eq!(order, expected);
    }

    // Diversity identity fixture: each document has one passage, the scores are
    // close, and the passages share no shingle, so MMR selects in the previous
    // order with no penalty.
    let identity_store = FakeStore::new(
        vec![
            context(1, "a", 0, 10, "txt"),
            context(2, "b", 0, 10, "txt"),
            context(3, "c", 0, 10, "txt"),
        ],
        vec![(1, 1.0), (2, 1.0), (3, 1.0)],
        Vec::new(),
        Vec::new(),
        true,
    );
    let identity_base = RankingConfig {
        dedupe: DedupeConfig {
            enabled: false,
            ..DedupeConfig::default()
        },
        rerank: RerankConfig {
            enabled: false,
            ..RerankConfig::default()
        },
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let identity_reference = run_ranking(
        &identity_store,
        "any",
        Some(&vector),
        10,
        &identity_base,
        None,
    )
    .expect("identity reference");
    let identity_diverse = RankingConfig {
        diversity: DiversityConfig {
            enabled: true,
            ..DiversityConfig::default()
        },
        ..identity_base
    };
    let identity_outcome = run_ranking(
        &identity_store,
        "any",
        Some(&vector),
        10,
        &identity_diverse,
        None,
    )
    .expect("identity diverse");
    let order = |outcome: &seeky_search::RankingOutcome| {
        outcome
            .hits
            .iter()
            .map(|hit| (hit.doc_id.clone(), hit.chunk_id))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&identity_outcome), order(&identity_reference));
}

#[test]
fn pipeline_never_panics_on_malformed_inputs() {
    // SPEC-0010-R56: arbitrary scores, empty rankings, missing digests, and
    // out-of-range ranks stay typed failures or empty successes.
    let malformed_scores = [f32::NAN, f32::INFINITY, -0.0, f32::MAX, 1.0e-30];
    for score in malformed_scores {
        let store = FakeStore::new(
            vec![context(1, "a", 0, 10, "txt")],
            vec![(1, f64::from(score))],
            Vec::new(),
            Vec::new(),
            true,
        );
        let outcome = run_ranking(&store, "any", None, 10, &RankingConfig::default(), None);
        match outcome {
            Ok(outcome) => assert!(outcome.hits.iter().all(|hit| hit.score.is_finite())),
            Err(error) => {
                assert!(
                    matches!(error, RankingError::NonFiniteScore { .. }),
                    "{error}"
                );
            }
        }
    }
    // No backends, no chunks, and a zero limit is an empty success.
    let empty = FakeStore::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), true);
    let outcome = run_ranking(&empty, "any", None, 0, &RankingConfig::default(), None)
        .expect("empty success");
    assert!(outcome.hits.is_empty());
    assert!(outcome.documents.is_empty());
    // A config with every retriever disabled is valid and returns nothing.
    let disabled = RankingConfig {
        candidate: seeky_core::RankingCandidateDepths {
            filename: 0,
            lexical: 0,
            dense: 0,
            visual: 0,
            passages_per_document: 8,
        },
        ..RankingConfig::default()
    };
    let outcome = run_ranking(&empty, "any", None, 10, &disabled, None).expect("disabled");
    assert!(outcome.hits.is_empty());
}

#[test]
fn ranking_spans_and_errors_contain_no_sentinels() {
    // SPEC-0010-R55: no event, error, or diagnostic carries query text.
    let sentinel = "SENTINEL-DIR-42";
    let store = small_store();
    let outcome = run_ranking(
        &store,
        sentinel,
        Some(&dense_vec(3)),
        10,
        &RankingConfig::default(),
        None,
    )
    .expect("ranking");
    let diagnostics = format!("{:?}", outcome.diagnostics());
    assert!(!diagnostics.contains(sentinel));
    let events = format!("{:?}", outcome.events);
    assert!(!events.contains(sentinel));
    let errors = [
        RankingError::Cancelled,
        RankingError::NonFiniteScore { retriever: "fuse" },
        RankingError::InvalidQueryFilter {
            kind: FilterKind::Extension,
        },
        RankingError::InvalidConfig(seeky_core::RankingConfigError::InvalidField {
            field: "score.saturation",
        }),
    ];
    for error in errors {
        assert!(!format!("{error}").contains(sentinel));
        assert!(!format!("{error:?}").contains(sentinel));
    }
}

#[test]
fn every_ranking_knob_is_threaded_from_config() {
    // SPEC-0010-R2: every knob changes a stage output or a diagnostics field,
    // or is listed as inert with the work package that will consume it.
    //
    // Threaded knobs are probed by fingerprinting the observable outcome; inert
    // knobs are the §4.2 values whose stage lands in a later work package.
    const INERT: &[&str] = &[
        "candidate.visual",                 // SPEC-0016
        "dedupe.simhash_hamming_threshold", // WP-4.5
        "dedupe.max_size_ratio",            // WP-4.5
        "dedupe.passage_cosine_threshold",  // WP-4.5
        "dedupe.boilerplate_df_threshold",  // WP-4.5
        "dedupe.boilerplate_factor",        // WP-4.5
        "length.bm25_k1", // the fakes ignore it: `bm25_parameters_reach_the_lexical_query`
        "length.bm25_b",  // the fakes ignore it: `bm25_parameters_reach_the_lexical_query`
        "rerank.documents", // WP-4.8
        "rerank.passages_per_document", // WP-4.8
        "rerank.token_budget", // WP-4.8
        "rerank.max_pairs", // WP-4.8
        "rerank.micro_batch", // WP-4.8
        "rerank.skip_margin", // WP-4.8
        "rerank.cache_capacity", // WP-4.8
        "rerank.latency_budget_ms", // WP-4.8
        "diversity.lambda", // WP-4.9
        "diversity.min_rel_ratio", // WP-4.9
        "diversity.passages_per_document", // WP-4.9
        "diversity.fallback_similarity", // WP-4.9
    ];

    fn fingerprint(outcome: &RankingOutcome) -> String {
        // The times of the stages differ in every run, and the hash of the
        // config differs for every change of it. Either one would make every
        // probe pass, also that of a knob that does nothing.
        let mut diagnostics = outcome.diagnostics();
        diagnostics.config_hash.clear();
        for stage in &mut diagnostics.stages {
            stage.duration_ns = 0;
        }
        let mut parts = vec![
            format!("version:{}", outcome.config_version),
            format!("analysis:{:?}", outcome.analysis),
            format!("diagnostics:{diagnostics:?}"),
        ];
        for hit in &outcome.hits {
            parts.push(format!(
                "hit:{}:{}:{}:{}",
                hit.chunk_id,
                hit.doc_id,
                hit.score,
                hit.snippet.is_empty()
            ));
        }
        for document in &outcome.documents {
            parts.push(format!(
                "doc:{}:{}:{}",
                document.doc_id,
                document.candidates.len(),
                document.score
            ));
        }
        for ranked in &outcome.ranked_hits {
            parts.push(format!(
                "ranked:{}:{}:{}",
                ranked.doc_id, ranked.passage_id.0, ranked.score
            ));
        }
        parts.push(format!("dedupe:{:?}", outcome.dedupe));
        parts.push(format!("rerank:{:?}", outcome.rerank));
        parts.push(format!("depths:{:?}", outcome.candidate_depths));
        parts.push(format!(
            "events:{}",
            outcome
                .events
                .iter()
                .map(|event| match event {
                    RankingEvent::Stage(stage) => format!(
                        "{:?}",
                        RankingEvent::Stage(StageEvent {
                            duration_ns: 0,
                            ..*stage
                        })
                    ),
                    degraded => format!("{degraded:?}"),
                })
                .collect::<Vec<_>>()
                .join(";")
        ));
        parts.join("|")
    }

    let base_config = RankingConfig::default();
    let vector = dense_vec(3);
    let extensions = vec!["pdf".to_string()];
    let environment = seeky_search::QueryEnvironment {
        now_ns: Some(1_795_966_200_000_000_000),
        utc_offset_minutes: 0,
        extensions: &extensions,
        folders: None,
    };
    let observe = |store: &FakeStore, query: &str, config: &RankingConfig| {
        fingerprint(
            &run_ranking_in(store, query, Some(&vector), 10, config, &environment)
                .expect("probe run"),
        )
    };
    // A length knob is only observable on a corpus whose passages differ in
    // length; every other probe uses the standard small store (WP-4.6).
    let probe_store = |name: &str| {
        if name.starts_with("length.") {
            length_probe_store()
        } else {
            small_store()
        }
    };

    // (knob, probe query, mutation). The query exercises the knob: a class
    // rule is only observable for a query that it matches, and a filter knob
    // only for a query that contains filter syntax.
    type Threaded = (&'static str, &'static str, fn(&mut RankingConfig));
    let threaded: Vec<Threaded> = vec![
        ("version", "any", |config| config.version = 5),
        ("candidate.filename", "any", |config| {
            config.candidate.filename = 1;
        }),
        ("candidate.lexical", "any", |config| {
            config.candidate.lexical = 1;
        }),
        ("candidate.dense", "any", |config| {
            config.candidate.dense = 1;
        }),
        ("candidate.passages_per_document", "any", |config| {
            config.candidate.passages_per_document = 1;
        }),
        ("document.passages_per_document", "any", |config| {
            config.document.passages_per_document = 1;
        }),
        ("dedupe.enabled", "any", |config| {
            config.dedupe.enabled = false;
        }),
        ("rerank.enabled", "any", |config| {
            config.rerank.enabled = true;
        }),
        ("diversity.enabled", "any", |config| {
            config.diversity.enabled = true;
        }),
        ("snippets.enabled", "any", |config| {
            config.snippets.enabled = false;
        }),
        ("query.filters_enabled", "budget ext:pdf", |config| {
            config.query.filters_enabled = false;
        }),
        ("query.date_locales", "today", |config| {
            config.query.date_locales = vec![seeky_core::DateLocale::Pt];
        }),
        (
            "query.class_rules.identifier_requires_no_phrase",
            "\"annual report\" 123e4567-e89b-12d3-a456-426614174000",
            |config| {
                config.query.class_rules.identifier_requires_no_phrase = false;
            },
        ),
        (
            "query.class_rules.navigational_max_phrase_terms",
            "\"alpha beta gamma\"",
            |config| {
                config.query.class_rules.navigational_max_phrase_terms = 1;
            },
        ),
        // WP-4.6: the dense calibration is observable only through the gate and
        // the bucket table it enables, so each probe sets both (a neutral table
        // with the gate on, or the gate on with a non-neutral bucket, is the
        // identity by construction, R38).
        ("length.dense_min_tokens", "chunk text", |config| {
            config.length.dense_min_tokens = Some(1);
            config.length.buckets[0].factor = 0.5;
        }),
        ("length.buckets", "chunk text", |config| {
            config.length.dense_min_tokens = Some(1);
            config.length.buckets[0].factor = 0.25;
        }),
        // The values of the score need the counts of a real index; the test
        // `every_value_of_the_score_reaches_it` of `seeky-engine` probes them.
    ];
    // The weight of the reranker acts only with a model (R91).
    let reranker = OrdinalReranker::new();
    let reranked = |weight: f64| {
        let store = small_store();
        let (lexical, filename, vector_index) = (
            FakeLexical { store: &store },
            FakeFilename { store: &store },
            FakeVector { store: &store },
        );
        let mut config = base_config.clone();
        config.rerank.enabled = true;
        config.rerank.weight = weight;
        let wiring = RerankWiring {
            reranker: Some(&reranker),
            ..RerankWiring::none()
        };
        let outcome = search_with_ranking_reranked(
            &SearchParameters {
                query: "chunk text",
                typing: false,
                query_vector: Some(&vector),
                usual_difference: None,
                limit: 10,
                filter: None,
                filter_support: FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&lexical),
                    filename: IndexState::Ready(&filename),
                    vector: IndexState::Ready(&vector_index),
                },
                hydration: &store,
                dedupe_hydration: None,
                telemetry: false,
            },
            &config,
            None,
            &wiring,
        )
        .expect("probe run");
        fingerprint(&outcome)
    };
    assert_eq!(
        reranked(0.2),
        reranked(0.2),
        "two equal runs are told apart"
    );
    assert_ne!(
        reranked(1.0),
        reranked(0.2),
        "knob rerank.weight is not observable"
    );

    let threaded_names: Vec<&str> = threaded.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(
        observe(&small_store(), "chunk text", &base_config),
        observe(&small_store(), "chunk text", &base_config),
        "two equal runs are told apart"
    );
    for (name, query, apply) in &threaded {
        let mut config = base_config.clone();
        apply(&mut config);
        config.validate().expect("probe config is valid");
        let store = probe_store(name);
        assert_ne!(
            observe(&store, query, &config),
            observe(&store, query, &base_config),
            "knob {name} is not observable"
        );
    }
    // Every inert knob is named, and no knob is both threaded and inert.
    for name in INERT {
        assert!(
            !threaded_names.contains(name),
            "{name} is both threaded and inert"
        );
    }
    assert_eq!(INERT.len(), 20, "the inert list is the §4.2 remainder");
}

// ---------------------------------------------------------------------------
// Reranker integration (WP-4.8; R44-R49)
// ---------------------------------------------------------------------------

/// Cross-encoder double: scores the passage ordinal, so the reranked order is
/// the reverse of the refined one. Deterministic, no model, no clock.
struct OrdinalReranker {
    descriptor: ActiveModelDescriptor,
    calls: AtomicUsize,
}

impl OrdinalReranker {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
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
                preprocessing: "tok-v1/192/right/1/in_graph/true".into(),
                sha256: "b".repeat(64),
            },
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl CrossEncoderReranker for OrdinalReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn output_activation(&self) -> OutputActivation {
        OutputActivation::Sigmoid
    }

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> std::result::Result<Vec<f32>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        // The fixture text is "chunk {id} text"; prefer the later passages so
        // the reranked ordering is observably different from the one before it.
        Ok(passages
            .iter()
            .map(|text| {
                let id: i64 = text
                    .split_whitespace()
                    .nth(1)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                match id {
                    4 => 0.9,
                    2 => 0.8,
                    3 => 0.2,
                    _ => 0.1,
                }
            })
            .collect())
    }
}

/// Keeps every text that it is asked to read.
struct KeepingReranker {
    descriptor: ActiveModelDescriptor,
    read: Mutex<Vec<String>>,
}

impl CrossEncoderReranker for KeepingReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> std::result::Result<Vec<f32>, InferError> {
        let mut read = self.read.lock().unwrap();
        read.extend(passages.iter().map(|passage| (*passage).to_string()));
        Ok(passages.iter().map(|_| 0.5).collect())
    }
}

/// A [`FakeStore`] that also says where its one file stands below its root.
struct Placed<'a> {
    store: &'a FakeStore,
    below_root: &'a str,
}

impl Hydration for Placed<'_> {
    fn hydrate(&self, ids: &[PassageId]) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.store.hydrate(ids)
    }

    fn hydrate_files(
        &self,
        files: &[FileId],
    ) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.store.hydrate_files(files)
    }

    fn matching_files(&self, filter: &ResolvedFilter) -> std::result::Result<FileSet, StoreError> {
        self.store.matching_files(filter)
    }

    fn places(&self, units: &[UnitRef]) -> std::result::Result<Vec<UnitPlace>, StoreError> {
        Ok(units
            .iter()
            .map(|&unit| UnitPlace {
                unit,
                file: FileId(unit.id()),
                ordinal: 0,
                rel_path: self.below_root.to_string(),
                text_hash: None,
            })
            .collect())
    }
}

#[test]
fn the_reranker_reads_the_name_and_folders_before_the_passage_only_when_asked() {
    // One line with the folders below the root and the name without its
    // extension, before the hidden context and the passage, so that the token
    // budget cuts the passage and never the name. The cache of the scores does
    // not give the score of one name to another (SPEC-0010-R47).
    let mut chunk = context(1, "bill", 0, 40, "txt");
    chunk.doc_context = Some("march 2026".into());
    let store = FakeStore::new(vec![chunk], vec![(1, 1.0)], vec![], vec![], true);
    let reranker = KeepingReranker {
        descriptor: OrdinalReranker::new().descriptor,
        read: Mutex::new(Vec::new()),
    };
    let cache = RerankCache::new(16);
    let read = |with_name: bool, below_root: &str| -> Vec<String> {
        let lexical = FakeLexical { store: &store };
        let placed = Placed {
            store: &store,
            below_root,
        };
        let mut config = reranking_config();
        config.rerank.with_name = with_name;
        let outcome = search_with_ranking_reranked(
            &SearchParameters {
                query: "chunk",
                typing: false,
                query_vector: None,
                usual_difference: None,
                limit: 5,
                filter: None,
                filter_support: FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&lexical),
                    filename: IndexState::Off,
                    vector: IndexState::Off,
                },
                hydration: &placed,
                dedupe_hydration: None,
                telemetry: false,
            },
            &config,
            None,
            &RerankWiring {
                reranker: Some(&reranker),
                cache: Some(&cache),
                ..RerankWiring::none()
            },
        )
        .expect("reranked");
        assert!(outcome.rerank.is_applied());
        assert_eq!(outcome.hits[0].snippet, "chunk 1 text");
        std::mem::take(&mut *reranker.read.lock().unwrap())
    };

    let path = "reports/2026/budget plan.txt";
    assert_eq!(read(false, path), ["march 2026\nchunk 1 text"]);
    assert_eq!(
        read(true, path),
        ["reports/2026/budget plan\nmarch 2026\nchunk 1 text"]
    );
    assert_eq!(read(true, path), Vec::<String>::new(), "from the cache");
    assert_eq!(
        read(true, "reports/2027/budget plan.txt"),
        ["reports/2027/budget plan\nmarch 2026\nchunk 1 text"]
    );
}

#[test]
fn a_blocking_pass_that_stops_before_the_reranker_ends_in_the_same_list() {
    // SPEC-0010-R45: the caller gives its reads back between the two parts.
    let store = three_document_store();
    let config = reranking_config();
    let reranker = OrdinalReranker::new();
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        ..RerankWiring::none()
    };
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let parameters = SearchParameters {
        query: "chunk",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 10,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Ready(&lexical),
            filename: IndexState::Ready(&filename),
            vector: IndexState::Off,
        },
        hydration: &store,
        dedupe_hydration: Some(&store),
        telemetry: false,
    };
    let whole = search_with_ranking_reranked(&parameters, &config, None, &wiring).expect("whole");
    assert!(whole.rerank.is_applied());

    let environment = QueryEnvironment::default();
    let first = search_until_reranked_in(&parameters, &config, &environment, &wiring, None)
        .expect("first part");
    assert!(matches!(first, BlockingPass::Rerank(_)), "a model reads");
    let calls = reranker.calls();
    let parts = finish_blocking_pass(first, &config, &wiring, None).expect("second part");
    assert_eq!(
        reranker.calls(),
        calls + 1,
        "the second part asks the model"
    );
    assert_eq!(hit_ids(&parts), hit_ids(&whole));
    assert_eq!(parts.rerank, whole.rerank);

    assert_eq!(parts.ranked_hits, whole.ranked_hits);
    assert_eq!(stage_events(&parts), stage_events(&whole));

    // Without a model there is nothing to stop for.
    let none = RerankWiring::none();
    let first = search_until_reranked_in(&parameters, &config, &environment, &none, None)
        .expect("one part");
    assert!(matches!(first, BlockingPass::Done(_)));
}

/// A clock that says how long a search has taken so far.
struct UsedTime(u64);

impl RerankTime for UsedTime {
    fn now_ms(&self) -> u64 {
        self.0
    }
}

/// The word "chunk" over the three documents, without dense retrieval.
fn three_document_parameters<'a>(
    store: &'a FakeStore,
    lexical: &'a FakeLexical<'a>,
    filename: &'a FakeFilename<'a>,
) -> SearchParameters<'a> {
    SearchParameters {
        query: "chunk",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 10,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Ready(lexical),
            filename: IndexState::Ready(filename),
            vector: IndexState::Off,
        },
        hydration: store,
        dedupe_hydration: Some(store),
        telemetry: false,
    }
}

/// Keeps what was emitted and does `at_refined` while the list is not final.
struct Emissions<F: FnMut()> {
    seen: Vec<(Emission, bool)>,
    at_refined: F,
}

impl<F: FnMut()> EmissionObserver for Emissions<F> {
    fn emit(&mut self, payload: EmissionPayload) -> bool {
        self.seen.push((payload.emission, payload.is_final));
        if payload.emission == Emission::Refined && !payload.is_final {
            (self.at_refined)();
        }
        true
    }
}

#[derive(Default)]
struct KeptState(Option<RefinedState>);

impl RefinedHandoffSink for KeptState {
    fn publish(&mut self, state: RefinedState) {
        self.0 = Some(state);
    }
}

/// One session pass over the three documents that began at `started`.
fn session_from<F: FnMut()>(
    started: Instant,
    wiring: &RerankWiring<'_>,
    observer: &mut Emissions<F>,
    handoff: Option<&mut KeptState>,
) {
    let store = three_document_store();
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let mut dense = NoDenseQuery;
    let mut options = ProgressiveOptions {
        observer,
        dense: &mut dense,
        stop_after: None,
        started,
        handoff: handoff.map(|kept| kept as &mut dyn RefinedHandoffSink),
    };
    search_progressive(
        &three_document_parameters(&store, &lexical, &filename),
        &reranking_config(),
        None,
        &QueryEnvironment::default(),
        wiring,
        &SnippetWiring::none(),
        &mut options,
    )
    .expect("session pass");
}

fn budget_time() -> Duration {
    Duration::from_millis(S6_RERANK_BUDGET_MS)
}

#[test]
fn the_reranker_gets_only_the_time_that_the_search_has_left() {
    // SPEC-0010-R44: three pairs at 100 ms each need 300 ms of the 500.
    let store = three_document_store();
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    for (used, per_pair_ms, read) in [
        (150, Some(100.0), true),
        (300, Some(100.0), false),
        (S6_RERANK_BUDGET_MS, None, false),
    ] {
        let reranker = OrdinalReranker::new();
        let clock = UsedTime(used);
        let wiring = RerankWiring {
            reranker: Some(&reranker),
            per_pair_ms,
            clock: Some(&clock),
            ..RerankWiring::none()
        };
        let outcome = search_with_ranking_reranked(
            &three_document_parameters(&store, &lexical, &filename),
            &reranking_config(),
            None,
            &wiring,
        )
        .expect("search");
        assert_eq!(outcome.rerank.is_applied(), read, "after {used} ms");
        assert_eq!(reranker.calls(), usize::from(read), "after {used} ms");
    }
}

#[test]
fn a_blocking_search_counts_the_time_before_its_reranker_part() {
    // SPEC-0010-R44: the time counts from the start of the search.
    let store = three_document_store();
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let reranker = OrdinalReranker::new();
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        ..RerankWiring::none()
    };
    let config = reranking_config();
    let first = search_until_reranked_in(
        &three_document_parameters(&store, &lexical, &filename),
        &config,
        &QueryEnvironment::default(),
        &wiring,
        None,
    )
    .expect("first part");
    // Not a wait for anything: the search takes all of its time here.
    std::thread::sleep(budget_time());
    let outcome = finish_blocking_pass(first, &config, &wiring, None).expect("second part");
    assert_eq!(
        outcome.rerank,
        RerankOutcome::Skipped {
            reason: SkipReason::Budget
        }
    );
    assert_eq!(reranker.calls(), 0);
}

#[test]
fn a_session_counts_the_time_from_its_start_to_the_reranker() {
    // SPEC-0010-R44: 400 ms before the pass and 100 ms after its `Refined`
    // list are all of the time.
    let reranker = OrdinalReranker::new();
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        ..RerankWiring::none()
    };
    let mut observer = Emissions {
        seen: Vec::new(),
        // Not a wait for anything: the search takes its time here.
        at_refined: || std::thread::sleep(Duration::from_millis(100)),
    };
    let started = Instant::now()
        .checked_sub(Duration::from_millis(S6_RERANK_BUDGET_MS - 100))
        .expect("an earlier instant");
    session_from(started, &wiring, &mut observer, None);
    assert_eq!(reranker.calls(), 0);
}

#[test]
fn a_session_that_has_used_its_time_ends_at_its_refined_list() {
    // SPEC-0010-R44: the clock that the reranker reads also decides whether
    // another list follows.
    let reranker = OrdinalReranker::new();
    let clock = UsedTime(S6_RERANK_BUDGET_MS);
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        clock: Some(&clock),
        ..RerankWiring::none()
    };
    let mut observer = Emissions {
        seen: Vec::new(),
        at_refined: || {},
    };
    session_from(Instant::now(), &wiring, &mut observer, None);
    let refined: Vec<bool> = observer
        .seen
        .iter()
        .filter(|(emission, _)| *emission == Emission::Refined)
        .map(|(_, is_final)| *is_final)
        .collect();
    assert_eq!(refined, [true]);
    assert_eq!(reranker.calls(), 0);
}

#[test]
fn the_upgrade_of_a_kept_list_counts_from_its_own_request() {
    // SPEC-0002-R62, SPEC-0010-R44: the upgrade is a new request. The time of
    // the search that kept the list is not its time.
    let reranker = OrdinalReranker::new();
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        ..RerankWiring::none()
    };
    let long_ago = Instant::now()
        .checked_sub(budget_time())
        .expect("an earlier instant");
    let mut observer = Emissions {
        seen: Vec::new(),
        at_refined: || {},
    };
    let mut kept = KeptState::default();
    session_from(long_ago, &wiring, &mut observer, Some(&mut kept));
    let state = kept.0.expect("a kept list");
    assert_eq!(reranker.calls(), 0, "the first search had no time left");

    for (started, calls) in [(long_ago, 0), (Instant::now(), 1)] {
        let mut dense = NoDenseQuery;
        let mut options = ProgressiveOptions {
            observer: &mut observer,
            dense: &mut dense,
            stop_after: None,
            started,
            handoff: None,
        };
        search_reranked_from_refined(
            state.clone(),
            &reranking_config(),
            None,
            &wiring,
            &SnippetWiring::none(),
            &mut options,
        )
        .expect("upgrade");
        assert_eq!(reranker.calls(), calls);
    }
}

/// Paragraph IDs of one outcome's hits, for order comparisons.
fn hit_ids(outcome: &RankingOutcome) -> Vec<i64> {
    outcome.hits.iter().map(|hit| hit.chunk_id).collect()
}

/// Run the pipeline with an explicit reranker wiring (WP-4.8).
fn run_ranking_reranked(
    store: &FakeStore,
    query: &str,
    query_vector: Option<&[f32]>,
    limit: usize,
    config: &RankingConfig,
    wiring: &RerankWiring<'_>,
) -> Result<RankingOutcome, RankingError> {
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let vector = FakeVector { store };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Ready(&vector),
    };
    search_with_ranking_reranked(
        &SearchParameters {
            query,
            typing: false,
            query_vector,
            usual_difference: None,
            limit,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage,
            hydration: store,
            dedupe_hydration: Some(store),
            telemetry: false,
        },
        config,
        None,
        wiring,
    )
}

#[test]
fn reranked_order_replaces_refined_order() {
    // SPEC-0010-R91: what the reranker adds can change the order, and the
    // reranked emission never runs a second Document stage.
    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            // More than any two scores differ, so the reranker has its say.
            weight: 1.0,
            ..RerankConfig::default()
        },
        // The diversity selection is tested in `diversity` and by R54.
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let refined =
        run_ranking(&store, "chunk", Some(&dense_vec(3)), 10, &config, None).expect("ranking");
    // No model wired: the refined ordering is final (R48).
    assert_eq!(
        refined.rerank,
        RerankOutcome::Skipped {
            reason: SkipReason::NoModel
        }
    );
    assert!(refined.events.iter().any(|event| matches!(
        event,
        RankingEvent::Degraded {
            emission: Emission::Reranked,
            stage: RankingStage::Rerank,
            ..
        }
    )));

    let reranker = OrdinalReranker::new();
    let cache = RerankCache::new(64);
    let reranked = run_ranking_reranked(
        &store,
        "chunk",
        Some(&dense_vec(3)),
        10,
        &config,
        &RerankWiring {
            reranker: Some(&reranker),
            cache: Some(&cache),
            per_pair_ms: None,
            clock: None,
            cost_sink: None,
        },
    )
    .expect("ranking");
    assert!(reranked.rerank.is_applied());
    assert!(reranker.calls() > 0);

    let before: Vec<i64> = refined.hits.iter().map(|hit| hit.chunk_id).collect();
    let after: Vec<i64> = reranked.hits.iter().map(|hit| hit.chunk_id).collect();
    assert_ne!(
        before, after,
        "the reranked ordering replaced the refined one"
    );
    assert_eq!(after[0], 4, "the highest cross-encoder score leads");
    let mut sorted_before = before.clone();
    let mut sorted_after = after.clone();
    sorted_before.sort_unstable();
    sorted_after.sort_unstable();
    assert_eq!(
        sorted_before, sorted_after,
        "no unit is invented or lost (R6)"
    );

    // R5: the reranked emission reports its three stages in canonical order.
    let stages: Vec<RankingStage> = reranked
        .events
        .iter()
        .filter_map(|event| match event {
            RankingEvent::Stage(stage) if stage.emission == Emission::Reranked => Some(stage.stage),
            _ => None,
        })
        .collect();
    assert_eq!(
        stages,
        vec![
            RankingStage::Rerank,
            RankingStage::Reaggregate,
            RankingStage::Diversify
        ]
    );
    assert!(!stages.contains(&RankingStage::Document));
}

/// Three one-passage documents. The names of `first` and `last` match; the
/// cross-encoder double scores `middle` highest.
fn three_document_store() -> FakeStore {
    FakeStore::new(
        vec![
            context(1, "first", 0, 40, "pdf"),
            context(2, "middle", 0, 40, "pdf"),
            context(3, "last", 0, 40, "pdf"),
        ],
        vec![(1, 3.0), (2, 2.0), (3, 1.0)],
        vec![(1, 1), (3, 3)],
        vec![],
        true,
    )
}

/// Run the three documents with the reranker on and no diversity selection.
fn rerank_three_documents(config: &RankingConfig) -> RankingOutcome {
    let reranker = OrdinalReranker::new();
    let outcome = run_ranking_reranked(
        &three_document_store(),
        "chunk",
        None,
        10,
        config,
        &RerankWiring {
            reranker: Some(&reranker),
            cache: None,
            per_pair_ms: None,
            clock: None,
            cost_sink: None,
        },
    )
    .expect("reranked");
    assert!(outcome.rerank.is_applied());
    outcome
}

fn reranking_config() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    config.diversity.enabled = false;
    config
}

#[test]
fn reranked_pass_reports_reaggregate_not_document() {
    // SPEC-0010-R5: the order after the reranker is the `Reaggregate` stage of
    // the `Reranked` emission. The `Document` stage does not run again.
    let outcome = rerank_three_documents(&reranking_config());
    let runs = |wanted: RankingStage| -> Vec<(Emission, StageSwitch)> {
        outcome
            .events
            .iter()
            .filter_map(|event| match event {
                RankingEvent::Stage(stage) if stage.stage == wanted => {
                    Some((stage.emission, stage.switch))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        runs(RankingStage::Reaggregate),
        vec![(Emission::Reranked, StageSwitch::Enabled)]
    );
    assert_eq!(
        runs(RankingStage::Document),
        vec![(Emission::Hybrid, StageSwitch::Enabled)]
    );
}

#[test]
fn absent_reranker_keeps_refined_order() {
    // SPEC-0010-R48: an absent model is a typed skip with the refined hits.
    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let refined =
        run_ranking(&store, "chunk", Some(&dense_vec(3)), 10, &config, None).expect("ranking");
    let absent = run_ranking_reranked(
        &store,
        "chunk",
        Some(&dense_vec(3)),
        10,
        &config,
        &RerankWiring::none(),
    )
    .expect("ranking");
    assert_eq!(hit_ids(&refined), hit_ids(&absent));
    assert_eq!(refined.rerank, absent.rerank);
}

#[test]
fn failed_rerank_call_keeps_the_refined_order() {
    // SPEC-0010-R48: a typed inference error never changes the ordering.
    struct FailingReranker(OrdinalReranker);

    impl CrossEncoderReranker for FailingReranker {
        fn descriptor(&self) -> &ActiveModelDescriptor {
            self.0.descriptor()
        }

        fn score_pairs(
            &self,
            _query: &str,
            _passages: &[&str],
            _options: RerankOptions,
            _cancel: &CancelToken,
        ) -> std::result::Result<Vec<f32>, InferError> {
            Err(InferError::Runtime {
                provider: ProviderKind::Cpu,
                code: 1,
            })
        }
    }

    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let refined =
        run_ranking(&store, "chunk", Some(&dense_vec(3)), 10, &config, None).expect("ranking");
    let failing = FailingReranker(OrdinalReranker::new());
    let cache = RerankCache::new(16);
    let outcome = run_ranking_reranked(
        &store,
        "chunk",
        Some(&dense_vec(3)),
        10,
        &config,
        &RerankWiring {
            reranker: Some(&failing),
            cache: Some(&cache),
            per_pair_ms: None,
            clock: None,
            cost_sink: None,
        },
    )
    .expect("a failed rerank still returns a result");
    assert_eq!(hit_ids(&refined), hit_ids(&outcome));
    assert_eq!(
        outcome.rerank,
        RerankOutcome::Applied {
            pairs: 0,
            reduced_by_budget: 0,
            degraded: Some(seeky_core::DegradeReason::RerankerError),
        }
    );
}

// ---------------------------------------------------------------------------
// Near-duplicate collapse at the pipeline level (SPEC-0010 R28-R33, WP-4.5)
// ---------------------------------------------------------------------------

fn identity(doc: &str, content_hash: [u8; 32], simhash: u64, ext: &str) -> DocumentDigest {
    DocumentDigest {
        doc_id: doc.to_string(),
        content_hash: Some(content_hash),
        simhash: Some(simhash),
        ext: ext.to_string(),
        size: 100,
        modified_ns: 1_000,
        rel_path: format!("{doc}.{ext}"),
        version_group: None,
        duplicate_cluster: None,
    }
}

/// `small_store` with `b` as a copy of `a`: passage 3 of `b` is passage 1.
/// `shown` is the passage that stands for both.
fn store_with_a_copy(shown: i64, other: i64) -> FakeStore {
    let mut store = small_store();
    let passage = |id| UnitRef::Passage(PassageId(id));
    store.copies = vec![CopyGroup {
        units: vec![
            (passage(1), Some(passage(shown))),
            (passage(3), Some(passage(shown))),
            (passage(2), None),
        ],
        joined: 1,
        others: 1,
        named: vec![FileId(other)],
    }];
    store.chunks.push(ChunkContext {
        unit: UnitRef::File(FileId(other)),
        ..context(other, "the-other", 0, 0, "txt")
    });
    store
}

#[test]
fn a_copy_of_another_list_gives_its_evidence_to_the_shown_one() {
    // SPEC-0010-R76, R33: only `b` is shown. The text of `a` is in the lexical
    // list and in the names; its evidence counts for `b`, and `a` is named.
    let mut store = store_with_a_copy(3, 1);
    store.lexical = vec![(1, 3.0), (4, 1.0)];
    store.filename = Vec::new();
    store.embeddings = vec![(3, dense_vec(3)), (4, dense_vec(1))];
    let config = RankingConfig {
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        rerank: RerankConfig {
            enabled: false,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };

    let outcome =
        run_ranking(&store, "any", Some(&dense_vec(3)), 10, &config, None).expect("ranking");

    let documents: Vec<&str> = outcome.hits.iter().map(|hit| hit.doc_id.as_str()).collect();
    assert_eq!(documents, ["b", "c"]);
    let shown = &outcome.hits[0];
    assert_eq!(shown.chunk_id, 3);
    assert_eq!(shown.matched, ["bm25", "semantic"]);
    let copies = shown.copies.as_ref().expect("the shown file has a copy");
    assert_eq!(copies.count, 1);
    assert_eq!(copies.files.len(), 1);
    assert_eq!(copies.files[0].doc_id, "the-other");
    assert!(outcome.hits[1].copies.is_none());
    assert_eq!(outcome.dedupe.expect("the stage ran").exact_collapsed, 1);
    assert_eq!(
        outcome.ranked_hits[0].ranks.len(),
        2,
        "one rank in each of the two lists"
    );
}

#[test]
fn disabled_dedupe_joins_no_copies() {
    // SPEC-0010-R12
    let store = store_with_a_copy(3, 1);
    let config = RankingConfig {
        dedupe: DedupeConfig {
            enabled: false,
            ..DedupeConfig::default()
        },
        ..RankingConfig::default()
    };

    let outcome = run_ranking(&store, "any", None, 10, &config, None).expect("ranking");

    assert!(outcome.hits.iter().any(|hit| hit.doc_id == "a"));
    assert!(outcome.hits.iter().any(|hit| hit.doc_id == "b"));
    assert!(outcome.hits.iter().all(|hit| hit.copies.is_none()));
}

#[test]
fn missing_dedupe_hydration_is_a_counted_no_op() {
    // SPEC-0010-R30: without a dedupe seam every document is unique and
    // counted, never a panic or a guess.
    let store = small_store();
    let config = RankingConfig {
        // The dedupe report covers the pre-diversity document set; the
        // diversity stage has its own tests.
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let outcome = run_ranking(&store, "any", None, 10, &config, None).expect("ranking");
    let documents = outcome.documents.len();
    assert!(documents > 0);
    assert_eq!(outcome.duplicates.len(), 0);
    assert_eq!(
        outcome.dedupe.expect("the stage ran").missing_digest,
        documents,
        "every document without a digest is counted once"
    );
}

// ---------------------------------------------------------------------------
// Snippet engine at the pipeline call site (WP-4.10; SPEC-0011-R2, R16, R23, R26, R30, R31)
// ---------------------------------------------------------------------------

/// A passage long enough that the default window must clip it.
fn long_text(index: usize) -> String {
    let sentence =
        "O orçamento anual cresceu de forma significativa em todas as áreas da organização.";
    format!(
        "Relatório {index}. {sentence} {sentence} {sentence} {sentence} Fim do relatório {index}."
    )
}

/// Three long passages, one per document, ranked 1-2-3 by the lexical channel
/// and, with a query vector, by meaning.
fn long_store() -> FakeStore {
    let mut chunks = Vec::new();
    for (index, chunk_id) in [1_i64, 2, 3].into_iter().enumerate() {
        let mut chunk = context(
            chunk_id,
            &format!("doc{chunk_id}"),
            index as i64 * 500,
            index as i64 * 500 + 400,
            "txt",
        );
        chunk.text = long_text(chunk_id as usize);
        chunks.push(chunk);
    }
    FakeStore::new(
        chunks,
        vec![(1, 3.0), (2, 2.0), (3, 1.0)],
        vec![],
        vec![(1, dense_vec(3)), (2, dense_vec(2)), (3, dense_vec(1))],
        true,
    )
}

#[test]
fn heuristic_snippets_work_without_any_model() {
    // SPEC-0011-R23: the deployed no-model wiring dresses every hit.
    let store = long_store();
    let config = RankingConfig {
        // Snippets dress the results the ranking shows; diversity selection is
        // not part of this requirement.
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let outcome = run_ranking_in(
        &store,
        "orçamento",
        None,
        3,
        &config,
        &seeky_search::QueryEnvironment::default(),
    )
    .expect("search");
    assert!(outcome.hits.iter().all(|hit| !hit.snippet.is_empty()));
    let report = outcome.snippets.expect("snippet report");
    assert_eq!(report.computed, 3);
    assert_eq!(report.degraded, 0);
    for hit in &outcome.hits {
        let chunk = store
            .chunks
            .iter()
            .find(|chunk| chunk.unit.id() == hit.chunk_id)
            .expect("chunk");
        assert!(chunk.text.contains(hit.snippet.as_str()), "not a slice");
        assert!(!hit.snippet.contains('…'));
    }
    assert!(!outcome.events.iter().any(|event| matches!(
        event,
        RankingEvent::Degraded {
            stage: RankingStage::Snippets,
            ..
        }
    )));
}

#[test]
fn v1_snippet_is_the_bare_slice() {
    // SPEC-0011-R5, R31: the v1 string is the snippet text, with no marker.
    let mut chunk = context(1, "doc1", 0, 400, "txt");
    chunk.text = format!("{}\n\tfim", "palavra ".repeat(80));
    let store = FakeStore::new(vec![chunk.clone()], vec![(1, 1.0)], vec![], vec![], true);
    let config = RankingConfig::default();
    let outcome = run_ranking_in(
        &store,
        "palavra",
        None,
        1,
        &config,
        &seeky_search::QueryEnvironment::default(),
    )
    .expect("search");
    let snippet = &outcome.hits[0].snippet;
    assert!(!snippet.contains('…'));
    assert!(!snippet.starts_with('…'));
    assert!(chunk.text.contains(snippet.as_str()));
}

#[test]
fn snippet_degradation_reports_the_snippets_stage() {
    // SPEC-0011-R26, R30: an absent model scorer degrades in the Snippets stage
    // and the heuristic still dresses the result.
    let store = long_store();
    let mut config = RankingConfig::default();
    config.snippets.engine = seeky_core::SnippetEngineKind::BiEncoder;
    let outcome = run_ranking_in(
        &store,
        "orçamento",
        None,
        1,
        &config,
        &seeky_search::QueryEnvironment::default(),
    )
    .expect("search");
    assert!(!outcome.hits[0].snippet.is_empty());
    assert!(outcome.events.iter().any(|event| matches!(
        event,
        RankingEvent::Degraded {
            emission: Emission::Refined,
            stage: RankingStage::Snippets,
            reason: seeky_core::DegradeReason::SnippetScorerAbsent,
        }
    )));
}

/// Each list of one progressive pass, with the calls of the scorer before it.
struct CallsAtEmission<'a> {
    scorer: &'a CountingScorer,
    lists: Vec<(seeky_search::EmissionPayload, usize)>,
}

impl seeky_search::EmissionObserver for CallsAtEmission<'_> {
    fn emit(&mut self, payload: seeky_search::EmissionPayload) -> bool {
        self.lists.push((payload, self.scorer.calls()));
        true
    }
}

/// One progressive pass over the lexical and filename indexes of `store`.
fn run_lists(
    store: &FakeStore,
    query: &str,
    config: &RankingConfig,
    cancel: Option<&CancelToken>,
    snippets: &seeky_search::SnippetWiring<'_>,
    observer: &mut dyn seeky_search::EmissionObserver,
) -> Result<RankingOutcome, RankingError> {
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let mut dense = seeky_search::NoDenseQuery;
    let mut options = seeky_search::ProgressiveOptions {
        observer,
        dense: &mut dense,
        stop_after: None,
        started: std::time::Instant::now(),
        handoff: None,
    };
    search_with_ranking_progressive_in(
        &SearchParameters {
            query,
            typing: false,
            query_vector: None,
            usual_difference: None,
            limit: 5,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
            },
            hydration: store,
            dedupe_hydration: Some(store),
            telemetry: false,
        },
        config,
        cancel,
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        snippets,
        &mut options,
    )
}

#[test]
fn the_first_lists_ask_no_snippet_model() {
    // SPEC-0002-R80: `Instant` and `Hybrid` use the heuristic scorer, also when
    // a model is configured, and report no fallback for it.
    let store = long_store();
    let mut config = RankingConfig::default();
    config.snippets.engine = seeky_core::SnippetEngineKind::BiEncoder;
    let scorer = CountingScorer::new();
    let mut observer = CallsAtEmission {
        scorer: &scorer,
        lists: Vec::new(),
    };
    let wiring = seeky_search::SnippetWiring {
        scorer: Some(&scorer),
        clock: None,
        headroom_ms: None,
    };
    run_lists(&store, "orçamento", &config, None, &wiring, &mut observer).expect("search");

    let emissions: Vec<Emission> = observer
        .lists
        .iter()
        .map(|(list, _)| list.emission)
        .collect();
    assert_eq!(
        emissions,
        vec![Emission::Instant, Emission::Hybrid, Emission::Refined]
    );
    for (list, calls) in &observer.lists[..2] {
        assert_eq!(*calls, 0, "{:?} asked the model", list.emission);
        assert!(!list.hits.is_empty());
        for (hit, snippet) in list.hits.iter().zip(&list.snippets) {
            assert!(!hit.snippet.is_empty(), "{:?}", list.emission);
            assert_eq!(
                snippet.as_ref().map(|snippet| snippet.strategy),
                Some(seeky_core::SnippetStrategy::Heuristic)
            );
        }
        assert!(
            !list
                .events
                .iter()
                .any(|event| matches!(event, RankingEvent::Degraded { .. })),
            "{:?}",
            list.events
        );
    }
    // The model is asked for each hit of the list of the settings: nothing of a
    // heuristic list is taken over for it.
    let (refined, calls) = &observer.lists[2];
    assert_eq!(*calls, refined.hits.len());

    // A code ends at `Hybrid`, so its blocking search asks no model either.
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let outcome = seeky_search::search_with_ranking_layered_in(
        &SearchParameters {
            query: "INV20240017",
            typing: false,
            query_vector: None,
            usual_difference: None,
            limit: 5,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
            },
            hydration: &store,
            dedupe_hydration: Some(&store),
            telemetry: false,
        },
        &config,
        None,
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &wiring,
    )
    .expect("search");
    assert_eq!(
        scorer.calls(),
        refined.hits.len(),
        "the blocking list asked"
    );
    assert!(!outcome.hits.is_empty());
    assert!(outcome.hits.iter().all(|hit| !hit.snippet.is_empty()));
}

#[test]
fn a_later_list_takes_over_the_snippet_of_the_same_passage() {
    // SPEC-0002-R80, SPEC-0011-R15: the same passage and the same scorer give
    // the same snippet, so it is not made again. The bytes are those of a
    // search that makes each snippet once.
    let store = long_store();
    let config = RankingConfig::default();
    let scorer = CountingScorer::new();
    let mut observer = CallsAtEmission {
        scorer: &scorer,
        lists: Vec::new(),
    };
    let outcome = run_lists(
        &store,
        "orçamento",
        &config,
        None,
        &seeky_search::SnippetWiring::none(),
        &mut observer,
    )
    .expect("search");
    assert_eq!(outcome.snippets.expect("report").computed, 0);
    // A code ends at `Hybrid`: that list takes over from `Instant`.
    let code = run_lists(
        &store,
        "INV20240017",
        &config,
        None,
        &seeky_search::SnippetWiring::none(),
        &mut EmissionCollector::default(),
    )
    .expect("search");
    assert!(code.hits.iter().all(|hit| !hit.snippet.is_empty()));
    assert_eq!(code.snippets.expect("report").computed, 0);

    let fresh = run_ranking_in(
        &store,
        "orçamento",
        None,
        5,
        &config,
        &QueryEnvironment::default(),
    )
    .expect("search");
    assert!(!fresh.hits.is_empty());
    for (list, _) in &observer.lists {
        for hit in &list.hits {
            let same = fresh
                .hits
                .iter()
                .find(|other| other.chunk_id == hit.chunk_id)
                .expect("the same passages");
            assert_eq!(hit.snippet, same.snippet, "{:?}", list.emission);
        }
    }
}

#[test]
fn a_cancelled_search_stops_in_the_snippet_stage_of_the_first_lists() {
    // SPEC-0011-R17: the token is cancelled at the last read before the
    // snippets of one list, and that list is not delivered.
    for (point, delivered) in [
        (CancelPoint::Hydrate, vec![]),
        (CancelPoint::Digests, vec![Emission::Instant]),
    ] {
        let token = CancelToken::new();
        let store = long_store().with_cancel(token.clone(), point);
        let mut collector = EmissionCollector::default();
        let error = run_lists(
            &store,
            "orçamento",
            &RankingConfig::default(),
            Some(&token),
            &seeky_search::SnippetWiring::none(),
            &mut collector,
        )
        .expect_err("cancelled");
        assert!(matches!(error, RankingError::Cancelled), "{point:?}");
        let emissions: Vec<Emission> = collector
            .emissions
            .iter()
            .map(|list| list.emission)
            .collect();
        assert_eq!(emissions, delivered, "{point:?}");
    }
}

#[test]
fn snippet_knobs_are_threaded_from_config() {
    // SPEC-0011-R6, R16: the window bounds, the sentence cap, and the result
    // cap are all observable in the hit list.
    let store = long_store();
    let environment = QueryEnvironment::default();
    let base = RankingConfig {
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    let outcome =
        run_ranking_in(&store, "orçamento", None, 3, &base, &environment).expect("search");
    let base_len = outcome.hits[0].snippet.chars().count();
    assert!((200..=320).contains(&base_len), "base window {base_len}");

    let mut narrow = base.clone();
    narrow.snippets.window_min_chars = 1;
    narrow.snippets.window_max_chars = 80;
    let narrowed =
        run_ranking_in(&store, "orçamento", None, 3, &narrow, &environment).expect("search");
    assert!(narrowed.hits[0].snippet.chars().count() < base_len);

    let mut capped = base.clone();
    capped.snippets.max_results = 1;
    let capped_outcome =
        run_ranking_in(&store, "orçamento", None, 3, &capped, &environment).expect("search");
    assert!(!capped_outcome.hits[0].snippet.is_empty());
    assert!(
        capped_outcome.hits[1..]
            .iter()
            .all(|hit| hit.snippet.is_empty())
    );
    assert_eq!(capped_outcome.snippets.expect("report").beyond_cap, 2);

    let mut one_sentence = base.clone();
    one_sentence.snippets.max_sentences_examined = 1;
    let one =
        run_ranking_in(&store, "orçamento", None, 1, &one_sentence, &environment).expect("search");
    assert!(one.hits[0].snippet.chars().count() < base_len);
}

#[test]
fn filter_report_returned_counts_the_emitted_hits() {
    // SPEC-0002-R22: `returned` is the number of hits the response carries, so
    // it follows the document layer's passage cap, dedupe, and collapse. It was
    // computed from the filtered candidate pool before that layer, so a corpus
    // with several passages per file reported "4 shown" over a list of 2 rows
    // (F3 of the 2026-12-01 desktop validation).
    let chunks = vec![
        context(1, "doc-a", 0, 10, "txt"),
        context(2, "doc-a", 10, 20, "txt"),
        context(3, "doc-b", 0, 10, "txt"),
        context(4, "doc-b", 10, 20, "txt"),
    ];
    let store = FakeStore::new(
        chunks,
        vec![(1, 4.0), (2, 3.0), (3, 2.0), (4, 1.0)],
        Vec::new(),
        Vec::new(),
        false,
    );
    let filter = ResolvedFilter {
        extensions: vec!["txt".into()],
        ..ResolvedFilter::default()
    };
    let config = RankingConfig {
        candidate: seeky_core::RankingCandidateDepths {
            filename: 0,
            lexical: 8,
            dense: 0,
            visual: 0,
            passages_per_document: 8,
        },
        document: DocumentConfig {
            passages_per_document: 1,
        },
        ..RankingConfig::default()
    };
    let outcome =
        run_ranking_filtered(&store, "any", 4, &config, &filter).expect("ranking outcome");
    let report = outcome.filter.expect("filter report");
    assert!(
        report.matched > outcome.hits.len(),
        "the fixture must lose hits to the document layer: matched {} hits {}",
        report.matched,
        outcome.hits.len()
    );
    assert_eq!(
        report.returned,
        outcome.hits.len(),
        "`returned` counts the hits the response carries"
    );
}

#[test]
fn dedupe_never_resurrects_filtered_document() {
    // SPEC-0010-R20: "a" is the top-scored member of a near-duplicate pair
    // and would be the canonical result, but the request filter excludes it.
    // The backends ignore the filter (no pushdown), so the pipeline's own
    // filter must keep "a" out of the hits, the documents, and every dedupe
    // cluster, and "b" must not be collapsed into a document that was never
    // eligible.
    let chunks = vec![
        context(1, "a", 0, 10, "txt"),
        context(3, "b", 0, 10, "md"),
        context(4, "c", 0, 10, "md"),
    ];
    // The near rule pairs equal extensions only, so both are recorded as one;
    // the filter reads the passages, where "a" is a text file.
    let digests = std::collections::HashMap::from([
        ("a".to_string(), identity("a", [7; 32], 7, "md")),
        ("b".to_string(), identity("b", [8; 32], 7, "md")),
    ]);
    let store = FakeStore::new(
        chunks,
        vec![(1, 4.0), (3, 2.0), (4, 1.0)],
        Vec::new(),
        Vec::new(),
        false,
    )
    .with_digests(digests);
    let config = RankingConfig {
        candidate: seeky_core::RankingCandidateDepths {
            filename: 0,
            lexical: 8,
            dense: 0,
            visual: 0,
            passages_per_document: 8,
        },
        dedupe: DedupeConfig {
            enabled: true,
            simhash_hamming_threshold: Some(0),
            ..DedupeConfig::default()
        },
        diversity: DiversityConfig {
            enabled: true,
            ..DiversityConfig::default()
        },
        rerank: RerankConfig {
            enabled: false,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };

    // Control: unfiltered, "a" is canonical and hides "b".
    let unfiltered = run_ranking(&store, "any", None, 10, &config, None).expect("ranking");
    assert!(
        unfiltered
            .duplicates
            .iter()
            .any(|cluster| cluster.canonical == "a" && cluster.alternates == ["b"]),
        "the fixture forms the duplicate pair"
    );

    let filter = ResolvedFilter {
        extensions: vec!["md".into()],
        ..ResolvedFilter::default()
    };
    let outcome =
        run_ranking_filtered(&store, "any", 10, &config, &filter).expect("filtered ranking");
    assert!(outcome.hits.iter().all(|hit| hit.doc_id != "a"), "no hit");
    assert!(
        outcome
            .documents
            .iter()
            .all(|document| document.doc_id != "a"),
        "no document result"
    );
    assert!(
        outcome.duplicates.iter().all(|cluster| {
            cluster.canonical != "a" && cluster.alternates.iter().all(|doc| doc != "a")
        }),
        "no dedupe cluster: {:?}",
        outcome.duplicates
    );
    assert!(
        outcome.hits.iter().any(|hit| hit.doc_id == "b"),
        "the eligible duplicate is returned, not hidden behind the filtered one"
    );
}

#[test]
fn multi_chunk_file_appears_once_with_best_passage_and_unioned_tags() {
    // SPEC-0010-R9: a file with several matching chunks appears at most once
    // across blocking and progressive emissions (Instant, Hybrid, Refined),
    // does not starve other documents out of `limit`, keeps its best passage,
    // and unions match tags across its matching chunks.
    let chunks = vec![
        ChunkContext {
            text: "header chunk of the build log".into(),
            ..context(1, "build-log", 0, 30, "txt")
        },
        ChunkContext {
            text: "second chunk of the build log".into(),
            ..context(2, "build-log", 30, 60, "txt")
        },
        ChunkContext {
            text: "third chunk with strongest match".into(),
            ..context(3, "build-log", 60, 95, "txt")
        },
        ChunkContext {
            text: "fourth chunk of the build log".into(),
            ..context(4, "build-log", 95, 125, "txt")
        },
        ChunkContext {
            text: "fifth chunk with exact build error".into(),
            ..context(5, "build-log", 125, 160, "txt")
        },
        context(6, "doc-b", 0, 10, "txt"),
        context(7, "doc-c", 0, 10, "txt"),
        context(8, "doc-d", 0, 10, "txt"),
    ];
    // Chunk 3 is the highest-scoring passage of `build-log` (lexical #1 +
    // dense #1); chunk 1 is ordinal-0 and carries the filename hit; chunks
    // 2, 4, 5 also outrank doc-b/c/d in raw passage rank.
    let store = FakeStore::new(
        chunks,
        vec![
            (3, 10.0),
            (2, 9.0),
            (4, 8.0),
            (5, 7.0),
            (1, 6.0),
            (6, 5.0),
            (7, 4.0),
            (8, 3.0),
        ],
        vec![(1, 1)],
        vec![
            (3, dense_vec(4)),
            (2, dense_vec(3)),
            (4, dense_vec(3)),
            (5, dense_vec(2)),
            (6, dense_vec(2)),
            (7, dense_vec(1)),
            (8, dense_vec(1)),
        ],
        true,
    );
    let config = RankingConfig::default();
    let vector = dense_vec(4);

    // Blocking pass with limit=4: all 4 distinct files appear once each.
    let outcome = run_ranking(&store, "build log", Some(&vector), 4, &config, None)
        .expect("blocking ranking");
    assert_eq!(outcome.hits.len(), 4, "limit must not be starved by chunks");
    let unique_docs: std::collections::BTreeSet<&str> =
        outcome.hits.iter().map(|hit| hit.doc_id.as_str()).collect();
    assert_eq!(unique_docs.len(), 4, "no duplicate document in hits");
    let build_hit = outcome
        .hits
        .iter()
        .find(|hit| hit.doc_id == "build-log")
        .expect("build-log hit");
    assert_eq!(
        build_hit.chunk_id, 3,
        "best passage represents the document"
    );
    assert_eq!(
        build_hit.matched,
        vec![
            "bm25".to_string(),
            "semantic".to_string(),
            "filename".to_string()
        ],
        "filename match from chunk 1 is preserved on the document card"
    );

    // Progressive pass: every emission (Instant, Hybrid, Refined) has at most
    // one hit per document and fills all 4 distinct documents.
    struct Collector {
        emissions: Vec<seeky_search::EmissionPayload>,
    }
    impl seeky_search::EmissionObserver for Collector {
        fn emit(&mut self, payload: seeky_search::EmissionPayload) -> bool {
            self.emissions.push(payload);
            true
        }
    }
    struct StaticDense(Vec<f32>);
    impl seeky_search::DenseQuerySource for StaticDense {
        fn dense_query(&mut self) -> Option<seeky_search::DenseQuery> {
            Some(seeky_search::DenseQuery {
                vector: self.0.clone(),
                timing: None,
                usual_difference: None,
            })
        }
    }
    let mut observer = Collector {
        emissions: Vec::new(),
    };
    let mut dense = StaticDense(vector.clone());
    let mut options = seeky_search::ProgressiveOptions {
        observer: &mut observer,
        dense: &mut dense,
        stop_after: None,
        started: std::time::Instant::now(),
        handoff: None,
    };
    let lexical = FakeLexical { store: &store };
    let vector_index = FakeVector { store: &store };
    let filename = FakeFilename { store: &store };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        vector: IndexState::Ready(&vector_index),
        filename: IndexState::Ready(&filename),
    };
    let params = SearchParameters {
        query: "build log",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 4,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage,
        hydration: &store,
        dedupe_hydration: Some(&store),
        telemetry: false,
    };
    let _ = seeky_search::search_with_ranking_progressive_in(
        &params,
        &config,
        None,
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &seeky_search::SnippetWiring::none(),
        &mut options,
    )
    .expect("progressive ranking");
    assert!(observer.emissions.len() >= 3, "Instant, Hybrid, Refined");
    for payload in &observer.emissions {
        let mut seen = std::collections::BTreeSet::new();
        for hit in &payload.hits {
            assert!(
                seen.insert(hit.doc_id.as_str()),
                "duplicate doc {} in {:?} emission",
                hit.doc_id,
                payload.emission
            );
        }
        assert_eq!(
            payload.hits.len(),
            4,
            "{:?} emission fills all 4 distinct documents",
            payload.emission
        );
    }

    // Quoted phrase (SPEC-0010-R14): chunk 5 contains the exact phrase even
    // though chunk 3 had a higher score before it; the collapsed hit selects chunk 5.
    let phrase_outcome = run_ranking(
        &store,
        "\"exact build error\"",
        Some(&vector),
        4,
        &config,
        None,
    )
    .expect("phrase ranking");
    let phrase_hit = phrase_outcome
        .hits
        .iter()
        .find(|hit| hit.doc_id == "build-log")
        .expect("phrase hit");
    assert_eq!(
        phrase_hit.chunk_id, 5,
        "collapsed document hit must pick the phrase-matching passage"
    );
}

#[test]
fn progressive_refined_records_snippets_stage_enabled_and_skips_dense_on_cancel() {
    use seeky_search::{
        DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, ProgressiveOptions,
        search_progressive,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    struct CountingDense {
        calls: AtomicUsize,
    }
    impl DenseQuerySource for CountingDense {
        fn dense_query(&mut self) -> Option<DenseQuery> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Some(DenseQuery {
                vector: dense_vec(3),
                timing: None,
                usual_difference: None,
            })
        }
    }

    struct RecordingObserver {
        payloads: Vec<EmissionPayload>,
    }
    impl EmissionObserver for RecordingObserver {
        fn emit(&mut self, payload: EmissionPayload) -> bool {
            self.payloads.push(payload);
            true
        }
    }

    let store = small_store();
    let config = RankingConfig::default();
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let vector = FakeVector { store: &store };
    let params = SearchParameters {
        query: "chunk text",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 5,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Ready(&lexical),
            filename: IndexState::Ready(&filename),
            vector: IndexState::Ready(&vector),
        },
        hydration: &store,
        dedupe_hydration: None,
        telemetry: true,
    };

    // 1. Progressive Refined must record Snippets as Enabled (not fabricated DisabledByConfig)
    // and include SearchStage::Snippets in telemetry stages.
    let mut dense = CountingDense {
        calls: AtomicUsize::new(0),
    };
    let mut observer = RecordingObserver {
        payloads: Vec::new(),
    };
    let mut options = ProgressiveOptions {
        observer: &mut observer,
        dense: &mut dense,
        stop_after: None,
        started: Instant::now(),
        handoff: None,
    };
    search_progressive(
        &params,
        &config,
        None,
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &seeky_search::SnippetWiring::none(),
        &mut options,
    )
    .expect("progressive search");
    let refined = observer
        .payloads
        .iter()
        .find(|payload| payload.emission == Emission::Refined)
        .expect("refined emission");
    assert!(
        refined.events.iter().any(|event| matches!(
            event,
            RankingEvent::Stage(stage)
                if stage.emission == Emission::Refined
                    && stage.stage == RankingStage::Snippets
                    && stage.switch == seeky_core::StageSwitch::Enabled
        )),
        "Refined emission must report Snippets as Enabled, got {:?}",
        refined.events
    );
    assert!(
        refined
            .stages
            .iter()
            .any(|timing| timing.stage == seeky_core::SearchStage::Snippets),
        "Refined telemetry must include SearchStage::Snippets, got {:?}",
        refined.stages
    );

    // 2. Cancellation during the quick list, while the model is still busy:
    // its vector is used for nothing, so the vectors are not scanned (R83).
    let cancel = CancelToken::new();
    let scans = store.dense_calls.load(Ordering::SeqCst);
    let (release, released) = channel();
    let mut dense_cancelled = SignallingDense {
        release: Some(released),
        ..SignallingDense::default()
    };
    let mut cancel_observer = AtInstant {
        at_instant: || {
            cancel.cancel();
            release.send(()).expect("the model waits");
        },
        emissions: Vec::new(),
    };
    let mut cancel_options = ProgressiveOptions {
        observer: &mut cancel_observer,
        dense: &mut dense_cancelled,
        stop_after: None,
        started: Instant::now(),
        handoff: None,
    };
    let err = search_progressive(
        &params,
        &config,
        Some(&cancel),
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &seeky_search::SnippetWiring::none(),
        &mut cancel_options,
    )
    .expect_err("cancelled after instant");
    assert!(matches!(err, RankingError::Cancelled));
    assert_eq!(cancel_observer.emissions.len(), 1, "only the quick list");
    assert_eq!(
        store.dense_calls.load(Ordering::SeqCst),
        scans,
        "no scan after cancellation"
    );
}

/// A snippet scorer that counts the results it was asked to score (S3.4).
struct CountingScorer {
    id: seeky_core::SnippetScorerId,
    calls: AtomicUsize,
}

impl CountingScorer {
    fn new() -> Self {
        Self {
            id: seeky_core::SnippetScorerId::Heuristic { version: 1 },
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl seeky_core::SnippetScorer for CountingScorer {
    fn id(&self) -> &seeky_core::SnippetScorerId {
        &self.id
    }

    fn score_sentences(
        &self,
        _query: &seeky_core::SnippetQuery<'_>,
        sentences: &[&str],
        _options: seeky_core::SnippetOptions,
        _cancel: &CancelToken,
    ) -> std::result::Result<Vec<f32>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(vec![1.0; sentences.len()])
    }
}

/// Collects every update of one progressive pass.
#[derive(Default)]
struct EmissionCollector {
    emissions: Vec<seeky_search::EmissionPayload>,
}

impl EmissionCollector {
    fn emission(&self, emission: Emission) -> &seeky_search::EmissionPayload {
        self.emissions
            .iter()
            .find(|payload| payload.emission == emission)
            .unwrap_or_else(|| panic!("no {emission:?} emission"))
    }
}

impl seeky_search::EmissionObserver for EmissionCollector {
    fn emit(&mut self, payload: seeky_search::EmissionPayload) -> bool {
        self.emissions.push(payload);
        true
    }
}

impl seeky_search::DenseQuerySource for FakeStore {
    fn dense_query(&mut self) -> Option<seeky_search::DenseQuery> {
        None
    }
}

/// S3.4: the `Reranked` emission reuses the snippet the `Refined` emission
/// already extracted for every hit the rerank did not change.
///
/// A snippet is a function of the query and the passage text (SPEC-0011 §5.4),
/// and the rerank changes neither: it only reorders. The scorer here counts its
/// calls, so one extraction per visible result — instead of two, once per
/// emission — is the observable difference.
#[test]
fn reranked_emission_reuses_refined_snippets_for_unchanged_hits() {
    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            passages_per_document: 1,
            ..RerankConfig::default()
        },
        // The counting scorer only runs under the model engine (R22-R26).
        snippets: seeky_core::SnippetConfig {
            engine: seeky_core::SnippetEngineKind::BiEncoder,
            ..seeky_core::SnippetConfig::default()
        },
        ..RankingConfig::default()
    };
    let reranker = OrdinalReranker::new();
    let cache = RerankCache::new(64);
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        cache: Some(&cache),
        per_pair_ms: None,
        clock: None,
        cost_sink: None,
    };
    let scorer = CountingScorer::new();
    let snippet_wiring = seeky_search::SnippetWiring {
        scorer: Some(&scorer),
        clock: None,
        headroom_ms: None,
    };
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Off,
    };
    let params = SearchParameters {
        query: "chunk",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 4,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage,
        hydration: &store,
        dedupe_hydration: Some(&store),
        telemetry: false,
    };
    let mut collector = EmissionCollector::default();
    let mut dense = seeky_search::NoDenseQuery;
    let mut options = seeky_search::ProgressiveOptions {
        observer: &mut collector,
        dense: &mut dense,
        stop_after: None,
        started: std::time::Instant::now(),
        handoff: None,
    };
    let outcome = search_with_ranking_progressive_in(
        &params,
        &config,
        None,
        &QueryEnvironment::default(),
        &wiring,
        &snippet_wiring,
        &mut options,
    )
    .expect("the progressive pass reranks");
    assert!(
        matches!(outcome.rerank, RerankOutcome::Applied { .. }),
        "the reranked emission ran: {:?}",
        outcome.rerank
    );

    let refined = collector.emission(Emission::Refined);
    let reranked = collector.emission(Emission::Reranked);
    assert!(!refined.hits.is_empty(), "the Refined emission has hits");
    assert_eq!(
        scorer.calls(),
        refined.hits.len(),
        "each visible result is extracted once, not once per emission"
    );
    for hit in &reranked.hits {
        let earlier = refined
            .hits
            .iter()
            .find(|other| other.chunk_id == hit.chunk_id)
            .expect("the reranked emission carries the refined passages");
        assert_eq!(
            hit.snippet, earlier.snippet,
            "an unchanged hit keeps its Refined snippet"
        );
        assert!(
            !hit.snippet.is_empty(),
            "the snippet was reused, not dropped"
        );
    }
}

/// SPEC-0002 §10.4.4, R5: the reranked emission's telemetry covers the stages
/// that emission executes — `Rerank`, `Reaggregate`, `Diversify` — in canonical
/// order, so a benchmark can report where the reranked latency goes instead of
/// only the total.
#[test]
fn reranked_emission_reports_its_own_stages_in_telemetry() {
    use seeky_core::SearchStage;

    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            passages_per_document: 1,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let reranker = OrdinalReranker::new();
    let cache = RerankCache::new(64);
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        cache: Some(&cache),
        per_pair_ms: None,
        clock: None,
        cost_sink: None,
    };
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    let first_stage = FirstStage {
        lexical: IndexState::Ready(&lexical),
        filename: IndexState::Ready(&filename),
        vector: IndexState::Off,
    };
    let params = SearchParameters {
        query: "chunk",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 4,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage,
        hydration: &store,
        dedupe_hydration: Some(&store),
        // The breakdown only exists under telemetry (SPEC-0002 §10.4.4).
        telemetry: true,
    };
    let mut collector = EmissionCollector::default();
    let mut dense = seeky_search::NoDenseQuery;
    let mut options = seeky_search::ProgressiveOptions {
        observer: &mut collector,
        dense: &mut dense,
        stop_after: Some(Emission::Reranked),
        started: std::time::Instant::now(),
        handoff: None,
    };
    let outcome = search_with_ranking_progressive_in(
        &params,
        &config,
        None,
        &QueryEnvironment::default(),
        &wiring,
        &seeky_search::SnippetWiring::none(),
        &mut options,
    )
    .expect("the progressive pass reranks");
    assert!(
        matches!(outcome.rerank, RerankOutcome::Applied { .. }),
        "the reranked emission ran: {:?}",
        outcome.rerank
    );

    let reranked = collector.emission(Emission::Reranked);
    let stages: Vec<SearchStage> = reranked.stages.iter().map(|timing| timing.stage).collect();
    assert_eq!(
        stages,
        vec![
            SearchStage::Rerank,
            SearchStage::Reaggregate,
            SearchStage::Diversify
        ],
        "the reranked emission reports only its own stages, in canonical order"
    );
    assert!(
        reranked
            .stages
            .iter()
            .all(|timing| timing.items_out.is_some()),
        "each stage reports its output count"
    );
}

#[test]
fn reranker_receives_doc_context_without_leaking_into_snippets() {
    use std::sync::Mutex;

    struct RecordingReranker {
        descriptor: ActiveModelDescriptor,
        seen: Mutex<Vec<String>>,
    }

    impl CrossEncoderReranker for RecordingReranker {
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
            let mut guard = self.seen.lock().unwrap();
            for p in passages {
                guard.push((*p).to_string());
            }
            Ok(passages.iter().map(|_| 0.9).collect())
        }
    }

    let mut ctx = context(1, "doc-bill", 0, 52, "txt");
    ctx.text = "LUZNORTE FATURA Referencia: 03/2026 Consumo 342 kWh".into();
    ctx.doc_context = Some("2026-03 marco março march 2026".into());
    let store = FakeStore::new(
        vec![ctx],
        vec![(1, -1.0)],
        vec![],
        vec![(1, vec![1.0, 0.0, 0.0, 0.0])],
        true,
    );

    let reranker = RecordingReranker {
        descriptor: OrdinalReranker::new().descriptor().clone(),
        seen: Mutex::new(Vec::new()),
    };

    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    let lexical = FakeLexical { store: &store };
    let vector_index = FakeVector { store: &store };
    let filename = FakeFilename { store: &store };
    let params = SearchParameters {
        query: "luznorte march 2026",
        typing: false,
        query_vector: Some(&[1.0, 0.0, 0.0, 0.0]),
        usual_difference: None,
        limit: 5,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Ready(&lexical),
            vector: IndexState::Ready(&vector_index),
            filename: IndexState::Ready(&filename),
        },
        hydration: &store,
        dedupe_hydration: Some(&store),
        telemetry: false,
    };
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        cache: None,
        clock: None,
        per_pair_ms: None,
        cost_sink: None,
    };
    let outcome = seeky_search::search_with_ranking_reranked(&params, &config, None, &wiring)
        .expect("reranked search");
    assert!(matches!(outcome.rerank, RerankOutcome::Applied { .. }));

    let seen = reranker.seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "reranker scored passage 0");
    assert!(
        seen[0].starts_with("2026-03 marco março march 2026\n"),
        "reranker must receive prepended doc_context: {}",
        seen[0]
    );
    assert!(
        !outcome.hits[0].snippet.contains("2026-03"),
        "doc_context must never leak into snippet: {}",
        outcome.hits[0].snippet
    );
}

#[test]
fn reranker_prepends_doc_context_before_truncation_budget() {
    // SPEC-0010-R69 / ADR-0081: on a long passage (e.g. an OCR page exceeding
    // token_budget), prepended doc_context must sit inside the leading window
    // seen by a truncating cross-encoder while never leaking into snippets.
    struct TruncatingRecordingReranker {
        descriptor: ActiveModelDescriptor,
        seen_prefix: Mutex<Vec<String>>,
    }
    impl CrossEncoderReranker for TruncatingRecordingReranker {
        fn descriptor(&self) -> &ActiveModelDescriptor {
            &self.descriptor
        }
        fn score_pairs(
            &self,
            _query: &str,
            passages: &[&str],
            options: RerankOptions,
            _cancel: &CancelToken,
        ) -> std::result::Result<Vec<f32>, InferError> {
            let mut guard = self.seen_prefix.lock().unwrap();
            for p in passages {
                let truncated: String = p
                    .split_whitespace()
                    .take(options.max_pair_tokens)
                    .collect::<Vec<_>>()
                    .join(" ");
                guard.push(truncated);
            }
            Ok(passages.iter().map(|_| 1.0).collect())
        }
    }

    let long_body = format!("DANFE ENERGIA {}", "header_token ".repeat(400));
    let mut ctx = context(1, "doc-ocr-bill", 0, long_body.len() as i64, "pdf");
    ctx.text = long_body;
    ctx.doc_context = Some("2026-10 outubro october 2026".into());
    let store = FakeStore::new(
        vec![ctx],
        vec![(1, -1.0)],
        vec![],
        vec![(1, vec![1.0, 0.0, 0.0, 0.0])],
        true,
    );
    let reranker = TruncatingRecordingReranker {
        descriptor: OrdinalReranker::new().descriptor,
        seen_prefix: Mutex::new(Vec::new()),
    };
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    config.rerank.token_budget = 64;
    let outcome = run_ranking_reranked(
        &store,
        "energia outubro 2026",
        Some(&[1.0, 0.0, 0.0, 0.0]),
        5,
        &config,
        &RerankWiring {
            reranker: Some(&reranker),
            cache: None,
            per_pair_ms: None,
            clock: None,
            cost_sink: None,
        },
    )
    .expect("reranked");
    let seen = reranker.seen_prefix.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].starts_with("2026-10 outubro october 2026"),
        "prepended doc_context must survive truncation: {}",
        seen[0]
    );
    assert!(
        !outcome.hits[0].snippet.contains("2026-10"),
        "doc_context must never leak into snippet"
    );
}

#[test]
fn typing_reaches_the_analysis_of_every_pass() {
    // SPEC-0002-R75: the blocking pass of the engine's calls, and every
    // emission of a session, read the query as typed.
    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let reranker = OrdinalReranker::new();
    let wiring = RerankWiring {
        reranker: Some(&reranker),
        cache: None,
        per_pair_ms: None,
        clock: None,
        cost_sink: None,
    };
    let lexical = FakeLexical { store: &store };
    let filename = FakeFilename { store: &store };
    for typing in [false, true] {
        let params = SearchParameters {
            query: "chunk text",
            typing,
            query_vector: None,
            usual_difference: None,
            limit: 4,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
            },
            hydration: &store,
            dedupe_hydration: Some(&store),
            telemetry: false,
        };

        let outcome = seeky_search::search_with_ranking_reranked(&params, &config, None, &wiring)
            .expect("blocking pass");
        let last = outcome.analysis.concepts.last().expect("a word");
        assert_eq!(last.start == seeky_core::WordStart::Typing, typing);

        let mut collector = EmissionCollector::default();
        let mut dense = seeky_search::NoDenseQuery;
        let mut options = seeky_search::ProgressiveOptions {
            observer: &mut collector,
            dense: &mut dense,
            stop_after: None,
            started: std::time::Instant::now(),
            handoff: None,
        };
        search_with_ranking_progressive_in(
            &params,
            &config,
            None,
            &QueryEnvironment::default(),
            &wiring,
            &seeky_search::SnippetWiring::none(),
            &mut options,
        )
        .expect("progressive pass");
        collector.emission(Emission::Reranked);
        for payload in &collector.emissions {
            let marks: Vec<(&str, bool)> = payload
                .marks
                .iter()
                .map(|mark| (mark.text.as_str(), mark.start))
                .collect();
            assert_eq!(marks.first(), Some(&("chunk", false)), "{marks:?}");
            assert!(marks.contains(&("text", typing)), "{marks:?}");
        }
    }
}

// ---- The search by meaning beside the first searches (SPEC-0002-R82) and
// reads that were stopped (SPEC-0006-R78) ----

/// A bound for a signal that has to come; no test sleeps to synchronize.
const SIGNAL: std::time::Duration = std::time::Duration::from_secs(20);

/// A model that counts its calls, says when it is asked, and can hold its
/// answer until it is released.
#[derive(Default)]
struct SignallingDense {
    asked: Option<Sender<()>>,
    release: Option<Receiver<()>>,
    calls: AtomicUsize,
}

impl seeky_search::DenseQuerySource for SignallingDense {
    fn dense_query(&mut self) -> Option<seeky_search::DenseQuery> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(asked) = &self.asked {
            asked.send(()).expect("the test waits");
        }
        if let Some(release) = &self.release {
            release.recv_timeout(SIGNAL).expect("released");
        }
        Some(seeky_search::DenseQuery {
            vector: dense_vec(3),
            timing: None,
            usual_difference: None,
        })
    }
}

/// The vectors of the fake store, saying when they were scanned.
struct SignallingVector<'a> {
    inner: FakeVector<'a>,
    scanned: Sender<()>,
}

impl VectorIndex for SignallingVector<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner.descriptor()
    }

    fn space(&self) -> &VectorSpace {
        self.inner.space()
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        let hits = self.inner.search(query, filter, limit);
        self.scanned.send(()).expect("the test waits");
        hits
    }
}

/// Collects the lists and runs `at_instant` while the quick list is handed over.
struct AtInstant<F: FnMut()> {
    at_instant: F,
    emissions: Vec<seeky_search::EmissionPayload>,
}

impl<F: FnMut()> seeky_search::EmissionObserver for AtInstant<F> {
    fn emit(&mut self, payload: seeky_search::EmissionPayload) -> bool {
        if payload.emission == Emission::Instant {
            (self.at_instant)();
        }
        self.emissions.push(payload);
        true
    }
}

/// One progressive pass over the fake store with the given vectors.
fn beside_pass(
    store: &FakeStore,
    config: &RankingConfig,
    vector: IndexState<'_, dyn VectorIndex + '_>,
    dense: &mut dyn seeky_search::DenseQuerySource,
    observer: &mut dyn seeky_search::EmissionObserver,
    stop_after: Option<Emission>,
    allowed: Option<&FileSet>,
) -> RankingOutcome {
    let lexical = FakeLexical { store };
    let filename = FakeFilename { store };
    let filter = ResolvedFilter {
        extensions: vec!["txt".to_string()],
        ..ResolvedFilter::default()
    };
    let params = SearchParameters {
        query: "chunk text",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 5,
        filter: allowed.map(|_| &filter),
        filter_support: FilterSupport::FULL,
        allowed_files: allowed,
        first_stage: FirstStage {
            lexical: IndexState::Ready(&lexical),
            filename: IndexState::Ready(&filename),
            vector,
        },
        hydration: store,
        dedupe_hydration: Some(store),
        telemetry: false,
    };
    let mut options = seeky_search::ProgressiveOptions {
        observer,
        dense,
        stop_after,
        started: std::time::Instant::now(),
        handoff: None,
    };
    search_with_ranking_progressive_in(
        &params,
        config,
        None,
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &seeky_search::SnippetWiring::none(),
        &mut options,
    )
    .expect("progressive pass")
}

// SPEC-0002-R82: the query is embedded, and the vectors are scanned, while the
// quick list is still to be sent.
#[test]
fn the_dense_stage_starts_before_the_quick_list_is_sent() {
    let store = small_store();
    let (asked_tx, asked) = channel();
    let (scanned_tx, scanned) = channel();
    let vector = SignallingVector {
        inner: FakeVector { store: &store },
        scanned: scanned_tx,
    };
    let mut dense = SignallingDense {
        asked: Some(asked_tx),
        ..SignallingDense::default()
    };
    let mut observer = AtInstant {
        at_instant: || {
            asked
                .recv_timeout(SIGNAL)
                .expect("the embedding started before the quick list was sent");
            scanned
                .recv_timeout(SIGNAL)
                .expect("the scan does not wait for the quick list");
        },
        emissions: Vec::new(),
    };

    beside_pass(
        &store,
        &RankingConfig::default(),
        IndexState::Ready(&vector),
        &mut dense,
        &mut observer,
        None,
        None,
    );

    assert!(observer.emissions.last().expect("a list").semantic_used);
}

// SPEC-0002-R82: nothing is embedded for a pass that cannot use the vector.
#[test]
fn a_pass_that_ends_at_instant_embeds_nothing() {
    let store = small_store();
    let vector = FakeVector { store: &store };
    let ready: IndexState<'_, dyn VectorIndex + '_> = IndexState::Ready(&vector);
    let no_file = FileSet::default();
    for (case, vector, stop_after, allowed) in [
        ("ends at Instant", ready, Some(Emission::Instant), None),
        ("no file can answer", ready, None, Some(&no_file)),
        ("no vectors", IndexState::Off, None, None),
    ] {
        let mut dense = SignallingDense::default();
        let mut observer = EmissionCollector::default();
        beside_pass(
            &store,
            &RankingConfig::default(),
            vector,
            &mut dense,
            &mut observer,
            stop_after,
            allowed,
        );
        assert_eq!(dense.calls.load(Ordering::SeqCst), 0, "{case}");
        assert!(
            observer.emissions.iter().all(|list| !list.semantic_used),
            "{case}"
        );
    }
}

/// The full text of the fake store, cancelling the search while it resolves the
/// exact set of an AND query, which is before anything else starts.
struct CancelsAtTheExactSet<'a> {
    inner: FakeLexical<'a>,
    token: &'a CancelToken,
}

impl LexicalIndex for CancelsAtTheExactSet<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner.descriptor()
    }

    fn search(
        &self,
        query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<LexicalAnswer, IndexError> {
        self.inner.search(query, filter, limit)
    }

    fn matching_files(
        &self,
        _expr: &seeky_core::BooleanExpr,
        _filter: UnitFilter<'_>,
    ) -> std::result::Result<Option<FileSet>, IndexError> {
        self.token.cancel();
        Ok(None)
    }
}

// SPEC-0002-R82, R83: a search that was cancelled starts no embedding.
#[test]
fn a_cancelled_pass_starts_no_embedding() {
    let store = small_store();
    let token = CancelToken::new();
    let lexical = CancelsAtTheExactSet {
        inner: FakeLexical { store: &store },
        token: &token,
    };
    let vector = FakeVector { store: &store };
    let params = SearchParameters {
        query: "chunk AND text",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 5,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Ready(&lexical),
            filename: IndexState::Off,
            vector: IndexState::Ready(&vector),
        },
        hydration: &store,
        dedupe_hydration: None,
        telemetry: false,
    };
    let mut observer = EmissionCollector::default();
    let mut dense = SignallingDense::default();
    let mut options = seeky_search::ProgressiveOptions {
        observer: &mut observer,
        dense: &mut dense,
        stop_after: None,
        started: std::time::Instant::now(),
        handoff: None,
    };

    let pass = search_with_ranking_progressive_in(
        &params,
        &RankingConfig::default(),
        Some(&token),
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &seeky_search::SnippetWiring::none(),
        &mut options,
    );

    assert!(matches!(pass, Err(RankingError::Cancelled)), "{pass:?}");
    assert_eq!(dense.calls.load(Ordering::SeqCst), 0);
}

/// The fake store, releasing the model when the pass lets go of its reads.
struct ReleasesTheModel<'a> {
    store: &'a FakeStore,
    release: Sender<()>,
}

impl Hydration for ReleasesTheModel<'_> {
    fn hydrate(&self, ids: &[PassageId]) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.store.hydrate(ids)
    }

    fn hydrate_files(
        &self,
        files: &[FileId],
    ) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.store.hydrate_files(files)
    }

    fn matching_files(&self, filter: &ResolvedFilter) -> std::result::Result<FileSet, StoreError> {
        self.store.matching_files(filter)
    }

    fn release_reads(&self) {
        self.release.send(()).expect("the model waits");
    }
}

// SPEC-0002-R31: a pass that fails before its first list also lets go of its
// reads before it waits for the model.
#[test]
fn a_pass_lets_go_of_its_reads_before_it_waits_for_the_model() {
    let store = small_store();
    let stopped = Stopped {
        store: &store,
        at: Read::Names,
    };
    let vector = FakeVector { store: &store };
    let (release, released) = channel();
    let hydration = ReleasesTheModel {
        store: &store,
        release,
    };
    let params = SearchParameters {
        query: "chunk text",
        typing: false,
        query_vector: None,
        usual_difference: None,
        limit: 5,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: FirstStage {
            lexical: IndexState::Off,
            filename: IndexState::Ready(&stopped),
            vector: IndexState::Ready(&vector),
        },
        hydration: &hydration,
        dedupe_hydration: None,
        telemetry: false,
    };
    // The model answers only after the reads are let go.
    let mut dense = SignallingDense {
        release: Some(released),
        ..SignallingDense::default()
    };
    let mut observer = EmissionCollector::default();
    let mut options = seeky_search::ProgressiveOptions {
        observer: &mut observer,
        dense: &mut dense,
        stop_after: None,
        started: std::time::Instant::now(),
        handoff: None,
    };

    let pass = search_with_ranking_progressive_in(
        &params,
        &RankingConfig::default(),
        None,
        &QueryEnvironment::default(),
        &RerankWiring::none(),
        &seeky_search::SnippetWiring::none(),
        &mut options,
    );

    assert!(matches!(pass, Err(RankingError::Cancelled)), "{pass:?}");
    assert!(observer.emissions.is_empty());
}

/// What a list says, without the times it took.
fn without_times(emissions: &[seeky_search::EmissionPayload]) -> Vec<String> {
    emissions
        .iter()
        .map(|list| {
            let events: Vec<String> = list
                .events
                .iter()
                .map(|event| match event {
                    RankingEvent::Stage(stage) => format!(
                        "{:?} {:?} {:?} {:?} {:?}",
                        stage.emission, stage.stage, stage.switch, stage.items_in, stage.items_out
                    ),
                    other => format!("{other:?}"),
                })
                .collect();
            format!(
                "{:?} {} {} {:?} {:?} {:?} {:?} {events:?}",
                list.emission,
                list.is_final,
                list.semantic_used,
                list.hits,
                list.snippets,
                list.depth,
                list.filter,
            )
        })
        .collect()
}

// SPEC-0002-R82, R37: when the model answers does not change what the lists say.
#[test]
fn an_early_embedding_changes_no_list() {
    let store = small_store();
    let config = RankingConfig::default();

    // One after the other: the model answers after the quick list.
    let (release, released) = channel();
    let mut late = SignallingDense {
        release: Some(released),
        ..SignallingDense::default()
    };
    let mut after = AtInstant {
        at_instant: || release.send(()).expect("the model waits"),
        emissions: Vec::new(),
    };
    let vector = FakeVector { store: &store };
    beside_pass(
        &store,
        &config,
        IndexState::Ready(&vector),
        &mut late,
        &mut after,
        None,
        None,
    );

    // Beside: the scan is over before the quick list is sent.
    let (scanned_tx, scanned) = channel();
    let signalling = SignallingVector {
        inner: FakeVector { store: &store },
        scanned: scanned_tx,
    };
    let mut early = SignallingDense::default();
    let mut before = AtInstant {
        at_instant: || scanned.recv_timeout(SIGNAL).expect("scanned"),
        emissions: Vec::new(),
    };
    beside_pass(
        &store,
        &config,
        IndexState::Ready(&signalling),
        &mut early,
        &mut before,
        None,
        None,
    );

    assert_eq!(after.emissions.len(), 3);
    assert_eq!(
        without_times(&after.emissions),
        without_times(&before.emissions)
    );
}

/// The read of a search that the store stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Lexical,
    MatchingFiles,
    Names,
    Vectors,
    Passages,
    Places,
    Copies,
    Digests,
}

/// The fake store with one read that answers as a stopped one does.
struct Stopped<'a> {
    store: &'a FakeStore,
    at: Read,
}

impl Stopped<'_> {
    fn index<T>(
        &self,
        read: Read,
        answer: impl FnOnce() -> std::result::Result<T, IndexError>,
    ) -> std::result::Result<T, IndexError> {
        if self.at == read {
            return Err(IndexError::Cancelled);
        }
        answer()
    }

    fn row<T>(
        &self,
        read: Read,
        answer: impl FnOnce() -> std::result::Result<T, StoreError>,
    ) -> std::result::Result<T, StoreError> {
        if self.at == read {
            return Err(StoreError::Cancelled);
        }
        answer()
    }
}

impl LexicalIndex for Stopped<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.store.lexical_descriptor
    }

    fn search(
        &self,
        query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<LexicalAnswer, IndexError> {
        self.index(Read::Lexical, || {
            FakeLexical { store: self.store }.search(query, filter, limit)
        })
    }

    fn matching_files(
        &self,
        _expr: &seeky_core::BooleanExpr,
        _filter: UnitFilter<'_>,
    ) -> std::result::Result<Option<FileSet>, IndexError> {
        self.index(Read::MatchingFiles, || Ok(None))
    }
}

impl FilenameIndex for Stopped<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.store.filename_descriptor
    }

    fn search(
        &self,
        query: &seeky_core::FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<NameAnswer, IndexError> {
        self.index(Read::Names, || {
            FakeFilename { store: self.store }.search(query, filter, limit)
        })
    }
}

impl VectorIndex for Stopped<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.store.vector_descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.store.space
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        self.index(Read::Vectors, || {
            FakeVector { store: self.store }.search(query, filter, limit)
        })
    }
}

impl Hydration for Stopped<'_> {
    fn hydrate(&self, ids: &[PassageId]) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.row(Read::Passages, || self.store.hydrate(ids))
    }

    fn hydrate_files(
        &self,
        files: &[FileId],
    ) -> std::result::Result<Vec<ChunkContext>, StoreError> {
        self.store.hydrate_files(files)
    }

    fn matching_files(&self, filter: &ResolvedFilter) -> std::result::Result<FileSet, StoreError> {
        self.store.matching_files(filter)
    }

    fn places(&self, units: &[UnitRef]) -> std::result::Result<Vec<UnitPlace>, StoreError> {
        self.row(Read::Places, || self.store.places(units))
    }
}

impl DedupeHydration for Stopped<'_> {
    fn copy_groups(
        &self,
        names: &seeky_core::FilenameQuery,
        units: &[UnitRef],
        files: Option<&FileSet>,
    ) -> std::result::Result<Vec<CopyGroup>, StoreError> {
        self.row(Read::Copies, || self.store.copy_groups(names, units, files))
    }

    fn document_digests(
        &self,
        documents: &[String],
    ) -> std::result::Result<Vec<DocumentDigest>, StoreError> {
        self.row(Read::Digests, || self.store.document_digests(documents))
    }
}

// SPEC-0006-R78: a read that was stopped ends the search as cancelled. It is
// never an index that did not answer.
#[test]
fn an_interrupted_search_is_cancelled_not_degraded() {
    let store = small_store();
    let config = RankingConfig::default();
    for at in [
        Read::Lexical,
        Read::MatchingFiles,
        Read::Names,
        Read::Vectors,
        Read::Passages,
        Read::Places,
        Read::Copies,
        Read::Digests,
    ] {
        let stopped = Stopped { store: &store, at };
        let query = if at == Read::MatchingFiles {
            "chunk AND text"
        } else {
            "chunk text"
        };
        let vector = dense_vec(3);
        let params = SearchParameters {
            query,
            typing: false,
            query_vector: Some(&vector),
            usual_difference: None,
            limit: 5,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Ready(&stopped),
                filename: IndexState::Ready(&stopped),
                vector: IndexState::Ready(&stopped),
            },
            hydration: &stopped,
            dedupe_hydration: Some(&stopped),
            telemetry: false,
        };

        let blocking = search_with_ranking(&params, &config, None);
        assert!(
            matches!(blocking, Err(RankingError::Cancelled)),
            "{at:?}: {blocking:?}"
        );

        let mut observer = EmissionCollector::default();
        let mut dense = SignallingDense::default();
        let mut options = seeky_search::ProgressiveOptions {
            observer: &mut observer,
            dense: &mut dense,
            stop_after: None,
            started: std::time::Instant::now(),
            handoff: None,
        };
        let progressive = search_with_ranking_progressive_in(
            &SearchParameters {
                query_vector: None,
                ..params
            },
            &config,
            None,
            &QueryEnvironment::default(),
            &RerankWiring::none(),
            &seeky_search::SnippetWiring::none(),
            &mut options,
        );
        assert!(
            matches!(progressive, Err(RankingError::Cancelled)),
            "{at:?}: {progressive:?}"
        );
        for list in &observer.emissions {
            assert!(
                list.events
                    .iter()
                    .all(|event| !matches!(event, RankingEvent::Degraded { .. })),
                "{at:?}: {:?}",
                list.events
            );
        }
    }
}
