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
        let mut best: Option<&Vec<char>> = None;
        for key in keys {
            if key.len() > folded.chars.len() - cursor {
                continue;
            }
            if folded.chars[cursor..cursor + key.len()] == key[..]
                && best.is_none_or(|best| key.len() > best.len())
            {
                best = Some(key);
            }
        }
        let Some(key) = best else {
            cursor += 1;
            continue;
        };
        let source_start = folded.source[cursor];
        let source_end = folded.source[cursor + key.len() - 1].saturating_add(1);
        cursor += key.len();
        if !boundary_ok(chars, source_start, source_end) {
            continue;
        }
        let original: Vec<char> = chars[source_start as usize..source_end as usize].to_vec();
        let kind = if original == key[..] {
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
        let mut best: Option<&Vec<char>> = None;
        for key in keys {
            if key.len() > chars.len() - cursor {
                continue;
            }
            if chars[cursor..cursor + key.len()] == key[..]
                && best.is_none_or(|best| key.len() > best.len())
            {
                best = Some(key);
            }
        }
        let Some(key) = best else {
            cursor += 1;
            continue;
        };
        let start = u32::try_from(cursor).unwrap_or(u32::MAX);
        let end = start.saturating_add(u32::try_from(key.len()).unwrap_or(u32::MAX));
        cursor += key.len();
        if !boundary_ok(chars, start, end) {
            continue;
        }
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
    let code = character as u32;
    character.is_alphanumeric()
        && ((0x00C0..=0x024F).contains(&code) || (0x0300..=0x036F).contains(&code))
}

/// Whether `fold(term)` occurs in `fold(text)` on a word boundary.
///
/// The heuristic scorer uses this same rule, so a sentence that scores on
/// coverage always yields a highlight and a snippet without highlights never
/// claims a match (R9, R10).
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
    if needle.len() > haystack.len() {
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
}
