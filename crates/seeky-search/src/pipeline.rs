//! The ranking pipeline (SPEC-0010 §5.1).
//!
//! This is the only module that knows the stage order. Each stage is a pure
//! function of an explicit input; the pipeline owns telemetry, typed stage
//! events, cancellation polling, filtering, and the assembly of the result and
//! the diagnostics.
//!
//! One pass executes the stages that its [`RankingConfig`] asks for and labels
//! each with the first emission that requires it (§5.1). A blocking call and a
//! progressive session run this same body; no function here ranks without a
//! configuration (R1, ADR-0105).

use crate::RankingError;
use crate::diversity;
use crate::document::length as length_rule;
use crate::document::{
    AggregateInput, Candidate, DocumentLayerReport, PassageEvidence, RankingEvidence,
    ScoredDocument, aggregate, collapse_documents, collapse_documents_in_order, dedupe_passages,
    dedupe_passages_in_order, down_weight_boilerplate, group, group_in_order,
    order_by_best_passage_scoped, report_without_signals,
};
use crate::fuse;
use crate::outcome::{self, HitSources, RankingOutcome};
use crate::progressive::{EmissionPayload, StageLog};
use crate::query;
use crate::rerank;
use crate::retrieve::{self, FirstStage, IndexState, RetrievalRequest};
use crate::score;
use crate::score::evidence::Evidence;
use crate::score::measure::ScoreMeasurement;
use crate::score::order;
use crate::score::pool::{self, PoolRequest, ScoreLog};
use seeky_core::{
    BackendDescriptor, CancelToken, CandidateDepths, ChunkContext, DedupeHydration, DedupeReport,
    DepthReport, DocId, DocumentMetadata, Emission, FileSet, FilterApplication, FilterKind,
    FilterMode, FilterReport, FilterSupport, Hydration, MaxStage, Modality, PassageId,
    QueryAnalysis, QueryEmbeddingTiming, QueryWords, RankingCandidateDepths, RankingConfig,
    RankingEvent, RankingStage, ResolvedFilter, RetrieverKind, RetrieverRank, SearchHit,
    SearchStage, SnippetConfig, SnippetEngineKind, StageEvent, StageSwitch, StoreError, UnitFilter,
    UnitRef, WordStart, document_matches,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crate::document::copies::{CopySets, by_place};
use crate::query::QueryEnvironment;

/// One search pipeline invocation.
#[derive(Clone, Copy)]
pub struct SearchParameters<'a> {
    /// Query text.
    pub query: &'a str,
    /// The person may still be typing the last word (SPEC-0002-R75).
    pub typing: bool,
    /// Query embedding when the semantic channel runs.
    pub query_vector: Option<&'a [f32]>,
    /// The usual difference of the cosines of the model that made
    /// `query_vector` (SPEC-0010-R86).
    pub usual_difference: Option<f64>,
    /// Effective result depth; the caller has already applied the mode clamp
    /// or the evaluation bound.
    pub limit: usize,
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
    /// Near-duplicate seam of the same snapshot; `None` makes the dedupe rules
    /// a counted no-op (SPEC-0010 R30).
    pub dedupe_hydration: Option<&'a dyn DedupeHydration>,
    /// Opt-in stage timings.
    pub telemetry: bool,
}

/// Run one ranking pass with an explicit configuration (SPEC-0010 §4.2).
///
/// The config is authoritative for every knob, including the candidate depths.
///
/// The analysis runs with the default [`QueryEnvironment`]: no supplied `now`,
/// no extension registry, and no folders, so relative dates and `in:`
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
/// extension registry, and the folders for `in:`. Every input is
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
    run_layered(
        params,
        ranking,
        cancel,
        environment,
        wiring,
        snippet_wiring,
        (None, None),
    )
}

/// The blocking pass of [`search_with_ranking_reranked_in`] that also keeps what
/// the score of its list is made of (SPEC-0003). The result is the same.
///
/// The order that `measure` keeps is the one of the score, also when a reranker
/// changes the list after it.
///
/// # Errors
///
/// As [`search_with_ranking`].
pub fn search_with_ranking_measured_in(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    environment: &QueryEnvironment<'_>,
    wiring: &crate::rerank::RerankWiring<'_>,
    measure: &mut ScoreMeasurement,
) -> std::result::Result<RankingOutcome, RankingError> {
    let outcome = run_layered(
        params,
        ranking,
        None,
        environment,
        wiring,
        &crate::snippet::SnippetWiring::none(),
        (None, Some(measure)),
    )?;
    measure.shown(outcome.hits.iter().map(|hit| &hit.doc_id));
    Ok(outcome)
}

/// Run one pass and hand each emission to a progressive observer
/// (SPEC-0002 §10.2; the seam is crate-internal and its signature is not
/// normative).
///
/// The pass is the same body as the blocking one, so the final emission equals
/// the blocking result (SPEC-0002-R37). Emissions are delivered in the order of
/// SPEC-0010 §5.1, each stage is executed at most once per emission, and only
/// `Retrieve`, `Document`, and `Diversify` may repeat across emissions
/// (SPEC-0002-R30).
///
/// # Errors
///
/// As [`search_with_ranking`], plus [`RankingError::Cancelled`] when the
/// observer asked to stop.
pub fn search_with_ranking_progressive_in(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    environment: &QueryEnvironment<'_>,
    wiring: &crate::rerank::RerankWiring<'_>,
    snippet_wiring: &crate::snippet::SnippetWiring<'_>,
    options: &mut crate::progressive::ProgressiveOptions<'_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    run_layered(
        params,
        ranking,
        cancel,
        environment,
        wiring,
        snippet_wiring,
        (Some(options), None),
    )
}

/// The candidates of the `Hybrid` pool, best first, with the places of each in
/// the lists of the retrievers.
type Pooled = (Vec<(UnitRef, f64)>, HashMap<UnitRef, Vec<RetrieverRank>>);

/// Who follows a pass besides the reader of its outcome: the emissions of the
/// progressive path, or the measurement of the score.
type Followers<'a, 'p> = (
    Option<&'a mut crate::progressive::ProgressiveOptions<'p>>,
    Option<&'a mut ScoreMeasurement>,
);

