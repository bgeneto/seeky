//! Malformed, truncated, and hostile input (SPEC-0008-R4, R7).

#![allow(clippy::unwrap_used)]

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractionService,
    FileClass,
};
use seeky_extract::InProcessExtraction;
use std::io::Write;
use std::path::{Path, PathBuf};

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-malformed-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        Self { directory }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.directory.join(name);
        std::fs::write(&path, bytes).expect("write fixture");
        path
    }

    fn zip(&self, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = self.directory.join(name);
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
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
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

// SPEC-0008-R4: an archive container fails atomically, never partially.
#[test]
fn broken_zip_container_is_a_hard_typed_error() {
    let scratch = Scratch::new("zip");
    for format in [
        DocumentFormat::Docx,
        DocumentFormat::Xlsx,
        DocumentFormat::Pptx,
        DocumentFormat::Odt,
        DocumentFormat::Ods,
        DocumentFormat::Odp,
        DocumentFormat::Epub,
    ] {
        // A ZIP local header with a truncated body: the signature matches, the
        // central directory does not.
        let path = scratch.write("broken.bin", b"PK\x03\x04 truncated");
        let error = extract(&path, format).expect_err("broken container");
        assert!(
            matches!(
                error,
                ExtractError::Malformed { .. } | ExtractError::TooLarge { .. }
            ),
            "{format:?} produced {error:?}"
        );
        assert_ne!(error, ExtractError::Empty);
    }
}

// SPEC-0008-R4: above `max_failed_records` an MBOX is Malformed, not partial.
#[test]
fn mbox_partial_is_refused_above_max_failed_records() {
    let scratch = Scratch::new("mbox");
    let mut mailbox = String::new();
    for index in 0..8 {
        mailbox.push_str("From a@example.com Mon Jan  1 00:00:00 2024\n");
        if index % 2 == 0 {
            mailbox.push_str("Subject: good\n\nA readable body.\n");
        } else {
            mailbox.push_str("this is not a header\n");
        }
    }
    let path = scratch.write("mixed.mbox", mailbox.as_bytes());
    let service = InProcessExtraction::new();
    let input = ExtractInput {
        path: &path,
        format: DocumentFormat::Mbox,
        class: FileClass::Document,
    };
    // The default tolerance is 256 records, so half a mailbox of bad records is
    // still a partial success.
    let limits = ExtractLimits::for_format(DocumentFormat::Mbox);
    let document = service
        .extract(&input, &limits, &CancelToken::new())
        .expect("partial");
    assert_eq!(document.partial.failed_messages, 4);

    // Tightening the tolerance makes the same file a hard error.
    let strict = ExtractLimits {
        max_failed_records: 2,
        ..limits
    };
    assert!(matches!(
        service.extract(&input, &strict, &CancelToken::new()),
        Err(ExtractError::Malformed { .. })
    ));
}

// SPEC-0008-R4: truncated and mislabeled inputs never panic.
#[test]
fn truncated_inputs_never_panic() {
    let scratch = Scratch::new("truncated");
    let fixtures: &[(&str, DocumentFormat, &[u8])] = &[
        ("empty.md", DocumentFormat::Markdown, b""),
        ("half.md", DocumentFormat::Markdown, b"# Ti"),
        ("empty.html", DocumentFormat::Html, b"<html><body>"),
        ("half.html", DocumentFormat::Html, b"<p>unclosed"),
        ("empty.mhtml", DocumentFormat::Html, b""),
        (
            "half.mhtml",
            DocumentFormat::Html,
            b"From: <Saved by Blink>\r\nContent-Type: multipart/related; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: text/html\r\n\r\n<p>unclosed",
        ),
        ("empty.rtf", DocumentFormat::Rtf, b"{\\rtf1"),
        ("half.rtf", DocumentFormat::Rtf, b"{\\rtf1 {\\fonttbl"),
        ("empty.eml", DocumentFormat::Eml, b""),
        ("half.eml", DocumentFormat::Eml, b"Subject: only a header"),
        ("empty.csv", DocumentFormat::Csv, b""),
        ("half.csv", DocumentFormat::Csv, b"\"unterminated"),
        ("empty.json", DocumentFormat::Json, b"{"),
        ("empty.xml", DocumentFormat::Xml, b"<a"),
    ];
    for (name, format, bytes) in fixtures {
        let path = scratch.write(name, bytes);
        let outcome = extract(&path, *format);
        // A typed result or a typed error, never a panic.
        match outcome {
            Ok(document) => {
                let total = document.char_len();
                let mut previous = 0u32;
                for block in &document.blocks {
                    assert!(block.span.is_within(total));
                    assert!(block.span.start >= previous);
                    previous = block.span.end;
                }
            }
            Err(error) => {
                assert!(!format!("{error:?}").is_empty());
            }
        }
    }
}

// SPEC-0008-R7: binary content never becomes text.
#[test]
fn binary_content_is_refused_for_a_text_format() {
    let scratch = Scratch::new("binary");
    let mut bytes = Vec::new();
    for index in 0..256u16 {
        bytes.push(u8::try_from(index % 256).unwrap());
    }
    let path = scratch.write("blob.txt", &bytes);
    assert_eq!(
        extract(&path, DocumentFormat::PlainText).expect_err("binary"),
        ExtractError::Binary
    );
}

// SPEC-0008-R4: an oversized input is refused before it is parsed.
#[test]
fn oversized_input_is_refused() {
    let scratch = Scratch::new("oversized");
    let path = scratch.write("big.txt", &vec![b'a'; 4096]);
    let service = InProcessExtraction::new();
    let limits = ExtractLimits {
        max_input_bytes: 1024,
        ..ExtractLimits::for_format(DocumentFormat::PlainText)
    };
    let input = ExtractInput {
        path: &path,
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    };
    assert_eq!(
        service
            .extract(&input, &limits, &CancelToken::new())
            .expect_err("too large"),
        ExtractError::TooLarge { limit_bytes: 1024 }
    );
}

// SPEC-0008-R4: malformed, HTML-less, missing-boundary, and over-nested MHTML
// envelopes return ExtractError::Malformed without panicking.
#[test]
fn malformed_mhtml_inputs_return_typed_errors_without_panicking() {
    let scratch = Scratch::new("mhtml-malformed");
    let nested = concat!(
        "MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"L0\"\r\n\r\n",
        "--L0\r\nContent-Type: multipart/related; boundary=\"L1\"\r\n\r\n",
        "--L1\r\nContent-Type: multipart/related; boundary=\"L2\"\r\n\r\n",
        "--L2\r\nContent-Type: multipart/related; boundary=\"L3\"\r\n\r\n",
        "--L3\r\nContent-Type: multipart/related; boundary=\"L4\"\r\n\r\n",
        "--L4\r\nContent-Type: text/html\r\n\r\n<p>too deep</p>\r\n--L4--\r\n",
        "--L3--\r\n--L2--\r\n--L1--\r\n--L0--\r\n",
    );
    let cases: &[(&str, &[u8])] = &[
        (
            "missing_boundary.mhtml",
            b"MIME-Version: 1.0\r\nContent-Type: multipart/related\r\n\r\n<p>body</p>",
        ),
        (
            "no_html_part.mhtml",
            b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: text/css\r\n\r\nbody{}\r\n--B--\r\n",
        ),
        (
            "truncated_header.mhtm",
            b"From: <Saved by Blink>\r\nSubject: Broken",
        ),
        ("deeply_nested.mhtml", nested.as_bytes()),
    ];
    for (name, bytes) in cases {
        let path = scratch.write(name, bytes);
        let err = extract(&path, DocumentFormat::Html).expect_err(name);
        assert!(
            matches!(
                err,
                ExtractError::Malformed {
                    format: DocumentFormat::Html,
                    ..
                }
            ),
            "{name} produced {err:?}"
        );
    }
}

// SPEC-0008-R4 v0.21: an ODF container whose content.xml root disagrees with
// its format fails atomically with ExtractError::Malformed.
#[test]
fn odf_wrong_root_is_malformed() {
    let scratch = Scratch::new("odf-wrong-root");
    let ods_with_text_root = scratch.zip(
        "wrong-root.ods",
        &[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet",
            ),
            (
                "content.xml",
                b"<office:document-content><office:body><office:text><text:p>Not a sheet</text:p></office:text></office:body></office:document-content>",
            ),
        ],
    );
    let odp_with_sheet_root = scratch.zip(
        "wrong-root.odp",
        &[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.presentation",
            ),
            (
                "content.xml",
                b"<office:document-content><office:body><office:spreadsheet><table:table table:name=\"S1\"/></office:spreadsheet></office:body></office:document-content>",
            ),
        ],
    );

    assert!(matches!(
        extract(&ods_with_text_root, DocumentFormat::Ods),
        Err(ExtractError::Malformed {
            format: DocumentFormat::Ods,
            ..
        })
    ));
    assert!(matches!(
        extract(&odp_with_sheet_root, DocumentFormat::Odp),
        Err(ExtractError::Malformed {
            format: DocumentFormat::Odp,
            ..
        })
    ));
}

