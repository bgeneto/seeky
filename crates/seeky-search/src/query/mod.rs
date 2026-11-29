//! Query analysis and routing (SPEC-0010 §5.2; WP-4.2 owns the behavior).
//!
//! [`analyze`] is total: it normalizes to NFC, extracts balanced quoted phrases,
//! detects identifier- and filename-like tokens, removes inline metadata filters,
//! and assigns exactly one class with its stage budget. It never reads the wall
//! clock and never asks the index: the only inputs beyond the query are the
//! query configuration and a caller-supplied [`QueryEnvironment`] (the UTC
//! `now`, the index's extension registry, and the registered roots).
//!
//! The v1 lexical term rule is unchanged in shape: alphanumeric runs of at least
//! two characters in query order, adjacent duplicates collapsed by
//! [`lexical_query`]. The keys are folded for matching (R13), and a query no rule
//! touches produces the same text, keys, and class the as-built pipeline used.

pub mod classify;
pub mod filters;
pub mod normalize;
pub mod route;

use crate::RankingError;
use seeky_core::{QueryAnalysis, QueryConfig, QueryRule};

pub use filters::{FilterInput, ParsedFilters, QueryRoot, Segment, parse, parse_lenient, scan};
pub use route::{Route, route};

/// External inputs of one analysis pass.
///
/// The default environment recognizes no extension token, no root, and no
/// relative date: the pipeline passes what the engine resolved, and a caller
/// that has nothing passes nothing. This is what keeps analysis deterministic
/// (R7, R18) and free of ambient state (P3).
#[derive(Clone, Copy, Debug, Default)]
pub struct QueryEnvironment<'a> {
    /// Caller-supplied UTC instant in nanoseconds; `None` leaves relative dates
    /// as literal query text.
    pub now_ns: Option<i64>,
    /// Lowercase, dotless extension set recorded in the index metadata.
    pub extensions: &'a [String],
    /// Registered corpus roots for `in:`.
    pub roots: &'a [QueryRoot<'a>],
}

/// Analyze one query; every malformed filter token stays literal text.
///
/// This is the pipeline's entry point: a typo in a filter never fails a search
/// (R21). Use [`try_analyze`] where a typed filter error is wanted.
#[must_use]
pub fn analyze(
    query: &str,
    config: &QueryConfig,
    environment: &QueryEnvironment<'_>,
) -> QueryAnalysis {
    let input = filter_input(config, environment);
    let parsed = parse_lenient(query, &input);
    assemble(parsed, config, environment.extensions)
}

/// Analyze one query, rejecting a recognized filter with an unusable value.
///
/// # Errors
///
/// [`RankingError::InvalidQueryFilter`] when `ext:` or `in:` carries a value that
/// cannot become a filter, or when two date bounds invert (R21).
pub fn try_analyze(
    query: &str,
    config: &QueryConfig,
    environment: &QueryEnvironment<'_>,
) -> Result<QueryAnalysis, RankingError> {
    let input = filter_input(config, environment);
    let parsed = parse(query, &input)?;
    Ok(assemble(parsed, config, environment.extensions))
}

fn filter_input<'a>(
    config: &'a QueryConfig,
    environment: &'a QueryEnvironment<'a>,
) -> FilterInput<'a> {
    FilterInput {
        config,
        now_ns: environment.now_ns,
        roots: environment.roots,
    }
}

