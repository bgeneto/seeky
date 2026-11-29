use crate::{Error, Result};
use seeky_core::{
    BackendDescriptor, CandidateDepths, ChannelId, ChunkContext, DepthReport, DocumentMetadata,
    FileId, FileSet, FilenameIndex, FilenameQuery, FilterApplication, FilterMode, FilterReport,
    FilterSupport, Hydration, IndexError, LexicalIndex, LexicalQuery, Modality, PassageId,
    QueryVector, RankingTag, ResolvedFilter, RetrieverKind, SearchHit, SearchStage, StageTiming,
    TaggedRanking, UnitFilter, UnitRef, VectorIndex, document_matches,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// The first-stage backends of one read snapshot (SPEC-0006 section 4.4).
///
/// A missing component is `None`: the channel is absent from the generation, not
/// failing. `seeky-search` never names a store type for retrieval (R20).
#[derive(Clone, Copy)]
pub struct FirstStage<'a> {
    /// Lexical backend.
    pub lexical: Option<&'a dyn LexicalIndex>,
    /// Filename backend.
    pub filename: Option<&'a dyn FilenameIndex>,
    /// Dense backend of the query vector's modality.
    pub vector: Option<&'a dyn VectorIndex>,
}

/// One search pipeline invocation.
#[derive(Clone, Copy)]
pub struct SearchParameters<'a> {
    /// Query text.
    pub query: &'a str,
    /// Query embedding when the semantic channel runs.
    pub query_vector: Option<&'a [f32]>,
    /// Effective result depth; the caller has already applied the mode clamp
    /// or the evaluation bound.
    pub limit: usize,
    /// Candidate depth requested from each first-stage retriever.
    pub candidate_depths: CandidateDepths,
    /// Validated metadata filter.
    pub filter: Option<&'a ResolvedFilter>,
    /// Which predicate kinds the caller's configuration can push down.
    pub filter_support: FilterSupport,
    /// Allowed files of `filter`, built by the store (SPEC-0006 section 4.4).
    pub allowed_files: Option<&'a FileSet>,
    /// First-stage backends of the snapshot.
    pub first_stage: FirstStage<'a>,
    /// Hydration seam of the same snapshot.
    pub hydration: &'a dyn Hydration,
    /// Opt-in stage timings.
    pub telemetry: bool,
}

/// Pipeline output, including evaluation diagnostics.
#[derive(Clone, Debug)]
pub struct SearchResult {
    /// Ranked hits.
    pub hits: Vec<SearchHit>,
    /// Depth diagnostics.
    pub depth: DepthReport,
    /// Filter diagnostics when a filter was requested.
    pub filter: Option<FilterReport>,
    /// Stage timings in canonical order; empty unless telemetry was requested.
    pub stages: Vec<StageTiming>,
}

/// v1 signature: one blocking lexical/hybrid search, clamped to 1..=50.
pub fn search(
    first_stage: &FirstStage<'_>,
    hydration: &dyn Hydration,
    query: &str,
    query_vector: Option<&[f32]>,
    limit: usize,
) -> Result<Vec<SearchHit>> {
    let limit = limit.clamp(1, 50);
    let candidate_depths = CandidateDepths {
        filename: 40,
        lexical: 80,
        dense: if query_vector.is_some() { 80 } else { 0 },
    };
    let result = search_first_stage(&SearchParameters {
        query,
        query_vector,
        limit,
        candidate_depths,
        filter: None,
        filter_support: FilterSupport::FULL,
        allowed_files: None,
        first_stage: *first_stage,
        hydration,
        telemetry: false,
    })?;
    Ok(result.hits)
}

