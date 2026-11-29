//! The ranking pipeline (SPEC-0010 §5.1).
//!
//! This is the only module that knows the stage order. Each stage is a pure
//! function of an explicit input; the pipeline owns telemetry, typed stage
//! events, cancellation polling, filtering, and the assembly of the result and
//! the diagnostics.
//!
//! One pass executes the stages the as-built behavior needs and labels each with
//! the first emission that requires it (§5.1). Progressive per-emission delivery
//! is SPEC-0002 v2's (WP-4.3); the stages it will emit are already the §4.3 ones.

use crate::config;
use crate::diversity;
use crate::document::{Candidate, dedupe_passages, group};
use crate::fuse;
use crate::outcome::{self, HitSources, RankingOutcome, SearchResult};
use crate::query;
use crate::rerank;
use crate::retrieve::{self, FirstStage, RetrievalRequest};
use crate::{Error, RankingError, Result};
use seeky_core::{
    BackendDescriptor, CancelToken, CandidateDepths, ChunkContext, DepthReport, DocumentMetadata,
    Emission, FilterApplication, FilterMode, FilterReport, FilterSupport, Hydration, PassageId,
    RankingCandidateDepths, RankingConfig, RankingEvent, RankingStage, ResolvedFilter,
    RetrieverRank, SearchHit, SearchStage, StageEvent, StageSwitch, StageTiming, UnitFilter,
    UnitRef, document_matches,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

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
    /// Candidate depth the caller resolved from its configuration. Used by
    /// [`search_first_stage`] to derive the ranking config; a caller of
    /// [`search_with_ranking`] passes the depths in that config instead.
    pub candidate_depths: CandidateDepths,
    /// Validated metadata filter.
    pub filter: Option<&'a ResolvedFilter>,
    /// Which predicate kinds the caller's configuration can push down.
    pub filter_support: FilterSupport,
    /// Allowed files of `filter`, built by the store (SPEC-0006 section 4.4).
    pub allowed_files: Option<&'a seeky_core::FileSet>,
    /// First-stage backends of the snapshot.
    pub first_stage: FirstStage<'a>,
    /// Hydration seam of the same snapshot.
    pub hydration: &'a dyn Hydration,
    /// Opt-in stage timings.
    pub telemetry: bool,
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

/// Evaluation pipeline with optional filters and telemetry.
///
/// Runs the as-built ranking config: the caller's [`CandidateDepths`] with the
/// optional stages of SPEC-0010 §4.2 disabled, so v1 hits, scores, and order are
/// unchanged (SPEC-0010-R1).
pub fn search_first_stage(params: &SearchParameters<'_>) -> Result<SearchResult> {
    let ranking = config::baseline_config(params.candidate_depths);
    search_with_ranking(params, &ranking, None)
        .map(RankingOutcome::into_result)
        .map_err(Error::from)
}

/// Run one ranking pass with an explicit configuration (SPEC-0010 §4.2).
///
/// The config is authoritative for every knob, including the candidate depths;
/// `params.candidate_depths` is only the bridge input of [`search_first_stage`].
///
/// # Errors
///
/// [`RankingError::InvalidConfig`] before any retrieval, a typed index or store
/// failure, [`RankingError::NonFiniteScore`] on a backend contract violation, or
/// [`RankingError::Cancelled`] when `cancel` is set.
pub fn search_with_ranking(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
) -> std::result::Result<RankingOutcome, RankingError> {
    ranking.validate()?;
    let limit = params.limit.max(1);
    let mut depths = ranking.candidate;
    if params.query_vector.is_none() {
        depths.dense = 0;
    }

    let mut stages: Vec<StageTiming> = Vec::with_capacity(5);
    let mut events: Vec<RankingEvent> = Vec::new();

    // Analyze (§5.1: Instant).
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let analysis = query::analyze(params.query, &ranking.query);
    record_event(
        &mut events,
        Emission::Instant,
        RankingStage::Analyze,
        StageSwitch::Enabled,
        None,
        None,
        retrieve::elapsed_ns(started),
    );

    // Retrieve (§5.1: filename ∥ lexical in Instant, dense in Hybrid).
    let pushdown = pushdown_filter(params, &depths);
    let unit_filter = match (pushdown, params.allowed_files) {
        (Some(_), Some(files)) => UnitFilter::Files(files),
        _ => UnitFilter::All,
    };
    let retrieval = retrieve::retrieve(
        &RetrievalRequest {
            analysis: &analysis,
            query_vector: params.query_vector,
            depths,
            first_stage: params.first_stage,
            hydration: params.hydration,
            unit_filter,
        },
        cancel,
    )?;
    let instant_units = retrieval.filename.len() + retrieval.lexical.len();
    record_event(
        &mut events,
        Emission::Instant,
        RankingStage::Retrieve,
        StageSwitch::Enabled,
        None,
        Some(instant_units),
        retrieval.timings.lexical_ns + retrieval.timings.filename_ns,
    );
    if retrieval.timings.dense_ns.is_some() {
        record_event(
            &mut events,
            Emission::Hybrid,
            RankingStage::Retrieve,
            StageSwitch::Enabled,
            None,
            Some(retrieval.dense.len()),
            retrieval.timings.dense_ns.unwrap_or(0),
        );
    }
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Lexical,
        retrieval.timings.lexical_ns,
        None,
        retrieval.lexical.len(),
    );
    if params.query_vector.is_some() {
        record_stage(
            params.telemetry,
            &mut stages,
            SearchStage::Dense,
            retrieval.timings.dense_ns.unwrap_or(0),
            None,
            retrieval.dense.len(),
        );
    }
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Filename,
        retrieval.timings.filename_ns,
        None,
        retrieval.filename.len(),
    );

    // Fuse, then hydrate and post-filter the fused pool (§5.1: Hybrid).
    let started = Instant::now();
    let fused = {
        let _span = tracing::info_span!("search.fuse").entered();
        fuse::fuse(&retrieval.rankings, &ranking.fusion, analysis.class)
    };
    let fused_ns = retrieve::elapsed_ns(started);
    let mut ranks_by_passage: HashMap<i64, Vec<RetrieverRank>> = HashMap::new();
    for unit in &fused {
        if let UnitRef::Passage(id) = unit.unit {
            ranks_by_passage.insert(id.0, unit.ranks.clone());
        }
    }
    let fused_passages: Vec<(PassageId, f64)> = fused
        .iter()
        .filter_map(|unit| match unit.unit {
            UnitRef::Passage(id) => Some((id, unit.score)),
            UnitRef::Visual(_) => None,
        })
        .collect();
    let candidates_in = retrieval.lexical.len() + retrieval.dense.len() + retrieval.filename.len();
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Fuse,
        StageSwitch::Enabled,
        Some(candidates_in),
        Some(fused.len()),
        fused_ns,
    );
    let pool_len = fused_passages.len();
    let post_filtering = params.filter.is_some() && pushdown.is_none();

    let mut filter_report = None;
    let mut survivors: Vec<(ChunkContext, f64)> = Vec::new();
    let mut examined = pool_len;
    let mut matched = pool_len;
    if !fused_passages.is_empty() {
        // Post filtering must see the complete pool; every other path only
        // needs the response depth, so the interactive cost is unchanged.
        let fetch = if post_filtering {
            pool_len
        } else {
            pool_len.min(limit)
        };
        let ids: Vec<PassageId> = fused_passages[..fetch].iter().map(|(id, _)| *id).collect();
        let contexts = params
            .hydration
            .hydrate(&ids)
            .map_err(RankingError::Store)?;
        let by_id: HashMap<i64, ChunkContext> = contexts
            .into_iter()
            .map(|context| (context.chunk_id, context))
            .collect();
        let mut candidates: Vec<(ChunkContext, f64)> = Vec::new();
        for (id, score) in &fused_passages[..fetch] {
            if let Some(context) = by_id.get(&id.0) {
                candidates.push((context.clone(), *score));
            }
        }
        survivors = match params.filter {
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
    }
    if params.filter.is_some() {
        let mode = if pushdown.is_some() {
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
            possibly_incomplete: retrieval.candidate_cap_reached && matched < limit,
        });
    }

    // Document layer: group with the passage cap (Document), passage dedupe over
    // the capped set (Dedupe), then the document ordering (§5.4 order).
    let candidates: Vec<Candidate> = survivors
        .iter()
        .map(|(context, score)| Candidate {
            passage: PassageId(context.chunk_id),
            doc_id: context.doc_id.clone(),
            score: *score,
            ranks: ranks_by_passage
                .get(&context.chunk_id)
                .cloned()
                .unwrap_or_default(),
            content_hash: None,
        })
        .collect();
    let candidates_in_group = candidates.len();
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let mut grouping = group(candidates, &ranking.document);
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Document,
        switch_for(ranking.document.enabled),
        Some(candidates_in_group),
        Some(grouping.documents.len()),
        retrieve::elapsed_ns(started),
    );

    retrieve::poll(cancel)?;
    let started = Instant::now();
    let grouped_candidates = grouping.candidates();
    let dedupe = dedupe_passages(&grouped_candidates, &ranking.dedupe);
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Dedupe,
        switch_for(ranking.dedupe.enabled),
        Some(grouped_candidates.len()),
        Some(dedupe.candidates.len()),
        retrieve::elapsed_ns(started),
    );
    let kept_passages: HashSet<i64> = dedupe
        .candidates
        .iter()
        .map(|candidate| candidate.passage.0)
        .collect();
    grouping.retain(&kept_passages);
    crate::document::order_documents(&mut grouping.documents);
    survivors.retain(|(context, _)| kept_passages.contains(&context.chunk_id));

    // Refined: diversity, then snippets over the returned candidates.
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let diverse = diversity::diversify(grouping.documents, &ranking.diversity);
    record_event(
        &mut events,
        Emission::Refined,
        RankingStage::Diversify,
        switch_for(ranking.diversity.enabled),
        Some(diverse.len()),
        Some(diverse.len()),
        retrieve::elapsed_ns(started),
    );

    let selected = survivors.len().min(limit);
    survivors.truncate(selected);
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let hits = outcome::build_hits(
        survivors,
        params.query,
        &HitSources {
            lexical: &retrieval.lexical,
            dense: &retrieval.dense,
            filename: &retrieval.filename,
        },
        ranking.snippets.enabled,
    )?;
    let snippets_ns = retrieve::elapsed_ns(started);
    if selected > 0 {
        record_event(
            &mut events,
            Emission::Refined,
            RankingStage::Snippets,
            switch_for(ranking.snippets.enabled),
            Some(selected),
            Some(hits.len()),
            snippets_ns,
        );
        record_stage(
            params.telemetry,
            &mut stages,
            SearchStage::Snippets,
            snippets_ns,
            Some(selected),
            hits.len(),
        );
    }
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Fuse,
        fused_ns,
        Some(candidates_in),
        hits.len(),
    );

    // The reranked emission is WP-4.8's; record why it did not replace the
    // ordering instead of inventing one (R48).
    let (rerank, rerank_event) = rerank::outcome(&ranking.rerank, &analysis.stage_budget);
    if let Some(event) = rerank_event {
        events.push(event);
    }

    let mut distinct_documents = HashSet::with_capacity(hits.len());
    for hit in &hits {
        distinct_documents.insert(hit.doc_id.as_str());
    }
    let depth = DepthReport {
        requested_hits: limit,
        returned_hits: hits.len(),
        distinct_documents: distinct_documents.len(),
        candidate_depths: CandidateDepths {
            filename: depths.filename,
            lexical: depths.lexical,
            dense: depths.dense,
        },
        candidate_cap_reached: retrieval.candidate_cap_reached,
    };
    if params.telemetry {
        stages.sort_by_key(|timing| timing.stage as u8);
    }
    let shortfall = limit.saturating_sub(hits.len());
    let ranked_hits = outcome::ranked_hits(&hits, &ranks_by_passage);
    Ok(RankingOutcome {
        hits,
        ranked_hits,
        depth,
        filter: filter_report,
        stages,
        events,
        analysis,
        documents: diverse,
        dedupe: if ranking.dedupe.enabled {
            Some(dedupe.report)
        } else {
            None
        },
        rerank,
        shortfall: (shortfall > 0).then_some(shortfall),
        candidate_depths: depths,
        config_version: ranking.version,
        config_hash: ranking.config_hash(),
    })
}