#[allow(clippy::too_many_lines)]
fn run_layered(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    environment: &QueryEnvironment<'_>,
    wiring: &crate::rerank::RerankWiring<'_>,
    snippet_wiring: &crate::snippet::SnippetWiring<'_>,
    (mut progress, mut measure): Followers<'_, '_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    ranking.validate()?;
    let progressive = progress.is_some();
    let limit = params.limit.max(1);
    let mut depths = ranking.candidate;
    // Without a query vector no dense retrieval runs. An index that cannot
    // serve keeps its depth, so that it is said (R77).
    if params.query_vector.is_none()
        && !progressive
        && !matches!(params.first_stage.vector, IndexState::Unavailable(_))
    {
        depths.dense = 0;
    }

    let mut stage_log = StageLog::new(params.telemetry, progressive);
    let mut events: Vec<RankingEvent> = Vec::new();

    // Analyze (§5.1: Instant). The budget the class allows shortens the pass.
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let analysis = query::analyze_typing(params.query, &ranking.query, environment, params.typing);
    let mut budget = analysis.stage_budget;
    if let Some(options) = progress.as_ref() {
        budget = crate::progressive::effective_budget(budget, options.stop_after);
    }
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
    let mut query_vector: Option<Vec<f32>> = params.query_vector.map(<[f32]>::to_vec);
    let mut usual_difference = params.usual_difference;
    let filters = SearchFilters::of(params, &depths, &analysis).map_err(RankingError::Store)?;
    // The one set of files of this search, made before the first list: that of
    // the request, cut with that of the typed filter (SPEC-0010-R17).
    let filter_files = filters.files(params).map_err(RankingError::Store)?;
    let base_unit_filter = filter_files
        .as_deref()
        .map_or(UnitFilter::All, UnitFilter::Files);
    // ADR-0055 / SPEC-0010-R61: when a strict Boolean or quoted-phrase
    // constraint is present, resolve the exact matching document set once and
    // push it down to every retriever (lexical, filename, dense).
    // Without the full text nothing can be checked, so the exact set is empty:
    // no list holds a document that was not checked (R77).
    let unreadable: StoreError;
    let mut first_stage = params.first_stage;
    let strict_files: Option<FileSet> = match (&analysis.boolean, first_stage.lexical) {
        (Some(expr), IndexState::Ready(lexical)) => {
            match lexical.matching_files(expr, base_unit_filter) {
                Ok(files) => files,
                Err(error) => {
                    unreadable = StoreError::from(error);
                    first_stage.lexical = IndexState::Unavailable(&unreadable);
                    Some(FileSet::default())
                }
            }
        }
        (Some(_), IndexState::Unavailable(_)) => Some(FileSet::default()),
        _ => None,
    };
    let unit_filter = match &strict_files {
        Some(files) => UnitFilter::Files(files),
        None => base_unit_filter,
    };
    // Instant runs filename and lexical retrieval only: the dense channel is
    // the Hybrid emission's own Retrieve stage (§5.1).
    let mut instant_depths = if progressive {
        RankingCandidateDepths { dense: 0, ..depths }
    } else {
        depths
    };
    // An empty set has no answer, so no index and no model is asked.
    let no_file_passes = matches!(unit_filter, UnitFilter::Files(files) if files.is_empty());
    if no_file_passes {
        instant_depths = RankingCandidateDepths {
            filename: 0,
            lexical: 0,
            dense: 0,
            ..instant_depths
        };
    }
    let mut retrieval = retrieve::retrieve(
        &RetrievalRequest {
            analysis: &analysis,
            query_vector: query_vector.as_deref(),
            depths: instant_depths,
            first_stage,
            hydration: params.hydration,
            length: &ranking.length,
            filename_scoring: ranking.filename_scoring,
            identifier_context: ranking.query.identifier_context,
            codes_first: ranking.score.enabled,
            every_word: measure.as_ref().is_some_and(|measure| !measure.limits),
            unit_filter,
        },
        cancel,
    )?;
    // The counts of the words, for the score (R84). Without the switch they are
    // dropped here, with the read transaction that they hold.
    let sources = std::mem::take(&mut retrieval.evidence);
    let mut evidence = ranking.score.enabled.then(|| Evidence::new(sources));
    let mut score_log = ScoreLog::default();
    // One list of words for the whole pass, as the full text searched them.
    let words = words_for(&analysis, &retrieval.by_start);
    // An index that can serve has answered when no file is left to rank.
    retrieval.answered |= no_file_passes
        && ((depths.lexical > 0 && first_stage.lexical.ready().is_some())
            || (depths.filename > 0 && first_stage.filename.ready().is_some())
            || (depths.dense > 0 && first_stage.vector.ready().is_some()));
    // The exact set needs the full text also when its depth is zero.
    if analysis.boolean.is_some()
        && let IndexState::Unavailable(cause) = first_stage.lexical
    {
        retrieval.unanswered.record(RetrieverKind::Lexical, cause);
    }
    // When no index can answer any more, fail before the first list.
    if !(progressive && depths.dense > 0 && first_stage.vector.ready().is_some()) {
        retrieval.unanswered.require_an_answer(retrieval.answered)?;
    }
    retrieval.unanswered.report(Emission::Instant, &mut events);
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
    stage_log.record(
        Emission::Instant,
        SearchStage::Lexical,
        retrieval.timings.lexical_ns,
        None,
        retrieval.lexical.len(),
    );
    stage_log.record(
        Emission::Instant,
        SearchStage::Filename,
        retrieval.timings.filename_ns,
        None,
        retrieval.filename.len(),
    );

    // The Instant emission: analysis, the two Instant retrievers, and grouping.
    // It never waits for the model, so S1 measures lexical work only.
    //
    // The contexts it hydrates and decompresses are carried into the Hybrid
    // stage, which then hydrates only the passage ids this map does not hold —
    // the dense candidates — instead of the whole fused pool again (S3.2).
    let mut hydrated: HashMap<UnitRef, ChunkContext> = HashMap::new();
    let mut semantic_used = false;
    let mut query_embedding: Option<QueryEmbeddingTiming> = None;
    // The snippets of the last list, for the one that follows it (S3.4).
    let mut snippet_reuse: Option<HashMap<UnitRef, outcome::ReusedSnippet>> = None;
    if let Some(options) = progress.as_mut() {
        let options = &mut **options;
        let started = Instant::now();
        let instant = match evidence.as_mut() {
            Some(evidence) => {
                let before = retrieval.unanswered.clone();
                let instant = scored_instant_emission(
                    params,
                    &analysis,
                    &words,
                    &mut retrieval,
                    &depths,
                    &filters,
                    filter_files.as_deref(),
                    &strict_files,
                    limit,
                    cancel,
                    ranking,
                    &mut hydrated,
                    evidence,
                    &mut score_log,
                    &mut events,
                )?;
                retrieval
                    .unanswered
                    .report_since(&before, Emission::Instant, &mut events);
                instant
            }
            None => instant_emission(
                params,
                &analysis,
                &words,
                &retrieval,
                &depths,
                &filters,
                strict_files.is_none(),
                limit,
                cancel,
                &ranking.document,
                ranking,
                &mut hydrated,
            )?,
        };
        if instant.hydration.requested > 0 {
            stage_log.record(
                Emission::Instant,
                SearchStage::Hydrate,
                instant.hydration.duration_ns,
                Some(instant.hydration.requested),
                instant.hydration.returned,
            );
        }
        let document_ns = retrieve::elapsed_ns(started).saturating_sub(instant.snippets_ns);
        let built = instant.built;
        stage_log.record(
            Emission::Instant,
            SearchStage::Document,
            document_ns,
            Some(instant_units),
            built.hits.len(),
        );
        record_event(
            &mut events,
            Emission::Instant,
            RankingStage::Document,
            switch_for(ranking.document.enabled),
            Some(instant_units),
            Some(built.hits.len()),
            document_ns,
        );
        record_first_list_snippets(
            &mut events,
            &mut stage_log,
            Emission::Instant,
            ranking.snippets.enabled,
            built.hits.len(),
            instant.snippets_ns,
        );
        snippet_reuse = reusable_snippets(&built, &hydrated, score_log.shown());
        let is_final = budget.max_stage < MaxStage::Hybrid;
        emit_payload(
            options,
            &events,
            &mut stage_log,
            EmissionPayload {
                emission: Emission::Instant,
                is_final,
                hits: built.hits.clone(),
                snippets: built.snippets,
                marks: words.marks().to_vec(),
                reasons: score_log.reasons(&analysis, instant.filter.as_ref(), &built.units),
                depth: instant.depth,
                filter: instant.filter.clone(),
                events: Vec::new(),
                stages: Vec::new(),
                semantic_used: false,
                query_embedding: None,
            },
        )?;
        if is_final {
            return Ok(partial_outcome(
                built.hits,
                built.report,
                instant.depth,
                instant.filter,
                events,
                stage_log,
                analysis,
                depths,
                ranking,
                limit,
                score_log.lists,
            ));
        }
    }

    // Hybrid's own Retrieve stage: the dense channel, embedded lazily so the
    // Instant emission is never delayed by the model (SPEC-0002-R28).
    retrieve::poll(cancel)?;
    if depths.dense > 0
        && !no_file_passes
        && let IndexState::Unavailable(cause) = first_stage.vector
    {
        retrieval.unanswered.record(RetrieverKind::Dense, cause);
    }
    if let Some(options) = progress.as_mut()
        && depths.dense > 0
        && !no_file_passes
        && !retrieval.unanswered.contains(RetrieverKind::Dense)
        && let Some(query) = options.dense.dense_query()
    {
        retrieve::poll(cancel)?;
        let started = Instant::now();
        let dense = retrieve::dense::retrieve(
            first_stage.vector.ready(),
            Some(&query.vector),
            depths.dense,
            unit_filter,
            params.hydration,
            &ranking.length,
        );
        let dense = retrieval.unanswered.settle(RetrieverKind::Dense, dense)?;
        let dense_ns = retrieve::elapsed_ns(started);
        retrieval.dense = dense.iter().map(|hit| hit.unit).collect();
        retrieval.rankings[2] = retrieve::FusionRanking {
            tag: seeky_core::RankingTag {
                retriever: RetrieverKind::Dense,
                channel: seeky_core::ChannelId::text(),
                modality: Modality::Text,
            },
            units: dense.iter().map(|hit| hit.unit).collect(),
            scores: dense.iter().map(|hit| hit.score).collect(),
            every_word: Vec::new(),
        };
        retrieval.candidate_cap_reached |= retrieval.dense.len() == depths.dense;
        retrieval.timings.dense_ns = Some(dense_ns);
        semantic_used = !retrieval.unanswered.contains(RetrieverKind::Dense);
        retrieval.answered |= semantic_used && first_stage.vector.ready().is_some();
        query_vector = Some(query.vector);
        usual_difference = query.usual_difference;
        query_embedding = query.timing;
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Dense,
            dense_ns,
            None,
            retrieval.dense.len(),
        );
    }
    retrieval.unanswered.require_an_answer(retrieval.answered)?;
    retrieval.unanswered.report(Emission::Hybrid, &mut events);
    let semantic_ran =
        query_vector.is_some() && !retrieval.unanswered.contains(RetrieverKind::Dense);
    let dense_executed = query_vector.is_some() && depths.dense > 0;
    if !progressive && dense_executed {
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Dense,
            retrieval.timings.dense_ns.unwrap_or(0),
            None,
            retrieval.dense.len(),
        );
    }
    // A stage the emission names still reports why it did not run (§10.5.2).
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Retrieve,
        if dense_executed {
            StageSwitch::Enabled
        } else {
            StageSwitch::DisabledByConfig
        },
        None,
        Some(retrieval.dense.len()),
        retrieval.timings.dense_ns.unwrap_or(0),
    );

    if let Some(measure) = measure.as_deref_mut() {
        measure.input.full_list = retrieval.dense.len() == depths.dense;
    }

    // The files with the same text are one document before the lists are fused
    // (R76). The `Instant` emission is out already and did not join.
    let mut copies = join_copies(
        params,
        ranking,
        &analysis,
        &filters,
        filter_files.as_deref(),
        &strict_files,
        &mut retrieval,
        cancel,
    )?;

    // Fuse, then hydrate and post-filter the fused pool (§5.1: Hybrid). With
    // the score of R85 the pool is hydrated first, and the score takes the
    // place of the fusion.
    retrieve::poll(cancel)?;
    let mut scored_hydration = None;
    if evidence.is_some() {
        let units = pool::candidates(&retrieval.rankings);
        scored_hydration = Some(hydrate_missing(
            params.hydration,
            units.iter(),
            &mut hydrated,
        )?);
    }
    let started = Instant::now();
    let mut keys = None;
    let fuse_count;
    let (fused_units, ranks_by_unit): Pooled = if let Some(mut read) = evidence.take() {
        let before = retrieval.unanswered.clone();
        let scored = {
            let _span = tracing::info_span!("search.score").entered();
            pool::scored(
                &PoolRequest {
                    rankings: &retrieval.rankings,
                    contexts: &hydrated,
                    keep: &|context| filters.passes_after_cut(context),
                    hydration: params.hydration,
                    meaning: semantic_ran,
                    vectors: first_stage.vector.ready(),
                    concepts: &analysis.concepts,
                    words: &words,
                    config: ranking,
                    usual_difference,
                },
                &mut read,
                &mut retrieval.unanswered,
                measure.as_deref_mut(),
            )?
        };
        retrieval
            .unanswered
            .report_since(&before, Emission::Hybrid, &mut events);
        score_log.scored(scored.parts);
        keys = Some(scored.keys);
        fuse_count = scored.units.len();
        (scored.units, pool::ranks(&retrieval.rankings))
    } else {
        let mut fused = {
            let _span = tracing::info_span!("search.fuse").entered();
            fuse::fuse(&retrieval.rankings, &ranking.fusion, analysis.class)
        };
        fuse_count = fused.len();
        // The text path ends here for a visual unit: it belongs to an image
        // space, and there is no text to hydrate, show, or rerank for it
        // (ADR-0023). It has kept its place in the ranks of its list, and the
        // Fuse counts include it. Nothing after this line has to ask what a
        // unit is.
        fused.retain(|fused| fused.unit.modality() == Modality::Text);
        (
            fused
                .iter()
                .map(|fused| (fused.unit, fused.score))
                .collect(),
            fused
                .into_iter()
                .map(|fused| (fused.unit, fused.ranks))
                .collect(),
        )
    };
    let fused_ns = retrieve::elapsed_ns(started);
    let candidates_in = retrieval.lexical.len() + retrieval.dense.len() + retrieval.filename.len();
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Fuse,
        StageSwitch::Enabled,
        Some(candidates_in),
        Some(fuse_count),
        fused_ns,
    );
    if progressive {
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Fuse,
            fused_ns,
            Some(candidates_in),
            fuse_count,
        );
        if let Some(hydration) = scored_hydration
            && hydration.requested > 0
        {
            stage_log.record(
                Emission::Hybrid,
                SearchStage::Hydrate,
                hydration.duration_ns,
                Some(hydration.requested),
                hydration.returned,
            );
        }
    }
    let pool_len = fused_units.len();
    let post_filtering = filters.acts_after_cut();
    let boolean_post_filter = analysis.boolean.is_some() && strict_files.is_none();
    let phrases = analysis.phrases.clone();

    let mut survivors: Vec<(ChunkContext, f64)> = Vec::new();
    let mut examined = pool_len;
    let mut matched = pool_len;
    if !fused_units.is_empty() {
        // Post filtering must see the complete pool; the phrase survival rule
        // needs it too (R14); and when the document layer is enabled, one
        // multi-chunk document can occupy several top fused passages, so the
        // full pool must be hydrated before collapsing to one hit per document
        // (R9) so `limit` is not starved.
        let fetch = if post_filtering
            || boolean_post_filter
            || !phrases.is_empty()
            || ranking.document.enabled
            || keys.is_some()
        {
            pool_len
        } else {
            pool_len.min(limit)
        };
        retrieve::poll(cancel)?;
        let hydration = hydrate_missing(
            params.hydration,
            fused_units[..fetch].iter().map(|(unit, _)| unit),
            &mut hydrated,
        )?;
        if progressive && hydration.requested > 0 {
            stage_log.record(
                Emission::Hybrid,
                SearchStage::Hydrate,
                hydration.duration_ns,
                Some(hydration.requested),
                hydration.returned,
            );
        }
        let mut candidates: Vec<(ChunkContext, f64)> = Vec::new();
        for (unit, score) in &fused_units[..fetch] {
            if let Some(context) = hydrated.get(unit) {
                candidates.push((context.clone(), *score));
            }
        }
        survivors = candidates;
        survivors.retain(|(context, _)| filters.passes_after_cut(context));
        if boolean_post_filter && let Some(expr) = &analysis.boolean {
            retain_boolean_matches(expr, &mut survivors);
        }
        if post_filtering {
            examined = pool_len;
            matched = survivors.len();
        }
    }
    let mut filter_report = filters.report(
        examined,
        matched,
        matched.min(limit),
        retrieval.candidate_cap_reached,
        limit,
    );

    // Record per-document matched channels before the passage cap drops any
    // sibling chunk (for example chunk 0 carrying a filename match while a body
    // chunk carries the top passage score). Only used when the document layer
    // collapses hits to one per document (SPEC-0010-R9).
    let doc_sources = if ranking.document.enabled {
        Some(document_channel_sources(&survivors, &retrieval))
    } else {
        None
    };

    // Document layer: group with the passage cap (Document), passage dedupe and
    // boilerplate down-weighting over the capped set (Dedupe), then the
    // document ordering and the exact/near collapse (§5.4 order).
    let passage_digests = match params.dedupe_hydration {
        Some(hydration) if ranking.dedupe.enabled => {
            retrieve::poll(cancel)?;
            let ids: Vec<PassageId> = survivors
                .iter()
                .filter_map(|(context, _)| context.unit.passage())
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
            unit: context.unit,
            doc_id: context.doc_id.clone(),
            score: *score,
            ranks: ranks_by_unit
                .get(&context.unit)
                .cloned()
                .unwrap_or_default(),
            content_hash: context
                .unit
                .passage()
                .and_then(|passage| passage_digests.get(&passage))
                .copied()
                .flatten(),
        })
        .collect();
    if let Some(measure) = measure.as_deref_mut() {
        measure.grouped(&candidates, params.dedupe_hydration, &ranking.dedupe)?;
    }
    let candidates_in_group = candidates.len();
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let mut grouping = if keys.is_some() {
        group_in_order(candidates, &ranking.document)
    } else {
        group(candidates, &ranking.document)
    };
    let document_group_ns = retrieve::elapsed_ns(started);
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Document,
        switch_for(ranking.document.enabled),
        Some(candidates_in_group),
        Some(grouping.documents.len()),
        document_group_ns,
    );

    retrieve::poll(cancel)?;
    let started = Instant::now();
    let grouped_candidates = grouping.candidates();
    let vectors = hydrate_passage_vectors(params.dedupe_hydration, &grouped_candidates, ranking)?;
    let dedupe = if keys.is_some() {
        dedupe_passages_in_order(&grouped_candidates, &ranking.dedupe, vectors.as_ref())
    } else {
        dedupe_passages(&grouped_candidates, &ranking.dedupe, vectors.as_ref())
    };
    let kept_units: HashSet<UnitRef> = dedupe
        .candidates
        .iter()
        .map(|candidate| candidate.unit)
        .collect();
    grouping.retain(&kept_units);
    survivors.retain(|(context, _)| kept_units.contains(&context.unit));

    // R32: boilerplate runs after the collapse and before aggregation, so a
    // down-weighted passage cannot dominate `p_topk` and is never removed.
    let boilerplate_down_weighted = if ranking.dedupe.enabled {
        let hashes: Vec<[u8; 32]> = dedupe
            .candidates
            .iter()
            .filter_map(|candidate| candidate.content_hash)
            .collect();
        let frequencies = match params.dedupe_hydration {
            Some(hydration) if !hashes.is_empty() => {
                retrieve::poll(cancel)?;
                hydration
                    .passage_document_frequencies(&hashes)
                    .map_err(RankingError::Store)?
                    .into_iter()
                    .collect()
            }
            _ => HashMap::new(),
        };
        let mut down_weighted = 0;
        for document in &mut grouping.documents {
            down_weighted +=
                down_weight_boilerplate(&mut document.candidates, &ranking.dedupe, &frequencies);
        }
        let scores: HashMap<UnitRef, f64> = grouping
            .documents
            .iter()
            .flat_map(|document| document.candidates.iter())
            .map(|candidate| (candidate.unit, candidate.score))
            .collect();
        for (context, score) in &mut survivors {
            if let Some(updated) = scores.get(&context.unit) {
                *score = *updated;
            }
        }
        down_weighted
    } else {
        0
    };
    let mut report = DedupeReport {
        exact_collapsed: copies.joined,
        passage_collapsed: dedupe.passage_collapsed,
        passage_vector_unavailable: dedupe.passage_vector_unavailable,
        boilerplate_down_weighted,
        ..DedupeReport::default()
    };
    let dedupe_ns = retrieve::elapsed_ns(started);
    record_event(
        &mut events,
        Emission::Hybrid,
        RankingStage::Dedupe,
        switch_for(ranking.dedupe.enabled),
        Some(grouped_candidates.len()),
        Some(dedupe.candidates.len()),
        dedupe_ns,
    );
    if progressive && ranking.dedupe.enabled {
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Dedupe,
            dedupe_ns,
            Some(grouped_candidates.len()),
            dedupe.candidates.len(),
        );
    }

    // Aggregation (§5.4): the signals read the capped, deduped candidates'
    // hydrated text and the rankings that surfaced them. It is the Document
    // stage's second half; the Length boundary below reports the corrections it
    // applies (R5, WP-4.6).
    // With the score of R85 a document is worth its best passage after the
    // factor of R32, and no signal of this layer is computed (R87).
    let non_reranked_doc_config = if ranking.document.order_non_reranked_by_document_score {
        Some(title_tiebreak_doc_config(&ranking.document))
    } else {
        None
    };
    let document = if let Some(keys) = &keys {
        keys.passages(&mut survivors);
        keys.documents(&mut grouping.documents);
        ranking.document.enabled.then(|| {
            let texts: HashMap<UnitRef, &str> = survivors
                .iter()
                .map(|(context, _)| (context.unit, context.text.as_str()))
                .collect();
            report_without_signals(
                &grouping.documents,
                |unit| texts.get(&unit).copied(),
                &ranking.length,
            )
        })
    } else {
        aggregate_documents(
            &mut grouping,
            non_reranked_doc_config
                .as_ref()
                .unwrap_or(&ranking.document),
            &ranking.length,
            &words,
            &retrieval,
            &survivors,
            &depths,
        )
    };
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
    if progressive {
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Document,
            document_group_ns,
            Some(candidates_in_group),
            grouping.documents.len(),
        );
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Length,
            0,
            Some(grouping.documents.len()),
            grouping.documents.len(),
        );
    }

    // R14: a quoted-phrase match is a constraint the ranking keeps. The dedupe
    // collapse and the diversity stage both read these sets, so they are built
    // once from the post-filter survivors.
    let protected_units: HashSet<UnitRef> = if phrases.is_empty() {
        HashSet::new()
    } else {
        survivors
            .iter()
            .filter(|(context, _)| query::phrase_matches(&context.text, &phrases))
            .map(|(context, _)| context.unit)
            .collect()
    };
    let protected_documents: HashSet<DocId> = survivors
        .iter()
        .filter(|(context, _)| protected_units.contains(&context.unit))
        .map(|(context, _)| context.doc_id.clone())
        .collect();

    // Near collapse over the score-ordered documents (R29, R30, R33).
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
            Some(hydration) => {
                retrieve::poll(cancel)?;
                hydration
                    .document_digests(&doc_ids)
                    .map_err(RankingError::Store)?
                    .into_iter()
                    .map(|digest| (digest.doc_id.clone(), digest))
                    .collect()
            }
            None => HashMap::new(),
        };
        let collapse = if keys.is_some() {
            collapse_documents_in_order(&ranked, &identities, &ranking.dedupe, &protected_documents)
        } else {
            collapse_documents(&ranked, &identities, &ranking.dedupe, &protected_documents)
        };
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

    // The Hybrid emission: dense retrieval, fusion, and the full document layer.
    if let Some(options) = progress.as_mut() {
        let options = &mut **options;
        let is_final = budget.max_stage < MaxStage::Refined;
        if is_final && !budget.rerank_allowed {
            // The class forbids the reranked emission; the last update reports
            // that decision (SPEC-0002 §10.5.2, R40).
            record_event(
                &mut events,
                Emission::Reranked,
                RankingStage::Rerank,
                StageSwitch::SkippedByQueryClass,
                Some(survivors.len()),
                Some(survivors.len()),
                0,
            );
        }
        let hybrid_top = if keys.is_some() {
            refined_selection(
                &survivors,
                &grouping.documents,
                &protected_units,
                &phrases,
                ranking,
                false,
                limit,
            )
        } else if ranking.document.enabled {
            collapse_to_document_hits(
                &survivors,
                &grouping.documents,
                &protected_units,
                None,
                ranking.document.order_non_reranked_by_document_score,
                &phrases,
                limit,
            )
        } else {
            let mut top = survivors.clone();
            top.truncate(limit);
            top
        };
        let (mut built, snippets_ns) = build_first_list(
            &analysis,
            &words,
            hybrid_top,
            &retrieval,
            doc_sources.as_ref(),
            ranking,
            keys.is_some(),
            snippet_reuse.as_ref(),
            score_log.shown(),
            cancel,
        )?;
        record_first_list_snippets(
            &mut events,
            &mut stage_log,
            Emission::Hybrid,
            ranking.snippets.enabled,
            built.hits.len(),
            snippets_ns,
        );
        snippet_reuse = reusable_snippets(&built, &hydrated, score_log.shown());
        score_log.note(Emission::Hybrid, &built.hits, &built.units);
        copies
            .mark(&mut built.hits, &built.units, Some(params.hydration))
            .map_err(RankingError::Store)?;
        // SPEC-0002-R22: `returned` is the number of hits the response carries,
        // so it follows the document layer's passage cap, dedupe, and collapse
        // instead of the filtered pool before it (F3 of the 2026-12-01 desktop
        // validation: "4 shown" over a three-row list).
        if let Some(report) = filter_report.as_mut() {
            report.returned = built.hits.len();
        }
        let depth = depth_of(
            &built.hits,
            limit,
            &depths,
            retrieval.candidate_cap_reached
                || grouping
                    .documents
                    .iter()
                    .any(|document| document.dropped > 0),
        );
        let is_final = budget.max_stage < MaxStage::Refined;
        let semantic = semantic_used;
        let timing = if params.telemetry {
            query_embedding.clone()
        } else {
            None
        };
        emit_payload(
            options,
            &events,
            &mut stage_log,
            EmissionPayload {
                emission: Emission::Hybrid,
                is_final,
                hits: built.hits.clone(),
                snippets: built.snippets,
                marks: words.marks().to_vec(),
                reasons: score_log.reasons(&analysis, filter_report.as_ref(), &built.units),
                depth,
                filter: filter_report.clone(),
                events: Vec::new(),
                stages: Vec::new(),
                semantic_used: semantic,
                query_embedding: timing,
            },
        )?;
        if is_final {
            return Ok(partial_outcome(
                built.hits,
                built.report,
                depth,
                filter_report,
                events,
                stage_log,
                analysis,
                depths,
                ranking,
                limit,
                score_log.lists,
            ));
        }
    }

    // Refined: diversity, then snippets over the returned candidates. The class
    // budget may stop the pass at Hybrid (R19); the stages still report why.
    retrieval.unanswered.report(Emission::Refined, &mut events);
    let dropped_by_cap = grouping.dropped_by_cap;
    // The reranked emission needs the pre-diversity groups for its
    // re-aggregation (R49) and pair selection (R44); only clone when a model may
    // actually run.
    // A pass stopped at `Refined` still captures the pre-diversity groups: the
    // Tier-2 upgrade of SPEC-0002-R28 runs only the reranked stage over this
    // state, and it must select its pairs exactly as a single full pass would.
    let rerank_capable = refine_allowed && ranking.rerank.enabled && wiring.reranker.is_some();
    let rerank_possible = rerank_capable && budget.rerank_allowed;
    let pre_diversity = if rerank_capable {
        Some(grouping.documents.clone())
    } else {
        None
    };
    // MMR reads document vectors when the active generation hydrates them and
    // the configured fallback otherwise (R51); a snapshot without vectors is a
    // counted fallback, never a failure.
    let diversity_vectors = if refine_allowed && ranking.diversity.enabled {
        retrieve::poll(cancel)?;
        hydrate_diversity_vectors(params.dedupe_hydration, &grouping.candidates())?
    } else {
        None
    };
    retrieve::poll(cancel)?;
    let started = Instant::now();
    let diversity_in = grouping.documents.len();
    let diverse = if refine_allowed {
        let diversity_texts: BTreeMap<UnitRef, &str> = survivors
            .iter()
            .map(|(context, _)| (context.unit, context.text.as_str()))
            .collect();
        let diversified = |documents, depth, protected: &HashSet<DocId>| {
            diversity::diversify(
                &diversity::DiversityInput {
                    documents,
                    depth,
                    vectors: diversity_vectors.as_ref(),
                    texts: &diversity_texts,
                    words: &words,
                    phrases: &analysis.phrases,
                    protected_documents: protected,
                    protected_units: &protected_units,
                },
                &ranking.diversity,
            )
            .documents
        };
        // R52: the requested result depth bounds the MMR prefix.
        match &keys {
            // R88: only files with the same number of codes change places.
            Some(keys) => order::within_codes(
                grouping.documents,
                keys,
                limit,
                &protected_documents,
                diversified,
            ),
            None => diversified(grouping.documents, limit, &protected_documents),
        }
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
    if progressive && refine_allowed && ranking.diversity.enabled {
        stage_log.record(
            Emission::Refined,
            SearchStage::Diversify,
            retrieve::elapsed_ns(started),
            Some(diversity_in),
            diverse.len(),
        );
    }

    // The Refined emission: diversity and snippets over the current ordering.
    // A reranked pass never delays it: when one will run, this emission is
    // delivered first and `is_final` is false (ADR-0027 decision 1,
    // SPEC-0002-R28).
    if let Some(options) = progress.as_mut() {
        let options = &mut **options;
        let refined_top = refined_selection(
            &survivors,
            &diverse,
            &protected_units,
            &phrases,
            ranking,
            refine_allowed,
            limit,
        );
        let selected_refined = refined_top.len();
        // The Hybrid list asked no model. Its snippets are those of this list
        // only when the configured scorer asks none either.
        let earlier = snippet_reuse
            .as_ref()
            .filter(|_| !ranking.snippets.engine.needs_model());
        let started_snippets = Instant::now();
        let mut refined = build_hit_list(
            &analysis,
            &words,
            refined_top,
            &retrieval,
            doc_sources.as_ref(),
            &ranking.snippets,
            refine_allowed && ranking.snippets.enabled,
            snippet_wiring,
            ranking.score.enabled,
            earlier,
            score_log.shown(),
            cancel,
        )?;
        let snippets_ns = retrieve::elapsed_ns(started_snippets);
        copies
            .mark(&mut refined.hits, &refined.units, Some(params.hydration))
            .map_err(RankingError::Store)?;
        snippet_reuse = reusable_snippets(&refined, &hydrated, score_log.shown());
        score_log.note(Emission::Refined, &refined.hits, &refined.units);
        for reason in &refined.degraded {
            events.push(RankingEvent::Degraded {
                emission: Emission::Refined,
                stage: RankingStage::Snippets,
                reason: *reason,
            });
        }
        if selected_refined > 0 {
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
                Some(selected_refined),
                Some(refined.hits.len()),
                snippets_ns,
            );
            if refine_allowed {
                stage_log.record(
                    Emission::Refined,
                    SearchStage::Snippets,
                    snippets_ns,
                    Some(selected_refined),
                    refined.hits.len(),
                );
            }
        }
        let mut refined_filter = filter_report.clone();
        if let Some(report) = refined_filter.as_mut() {
            report.returned = refined.hits.len();
        }
        let depth = depth_of(
            &refined.hits,
            limit,
            &depths,
            retrieval.candidate_cap_reached
                || document
                    .as_ref()
                    .is_some_and(|report| report.dropped_by_cap > 0),
        );
        let will_rerank = rerank_possible
            && rerank_would_run(
                &analysis,
                &ranking.rerank,
                pre_diversity.as_ref().unwrap_or(&diverse),
                &survivors,
                wiring,
                u64::try_from(options.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            );
        let timing = if params.telemetry {
            query_embedding.clone()
        } else {
            None
        };
        if !will_rerank {
            // This pass stops at `Refined`: hand the state to the engine's
            // single-slot cache so a Tier-2 upgrade of the same normalized
            // request re-runs only the reranked stage (SPEC-0002-R28). The copy
            // holds computed data only, never a lease or a snapshot (R31).
            // A list that lacks an index is not kept: the next search tries
            // again (R77).
            if retrieval.unanswered.is_empty()
                && let Some(sink) = options.handoff.as_deref_mut()
            {
                // The upgrade of this state opens no store: every result that
                // it can show needs its paths now.
                copies
                    .read(
                        survivors.iter().map(|(context, _)| context.unit),
                        params.hydration,
                    )
                    .map_err(RankingError::Store)?;
                sink.publish(RefinedState {
                    copies: copies.clone(),
                    analysis: analysis.clone(),
                    retrieval: retrieval.clone(),
                    depths,
                    doc_sources: doc_sources.clone(),
                    survivors: survivors.clone(),
                    diverse: diverse.clone(),
                    pre_diversity: pre_diversity.clone(),
                    dropped_by_cap,
                    diversity_vectors: diversity_vectors.clone(),
                    words: words.clone(),
                    protected_documents: protected_documents.clone(),
                    protected_units: protected_units.clone(),
                    document: document.clone(),
                    filter_report: filter_report.clone(),
                    events: events.clone(),
                    stage_log: stage_log.clone(),
                    phrases: phrases.clone(),
                    fused_ns,
                    candidates_in,
                    ranks_by_unit: ranks_by_unit.clone(),
                    dedupe: report,
                    duplicates: duplicates.clone(),
                    limit,
                    refine_allowed,
                    // The class budget, not this pass's `stop_after`-lowered
                    // one: the upgrade that reuses this state runs with the
                    // full budget (SPEC-0002-R28).
                    rerank_allowed: analysis.stage_budget.rerank_allowed,
                    semantic_ran,
                    query_embedding: timing.clone(),
                    snippet_reuse: snippet_reuse.clone(),
                    score_log: score_log.clone(),
                    keys: keys.clone(),
                });
            }
            emit_payload(
                options,
                &events,
                &mut stage_log,
                EmissionPayload {
                    emission: Emission::Refined,
                    is_final: true,
                    hits: refined.hits.clone(),
                    snippets: refined.snippets,
                    marks: words.marks().to_vec(),
                    reasons: score_log.reasons(&analysis, refined_filter.as_ref(), &refined.units),
                    depth,
                    filter: refined_filter.clone(),
                    events: Vec::new(),
                    stages: Vec::new(),
                    semantic_used: semantic_ran,
                    query_embedding: timing,
                },
            )?;
            return Ok(partial_outcome(
                refined.hits,
                refined.report,
                depth,
                refined_filter,
                events,
                stage_log,
                analysis,
                depths,
                ranking,
                limit,
                score_log.lists,
            ));
        }
        emit_payload(
            options,
            &events,
            &mut stage_log,
            EmissionPayload {
                emission: Emission::Refined,
                is_final: false,
                hits: refined.hits.clone(),
                snippets: refined.snippets.clone(),
                marks: words.marks().to_vec(),
                reasons: score_log.reasons(&analysis, refined_filter.as_ref(), &refined.units),
                depth,
                filter: refined_filter,
                events: Vec::new(),
                stages: Vec::new(),
                semantic_used: semantic_ran,
                query_embedding: timing,
            },
        )?;
    }

    // The rest of the pass is the Reranked stage over exactly the state the
    // `Refined` emission came from, so a `Reranked`-only pass over a captured
    // copy of it yields the same list (SPEC-0002-R37).
    let rerank_allowed = analysis.stage_budget.rerank_allowed;
    let state = RefinedState {
        words,
        analysis,
        retrieval,
        depths,
        doc_sources,
        survivors,
        diverse,
        pre_diversity,
        dropped_by_cap,
        diversity_vectors,
        protected_documents,
        protected_units,
        document,
        filter_report,
        events,
        stage_log,
        phrases,
        fused_ns,
        candidates_in,
        ranks_by_unit,
        dedupe: report,
        duplicates,
        limit,
        refine_allowed,
        rerank_allowed,
        semantic_ran,
        query_embedding: if params.telemetry {
            query_embedding
        } else {
            None
        },
        snippet_reuse,
        copies,
        score_log,
        keys,
    };
    run_reranked_stage(
        state,
        ranking,
        cancel,
        wiring,
        snippet_wiring,
        Some(params.hydration),
        (progress, measure),
    )
}

