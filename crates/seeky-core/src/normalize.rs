//! Shared Unicode normalization, case/diacritic folding, and bounded
//! occurrence matching (SPEC-0010 §5.2 R13, SPEC-0002 §13 R66).
//!
//! Folding covers the Latin scripts Seeky's launch languages (`pt`, `en`) use;
//! anything outside it is case-folded by Unicode and left otherwise intact, so
//! an unknown script never panics and never loses its characters. Zero external
//! dependencies are required.

/// Maximum highlight terms accepted per page highlight request (SPEC-0002-R66).
pub const MAX_HIGHLIGHT_TERMS: usize = 8;

/// Maximum Unicode scalar characters per highlight term (SPEC-0002-R66).
pub const MAX_HIGHLIGHT_TERM_CHARS: usize = 64;

/// Maximum highlight rectangles returned per page (SPEC-0002-R66).
pub const MAX_HIGHLIGHT_RECTS: usize = 128;

/// Whitespace runs collapse to one space; inner phrase spacing is preserved by
/// the caller that builds the phrase.
#[must_use]
pub fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(character);
    }
    out
}

/// Compose a decomposed (NFD) input into NFC for the supported Latin range.
///
/// Applying the function twice changes nothing: an already composed character
/// is not a base-plus-mark pair, so the second pass copies it.
#[must_use]
pub fn nfc(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.chars().count());
    for character in text.chars() {
        if is_combining_mark(character)
            && let Some(base) = out.last().copied()
            && let Some(composed) = compose(base, character)
        {
            if let Some(slot) = out.last_mut() {
                *slot = composed;
            }
            continue;
        }
        out.push(character);
    }
    out.into_iter().collect()
}

/// Case-fold and diacritic-fold a string for matching.
///
/// `Resumo` and `resumò` both fold to `resumo`; an unsupported script keeps its
/// characters and only loses case.
#[must_use]
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in nfc(text).chars() {
        if is_combining_mark(character) {
            continue;
        }
        push_folded_char(character, &mut |ch| out.push(ch));
    }
    out
}

/// Whether a character is a combining diacritic mark (`U+0300..=U+036F`).
#[must_use]
pub const fn is_combining_mark(character: char) -> bool {
    (character as u32) >= 0x0300 && (character as u32) <= 0x036F
}

/// Normalize highlight terms (bounded to `MAX_HIGHLIGHT_TERMS` items and
/// `MAX_HIGHLIGHT_TERM_CHARS` scalars each), fold them, and return sorted
/// half-open character index ranges `(start, end)` inside `chars`.
///
/// No regex is ever compiled from user or hit input, and an empty or blank
/// term produces no match.
#[must_use]
pub fn find_folded_term_char_ranges(
    chars: &[char],
    terms: &[String],
    max_matches: usize,
) -> Vec<(usize, usize)> {
    if chars.is_empty() || terms.is_empty() || max_matches == 0 {
        return Vec::new();
    }

    let mut folded_terms: Vec<Vec<char>> = Vec::new();
    for raw in terms.iter().take(MAX_HIGHLIGHT_TERMS) {
        let trimmed: String = collapse_whitespace(raw)
            .chars()
            .take(MAX_HIGHLIGHT_TERM_CHARS)
            .collect();
        let folded: Vec<char> = fold(&trimmed).chars().collect();
        if folded.is_empty() || folded_terms.iter().any(|existing| existing == &folded) {
            continue;
        }
        folded_terms.push(folded);
    }
    if folded_terms.is_empty() {
        return Vec::new();
    }

    let (folded_page, orig_indices) = fold_slice_with_map(chars);
    if folded_page.is_empty() {
        return Vec::new();
    }

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for needle in &folded_terms {
        let len = needle.len();
        if len == 0 || len > folded_page.len() {
            continue;
        }
        let mut cursor = 0usize;
        while cursor + len <= folded_page.len() {
            if &folded_page[cursor..cursor + len] == needle.as_slice() {
                let start_orig = orig_indices[cursor];
                let end_orig = orig_indices[cursor + len - 1] + 1;
                if start_orig < end_orig && end_orig <= chars.len() {
                    ranges.push((start_orig, end_orig));
                    if ranges.len() >= max_matches {
                        ranges.sort_unstable();
                        ranges.dedup();
                        return ranges;
                    }
                }
                cursor += len;
            } else {
                cursor += 1;
            }
        }
    }

    ranges.sort_unstable();
    ranges.dedup();
    ranges.truncate(max_matches);
    ranges
}

