//! SPEC-0008-R12: the fuzz target for the PDF page reader.
//!
//! PDFium is a provisioned native library, so the target binds it only when
//! `SEEKY_PDFIUM_DLL` names one. Without it the harness still exercises
//! detection, the encryption marker, and the typed refusals, and the report says
//! which mode the recorded run used.
// formats: Pdf
#![no_main]

use seeky_core::DocumentFormat;
use seeky_extract_fuzz::{harness, split};

const FORMATS: &[DocumentFormat] = &[DocumentFormat::Pdf];

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Some((format, payload)) = split(data, FORMATS) {
        harness(format, payload);
    }
});
