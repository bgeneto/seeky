//! Per-format extraction goldens (SPEC-0008-R2, Appendix B).
//!
//! Every fixture is synthetic and built inside the test's own temporary
//! directory, so the suite stays hermetic and the repository carries no binary
//! blobs for the containers. The PDF case is `hw-tests`, because PDFium is a
//! provisioned library.

#![allow(clippy::unwrap_used)]

use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, ExtractionService, FileClass, Locator,
};
use seeky_extract::{InProcessExtraction, OcrRasterConfig, PageRasterizer, PdfiumRasterizer};
#[cfg(windows)]
use seeky_extract::{RasterError, RasterRequest};
use std::io::Write;
use std::path::{Path, PathBuf};

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-golden-{}-{name}", std::process::id()));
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

fn extract(path: &Path, format: DocumentFormat) -> ExtractedDocument {
    let service = InProcessExtraction::new();
    let limits = ExtractLimits::for_format(format);
    let input = ExtractInput {
        path,
        format,
        class: FileClass::Document,
    };
    service
        .extract(&input, &limits, &CancelToken::new())
        .expect("extracted")
}

fn kinds(document: &ExtractedDocument) -> Vec<BlockKind> {
    document.blocks.iter().map(|block| block.kind).collect()
}

fn assert_spans(document: &ExtractedDocument) {
    let total = document.char_len();
    let mut previous = 0u32;
    for block in &document.blocks {
        assert!(block.span.is_within(total), "span out of bounds");
        assert!(block.span.start >= previous, "spans overlap");
        assert!(!block.span.is_empty(), "empty block");
        previous = block.span.end;
    }
}

const DOCX: &[(&str, &[u8])] = &[
    ("[Content_Types].xml", b"<Types/>"),
    (
        "word/document.xml",
        br#"<w:document><w:body>
            <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Renewal terms</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Term</w:t></w:r></w:p>
            <w:p><w:r><w:t>The contract renews automatically.</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>Notice of thirty days</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Price</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>1200</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#,
    ),
    (
        "word/header1.xml",
        br#"<w:hdr><w:p><w:r><w:t>Acme Confidential</w:t></w:r></w:p></w:hdr>"#,
    ),
];

// SPEC-0008-R2: DOCX keeps body order, style-derived headings, list items,
// table cells, and marks headers as boilerplate.
#[test]
fn docx_golden() {
    let scratch = Scratch::new("docx");
    let path = scratch.zip("sample.docx", DOCX);
    let document = extract(&path, DocumentFormat::Docx);
    assert_spans(&document);
    let kinds = kinds(&document);
    assert_eq!(kinds[0], BlockKind::Boilerplate, "header part first");
    assert_eq!(kinds[1], BlockKind::Title);
    assert_eq!(kinds[2], BlockKind::Heading { level: 1 });
    assert_eq!(kinds[3], BlockKind::Paragraph);
    assert_eq!(kinds[4], BlockKind::ListItem);
    assert_eq!(kinds[5], BlockKind::TableCell);
    assert_eq!(kinds[6], BlockKind::TableCell);
    assert!(document.text.contains("The contract renews automatically."));
    assert!(document.language.is_some());
}

// SPEC-0008-R2: ODT reads content.xml in body order with text:h levels.
#[test]
fn odt_golden() {
    let scratch = Scratch::new("odt");
    let content = r#"<office:document-content><office:body><office:text>
        <text:h text:outline-level="1">Termos</text:h>
        <text:p>O contrato renova automaticamente.</text:p>
        <text:list><text:list-item><text:p>Prazo de aviso</text:p></text:list-item></text:list>
        <table:table><table:table-row><table:table-cell><text:p>Preço</text:p></table:table-cell></table:table-row></table:table>
        </office:text></office:body></office:document-content>"#
        .as_bytes();
    let path = scratch.zip(
        "sample.odt",
        &[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", content),
        ],
    );
    let document = extract(&path, DocumentFormat::Odt);
    assert_spans(&document);
    let kinds = kinds(&document);
    assert_eq!(kinds[0], BlockKind::Heading { level: 1 });
    assert_eq!(kinds[1], BlockKind::Paragraph);
    assert_eq!(kinds[2], BlockKind::ListItem);
    assert_eq!(kinds[3], BlockKind::TableCell);
    assert!(document.text.contains("O contrato renova automaticamente."));
}

