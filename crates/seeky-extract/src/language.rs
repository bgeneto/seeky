//! Native language identification (SPEC-0008-R14, §5.6).
//!
//! The identifier is native and non-neural: it scores a small closed-class word
//! list per language plus a few script hints, and it returns `Unknown` below
//! the documented confidence floor. It is deterministic and uses no file name,
//! folder, or path. §7 Q7 leaves the *library choice* to WP-3.9; this module
//! produces the field WP-3.4 must fill (`Block.language`,
//! `ExtractedDocument.language`) and can be swapped without touching a caller.

use seeky_core::{LanguageGuess, LanguageIdentifier};

/// Default minimum characters before a guess is attempted (§4.5).
pub const MIN_CHARS: usize = 40;

/// Default confidence below which the guess is `Unknown` (§4.5).
pub const CONFIDENCE_FLOOR: f32 = 0.5;

/// One supported language's closed-class evidence.
struct Evidence {
    tag: &'static str,
    stopwords: &'static [&'static str],
    /// Characters that strongly suggest the language.
    hints: &'static [(char, f32)],
}

const LANGUAGES: &[Evidence] = &[
    Evidence {
        tag: "pt",
        stopwords: &[
            "a", "o", "os", "as", "de", "do", "da", "dos", "das", "que", "e", "é", "em", "no",
            "na", "nos", "nas", "um", "uma", "para", "com", "por", "se", "não", "mais", "como",
            "mas", "ao", "aos", "à", "às", "pelo", "pela", "este", "esta", "isso", "são",
        ],
        hints: &[
            ('ã', 3.0),
            ('õ', 3.0),
            ('ç', 1.5),
            ('á', 1.0),
            ('â', 1.0),
            ('ê', 1.0),
        ],
    },
    Evidence {
        tag: "en",
        stopwords: &[
            "the", "a", "an", "of", "to", "and", "in", "is", "are", "was", "were", "for", "on",
            "with", "that", "this", "it", "as", "by", "at", "from", "or", "be", "not", "have",
            "has", "will", "shall", "which", "its",
        ],
        hints: &[],
    },
    Evidence {
        tag: "es",
        stopwords: &[
            "el", "la", "los", "las", "de", "del", "que", "y", "en", "un", "una", "para", "con",
            "por", "se", "no", "es", "son", "como", "más", "pero", "al", "su", "sus", "este",
            "esta", "eso", "son",
        ],
        hints: &[('ñ', 3.0), ('¿', 2.0), ('¡', 2.0)],
    },
    Evidence {
        tag: "fr",
        stopwords: &[
            "le", "la", "les", "de", "des", "du", "que", "et", "en", "un", "une", "pour", "avec",
            "par", "se", "ne", "pas", "plus", "comme", "mais", "au", "aux", "ce", "cette", "sont",
        ],
        hints: &[('ç', 2.0), ('œ', 3.0), ('è', 1.0), ('ê', 1.0)],
    },
    Evidence {
        tag: "de",
        stopwords: &[
            "der", "die", "das", "und", "von", "zu", "den", "dem", "des", "ist", "sind", "nicht",
            "mit", "für", "auf", "ein", "eine", "einen", "im", "in", "als", "auch", "werden",
            "wird", "oder", "bei",
        ],
        hints: &[('ß', 3.0), ('ü', 1.5), ('ö', 1.5), ('ä', 1.5)],
    },
];

/// The native language identifier.
#[derive(Clone, Copy, Debug)]
pub struct HeuristicLanguageIdentifier {
    /// Minimum characters before a guess is attempted.
    pub min_chars: usize,
    /// Confidence below which the guess is `Unknown`.
    pub confidence_floor: f32,
}

impl HeuristicLanguageIdentifier {
    /// Identifier with the §4.5 defaults.
    #[must_use]
    pub fn new() -> Self {
        // The defaults are the documented ones; a caller may override them.
        Self::with_thresholds(MIN_CHARS, CONFIDENCE_FLOOR)
    }

    /// Identifier with explicit thresholds.
    #[must_use]
    pub fn with_thresholds(min_chars: usize, confidence_floor: f32) -> Self {
        Self {
            min_chars,
            confidence_floor,
        }
    }
}

impl Default for HeuristicLanguageIdentifier {
    fn default() -> Self {
        Self::new()
    }
}

