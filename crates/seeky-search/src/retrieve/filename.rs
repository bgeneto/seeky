//! Filename/path retrieval (SPEC-0010 §4.1, SPEC-0006 §4.4).

use crate::RankingError;
use seeky_core::{
    FilenameIndex, FilenameQuery, FilenameScoring, NameAnswer, QueryAnalysis, UnitFilter,
};

/// The query as the filename index gets it. `codes_first` is that of
/// [`FilenameQuery`].
#[must_use]
pub fn names_query(
    analysis: &QueryAnalysis,
    scoring: FilenameScoring,
    codes_first: bool,
) -> FilenameQuery {
    FilenameQuery {
        text: analysis.normalized.clone(),
        concepts: analysis.concepts.clone(),
        scoring,
        codes_first,
    }
}

/// Run the filename index only, keeping the backend's answer as it is.
///
/// A depth of zero means the retriever is disabled and is not called (R3).
///
/// # Errors
///
/// A typed index failure, or [`RankingError::NonFiniteScore`] when the backend
/// returns a non-finite score.
pub fn search(
    index: Option<&dyn FilenameIndex>,
    analysis: &QueryAnalysis,
    depth: usize,
    scoring: FilenameScoring,
    codes_first: bool,
    unit_filter: UnitFilter<'_>,
) -> Result<NameAnswer, RankingError> {
    if depth == 0 {
        return Ok(NameAnswer::default());
    }
    let Some(index) = index else {
        return Ok(NameAnswer::default());
    };
    let _span = tracing::info_span!("search.filename", limit = depth).entered();
    let answer = index
        .search(
            &names_query(analysis, scoring, codes_first),
            unit_filter,
            depth,
        )
        .map_err(RankingError::Index)?;
    for hit in &answer.files {
        if !hit.score.is_finite() {
            return Err(RankingError::NonFiniteScore {
                retriever: "filename",
            });
        }
    }
    Ok(answer)
}
