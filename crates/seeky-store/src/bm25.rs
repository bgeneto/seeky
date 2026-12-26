//! Query-time BM25 parameters for the FTS5 backend (SPEC-0010-R34, WP-4.6).
//!
//! SQLite FTS5 compiles `k1 = 1.2` and `b = 0.75` into its `bm25()` rank and
//! accepts only column weights, so a tuned pair cannot be handed to the built-in
//! scorer. The chosen carrier is the query, not the generation build key: the
//! caller passes [`Bm25Parameters`] with the query, this module scores the
//! matched rows from FTS5's read-only auxiliary data (`%_docsize` and
//! `highlight()`), and nothing changes in the stored table, its build key, or
//! the generation recipe. A build key would turn every tuning point into a full
//! lexical rebuild; the query-time carrier is the reversible choice.
//!
//! The scorer accepts the term/phrase form the ranking pipeline emits today
//! (`"term"* OR "term2"*`). Any other FTS5 expression falls back to the built-in
//! `bm25()` — the as-built behavior — rather than mis-scoring an expression this
//! module cannot decompose. That limitation is part of the ADR proposal that
//! owns the decision.
//!
//! Idempotent, deterministic, and allocation-bounded over the term list; the
//! arithmetic is `f64` and never `f32`, so a large corpus keeps precise scores.

use crate::high_df::CommonTerms;
use seeky_core::Bm25Parameters;
use std::borrow::Cow;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// One term of a decomposed FTS5 expression.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Term {
    /// Folded term text.
    pub(crate) text: String,
    /// Whether FTS5 matched it as a prefix (`"term"*`).
    pub(crate) prefix: bool,
}

impl Term {
    /// The FTS5 match expression for exactly this term.
    pub(crate) fn expression(&self) -> String {
        if self.prefix {
            format!("\"{}\"*", self.text)
        } else {
            format!("\"{}\"", self.text)
        }
    }
}

/// A query after its common terms were rewritten.
#[derive(Clone, Debug)]
pub(crate) struct PrunedQuery<'a> {
    /// The expression the backend should run.
    pub(crate) text: Cow<'a, str>,
    /// Terms omitted from the original expression (never the whole query).
    pub(crate) pruned_terms: usize,
    /// Prefix terms searched as whole words.
    pub(crate) whole_word_terms: usize,
}

impl<'a> PrunedQuery<'a> {
    fn unchanged(query: &'a str) -> Self {
        Self {
            text: Cow::Borrowed(query),
            pruned_terms: 0,
            whole_word_terms: 0,
        }
    }
}

/// Decompose one `"term"` or `"term"*` part of an expression.
fn parse_part(part: &str) -> Option<Term> {
    let part = part.trim();
    let inner = part.strip_prefix('"')?;
    let (text, prefix) = match inner.strip_suffix("\"*") {
        Some(text) => (text, true),
        None => (inner.strip_suffix('"')?, false),
    };
    if text.is_empty()
        || text.chars().any(char::is_whitespace)
        || text.contains('"')
        || text.contains('(')
        || text.contains(')')
        || text.contains(':')
    {
        return None;
    }
    let text = fold_token(text);
    if text.is_empty() {
        return None;
    }
    Some(Term { text, prefix })
}