// SPEC-0008-R2 v0.21: ODS reads content.xml sheets into a level-1 heading,
// header TableCells, and SheetRow blocks with SheetCell locators.
#[test]
fn ods_golden() {
    let scratch = Scratch::new("ods");
    let content = r#"<office:document-content><office:body><office:spreadsheet>
        <table:table table:name="Budget">
            <table:table-row>
                <table:table-cell><text:p>Item</text:p></table:table-cell>
                <table:table-cell><text:p>Value</text:p></table:table-cell>
            </table:table-row>
            <table:table-row>
                <table:table-cell><text:p>Rent</text:p></table:table-cell>
                <table:table-cell office:value-type="float" office:value="1200"/>
            </table:table-row>
            <table:table-row table:number-rows-repeated="1000000">
                <table:table-cell table:number-columns-repeated="16384"/>
            </table:table-row>
        </table:table>
        </office:spreadsheet></office:body></office:document-content>"#
        .as_bytes();
    let path = scratch.zip(
        "budget.ods",
        &[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet",
            ),
            ("content.xml", content),
        ],
    );
    let document = extract(&path, DocumentFormat::Ods);
    assert_spans(&document);
    let found = kinds(&document);
    assert_eq!(found[0], BlockKind::Heading { level: 1 });
    assert_eq!(found[1], BlockKind::TableCell);
    assert_eq!(found[2], BlockKind::TableCell);
    assert_eq!(found[3], BlockKind::SheetRow);
    assert_eq!(document.blocks.len(), 4);
    assert_eq!(
        document.blocks[0].locator,
        Some(Locator::SheetCell {
            sheet: 1,
            row: 0,
            col: 0
        })
    );
    assert_eq!(
        document.blocks[3].locator,
        Some(Locator::SheetCell {
            sheet: 1,
            row: 1,
            col: 0
        })
    );
    assert!(
        document.text.contains("Rent | 1200"),
        "text={:?}",
        document.text
    );
}

// SPEC-0008-R2 v0.21: ODP slides keep SlideTitle, SlideBody, ListItem,
// TableCell, and Caption notes with 1-based Slide locators.
#[test]
fn odp_golden() {
    let scratch = Scratch::new("odp");
    let content = r#"<office:document-content><office:body><office:presentation>
        <draw:page draw:name="page1">
            <draw:frame presentation:class="title"><draw:text-box>
                <text:p>Renewal</text:p>
            </draw:text-box></draw:frame>
            <draw:frame presentation:class="outline"><draw:text-box>
                <text:p>Thirty days of notice</text:p>
                <text:list><text:list-item><text:p>Review annex</text:p></text:list-item></text:list>
            </draw:text-box></draw:frame>
            <draw:frame>
                <table:table><table:table-row>
                    <table:table-cell><text:p>Owner</text:p></table:table-cell>
                </table:table-row></table:table>
            </draw:frame>
            <presentation:notes>
                <draw:page-thumbnail draw:page-number="1"/>
                <draw:frame presentation:class="notes"><draw:text-box>
                    <text:p>Remember the two slides in the annex</text:p>
                </draw:text-box></draw:frame>
            </presentation:notes>
        </draw:page>
        <draw:page draw:name="page2">
            <draw:frame presentation:class="title"><draw:text-box>
                <text:p>Closing</text:p>
            </draw:text-box></draw:frame>
        </draw:page>
        </office:presentation></office:body></office:document-content>"#
        .as_bytes();
    let path = scratch.zip(
        "deck.odp",
        &[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.presentation",
            ),
            ("content.xml", content),
        ],
    );
    let document = extract(&path, DocumentFormat::Odp);
    assert_spans(&document);
    let found = kinds(&document);
    assert_eq!(found[0], BlockKind::SlideTitle);
    assert_eq!(found[1], BlockKind::SlideBody);
    assert_eq!(found[2], BlockKind::ListItem);
    assert_eq!(found[3], BlockKind::TableCell);
    assert_eq!(found[4], BlockKind::Caption);
    assert_eq!(found[5], BlockKind::SlideTitle);
    assert_eq!(
        document.blocks[4].locator,
        Some(Locator::Slide { slide: 1 })
    );
    assert_eq!(
        document.blocks[5].locator,
        Some(Locator::Slide { slide: 2 })
    );
    for block in &document.blocks {
        assert!(
            matches!(block.locator, Some(Locator::Slide { .. })),
            "missing slide locator on {:?}",
            block.kind
        );
    }
}