impl LanguageIdentifier for HeuristicLanguageIdentifier {
    fn identify(&self, text: &str) -> LanguageGuess {
        if text.chars().count() < self.min_chars {
            return LanguageGuess::unknown();
        }
        let mut closed_class: Vec<u32> = vec![0; LANGUAGES.len()];
        let mut hints: Vec<f32> = vec![0.0; LANGUAGES.len()];
        let mut words = 0usize;
        for word in text.split(|character: char| !character.is_alphabetic()) {
            if word.is_empty() {
                continue;
            }
            words += 1;
            let lowered = word.to_lowercase();
            for (index, evidence) in LANGUAGES.iter().enumerate() {
                if evidence.stopwords.contains(&lowered.as_str()) {
                    closed_class[index] = closed_class[index].saturating_add(1);
                }
            }
        }
        for (index, evidence) in LANGUAGES.iter().enumerate() {
            for (hint, weight) in evidence.hints {
                let hits = text.chars().filter(|character| character == hint).count();
                if hits > 0 {
                    hints[index] += weight * (hits as f32).sqrt();
                }
            }
        }
        if words == 0 {
            return LanguageGuess::unknown();
        }
        let scores: Vec<f32> = closed_class
            .iter()
            .zip(&hints)
            .map(|(closed, hint)| *closed as f32 + hint)
            .collect();
        let mut best = 0usize;
        for index in 1..scores.len() {
            if scores[index] > scores[best] {
                best = index;
            }
        }
        // Closed-class words are the evidence; an accent alone never labels a
        // text (§5.6).
        if closed_class[best] < 3 {
            return LanguageGuess::unknown();
        }
        let total: f32 = scores.iter().sum();
        if total <= 0.0 {
            return LanguageGuess::unknown();
        }
        let share = (scores[best] / total).clamp(0.0, 1.0);
        let density = (closed_class[best] as f32 / words as f32).clamp(0.0, 1.0);
        let confidence = (share * (0.5 + density)).clamp(0.0, 1.0);
        if confidence < self.confidence_floor {
            return LanguageGuess::unknown();
        }
        LanguageGuess {
            tag: LANGUAGES[best].tag.to_string(),
            confidence,
            unknown: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identifier() -> HeuristicLanguageIdentifier {
        HeuristicLanguageIdentifier::new()
    }

    // SPEC-0008-R14: Portuguese and English text is identified.
    #[test]
    fn language_id_detects_portuguese_and_english() {
        let identifier = identifier();
        let portuguese = "O contrato de renovação não foi assinado pela empresa, mas o prazo \
                          para a resposta é de trinta dias e o valor não muda.";
        let english = "The renewal contract was not signed by the company, but the deadline for \
                       the answer is thirty days and the amount does not change.";
        let pt = identifier.identify(portuguese);
        let en = identifier.identify(english);
        assert_eq!(pt.tag, "pt", "pt={pt:?}");
        assert_eq!(en.tag, "en", "en={en:?}");
        assert!(!pt.unknown && !en.unknown);
    }

    // SPEC-0008-R14: a short block is Unknown, never guessed.
    #[test]
    fn short_block_is_unknown_not_guessed() {
        let guess = identifier().identify("Renewal");
        assert!(guess.unknown);
        assert_eq!(guess.tag, "und");
        assert_eq!(guess.confidence, 0.0);
    }

    // SPEC-0008-R14: a long text of proper names is not labelled from an accent
    // alone.
    #[test]
    fn accent_only_text_is_below_the_floor() {
        let guess = identifier().identify("José João Conceição Amâncio Gonçalves Nóbrega");
        assert!(guess.unknown, "guess={guess:?}");
    }

    // SPEC-0008-R14: the same text always yields the same guess.
    #[test]
    fn language_id_is_deterministic_and_path_independent() {
        let identifier = identifier();
        let text = "A empresa não respondeu ao pedido de renovação dentro do prazo previsto.";
        let first = identifier.identify(text);
        for _ in 0..8 {
            assert_eq!(identifier.identify(text), first);
        }
        // The identifier only sees text, never a name or a path.
        assert_eq!(identifier.identify(text), first);
    }

    // SPEC-0008-R15: an unsupported language is not an error, just Unknown.
    #[test]
    fn unsupported_language_is_unknown() {
        let guess =
            identifier().identify("日本語のテキストがここにありますが、これは対応していません。");
        assert!(guess.unknown);
    }
}