/// Decompose the ranking pipeline's lexical expression into its terms.
///
/// Returns `None` for an expression this module does not understand (a `NEAR`,
/// `NOT`, column filter, or nested phrase), so the caller keeps the built-in
/// scorer instead of guessing.
pub(crate) fn terms(expression: &str) -> Option<Vec<Term>> {
    let mut terms: Vec<Term> = Vec::new();
    for part in expression.split(" OR ") {
        let term = parse_part(part)?;
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    if terms.is_empty() { None } else { Some(terms) }
}

/// Rewrite the common terms of an eligible lexical expression.
///
/// ADR-0070, ADR-0104 / SPEC-0010-R63:
/// - A flat list of at least two quoted single terms (`"t"* OR "t2"*`) is
///   eligible. A term of [`CommonTerms::dropped`] leaves it; a prefix term only
///   when it is a function word or has at most four characters, so a content
///   prefix such as `"contract"*` is always kept. A prefix of
///   [`CommonTerms::whole_words`] is searched as a whole word. If every term
///   would leave, none does, so search never turns into an empty constraint.
///   When only narrowed fragments would remain, the last one stays a prefix.
/// - A `Scored` identifier clause `({exact}) AND ({optional} OR {exact})`
///   (SPEC-0010-R70, ADR-0083) rewrites its `{optional}` group with the same
///   rules before composition; if every optional term leaves, the expression
///   collapses to `{exact}`, which stays non-empty and required.
/// - Every other expression (phrases, `Required` `({opt}) AND ({exact})`,
///   `NOT`, `NEAR`, column filters) is returned byte-identical.
pub(crate) fn prune_high_df_or_query<'a>(query: &'a str, common: &CommonTerms) -> PrunedQuery<'a> {
    if let Some(pruned) = prune_scored_identifier_context(query, common) {
        return pruned;
    }
    // Eligibility and rewriting share one pass. The expression is eligible only
    // when it has at least two parts and every part is a quoted single term
    // (`"t"` or `"t"*`), which rejects AND/NOT/NEAR, column filters, nested
    // expressions, and quoted multi-word phrases.
    let Some(mut group) = RewrittenGroup::of(query, common) else {
        return PrunedQuery::unchanged(query);
    };
    if group.terms.len() < 2 {
        return PrunedQuery::unchanged(query);
    }
    if group.terms.iter().all(|term| term.dropped) {
        for term in &mut group.terms {
            term.dropped = false;
        }
    } else {
        group.keep_one_prefix();
    }
    group.join(query, |kept| kept)
}

/// One term of a flat `OR` list after the rules.
struct RewrittenTerm<'a> {
    /// The term as the query has it.
    part: &'a str,
    /// The whole-word form that replaces a wide short prefix.
    whole_word: Option<String>,
    dropped: bool,
}

/// A flat `OR` list after the rules.
struct RewrittenGroup<'a> {
    terms: Vec<RewrittenTerm<'a>>,
}

impl<'a> RewrittenGroup<'a> {
    /// `None` when a part is not a quoted single term.
    fn of(group: &'a str, common: &CommonTerms) -> Option<Self> {
        let mut terms = Vec::new();
        for part in group.split(" OR ") {
            let term = parse_part(part)?;
            let whole_word = (term.prefix && common.whole_words.contains(&term.text))
                .then(|| format!("\"{}\"", term.text));
            terms.push(RewrittenTerm {
                part,
                whole_word,
                dropped: is_dropped(&term, common),
            });
        }
        Some(Self { terms })
    }

    /// A fragment may not be a word of the index at all. When only fragments
    /// are left, the last one, which the user may still be typing, stays a
    /// prefix, so the query finds what the fragment alone would find.
    fn keep_one_prefix(&mut self) {
        let mut kept = self.terms.iter_mut().filter(|term| !term.dropped);
        if let Some(last) = kept.next_back()
            && last.whole_word.is_some()
            && kept.all(|term| term.whole_word.is_some())
        {
            last.whole_word = None;
        }
    }

    /// Compose the kept terms; an expression no rule touched stays borrowed.
    fn join(&self, query: &'a str, compose: impl FnOnce(String) -> String) -> PrunedQuery<'a> {
        let kept: Vec<&RewrittenTerm<'_>> =
            self.terms.iter().filter(|term| !term.dropped).collect();
        let pruned_terms = self.terms.len().saturating_sub(kept.len());
        let whole_word_terms = kept.iter().filter(|term| term.whole_word.is_some()).count();
        if pruned_terms == 0 && whole_word_terms == 0 {
            return PrunedQuery::unchanged(query);
        }
        let texts: Vec<&str> = kept
            .iter()
            .map(|term| term.whole_word.as_deref().unwrap_or(term.part))
            .collect();
        PrunedQuery {
            text: Cow::Owned(compose(texts.join(" OR "))),
            pruned_terms,
            whole_word_terms,
        }
    }
}

fn is_dropped(term: &Term, common: &CommonTerms) -> bool {
    common.dropped.contains(&term.text)
        && (!term.prefix
            || term.text.chars().count() <= 4
            || crate::function_words::is_function_word(&term.text))
}

/// Rewrite the optional context group of a `Scored` identifier clause
/// `({exact}) AND ({optional} OR {exact})` (SPEC-0010-R70).
///
/// Returns `None` when `query` is not in the `Scored` identifier form.
fn prune_scored_identifier_context<'a>(
    query: &'a str,
    common: &CommonTerms,
) -> Option<PrunedQuery<'a>> {
    let inner = query.strip_prefix('(')?.strip_suffix(')')?;
    let (exact, rhs) = inner.split_once(") AND (")?;
    if exact.is_empty() {
        return None;
    }
    let optional = rhs.strip_suffix(exact)?.strip_suffix(" OR ")?;
    if optional.is_empty() {
        return None;
    }
    let group = RewrittenGroup::of(optional, common)?;
    Some(group.join(query, |kept| {
        if kept.is_empty() {
            exact.to_string()
        } else {
            format!("({exact}) AND ({kept} OR {exact})")
        }
    }))
}

