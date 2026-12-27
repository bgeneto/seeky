//! Progressive emission seam (SPEC-0002 §10.2, v2).
//!
//! The engine drives a session through this seam: the pass calls the observer
//! once per emission with the complete list of that emission, in the order of
//! SPEC-0010 §5.1, and the engine turns each payload into a `SearchUpdate`.
//! The seam is crate-internal to the workspace (the signature is not
//! normative); what is normative is the emission order, the stage sets, and the
//! equality of the final emission with the blocking pass (SPEC-0002-R37), which
//! hold because the same pipeline body produces both.
//!
//! The dense query is supplied lazily: the pass asks for it on a thread of its
//! own, beside the first searches, so `Instant` never waits for a model
//! (SPEC-0002-R28, R82, gate S1).

use crate::RankingOutcome;
use crate::pipeline::{SearchParameters, search_with_ranking_progressive_in};
use crate::query::QueryEnvironment;
use crate::rerank::RerankWiring;
use crate::snippet::SnippetWiring;
use seeky_core::{
    CancelToken, DepthReport, Emission, FilterReport, Mark, QueryEmbeddingTiming, RankingConfig,
    RankingEvent, Reasons, SearchHit, SearchStage, Snippet, StageTiming,
};
use std::time::Instant;

/// One emission as the session receives it, before the engine wraps it in the
/// v1 response shape and its session metadata.
#[derive(Clone, Debug)]
pub struct EmissionPayload {
    /// Emission point of this update.
    pub emission: Emission,
    /// True exactly when this is the last update the pass will emit.
    pub is_final: bool,
    /// The complete ordered list of this emission, in the v1 hit shape.
    pub hits: Vec<SearchHit>,
    /// The structured snippet of each hit, aligned 1:1; `None` without one.
    pub snippets: Vec<Option<Snippet>>,
    /// The words to mark in the texts of these hits (SPEC-0002-R76).
    pub marks: Vec<Mark>,
    /// The words of the query and why each hit is there (SPEC-0002-R79).
    pub reasons: Reasons,
    /// The stages of this emission, canonical order, plus degraded signals.
    pub events: Vec<RankingEvent>,
    /// Depth diagnostics of this emission.
    pub depth: DepthReport,
    /// Filter diagnostics of this emission when a filter was requested.
    pub filter: Option<FilterReport>,
    /// Stage timings executed in this emission; empty unless telemetry asked.
    pub stages: Vec<StageTiming>,
    /// Whether the dense channel participated in this emission.
    pub semantic_used: bool,
    /// Query-embedding timing when telemetry asked and the channel ran.
    pub query_embedding: Option<QueryEmbeddingTiming>,
}

/// Consumer of the emission stream.
///
/// Returning `false` stops the pass: the engine has already made the session
/// terminal (cancelled or superseded) and no further update can be delivered.
pub trait EmissionObserver {
    /// Receive one emission; `false` means "stop producing".
    fn emit(&mut self, payload: EmissionPayload) -> bool;
}

/// The query embedding of one pass.
#[derive(Clone, Debug)]
pub struct DenseQuery {
    /// The unit-length query vector.
    pub vector: Vec<f32>,
    /// Timing and provenance of the embedding, for telemetry.
    pub timing: Option<QueryEmbeddingTiming>,
    /// The usual difference of the cosines of the model that made the vector.
    pub usual_difference: Option<f64>,
}

/// Lazy source of the dense query vector.
///
/// `None` is the v1 degradation path: the dense channel is absent and the pass
/// continues with filename and lexical results (SPEC-0002-R35). The pass asks
/// from another thread (SPEC-0002-R82), at most once.
pub trait DenseQuerySource: Send {
    /// Produce the query vector, or `None` when no model can serve it.
    fn dense_query(&mut self) -> Option<DenseQuery>;
}

/// A source that never offers a vector; the lexical-only path.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoDenseQuery;

impl DenseQuerySource for NoDenseQuery {
    fn dense_query(&mut self) -> Option<DenseQuery> {
        None
    }
}

/// Receives the `Refined` state of a pass that ends at that emission.
///
/// Two-tier live search keeps at most one such state and runs only the
/// reranked stage over it when the full pass for the same normalized request
/// arrives (SPEC-0002-R28). The state owns computed data only, so retaining it
/// holds no lock, lease, or read transaction (R31), and its key is a digest of
/// the request — never the plaintext query (R44).
pub trait RefinedHandoffSink {
    /// Take one pass's `Refined` state.
    fn publish(&mut self, state: crate::pipeline::RefinedState);
}

