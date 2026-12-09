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
use std::time::Instant;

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
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        builder.set_bytes_read(bytes);
        let mut archive = zip_support::open(input.path, DocumentFormat::Ods, limits)?;
        zip_support::refuse_encrypted_odf(&mut archive, DocumentFormat::Ods, limits)?;
        // Detection already chose this format, from `mimetype` or, when a
        // re-zipped document lacks it, from the `content.xml` root
        // (SPEC-0008 §5.1); the body parser still checks that root.
        let content =
            zip_support::read_entry(&mut archive, "content.xml", DocumentFormat::Ods, limits)?;
        build_ods(&mut builder, &content, cancel)?;
        crate::registry::finish(builder, limits, cancel)
    }
}

/// The ODP (OpenDocument Presentation) extractor.
pub(crate) struct OdpExtractor;

impl Extractor for OdpExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Odp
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
        let mut builder = Builder::new(DocumentFormat::Odp, limits.max_chars);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        builder.set_bytes_read(bytes);
        let mut archive = zip_support::open(input.path, DocumentFormat::Odp, limits)?;
        zip_support::refuse_encrypted_odf(&mut archive, DocumentFormat::Odp, limits)?;
        // Detection already chose this format, from `mimetype` or, when a
        // re-zipped document lacks it, from the `content.xml` root
        // (SPEC-0008 §5.1); the body parser still checks that root.
        let content =
            zip_support::read_entry(&mut archive, "content.xml", DocumentFormat::Odp, limits)?;
        build_odp(&mut builder, &content, cancel)?;
        crate::registry::finish(builder, limits, cancel)
    }
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

/// Append paragraph character data with ODF white-space processing (ODF 1.2
/// Part 1 §6.1.2): each run of XML white space becomes one space, and no
/// space opens the buffer or doubles one already there.
///
/// The scanner must keep white-space-only text for this: the single space
/// LibreOffice writes between two formatted runs
/// (`<text:span>A</text:span> <text:span>B</text:span>`) is its own text
/// node, and dropping it glued the words together.
pub(super) fn push_odf_text(buffer: &mut String, text: &str) {
    for character in text.chars() {
        if matches!(character, ' ' | '\t' | '\r' | '\n') {
            if !buffer.is_empty() && !buffer.ends_with(' ') {
                buffer.push(' ');
            }
        } else {
            buffer.push(character);
        }
    }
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
    /// Open `text:p`/`text:h` elements: a paragraph can hold another one (a
    /// note body, a text box), and the outer one goes on after it closes.
    paragraph_depth: usize,
    had_paragraph: bool,
}

impl OdsCell {
    fn new(attrs: &str) -> Self {
        Self {
            display_text: String::new(),
            typed_value: cell_typed_value(attrs),
            col_repeat: parse_repeat(attrs, "number-columns-repeated"),
            paragraph_depth: 0,
            had_paragraph: false,
        }
    }

    const fn in_paragraph(&self) -> bool {
        self.paragraph_depth > 0
    }

    fn open_paragraph(&mut self) {
        if self.paragraph_depth == 0 {
            if self.had_paragraph && !self.display_text.is_empty() {
                self.display_text.push(' ');
            }
            self.had_paragraph = true;
        } else {
            push_odf_text(&mut self.display_text, " ");
        }
        self.paragraph_depth = self.paragraph_depth.saturating_add(1);
    }