// SPEC-0008-R2: PPTX slides are numbered, titles and bodies are separate
// kinds, notes are captions, and every block carries a slide locator.
#[test]
fn pptx_golden() {
    let scratch = Scratch::new("pptx");
    let slide = br#"<p:sld><p:cSld><p:spTree>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>Renewal</a:t></a:r></a:p></p:txBody></p:sp>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>Thirty days of notice</a:t></a:r></a:p></p:txBody></p:sp>
        </p:spTree></p:cSld></p:sld>"#;
    let notes = br#"<p:notes><p:cSld><p:spTree><p:sp><p:txBody>
        <a:p><a:r><a:t>Remember the two slides in the annex</a:t></a:r></a:p>
        </p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#;
    let path = scratch.zip(
        "deck.pptx",
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("ppt/slides/slide1.xml", slide),
            ("ppt/slides/slide2.xml", slide),
            ("ppt/notesSlides/notesSlide1.xml", notes),
        ],
    );
    let document = extract(&path, DocumentFormat::Pptx);
    assert_spans(&document);
    let kinds = kinds(&document);
    assert_eq!(kinds[0], BlockKind::SlideTitle);
    assert_eq!(kinds[1], BlockKind::SlideBody);
    assert!(kinds.contains(&BlockKind::Caption));
    for block in &document.blocks {
        assert!(
            matches!(block.locator, Some(Locator::Slide { .. })),
            "missing slide locator on {:?}",
            block.kind
        );
    }
}

// SPEC-0008-R2: Word splits runs where the formatting changes, so the space
// between two words is often a run of its own; DOCX keeps it. Layout white
// space between runs, and an empty self-closing w:t, add no text.
#[test]
fn docx_keeps_the_space_between_formatted_runs() {
    let scratch = Scratch::new("docx-runs");
    let body = br#"<w:document><w:body>
        <w:p>
            <w:r><w:rPr><w:b/></w:rPr><w:t>Quarterly</w:t></w:r>
            <w:r><w:t xml:space="preserve"> </w:t></w:r>
            <w:r><w:rPr><w:i/></w:rPr><w:t>Revenue</w:t></w:r>
        </w:p>
        <w:p>
            <w:r><w:t>Data</w:t></w:r>
            <w:proofErr w:type="spellStart"/>
            <w:r><w:t/></w:r>
            <w:r><w:t>base</w:t></w:r>
        </w:p>
    </w:body></w:document>"#;
    let path = scratch.zip(
        "runs.docx",
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("word/document.xml", body),
        ],
    );
    let document = extract(&path, DocumentFormat::Docx);
    assert_spans(&document);
    assert_eq!(document.text, "Quarterly Revenue\nDatabase");
}

// SPEC-0008-R2: PPTX keeps a white-space-only a:t run and reads a line break
// (a:br) as a word separator, on slides and in notes.
#[test]
fn pptx_keeps_the_space_between_formatted_runs_and_line_breaks() {
    let scratch = Scratch::new("pptx-runs");
    let slide = br#"<p:sld><p:cSld><p:spTree>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p>
                <a:r><a:rPr b="1"/><a:t>Quarterly</a:t></a:r>
                <a:r><a:rPr/><a:t> </a:t></a:r>
                <a:r><a:rPr i="1"/><a:t>Revenue</a:t></a:r>
                <a:br><a:rPr lang="en-US"/></a:br>
                <a:r><a:rPr/><a:t>Growth</a:t></a:r>
            </a:p></p:txBody></p:sp>
        </p:spTree></p:cSld></p:sld>"#;
    let notes = br#"<p:notes><p:cSld><p:spTree><p:sp><p:txBody>
        <a:p>
            <a:r><a:t>Mention</a:t></a:r>
            <a:r><a:t> </a:t></a:r>
            <a:r><a:t>margins</a:t></a:r>
            <a:br/>
            <a:r><a:t>first</a:t></a:r>
        </a:p>
        </p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#;
    let path = scratch.zip(
        "runs.pptx",
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("ppt/slides/slide1.xml", slide),
            ("ppt/notesSlides/notesSlide1.xml", notes),
        ],
    );
    let document = extract(&path, DocumentFormat::Pptx);
    assert_spans(&document);
    assert_eq!(
        document.text,
        "Quarterly Revenue Growth\nMention margins first"
    );
}

