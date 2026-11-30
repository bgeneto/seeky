//! PDF pages through PDFium's text layer (SPEC-0008 §5.2, Appendix B).
//!
//! Reading order is whatever the library returns and is reported, never
//! corrected by heuristics in v1 (§7 R-c). A page that cannot be read is a
//! counted failure, and a partial document is allowed only below
//! `max_failed_page_ratio` (SPEC-0008-R4). An encrypted document is `Encrypted`,
//! never an empty one.

use crate::blocks::Builder;
use crate::ocr;
use pdfium_render::prelude::{Pdfium, PdfiumError, PdfiumInternalError};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, Locator, ParseStage,
};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `extract.ocr.text_threshold_chars_per_page` (§4.5), owned by SPEC-0009.
pub(crate) const OCR_TEXT_THRESHOLD_CHARS_PER_PAGE: u32 = 40;

/// Marker every PDF has at the start of the file.
const PDF_HEADER: &[u8] = b"%PDF-";

/// The cross-reference trailer's encryption entry.
const PDF_ENCRYPT: &[u8] = b"/Encrypt";

static PDFIUM: OnceLock<Option<Pdfium>> = OnceLock::new();

/// The PDF extractor, bound to one PDFium library.
pub(crate) struct PdfExtractor {
    /// Path of the PDFium shared library the process loads.
    library: PathBuf,
}

impl PdfExtractor {
    /// Bind to the given PDFium library; the first binding of a process wins.
    pub(crate) fn new(library: PathBuf) -> Self {
        Self { library }
    }
}

impl Extractor for PdfExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Pdf
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let bytes = crate::read::read_bytes(input.path, limits, cancel)?;
        if !bytes.starts_with(PDF_HEADER) {
            return Err(malformed(ParseStage::Open));
        }
        if contains(&bytes, PDF_ENCRYPT) {
            // The trailer's `/Encrypt` entry is the cheap, library-free signal;
            // PDFium's PasswordError below is the authority.
            return Err(ExtractError::Encrypted {
                format: DocumentFormat::Pdf,
            });
        }
        let pdfium = pdfium_library(&self.library)?;
        let document = pdfium
            .load_pdf_from_file(input.path, None)
            .map_err(|error| classify_load_error(&error))?;

        let mut builder = Builder::new(DocumentFormat::Pdf, limits.max_chars);
        builder.set_bytes_read(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        let pages = document.pages();
        let total = u32::try_from(pages.len()).unwrap_or(0);
        let mut chars_per_page: Vec<u32> = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
        for number in 1..=total {
            if cancel.is_cancelled() {
                return Err(ExtractError::Cancelled);
            }
            let locator = Some(Locator::Page {
                page: i64::from(number),
            });
            let index = i32::try_from(number).unwrap_or(1) - 1;
            let Ok(page) = pages.get(index) else {
                builder.add_failed_page(number);
                chars_per_page.push(0);
                continue;
            };
            let Ok(text) = page.text() else {
                builder.add_failed_page(number);
                chars_per_page.push(0);
                continue;
            };
            let text = text.all();
            let mut page_chars = 0u32;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                page_chars =
                    page_chars.saturating_add(u32::try_from(line.chars().count()).unwrap_or(0));
                builder.block(BlockKind::Paragraph, locator, Some(number), line)?;
            }
            chars_per_page.push(page_chars);
        }

        let failed = u32::try_from(builder.failed_pages().len()).unwrap_or(u32::MAX);
        if failed > 0 {
            let ratio = if total == 0 {
                1.0f32
            } else {
                failed as f32 / total as f32
            };
            if ratio > limits.max_failed_page_ratio {
                return Err(malformed(ParseStage::Parse));
            }
        }

        let candidates = ocr::scan_candidates(&chars_per_page, OCR_TEXT_THRESHOLD_CHARS_PER_PAGE);
        let text_chars: u32 = chars_per_page.iter().copied().sum();
        if text_chars == 0 {
            builder.mark_image_only();
        }
        let normalized = crate::registry::finish(builder, limits, cancel)?;
        if normalized.text.trim().is_empty() {
            return Err(ocr::no_text_error(total, &candidates));
        }
        Ok(normalized)
    }
}

fn malformed(stage: ParseStage) -> ExtractError {
    ExtractError::Malformed {
        format: DocumentFormat::Pdf,
        stage,
    }
}

/// Map a PDFium load failure to the typed error taxonomy (SPEC-0008 §5.9).
pub(crate) fn classify_load_error(error: &PdfiumError) -> ExtractError {
    match error {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            ExtractError::Encrypted {
                format: DocumentFormat::Pdf,
            }
        }
        PdfiumError::IoError(std::io::Error { .. }) => ExtractError::Io {
            kind: std::io::ErrorKind::Other,
        },
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FileError) => {
            ExtractError::Io {
                kind: std::io::ErrorKind::NotFound,
            }
        }
        _ => malformed(ParseStage::Open),
    }
}

pub(crate) fn pdfium_library(path: &Path) -> Result<&'static Pdfium, ExtractError> {
    let instance = PDFIUM.get_or_init(|| Pdfium::bind_to_library(path).map(Pdfium::new).ok());
    instance.as_ref().ok_or(ExtractError::Unsupported {
        format: DocumentFormat::Pdf,
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R4: an encrypted PDF is reported as Encrypted, not as empty.
    #[test]
    fn encrypted_pdf_is_encrypted_not_empty() {
        let directory = std::env::temp_dir().join(format!("seeky-enc-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("locked.pdf");
        std::fs::write(
            &path,
            b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\ntrailer << /Encrypt << /Filter /Standard >> >>\n%%EOF",
        )
        .expect("write");
        let extractor = PdfExtractor::new(std::env::temp_dir().join("missing-pdfium.dll"));
        let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::Pdf,
            class: seeky_core::FileClass::Document,
        };
        let error = extractor
            .extract(&input, &limits, &CancelToken::new())
            .expect_err("encrypted");
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(
            error,
            ExtractError::Encrypted {
                format: DocumentFormat::Pdf
            }
        );
        assert_ne!(error, ExtractError::Empty);
    }

    // SPEC-0008-R3: a PDF that is not a PDF is refused by its signature.
    #[test]
    fn mislabelled_pdf_is_refused() {
        let directory = std::env::temp_dir().join(format!("seeky-badpdf-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("not.pdf");
        std::fs::write(&path, "just text").expect("write");
        let extractor = PdfExtractor::new(std::env::temp_dir().join("missing-pdfium.dll"));
        let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::Pdf,
            class: seeky_core::FileClass::Document,
        };
        let error = extractor
            .extract(&input, &limits, &CancelToken::new())
            .expect_err("malformed");
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(
            error,
            ExtractError::Malformed {
                format: DocumentFormat::Pdf,
                stage: ParseStage::Open
            }
        );
    }

    // SPEC-0008-R4: PDFium's password error maps to Encrypted.
    #[test]
    fn password_error_maps_to_encrypted() {
        let error = classify_load_error(&PdfiumError::PdfiumLibraryInternalError(
            PdfiumInternalError::PasswordError,
        ));
        assert_eq!(
            error,
            ExtractError::Encrypted {
                format: DocumentFormat::Pdf
            }
        );
    }

    #[test]
    fn no_text_is_image_only_when_every_page_is_a_candidate() {
        assert_eq!(ocr::no_text_error(2, &[1, 2]), ExtractError::ImageOnly);
    }
}
