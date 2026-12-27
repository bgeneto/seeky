//! Extraction recipe versions (SPEC-0008-R36 and R38, ADR-0091, ADR-0106).
//!
//! The table lists, for each [`DocumentFormat`] and for TIFF by itself, the
//! changes of its reader in order. A change that alters any part of an
//! `ExtractedDocument` for unchanged input (text, blocks and spans, locators,
//! language, partial coverage, or the skip outcome) is added to the list of
//! every affected format, including a change in a shared helper and a
//! dependency upgrade that changes output. Its [`Change`] says which files it
//! touches. A change is never removed, moved, or given another scope: stored
//! stamps count the places. Version 1 is the output of 0.7.3 and earlier
//! builds. The engine re-extracts the stale files once (SPEC-0007-R62).

use seeky_core::{DocumentFormat, RecipeVersions, TIFF_EXTENSIONS};

/// The files that one change of a reader touches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Change {
    /// The output of files with text changes.
    Every,
    /// Only what was refused or without text changes.
    WithoutText,
}

/// The changes of the TIFF reader.
const TIFF: &[Change] = &[
    // 2: a picture above the limit of the recognizer is reduced, not refused
    // (ADR-0107).
    Change::WithoutText,
    // 3: every page is read, and Group 3 and palette pictures (ADR-0106).
    Change::Every,
    // 4: a picture that another program held was recorded as damaged.
    Change::WithoutText,
];

/// The extraction recipe versions of a file of `format` with `extension`
/// (lowercase, without a dot; empty for the format as a whole).
#[must_use]
pub fn recipe_versions(format: DocumentFormat, extension: &str) -> RecipeVersions {
    versions_of(changes(format, extension, TIFF))
}

/// The number of a change is its place in the list: the first one is version 2.
/// A file with text is stale below the last change that touches it, and a file
/// without text below the last change of all.
fn versions_of(changes: &[Change]) -> RecipeVersions {
    let number = |place: usize| u32::try_from(place + 2).unwrap_or(u32::MAX);
    RecipeVersions {
        with_text: changes
            .iter()
            .rposition(|change| *change == Change::Every)
            .map_or(1, number),
        without_text: changes.len().checked_sub(1).map_or(1, number),
    }
}