// SPEC-0008 §5.1 v0.21: detection routes an ODF container that lacks its
// `mimetype` entry (a re-zipped document) by the root of `content.xml`.
// Regression: the ODT, ODS, and ODP extractors then refused it as Malformed
// because they required the `mimetype` entry themselves.
#[test]
fn odf_without_mimetype_is_extracted_by_its_content_root() {
    let scratch = Scratch::new("odf-no-mimetype");
    let cases: [(&str, DocumentFormat, &[u8], &str); 3] = [
        (
            "rezipped.odt",
            DocumentFormat::Odt,
            b"<office:document-content><office:body><office:text><text:p>Rezipped text document</text:p></office:text></office:body></office:document-content>",
            "Rezipped text document",
        ),
        (
            "rezipped.ods",
            DocumentFormat::Ods,
            b"<office:document-content><office:body><office:spreadsheet><table:table table:name=\"S\"><table:table-row><table:table-cell><text:p>Rezipped sheet cell</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>",
            "Rezipped sheet cell",
        ),
        (
            "rezipped.odp",
            DocumentFormat::Odp,
            b"<office:document-content><office:body><office:presentation><draw:page><draw:frame><draw:text-box><text:p>Rezipped slide text</text:p></draw:text-box></draw:frame></draw:page></office:presentation></office:body></office:document-content>",
            "Rezipped slide text",
        ),
    ];
    for (name, format, content, expected) in cases {
        let path = scratch.zip(name, &[("content.xml", content)]);
        let document = extract(&path, format).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(document.format, format, "{name}");
        assert!(
            document.text.contains(expected),
            "{name}: {:?}",
            document.text
        );
    }
}