/// One pass's `Refined` state: everything the `Reranked` stage consumes.
///
/// The engine retains at most one of these as the two-tier live-search handoff
/// (SPEC-0002-R28). It owns computed data only — passages, groups, rankings,
/// diagnostics — never a lease, a lock, or a SQLite snapshot, so an idle
/// handoff holds no transaction (R31), and running the reranked stage over it
/// produces the list a single full pass produces (R37).
#[derive(Clone)]
pub struct RefinedState {
    analysis: QueryAnalysis,
    /// The words of the query as the full text searched them.
    words: QueryWords,
    retrieval: retrieve::Retrieval,
    depths: RankingCandidateDepths,
    doc_sources: Option<HashMap<DocId, u8>>,
    survivors: Vec<(ChunkContext, f64)>,
    diverse: Vec<crate::document::DocumentGroup>,
    pre_diversity: Option<Vec<crate::document::DocumentGroup>>,
    dropped_by_cap: usize,
    diversity_vectors: Option<HashMap<PassageId, Vec<f32>>>,
    protected_documents: HashSet<DocId>,
    protected_units: HashSet<UnitRef>,
    document: Option<DocumentLayerReport>,
    filter_report: Option<FilterReport>,
    events: Vec<RankingEvent>,
    stage_log: StageLog,
    /// The quoted-phrase constraint the final selection keeps (R14).
    phrases: Vec<String>,
    /// Fusion diagnostics the reranked outcome reports unchanged.
    fused_ns: u64,
    candidates_in: usize,
    ranks_by_unit: HashMap<UnitRef, Vec<RetrieverRank>>,
    dedupe: DedupeReport,
    duplicates: Vec<crate::document::DuplicateCluster>,
    limit: usize,
    refine_allowed: bool,
    rerank_allowed: bool,
    semantic_ran: bool,
    query_embedding: Option<QueryEmbeddingTiming>,
    /// Snippets already extracted during the `Refined` emission, carried so a
    /// Tier-2 `search_reranked_from_refined` upgrade reuses them (S3.4 / M4).
    snippet_reuse: Option<HashMap<UnitRef, outcome::ReusedSnippet>>,
    /// What the results say about their copies (SPEC-0002-R73).
    copies: CopySets,
    /// The values of the score, for the diagnostics (R92); no counts.
    score_log: ScoreLog,
    /// What orders beside the score; `None` without `score.enabled`.
    keys: Option<order::Keys>,
}