// SPEC-0008-R2: the slide-number and date placeholders hold generated field
// values, not the author's words; a notes page is not indexed as "1".
#[test]
fn pptx_skips_slide_number_and_date_placeholders() {
    let scratch = Scratch::new("pptx-fields");
    let slide = br#"<p:sld><p:cSld><p:spTree>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>Quarterly plan</a:t></a:r></a:p></p:txBody></p:sp>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="dt" sz="half" idx="10"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:fld type="datetime1"><a:t>12/9/2026</a:t></a:fld></a:p></p:txBody></p:sp>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="12"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:fld type="slidenum"><a:t>7</a:t></a:fld></a:p></p:txBody></p:sp>
        <p:sp><p:nvSpPr><p:nvPr/></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>Owner review</a:t></a:r></a:p></p:txBody></p:sp>
        </p:spTree></p:cSld></p:sld>"#;
    let notes = br#"<p:notes><p:cSld><p:spTree>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr></p:sp>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:r><a:t>Mention margins first</a:t></a:r></a:p></p:txBody></p:sp>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="5"/></p:nvPr></p:nvSpPr>
            <p:txBody><a:p><a:fld type="slidenum"><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp>
        </p:spTree></p:cSld></p:notes>"#;
    let path = scratch.zip(
        "fields.pptx",
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("ppt/slides/slide1.xml", slide),
            ("ppt/notesSlides/notesSlide1.xml", notes),
        ],
    );
    let document = extract(&path, DocumentFormat::Pptx);
    assert_spans(&document);
    assert_eq!(
        document.text,
        "Quarterly plan\nOwner review\nMention margins first"
    );
}

// SPEC-0008-R2: ODT applies ODF white-space processing: the space between two
// formatted spans is kept, a run of white space (a source line wrap included)
// is one space, and text:s and text:line-break separate the words around them.
#[test]
fn odt_keeps_the_space_between_formatted_runs() {
    let scratch = Scratch::new("odt-runs");
    let content = r#"<office:document-content><office:body><office:text>
        <text:h text:outline-level="2"><text:span text:style-name="T1">Termos</text:span> <text:span text:style-name="T2">gerais</text:span></text:h>
        <text:p text:style-name="P1"><text:span text:style-name="T1">Quarterly</text:span> <text:a xlink:href="https://example.com">Revenue</text:a></text:p>
        <text:p>Line<text:line-break/>break and<text:s text:c="2"/>two  spaces
            wrapped</text:p>
        </office:text></office:body></office:document-content>"#
        .as_bytes();
    let path = scratch.zip(
        "runs.odt",
        &[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", content),
        ],
    );
    let document = extract(&path, DocumentFormat::Odt);
    assert_spans(&document);
    assert_eq!(
        document.text,
        "Termos gerais\nQuarterly Revenue\nLine break and two spaces wrapped"
    );
    assert_eq!(document.blocks.len(), 3);
}

// SPEC-0008-R2: XLSX rows are SheetRow blocks with a cell locator, and the
// sheet name is a level-1 heading.
#[test]
fn xlsx_golden() {
    let scratch = Scratch::new("xlsx");
    let path = scratch.zip(
        "budget.xlsx",
        &[
            (
                "[Content_Types].xml",
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
                <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
                <Default Extension="xml" ContentType="application/xml"/>
                <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
                <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
                </Types>"#,
            ),
            (
                "_rels/.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
                </Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                <sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
                </Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
                <row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Value</t></is></c></row>
                <row r="2"><c r="A2" t="inlineStr"><is><t>Rent</t></is></c><c r="B2"><v>1200</v></c></row>
                </sheetData></worksheet>"#,
            ),
        ],
    );
    let document = extract(&path, DocumentFormat::Xlsx);
    assert_spans(&document);
    let kinds = kinds(&document);
    assert_eq!(kinds[0], BlockKind::Heading { level: 1 });
    assert!(kinds.contains(&BlockKind::SheetRow));
    let rows: Vec<&_> = document
        .blocks
        .iter()
        .filter(|block| block.kind == BlockKind::SheetRow)
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].locator,
        Some(Locator::SheetCell {
            sheet: 1,
            row: 1,
            col: 0
        })
    );
    assert!(
        document.text.contains("Rent | 1200"),
        "text={:?}",
        document.text
    );
}

