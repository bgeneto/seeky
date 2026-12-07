//! Standalone raster image extractor (SPEC-0008-R33, ADR-0078).
//!
//! Full pre-OCR size, dimension, and header checks land in S2.3; this minimal
//! extractor ensures `DocumentFormat::Image` is registered in `InProcessExtraction`.

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    Extractor,
};

/// Fast-lane extractor for standalone image files (ADR-0078).
pub(crate) struct ImageExtractor;

impl Extractor for ImageExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Image
    }

    fn supports(&self, format: DocumentFormat) -> bool {
        format == DocumentFormat::Image
    }

    fn extract(
        &self,
        _input: &ExtractInput<'_>,
        _limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        Err(ExtractError::ImageOnly)
    }
}
