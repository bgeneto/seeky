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
        DocumentFormat::Docx
        | DocumentFormat::Pptx
        | DocumentFormat::Odt
        // 2: 0.7.9 and earlier builds recorded a file that another program held as
        // damaged, and a spreadsheet with the wrong extension too.
        | DocumentFormat::Xlsx
        | DocumentFormat::Xls
        | DocumentFormat::Image => 2,
        DocumentFormat::PlainText
        | DocumentFormat::Markdown
        | DocumentFormat::Html
        | DocumentFormat::Pdf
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
        | DocumentFormat::CodeText => 1,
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

    // SPEC-0008-R36: each bump makes every installation read all the files of the
    // format again, so this list only grows on purpose.
    #[test]
    fn recipe_table_bumps_only_the_formats_of_the_spec() {
        let bumped: Vec<(DocumentFormat, u32)> = DocumentFormat::ALL
            .into_iter()
            .map(|format| (format, recipe_version(format)))
            .filter(|(_, version)| *version != 1)
            .collect();
        assert_eq!(
            bumped,
            vec![
                (DocumentFormat::Docx, 2),
                (DocumentFormat::Xlsx, 2),
                (DocumentFormat::Xls, 2),
                (DocumentFormat::Pptx, 2),
                (DocumentFormat::Odt, 2),
                (DocumentFormat::Image, 2),
            ]
        );
    }
}
