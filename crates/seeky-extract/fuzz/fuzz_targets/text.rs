//! SPEC-0008-R12: the fuzz target for the line-oriented family (plain text,
//! logs, code, CSV, RST, and the data and markup text views).
// formats: PlainText, Log, CodeText, Csv, Json, Jsonl, Xml, Yaml, Toml, Rst
#![no_main]

use seeky_core::DocumentFormat;
use seeky_extract_fuzz::{harness, split};

const FORMATS: &[DocumentFormat] = &[
    DocumentFormat::PlainText,
    DocumentFormat::Log,
    DocumentFormat::CodeText,
    DocumentFormat::Csv,
    DocumentFormat::Json,
    DocumentFormat::Jsonl,
    DocumentFormat::Xml,
    DocumentFormat::Yaml,
    DocumentFormat::Toml,
    DocumentFormat::Rst,
];

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Some((format, payload)) = split(data, FORMATS) {
        harness(format, payload);
    }
});
