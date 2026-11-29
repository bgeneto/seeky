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
use crate::document::length as length_rule;
use crate::document::{
    AggregateInput, Candidate, DocumentLayerReport, PassageEvidence, RankingEvidence,
    ScoredDocument, aggregate, collapse_documents, dedupe_passages, down_weight_boilerplate, group,
    order_by_best_passage,
};
use crate::fuse;
use crate::outcome::{self, HitSources, RankingOutcome, SearchResult};
use crate::query;
use crate::rerank;
use crate::retrieve::{self, FirstStage, RetrievalRequest};
use crate::{Error, RankingError, Result};
use seeky_core::{
    BackendDescriptor, CancelToken, CandidateDepths, ChunkContext, DedupeHydration, DedupeReport,
    DepthReport, DocId, DocumentMetadata, Emission, FilterApplication, FilterMode, FilterReport,
    FilterSupport, Hydration, MaxStage, PassageId, QueryAnalysis, RankingCandidateDepths,
    RankingConfig, RankingEvent, RankingStage, ResolvedFilter, RetrieverKind, RetrieverRank,
    SearchHit, SearchStage, StageEvent, StageSwitch, StageTiming, UnitFilter, UnitRef,
    document_matches,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crate::query::QueryEnvironment;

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
    /// Near-duplicate seam of the same snapshot; `None` makes the dedupe rules
    /// a counted no-op (SPEC-0010 R30).
    pub dedupe_hydration: Option<&'a dyn DedupeHydration>,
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
        dedupe_hydration: None,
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
/// The analysis runs with the default [`QueryEnvironment`]: no supplied `now`,
/// no extension registry, and no registered roots, so relative dates and `in:`
/// stay literal text. [`search_with_ranking_in`] passes what the engine
/// resolved.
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
    search_with_ranking_reranked(
        params,
        ranking,
        cancel,
        &crate::rerank::RerankWiring::none(),
    )
}

/// Run one ranking pass with a provisioned cross-encoder (WP-4.8).
///
/// The Refined ordering is final when reranking starts; the reranked emission
/// replaces it only when the model returned finite scores within the S6 budget
/// (SPEC-0010 5.5, R48). `wiring` carries the model, the process-local score
/// cache, and the rolling per-pair cost estimate; [`crate::rerank::RerankWiring::none`]
/// is the no-model path.
///
/// # Errors
///
/// As [`search_with_ranking`].
pub fn search_with_ranking_reranked(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    wiring: &crate::rerank::RerankWiring<'_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    search_with_ranking_reranked_in(
        params,
        ranking,
        cancel,
        &QueryEnvironment::default(),
        wiring,
    )
}

/// Run one ranking pass with the analyzer's external inputs (WP-4.2).
///
/// `environment` supplies the UTC `now` for relative dates, the index's
/// extension registry, and the registered roots for `in:`. Every input is
/// caller-supplied: the pass never reads the wall clock (R18) or the
/// filesystem (R1).
///
/// The class budget of §5.2 shortens the pass: a budget below `Refined` stops
/// before diversity and snippets and reports both stages as
/// `SkippedByQueryClass`, and a budget that forbids reranking records
/// `RerankOutcome::Skipped { QueryClass }`. The blocking pass still fuses the
/// Instant retrievers into one list — the Instant-only delivery is SPEC-0002
/// v2's (WP-4.3) — but it never runs dense retrieval for an `Instant` budget.
///
/// # Errors
///
/// As [`search_with_ranking`].
pub fn search_with_ranking_in(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    environment: &QueryEnvironment<'_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    search_with_ranking_reranked_in(
        params,
        ranking,
        cancel,
        environment,
        &crate::rerank::RerankWiring::none(),
    )
}

/// The one ranking pass body: analyzer inputs plus the optional reranker wiring
/// (WP-4.8) and snippet scorer wiring (WP-4.10).
///
/// # Errors
///
/// As [`search_with_ranking`].
pub fn search_with_ranking_reranked_in(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    environment: &QueryEnvironment<'_>,
    wiring: &crate::rerank::RerankWiring<'_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    search_with_ranking_layered_in(
        params,
        ranking,
        cancel,
        environment,
        wiring,
        &crate::snippet::SnippetWiring::none(),
    )
}

