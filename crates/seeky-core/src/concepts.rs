//! The words of a query as the analyzer reads them (ADR-0109, SPEC-0010-R78).
//!
//! The analyzer builds the list. The full text, the names, the class of the
//! query, the snippet, and the previews read it, and split no query themselves.

use crate::is_combining_mark;
use std::fmt;

/// The most concepts that one query has.
pub const MAX_CONCEPTS: usize = 64;

/// One word of a query with every form in which a text or a name may say it
/// (SPEC-0010-R78).
#[derive(Clone, Eq, PartialEq)]
pub struct Concept {
    /// The word as the person typed it, NFC. Text of the query: never logged.
    pub word: String,
    /// Folded, without duplicates; the first one is the word itself. Tokens in
    /// a row are separated by one space.
    pub forms: Vec<String>,
    /// What the word is.
    pub kind: ConceptKind,
    /// When the start of the word is searched too.
    pub start: WordStart,
}

/// What one concept is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConceptKind {
    /// An ordinary word, a number, or a date.
    Word,
    /// A code (SPEC-0010-R83).
    Code,
    /// A code that is a path: names match it in the whole path below the root.
    Path,
}

impl ConceptKind {
    /// Whether this is a code, a path included.
    pub const fn is_code(self) -> bool {
        matches!(self, Self::Code | Self::Path)
    }
}

/// When the start of a word is searched (SPEC-0010-R82).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordStart {
    /// Numbers, codes, single characters, the words of a strict query, and
    /// function words.
    Never,
    /// When the index does not have the word, or has no other form of it.
    WhenAlone,
    /// The word that the person is typing.
    Typing,
}

impl Concept {
    /// Whether an index that has the words of `has` searches the start of this
    /// word (SPEC-0010-R82). It is about the first form, the word itself; for a
    /// code that is being typed, about each of its forms.
    pub fn by_its_start(&self, has: impl Fn(&str) -> bool) -> bool {
        match self.start {
            WordStart::Never => false,
            WordStart::Typing => true,
            WordStart::WhenAlone => {
                let mut forms = self.forms.iter();
                forms
                    .next()
                    .is_some_and(|word| !has(word) || !forms.any(|form| has(form)))
            }
        }
    }
}

/// The pieces of one run of letters and digits, cut where a small letter meets
/// a capital one and where letters meet digits (SPEC-0010-R80). An ordinal
/// (`1º`, `2ª`, `1o`, `10a`) stays one piece. The run is read as typed, before
/// the fold, because the capitals say where a word starts. The analyzer and the
/// table of names cut with this one function.
pub fn pieces(run: &str) -> impl Iterator<Item = &str> {
    let mut characters = run.char_indices();
    let mut start = 0;
    let mut previous: Option<char> = None;
    let mut ordinal = false;
    std::iter::from_fn(move || {
        for (at, character) in characters.by_ref() {
            if is_combining_mark(character) {
                continue;
            }
            let cut = previous.replace(character).is_some_and(|previous| {
                if ordinal {
                    ordinal = false;
                    return true;
                }
                // `o` and `a` make an ordinal only at the end: `3am` is not one.
                ordinal = previous.is_numeric()
                    && (matches!(character, 'º' | 'ª')
                        || (matches!(character, 'o' | 'a') && at + 1 == run.len()));
                !ordinal
                    && (previous.is_numeric() != character.is_numeric()
                        || (previous.is_lowercase() && character.is_uppercase()))
            });
            if cut {
                let piece = &run[start..at];
                start = at;
                return Some(piece);
            }
        }
        let rest = &run[start..];
        start = run.len();
        (!rest.is_empty()).then_some(rest)
    })
}

/// The text of the query stays out of logs (SPEC-0017).
impl fmt::Debug for Concept {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Concept")
            .field("word_len", &self.word.len())
            .field("forms", &self.forms.len())
            .field("kind", &self.kind)
            .field("start", &self.start)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn concept(start: WordStart) -> Concept {
        Concept {
            word: "contrato".into(),
            forms: vec!["contrato".into(), "contratos".into()],
            kind: ConceptKind::Word,
            start,
        }
    }

    #[test]
    fn the_start_is_searched_only_when_the_word_is_alone_or_being_typed() {
        // SPEC-0010-R82.
        let both = |word: &str| matches!(word, "contrato" | "contratos");
        let only_word = |word: &str| word == "contrato";
        let only_plural = |word: &str| word == "contratos";
        let nothing = |_: &str| false;

        let alone = concept(WordStart::WhenAlone);
        assert!(!alone.by_its_start(both));
        assert!(alone.by_its_start(only_word));
        assert!(alone.by_its_start(only_plural));
        assert!(alone.by_its_start(nothing));

        assert!(concept(WordStart::Typing).by_its_start(both));
        assert!(!concept(WordStart::Never).by_its_start(nothing));
    }

    #[test]
    fn a_run_is_cut_at_capitals_and_digits() {
        // SPEC-0010-R80.
        for (run, expected) in [
            ("NotaFiscal123", &["Nota", "Fiscal", "123"][..]),
            ("eSocial", &["e", "Social"]),
            ("NOTA", &["NOTA"]),
            ("xt6578", &["xt", "6578"]),
            ("1º", &["1º"]),
            ("2ªfeira", &["2ª", "feira"]),
            ("10a", &["10a"]),
            ("3am", &["3", "am"]),
            ("25ºC", &["25º", "C"]),
            ("Ac\u{327}a\u{303}o2024", &["Ac\u{327}a\u{303}o", "2024"]),
            ("中国合同", &["中国合同"]),
            ("", &[]),
        ] {
            assert_eq!(pieces(run).collect::<Vec<_>>(), expected, "{run}");
        }
    }

    #[test]
    fn a_path_is_a_code_too() {
        assert!(ConceptKind::Code.is_code());
        assert!(ConceptKind::Path.is_code());
        assert!(!ConceptKind::Word.is_code());
    }

    #[test]
    fn debug_output_has_no_text_of_the_query() {
        let shown = format!("{:?}", concept(WordStart::Never));
        assert!(!shown.contains("contrato"), "{shown}");
    }
}
