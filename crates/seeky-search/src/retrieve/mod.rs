//! Retrieval orchestration over the SPEC-0006 traits (SPEC-0010 §4.1).
//!
//! The stage is a pure function of the snapshot's backends, the analysis, and
//! the configured depths. It never reads SQLite, a model, or the clock except to
//! stamp its own duration, and it polls cancellation between retriever calls
//! (R11).

pub mod dense;
pub mod filename;
pub mod lexical;

use crate::RankingError;
use seeky_core::{
    CancelToken, ChannelId, Modality, PassageId, RankingCandidateDepths, RankingTag, RetrieverKind,
    UnitRef,
};
use std::time::Instant;

/// The first-stage backends of one read snapshot (SPEC-0006 §4.4).
///
/// A missing component is `None`: the channel is absent from the generation, not
/// failing. `seeky-search` never names a store type for retrieval (R20).
#[derive(Clone, Copy)]
pub struct FirstStage<'a> {
    /// Lexical backend.
    pub lexical: Option<&'a dyn seeky_core::LexicalIndex>,
    /// Filename backend.
    pub filename: Option<&'a dyn seeky_core::FilenameIndex>,
    /// Dense backend of the query vector's modality.
    pub vector: Option<&'a dyn seeky_core::VectorIndex>,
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
    /// Lexical passages, in backend rank order.
    pub lexical: Vec<PassageId>,
    /// Dense passages, in backend rank order.
    pub dense: Vec<PassageId>,
    /// Filename passages (ordinal-0 of each file hit), in backend rank order.
    pub filename: Vec<PassageId>,
    /// True when an enabled retriever returned exactly its requested depth.
    pub candidate_cap_reached: bool,
    /// Stage durations for the v1.1 telemetry records.
    pub timings: RetrievalTimings,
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
    /// Hydration seam the filename retriever needs for ordinal-0 passages.
    pub hydration: &'a dyn seeky_core::Hydration,
    /// Unit restriction derived from the request filter.
    pub unit_filter: seeky_core::UnitFilter<'a>,
}

/// Run the retrievers in their v1 order and build the ranked lists to fuse.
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
    let started = Instant::now();
    let lexical = lexical::retrieve(
        request.first_stage.lexical,
        request.analysis,
        request.depths.lexical,
        request.unit_filter,
    )?;
    let lexical_ns = elapsed_ns(started);

    poll(cancel)?;
    let started = Instant::now();
    let dense_ran = request.query_vector.is_some();
    let dense = dense::retrieve(
        request.first_stage.vector,
        request.query_vector,
        request.depths.dense,
        request.unit_filter,
    )?;
    let dense_ns = dense_ran.then(|| elapsed_ns(started));

    poll(cancel)?;
    let started = Instant::now();
    let filename = filename::retrieve(
        request.first_stage.filename,
        request.hydration,
        request.analysis,
        request.depths.filename,
        request.unit_filter,
    )?;
    let filename_ns = elapsed_ns(started);
    poll(cancel)?;

    let lexical_ids = lexical.iter().map(|hit| hit.unit).collect::<Vec<_>>();
    // A visual unit is not a passage; the v1 text pipeline drops it here and
    // keeps its ranking for later phases (ADR-0023).
    let dense_ids = dense
        .iter()
        .filter_map(|hit| match hit.unit {
            UnitRef::Passage(id) => Some(id),
            UnitRef::Visual(_) => None,
        })
        .collect::<Vec<_>>();
    let filename_ids = filename.iter().map(|hit| hit.unit).collect::<Vec<_>>();
    let candidate_cap_reached = cap_reached(
        &request.depths,
        request.query_vector,
        lexical.len(),
        dense.len(),
        filename.len(),
    );

    let rankings = vec![
        FusionRanking::text(RetrieverKind::Filename, &filename),
        FusionRanking::text(RetrieverKind::Lexical, &lexical),
        FusionRanking {
            tag: RankingTag {
                retriever: RetrieverKind::Dense,
                channel: ChannelId::text(),
                modality: Modality::Text,
            },
            units: dense.iter().map(|hit| hit.unit).collect(),
            scores: dense.iter().map(|hit| hit.score).collect(),
        },
    ];

    Ok(Retrieval {
        rankings,
        lexical: lexical_ids,
        dense: dense_ids,
        filename: filename_ids,
        candidate_cap_reached,
        timings: RetrievalTimings {
            lexical_ns,
            dense_ns,
            filename_ns,
        },
    })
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
