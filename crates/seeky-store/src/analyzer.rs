//! Lexical analyzer specifications for the WP-2.7 engine and analyzer
//! bake-off.
//!
//! The analyzer belongs to a lexical instance's `BackendChoice.config`
//! ("analyzer inside", SPEC-0006 section 4.4), so a variant is a distinct
//! generation component with its own `build_key`: two analyzers never share one
//! FTS5 table, and switching one is a generation change, not a query flag.
//!
//! The as-built default,
//! `{"tokenizer":"unicode61 remove_diacritics 2"}`, maps to
//! [`LexicalAnalyzer::Fts5Unicode61`] with `remove_diacritics = 2` and renders
//! exactly the DDL the store has always created (SPEC-0006-R23). Every other
//! member is a bake-off variant: the FTS5 trigram tokenizer, the FTS5 `porter`
//! English stemmer, and the Tantivy per-language pipeline (English and
//! Portuguese Snowball stemming, stopwords, ASCII folding).
//!
//! Only the fixed clause strings below ever reach SQL. A configuration that is
//! not one of the known shapes is a typed error, never interpolated text.

use serde_json::{Map, Value, json};

/// Language of a stemmed analyzer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AnalyzerLanguage {
    /// English (`pt` and `en` are the launch languages, P5).
    En,
    /// Portuguese.
    Pt,
}

impl AnalyzerLanguage {
    /// Two-letter code used in configuration and reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Pt => "pt",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "en" => Some(Self::En),
            "pt" => Some(Self::Pt),
            _ => None,
        }
    }
}

/// One analyzer variant a lexical instance can be built with.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum LexicalAnalyzer {
    /// FTS5 `unicode61`; `remove_diacritics` is 0 (sensitive) or 2 (folded).
    Fts5Unicode61 {
        /// `remove_diacritics` argument of the tokenizer.
        remove_diacritics: u8,
    },
    /// FTS5 `porter` (English Snowball stemming).
    ///
    /// The tokenizer takes no diacritic argument in current SQLite builds, so
    /// this ablation measures stemming alone on an English corpus.
    Fts5Porter,
    /// FTS5 `trigram`: substring and identifier matching over 3-grams.
    Fts5Trigram {
        /// `remove_diacritics` argument of the tokenizer.
        remove_diacritics: u8,
        /// Whether the tokenizer keeps case (`case_sensitive 1`).
        case_sensitive: bool,
    },
    /// Tantivy pipeline: simple tokenizer, lowercase, ASCII folding, optional
    /// stopwords and Snowball stemming for the instance language.
    Tantivy {
        /// Language of the stopword list and the stemmer.
        language: AnalyzerLanguage,
        /// Whether Snowball stemming is applied.
        stemming: bool,
        /// Whether the language stopword list is applied.
        stopwords: bool,
    },
}

/// Configuration string of the as-built analyzer.
pub const DEFAULT_ANALYZER_CONFIG: &str = r#"{"tokenizer":"unicode61 remove_diacritics 2"}"#;

/// A configuration that does not name a known analyzer variant.
#[derive(Debug, thiserror::Error)]
pub enum AnalyzerError {
    /// The configuration is not a JSON object.
    #[error("analyzer config is not a JSON object")]
    NotAnObject,
    /// The object has no `tokenizer` member.
    #[error("analyzer config has no tokenizer")]
    MissingTokenizer,
    /// The `tokenizer` member names no known analyzer.
    #[error("unknown analyzer tokenizer {0:?}")]
    UnknownTokenizer(String),
    /// The object carries a member this analyzer does not define.
    #[error("analyzer config has an unknown member {0:?}")]
    UnknownMember(String),
    /// A member has the wrong type or an out-of-range value.
    #[error("analyzer config member {0:?} has an invalid value")]
    InvalidValue(&'static str),
}

impl LexicalAnalyzer {
    /// The as-built analyzer: FTS5 `unicode61 remove_diacritics 2`.
    pub const DEFAULT: Self = Self::Fts5Unicode61 {
        remove_diacritics: 2,
    };

