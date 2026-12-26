//! The one fold of the store: names and typed words are compared in the text
//! that it gives (SPEC-0006-R45).

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Fold one token: NFC-normalize, lowercase, strip the diacritics of the Latin
/// scripts, and write `æ`, `œ`, `ß` out, as `seeky_core::fold` does, so that a
/// name and a form of a word are the same text. Unknown scripts keep their code
/// points. This is not what FTS5's `unicode61 remove_diacritics 2` gives for
/// `ø`, `đ`, `ł`, `ħ`, `ŧ`, `ŀ`, `æ`, `œ`, `ß`: it keeps those.
pub(crate) fn fold_token(token: &str) -> String {
    let mut folded = String::with_capacity(token.len());
    fold_into(token, &mut folded);
    folded
}

/// Append the [`fold_token`] folding of `text` to `folded`.
///
/// The filename channel folds every candidate name with one reused buffer, so
/// the hot loop allocates nothing per file (SPEC-0006-R45).
pub(crate) fn fold_into(text: &str, folded: &mut String) {
    // ASCII needs no normalization and has no diacritics: lowercasing is the
    // whole fold, and it skips the NFC iterator on most file names.
    if text.is_ascii() {
        folded.extend(
            text.bytes()
                .map(|byte| char::from(byte.to_ascii_lowercase())),
        );
        return;
    }
    // NFC composes a base letter and its combining mark before folding, so
    // `e` + U+0301 and `é` reach the same branch (SPEC-0006-R45). Text the
    // quick check proves NFC already skips the composing iterator.
    if unicode_normalization::is_nfc_quick(text.chars()) == unicode_normalization::IsNormalized::Yes
    {
        fold_nfc_chars(text.chars(), folded);
    } else {
        fold_nfc_chars(text.nfc(), folded);
    }
}

/// Fold characters already in NFC: drop combining marks, lowercase, map Latin
/// diacritics.
fn fold_nfc_chars(characters: impl Iterator<Item = char>, folded: &mut String) {
    for character in characters {
        if character.is_ascii() {
            folded.push(character.to_ascii_lowercase());
            continue;
        }
        if is_combining_mark(character) {
            continue;
        }
        let lower = character.to_lowercase().next().unwrap_or(character);
        let written_out = match lower {
            'æ' => Some("ae"),
            'œ' => Some("oe"),
            'ß' => Some("ss"),
            _ => None,
        };
        if let Some(letters) = written_out {
            folded.push_str(letters);
            continue;
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0006-R45: a name and a form of the analyzer are the same text.
    #[test]
    fn a_letter_that_the_analyzer_folded_folds_like_the_letter_itself() {
        for letter in (char::MIN..=char::MAX).filter(|c| c.is_alphanumeric()) {
            let letter = letter.to_string();
            assert_eq!(
                fold_token(&seeky_core::fold(&letter)),
                fold_token(&letter),
                "{letter:?} (U+{:04X})",
                letter.chars().next().map_or(0, u32::from)
            );
        }
    }
}
