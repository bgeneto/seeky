//! Scanned-page detection, image decoding, and candidate-page rasterization
//! (SPEC-0008-R23/R24, SPEC-0009-R16–R18).
//!
//! Candidate marking stays derived. Decoding and rasterization live here so
//! the engine can hand one page image to an `OcrEngine` without this crate
//! depending on `seeky-infer`. Outcome enums match SPEC-0009 §4.2; they live
//! in this crate because this slice cannot edit `seeky-core`.

mod guard;
pub(crate) mod image;
mod pdfium;
mod pdfium_draw;
mod raster;
mod relevance;
pub(crate) mod tiff;

use seeky_core::ExtractError;

pub use guard::{
    BoundedDecodeError, LanguageDecision, OcrClock, OcrFailure, OcrFileOutcome, OcrGuard,
    OcrMemoryGauge, OcrPageOutcome, OcrStop, OcrUnavailableReason, decide_language,
    decode_image_bounded, fold_page_outcomes, run_bounded_raster,
};
pub use image::{
    ImageDecodeCaps, ImageDecodeError, ImageDocument, decode_image_file,
    decode_image_for_recognition, image_page_count, image_page_count_of, probe_image_dimensions,
};
pub use pdfium::PdfiumRasterizer;
pub use raster::{
    OcrRasterConfig, PageImage, PageRasterizer, RasterAttempt, RasterError, RasterRequest,
    USUAL_PAGE_TIME, pixels_for_points, rasterize_candidates,
};
pub use relevance::is_relevant_image_ocr_text;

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