fn switch_for(enabled: bool) -> StageSwitch {
    if enabled {
        StageSwitch::Enabled
    } else {
        StageSwitch::DisabledByConfig
    }
}

fn record_event(
    events: &mut Vec<RankingEvent>,
    emission: Emission,
    stage: RankingStage,
    switch: StageSwitch,
    items_in: Option<usize>,
    items_out: Option<usize>,
    duration_ns: u64,
) {
    events.push(RankingEvent::Stage(StageEvent {
        emission,
        stage,
        switch,
        items_in: items_in.map(|value| value as u64),
        items_out: items_out.map(|value| value as u64),
        duration_ns,
    }));
}

fn record_stage(
    telemetry: bool,
    stages: &mut Vec<StageTiming>,
    stage: SearchStage,
    duration_ns: u64,
    items_in: Option<usize>,
    items_out: usize,
) {
    if !telemetry {
        return;
    }
    stages.push(StageTiming {
        stage,
        duration_ns,
        items_in: items_in.map(|value| value as u64),
        items_out: Some(items_out as u64),
    });
}

/// The filter to push down, if every enabled backend applies it itself.
///
/// SPEC-0002-R22: a backend that does not declare `supports_pushdown` makes the
/// caller post-filter and report `Post`, never `Pushdown`.
fn pushdown_filter<'a>(
    params: &SearchParameters<'a>,
    depths: &RankingCandidateDepths,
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
