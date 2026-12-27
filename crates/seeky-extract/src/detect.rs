//! Format detection and routing (SPEC-0008-R3, §5.1).
//!
//! The extension routes a file; the content decides when the container is
//! ambiguous or contradicts the extension. A mislabeled file is either
//! extracted with the detected format or refused with a typed error, and it is
//! never handed to the wrong parser.

use crate::formats::pdf;
use crate::read::{io_error, readable};
use crate::xml::{Event, Events, local_name};
use seeky_core::{DocumentFormat, ExtractError, ParseStage};
use std::io::Read;
use std::path::Path;

/// Bytes read for the signature check.
const SIGNATURE_BYTES: u64 = 2_048;

/// Maximum prefix of `content.xml` probed when an ODF container omits `mimetype`
/// (SPEC-0008 §5.1 step 2).
const ODF_ROOT_PROBE_BYTES: u64 = 4_096;

/// Decide the format to extract.
///
/// `declared` is the extension's format. A recognised container signature wins;
/// a format whose signature is mandatory and does not match is `Malformed` at
/// the open stage rather than being given to another parser. A file that cannot
/// be read is `Io`: nothing is known about its content.
pub fn detect(path: &Path, declared: DocumentFormat) -> Result<DocumentFormat, ExtractError> {
    let signature = signature(path)?;
    if let Some(detected) = by_signature(path, &signature, declared)? {
        return Ok(detected);
    }
    if requires_signature(declared) {
        return Err(ExtractError::Malformed {
            format: declared,
            stage: ParseStage::Open,
        });
    }
    Ok(declared)
}

/// Formats that cannot be recognised without their container signature.
const fn requires_signature(format: DocumentFormat) -> bool {
    matches!(
        format,
        DocumentFormat::Pdf
            | DocumentFormat::Docx
            | DocumentFormat::Xlsx
            | DocumentFormat::Xls
            | DocumentFormat::Pptx
            | DocumentFormat::Odt
            | DocumentFormat::Ods
            | DocumentFormat::Odp
            | DocumentFormat::Epub
            | DocumentFormat::Rtf
            | DocumentFormat::Mbox
    )
}

fn signature(path: &Path) -> Result<Vec<u8>, ExtractError> {
    let file = std::fs::File::open(path).map_err(|error| io_error(&error))?;
    let mut bytes = Vec::with_capacity(usize::try_from(SIGNATURE_BYTES).unwrap_or(0));
    file.take(SIGNATURE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    Ok(bytes)
}

fn by_signature(
    path: &Path,
    signature: &[u8],
    declared: DocumentFormat,
) -> Result<Option<DocumentFormat>, ExtractError> {
    if signature.starts_with(b"%PDF-") {
        return Ok(Some(DocumentFormat::Pdf));
    }
    if signature.starts_with(b"PK\x03\x04") {
        return zip_kind(path);
    }
    if signature.starts_with(b"{\\rtf") {
        return Ok(Some(DocumentFormat::Rtf));
    }
    if signature.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Ok(Some(DocumentFormat::Xls));
    }
    if signature.starts_with(b"From ")
        && (signature.windows(6).any(|window| window == b"\nFrom ")
            || (declared == DocumentFormat::Mbox && has_mbox_from_header(signature)))
    {
        return Ok(Some(DocumentFormat::Mbox));
    }
    // SPEC-0008-R37 (a): bytes may stand before the signature of a PDF. Only
    // for a file named as one: other files quote the marker, or hold a PDF.
    if declared == DocumentFormat::Pdf && pdf::has_signature(signature) {
        return Ok(Some(DocumentFormat::Pdf));
    }
    Ok(None)
}

/// Whether the first line of an mbox file looks like an RFC 4155 `From `
/// envelope (`From <sender> <date...>`), so single-message archives and
/// archives whose first message exceeds `SIGNATURE_BYTES` are accepted while
/// non-mbox content stays rejected.
fn has_mbox_from_header(signature: &[u8]) -> bool {
    let first_line = signature
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or(signature);
    let Ok(line) = std::str::from_utf8(first_line) else {
        return false;
    };
    let rest = line.trim_end_matches('\r').strip_prefix("From ");
    rest.is_some_and(|rest| rest.split_whitespace().count() >= 2)
}

