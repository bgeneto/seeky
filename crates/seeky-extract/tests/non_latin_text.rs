//! Non-Latin UTF-8 text decodes as text, never `Binary` (SPEC-0008-R7).
//!
//! The binary test is defined over decoded characters, so a multi-byte UTF-8
//! sequence's continuation bytes can never be mistaken for control bytes. These
//! fixtures are synthetic and redistributable (ADR-0022): Greek, Cyrillic, and
//! Arabic paragraphs written for this test, holding no personal data.

#![allow(clippy::unwrap_used)]

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractionService,
    FileClass,
};
use seeky_extract::InProcessExtraction;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn extract(
    path: &Path,
    format: DocumentFormat,
) -> Result<seeky_core::ExtractedDocument, ExtractError> {
    let service = InProcessExtraction::new();
    let limits = ExtractLimits::for_format(format);
    let input = ExtractInput {
        path,
        format,
        class: FileClass::Document,
    };
    service.extract(&input, &limits, &CancelToken::new())
}

/// Extract one fixture and assert it is real text, not a lossy guess.
fn assert_decodes_as_text(name: &str, format: DocumentFormat, marker: &str) {
    let document = extract(&fixture(name), format)
        .unwrap_or_else(|error| panic!("{name} must decode as text, got {error:?}"));
    assert!(
        document.text.contains(marker),
        "{name}: decoded text lost {marker:?}: {:?}",
        document.text
    );
    assert_eq!(
        document.stats.lossy_replacements, 0,
        "{name}: valid UTF-8 must not be replaced"
    );
    assert!(!document.blocks.is_empty(), "{name}: no blocks");
    assert_eq!(
        document.stats.chars,
        document.char_len(),
        "{name}: statistics disagree with the text"
    );
}

// SPEC-0008-R7: Greek plain text is text.
#[test]
fn greek_plain_text_decodes_as_text() {
    assert_decodes_as_text("greek.txt", DocumentFormat::PlainText, "αναζήτηση");
}

// SPEC-0008-R7: Cyrillic Markdown is text.
#[test]
fn cyrillic_markdown_decodes_as_text() {
    assert_decodes_as_text("cyrillic.md", DocumentFormat::Markdown, "ПРИЛОЖЕНИЕ");
}

// SPEC-0008-R7: Arabic HTML is text.
#[test]
fn arabic_html_decodes_as_text() {
    assert_decodes_as_text("arabic.html", DocumentFormat::Html, "الْبَحْثُ");
}

// SPEC-0008-R7: a real binary still never becomes text, with the binary test
// strengthened rather than traded away for the non-Latin case.
#[test]
fn binary_text_stays_binary_after_the_decoded_control_test() {
    let directory =
        std::env::temp_dir().join(format!("seeky-non-latin-binary-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("temp dir");

    // NULs dominate: refused before decoding.
    let mut nuls = vec![b'a'; 64];
    nuls.extend_from_slice(&[0u8; 16]);
    // Invalid UTF-8 plus raw ASCII controls: refused after decoding.
    let mut invalid = b"plain words then garbage ".repeat(8);
    for _ in 0..6 {
        invalid.extend_from_slice(&[0x01, 0x02, 0x03, 0x07, 0x0B, 0xFF, 0xFE, 0x80, 0x9F, 0xC0]);
    }

    for (name, bytes, format) in [
        ("nuls.txt", nuls, DocumentFormat::PlainText),
        ("invalid.md", invalid, DocumentFormat::Markdown),
    ] {
        let path = directory.join(name);
        std::fs::write(&path, &bytes).expect("write binary");
        assert_eq!(
            extract(&path, format).expect_err("binary"),
            ExtractError::Binary,
            "{name}"
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}
