//! OpenDocument Spreadsheet (`.ods`) and Presentation (`.odp`) extractors
//! (SPEC-0008 §5.2, Appendix B).
//!
//! Both formats are ZIP containers holding an XML `content.xml` in body order,
//! so they share the allocation-light scanner in [`crate::xml`] and the
//! decompression budget in [`crate::zip_support`] with [`super::OdtExtractor`].
//! A broken or wrong-root container fails atomically (SPEC-0008-R4).

use crate::blocks::Builder;
use crate::xml::{Event, Events, attribute, decode_entities, local_name};
use crate::zip_support::{self, malformed};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, Locator, ParseStage,
};
use std::path::Path;

/// Upper bound applied to `table:number-rows-repeated` and
/// `table:number-columns-repeated` counters so adversarial repeat values never
/// overflow indices or allocate filler cells.
const MAX_ODF_REPEAT: u64 = 1_048_576;

/// The ODS (OpenDocument Spreadsheet) extractor.
pub(crate) struct OdsExtractor;

impl Extractor for OdsExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Ods
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let bytes = file_len(input.path);
        if bytes > limits.max_input_bytes {
            return Err(ExtractError::TooLarge {
                limit_bytes: limits.max_input_bytes,
            });
        }
        let mut builder = Builder::new(DocumentFormat::Ods, limits.max_chars);
        builder.set_bytes_read(bytes);
        let mut archive = zip_support::open(input.path, DocumentFormat::Ods, limits)?;
        if !zip_support::has_entry(&mut archive, "mimetype") {
            return Err(malformed(DocumentFormat::Ods, ParseStage::Open));
        }
        let content =
            zip_support::read_entry(&mut archive, "content.xml", DocumentFormat::Ods, limits)?;
        build_ods(&mut builder, &content, cancel)?;
        crate::registry::finish(builder, limits, cancel)
    }
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

fn parse_repeat(attrs: &str, name: &str) -> u64 {
    attribute(attrs, name)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(1)
        .clamp(1, MAX_ODF_REPEAT)
}