/// The table. The `match` has no wildcard arm, so a new format does not compile
/// until it has its list. The TIFF list is a parameter, so that a test can tell
/// it from the image list while both are equal.
fn changes(format: DocumentFormat, extension: &str, tiff: &'static [Change]) -> &'static [Change] {
    match format {
        // 2: keeps the space between formatted runs (`e552dfec`); `pptx` also
        // drops slide-number and date placeholders (`ba7eb5fb`).
        DocumentFormat::Docx | DocumentFormat::Pptx | DocumentFormat::Odt => &[Change::Every],
        // 2: 0.7.9 and earlier builds recorded a file that another program held
        // as damaged, and a spreadsheet with the wrong extension too.
        DocumentFormat::Xlsx | DocumentFormat::Xls => &[Change::Every],
        // 2: a group that is not text hides nothing outside itself, and `\u`
        // above 32,767 is read (SPEC-0008-R37).
        DocumentFormat::Rtf => &[Change::Every],
        // 2: bytes may stand before the signature, and a PDF whose pages hold no
        // letter and no digit goes to OCR (SPEC-0008-R37).
        DocumentFormat::Pdf => &[Change::WithoutText],
        DocumentFormat::Image if TIFF_EXTENSIONS.contains(&extension) => tiff,
        // 2: the names of characters of HTML 4.01 are read as the characters
        // (SPEC-0008-R2). Mail bodies and EPUB chapters go through the same
        // reader.
        DocumentFormat::Html
        | DocumentFormat::Epub
        | DocumentFormat::Eml
        | DocumentFormat::Mbox => &[Change::Every],
        DocumentFormat::PlainText
        | DocumentFormat::Markdown
        | DocumentFormat::Ods
        | DocumentFormat::Odp
        | DocumentFormat::Csv
        | DocumentFormat::Json
        | DocumentFormat::Jsonl
        | DocumentFormat::Xml
        | DocumentFormat::Yaml
        | DocumentFormat::Toml
        | DocumentFormat::Rst
        | DocumentFormat::Log
        | DocumentFormat::CodeText => &[],
        // 2: 0.7.9 and earlier builds recorded a picture that another program
        // held as damaged. 3: a picture above the limit of the recognizer is
        // reduced, not refused (ADR-0107).
        DocumentFormat::Image => &[Change::Every, Change::WithoutText],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::SUPPORTED_EXTENSIONS;

    // SPEC-0008-R36
    #[test]
    fn every_document_format_has_a_recipe_version() {
        for format in DocumentFormat::ALL {
            assert!(recipe_versions(format, "").with_text >= 1, "{format:?}");
        }
    }

    // SPEC-0008-R36 and R37, ADR-0091 decision 7, ADR-0106 decision 10, ADR-0107
    #[test]
    fn recipe_changes_are_the_documented_ones() {
        for format in DocumentFormat::ALL {
            let expected = match format {
                DocumentFormat::Docx
                | DocumentFormat::Xlsx
                | DocumentFormat::Xls
                | DocumentFormat::Pptx
                | DocumentFormat::Odt
                | DocumentFormat::Rtf
                | DocumentFormat::Html
                | DocumentFormat::Epub
                | DocumentFormat::Eml
                | DocumentFormat::Mbox => RecipeVersions::same(2),
                DocumentFormat::Pdf => RecipeVersions {
                    with_text: 1,
                    without_text: 2,
                },
                DocumentFormat::Image => RecipeVersions {
                    with_text: 2,
                    without_text: 3,
                },
                _ => RecipeVersions::same(1),
            };
            assert_eq!(recipe_versions(format, ""), expected, "{format:?}");
        }
        for extension in TIFF_EXTENSIONS {
            assert_eq!(
                recipe_versions(DocumentFormat::Image, extension),
                RecipeVersions {
                    with_text: 3,
                    without_text: 4,
                },
                "{extension}"
            );
        }
    }

    // SPEC-0008-R36: each bump makes every installation read all the files of the
    // format again, so this list only grows on purpose.
    #[test]
    fn recipe_table_bumps_only_the_formats_of_the_spec() {
        let bumped: Vec<(DocumentFormat, u32)> = DocumentFormat::ALL
            .into_iter()
            .map(|format| (format, recipe_versions(format, "").with_text))
            .filter(|(_, version)| *version != 1)
            .collect();
        assert_eq!(
            bumped,
            vec![
                (DocumentFormat::Html, 2),
                (DocumentFormat::Docx, 2),
                (DocumentFormat::Xlsx, 2),
                (DocumentFormat::Xls, 2),
                (DocumentFormat::Pptx, 2),
                (DocumentFormat::Odt, 2),
                (DocumentFormat::Rtf, 2),
                (DocumentFormat::Epub, 2),
                (DocumentFormat::Eml, 2),
                (DocumentFormat::Mbox, 2),
                (DocumentFormat::Image, 2),
            ]
        );
    }

    /// Every list of up to four changes.
    fn every_short_list() -> Vec<Vec<Change>> {
        let mut lists = vec![Vec::new()];
        let mut start = 0;
        for _ in 0..4 {
            let end = lists.len();
            for index in start..end {
                for change in [Change::Every, Change::WithoutText] {
                    let mut longer = lists[index].clone();
                    longer.push(change);
                    lists.push(longer);
                }
            }
            start = end;
        }
        lists
    }

    // SPEC-0008-R38
    #[test]
    fn the_version_for_files_without_text_is_never_below_the_other() {
        let lists = every_short_list();
        assert_eq!(lists.len(), 31);
        for list in lists {
            let versions = versions_of(&list);
            assert!(
                versions.with_text >= 1 && versions.without_text >= versions.with_text,
                "{list:?}: {versions:?}"
            );
        }
    }

    // SPEC-0008-R38: a stamp given before a change for every file is below it,
    // also when changes for the files without text came in between.
    #[test]
    fn a_change_for_every_file_is_above_every_stamp_given_before() {
        for mut list in every_short_list() {
            let stamp = versions_of(&list).without_text;
            list.push(Change::Every);
            let versions = versions_of(&list);
            assert!(versions.with_text > stamp, "{list:?}: {versions:?}");
        }
    }

    // SPEC-0008-R38, ADR-0106 decision 10
    #[test]
    fn tiff_has_a_version_of_its_own() {
        // A list that no reader has.
        const RAISED: &[Change] = &[Change::WithoutText, Change::WithoutText, Change::Every];
        for entry in SUPPORTED_EXTENSIONS {
            let tiff = matches!(entry.extension, "tif" | "tiff");
            assert_eq!(
                changes(entry.format, entry.extension, RAISED) == RAISED,
                tiff,
                "{}",
                entry.extension
            );
        }
        assert_ne!(changes(DocumentFormat::Image, "", RAISED), RAISED);
        for extension in TIFF_EXTENSIONS {
            assert_eq!(
                seeky_core::classify_extension(extension).map(|(format, _)| format),
                Some(DocumentFormat::Image)
            );
        }
    }
}
