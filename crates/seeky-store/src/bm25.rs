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

use seeky_core::Bm25Parameters;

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

/// Decompose the ranking pipeline's lexical expression into its terms.
///
/// Returns `None` for an expression this module does not understand (a `NEAR`,
/// `NOT`, column filter, or nested phrase), so the caller keeps the built-in
/// scorer instead of guessing.
pub(crate) fn terms(expression: &str) -> Option<Vec<Term>> {
    let mut terms: Vec<Term> = Vec::new();
    for part in expression.split(" OR ") {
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
        let term = Term { text, prefix };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    if terms.is_empty() { None } else { Some(terms) }
}

/// Fold one token the way FTS5's `unicode61 remove_diacritics 2` does for the
/// Latin scripts Seeky ships for: lowercase, then strip the diacritic that the
/// tokenizer would remove. Unknown scripts keep their code points.
fn fold_token(token: &str) -> String {
    let mut folded = String::with_capacity(token.len());
    for character in token.chars() {
        // An NFD input carries the accent as a separate combining mark. FTS5
        // `remove_diacritics 2` composes/strips it, so dropping the mark here
        // keeps the Rust term frequency aligned with the stored tokens.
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
    folded
}

fn is_combining_mark(character: char) -> bool {
    matches!(character as u32,
        0x0300..=0x036F
        | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF
        | 0x20D0..=0x20FF
        | 0xFE20..=0xFE2F)
}

/// Count one decomposed term's occurrences in a passage.
///
/// Terms are folded and each alphanumeric run is one token, matching the
/// `unicode61` tokenizer the analyzer records. A prefix term counts tokens that
/// start with it; a quoted term counts exact tokens.
#[must_use]
pub(crate) fn term_frequency(text: &str, term: &Term) -> u64 {
    let mut frequency = 0_u64;
    for token in
        text.split(|character: char| !character.is_alphanumeric() && !is_combining_mark(character))
    {
        if token.is_empty() {
            continue;
        }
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

        // SPEC-0010-R34: every admissible pair yields a finite, non-negative
        // score, and a longer document never scores higher as b grows.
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
