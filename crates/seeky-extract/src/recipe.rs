//! Extraction recipe versions (SPEC-0008-R36, ADR-0091).
//!
//! One version per [`DocumentFormat`]. A change that alters any part of an
//! `ExtractedDocument` for unchanged input (text, blocks and spans, locators,
//! language, partial coverage, or the skip outcome) bumps every affected
//! format, including a change in a shared helper and a dependency upgrade that
//! changes output. Version 1 is the output of 0.7.3 and earlier builds. The
//! engine re-extracts a bumped format's indexed files once (SPEC-0007-R62).

use seeky_core::DocumentFormat;

/// The extraction recipe version of `format`. The `match` has no wildcard arm,
/// so a new format does not compile until it has a version.
#[must_use]
pub const fn recipe_version(format: DocumentFormat) -> u32 {
    match format {
        // 2: `e552dfec` keeps the space between formatted runs; `pptx` also
        // `ba7eb5fb`, which drops slide-number and date placeholders.
        DocumentFormat::Docx | DocumentFormat::Pptx | DocumentFormat::Odt => 2,
        DocumentFormat::PlainText
        | DocumentFormat::Markdown
        | DocumentFormat::Html
        | DocumentFormat::Pdf
        | DocumentFormat::Xlsx
        | DocumentFormat::Xls
        | DocumentFormat::Ods
        | DocumentFormat::Odp
        | DocumentFormat::Rtf
        | DocumentFormat::Epub
        | DocumentFormat::Eml
        | DocumentFormat::Mbox
        | DocumentFormat::Csv
        | DocumentFormat::Json
        | DocumentFormat::Jsonl
        | DocumentFormat::Xml
        | DocumentFormat::Yaml
        | DocumentFormat::Toml
        | DocumentFormat::Rst
        | DocumentFormat::Log
        | DocumentFormat::CodeText
        | DocumentFormat::Image => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R36
    #[test]
    fn every_document_format_has_a_recipe_version() {
        for format in DocumentFormat::ALL {
            assert!(recipe_version(format) >= 1, "{format:?}");
        }
    }

    // SPEC-0008-R36, ADR-0091 decision 7
    #[test]
    fn initial_recipe_table_bumps_only_docx_pptx_odt() {
        let bumped: Vec<DocumentFormat> = DocumentFormat::ALL
            .into_iter()
            .filter(|format| recipe_version(*format) != 1)
            .collect();
        assert_eq!(
            bumped,
            vec![
                DocumentFormat::Docx,
                DocumentFormat::Pptx,
                DocumentFormat::Odt
            ]
        );
        for format in &bumped {
            assert_eq!(recipe_version(*format), 2, "{format:?}");
        }
    }
}