    /// Parse a `BackendChoice.config` string.
    ///
    /// # Errors
    ///
    /// [`AnalyzerError`] when the string is not one of the known variants.
    pub fn parse(config: &str) -> Result<Self, AnalyzerError> {
        let value: Value = serde_json::from_str(config).map_err(|_| AnalyzerError::NotAnObject)?;
        let object = value.as_object().ok_or(AnalyzerError::NotAnObject)?;
        let tokenizer = match object.get("tokenizer") {
            Some(Value::String(tokenizer)) => tokenizer.as_str(),
            Some(_) => return Err(AnalyzerError::InvalidValue("tokenizer")),
            None => return Err(AnalyzerError::MissingTokenizer),
        };
        // The deployed default spells the arguments inside the tokenizer name.
        if tokenizer == "unicode61 remove_diacritics 2" {
            reject_members(object, &["tokenizer"])?;
            return Ok(Self::DEFAULT);
        }
        match tokenizer {
            "unicode61" => {
                reject_members(object, &["tokenizer", "remove_diacritics"])?;
                let remove = remove_diacritics(object)?;
                Ok(Self::Fts5Unicode61 {
                    remove_diacritics: remove,
                })
            }
            "porter" => {
                reject_members(object, &["tokenizer"])?;
                Ok(Self::Fts5Porter)
            }
            "trigram" => {
                reject_members(
                    object,
                    &["tokenizer", "remove_diacritics", "case_sensitive"],
                )?;
                let remove = remove_diacritics(object)?;
                let case_sensitive = match object.get("case_sensitive") {
                    None => false,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => return Err(AnalyzerError::InvalidValue("case_sensitive")),
                };
                Ok(Self::Fts5Trigram {
                    remove_diacritics: remove,
                    case_sensitive,
                })
            }
            "tantivy" => {
                reject_members(object, &["tokenizer", "language", "stemming", "stopwords"])?;
                let language = match object.get("language") {
                    Some(Value::String(value)) => AnalyzerLanguage::parse(value)
                        .ok_or(AnalyzerError::InvalidValue("language"))?,
                    Some(_) => return Err(AnalyzerError::InvalidValue("language")),
                    None => return Err(AnalyzerError::InvalidValue("language")),
                };
                Ok(Self::Tantivy {
                    language,
                    stemming: boolean(object, "stemming")?,
                    stopwords: boolean(object, "stopwords")?,
                })
            }
            other => Err(AnalyzerError::UnknownTokenizer(other.to_string())),
        }
    }

    /// Canonical configuration string of this analyzer.
    ///
    /// The default keeps the as-built literal so an unchanged store keeps its
    /// `build_key` (SPEC-0006-R23).
    #[must_use]
    pub fn config_json(self) -> String {
        let value = match self {
            Self::Fts5Unicode61 {
                remove_diacritics: 2,
            } => return DEFAULT_ANALYZER_CONFIG.to_string(),
            Self::Fts5Unicode61 { remove_diacritics } => json!({
                "tokenizer": "unicode61",
                "remove_diacritics": remove_diacritics,
            }),
            Self::Fts5Porter => json!({
                "tokenizer": "porter",
            }),
            Self::Fts5Trigram {
                remove_diacritics,
                case_sensitive,
            } => json!({
                "tokenizer": "trigram",
                "remove_diacritics": remove_diacritics,
                "case_sensitive": case_sensitive,
            }),
            Self::Tantivy {
                language,
                stemming,
                stopwords,
            } => json!({
                "tokenizer": "tantivy",
                "language": language.as_str(),
                "stemming": stemming,
                "stopwords": stopwords,
            }),
        };
        value.to_string()
    }

    /// The FTS5 `tokenize=` argument, or `None` for an external backend.
    ///
    /// The string is a fixed member of this enum, so it is safe to place in
    /// DDL; it is never derived from stored text.
    #[must_use]
    pub fn fts5_clause(self) -> Option<&'static str> {
        match self {
            Self::Fts5Unicode61 {
                remove_diacritics: 2,
            } => Some("unicode61 remove_diacritics 2"),
            Self::Fts5Unicode61 {
                remove_diacritics: 0,
            } => Some("unicode61 remove_diacritics 0"),
            Self::Fts5Unicode61 { .. } => None,
            Self::Fts5Porter => Some("porter"),
            Self::Fts5Trigram {
                remove_diacritics: 1,
                case_sensitive: false,
            } => Some("trigram remove_diacritics 1"),
            Self::Fts5Trigram {
                remove_diacritics: 1,
                case_sensitive: true,
            } => Some("trigram remove_diacritics 1 case_sensitive 1"),
            Self::Fts5Trigram {
                remove_diacritics: 0,
                case_sensitive: false,
            } => Some("trigram remove_diacritics 0"),
            Self::Fts5Trigram {
                remove_diacritics: 0,
                case_sensitive: true,
            } => Some("trigram remove_diacritics 0 case_sensitive 1"),
            Self::Fts5Trigram { .. } => None,
            Self::Tantivy { .. } => None,
        }
    }

    /// The backend name recorded in `index_instances.backend`.
    #[must_use]
    pub const fn backend_name(self) -> &'static str {
        match self {
            Self::Fts5Unicode61 { .. } | Self::Fts5Porter => "fts5",
            Self::Fts5Trigram { .. } => "fts5-trigram",
            Self::Tantivy { .. } => "tantivy",
        }
    }

    /// Whether the variant runs outside SQLite and owns its own files.
    #[must_use]
    pub const fn is_external(self) -> bool {
        matches!(self, Self::Tantivy { .. })
    }

    /// Whether the variant matches substrings through 3-grams.
    #[must_use]
    pub const fn is_trigram(self) -> bool {
        matches!(self, Self::Fts5Trigram { .. })
    }

    /// Whether the variant warns that a term shorter than a trigram cannot
    /// match (the trigram tokenizer's hard limit).
    #[must_use]
    pub const fn min_term_chars(self) -> usize {
        if self.is_trigram() { 3 } else { 0 }
    }

    /// Whether `backend` is the recorded backend name this analyzer needs.
    #[must_use]
    pub fn matches_backend(self, backend: &str) -> bool {
        self.backend_name() == backend
    }
}