/// Run one ranking pass with both optional model seams (SPEC-0011-R26, R30).
///
/// `wiring` is the WP-4.8 reranker wiring and `snippet_wiring` the WP-4.10
/// scorer wiring; both default to their no-model forms. Without a snippet
/// scorer the heuristic baseline still dresses every visible result (R23); a
/// configured model engine without one degrades with `SnippetScorerAbsent`
/// (R26).
///
/// # Errors
///
/// As [`search_with_ranking`].
pub fn search_with_ranking_layered_in(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    environment: &QueryEnvironment<'_>,
    wiring: &crate::rerank::RerankWiring<'_>,
    snippet_wiring: &crate::snippet::SnippetWiring<'_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    ranking.validate()?;
    let limit = params.limit.max(1);
    let pass_clock = crate::rerank::PassClock::default();
    let mut depths = ranking.candidate;
    if params.query_vector.is_none() {
        depths.dense = 0;
    }

    let mut stages: Vec<StageTiming> = Vec::with_capacity(5);
    let mut events: Vec<RankingEvent> = Vec::new();

    // Analyze (§5.1: Instant). The budget the class allows shortens the pass.
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let analysis = query::analyze(params.query, &ranking.query, environment);
    let budget = analysis.stage_budget;
    let refine_allowed = budget.max_stage >= MaxStage::Refined;
    if budget.max_stage < MaxStage::Hybrid {
        // The Instant emission has no dense retrieval (§5.1).
        depths.dense = 0;
    }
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
            length: &ranking.length,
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
    let dense_executed = params.query_vector.is_some() && depths.dense > 0;
    if dense_executed {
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
    if dense_executed {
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
    let inline_filter = inline_filter(&analysis, environment);
    let inline_active = inline_filter.is_some();
    let post_filtering = (params.filter.is_some() && pushdown.is_none()) || inline_active;
    let phrases = analysis.phrases.clone();

    let mut filter_report = None;
    let mut survivors: Vec<(ChunkContext, f64)> = Vec::new();
    let mut examined = pool_len;
    let mut matched = pool_len;
    if !fused_passages.is_empty() {
        // Post filtering must see the complete pool; the phrase survival rule
        // needs it too, because the requested depth must not drop a phrase
        // match the pool contains (R14). Every other path only needs the
        // response depth, so the interactive cost is unchanged.
        let fetch = if post_filtering || !phrases.is_empty() {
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
        survivors = candidates;
        if let Some(filter) = params.filter
            && post_filtering
        {
            survivors.retain(|(context, _)| context_matches(filter, context));
        }
        if let Some(filter) = &inline_filter {
            survivors.retain(|(context, _)| context_matches(filter, context));
        }
        if post_filtering {
            examined = pool_len;
            matched = survivors.len();
        }
    }
    if params.filter.is_some() || inline_active {
        let mode = if inline_active || pushdown.is_none() {
            FilterMode::Post
        } else {
            FilterMode::Pushdown
        };
        let mut applications = params
            .filter
            .map(ResolvedFilter::active_kinds)
            .unwrap_or_default();
        if let Some(filter) = &inline_filter {
            for kind in filter.active_kinds() {
                if !applications.contains(&kind) {
                    applications.push(kind);
                }
            }
        }
        let applications = applications
            .into_iter()
            .map(|kind| FilterApplication { kind, mode })
            .collect::<Vec<_>>();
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

    // Document layer: group with the passage cap (Document), passage dedupe and
    // boilerplate down-weighting over the capped set (Dedupe), then the
    // document ordering and the exact/near collapse (§5.4 order).
    let passage_digests = match params.dedupe_hydration {
        Some(hydration) if ranking.dedupe.enabled => {
            let ids: Vec<PassageId> = survivors
                .iter()
                .map(|(context, _)| PassageId(context.chunk_id))
                .collect();
            hydration
                .passage_digests(&ids)
                .map_err(RankingError::Store)?
                .into_iter()
                .map(|digest| (digest.passage, digest.text_hash))
                .collect()
        }
        _ => HashMap::new(),
    };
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
            content_hash: passage_digests
                .get(&PassageId(context.chunk_id))
                .copied()
                .flatten(),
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
    let vectors = hydrate_passage_vectors(params.dedupe_hydration, &grouped_candidates, ranking)?;
    let dedupe = dedupe_passages(&grouped_candidates, &ranking.dedupe, vectors.as_ref());
    let kept_passages: HashSet<i64> = dedupe
        .candidates
        .iter()
        .map(|candidate| candidate.passage.0)
        .collect();
    grouping.retain(&kept_passages);
    survivors.retain(|(context, _)| kept_passages.contains(&context.chunk_id));

    // R32: boilerplate runs after the collapse and before aggregation, so a
    // down-weighted passage cannot dominate `p_topk` and is never removed.
    let boilerplate_down_weighted = if ranking.dedupe.enabled {
        let hashes: Vec<[u8; 32]> = dedupe
            .candidates
            .iter()
            .filter_map(|candidate| candidate.content_hash)
            .collect();
        let frequencies = match params.dedupe_hydration {
            Some(hydration) if !hashes.is_empty() => hydration
                .passage_document_frequencies(&hashes)
                .map_err(RankingError::Store)?
                .into_iter()
                .collect(),
            _ => HashMap::new(),
        };
        let mut down_weighted = 0;
        for document in &mut grouping.documents {
            down_weighted +=
                down_weight_boilerplate(&mut document.candidates, &ranking.dedupe, &frequencies);
        }
        let scores: HashMap<i64, f64> = grouping
            .documents
            .iter()
            .flat_map(|document| document.candidates.iter())
            .map(|candidate| (candidate.passage.0, candidate.score))
            .collect();
        for (context, score) in &mut survivors {
            if let Some(updated) = scores.get(&context.chunk_id) {
                *score = *updated;
            }
        }
        down_weighted
    } else {
        0
    };
    let mut report = DedupeReport {
        passage_collapsed: dedupe.passage_collapsed,
        passage_vector_unavailable: dedupe.passage_vector_unavailable,
        boilerplate_down_weighted,
        ..DedupeReport::default()
    };
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Dedupe,
        switch_for(ranking.dedupe.enabled),
        Some(grouped_candidates.len()),
        Some(dedupe.candidates.len()),
        retrieve::elapsed_ns(started),
    );

    // Aggregation (§5.4): the signals read the capped, deduped candidates'
    // hydrated text and the rankings that surfaced them. It is the Document
    // stage's second half; the Length boundary below reports the corrections it
    // applies (R5, WP-4.6).
    let document = aggregate_documents(
        &mut grouping,
        &ranking.document,
        &ranking.length,
        &analysis,
        &retrieval.rankings,
        &survivors,
        &depths,
    );
    // Length (§5.1, WP-4.6): the dense bucket calibration ran inside the dense
    // retriever, the cross-encoder calibration runs in the reranked emission,
    // and the document prior is part of the aggregation above; this boundary
    // reports whether any correction was enabled for the pass and does no work
    // of its own (hence the zero duration).
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Length,
        switch_for(length_rule::corrections_enabled(
            &ranking.length,
            &ranking.document.weights,
        )),
        Some(grouping.documents.len()),
        Some(grouping.documents.len()),
        0,
    );

    // R14: a quoted-phrase match is a constraint the ranking keeps. The dedupe
    // collapse and the diversity stage both read these sets, so they are built
    // once from the post-filter survivors.
    let protected_passages: HashSet<i64> = if phrases.is_empty() {
        HashSet::new()
    } else {
        survivors
            .iter()
            .filter(|(context, _)| query::phrase_matches(&context.text, &phrases))
            .map(|(context, _)| context.chunk_id)
            .collect()
    };
    let protected_documents: HashSet<DocId> = survivors
        .iter()
        .filter(|(context, _)| protected_passages.contains(&context.chunk_id))
        .map(|(context, _)| context.doc_id.clone())
        .collect();

    // Exact then near collapse over the score-ordered documents (R28–R33). The
    // v1 path keeps `document.enabled = false`, so this never changes it.
    let duplicates = if ranking.document.enabled && ranking.dedupe.enabled {
        let ranked: Vec<ScoredDocument<'_>> = grouping
            .documents
            .iter()
            .map(|document| ScoredDocument {
                doc_id: document.doc_id.as_str(),
                score: document.score,
            })
            .collect();
        let doc_ids: Vec<DocId> = ranked
            .iter()
            .map(|document| document.doc_id.to_string())
            .collect();
        let identities = match params.dedupe_hydration {
            Some(hydration) => hydration
                .document_digests(&doc_ids)
                .map_err(RankingError::Store)?
                .into_iter()
                .map(|digest| (digest.doc_id.clone(), digest))
                .collect(),
            None => HashMap::new(),
        };
        let collapse =
            collapse_documents(&ranked, &identities, &ranking.dedupe, &protected_documents);
        report.exact_collapsed = collapse.report.exact_collapsed;
        report.near_collapsed = collapse.report.near_collapsed;
        report.missing_digest = collapse.report.missing_digest;
        let hidden = collapse.hidden(&ranked);
        if !hidden.is_empty() {
            grouping
                .documents
                .retain(|document| !hidden.contains(&document.doc_id));
            survivors.retain(|(context, _)| !hidden.contains(&context.doc_id));
        }
        collapse.clusters
    } else {
        Vec::new()
    };

    // Refined: diversity, then snippets over the returned candidates. The class
    // budget may stop the pass at Hybrid (R19); the stages still report why.
    let dropped_by_cap = grouping.dropped_by_cap;
    // The reranked emission needs the pre-diversity groups for its
    // re-aggregation (R49) and pair selection (R44); only clone when a model may
    // actually run.
    let rerank_possible = refine_allowed
        && budget.rerank_allowed
        && ranking.rerank.enabled
        && wiring.reranker.is_some();
    let pre_diversity = if rerank_possible {
        Some(grouping.documents.clone())
    } else {
        None
    };
    // MMR reads document vectors when the active generation hydrates them and
    // the configured fallback otherwise (R51); a snapshot without vectors is a
    // counted fallback, never a failure.
    let diversity_vectors = if refine_allowed && ranking.diversity.enabled {
        hydrate_diversity_vectors(params.dedupe_hydration, &grouping.candidates())?
    } else {
        None
    };
    let diversity_aspects: Vec<String> =
        query::content_terms(&analysis.lexical_keys, &analysis.identifiers)
            .into_iter()
            .map(str::to_string)
            .chain(analysis.phrases.iter().cloned())
            .collect();
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let diversity_in = grouping.documents.len();
    let mut diverse = if refine_allowed {
        let diversity_texts: BTreeMap<i64, &str> = survivors
            .iter()
            .map(|(context, _)| (context.chunk_id, context.text.as_str()))
            .collect();
        diversity::diversify(
            &diversity::DiversityInput {
                documents: grouping.documents,
                // R52: the requested result depth bounds the MMR prefix.
                depth: limit,
                vectors: diversity_vectors.as_ref(),
                texts: &diversity_texts,
                aspects: &diversity_aspects,
                protected_documents: &protected_documents,
                protected_passages: &protected_passages,
            },
            &ranking.diversity,
        )
        .documents
    } else {
        grouping.documents
    };
    record_event(
        &mut events,
        Emission::Refined,
        RankingStage::Diversify,
        if refine_allowed {
            switch_for(ranking.diversity.enabled)
        } else {
            StageSwitch::SkippedByQueryClass
        },
        Some(diversity_in),
        Some(diverse.len()),
        retrieve::elapsed_ns(started),
    );

    // Reranked emission (WP-4.8; R44-R50; ADR-0027). It starts from the final
    // Refined ordering, so a skip or a failure keeps it untouched (R48).
    let mut document = document;
    let mut rerank = seeky_core::RerankOutcome::Disabled;
    if !budget.rerank_allowed {
        // R19: the class forbids the reranked emission and says so.
        rerank = rerank::class_forbidden().0;
        record_event(
            &mut events,
            Emission::Reranked,
            RankingStage::Rerank,
            StageSwitch::SkippedByQueryClass,
            Some(survivors.len()),
            Some(survivors.len()),
            0,
        );
    } else if refine_allowed && ranking.rerank.enabled {
        let texts: BTreeMap<i64, &str> = survivors
            .iter()
            .map(|(context, _)| (context.chunk_id, context.text.as_str()))
            .collect();
        // A pass-local cache is the default; the engine shares one instance.
        let owned_cache = rerank::RerankCache::new(ranking.rerank.cache_capacity);
        let cache = wiring.cache.unwrap_or(&owned_cache);
        let clock: &dyn rerank::RerankTime = wiring.clock.unwrap_or(&pass_clock);
        retrieve::poll(cancel)?;
        let report = rerank::run(
            &rerank::RerankRequest {
                config: &ranking.rerank,
                // R13: the reranker sees the original NFC query, not the keys.
                query: &analysis.normalized,
                class: analysis.class,
                // R44/§5.5: pairs are selected from the Hybrid aggregation, not
                // from the MMR reordering.
                documents: pre_diversity.as_ref().unwrap_or(&diverse),
                texts: &texts,
                length: &ranking.length,
                per_pair_ms: wiring.per_pair_ms,
                skip: None,
            },
            wiring.reranker,
            cancel,
            cache,
            clock,
        )?;
        if let Some(event) = report.event {
            events.push(event);
        }
        rerank = report.outcome;
        if report.applied {
            let scored_pairs = match report.outcome {
                seeky_core::RerankOutcome::Applied { pairs, .. } => pairs,
                _ => 0,
            };
            // R5: the reranked emission reports Rerank, Reaggregate, Diversify
            // in canonical order and never a second Document stage.
            record_event(
                &mut events,
                Emission::Reranked,
                RankingStage::Rerank,
                StageSwitch::Enabled,
                Some(report.selected),
                Some(scored_pairs),
                report.duration_ns,
            );
            let scores = report.scores;
            for (context, score) in &mut survivors {
                if let Some(value) = scores.get(&context.chunk_id) {
                    *score = f64::from(*value);
                }
            }
            // Reaggregate: the same aggregation contract and the same disabled
            // signals, over the reranked passage evidence (R49). There is no
            // second Document stage.
            let mut reaggregation = crate::document::Grouping {
                documents: pre_diversity.unwrap_or_default(),
                dropped_by_cap,
            };
            for grouped in &mut reaggregation.documents {
                for candidate in &mut grouped.candidates {
                    if let Some(value) = scores.get(&candidate.passage.0) {
                        candidate.score = f64::from(*value);
                    }
                }
            }
            retrieve::poll(cancel)?;
            let started = Instant::now();
            let refreshed = aggregate_documents(
                &mut reaggregation,
                &ranking.document,
                &ranking.length,
                &analysis,
                &retrieval.rankings,
                &survivors,
                &depths,
            );
            record_event(
                &mut events,
                Emission::Reranked,
                RankingStage::Reaggregate,
                switch_for(ranking.document.enabled),
                Some(reaggregation.documents.len()),
                Some(reaggregation.documents.len()),
                retrieve::elapsed_ns(started),
            );
            // Diversify runs again for the reranked emission (§5.5).
            retrieve::poll(cancel)?;
            let started = Instant::now();
            let diversity_in = reaggregation.documents.len();
            let reranked_texts: BTreeMap<i64, &str> = survivors
                .iter()
                .map(|(context, _)| (context.chunk_id, context.text.as_str()))
                .collect();
            let reranked_documents = diversity::diversify(
                &diversity::DiversityInput {
                    documents: reaggregation.documents,
                    depth: limit,
                    vectors: diversity_vectors.as_ref(),
                    texts: &reranked_texts,
                    aspects: &diversity_aspects,
                    protected_documents: &protected_documents,
                    protected_passages: &protected_passages,
                },
                &ranking.diversity,
            )
            .documents;
            record_event(
                &mut events,
                Emission::Reranked,
                RankingStage::Diversify,
                switch_for(ranking.diversity.enabled),
                Some(diversity_in),
                Some(reranked_documents.len()),
                retrieve::elapsed_ns(started),
            );
            // The reranked ordering replaces the refined one: survivors follow
            // the document order and each document's passage order.
            let by_passage: HashMap<i64, (ChunkContext, f64)> = survivors
                .drain(..)
                .map(|(context, score)| (context.chunk_id, (context, score)))
                .collect();
            let mut ordered: Vec<(ChunkContext, f64)> = Vec::with_capacity(by_passage.len());
            let mut placed: HashSet<i64> = HashSet::with_capacity(by_passage.len());
            for grouped in &reranked_documents {
                for candidate in &grouped.candidates {
                    if placed.contains(&candidate.passage.0) {
                        continue;
                    }
                    if let Some((context, _)) = by_passage.get(&candidate.passage.0) {
                        placed.insert(candidate.passage.0);
                        ordered.push((context.clone(), candidate.score));
                    }
                }
            }
            let mut leftovers: Vec<(ChunkContext, f64)> = by_passage
                .into_values()
                .filter(|(context, _)| !placed.contains(&context.chunk_id))
                .collect();
            leftovers.sort_by(|left, right| {
                right
                    .1
                    .total_cmp(&left.1)
                    .then_with(|| left.0.chunk_id.cmp(&right.0.chunk_id))
            });
            ordered.extend(leftovers);
            survivors = ordered;
            diverse = reranked_documents;
            document = refreshed.or(document);
        }
    }

    // Refined/Reranked final selection (R52, R53): keep only the passages of the
    // documents MMR selected, in the stage's order and under the per-document
    // limit. A disabled diversity stage leaves the previous order untouched.
    if refine_allowed && ranking.diversity.enabled {
        survivors = apply_diversity_selection(survivors, &diverse);
    }

    let selected = survivors.len().min(limit);
    if !phrases.is_empty() {
        // R14: a quoted-phrase match inside the filtered candidate set is never
        // removed by the requested depth. Stable: non-matches keep fused order,
        // and the final hit order is still score-first inside `build_hits`.
        survivors.sort_by_key(|(context, _)| !query::phrase_matches(&context.text, &phrases));
    }
    // R38: the per-bucket length profile is computed by the aggregation over the
    // ordered document list (see `DocumentLayerReport::length`).
    survivors.truncate(selected);
    retrieve::poll(cancel)?;
    let started = Instant::now();
    // Snippets run last, in the Refined emission, over the results this
    // emission will show (SPEC-0011-R30). The class budget may stop the pass at
    // Hybrid; the stage still reports why.
    let owned_clock = crate::snippet::SnippetPassClock::default();
    let snippet_clock = snippet_wiring.clock.unwrap_or(&owned_clock);
    let built = outcome::build_hits(
        survivors,
        &analysis.normalized,
        &HitSources {
            lexical: &retrieval.lexical,
            dense: &retrieval.dense,
            filename: &retrieval.filename,
        },
        &outcome::SnippetPass {
            enabled: refine_allowed && ranking.snippets.enabled,
            config: &ranking.snippets,
            lexical_keys: &analysis.lexical_keys,
            scorer: snippet_wiring.scorer,
            clock: snippet_clock,
            cancel,
            headroom_ms: snippet_wiring.headroom_ms,
        },
    )?;
    let hits = built.hits;
    let snippet_report = built.report;
    for reason in built.degraded {
        // R26, §4.6: snippet degradation travels in SPEC-0010's event type.
        events.push(RankingEvent::Degraded {
            emission: Emission::Refined,
            stage: RankingStage::Snippets,
            reason,
        });
    }
    let snippets_ns = retrieve::elapsed_ns(started);
    if selected > 0 {
        let switch = if refine_allowed {
            switch_for(ranking.snippets.enabled)
        } else {
            StageSwitch::SkippedByQueryClass
        };
        record_event(
            &mut events,
            Emission::Refined,
            RankingStage::Snippets,
            switch,
            Some(selected),
            Some(hits.len()),
            snippets_ns,
        );
        if refine_allowed {
            record_stage(
                params.telemetry,
                &mut stages,
                SearchStage::Snippets,
                snippets_ns,
                Some(selected),
                hits.len(),
            );
        }
    }
    record_stage(
        params.telemetry,
        &mut stages,
        SearchStage::Fuse,
        fused_ns,
        Some(candidates_in),
        hits.len(),
    );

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
        // R27: a truncation by the per-document cap is reported through the
        // SPEC-0002 §9.4.1 flag, not a new one.
        candidate_cap_reached: retrieval.candidate_cap_reached
            || document
                .as_ref()
                .is_some_and(|report| report.dropped_by_cap > 0),
    };
    if params.telemetry {
        stages.sort_by_key(|timing| timing.stage as u8);
    }
    let shortfall = limit.saturating_sub(hits.len());
    let ranked_hits = outcome::ranked_hits(&hits, &ranks_by_passage);
    let length_report = document.as_ref().map(|report| report.length.clone());
    Ok(RankingOutcome {
        hits,
        ranked_hits,
        depth,
        filter: filter_report,
        stages,
        events,
        analysis,
        documents: diverse,
        document,
        dedupe: if ranking.dedupe.enabled {
            Some(report)
        } else {
            None
        },
        duplicates,
        length: length_report,
        rerank,
        snippets: snippet_report,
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

/// Hydrate the passage vectors the cosine rule needs (SPEC-0010 R31).
///
/// Returns `None` when the rule is off or the snapshot cannot hydrate vectors;
/// the stage then counts the skip instead of guessing. A store failure is
/// typed, never swallowed.
fn hydrate_passage_vectors(
    hydration: Option<&dyn DedupeHydration>,
    candidates: &[Candidate],
    ranking: &RankingConfig,
) -> std::result::Result<Option<HashMap<PassageId, Vec<f32>>>, RankingError> {
    if ranking.dedupe.passage_cosine_threshold.is_none() {
        return Ok(None);
    }
    let Some(hydration) = hydration else {
        return Ok(None);
    };
    let ids: Vec<PassageId> = candidates
        .iter()
        .map(|candidate| candidate.passage)
        .collect();
    let vectors: HashMap<PassageId, Vec<f32>> = hydration
        .passage_vectors(&ids)
        .map_err(RankingError::Store)?
        .into_iter()
        .collect();
    if vectors.is_empty() {
        Ok(None)
    } else {
        Ok(Some(vectors))
    }
}

/// Hydrate the passage vectors the diversity stage reads (SPEC-0010 R51).
///
/// A snapshot without vectors returns `None`, which makes the configured
/// fallback similarity authoritative; it is not a failure (R30/R31 spirit).
fn hydrate_diversity_vectors(
    hydration: Option<&dyn DedupeHydration>,
    candidates: &[Candidate],
) -> std::result::Result<Option<HashMap<PassageId, Vec<f32>>>, RankingError> {
    let Some(hydration) = hydration else {
        return Ok(None);
    };
    if candidates.is_empty() {
        return Ok(None);
    }
    let ids: Vec<PassageId> = candidates
        .iter()
        .map(|candidate| candidate.passage)
        .collect();
    let vectors: HashMap<PassageId, Vec<f32>> = hydration
        .passage_vectors(&ids)
        .map_err(RankingError::Store)?
        .into_iter()
        .collect();
    if vectors.is_empty() {
        Ok(None)
    } else {
        Ok(Some(vectors))
    }
}

/// Keep the passages of the MMR-selected documents, in the stage's order.
///
/// Diversity's document set is authoritative once the stage is enabled (R52,
/// R53): a passage of a document the stage did not select is not a result, and
/// a passage the per-document limit hid stays out. The hit list keeps the
/// frozen score-first order because [`crate::outcome::build_hits`] sorts it.
fn apply_diversity_selection(
    survivors: Vec<(ChunkContext, f64)>,
    documents: &[crate::document::DocumentGroup],
) -> Vec<(ChunkContext, f64)> {
    let by_passage: HashMap<i64, (ChunkContext, f64)> = survivors
        .into_iter()
        .map(|(context, score)| (context.chunk_id, (context, score)))
        .collect();
    let mut ordered = Vec::with_capacity(by_passage.len());
    for document in documents {
        for candidate in &document.candidates {
            if let Some(entry) = by_passage.get(&candidate.passage.0) {
                ordered.push(entry.clone());
            }
        }
    }
    ordered
}

/// Aggregate the document layer, or keep the as-built v1 document order.
///
/// The evidence of §5.4 lives in the pass's hydrated candidates and the tagged
/// rankings that produced them; this function builds those explicit inputs and
/// hands them to the pure stage. With the layer disabled it scores each document
/// by its best fused passage, which is exactly the order v1 had (R12).
fn aggregate_documents(
    grouping: &mut crate::document::Grouping,
    config: &seeky_core::DocumentConfig,
    length: &seeky_core::LengthConfig,
    analysis: &QueryAnalysis,
    rankings: &[retrieve::FusionRanking],
    survivors: &[(ChunkContext, f64)],
    depths: &RankingCandidateDepths,
) -> Option<DocumentLayerReport> {
    if !config.enabled {
        order_by_best_passage(&mut grouping.documents);
        return None;
    }
    let content_terms: Vec<String> =
        query::content_terms(&analysis.lexical_keys, &analysis.identifiers)
            .into_iter()
            .map(str::to_string)
            .collect();
    let mut evidence: BTreeMap<i64, PassageEvidence<'_>> = BTreeMap::new();
    for (context, _) in survivors {
        evidence.entry(context.chunk_id).or_insert(PassageEvidence {
            text: &context.text,
            filename_score: None,
        });
    }
    // `title` reads the raw filename score of the ordinal-0 passage the
    // retriever surfaced (§5.4); those are exactly the filename ranking's units.
    let filename_scores: BTreeMap<i64, f32> = rankings
        .iter()
        .find(|ranking| ranking.tag.retriever == RetrieverKind::Filename)
        .map(|ranking| {
            ranking
                .units
                .iter()
                .zip(ranking.scores.iter())
                .filter_map(|(unit, score)| match unit {
                    UnitRef::Passage(id) => Some((id.0, *score)),
                    UnitRef::Visual(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();
    for (passage, score) in &filename_scores {
        if let Some(evidence) = evidence.get_mut(passage) {
            evidence.filename_score = Some(*score);
        }
    }
    // `consensus` counts only the rankings the pass enabled (R25); the
    // denominator is the configured count, so an enabled but empty ranking still
    // lowers consensus rather than disappearing from it.
    let enabled_rankings: Vec<RankingEvidence> = rankings
        .iter()
        .filter(|ranking| ranking_enabled(ranking.tag.retriever, depths))
        .map(|ranking| RankingEvidence {
            tag: ranking.tag.clone(),
            passages: ranking
                .units
                .iter()
                .filter_map(|unit| match unit {
                    UnitRef::Passage(id) => Some(*id),
                    UnitRef::Visual(_) => None,
                })
                .collect(),
        })
        .collect();
    Some(aggregate(
        &mut grouping.documents,
        &AggregateInput {
            config,
            length,
            content_terms: &content_terms,
            rankings: &enabled_rankings,
            evidence: &evidence,
        },
    ))
}

/// Whether a first-stage ranking was enabled in this pass (R3, R25).
fn ranking_enabled(kind: RetrieverKind, depths: &RankingCandidateDepths) -> bool {
    match kind {
        RetrieverKind::Filename => depths.filename > 0,
        RetrieverKind::Lexical => depths.lexical > 0,
        RetrieverKind::Dense => depths.dense > 0,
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

/// The inline filter of the query in the pipeline's resolved shape (R17).
///
/// `ext:` and date predicates need no store lookup; `in:` uses the root the
/// analyzer resolved against the caller's registry. A folder whose root is
/// absent fails closed with a prefix no path can carry, so a filtered-out
/// document is never resurrected (R20).
fn inline_filter(
    analysis: &seeky_core::QueryAnalysis,
    environment: &QueryEnvironment<'_>,
) -> Option<ResolvedFilter> {
    let filter = analysis.filters.as_ref()?;
    let folder_absolute_prefix = filter.folder.as_ref().map(|folder| {
        environment
            .roots
            .iter()
            .find(|root| root.id == folder.root_id)
            .map_or_else(
                || format!("\u{0}/{}", folder.relative_prefix),
                |root| {
                    format!(
                        "{}/{}",
                        root.absolute_prefix.trim_end_matches('/'),
                        folder.relative_prefix
                    )
                },
            )
    });
    let resolved = ResolvedFilter {
        extensions: filter.extensions.clone(),
        modified_after_ns: filter.modified_after_ns,
        modified_before_ns: filter.modified_before_ns,
        folder_absolute_prefix,
        min_bytes: filter.min_bytes,
        max_bytes: filter.max_bytes,
    };
    if resolved.is_empty() {
        None
    } else {
        Some(resolved)
    }
}
