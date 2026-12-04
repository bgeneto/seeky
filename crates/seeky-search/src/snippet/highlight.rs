//! Highlight matching inside a passage (SPEC-0011 §4.4, R9, R10).
//!
//! The window is folded with the analyzer's own table
//! ([`crate::query::normalize::fold`], R13) while keeping a character-position
//! map back to the original text, so a folded match maps to the original byte
//! range through the one [`super::offsets::CharMap`] conversion (R33). Matching
//! is leftmost-longest and non-overlapping; overlapping candidates resolve to
//! the earliest start, then the longest, so the emitted spans are always sorted
//! and disjoint (R9).
//!
//! A match must sit on a word boundary: `index` inside `reindex` is not a
//! highlight. Scripts without spaces (CJK, Thai) have no ASCII/Latin word
//! characters, so a term matches anywhere inside them as recorded (R12).

use seeky_core::HighlightKind;

use crate::query::normalize;

/// One match: half-open **character** range relative to the passage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Match {
    /// Inclusive character start.
    pub(super) start: u32,
    /// Exclusive character end.
    pub(super) end: u32,
    /// Whether the original text equals the key byte for byte.
    pub(super) kind: HighlightKind,
}

/// Every non-overlapping match of `keys` in `chars`, in ascending order.
///
/// With `folded = false` only byte-exact matches are reported (the
/// `snippets.highlight_folded = false` configuration).
pub(super) fn matches(chars: &[char], keys: &[String], folded: bool) -> Vec<Match> {
    let keys = keys_into_chars(keys);
    if keys.is_empty() {
        return Vec::new();
    }
    if folded {
        folded_matches(chars, &keys)
    } else {
        exact_matches(chars, &keys)
    }
}

fn keys_into_chars(keys: &[String]) -> Vec<Vec<char>> {
    keys.iter()
        .filter(|key| !key.is_empty())
        .map(|key| key.chars().collect())
        .collect()
}

/// Folded character stream with its source character map.
struct Folded {
    chars: Vec<char>,
    /// `source[i]` is the passage character that produced `chars[i]`.
    source: Vec<u32>,
}

fn fold_passage(chars: &[char]) -> Folded {
    let mut folded = Folded {
        chars: Vec::with_capacity(chars.len()),
        source: Vec::with_capacity(chars.len()),
    };
    for (index, character) in chars.iter().enumerate() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        if character.is_ascii() {
            // The Latin fast path: ASCII lowercasing is the whole fold.
            folded.chars.push(character.to_ascii_lowercase());
            folded.source.push(index);
            continue;
        }
        let mut buffer = [0_u8; 4];
        for lowered in normalize::fold(character.encode_utf8(&mut buffer)).chars() {
            folded.chars.push(lowered);
            folded.source.push(index);
        }
    }
    folded
}

fn folded_matches(chars: &[char], keys: &[Vec<char>]) -> Vec<Match> {
    let folded = fold_passage(chars);
    let mut out = Vec::new();
    let mut cursor = 0_usize;
    while cursor < folded.chars.len() {
        // A match cannot begin in the middle of a multi-character fold
        // expansion (such as the second `s` of `ß -> ss`).
        if cursor > 0 && folded.source[cursor - 1] == folded.source[cursor] {
            cursor += 1;
            continue;
        }
        let mut best: Option<(&Vec<char>, u32, u32)> = None;
        for key in keys {
            if key.len() > folded.chars.len() - cursor {
                continue;
            }
            if folded.chars[cursor..cursor + key.len()] != key[..] {
                continue;
            }
            let end_cursor = cursor + key.len();
            // A match cannot end halfway through a multi-character fold
            // expansion (such as `gros` inside `groß`).
            if end_cursor < folded.chars.len()
                && folded.source[end_cursor - 1] == folded.source[end_cursor]
            {
                continue;
            }
            let source_start = folded.source[cursor];
            let mut source_end = folded.source[end_cursor - 1].saturating_add(1);
            // Keep trailing combining marks attached to their base character so
            // NFD grapheme clusters stay whole and are tagged `Folded`.
            while (source_end as usize) < chars.len()
                && normalize::is_combining_mark(chars[source_end as usize])
            {
                source_end = source_end.saturating_add(1);
            }
            if !boundary_ok(chars, source_start, source_end) {
                continue;
            }
            if best.is_none_or(|(best_key, _, _)| key.len() > best_key.len()) {
                best = Some((key, source_start, source_end));
            }
        }
        let Some((key, source_start, source_end)) = best else {
            cursor += 1;
            continue;
        };
        cursor += key.len();
        let kind = if chars[source_start as usize..source_end as usize] == key[..] {
            HighlightKind::Exact
        } else {
            HighlightKind::Folded
        };
        out.push(Match {
            start: source_start,
            end: source_end,
            kind,
        });
    }
    out
}