/// Evaluation pipeline with optional filters, telemetry, and depth reporting.
pub fn search_first_stage(params: &SearchParameters<'_>) -> Result<SearchResult> {
    let limit = params.limit.max(1);
    let mut filter_depths = params.candidate_depths;
    if params.query_vector.is_none() {
        filter_depths.dense = 0;
    }
    let first_stage = params.first_stage;

    let pushdown_filter = pushdown_filter(params, &filter_depths);
    let unit_filter = match (pushdown_filter, params.allowed_files) {
        (Some(_), Some(files)) => UnitFilter::Files(files),
        _ => UnitFilter::All,
    };

    let mut stages = Vec::with_capacity(5);

    let started = Instant::now();
    let lexical = {
        let _span = tracing::info_span!("search.lexical", limit = filter_depths.lexical).entered();
        match (first_stage.lexical, fts_query(params.query)) {
            (Some(index), Some(text)) if filter_depths.lexical > 0 => index
                .search(&LexicalQuery { text }, unit_filter, filter_depths.lexical)
                .map_err(Error::Index)?,
            _ => Vec::new(),
        }
    };
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Lexical,
        started,
        None,
        lexical.len(),
    );

    let started = Instant::now();
    let dense = match (params.query_vector, first_stage.vector) {
        (Some(values), Some(index)) if filter_depths.dense > 0 => {
            let _span = tracing::info_span!("search.dense", limit = filter_depths.dense).entered();
            let query = QueryVector {
                space_key: index.space().space_key.as_str(),
                values,
            };
            match index.search(&query, unit_filter, filter_depths.dense) {
                Ok(hits) => hits
                    .into_iter()
                    .map(|hit| match hit.unit {
                        UnitRef::Passage(id) => (id.0, hit.score),
                        UnitRef::Visual(id) => (id.0, hit.score),
                    })
                    .collect(),
                // v1 behavior: a query that does not fit the active space or
                // instance degrades to lexical search instead of failing.
                Err(
                    IndexError::DimensionMismatch { .. }
                    | IndexError::NonFiniteVector
                    | IndexError::SpaceMismatch,
                ) => Vec::new(),
                Err(error) => return Err(Error::Index(error)),
            }
        }
        _ => Vec::new(),
    };
    if params.query_vector.is_some() {
        record_stage(
            params.telemetry,
            &mut stages,
            SearchStage::Dense,
            started,
            None,
            dense.len(),
        );
    }

    let started = Instant::now();
    let filename = {
        let _span =
            tracing::info_span!("search.filename", limit = filter_depths.filename).entered();
        match (first_stage.filename, filter_depths.filename) {
            (Some(index), depth) if depth > 0 => {
                let hits = index
                    .search(
                        &FilenameQuery {
                            text: params.query.to_string(),
                        },
                        unit_filter,
                        depth,
                    )
                    .map_err(Error::Index)?;
                map_filename_hits(params.hydration, &hits)?
            }
            _ => Vec::new(),
        }
    };
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Filename,
        started,
        None,
        filename.len(),
    );

    let lexical_ids: Vec<i64> = lexical.iter().map(|hit| hit.unit.0).collect();
    let semantic_ids: Vec<i64> = dense.iter().map(|(id, _)| *id).collect();
    let lexical_set: HashSet<i64> = lexical_ids.iter().copied().collect();
    let semantic_set: HashSet<i64> = semantic_ids.iter().copied().collect();
    let filename_set: HashSet<i64> = filename.iter().copied().collect();
    let candidates_in = lexical_ids.len() + semantic_ids.len() + filename.len();
    let candidate_cap_reached = cap_reached(
        &filter_depths,
        params.query_vector,
        lexical.len(),
        dense.len(),
        filename.len(),
    );

    let started = Instant::now();
    let fused = {
        let _span = tracing::info_span!("search.fuse").entered();
        let tag = |retriever| RankingTag {
            retriever,
            channel: ChannelId::text(),
            modality: Modality::Text,
        };
        let rankings = vec![
            TaggedRanking {
                tag: tag(RetrieverKind::Lexical),
                units: lexical_ids
                    .iter()
                    .map(|id| UnitRef::Passage(PassageId(*id)))
                    .collect(),
            },
            TaggedRanking {
                tag: tag(RetrieverKind::Dense),
                units: semantic_ids
                    .iter()
                    .map(|id| UnitRef::Passage(PassageId(*id)))
                    .collect(),
            },
            TaggedRanking {
                tag: tag(RetrieverKind::Filename),
                units: filename
                    .iter()
                    .map(|id| UnitRef::Passage(PassageId(*id)))
                    .collect(),
            },
        ];
        fused_passages(&fuse_tagged_rankings(&rankings, 60.0))
    };
    let pool_len = fused.len();
    let post_filtering = params.filter.is_some() && pushdown_filter.is_none();

    let mut filter_report = None;
    let mut top: Vec<(ChunkContext, f64)> = Vec::new();
    let mut examined = pool_len;
    let mut matched = pool_len;
    if !fused.is_empty() {
        // Post filtering must see the complete pool; every other path only
        // needs the response depth, so the interactive cost is unchanged.
        let fetch = if post_filtering {
            pool_len
        } else {
            pool_len.min(limit)
        };
        let ids: Vec<PassageId> = fused[..fetch]
            .iter()
            .map(|(id, _)| PassageId(*id))
            .collect();
        let contexts = params.hydration.hydrate(&ids).map_err(Error::Storage)?;
        let by_id: HashMap<i64, ChunkContext> = contexts
            .into_iter()
            .map(|context| (context.chunk_id, context))
            .collect();
        let mut candidates: Vec<(ChunkContext, f64)> = Vec::new();
        for (id, score) in &fused[..fetch] {
            if let Some(context) = by_id.get(id) {
                candidates.push((context.clone(), *score));
            }
        }

        let survivors = match params.filter {
            Some(filter) if post_filtering => {
                let survivors: Vec<(ChunkContext, f64)> = candidates
                    .into_iter()
                    .filter(|(context, _)| context_matches(filter, context))
                    .collect();
                examined = pool_len;
                matched = survivors.len();
                survivors
            }
            _ => candidates,
        };
        top = survivors.into_iter().take(limit).collect();
    }
    if params.filter.is_some() {
        let mode = if pushdown_filter.is_some() {
            FilterMode::Pushdown
        } else {
            FilterMode::Post
        };
        let applications = params
            .filter
            .map(|filter| {
                filter
                    .active_kinds()
                    .into_iter()
                    .map(|kind| FilterApplication { kind, mode })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let returned = matched.min(limit);
        filter_report = Some(FilterReport {
            mode,
            applications,
            examined,
            matched,
            returned,
            possibly_incomplete: candidate_cap_reached && matched < limit,
        });
    }
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Fuse,
        started,
        Some(candidates_in),
        top.len(),
    );

    let started = Instant::now();
    let mut hits: Vec<SearchHit> = Vec::with_capacity(top.len());
    let selected = top.len();
    if !top.is_empty() {
        let _span = tracing::info_span!("search.snippets", results = top.len()).entered();
        let max_score = top
            .iter()
            .map(|(_, score)| *score)
            .fold(f64::MIN, f64::max)
            .max(1e-12);
        for (context, score) in top {
            let mut matched = Vec::new();
            if lexical_set.contains(&context.chunk_id) {
                matched.push("bm25".to_string());
            }
            if semantic_set.contains(&context.chunk_id) {
                matched.push("semantic".to_string());
            }
            if filename_set.contains(&context.chunk_id) {
                matched.push("filename".to_string());
            }
            let score = (score / max_score * 1000.0).round() / 1000.0;
            if !score.is_finite() {
                return Err(Error::Internal("non-finite search score".into()));
            }
            hits.push(SearchHit {
                chunk_id: context.chunk_id,
                doc_id: context.doc_id.clone(),
                title: context.title.clone(),
                path: context.path.clone(),
                ext: context.ext.clone(),
                snippet: snippet(&context.text, params.query),
                score,
                page: context.page,
                start: context.start,
                end: context.end,
                matched,
            });
        }
        hits.sort_by(rank_hits);
        for hit in &hits {
            if !hit.score.is_finite() {
                return Err(Error::Internal("non-finite search score".into()));
            }
        }
    }
    if selected > 0 {
        record_stage(
            params.telemetry,
            &mut stages,
            SearchStage::Snippets,
            started,
            Some(selected),
            hits.len(),
        );
    }

    let mut distinct_documents = std::collections::HashSet::with_capacity(hits.len());
    for hit in &hits {
        distinct_documents.insert(hit.doc_id.as_str());
    }
    let depth = DepthReport {
        requested_hits: limit,
        returned_hits: hits.len(),
        distinct_documents: distinct_documents.len(),
        candidate_depths: filter_depths,
        candidate_cap_reached,
    };
    if params.telemetry {
        stages.sort_by_key(|timing| timing.stage as u8);
    }
    Ok(SearchResult {
        hits,
        depth,
        filter: filter_report,
        stages,
    })
}