fn assemble(parsed: ParsedFilters, config: &QueryConfig, extensions: &[String]) -> QueryAnalysis {
    let text = parsed.text;
    let mut rules: Vec<QueryRule> = parsed.rules.clone();
    if !parsed.phrases.is_empty() {
        rules.push(QueryRule::QuotedPhrase);
    }

    // Detection runs over the filtered text only: a removed filter token is
    // never re-read as an identifier.
    let segments = scan(&text);
    let words: Vec<&str> = segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Word { text, .. } => Some(classify::trim_token(text)),
            Segment::Quoted { .. } => None,
        })
        .filter(|word| !word.is_empty())
        .collect();

    let mut identifiers: Vec<String> = Vec::new();
    let mut identifier_rules: Vec<QueryRule> = Vec::new();
    let mut filename_like = false;
    let mut filename_rules: Vec<QueryRule> = Vec::new();
    for word in &words {
        if let Some(rule) = classify::identifier_rule(word) {
            identifiers.push((*word).to_string());
            identifier_rules.push(rule);
        }
        if let Some(rule) = classify::filename_rule(word, extensions) {
            filename_like = true;
            push_once(&mut filename_rules, rule);
        }
    }
    // `ext:` is a recognised extension token too (§5.2).
    if parsed.rules.contains(&QueryRule::FilterExtension) {
        filename_like = true;
    }
    // A path separator is an identifier-table row *and* a filename-like fact.
    if identifier_rules.contains(&QueryRule::IdentifierPath) {
        filename_like = true;
        push_once(&mut filename_rules, QueryRule::FilenamePathSeparator);
    }
    let known_item_shape = words
        .windows(2)
        .any(|pair| classify::is_known_item_pair(pair[0], pair[1], extensions));
    if known_item_shape {
        push_once(&mut filename_rules, QueryRule::FilenameKnownItemShape);
    }
    rules.extend(filename_rules);
    rules.extend(identifier_rules.iter().copied());

    let phrase_term_counts: Vec<usize> = parsed
        .phrases
        .iter()
        .map(|phrase| lexical_keys(phrase).len())
        .collect();
    let lexical_keys = lexical_keys(&text);
    let content_terms = content_terms(&lexical_keys, &identifiers).len();
    let (class, class_rule) = classify::classify(
        &classify::ClassInput {
            identifiers: &identifier_rules,
            filename_like,
            known_item_shape,
            phrase_term_counts: &phrase_term_counts,
            content_terms,
        },
        &config.class_rules,
    );
    rules.push(class_rule);
    let routed = route::route(class, &rules);
    QueryAnalysis {
        normalized: text,
        lexical_keys,
        phrases: parsed.phrases,
        identifiers,
        filename_like,
        filters: parsed.filter,
        filter_syntax: parsed.fragments,
        class,
        stage_budget: routed.budget,
        rules,
    }
}

fn push_once(rules: &mut Vec<QueryRule>, rule: QueryRule) {
    if !rules.contains(&rule) {
        rules.push(rule);
    }
}

