//! PDF pages through PDFium's text layer (SPEC-0008 §5.2, Appendix B).
//!
//! Reading order is whatever the library returns and is reported, never
//! corrected by heuristics in v1 (§7 R-c). A page that cannot be read is a
//! counted failure, and a partial document is allowed only below
//! `max_failed_page_ratio` (SPEC-0008-R4). An encrypted document is `Encrypted`,
//! never an empty one.

use crate::blocks::Builder;
use crate::ocr;
use crate::read::{OpenDocument, io_error, read_prefix, read_tail};
use pdfium_render::prelude::{PdfDocument, Pdfium, PdfiumError, PdfiumInternalError};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, Locator, ParseStage, PartialReason,
};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

/// `extract.ocr.text_threshold_chars_per_page` (§4.5), owned by SPEC-0009.
pub(crate) const OCR_TEXT_THRESHOLD_CHARS_PER_PAGE: u32 = 40;

/// Marker every PDF has at or near the start of the file.
const PDF_HEADER: &[u8] = b"%PDF-";

/// Where the marker may stand: files with bytes before it exist, and PDFium
/// reads them (SPEC-0008-R37 (a)).
const PDF_HEADER_PROBE_BYTES: usize = 1_024;

/// The cross-reference trailer's encryption entry.
const PDF_ENCRYPT: &[u8] = b"/Encrypt";

/// How much of the PDF tail the encryption hint reads. The trailer is at the
/// end; 64 KiB covers it without buffering a 259 MiB document (ADR-0058).
const PDF_TAIL_PROBE_BYTES: u64 = 64 * 1024;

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
        // ADR-0058: probe a bounded prefix and tail, never the whole file. The
        // tail's `/Encrypt` is only the library-free hint; PDFium's
        // PasswordError is the authority whenever PDFium is available.
        let declared = std::fs::metadata(input.path)
            .map_err(|error| io_error(&error))?
            .len();
        let header = read_prefix(input.path, PDF_HEADER_PROBE_BYTES as u64, cancel)?;
        if !has_signature(&header) {
            return Err(malformed(ParseStage::Open));
        }
        let tail = read_tail(input.path, PDF_TAIL_PROBE_BYTES, cancel)?;
        let encryption_hint = contains(&tail, PDF_ENCRYPT);
        let pdfium = match pdfium_library(&self.library) {
            Ok(pdfium) => pdfium,
            Err(ExtractError::Unsupported { .. }) if encryption_hint => {
                return Err(ExtractError::Encrypted {
                    format: DocumentFormat::Pdf,
                });
            }
            Err(error) => return Err(error),
        };
        open_pdf(pdfium, input.path)?
            .read(|document| Self::read_pages(document, declared, limits, cancel))
            .map_err(|kind| ExtractError::Io { kind })?
    }
}

impl PdfExtractor {
    /// The text of the pages that one pass covers.
    fn read_pages(
        document: &PdfDocument<'_>,
        declared: u64,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let mut builder = Builder::new(DocumentFormat::Pdf, limits.max_chars);
        builder.set_bytes_read(declared);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        let pages = document.pages();
        let total = u32::try_from(pages.len()).unwrap_or(0);
        builder.set_total_pages(total);
        let start = limits.start_page.max(1);
        if start > total {
            return Err(ocr::no_text_error(total, &[]));
        }
        let page_cap = limits.max_pages_per_pass.max(1);
        let mut chars_per_page: Vec<u32> = vec![0; usize::try_from(total).unwrap_or(0)];
        let mut visited = 0u32;
        let mut next_page = None;
        let mut stop_reason = None;
        for number in start..=total {
            if cancel.is_cancelled() {
                return Err(ExtractError::Cancelled);
            }
            if visited >= page_cap {
                next_page = Some(number);
                stop_reason = Some(PartialReason::PageBudget);
                break;
            }
            if visited > 0 && builder.deadline_expired() {
                next_page = Some(number);
                stop_reason = Some(PartialReason::Deadline);
                break;
            }
            let locator = Some(Locator::Page {
                page: i64::from(number),
            });
            let index = i32::try_from(number).unwrap_or(1) - 1;
            let Ok(page) = pages.get(index) else {
                builder.add_failed_page(number);
                visited = visited.saturating_add(1);
                continue;
            };
            let Ok(text) = page.text() else {
                builder.add_failed_page(number);
                visited = visited.saturating_add(1);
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
            }
            // ADR-0058: stop before a page that would cross the text budget,
            // so a range boundary never cuts a page. A single page larger than
            // the whole budget is added and the builder caps it at a character
            // boundary; the next pass resumes at the following page.
            if builder.chars() > 0 && builder.chars().saturating_add(page_chars) > limits.max_chars
            {
                next_page = Some(number);
                stop_reason = Some(PartialReason::CharBudget);
                break;
            }
            let page_overflow = page_chars > limits.max_chars;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                builder.block(BlockKind::Paragraph, locator, Some(number), line)?;
            }
            chars_per_page[usize::try_from(index).unwrap_or(usize::MAX)] =
                candidate_chars(&text, page_chars);
            visited = visited.saturating_add(1);
            if builder.deadline_expired() {
                next_page = Some(number.saturating_add(1));
                stop_reason = Some(PartialReason::Deadline);
                break;
            }
            if page_overflow {
                next_page = Some(number.saturating_add(1));
                stop_reason = Some(PartialReason::CharBudget);
                break;
            }
        }
        if let (Some(next), Some(reason)) = (next_page, stop_reason) {
            builder.mark_partial(reason, None, Some(next));
        }

