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

use seeky_core::BackendChoice;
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

    /// The language of an ISO 639-1 tag, lowercased; `None` for a tag this
    /// build cannot name (`und`, `es`, …).
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.to_ascii_lowercase().as_str() {
            "en" => Some(Self::En),
            "pt" => Some(Self::Pt),
            _ => None,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::from_tag(value)
    }

    /// The analyzer this build can specialize for the language, if any.
    ///
    /// FTS5 provides an English stemmer (`porter`) and no Portuguese stemmer, so
    /// only English has a language-specific analyzer in the default build. A
    /// language without one is indexed with the language-neutral analyzer, never
    /// with another language's stemmer (SPEC-0008 §5.6).
    #[must_use]
    pub const fn specialized_analyzer(self) -> Option<LexicalAnalyzer> {
        match self {
            Self::En => Some(LexicalAnalyzer::Fts5Porter),
            Self::Pt => None,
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
                reject_members(object, &["tokenizer", "language"])?;
                // A recorded language scope must be one the tokenizer can serve:
                // the FTS5 porter tokenizer stems English only, so a `pt` (or any
                // other) scope is a typed error, never a silently wrong index.
                match object.get("language") {
                    None => {}
                    Some(Value::String(tag)) if tag == "en" => {}
                    Some(_) => return Err(AnalyzerError::InvalidValue("language")),
                }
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

    /// The `tokenizer` member of a configuration string, as opposed to the FTS5
    /// `tokenize=` clause.
    #[must_use]
    pub const fn backend_tokenizer(self) -> &'static str {
        match self {
            Self::Fts5Unicode61 { .. } => "unicode61",
            Self::Fts5Porter => "porter",
            Self::Fts5Trigram { .. } => "trigram",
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

/// How the single analyzer of a text generation is chosen from the corpus
/// languages (SPEC-0008-R15/R16; SPEC-0006 §4.3; ADR-0030 decision 1).
///
/// The text generation keeps exactly one lexical analyzer configuration, so
/// routing is a build-time decision over the corpus, never a per-passage choice
/// (SPEC-0008 §5.6, §7 Q15). The routed configuration is recorded in the
/// component's `BackendChoice.config`, which is part of the lexical build key and
/// of the generation recipe: a different route is a different component with its
/// own FTS5 table, while the embedding space — and therefore every cached vector
/// — is unchanged (SPEC-0008-R16, SPEC-0006-R31).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AnalyzerRouting {
    /// One language-neutral analyzer for every passage, whatever the language.
    /// This is the 1.0 default and the only choice for a mixed or unsupported
    /// corpus.
    Uniform,
    /// A language-specific analyzer, recorded in the configuration, chosen for a
    /// corpus whose documents are all in that language.
    Language(AnalyzerLanguage),
}

impl AnalyzerRouting {
    /// The as-built language-neutral analyzer.
    pub const DEFAULT: Self = Self::Uniform;

    /// The analyzer this routing installs.
    #[must_use]
    pub const fn analyzer(self) -> LexicalAnalyzer {
        match self {
            Self::Uniform => LexicalAnalyzer::DEFAULT,
            // `Language` is only built for a language that has a specialized
            // analyzer (`AnalyzerPolicy::route`), so this never falls back.
            Self::Language(language) => match language.specialized_analyzer() {
                Some(analyzer) => analyzer,
                None => LexicalAnalyzer::DEFAULT,
            },
        }
    }

    /// The language the configuration is scoped to, when it is not neutral.
    #[must_use]
    pub const fn language(self) -> Option<AnalyzerLanguage> {
        match self {
            Self::Uniform => None,
            Self::Language(language) => Some(language),
        }
    }

    /// Canonical configuration string, recorded in the generation recipe.
    ///
    /// The uniform route renders the as-built literal unchanged, so an existing
    /// store keeps its lexical build key (SPEC-0006-R23). A language without a
    /// specialized analyzer renders the neutral configuration too: no language is
    /// recorded for an analyzer that is not scoped to one.
    #[must_use]
    pub fn config_json(self) -> String {
        match self {
            Self::Language(language) if language.specialized_analyzer().is_some() => json!({
                "tokenizer": self.analyzer().backend_tokenizer(),
                "language": language.as_str(),
            })
            .to_string(),
            Self::Uniform | Self::Language(_) => LexicalAnalyzer::DEFAULT.config_json(),
        }
    }

    /// The lexical component choice for a generation recipe.
    #[must_use]
    pub fn backend_choice(self) -> BackendChoice {
        let analyzer = self.analyzer();
        BackendChoice {
            backend: analyzer.backend_name().to_string(),
            backend_version: 1,
            config: self.config_json(),
        }
    }

    /// Parse a recorded configuration.
    ///
    /// A bare analyzer configuration is [`AnalyzerRouting::Uniform`] unless it is
    /// the `porter` tokenizer with a recorded `language` scope, which is
    /// [`AnalyzerRouting::Language`].
    ///
    /// # Errors
    ///
    /// [`AnalyzerError`] when the string is not one of the known variants or a
    /// recorded scope contradicts the tokenizer.
    pub fn parse(config: &str) -> Result<Self, AnalyzerError> {
        let analyzer = LexicalAnalyzer::parse(config)?;
        let Some(scope) = recorded_language(config)? else {
            return Ok(Self::Uniform);
        };
        if analyzer != LexicalAnalyzer::Fts5Porter {
            return Err(AnalyzerError::InvalidValue("language"));
        }
        AnalyzerLanguage::parse(&scope)
            .map(Self::Language)
            .ok_or(AnalyzerError::InvalidValue("language"))
    }
}

/// The corpus-language policy that picks the generation's one analyzer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum AnalyzerPolicy {
    /// Always the language-neutral as-built analyzer (the 1.0 default).
    #[default]
    Uniform,
    /// A language-specific analyzer when every document reports the same
    /// supported language *and* the build has an analyzer for it; a mixed,
    /// empty, or unsupported corpus stays uniform (SPEC-0008 §5.6, §7 Q15).
    ByDocumentLanguage,
}

impl AnalyzerPolicy {
    /// Route a corpus whose documents report `languages` to the generation's one
    /// analyzer configuration.
    ///
    /// The decision is deterministic and ignores unknown or unsupported tags: a
    /// corpus that is entirely `de` is neither an error nor a reason to pick an
    /// English stemmer, so it stays uniform and its passages are still indexed
    /// with the active analyzer.
    #[must_use]
    pub fn route(self, languages: &[&str]) -> AnalyzerRouting {
        if self == Self::Uniform {
            return AnalyzerRouting::Uniform;
        }
        let mut supported = languages
            .iter()
            .filter_map(|tag| AnalyzerLanguage::from_tag(tag));
        let Some(first) = supported.next() else {
            return AnalyzerRouting::Uniform;
        };
        if supported.any(|language| language != first) {
            // A mixed corpus cannot be served by one language-specific analyzer
            // under the single-analyzer constraint.
            return AnalyzerRouting::Uniform;
        }
        match first.specialized_analyzer() {
            Some(_) => AnalyzerRouting::Language(first),
            None => AnalyzerRouting::Uniform,
        }
    }
}

/// The `language` member of a configuration, when present.
fn recorded_language(config: &str) -> Result<Option<String>, AnalyzerError> {
    let value: Value = serde_json::from_str(config).map_err(|_| AnalyzerError::NotAnObject)?;
    let object = value.as_object().ok_or(AnalyzerError::NotAnObject)?;
    match object.get("language") {
        None => Ok(None),
        Some(Value::String(tag)) => Ok(Some(tag.clone())),
        Some(_) => Err(AnalyzerError::InvalidValue("language")),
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

    // SPEC-0008-R16: the analyzer configuration is part of the lexical build
    // key, while the embedding space - and therefore every cached vector - is
    // not.
    #[test]
    fn analyzer_config_is_part_of_the_lexical_build_key() {
        let chunking = crate::TEXT_CHUNKING_KEY;
        let uniform = AnalyzerRouting::Uniform;
        let routed = AnalyzerPolicy::ByDocumentLanguage.route(&["en"]);
        assert_eq!(
            routed,
            AnalyzerRouting::Language(AnalyzerLanguage::En),
            "an English-only corpus is routed to the English analyzer"
        );

        let uniform_key = crate::lexical_build_key(chunking, &uniform.backend_choice())
            .expect("uniform lexical key");
        let routed_key = crate::lexical_build_key(chunking, &routed.backend_choice())
            .expect("routed lexical key");
        assert_ne!(
            uniform_key, routed_key,
            "a different analyzer configuration is a different component"
        );
        assert_eq!(
            uniform_key,
            crate::lexical_build_key(chunking, &AnalyzerRouting::Uniform.backend_choice())
                .expect("same key"),
            "an unchanged configuration keeps its build key"
        );

        // The vectors are shared: the space key and the text vector build key
        // ignore the analyzer, so an analyzer change reuses every cached vector.
        let space = seeky_core::SpaceRecipe {
            space_id: "test/space".into(),
            model_id: "test/model".into(),
            revision: "r1".into(),
            dimension: 8,
            tokenizer_revision: "t1".into(),
            input_recipe_version: crate::TEXT_INPUT_RECIPE_VERSION,
            parity_group: "pg-test".into(),
            image_preprocessing: None,
        };
        let space_key = crate::space_key(&space).expect("space key");
        let choice = seeky_core::VectorChoice {
            modality: seeky_core::Modality::Text,
            backend: BackendChoice {
                backend: "exact-f32".into(),
                backend_version: 1,
                config: "{}".into(),
            },
            encoding: "f32le".into(),
            metric: seeky_core::Metric::Dot,
        };
        let uniform_vector =
            crate::generations::vector_build_key(&space_key, Some(chunking), &choice)
                .expect("uniform vector key");
        let routed_vector =
            crate::generations::vector_build_key(&space_key, Some(chunking), &choice)
                .expect("routed vector key");
        assert_eq!(
            uniform_vector, routed_vector,
            "the analyzer is not part of the vector build key"
        );
    }

    // SPEC-0008-R15/R16, §5.6: routing is explicit and recorded, and it never
    // picks a wrong-language analyzer for a corpus it cannot serve.
    #[test]
    fn language_routing_is_explicit_and_recorded() {
        let english = AnalyzerPolicy::ByDocumentLanguage.route(&["en", "en"]);
        assert_eq!(english, AnalyzerRouting::Language(AnalyzerLanguage::En));
        let config = english.config_json();
        assert!(config.contains(r#""tokenizer":"porter""#), "{config}");
        assert!(config.contains(r#""language":"en""#), "{config}");
        assert_eq!(
            AnalyzerRouting::parse(&config).expect("parse"),
            english,
            "the recorded route survives a round trip"
        );

        // Portuguese has no FTS5 stemmer: the neutral analyzer stays, and no
        // language is recorded for it.
        let portuguese = AnalyzerPolicy::ByDocumentLanguage.route(&["pt"]);
        assert_eq!(portuguese, AnalyzerRouting::Uniform);
        assert_eq!(portuguese.config_json(), DEFAULT_ANALYZER_CONFIG);

        // A mixed corpus cannot be served by one language-specific analyzer.
        assert_eq!(
            AnalyzerPolicy::ByDocumentLanguage.route(&["pt", "en"]),
            AnalyzerRouting::Uniform
        );
        // Unknown, unsupported, or empty corpora are not evidence.
        for languages in [&[][..], &["und"][..], &["de", "de"][..]] {
            assert_eq!(
                AnalyzerPolicy::ByDocumentLanguage.route(languages),
                AnalyzerRouting::Uniform
            );
        }
        // The default policy is the as-built analyzer, byte for byte.
        assert_eq!(
            AnalyzerPolicy::default().route(&["en"]),
            AnalyzerRouting::Uniform
        );
        assert_eq!(
            AnalyzerRouting::DEFAULT.backend_choice().config,
            DEFAULT_ANALYZER_CONFIG
        );

        // A recorded scope must be one the tokenizer can serve.
        for config in [
            r#"{"tokenizer":"porter","language":"pt"}"#,
            r#"{"tokenizer":"porter","language":7}"#,
            r#"{"tokenizer":"unicode61","language":"en"}"#,
            r#"{"tokenizer":"trigram","remove_diacritics":1,"language":"en"}"#,
        ] {
            assert!(AnalyzerRouting::parse(config).is_err(), "accepted {config}");
        }
        // The pre-routing bare form still parses, as the neutral route.
        assert_eq!(
            AnalyzerRouting::parse(&LexicalAnalyzer::Fts5Porter.config_json()).expect("parse"),
            AnalyzerRouting::Uniform
        );
    }
}
