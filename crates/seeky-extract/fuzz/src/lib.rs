//! Shared harness for the per-family fuzz targets (SPEC-0008-R12).
//!
//! Every target follows one contract so the corpus is uniform and the
//! `fuzz_targets_cover_every_format_family` test can read the layout:
//!
//! - The target declares its family as a `// formats: A, B` line, one
//!   `DocumentFormat` debug name per selector index, in order.
//! - An input's **first byte selects** the format (`byte % formats.len()`); the
//!   rest is the payload, written to a temporary file with that format's
//!   canonical extension so detection routes it the way production does.
//! - A panic, an abort, or a hang is the finding. A typed `ExtractError` is a
//!   pass: SPEC-0008-R4 allows one for every hostile input.
//!
//! The committed seed corpus in `../corpus/<target>/` uses the same layout; see
//! `../corpus/README.md`.

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractionService,
};
use seeky_extract::InProcessExtraction;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// The largest payload any target tries, in bytes. libFuzzer's own `-max_len`
/// bounds the input too; this keeps a single execution's file I/O bounded.
const MAX_PAYLOAD_BYTES: usize = 1 << 20;

/// What one execution produced, for a target that wants to assert on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// A document was extracted; its character count.
    Extracted(u32),
    /// A typed rejection.
    Rejected(ExtractError),
}

/// Split an input: the first byte selects the format, the rest is the payload.
#[must_use]
pub fn split<'a>(data: &'a [u8], formats: &[DocumentFormat]) -> Option<(DocumentFormat, &'a [u8])> {
    if formats.is_empty() {
        return None;
    }
    let (selector, payload) = data.split_first()?;
    let index = usize::from(*selector) % formats.len();
    formats.get(index).map(|format| (*format, payload))
}

/// The canonical extension Appendix A gives a format.
#[must_use]
pub fn extension_of(format: DocumentFormat) -> &'static str {
    seeky_core::SUPPORTED_EXTENSIONS
        .iter()
        .find(|entry| entry.format == format)
        .map(|entry| entry.extension)
        .unwrap_or("txt")
}

/// The service every execution reuses.
///
/// PDFium binds once per process, so the PDF target takes the library path from
/// `SEEKY_PDFIUM_DLL` when the runner provisions one; without it the PDF target
/// still exercises detection and the encrypted/malformed paths, and every PDF
/// payload is the typed `Unsupported`.
fn service() -> &'static Arc<dyn ExtractionService> {
    static SERVICE: OnceLock<Arc<dyn ExtractionService>> = OnceLock::new();
    SERVICE.get_or_init(|| match std::env::var_os("SEEKY_PDFIUM_DLL") {
        Some(library) => Arc::new(InProcessExtraction::with_pdfium(PathBuf::from(library))),
        None => Arc::new(InProcessExtraction::new()),
    })
}

/// Write one payload to a temporary file and extract it as `format`.
#[must_use]
pub fn extract(format: DocumentFormat, payload: &[u8]) -> Outcome {
    let payload = &payload[..payload.len().min(MAX_PAYLOAD_BYTES)];
    let label = format!("{format:?}");
    let path = std::env::temp_dir().join(format!(
        "seeky-fuzz-{}-{}.{}",
        std::process::id(),
        label.to_ascii_lowercase(),
        extension_of(format)
    ));
    if std::fs::write(&path, payload).is_err() {
        return Outcome::Rejected(ExtractError::Io {
            kind: std::io::ErrorKind::Other,
        });
    }
    let input = ExtractInput {
        path: &path,
        format,
        class: seeky_core::classify_extension(extension_of(format))
            .map(|(_format, class)| class)
            .unwrap_or(seeky_core::FileClass::Document),
    };
    let outcome = service().extract(
        &input,
        &ExtractLimits::for_format(format),
        &CancelToken::new(),
    );
    let _ = std::fs::remove_file(&path);
    match outcome {
        Ok(document) => Outcome::Extracted(document.char_len()),
        Err(error) => Outcome::Rejected(error),
    }
}

/// Run one input: the only thing a target has to do.
pub fn harness(format: DocumentFormat, payload: &[u8]) {
    let _outcome = extract(format, payload);
}