    fn close_paragraph(&mut self) {
        self.paragraph_depth = self.paragraph_depth.saturating_sub(1);
        if self.paragraph_depth > 0 {
            push_odf_text(&mut self.display_text, " ");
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

    for event in Events::new_preserving_whitespace(xml) {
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
                            current_cell.open_paragraph();
                        }
                    }
                    "s" => {
                        if let Some(current_cell) = cell.as_mut()
                            && current_cell.in_paragraph()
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
                            && current_cell.in_paragraph()
                        {
                            current_cell.display_text.push('\t');
                        }
                    }
                    "line-break" => {
                        if let Some(current_cell) = cell.as_mut()
                            && current_cell.in_paragraph()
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
                            current_cell.close_paragraph();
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
                    && current_cell.in_paragraph()
                {
                    push_odf_text(&mut current_cell.display_text, text.as_ref());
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

fn is_ignored_odp_subtree(name: &str) -> bool {
    matches!(
        local_name(name),
        "annotation"
            | "forms"
            | "automatic-styles"
            | "font-face-decls"
            | "scripts"
            | "master-styles"
            | "styles"
            | "handout-master"
            | "event-listeners"
            | "header-decl"
            | "footer-decl"
            | "date-time-decl"
            | "settings"
            | "par"
            | "seq"
            | "iterate"
    )
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum OdpFrameRole {
    Title,
    Notes,
    Body,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum OdpPageKind {
    Slide,
    Notes,
}

struct OdpNotesBuffer {
    fallback_slide: u32,
    thumbnail_slide: Option<u32>,
    paragraphs: Vec<String>,
}

impl OdpNotesBuffer {
    fn flush(self, builder: &mut Builder) -> Result<(), ExtractError> {
        if self.paragraphs.is_empty() {
            return Ok(());
        }
        let slide = self.thumbnail_slide.unwrap_or(self.fallback_slide).max(1);
        let locator = Some(Locator::Slide {
            slide: i64::from(slide),
        });
        for paragraph in self.paragraphs {
            builder.block(BlockKind::Caption, locator, Some(slide), &paragraph)?;
        }
        Ok(())
    }
}

/// Parse ODP `content.xml` into Appendix B slide blocks.
fn build_odp(builder: &mut Builder, xml: &str, cancel: &CancelToken) -> Result<(), ExtractError> {
    let mut saw_presentation = false;
    let mut in_body = false;
    let mut in_presentation = false;
    let mut ignored_depth = 0usize;

    let mut slide_count = 0u32;
    let mut standalone_notes_count = 0u32;
    let mut current_page: Option<OdpPageKind> = None;
    let mut page_depth = 0usize;
    let mut notes_buffer: Option<OdpNotesBuffer> = None;
    let mut nested_notes_depth = 0usize;

    let mut frame_stack: Vec<OdpFrameRole> = Vec::new();
    let mut list_depth = 0usize;
    let mut cell_depth = 0usize;
    // Open `text:p`/`text:h` elements: a paragraph can hold another one (a
    // note body, a text box), and the outer one goes on after it closes, so
    // the whole nest is one block.
    let mut paragraph_depth = 0usize;
    let mut paragraph_buf = String::new();

    for event in Events::new_preserving_whitespace(xml) {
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
                if is_ignored_odp_subtree(name) {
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
                if name == "office:presentation" || (in_body && local_name(name) == "presentation")
                {
                    saw_presentation = true;
                    if !self_closing {
                        in_presentation = true;
                    }
                    continue;
                }
                if !in_presentation {
                    continue;
                }
                match local_name(name) {
                    "page" => {
                        if page_depth > 0 {
                            if !self_closing {
                                page_depth = page_depth.saturating_add(1);
                            }
                            continue;
                        }
                        let class = attribute(attrs, "class");
                        if class.is_some_and(|value| {
                            value.eq_ignore_ascii_case("handout")
                                || value.eq_ignore_ascii_case("handout-master")
                        }) {
                            if !self_closing {
                                ignored_depth = 1;
                            }
                            continue;
                        }
                        if class.is_some_and(|value| value.eq_ignore_ascii_case("notes")) {
                            standalone_notes_count = standalone_notes_count.saturating_add(1);
                            if !self_closing {
                                page_depth = 1;
                                current_page = Some(OdpPageKind::Notes);
                                notes_buffer = Some(OdpNotesBuffer {
                                    fallback_slide: standalone_notes_count,
                                    thumbnail_slide: None,
                                    paragraphs: Vec::new(),
                                });
                            }
                            continue;
                        }
                        slide_count = slide_count.saturating_add(1);
                        if !self_closing {
                            page_depth = 1;
                            current_page = Some(OdpPageKind::Slide);
                        }
                    }
                    "notes" if page_depth == 1 && current_page == Some(OdpPageKind::Slide) => {
                        if !self_closing {
                            nested_notes_depth = nested_notes_depth.saturating_add(1);
                            if nested_notes_depth == 1 {
                                notes_buffer = Some(OdpNotesBuffer {
                                    fallback_slide: slide_count.max(1),
                                    thumbnail_slide: None,
                                    paragraphs: Vec::new(),
                                });
                            }
                        }
                    }
                    "page-thumbnail" => {
                        if let Some(notes) = notes_buffer.as_mut()
                            && let Some(number) = attribute(attrs, "page-number")
                                .and_then(|value| value.parse::<u32>().ok())
                                .filter(|value| *value > 0)
                        {
                            notes.thumbnail_slide = Some(number);
                        }
                    }
                    "frame" if page_depth == 1 => {
                        if !self_closing {
                            let role = match attribute(attrs, "class") {
                                Some(value) if value.eq_ignore_ascii_case("title") => {
                                    OdpFrameRole::Title
                                }
                                Some(value) if value.eq_ignore_ascii_case("notes") => {
                                    OdpFrameRole::Notes
                                }
                                _ => OdpFrameRole::Body,
                            };
                            frame_stack.push(role);
                        }
                    }
                    "list" if page_depth == 1 => {
                        if !self_closing {
                            list_depth = list_depth.saturating_add(1);
                        }
                    }
                    "table-cell" if page_depth == 1 => {
                        if !self_closing {
                            cell_depth = cell_depth.saturating_add(1);
                        }
                    }
                    "p" | "h" if page_depth == 1 => {
                        if !self_closing {
                            if paragraph_depth == 0 {
                                paragraph_buf.clear();
                            } else {
                                push_odf_text(&mut paragraph_buf, " ");
                            }
                            paragraph_depth = paragraph_depth.saturating_add(1);
                        }
                    }
                    "s" if paragraph_depth > 0 => {
                        let count = attribute(attrs, "c")
                            .and_then(|value| value.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 64);
                        for _ in 0..count {
                            paragraph_buf.push(' ');
                        }
                    }
                    "tab" if paragraph_depth > 0 => paragraph_buf.push('\t'),
                    "line-break" if paragraph_depth > 0 => paragraph_buf.push(' '),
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
                if name == "office:presentation"
                    || (in_presentation && local_name(name) == "presentation")
                {
                    in_presentation = false;
                    continue;
                }
                if !in_presentation {
                    continue;
                }
                match local_name(name) {
                    "p" | "h" if paragraph_depth > 0 => {
                        paragraph_depth = paragraph_depth.saturating_sub(1);
                        if paragraph_depth > 0 {
                            // A nested paragraph closed; the outer one goes on.
                            push_odf_text(&mut paragraph_buf, " ");
                            continue;
                        }
                        let text = paragraph_buf.trim();
                        if !text.is_empty() {
                            if let Some(notes) = notes_buffer.as_mut() {
                                notes.paragraphs.push(text.to_string());
                            } else if current_page == Some(OdpPageKind::Slide) {
                                let slide = slide_count.max(1);
                                let locator = Some(Locator::Slide {
                                    slide: i64::from(slide),
                                });
                                let kind = if frame_stack.contains(&OdpFrameRole::Notes) {
                                    BlockKind::Caption
                                } else if cell_depth > 0 {
                                    BlockKind::TableCell
                                } else if list_depth > 0 {
                                    BlockKind::ListItem
                                } else if frame_stack.contains(&OdpFrameRole::Title) {
                                    BlockKind::SlideTitle
                                } else {
                                    BlockKind::SlideBody
                                };
                                builder.block(kind, locator, Some(slide), text)?;
                            }
                        }
                        paragraph_buf.clear();
                    }
                    "table-cell" if page_depth == 1 => {
                        cell_depth = cell_depth.saturating_sub(1);
                    }
                    "list" if page_depth == 1 => {
                        list_depth = list_depth.saturating_sub(1);
                    }
                    "frame" if page_depth == 1 => {
                        frame_stack.pop();
                    }
                    "notes" if nested_notes_depth > 0 => {
                        nested_notes_depth = nested_notes_depth.saturating_sub(1);
                        if nested_notes_depth == 0
                            && let Some(notes) = notes_buffer.take()
                        {
                            notes.flush(builder)?;
                        }
                    }
                    "page" if page_depth > 0 => {
                        page_depth = page_depth.saturating_sub(1);
                        if page_depth == 0 {
                            if let Some(notes) = notes_buffer.take() {
                                notes.flush(builder)?;
                            }
                            current_page = None;
                            nested_notes_depth = 0;
                            frame_stack.clear();
                            list_depth = 0;
                            cell_depth = 0;
                            paragraph_depth = 0;
                            paragraph_buf.clear();
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(text) => {
                if ignored_depth == 0 && paragraph_depth > 0 {
                    push_odf_text(&mut paragraph_buf, text.as_ref());
                }
            }
        }
    }

    if let Some(notes) = notes_buffer.take() {
        notes.flush(builder)?;
    }
    if !saw_presentation {
        return Err(malformed(DocumentFormat::Odp, ParseStage::Parse));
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

    fn extract_odp(path: &Path, cancel: &CancelToken) -> Result<ExtractedDocument, ExtractError> {
        let limits = ExtractLimits::for_format(DocumentFormat::Odp);
        let input = ExtractInput {
            path,
            format: DocumentFormat::Odp,
            class: FileClass::Document,
        };
        OdpExtractor.extract(&input, &limits, cancel)
    }

    fn odp_zip(scratch: &Scratch, name: &str, content_xml: &str) -> PathBuf {
        scratch.zip(
            name,
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.presentation",
                ),
                ("content.xml", content_xml.as_bytes()),
            ],
        )
    }

    // SPEC-0008-R2 v0.21: draw:page elements become 1-based slides with
    // SlideTitle, SlideBody, and ListItem blocks.
    #[test]
    fn odp_pages_become_slides_with_title_and_body() {
        let scratch = Scratch::new("odp-slides");
        let xml = r#"<office:document-content><office:body><office:presentation>
            <draw:page draw:name="page1">
                <draw:frame presentation:class="title"><draw:text-box>
                    <text:p>Quarterly Review</text:p>
                </draw:text-box></draw:frame>
                <draw:frame presentation:class="outline"><draw:text-box>
                    <text:p>Executive summary paragraph.</text:p>
                    <text:list><text:list-item><text:p>First milestone</text:p></text:list-item></text:list>
                </draw:text-box></draw:frame>
            </draw:page>
            <draw:page draw:name="page2">
                <draw:frame presentation:class="title"><draw:text-box>
                    <text:p>Next Steps</text:p>
                </draw:text-box></draw:frame>
                <draw:frame><draw:text-box>
                    <text:p>Ship ODF support.</text:p>
                </draw:text-box></draw:frame>
            </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let path = odp_zip(&scratch, "review.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("odp extracted");

        assert_eq!(doc.format, DocumentFormat::Odp);
        assert_eq!(doc.blocks.len(), 5);
        assert_eq!(doc.blocks[0].kind, BlockKind::SlideTitle);
        assert_eq!(doc.blocks[0].locator, Some(Locator::Slide { slide: 1 }));
        assert_eq!(doc.blocks[1].kind, BlockKind::SlideBody);
        assert_eq!(doc.blocks[1].locator, Some(Locator::Slide { slide: 1 }));
        assert_eq!(doc.blocks[2].kind, BlockKind::ListItem);
        assert_eq!(doc.blocks[2].locator, Some(Locator::Slide { slide: 1 }));
        assert_eq!(doc.blocks[3].kind, BlockKind::SlideTitle);
        assert_eq!(doc.blocks[3].locator, Some(Locator::Slide { slide: 2 }));
        assert_eq!(doc.blocks[4].kind, BlockKind::SlideBody);
        assert_eq!(doc.blocks[4].locator, Some(Locator::Slide { slide: 2 }));
    }

    // SPEC-0008 §5.2 v0.21: speaker notes become Caption blocks attached to the
    // slide named by draw:page-thumbnail.
    #[test]
    fn odp_notes_become_captions_on_the_referenced_slide() {
        let scratch = Scratch::new("odp-notes");
        let xml = r#"<office:document-content><office:body><office:presentation>
            <draw:page draw:name="page1">
                <draw:frame presentation:class="title"><draw:text-box><text:p>Slide One</text:p></draw:text-box></draw:frame>
                <presentation:notes>
                    <draw:page-thumbnail draw:page-number="1"/>
                    <draw:frame presentation:class="notes"><draw:text-box>
                        <text:p>Nested note for slide one.</text:p>
                    </draw:text-box></draw:frame>
                </presentation:notes>
            </draw:page>
            <draw:page draw:name="page2">
                <draw:frame presentation:class="title"><draw:text-box><text:p>Slide Two</text:p></draw:text-box></draw:frame>
            </draw:page>
            <draw:page presentation:class="notes">
                <draw:page-thumbnail draw:page-number="2"/>
                <draw:frame presentation:class="notes"><draw:text-box>
                    <text:p>Standalone note for slide two.</text:p>
                </draw:text-box></draw:frame>
            </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let path = odp_zip(&scratch, "notes.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("odp extracted");

        let captions: Vec<&seeky_core::Block> = doc
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Caption)
            .collect();
        assert_eq!(captions.len(), 2);
        assert_eq!(captions[0].locator, Some(Locator::Slide { slide: 1 }));
        assert_eq!(captions[1].locator, Some(Locator::Slide { slide: 2 }));
        assert!(doc.text.contains("Nested note for slide one."));
        assert!(doc.text.contains("Standalone note for slide two."));
    }

    // SPEC-0008 §5.2 v0.21: notes without draw:page-thumbnail fall back to the
    // notes page's ordinal.
    #[test]
    fn odp_notes_fall_back_to_page_ordinal_without_a_thumbnail() {
        let scratch = Scratch::new("odp-notes-ordinal");
        let xml = r#"<office:document-content><office:body><office:presentation>
            <draw:page draw:name="page1">
                <draw:frame presentation:class="title"><draw:text-box><text:p>Slide One</text:p></draw:text-box></draw:frame>
            </draw:page>
            <draw:page draw:name="page2">
                <draw:frame presentation:class="title"><draw:text-box><text:p>Slide Two</text:p></draw:text-box></draw:frame>
            </draw:page>
            <draw:page presentation:class="notes">
                <draw:frame presentation:class="notes"><draw:text-box><text:p>First ordinal note</text:p></draw:text-box></draw:frame>
            </draw:page>
            <draw:page presentation:class="notes">
                <draw:frame presentation:class="notes"><draw:text-box><text:p>Second ordinal note</text:p></draw:text-box></draw:frame>
            </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let path = odp_zip(&scratch, "ordinal.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("odp extracted");

        let captions: Vec<&seeky_core::Block> = doc
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Caption)
            .collect();
        assert_eq!(captions.len(), 2);
        assert_eq!(captions[0].locator, Some(Locator::Slide { slide: 1 }));
        assert_eq!(captions[1].locator, Some(Locator::Slide { slide: 2 }));
    }

    // SPEC-0008-R2 v0.21: inline table cells on a slide emit TableCell blocks
    // carrying the slide locator.
    #[test]
    fn odp_inline_table_cells_are_table_cells() {
        let scratch = Scratch::new("odp-table");
        let xml = r#"<office:document-content><office:body><office:presentation>
            <draw:page draw:name="page1">
                <draw:frame>
                    <table:table>
                        <table:table-row>
                            <table:table-cell><text:p>Metric</text:p></table:table-cell>
                            <table:table-cell><text:p>Value</text:p></table:table-cell>
                        </table:table-row>
                        <table:table-row>
                            <table:table-cell><text:p>Latency</text:p></table:table-cell>
                            <table:table-cell><text:p>12 ms</text:p></table:table-cell>
                        </table:table-row>
                    </table:table>
                </draw:frame>
            </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let path = odp_zip(&scratch, "table.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("odp extracted");

        assert_eq!(doc.blocks.len(), 4);
        for block in &doc.blocks {
            assert_eq!(block.kind, BlockKind::TableCell);
            assert_eq!(block.locator, Some(Locator::Slide { slide: 1 }));
        }
        assert!(doc.text.contains("Latency"));
        assert!(doc.text.contains("12 ms"));
    }

    // SPEC-0008 §5.2 v0.21: handout pages are skipped and do not shift slide
    // numbering.
    #[test]
    fn odp_handout_page_is_skipped() {
        let scratch = Scratch::new("odp-handout");
        let xml = r#"<office:document-content><office:body><office:presentation>
            <draw:page presentation:class="handout">
                <draw:frame><draw:text-box><text:p>Handout header text</text:p></draw:text-box></draw:frame>
            </draw:page>
            <presentation:handout-master>
                <draw:frame><draw:text-box><text:p>Master handout boilerplate</text:p></draw:text-box></draw:frame>
            </presentation:handout-master>
            <draw:page draw:name="page1">
                <draw:frame presentation:class="title"><draw:text-box><text:p>Real Slide</text:p></draw:text-box></draw:frame>
            </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let path = odp_zip(&scratch, "handout.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("odp extracted");

        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].kind, BlockKind::SlideTitle);
        assert_eq!(doc.blocks[0].locator, Some(Locator::Slide { slide: 1 }));
        assert!(!doc.text.contains("Handout header text"));
        assert!(!doc.text.contains("Master handout boilerplate"));
    }

    // SPEC-0008-R8 / plan D4: a textless ODP deck returns Empty (mirroring PPTX),
    // not ImageOnly.
    #[test]
    fn odp_textless_deck_is_empty_not_image_only() {
        let scratch = Scratch::new("odp-empty");
        let xml = r#"<office:document-content><office:body><office:presentation>
            <draw:page draw:name="page1">
                <draw:frame draw:style-name="gr1"><draw:image xlink:href="Pictures/slide1.png"/></draw:frame>
            </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let path = odp_zip(&scratch, "images.odp", xml);
        assert_eq!(
            extract_odp(&path, &CancelToken::new()).expect_err("empty"),
            ExtractError::Empty
        );
    }

    // SPEC-0008-R4 v0.21: an ODP archive missing content.xml fails atomically.
    #[test]
    fn odp_missing_content_xml_is_malformed_atomically() {
        let scratch = Scratch::new("odp-no-content");
        let path = scratch.zip(
            "broken.odp",
            &[(
                "mimetype",
                b"application/vnd.oasis.opendocument.presentation",
            )],
        );
        assert_eq!(
            extract_odp(&path, &CancelToken::new()).expect_err("malformed"),
            ExtractError::Malformed {
                format: DocumentFormat::Odp,
                stage: ParseStage::Open,
            }
        );
    }

    // SPEC-0008 §5.2 v0.21: style, layout, and master-page attributes never
    // leak into extracted slide text.
    #[test]
    fn odp_frames_never_leak_style_or_layout_attributes() {
        let scratch = Scratch::new("odp-no-leak");
        let xml = r#"<office:document-content>
            <office:automatic-styles>
                <style:style style:name="dp1"><style:text-properties fo:font-family="SentinelFont"/></style:style>
            </office:automatic-styles>
            <office:body><office:presentation>
                <draw:page draw:name="SentinelPageName" draw:master-page-name="SentinelMaster" presentation:presentation-page-layout-name="AL1T0">
                    <draw:frame draw:style-name="SentinelStyle" presentation:style-name="SentinelPresStyle" draw:layer="layout" svg:x="1.5cm" svg:y="2.5cm" presentation:class="title">
                        <draw:text-box>
                            <text:p text:style-name="P1">Clean Slide Title</text:p>
                        </draw:text-box>
                    </draw:frame>
                </draw:page>
            </office:presentation></office:body>
        </office:document-content>"#;
        let path = odp_zip(&scratch, "clean.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("odp extracted");

        assert_eq!(doc.text, "Clean Slide Title");
        for leaked in [
            "SentinelFont",
            "SentinelPageName",
            "SentinelMaster",
            "AL1T0",
            "SentinelStyle",
            "SentinelPresStyle",
            "1.5cm",
            "P1",
        ] {
            assert!(
                !doc.text.contains(leaked),
                "leaked {leaked} into {:?}",
                doc.text
            );
        }
    }

    // Regression: the space LibreOffice writes between two formatted runs is a
    // white-space-only text node; dropping it indexed "QuarterlyRevenue", so a
    // search for "revenue" missed the cell. Runs of white space collapse to one
    // space (ODF 1.2 Part 1 §6.1.2).
    #[test]
    fn ods_keeps_the_space_between_formatted_runs() {
        let scratch = Scratch::new("ods-run-spaces");
        let xml = concat!(
            "<office:document-content><office:body><office:spreadsheet>",
            r#"<table:table table:name="S"><table:table-row>"#,
            "<table:table-cell><text:p><text:span>Quarterly</text:span> ",
            r#"<text:span text:style-name="T1">Revenue</text:span></text:p></table:table-cell>"#,
            "<table:table-cell><text:p>Line\n   wrapped</text:p></table:table-cell>",
            "</table:table-row></table:table>",
            "</office:spreadsheet></office:body></office:document-content>"
        );
        let path = ods_zip(&scratch, "runs.ods", xml);
        let doc = extract_ods(&path, &CancelToken::new()).expect("extracted");
        assert!(
            doc.text.contains("Quarterly Revenue"),
            "text={:?}",
            doc.text
        );
        assert!(doc.text.contains("Line wrapped"), "text={:?}", doc.text);
    }

    // Regression: as for ODS, the space between formatted runs and links on a
    // slide is kept.
    #[test]
    fn odp_keeps_the_space_between_formatted_runs() {
        let scratch = Scratch::new("odp-run-spaces");
        let xml = concat!(
            "<office:document-content><office:body><office:presentation>",
            "<draw:page><draw:frame><draw:text-box><text:p>",
            "<text:span>Quarterly</text:span> <text:span>Revenue</text:span> ",
            r#"<text:a xlink:href="https://example.invalid">Report</text:a>"#,
            "</text:p></draw:text-box></draw:frame></draw:page>",
            "</office:presentation></office:body></office:document-content>"
        );
        let path = odp_zip(&scratch, "runs.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("extracted");
        assert_eq!(doc.text, "Quarterly Revenue Report");
    }

    // Regression: a paragraph that holds another one (a footnote body) used to
    // lose its own text: the inner paragraph cleared the buffer, and its end
    // closed the outer one. The whole nest is now one block.
    #[test]
    fn odp_paragraph_with_a_nested_paragraph_keeps_all_its_text() {
        let scratch = Scratch::new("odp-nested-p");
        let xml = concat!(
            "<office:document-content><office:body><office:presentation>",
            "<draw:page><draw:frame><draw:text-box><text:p>Before the note",
            "<text:note><text:note-body><text:p>Footnote text</text:p></text:note-body></text:note>",
            "after the note.</text:p><text:p>Next paragraph</text:p>",
            "</draw:text-box></draw:frame></draw:page>",
            "</office:presentation></office:body></office:document-content>"
        );
        let path = odp_zip(&scratch, "nested.odp", xml);
        let doc = extract_odp(&path, &CancelToken::new()).expect("extracted");
        assert_eq!(doc.blocks.len(), 2, "blocks={:?}", doc.blocks);
        assert_eq!(
            doc.text,
            "Before the note Footnote text after the note.\nNext paragraph"
        );
    }

    // Regression: the same nest inside a spreadsheet cell keeps the text after
    // the inner paragraph.
    #[test]
    fn ods_cell_with_a_nested_paragraph_keeps_all_its_text() {
        let scratch = Scratch::new("ods-nested-p");
        let xml = concat!(
            "<office:document-content><office:body><office:spreadsheet>",
            r#"<table:table table:name="S"><table:table-row><table:table-cell>"#,
            "<text:p>Before the note",
            "<text:note><text:note-body><text:p>Footnote text</text:p></text:note-body></text:note>",
            "after the note.</text:p>",
            "</table:table-cell></table:table-row></table:table>",
            "</office:spreadsheet></office:body></office:document-content>"
        );
        let path = ods_zip(&scratch, "nested.ods", xml);
        let doc = extract_ods(&path, &CancelToken::new()).expect("extracted");
        assert!(
            doc.text
                .contains("Before the note Footnote text after the note."),
            "text={:?}",
            doc.text
        );
    }
}