// SPEC-0008-R2: EPUB reads the spine in order and skips the navigation
// document.
#[test]
fn epub_golden() {
    let scratch = Scratch::new("epub");
    let container = br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
    let package = br#"<package><manifest>
        <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
        <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
        <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
        </manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#;
    let chapter =
        br#"<html><body><h1>Renewal</h1><p>The contract renews automatically.</p></body></html>"#;
    let nav = br#"<html><body><h1>Contents</h1><p>Chapter one</p></body></html>"#;
    let path = scratch.zip(
        "book.epub",
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", package),
            ("OEBPS/c1.xhtml", chapter),
            ("OEBPS/c2.xhtml", chapter),
            ("OEBPS/nav.xhtml", nav),
        ],
    );
    let document = extract(&path, DocumentFormat::Epub);
    assert_spans(&document);
    let headings = document
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Heading { level: 1 }))
        .count();
    assert_eq!(headings, 2, "one heading per spine item");
    assert!(
        !document.text.contains("Contents"),
        "navigation was indexed"
    );
}

// SPEC-0008-R2: EML keeps the four header fields together and the body
// separate.
#[test]
fn eml_golden() {
    let scratch = Scratch::new("eml");
    let message = "Subject: Renewal\nFrom: a@example.com\nTo: b@example.com\n\
Date: Mon, 1 Jan 2024\nContent-Type: text/plain; charset=utf-8\n\n\
The contract renews on the first of March.\n";
    let path = scratch.write("note.eml", message.as_bytes());
    let document = extract(&path, DocumentFormat::Eml);
    assert_spans(&document);
    assert_eq!(document.blocks[0].kind, BlockKind::MessageHeader);
    assert_eq!(document.blocks[1].kind, BlockKind::Paragraph);
    assert!(document.text.contains("Subject: Renewal"));
    assert!(document.text.contains("renews on the first of March"));
}

// SPEC-0008-R2: MBOX splits at records and keeps each header block.
#[test]
fn mbox_golden() {
    let scratch = Scratch::new("mbox");
    let mailbox = "From a@example.com Mon Jan  1 00:00:00 2024\n\
Subject: One\n\nFirst message body.\n\
From a@example.com Mon Jan  1 00:00:00 2024\n\
Subject: Two\n\nSecond message body.\n";
    let path = scratch.write("mail.mbox", mailbox.as_bytes());
    let document = extract(&path, DocumentFormat::Mbox);
    assert_spans(&document);
    assert_eq!(
        document
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::MessageHeader)
            .count(),
        2
    );
    assert!(document.text.contains("First message body."));
    assert!(document.text.contains("Second message body."));
}

// SPEC-0008-R2: Markdown, HTML, RTF, and plain text keep the kinds Appendix B
// names, and every block gets a line locator of the extracted text.
#[test]
fn text_family_golden() {
    let scratch = Scratch::new("text");
    let markdown = "# Title\n\nBody paragraph.\n\n- item\n\n```\ncode\n```\n";
    let path = scratch.write("note.md", markdown.as_bytes());
    let document = extract(&path, DocumentFormat::Markdown);
    assert_spans(&document);
    let found = kinds(&document);
    assert_eq!(found[0], BlockKind::Heading { level: 1 });
    assert!(found.contains(&BlockKind::ListItem));
    assert!(found.contains(&BlockKind::Code));
    for block in &document.blocks {
        assert!(matches!(block.locator, Some(Locator::Line { .. })));
    }

    let html = "<html><head><title>Renewal</title></head><body><h2>Term</h2>\
<p>Body text.</p><ul><li>item</li></ul></body></html>";
    let path = scratch.write("note.html", html.as_bytes());
    let document = extract(&path, DocumentFormat::Html);
    assert_spans(&document);
    let found = kinds(&document);
    assert_eq!(found[0], BlockKind::Title);
    assert_eq!(found[1], BlockKind::Heading { level: 2 });
    assert!(found.contains(&BlockKind::ListItem));

    let rtf = "{\\rtf1\\ansi\\outlinelevel0 Renewal\\par Body text.\\par}";
    let path = scratch.write("note.rtf", rtf.as_bytes());
    let document = extract(&path, DocumentFormat::Rtf);
    assert_spans(&document);
    assert_eq!(document.blocks[0].kind, BlockKind::Heading { level: 1 });

    let text = "RENEWAL TERMS\nThe contract renews automatically.\n- notice of thirty days\n";
    let path = scratch.write("note.txt", text.as_bytes());
    let document = extract(&path, DocumentFormat::PlainText);
    assert_spans(&document);
    let found = kinds(&document);
    assert_eq!(found[0], BlockKind::Heading { level: 1 });
    assert!(found.contains(&BlockKind::ListItem));
}