fn fold_slice_with_map(chars: &[char]) -> (Vec<char>, Vec<usize>) {
    let mut folded = Vec::with_capacity(chars.len());
    let mut orig_indices = Vec::with_capacity(chars.len());
    let mut pending_space_orig: Option<usize> = None;

    for (index, &ch) in chars.iter().enumerate() {
        if is_combining_mark(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !folded.is_empty() && pending_space_orig.is_none() {
                pending_space_orig = Some(index);
            }
            continue;
        }
        if let Some(space_orig) = pending_space_orig.take() {
            folded.push(' ');
            orig_indices.push(space_orig);
        }
        push_folded_char(ch, &mut |mapped| {
            folded.push(mapped);
            orig_indices.push(index);
        });
    }

    (folded, orig_indices)
}

fn push_folded_char(character: char, emit: &mut impl FnMut(char)) {
    for lowered in character.to_lowercase() {
        match lowered {
            'æ' => {
                emit('a');
                emit('e');
            }
            'œ' => {
                emit('o');
                emit('e');
            }
            'ß' => {
                emit('s');
                emit('s');
            }
            'ø' => emit('o'),
            'đ' => emit('d'),
            'ł' => emit('l'),
            other => emit(deaccent(other)),
        }
    }
}

/// ASCII-fold one already-lowercased Latin character.
const fn deaccent(character: char) -> char {
    match character {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// Compose one base letter and one combining mark into its NFC character.
const fn compose(base: char, mark: char) -> Option<char> {
    match (base, mark) {
        // ACUTE (U+0301)
        ('a', '\u{0301}') => Some('á'),
        ('e', '\u{0301}') => Some('é'),
        ('i', '\u{0301}') => Some('í'),
        ('o', '\u{0301}') => Some('ó'),
        ('u', '\u{0301}') => Some('ú'),
        ('y', '\u{0301}') => Some('ý'),
        ('c', '\u{0301}') => Some('ć'),
        ('n', '\u{0301}') => Some('ń'),
        ('s', '\u{0301}') => Some('ś'),
        ('z', '\u{0301}') => Some('ź'),
        ('A', '\u{0301}') => Some('Á'),
        ('E', '\u{0301}') => Some('É'),
        ('I', '\u{0301}') => Some('Í'),
        ('O', '\u{0301}') => Some('Ó'),
        ('U', '\u{0301}') => Some('Ú'),
        ('Y', '\u{0301}') => Some('Ý'),
        ('C', '\u{0301}') => Some('Ć'),
        ('N', '\u{0301}') => Some('Ń'),
        ('S', '\u{0301}') => Some('Ś'),
        ('Z', '\u{0301}') => Some('Ź'),
        // GRAVE (U+0300)
        ('a', '\u{0300}') => Some('à'),
        ('e', '\u{0300}') => Some('è'),
        ('i', '\u{0300}') => Some('ì'),
        ('o', '\u{0300}') => Some('ò'),
        ('u', '\u{0300}') => Some('ù'),
        ('A', '\u{0300}') => Some('À'),
        ('E', '\u{0300}') => Some('È'),
        ('I', '\u{0300}') => Some('Ì'),
        ('O', '\u{0300}') => Some('Ò'),
        ('U', '\u{0300}') => Some('Ù'),
        // CIRCUMFLEX (U+0302)
        ('a', '\u{0302}') => Some('â'),
        ('e', '\u{0302}') => Some('ê'),
        ('i', '\u{0302}') => Some('î'),
        ('o', '\u{0302}') => Some('ô'),
        ('u', '\u{0302}') => Some('û'),
        ('A', '\u{0302}') => Some('Â'),
        ('E', '\u{0302}') => Some('Ê'),
        ('I', '\u{0302}') => Some('Î'),
        ('O', '\u{0302}') => Some('Ô'),
        ('U', '\u{0302}') => Some('Û'),
        // TILDE (U+0303)
        ('a', '\u{0303}') => Some('ã'),
        ('o', '\u{0303}') => Some('õ'),
        ('n', '\u{0303}') => Some('ñ'),
        ('A', '\u{0303}') => Some('Ã'),
        ('O', '\u{0303}') => Some('Õ'),
        ('N', '\u{0303}') => Some('Ñ'),
        // DIAERESIS (U+0308)
        ('a', '\u{0308}') => Some('ä'),
        ('e', '\u{0308}') => Some('ë'),
        ('i', '\u{0308}') => Some('ï'),
        ('o', '\u{0308}') => Some('ö'),
        ('u', '\u{0308}') => Some('ü'),
        ('y', '\u{0308}') => Some('ÿ'),
        ('A', '\u{0308}') => Some('Ä'),
        ('E', '\u{0308}') => Some('Ë'),
        ('I', '\u{0308}') => Some('Ï'),
        ('O', '\u{0308}') => Some('Ö'),
        ('U', '\u{0308}') => Some('Ü'),
        // RING ABOVE (U+030A)
        ('a', '\u{030A}') => Some('å'),
        ('u', '\u{030A}') => Some('ů'),
        ('A', '\u{030A}') => Some('Å'),
        ('U', '\u{030A}') => Some('Ů'),
        // CEDILLA (U+0327)
        ('c', '\u{0327}') => Some('ç'),
        ('s', '\u{0327}') => Some('ş'),
        ('C', '\u{0327}') => Some('Ç'),
        ('S', '\u{0327}') => Some('Ş'),
        // CARON (U+030C)
        ('c', '\u{030C}') => Some('č'),
        ('s', '\u{030C}') => Some('š'),
        ('z', '\u{030C}') => Some('ž'),
        ('C', '\u{030C}') => Some('Č'),
        ('S', '\u{030C}') => Some('Š'),
        ('Z', '\u{030C}') => Some('Ž'),
        // COMMA BELOW (U+0326), used by Romanian
        ('s', '\u{0326}') => Some('ș'),
        ('t', '\u{0326}') => Some('ț'),
        ('S', '\u{0326}') => Some('Ș'),
        ('T', '\u{0326}') => Some('Ț'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_folded_term_char_ranges_handles_accents_whitespace_and_bounds() {
        let chars: Vec<char> = "Orça-\u{00A0}mento   Anual\r\nRenovac\u{0327}a\u{0303}o e straße"
            .chars()
            .collect();
        let terms = vec![
            "renovacao".to_string(),
            "anual\n".to_string(),
            "STRASSE".to_string(),
            "   ".to_string(),
        ];
        let ranges = find_folded_term_char_ranges(&chars, &terms, MAX_HIGHLIGHT_RECTS);
        let matched: Vec<String> = ranges
            .iter()
            .map(|&(start, end)| chars[start..end].iter().collect())
            .collect();
        assert_eq!(
            matched,
            vec!["Anual", "Renovac\u{0327}a\u{0303}o", "straße"]
        );
    }

    #[test]
    fn find_folded_term_char_ranges_caps_terms_and_length() {
        let chars: Vec<char> = "alpha beta gamma".chars().collect();
        let many_terms: Vec<String> = (0..20).map(|idx| format!("term{idx}")).collect();
        assert!(find_folded_term_char_ranges(&chars, &many_terms, MAX_HIGHLIGHT_RECTS).is_empty());

        let long_term = "a".repeat(200);
        let repeated: Vec<char> = format!("{} beta", "a".repeat(80)).chars().collect();
        let ranges = find_folded_term_char_ranges(&repeated, &[long_term], 4);
        assert_eq!(ranges, vec![(0, 64)]);
    }
}