/// Distinguish the ZIP-based containers by their discriminator entry.
fn zip_kind(path: &Path) -> Result<Option<DocumentFormat>, ExtractError> {
    let file = std::fs::File::open(path).map_err(|error| io_error(&error))?;
    let Some(mut archive) = readable(zip::ZipArchive::new(file))? else {
        return Ok(None);
    };
    if let Some(entry) = readable(archive.by_name("mimetype"))? {
        let mut mimetype = String::new();
        if readable(entry.take(256).read_to_string(&mut mimetype))?.is_some() {
            if mimetype.contains("epub") {
                return Ok(Some(DocumentFormat::Epub));
            }
            if mimetype.contains("opendocument.text") {
                return Ok(Some(DocumentFormat::Odt));
            }
            if mimetype.contains("opendocument.spreadsheet") {
                return Ok(Some(DocumentFormat::Ods));
            }
            if mimetype.contains("opendocument.presentation") {
                return Ok(Some(DocumentFormat::Odp));
            }
        }
    }
    let names: Vec<String> = archive
        .file_names()
        .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
        .collect();
    let has = |needle: &str| names.iter().any(|name| name == needle);
    if has("[Content_Types].xml") {
        if names.iter().any(|name| name.starts_with("word/")) {
            return Ok(Some(DocumentFormat::Docx));
        }
        if names.iter().any(|name| name.starts_with("xl/")) {
            return Ok(Some(DocumentFormat::Xlsx));
        }
        if names.iter().any(|name| name.starts_with("ppt/")) {
            return Ok(Some(DocumentFormat::Pptx));
        }
    }
    if has("content.xml") {
        return odf_root_kind(&mut archive);
    }
    if has("META-INF/container.xml") {
        return Ok(Some(DocumentFormat::Epub));
    }
    Ok(None)
}