        let failed = u32::try_from(builder.failed_pages().len()).unwrap_or(u32::MAX);
        if failed > 0 {
            let ratio = if visited == 0 {
                1.0f32
            } else {
                failed as f32 / visited as f32
            };
            if ratio > limits.max_failed_page_ratio {
                return Err(malformed(ParseStage::Parse));
            }
        }

        let candidates = ocr::scan_candidates(&chars_per_page, OCR_TEXT_THRESHOLD_CHARS_PER_PAGE);
        // SPEC-0008-R37 (b): the pages are pictures, whatever marks stand on
        // them, so the file goes to OCR instead of being one without text.
        if without_searchable_text(start, &chars_per_page) {
            return Err(ExtractError::ImageOnly);
        }
        let normalized = crate::registry::finish(builder, limits, cancel)?;
        if normalized.text.trim().is_empty() {
            return Err(ocr::no_text_error(total, &candidates));
        }
        Ok(normalized)
    }
}

/// Whether the signature stands in the first 1,024 bytes of `start`, the
/// beginning of a file.
pub(crate) fn has_signature(start: &[u8]) -> bool {
    contains(
        &start[..start.len().min(PDF_HEADER_PROBE_BYTES)],
        PDF_HEADER,
    )
}

/// How many of a page's characters count when the pages for OCR are chosen: none
/// without a letter or a digit of any script (SPEC-0008-R37 (b), as in R35).
fn candidate_chars(text: &str, page_chars: u32) -> u32 {
    if text.chars().any(char::is_alphanumeric) {
        page_chars
    } else {
        0
    }
}

/// Whether a pass from the first page found no page with a letter or a digit. A
/// later pass says nothing about the whole document.
fn without_searchable_text(start: u32, chars_per_page: &[u32]) -> bool {
    start == 1 && chars_per_page.iter().all(|chars| *chars == 0)
}

