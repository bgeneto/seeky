//! Ranking pipeline behavior and the SPEC-0010 §6.1 invariants at WP-4.1.
//!
//! Retrieval uses fake backends implementing the SPEC-0006 traits, so no store,
//! model, or PDFium is involved. Fixtures are synthetic and built in code, and
//! every property test is deterministic (no clock, no network, no sleeps).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    ActiveModelDescriptor, BackendDescriptor, CancelToken, CandidateDepths, ChannelId,
    ChunkContext, CopyGroup, CrossEncoderReranker, DedupeConfig, DedupeHydration, DiversityConfig,
    DocumentConfig, DocumentDigest, DocumentWeights, Emission, FileId, FileSet, FilenameIndex,
    FilterKind, FilterSupport, HitUnit, Hydration, IndexError, IndexKind, InferError,
    LexicalAnswer, LexicalIndex, LexicalQuery, Metric, Modality, ModelRole, NameAnswer, NameHit,
    PassageId, Precision, ProviderKind, QueryVector, RankingConfig, RankingEvent, RankingStage,
    RankingTag, RerankConfig, RerankOptions, RerankOutcome, ResolvedFilter, RetrieverKind, Scored,
    SkipReason, StageEvent, StageSwitch, StoreError, TaggedRanking, UnitFilter, UnitRef,
    VectorIndex, VectorSpace,
};
use seeky_search::{
    FirstStage, IndexState, QueryEnvironment, RankingError, RankingOutcome, RerankCache,
    RerankWiring, SearchParameters, SearchResult, search_with_ranking, search_with_ranking_in,
    search_with_ranking_progressive_in, search_with_ranking_reranked,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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
                every_word: false,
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
fn equal_scores_order_by_document_then_offsets() {
    // SPEC-0002-R18
    let chunks = vec![
        context(2, "a", 0, 10, "txt"),
        context(6, "c", 0, 10, "txt"),
        context(5, "c", 5, 15, "txt"),
    ];
    let store = FakeStore::new(
        chunks,
        // One rank-0 candidate per channel: all three fuse to 1/61.
        vec![(5, 1.0)],
        vec![(2, 2)],
        vec![(6, vec![1.0; TEST_DIM])],
        true,
    );
    let query_vector = vec![1.0_f32; TEST_DIM];
    // Equal weights and one row for each passage: the configuration in which
    // two passages of one document can tie in a list.
    let mut config = RankingConfig::default();
    config.fusion.kind = seeky_core::FusionKind::Rrf;
    config.document.enabled = false;
    let outcome =
        run_ranking(&store, "same", Some(&query_vector), 10, &config, None).expect("search");
    let order: Vec<(&str, i64)> = outcome
        .hits
        .iter()
        .map(|hit| (hit.doc_id.as_str(), hit.start))
        .collect();
    // Document ascending, then chunk start ascending for the tie.
    assert_eq!(order, vec![("a", 0), ("c", 0), ("c", 5)]);
}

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

/// Property (SPEC-0002-R18): the fused ranking does not depend on the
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

// SPEC-0006-R30
#[test]
fn fusion_uses_ranks_not_raw_scores() {
    let tag = |retriever: RetrieverKind| RankingTag {
        retriever,
        channel: ChannelId::text(),
        modality: Modality::Text,
    };
    let lexical_a = vec![
        Scored {
            unit: UnitRef::Passage(PassageId(1)),
            score: 100.0,
        },
        Scored {
            unit: UnitRef::Passage(PassageId(2)),
            score: 1.0,
        },
    ];
    let lexical_b = vec![
        Scored {
            unit: UnitRef::Passage(PassageId(1)),
            score: 0.001,
        },
        Scored {
            unit: UnitRef::Passage(PassageId(2)),
            score: 9.0e6,
        },
    ];
    let ranking_a = TaggedRanking::from_scored(tag(RetrieverKind::Lexical), &lexical_a);
    let ranking_b = TaggedRanking::from_scored(tag(RetrieverKind::Lexical), &lexical_b);
    assert_eq!(
        seeky_search::fuse_tagged_rankings(std::slice::from_ref(&ranking_a), 60.0),
        seeky_search::fuse_tagged_rankings(&[ranking_b], 60.0)
    );
    assert!(seeky_search::fuse_tagged_rankings(&[], 60.0).is_empty());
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
    // SPEC-0010-R8: all scores forced equal (convex with one unit per ranking and
    // all-equal per-ranking scores), so the order is document then passage.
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
            vec![(5, 1.0), (2, 1.0)],
            vec![(9, 9)],
            vec![(1, vec![1.0_f32; TEST_DIM])],
            true,
        );
        let config = RankingConfig {
            fusion: seeky_core::FusionConfig {
                kind: seeky_core::FusionKind::Convex,
                ..seeky_core::FusionConfig::default()
            },
            // R8 is a property of the final list; the diversity stage's
            // selection is exercised by its own tests and by
            // `disabled_diversity_preserves_previous_order`.
            diversity: DiversityConfig {
                enabled: false,
                ..DiversityConfig::default()
            },
            ..RankingConfig::default()
        };
        let outcome = run_ranking(
            &store,
            "any",
            Some(&vec![1.0_f32; TEST_DIM]),
            10,
            &config,
            None,
        )
        .expect("ranking");
        assert_eq!(
            outcome
                .ranked_hits
                .iter()
                .map(|hit| hit.score)
                .collect::<Vec<_>>(),
            vec![1.0, 1.0, 1.0],
            "every document must tie"
        );
        let order: Vec<(String, i64)> = outcome
            .ranked_hits
            .iter()
            .map(|hit| (hit.doc_id.clone(), hit.passage_id.0))
            .collect();
        // SPEC-0010-R8 + R9: one hit per document ordered by document ID
        // ascending, picking the lowest passage ID (1 < 9) on a tie.
        assert_eq!(
            order,
            vec![
                ("a".to_string(), 2),
                ("b".to_string(), 1),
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
        assert_eq!(
            b_passages,
            vec![1, 9],
            "within-document passage ties break ascending"
        );
        if let Some(expected) = &expected {
            assert_eq!(expected, &order);
        }
        expected = Some(order);

        // With the document layer disabled (v1 passage view), all tied
        // passages appear ordered by document then passage ascending.
        let mut passage_config = config.clone();
        passage_config.document.enabled = false;
        let passage_outcome = run_ranking(
            &store,
            "any",
            Some(&vec![1.0_f32; TEST_DIM]),
            10,
            &passage_config,
            None,
        )
        .expect("passage ranking");
        let passage_order: Vec<(String, i64)> = passage_outcome
            .ranked_hits
            .iter()
            .map(|hit| (hit.doc_id.clone(), hit.passage_id.0))
            .collect();
        assert_eq!(
            passage_order,
            vec![
                ("a".to_string(), 2),
                ("b".to_string(), 1),
                ("b".to_string(), 9),
                ("c".to_string(), 5),
            ]
        );
    }
}

#[test]
fn tie_break_is_total_and_ascending() {
    // SPEC-0010-R8: no two ranked items compare equal, and equal scores order by
    // document then passage ascending.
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
        None,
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
        None,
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
        },
        document: DocumentConfig {
            enabled: true,
            passages_per_document: 1,
            ..DocumentConfig::default()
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
        vec![2],
        "lexical depth"
    );
    assert_eq!(
        *store.filename_limits.lock().expect("limits"),
        vec![1],
        "filename depth"
    );
    assert_eq!(
        *store.dense_limits.lock().expect("limits"),
        vec![2],
        "dense depth"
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

    // Diversity identity fixture: every document's aggregation score is equal
    // (only `coverage` is weighted and it is uniform), each document has one
    // passage, and the passages share no shingle, so MMR selects in the
    // previous order with no penalty.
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
    let uniform = seeky_core::DocumentWeights {
        p_max: 0.0,
        p_topk: 0.0,
        coverage: 1.0,
        title: 0.0,
        consensus: 0.0,
        length: 0.0,
    };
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
        document: seeky_core::DocumentConfig {
            weights: uniform,
            ..seeky_core::DocumentConfig::default()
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
            field: "fusion.k",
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
        "candidate.visual",                         // SPEC-0016
        "fusion.weights.visual",                    // SPEC-0016 (no visual ranking)
        "dedupe.simhash_hamming_threshold",         // WP-4.5
        "dedupe.max_size_ratio",                    // WP-4.5
        "dedupe.passage_cosine_threshold",          // WP-4.5
        "dedupe.boilerplate_df_threshold",          // WP-4.5
        "dedupe.boilerplate_factor",                // WP-4.5
        "length.bm25_k1", // the fakes ignore it: `bm25_parameters_reach_the_lexical_query`
        "length.bm25_b",  // the fakes ignore it: `bm25_parameters_reach_the_lexical_query`
        "length.reference_tokens", // inert below the document length weight
        "length.prior_gamma", // inert below the document length weight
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
        "fusion.class_weights.navigational.visual", // SPEC-0016 (no visual ranking)
        "fusion.class_weights.identifier.visual", // SPEC-0016 (no visual ranking)
        "fusion.class_weights.conceptual.visual", // SPEC-0016 (no visual ranking)
        "fusion.class_weights.mixed.visual", // SPEC-0016 (no visual ranking)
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
    // weight is only observable for a query of that class, and a filter knob
    // only for a query that contains filter syntax.
    type Threaded = (&'static str, &'static str, fn(&mut RankingConfig));
    let threaded: Vec<Threaded> = vec![
        ("version", "any", |config| config.version = 4),
        ("candidate.filename", "any", |config| {
            config.candidate.filename = 1;
        }),
        ("candidate.lexical", "any", |config| {
            config.candidate.lexical = 1;
        }),
        ("candidate.dense", "any", |config| {
            config.candidate.dense = 1;
        }),
        ("fusion.kind", "any", |config| {
            config.fusion.kind = seeky_core::FusionKind::Convex;
        }),
        ("fusion.k", "any", |config| config.fusion.k = 1.0),
        ("fusion.weights.filename", "any", |config| {
            config.fusion.weights.filename = 3.0;
            config.fusion.kind = seeky_core::FusionKind::WeightedRrf;
        }),
        ("fusion.weights.lexical", "any", |config| {
            config.fusion.weights.lexical = 3.0;
            config.fusion.kind = seeky_core::FusionKind::WeightedRrf;
        }),
        ("fusion.weights.dense", "any", |config| {
            config.fusion.weights.dense = 3.0;
            config.fusion.kind = seeky_core::FusionKind::WeightedRrf;
        }),
        ("fusion.class_weights.mixed.filename", "any", |config| {
            config.fusion.class_weights.mixed.filename = 3.0;
            config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
        }),
        ("fusion.class_weights.mixed.lexical", "any", |config| {
            config.fusion.class_weights.mixed.lexical = 3.0;
            config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
        }),
        ("fusion.class_weights.mixed.dense", "any", |config| {
            config.fusion.class_weights.mixed.dense = 3.0;
            config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
        }),
        (
            "fusion.class_weights.navigational.filename",
            "annual_report.pdf",
            |config| {
                config.fusion.class_weights.navigational.filename = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.navigational.lexical",
            "annual_report.pdf",
            |config| {
                config.fusion.class_weights.navigational.lexical = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.navigational.dense",
            "annual_report.pdf",
            |config| {
                config.fusion.class_weights.navigational.dense = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.identifier.filename",
            "123e4567-e89b-12d3-a456-426614174000",
            |config| {
                config.fusion.class_weights.identifier.filename = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.identifier.lexical",
            "123e4567-e89b-12d3-a456-426614174000",
            |config| {
                config.fusion.class_weights.identifier.lexical = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.identifier.dense",
            "123e4567-e89b-12d3-a456-426614174000",
            |config| {
                config.fusion.class_weights.identifier.dense = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.conceptual.filename",
            "alpha beta gamma delta",
            |config| {
                config.fusion.class_weights.conceptual.filename = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.conceptual.lexical",
            "alpha beta gamma delta",
            |config| {
                config.fusion.class_weights.conceptual.lexical = 3.0;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        (
            "fusion.class_weights.conceptual.dense",
            "alpha beta gamma delta",
            |config| {
                config.fusion.class_weights.conceptual.dense = 0.1;
                config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
            },
        ),
        ("document.enabled", "any", |config| {
            config.document.enabled = false;
        }),
        ("document.passages_per_document", "any", |config| {
            config.document.passages_per_document = 1;
        }),
        ("document.topk_k", "chunk text", |config| {
            config.document.topk_k = 1;
        }),
        ("document.weights.p_max", "chunk text", |config| {
            config.document.weights.p_max = 0.0;
        }),
        ("document.weights.p_topk", "chunk text", |config| {
            config.document.weights.p_topk = 0.0;
        }),
        ("document.weights.coverage", "chunk text", |config| {
            config.document.weights.coverage = 0.0;
        }),
        ("document.weights.title", "chunk text", |config| {
            config.document.weights.title = 0.0;
        }),
        ("document.weights.consensus", "chunk text", |config| {
            config.document.weights.consensus = 0.0;
        }),
        ("document.weights.length", "chunk text", |config| {
            config.document.weights.length = 1.0;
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
        (
            "query.class_rules.conceptual_min_terms",
            "alpha beta gamma delta",
            |config| {
                config.query.class_rules.conceptual_min_terms = 5;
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
        ("score.enabled", "chunk text", |config| {
            config.score.enabled = true;
        }),
    ];
    // The weight of the reranker acts only with the score and a model (R91).
    let reranker = OrdinalReranker::new();
    let reranked = |weight: f64| {
        let store = small_store();
        let (lexical, filename, vector_index) = (
            FakeLexical { store: &store },
            FakeFilename { store: &store },
            FakeVector { store: &store },
        );
        let mut config = base_config.clone();
        config.score.enabled = true;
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
    assert_eq!(INERT.len(), 27, "the inert list is the §4.2 remainder");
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

    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> std::result::Result<Vec<f32>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        // The fixture text is "chunk {id} text"; prefer the later passages so
        // the reranked ordering is observably different from the fused one.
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
    // SPEC-0010-R49: Reaggregate then Diversify replace the refined ordering,
    // and the reranked emission never runs a second Document stage.
    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            ..RerankConfig::default()
        },
        // R49 tests the rerank -> reaggregate -> diversify replacement; the
        // diversity selection itself is tested in `diversity` and by R54.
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
fn reaggregation_uses_same_signals_and_weights() {
    // SPEC-0010-R49: the second aggregation keeps what the configuration names
    // of `p_max`, `title`, and `length`, weighs the cross-encoder `p_max` 10:1
    // over the filename `title`, and leaves out the lexical signals (ADR-0081).
    // A configured value only switches `p_max` and `title` on or off.
    let weights = |p_max, p_topk, coverage, title, consensus, length| DocumentWeights {
        p_max,
        p_topk,
        coverage,
        title,
        consensus,
        length,
    };
    // (configured weights, signals that stay, weights of p_max, title, length)
    let cases: [(DocumentWeights, &[&str], [f64; 3]); 5] = [
        (
            DocumentWeights::default(),
            &["p_max", "title"],
            [10.0, 1.0, 0.0],
        ),
        (
            weights(0.2, 3.0, 5.0, 7.0, 9.0, 0.0),
            &["p_max", "title"],
            [10.0, 1.0, 0.0],
        ),
        (
            weights(1.0, 1.0, 1.0, 0.0, 1.0, 0.0),
            &["p_max"],
            [10.0, 0.0, 0.0],
        ),
        (
            weights(0.0, 1.0, 1.0, 1.0, 1.0, 0.0),
            &["title"],
            [0.0, 1.0, 0.0],
        ),
        (
            weights(1.0, 1.0, 1.0, 1.0, 1.0, 0.5),
            &["p_max", "title", "length_prior"],
            [10.0, 1.0, 0.5],
        ),
    ];
    for (configured, stays, [p_max, title, length]) in cases {
        let mut config = reranking_config();
        config.document.weights = configured;
        let outcome = rerank_three_documents(&config);
        let report = outcome.document.as_ref().expect("document report");
        assert_eq!(
            report.enabled_signals.enabled_labels(),
            stays,
            "signals for {configured:?}"
        );
        assert_eq!(outcome.documents.len(), 3);
        for document in &outcome.documents {
            let signals = document.signals;
            assert_eq!(
                (signals.p_topk, signals.coverage, signals.consensus),
                (0.0, 0.0, 0.0),
                "lexical signals for {configured:?}"
            );
            let doc = document.doc_id.as_str();
            // The double's logits are 0.1, 0.8, and 0.2, min-max normalized.
            let logit = match doc {
                "middle" => 1.0,
                "last" => 1.0 / 7.0,
                _ => 0.0,
            };
            let expected_p_max = if p_max > 0.0 { logit } else { 0.0 };
            assert!(
                (f64::from(signals.p_max) - expected_p_max).abs() < 1e-6,
                "p_max of {doc} for {configured:?}: {signals:?}"
            );
            let expected_title = if title > 0.0 && doc == "first" {
                1.0
            } else {
                0.0
            };
            assert_eq!(signals.title, expected_title, "title of {doc}");
            assert_eq!(signals.length_prior > 0.0, length > 0.0);
            let expected_score = p_max * f64::from(signals.p_max)
                + title * f64::from(signals.title)
                + length * f64::from(signals.length_prior);
            assert!(
                (document.score - expected_score).abs() < 1e-5,
                "score of {doc} for {configured:?}: {} != {expected_score}",
                document.score
            );
        }
    }
}

#[test]
fn reranked_pass_reports_reaggregate_not_document() {
    // SPEC-0010-R49, R5: the second aggregation is the `Reaggregate` stage of
    // the `Reranked` emission. The `Document` stage does not run again, also
    // when the document layer is off.
    for (enabled, switch) in [
        (true, StageSwitch::Enabled),
        (false, StageSwitch::DisabledByConfig),
    ] {
        let mut config = reranking_config();
        config.document.enabled = enabled;
        let outcome = rerank_three_documents(&config);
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
            vec![(Emission::Reranked, switch)]
        );
        assert_eq!(
            runs(RankingStage::Document),
            vec![(Emission::Hybrid, switch)]
        );
    }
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

/// Three long passages, one per document, ranked 1-2-3 by the lexical channel.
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
        vec![],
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
        },
        document: DocumentConfig {
            enabled: true,
            passages_per_document: 1,
            ..DocumentConfig::default()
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
        },
        document: DocumentConfig {
            enabled: true,
            ..DocumentConfig::default()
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
    // though chunk 3 had a higher fused score; the collapsed hit selects chunk 5.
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
fn reranked_negative_logit_is_not_overridden_by_unscored_sibling_chunk() {
    // SPEC-0010-R9 / R49: when a cross-encoder scores one passage of a
    // multi-chunk document with a negative logit, collapsing to one hit per
    // document must keep the reranked passage instead of falling back to an
    // unscored sibling chunk's positive RRF score.
    struct NegativeReranker {
        descriptor: ActiveModelDescriptor,
    }
    impl CrossEncoderReranker for NegativeReranker {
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
            Ok(passages
                .iter()
                .map(|text| if text.contains("chunk 1") { -2.0 } else { -1.0 })
                .collect())
        }
    }
    let store = small_store();
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            passages_per_document: 1,
            ..RerankConfig::default()
        },
        ..RankingConfig::default()
    };
    let reranker = NegativeReranker {
        descriptor: OrdinalReranker::new().descriptor,
    };
    let cache = RerankCache::new(64);
    let outcome = run_ranking_reranked(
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
    .expect("reranked");
    let doc_a_hits: Vec<_> = outcome
        .hits
        .iter()
        .filter(|hit| hit.doc_id == "a")
        .collect();
    assert_eq!(doc_a_hits.len(), 1, "doc a appears once");
    assert_eq!(
        doc_a_hits[0].chunk_id, 1,
        "scored chunk 1 (-2.0) must not be replaced by unscored chunk 2 (+RRF)"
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
        cancel_on_instant: Option<CancelToken>,
    }
    impl EmissionObserver for RecordingObserver {
        fn emit(&mut self, payload: EmissionPayload) -> bool {
            if payload.emission == Emission::Instant
                && let Some(token) = &self.cancel_on_instant
            {
                token.cancel();
            }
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
        cancel_on_instant: None,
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

    // 2. Cancellation triggered during Instant must prevent dense embedding from running.
    let cancel = CancelToken::new();
    let mut dense_cancelled = CountingDense {
        calls: AtomicUsize::new(0),
    };
    let mut cancel_observer = RecordingObserver {
        payloads: Vec::new(),
        cancel_on_instant: Some(cancel.clone()),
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
    assert_eq!(
        dense_cancelled.calls.load(Ordering::SeqCst),
        0,
        "dense_query must not run after cancellation"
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
fn reranked_negative_logits_never_sink_below_unreranked_tail() {
    // SPEC-0010-R49 / ADR-0081: when a cross-encoder scores the top-10 prefix
    // with signed negative logits while tail documents (#11..#16) retain
    // positive stage-1 RRF scores, every reranked document must remain
    // strictly above every unreranked tail document.
    struct AllNegativeReranker {
        descriptor: ActiveModelDescriptor,
    }
    impl CrossEncoderReranker for AllNegativeReranker {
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
            Ok(passages
                .iter()
                .map(|text| if text.contains("doc-00") { -1.5 } else { -6.0 })
                .collect())
        }
    }

    let mut chunks = Vec::new();
    let mut lexical = Vec::new();
    let mut dense = Vec::new();
    for i in 0..16_i64 {
        let mut ctx = context(i + 1, &format!("doc-{i:02}"), 0, 40, "pdf");
        ctx.text = format!("chunk text for doc-{i:02}");
        chunks.push(ctx);
        lexical.push((i + 1, (20 - i) as f64));
        dense.push((i + 1, vec![1.0 - (i as f32 * 0.02), 0.1, 0.0, 0.0]));
    }
    let store = FakeStore::new(chunks, lexical, vec![(1, 1)], dense, true);
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    config.rerank.documents = 10;
    config.rerank.passages_per_document = 1;
    config.rerank.max_pairs = 10;
    let reranker = AllNegativeReranker {
        descriptor: OrdinalReranker::new().descriptor,
    };
    let outcome = run_ranking_reranked(
        &store,
        "chunk",
        Some(&[1.0, 0.1, 0.0, 0.0]),
        16,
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
    assert!(outcome.rerank.is_applied());
    assert_eq!(outcome.hits.len(), 16);
    assert_eq!(
        outcome.hits[0].doc_id, "doc-00",
        "highest reranked doc (-1.5) must lead even with a negative logit"
    );
    let top10_ids: std::collections::HashSet<&str> = outcome.hits[..10]
        .iter()
        .map(|h| h.doc_id.as_str())
        .collect();
    for i in 0..10 {
        let expected = format!("doc-{i:02}");
        assert!(
            top10_ids.contains(expected.as_str()),
            "reranked doc {expected} must stay in top 10, got {:?}",
            outcome
                .hits
                .iter()
                .map(|h| (&h.doc_id, h.score))
                .collect::<Vec<_>>()
        );
    }
    assert!(
        outcome.hits[9].score > outcome.hits[10].score,
        "lowest reranked hit ({}) must strictly exceed highest unreranked tail hit ({})",
        outcome.hits[9].score,
        outcome.hits[10].score
    );
}

#[test]
fn reranked_multi_passage_doc_ignores_unscored_sibling_rrf_in_reaggregate() {
    // SPEC-0010-R49 / ADR-0081: inside a multi-passage reranked document,
    // `p_max` and `p_topk` must read only scored passages so an unscored
    // sibling chunk's positive RRF score never overrides a negative logit.
    struct SelectiveReranker {
        descriptor: ActiveModelDescriptor,
    }
    impl CrossEncoderReranker for SelectiveReranker {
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
            Ok(passages
                .iter()
                .map(|text| {
                    if text.contains("single-doc") {
                        -1.0
                    } else {
                        -8.0
                    }
                })
                .collect())
        }
    }

    let mut c1 = context(1, "multi-doc", 0, 30, "pdf");
    c1.text = "chunk multi-doc passage 0".into();
    let mut c2 = context(2, "multi-doc", 30, 60, "pdf");
    c2.text = "chunk multi-doc passage 1".into();
    let mut c3 = context(3, "single-doc", 0, 30, "pdf");
    c3.text = "chunk single-doc passage 0".into();
    let store = FakeStore::new(
        vec![c1, c2, c3],
        vec![(1, 3.0), (2, 2.5), (3, 2.0)],
        vec![],
        vec![(1, dense_vec(3)), (2, dense_vec(2)), (3, dense_vec(2))],
        true,
    );
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    config.rerank.passages_per_document = 1;
    let reranker = SelectiveReranker {
        descriptor: OrdinalReranker::new().descriptor,
    };
    let outcome = run_ranking_reranked(
        &store,
        "chunk",
        Some(&dense_vec(3)),
        10,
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
    assert_eq!(
        outcome.hits[0].doc_id, "single-doc",
        "single-doc (-1.0) must beat multi-doc (-8.0) instead of multi-doc being rescued by unscored sibling RRF"
    );
}

#[test]
fn reranked_hit_collapse_preserves_reaggregate_document_score_order() {
    // SPEC-0010-R49 / ADR-0081: `collapse_to_document_hits` on the Reranked
    // emission must emit `document.score` rather than raw passage `best.score`
    // so document-level signals (`title`, `coverage`, `consensus`) are honored.
    struct CloseLogitReranker {
        descriptor: ActiveModelDescriptor,
    }
    impl CrossEncoderReranker for CloseLogitReranker {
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
            // Give doc-a slightly lower logit than doc-b, but doc-a has title +
            // full consensus + full coverage while doc-b has no title match.
            Ok(passages
                .iter()
                .map(|text| {
                    if text.contains("doc-a") {
                        0.49
                    } else if text.contains("doc-b") {
                        0.50
                    } else {
                        -2.0
                    }
                })
                .collect())
        }
    }

    let mut ca = context(1, "doc-a", 0, 30, "pdf");
    ca.text = "alpha beta doc-a".into();
    let mut cb = context(2, "doc-b", 0, 30, "pdf");
    cb.text = "alpha doc-b".into();
    let mut cc = context(3, "doc-c", 0, 30, "pdf");
    cc.text = "alpha doc-c".into();
    let store = FakeStore::new(
        vec![ca, cb, cc],
        vec![(1, 3.0), (2, 2.0), (3, 1.0)],
        vec![(1, 1)],
        vec![(1, dense_vec(3)), (2, dense_vec(2)), (3, dense_vec(1))],
        true,
    );
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    let reranker = CloseLogitReranker {
        descriptor: OrdinalReranker::new().descriptor,
    };
    let outcome = run_ranking_reranked(
        &store,
        "alpha beta",
        Some(&dense_vec(3)),
        10,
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
    let expected_doc_order: Vec<&str> = outcome
        .documents
        .iter()
        .map(|d| d.doc_id.as_str())
        .collect();
    let hit_doc_order: Vec<&str> = outcome.hits.iter().map(|h| h.doc_id.as_str()).collect();
    assert_eq!(
        hit_doc_order, expected_doc_order,
        "reranked hits must preserve Reaggregate document.score ordering"
    );
    assert_eq!(
        outcome.hits[0].doc_id, "doc-a",
        "doc-a's title + coverage + consensus signals must win over a 0.01 raw logit gap"
    );
}

#[test]
fn reranked_prefix_strictly_outranks_unreranked_tail_property() {
    // SPEC-0010-R49 / ADR-0081 property: across varied signed logit ranges
    // (all-negative, mixed, all-positive, tied) and tail sizes, every reranked
    // document strictly outranks every unreranked tail document and all hit
    // scores remain finite and in (0, 1].
    struct TableReranker {
        descriptor: ActiveModelDescriptor,
        logits: Vec<f32>,
    }
    impl CrossEncoderReranker for TableReranker {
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
            Ok(passages
                .iter()
                .enumerate()
                .map(|(i, _)| self.logits[i % self.logits.len()])
                .collect())
        }
    }

    let logit_cases: &[&[f32]] = &[
        &[-10.0, -9.0, -8.0, -7.0, -6.0, -5.0, -4.0, -3.0, -2.0, -1.0],
        &[-5.0, -5.0, -5.0, -5.0, -5.0, -5.0, -5.0, -5.0, -5.0, -5.0],
        &[-8.0, 0.0, 4.5, -0.1, -12.0, 9.2, -3.3, 0.01, -0.01, 2.0],
        &[
            0.001, 0.002, 0.003, 0.004, 0.005, 0.006, 0.007, 0.008, 0.009, 0.010,
        ],
    ];
    for (case_idx, logits) in logit_cases.iter().enumerate() {
        let mut chunks = Vec::new();
        let mut lexical = Vec::new();
        let mut dense = Vec::new();
        for i in 0..18_i64 {
            let mut ctx = context(i + 1, &format!("d-{i:02}"), 0, 30, "txt");
            ctx.text = format!("query term doc {i:02}");
            chunks.push(ctx);
            lexical.push((i + 1, (30 - i) as f64));
            dense.push((i + 1, vec![1.0 - (i as f32 * 0.01), 0.1, 0.0, 0.0]));
        }
        let store = FakeStore::new(chunks, lexical, vec![], dense, true);
        let mut config = RankingConfig::default();
        config.rerank.enabled = true;
        config.rerank.documents = 10;
        config.rerank.max_pairs = 10;
        let reranker = TableReranker {
            descriptor: OrdinalReranker::new().descriptor,
            logits: logits.to_vec(),
        };
        let outcome = run_ranking_reranked(
            &store,
            "query term",
            Some(&[1.0, 0.1, 0.0, 0.0]),
            18,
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
        assert_eq!(outcome.hits.len(), 18, "case {case_idx}");
        for hit in &outcome.hits {
            assert!(
                hit.score.is_finite() && hit.score > 0.0 && hit.score <= 1.0,
                "case {case_idx}: hit score out of (0, 1]: {}",
                hit.score
            );
        }
        assert!(
            outcome.hits[9].score > outcome.hits[10].score,
            "case {case_idx}: boundary violated ({} <= {})",
            outcome.hits[9].score,
            outcome.hits[10].score
        );
    }
}

#[test]
fn rerank_depth_respects_configured_document_limit_and_band_order() {
    // SPEC-0010-R49 (ADR-0083 S3.2): moving `(documents, max_pairs)` together
    // to `(15, 15)` or `(20, 20)` reranks exactly that prefix (even promoting
    // the last document of the reranked prefix to rank 1) and stitches the
    // reranked prefix strictly above the unreranked tail.
    struct PromoteLastReranker {
        descriptor: ActiveModelDescriptor,
        target_marker: String,
    }
    impl CrossEncoderReranker for PromoteLastReranker {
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
            Ok(passages
                .iter()
                .map(|text| {
                    if text.contains(&self.target_marker) {
                        5.0
                    } else {
                        -2.0
                    }
                })
                .collect())
        }
    }

    for depth in [15_usize, 20] {
        let total = 25_usize;
        let mut chunks = Vec::new();
        let mut lexical = Vec::new();
        let mut dense = Vec::new();
        for i in 0..total as i64 {
            let mut ctx = context(i + 1, &format!("d-{i:02}"), 0, 30, "txt");
            ctx.text = format!("conceptual query doc-{i:02}");
            chunks.push(ctx);
            lexical.push((i + 1, (50 - i) as f64));
            dense.push((i + 1, vec![1.0 - (i as f32 * 0.01), 0.1, 0.0, 0.0]));
        }
        let store = FakeStore::new(chunks, lexical, vec![], dense, true);
        let mut config = RankingConfig::default();
        config.rerank.enabled = true;
        config.rerank.documents = depth;
        config.rerank.passages_per_document = 1;
        config.rerank.max_pairs = depth;
        let promoted_marker = format!("doc-{:02}", depth - 1);
        let reranker = PromoteLastReranker {
            descriptor: OrdinalReranker::new().descriptor,
            target_marker: promoted_marker,
        };
        let outcome = run_ranking_reranked(
            &store,
            "conceptual query about long documents",
            Some(&[1.0, 0.1, 0.0, 0.0]),
            total,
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
        assert_eq!(outcome.hits.len(), total, "depth {depth}");
        // The last document inside the configured rerank prefix (`depth - 1`)
        // was promoted to rank 1 by the cross-encoder.
        assert_eq!(
            outcome.hits[0].doc_id,
            format!("d-{:02}", depth - 1),
            "depth {depth}: document at fused rank {depth} must be reranked to #1"
        );
        // Every reranked prefix document stays strictly above the unreranked tail.
        assert!(
            outcome.hits[depth - 1].score > outcome.hits[depth].score,
            "depth {depth}: band boundary violated ({} <= {})",
            outcome.hits[depth - 1].score,
            outcome.hits[depth].score
        );
        // Tail order starts with the first unreranked document (`d-{depth}`).
        assert_eq!(
            outcome.hits[depth].doc_id,
            format!("d-{depth:02}"),
            "depth {depth}: first tail document must remain at index {depth}"
        );
    }
}

#[test]
fn non_reranked_emission_orders_by_document_score_when_enabled() {
    // ADR-0083 S3.4: when `order_non_reranked_by_document_score` is off (the
    // as-built default), non-reranked emissions order by raw `best.score`;
    // when enabled, they order by `document.score` (`p_max 10 : title 1`) so
    // a filename hit breaks near-ties in favor of the named file.
    let mut c1 = context(1, "doc-a", 0, 30, "txt");
    c1.text = "acordo fornecimento manutencao predial".into();
    let mut c2 = context(2, "doc-b", 0, 30, "txt");
    c2.text = "acordo fornecimento manutencao predial".into();
    let mut c3 = context(3, "doc-c", 0, 30, "txt");
    c3.text = "outra nota arquivo".into();

    // `doc-a` is lexical #1 + dense #1; `doc-b` is lexical #8 + dense #2 +
    // filename #1, anchored by `doc-c` at lexical #7 (lexical-only min anchor)
    // so `doc-a` leads on raw fused `best.score` while `p_max 10 : title 1`
    // promotes `doc-b` above `doc-a`.
    let mut chunks = vec![c1, c2, c3];
    for i in 4..=8_i64 {
        let mut filler = context(i, &format!("doc-z{i}"), 0, 30, "txt");
        filler.text = format!("filler note {i}");
        chunks.push(filler);
    }
    let lexical = vec![
        (1, 10.0), // doc-a at lexical #1
        (4, 9.0),
        (5, 8.0),
        (6, 7.0),
        (7, 6.0),
        (8, 5.0),
        (3, 4.0), // doc-c at lexical #7 (lexical-only anchor for min)
        (2, 1.0), // doc-b at lexical #8
    ];
    let dense = vec![
        (1, vec![1.0, 0.0, 0.0, 0.0]),   // doc-a at dense #1
        (2, vec![0.99, 0.05, 0.0, 0.0]), // doc-b at dense #2
        (4, vec![0.7, 0.5, 0.0, 0.0]),
        (5, vec![0.6, 0.6, 0.0, 0.0]),
        (6, vec![0.5, 0.7, 0.0, 0.0]),
        (7, vec![0.4, 0.8, 0.0, 0.0]),
        (8, vec![0.3, 0.9, 0.0, 0.0]),
    ];
    // Only `doc-b` (`file_id = 2, ordinal_zero_passage = 2`) has a filename hit.
    let filename = vec![(2, 2_i64)];
    let store = FakeStore::new(chunks, lexical, filename, dense, true);

    let mut config_off = RankingConfig::default();
    config_off.rerank.enabled = false;
    config_off.document.order_non_reranked_by_document_score = false;
    let outcome_off = run_ranking(
        &store,
        "acordo fornecimento manutencao predial copia",
        Some(&[1.0, 0.0, 0.0, 0.0]),
        8,
        &config_off,
        None,
    )
    .expect("off");
    assert_eq!(
        outcome_off.hits[0].doc_id, "doc-a",
        "with switch off, higher fused best.score (doc-a) leads"
    );

    let mut config_on = config_off;
    config_on.document.order_non_reranked_by_document_score = true;
    let outcome_on = run_ranking(
        &store,
        "acordo fornecimento manutencao predial copia",
        Some(&[1.0, 0.0, 0.0, 0.0]),
        8,
        &config_on,
        None,
    )
    .expect("on");
    assert_eq!(
        outcome_on.hits[0].doc_id, "doc-b",
        "with switch on, p_max 10 : title 1 document.score promotes filename-matched doc-b above doc-a"
    );
}

#[test]
fn reranked_cross_language_hit_is_not_overruled_by_lexical_coverage_or_consensus() {
    // SPEC-0010-R49 / ADR-0081 (Wave 4 sdc-v3 sweep): a cross-language document
    // with zero literal term overlap (coverage=0, title=0, dense-only consensus)
    // that wins decisively in the cross-encoder must outrank a lexical+title
    // false positive in Reaggregate.
    struct CrossLangReranker {
        descriptor: ActiveModelDescriptor,
    }
    impl CrossEncoderReranker for CrossLangReranker {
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
            Ok(passages
                .iter()
                .map(|text| {
                    if text.contains("recibo imposto") {
                        6.0
                    } else {
                        -2.0
                    }
                })
                .collect())
        }
    }

    let mut false_pos = context(1, "doc-en-false-pos", 0, 30, "pdf");
    false_pos.text = "tax receipt template unrelated".into();
    let mut pt_match = context(2, "doc-pt-true-match", 0, 30, "pdf");
    pt_match.text = "recibo imposto renda declarado".into();
    let store = FakeStore::new(
        vec![false_pos, pt_match],
        vec![(1, 5.0)],
        vec![(1, 1)],
        vec![(1, dense_vec(2)), (2, dense_vec(3))],
        true,
    );
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    let reranker = CrossLangReranker {
        descriptor: OrdinalReranker::new().descriptor,
    };
    let outcome = run_ranking_reranked(
        &store,
        "tax receipt",
        Some(&dense_vec(3)),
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
    assert_eq!(
        outcome.hits[0].doc_id, "doc-pt-true-match",
        "cross-encoder winner (+6.0) must beat lexical+title false positive (-2.0)"
    );
}

/// The context of a file without text: its record, and no text.
fn file_context(file: i64, doc: &str) -> ChunkContext {
    ChunkContext {
        unit: UnitRef::File(FileId(file)),
        text: String::new(),
        ..context(file, doc, 0, 0, "png")
    }
}

/// Three documents and a picture that the name index finds first. `picture`
/// decides where the tie with the best document puts it.
fn store_with_a_picture(picture: &str) -> FakeStore {
    FakeStore::new(
        vec![
            context(1, "a", 0, 10, "txt"),
            context(2, "b", 0, 10, "txt"),
            context(3, "c", 0, 10, "txt"),
            file_context(7, picture),
        ],
        vec![(1, 4.0), (3, 3.0), (2, 2.0)],
        vec![(7, 0)],
        Vec::new(),
        true,
    )
}

#[test]
fn a_file_without_text_keeps_its_place_among_reranked_documents() {
    // SPEC-0010-R49, R71: the reranker turns the documents around, and the
    // picture keeps the number of its place with the score of a neighbour.
    let config = RankingConfig {
        rerank: RerankConfig {
            enabled: true,
            ..RerankConfig::default()
        },
        diversity: DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        },
        ..RankingConfig::default()
    };
    // (name of the picture, limit, list before, list after)
    let cases: [(&str, usize, &[i64], &[i64]); 3] = [
        // In the middle: the score of the nearest document before it.
        ("picture", 10, &[1, 0, 3, 2], &[2, 0, 3, 1]),
        // First: the score of the first document after it.
        ("0-picture", 10, &[0, 1, 3, 2], &[0, 2, 3, 1]),
        // A short list: the documents fill the places that are left.
        ("picture", 3, &[1, 0, 3], &[2, 0, 3]),
    ];
    for (picture, limit, before, after) in cases {
        let store = store_with_a_picture(picture);
        let refined = run_ranking(&store, "chunk", None, limit, &config, None).expect("ranking");
        assert_eq!(hit_ids(&refined), before, "{picture}, {limit}");

        let reranker = OrdinalReranker::new();
        let reranked = run_ranking_reranked(
            &store,
            "chunk",
            None,
            limit,
            &config,
            &RerankWiring {
                reranker: Some(&reranker),
                cache: None,
                per_pair_ms: None,
                clock: None,
                cost_sink: None,
            },
        )
        .expect("ranking");
        assert!(
            matches!(reranked.rerank, RerankOutcome::Applied { pairs: 3, .. }),
            "the picture is not counted: {:?}",
            reranked.rerank
        );
        assert_eq!(hit_ids(&reranked), after, "{picture}, {limit}");

        let place = after.iter().position(|id| *id == 0).expect("the picture");
        let file = &reranked.hits[place];
        assert_eq!(file.unit, Some(HitUnit::File));
        assert_eq!((file.start, file.end, file.page), (0, 0, None));
        assert_eq!(file.snippet, "");
        let neighbour = if place == 0 { 1 } else { place - 1 };
        assert_eq!(file.score, reranked.hits[neighbour].score);
        assert_eq!(reranked.ranked_hits[place].passage_id, PassageId(0));
        assert_eq!(
            reranked
                .ranked_hits
                .iter()
                .map(|hit| hit.doc_id.as_str())
                .collect::<Vec<_>>(),
            reranked
                .hits
                .iter()
                .map(|hit| hit.doc_id.as_str())
                .collect::<Vec<_>>()
        );
    }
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
