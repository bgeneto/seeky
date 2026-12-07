//! Deterministic post-OCR relevance filter for standalone image files
//! (SPEC-0009-R38, ADR-0078 D2).
//!
//! Standalone images include photos, signs, and memes where OCR may emit a few
//! stray characters or low-confidence punctuation noise. This filter accepts
//! verbatim OCR output only when it carries enough structured alphanumeric text
//! to be a meaningful bill, receipt, screenshot, or scanned document; rejected
//! output resolves to `OcrPageOutcome::NoText`.

use seeky_core::ImageOcrFilterConfig;

/// Decide whether OCR output from a standalone image is relevant enough to
/// persist as passages (SPEC-0009-R38, ADR-0078 D2).
///
/// Accepts text only when all of the following hold:
/// - at least `config.min_alnum_chars` Unicode alphanumeric characters (default 12);
/// - at least `config.min_words` whitespace-delimited tokens containing at least
///   two alphanumeric characters (default 3, i.e., strictly `> 2` words);
/// - at least `config.min_alnum_ratio` of non-whitespace characters are
///   alphanumeric (default 0.5);
/// - when `mean_confidence` is `Some(conf)`, `conf` is finite and
///   `conf >= config.min_confidence` (default 0.45).
#[must_use]
pub fn is_relevant_image_ocr_text(
    text: &str,
    mean_confidence: Option<f32>,
    config: &ImageOcrFilterConfig,
) -> bool {
    if let Some(conf) = mean_confidence
        && (!conf.is_finite() || conf < config.min_confidence)
    {
        return false;
    }

    let mut non_ws: usize = 0;
    let mut alnum: usize = 0;
    for ch in text.chars() {
        if !ch.is_whitespace() {
            non_ws += 1;
            if ch.is_alphanumeric() {
                alnum += 1;
            }
        }
    }
    if non_ws == 0 || alnum < usize::try_from(config.min_alnum_chars).unwrap_or(usize::MAX) {
        return false;
    }

    let ratio = (alnum as f32) / (non_ws as f32);
    if ratio < config.min_alnum_ratio {
        return false;
    }

    let real_words = text
        .split_whitespace()
        .filter(|token| token.chars().filter(|ch| ch.is_alphanumeric()).count() >= 2)
        .count();
    real_words >= usize::try_from(config.min_words).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // SPEC-0009-R38 (ADR-0078 D2): short, 1-2 word, punctuation-heavy, or
    // low-confidence OCR outputs are rejected as NoText.
    #[test]
    fn short_or_noisy_image_ocr_text_is_rejected_as_no_text() {
        let cfg = ImageOcrFilterConfig::default();

        // Empty / whitespace.
        assert!(!is_relevant_image_ocr_text("", Some(0.99), &cfg));
        assert!(!is_relevant_image_ocr_text("   \n\t  ", Some(0.99), &cfg));

        // Too few alphanumeric characters (< 12).
        assert!(!is_relevant_image_ocr_text("ab cd ef", Some(0.95), &cfg));

        // Exactly 2 words even with >= 12 alphanumeric chars (must be > 2 words).
        assert!(!is_relevant_image_ocr_text(
            "Supermarket Receipt",
            Some(0.95),
            &cfg
        ));
        assert!(!is_relevant_image_ocr_text(
            "INVOICE-20260001 PAID",
            Some(0.95),
            &cfg
        ));

        // Single-char stray tokens do not count as real words.
        assert!(!is_relevant_image_ocr_text(
            "A B C D E F G H I J K L M N",
            Some(0.95),
            &cfg
        ));

        // Punctuation / symbol gibberish (< 50% alnum ratio).
        assert!(!is_relevant_image_ocr_text(
            "!!!@@@###$$$%%%^^^&&&***((())) abc def ghi jkl",
            Some(0.95),
            &cfg
        ));

        // Low OCR confidence (< 0.45) or NaN.
        assert!(!is_relevant_image_ocr_text(
            "Conta de energia elétrica vencimento 10/12/2026",
            Some(0.32),
            &cfg
        ));
        assert!(!is_relevant_image_ocr_text(
            "Conta de energia elétrica vencimento 10/12/2026",
            Some(f32::NAN),
            &cfg
        ));
    }

    // SPEC-0009-R38 (ADR-0078 D2): minimal bills, receipts, and multilingual
    // document text with >= 12 alnum chars and > 2 words are accepted.
    #[test]
    fn minimal_bill_or_receipt_text_is_accepted() {
        let cfg = ImageOcrFilterConfig::default();

        // Exactly 3 words, >= 12 alnum chars (Portuguese bill).
        assert!(is_relevant_image_ocr_text(
            "Fatura luz R$ 184,50",
            Some(0.88),
            &cfg
        ));
        // English receipt.
        assert!(is_relevant_image_ocr_text(
            "Invoice total due 250.00",
            Some(0.91),
            &cfg
        ));
        // When engine reports None for confidence, text criteria alone apply.
        assert!(is_relevant_image_ocr_text(
            "Contrato aluguel apartamento",
            None,
            &cfg
        ));
        // Accented Portuguese words count as Unicode alphanumeric.
        assert!(is_relevant_image_ocr_text(
            "Ação rápida mês",
            Some(0.80),
            &cfg
        ));
    }

    proptest! {
        // SPEC-0009-R38: pure punctuation/whitespace is never accepted, and
        // any accepted string always satisfies the char and word invariants.
        #[test]
        fn relevance_filter_invariants(text in ".*") {
            let cfg = ImageOcrFilterConfig::default();
            if is_relevant_image_ocr_text(&text, Some(0.9), &cfg) {
                let alnum = text.chars().filter(|c| c.is_alphanumeric()).count();
                let words = text
                    .split_whitespace()
                    .filter(|t| t.chars().filter(|c| c.is_alphanumeric()).count() >= 2)
                    .count();
                prop_assert!(alnum >= 12);
                prop_assert!(words > 2);
            }
            // Confidence below threshold is always rejected.
            prop_assert!(!is_relevant_image_ocr_text(&text, Some(0.1), &cfg));
        }
    }
}
