//! Query analysis and routing (SPEC-0010 §5.2; WP-4.2 owns the behavior).
//!
//! [`analyze`] is total: it normalizes to NFC, extracts balanced quoted phrases,
//! detects identifier- and filename-like tokens, removes inline metadata filters,
//! reads the words into concepts, and assigns exactly one class with its stage
//! budget. It never reads the wall clock and never asks the index: the only
//! inputs beyond the query are the query configuration and a caller-supplied
//! [`QueryEnvironment`] (the UTC `now`, the index's extension registry, and the
//! folders that `in:` can name).
//!
//! The v1 lexical term rule is unchanged in shape: alphanumeric runs of at least
//! two characters in query order, adjacent duplicates collapsed by
//! [`lexical_query`]. The keys are folded for matching (R13), and a query no rule
//! touches produces the same text, keys, and class the as-built pipeline used.

pub mod boolean;
pub mod classify;
mod concepts;
pub mod filters;
pub mod normalize;
pub mod route;

use crate::RankingError;
use seeky_core::{IdentifierContext, QueryAnalysis, QueryConfig, QueryRule};

pub use filters::{FilterInput, FolderNames, ParsedFilters, Segment, parse, parse_lenient, scan};
pub use route::{Route, route};

/// External inputs of one analysis pass.
///
/// The default environment recognizes no extension token, no folder, and no
/// relative date: the pipeline passes what the engine resolved, and a caller
/// that has nothing passes nothing. This is what keeps analysis deterministic
/// (R7, R18) and free of ambient state (P3).
#[derive(Clone, Copy, Debug, Default)]
pub struct QueryEnvironment<'a> {
    /// Caller-supplied UTC instant in nanoseconds; `None` leaves relative dates
    /// as literal query text.
    pub now_ns: Option<i64>,
    /// Distance of the caller from UTC in minutes, positive to the east; zero
    /// is UTC (SPEC-0010-R72). The analyzer has no time zone of its own.
    pub utc_offset_minutes: i32,
    /// Lowercase, dotless extension set recorded in the index metadata.
    pub extensions: &'a [String],
    /// Folders for `in:`; `None` knows none.
    pub folders: Option<&'a dyn FolderNames>,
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
    analyze_typing(query, config, environment, false)
}

/// [`analyze`] for a request that knows whether the person is still typing the
/// last word; only then is that word searched by its start (SPEC-0010-R82).
#[must_use]
pub fn analyze_typing(
    query: &str,
    config: &QueryConfig,
    environment: &QueryEnvironment<'_>,
    typing: bool,
) -> QueryAnalysis {
    let input = filter_input(config, environment);
    let parsed = parse_lenient(query, &input);
    assemble(parsed, config, environment.extensions, typing)
}

/// Clean NFC query text for semantic embedding and reranking (ADR-0055,
/// SPEC-0010-R60): inline filters, Boolean operators, unary `+`, and
/// `-excluded` terms/phrases are removed; plain queries return `normalized`.
#[must_use]
pub fn semantic_query(
    query: &str,
    config: &QueryConfig,
    environment: &QueryEnvironment<'_>,
) -> String {
    analyze(query, config, environment).semantic_text
}

/// Analyze one query, rejecting a recognized filter with an unusable value.
///
/// # Errors
///
/// [`RankingError::InvalidQueryFilter`] when `ext:`, `in:`, or a date filter
/// carries a value that cannot become a filter, or when two date filters exclude
/// each other (R21).
pub fn try_analyze(
    query: &str,
    config: &QueryConfig,
    environment: &QueryEnvironment<'_>,
) -> Result<QueryAnalysis, RankingError> {
    let input = filter_input(config, environment);
    let parsed = parse(query, &input)?;
    Ok(assemble(parsed, config, environment.extensions, false))
}