/// Fold one token the way FTS5's `unicode61 remove_diacritics 2` does for the
/// Latin scripts Seeky ships for: NFC-normalize, lowercase, then strip the
/// diacritic that the tokenizer would remove. Unknown scripts keep their code
/// points.
pub(crate) fn fold_token(token: &str) -> String {
    let mut folded = String::with_capacity(token.len());
    fold_into(token, &mut folded);
    folded
}

/// Append the [`fold_token`] folding of `text` to `folded`.
///
/// The filename channel folds every candidate name with one reused buffer, so
/// the hot loop allocates nothing per file (SPEC-0006-R45).
pub(crate) fn fold_into(text: &str, folded: &mut String) {
    // ASCII needs no normalization and has no diacritics: lowercasing is the
    // whole fold, and it skips the NFC iterator on most file names.
    if text.is_ascii() {
        folded.extend(
            text.bytes()
                .map(|byte| char::from(byte.to_ascii_lowercase())),
        );
        return;
    }
    // NFC composes a base letter and its combining mark before folding, so
    // `e` + U+0301 and `é` reach the same branch (SPEC-0006-R45). Text the
    // quick check proves NFC already skips the composing iterator.
    if unicode_normalization::is_nfc_quick(text.chars()) == unicode_normalization::IsNormalized::Yes
    {
        fold_nfc_chars(text.chars(), folded);
    } else {
        fold_nfc_chars(text.nfc(), folded);
    }
}

/// Fold characters already in NFC: drop combining marks, lowercase, map Latin
/// diacritics.
fn fold_nfc_chars(characters: impl Iterator<Item = char>, folded: &mut String) {
    for character in characters {
        if character.is_ascii() {
            folded.push(character.to_ascii_lowercase());
            continue;
        }
        if is_combining_mark(character) {
            continue;
        }
        let lower = character.to_lowercase().next().unwrap_or(character);
        let mapped = match lower {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' => 'h',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ĵ' => 'j',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' | 'ŋ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ơ' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
            'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' => 'u',
            'ŵ' => 'w',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        };
        folded.push(mapped);
    }
}

/// The tokens of a text, as the `unicode61` tokenizer parts them.
pub(crate) fn tokens(text: &str) -> impl Iterator<Item = &str> + Clone {
    text.split(|character: char| !character.is_alphanumeric() && !is_combining_mark(character))
        .filter(|token| !token.is_empty())
}

/// Count one decomposed term's occurrences in a passage.
///
/// Terms are folded and each alphanumeric run is one token, matching the
/// `unicode61` tokenizer the analyzer records. A prefix term counts tokens that
/// start with it; a quoted term counts exact tokens.
#[must_use]
pub(crate) fn term_frequency(text: &str, term: &Term) -> u64 {
    let mut frequency = 0_u64;
    for token in tokens(text) {
        let folded = fold_token(token);
        let matches = if term.prefix {
            folded.starts_with(&term.text)
        } else {
            folded == term.text
        };
        if matches {
            frequency = frequency.saturating_add(1);
        }
    }
    frequency
}

/// Decode one `%_docsize.sz` value.
///
/// FTS5 stores the row's token count as a big-endian base-128 varint; a value
/// that fits in one byte is that byte. The function saturates instead of
/// overflowing, so malformed shadow data can never panic.
pub(crate) fn doc_length(value: &[u8]) -> u64 {
    let mut length = 0_u64;
    for byte in value {
        length = length
            .checked_shl(7)
            .unwrap_or(u64::MAX)
            .saturating_add(u64::from(byte & 0x7f));
    }
    length
}