fn cell_typed_value(attrs: &str) -> Option<String> {
    let preferred = match attribute(attrs, "value-type") {
        Some("string") => attribute(attrs, "string-value"),
        Some("date") => attribute(attrs, "date-value"),
        Some("boolean") => attribute(attrs, "boolean-value"),
        Some("float" | "percentage" | "currency") => attribute(attrs, "value"),
        _ => None,
    };
    let raw = preferred
        .or_else(|| attribute(attrs, "string-value"))
        .or_else(|| attribute(attrs, "value"))
        .or_else(|| attribute(attrs, "date-value"))
        .or_else(|| attribute(attrs, "boolean-value"))?;
    let decoded = decode_entities(raw);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn is_ignored_ods_subtree(name: &str) -> bool {
    matches!(
        local_name(name),
        "annotation"
            | "forms"
            | "shapes"
            | "named-expressions"
            | "database-ranges"
            | "tracked-changes"
            | "calculation-settings"
            | "automatic-styles"
            | "font-face-decls"
            | "scripts"
            | "master-styles"
    )
}

struct OdsCell {
    display_text: String,
    typed_value: Option<String>,
    col_repeat: u64,
    in_text_p: bool,
    had_paragraph: bool,
}

impl OdsCell {
    fn new(attrs: &str) -> Self {
        Self {
            display_text: String::new(),
            typed_value: cell_typed_value(attrs),
            col_repeat: parse_repeat(attrs, "number-columns-repeated"),
            in_text_p: false,
            had_paragraph: false,
        }
    }

    fn finish(self) -> (Option<String>, u64) {
        let trimmed = self.display_text.trim();
        let value = if !trimmed.is_empty() {
            Some(trimmed.to_string())
        } else {
            self.typed_value
        };
        (value, self.col_repeat)
    }
}

struct OdsRow {
    row_repeat: u64,
    cells: Vec<String>,
    col_index: u64,
}

struct OdsSheet {
    index: i64,
    name: Option<String>,
    heading_emitted: bool,
    row_index: i64,
}

/// Parse ODS `content.xml` into Appendix B sheet blocks.
fn build_ods(builder: &mut Builder, xml: &str, cancel: &CancelToken) -> Result<(), ExtractError> {
    let mut saw_spreadsheet = false;
    let mut in_body = false;
    let mut in_spreadsheet = false;
    let mut ignored_depth = 0usize;
    let mut sheet_count = 0i64;
    let mut table_depth = 0usize;
    let mut sheet: Option<OdsSheet> = None;
    let mut row: Option<OdsRow> = None;
    let mut cell: Option<OdsCell> = None;

    for event in Events::new(xml) {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        if builder.is_truncated() {
            break;
        }
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => {
                if ignored_depth > 0 {
                    if !self_closing {
                        ignored_depth = ignored_depth.saturating_add(1);
                    }
                    continue;
                }
                if is_ignored_ods_subtree(name) {
                    if !self_closing {
                        ignored_depth = 1;
                    }
                    continue;
                }
                if name == "office:body" || local_name(name) == "body" {
                    if !self_closing {
                        in_body = true;
                    }
                    continue;
                }
                if name == "office:spreadsheet" || (in_body && local_name(name) == "spreadsheet") {
                    saw_spreadsheet = true;
                    if !self_closing {
                        in_spreadsheet = true;
                    }
                    continue;
                }
                if !in_spreadsheet {
                    continue;
                }
                match local_name(name) {
                    "table" => {
                        if cancel.is_cancelled() {
                            return Err(ExtractError::Cancelled);
                        }
                        if table_depth == 0 {
                            sheet_count = sheet_count.saturating_add(1);
                            let sheet_name = attribute(attrs, "name")
                                .map(|raw| decode_entities(raw).trim().to_string())
                                .filter(|value| !value.is_empty());
                            if !self_closing {
                                table_depth = 1;
                                sheet = Some(OdsSheet {
                                    index: sheet_count,
                                    name: sheet_name,
                                    heading_emitted: false,
                                    row_index: 0,
                                });
                            }
                        } else if !self_closing {
                            table_depth = table_depth.saturating_add(1);
                        }
                    }
                    "table-row" if table_depth == 1 => {
                        let row_repeat = parse_repeat(attrs, "number-rows-repeated");
                        if self_closing {
                            if let Some(current_sheet) = sheet.as_mut() {
                                let step = i64::try_from(row_repeat).unwrap_or(1);
                                current_sheet.row_index =
                                    current_sheet.row_index.saturating_add(step);
                            }
                        } else {
                            row = Some(OdsRow {
                                row_repeat,
                                cells: Vec::new(),
                                col_index: 0,
                            });
                        }
                    }
                    "table-cell" if table_depth == 1 => {
                        if let Some(current_row) = row.as_mut() {
                            let new_cell = OdsCell::new(attrs);
                            if self_closing {
                                let (value, col_repeat) = new_cell.finish();
                                if let Some(text) = value {
                                    current_row.cells.push(text);
                                }
                                current_row.col_index =
                                    current_row.col_index.saturating_add(col_repeat);
                            } else {
                                cell = Some(new_cell);
                            }
                        }
                    }
                    "covered-table-cell" if table_depth == 1 => {
                        if let Some(current_row) = row.as_mut() {
                            let col_repeat = parse_repeat(attrs, "number-columns-repeated");
                            current_row.col_index =
                                current_row.col_index.saturating_add(col_repeat);
                        }
                    }
                    "p" | "h" => {
                        if let Some(current_cell) = cell.as_mut()
                            && !self_closing
                        {
                            if current_cell.had_paragraph && !current_cell.display_text.is_empty() {
                                current_cell.display_text.push(' ');
                            }
                            current_cell.in_text_p = true;
                            current_cell.had_paragraph = true;
                        }
                    }
                    "s" => {
                        if let Some(current_cell) = cell.as_mut()
                            && current_cell.in_text_p
                        {
                            let count = attribute(attrs, "c")
                                .and_then(|value| value.parse::<usize>().ok())
                                .unwrap_or(1)
                                .clamp(1, 64);
                            for _ in 0..count {
                                current_cell.display_text.push(' ');
                            }
                        }
                    }
                    "tab" => {
                        if let Some(current_cell) = cell.as_mut()
                            && current_cell.in_text_p
                        {
                            current_cell.display_text.push('\t');
                        }
                    }
                    "line-break" => {
                        if let Some(current_cell) = cell.as_mut()
                            && current_cell.in_text_p
                        {
                            current_cell.display_text.push(' ');
                        }
                    }
                    _ => {}
                }
            }
            Event::End { name } => {
                if ignored_depth > 0 {
                    ignored_depth = ignored_depth.saturating_sub(1);
                    continue;
                }
                if name == "office:body" || local_name(name) == "body" {
                    in_body = false;
                    continue;
                }
                if name == "office:spreadsheet"
                    || (in_spreadsheet && local_name(name) == "spreadsheet")
                {
                    in_spreadsheet = false;
                    continue;
                }
                if !in_spreadsheet {
                    continue;
                }
                match local_name(name) {
                    "p" | "h" => {
                        if let Some(current_cell) = cell.as_mut() {
                            current_cell.in_text_p = false;
                        }
                    }
                    "table-cell" if table_depth == 1 => {
                        if let (Some(current_row), Some(finished_cell)) =
                            (row.as_mut(), cell.take())
                        {
                            let (value, col_repeat) = finished_cell.finish();
                            if let Some(text) = value {
                                current_row.cells.push(text);
                            }
                            current_row.col_index =
                                current_row.col_index.saturating_add(col_repeat);
                        }
                    }
                    "table-row" if table_depth == 1 => {
                        if let (Some(current_sheet), Some(finished_row)) =
                            (sheet.as_mut(), row.take())
                        {
                            emit_ods_row(builder, current_sheet, &finished_row)?;
                            let step = i64::try_from(finished_row.row_repeat).unwrap_or(1);
                            current_sheet.row_index = current_sheet.row_index.saturating_add(step);
                        }
                    }
                    "table" if table_depth > 0 => {
                        table_depth = table_depth.saturating_sub(1);
                        if table_depth == 0 {
                            sheet = None;
                            row = None;
                            cell = None;
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(text) => {
                if ignored_depth == 0
                    && let Some(current_cell) = cell.as_mut()
                    && current_cell.in_text_p
                {
                    current_cell.display_text.push_str(text.as_ref());
                }
            }
        }
    }

    if !saw_spreadsheet {
        return Err(malformed(DocumentFormat::Ods, ParseStage::Parse));
    }
    Ok(())
}

fn emit_ods_row(
    builder: &mut Builder,
    sheet: &mut OdsSheet,
    row: &OdsRow,
) -> Result<(), ExtractError> {
    if row.cells.is_empty() {
        return Ok(());
    }
    if !sheet.heading_emitted {
        sheet.heading_emitted = true;
        if let Some(name) = sheet.name.as_deref() {
            builder.block(
                BlockKind::Heading { level: 1 },
                Some(Locator::SheetCell {
                    sheet: sheet.index,
                    row: 0,
                    col: 0,
                }),
                None,
                name,
            )?;
        }
    }
    let locator = Some(Locator::SheetCell {
        sheet: sheet.index,
        row: sheet.row_index,
        col: 0,
    });
    if sheet.row_index == 0 {
        for value in &row.cells {
            builder.block(BlockKind::TableCell, locator, None, value)?;
        }
    } else {
        builder.block(BlockKind::SheetRow, locator, None, &row.cells.join(" | "))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::FileClass;
    use std::io::Write;
    use std::path::PathBuf;

    struct Scratch {
        directory: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("seeky-odf-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&directory).expect("temp dir");
            Self { directory }
        }

        fn zip(&self, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
            let path = self.directory.join(name);
            let file = std::fs::File::create(&path).expect("create");
            let mut writer = zip::ZipWriter::new(file);
            for (entry, bytes) in entries {
                let options: zip::write::SimpleFileOptions =
                    zip::write::SimpleFileOptions::default();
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

    fn extract_ods(path: &Path, cancel: &CancelToken) -> Result<ExtractedDocument, ExtractError> {
        let limits = ExtractLimits::for_format(DocumentFormat::Ods);
        let input = ExtractInput {
            path,
            format: DocumentFormat::Ods,
            class: FileClass::Document,
        };
        OdsExtractor.extract(&input, &limits, cancel)
    }

    fn ods_zip(scratch: &Scratch, name: &str, content_xml: &str) -> PathBuf {
        scratch.zip(
            name,
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.spreadsheet",
                ),
                ("content.xml", content_xml.as_bytes()),
            ],
        )
    }

    // SPEC-0008-R2 v0.21: ODS sheets become level-1 headings and non-empty data
    // rows become SheetRow blocks joined with " | " carrying SheetCell locators.
    #[test]
    fn ods_sheets_become_heading_and_sheet_rows() {
        let scratch = Scratch::new("ods-sheets");
        let xml = r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="Budget">
                <table:table-row>
                    <table:table-cell><text:p>Item</text:p></table:table-cell>
                    <table:table-cell><text:p>Amount</text:p></table:table-cell>
                </table:table-row>
                <table:table-row>
                    <table:table-cell><text:p>Rent</text:p></table:table-cell>
                    <table:table-cell><text:p>1200</text:p></table:table-cell>
                </table:table-row>
            </table:table>
            <table:table table:name="Taxes &amp; Fees">
                <table:table-row>
                    <table:table-cell><text:p>Kind</text:p></table:table-cell>
                </table:table-row>
                <table:table-row>
                    <table:table-cell><text:p>VAT</text:p></table:table-cell>
                    <table:table-cell><text:p>250</text:p></table:table-cell>
                </table:table-row>
            </table:table>
        </office:spreadsheet></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "budget.ods", xml);
        let doc = extract_ods(&path, &CancelToken::new()).expect("ods extracted");

        assert_eq!(doc.format, DocumentFormat::Ods);
        assert_eq!(doc.blocks[0].kind, BlockKind::Heading { level: 1 });
        assert_eq!(
            doc.blocks[0].locator,
            Some(Locator::SheetCell {
                sheet: 1,
                row: 0,
                col: 0
            })
        );
        let sheet_rows: Vec<&seeky_core::Block> = doc
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::SheetRow)
            .collect();
        assert_eq!(sheet_rows.len(), 2);
        assert_eq!(
            sheet_rows[0].locator,
            Some(Locator::SheetCell {
                sheet: 1,
                row: 1,
                col: 0
            })
        );
        assert_eq!(
            sheet_rows[1].locator,
            Some(Locator::SheetCell {
                sheet: 2,
                row: 1,
                col: 0
            })
        );
        assert!(doc.text.contains("Budget"));
        assert!(doc.text.contains("Taxes & Fees"));
        assert!(doc.text.contains("Rent | 1200"));
        assert!(doc.text.contains("VAT | 250"));
    }

    // SPEC-0008-R2 v0.21: row 0 emits individual TableCell blocks matching XLSX.
    #[test]
    fn ods_first_row_is_table_cells() {
        let scratch = Scratch::new("ods-header");
        let xml = r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="Inventory">
                <table:table-row>
                    <table:table-cell><text:p>SKU</text:p></table:table-cell>
                    <table:table-cell><text:p>Description</text:p></table:table-cell>
                    <table:table-cell><text:p>Qty</text:p></table:table-cell>
                </table:table-row>
                <table:table-row>
                    <table:table-cell><text:p>A-1</text:p></table:table-cell>
                    <table:table-cell><text:p>Widget</text:p></table:table-cell>
                    <table:table-cell><text:p>5</text:p></table:table-cell>
                </table:table-row>
            </table:table>
        </office:spreadsheet></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "inv.ods", xml);
        let doc = extract_ods(&path, &CancelToken::new()).expect("extracted");

        assert_eq!(doc.blocks[0].kind, BlockKind::Heading { level: 1 });
        assert_eq!(doc.blocks[1].kind, BlockKind::TableCell);
        assert_eq!(doc.blocks[2].kind, BlockKind::TableCell);
        assert_eq!(doc.blocks[3].kind, BlockKind::TableCell);
        for cell in &doc.blocks[1..=3] {
            assert_eq!(
                cell.locator,
                Some(Locator::SheetCell {
                    sheet: 1,
                    row: 0,
                    col: 0
                })
            );
        }
        assert_eq!(doc.blocks[4].kind, BlockKind::SheetRow);
        assert_eq!(
            doc.blocks[4].locator,
            Some(Locator::SheetCell {
                sheet: 1,
                row: 1,
                col: 0
            })
        );
    }

    // SPEC-0008 §5.2 v0.21: huge repeat attributes advance bounded counters
    // without materializing filler cells or rows.
    #[test]
    fn ods_repeated_filler_rows_and_columns_are_not_materialised() {
        let scratch = Scratch::new("ods-repeats");
        let xml = r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="Sparse">
                <table:table-row>
                    <table:table-cell><text:p>Header</text:p></table:table-cell>
                    <table:table-cell table:number-columns-repeated="16383"/>
                </table:table-row>
                <table:table-row table:number-rows-repeated="5">
                    <table:table-cell table:number-columns-repeated="1000000"/>
                </table:table-row>
                <table:table-row table:number-rows-repeated="1000000">
                    <table:table-cell table:number-columns-repeated="500000"><text:p>RepeatedLabel</text:p></table:table-cell>
                    <table:table-cell table:number-columns-repeated="999999999"/>
                </table:table-row>
                <table:table-row table:number-rows-repeated="1048576"/>
            </table:table>
        </office:spreadsheet></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "sparse.ods", xml);
        let doc = extract_ods(&path, &CancelToken::new()).expect("extracted");

        // Heading + 1 header TableCell + 1 SheetRow (materialized once, not 1M times).
        assert_eq!(doc.blocks.len(), 3, "blocks={:?}", doc.blocks);
        assert_eq!(doc.blocks[2].kind, BlockKind::SheetRow);
        assert_eq!(
            doc.blocks[2].locator,
            Some(Locator::SheetCell {
                sheet: 1,
                row: 6,
                col: 0
            })
        );
        assert_eq!(doc.text.matches("RepeatedLabel").count(), 1);
    }

    // SPEC-0008 §5.2 v0.21: cells prefer text:p display text and fall back to
    // typed value attributes (never formula source).
    #[test]
    fn ods_cells_read_display_text_and_value_fallback() {
        let scratch = Scratch::new("ods-values");
        let xml = r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="Values">
                <table:table-row>
                    <table:table-cell><text:p>Col</text:p></table:table-cell>
                </table:table-row>
                <table:table-row>
                    <table:table-cell office:value-type="float" office:value="99.5" table:formula="of:=SUM([.A1:.A2])">
                        <text:p>R$<text:s text:c="1"/>99,50</text:p>
                    </table:table-cell>
                    <table:table-cell office:value-type="float" office:value="42.25" table:formula="of:=SECRET_FORMULA()"/>
                    <table:table-cell office:value-type="date" office:date-value="2026-12-08"/>
                    <table:table-cell office:value-type="boolean" office:boolean-value="true"/>
                    <table:table-cell office:value-type="string" office:string-value="CachedLabel"/>
                    <table:table-cell>
                        <text:p>Visible</text:p>
                        <office:annotation><text:p>HiddenComment</text:p></office:annotation>
                    </table:table-cell>
                </table:table-row>
            </table:table>
        </office:spreadsheet></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "values.ods", xml);
        let doc = extract_ods(&path, &CancelToken::new()).expect("extracted");

        assert!(doc.text.contains("R$ 99,50"), "text={:?}", doc.text);
        assert!(doc.text.contains("42.25"), "text={:?}", doc.text);
        assert!(doc.text.contains("2026-12-08"), "text={:?}", doc.text);
        assert!(doc.text.contains("true"), "text={:?}", doc.text);
        assert!(doc.text.contains("CachedLabel"), "text={:?}", doc.text);
        assert!(doc.text.contains("Visible"), "text={:?}", doc.text);
        assert!(
            !doc.text.contains("SECRET_FORMULA"),
            "formula leaked: {:?}",
            doc.text
        );
        assert!(
            !doc.text.contains("HiddenComment"),
            "annotation leaked: {:?}",
            doc.text
        );
    }

    // SPEC-0008-R4 v0.21: an ODS archive missing content.xml fails atomically.
    #[test]
    fn ods_missing_content_xml_is_malformed_atomically() {
        let scratch = Scratch::new("ods-no-content");
        let path = scratch.zip(
            "broken.ods",
            &[(
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet",
            )],
        );
        assert_eq!(
            extract_ods(&path, &CancelToken::new()).expect_err("malformed"),
            ExtractError::Malformed {
                format: DocumentFormat::Ods,
                stage: ParseStage::Open,
            }
        );
    }

    // SPEC-0008-R4 v0.21: a non-spreadsheet content.xml root is Malformed.
    #[test]
    fn ods_wrong_root_is_malformed_atomically() {
        let scratch = Scratch::new("ods-wrong-root");
        let xml = r#"<office:document-content><office:body><office:text>
            <text:p>This is actually an ODT body.</text:p>
        </office:text></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "wrong.ods", xml);
        assert_eq!(
            extract_ods(&path, &CancelToken::new()).expect_err("malformed"),
            ExtractError::Malformed {
                format: DocumentFormat::Ods,
                stage: ParseStage::Parse,
            }
        );
    }

    // SPEC-0008-R8 v0.21: a spreadsheet with no text yields Empty.
    #[test]
    fn ods_empty_document_is_empty() {
        let scratch = Scratch::new("ods-empty");
        let xml = r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="Sheet1">
                <table:table-row table:number-rows-repeated="100">
                    <table:table-cell table:number-columns-repeated="50"/>
                </table:table-row>
            </table:table>
        </office:spreadsheet></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "empty.ods", xml);
        assert_eq!(
            extract_ods(&path, &CancelToken::new()).expect_err("empty"),
            ExtractError::Empty
        );
    }

    // SPEC-0008 §5.8 v0.21: cancellation stops ODS extraction cleanly.
    #[test]
    fn ods_cancel_stops_between_sheets() {
        let scratch = Scratch::new("ods-cancel");
        let xml = r#"<office:document-content><office:body><office:spreadsheet>
            <table:table table:name="S1">
                <table:table-row><table:table-cell><text:p>One</text:p></table:table-cell></table:table-row>
            </table:table>
            <table:table table:name="S2">
                <table:table-row><table:table-cell><text:p>Two</text:p></table:table-cell></table:table-row>
            </table:table>
        </office:spreadsheet></office:body></office:document-content>"#;
        let path = ods_zip(&scratch, "cancel.ods", xml);
        let cancel = CancelToken::new();
        cancel.cancel();
        assert_eq!(
            extract_ods(&path, &cancel).expect_err("cancelled"),
            ExtractError::Cancelled
        );
    }
}