fn filter_input<'a>(
    config: &'a QueryConfig,
    environment: &'a QueryEnvironment<'a>,
) -> FilterInput<'a> {
    FilterInput {
        config,
        now_ns: environment.now_ns,
        utc_offset_minutes: environment.utc_offset_minutes,
        folders: environment.folders,
    }
}

fn assemble(
    parsed: ParsedFilters,
    config: &QueryConfig,
    extensions: &[String],
    typing: bool,
) -> QueryAnalysis {
    let text = parsed.text;
    let parsed_boolean = boolean::parse(&parsed.raw_text);
    let semantic_text = parsed_boolean.semantic_text.unwrap_or_else(|| text.clone());
    let phrases = if parsed_boolean.expr.is_some() {
        parsed_boolean.positive_phrases
    } else {
        parsed.phrases
    };
    let mut rules: Vec<QueryRule> = parsed.rules.clone();
    if !phrases.is_empty() {
        rules.push(QueryRule::QuotedPhrase);
    }
    if parsed_boolean.has_operator {
        rules.push(QueryRule::BooleanOperator);
    }

    // Detection runs over the filtered text only: a removed filter token is
    // never re-read as an identifier.
    let segments = scan(&semantic_text);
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
        if let Some(rule) = classify::identifier_rule(word, extensions) {
            identifiers.push(classify::trim_punctuation(word).to_string());
            identifier_rules.push(rule);
        }
        if let Some(rule) = classify::filename_rule(word, extensions) {
            filename_like = true;
            push_once(&mut filename_rules, rule);
        }
    }
    rules.extend(filename_rules);
    rules.extend(identifier_rules.iter().copied());

    let phrase_term_counts: Vec<usize> = phrases
        .iter()
        .map(|phrase| lexical_keys(phrase).len())
        .collect();
    let lexical_keys = lexical_keys(&semantic_text);
    let reading = concepts::read(
        &semantic_text,
        parsed_boolean.expr.as_ref(),
        extensions,
        typing,
    );
    let (class, class_rule) = classify::classify(
        &classify::ClassInput {
            identifiers: &identifier_rules,
            filename_like,
            phrase_term_counts: &phrase_term_counts,
            content_terms: reading.content_terms,
        },
        &config.class_rules,
    );
    rules.push(class_rule);
    let routed = route::route(class, &rules);
    QueryAnalysis {
        normalized: text,
        semantic_text,
        lexical_keys,
        concepts: reading.concepts,
        function_words: reading.function_words,
        phrases,
        boolean: parsed_boolean.expr,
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

/// The lexical backend query of one analyzed pass (R13, R15).
///
/// A query that is not identifier-bearing keeps the as-built form of
/// [`lexical_query`] exactly: every folded key is an optional prefix term.
///
/// An identifier-bearing query instead **requires** its identifier tokens. The
/// exact identifier is the reason the class exists (R19), and an optional
/// `OR` over every key lets documents that share one common token outrank it,
/// because reciprocal rank fusion then adds their dense and filename ranks to
/// that noise (`docs/benchmarks/results/2026-11-30-b1/report.md` §3.2: recall
/// is unchanged while nDCG@10 falls). The identifier tokens are therefore
/// AND-ed as exact terms, and the remaining keys stay an optional prefix group,
/// so context terms still influence the ranking and a miss on every identifier
/// token falls back to fusion's other rankings rather than to a hard filter.
///
/// The emphasis the router records ([`Route`]) stays diagnostics data; this
/// query rule is the lexical half of the same §5.2 emphasis and changes no
/// fusion default (R42).
/// The lexical backend query of one analyzed pass in the
/// [`IdentifierContext::Required`] mode (R13, R15).
#[cfg(test)]
#[must_use]
pub fn lexical_query_for(analysis: &QueryAnalysis) -> Option<String> {
    lexical_query_for_mode(analysis, IdentifierContext::Required)
}

/// The lexical backend query of one analyzed pass under the configured
/// [`IdentifierContext`] mode (R13, R15, R70).
///
/// - [`IdentifierContext::Required`] asks for both groups,
///   `({optional}) AND ({exact})`; only a variant selects it.
/// - [`IdentifierContext::Dropped`] keeps only the identifier group(s) so
///   surrounding label words never filter out an exact identifier hit.
/// - [`IdentifierContext::Scored`] emits `({exact}) AND ({optional} OR {exact})`
///   so surrounding context words add BM25 mass when present without excluding
///   documents that carry only the identifier (or label it with another word).
#[must_use]
pub fn lexical_query_for_mode(analysis: &QueryAnalysis, mode: IdentifierContext) -> Option<String> {
    if matches!(mode, IdentifierContext::Required) {
        let groups = identifier_groups(analysis);
        if groups.is_empty() {
            return lexical_query(&analysis.lexical_keys);
        }
        // One identifier is a required AND group; several are alternatives, so a
        // query naming two codes asks for either of them, never both.
        let exact = if groups.len() == 1 {
            quote_and(&groups[0])
        } else {
            groups
                .iter()
                .map(|group| format!("({})", quote_and(group)))
                .collect::<Vec<_>>()
                .join(" OR ")
        };
        let optional: Vec<String> = analysis
            .lexical_keys
            .iter()
            .filter(|key| !groups.iter().flatten().any(|term| term == *key))
            .cloned()
            .collect();
        return match lexical_query(&optional) {
            Some(optional) => Some(format!("({optional}) AND ({exact})")),
            None => Some(exact),
        };
    }

    // SPEC-0010-R70 (Dropped / Scored): an identifier with one-character
    // alphanumeric segments becomes an FTS5 phrase of all its segments
    // (`E-3123` -> `"e 3123"`), while longer identifiers keep `AND` of exact
    // tokens.
    let mut clauses: Vec<String> = Vec::new();
    let mut covered_terms: Vec<String> = Vec::new();
    for identifier in &analysis.identifiers {
        let segments = identifier_segments(identifier);
        if segments.len() >= 2 && segments.iter().any(|segment| segment.chars().count() == 1) {
            clauses.push(format!("\"{}\"", segments.join(" ")));
            covered_terms.extend(segments);
            continue;
        }
        let mut group: Vec<String> = Vec::new();
        for key in lexical_keys(identifier) {
            if !group.contains(&key) {
                group.push(key);
            }
        }
        if !group.is_empty() {
            clauses.push(quote_and(&group));
            covered_terms.extend(group);
        }
    }
    if clauses.is_empty() {
        return lexical_query(&analysis.lexical_keys);
    }
    let exact = if clauses.len() == 1 {
        clauses.remove(0)
    } else {
        clauses
            .into_iter()
            .map(|clause| format!("({clause})"))
            .collect::<Vec<_>>()
            .join(" OR ")
    };
    if matches!(mode, IdentifierContext::Dropped) {
        return Some(exact);
    }
    let optional: Vec<String> = analysis
        .lexical_keys
        .iter()
        .filter(|key| !covered_terms.iter().any(|term| term == *key))
        .cloned()
        .collect();
    match lexical_query(&optional) {
        Some(optional) => Some(format!("({exact}) AND ({optional} OR {exact})")),
        None => Some(exact),
    }
}

/// Every non-empty folded alphanumeric segment of one identifier in order,
/// preserving one-character segments so short identifiers like `E-3123` can
/// form an FTS5 phrase (`"e 3123"`).
fn identifier_segments(identifier: &str) -> Vec<String> {
    let normalized = normalize::nfc(identifier);
    let mut segments: Vec<String> = Vec::new();
    for token in normalized.split(|c: char| !c.is_alphanumeric()) {
        let token = token.trim();
        if !token.is_empty() {
            let folded = normalize::fold(&token.replace('"', ""));
            if !folded.is_empty() {
                segments.push(folded);
            }
        }
    }
    segments
}

/// One `AND` group of exact quoted tokens.
fn quote_and(keys: &[String]) -> String {
    keys.iter()
        .map(|key| format!("\"{key}\""))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// The folded exact-token groups of every detected identifier, in
/// first-occurrence order with duplicates removed; one group per identifier.
fn identifier_groups(analysis: &QueryAnalysis) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = Vec::new();
    for identifier in &analysis.identifiers {
        let mut group: Vec<String> = Vec::new();
        for key in lexical_keys(identifier) {
            if !group.contains(&key) {
                group.push(key);
            }
        }
        if !group.is_empty() {
            groups.push(group);
        }
    }
    groups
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
    fn identifier_query_requires_every_identifier_token() {
        // SPEC-0010-R15: the identifier class is an exact-match query, so its
        // tokens are required instead of being one more optional OR term.
        for (query, expected) in [
            ("FR-2024-1242", "\"fr\" AND \"2024\" AND \"1242\""),
            (
                "123e4567-e89b-12d3-a456-426614174000",
                "\"123e4567\" AND \"e89b\" AND \"12d3\" AND \"a456\" AND \"426614174000\"",
            ),
            (
                "ana.silva@example.pt",
                "\"ana\" AND \"silva\" AND \"example\" AND \"pt\"",
            ),
        ] {
            let analysis = analyze(query, &QueryConfig::default(), &empty_environment());
            assert!(!analysis.identifiers.is_empty(), "{query}");
            assert_eq!(
                lexical_query_for(&analysis),
                Some(expected.to_string()),
                "{query}"
            );
        }
    }

    #[test]
    fn identifier_query_keeps_context_terms_optional() {
        // SPEC-0010-R15, R13: the non-identifier keys stay an optional prefix
        // group, so context still ranks and no term silently disappears.
        let analysis = analyze(
            "invoice INV20240017 January",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(
            lexical_query_for(&analysis),
            Some("(\"invoice\"* OR \"january\"*) AND (\"inv20240017\")".to_string())
        );
    }

    #[test]
    fn two_identifiers_are_alternatives_not_a_conjunction() {
        // SPEC-0010-R15: a query naming two codes asks for either of them; an
        // AND of both would return nothing.
        let analysis = analyze(
            "INV20240017 ou INV20240018",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(analysis.identifiers.len(), 2);
        assert_eq!(
            lexical_query_for(&analysis),
            Some("(\"ou\"*) AND ((\"inv20240017\") OR (\"inv20240018\"))".to_string())
        );
    }

    #[test]
    fn required_identifier_context_needs_every_part() {
        // SPEC-0010-R70: `Required` is a knob for variants. A document needs one
        // of the words and the whole identifier; the default needs only the
        // identifier.
        let analysis = analyze(
            "nota fiscal FR-2024-1242",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(
            lexical_query_for_mode(&analysis, IdentifierContext::Required),
            Some("(\"nota\"* OR \"fiscal\"*) AND (\"fr\" AND \"2024\" AND \"1242\")".to_string())
        );
        assert_eq!(
            seeky_core::RankingConfig::default()
                .query
                .identifier_context,
            IdentifierContext::Scored
        );
    }

    #[test]
    fn identifier_query_with_unmatched_context_word_keeps_exact_identifier_match() {
        // SPEC-0010-R15, R70: in `Dropped` and `Scored`, a foreign or unmatched
        // context word never filters out an exact identifier match, while
        // `Required` asks for it.
        let analysis = analyze(
            "αριθμός FR-2024-1242",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(analysis.identifiers, vec!["FR-2024-1242".to_string()]);
        assert_eq!(
            lexical_query_for_mode(&analysis, IdentifierContext::Required),
            Some("(\"αριθμός\"*) AND (\"fr\" AND \"2024\" AND \"1242\")".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&analysis, IdentifierContext::Dropped),
            Some("\"fr\" AND \"2024\" AND \"1242\"".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&analysis, IdentifierContext::Scored),
            Some(
                "(\"fr\" AND \"2024\" AND \"1242\") AND (\"αριθμός\"* OR \"fr\" AND \"2024\" AND \"1242\")"
                    .to_string()
            )
        );

        // Two identifiers stay alternatives in all three modes.
        let multi = analyze(
            "Nummer INV20240017 INV20240018",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(
            lexical_query_for_mode(&multi, IdentifierContext::Dropped),
            Some("(\"inv20240017\") OR (\"inv20240018\")".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&multi, IdentifierContext::Scored),
            Some(
                "((\"inv20240017\") OR (\"inv20240018\")) AND (\"nummer\"* OR (\"inv20240017\") OR (\"inv20240018\"))"
                    .to_string()
            )
        );
    }

    #[test]
    fn short_identifier_segments_form_an_fts5_phrase() {
        // SPEC-0010-R70: an identifier with a one-character alphanumeric segment
        // (`E-3123`) becomes an FTS5 phrase in `Dropped` and `Scored`, while
        // `Required` keeps the as-built form and longer identifiers keep `AND`.
        let bare = analyze("E-3123", &QueryConfig::default(), &empty_environment());
        assert_eq!(bare.identifiers, vec!["E-3123".to_string()]);
        assert_eq!(
            lexical_query_for_mode(&bare, IdentifierContext::Required),
            Some("\"3123\"".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&bare, IdentifierContext::Dropped),
            Some("\"e 3123\"".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&bare, IdentifierContext::Scored),
            Some("\"e 3123\"".to_string())
        );

        let with_context = analyze(
            "erro E-3123 relatório",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(
            lexical_query_for_mode(&with_context, IdentifierContext::Dropped),
            Some("\"e 3123\"".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&with_context, IdentifierContext::Scored),
            Some("(\"e 3123\") AND (\"erro\"* OR \"relatorio\"* OR \"e 3123\")".to_string())
        );

        // Longer identifiers with no one-character segment keep `AND` of exact tokens.
        let long = analyze(
            "fatura FR-2024-1242",
            &QueryConfig::default(),
            &empty_environment(),
        );
        assert_eq!(
            lexical_query_for_mode(&long, IdentifierContext::Dropped),
            Some("\"fr\" AND \"2024\" AND \"1242\"".to_string())
        );
        assert_eq!(
            lexical_query_for_mode(&long, IdentifierContext::Scored),
            Some(
                "(\"fr\" AND \"2024\" AND \"1242\") AND (\"fatura\"* OR \"fr\" AND \"2024\" AND \"1242\")"
                    .to_string()
            )
        );
    }

    #[test]
    fn query_without_identifier_keeps_the_v1_lexical_query() {
        // SPEC-0010-R13: an untouched query keeps the as-built OR-of-prefixes.
        let analysis = analyze("one two two", &QueryConfig::default(), &empty_environment());
        assert!(analysis.identifiers.is_empty());
        assert_eq!(
            lexical_query_for(&analysis),
            Some("\"one\"* OR \"two\"*".to_string())
        );
        assert_eq!(
            lexical_query_for(&analysis),
            lexical_query(&analysis.lexical_keys)
        );
    }

    #[test]
    fn identifier_without_folded_tokens_keeps_the_or_query() {
        // Defensive: a detected identifier whose keys all collapse to shorter
        // than two characters cannot become an AND group, so the v1 query is
        // used rather than an empty one.
        let analysis = QueryAnalysis {
            normalized: "x".into(),
            lexical_keys: vec!["xterm".into()],
            identifiers: vec!["a-b".into()],
            ..analyze("xterm", &QueryConfig::default(), &empty_environment())
        };
        assert_eq!(lexical_query_for(&analysis), Some("\"xterm\"*".to_string()));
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
    fn the_punctuation_around_a_code_is_not_part_of_it() {
        // SPEC-0010-R83.
        let extensions = extensions();
        let environment = QueryEnvironment {
            extensions: &extensions,
            ..QueryEnvironment::default()
        };
        let analysis = analyze("(XT-6578), v2.0.1?", &QueryConfig::default(), &environment);
        assert_eq!(analysis.identifiers, ["XT-6578", "v2.0.1"]);
        assert_eq!(analysis.class, QueryClass::Identifier);
        // A bare name of a file is a search for names, not a code.
        let analysis = analyze("report.pdf", &QueryConfig::default(), &environment);
        assert!(analysis.identifiers.is_empty());
        assert_eq!(analysis.class, QueryClass::Navigational);
    }

    #[test]
    fn an_extension_word_does_not_change_the_order_rule() {
        // SPEC-0010-R16: the type chooses the weights of the order, and it is
        // the one of the same query with an ordinary word.
        let extensions = ["java", "json", "c", "pdf"].map(String::from);
        let environment = QueryEnvironment {
            extensions: &extensions,
            ..QueryEnvironment::default()
        };
        for (query, same) in [
            ("java", "casa"),
            ("curso java", "curso casa"),
            ("contrato pdf", "contrato casa"),
            ("contrato .pdf", "contrato casa"),
            ("contrato ext:pdf", "contrato"),
            ("GitHub contrato", "casa contrato"),
            ("curso java basico escola", "curso casa basico escola"),
        ] {
            let analysis = analyze(query, &QueryConfig::default(), &environment);
            let ordinary = analyze(same, &QueryConfig::default(), &environment);
            assert_eq!(analysis.class, ordinary.class, "{query}");
            assert!(!analysis.filename_like, "{query}");
        }
    }

    #[test]
    fn content_terms_are_the_different_words_of_the_person() {
        // SPEC-0010-R19: four of them make a conceptual query.
        let config = QueryConfig::default();
        for (query, expected) in [
            ("fazer declaração imposto renda", QueryClass::Conceptual),
            (
                "como fazer a declaração de imposto de renda",
                QueryClass::Conceptual,
            ),
            ("como fazer a declaração de imposto", QueryClass::Mixed),
            // Repeated words and plurals count once.
            ("sala salas casa casas sala", QueryClass::Mixed),
            // The pieces of one word count once.
            ("NotaFiscal123 janeiro", QueryClass::Mixed),
            ("nota fiscal 123 janeiro", QueryClass::Conceptual),
            ("nota-fiscal de janeiro 2024", QueryClass::Mixed),
            // A slash parts two words.
            ("nota/fiscal de janeiro 2024", QueryClass::Conceptual),
            // Function words never count, not even alone or in a quote.
            ("to be or not to be", QueryClass::Mixed),
            ("\"to be or not to be\" contrato", QueryClass::Mixed),
            // A function word in capitals names something.
            ("IT budget OS 1234", QueryClass::Conceptual),
        ] {
            let analysis = analyze(query, &config, &empty_environment());
            assert_eq!(analysis.class, expected, "{query}");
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
            utc_offset_minutes: 0,
            extensions: &extensions,
            folders: None,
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
    fn query_analysis_under_one_millisecond() {
        // SPEC-0010-R21: analysis of a query of at most 512 bytes completes
        // within 1 ms p95. A microbenchmark over a fixed mix of query shapes
        // (plain, filtered, dated, quoted, Boolean, Portuguese, identifier,
        // and a near-512-byte worst case). An optimized build is held to the
        // 1 ms budget itself (measured p95 about 33 us). The unoptimized test
        // profile runs about 8x slower (about 254 us), so there the budget is
        // scaled by 8; both keep about 30x headroom against a busy runner.
        let config = QueryConfig::default();
        let extensions = extensions();
        #[derive(Debug)]
        struct EveryFolder;
        impl FolderNames for EveryFolder {
            fn find_folder(&self, names: &[&str]) -> Option<Vec<String>> {
                Some(names.iter().map(|name| normalize::fold(name)).collect())
            }
        }
        let query_environment = QueryEnvironment {
            now_ns: Some(1_795_966_200_000_000_000),
            utc_offset_minutes: 0,
            extensions: &extensions,
            folders: Some(&EveryFolder),
        };
        let long = "relatório anual de orçamento ext:pdf \"plano trimestral\" -rascunho "
            .repeat(8)
            .chars()
            .take(400)
            .collect::<String>();
        let queries = [
            "budget",
            "how does the ranking pipeline fuse results",
            "annual_report.pdf",
            "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            "invoice ext:pdf after:2024-01-01 before:2024-12-31",
            "\"quarterly plan\" OR roadmap -draft +budget",
            "relatório de orçamento em:Documents ext:docx modified:last-week",
            "in:\"C:/Users/example/Documents/\" contrato de prestação de serviços",
            long.as_str(),
        ];
        assert!(queries.iter().all(|query| query.len() <= 512));

        for query in queries {
            let _ = analyze(query, &config, &query_environment);
        }
        let rounds = 200;
        let mut samples = Vec::with_capacity(rounds * queries.len());
        for _ in 0..rounds {
            for query in queries {
                let started = std::time::Instant::now();
                let analysis = analyze(query, &config, &query_environment);
                samples.push(started.elapsed());
                std::hint::black_box(analysis);
            }
        }
        samples.sort_unstable();
        let p95 = samples[samples.len() * 95 / 100];
        let budget = if cfg!(debug_assertions) {
            std::time::Duration::from_millis(8)
        } else {
            std::time::Duration::from_millis(1)
        };
        assert!(
            p95 < budget,
            "query analysis p95 is {p95:?}, over the {budget:?} budget"
        );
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

    /// One query and what the analysis says about its terms and its type.
    type Characterized = (
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
        QueryClass,
        &'static [QueryRule],
    );

    #[test]
    fn terms_identifiers_class_and_rules_are_characterized() {
        // Plan 2026-12-25-search-ranking S3.2: the list of concepts is added
        // beside these; a line changes only when a rule of the type changes.
        use QueryClass::{Identifier, Mixed, Navigational};
        use QueryRule::{
            BooleanOperator, ClassIdentifier, ClassMixed, ClassNavigational, FilenameExtension,
            FilenamePathSeparator, FilenameSnakeCase, FilterExtension, IdentifierCode,
            IdentifierEmail, IdentifierHash, IdentifierPath, IdentifierUuid, IdentifierVersion,
            QuotedPhrase,
        };
        let extensions: Vec<String> = ["pdf", "docx", "txt", "java", "json"]
            .map(String::from)
            .to_vec();
        let environment = QueryEnvironment {
            extensions: &extensions,
            ..QueryEnvironment::default()
        };
        let table: &[Characterized] = &[
            (
                "Annual Report 2024",
                &["annual", "report", "2024"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            (
                "como fazer a declaração de imposto",
                &["como", "fazer", "declaracao", "de", "imposto"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            (
                "contrato contratos contratado contratante",
                &["contrato", "contratos", "contratado", "contratante"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            (
                "to be or not to be",
                &["to", "be", "or", "not", "to", "be"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            ("vitamina c", &["vitamina"], &[], Mixed, &[ClassMixed]),
            ("中国合同", &["中国合同"], &[], Mixed, &[ClassMixed]),
            (
                "NotaFiscal123",
                &["notafiscal123"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            ("aula10", &["aula10"], &[], Mixed, &[ClassMixed]),
            ("e/ou", &["ou"], &[], Mixed, &[ClassMixed]),
            ("covid-19", &["covid", "19"], &[], Mixed, &[ClassMixed]),
            (
                "relatorio2024",
                &["relatorio2024"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            ("docs/plans", &["docs", "plans"], &[], Mixed, &[ClassMixed]),
            ("java", &["java"], &[], Mixed, &[ClassMixed]),
            ("report pdf", &["report", "pdf"], &[], Mixed, &[ClassMixed]),
            (
                "ext:pdf budget",
                &["budget"],
                &[],
                Mixed,
                &[FilterExtension, ClassMixed],
            ),
            ("GitHub", &["github"], &[], Mixed, &[ClassMixed]),
            (
                "annual_report",
                &["annual", "report"],
                &[],
                Navigational,
                &[FilenameSnakeCase, ClassNavigational],
            ),
            (
                "report.pdf",
                &["report", "pdf"],
                &[],
                Navigational,
                &[FilenameExtension, ClassNavigational],
            ),
            (".pdf", &["pdf"], &[], Mixed, &[ClassMixed]),
            (
                "Reports/2024/annual.pdf",
                &["reports", "2024", "annual", "pdf"],
                &["Reports/2024/annual.pdf"],
                Identifier,
                &[FilenamePathSeparator, IdentifierPath, ClassIdentifier],
            ),
            (
                "ERR-4031A",
                &["err", "4031a"],
                &["ERR-4031A"],
                Identifier,
                &[IdentifierCode, ClassIdentifier],
            ),
            (
                "XT6578",
                &["xt6578"],
                &["XT6578"],
                Identifier,
                &[IdentifierCode, ClassIdentifier],
            ),
            (
                "xt-6578",
                &["xt", "6578"],
                &["xt-6578"],
                Identifier,
                &[IdentifierCode, ClassIdentifier],
            ),
            (
                "v2.0.1",
                &["v2"],
                &["v2.0.1"],
                Identifier,
                &[IdentifierVersion, ClassIdentifier],
            ),
            (
                "ana.silva@example.pt",
                &["ana", "silva", "example", "pt"],
                &["ana.silva@example.pt"],
                Identifier,
                &[IdentifierEmail, ClassIdentifier],
            ),
            (
                "123e4567-e89b-12d3-a456-426614174000",
                &["123e4567", "e89b", "12d3", "a456", "426614174000"],
                &["123e4567-e89b-12d3-a456-426614174000"],
                Identifier,
                &[IdentifierUuid, ClassIdentifier],
            ),
            (
                "d41d8cd98f00b204e9800998ecf8427e",
                &["d41d8cd98f00b204e9800998ecf8427e"],
                &["d41d8cd98f00b204e9800998ecf8427e"],
                Identifier,
                &[IdentifierHash, ClassIdentifier],
            ),
            (
                "1.234",
                &["234"],
                &["1.234"],
                Identifier,
                &[IdentifierVersion, ClassIdentifier],
            ),
            (
                r#""annual report" budget"#,
                &["annual", "report", "budget"],
                &[],
                Navigational,
                &[QuotedPhrase, ClassNavigational],
            ),
            (
                "fatura OR boleto -pago",
                &["fatura", "boleto"],
                &[],
                Mixed,
                &[BooleanOperator, ClassMixed],
            ),
            (
                "budget hoje",
                &["budget", "hoje"],
                &[],
                Mixed,
                &[ClassMixed],
            ),
            (
                "INV20240017 January",
                &["inv20240017", "january"],
                &["INV20240017"],
                Identifier,
                &[IdentifierCode, ClassIdentifier],
            ),
            (
                "nota fiscal FR-2024-1242",
                &["nota", "fiscal", "fr", "2024", "1242"],
                &["FR-2024-1242"],
                Identifier,
                &[IdentifierCode, ClassIdentifier],
            ),
        ];
        for (query, keys, identifiers, class, rules) in table {
            let analysis = analyze(query, &QueryConfig::default(), &environment);
            assert_eq!(analysis.lexical_keys, *keys, "{query}");
            assert_eq!(analysis.identifiers, *identifiers, "{query}");
            assert_eq!(analysis.class, *class, "{query}");
            assert_eq!(analysis.rules, *rules, "{query}");
        }
    }
}
