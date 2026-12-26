//! Dense retrieval inside one embedding space (SPEC-0010 §4.1, SPEC-0006 §4.4).
//!
//! The retriever owns one within-ranking length calibration (SPEC-0010-R35,
//! WP-4.6): when `length.dense_min_tokens` is set, each passage candidate's raw
//! dense score is multiplied by the bucket factor of its token count *before*
//! the ranking fusion consumes is formed, so the calibration can change the
//! dense rank order. Because it stays inside this ranking, fusion still sees
//! only ranks (R41). Visual units are never rescaled: the rule is a text
//! length rule, not a cross-modal one (R35).

use crate::RankingError;
use crate::document::length as length_rule;
use seeky_core::{
    Hydration, IndexError, LengthConfig, PassageId, QueryVector, Scored, UnitFilter, UnitRef,
    VectorIndex,
};
use std::collections::{BTreeMap, BTreeSet};

/// Run the dense retriever.
///
/// A depth of zero or a missing query vector means the retriever is disabled and
/// is not called (R3). The v1 behavior of degrading to lexical search when the
/// query vector does not fit the active space or instance is kept: those typed
/// index failures produce an empty ranking instead of an error (SPEC-0006-R24).
///
/// With `length.dense_min_tokens` set, the returned ranking is re-formed from
/// the calibrated scores: score descending, then unit ID ascending, truncated to
/// `depth`. The token evidence comes from one hydration call over the returned
/// candidates, made only when the rule is enabled; a passage the seam does not
/// return keeps its raw score rather than guessing a bucket. The backend has
/// already applied its own `depth` limit, so the calibration reorders the
/// returned pool; it cannot promote a candidate the backend dropped.
///
/// # Errors
///
/// Any other typed index failure, [`RankingError::NonFiniteScore`] when the
/// backend returns a non-finite score or a correction would produce one (R39),
/// or a typed store failure from the calibration's hydration.
pub fn retrieve(
    index: Option<&dyn VectorIndex>,
    query_vector: Option<&[f32]>,
    depth: usize,
    unit_filter: UnitFilter<'_>,
    hydration: &dyn Hydration,
    length: &LengthConfig,
) -> Result<Vec<Scored<UnitRef>>, RankingError> {
    if depth == 0 {
        return Ok(Vec::new());
    }
    let (Some(values), Some(index)) = (query_vector, index) else {
        return Ok(Vec::new());
    };
    let hits = scan(index, values, depth, unit_filter, length)?;
    calibrate(hits, depth, hydration, length)
}

/// The search of the vectors alone, without the calibration. It reads nothing
/// but the index, so a pass can run it on the thread of the embedding
/// (SPEC-0002-R82).
///
/// # Errors
///
/// As [`retrieve`].
pub fn scan(
    index: &dyn VectorIndex,
    values: &[f32],
    depth: usize,
    unit_filter: UnitFilter<'_>,
    length: &LengthConfig,
) -> Result<Vec<Scored<UnitRef>>, RankingError> {
    let _span = tracing::info_span!(
        "search.dense",
        limit = depth,
        calibrated = length.dense_min_tokens.is_some()
    )
    .entered();
    let query = QueryVector {
        space_key: index.space().space_key.as_str(),
        values,
    };
    let hits = match index.search(&query, unit_filter, depth) {
        Ok(hits) => {
            for hit in &hits {
                if !hit.score.is_finite() {
                    return Err(RankingError::NonFiniteScore { retriever: "dense" });
                }
            }
            hits
        }
        Err(
            IndexError::DimensionMismatch { .. }
            | IndexError::NonFiniteVector
            | IndexError::SpaceMismatch,
        ) => return Ok(Vec::new()),
        Err(error) => return Err(RankingError::Index(error)),
    };
    Ok(hits)
}

/// The calibration of [`retrieve`] on what [`scan`] found.
///
/// # Errors
///
/// As [`retrieve`].
pub fn calibrate(
    hits: Vec<Scored<UnitRef>>,
    depth: usize,
    hydration: &dyn Hydration,
    length: &LengthConfig,
) -> Result<Vec<Scored<UnitRef>>, RankingError> {
    if length.dense_min_tokens.is_none() {
        return Ok(hits);
    }
    let tokens = token_evidence(hydration, &hits)?;
    let mut calibrated = Vec::with_capacity(hits.len());
    for hit in hits {
        let score = match tokens.get(&hit.unit) {
            Some(tokens) => length_rule::dense_calibrate(f64::from(hit.score), *tokens, length)?,
            // No token evidence (a visual unit, or a passage the seam did not
            // return) is not a zero-token bucket: the score stays raw.
            _ => f64::from(hit.score),
        };
        // The retriever's contract is `f32`; R39 keeps every correction finite.
        let score = score as f32;
        if !score.is_finite() {
            return Err(RankingError::NonFiniteScore { retriever: "dense" });
        }
        calibrated.push(Scored {
            unit: hit.unit,
            score,
        });
    }
    calibrated.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.unit.cmp(&right.unit))
    });
    calibrated.truncate(depth);
    Ok(calibrated)
}

/// Token count of every passage candidate the backend returned.
fn token_evidence(
    hydration: &dyn Hydration,
    hits: &[Scored<UnitRef>],
) -> Result<BTreeMap<UnitRef, usize>, RankingError> {
    let ids: Vec<PassageId> = hits
        .iter()
        .filter_map(|hit| hit.unit.passage())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let contexts = hydration.hydrate(&ids).map_err(RankingError::Store)?;
    Ok(contexts
        .into_iter()
        .map(|context| (context.unit, length_rule::tokens(&context.text)))
        .collect())
}