/// The BM25 contribution of one term to one row.
///
/// The Lucene-form idf `ln(1 + (N - df + 0.5)/(df + 0.5))` is always
/// non-negative, so no term can subtract relevance. `k1 = 0` removes
/// term-frequency saturation (the score becomes the idf), `b = 0` ignores the
/// document length, and `b = 1` applies the full normalization.
#[allow(clippy::too_many_arguments)]
pub(crate) fn score(
    tf: u64,
    df: u64,
    documents: u64,
    document_length: u64,
    average_length: f64,
    parameters: Bm25Parameters,
) -> f64 {
    if tf == 0 || df == 0 || documents == 0 {
        return 0.0;
    }
    let tf = tf as f64;
    let df = df as f64;
    let documents = documents as f64;
    let document_length = document_length as f64;
    let average = if average_length.is_finite() && average_length > 0.0 {
        average_length
    } else {
        1.0
    };
    let idf = (1.0 + (documents - df + 0.5) / (df + 0.5)).ln();
    let denominator =
        tf + parameters.k1 * (1.0 - parameters.b + parameters.b * document_length / average);
    if !denominator.is_finite() || denominator <= 0.0 {
        return 0.0;
    }
    let value = idf * tf * (parameters.k1 + 1.0) / denominator;
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use rusqlite::{Connection, params};

    #[test]
    fn terms_of_the_pipeline_expression_are_extracted() {
        let terms = terms("\"renew\"* OR \"contrato\"*").expect("terms");
        assert_eq!(
            terms,
            vec![
                Term {
                    text: "renew".into(),
                    prefix: true
                },
                Term {
                    text: "contrato".into(),
                    prefix: true
                }
            ]
        );
    }

    #[test]
    fn terms_fold_case_diacritics_and_nfd_before_scoring() {
        // SPEC-0010-R34: the decomposed query term must compare against the
        // passage token, never against an unfolded copy.
        let parsed = terms("\"Manutenção\" OR \"CAFÉ\"").expect("terms");
        assert_eq!(parsed[0].text, "manutencao");
        assert_eq!(parsed[1].text, "cafe");
        assert_eq!(
            term_frequency("A manutenção preventiva e o café.", &parsed[0]),
            1
        );
        let nfd = terms("\"Renovac\u{327}a\u{303}o\"").expect("nfd terms");
        assert_eq!(nfd[0].text, "renovacao");
        assert_eq!(term_frequency("Renovação do contrato.", &nfd[0]), 1);
    }

    #[test]
    fn unsupported_expressions_are_not_guessed() {
        for expression in ["renew NEAR contract", "title:renew", "\"a b\"", ""] {
            assert!(terms(expression).is_none(), "{expression:?}");
        }
    }

    fn common(dropped: &[&str], whole_words: &[&str]) -> CommonTerms {
        let set = |terms: &[&str]| terms.iter().map(|term| (*term).to_string()).collect();
        CommonTerms {
            dropped: set(dropped),
            whole_words: set(whole_words),
        }
    }

    fn high_df(terms: &[&str]) -> CommonTerms {
        common(terms, &[])
    }

    // SPEC-0010-R63 / ADR-0104: a function word leaves at any length, a content
    // prefix of the same length stays.
    #[test]
    fn function_words_common_in_the_corpus_leave_the_query() {
        let common = common(
            &["de", "da", "no", "depois", "durante", "contrato"],
            &["de", "no"],
        );
        let pruned = prune_high_df_or_query(
            "\"campos\"* OR \"no\"* OR \"depois\"* OR \"de\"* OR \"contrato\"* OR \"durante\"*",
            &common,
        );
        assert_eq!(pruned.text, "\"campos\"* OR \"contrato\"*");
        assert_eq!((pruned.pruned_terms, pruned.whole_word_terms), (4, 0));
    }

    // SPEC-0010-R63 / ADR-0104.
    #[test]
    fn a_short_fragment_with_a_wide_prefix_becomes_a_whole_word() {
        let common = common(&["de"], &["de", "con"]);
        let pruned = prune_high_df_or_query("\"laser\"* OR \"de\"* OR \"con\"*", &common);
        assert_eq!(pruned.text, "\"laser\"* OR \"con\"");
        assert_eq!((pruned.pruned_terms, pruned.whole_word_terms), (1, 1));
        // A fragment may be no word at all: with nothing else left, the last
        // one stays a prefix, as in a query of this fragment alone.
        for (query, expected) in [
            ("\"de\"* OR \"con\"*", "\"con\"*"),
            ("\"con\"* OR \"de\"* OR \"con\"*", "\"con\" OR \"con\"*"),
        ] {
            assert_eq!(prune_high_df_or_query(query, &common).text, expected);
        }
        // One single word is what the user is still typing: it stays a prefix.
        let single = prune_high_df_or_query("\"con\"*", &common);
        assert_eq!(single.text, "\"con\"*");
        // The optional group of an identifier query follows the same rules.
        let scored = prune_high_df_or_query(
            "(\"inv2024\") AND (\"con\"* OR \"de\"* OR \"inv2024\")",
            &common,
        );
        assert_eq!(scored.text, "(\"inv2024\") AND (\"con\" OR \"inv2024\")");
    }

    // SPEC-0010-R63 / ADR-0104: nothing is dropped, only the wide prefixes are
    // narrowed.
    #[test]
    fn a_query_of_common_words_only_keeps_every_word() {
        let common = common(&["de", "para", "que"], &["de"]);
        let pruned = prune_high_df_or_query("\"para\"* OR \"que\"* OR \"de\"*", &common);
        assert_eq!(pruned.text, "\"para\"* OR \"que\"* OR \"de\"");
        assert_eq!((pruned.pruned_terms, pruned.whole_word_terms), (0, 1));
    }

    // SPEC-0010-R63 / ADR-0070: common function words leave a natural-language
    // OR expression while the content terms stay.
    #[test]
    fn high_df_pruning_skips_common_or_terms_when_content_terms_remain() {
        let high_df = high_df(&["de", "o", "the"]);
        let pruned =
            prune_high_df_or_query("\"de\"* OR \"contrato\"* OR \"o\"* OR \"the\"*", &high_df);
        assert_eq!(pruned.text, "\"contrato\"*");
        assert_eq!(pruned.pruned_terms, 3);
    }

    // SPEC-0010-R63 / ADR-0070: an all-high-DF query keeps the original
    // expression; search never turns into an empty constraint.
    #[test]
    fn high_df_pruning_keeps_all_terms_when_every_term_is_high_df() {
        let high_df = high_df(&["de", "o"]);
        let pruned = prune_high_df_or_query("\"de\"* OR \"o\"*", &high_df);
        assert!(matches!(pruned.text, Cow::Borrowed(_)));
        assert_eq!(pruned.text, "\"de\"* OR \"o\"*");
        assert_eq!(pruned.pruned_terms, 0);
    }

    // SPEC-0010-R63 / ADR-0070: phrases, Boolean operators, identifiers, and
    // single-term queries are byte-identical.
    #[test]
    fn high_df_pruning_never_alters_phrases_boolean_or_identifiers() {
        let high_df = high_df(&["de", "o", "contrato", "the"]);
        for expression in [
            "\"de contrato\"",
            "\"de contrato\" OR \"the\"",
            "\"de\"* AND \"contrato\"*",
            "\"de\"* NOT \"o\"*",
            "\"de\"* NEAR \"o\"",
            "title:\"de\"",
            "(\"de\"* OR \"o\"*) AND (\"id\")",
            "(\"de\"* OR \"o\"*) AND (\"cli-1234\")",
            "\"de\"*",
            "",
        ] {
            let pruned = prune_high_df_or_query(expression, &high_df);
            assert!(
                matches!(pruned.text, Cow::Borrowed(_)),
                "{expression:?} must stay byte-identical"
            );
            assert_eq!(pruned.text, expression, "{expression:?}");
            assert_eq!(pruned.pruned_terms, 0, "{expression:?}");
        }

        // A long content prefix is never pruned even when the bare term is
        // high-DF: `"contract"*` also matches `contractor`, `contractual`, ...
        let pruned = prune_high_df_or_query("\"contrato\"* OR \"x\"*", &high_df);
        assert_eq!(pruned.text, "\"contrato\"* OR \"x\"*");
        assert_eq!(pruned.pruned_terms, 0);

        // A short prefix may prune; that is the function-word shape.
        let pruned = prune_high_df_or_query("\"the\"* OR \"x\"*", &high_df);
        assert_eq!(pruned.text, "\"x\"*");
        assert_eq!(pruned.pruned_terms, 1);
    }

    #[test]
    fn high_df_pruning_prunes_scored_identifier_optional_group_only() {
        // SPEC-0010-R70: in `Scored` mode `({exact}) AND ({optional} OR {exact})`,
        // high-DF short terms in `{optional}` are pruned without touching `{exact}`
        // or the `Required` form.
        let high_df = high_df(&["de", "o", "the", "contrato"]);

        // Mixed optional context: prunes "de"* and "the"*, keeps "contrato"* and "fatura"*.
        let scored = "(\"fr\" AND \"2024\" AND \"1242\") AND (\"de\"* OR \"fatura\"* OR \"the\"* OR \"contrato\"* OR \"fr\" AND \"2024\" AND \"1242\")";
        let pruned = prune_high_df_or_query(scored, &high_df);
        assert_eq!(
            pruned.text,
            "(\"fr\" AND \"2024\" AND \"1242\") AND (\"fatura\"* OR \"contrato\"* OR \"fr\" AND \"2024\" AND \"1242\")"
        );
        assert_eq!(pruned.pruned_terms, 2);

        // When every optional term is high-DF, the expression collapses to `{exact}`.
        let all_high_df = "(\"inv2024\") AND (\"de\"* OR \"o\"* OR \"inv2024\")";
        let collapsed = prune_high_df_or_query(all_high_df, &high_df);
        assert_eq!(collapsed.text, "\"inv2024\"");
        assert_eq!(collapsed.pruned_terms, 2);

        // Single high-DF optional term also collapses to `{exact}`.
        let single_high_df = "(\"inv2024\") AND (\"de\"* OR \"inv2024\")";
        let collapsed_single = prune_high_df_or_query(single_high_df, &high_df);
        assert_eq!(collapsed_single.text, "\"inv2024\"");
        assert_eq!(collapsed_single.pruned_terms, 1);

        // Multi-identifier `Scored` clause prunes only its optional context.
        let multi =
            "((\"inv1\") OR (\"inv2\")) AND (\"o\"* OR \"fatura\"* OR (\"inv1\") OR (\"inv2\"))";
        let pruned_multi = prune_high_df_or_query(multi, &high_df);
        assert_eq!(
            pruned_multi.text,
            "((\"inv1\") OR (\"inv2\")) AND (\"fatura\"* OR (\"inv1\") OR (\"inv2\"))"
        );
        assert_eq!(pruned_multi.pruned_terms, 1);

        // When no optional term is high-DF, the query stays borrowed/unchanged.
        let untouched = "(\"inv2024\") AND (\"fatura\"* OR \"inv2024\")";
        let unchanged = prune_high_df_or_query(untouched, &high_df);
        assert!(matches!(unchanged.text, Cow::Borrowed(_)));
        assert_eq!(unchanged.pruned_terms, 0);
    }

    #[test]
    fn custom_bm25_matches_uppercase_diacritics_and_nfd_text() {
        // SPEC-0006-R45 / SPEC-0010-R34: the custom scorer sees the same
        // tokens FTS5 `unicode61 remove_diacritics 2` indexes.
        let upper = terms("\"RELATÓRIO\" OR \"MANUTENÇÃO\"").expect("terms");
        assert_eq!(upper[0].text, "relatorio");
        assert_eq!(upper[1].text, "manutencao");
        assert_eq!(term_frequency("Relatório anual", &upper[0]), 1);
        assert_eq!(term_frequency("RELATÓRIO ANUAL", &upper[0]), 1);
        // NFD: `Relato` + U+0301 + `rio`; the composed token still matches.
        let nfd = "Relato\u{301}rio anual";
        assert_eq!(term_frequency(nfd, &upper[0]), 1);
        assert_eq!(
            term_frequency(nfd, &terms("\"relatorio\"").expect("nfd query")[0]),
            1
        );
    }

    #[test]
    fn docsize_varints_decode() {
        // SPEC-0010-R34: the FTS5 shadow table's token counts.
        assert_eq!(doc_length(&[0]), 0);
        assert_eq!(doc_length(&[100]), 100);
        assert_eq!(doc_length(&[0x81, 0x00]), 128);
        assert_eq!(doc_length(&[0x87, 0x68]), 1000);
        assert_eq!(doc_length(&[0x81, 0x9c, 0x20]), 20_000);
    }

    // SPEC-0010-R34: k1 = 0 removes term-frequency saturation.
    #[test]
    fn zero_k1_makes_the_score_term_frequency_independent() {
        let parameters = Bm25Parameters { k1: 0.0, b: 0.75 };
        let low = score(1, 2, 10, 50, 50.0, parameters);
        let high = score(9, 2, 10, 50, 50.0, parameters);
        assert!((low - high).abs() < 1e-12, "low={low} high={high}");
        assert!(low > 0.0);
    }

    // SPEC-0010-R34: b = 0 ignores the document length.
    #[test]
    fn zero_b_ignores_document_length() {
        let parameters = Bm25Parameters { k1: 1.2, b: 0.0 };
        let short = score(2, 2, 10, 10, 100.0, parameters);
        let long = score(2, 2, 10, 1000, 100.0, parameters);
        assert!((short - long).abs() < 1e-12, "short={short} long={long}");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        // SPEC-0010-R63: arbitrary input never panics, an eligible expression
        // stays eligible after pruning, and a query with no pruned term is
        // returned byte-identically.
        #[test]
        fn high_df_pruning_is_total_and_preserves_eligibility(
            input in ".{0,120}",
            words in proptest::collection::vec("[a-z]{1,8}", 1..8),
            terms in proptest::collection::vec("[a-z]{1,8}", 0..8),
            short in proptest::collection::vec("[a-z]{2,3}", 0..8),
            picked in proptest::collection::vec(any::<bool>(), 8),
        ) {
            // Some words of the query are common, besides random ones.
            let chosen = words.iter().zip(&picked).filter(|(_, picked)| **picked);
            let common = CommonTerms {
                dropped: terms.into_iter().chain(chosen.clone().map(|(word, _)| word.clone())).collect(),
                whole_words: short.into_iter().chain(chosen.map(|(word, _)| word.clone())).collect(),
            };
            let plain = words.iter().map(|word| format!("\"{word}\"*")).collect::<Vec<_>>().join(" OR ");
            for query in [input.as_str(), plain.as_str()] {
                let pruned = prune_high_df_or_query(query, &common);
                if pruned.pruned_terms == 0 && pruned.whole_word_terms == 0 {
                    prop_assert_eq!(pruned.text.as_ref(), query);
                } else {
                    prop_assert!(terms_are_parseable(&pruned.text));
                }
                let untouched = prune_high_df_or_query(query, &CommonTerms::default());
                prop_assert_eq!(untouched.text.as_ref(), query);
            }
        }

        // SPEC-0006-R45: an NFC text and its NFD form produce the same term
        // frequency (and therefore the same custom BM25 score) for a term
        // written in either form.
        #[test]
        fn custom_bm25_term_frequency_is_normalization_invariant(
            base in "[a-z]{1,8}",
            mark in prop_oneof![Just('\u{301}'), Just('\u{300}'), Just('\u{303}'), Just('\u{327}')],
            upper in any::<bool>(),
        ) {
            let decomposed = format!("{base}{mark}");
            let composed: String = decomposed.nfc().collect();
            let text = format!("{decomposed} {composed} {}", base.to_uppercase());
            let term = terms(&format!("\"{decomposed}\"")).expect("term").remove(0);
            prop_assert_eq!(
                term_frequency(&text, &term),
                term_frequency(&text.nfc().collect::<String>(), &term)
            );
            if upper {
                let upper_term = terms(&format!("\"{}\"", composed.to_uppercase()))
                    .expect("upper")
                    .remove(0);
                prop_assert_eq!(
                    term_frequency(&text, &upper_term),
                    term_frequency(&text.nfc().collect::<String>(), &upper_term)
                );
            }
        }

        #[test]
        fn bm25_is_finite_non_negative_and_monotone_in_b(
            tf in 1u64..50,
            df in 1u64..50,
            documents in 1u64..200,
            document_length in 1u64..5000,
            average_length in 1u64..5000,
            k1 in 0.0f64..3.0,
            b_low in 0.0f64..0.5,
            delta in 0.0f64..0.5,
        ) {
            let documents = documents.max(df);
            let average = average_length as f64;
            let low = Bm25Parameters { k1, b: b_low };
            let high = Bm25Parameters { k1, b: (b_low + delta).min(1.0) };
            low.validate().expect("valid low");
            high.validate().expect("valid high");
            let score_low = score(tf, df, documents, document_length, average, low);
            let score_high = score(tf, df, documents, document_length, average, high);
            prop_assert!(score_low.is_finite() && score_low >= 0.0);
            prop_assert!(score_high.is_finite() && score_high >= 0.0);
            if document_length as f64 > average {
                prop_assert!(score_high <= score_low + 1e-12);
            }
        }

        // SPEC-0010-R34: k1 = 0 is exactly frequency-independent for every
        // admissible document.
        #[test]
        fn zero_k1_is_frequency_independent(
            tf in 1u64..100,
            df in 1u64..50,
            documents in 1u64..200,
            document_length in 0u64..5000,
            average_length in 1u64..5000,
            b in 0.0f64..1.0,
        ) {
            let documents = documents.max(df);
            let parameters = Bm25Parameters { k1: 0.0, b };
            let one = score(1, df, documents, document_length, average_length as f64, parameters);
            let many = score(tf, df, documents, document_length, average_length as f64, parameters);
            prop_assert!((one - many).abs() < 1e-9);
        }
    }

    /// Release-only evidence for ADR-0070: a natural-language `OR` query that
    /// includes a 100%-DF function word scans the whole corpus; the pruned
    /// expression scans only the content postings.
    ///
    /// Run with:
    /// `cargo test --release -p seeky-store --lib high_df_pruning_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn high_df_pruning_microbenchmark() {
        use std::time::Instant;
        let connection = Connection::open_in_memory().expect("in-memory sqlite");
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE bench_fts USING fts5(
                   text, content='', contentless_delete=1,
                   tokenize='unicode61 remove_diacritics 2'
                 );
                 BEGIN;",
            )
            .expect("bench schema");
        {
            let mut insert = connection
                .prepare("INSERT INTO bench_fts(rowid, text) VALUES (?1, ?2)")
                .expect("insert");
            for rowid in 1_i64..=190_000 {
                let text = if rowid % 100 == 0 {
                    format!("documento {rowid} de contrato anual")
                } else {
                    format!("documento {rowid} de rotina")
                };
                insert.execute(params![rowid, text]).expect("bench row");
            }
        }
        connection.execute_batch("COMMIT;").expect("commitbench");

        let high_df = high_df(&["de"]);
        let original = "\"de\"* OR \"contrato\"*";
        let pruned = prune_high_df_or_query(original, &high_df);
        assert_eq!(pruned.text, "\"contrato\"*");
        assert_eq!(pruned.pruned_terms, 1);

        let run = |expression: &str| -> Vec<u128> {
            let mut samples = Vec::with_capacity(30);
            for _ in 0..30 {
                let started = Instant::now();
                let count: i64 = connection
                    .query_row(
                        "SELECT COUNT(*) FROM (
                           SELECT rowid, bm25(bench_fts) AS rank
                           FROM bench_fts WHERE bench_fts MATCH ?1
                           ORDER BY rank LIMIT 10
                         )",
                        params![expression],
                        |row| row.get(0),
                    )
                    .expect("bench query");
                let elapsed = started.elapsed().as_micros();
                assert!(count > 0);
                samples.push(elapsed);
            }
            samples
        };
        // Warm the page cache before timing.
        let _ = run(original);
        let _ = run(&pruned.text);
        let mut baseline = run(original);
        let mut improved = run(&pruned.text);
        baseline.sort_unstable();
        improved.sort_unstable();
        let baseline_median = baseline[baseline.len() / 2];
        let improved_median = improved[improved.len() / 2];
        println!(
            "high_df_pruning_microbenchmark: 190k passages, unpruned p50 {baseline_median} us, pruned p50 {improved_median} us, ratio {:.2}x",
            baseline_median as f64 / improved_median.max(1) as f64
        );
        assert!(
            improved_median < baseline_median,
            "pruning must reduce the postings walk (baseline {baseline_median} us, pruned {improved_median} us)"
        );
    }

    fn terms_are_parseable(expression: &str) -> bool {
        terms(expression).is_some()
    }

    #[test]
    fn out_of_range_parameters_are_rejected() {
        // SPEC-0010-R34: never silently clamp a bad pair.
        for parameters in [
            Bm25Parameters { k1: -0.1, b: 0.75 },
            Bm25Parameters {
                k1: f64::NAN,
                b: 0.75,
            },
            Bm25Parameters { k1: 1.2, b: -0.1 },
            Bm25Parameters { k1: 1.2, b: 1.1 },
            Bm25Parameters {
                k1: 1.2,
                b: f64::INFINITY,
            },
        ] {
            assert!(parameters.validate().is_err(), "{parameters:?}");
        }
        assert!(Bm25Parameters::FTS5_DEFAULT.validate().is_ok());
    }
}