impl RefinedState {
    /// A conservative size estimate of the retained state, in bytes.
    ///
    /// The engine bounds its single handoff slot with it and drops the slot
    /// instead of pinning a large pool (SPEC-0002-R28).
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        let passages: usize = self
            .survivors
            .iter()
            .map(|(context, _)| context.text.len() + context.path.len() + 192)
            .sum();
        let vectors: usize = self.diversity_vectors.as_ref().map_or(0, |vectors| {
            vectors
                .values()
                .map(|vector| vector.len() * std::mem::size_of::<f32>())
                .sum()
        });
        let groups: usize = self
            .pre_diversity
            .iter()
            .chain(std::iter::once(&self.diverse))
            .map(|documents| {
                documents
                    .iter()
                    .map(|document| document.candidates.len() * 96 + 64)
                    .sum::<usize>()
            })
            .sum();
        let snippets: usize = self.snippet_reuse.as_ref().map_or(0, |map| {
            map.values()
                .map(|entry| entry.text.len() + entry.snippet_text.len() + 96)
                .sum()
        });
        let score = self.score_log.estimated_bytes()
            + self.keys.as_ref().map_or(0, order::Keys::estimated_bytes);
        passages + vectors + groups + snippets + score + self.copies.estimated_bytes() + 4_096
    }
}

/// Runs only the `Reranked` stage over a captured [`RefinedState`].
///
/// The engine's two-tier live search uses it for the Tier-2 upgrade of the same
/// normalized request on the same generation: the retrieval, fusion, hydration,
/// dedupe, aggregation, and already-extracted snippets of the `Refined` pass
/// are not repeated, and the pass emits exactly one final update — `Reranked`
/// when reranking ran, or `Refined` when reranking was skipped/disabled so no
/// spurious `Reranked` emission is fabricated (SPEC-0002-R28, R40). A miss runs
/// a full pass instead, and the two agree on the final list (R37).
///
/// # Errors
///
/// As the reranked stage of a full pass: a typed cancellation, index, store, or
/// snippet failure.
pub fn search_reranked_from_refined(
    state: RefinedState,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    wiring: &crate::rerank::RerankWiring<'_>,
    snippet_wiring: &crate::snippet::SnippetWiring<'_>,
    options: &mut crate::progressive::ProgressiveOptions<'_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    run_reranked_stage(
        state,
        ranking,
        cancel,
        wiring,
        snippet_wiring,
        None,
        (Some(options), None),
    )
}