fn reject_members(object: &Map<String, Value>, allowed: &[&str]) -> Result<(), AnalyzerError> {
    for member in object.keys() {
        if !allowed.contains(&member.as_str()) {
            return Err(AnalyzerError::UnknownMember(member.clone()));
        }
    }
    Ok(())
}

fn remove_diacritics(object: &Map<String, Value>) -> Result<u8, AnalyzerError> {
    match object.get("remove_diacritics") {
        None => Ok(1),
        Some(Value::Number(number)) => match number.as_u64() {
            Some(0) => Ok(0),
            Some(1) => Ok(1),
            Some(2) => Ok(2),
            _ => Err(AnalyzerError::InvalidValue("remove_diacritics")),
        },
        Some(_) => Err(AnalyzerError::InvalidValue("remove_diacritics")),
    }
}

fn boolean(object: &Map<String, Value>, member: &'static str) -> Result<bool, AnalyzerError> {
    match object.get(member) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(AnalyzerError::InvalidValue(member)),
    }
}

/// The distinct terms of a lexical query expression, in first-seen order.
///
/// The search pipeline hands the lexical channel an FTS5 expression of quoted
/// prefix terms (`"renewal"* OR "term"*`, SPEC-0002 section 9.5). A challenger
/// analyzer that has no prefix operator or a minimum term length reuses this
/// parser instead of re-deriving terms from raw query text. `min_chars` drops
/// terms the target tokenizer cannot match; quotes and the `*` operator are
/// consumed, so the result is safe to place in a quoted FTS5 phrase.
pub(crate) fn query_terms(text: &str, min_chars: usize) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();
    let push = |current: &mut String, terms: &mut Vec<String>| {
        let term = current.trim();
        if !term.is_empty()
            && term.chars().count() >= min_chars
            && !terms.iter().any(|seen| seen == term)
        {
            terms.push(term.to_string());
        }
        current.clear();
    };
    for character in text.chars() {
        if character.is_alphanumeric() {
            current.push(character);
        } else {
            push(&mut current, &mut terms);
        }
    }
    push(&mut current, &mut terms);
    terms
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn as_built_config_round_trips_unchanged() {
        // SPEC-0006-R23: the default config string and DDL stay byte-identical.
        let analyzer = LexicalAnalyzer::parse(DEFAULT_ANALYZER_CONFIG).expect("parse");
        assert_eq!(analyzer, LexicalAnalyzer::DEFAULT);
        assert_eq!(analyzer.config_json(), DEFAULT_ANALYZER_CONFIG);
        assert_eq!(
            analyzer.fts5_clause(),
            Some("unicode61 remove_diacritics 2")
        );
        assert_eq!(analyzer.backend_name(), "fts5");
        assert!(!analyzer.is_external());
    }

    #[test]
    fn every_variant_round_trips_through_its_config() {
        let variants = [
            LexicalAnalyzer::DEFAULT,
            LexicalAnalyzer::Fts5Unicode61 {
                remove_diacritics: 0,
            },
            LexicalAnalyzer::Fts5Porter,
            LexicalAnalyzer::Fts5Trigram {
                remove_diacritics: 1,
                case_sensitive: false,
            },
            LexicalAnalyzer::Fts5Trigram {
                remove_diacritics: 0,
                case_sensitive: true,
            },
            LexicalAnalyzer::Tantivy {
                language: AnalyzerLanguage::Pt,
                stemming: true,
                stopwords: true,
            },
        ];
        for variant in variants {
            let parsed = LexicalAnalyzer::parse(&variant.config_json()).expect("parse");
            assert_eq!(parsed, variant);
            assert_eq!(parsed.config_json(), variant.config_json());
            assert!(parsed.matches_backend(variant.backend_name()));
        }
    }

    #[test]
    fn unknown_or_malformed_configs_are_typed_errors() {
        for config in [
            "not json",
            "[]",
            "{}",
            r#"{"tokenizer":7}"#,
            r#"{"tokenizer":"unicode61; DROP TABLE passages"}"#,
            r#"{"tokenizer":"unicode61","remove_diacritics":3}"#,
            r#"{"tokenizer":"trigram","case_sensitive":"yes"}"#,
            r#"{"tokenizer":"tantivy","language":"de"}"#,
            r#"{"tokenizer":"tantivy","language":"pt","stemmer":true}"#,
        ] {
            assert!(LexicalAnalyzer::parse(config).is_err(), "accepted {config}");
        }
    }

    #[test]
    fn only_trigram_needs_three_characters() {
        let trigram = LexicalAnalyzer::Fts5Trigram {
            remove_diacritics: 1,
            case_sensitive: false,
        };
        assert_eq!(trigram.min_term_chars(), 3);
        assert_eq!(LexicalAnalyzer::DEFAULT.min_term_chars(), 0);
    }
}