fn exact_matches(chars: &[char], keys: &[Vec<char>]) -> Vec<Match> {
    let mut out = Vec::new();
    let mut cursor = 0_usize;
    while cursor < chars.len() {
        let start = u32::try_from(cursor).unwrap_or(u32::MAX);
        let mut best: Option<(&Vec<char>, u32)> = None;
        for key in keys {
            if key.len() > chars.len() - cursor {
                continue;
            }
            if chars[cursor..cursor + key.len()] != key[..] {
                continue;
            }
            let end = start.saturating_add(u32::try_from(key.len()).unwrap_or(u32::MAX));
            if !boundary_ok(chars, start, end) {
                continue;
            }
            if best.is_none_or(|(best_key, _)| key.len() > best_key.len()) {
                best = Some((key, end));
            }
        }
        let Some((key, end)) = best else {
            cursor += 1;
            continue;
        };
        cursor += key.len();
        out.push(Match {
            start,
            end,
            kind: HighlightKind::Exact,
        });
    }
    out
}

/// Whether a match edge sits on a word boundary.
fn boundary_ok(chars: &[char], start: u32, end: u32) -> bool {
    let before = start
        .checked_sub(1)
        .and_then(|index| chars.get(index as usize))
        .copied();
    let after = chars.get(end as usize).copied();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

/// Whether a character continues a Latin/Latin-1 word.
///
/// CJK, Thai, and other unspaced scripts are deliberately not word characters,
/// so a term can match inside them (R12).
fn is_word_char(character: char) -> bool {
    if character.is_ascii() {
        return character.is_ascii_alphanumeric() || character == '_';
    }
    if normalize::is_combining_mark(character) {
        return true;
    }
    let code = character as u32;
    character.is_alphanumeric() && (0x00C0..=0x024F).contains(&code)
}

/// Whether already-folded `needle` occurs in already-folded `haystack` on a
/// word boundary.
pub(super) fn contains_folded_term(haystack: &[char], needle: &[char]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    for start in 0..=haystack.len() - needle.len() {
        if haystack[start..start + needle.len()] == needle[..] {
            let before = start.checked_sub(1).and_then(|index| haystack.get(index));
            let after = haystack.get(start + needle.len());
            if !before.is_some_and(|c| is_word_char(*c)) && !after.is_some_and(|c| is_word_char(*c))
            {
                return true;
            }
        }
    }
    false
}

/// Whether `fold(term)` occurs in `fold(text)` on a word boundary.
///
/// The heuristic scorer uses this same rule, so a sentence that scores on
/// coverage always yields a highlight and a snippet without highlights never
/// claims a match (R9, R10).
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn contains_term(text: &str, term: &str) -> bool {
    if term.is_empty() {
        return false;
    }
    let folded = normalize::fold(text);
    let needle = normalize::fold(term);
    if needle.is_empty() {
        return false;
    }
    let haystack: Vec<char> = folded.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    contains_folded_term(&haystack, &needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    fn slices(text: &str, matches: &[Match]) -> Vec<String> {
        matches
            .iter()
            .map(|found| {
                text.chars()
                    .skip(found.start as usize)
                    .take((found.end - found.start) as usize)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn folded_matches_map_back_to_the_original_text() {
        // SPEC-0011-R9: a folded match covers the original characters, accents
        // and case included.
        let text = "A Renovação do Orçamento";
        let keys = vec!["renovacao".to_string(), "orcamento".to_string()];
        let found = matches(&chars(text), &keys, true);
        assert_eq!(slices(text, &found), vec!["Renovação", "Orçamento"]);
        assert!(found.iter().all(|hit| hit.kind == HighlightKind::Folded));
    }

    #[test]
    fn exact_matches_are_tagged_exact() {
        // SPEC-0011-R9: a key that occurs byte for byte is `Exact`.
        let text = "the index of the index";
        let keys = vec!["index".to_string()];
        let found = matches(&chars(text), &keys, true);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|hit| hit.kind == HighlightKind::Exact));
    }

    #[test]
    fn matches_are_sorted_non_overlapping_and_in_bounds() {
        // SPEC-0011-R9: the alphanumeric word `index` is not re-indexed inside
        // `reindex`, and no two spans overlap.
        let text = "index reindex Index INDEX indexação";
        let keys = vec!["index".to_string()];
        let found = matches(&chars(text), &keys, true);
        assert_eq!(slices(text, &found), vec!["index", "Index", "INDEX"]);
        let mut previous = 0;
        for hit in &found {
            assert!(hit.start >= previous);
            assert!(hit.end > hit.start);
            assert!(hit.end as usize <= text.chars().count());
            previous = hit.end;
        }
    }

    #[test]
    fn leftmost_longest_wins() {
        // SPEC-0011 §4.4: the earliest start, then the longest key.
        let text = "annual report";
        let keys = vec!["annual".to_string(), "annual report".to_string()];
        let found = matches(&chars(text), &keys, true);
        assert_eq!(slices(text, &found), vec!["annual report"]);
    }

    #[test]
    fn cjk_terms_match_inside_a_run() {
        // SPEC-0011-R12: no word boundary is assumed where there are no spaces.
        let text = "建立索引的方法是快速的";
        let keys = vec!["索引".to_string()];
        let found = matches(&chars(text), &keys, true);
        assert_eq!(slices(text, &found), vec!["索引"]);
    }

    #[test]
    fn exact_only_mode_ignores_case_and_diacritics() {
        // §4.4: `highlight_folded = false` only reports byte-exact matches.
        let text = "Renovação e renovacao";
        let keys = vec!["renovacao".to_string()];
        let found = matches(&chars(text), &keys, false);
        assert_eq!(slices(text, &found), vec!["renovacao"]);
    }

    #[test]
    fn contains_term_uses_the_same_boundary_rule() {
        assert!(contains_term("uma renovação anual", "renovacao"));
        assert!(!contains_term("reindexar", "index"));
        assert!(!contains_term("", "index"));
        assert!(!contains_term("index", ""));
    }

    #[test]
    fn nfd_decomposed_word_keeps_combining_mark_and_marks_folded() {
        let text = "cafe\u{0301} quente";
        let keys = vec!["cafe".to_string()];
        let folded = matches(&chars(text), &keys, true);
        assert_eq!(slices(text, &folded), vec!["cafe\u{0301}"]);
        assert_eq!(folded[0].kind, HighlightKind::Folded);

        let exact = matches(&chars(text), &keys, false);
        assert!(
            exact.is_empty(),
            "exact mode must not split a combining mark off a decomposed letter"
        );
    }

    #[test]
    fn ligature_expansion_does_not_match_half_character() {
        let text = "groß";
        let partial = matches(&chars(text), &["gros".to_string()], true);
        assert!(
            partial.is_empty(),
            "match must not end halfway through the ß -> ss expansion"
        );

        let full = matches(&chars(text), &["gross".to_string()], true);
        assert_eq!(slices(text, &full), vec!["groß"]);
        assert_eq!(full[0].kind, HighlightKind::Folded);
    }

    #[test]
    fn rejected_boundary_match_does_not_skip_following_valid_match() {
        let text = "xfoo-bar";
        let keys = vec!["foo-bar".to_string(), "bar".to_string()];
        let folded = matches(&chars(text), &keys, true);
        assert_eq!(slices(text, &folded), vec!["bar"]);

        let exact = matches(&chars(text), &keys, false);
        assert_eq!(slices(text, &exact), vec!["bar"]);

        let prefix_text = "annual reports";
        let prefix_keys = vec!["annual".to_string(), "annual report".to_string()];
        let prefix_folded = matches(&chars(prefix_text), &prefix_keys, true);
        assert_eq!(slices(prefix_text, &prefix_folded), vec!["annual"]);
    }
}