/// The reranked stage of one pass over its `Refined` state (SPEC-0010 §5.5).
/// `hydration` is `None` for a state that was handed off.
fn run_reranked_stage(
    state: RefinedState,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    wiring: &crate::rerank::RerankWiring<'_>,
    snippet_wiring: &crate::snippet::SnippetWiring<'_>,
    hydration: Option<&dyn Hydration>,
    (mut progress, measure): Followers<'_, '_>,
) -> std::result::Result<RankingOutcome, RankingError> {
    let RefinedState {
        words,
        analysis,
        retrieval,
        depths,
        doc_sources,
        mut survivors,
        mut diverse,
        pre_diversity,
        dropped_by_cap,
        diversity_vectors,
        protected_documents,
        protected_units,
        mut document,
        mut filter_report,
        mut events,
        mut stage_log,
        phrases,
        fused_ns,
        candidates_in,
        ranks_by_unit,
        dedupe: report,
        duplicates,
        limit,
        refine_allowed,
        rerank_allowed,
        semantic_ran,
        query_embedding,
        snippet_reuse,
        mut copies,
        mut score_log,
        keys,
    } = state;
    let pass_clock = crate::rerank::PassClock::default();
    let progressive = progress.is_some();
    // Reranked emission (WP-4.8; R44-R50; ADR-0027). It starts from the final
    // Refined ordering, so a skip or a failure keeps it untouched (R48).
    let mut rerank = seeky_core::RerankOutcome::Disabled;
    let mut reranked_units: Option<HashSet<UnitRef>> = None;
    // SPEC-0010-R49: once documents are reranked, a file keeps the number of
    // the place that it had, and is ordered and scored with none of them.
    let mut held_files: Vec<((ChunkContext, f64), usize)> = Vec::new();
    let mut held_groups: Vec<crate::document::DocumentGroup> = Vec::new();
    if !rerank_allowed {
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
        // ADR-0077 / ADR-0081: prepend hidden `doc_context` on passage 0 for
        // cross-encoder scoring so `token_budget` truncation never strips date
        // context on long passages or OCR pages, while leaving `context.text`
        // verbatim for snippets.
        let owned_texts: BTreeMap<UnitRef, std::borrow::Cow<'_, str>> = survivors
            .iter()
            .map(|(context, _)| {
                let text = match context.doc_context.as_deref().filter(|ctx| !ctx.is_empty()) {
                    Some(ctx) => std::borrow::Cow::Owned(format!("{ctx}\n{}", context.text)),
                    None => std::borrow::Cow::Borrowed(context.text.as_str()),
                };
                (context.unit, text)
            })
            .collect();
        let texts: BTreeMap<UnitRef, &str> = owned_texts
            .iter()
            .map(|(&unit, text)| (unit, text.as_ref()))
            .collect();
        // A pass-local cache is the default; the engine shares one instance.
        let owned_cache = rerank::RerankCache::new(ranking.rerank.cache_capacity);
        let cache = wiring.cache.unwrap_or(&owned_cache);
        let clock: &dyn rerank::RerankTime = wiring.clock.unwrap_or(&pass_clock);
        // Select pairs from the top Hybrid-RRF documents (matching the exact
        // top-K ordering surfaced by the Refined emission) rather than the
        // lexical-heavy 1:1:1:1:1 `aggregate_documents` order, which otherwise
        // starves `cross_language` and `exploratory` queries of their top
        // dense candidates before the cross-encoder ever sees them.
        let mut rerank_pool = pre_diversity.clone().unwrap_or_else(|| diverse.clone());
        // The score has ordered the documents already, codes first (R88, R89).
        if keys.is_none() {
            crate::document::order_by_best_passage_scoped(&mut rerank_pool, None);
        }
        retrieve::poll(cancel)?;
        let report = rerank::run(
            &rerank::RerankRequest {
                config: &ranking.rerank,
                // R13/R60: the reranker sees the original NFC query with
                // Boolean operators and excluded terms removed.
                query: &analysis.semantic_text,
                class: analysis.class,
                documents: &rerank_pool,
                texts: &texts,
                length: &ranking.length,
                probability: keys.is_some(),
                per_pair_ms: wiring.per_pair_ms,
                cost_sink: wiring.cost_sink,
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
            // SPEC-0002 §10.4.4: a v2 update's telemetry covers the stages the
            // emission executed. The reranked emission runs these three, so the
            // benchmark's reranked arm can report where its latency goes.
            stage_log.record(
                Emission::Reranked,
                SearchStage::Rerank,
                report.duration_ns,
                Some(report.selected),
                scored_pairs,
            );
            let scores = report.scores;
            if let Some(measure) = measure {
                let shown = refined_selection(
                    &survivors,
                    &diverse,
                    &protected_units,
                    &phrases,
                    ranking,
                    refine_allowed,
                    limit,
                );
                measure.shown(shown.iter().map(|(context, _)| &context.doc_id));
                measure.read_by_reranker(&scores);
            }
            let started;
            let refreshed;
            let reaggregated = if let Some(keys) = &keys {
                // R91: no signal is computed again, and no score is mapped. Only
                // the documents that were read change.
                retrieve::poll(cancel)?;
                started = Instant::now();
                let mut documents = pre_diversity.unwrap_or_default();
                add_reranker(
                    &mut documents,
                    &mut survivors,
                    &scores,
                    ranking.rerank.weight,
                );
                keys.passages(&mut survivors);
                keys.documents(&mut documents);
                refreshed = None;
                documents
            } else {
                held_files = files_in_place(refined_selection(
                    &survivors,
                    &diverse,
                    &protected_units,
                    &phrases,
                    ranking,
                    refine_allowed,
                    limit,
                ));
                survivors.retain(|(context, _)| context.unit.file().is_none());
                let (file_groups, pre_diversity): (Vec<_>, Vec<_>) = pre_diversity
                    .unwrap_or_default()
                    .into_iter()
                    .partition(is_file_group);
                held_groups = file_groups;
                reranked_units = Some(scores.keys().copied().collect());
                for (context, score) in &mut survivors {
                    if let Some(value) = scores.get(&context.unit) {
                        *score = f64::from(*value);
                    }
                }
                // Reaggregate: the same aggregation contract and the same disabled
                // signals, strictly over the reranked document prefix `R` so raw
                // cross-encoder logits are never compared against positive stage-1
                // RRF scores of unreranked tail documents `U` or unscored sibling
                // passages (ADR-0081, SPEC-0010-R49). There is no second Document
                // stage.
                let (mut reranked_docs, mut unreranked_docs): (Vec<_>, Vec<_>) =
                    pre_diversity.into_iter().partition(|grouped| {
                        grouped
                            .candidates
                            .iter()
                            .any(|candidate| scores.contains_key(&candidate.unit))
                    });
                for grouped in &mut reranked_docs {
                    for candidate in &mut grouped.candidates {
                        if let Some(value) = scores.get(&candidate.unit) {
                            candidate.score = f64::from(*value);
                        }
                    }
                }
                let mut reaggregation = crate::document::Grouping {
                    documents: reranked_docs,
                    dropped_by_cap,
                };
                retrieve::poll(cancel)?;
                started = Instant::now();
                // ADR-0081 (Wave 4 sdc-v3 sweep): during post-rerank Reaggregate,
                // weight the cross-encoder score (`p_max`) 10:1 over filename
                // `title` (respecting disabled signals), zeroing lexical
                // `coverage`/`consensus` and redundant `p_topk` so `cross_language`,
                // `conceptual`, and `exploratory` queries are never overruled by
                // lexical-only signals while keeping `title` as a ~9% filename
                // tie-breaker.
                let rerank_doc_config = title_tiebreak_doc_config(&ranking.document);
                refreshed = aggregate_documents_scoped(
                    &mut reaggregation,
                    &rerank_doc_config,
                    &ranking.length,
                    &words,
                    &retrieval,
                    &survivors,
                    &depths,
                    reranked_units.as_ref(),
                );
                if !reaggregation.documents.is_empty() && !unreranked_docs.is_empty() {
                    stitch_reranked_and_tail_scores(
                        &mut reaggregation.documents,
                        &mut unreranked_docs,
                    );
                }
                reaggregation.documents.extend(unreranked_docs);
                reaggregation.documents
            };
            let reaggregate_ns = retrieve::elapsed_ns(started);
            record_event(
                &mut events,
                Emission::Reranked,
                RankingStage::Reaggregate,
                switch_for(keys.is_some() || ranking.document.enabled),
                Some(reaggregated.len()),
                Some(reaggregated.len()),
                reaggregate_ns,
            );
            stage_log.record(
                Emission::Reranked,
                SearchStage::Reaggregate,
                reaggregate_ns,
                Some(reaggregated.len()),
                reaggregated.len(),
            );
            // Diversify runs again for the reranked emission (§5.5).
            retrieve::poll(cancel)?;
            let started = Instant::now();
            let diversity_in = reaggregated.len();
            let reranked_texts: BTreeMap<UnitRef, &str> = survivors
                .iter()
                .map(|(context, _)| (context.unit, context.text.as_str()))
                .collect();
            let diversified = |documents, depth, protected: &HashSet<DocId>| {
                diversity::diversify(
                    &diversity::DiversityInput {
                        documents,
                        depth,
                        vectors: diversity_vectors.as_ref(),
                        texts: &reranked_texts,
                        words: &words,
                        phrases: &analysis.phrases,
                        protected_documents: protected,
                        protected_units: &protected_units,
                    },
                    &ranking.diversity,
                )
                .documents
            };
            let reranked_documents = match &keys {
                // R88: only files with the same number of codes change places.
                Some(keys) => order::within_codes(
                    reaggregated,
                    keys,
                    limit,
                    &protected_documents,
                    diversified,
                ),
                None => diversified(reaggregated, limit, &protected_documents),
            };
            let diversify_ns = retrieve::elapsed_ns(started);
            record_event(
                &mut events,
                Emission::Reranked,
                RankingStage::Diversify,
                switch_for(ranking.diversity.enabled),
                Some(diversity_in),
                Some(reranked_documents.len()),
                diversify_ns,
            );
            stage_log.record(
                Emission::Reranked,
                SearchStage::Diversify,
                diversify_ns,
                Some(diversity_in),
                reranked_documents.len(),
            );
            if keys.is_none() {
                // The reranked ordering replaces the refined one: survivors follow
                // the document order and each document's passage order.
                let by_unit: HashMap<UnitRef, (ChunkContext, f64)> = survivors
                    .drain(..)
                    .map(|(context, score)| (context.unit, (context, score)))
                    .collect();
                let mut ordered: Vec<(ChunkContext, f64)> = Vec::with_capacity(by_unit.len());
                let mut placed: HashSet<UnitRef> = HashSet::with_capacity(by_unit.len());
                for grouped in &reranked_documents {
                    for candidate in &grouped.candidates {
                        if placed.contains(&candidate.unit) {
                            continue;
                        }
                        if let Some((context, _)) = by_unit.get(&candidate.unit) {
                            placed.insert(candidate.unit);
                            ordered.push((context.clone(), candidate.score));
                        }
                    }
                }
                let mut leftovers: Vec<(ChunkContext, f64)> = by_unit
                    .into_values()
                    .filter(|(context, _)| !placed.contains(&context.unit))
                    .collect();
                leftovers.sort_by(|left, right| {
                    right
                        .1
                        .total_cmp(&left.1)
                        .then_with(|| left.0.unit.cmp(&right.0.unit))
                });
                ordered.extend(leftovers);
                survivors = ordered;
            }
            diverse = reranked_documents;
            document = refreshed.or(document);
        }
    }

    let rerank_ran = matches!(rerank, seeky_core::RerankOutcome::Applied { .. });
    // The documents fill the places that the held files leave.
    let room = limit.saturating_sub(held_files.len());

    // Refined/Reranked final selection (R9, R52, R53): when the document layer
    // is enabled, collapse to one representative passage per document over
    // `diverse` (which is MMR-selected when diversity is enabled, or the
    // document-layer groups otherwise). When disabled, keep the per-passage
    // survivors unchanged.
    // The score of R85 has ordered the list, also after the reranker.
    let in_order = keys.is_some();
    if in_order {
        survivors = refined_selection(
            &survivors,
            &diverse,
            &protected_units,
            &phrases,
            ranking,
            refine_allowed,
            room,
        );
    } else if ranking.document.enabled {
        survivors = collapse_to_document_hits(
            &survivors,
            &diverse,
            &protected_units,
            reranked_units.as_ref(),
            ranking.document.order_non_reranked_by_document_score,
            &phrases,
            room,
        );
    } else {
        if refine_allowed && ranking.diversity.enabled {
            survivors = apply_diversity_selection(survivors, &diverse);
        }
        if !phrases.is_empty() {
            // R14: a quoted-phrase match inside the filtered candidate set is never
            // removed by the requested depth. Stable: non-matches keep fused order,
            // and the final hit order is still score-first inside `build_hits`.
            survivors.sort_by_key(|(context, _)| !query::phrase_matches(&context.text, &phrases));
        }
        survivors.truncate(room);
    }
    let held: Vec<(UnitRef, usize)> = held_files
        .iter()
        .map(|((context, _), place)| (context.unit, *place))
        .collect();
    survivors.extend(held_files.into_iter().map(|(entry, _)| entry));
    diverse.extend(held_groups);
    let selected = survivors.len();
    retrieve::poll(cancel)?;
    let started = Instant::now();
    // Snippets run last, over the results this list will show (SPEC-0011-R30).
    // The class budget may stop a blocking search at Hybrid; its list then has
    // the snippets of a Hybrid list (SPEC-0002-R80).
    let heuristic = heuristic_snippets(&ranking.snippets);
    let snippet_config = if refine_allowed {
        &ranking.snippets
    } else {
        &heuristic
    };
    let (hits, units, computed_scores, built_snippets, snippet_report) = {
        let owned_clock = crate::snippet::SnippetPassClock::default();
        let snippet_clock = snippet_wiring.clock.unwrap_or(&owned_clock);
        let expanded_sources = doc_sources
            .as_ref()
            .map(|sources| hit_sources_for_hits(&survivors, sources));
        let hit_sources = match &expanded_sources {
            Some((lexical, dense, filename)) => HitSources {
                lexical,
                dense,
                filename,
            },
            None => HitSources {
                lexical: &retrieval.lexical,
                dense: &retrieval.dense,
                filename: &retrieval.filename,
            },
        };
        let pass = outcome::SnippetPass {
            enabled: ranking.snippets.enabled,
            config: snippet_config,
            words: &words,
            phrases: &analysis.phrases,
            scorer: snippet_wiring.scorer,
            clock: snippet_clock,
            cancel,
            headroom_ms: snippet_wiring.headroom_ms,
            reuse: snippet_reuse.as_ref(),
            shown: score_log.shown(),
        };
        let built = if in_order {
            outcome::build_hits_in_order(survivors, &analysis.semantic_text, &hit_sources, &pass)?
        } else {
            outcome::build_hits(
                survivors,
                &analysis.semantic_text,
                &hit_sources,
                &pass,
                &held,
            )?
        };
        let degraded_emission = if progressive && rerank_ran {
            Emission::Reranked
        } else {
            Emission::Refined
        };
        for reason in built.degraded {
            // R26, §4.6: snippet degradation travels in SPEC-0010's event type.
            events.push(RankingEvent::Degraded {
                emission: degraded_emission,
                stage: RankingStage::Snippets,
                reason,
            });
        }
        let snippets_ns = retrieve::elapsed_ns(started);
        if !progressive && selected > 0 {
            let (switch, refined_ns) = if refine_allowed {
                (switch_for(ranking.snippets.enabled), snippets_ns)
            } else {
                record_first_list_snippets(
                    &mut events,
                    &mut stage_log,
                    Emission::Hybrid,
                    ranking.snippets.enabled,
                    built.hits.len(),
                    snippets_ns,
                );
                (StageSwitch::SkippedByQueryClass, 0)
            };
            record_event(
                &mut events,
                Emission::Refined,
                RankingStage::Snippets,
                switch,
                Some(selected),
                Some(built.hits.len()),
                refined_ns,
            );
            if refine_allowed {
                stage_log.record(
                    Emission::Refined,
                    SearchStage::Snippets,
                    snippets_ns,
                    Some(selected),
                    built.hits.len(),
                );
            }
        }
        (
            built.hits,
            built.units,
            built.scores,
            built.snippets,
            built.report,
        )
    };
    let mut hits = hits;
    copies
        .mark(&mut hits, &units, hydration)
        .map_err(RankingError::Store)?;
    // SPEC-0002-R22: the final selection truncated the survivors again, so the
    // report's `returned` follows the hits this outcome carries.
    if let Some(report) = filter_report.as_mut() {
        report.returned = hits.len();
    }
    if !progressive {
        stage_log.record(
            Emission::Hybrid,
            SearchStage::Fuse,
            fused_ns,
            Some(candidates_in),
            hits.len(),
        );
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
        // R27: a truncation by the per-document cap is reported through the
        // SPEC-0002 §9.4.1 flag, not a new one.
        candidate_cap_reached: retrieval.candidate_cap_reached
            || document
                .as_ref()
                .is_some_and(|report| report.dropped_by_cap > 0),
    };
    let shortfall = limit.saturating_sub(hits.len());
    let ranked_hits = if in_order {
        let emission = if rerank_ran {
            Emission::Reranked
        } else if refine_allowed {
            Emission::Refined
        } else {
            Emission::Hybrid
        };
        score_log.note(emission, &hits, &units);
        outcome::ranked_hits_in_order(&hits, &units, &ranks_by_unit)
    } else {
        outcome::ranked_hits(&hits, &units, &computed_scores, &ranks_by_unit)
    };
    let length_report = document.as_ref().map(|report| report.length.clone());
    if rerank_ran {
        retrieval.unanswered.report(Emission::Reranked, &mut events);
    }
    // The Reranked emission closes a progressive pass whose Refined update was
    // already delivered (and marked non-final). A rerank that failed open keeps
    // the Refined ordering and reports why; it is never fabricated without a
    // model or when skipped/disabled (SPEC-0002-R35, R40; M4).
    if let Some(options) = progress.as_mut() {
        let options = &mut **options;
        let semantic = semantic_ran;
        let timing = query_embedding;
        let emission = if rerank_ran {
            Emission::Reranked
        } else {
            Emission::Refined
        };
        emit_payload(
            options,
            &events,
            &mut stage_log,
            EmissionPayload {
                emission,
                is_final: true,
                hits: hits.clone(),
                snippets: built_snippets,
                marks: words.marks().to_vec(),
                reasons: score_log.reasons(&analysis, filter_report.as_ref(), &units),
                depth,
                filter: filter_report.clone(),
                events: Vec::new(),
                stages: Vec::new(),
                semantic_used: semantic,
                query_embedding: timing,
            },
        )?;
    }
    Ok(RankingOutcome {
        hits,
        ranked_hits,
        depth,
        filter: filter_report,
        stages: stage_log.finish(),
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
        score: score_log.lists,
    })
}

fn switch_for(enabled: bool) -> StageSwitch {
    if enabled {
        StageSwitch::Enabled
    } else {
        StageSwitch::DisabledByConfig
    }
}

/// The words of one query as the full text searched them (SPEC-0002-R76).
/// Without its answer, only the word that is being typed is searched by its
/// start.
fn words_for(analysis: &QueryAnalysis, by_start: &[bool]) -> QueryWords {
    if !by_start.is_empty() {
        return QueryWords::new(&analysis.concepts, by_start);
    }
    let typed: Vec<bool> = analysis
        .concepts
        .iter()
        .map(|concept| concept.start == WordStart::Typing)
        .collect();
    QueryWords::new(&analysis.concepts, &typed)
}

/// Hand one emission to the observer after attaching its own events and
/// telemetry (SPEC-0002 §10.5.2).
fn emit_payload(
    options: &mut crate::progressive::ProgressiveOptions<'_>,
    events: &[RankingEvent],
    stage_log: &mut StageLog,
    mut payload: crate::progressive::EmissionPayload,
) -> std::result::Result<(), RankingError> {
    payload.events = emission_events(events, payload.emission);
    if payload.is_final {
        // An optional emission that did not follow is explained by the last
        // update, not silently missing (SPEC-0002 §10.5.2, R40). The signal is
        // retagged to the update that carries it, so every event still belongs
        // to the emission of its list (§10.5.2).
        for event in events {
            if let RankingEvent::Stage(stage_event) = event
                && stage_event.emission == Emission::Reranked
                && stage_event.stage == RankingStage::Rerank
            {
                let mut explained = *stage_event;
                explained.emission = payload.emission;
                payload.events.push(RankingEvent::Stage(explained));
                break;
            }
        }
    }
    payload.stages = stage_log.take(payload.emission);
    let span: tracing::Span = match payload.emission {
        Emission::Instant => tracing::info_span!("search.instant"),
        Emission::Hybrid => tracing::info_span!("search.hybrid"),
        Emission::Refined => tracing::info_span!("search.refined"),
        Emission::Reranked => tracing::info_span!("search.reranked"),
    };
    let _entered = span.enter();
    if !options.observer.emit(payload) {
        // The engine already made the session terminal; no later update may
        // reach the consumer (SPEC-0002-R32).
        return Err(RankingError::Cancelled);
    }
    Ok(())
}

/// The event list of one emission: the stages §5.1 assigns to it, in canonical
/// order, at most once each, plus the degraded signals of that emission
/// (SPEC-0002-R30).
fn emission_events(events: &[RankingEvent], emission: Emission) -> Vec<RankingEvent> {
    let mut emitted = Vec::new();
    for stage in emission.stages() {
        let found = events.iter().find(|event| {
            matches!(
                event,
                RankingEvent::Stage(stage_event)
                    if stage_event.emission == emission && stage_event.stage == *stage
            )
        });
        if let Some(event) = found {
            emitted.push(*event);
        } else {
            // A stage §5.1 assigns here but that did not run still says why.
            emitted.push(RankingEvent::Stage(StageEvent {
                emission,
                stage: *stage,
                switch: if emission == Emission::Reranked {
                    StageSwitch::SkippedByQueryClass
                } else {
                    StageSwitch::DisabledByConfig
                },
                items_in: None,
                items_out: None,
                duration_ns: 0,
            }));
        }
    }
    for event in events {
        if let RankingEvent::Degraded {
            emission: owner, ..
        } = event
            && *owner == emission
        {
            emitted.push(*event);
        }
    }
    emitted
}

/// Depth diagnostics of one emitted list.
fn depth_of(
    hits: &[SearchHit],
    limit: usize,
    depths: &RankingCandidateDepths,
    candidate_cap_reached: bool,
) -> DepthReport {
    let distinct: HashSet<&str> = hits.iter().map(|hit| hit.doc_id.as_str()).collect();
    DepthReport {
        requested_hits: limit,
        returned_hits: hits.len(),
        distinct_documents: distinct.len(),
        candidate_depths: CandidateDepths {
            filename: depths.filename,
            lexical: depths.lexical,
            dense: depths.dense,
        },
        candidate_cap_reached,
    }
}

/// Channel bitmask for per-document matched tag unioning.
const CHANNEL_LEXICAL: u8 = 1 << 0;
const CHANNEL_DENSE: u8 = 1 << 1;
const CHANNEL_FILENAME: u8 = 1 << 2;

/// Compute the union of retrieval channels that matched each surviving document.
fn document_channel_sources(
    survivors: &[(ChunkContext, f64)],
    retrieval: &retrieve::Retrieval,
) -> HashMap<DocId, u8> {
    let lexical: HashSet<UnitRef> = retrieval.lexical.iter().copied().collect();
    let dense: HashSet<UnitRef> = retrieval.dense.iter().copied().collect();
    let filename: HashSet<UnitRef> = retrieval.filename.iter().copied().collect();
    let mut by_doc: HashMap<DocId, u8> = HashMap::new();
    for (context, _) in survivors {
        let mut bits = 0_u8;
        if lexical.contains(&context.unit) {
            bits |= CHANNEL_LEXICAL;
        }
        if dense.contains(&context.unit) {
            bits |= CHANNEL_DENSE;
        }
        if filename.contains(&context.unit) {
            bits |= CHANNEL_FILENAME;
        }
        if bits != 0 {
            *by_doc.entry(context.doc_id.clone()).or_insert(0) |= bits;
        }
    }
    by_doc
}

/// Project document-level matched channels onto the chosen representative
/// units so `outcome::build_hits` tags each document card with every
/// channel that matched any of its chunks.
fn hit_sources_for_hits(
    hits: &[(ChunkContext, f64)],
    doc_sources: &HashMap<DocId, u8>,
) -> (Vec<UnitRef>, Vec<UnitRef>, Vec<UnitRef>) {
    let mut lexical = Vec::new();
    let mut dense = Vec::new();
    let mut filename = Vec::new();
    for (context, _) in hits {
        let bits = doc_sources.get(&context.doc_id).copied().unwrap_or(0);
        let unit = context.unit;
        if bits & CHANNEL_LEXICAL != 0 {
            lexical.push(unit);
        }
        if bits & CHANNEL_DENSE != 0 {
            dense.push(unit);
        }
        if bits & CHANNEL_FILENAME != 0 {
            filename.push(unit);
        }
    }
    (lexical, dense, filename)
}

/// Choose the one representative passage of a document group (SPEC-0010-R9).
///
/// Prefers a quoted-phrase matching passage (R14), then a reranked passage when
/// cross-encoder scores were applied (so a negative logit is never overridden
/// by an unscored sibling chunk's positive RRF score), and breaks ties by score
/// descending then passage ID ascending (R8).
fn select_document_unit<'a>(
    document: &'a crate::document::DocumentGroup,
    protected_units: &HashSet<UnitRef>,
    reranked_units: Option<&HashSet<UnitRef>>,
) -> Option<&'a Candidate> {
    let best_of = |iter: &mut dyn Iterator<Item = &'a Candidate>| {
        iter.max_by(|left, right| {
            left.score
                .total_cmp(&right.score)
                .then_with(|| right.unit.cmp(&left.unit))
        })
    };
    if !protected_units.is_empty() {
        let mut protected = document
            .candidates
            .iter()
            .filter(|candidate| protected_units.contains(&candidate.unit));
        if let Some(best) = best_of(&mut protected) {
            return Some(best);
        }
    }
    if let Some(reranked) = reranked_units {
        let mut scored = document
            .candidates
            .iter()
            .filter(|candidate| reranked.contains(&candidate.unit));
        if let Some(best) = best_of(&mut scored) {
            return Some(best);
        }
    }
    best_of(&mut document.candidates.iter())
}

/// Post-rerank / S3.4 document aggregation config: weights `p_max` 10:1 over
/// filename `title` (respecting disabled signals) while zeroing lexical
/// `coverage`/`consensus` and redundant `p_topk` (ADR-0081, ADR-0083 S3.4).
fn title_tiebreak_doc_config(document: &seeky_core::DocumentConfig) -> seeky_core::DocumentConfig {
    seeky_core::DocumentConfig {
        weights: seeky_core::DocumentWeights {
            p_max: if document.weights.p_max > 0.0 {
                10.0
            } else {
                0.0
            },
            p_topk: 0.0,
            coverage: 0.0,
            title: if document.weights.title > 0.0 {
                1.0
            } else {
                0.0
            },
            consensus: 0.0,
            length: document.weights.length,
        },
        ..document.clone()
    }
}