// SPEC-0008-R4, §5.9: a password-protected OpenDocument file lists
// `encryption-data` for its parts in `META-INF/manifest.xml` and stores an
// encrypted, binary `content.xml`. Regression: ODT, ODS, and ODP parsed that
// binary part and reported the file as Malformed (corrupt) instead of
// Encrypted.
#[test]
fn encrypted_odf_is_encrypted_not_malformed() {
    let scratch = Scratch::new("odf-encrypted");
    let manifest: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size="2048"><manifest:encryption-data manifest:checksum-type="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0#sha256-1k" manifest:checksum="AAAA"><manifest:algorithm manifest:algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" manifest:initialisation-vector="AAAA"/></manifest:encryption-data></manifest:file-entry></manifest:manifest>"#;
    let ciphertext: Vec<u8> = (0..2048u32)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let cases: [(&str, DocumentFormat, &[u8]); 3] = [
        (
            "locked.odt",
            DocumentFormat::Odt,
            b"application/vnd.oasis.opendocument.text",
        ),
        (
            "locked.ods",
            DocumentFormat::Ods,
            b"application/vnd.oasis.opendocument.spreadsheet",
        ),
        (
            "locked.odp",
            DocumentFormat::Odp,
            b"application/vnd.oasis.opendocument.presentation",
        ),
    ];
    for (name, format, mimetype) in cases {
        let path = scratch.zip(
            name,
            &[
                ("mimetype", mimetype),
                ("META-INF/manifest.xml", manifest),
                ("content.xml", &ciphertext),
            ],
        );
        assert_eq!(
            extract(&path, format).err(),
            Some(ExtractError::Encrypted { format }),
            "{name}"
        );
    }
}
