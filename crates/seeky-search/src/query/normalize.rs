//! Query normalization and folding (SPEC-0010 §5.2, R13).
//!
//! The analyzer keeps two views of the query:
//!
//! * the **NFC, original-case** view that the filename retriever, the embedder,
//!   and (later) the reranker see;
//! * the **folded** view (case-folded, diacritic-folded) used for matching and
//!   for the lexical and filename keys.
//!
//! Folding is a bounded table over the Latin scripts the launch languages
//! (`pt`, `en`) use; anything outside it is case-folded by Unicode and left
//! otherwise intact, so an unknown script never panics and never loses its
//! characters. NFC composition covers the same Latin range plus the combining
//! marks a decomposed input carries. No dependency is added for either: the
//! workspace keeps `seeky-search` at `seeky-core`, `thiserror`, and `tracing`.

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
        for lowered in character.to_lowercase() {
            match lowered {
                'æ' => out.push_str("ae"),
                'œ' => out.push_str("oe"),
                'ß' => out.push_str("ss"),
                'ø' => out.push('o'),
                'đ' => out.push('d'),
                'ł' => out.push('l'),
                other => out.push(deaccent(other)),
            }
        }
    }
    out
}

/// Whether a character is a combining diacritic mark (`U+0300..=U+036F`).
#[must_use]
pub const fn is_combining_mark(character: char) -> bool {
    (character as u32) >= 0x0300 && (character as u32) <= 0x036F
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
    fn nfc_normalization_is_applied_once() {
        // SPEC-0010-R13: a decomposed input composes, and is idempotent.
        let decomposed = "cafe\u{301}";
        assert_eq!(nfc(decomposed), "café");
        assert_eq!(nfc("café"), "café");
        assert_eq!(nfc(&nfc(decomposed)), nfc(decomposed));
        assert_eq!(nfc("a\u{308}o"), "äo");
        assert_eq!(nfc("Renovac\u{327}a\u{303}o"), "Renovação");
    }

    #[test]
    fn folding_is_case_and_diacritic_insensitive() {
        // SPEC-0010-R13.
        assert_eq!(fold("Renovação"), "renovacao");
        assert_eq!(fold("ORÇAMENTO ANUAL"), "orcamento anual");
        assert_eq!(fold("resumò"), fold("Resumo"));
        assert_eq!(fold("mês"), "mes");
        assert_eq!(fold("straße"), "strasse");
        assert_eq!(fold("a\u{301}"), "a");
        assert_eq!(fold("Ελληνικά"), "ελληνικά");
    }

    #[test]
    fn whitespace_runs_collapse_without_touching_words() {
        // §5.2: normalized whitespace collapses to one space.
        assert_eq!(collapse_whitespace("  annual   report \t"), "annual report");
        assert_eq!(collapse_whitespace(""), "");
        assert_eq!(collapse_whitespace(" \u{a0} "), "");
        assert_eq!(collapse_whitespace("one"), "one");
    }

    #[test]
    fn folding_never_panics_on_arbitrary_characters() {
        // SPEC-0010-R21: total over every scalar value.
        for code in 0_u32..0x3000 {
            if let Some(character) = char::from_u32(code) {
                let text: String = std::iter::repeat_n(character, 3).collect();
                let _ = nfc(&text);
                let _ = fold(&text);
                let _ = collapse_whitespace(&text);
            }
        }
    }
}