/// Collapse passage survivors to at most one representative hit per document
/// (SPEC-0010-R9), ordered by passage score descending with the SPEC-0002-R18
/// tie-break, keeping quoted-phrase matches ahead of truncation (R14).
fn collapse_to_document_hits(
    survivors: &[(ChunkContext, f64)],
    documents: &[crate::document::DocumentGroup],
    protected_units: &HashSet<UnitRef>,
    reranked_units: Option<&HashSet<UnitRef>>,
    order_by_document_score: bool,
    phrases: &[String],
    limit: usize,
) -> Vec<(ChunkContext, f64)> {
    let by_unit: HashMap<UnitRef, &(ChunkContext, f64)> = survivors
        .iter()
        .map(|entry| (entry.0.unit, entry))
        .collect();
    let mut selected: Vec<(ChunkContext, f64)> = Vec::with_capacity(documents.len());
    for document in documents {
        let Some(best) = select_document_unit(document, protected_units, reranked_units) else {
            continue;
        };
        if let Some((context, _)) = by_unit.get(&best.unit) {
            // ADR-0081 / SPEC-0010-R49: on the Reranked emission (and when
            // ADR-0083 S3.4 enables `order_non_reranked_by_document_score`),
            // emit `document.score` instead of raw passage `best.score` so
            // document signals (`p_max 10 : title 1`) decide the visible order.
            let hit_score = if reranked_units.is_some() || order_by_document_score {
                document.score
            } else {
                best.score
            };
            selected.push((context.clone(), hit_score));
        }
    }
    selected.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.doc_id.cmp(&right.0.doc_id))
            .then_with(|| left.0.start.cmp(&right.0.start))
            .then_with(|| left.0.end.cmp(&right.0.end))
            .then_with(|| left.0.unit.cmp(&right.0.unit))
    });
    if !phrases.is_empty() {
        selected.sort_by_key(|(context, _)| !query::phrase_matches(&context.text, phrases));
    }
    selected.truncate(limit);
    selected
}

/// The results that the `Refined` emission shows, before their snippets.
fn refined_selection(
    survivors: &[(ChunkContext, f64)],
    diverse: &[crate::document::DocumentGroup],
    protected_units: &HashSet<UnitRef>,
    phrases: &[String],
    ranking: &RankingConfig,
    refine_allowed: bool,
    limit: usize,
) -> Vec<(ChunkContext, f64)> {
    if ranking.score.enabled && ranking.document.enabled {
        return order::results(survivors, diverse, protected_units, limit);
    }
    if ranking.document.enabled {
        return collapse_to_document_hits(
            survivors,
            diverse,
            protected_units,
            None,
            ranking.document.order_non_reranked_by_document_score,
            phrases,
            limit,
        );
    }
    let mut top = survivors.to_vec();
    if refine_allowed && ranking.diversity.enabled {
        top = apply_diversity_selection(top, diverse);
    }
    // A phrase moves no document that the score has ordered (R87).
    if !phrases.is_empty() && !ranking.score.enabled {
        top.sort_by_key(|(context, _)| !query::phrase_matches(&context.text, phrases));
    }
    top.truncate(limit);
    top
}

/// The files of a list and the number of the place of each in the order in
/// which it is shown (SPEC-0010-R49).
fn files_in_place(mut shown: Vec<(ChunkContext, f64)>) -> Vec<((ChunkContext, f64), usize)> {
    shown.sort_by(|left, right| outcome::shown_order((&left.0, left.1), (&right.0, right.1)));
    shown
        .into_iter()
        .enumerate()
        .filter(|(_, (context, _))| context.unit.file().is_some())
        .map(|(place, entry)| (entry, place))
        .collect()
}

/// Whether a document is a file without a passage, its only unit.
fn is_file_group(document: &crate::document::DocumentGroup) -> bool {
    document
        .candidates
        .iter()
        .all(|candidate| candidate.unit.file().is_some())
}

/// The snippet configuration of a list that asks no model (SPEC-0002-R80).
fn heuristic_snippets(config: &SnippetConfig) -> SnippetConfig {
    SnippetConfig {
        engine: SnippetEngineKind::Heuristic,
        ..*config
    }
}

/// Make the files with the same text that `retrieval` holds one document each
/// (R76).
#[allow(clippy::too_many_arguments)]
fn join_copies(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    analysis: &seeky_core::QueryAnalysis,
    filters: &SearchFilters<'_>,
    filter_files: Option<&FileSet>,
    strict_files: &Option<FileSet>,
    retrieval: &mut retrieve::Retrieval,
    cancel: Option<&CancelToken>,
) -> std::result::Result<CopySets, RankingError> {
    let Some(dedupe_hydration) = params.dedupe_hydration.filter(|_| ranking.dedupe.enabled) else {
        return Ok(CopySets::default());
    };
    let units = by_place(&retrieval.rankings);
    if units.is_empty() {
        return Ok(CopySets::default());
    }
    retrieve::poll(cancel)?;
    let may_return = filters
        .may_return(params.hydration, filter_files, strict_files)
        .map_err(RankingError::Store)?;
    let names = retrieve::filename::names_query(analysis, ranking.filename_scoring, false);
    let groups = dedupe_hydration
        .copy_groups(&names, &units, may_return.as_deref())
        .map_err(RankingError::Store)?;
    Ok(CopySets::join(retrieval, groups))
}

/// The `Instant` list when the score orders it (R90): the candidates by text
/// and by name, copies joined, by their score without meaning. What it reads
/// stays for the list that follows.
#[allow(clippy::too_many_arguments)]
fn scored_instant_emission(
    params: &SearchParameters<'_>,
    analysis: &seeky_core::QueryAnalysis,
    words: &QueryWords,
    retrieval: &mut retrieve::Retrieval,
    depths: &RankingCandidateDepths,
    filters: &SearchFilters<'_>,
    filter_files: Option<&FileSet>,
    strict_files: &Option<FileSet>,
    limit: usize,
    cancel: Option<&CancelToken>,
    ranking: &RankingConfig,
    hydrated: &mut HashMap<UnitRef, ChunkContext>,
    evidence: &mut Evidence,
    score_log: &mut ScoreLog,
    events: &mut Vec<RankingEvent>,
) -> std::result::Result<EmissionOutcome, RankingError> {
    // The list that follows joins the copies again, with its own candidates.
    let mut quick = retrieval.clone();
    let mut copies = join_copies(
        params,
        ranking,
        analysis,
        filters,
        filter_files,
        strict_files,
        &mut quick,
        cancel,
    )?;
    let units = pool::candidates(&quick.rankings);
    let hydration = hydrate_missing(params.hydration, units.iter(), hydrated)?;
    let started = Instant::now();
    let scored = {
        let _span = tracing::info_span!("search.score").entered();
        pool::scored(
            &PoolRequest {
                rankings: &quick.rankings,
                contexts: hydrated,
                keep: &|context| filters.passes_after_cut(context),
                hydration: params.hydration,
                meaning: false,
                vectors: None,
                concepts: &analysis.concepts,
                words,
                config: ranking,
                usual_difference: None,
            },
            evidence,
            &mut retrieval.unanswered,
            None,
        )?
    };
    record_event(
        events,
        Emission::Instant,
        RankingStage::Fuse,
        StageSwitch::Enabled,
        Some(quick.lexical.len() + quick.filename.len()),
        Some(scored.units.len()),
        retrieve::elapsed_ns(started),
    );
    score_log.scored(scored.parts);
    let mut candidates: Vec<(ChunkContext, f64)> = scored
        .units
        .iter()
        .filter_map(|(unit, score)| Some((hydrated.get(unit)?.clone(), *score)))
        .collect();
    let examined = candidates.len();
    candidates.retain(|(context, _)| filters.passes_after_cut(context));
    if strict_files.is_none()
        && let Some(expr) = &analysis.boolean
    {
        retain_boolean_matches(expr, &mut candidates);
    }
    let matched = candidates.len();
    let doc_sources = ranking
        .document
        .enabled
        .then(|| document_channel_sources(&candidates, &quick));
    let mut documents = group_in_order(
        candidates
            .iter()
            .map(|(context, score)| Candidate {
                unit: context.unit,
                doc_id: context.doc_id.clone(),
                score: *score,
                ranks: Vec::new(),
                content_hash: None,
            })
            .collect(),
        &ranking.document,
    )
    .documents;
    scored.keys.documents(&mut documents);
    let protected: HashSet<UnitRef> = candidates
        .iter()
        .filter(|(context, _)| query::phrase_matches(&context.text, &analysis.phrases))
        .map(|(context, _)| context.unit)
        .collect();
    let top = refined_selection(
        &candidates,
        &documents,
        &protected,
        &analysis.phrases,
        ranking,
        false,
        limit,
    );
    let (mut built, snippets_ns) = build_first_list(
        analysis,
        words,
        top,
        &quick,
        doc_sources.as_ref(),
        ranking,
        true,
        None,
        score_log.shown(),
        cancel,
    )?;
    score_log.note(Emission::Instant, &built.hits, &built.units);
    copies
        .mark(&mut built.hits, &built.units, Some(params.hydration))
        .map_err(RankingError::Store)?;
    let instant_depths = RankingCandidateDepths {
        dense: 0,
        ..*depths
    };
    let depth = depth_of(
        &built.hits,
        limit,
        &instant_depths,
        quick.candidate_cap_reached,
    );
    let filter = filters.report(
        examined,
        matched,
        built.hits.len(),
        quick.candidate_cap_reached,
        limit,
    );
    Ok(EmissionOutcome {
        built,
        snippets_ns,
        depth,
        filter,
        hydration,
    })
}

/// The hit list of `Instant` or `Hybrid`, with its snippets from the heuristic
/// scorer, and the time it took.
#[allow(clippy::too_many_arguments)]
fn build_first_list(
    analysis: &seeky_core::QueryAnalysis,
    words: &QueryWords,
    top: Vec<(ChunkContext, f64)>,
    retrieval: &retrieve::Retrieval,
    doc_sources: Option<&HashMap<DocId, u8>>,
    ranking: &RankingConfig,
    in_order: bool,
    reuse: Option<&HashMap<UnitRef, outcome::ReusedSnippet>>,
    shown: Option<&HashMap<UnitRef, ChunkContext>>,
    cancel: Option<&CancelToken>,
) -> std::result::Result<(outcome::BuiltHits, u64), RankingError> {
    let started = Instant::now();
    let built = build_hit_list(
        analysis,
        words,
        top,
        retrieval,
        doc_sources,
        &heuristic_snippets(&ranking.snippets),
        ranking.snippets.enabled,
        &crate::snippet::SnippetWiring::none(),
        in_order,
        reuse,
        shown,
        cancel,
    )?;
    Ok((built, retrieve::elapsed_ns(started)))
}

/// Report the snippet stage of an `Instant` or `Hybrid` list (SPEC-0002-R30).
/// The heuristic scorer has no fallback, so there is none to report.
fn record_first_list_snippets(
    events: &mut Vec<RankingEvent>,
    stage_log: &mut StageLog,
    emission: Emission,
    enabled: bool,
    hits: usize,
    duration_ns: u64,
) {
    record_event(
        events,
        emission,
        RankingStage::Snippets,
        switch_for(enabled),
        Some(hits),
        Some(hits),
        duration_ns,
    );
    if enabled {
        stage_log.record(
            emission,
            SearchStage::Snippets,
            duration_ns,
            Some(hits),
            hits,
        );
    }
}

/// Build the v1 hit list of one emission from hydrated candidates.
#[allow(clippy::too_many_arguments)]
fn build_hit_list(
    analysis: &seeky_core::QueryAnalysis,
    words: &QueryWords,
    top: Vec<(ChunkContext, f64)>,
    retrieval: &retrieve::Retrieval,
    doc_sources: Option<&HashMap<DocId, u8>>,
    config: &SnippetConfig,
    snippets_enabled: bool,
    snippet_wiring: &crate::snippet::SnippetWiring<'_>,
    in_order: bool,
    reuse: Option<&HashMap<UnitRef, outcome::ReusedSnippet>>,
    shown: Option<&HashMap<UnitRef, ChunkContext>>,
    cancel: Option<&CancelToken>,
) -> std::result::Result<outcome::BuiltHits, RankingError> {
    let owned_clock = crate::snippet::SnippetPassClock::default();
    let clock = snippet_wiring.clock.unwrap_or(&owned_clock);
    let expanded = doc_sources.map(|sources| hit_sources_for_hits(&top, sources));
    let hit_sources = match &expanded {
        Some((lexical, dense, filename)) => outcome::HitSources {
            lexical,
            dense,
            filename,
        },
        None => outcome::HitSources {
            lexical: &retrieval.lexical,
            dense: &retrieval.dense,
            filename: &retrieval.filename,
        },
    };
    let pass = outcome::SnippetPass {
        enabled: snippets_enabled,
        config,
        words,
        phrases: &analysis.phrases,
        scorer: snippet_wiring.scorer,
        clock,
        cancel,
        headroom_ms: snippet_wiring.headroom_ms,
        reuse,
        shown,
    };
    if in_order {
        outcome::build_hits_in_order(top, &analysis.semantic_text, &hit_sources, &pass)
    } else {
        outcome::build_hits(top, &analysis.semantic_text, &hit_sources, &pass, &[])
    }
}

/// The snippets a list already extracted, for the next list of the pass (S3.4).
///
/// A snippet is a function of the query, the passage text, and the scorer
/// (SPEC-0011 §5.4), so a later list with the same scorer keeps the earlier
/// snippet of a hit whose passage and text are unchanged instead of scoring it
/// again. A list whose extraction degraded offers nothing: the next one
/// recomputes.
fn reusable_snippets(
    built: &outcome::BuiltHits,
    hydrated: &HashMap<UnitRef, ChunkContext>,
    shown: Option<&HashMap<UnitRef, ChunkContext>>,
) -> Option<HashMap<UnitRef, outcome::ReusedSnippet>> {
    if built
        .report
        .as_ref()
        .is_some_and(|report| report.degraded > 0)
    {
        return None;
    }
    let mut reusable: HashMap<UnitRef, outcome::ReusedSnippet> = HashMap::new();
    for (unit, snippet) in built.units.iter().zip(built.snippets.iter()) {
        let Some(snippet) = snippet else {
            continue;
        };
        // The text that the snippet was made from.
        let shown = shown.and_then(|shown| shown.get(unit));
        let Some(context) = shown.or_else(|| hydrated.get(unit)) else {
            continue;
        };
        reusable.insert(
            *unit,
            outcome::ReusedSnippet {
                text: context.text.clone(),
                snippet_text: snippet.text.clone(),
                detail: Some(snippet.clone()),
            },
        );
    }
    (!reusable.is_empty()).then_some(reusable)
}

/// One emission's list and diagnostics, before the observer wraps them.
pub(crate) struct EmissionOutcome {
    built: outcome::BuiltHits,
    /// The time of the snippets, apart from the grouping.
    snippets_ns: u64,
    depth: DepthReport,
    filter: Option<FilterReport>,
    /// The passage hydration this emission performed.
    hydration: HydrationTiming,
}

/// Read the context of every unit of `units` that this search has not read
/// yet: a passage by its ID, a file without one by its record (SPEC-0006-R72).
fn hydrate_missing<'a>(
    hydration: &dyn Hydration,
    units: impl Iterator<Item = &'a UnitRef>,
    hydrated: &mut HashMap<UnitRef, ChunkContext>,
) -> std::result::Result<HydrationTiming, RankingError> {
    let mut passages = Vec::new();
    let mut files = Vec::new();
    for unit in units.filter(|unit| !hydrated.contains_key(unit)) {
        match *unit {
            UnitRef::Passage(id) => passages.push(id),
            UnitRef::File(id) => files.push(id),
            // The text path drops visual units after the fusion (ADR-0023).
            UnitRef::Visual(_) => {}
        }
    }
    let started = Instant::now();
    let mut returned = 0;
    if !passages.is_empty() {
        let contexts = hydration.hydrate(&passages).map_err(RankingError::Store)?;
        returned += contexts.len();
        hydrated.extend(contexts.into_iter().map(|context| (context.unit, context)));
    }
    if !files.is_empty() {
        let contexts = hydration
            .hydrate_files(&files)
            .map_err(RankingError::Store)?;
        returned += contexts.len();
        hydrated.extend(contexts.into_iter().map(|context| (context.unit, context)));
    }
    Ok(HydrationTiming {
        duration_ns: retrieve::elapsed_ns(started),
        requested: passages.len() + files.len(),
        returned,
    })
}

