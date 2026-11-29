//! Query analysis seam (SPEC-0010 §5.2; WP-4.2 owns the behavior).
//!
//! WP-4.1 analyzes nothing: the v1 pipeline passes the raw query to the
//! filename and dense retrievers and the v1 token rule to the lexical one.
//! [`analyze`] is the seam WP-4.2 fills with NFC normalization, phrase,
//! identifier, filename-like, inline-filter, and query-class rules; its return
//! type and the analyzer's position in the stage order are already the SPEC-0010
//! §4.3 ones, so the router can land without touching the pipeline.

use seeky_core::{QueryAnalysis, QueryClass, QueryConfig, StageBudget};

/// Analyze one query.
///
/// At WP-4.1 this is a pass-through: the normalized text is the original, no
/// phrase or identifier is recognized, no filter is built, and the class is the
/// `mixed` catch-all, so the stage budget is the full one.
#[must_use]
pub fn analyze(query: &str, _config: &QueryConfig) -> QueryAnalysis {
    QueryAnalysis {
        normalized: query.to_string(),
        lexical_keys: lexical_keys(query),
        phrases: Vec::new(),
        identifiers: Vec::new(),
        filename_like: false,
        filters: None,
        filter_syntax: Vec::new(),
        class: QueryClass::Mixed,
        stage_budget: StageBudget::full(),
    }
}

/// The v1 lexical term rule (SPEC-0006 §4.4 backend query).
///
/// Alphanumeric runs of at least two characters in query order, with quotes
/// stripped; adjacent duplicates are removed by [`lexical_query`] exactly as the
/// as-built pipeline did. WP-4.2 replaces the folding and keeps the shape.
#[must_use]
pub fn lexical_keys(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for token in query.split(|c: char| !c.is_alphanumeric()) {
        let token = token.trim();
        if token.chars().count() >= 2 {
            terms.push(token.replace('"', ""));
        }
    }
    terms
}

/// The lexical backend query built from [`lexical_keys`].
///
/// Adjacent duplicate terms collapse, matching the as-built `fts_query` exactly
/// so the golden rankings stay byte-identical.
#[must_use]
pub fn lexical_query(keys: &[String]) -> Option<String> {
    let mut terms: Vec<String> = keys.iter().map(|key| format!("\"{key}\"*")).collect();
    terms.dedup();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_is_a_documented_pass_through() {
        // SPEC-0010-R1 (WP-4.1 seam): the fields WP-4.2 owns stay empty.
        let analysis = analyze("Annual Report 2024", &QueryConfig::default());
        assert_eq!(analysis.normalized, "Annual Report 2024");
        assert_eq!(
            analysis.lexical_keys,
            vec![
                "Annual".to_string(),
                "Report".to_string(),
                "2024".to_string()
            ]
        );
        assert!(analysis.phrases.is_empty());
        assert!(analysis.identifiers.is_empty());
        assert!(!analysis.filename_like);
        assert!(analysis.filters.is_none());
        assert!(analysis.filter_syntax.is_empty());
        assert_eq!(analysis.class, QueryClass::Mixed);
        assert_eq!(analysis.stage_budget, StageBudget::full());
    }

    #[test]
    fn lexical_keys_keep_the_v1_term_rule() {
        // SPEC-0006-R30: the as-built term rule is unchanged by the refactor.
        assert_eq!(lexical_keys("a of beta beta"), vec!["of", "beta", "beta"]);
        assert_eq!(lexical_keys("!!!"), Vec::<String>::new());
        assert_eq!(
            lexical_query(&lexical_keys("one two two")),
            Some("\"one\"* OR \"two\"*".to_string())
        );
        assert_eq!(lexical_query(&[]), None);
    }
}
