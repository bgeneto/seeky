//! Format detection and routing (SPEC-0008-R3, §5.1).
//!
//! The extension routes a file; the content decides when the container is
//! ambiguous or contradicts the extension. A mislabeled file is either
//! extracted with the detected format or refused with a typed error, and it is
//! never handed to the wrong parser.

use seeky_core::{DocumentFormat, ExtractError, ParseStage};
use std::io::Read;
use std::path::Path;

/// Bytes read for the signature check.
const SIGNATURE_BYTES: u64 = 2_048;

/// Decide the format to extract.
///
/// `declared` is the extension's format. A recognised container signature wins;
/// a format whose signature is mandatory and does not match is `Malformed` at
/// the open stage rather than being given to another parser.
pub fn detect(path: &Path, declared: DocumentFormat) -> Result<DocumentFormat, ExtractError> {
    let Some(signature) = signature(path) else {
        return Ok(declared);
    };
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
            | DocumentFormat::Epub
            | DocumentFormat::Rtf
            | DocumentFormat::Mbox
    )
}

fn signature(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(SIGNATURE_BYTES).unwrap_or(0));
    file.take(SIGNATURE_BYTES).read_to_end(&mut bytes).ok()?;
    Some(bytes)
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
        return Ok(zip_kind(path));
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
fn zip_kind(path: &Path) -> Option<DocumentFormat> {
    let file = std::fs::File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    if let Ok(entry) = archive.by_name("mimetype") {
        let mut mimetype = String::new();
        if entry.take(256).read_to_string(&mut mimetype).is_ok() {
            if mimetype.contains("epub") {
                return Some(DocumentFormat::Epub);
            }
            if mimetype.contains("opendocument.text") {
                return Some(DocumentFormat::Odt);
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
            return Some(DocumentFormat::Docx);
        }
        if names.iter().any(|name| name.starts_with("xl/")) {
            return Some(DocumentFormat::Xlsx);
        }
        if names.iter().any(|name| name.starts_with("ppt/")) {
            return Some(DocumentFormat::Pptx);
        }
    }
    if has("content.xml") {
        return Some(DocumentFormat::Odt);
    }
    if has("META-INF/container.xml") {
        return Some(DocumentFormat::Epub);
    }
    None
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

    // SPEC-0008-R3: a PDF renamed to .docx is never parsed as DOCX.
    #[test]
    fn pdf_renamed_to_docx_is_not_parsed_as_docx() {
        let path = scratch("report.docx", b"%PDF-1.4\n1 0 obj\n%%EOF");
        let detected = detect(&path, DocumentFormat::Docx).expect("detected");
        assert_ne!(detected, DocumentFormat::Docx);
        assert_eq!(detected, DocumentFormat::Pdf);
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
}