/// One emission's passage hydration, for the `hydrate` stage row.
///
/// The duration covers the store read and the zstd decompression of every
/// context the read returned, which is the work one phase does at most once per
/// passage (SPEC-0002 §10.4.4, R31).
#[derive(Clone, Copy, Default)]
struct HydrationTiming {
    duration_ns: u64,
    requested: usize,
    returned: usize,
}

/// The Instant emission's list: the two Instant retrievers, deduplicated in
/// their own rank order, grouped by document.
///
/// §5.1 gives Instant analysis, filename/lexical retrieval, and grouping only:
/// it applies no fusion and no document scoring. The score is the position's
/// reciprocal, normalized by [`outcome::build_hits`] over this list only, so
/// the caller reads it as an order, exactly like any other emission's scale.
#[allow(clippy::too_many_arguments)]
fn instant_emission(
    params: &SearchParameters<'_>,
    analysis: &seeky_core::QueryAnalysis,
    words: &QueryWords,
    retrieval: &retrieve::Retrieval,
    depths: &RankingCandidateDepths,
    filters: &SearchFilters<'_>,
    boolean_post_filter: bool,
    limit: usize,
    cancel: Option<&CancelToken>,
    document_config: &seeky_core::DocumentConfig,
    ranking: &RankingConfig,
    hydrated: &mut HashMap<UnitRef, ChunkContext>,
) -> std::result::Result<EmissionOutcome, RankingError> {
    let mut units: Vec<UnitRef> =
        Vec::with_capacity(retrieval.filename.len() + retrieval.lexical.len());
    let mut seen: HashSet<UnitRef> = HashSet::new();
    for unit in retrieval.filename.iter().chain(retrieval.lexical.iter()) {
        if seen.insert(*unit) {
            units.push(*unit);
        }
    }
    let hydration = hydrate_missing(params.hydration, units.iter(), hydrated)?;
    let mut candidates: Vec<(ChunkContext, f64)> = Vec::with_capacity(units.len());
    for (position, unit) in units.iter().enumerate() {
        if let Some(context) = hydrated.get(unit) {
            candidates.push((context.clone(), 1.0 / (position as f64 + 1.0)));
        }
    }
    let examined = candidates.len();
    candidates.retain(|(context, _)| filters.passes_after_cut(context));
    if boolean_post_filter && let Some(expr) = &analysis.boolean {
        retain_boolean_matches(expr, &mut candidates);
    }
    let matched = candidates.len();
    let doc_sources = if document_config.enabled {
        Some(document_channel_sources(&candidates, retrieval))
    } else {
        None
    };
    let by_unit: HashMap<UnitRef, (ChunkContext, f64)> = candidates
        .iter()
        .map(|(context, score)| (context.unit, (context.clone(), *score)))
        .collect();
    let grouping = group(
        candidates
            .into_iter()
            .map(|(context, score)| Candidate {
                unit: context.unit,
                doc_id: context.doc_id.clone(),
                score,
                ranks: Vec::new(),
                content_hash: None,
            })
            .collect(),
        document_config,
    );
    let mut top: Vec<(ChunkContext, f64)> = Vec::new();
    for document in &grouping.documents {
        let take = if document_config.enabled {
            1
        } else {
            document.candidates.len()
        };
        for candidate in document.candidates.iter().take(take) {
            if let Some(entry) = by_unit.get(&candidate.unit) {
                top.push(entry.clone());
            }
        }
    }
    top.truncate(limit);
    let (built, snippets_ns) = build_first_list(
        analysis,
        words,
        top,
        retrieval,
        doc_sources.as_ref(),
        ranking,
        false,
        None,
        None,
        cancel,
    )?;
    let instant_depths = RankingCandidateDepths {
        dense: 0,
        ..*depths
    };
    let depth = depth_of(
        &built.hits,
        limit,
        &instant_depths,
        retrieval.candidate_cap_reached,
    );
    let filter_report = filters.report(
        examined,
        matched,
        built.hits.len(),
        retrieval.candidate_cap_reached,
        limit,
    );
    Ok(EmissionOutcome {
        built,
        snippets_ns,
        depth,
        filter: filter_report,
        hydration,
    })
}

/// Whether the reranked emission will actually run.
///
/// The Refined update must be delivered before the rerank pass, yet its
/// `is_final` flag has to be exact. This gate therefore evaluates every
/// decision that keeps the Refined ordering final — the class, the config, the
/// model, the pair floor, the confident-filename skip, and the remaining S6
/// budget — before Refined is emitted. A model *error* afterwards is the one
/// remaining case; it fails open and reports a `Reranked` emission whose list is
/// unchanged (SPEC-0002-R35), never a session failure.
fn rerank_would_run(
    analysis: &seeky_core::QueryAnalysis,
    config: &seeky_core::RerankConfig,
    documents: &[crate::document::DocumentGroup],
    survivors: &[(ChunkContext, f64)],
    wiring: &crate::rerank::RerankWiring<'_>,
    elapsed_ms: u64,
) -> bool {
    if !config.enabled || wiring.reranker.is_none() {
        return false;
    }
    if crate::rerank::confident_filename_skip(analysis.class, config, documents).is_some() {
        return false;
    }
    let pairs = crate::rerank::select_pairs(documents, config);
    if pairs.is_empty() {
        return false;
    }
    let available: HashSet<UnitRef> = survivors.iter().map(|(context, _)| context.unit).collect();
    if !pairs.iter().all(|pair| available.contains(&pair.unit)) {
        return false;
    }
    let budget_ms = config
        .latency_budget_ms
        .unwrap_or_else(|| seeky_core::S6_RERANK_BUDGET_MS.saturating_sub(elapsed_ms));
    if budget_ms == 0 {
        return false;
    }
    let floor = pairs.len().min(seeky_core::RERANK_PAIR_FLOOR);
    if let Some(per_pair) = wiring.per_pair_ms
        && per_pair.max(0.0) * floor as f64 > budget_ms as f64
    {
        return false;
    }
    true
}

