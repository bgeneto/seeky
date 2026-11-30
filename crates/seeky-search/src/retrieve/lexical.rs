//! Lexical (BM25) retrieval (SPEC-0010 §4.1, SPEC-0006 §4.4).

use crate::RankingError;
use crate::query;
use seeky_core::{LexicalIndex, LexicalQuery, PassageId, QueryAnalysis, Scored, UnitFilter};

/// Run the lexical retriever.
///
/// At most `depth` passages. A depth of zero means the retriever is disabled and
/// is not called (SPEC-0010-R3). The backend text is the identifier-aware form
/// of [`query::lexical_query_for`]: an identifier-bearing query requires its
/// exact identifier tokens instead of listing them as optional terms (R15).
///
/// # Errors
///
/// A typed index failure, or [`RankingError::NonFiniteScore`] when the backend
/// returns a non-finite score.
pub fn retrieve(
    index: Option<&dyn LexicalIndex>,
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
    let Some(text) = query::lexical_query_for(analysis) else {
        return Ok(Vec::new());
    };
    let _span = tracing::info_span!("search.lexical", limit = depth).entered();
    let hits = index
        .search(&LexicalQuery { text }, unit_filter, depth)
        .map_err(RankingError::Index)?;
    for hit in &hits {
        if !hit.score.is_finite() {
            return Err(RankingError::NonFiniteScore {
                retriever: "lexical",
            });
        }
    }
    Ok(hits)
}
