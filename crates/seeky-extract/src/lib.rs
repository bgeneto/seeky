//! Seeky extraction: format extraction, normalization, language
//! identification, chunking, and the OCR adapter (SPEC-0008).
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and 4.4).
//!
//! Crate boundaries (SPEC-0008 §4): the value types and traits live in
//! `seeky-core`; this crate holds the parsers, the normalizer, the language
//! identifier, and the chunker. It depends on neither `seeky-infer` nor
//! `seeky-store`, never writes to the index, and never logs a path or text.

use std::fmt::Display;

/// Errors of the v1 extraction entry points.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A message that names neither a path nor document text.
    #[error("{0}")]
    Message(String),
    /// An operating-system failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    pub(crate) fn message(message: String) -> Self {
        Self::Message(message)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) trait Context<T> {
    fn context<C: Display>(self, context: C) -> Result<T>;
    fn with_context<C: Display, F: FnOnce() -> C>(self, context: F) -> Result<T>;
}

impl<T, E: Display> Context<T> for std::result::Result<T, E> {
    fn context<C: Display>(self, context: C) -> Result<T> {
        self.map_err(|error| Error::message(format!("{context}: {error}")))
    }

    fn with_context<C: Display, F: FnOnce() -> C>(self, context: F) -> Result<T> {
        self.map_err(|error| Error::message(format!("{}: {error}", context())))
    }
}

macro_rules! error {
    ($($argument:tt)*) => {
        $crate::Error::message(format!($($argument)*))
    };
}

mod blocks;
pub mod chunking;
mod detect;
mod doc_context;
mod formats;
pub mod language;
mod normalize;
mod ocr;
pub mod preview;
mod read;
mod recipe;
mod registry;
mod unicode;
mod xml;
mod zip_support;

// The v1 surface the engine still calls. SPEC-0008-R6 removes `supported_ext`
// with the engine wiring commit, so it stays unchanged here.
mod chunk;
mod extract;

pub use chunk::chunk_text;
pub use chunking::{
    ChunkPlan, ChunkStrategy, chunk as chunk_document, chunk_text as chunk_text_of,
    chunk_with_plan, embedding_input, estimate_tokens, heading_path_text, heading_path_texts,
};
pub use detect::detect as detect_format;
pub use doc_context::{
    DEFAULT_DOC_HEAD_MAX_CHARS, build_denoised_doc_head, extract_bilingual_date_context,
    extract_primary_year_months, linearize_tables,
};
pub use extract::{extract, supported_ext};
pub use formats::code::{distill_code_embedding_input, distill_code_passages, split_identifiers};
pub use language::HeuristicLanguageIdentifier;
pub use normalize::NORMALIZATION_FORMAT;
pub use ocr::{
    BoundedDecodeError, ImageDecodeCaps, ImageDecodeError, ImageDocument, LanguageDecision,
    OcrClock, OcrFailure, OcrFileOutcome, OcrGuard, OcrMemoryGauge, OcrPageOutcome,
    OcrRasterConfig, OcrStop, OcrUnavailableReason, PageImage, PageRasterizer, PdfiumRasterizer,
    RasterAttempt, RasterError, RasterRequest, USUAL_PAGE_TIME, decide_language,
    decode_image_bounded, decode_image_file, decode_image_for_recognition, fold_page_outcomes,
    image_page_count, image_page_count_of, is_relevant_image_ocr_text, no_text_error,
    pixels_for_points, probe_image_dimensions, rasterize_candidates, run_bounded_raster,
    scan_candidates,
};
pub use preview::read_office_preview;
pub use recipe::recipe_versions;
pub use registry::{InProcessExtraction, no_text_reason};