/// Open a PDF. PDFium reads its pages from the file when they are used.
pub(crate) fn open_pdf<'a>(
    pdfium: &'a Pdfium,
    path: &Path,
) -> Result<OpenDocument<PdfDocument<'a>>, ExtractError> {
    let file = File::open(path).map_err(|error| io_error(&error))?;
    OpenDocument::load(file, |file| pdfium.load_pdf_from_reader(file, None))
        .map_err(|kind| ExtractError::Io { kind })?
        .map_err(|error| classify_load_error(&error))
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

    // SPEC-0008-R37 (a). Without the library, a file that passes the signature
    // check reaches the encryption hint.
    #[test]
    fn a_pdf_with_bytes_before_its_signature_is_read() {
        let directory = std::env::temp_dir().join(format!("seeky-preamble-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let extractor = PdfExtractor::new(std::env::temp_dir().join("missing-pdfium.dll"));
        let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
        let refusal = |preamble: usize| {
            let path = directory.join(format!("{preamble}.pdf"));
            let mut bytes = vec![b' '; preamble];
            bytes.extend_from_slice(b"%PDF-1.7\ntrailer << /Encrypt 1 0 R >>\n%%EOF");
            std::fs::write(&path, bytes).expect("write");
            let input = ExtractInput {
                path: &path,
                format: DocumentFormat::Pdf,
                class: seeky_core::FileClass::Document,
            };
            extractor
                .extract(&input, &limits, &CancelToken::new())
                .expect_err("no library")
        };
        let encrypted = ExtractError::Encrypted {
            format: DocumentFormat::Pdf,
        };
        // 1,019 is the last place where the whole signature is in 1,024 bytes.
        for preamble in [0, 3, 27, 1_019] {
            assert_eq!(refusal(preamble), encrypted, "{preamble} bytes before");
        }
        for preamble in [1_020, 4_096] {
            assert_eq!(
                refusal(preamble),
                malformed(ParseStage::Open),
                "{preamble} bytes before"
            );
        }
        let _ = std::fs::remove_dir_all(&directory);
    }

    // SPEC-0008-R37 (b): marks are not text, and letters and digits of every
    // script are.
    #[test]
    fn a_pdf_page_without_a_letter_is_a_candidate() {
        let counted = |page: &str| {
            candidate_chars(page, u32::try_from(page.chars().count()).expect("length"))
        };
        let marks = "\u{2022} \u{2014} \u{2026} ( ) . . . . . . . . . . . . . . . . . . . . .";
        let pages = [
            marks,
            "Renova\u{00e7}\u{00e3}o autom\u{00e1}tica do contrato de arrendamento.",
            "\u{5408}\u{540c}\u{7eed}\u{7ea6}\u{6761}\u{6b3e}\u{5408}\u{540c}\u{7eed}\u{7ea6}\
             \u{6761}\u{6b3e}\u{5408}\u{540c}\u{7eed}\u{7ea6}\u{6761}\u{6b3e}\u{5408}\u{540c}\
             \u{7eed}\u{7ea6}\u{6761}\u{6b3e}\u{5408}\u{540c}\u{7eed}\u{7ea6}\u{6761}\u{6b3e}\
             \u{5408}\u{540c}\u{7eed}\u{7ea6}\u{6761}\u{6b3e}\u{5408}\u{540c}\u{7eed}\u{7ea6}\
             \u{6761}\u{6b3e}\u{5408}\u{540c}\u{7eed}\u{7ea6}\u{6761}\u{6b3e}",
            "12 345 678 901 234 567 890 123 456 789 012 345",
        ];
        let chars = pages.map(counted);
        assert_eq!(chars[0], 0);
        assert_eq!(
            ocr::scan_candidates(&chars, OCR_TEXT_THRESHOLD_CHARS_PER_PAGE),
            vec![1]
        );

        // A document of such pages only is pictures.
        assert!(without_searchable_text(1, &[counted(marks), counted("")]));
        assert!(!without_searchable_text(
            1,
            &[counted(marks), counted("- 3 -")]
        ));
        // A later pass of a long document says nothing about the whole.
        assert!(!without_searchable_text(2, &[counted(marks)]));
    }

    // SPEC-0008 §5.9: PDFium reads the pages one by one. When the file cannot be
    // read any more, the rest is not taken for empty pages.
    #[cfg(windows)] // Only there does a lock keep other readers out.
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn pages_that_cannot_be_read_are_not_taken_for_empty_ones() {
        let library = std::env::var_os("SEEKY_PDFIUM_DLL").expect("SEEKY_PDFIUM_DLL");
        // One library serves the whole process; another test may have loaded it.
        let loaded = Pdfium::bind_to_library(library);
        let pdfium = loaded.map_or_else(|_| Pdfium::default(), Pdfium::new);
        let directory = std::env::temp_dir().join(format!("seeky-held-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("four-pages.pdf");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multi_page.pdf");
        std::fs::copy(fixture, &path).expect("copy");
        let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
        let text = |document: &PdfDocument<'_>| {
            PdfExtractor::read_pages(document, 0, &limits, &CancelToken::new())
        };

        let document = open_pdf(&pdfium, &path).expect("open");
        let other_program = File::options().write(true).open(&path).expect("open");
        other_program.lock().expect("lock");
        assert!(document.read(text).is_err());
        let held = open_pdf(&pdfium, &path).err();
        assert!(matches!(held, Some(ExtractError::Io { .. })), "{held:?}");

        other_program.unlock().expect("unlock");
        let document = open_pdf(&pdfium, &path).expect("open");
        let read = document.read(text).expect("readable").expect("text");
        assert!(read.text.contains("General context"));
        drop(document);
        std::fs::remove_dir_all(&directory).expect("clean");
    }

    #[test]
    fn no_text_is_image_only_when_every_page_is_a_candidate() {
        assert_eq!(ocr::no_text_error(2, &[1, 2]), ExtractError::ImageOnly);
    }
}