/// The outcome of a pass that stopped at Instant, Hybrid, or Refined.
#[allow(clippy::too_many_arguments)]
fn partial_outcome(
    hits: Vec<SearchHit>,
    snippet_report: Option<crate::snippet::SnippetReport>,
    depth: DepthReport,
    filter: Option<FilterReport>,
    events: Vec<RankingEvent>,
    stage_log: StageLog,
    analysis: seeky_core::QueryAnalysis,
    depths: RankingCandidateDepths,
    ranking: &RankingConfig,
    limit: usize,
    score: Vec<seeky_core::ScoreDiagnostics>,
) -> RankingOutcome {
    let shortfall = limit.saturating_sub(hits.len());
    let ranked_hits = Vec::new();
    RankingOutcome {
        hits,
        ranked_hits,
        depth,
        filter,
        stages: stage_log.finish(),
        events,
        analysis,
        documents: Vec::new(),
        document: None,
        dedupe: None,
        duplicates: Vec::new(),
        length: None,
        rerank: seeky_core::RerankOutcome::Disabled,
        snippets: snippet_report,
        shortfall: (shortfall > 0).then_some(shortfall),
        candidate_depths: depths,
        config_version: ranking.version,
        config_hash: ranking.config_hash(),
        score,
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
        .filter_map(|candidate| candidate.unit.passage())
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
        .filter_map(|candidate| candidate.unit.passage())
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
    let by_unit: HashMap<UnitRef, (ChunkContext, f64)> = survivors
        .into_iter()
        .map(|(context, score)| (context.unit, (context, score)))
        .collect();
    let mut ordered = Vec::with_capacity(by_unit.len());
    for document in documents {
        for candidate in &document.candidates {
            if let Some(entry) = by_unit.get(&candidate.unit) {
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
    words: &QueryWords,
    retrieval: &retrieve::Retrieval,
    survivors: &[(ChunkContext, f64)],
    depths: &RankingCandidateDepths,
) -> Option<DocumentLayerReport> {
    aggregate_documents_scoped(
        grouping, config, length, words, retrieval, survivors, depths, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn aggregate_documents_scoped(
    grouping: &mut crate::document::Grouping,
    config: &seeky_core::DocumentConfig,
    length: &seeky_core::LengthConfig,
    words: &QueryWords,
    retrieval: &retrieve::Retrieval,
    survivors: &[(ChunkContext, f64)],
    depths: &RankingCandidateDepths,
    scored_units: Option<&HashSet<UnitRef>>,
) -> Option<DocumentLayerReport> {
    if !config.enabled {
        order_by_best_passage_scoped(&mut grouping.documents, scored_units);
        return None;
    }
    let mut evidence: BTreeMap<UnitRef, PassageEvidence<'_>> = BTreeMap::new();
    for (context, _) in survivors {
        evidence.entry(context.unit).or_insert(PassageEvidence {
            text: &context.text,
            filename_score: None,
        });
    }
    // `title` reads the raw filename score of the ordinal-0 passage the
    // retriever surfaced (§5.4); those are exactly the filename ranking's units.
    let filename_scores: BTreeMap<UnitRef, f32> = retrieval
        .rankings
        .iter()
        .find(|ranking| ranking.tag.retriever == RetrieverKind::Filename)
        .map(|ranking| {
            ranking
                .units
                .iter()
                .copied()
                .zip(ranking.scores.iter().copied())
                .collect()
        })
        .unwrap_or_default();
    for (unit, score) in &filename_scores {
        if let Some(evidence) = evidence.get_mut(unit) {
            evidence.filename_score = Some(*score);
        }
    }
    // `consensus` counts only the rankings the pass enabled (R25) whose index
    // answered (R77); an enabled but empty ranking still lowers consensus
    // rather than disappearing from it.
    let enabled_rankings: Vec<RankingEvidence> = retrieval
        .rankings
        .iter()
        .filter(|ranking| {
            ranking_enabled(ranking.tag.retriever, depths)
                && !retrieval.unanswered.contains(ranking.tag.retriever)
        })
        .map(|ranking| RankingEvidence {
            tag: ranking.tag.clone(),
            units: ranking.units.clone(),
        })
        .collect();
    Some(aggregate(
        &mut grouping.documents,
        &AggregateInput {
            config,
            length,
            words,
            rankings: &enabled_rankings,
            evidence: &evidence,
            scored_units,
        },
    ))
}

/// Add the result of the reranker to each document that it read
/// (SPEC-0010-R91): to each of its passages, so that its best passage still says
/// what it is worth.
fn add_reranker(
    documents: &mut [crate::document::DocumentGroup],
    survivors: &mut [(ChunkContext, f64)],
    probabilities: &BTreeMap<UnitRef, f32>,
    weight: f64,
) {
    let mut added: HashMap<UnitRef, f64> = HashMap::new();
    for document in documents {
        let Some(r) = document
            .candidates
            .iter()
            .filter_map(|candidate| probabilities.get(&candidate.unit))
            .copied()
            .reduce(f32::max)
        else {
            continue;
        };
        for candidate in &mut document.candidates {
            candidate.score = score::with_reranker(candidate.score, weight, f64::from(r));
            added.insert(candidate.unit, candidate.score);
        }
    }
    for (context, score) in survivors {
        if let Some(&with) = added.get(&context.unit) {
            *score = with;
        }
    }
}

/// Stitch reaggregated reranked documents `R` strictly above unreranked tail
/// documents `U` via monotonic affine band mapping (ADR-0081, SPEC-0010-R49).
///
/// Maps `R` into `[0.25, 1.0]` and `U` into `[0.01, 0.249]`, preserving exact
/// internal order and relative score ratios of both groups while keeping all
/// scores strictly positive and separated by at least `0.001` (matching
/// `outcome::build_hits` 3-decimal rounding).
fn stitch_reranked_and_tail_scores(
    reranked: &mut [crate::document::DocumentGroup],
    tail: &mut [crate::document::DocumentGroup],
) {
    const RERANK_FLOOR: f64 = 0.25;
    const RERANK_CEIL: f64 = 1.0;
    const TAIL_FLOOR: f64 = 0.01;
    const TAIL_CEIL: f64 = 0.249;

    affine_map_scores(reranked, RERANK_FLOOR, RERANK_CEIL, RERANK_CEIL);
    affine_map_scores(tail, TAIL_FLOOR, TAIL_CEIL, TAIL_CEIL);
}

fn affine_map_scores(
    documents: &mut [crate::document::DocumentGroup],
    floor: f64,
    ceil: f64,
    equal_value: f64,
) {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for document in documents.iter() {
        min = min.min(document.score);
        max = max.max(document.score);
    }
    let span = max - min;
    let target_span = ceil - floor;
    for document in documents.iter_mut() {
        document.score = if span > 0.0 && span.is_finite() {
            floor + target_span * ((document.score - min) / span)
        } else {
            equal_value
        };
    }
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

/// The filters of one search, and how each one acts: before the lists, as part
/// of the one set of files that every index gets (SPEC-0010-R17), or after
/// them, for a backend that cannot take a set (SPEC-0006-R22).
struct SearchFilters<'a> {
    /// The filter of the request.
    request: Option<(&'a ResolvedFilter, FilterMode)>,
    /// The filter that the query has.
    inline: Option<(ResolvedFilter, FilterMode)>,
    /// For a typed `in:` that acts after the cut: the paths that pass the typed
    /// filter. A candidate alone cannot say which folders hold it below its root.
    typed_paths: Option<HashSet<String>>,
}

impl<'a> SearchFilters<'a> {
    fn of(
        params: &SearchParameters<'a>,
        depths: &RankingCandidateDepths,
        analysis: &QueryAnalysis,
    ) -> std::result::Result<Self, StoreError> {
        let takes_sets = backends_take_files(params, depths);
        let mode = |filter: &ResolvedFilter| {
            let supported = filter
                .active_kinds()
                .iter()
                .all(|kind| params.filter_support.supports(*kind));
            if takes_sets && supported {
                FilterMode::Pushdown
            } else {
                FilterMode::Post
            }
        };
        let request = params.filter.map(|filter| {
            // Without its set, or without a predicate, there is nothing to push.
            let mode = if params.allowed_files.is_some() && !filter.is_empty() {
                mode(filter)
            } else {
                FilterMode::Post
            };
            (filter, mode)
        });
        let inline = inline_filter(analysis).map(|filter| {
            let mode = mode(&filter);
            (filter, mode)
        });
        let typed_paths = match &inline {
            Some((filter, FilterMode::Post)) if !filter.folder_chains.is_empty() => {
                let matching = params.hydration.matching_files(filter)?;
                let files = params.hydration.hydrate_files(matching.ids())?;
                Some(files.into_iter().map(|file| file.path).collect())
            }
            _ => None,
        };
        Ok(Self {
            request,
            inline,
            typed_paths,
        })
    }

    fn iter(&self) -> impl Iterator<Item = (&ResolvedFilter, FilterMode)> {
        let inline = self.inline.as_ref().map(|(filter, mode)| (filter, *mode));
        self.request.into_iter().chain(inline)
    }

    /// The files that every index may return; `None` when no filter narrows
    /// them before the lists.
    fn files(
        &self,
        params: &SearchParameters<'a>,
    ) -> std::result::Result<Option<Cow<'a, FileSet>>, StoreError> {
        let request = params
            .allowed_files
            .filter(|_| matches!(self.request, Some((_, FilterMode::Pushdown))));
        let Some((inline, FilterMode::Pushdown)) = &self.inline else {
            return Ok(request.map(Cow::Borrowed));
        };
        let matching = params.hydration.matching_files(inline)?;
        Ok(Some(Cow::Owned(match request {
            Some(request) => request.intersect(&matching),
            None => matching,
        })))
    }

    /// The files that the request may return (SPEC-0010-R76): those that the
    /// indexes were asked for, cut with every filter that acts after the cut.
    /// `None` is every file.
    fn may_return<'s>(
        &self,
        hydration: &dyn Hydration,
        filtered: Option<&'s FileSet>,
        exact: &'s Option<FileSet>,
    ) -> std::result::Result<Option<Cow<'s, FileSet>>, StoreError> {
        // The exact set was made from the filtered one.
        let mut files = exact.as_ref().or(filtered).map(Cow::Borrowed);
        for (filter, mode) in self.iter() {
            if mode == FilterMode::Post && !filter.is_empty() {
                let matching = hydration.matching_files(filter)?;
                files = Some(Cow::Owned(match &files {
                    Some(files) => files.intersect(&matching),
                    None => matching,
                }));
            }
        }
        Ok(files)
    }

    fn acts_after_cut(&self) -> bool {
        self.iter().any(|(_, mode)| mode == FilterMode::Post)
    }

    /// Whether a candidate passes the filters that no index applied.
    fn passes_after_cut(&self, context: &ChunkContext) -> bool {
        let passes = |filter: &Option<(&ResolvedFilter, FilterMode)>| {
            filter.is_none_or(|(filter, mode)| {
                mode != FilterMode::Post || context_matches(filter, context)
            })
        };
        let inline = self.inline.as_ref().map(|(filter, mode)| (filter, *mode));
        passes(&self.request)
            && match &self.typed_paths {
                Some(paths) => paths.contains(&context.path),
                None => passes(&inline),
            }
    }

    fn report(
        &self,
        examined: usize,
        matched: usize,
        returned: usize,
        candidate_cap_reached: bool,
        limit: usize,
    ) -> Option<FilterReport> {
        self.iter().next()?;
        let mode_of = |after_cut: bool| {
            if after_cut {
                FilterMode::Post
            } else {
                FilterMode::Pushdown
            }
        };
        let applications = FilterKind::ORDER
            .into_iter()
            .filter_map(|kind| {
                let mut modes = self
                    .iter()
                    .filter(|(filter, _)| filter.active_kinds().contains(&kind))
                    .map(|(_, mode)| mode)
                    .peekable();
                modes.peek()?;
                let mode = mode_of(modes.any(|mode| mode == FilterMode::Post));
                Some(FilterApplication { kind, mode })
            })
            .collect();
        Some(FilterReport {
            mode: mode_of(self.acts_after_cut()),
            applications,
            examined,
            matched,
            returned,
            possibly_incomplete: candidate_cap_reached && matched < limit,
        })
    }
}

/// Whether every enabled backend applies a set of files before its own cut.
///
/// SPEC-0002-R22: a backend that does not declare `supports_pushdown` makes the
/// caller post-filter and report `Post`, never `Pushdown`.
fn backends_take_files(params: &SearchParameters<'_>, depths: &RankingCandidateDepths) -> bool {
    let first_stage = params.first_stage;
    let lexical = first_stage.lexical.ready().filter(|_| depths.lexical > 0);
    let filename = first_stage.filename.ready().filter(|_| depths.filename > 0);
    let vector = first_stage.vector.ready().filter(|_| depths.dense > 0);
    let declared = |descriptor: &BackendDescriptor| descriptor.supports_pushdown;
    lexical.is_none_or(|index| declared(index.descriptor()))
        && filename.is_none_or(|index| declared(index.descriptor()))
        && vector.is_none_or(|index| declared(index.descriptor()))
}

/// Post-filter hydrated candidates at document scope when the lexical backend
/// does not provide native Boolean file-set resolution (ADR-0055, SPEC-0010-R61).
fn retain_boolean_matches(
    expr: &seeky_core::BooleanExpr,
    candidates: &mut Vec<(ChunkContext, f64)>,
) {
    let mut by_doc: HashMap<&str, Vec<&str>> = HashMap::new();
    for (context, _) in candidates.iter() {
        by_doc
            .entry(context.doc_id.as_str())
            .or_default()
            .push(context.text.as_str());
    }
    let passing: HashSet<String> = by_doc
        .into_iter()
        .filter(|(_, texts)| query::boolean::matches_document(expr, texts))
        .map(|(doc_id, _)| doc_id.to_string())
        .collect();
    candidates.retain(|(context, _)| passing.contains(&context.doc_id));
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

/// The inline filter of the query in the pipeline's resolved shape (R17). The
/// store resolves the folder chains with the other predicates.
fn inline_filter(analysis: &seeky_core::QueryAnalysis) -> Option<ResolvedFilter> {
    let filter = analysis.filters.as_ref()?;
    Some(ResolvedFilter {
        extensions: filter.extensions.clone(),
        modified_after_ns: filter.modified_after_ns,
        modified_before_ns: filter.modified_before_ns,
        folder_chains: filter.folders.clone(),
        ..ResolvedFilter::default()
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::SearchParameters;
    use crate::progressive::{EmissionObserver, EmissionPayload, ProgressiveOptions};
    use crate::query::QueryEnvironment;
    use crate::rerank::RerankWiring;
    use crate::retrieve::{FirstStage, IndexState};
    use crate::snippet::SnippetWiring;
    use seeky_core::{
        BackendDescriptor, ChunkContext, DedupeHydration, DocumentDigest, Emission, FileId,
        FilenameIndex, FilenameQuery, FilterSupport, Hydration, IndexError, IndexKind,
        LexicalAnswer, LexicalIndex, LexicalQuery, Modality, NameAnswer, NameHit, PassageDigest,
        PassageId, RankingConfig, Scored, StoreError, UnitFilter, UnitRef,
    };
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn descriptor(kind: IndexKind) -> BackendDescriptor {
        BackendDescriptor {
            kind,
            backend: "fake",
            backend_version: 1,
            build_key: "bk".into(),
            supports_pushdown: false,
        }
    }

    fn context(id: i64) -> ChunkContext {
        ChunkContext {
            unit: UnitRef::Passage(PassageId(id)),
            doc_id: "doc-1".into(),
            title: "doc".into(),
            path: "C:/corpus/doc.txt".into(),
            ext: "txt".into(),
            text: format!("alpha passage {id}"),
            page: None,
            start: 0,
            end: 8,
            size: 64,
            modified_ns: 1_000,
            modality: Modality::Text,
            partial: false,
            partial_reason: None,
            locator: None,
            doc_context: None,
        }
    }

    /// Records how many times each passage id reached `hydrate`.
    #[derive(Default)]
    struct CountingHydration {
        calls: Mutex<HashMap<i64, usize>>,
    }

    impl CountingHydration {
        /// Every id that was hydrated more than once.
        fn repeated(&self) -> Vec<i64> {
            let calls = self.calls.lock().unwrap();
            let mut repeated: Vec<i64> = calls
                .iter()
                .filter(|(_, count)| **count > 1)
                .map(|(id, _)| *id)
                .collect();
            repeated.sort_unstable();
            repeated
        }

        fn hydrated_ids(&self) -> usize {
            self.calls.lock().unwrap().len()
        }
    }

    impl Hydration for CountingHydration {
        fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
            let mut calls = self.calls.lock().unwrap();
            for id in ids {
                *calls.entry(id.0).or_insert(0) += 1;
            }
            Ok(ids.iter().map(|id| context(id.0)).collect())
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

    impl DedupeHydration for CountingHydration {
        fn passage_digests(
            &self,
            _passages: &[PassageId],
        ) -> Result<Vec<PassageDigest>, StoreError> {
            Ok(Vec::new())
        }

        fn document_digests(
            &self,
            _documents: &[String],
        ) -> Result<Vec<DocumentDigest>, StoreError> {
            Ok(Vec::new())
        }

        fn passage_document_frequencies(
            &self,
            _hashes: &[[u8; 32]],
        ) -> Result<Vec<([u8; 32], u32)>, StoreError> {
            Ok(Vec::new())
        }

        fn passage_vectors(
            &self,
            _passages: &[PassageId],
        ) -> Result<Vec<(PassageId, Vec<f32>)>, StoreError> {
            Ok(Vec::new())
        }
    }

    /// Passages 1..=8 in descending score order.
    struct FakeLexical {
        descriptor: BackendDescriptor,
    }

    impl LexicalIndex for FakeLexical {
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
                passages: (1..=8)
                    .map(|id| Scored {
                        unit: PassageId(id),
                        score: 10.0 - id as f32,
                    })
                    .collect(),
                by_start: Vec::new(),
                evidence: None,
            })
        }
    }

    /// Files 1 and 2, mapping to passages 9 and 10.
    struct FakeFilename {
        descriptor: BackendDescriptor,
    }

    impl FilenameIndex for FakeFilename {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &FilenameQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<NameAnswer, IndexError> {
            Ok([(2, 2.0), (1, 1.5)]
                .into_iter()
                .map(|(file, score)| NameHit {
                    file: FileId(file),
                    unit: UnitRef::Passage(PassageId(file + 8)),
                    score,
                    every_word: false,
                })
                .collect::<Vec<_>>()
                .into())
        }
    }

    #[derive(Default)]
    struct Collector {
        emissions: Vec<Emission>,
        stages: Vec<(Emission, Vec<seeky_core::StageTiming>)>,
    }

    impl EmissionObserver for Collector {
        fn emit(&mut self, payload: EmissionPayload) -> bool {
            self.emissions.push(payload.emission);
            self.stages.push((payload.emission, payload.stages));
            true
        }
    }

    /// The fixture of `progressive_pass_hydrates_each_passage_id_at_most_once`
    /// with telemetry on: one Instant emission over ten passages, no dense
    /// channel.
    fn progressive_telemetry_run() -> (Collector, super::RankingOutcome) {
        let hydration = CountingHydration::default();
        let lexical = FakeLexical {
            descriptor: descriptor(IndexKind::Lexical),
        };
        let filename = FakeFilename {
            descriptor: descriptor(IndexKind::Filename),
        };
        let ranking = RankingConfig::default();
        let params = SearchParameters {
            query: "alpha",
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
            hydration: &hydration,
            dedupe_hydration: Some(&hydration),
            telemetry: true,
        };
        let environment = QueryEnvironment {
            now_ns: None,
            utc_offset_minutes: 0,
            extensions: &[],
            folders: None,
        };
        let mut observer = Collector::default();
        let mut dense = crate::progressive::NoDenseQuery;
        let mut options = ProgressiveOptions {
            observer: &mut observer,
            dense: &mut dense,
            stop_after: None,
            started: std::time::Instant::now(),
            handoff: None,
        };
        let outcome = crate::progressive::search_progressive(
            &params,
            &ranking,
            None,
            &environment,
            &RerankWiring::none(),
            &SnippetWiring::none(),
            &mut options,
        )
        .expect("progressive pass");
        (observer, outcome)
    }

    /// SPEC-0002 §10.4.4, S3.2: the progressive telemetry of a phase that
    /// hydrates carries a `hydrate` row with its duration and counts, and the
    /// pass's results are unchanged by it.
    #[test]
    fn progressive_telemetry_reports_a_hydrate_stage() {
        let (observer, outcome) = progressive_telemetry_run();
        let instant_rows = observer
            .stages
            .iter()
            .find(|(emission, _)| *emission == Emission::Instant)
            .map(|(_, rows)| rows)
            .expect("an Instant emission");
        let hydrate = instant_rows
            .iter()
            .find(|timing| timing.stage == seeky_core::SearchStage::Hydrate)
            .expect("the Instant telemetry has a hydrate row");
        assert_eq!(hydrate.items_in, Some(10), "ten passages requested");
        assert_eq!(hydrate.items_out, Some(10), "ten contexts hydrated");
        // The pipeline's other Instant stages are still reported, in canonical
        // order, so the bench reads one flat breakdown per emission.
        let names: Vec<seeky_core::SearchStage> =
            instant_rows.iter().map(|timing| timing.stage).collect();
        assert!(
            names.contains(&seeky_core::SearchStage::Lexical)
                && names.contains(&seeky_core::SearchStage::Filename)
                && names.contains(&seeky_core::SearchStage::Document),
            "the Instant breakdown keeps its other stages: {names:?}"
        );
        // The row is one observation of the phase, not one per passage.
        assert_eq!(
            instant_rows
                .iter()
                .filter(|timing| timing.stage == seeky_core::SearchStage::Hydrate)
                .count(),
            1
        );
        assert!(!outcome.hits.is_empty());
    }

    /// SPEC-0002-R31, S3.2: one progressive pass hydrates and decompresses each
    /// passage once. The Instant emission's contexts are carried into the
    /// Hybrid stage, which therefore hydrates only what Instant did not.
    #[test]
    fn progressive_pass_hydrates_each_passage_id_at_most_once() {
        let hydration = CountingHydration::default();
        let lexical = FakeLexical {
            descriptor: descriptor(IndexKind::Lexical),
        };
        let filename = FakeFilename {
            descriptor: descriptor(IndexKind::Filename),
        };
        let ranking = RankingConfig::default();
        let params = SearchParameters {
            query: "alpha",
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
            hydration: &hydration,
            dedupe_hydration: Some(&hydration),
            telemetry: false,
        };
        let environment = QueryEnvironment {
            now_ns: None,
            utc_offset_minutes: 0,
            extensions: &[],
            folders: None,
        };
        let mut observer = Collector::default();
        let mut dense = crate::progressive::NoDenseQuery;
        let mut options = ProgressiveOptions {
            observer: &mut observer,
            dense: &mut dense,
            stop_after: None,
            started: std::time::Instant::now(),
            handoff: None,
        };
        let outcome = crate::progressive::search_progressive(
            &params,
            &ranking,
            None,
            &environment,
            &RerankWiring::none(),
            &SnippetWiring::none(),
            &mut options,
        )
        .expect("progressive pass");
        assert!(
            observer
                .emissions
                .starts_with(&[Emission::Instant, Emission::Hybrid]),
            "the pass emits Instant then Hybrid: {:?}",
            observer.emissions
        );
        assert!(
            !outcome.hits.is_empty(),
            "the fixture produces hits to hydrate"
        );
        assert_eq!(
            hydration.repeated(),
            Vec::<i64>::new(),
            "no passage id is hydrated twice in one pass"
        );
        // Ten candidates exist (eight lexical, two filename), all of them
        // hydrated exactly once, with no second pass over the fused pool.
        assert_eq!(hydration.hydrated_ids(), 10);
    }
}