/// Everything one progressive pass needs beyond [`SearchParameters`].
pub struct ProgressiveOptions<'a> {
    /// Where each emission goes.
    pub observer: &'a mut dyn EmissionObserver,
    /// Lazy dense-query provider.
    pub dense: &'a mut dyn DenseQuerySource,
    /// Only lowers the class budget of the query (SPEC-0002-R28).
    pub stop_after: Option<Emission>,
    /// When the request of this pass began. The S6 time of the reranker counts
    /// from it (SPEC-0010-R44).
    pub started: Instant,
    /// Where a pass that ends at `Refined` publishes its state, when the caller
    /// keeps one for a later reranked-only pass (SPEC-0002-R28).
    pub handoff: Option<&'a mut dyn RefinedHandoffSink>,
}

/// Run one progressive ranking pass.
///
/// The returned outcome is the pass's own final diagnostics; the emitted
/// payloads are the caller's stream. The final emitted list equals the
/// blocking pass over the same inputs and no `stop_after` cap
/// (SPEC-0002-R37).
///
/// # Errors
///
/// As [`crate::search_with_ranking`]: a typed configuration, index, store, or
/// snippet failure, and [`crate::RankingError::Cancelled`] when the pass was
/// cancelled at a stage boundary or the observer asked to stop.
pub fn search_progressive(
    params: &SearchParameters<'_>,
    ranking: &RankingConfig,
    cancel: Option<&CancelToken>,
    environment: &QueryEnvironment<'_>,
    wiring: &RerankWiring<'_>,
    snippet_wiring: &SnippetWiring<'_>,
    options: &mut ProgressiveOptions<'_>,
) -> Result<RankingOutcome, crate::RankingError> {
    search_with_ranking_progressive_in(
        params,
        ranking,
        cancel,
        environment,
        wiring,
        snippet_wiring,
        options,
    )
}

/// Per-emission stage log (SPEC-0002 §10.4.4).
///
/// In progressive mode one record per emission keeps the telemetry of each
/// update to the stages that emission executed; the blocking path keeps one
/// flat list in canonical order, exactly as v1.1 reported it.
#[derive(Clone)]
pub(crate) struct StageLog {
    enabled: bool,
    progressive: bool,
    flat: Vec<StageTiming>,
    by_emission: [Vec<StageTiming>; 4],
}

impl StageLog {
    pub(crate) fn new(enabled: bool, progressive: bool) -> Self {
        Self {
            enabled,
            progressive,
            flat: Vec::new(),
            by_emission: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        }
    }

    pub(crate) fn record(
        &mut self,
        emission: Emission,
        stage: SearchStage,
        duration_ns: u64,
        items_in: Option<usize>,
        items_out: usize,
    ) {
        if !self.enabled {
            return;
        }
        let timing = StageTiming {
            stage,
            duration_ns,
            items_in: items_in.map(|value| value as u64),
            items_out: Some(items_out as u64),
        };
        if self.progressive {
            self.by_emission[emission as usize].push(timing);
        } else {
            self.flat.push(timing);
        }
    }

    /// The telemetry of one emission, in canonical stage order.
    pub(crate) fn take(&mut self, emission: Emission) -> Vec<StageTiming> {
        if !self.progressive {
            return Vec::new();
        }
        let mut stages = std::mem::take(&mut self.by_emission[emission as usize]);
        stages.sort_by_key(|timing| timing.stage as u8);
        self.flat.extend(stages.iter().copied());
        stages
    }

    /// The pass's telemetry as one canonical list.
    pub(crate) fn finish(mut self) -> Vec<StageTiming> {
        self.flat.sort_by_key(|timing| timing.stage as u8);
        self.flat
    }
}

/// The class budget lowered by `stop_after` (SPEC-0002-R28).
///
/// A caller can only cut work short: `stop_after = Reranked` is the full class
/// budget, and a lower value lowers the reachable emission. The reranked
/// emission needs `Refined` reachable, so `stop_after = Refined` forbids it.
pub(crate) fn effective_budget(
    budget: seeky_core::StageBudget,
    stop_after: Option<Emission>,
) -> seeky_core::StageBudget {
    let Some(stop_after) = stop_after else {
        return budget;
    };
    let (max_stage, rerank_allowed) = match stop_after {
        Emission::Instant => (seeky_core::MaxStage::Instant, false),
        Emission::Hybrid => (seeky_core::MaxStage::Hybrid, false),
        Emission::Refined => (seeky_core::MaxStage::Refined, false),
        Emission::Reranked => (seeky_core::MaxStage::Refined, true),
    };
    seeky_core::StageBudget {
        max_stage: budget.max_stage.min(max_stage),
        rerank_allowed: budget.rerank_allowed && rerank_allowed,
    }
}
