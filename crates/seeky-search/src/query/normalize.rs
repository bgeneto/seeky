//! Query normalization and folding (SPEC-0010 §5.2, R13).
//!
//! Delegates to `seeky_core`'s canonical Unicode NFC and case/diacritic folding
//! helpers so query analysis and PDF preview term highlighting share identical
//! folding rules (ADR-0084, SPEC-0002-R66).

pub use seeky_core::{collapse_whitespace, fold, is_combining_mark, nfc};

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

    #[test]
    fn shared_unicode_folding_matches_existing_search_behavior() {
        let samples = [
            "café",
            "cafe\u{0301}",
            "Renovação",
            "Renovac\u{0327}a\u{0303}o",
            "ORÇAMENTO ANUAL",
            "straße",
            "Œuvre",
            "Æther",
            "øresund",
            "Łódź",
            "  multi   space\t\nline ",
            "Ελληνικά",
        ];
        for sample in samples {
            assert_eq!(seeky_core::fold(sample), fold(sample));
            assert_eq!(seeky_core::nfc(sample), nfc(sample));
            assert_eq!(
                seeky_core::collapse_whitespace(sample),
                collapse_whitespace(sample)
            );
        }
    }
}
