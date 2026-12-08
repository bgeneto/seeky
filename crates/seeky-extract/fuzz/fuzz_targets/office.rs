//! SPEC-0008-R12: the fuzz target for the OOXML/ODF container parsers (DOCX,
//! ODT, PPTX, ODP).
// formats: Docx, Odt, Pptx, Odp
#![no_main]

use seeky_core::DocumentFormat;
use seeky_extract_fuzz::{harness, split};

const FORMATS: &[DocumentFormat] = &[
    DocumentFormat::Docx,
    DocumentFormat::Odt,
    DocumentFormat::Pptx,
    DocumentFormat::Odp,
];

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Some((format, payload)) = split(data, FORMATS) {
        harness(format, payload);
    }
});