/// Probe a bounded prefix of `content.xml` to distinguish ODF text,
/// spreadsheet, and presentation documents when `mimetype` is absent.
fn odf_root_kind(
    archive: &mut zip::ZipArchive<std::fs::File>,
) -> Result<Option<DocumentFormat>, ExtractError> {
    let Some(entry) = readable(archive.by_name("content.xml"))? else {
        return Ok(None);
    };
    let mut bytes = Vec::with_capacity(usize::try_from(ODF_ROOT_PROBE_BYTES).unwrap_or(0));
    if readable(entry.take(ODF_ROOT_PROBE_BYTES).read_to_end(&mut bytes))?.is_none() {
        return Ok(None);
    }
    let prefix = String::from_utf8_lossy(&bytes);
    let mut in_body = false;
    for event in Events::new(&prefix) {
        match event {
            Event::Start {
                name, self_closing, ..
            } => {
                if name == "office:body" || local_name(name) == "body" {
                    if !self_closing {
                        in_body = true;
                    }
                    continue;
                }
                match name {
                    "office:spreadsheet" => return Ok(Some(DocumentFormat::Ods)),
                    "office:presentation" => return Ok(Some(DocumentFormat::Odp)),
                    "office:text" => return Ok(Some(DocumentFormat::Odt)),
                    _ if in_body => match local_name(name) {
                        "spreadsheet" => return Ok(Some(DocumentFormat::Ods)),
                        "presentation" => return Ok(Some(DocumentFormat::Odp)),
                        "text" => return Ok(Some(DocumentFormat::Odt)),
                        _ => {}
                    },
                    _ => {}
                }
            }
            Event::End { name } => {
                if name == "office:body" || local_name(name) == "body" {
                    in_body = false;
                }
            }
            Event::Text(_) => {}
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!("seeky-detect-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join(name);
        std::fs::write(&path, bytes).expect("write");
        path
    }

    fn zip_with(name: &str, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!("seeky-zip-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join(name);
        let file = std::fs::File::create(&path).expect("create");
        let mut writer = zip::ZipWriter::new(file);
        for (entry, bytes) in entries {
            let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
            writer.start_file(*entry, options).expect("entry");
            writer.write_all(bytes).expect("write entry");
        }
        writer.finish().expect("finish");
        path
    }

    // SPEC-0008-R3: a container that contradicts its extension is detected.
    #[test]
    fn mislabeled_container_is_detected_or_refused_with_typed_error() {
        let pdf = scratch("renamed.txt", b"%PDF-1.7\n%%EOF");
        assert_eq!(
            detect(&pdf, DocumentFormat::PlainText),
            Ok(DocumentFormat::Pdf)
        );
        let docx = zip_with(
            "renamed.pdf",
            &[
                ("[Content_Types].xml", b"<Types/>"),
                ("word/document.xml", b"<w:body/>"),
            ],
        );
        assert_eq!(detect(&docx, DocumentFormat::Pdf), Ok(DocumentFormat::Docx));
        // A mandatory signature that is missing is a typed refusal.
        let text = scratch("broken.docx", b"not a zip at all");
        assert!(matches!(
            detect(&text, DocumentFormat::Docx),
            Err(ExtractError::Malformed {
                format: DocumentFormat::Docx,
                stage: ParseStage::Open
            })
        ));
    }

    // SPEC-0008-R37 (a)
    #[test]
    fn a_marker_after_the_start_routes_only_a_file_named_as_a_pdf() {
        let bytes = b"\r\n\r\n about %PDF-1.7";
        let pdf = scratch("preamble.pdf", bytes);
        assert_eq!(detect(&pdf, DocumentFormat::Pdf), Ok(DocumentFormat::Pdf));
        let text = scratch("about.txt", bytes);
        assert_eq!(
            detect(&text, DocumentFormat::PlainText),
            Ok(DocumentFormat::PlainText)
        );
    }

    // SPEC-0008-R3: a PDF renamed to .docx is never parsed as DOCX.
    #[test]
    fn pdf_renamed_to_docx_is_not_parsed_as_docx() {
        let path = scratch("report.docx", b"%PDF-1.4\n1 0 obj\n%%EOF");
        let detected = detect(&path, DocumentFormat::Docx).expect("detected");
        assert_ne!(detected, DocumentFormat::Docx);
        assert_eq!(detected, DocumentFormat::Pdf);
    }

    // SPEC-0008-R3: a file that nobody could look into gets no format by its extension.
    #[test]
    fn the_format_of_an_unreadable_file_is_not_guessed() {
        let path = scratch("gone.xls", b"PK\x03\x04");
        std::fs::remove_file(&path).expect("remove");
        assert_eq!(
            detect(&path, DocumentFormat::Xls),
            Err(ExtractError::Io {
                kind: std::io::ErrorKind::NotFound
            })
        );
    }

    // SPEC-0008-R3: a text file without a signature keeps its extension.
    #[test]
    fn plain_text_keeps_its_extension() {
        let path = scratch("notes.md", b"# Title\n\nBody text.\n");
        assert_eq!(
            detect(&path, DocumentFormat::Markdown),
            Ok(DocumentFormat::Markdown)
        );
    }

    #[test]
    fn epub_mimetype_is_recognised() {
        let path = zip_with(
            "book.bin",
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", b"<container/>"),
            ],
        );
        assert_eq!(
            detect(&path, DocumentFormat::PlainText),
            Ok(DocumentFormat::Epub)
        );
    }

    #[test]
    fn single_message_mbox_is_detected_and_plain_text_starting_with_from_is_not() {
        let single = scratch(
            "single.mbox",
            b"From alice@example.com Mon Jan  1 00:00:00 2026\nSubject: Hello\n\nBody.\n",
        );
        assert_eq!(
            detect(&single, DocumentFormat::Mbox),
            Ok(DocumentFormat::Mbox)
        );

        let long_first = format!(
            "From alice@example.com Mon Jan  1 00:00:00 2026\nSubject: Long\n\n{}\nFrom bob@example.com Tue Jan  2 00:00:00 2026\n\nSecond.\n",
            "x".repeat(3_000)
        );
        let long_path = scratch("long.mbox", long_first.as_bytes());
        assert_eq!(
            detect(&long_path, DocumentFormat::Mbox),
            Ok(DocumentFormat::Mbox)
        );

        let plain = scratch("prose.txt", b"From time to time we write notes.\n");
        assert_eq!(
            detect(&plain, DocumentFormat::PlainText),
            Ok(DocumentFormat::PlainText)
        );
    }

    // SPEC-0008-R3, §5.1 v0.21: ODS mimetype routes to DocumentFormat::Ods.
    #[test]
    fn ods_mimetype_is_recognised() {
        let path = zip_with(
            "sheet.bin",
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.spreadsheet",
                ),
                (
                    "content.xml",
                    b"<office:document-content><office:body><office:spreadsheet/></office:body></office:document-content>",
                ),
            ],
        );
        assert_eq!(
            detect(&path, DocumentFormat::PlainText),
            Ok(DocumentFormat::Ods)
        );
    }

    // SPEC-0008-R3, §5.1 v0.21: ODP mimetype routes to DocumentFormat::Odp.
    #[test]
    fn odp_mimetype_is_recognised() {
        let path = zip_with(
            "slides.bin",
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.presentation",
                ),
                (
                    "content.xml",
                    b"<office:document-content><office:body><office:presentation/></office:body></office:document-content>",
                ),
            ],
        );
        assert_eq!(
            detect(&path, DocumentFormat::PlainText),
            Ok(DocumentFormat::Odp)
        );
    }

    // SPEC-0008-R3, §5.1 v0.21: without `mimetype`, the bounded `content.xml`
    // root probe distinguishes text, spreadsheet, and presentation, and refuses
    // ambiguous containers rather than silently falling back to ODT.
    #[test]
    fn odf_root_probe_distinguishes_text_spreadsheet_and_presentation() {
        let text = zip_with(
            "probe-text.zip",
            &[(
                "content.xml",
                b"<office:document-content><office:body><office:text><text:p>Hello</text:p></office:text></office:body></office:document-content>",
            )],
        );
        let sheet = zip_with(
            "probe-sheet.zip",
            &[(
                "content.xml",
                b"<office:document-content><office:automatic-styles><number:number-style><number:text>R$</number:text></number:number-style></office:automatic-styles><office:body><office:spreadsheet/></office:body></office:document-content>",
            )],
        );
        let pres = zip_with(
            "probe-pres.zip",
            &[(
                "content.xml",
                b"<office:document-content><office:body><office:presentation/></office:body></office:document-content>",
            )],
        );
        let unknown = zip_with(
            "probe-unknown.ods",
            &[(
                "content.xml",
                b"<office:document-content><office:body><office:drawing/></office:body></office:document-content>",
            )],
        );

        assert_eq!(
            detect(&text, DocumentFormat::PlainText),
            Ok(DocumentFormat::Odt)
        );
        assert_eq!(
            detect(&sheet, DocumentFormat::PlainText),
            Ok(DocumentFormat::Ods)
        );
        assert_eq!(
            detect(&pres, DocumentFormat::PlainText),
            Ok(DocumentFormat::Odp)
        );
        assert_eq!(
            detect(&unknown, DocumentFormat::Ods),
            Err(ExtractError::Malformed {
                format: DocumentFormat::Ods,
                stage: ParseStage::Open,
            })
        );
    }

    // SPEC-0008-R3, §5.1 v0.21: a re-zipped `.ods` lacking `mimetype` keeps
    // `Ods` via the root probe instead of misrouting to `Odt`.
    #[test]
    fn ods_without_mimetype_keeps_the_declared_format() {
        let path = zip_with(
            "rezipped.ods",
            &[(
                "content.xml",
                b"<office:document-content><office:body><office:spreadsheet><table:table table:name=\"S1\"/></office:spreadsheet></office:body></office:document-content>",
            )],
        );
        assert_eq!(detect(&path, DocumentFormat::Ods), Ok(DocumentFormat::Ods));
    }

    // SPEC-0008-R3 v0.21: an `.ods` renamed to `.odt` is detected as `Ods`
    // rather than parsed as ODT text.
    #[test]
    fn ods_renamed_to_odt_is_detected_not_misparsed() {
        let path = zip_with(
            "disguised.odt",
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.spreadsheet",
                ),
                (
                    "content.xml",
                    b"<office:document-content><office:body><office:spreadsheet/></office:body></office:document-content>",
                ),
            ],
        );
        assert_eq!(detect(&path, DocumentFormat::Odt), Ok(DocumentFormat::Ods));
    }

    // SPEC-0008-R3 v0.21: ODT detection stays intact with and without `mimetype`.
    #[test]
    fn odt_still_detects_as_text() {
        let with_mime = zip_with(
            "real.odt",
            &[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                (
                    "content.xml",
                    b"<office:document-content><office:body><office:text/></office:body></office:document-content>",
                ),
            ],
        );
        let without_mime = zip_with(
            "bare.odt",
            &[(
                "content.xml",
                b"<office:document-content><office:body><office:text/></office:body></office:document-content>",
            )],
        );
        assert_eq!(
            detect(&with_mime, DocumentFormat::Odt),
            Ok(DocumentFormat::Odt)
        );
        assert_eq!(
            detect(&without_mime, DocumentFormat::Odt),
            Ok(DocumentFormat::Odt)
        );
    }
}
