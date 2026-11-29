//! SPEC-0008-R12: the fuzz target for the RTF control-word subset.
// formats: Rtf
#![no_main]

use seeky_core::DocumentFormat;
use seeky_extract_fuzz::{harness, split};

const FORMATS: &[DocumentFormat] = &[DocumentFormat::Rtf];

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Some((format, payload)) = split(data, FORMATS) {
        harness(format, payload);
    }
});
