//! The highlights of one passage (SPEC-0011 §4.4, R3, R9, R10).
//!
//! The places are those of the one matcher of the words of a query
//! ([`QueryWords`]), which the previews use too (ADR-0109 decision 10). Here
//! they only move to grapheme boundaries and get their kind.

use seeky_core::{HighlightKind, QueryWords};

/// One highlight: a half-open **character** range relative to the passage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Match {
    /// Inclusive character start.
    pub(super) start: u32,
    /// Exclusive character end.
    pub(super) end: u32,
    /// Whether the text is a form of the query, letter for letter.
    pub(super) kind: HighlightKind,
}

/// The places of the words in `chars`, sorted and apart. `boundaries` are the
/// grapheme boundaries of the passage. With `folded = false` only the places
/// that say a form letter for letter are reported
/// (`snippets.highlight_folded = false`).
pub(super) fn matches(
    words: &QueryWords,
    chars: &[char],
    boundaries: &[u32],
    folded: bool,
) -> Vec<Match> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for (start, end) in words.ranges(chars) {
        let start = super::grapheme_floor(boundaries, u32::try_from(start).unwrap_or(u32::MAX));
        let end = super::grapheme_ceil(boundaries, u32::try_from(end).unwrap_or(u32::MAX));
        match ranges.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => ranges.push((start, end)),
        }
    }
    ranges
        .into_iter()
        .filter_map(|(start, end)| {
            let kind = if words.is_form(chars.get(start as usize..end as usize)?) {
                HighlightKind::Exact
            } else {
                HighlightKind::Folded
            };
            (folded || kind == HighlightKind::Exact).then_some(Match { start, end, kind })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{Concept, ConceptKind, WordStart};
    use unicode_segmentation::UnicodeSegmentation;

    /// The words of a query with one form each.
    fn words(forms: &[&str]) -> QueryWords {
        let concepts: Vec<Concept> = forms
            .iter()
            .map(|form| Concept {
                word: (*form).to_string(),
                forms: vec![(*form).to_string()],
                kind: ConceptKind::Word,
                start: WordStart::Never,
            })
            .collect();
        QueryWords::new(&concepts, &[])
    }

    fn found(text: &str, forms: &[&str], folded: bool) -> Vec<(String, HighlightKind)> {
        let chars: Vec<char> = text.chars().collect();
        let mut boundaries = vec![0];
        for grapheme in text.graphemes(true) {
            let before = boundaries.last().copied().unwrap_or(0);
            boundaries.push(before + u32::try_from(grapheme.chars().count()).unwrap_or(0));
        }
        matches(&words(forms), &chars, &boundaries, folded)
            .into_iter()
            .map(|hit| {
                let text = chars[hit.start as usize..hit.end as usize].iter().collect();
                (text, hit.kind)
            })
            .collect()
    }

    fn texts(text: &str, forms: &[&str]) -> Vec<String> {
        found(text, forms, true)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    #[test]
    fn folded_matches_map_back_to_the_original_text() {
        // SPEC-0011-R9: a folded match covers the original characters, accents
        // and case included.
        assert_eq!(
            found(
                "A Renovação do Orçamento",
                &["renovacao", "orcamento"],
                true
            ),
            [
                ("Renovação".to_string(), HighlightKind::Folded),
                ("Orçamento".to_string(), HighlightKind::Folded),
            ]
        );
    }

    #[test]
    fn exact_matches_are_tagged_exact() {
        // SPEC-0011-R9: a form that occurs letter for letter is `Exact`.
        assert_eq!(
            found("the index of the index", &["index"], true),
            vec![("index".to_string(), HighlightKind::Exact); 2]
        );
    }

    #[test]
    fn a_form_is_a_whole_word() {
        // SPEC-0011-R9: not inside `reindex`, and no start of `indexação`.
        assert_eq!(
            texts("index reindex Index INDEX indexação", &["index"]),
            ["index", "Index", "INDEX"]
        );
        // A form that is refused inside a word hides none that comes after it.
        assert_eq!(texts("xfoo-bar", &["foo-bar", "bar"]), ["bar"]);
    }

    #[test]
    fn the_longest_of_the_forms_at_a_place_wins() {
        // SPEC-0011 §4.4.
        assert_eq!(
            texts("annual report", &["annual", "annual report"]),
            ["annual report"]
        );
        assert_eq!(
            texts("annual reports", &["annual", "annual report"]),
            ["annual"]
        );
    }

    #[test]
    fn words_in_scripts_without_spaces_are_found_inside_a_run() {
        // SPEC-0011-R12.
        assert_eq!(texts("建立索引的方法是快速的", &["索引"]), ["索引"]);
    }

    #[test]
    fn exact_only_mode_ignores_case_and_diacritics() {
        // §4.4: `highlight_folded = false` only reports letter for letter.
        assert_eq!(
            found("Renovação e renovacao", &["renovacao"], false),
            [("renovacao".to_string(), HighlightKind::Exact)]
        );
        assert!(found("cafe\u{301} quente", &["cafe"], false).is_empty());
    }

    #[test]
    fn a_decomposed_accent_stays_with_its_letter() {
        // SPEC-0011-R3.
        assert_eq!(
            found("cafe\u{301} quente", &["cafe"], true),
            [("cafe\u{301}".to_string(), HighlightKind::Folded)]
        );
    }

    #[test]
    fn a_highlight_never_splits_a_grapheme() {
        // SPEC-0011-R3: the virama ends the word for the matcher, and belongs
        // to the grapheme of the letter before it.
        let text = "क\u{94d} x";
        let grapheme = text.graphemes(true).next().unwrap_or_default();
        assert_eq!(texts(text, &["क"]), [grapheme]);
    }

    #[test]
    fn an_expanded_letter_matches_only_as_a_whole() {
        assert!(texts("groß", &["gros"]).is_empty());
        assert_eq!(
            found("groß", &["gross"], true),
            [("groß".to_string(), HighlightKind::Folded)]
        );
    }
}
