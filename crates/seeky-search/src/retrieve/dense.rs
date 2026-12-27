//! Dense retrieval inside one embedding space (SPEC-0010 §4.1, SPEC-0006 §4.4).

use crate::RankingError;
use seeky_core::{IndexError, QueryVector, Scored, UnitFilter, UnitRef, VectorIndex};

/// Run the dense retriever.
///
/// A depth of zero or a missing query vector means the retriever is disabled and
/// is not called (R3). The v1 behavior of degrading to lexical search when the
/// query vector does not fit the active space or instance is kept: those typed
/// index failures produce an empty ranking instead of an error (SPEC-0006-R24).
///
/// # Errors
///
/// Any other typed index failure, and [`RankingError::NonFiniteScore`] when the
/// backend returns a non-finite score.
pub fn retrieve(
    index: Option<&dyn VectorIndex>,
    query_vector: Option<&[f32]>,
    depth: usize,
    unit_filter: UnitFilter<'_>,
) -> Result<Vec<Scored<UnitRef>>, RankingError> {
    if depth == 0 {
        return Ok(Vec::new());
    }
    let (Some(values), Some(index)) = (query_vector, index) else {
        return Ok(Vec::new());
    };
    scan(index, values, depth, unit_filter)
}

/// The search of the vectors. It reads nothing but the index, so a pass can run
/// it on the thread of the embedding (SPEC-0002-R82).
///
/// # Errors
///
/// As [`retrieve`].
pub fn scan(
    index: &dyn VectorIndex,
    values: &[f32],
    depth: usize,
    unit_filter: UnitFilter<'_>,
) -> Result<Vec<Scored<UnitRef>>, RankingError> {
    let _span = tracing::info_span!("search.dense", limit = depth).entered();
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
