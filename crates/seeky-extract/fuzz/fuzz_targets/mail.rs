//! SPEC-0008-R12: the fuzz target for the mail parsers (EML and MBOX).
// formats: Eml, Mbox
#![no_main]

use seeky_core::DocumentFormat;
use seeky_extract_fuzz::{harness, split};

const FORMATS: &[DocumentFormat] = &[DocumentFormat::Eml, DocumentFormat::Mbox];

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Some((format, payload)) = split(data, FORMATS) {
        harness(format, payload);
    }
});
