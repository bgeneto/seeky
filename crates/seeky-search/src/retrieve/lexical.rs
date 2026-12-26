//! Lexical (BM25) retrieval (SPEC-0010 §4.1, SPEC-0006 §4.4).

use crate::RankingError;
use crate::query;
use seeky_core::{
    Bm25Parameters, IdentifierContext, LengthConfig, LexicalIndex, LexicalQuery, PassageId,
    QueryAnalysis, Scored, UnitFilter,
};

/// Run the lexical retriever.
///
/// At most `depth` passages. A depth of zero means the retriever is disabled and
/// is not called (SPEC-0010-R3). The backend text is the identifier-aware form
/// of [`query::lexical_query_for_mode`]: an identifier-bearing query requires its
/// exact identifier tokens instead of listing them as optional terms (R15).
///
/// The configured BM25 pair reaches the backend with the query (SPEC-0010-R34):
/// the as-built pair keeps the stock `search` path byte-for-byte, and any other
/// pair goes through [`LexicalIndex::search_with_bm25`], where a backend that
/// cannot honor it fails typed instead of substituting its own constants.
///
/// # Errors
///
/// A typed index failure, or [`RankingError::NonFiniteScore`] when the backend
/// returns a non-finite score.
pub fn retrieve(
    index: Option<&dyn LexicalIndex>,
    analysis: &QueryAnalysis,
    depth: usize,
    identifier_context: IdentifierContext,
    unit_filter: UnitFilter<'_>,
    length: &LengthConfig,
) -> Result<Vec<Scored<PassageId>>, RankingError> {
    if depth == 0 {
        return Ok(Vec::new());
    }
    let Some(index) = index else {
        return Ok(Vec::new());
    };
    let Some(text) = query::lexical_query_for_mode(analysis, identifier_context) else {
        return Ok(Vec::new());
    };
    let _span = tracing::info_span!("search.lexical", limit = depth).entered();
    let bm25 = Bm25Parameters {
        k1: length.bm25_k1,
        b: length.bm25_b,
    };
    let query = LexicalQuery { text };
    let hits = if bm25.is_default() {
        index.search(&query, unit_filter, depth)
    } else {
        index.search_with_bm25(&query, Some(bm25), unit_filter, depth)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::QueryEnvironment;
    use seeky_core::{BackendDescriptor, IndexError, IndexKind, QueryConfig};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A backend that records which BM25 path the retriever took (R34).
    struct RecordingLexical {
        descriptor: BackendDescriptor,
        pairs: Mutex<Vec<Option<Bm25Parameters>>>,
        stock_calls: AtomicUsize,
    }

    impl RecordingLexical {
        fn new() -> Self {
            Self {
                descriptor: BackendDescriptor {
                    kind: IndexKind::Lexical,
                    backend: "recording",
                    backend_version: 1,
                    build_key: "bk".into(),
                    supports_pushdown: true,
                },
                pairs: Mutex::new(Vec::new()),
                stock_calls: AtomicUsize::new(0),
            }
        }
    }

    impl LexicalIndex for RecordingLexical {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            _query: &LexicalQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<Vec<Scored<PassageId>>, IndexError> {
            self.stock_calls.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        }

        fn search_with_bm25(
            &self,
            _query: &LexicalQuery,
            bm25: Option<Bm25Parameters>,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<Vec<Scored<PassageId>>, IndexError> {
            self.pairs.lock().unwrap().push(bm25);
            Ok(Vec::new())
        }
    }

    fn analysis() -> QueryAnalysis {
        let environment = QueryEnvironment {
            now_ns: None,
            utc_offset_minutes: 0,
            extensions: &[],
            folders: None,
        };
        crate::query::analyze("renewal", &QueryConfig::default(), &environment)
    }

    // SPEC-0010-R34: the configured k1/b reach the lexical query, and the
    // as-built pair keeps the stock backend path.
    #[test]
    fn bm25_parameters_reach_the_lexical_query() {
        let index = RecordingLexical::new();
        let configured = LengthConfig {
            bm25_k1: 0.9,
            bm25_b: 0.4,
            ..LengthConfig::default()
        };
        retrieve(
            Some(&index),
            &analysis(),
            10,
            IdentifierContext::Required,
            UnitFilter::All,
            &configured,
        )
        .expect("retrieve");
        assert_eq!(
            index.pairs.lock().unwrap().as_slice(),
            &[Some(Bm25Parameters { k1: 0.9, b: 0.4 })],
            "the configured pair is carried with the query"
        );
        assert_eq!(
            index.stock_calls.load(Ordering::SeqCst),
            0,
            "a non-default pair never takes the stock path"
        );

        let as_built = RecordingLexical::new();
        retrieve(
            Some(&as_built),
            &analysis(),
            10,
            IdentifierContext::Required,
            UnitFilter::All,
            &LengthConfig::default(),
        )
        .expect("retrieve");
        assert!(as_built.pairs.lock().unwrap().is_empty());
        assert_eq!(
            as_built.stock_calls.load(Ordering::SeqCst),
            1,
            "the as-built pair keeps FTS5's own scorer"
        );
    }
}
