//! Extraction recipe pins (SPEC-0008-R36, ADR-0091).
//!
//! Each format's synthetic fixture is extracted and its output, everything an
//! `ExtractedDocument` stores except timing statistics, is hashed. The hash is
//! pinned to the format's recipe version. When an extractor change alters the
//! output, this test fails until the format's version in `src/recipe.rs` is
//! bumped (so installed indexes re-extract the format once) and the pin below
//! is updated, or the change is justified in a comment beside the pin.
//!
//! Fixtures are built in the test's own temporary directory; nothing is read
//! from outside it. PDF needs PDFium and has no pin yet; `xls` is
//! a binary BIFF workbook no test here can synthesize, so it has no pin.

#![allow(clippy::unwrap_used)]

use seeky_core::{
    CancelToken, DocumentFormat, ExtractInput, ExtractLimits, ExtractionService,
    SUPPORTED_EXTENSIONS,
};
use seeky_extract::{InProcessExtraction, recipe_versions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// `(format, recipe version, BLAKE3 of the canonical output)`.
const PINS: &[(DocumentFormat, u32, &str)] = &[
    (
        DocumentFormat::PlainText,
        1,
        "b52f783b867fb4b13ebe4be3470d9977b1e26d5e6e570fab05d812a8ed6a8722",
    ),
    (
        DocumentFormat::Markdown,
        1,
        "ecc990170339c7b11ec6cb7af696ff8071a1c4e9e5575b916da741298d8a20c0",
    ),
    (
        DocumentFormat::Html,
        1,
        "346e68d2e83109f050fe873907e18c9bba3db033d49f577ffcc074cea00c99d8",
    ),
    (
        DocumentFormat::Docx,
        2,
        "872115e268668e16a1ad9edfb5f916cb73a5426ee119f6e6e8b8df4313b20a23",
    ),
    (
        DocumentFormat::Xlsx,
        1,
        "4fbd28d4b842a3880e5168ebaaf9183796cc5c1f8179006ffc183a8b0d6487b9",
    ),
    (
        DocumentFormat::Pptx,
        2,
        "d567b519cb6c13d5a732e817dc561daa7c34020961a614c414c6178ea1526f7a",
    ),
    (
        DocumentFormat::Odt,
        2,
        "b4961bc67c11c341a63e088eac97ce8a66fb1fd78d424d2ae06bddeca600844c",
    ),
    (
        DocumentFormat::Ods,
        1,
        "e821261c8dea7c34bf0605e9c07e447d3f7cde532affca4f9b4e7b015089869c",
    ),
    (
        DocumentFormat::Odp,
        1,
        "2b579b24d9b4c04578fea1c9b670f5c639ee685130f591869ceb9c53e0c5308f",
    ),
    (
        DocumentFormat::Rtf,
        2,
        "affa8fc945e8237381374d58af4ed109d4b649a41060458b28a61632b687b5a6",
    ),
    (
        DocumentFormat::Epub,
        1,
        "45931c0a3b85834d55385d4ef0adcaebda9f4c7a17bfbcf7cd1be2e1a53d73b5",
    ),
    (
        DocumentFormat::Eml,
        1,
        "60c4ed476314152c99758496dcbefe602c779f2f7c1bfcc4b8f453ab338ae329",
    ),
    (
        DocumentFormat::Mbox,
        1,
        "ce70c8cc80745af9b4e5e78aa33c082567e6a0a6dd14ee87d33cd8c307f358b0",
    ),
    (
        DocumentFormat::Csv,
        1,
        "7fbda4ad9574a663731e321785b59ec1cb776c8ae0cb81f6341b984261cdabb2",
    ),
    (
        DocumentFormat::Json,
        1,
        "e8bfd1ba4b98c83286094c19c67e461c74f1fb357059a7d05f18c8336cac69c7",
    ),
    (
        DocumentFormat::Jsonl,
        1,
        "f359e11ad256366f332d8d252ae5916c9d63e99288c1e230def6f4344aac142d",
    ),
    (
        DocumentFormat::Xml,
        1,
        "c8a685a8c54c718fa768cde3c31dc17b4469cb4957c7ff4bac5e49e57a23ad3a",
    ),
    (
        DocumentFormat::Yaml,
        1,
        "fb11d57eb7c07592df0a8589023c1f254865e0a949a7ac762f6609ffef6c02a6",
    ),
    (
        DocumentFormat::Toml,
        1,
        "86d28c2fafffec2b233c0b3cd1a7d944bd3cdb6d4550cb5abbe674036bc6ee2e",
    ),
    (
        DocumentFormat::Rst,
        1,
        "315f2053b62c617505b1c5c90c5b80212a4471c7d9f37062f6584f191b642bad",
    ),
    (
        DocumentFormat::Log,
        1,
        "c40aaa48d3b7bdca616e23fef0e87f00cda89d0063eb199848e3a2feb4c60859",
    ),
    (
        DocumentFormat::CodeText,
        1,
        "8a06dffbc8ccee5c654acd33fa76717660649efef9629f9cbfa8324218528915",
    ),
    (
        DocumentFormat::Image,
        1,
        "986a6eca890e665878b530330ea7b9672bb94307a2d1555fbc471cc532517907",
    ),
];

/// Formats with no pin, and why.
const UNPINNED: &[(DocumentFormat, &str)] = &[
    (
        DocumentFormat::Pdf,
        "needs PDFium; no hardware-free fixture",
    ),
    (
        DocumentFormat::Xls,
        "binary BIFF workbook; not synthesized here",
    ),
];

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-recipe-pins-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        Self { directory }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.directory.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn zip(&self, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = self.directory.join(name);
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (entry, bytes) in entries {
            writer
                .start_file(*entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

const ODF_TEXT: &[u8] = br#"<office:document-content><office:body><office:text>
<text:h text:outline-level="1">Renewal</text:h>
<text:p>The contract <text:span text:style-name="B">renews</text:span> <text:span text:style-name="I">automatically</text:span>.</text:p>
<text:p>Notice<text:s text:c="2"/>period<text:tab/>of thirty days.</text:p>
</office:text></office:body></office:document-content>"#;

const ODS: &[u8] = br#"<office:document-content><office:body><office:spreadsheet>
<table:table table:name="Budget"><table:table-row>
<table:table-cell><text:p>Item</text:p></table:table-cell><table:table-cell><text:p>Cost</text:p></table:table-cell>
</table:table-row><table:table-row table:number-rows-repeated="2">
<table:table-cell><text:p>Licence <text:span>renewal</text:span></text:p></table:table-cell><table:table-cell office:value-type="float" office:value="120"><text:p>120</text:p></table:table-cell>
</table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#;

const ODP: &[u8] = br#"<office:document-content><office:body><office:presentation>
<draw:page draw:name="page1"><draw:frame presentation:class="title"><draw:text-box><text:p>Strategy</text:p></draw:text-box></draw:frame>
<draw:frame><draw:text-box><text:p>Quarterly <text:span>revenue</text:span> grows.</text:p></draw:text-box></draw:frame>
<presentation:notes><draw:frame><draw:text-box><text:p>Speaker note about renewal.</text:p></draw:text-box></draw:frame></presentation:notes>
</draw:page></office:presentation></office:body></office:document-content>"#;

const DOCX: &[u8] = br#"<w:document><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Renewal</w:t></w:r></w:p>
<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Quarterly</w:t></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>Revenue</w:t></w:r><w:r><w:t xml:space="preserve"> grows.</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Cost</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"#;

const PPTX_SLIDE: &[u8] = br#"<p:sld><p:cSld><p:spTree>
<p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Strategy</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:txBody><a:p><a:r><a:rPr b="1"/><a:t>Quarterly</a:t></a:r><a:r><a:t> </a:t></a:r><a:r><a:t>revenue</a:t></a:r><a:br/><a:r><a:t>grows</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:fld type="slidenum"><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp>
</p:spTree></p:cSld></p:sld>"#;

const XLSX_TYPES: &[u8] = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
const XLSX_RELS: &[u8] = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const XLSX_WORKBOOK: &[u8] = br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const XLSX_WORKBOOK_RELS: &[u8] = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
const XLSX_SHEET: &[u8] = br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Cost</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Licence renewal</t></is></c><c r="B2"><v>120</v></c></row></sheetData></worksheet>"#;

const EPUB_CONTAINER: &[u8] =
    br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
const EPUB_PACKAGE: &[u8] = br#"<package><manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
</manifest><spine><itemref idref="c1"/></spine></package>"#;
const EPUB_CHAPTER: &[u8] =
    br#"<html><body><h1>Renewal</h1><p>The contract <em>renews</em> automatically.</p></body></html>"#;
const EPUB_NAV: &[u8] = br#"<html><body><h1>Contents</h1><p>Chapter one</p></body></html>"#;

const EML: &[u8] = b"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: Renewal\r\nDate: Mon, 1 Dec 2025 10:00:00 +0000\r\n\r\nThe contract renews automatically.\r\nNotice period of thirty days.\r\n";

/// A 48 x 48 grayscale PNG with a dark block, built in memory.
fn png() -> Vec<u8> {
    let image = image::GrayImage::from_fn(48, 48, |x, y| {
        image::Luma([if (8..40).contains(&x) && (16..32).contains(&y) {
            0
        } else {
            255
        }])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// The fixture of `format`, written under its first Appendix A extension.
fn fixture(scratch: &Scratch, format: DocumentFormat) -> Option<PathBuf> {
    let extension = SUPPORTED_EXTENSIONS
        .iter()
        .find(|entry| entry.format == format)?
        .extension;
    let name = format!("sample.{extension}");
    let text = |bytes: &[u8]| Some(scratch.write(&name, bytes));
    match format {
        DocumentFormat::Pdf | DocumentFormat::Xls => None,
        DocumentFormat::PlainText => text(b"The contract renews automatically.\nNotice period of thirty days.\n"),
        DocumentFormat::Log => text(b"2025-12-01 10:00:00 INFO renewal scheduled\n2025-12-01 10:00:01 WARN notice period short\n"),
        DocumentFormat::Markdown => text(b"# Renewal\n\nThe contract **renews** automatically.\n\n- Notice period\n- Thirty days\n"),
        DocumentFormat::Rst => text(b"Renewal\n=======\n\nThe contract *renews* automatically.\n\n* Notice period\n"),
        DocumentFormat::Html => text(b"<html><head><title>Renewal</title></head><body><h1>Renewal</h1><p>The contract <b>renews</b> automatically.</p><ul><li>Notice period</li></ul></body></html>"),
        DocumentFormat::Rtf => text(br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\b Renewal}\par The contract renews automatically.\par Notice period of thirty days.\par}"),
        DocumentFormat::Eml => text(EML),
        DocumentFormat::Mbox => text(&[b"From alice@example.com Mon Dec  1 10:00:00 2025\n".as_slice(), EML].concat()),
        DocumentFormat::Csv => text(b"item,cost\nLicence renewal,120\nSupport,80\n"),
        DocumentFormat::Json => text(br#"{"title":"Renewal","items":[{"name":"Licence renewal","cost":120}]}"#),
        DocumentFormat::Jsonl => text(b"{\"name\":\"Licence renewal\",\"cost\":120}\n{\"name\":\"Support\",\"cost\":80}\n"),
        DocumentFormat::Xml => text(b"<contract><title>Renewal</title><term>The contract renews automatically.</term></contract>"),
        DocumentFormat::Yaml => text(b"title: Renewal\nitems:\n  - name: Licence renewal\n    cost: 120\n"),
        DocumentFormat::Toml => text(b"title = \"Renewal\"\n\n[licence]\nname = \"Licence renewal\"\ncost = 120\n"),
        DocumentFormat::CodeText => text(b"// Renewal scheduler\npub fn schedule_renewal(days: u32) -> u32 {\n    days * 2\n}\n"),
        DocumentFormat::Image => text(&png()),
        DocumentFormat::Docx => Some(scratch.zip(&name, &[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", DOCX)])),
        DocumentFormat::Pptx => Some(scratch.zip(&name, &[("[Content_Types].xml", b"<Types/>"), ("ppt/slides/slide1.xml", PPTX_SLIDE)])),
        DocumentFormat::Xlsx => Some(scratch.zip(
            &name,
            &[
                ("[Content_Types].xml", XLSX_TYPES),
                ("_rels/.rels", XLSX_RELS),
                ("xl/workbook.xml", XLSX_WORKBOOK),
                ("xl/_rels/workbook.xml.rels", XLSX_WORKBOOK_RELS),
                ("xl/worksheets/sheet1.xml", XLSX_SHEET),
            ],
        )),
        DocumentFormat::Odt => Some(scratch.zip(&name, &[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", ODF_TEXT)])),
        DocumentFormat::Ods => Some(scratch.zip(&name, &[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("content.xml", ODS)])),
        DocumentFormat::Odp => Some(scratch.zip(&name, &[("mimetype", b"application/vnd.oasis.opendocument.presentation"), ("content.xml", ODP)])),
        DocumentFormat::Epub => Some(scratch.zip(
            &name,
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", EPUB_CONTAINER),
                ("OEBPS/content.opf", EPUB_PACKAGE),
                ("OEBPS/c1.xhtml", EPUB_CHAPTER),
                ("OEBPS/nav.xhtml", EPUB_NAV),
            ],
        )),
    }
}

/// BLAKE3 of everything the extraction of `path` stores, except timings.
fn output_hash(path: &Path, format: DocumentFormat) -> String {
    let class = SUPPORTED_EXTENSIONS
        .iter()
        .find(|entry| entry.format == format)
        .map(|entry| entry.class)
        .unwrap();
    let input = ExtractInput {
        path,
        format,
        class,
    };
    let result = InProcessExtraction::new().extract(
        &input,
        &ExtractLimits::for_format(format),
        &CancelToken::new(),
    );
    let canonical = match result {
        Ok(document) => {
            let mut out = format!(
                "ok\nformat={}\ntext={:?}\nlanguage={:?}\npartial={:?}\nocr={:?}\n",
                document.format.label(),
                document.text,
                document.language,
                document.partial,
                document.ocr,
            );
            for block in &document.blocks {
                out.push_str(&format!("block={block:?}\n"));
            }
            out
        }
        Err(error) => format!("err\n{error:?}\n"),
    };
    blake3::hash(canonical.as_bytes()).to_hex().to_string()
}

/// Whether `actual` agrees with the pin table for `format` at `version`.
fn check_pin(
    pins: &[(DocumentFormat, u32, &str)],
    format: DocumentFormat,
    version: u32,
    actual: &str,
) -> Result<(), String> {
    let Some((_, pinned_version, pinned_hash)) =
        pins.iter().find(|(pinned, _, _)| *pinned == format)
    else {
        return Err(format!(
            "{}: no pin; add ({format:?}, {version}, \"{actual}\")",
            format.label()
        ));
    };
    if *pinned_version != version {
        return Err(format!(
            "{}: recipe version is {version} but the pin is for {pinned_version}; \
             update the pin to ({format:?}, {version}, \"{actual}\")",
            format.label()
        ));
    }
    if *pinned_hash != actual {
        return Err(format!(
            "{}: extracted output changed (hash {actual}) at recipe version {version}; \
             bump the format (add a change to its list) in \
             crates/seeky-extract/src/recipe.rs and update the pin, \
             or justify the unchanged version beside the pin (ADR-0091)",
            format.label()
        ));
    }
    Ok(())
}

// SPEC-0008-R36
#[test]
fn extract_recipe_pins_match_fixture_output() {
    let scratch = Scratch::new();
    let mut problems = Vec::new();
    for format in DocumentFormat::ALL {
        if UNPINNED.iter().any(|(unpinned, _)| *unpinned == format) {
            continue;
        }
        let path = fixture(&scratch, format)
            .unwrap_or_else(|| panic!("{format:?} has neither a fixture nor an UNPINNED reason"));
        let actual = output_hash(&path, format);
        // The pin holds the output of a file that can be read: its version is
        // the first one.
        let version = recipe_versions(format, "").with_text;
        if let Err(problem) = check_pin(PINS, format, version, &actual) {
            problems.push(problem);
        }
    }
    assert!(problems.is_empty(), "recipe pins:\n{}", problems.join("\n"));
}

// SPEC-0008-R36: an output change without a bump fails, a bump without a new
// pin fails, and a bump with its pin passes.
#[test]
fn recipe_pin_rejects_an_output_change_without_a_bump() {
    let pins = [(DocumentFormat::Docx, 2, "aaaa")];
    assert!(check_pin(&pins, DocumentFormat::Docx, 2, "aaaa").is_ok());
    let changed = check_pin(&pins, DocumentFormat::Docx, 2, "bbbb").unwrap_err();
    assert!(
        changed.contains("docx") && changed.contains("bump"),
        "{changed}"
    );
    let bumped = check_pin(&pins, DocumentFormat::Docx, 3, "bbbb").unwrap_err();
    assert!(bumped.contains("update the pin"), "{bumped}");
    let repinned = [(DocumentFormat::Docx, 3, "bbbb")];
    assert!(check_pin(&repinned, DocumentFormat::Docx, 3, "bbbb").is_ok());
    assert!(check_pin(&pins, DocumentFormat::Odt, 2, "cccc").is_err());
}