// SPEC-0008-R1, SPEC-0008-R2: MHTML extracts structured HTML blocks
// (Portuguese/English quoted-printable + embedded base64 assets skipped) with
// monotonic spans, Line locators, and zero MIME or base64 leakage.
#[test]
fn mhtml_extracts_structured_blocks_without_mime_noise() {
    let scratch = Scratch::new("mhtml");
    let mhtml = concat!(
        "From: <Saved by Blink>\r\n",
        "Snapshot-Content-Location: https://example.invalid/contrato\r\n",
        "Subject: Contrato de Renova=C3=A7=C3=A3o\r\n",
        "Date: Tue, 8 Dec 2026 04:00:00 -0000\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/related; type=\"text/html\"; boundary=\"----=_MhtmlGolden\"\r\n",
        "\r\n",
        "------=_MhtmlGolden\r\n",
        "Content-Type: text/html; charset=\"utf-8\"\r\n",
        "Content-Transfer-Encoding: quoted-printable\r\n",
        "\r\n",
        "<html><head><title>Renova=C3=A7=C3=A3o &amp; Terms</title></head><body>\r\n",
        "<h2>Cl=C3=A1usula de Vig=C3=AAncia</h2>\r\n",
        "<p>O contrato renova automaticamente. Automatic renewal applies =\r\nannually.</p>\r\n",
        "<ul><li>Prazo de trinta dias</li><li>Thirty days notice</li></ul>\r\n",
        "<table><tr><td>Pre=C3=A7o</td><td>1200</td></tr></table>\r\n",
        "</body></html>\r\n",
        "------=_MhtmlGolden\r\n",
        "Content-Type: text/css\r\n",
        "Content-Transfer-Encoding: quoted-printable\r\n",
        "\r\n",
        "body { font-family: sans-serif; }\r\n",
        "------=_MhtmlGolden\r\n",
        "Content-Type: image/png\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk\r\n",
        "------=_MhtmlGolden--\r\n",
    );
    let path = scratch.write("archive.mhtml", mhtml.as_bytes());
    let document = extract(&path, DocumentFormat::Html);
    assert_spans(&document);
    let found = kinds(&document);
    assert_eq!(found[0], BlockKind::Title);
    assert_eq!(found[1], BlockKind::Heading { level: 2 });
    assert!(found.contains(&BlockKind::Paragraph));
    assert!(found.contains(&BlockKind::ListItem));
    assert!(found.contains(&BlockKind::TableCell));
    for block in &document.blocks {
        assert!(matches!(block.locator, Some(Locator::Line { .. })));
    }
    assert!(document.text.contains("Renovação & Terms"));
    assert!(document.text.contains("Cláusula de Vigência"));
    assert!(
        document
            .text
            .contains("O contrato renova automaticamente. Automatic renewal applies annually.")
    );
    assert!(document.text.contains("Prazo de trinta dias"));
    assert!(document.text.contains("Preço"));
    for noise in [
        "Saved by Blink",
        "Snapshot-Content-Location",
        "MhtmlGolden",
        "sans-serif",
        "iVBORw0KGgo",
        "=C3=A7",
    ] {
        assert!(
            !document.text.contains(noise),
            "leaked {noise} into {:?}",
            document.text
        );
    }
}

