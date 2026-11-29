//! Scanned-page detection and the OCR provenance comparison (SPEC-0008-R23,
//! R24).
//!
//! This module owns only the *derived* mark and the re-OCR rule. Running an
//! OCR engine, writing its text into passages, and scheduling it are
//! SPEC-0009/WP-3.8's; where the pack is absent a scanned page produces no text
//! and the typed `ImageOnly` reason, which is a permanent skip rather than a
//! failure.

use seeky_core::ExtractError;

/// One-based page numbers whose extractable text is below the threshold.
///
/// The mark is derived on every extraction and never stored as a column
/// (SPEC-0008 §5.4).
#[must_use]
pub fn scan_candidates(chars_per_page: &[u32], threshold_chars: u32) -> Vec<u32> {
    chars_per_page
        .iter()
        .enumerate()
        .filter(|(_, chars)| **chars < threshold_chars)
        .map(|(index, _)| u32::try_from(index).unwrap_or(0) + 1)
        .collect()
}

/// Whether an extraction of a paginated or image-only document has any text.
///
/// A document with no canditable text at all is `ImageOnly` when every page was
/// a candidate and `Empty` otherwise, so the file keeps its filename entry with
/// a typed reason (SPEC-0008-R8, R24).
#[must_use]
pub fn no_text_error(pages: u32, candidates: &[u32]) -> ExtractError {
    if pages == 0 || candidates.len() >= usize::try_from(pages).unwrap_or(usize::MAX) {
        ExtractError::ImageOnly
    } else {
        ExtractError::Empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R23: a page below the threshold is a candidate.
    #[test]
    fn scanned_page_is_marked_when_text_is_below_the_threshold() {
        let chars = [400u32, 3, 0, 120];
        assert_eq!(scan_candidates(&chars, 40), vec![2, 3]);
        assert!(scan_candidates(&chars, 0).is_empty());
    }

    // SPEC-0008-R24: a scanned document without the pack is ImageOnly, never a
    // failure and never generated text.
    #[test]
    fn scanned_page_without_the_pack_is_not_an_error_and_produces_no_text() {
        let error = no_text_error(3, &[1, 2, 3]);
        assert_eq!(error, ExtractError::ImageOnly);
        let error = no_text_error(3, &[1]);
        assert_eq!(error, ExtractError::Empty);
    }
}