/// The v1 lexical term rule, folded for matching (R13).
///
/// Alphanumeric runs of at least two characters in query order, after NFC. The
/// shape is the as-built one so a query no rule touches keeps its keys, scores,
/// and order.
#[must_use]
pub fn lexical_keys(query: &str) -> Vec<String> {
    let normalized = normalize::nfc(query);
    let mut terms: Vec<String> = Vec::new();
    for token in normalized.split(|c: char| !c.is_alphanumeric()) {
        let token = token.trim();
        if token.chars().count() >= 2 {
            terms.push(normalize::fold(&token.replace('"', "")));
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

/// Whether a passage text satisfies the quoted-phrase constraints (R14).
///
/// Matching is case- and diacritic-insensitive substring containment over the
/// folded text. A phrase match is a constraint the ranking keeps, never a score
/// by itself.
#[must_use]
pub fn phrase_matches(text: &str, phrases: &[String]) -> bool {
    if phrases.is_empty() {
        return false;
    }
    let haystack = normalize::fold(text);
    phrases
        .iter()
        .any(|phrase| haystack.contains(&normalize::fold(phrase)))
}

/// The folded content terms the document layer's `coverage` signal counts.
///
/// The lexical keys minus the identifier tokens, in first-occurrence order
/// (§5.4); the terms are folded for matching against the folded passage text.
pub(crate) fn content_terms<'a>(keys: &'a [String], identifiers: &[String]) -> Vec<&'a str> {
    let folded: Vec<String> = identifiers
        .iter()
        .flat_map(|identifier| lexical_keys(identifier))
        .collect();
    keys.iter()
        .map(String::as_str)
        .filter(|key| !folded.iter().any(|term| term == key))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{MaxStage, QueryClass, StageBudget};

    fn empty_environment() -> QueryEnvironment<'static> {
        QueryEnvironment::default()
    }

    fn extensions() -> Vec<String> {
        vec!["pdf".into(), "docx".into(), "txt".into()]
    }

    #[test]
    fn analysis_is_a_documented_passthrough_when_no_rule_fires() {
        // SPEC-0010-R1/R13: an untouched query keeps its text, keys, and class.
        let analysis = analyze(
            "Annual Report 2024",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(analysis.normalized, "Annual Report 2024");
        assert_eq!(
            analysis.lexical_keys,
            vec![
                "annual".to_string(),
                "report".to_string(),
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
        assert_eq!(analysis.rules, vec![QueryRule::ClassMixed]);
    }

    #[test]
    fn lexical_keys_are_folded_and_dense_input_is_original() {
        // SPEC-0010-R13: keys fold, `normalized` keeps original case and NFC.
        let analysis = analyze(
            "Renovação anual",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(analysis.normalized, "Renovação anual");
        assert_eq!(
            analysis.lexical_keys,
            vec!["renovacao".to_string(), "anual".to_string()]
        );
    }

    #[test]
    fn lexical_keys_keep_the_v1_term_rule() {
        // SPEC-0006-R30 / v1 parity: the term rule is unchanged by the router.
        assert_eq!(lexical_keys("a of beta beta"), vec!["of", "beta", "beta"]);
        assert_eq!(lexical_keys("!!!"), Vec::<String>::new());
        assert_eq!(
            lexical_query(&lexical_keys("one two two")),
            Some("\"one\"* OR \"two\"*".to_string())
        );
        assert_eq!(lexical_query(&[]), None);
        // A decomposed diacritic keeps its term (NFC before splitting).
        assert_eq!(lexical_keys("cafe\u{301}"), vec!["cafe".to_string()]);
    }

    #[test]
    fn quoted_phrase_is_extracted_and_constrains() {
        // SPEC-0010-R14.
        let analysis = analyze(
            "\"annual report\" budget",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(analysis.phrases, vec!["annual report".to_string()]);
        assert_eq!(analysis.normalized, "annual report budget");
        assert!(analysis.rules.contains(&QueryRule::QuotedPhrase));
        assert!(phrase_matches(
            "The Annual Report of 2024",
            &analysis.phrases
        ));
        assert!(!phrase_matches("annual budgets report", &analysis.phrases));
        assert!(!phrase_matches("anything", &[]));
    }

    #[test]
    fn identifier_query_is_classified_and_emphasized() {
        // SPEC-0010-R15, R19.
        let analysis = analyze(
            "123e4567-e89b-12d3-a456-426614174000",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(
            analysis.identifiers,
            vec!["123e4567-e89b-12d3-a456-426614174000".to_string()]
        );
        assert_eq!(analysis.class, QueryClass::Identifier);
        assert_eq!(analysis.stage_budget.max_stage, MaxStage::Hybrid);
        assert!(!analysis.stage_budget.rerank_allowed);
        assert!(analysis.rules.contains(&QueryRule::IdentifierUuid));
        assert!(analysis.rules.contains(&QueryRule::ClassIdentifier));
        let located = route(analysis.class, &analysis.rules);
        assert!(located.emphasis.filename);
        assert!(located.emphasis.lexical);
    }

    #[test]
    fn filename_query_keeps_the_filename_retriever() {
        // SPEC-0010-R16.
        let analysis = analyze(
            "annual_report",
            &QueryConfig::default(),
            &QueryEnvironment {
                extensions: &extensions(),
                ..QueryEnvironment::default()
            },
        );
        assert!(analysis.filename_like);
        assert_eq!(analysis.class, QueryClass::Navigational);
        assert!(analysis.rules.contains(&QueryRule::FilenameSnakeCase));
        assert_eq!(analysis.stage_budget, StageBudget::full());
    }

    #[test]
    fn inline_filters_are_removed_from_every_retriever_text() {
        // SPEC-0010-R17.
        let analysis = analyze(
            "budget ext:pdf",
            &QueryConfig::default(),
            &QueryEnvironment {
                extensions: &extensions(),
                ..QueryEnvironment::default()
            },
        );
        assert_eq!(analysis.normalized, "budget");
        assert_eq!(analysis.lexical_keys, vec!["budget".to_string()]);
        assert_eq!(analysis.filters.expect("filter").extensions, vec!["pdf"]);
        assert_eq!(analysis.filter_syntax.len(), 1);
        assert!(analysis.rules.contains(&QueryRule::FilterExtension));
    }

    #[test]
    fn query_class_assignment_table() {
        // SPEC-0010-R19: one fixture per class through the public analyzer.
        let config = QueryConfig::default();
        let extensions = extensions();
        let query_environment = QueryEnvironment {
            extensions: &extensions,
            ..QueryEnvironment::default()
        };
        let cases = [
            (
                "da39a3ee5e6b4b0d3255bfef95601890afd80709",
                QueryClass::Identifier,
            ),
            ("annual_report.pdf", QueryClass::Navigational),
            (
                "how does the ranking pipeline fuse results",
                QueryClass::Conceptual,
            ),
            ("budget", QueryClass::Mixed),
        ];
        for (query, expected) in cases {
            let analysis = analyze(query, &config, &query_environment);
            assert_eq!(analysis.class, expected, "{query}");
            assert_eq!(analysis.stage_budget, expected.stage_budget(), "{query}");
        }
    }

    #[test]
    fn analysis_never_panics_on_arbitrary_utf8() {
        // SPEC-0010-R21: a seeded sweep over Unicode scalar values, truncated
        // byte sequences, and the observed worst cases.
        let config = QueryConfig::default();
        let extensions = extensions();
        let query_environment = QueryEnvironment {
            now_ns: Some(1_795_966_200_000_000_000),
            extensions: &extensions,
            roots: &[],
        };
        let mut seed = 0x5eed_u64;
        let mut text = String::new();
        for _ in 0..4_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let code = (seed >> 33) as u32 % 0x11_000;
            if let Some(character) = char::from_u32(code) {
                text.push(character);
            }
            let _ = analyze(&text, &config, &query_environment);
            let _ = try_analyze(&text, &config, &query_environment);
            if text.len() > 4_096 {
                text.clear();
            }
        }
        let long = "a".repeat(4_096);
        for query in [
            "\u{0}\u{1}\"ext:\u{2}",
            "\"\"\"\"",
            "in:\"",
            "2024-03-01..",
            "🦀 🦀 🦀",
            long.as_str(),
        ] {
            let analysis = analyze(query, &config, &query_environment);
            assert!(analysis.stage_budget == analysis.class.stage_budget());
        }
    }

    #[test]
    fn class_never_enables_a_forbidden_stage() {
        // SPEC-0010-R19: the analyzer's budget is exactly the class table's.
        let config = QueryConfig::default();
        for query in [
            "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            "annual_report",
            "how does the ranking pipeline fuse results",
            "budget",
        ] {
            let analysis = analyze(query, &config, &empty_environment());
            assert_eq!(analysis.stage_budget, analysis.class.stage_budget());
        }
    }

    #[test]
    fn environment_supplied_now_resolves_relative_dates() {
        // SPEC-0010-R18: the same query with a supplied `now`, never the clock.
        let config = QueryConfig::default();
        let now = 1_795_966_200_000_000_000_i64;
        let with_now = QueryEnvironment {
            now_ns: Some(now),
            ..QueryEnvironment::default()
        };
        let analysis = analyze("budget hoje", &config, &with_now);
        assert_eq!(analysis.normalized, "budget");
        let start_of_day = now.div_euclid(filters::NS_PER_DAY) * filters::NS_PER_DAY;
        assert_eq!(
            analysis.filters.expect("filter").modified_after_ns,
            Some(start_of_day)
        );
        assert!(analysis.rules.contains(&QueryRule::FilterRelativeDatePt));
        let without = analyze("budget hoje", &config, &empty_environment());
        assert_eq!(without.normalized, "budget hoje");
        assert!(without.filters.is_none());
    }
}