// SPEC-0008-R2: CSV yields one TableCell per field, with a line locator.
#[test]
fn csv_golden() {
    let scratch = Scratch::new("csv");
    let path = scratch.write("budget.csv", b"Item,Value\nRent,1200\n");
    let document = extract(&path, DocumentFormat::Csv);
    assert_spans(&document);
    assert_eq!(
        document
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::TableCell)
            .count(),
        4
    );
}

// SPEC-0008-R2: the PDF case needs PDFium, so it runs under `hw-tests`.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs a local PDFium library; run with --features hw-tests"
)]
fn pdf_golden() {
    let library = pdfium_library();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("renewal.pdf");
    let service = InProcessExtraction::with_pdfium(library);
    let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
    let input = ExtractInput {
        path: &path,
        format: DocumentFormat::Pdf,
        class: FileClass::Document,
    };
    let document = service
        .extract(&input, &limits, &CancelToken::new())
        .expect("pdf");
    assert_spans(&document);
    assert!(!document.text.trim().is_empty());
    for block in &document.blocks {
        assert!(matches!(block.locator, Some(Locator::Page { .. })));
    }
}

// SPEC-0008-R25, ADR-0058: a four-page PDF with a one-page pass budget stops
// on page boundaries and resumes until complete.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs a local PDFium library; run with --features hw-tests"
)]
fn over_budget_pdf_stops_on_a_page_boundary() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("multi_page.pdf");
    let service = InProcessExtraction::with_pdfium(pdfium_library());
    for (start, expected_next) in [(0, Some(2)), (2, Some(3)), (3, Some(4)), (4, None)] {
        let mut limits = ExtractLimits::for_format(DocumentFormat::Pdf);
        limits.max_pages_per_pass = 1;
        limits.start_page = start;
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::Pdf,
            class: FileClass::Document,
        };
        let document = service
            .extract(&input, &limits, &CancelToken::new())
            .expect("pdf range");
        assert_eq!(document.partial.coverage.next_page, expected_next);
        assert_eq!(document.partial.coverage.complete, expected_next.is_none());
        assert_eq!(document.partial.coverage.pages_total, Some(4));
        for block in &document.blocks {
            assert!(
                matches!(block.locator, Some(Locator::Page { .. })),
                "the range keeps page locators"
            );
        }
    }
}

/// A PDF with one line of ASCII text per page, in Helvetica.
fn synthetic_pdf(pages: &[&str]) -> Vec<u8> {
    synthetic_pdf_of([612, 792], pages)
}

/// [`synthetic_pdf`] with pages of `width` by `height` points.
fn synthetic_pdf_of([width, height]: [u32; 2], pages: &[&str]) -> Vec<u8> {
    // Objects 1 to 3 are the catalog, the page tree and the font; each page then
    // takes two, itself and its content.
    let kids: String = (0..pages.len())
        .map(|page| format!("{} 0 R ", 4 + 2 * page))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for (page, line) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] \
             /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * page
        ));
        let content = format!("BT /F1 12 Tf 72 720 Td ({line}) Tj ET");
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ));
    }
    let mut pdf = String::from("%PDF-1.7\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let table = pdf.len();
    let size = objects.len() + 1;
    pdf.push_str(&format!("xref\n0 {size}\n0000000000 65535 f \n"));
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n"
    ));
    pdf.into_bytes()
}

// SPEC-0008-R37 (b): marks alone are not text; beside text they stay as before.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs a local PDFium library; run with --features hw-tests"
)]
fn a_pdf_of_marks_only_is_image_only() {
    let scratch = Scratch::new("pdf-marks");
    let service = InProcessExtraction::with_pdfium(pdfium_library());
    let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
    let extract = |name: &str, pages: &[&str]| {
        let path = scratch.write(name, &synthetic_pdf(pages));
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::Pdf,
            class: FileClass::Document,
        };
        service.extract(&input, &limits, &CancelToken::new())
    };
    let marks = ". . . - - - * * *";

    assert_eq!(
        extract("marks.pdf", &[marks, marks]).expect_err("no letter"),
        ExtractError::ImageOnly
    );
    let document = extract("mixed.pdf", &[marks, "The contract renews."]).expect("text");
    assert_eq!(document.text, format!("{marks}\nThe contract renews."));
}

