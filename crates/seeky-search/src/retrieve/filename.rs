//! Filename/path retrieval (SPEC-0010 §4.1, SPEC-0006 §4.4).

use crate::RankingError;
use seeky_core::{
    FileId, FilenameIndex, FilenameQuery, Hydration, PassageId, QueryAnalysis, Scored, UnitFilter,
};

/// Run the filename retriever and map every file hit to its ordinal-0 passage
/// (SPEC-0006-R23), keeping the backend's order and score.
///
/// A depth of zero means the retriever is disabled and is not called (R3).
///
/// # Errors
///
/// A typed index or hydration failure, or [`RankingError::NonFiniteScore`] when
/// the backend returns a non-finite score.
pub fn retrieve(
    index: Option<&dyn FilenameIndex>,
    hydration: &dyn Hydration,
    analysis: &QueryAnalysis,
    depth: usize,
    unit_filter: UnitFilter<'_>,
) -> Result<Vec<Scored<PassageId>>, RankingError> {
    if depth == 0 {
        return Ok(Vec::new());
    }
    let Some(index) = index else {
        return Ok(Vec::new());
    };
    let _span = tracing::info_span!("search.filename", limit = depth).entered();
    let hits = index
        .search(
            &FilenameQuery {
                text: analysis.normalized.clone(),
            },
            unit_filter,
            depth,
        )
        .map_err(RankingError::Index)?;
    for hit in &hits {
        if !hit.score.is_finite() {
            return Err(RankingError::NonFiniteScore {
                retriever: "filename",
            });
        }
    }
    if hits.is_empty() {
        return Ok(Vec::new());
    }
    let files: Vec<FileId> = hits.iter().map(|hit| hit.unit).collect();
    let passages = hydration
        .ordinal_zero_passages(&files)
        .map_err(RankingError::Store)?;
    let mut mapped = Vec::with_capacity(passages.len());
    for (hit, passage) in hits.iter().zip(passages) {
        if let Some(passage) = passage {
            mapped.push(Scored {
                unit: passage,
                score: hit.score,
            });
        }
    }
    Ok(mapped)
}