/// The filter to push down, if every enabled backend applies it itself.
///
/// R22: a backend that does not declare `supports_pushdown` makes the caller
/// post-filter and report `Post`, never `Pushdown`.
fn pushdown_filter<'a>(
    params: &SearchParameters<'a>,
    depths: &CandidateDepths,
) -> Option<&'a ResolvedFilter> {
    let filter = params.filter.filter(|filter| !filter.is_empty())?;
    params.allowed_files?;
    if !filter
        .active_kinds()
        .iter()
        .all(|kind| params.filter_support.supports(*kind))
    {
        return None;
    }
    let lexical = params.first_stage.lexical.filter(|_| depths.lexical > 0);
    let filename = params.first_stage.filename.filter(|_| depths.filename > 0);
    let vector = params
        .first_stage
        .vector
        .filter(|_| depths.dense > 0 && params.query_vector.is_some());
    let declared = |descriptor: &BackendDescriptor| descriptor.supports_pushdown;
    if lexical.is_some_and(|index| !declared(index.descriptor())) {
        return None;
    }
    if filename.is_some_and(|index| !declared(index.descriptor())) {
        return None;
    }
    if vector.is_some_and(|index| !declared(index.descriptor())) {
        return None;
    }
    Some(filter)
}

/// Map filename hits to the ordinal-0 passages of their files (R23).
fn map_filename_hits(
    hydration: &dyn Hydration,
    hits: &[seeky_core::Scored<FileId>],
) -> Result<Vec<i64>> {
    if hits.is_empty() {
        return Ok(Vec::new());
    }
    let files: Vec<FileId> = hits.iter().map(|hit| hit.unit).collect();
    let passages = hydration
        .ordinal_zero_passages(&files)
        .map_err(Error::Storage)?;
    Ok(passages
        .into_iter()
        .flatten()
        .map(|passage| passage.0)
        .collect())
}