// SPEC-0008-R37 (a): the whole route, from detection to the text.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs a local PDFium library; run with --features hw-tests"
)]
fn a_pdf_with_bytes_before_its_signature_gives_its_text() {
    let scratch = Scratch::new("pdf-preamble");
    let mut bytes = b"\r\n \r\n".to_vec();
    bytes.extend(synthetic_pdf(&["The contract renews."]));
    let path = scratch.write("preamble.pdf", &bytes);
    let input = ExtractInput {
        path: &path,
        format: DocumentFormat::Pdf,
        class: FileClass::Document,
    };
    let document = InProcessExtraction::with_pdfium(pdfium_library())
        .extract(
            &input,
            &ExtractLimits::for_format(DocumentFormat::Pdf),
            &CancelToken::new(),
        )
        .expect("pdf");
    assert_eq!(document.text, "The contract renews.");
}

// SPEC-0009-R16, ADR-0107: at 300 dpi a page of A3 is above the cap, and a
// page of A4 is not.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs a local PDFium library; run with --features hw-tests"
)]
fn a_page_of_a3_is_drawn_within_the_pixel_cap() {
    let scratch = Scratch::new("pdf-a3");
    let config = OcrRasterConfig::provisional();
    let draw = |name: &str, size: [u32; 2]| {
        let path = scratch.write(name, &synthetic_pdf_of(size, &["A page"]));
        PdfiumRasterizer::new(pdfium_library(), path)
            .render(1, &config.request())
            .expect("drawn")
    };

    let a4 = draw("a4.pdf", [595, 842]);
    assert_eq!((a4.width, a4.height), (2_479, 3_508), "as at 300 dpi");

    let a3 = draw("a3.pdf", [842, 1_191]);
    let pixels = u64::from(a3.width) * u64::from(a3.height);
    let cap = u64::from(config.max_pixels_per_page);
    assert!(pixels <= cap && pixels > cap / 100 * 99, "{a3:?}");
    let proportions = f64::from(a3.height) / f64::from(a3.width);
    assert!((proportions - 1_191.0 / 842.0).abs() < 0.001, "{a3:?}");
    assert!(a3.rgb.iter().any(|&value| value < 128), "the text is drawn");
}

// SPEC-0009 §5.6: PDFium reads each page from the file when it renders it. A page
// is not broken because another program holds the file, and works later.
#[cfg(windows)] // Only there does a lock keep other readers out.
#[test]
#[cfg_attr(
    not(feature = "hw-tests"),
    ignore = "needs a local PDFium library; run with --features hw-tests"
)]
fn a_page_of_a_held_pdf_is_not_a_broken_one() {
    let directory = std::env::temp_dir().join(format!("seeky-held-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("temp dir");
    let path = directory.join("four-pages.pdf");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multi_page.pdf");
    std::fs::copy(fixture, &path).expect("copy");
    let scan = PdfiumRasterizer::new(pdfium_library(), path.clone());
    let request = RasterRequest {
        dpi: 72,
        max_pixels: 16_777_216,
        preprocessing_version: 1,
        recipe: None,
        time: seeky_extract::USUAL_PAGE_TIME,
    };
    let render = |page| scan.render(page, &request).map(|image| image.page);

    assert_eq!(render(1), Ok(1));
    let other_program = std::fs::File::options().write(true).open(&path);
    let other_program = other_program.expect("open");
    other_program.lock().expect("lock");
    for page in [2, 3] {
        let held = render(page);
        assert!(matches!(held, Err(RasterError::Unreadable(_))), "{held:?}");
    }
    other_program.unlock().expect("unlock");
    assert_eq!(render(2), Ok(2));
    drop(scan);
    std::fs::remove_dir_all(&directory).expect("clean");
}

/// The PDFium library for a PDF golden: the documented development override
/// `SEEKY_PDFIUM_DLL` (SPEC-0013-R22, R24).
fn pdfium_library() -> PathBuf {
    PathBuf::from(
        std::env::var_os("SEEKY_PDFIUM_DLL")
            .expect("SEEKY_PDFIUM_DLL must name the PDFium library for hw-tests"),
    )
}
