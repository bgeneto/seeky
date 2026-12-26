//! Lexical (BM25) retrieval (SPEC-0010 §4.1, SPEC-0006 §4.4).

use crate::RankingError;
use seeky_core::{
    Bm25Parameters, IdentifierContext, LengthConfig, LexicalAnswer, LexicalIndex, LexicalQuery,
    QueryAnalysis, UnitFilter,
};

/// The switches of [`LexicalQuery`] that do not come from the analysis.
#[derive(Clone, Copy, Debug, Default)]
pub struct LexicalModes {
    /// Passages with the codes of the query come first.
    pub codes_first: bool,
    /// No limit for common words, for a measurement (ADR-0070, ADR-0104).
    pub every_word: bool,
}

/// Run the lexical retriever.
///
/// At most `depth` passages. A depth of zero means the retriever is disabled and
/// is not called (SPEC-0010-R3), and neither is it for a query without a word.
/// The backend gets the concepts and function words of the analysis (ADR-0109),
/// the identifier context (R70), and the configured BM25 pair (R34).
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
    modes: LexicalModes,
    unit_filter: UnitFilter<'_>,
    length: &LengthConfig,
) -> Result<LexicalAnswer, RankingError> {
    let no_word = analysis.concepts.is_empty() && analysis.function_words.is_empty();
    let Some(index) = index.filter(|_| depth > 0 && !no_word) else {
        return Ok(LexicalAnswer::default());
    };
    let _span = tracing::info_span!("search.lexical", limit = depth).entered();
    let query = LexicalQuery {
        concepts: analysis.concepts.clone(),
        function_words: analysis.function_words.clone(),
        context: identifier_context,
        bm25: Bm25Parameters {
            k1: length.bm25_k1,
            b: length.bm25_b,
        },
        codes_first: modes.codes_first,
        every_word: modes.every_word,
    };
    let answer = index
        .search(&query, unit_filter, depth)
        .map_err(RankingError::Index)?;
    for hit in &answer.passages {
        if !hit.score.is_finite() {
            return Err(RankingError::NonFiniteScore {
                retriever: "lexical",
            });
        }
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::QueryEnvironment;
    use seeky_core::{BackendDescriptor, IndexError, IndexKind, QueryConfig};
    use std::sync::Mutex;

    /// A backend that records the queries the retriever sends (R34).
    struct RecordingLexical {
        descriptor: BackendDescriptor,
        queries: Mutex<Vec<LexicalQuery>>,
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
                queries: Mutex::new(Vec::new()),
            }
        }
    }

    impl LexicalIndex for RecordingLexical {
        fn descriptor(&self) -> &BackendDescriptor {
            &self.descriptor
        }

        fn search(
            &self,
            query: &LexicalQuery,
            _filter: UnitFilter<'_>,
            _limit: usize,
        ) -> Result<LexicalAnswer, IndexError> {
            self.queries.lock().unwrap().push(query.clone());
            Ok(LexicalAnswer::default())
        }
    }

    fn analysis() -> QueryAnalysis {
        let environment = QueryEnvironment {
            now_ns: None,
            utc_offset_minutes: 0,
            extensions: &[],
            folders: None,
        };
        crate::query::analyze("the renewal", &QueryConfig::default(), &environment)
    }

    // SPEC-0010-R34: the configured k1/b reach the lexical query, with the
    // words of the analysis.
    #[test]
    fn bm25_parameters_reach_the_lexical_query() {
        let index = RecordingLexical::new();
        let configured = LengthConfig {
            bm25_k1: 0.9,
            bm25_b: 0.4,
            ..LengthConfig::default()
        };
        for length in [configured, LengthConfig::default()] {
            retrieve(
                Some(&index),
                &analysis(),
                10,
                IdentifierContext::Dropped,
                LexicalModes::default(),
                UnitFilter::All,
                &length,
            )
            .expect("retrieve");
        }
        let queries = index.queries.lock().unwrap();
        assert_eq!(
            queries.iter().map(|query| query.bm25).collect::<Vec<_>>(),
            [
                Bm25Parameters { k1: 0.9, b: 0.4 },
                Bm25Parameters::FTS5_DEFAULT
            ]
        );
        let asked = analysis();
        assert_eq!(queries[0].concepts, asked.concepts);
        assert_eq!(queries[0].function_words, ["the"]);
        assert_eq!(queries[0].context, IdentifierContext::Dropped);
    }

    // A query without a word, and a disabled retriever, make no call (R3).
    #[test]
    fn a_query_without_a_word_is_not_sent() {
        let index = RecordingLexical::new();
        let mut without_words = analysis();
        without_words.concepts.clear();
        without_words.function_words.clear();
        for (analysis, depth) in [(&without_words, 10), (&analysis(), 0)] {
            let answer = retrieve(
                Some(&index),
                analysis,
                depth,
                IdentifierContext::Scored,
                LexicalModes::default(),
                UnitFilter::All,
                &LengthConfig::default(),
            )
            .expect("retrieve");
            assert!(answer.passages.is_empty());
        }
        assert!(index.queries.lock().unwrap().is_empty());
    }
}