fn cap_reached(
    depths: &CandidateDepths,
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

fn context_matches(filter: &ResolvedFilter, context: &ChunkContext) -> bool {
    document_matches(
        filter,
        &DocumentMetadata {
            ext: &context.ext,
            size: context.size,
            modified_ns: context.modified_ns,
            path: &context.path,
        },
    )
}

fn record_stage(
    telemetry: bool,
    stages: &mut Vec<StageTiming>,
    stage: SearchStage,
    started: Instant,
    items_in: Option<usize>,
    items_out: usize,
) {
    if !telemetry {
        return;
    }
    stages.push(StageTiming {
        stage,
        duration_ns: started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
        items_in: items_in.map(|value| value as u64),
        items_out: Some(items_out as u64),
    });
}

/// Deterministic total order over response hits (SPEC-0002 R18).
fn rank_hits(left: &SearchHit, right: &SearchHit) -> std::cmp::Ordering {
    right
        .score
        .partial_cmp(&left.score)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| left.doc_id.cmp(&right.doc_id))
        .then_with(|| left.start.cmp(&right.start))
        .then_with(|| left.end.cmp(&right.end))
        .then_with(|| left.chunk_id.cmp(&right.chunk_id))
}

fn fts_query(query: &str) -> Option<String> {
    let mut terms = Vec::new();
    for token in query.split(|c: char| !c.is_alphanumeric()) {
        let token = token.trim();
        if token.chars().count() >= 2 {
            terms.push(format!("\"{}\"*", token.replace('"', "")));
        }
    }
    terms.dedup();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

/// Reciprocal rank fusion over a variable-length list of tagged rankings
/// (SPEC-0006-R30, ADR-0023 decision 1.5).
///
/// Every ranking contributes `1 / (k + rank + 1)` per unit; raw backend scores
/// never enter the computation, so rankings from different instances or
/// modalities are fused on rank alone. Ties break by unit, so the output is
/// deterministic.
#[must_use]
pub fn fuse_tagged_rankings(rankings: &[TaggedRanking], k: f64) -> Vec<(UnitRef, f64)> {
    let mut scores: HashMap<UnitRef, f64> = HashMap::new();
    for ranking in rankings {
        for (index, unit) in ranking.units.iter().enumerate() {
            *scores.entry(*unit).or_insert(0.0) += 1.0 / (k + (index as f64) + 1.0);
        }
    }
    let mut result: Vec<(UnitRef, f64)> = scores.into_iter().collect();
    result.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.0.cmp(&right.0))
    });
    result
}

/// Keep the passage units of a fused ranking in the text hit space.
fn fused_passages(fused: &[(UnitRef, f64)]) -> Vec<(i64, f64)> {
    fused
        .iter()
        .filter_map(|(unit, score)| match unit {
            UnitRef::Passage(id) => Some((id.0, *score)),
            UnitRef::Visual(_) => None,
        })
        .collect()
}

fn snippet(text: &str, query: &str) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= 320 {
        return clean;
    }
    let lower = clean.to_lowercase();
    let needle = query
        .split_whitespace()
        .find(|t| t.len() >= 3)
        .map(str::to_lowercase);
    if let Some(needle) = needle
        && let Some(byte_pos) = lower.find(&needle)
    {
        let char_pos = lower[..byte_pos].chars().count();
        let start = char_pos.saturating_sub(80);
        let snippet: String = clean.chars().skip(start).take(320).collect();
        return format!("…{}…", snippet.trim());
    }
    format!("{}…", clean.chars().take(320).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{
        ChannelId, FilterKind, IndexKind, Metric, Modality, RankingTag, RetrieverKind, Scored,
        StoreError, TaggedRanking, VectorSpace, VisualUnitId,
    };

    /// Embedding dimension of the synthetic test vectors.
    const TEST_DIM: usize = 384;

    /// In-memory corpus with full metadata, used for pipeline property tests.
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
            }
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
                    .filter(|chunk| files.contains(FileId(chunk.chunk_id)))
                    .map(|chunk| chunk.chunk_id)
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
        ) -> std::result::Result<Vec<Scored<PassageId>>, IndexError> {
            let allowed = self.store.allowed_ids(filter);
            Ok(self
                .store
                .lexical
                .iter()
                .filter(|(id, _)| allowed.as_ref().is_none_or(|allowed| allowed.contains(id)))
                .take(limit)
                .map(|(id, score)| Scored {
                    unit: PassageId(*id),
                    score: *score as f32,
                })
                .collect())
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
            _query: &FilenameQuery,
            filter: UnitFilter<'_>,
            limit: usize,
        ) -> std::result::Result<Vec<Scored<FileId>>, IndexError> {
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
                .map(|(index, (file, _))| Scored {
                    unit: FileId(*file),
                    score: 1.0 / (index as f32 + 1.0),
                })
                .collect())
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
                        .map(|(a, b)| a * b)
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
            Ok(ids
                .iter()
                .filter_map(|id| {
                    self.chunks
                        .iter()
                        .find(|chunk| chunk.chunk_id == id.0)
                        .cloned()
                })
                .collect())
        }

        fn ordinal_zero_passages(
            &self,
            files: &[FileId],
        ) -> std::result::Result<Vec<Option<PassageId>>, StoreError> {
            Ok(files
                .iter()
                .map(|file| {
                    self.filename
                        .iter()
                        .find(|(candidate, _)| FileId(*candidate) == *file)
                        .map(|(_, passage)| PassageId(*passage))
                })
                .collect())
        }
    }

    fn context(chunk_id: i64, doc: &str, start: i64, end: i64, ext: &str) -> ChunkContext {
        ChunkContext {
            chunk_id,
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
            locator: None,
        }
    }

    /// Run the pipeline over a fake corpus.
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
    ) -> Result<SearchResult> {
        let lexical = FakeLexical { store };
        let filename = FakeFilename { store };
        let vector = FakeVector { store };
        let allowed_files = if filter.is_some() {
            Some(FileSet::new(
                store
                    .chunks
                    .iter()
                    .filter(|chunk| filter.is_none_or(|filter| context_matches(filter, chunk)))
                    .map(|chunk| FileId(chunk.chunk_id))
                    .collect(),
            ))
        } else {
            None
        };
        let first_stage = FirstStage {
            lexical: Some(&lexical),
            filename: Some(&filename),
            vector: Some(&vector),
        };
        let allowed = allowed_files.as_ref();
        search_first_stage(&SearchParameters {
            query,
            query_vector,
            limit,
            candidate_depths: depths,
            filter,
            filter_support,
            allowed_files: allowed,
            first_stage,
            hydration: store,
            telemetry,
        })
    }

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
        let result = run(
            &store,
            "same",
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
        let order: Vec<(&str, i64)> = result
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
        assert_eq!(report.mode, FilterMode::Post);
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
        assert_eq!(report.mode, FilterMode::Post);
        assert_eq!(report.applications[0].mode, FilterMode::Post);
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
        assert_eq!(report.mode, FilterMode::Pushdown);
        assert_eq!(
            report.applications,
            vec![
                FilterApplication {
                    kind: FilterKind::Extension,
                    mode: FilterMode::Pushdown,
                },
                FilterApplication {
                    kind: FilterKind::Modified,
                    mode: FilterMode::Pushdown,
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
        let result = search_first_stage(&SearchParameters {
            query: "a",
            query_vector: None,
            limit: 10,
            candidate_depths: CandidateDepths {
                filename: 40,
                lexical: 80,
                dense: 0,
            },
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: None,
                filename: Some(&filename),
                vector: None,
            },
            hydration: &store,
            telemetry: false,
        })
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
        // The same ranks with wildly different scores fuse identically.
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
            fuse_tagged_rankings(std::slice::from_ref(&ranking_a), 60.0),
            fuse_tagged_rankings(&[ranking_b], 60.0)
        );

        // A variable-length list, including a visual unit, fuses by rank.
        let dense = TaggedRanking {
            tag: RankingTag {
                retriever: RetrieverKind::Dense,
                channel: ChannelId::visual(),
                modality: Modality::Image,
            },
            units: vec![
                UnitRef::Visual(VisualUnitId(9)),
                UnitRef::Passage(PassageId(2)),
            ],
        };
        let fused = fuse_tagged_rankings(&[ranking_a, dense], 60.0);
        let order: Vec<UnitRef> = fused.iter().map(|(unit, _)| *unit).collect();
        assert_eq!(
            order,
            vec![
                UnitRef::Passage(PassageId(2)),
                UnitRef::Passage(PassageId(1)),
                UnitRef::Visual(VisualUnitId(9)),
            ]
        );
        assert!((fused[0].1 - 2.0 / 62.0).abs() < 1e-12);
        assert!((fused[1].1 - 1.0 / 61.0).abs() < 1e-12);
        assert!((fused[2].1 - 1.0 / 61.0).abs() < 1e-12);
        assert!(fuse_tagged_rankings(&[], 60.0).is_empty());

        // Exactly the as-built text rankings keep the v1 RRF output.
        let filename = TaggedRanking {
            tag: tag(RetrieverKind::Filename),
            units: vec![UnitRef::Passage(PassageId(3))],
        };
        let lexical = TaggedRanking {
            tag: tag(RetrieverKind::Lexical),
            units: vec![
                UnitRef::Passage(PassageId(1)),
                UnitRef::Passage(PassageId(3)),
            ],
        };
        let semantic = TaggedRanking {
            tag: tag(RetrieverKind::Dense),
            units: vec![UnitRef::Passage(PassageId(2))],
        };
        let fused = fuse_tagged_rankings(&[lexical, semantic, filename], 60.0);
        assert_eq!(
            fused,
            vec![
                (UnitRef::Passage(PassageId(3)), 1.0 / 62.0 + 1.0 / 61.0),
                (UnitRef::Passage(PassageId(1)), 1.0 / 61.0),
                (UnitRef::Passage(PassageId(2)), 1.0 / 61.0),
            ]
        );
    }
}
