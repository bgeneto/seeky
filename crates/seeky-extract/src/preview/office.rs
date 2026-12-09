//! Bounded, zero-new-dependency structured preview extractors for Office and
//! OpenDocument files (`.docx`, `.odt`, `.xlsx`, `.xls`, `.ods`, `.pptx`,
//! `.odp`) (SPEC-0002-R68, ADR-0089).
//!
//! Safety guarantees:
//! - ZIP-based containers pass through [`crate::zip_support::open`] to defeat
//!   zip bombs before any entry is decompressed.
//! - File sizes, XML entry sizes, blocks, rows, columns, slides, and embedded
//!   images are strictly capped.
//! - Embedded images and slide thumbnails allow raster formats only (PNG, JPEG,
//!   GIF, WebP, BMP) verified by both extension and magic bytes — SVG is never
//!   inlined.
//! - Never panics on malformed, truncated, or encrypted containers; returns
//!   `None` cleanly.

use crate::preview::html::encode_base64;
use crate::xml::{Event, Events, attribute, local_name};
use crate::zip_support;
use calamine::{Reader, open_workbook_auto};
use seeky_core::{
    DocumentFormat, ExtractLimits, OfficeDocBlock, OfficeSheet, OfficeSheetRow, OfficeSlide,
    OfficeSlideItem, OfficeTextRun, PreviewOffice,
};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

/// Maximum input file size accepted for Office/ODF preview (64 MiB).
pub const MAX_OFFICE_PREVIEW_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum uncompressed bytes allowed for a single XML entry inside a ZIP (16 MiB).
const MAX_XML_ENTRY_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum total uncompressed bytes across a ZIP archive (32 MiB; `zip_support`
/// divides `max_memory_bytes` by 4).
const ZIP_MEMORY_BUDGET_BYTES: u64 = 128 * 1024 * 1024;

/// Document caps (`.docx`, `.odt`).
const MAX_DOC_BLOCKS: usize = 400;
const MAX_DOC_TEXT_BYTES: usize = 128 * 1024;
const MAX_DOC_TABLE_ROWS: usize = 100;
const MAX_DOC_TABLE_COLS: usize = 32;
const MAX_CELL_CHARS: usize = 512;

/// Embedded raster image caps (`.docx`, `.odt`).
const MAX_EMBEDDED_IMAGE_BYTES: usize = 256 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 1024 * 1024;

/// Spreadsheet caps (`.xlsx`, `.xls`, `.ods`).
const MAX_SHEETS: usize = 16;
const MAX_ROWS_PER_SHEET: usize = 200;
const MAX_COLS_PER_SHEET: usize = 32;
/// Hard ceiling on materialized repeated non-empty ODS rows per `<table:table-row>`.
const MAX_ODS_NON_EMPTY_ROW_REPEAT: u32 = 2_000;

/// Presentation caps (`.pptx`, `.odp`).
const MAX_SLIDES: usize = 100;
const MAX_SLIDE_ITEMS: usize = 64;
const MAX_SLIDE_TEXT_BYTES: usize = 128 * 1024;
const MAX_SLIDE_TABLE_ROWS: usize = 32;
const MAX_SLIDE_TABLE_COLS: usize = 16;
const MAX_THUMBNAIL_BYTES: usize = 256 * 1024;

/// Extract a bounded structured preview for a supported Office/ODF file
/// dispatched by lowercase file extension (`docx`, `odt`, `xlsx`, `xls`,
/// `ods`, `pptx`, `odp`).
///
/// - `sheet_hint`: 1-based worksheet index hint for spreadsheets.
/// - `row_hint`: 1-based row number hint for spreadsheets (row 1 = header).
/// - `slide_hint`: 1-based slide number hint for presentations.
#[must_use]
pub fn read_office_preview(
    path: &Path,
    sheet_hint: Option<u32>,
    row_hint: Option<u32>,
    slide_hint: Option<u32>,
) -> Option<PreviewOffice> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)?;
    let bytes_read = std::fs::metadata(path).ok()?.len();
    if bytes_read == 0 || bytes_read > MAX_OFFICE_PREVIEW_FILE_BYTES {
        return None;
    }

    match ext.as_str() {
        "docx" => read_docx_preview(path, bytes_read),
        "odt" => read_odt_preview(path, bytes_read),
        "xlsx" => read_excel_preview(path, bytes_read, true, sheet_hint, row_hint),
        "xls" => read_excel_preview(path, bytes_read, false, sheet_hint, row_hint),
        "ods" => read_ods_preview(path, bytes_read, sheet_hint, row_hint),
        "pptx" => read_pptx_preview(path, bytes_read, slide_hint),
        "odp" => read_odp_preview(path, bytes_read, slide_hint),
        _ => None,
    }
}

fn office_zip_limits() -> ExtractLimits {
    ExtractLimits {
        max_input_bytes: MAX_XML_ENTRY_BYTES,
        max_memory_bytes: ZIP_MEMORY_BUDGET_BYTES,
        ..ExtractLimits::default()
    }
}

fn open_safe_zip(path: &Path, format_tag: DocumentFormat) -> Option<ZipArchive<File>> {
    let limits = office_zip_limits();
    zip_support::open(path, format_tag, &limits).ok()
}

fn read_zip_xml(
    archive: &mut ZipArchive<File>,
    entry_name: &str,
    format_tag: DocumentFormat,
) -> Option<String> {
    let limits = office_zip_limits();
    zip_support::read_entry(archive, entry_name, format_tag, &limits).ok()
}

fn read_zip_bytes_within_limit(
    archive: &mut ZipArchive<File>,
    entry_name: &str,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(entry_name).ok()?;
    if entry.size() > max_bytes as u64 {
        return None;
    }
    let capacity = usize::try_from(entry.size()).unwrap_or(0).min(max_bytes);
    let mut bytes = Vec::with_capacity(capacity);
    entry
        .by_ref()
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || bytes.len() > max_bytes {
        return None;
    }
    Some(bytes)
}

/// Returns a safe raster MIME type only when BOTH the entry extension and its
/// magic header match a permitted raster format (PNG, JPEG, GIF, WebP, BMP).
/// SVG, XML, EMF, WMF, and unknown payloads are strictly rejected.
fn safe_raster_mime(entry_name: &str, bytes: &[u8]) -> Option<&'static str> {
    let ext = entry_name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())?;
    let expected = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => return None,
    };
    let trimmed = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(&[][..], |idx| &bytes[idx..]);
    if trimmed.starts_with(b"<") || trimmed.starts_with(b"<?xml") {
        return None;
    }
    let valid_magic = match expected {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "image/bmp" => bytes.starts_with(b"BM"),
        _ => false,
    };
    valid_magic.then_some(expected)
}

/// Checks if an ODF container's manifest declares encryption.
fn odf_is_encrypted(archive: &mut ZipArchive<File>) -> bool {
    let Some(manifest) = read_zip_xml(archive, "META-INF/manifest.xml", DocumentFormat::Odt) else {
        return false;
    };
    manifest.contains("encryption-data")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn push_merged_run(
    runs: &mut Vec<OfficeTextRun>,
    text: &str,
    bold: bool,
    italic: bool,
    code: bool,
) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.bold == bold
        && last.italic == italic
        && last.code == code
    {
        last.text.push_str(text);
        return;
    }
    runs.push(OfficeTextRun {
        text: text.to_string(),
        bold,
        italic,
        code,
    });
}

fn trim_runs(runs: &mut Vec<OfficeTextRun>) -> bool {
    while let Some(first) = runs.first_mut() {
        let trimmed = first.text.trim_start();
        if trimmed.is_empty() {
            runs.remove(0);
        } else {
            if trimmed.len() != first.text.len() {
                first.text = trimmed.to_string();
            }
            break;
        }
    }
    while let Some(last) = runs.last_mut() {
        let trimmed = last.text.trim_end();
        if trimmed.is_empty() {
            runs.pop();
        } else {
            if trimmed.len() != last.text.len() {
                last.text = trimmed.to_string();
            }
            break;
        }
    }
    !runs.is_empty()
}

fn runs_text_len(runs: &[OfficeTextRun]) -> usize {
    runs.iter().map(|run| run.text.len()).sum()
}

fn runs_plain_text(runs: &[OfficeTextRun]) -> String {
    let mut out = String::new();
    for run in runs {
        out.push_str(&run.text);
    }
    out
}

fn is_monospace_font(font: &str) -> bool {
    let lowered = font.to_ascii_lowercase();
    lowered.contains("mono")
        || lowered.contains("courier")
        || lowered.contains("consolas")
        || lowered.contains("menlo")
        || lowered.contains("monaco")
        || lowered.contains("fira code")
        || lowered.contains("jetbrains")
        || lowered.contains("source code")
        || lowered.contains("cascadia")
        || lowered.contains("inconsolata")
        || lowered.contains("fixedsys")
}

fn is_code_style(style: &str) -> bool {
    let lowered = style.to_ascii_lowercase();
    lowered.contains("code") || lowered.contains("source") || lowered.contains("verbatim")
}

fn docx_heading_level(style: &str) -> Option<u8> {
    let lowered = style.to_ascii_lowercase();
    if lowered == "title" {
        return Some(1);
    }
    if lowered.starts_with("subtitle") {
        return Some(2);
    }
    if !lowered.starts_with("heading") && !lowered.starts_with("titulo") {
        return None;
    }
    let digits: String = lowered
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    Some(digits.parse::<u8>().unwrap_or(1).clamp(1, 6))
}

fn xml_bool_enabled(attrs: &str) -> bool {
    match attribute(attrs, "val") {
        Some(val) => {
            let lowered = val.trim().to_ascii_lowercase();
            !matches!(lowered.as_str(), "0" | "false" | "off" | "none")
        }
        None => true,
    }
}

/// Resolve a relative OPC relationship target (e.g. `media/image1.png` relative
/// to `word/`) safely inside the ZIP archive, rejecting path traversal.
fn resolve_opc_target(base_dir: &str, target: &str) -> Option<String> {
    let trimmed = target.trim().replace('\\', "/");
    if trimmed.is_empty()
        || trimmed.contains("://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with('#')
    {
        return None;
    }
    let combined = if let Some(abs) = trimmed.strip_prefix('/') {
        abs.to_string()
    } else if base_dir.is_empty() {
        trimmed
    } else {
        format!("{base_dir}/{trimmed}")
    };
    let mut stack: Vec<&str> = Vec::new();
    for segment in combined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            part => stack.push(part),
        }
    }
    if stack.is_empty() {
        return None;
    }
    Some(stack.join("/"))
}

fn parse_opc_rels(xml: &str, base_dir: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for event in Events::new(xml) {
        if let Event::Start { name, attrs, .. } = event
            && local_name(name) == "Relationship"
            && let (Some(id), Some(target)) = (attribute(attrs, "Id"), attribute(attrs, "Target"))
        {
            if let Some(mode) = attribute(attrs, "TargetMode")
                && mode.eq_ignore_ascii_case("external")
            {
                continue;
            }
            if let Some(resolved) = resolve_opc_target(base_dir, target) {
                map.insert(id.to_string(), resolved);
            }
        }
    }
    map
}

fn parse_docx_numbering(xml: &str) -> HashMap<String, bool> {
    let mut abstract_ordered: HashMap<String, bool> = HashMap::new();
    let mut num_to_abstract: HashMap<String, String> = HashMap::new();
    let mut current_abstract: Option<String> = None;
    let mut current_num: Option<String> = None;

    for event in Events::new(xml) {
        match event {
            Event::Start { name, attrs, .. } => match local_name(name) {
                "abstractNum" => {
                    current_abstract = attribute(attrs, "abstractNumId").map(str::to_string);
                }
                "numFmt" => {
                    if let (Some(aid), Some(val)) =
                        (current_abstract.as_ref(), attribute(attrs, "val"))
                    {
                        let ordered = !val.eq_ignore_ascii_case("bullet")
                            && !val.eq_ignore_ascii_case("none");
                        abstract_ordered.entry(aid.clone()).or_insert(ordered);
                    }
                }
                "num" => {
                    current_num = attribute(attrs, "numId").map(str::to_string);
                }
                "abstractNumId" => {
                    if let (Some(nid), Some(val)) = (current_num.as_ref(), attribute(attrs, "val"))
                    {
                        num_to_abstract.insert(nid.clone(), val.to_string());
                    }
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "abstractNum" => current_abstract = None,
                "num" => current_num = None,
                _ => {}
            },
            Event::Text(_) => {}
        }
    }

    let mut result = HashMap::new();
    for (num_id, abs_id) in num_to_abstract {
        if let Some(&ordered) = abstract_ordered.get(&abs_id) {
            result.insert(num_id, ordered);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// DOCX preview extractor
// ---------------------------------------------------------------------------

struct ImageBudget {
    remaining_bytes: usize,
}

impl ImageBudget {
    fn new() -> Self {
        Self {
            remaining_bytes: MAX_TOTAL_IMAGE_BYTES,
        }
    }

    fn try_load_block(
        &mut self,
        archive: &mut ZipArchive<File>,
        entry_name: &str,
        alt: Option<String>,
    ) -> Option<OfficeDocBlock> {
        let cap = MAX_EMBEDDED_IMAGE_BYTES.min(self.remaining_bytes);
        if cap == 0 {
            return None;
        }
        let bytes = read_zip_bytes_within_limit(archive, entry_name, cap)?;
        let mime = safe_raster_mime(entry_name, &bytes)?;
        self.remaining_bytes = self.remaining_bytes.saturating_sub(bytes.len());
        let data_base64 = encode_base64(&bytes);
        Some(OfficeDocBlock::Image {
            mime: mime.to_string(),
            data_base64,
            alt: alt.filter(|value| !value.trim().is_empty()),
        })
    }
}

struct DocAccumulator {
    blocks: Vec<OfficeDocBlock>,
    text_bytes: usize,
    truncated: bool,
}

impl DocAccumulator {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            text_bytes: 0,
            truncated: false,
        }
    }

    fn is_full(&self) -> bool {
        self.blocks.len() >= MAX_DOC_BLOCKS || self.text_bytes >= MAX_DOC_TEXT_BYTES
    }

    fn push_block(&mut self, block: OfficeDocBlock, added_text_bytes: usize) {
        if self.blocks.len() >= MAX_DOC_BLOCKS {
            self.truncated = true;
            return;
        }
        if added_text_bytes > 0 && self.text_bytes >= MAX_DOC_TEXT_BYTES {
            self.truncated = true;
            return;
        }
        self.text_bytes = self.text_bytes.saturating_add(added_text_bytes);
        if self.text_bytes >= MAX_DOC_TEXT_BYTES {
            self.truncated = true;
        }
        self.blocks.push(block);
    }
}

#[derive(Default)]
struct DocxParagraphState {
    style: Option<String>,
    is_list: bool,
    list_depth: u8,
    num_id: Option<String>,
    runs: Vec<OfficeTextRun>,
    images: Vec<(String, Option<String>)>,
    pending_alt: Option<String>,
}

fn read_docx_preview(path: &Path, bytes_read: u64) -> Option<PreviewOffice> {
    let mut archive = open_safe_zip(path, DocumentFormat::Docx)?;
    let document_xml = read_zip_xml(&mut archive, "word/document.xml", DocumentFormat::Docx)?;
    let rels = read_zip_xml(
        &mut archive,
        "word/_rels/document.xml.rels",
        DocumentFormat::Docx,
    )
    .map(|xml| parse_opc_rels(&xml, "word"))
    .unwrap_or_default();
    let numbering = read_zip_xml(&mut archive, "word/numbering.xml", DocumentFormat::Docx)
        .map(|xml| parse_docx_numbering(&xml))
        .unwrap_or_default();

    let mut acc = DocAccumulator::new();
    let mut image_budget = ImageBudget::new();

    let mut table_depth = 0usize;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut table_truncated_rows = false;
    let mut current_row: Option<Vec<String>> = None;
    let mut current_cell: Option<String> = None;

    let mut para: Option<DocxParagraphState> = None;
    let mut in_run = false;
    let mut in_rpr = false;
    let mut run_bold = false;
    let mut run_italic = false;
    let mut run_code = false;
    let mut in_text = false;
    let mut in_num_pr = false;

    for event in Events::new_preserving_whitespace(&document_xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "tbl" => {
                    table_depth = table_depth.saturating_add(1);
                    if table_depth == 1 {
                        table_rows.clear();
                        table_truncated_rows = false;
                    }
                }
                "tr" if table_depth == 1 => {
                    if table_rows.len() < MAX_DOC_TABLE_ROWS {
                        current_row = Some(Vec::new());
                    } else {
                        table_truncated_rows = true;
                        current_row = None;
                    }
                }
                "tc" if table_depth == 1 => {
                    if let Some(row) = current_row.as_ref()
                        && row.len() < MAX_DOC_TABLE_COLS
                    {
                        current_cell = Some(String::new());
                    } else {
                        current_cell = None;
                    }
                }
                "p" => {
                    if table_depth == 0 {
                        para = Some(DocxParagraphState::default());
                    } else if let Some(cell) = current_cell.as_mut()
                        && !cell.is_empty()
                    {
                        cell.push(' ');
                    }
                }
                "pStyle" => {
                    if let Some(p) = para.as_mut() {
                        p.style = attribute(attrs, "val").map(str::to_string);
                    }
                }
                "numPr" => {
                    if let Some(p) = para.as_mut() {
                        p.is_list = true;
                        if !self_closing {
                            in_num_pr = true;
                        }
                    }
                }
                "ilvl" if in_num_pr => {
                    if let (Some(p), Some(val)) = (para.as_mut(), attribute(attrs, "val"))
                        && let Ok(lvl) = val.parse::<u8>()
                    {
                        p.list_depth = lvl.min(6);
                    }
                }
                "numId" if in_num_pr => {
                    if let (Some(p), Some(val)) = (para.as_mut(), attribute(attrs, "val")) {
                        p.num_id = Some(val.to_string());
                    }
                }
                "r" => {
                    if !self_closing {
                        in_run = true;
                        run_bold = false;
                        run_italic = false;
                        run_code = para
                            .as_ref()
                            .and_then(|p| p.style.as_deref())
                            .is_some_and(is_code_style);
                    }
                }
                "rPr" if in_run && !self_closing => {
                    in_rpr = true;
                }
                "b" if in_rpr => {
                    run_bold = xml_bool_enabled(attrs);
                }
                "i" if in_rpr => {
                    run_italic = xml_bool_enabled(attrs);
                }
                "rStyle" if in_rpr => {
                    if let Some(val) = attribute(attrs, "val")
                        && is_code_style(val)
                    {
                        run_code = true;
                    }
                }
                "rFonts" if in_rpr => {
                    for attr in ["ascii", "hAnsi", "cs"] {
                        if let Some(font) = attribute(attrs, attr)
                            && is_monospace_font(font)
                        {
                            run_code = true;
                            break;
                        }
                    }
                }
                "t" if !self_closing => {
                    in_text = true;
                }
                "tab" => {
                    if table_depth == 0 {
                        if let Some(p) = para.as_mut() {
                            push_merged_run(&mut p.runs, " ", run_bold, run_italic, run_code);
                        }
                    } else if let Some(cell) = current_cell.as_mut() {
                        cell.push(' ');
                    }
                }
                "br" | "cr" => {
                    if table_depth == 0 {
                        if let Some(p) = para.as_mut() {
                            push_merged_run(&mut p.runs, "\n", run_bold, run_italic, run_code);
                        }
                    } else if let Some(cell) = current_cell.as_mut() {
                        cell.push(' ');
                    }
                }
                "docPr" if table_depth == 0 => {
                    if let Some(p) = para.as_mut() {
                        let descr = attribute(attrs, "descr")
                            .or_else(|| attribute(attrs, "title"))
                            .or_else(|| attribute(attrs, "name"));
                        p.pending_alt = descr
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| truncate_chars(s, 200));
                    }
                }
                "blip" if table_depth == 0 => {
                    if let (Some(p), Some(rid)) = (para.as_mut(), attribute(attrs, "embed")) {
                        let alt = p.pending_alt.take();
                        p.images.push((rid.to_string(), alt));
                    }
                }
                "imagedata" if table_depth == 0 => {
                    if let (Some(p), Some(rid)) = (para.as_mut(), attribute(attrs, "id")) {
                        let alt = p.pending_alt.take();
                        p.images.push((rid.to_string(), alt));
                    }
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "t" => in_text = false,
                "rPr" => in_rpr = false,
                "r" => {
                    in_run = false;
                    in_rpr = false;
                }
                "numPr" => in_num_pr = false,
                "p" if table_depth == 0 => {
                    if let Some(mut finished) = para.take() {
                        if trim_runs(&mut finished.runs) {
                            let text_len = runs_text_len(&finished.runs);
                            if let Some(level) = finished
                                .style
                                .as_deref()
                                .and_then(docx_heading_level)
                                .filter(|_| !finished.is_list)
                            {
                                let text = runs_plain_text(&finished.runs);
                                acc.push_block(OfficeDocBlock::Heading { level, text }, text_len);
                            } else if finished.is_list {
                                let ordered = finished
                                    .num_id
                                    .as_deref()
                                    .and_then(|id| numbering.get(id).copied())
                                    .unwrap_or(false);
                                acc.push_block(
                                    OfficeDocBlock::ListItem {
                                        ordered,
                                        depth: finished.list_depth,
                                        runs: finished.runs,
                                    },
                                    text_len,
                                );
                            } else {
                                acc.push_block(
                                    OfficeDocBlock::Paragraph {
                                        runs: finished.runs,
                                    },
                                    text_len,
                                );
                            }
                        }
                        for (rid, alt) in finished.images {
                            if acc.is_full() {
                                acc.truncated = true;
                                break;
                            }
                            if let Some(target) = rels.get(&rid)
                                && let Some(img_block) =
                                    image_budget.try_load_block(&mut archive, target, alt)
                            {
                                acc.push_block(img_block, 0);
                            }
                        }
                    }
                }
                "tc" if table_depth == 1 => {
                    if let (Some(row), Some(cell)) = (current_row.as_mut(), current_cell.take()) {
                        row.push(truncate_chars(cell.trim(), MAX_CELL_CHARS));
                    }
                }
                "tr" if table_depth == 1 => {
                    if let Some(row) = current_row.take()
                        && row.iter().any(|cell| !cell.is_empty())
                    {
                        table_rows.push(row);
                    }
                }
                "tbl" => {
                    if table_depth == 1 && !table_rows.is_empty() {
                        let text_len: usize = table_rows
                            .iter()
                            .flat_map(|row| row.iter())
                            .map(String::len)
                            .sum();
                        let rows = std::mem::take(&mut table_rows);
                        if table_truncated_rows {
                            acc.truncated = true;
                        }
                        acc.push_block(
                            OfficeDocBlock::Table {
                                rows,
                                truncated_rows: table_truncated_rows,
                            },
                            text_len,
                        );
                    }
                    table_depth = table_depth.saturating_sub(1);
                }
                _ => {}
            },
            Event::Text(text) => {
                if !in_text {
                    continue;
                }
                if table_depth == 0 {
                    if let Some(p) = para.as_mut() {
                        push_merged_run(&mut p.runs, text.as_ref(), run_bold, run_italic, run_code);
                    }
                } else if let Some(cell) = current_cell.as_mut()
                    && cell.len() < MAX_CELL_CHARS * 4
                {
                    cell.push_str(text.as_ref());
                }
            }
        }
    }

    if acc.blocks.is_empty() {
        return None;
    }

    Some(PreviewOffice::Document {
        blocks: acc.blocks,
        truncated: acc.truncated,
        bytes_read,
    })
}

// ---------------------------------------------------------------------------
// ODT preview extractor
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct OdfTextStyle {
    bold: bool,
    italic: bool,
    code: bool,
}

impl OdfTextStyle {
    fn merge(self, other: Self) -> Self {
        Self {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            code: self.code || other.code,
        }
    }
}

fn parse_odf_styles(xml: &str) -> (HashMap<String, OdfTextStyle>, HashMap<String, bool>) {
    let mut text_styles: HashMap<String, OdfTextStyle> = HashMap::new();
    let mut list_ordered: HashMap<String, bool> = HashMap::new();
    let mut current_style_name: Option<String> = None;
    let mut current_style = OdfTextStyle::default();
    let mut current_list_style: Option<String> = None;

    for event in Events::new(xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "style" => {
                    let sname = attribute(attrs, "name").map(str::to_string);
                    current_style = OdfTextStyle::default();
                    if let Some(ref n) = sname
                        && is_code_style(n)
                    {
                        current_style.code = true;
                    }
                    if !self_closing {
                        current_style_name = sname;
                    }
                }
                "text-properties" => {
                    if current_style_name.is_some() {
                        if let Some(weight) = attribute(attrs, "font-weight")
                            && (weight.eq_ignore_ascii_case("bold")
                                || weight.parse::<u16>().is_ok_and(|w| w >= 600))
                        {
                            current_style.bold = true;
                        }
                        if let Some(fs) = attribute(attrs, "font-style")
                            && (fs.eq_ignore_ascii_case("italic")
                                || fs.eq_ignore_ascii_case("oblique"))
                        {
                            current_style.italic = true;
                        }
                        for attr in ["font-name", "font-family", "font-pitch"] {
                            if let Some(val) = attribute(attrs, attr)
                                && (val.eq_ignore_ascii_case("fixed") || is_monospace_font(val))
                            {
                                current_style.code = true;
                            }
                        }
                    }
                }
                "list-style" => {
                    if !self_closing {
                        current_list_style = attribute(attrs, "name").map(str::to_string);
                    }
                }
                "list-level-style-number" => {
                    if let Some(ls) = current_list_style.as_ref() {
                        list_ordered.entry(ls.clone()).or_insert(true);
                    }
                }
                "list-level-style-bullet" => {
                    if let Some(ls) = current_list_style.as_ref() {
                        list_ordered.entry(ls.clone()).or_insert(false);
                    }
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "style" => {
                    if let Some(sname) = current_style_name.take()
                        && (current_style.bold || current_style.italic || current_style.code)
                    {
                        text_styles.insert(sname, current_style);
                    }
                }
                "list-style" => {
                    current_list_style = None;
                }
                _ => {}
            },
            Event::Text(_) => {}
        }
    }

    (text_styles, list_ordered)
}

fn read_odt_preview(path: &Path, bytes_read: u64) -> Option<PreviewOffice> {
    let mut archive = open_safe_zip(path, DocumentFormat::Odt)?;
    if odf_is_encrypted(&mut archive) {
        return None;
    }
    let content_xml = read_zip_xml(&mut archive, "content.xml", DocumentFormat::Odt)?;
    let (mut text_styles, mut list_ordered) = parse_odf_styles(&content_xml);
    if let Some(styles_xml) = read_zip_xml(&mut archive, "styles.xml", DocumentFormat::Odt) {
        let (extra_text, extra_list) = parse_odf_styles(&styles_xml);
        for (k, v) in extra_text {
            text_styles.entry(k).or_insert(v);
        }
        for (k, v) in extra_list {
            list_ordered.entry(k).or_insert(v);
        }
    }

    let mut acc = DocAccumulator::new();
    let mut image_budget = ImageBudget::new();

    let mut in_office_text = false;
    let mut list_stack: Vec<bool> = Vec::new();
    let mut table_depth = 0usize;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut table_truncated_rows = false;
    let mut current_row: Option<Vec<String>> = None;
    let mut current_cell: Option<String> = None;
    let mut cell_repeat: usize = 1;

    let mut active_heading_level: Option<u8> = None;
    let mut active_runs: Option<Vec<OfficeTextRun>> = None;
    let mut style_stack: Vec<OdfTextStyle> = Vec::new();
    let mut pending_images: Vec<(String, Option<String>)> = Vec::new();
    let mut in_frame = false;
    let mut frame_href: Option<String> = None;
    let mut frame_alt = String::new();
    let mut in_frame_alt = false;

    for event in Events::new_preserving_whitespace(&content_xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => {
                let local = local_name(name);
                if local == "text" && name.starts_with("office:") {
                    in_office_text = true;
                    continue;
                }
                if !in_office_text {
                    continue;
                }
                match local {
                    "list" if !self_closing => {
                        let ordered = attribute(attrs, "style-name")
                            .and_then(|s| list_ordered.get(s).copied())
                            .or_else(|| list_stack.last().copied())
                            .unwrap_or(false);
                        list_stack.push(ordered);
                    }
                    "table" => {
                        table_depth = table_depth.saturating_add(1);
                        if table_depth == 1 {
                            table_rows.clear();
                            table_truncated_rows = false;
                        }
                    }
                    "table-row" if table_depth == 1 => {
                        if table_rows.len() < MAX_DOC_TABLE_ROWS {
                            current_row = Some(Vec::new());
                        } else {
                            table_truncated_rows = true;
                            current_row = None;
                        }
                    }
                    "table-cell" if table_depth == 1 => {
                        cell_repeat = attribute(attrs, "number-columns-repeated")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, MAX_DOC_TABLE_COLS);
                        if self_closing {
                            if let Some(row) = current_row.as_mut() {
                                let remaining = MAX_DOC_TABLE_COLS.saturating_sub(row.len());
                                for _ in 0..cell_repeat.min(remaining) {
                                    row.push(String::new());
                                }
                            }
                        } else {
                            current_cell = Some(String::new());
                        }
                    }
                    "h" if table_depth == 0 && !self_closing => {
                        let level = attribute(attrs, "outline-level")
                            .and_then(|v| v.parse::<u8>().ok())
                            .unwrap_or(1)
                            .clamp(1, 6);
                        active_heading_level = Some(level);
                        active_runs = Some(Vec::new());
                        style_stack.clear();
                    }
                    "p" if !self_closing => {
                        if table_depth == 0 {
                            let base = attribute(attrs, "style-name")
                                .and_then(|s| text_styles.get(s).copied())
                                .unwrap_or_default();
                            active_heading_level = None;
                            active_runs = Some(Vec::new());
                            style_stack.clear();
                            style_stack.push(base);
                        } else if let Some(cell) = current_cell.as_mut()
                            && !cell.is_empty()
                        {
                            cell.push(' ');
                        }
                    }
                    "span" if !self_closing && active_runs.is_some() => {
                        let parent = style_stack.last().copied().unwrap_or_default();
                        let own = attribute(attrs, "style-name")
                            .and_then(|s| text_styles.get(s).copied())
                            .unwrap_or_default();
                        style_stack.push(parent.merge(own));
                    }
                    "s" => {
                        let count = attribute(attrs, "c")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 32);
                        let spaces = " ".repeat(count);
                        if table_depth == 0 {
                            if let Some(runs) = active_runs.as_mut() {
                                let style = style_stack.last().copied().unwrap_or_default();
                                push_merged_run(
                                    runs,
                                    &spaces,
                                    style.bold,
                                    style.italic,
                                    style.code,
                                );
                            }
                        } else if let Some(cell) = current_cell.as_mut() {
                            cell.push_str(&spaces);
                        }
                    }
                    "tab" => {
                        if table_depth == 0 {
                            if let Some(runs) = active_runs.as_mut() {
                                let style = style_stack.last().copied().unwrap_or_default();
                                push_merged_run(runs, " ", style.bold, style.italic, style.code);
                            }
                        } else if let Some(cell) = current_cell.as_mut() {
                            cell.push(' ');
                        }
                    }
                    "line-break" => {
                        if table_depth == 0 {
                            if let Some(runs) = active_runs.as_mut() {
                                let style = style_stack.last().copied().unwrap_or_default();
                                push_merged_run(runs, "\n", style.bold, style.italic, style.code);
                            }
                        } else if let Some(cell) = current_cell.as_mut() {
                            cell.push(' ');
                        }
                    }
                    "frame" if table_depth == 0 && !self_closing => {
                        in_frame = true;
                        frame_href = None;
                        frame_alt.clear();
                        in_frame_alt = false;
                    }
                    "image" if in_frame => {
                        if let Some(href) = attribute(attrs, "href")
                            && let Some(resolved) = resolve_opc_target("", href)
                        {
                            frame_href = Some(resolved);
                        }
                    }
                    "title" | "desc" if in_frame && !self_closing => {
                        in_frame_alt = true;
                    }
                    _ => {}
                }
            }
            Event::End { name } => {
                let local = local_name(name);
                if local == "text" && name.starts_with("office:") {
                    in_office_text = false;
                    continue;
                }
                if !in_office_text {
                    continue;
                }
                match local {
                    "list" => {
                        list_stack.pop();
                    }
                    "span" => {
                        if style_stack.len() > 1 {
                            style_stack.pop();
                        }
                    }
                    "title" | "desc" if in_frame => {
                        in_frame_alt = false;
                    }
                    "frame" if in_frame => {
                        in_frame = false;
                        in_frame_alt = false;
                        if let Some(href) = frame_href.take() {
                            let alt = (!frame_alt.trim().is_empty())
                                .then(|| truncate_chars(frame_alt.trim(), 200));
                            if active_runs.is_some() {
                                pending_images.push((href, alt));
                            } else if !acc.is_full() {
                                if let Some(img_block) =
                                    image_budget.try_load_block(&mut archive, &href, alt)
                                {
                                    acc.push_block(img_block, 0);
                                }
                            } else {
                                acc.truncated = true;
                            }
                        }
                        frame_alt.clear();
                    }
                    "h" | "p" if table_depth == 0 => {
                        if let Some(mut runs) = active_runs.take() {
                            let heading = active_heading_level.take();
                            style_stack.clear();
                            if trim_runs(&mut runs) {
                                let text_len = runs_text_len(&runs);
                                if let Some(level) = heading {
                                    let text = runs_plain_text(&runs);
                                    acc.push_block(
                                        OfficeDocBlock::Heading { level, text },
                                        text_len,
                                    );
                                } else if !list_stack.is_empty() {
                                    let ordered = *list_stack.last().unwrap_or(&false);
                                    let depth = (list_stack.len().saturating_sub(1)).min(6) as u8;
                                    acc.push_block(
                                        OfficeDocBlock::ListItem {
                                            ordered,
                                            depth,
                                            runs,
                                        },
                                        text_len,
                                    );
                                } else {
                                    acc.push_block(OfficeDocBlock::Paragraph { runs }, text_len);
                                }
                            }
                        }
                        for (href, alt) in pending_images.drain(..) {
                            if acc.is_full() {
                                acc.truncated = true;
                                break;
                            }
                            if let Some(img_block) =
                                image_budget.try_load_block(&mut archive, &href, alt)
                            {
                                acc.push_block(img_block, 0);
                            }
                        }
                    }
                    "table-cell" if table_depth == 1 => {
                        if let (Some(row), Some(cell)) = (current_row.as_mut(), current_cell.take())
                        {
                            let cleaned = truncate_chars(cell.trim(), MAX_CELL_CHARS);
                            if cleaned.is_empty() {
                                let remaining = MAX_DOC_TABLE_COLS.saturating_sub(row.len());
                                for _ in 0..cell_repeat.min(remaining) {
                                    row.push(String::new());
                                }
                            } else {
                                let remaining = MAX_DOC_TABLE_COLS.saturating_sub(row.len());
                                for _ in 0..cell_repeat.min(remaining) {
                                    row.push(cleaned.clone());
                                }
                            }
                        }
                    }
                    "table-row" if table_depth == 1 => {
                        if let Some(mut row) = current_row.take() {
                            while row.last().is_some_and(String::is_empty) {
                                row.pop();
                            }
                            if !row.is_empty() {
                                table_rows.push(row);
                            }
                        }
                    }
                    "table" => {
                        if table_depth == 1 && !table_rows.is_empty() {
                            let text_len: usize = table_rows
                                .iter()
                                .flat_map(|row| row.iter())
                                .map(String::len)
                                .sum();
                            let rows = std::mem::take(&mut table_rows);
                            if table_truncated_rows {
                                acc.truncated = true;
                            }
                            acc.push_block(
                                OfficeDocBlock::Table {
                                    rows,
                                    truncated_rows: table_truncated_rows,
                                },
                                text_len,
                            );
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            Event::Text(text) => {
                if !in_office_text {
                    continue;
                }
                if in_frame_alt {
                    if frame_alt.len() < 400 {
                        frame_alt.push_str(text.as_ref());
                    }
                } else if table_depth == 0 {
                    if let Some(runs) = active_runs.as_mut() {
                        let style = style_stack.last().copied().unwrap_or_default();
                        push_merged_run(runs, text.as_ref(), style.bold, style.italic, style.code);
                    }
                } else if let Some(cell) = current_cell.as_mut()
                    && cell.len() < MAX_CELL_CHARS * 4
                {
                    cell.push_str(text.as_ref());
                }
            }
        }
    }

    if acc.blocks.is_empty() {
        return None;
    }

    Some(PreviewOffice::Document {
        blocks: acc.blocks,
        truncated: acc.truncated,
        bytes_read,
    })
}

// ---------------------------------------------------------------------------
// Spreadsheet windowing helper (shared by XLSX/XLS and ODS)
// ---------------------------------------------------------------------------

/// Consecutive rows that share their cells: one row, or an ODS row repeated
/// by `table:number-rows-repeated`.
struct RowRun {
    first_row: u32,
    count: u32,
    cells: Vec<String>,
}

struct SheetWindowCollector {
    name: String,
    headers: Vec<String>,
    has_header: bool,
    /// The kept rows as runs, so a repeated row costs one entry however many
    /// times it repeats; rows are only materialized in `finish`.
    window: VecDeque<RowRun>,
    window_rows: usize,
    target_end_row: Option<u32>,
    total_rows: u32,
    truncated_rows: bool,
    truncated_cols: bool,
    max_cols_seen: usize,
}

impl SheetWindowCollector {
    fn new(name: String, row_hint: Option<u32>) -> Self {
        let half = (MAX_ROWS_PER_SHEET as u32) / 2;
        let target_end_row = row_hint.map(|hint| {
            let min_end = (MAX_ROWS_PER_SHEET as u32).saturating_add(1);
            hint.saturating_add(half).max(min_end)
        });
        Self {
            name,
            headers: Vec::new(),
            has_header: false,
            window: VecDeque::new(),
            window_rows: 0,
            target_end_row,
            total_rows: 0,
            truncated_rows: false,
            truncated_cols: false,
            max_cols_seen: 0,
        }
    }

    /// Push one non-empty row with its 1-based `row_number`.
    fn push_row(&mut self, row_number: u32, cells: Vec<String>, row_truncated_cols: bool) {
        self.push_repeated_row(row_number, 1, cells, row_truncated_cols);
    }

    /// Push `count` consecutive rows with the same cells, numbered from the
    /// 1-based `first_row`. The result is the same as `count` calls to
    /// `push_row`, but the work does not grow with `count`.
    fn push_repeated_row(
        &mut self,
        first_row: u32,
        count: u32,
        mut cells: Vec<String>,
        row_truncated_cols: bool,
    ) {
        if row_truncated_cols {
            self.truncated_cols = true;
        }
        while cells.last().is_some_and(String::is_empty) {
            cells.pop();
        }
        if cells.is_empty() || count == 0 {
            return;
        }
        self.total_rows = self.total_rows.saturating_add(count);
        self.max_cols_seen = self.max_cols_seen.max(cells.len());

        let mut first_row = first_row;
        let mut count = count;
        if !self.has_header {
            self.has_header = true;
            if count == 1 {
                self.headers = cells;
                return;
            }
            self.headers = cells.clone();
            first_row = first_row.saturating_add(1);
            count -= 1;
        }
        self.push_data_run(first_row, count, cells);
    }

    fn push_data_run(&mut self, first_row: u32, count: u32, cells: Vec<String>) {
        let max_rows = MAX_ROWS_PER_SHEET as u32;
        match self.target_end_row {
            Some(target_end) => {
                // Rows after the window's end are counted, never kept.
                if first_row > target_end {
                    self.truncated_rows = true;
                    return;
                }
                let mut count = count;
                let last_row = first_row.saturating_add(count - 1);
                if last_row > target_end {
                    self.truncated_rows = true;
                    count = target_end - first_row + 1;
                }
                // The window slides: only the run's last rows can stay.
                let mut first_row = first_row;
                if count > max_rows {
                    self.truncated_rows = true;
                    first_row = first_row.saturating_add(count - max_rows);
                    count = max_rows;
                }
                self.window.push_back(RowRun {
                    first_row,
                    count,
                    cells,
                });
                self.window_rows = self.window_rows.saturating_add(count as usize);
                while self.window_rows > MAX_ROWS_PER_SHEET {
                    self.truncated_rows = true;
                    let excess = self.window_rows - MAX_ROWS_PER_SHEET;
                    let Some(front) = self.window.front_mut() else {
                        break;
                    };
                    if front.count as usize <= excess {
                        self.window_rows -= front.count as usize;
                        self.window.pop_front();
                    } else {
                        let dropped = excess as u32;
                        front.first_row = front.first_row.saturating_add(dropped);
                        front.count -= dropped;
                        self.window_rows = MAX_ROWS_PER_SHEET;
                    }
                }
            }
            None => {
                let space = (MAX_ROWS_PER_SHEET - self.window_rows) as u32;
                let kept = count.min(space);
                if kept < count {
                    self.truncated_rows = true;
                }
                if kept > 0 {
                    self.window.push_back(RowRun {
                        first_row,
                        count: kept,
                        cells,
                    });
                    self.window_rows += kept as usize;
                }
            }
        }
    }

    fn finish(mut self) -> OfficeSheet {
        let col_width = self.max_cols_seen.min(MAX_COLS_PER_SHEET);
        if self.headers.len() < col_width {
            self.headers.resize(col_width, String::new());
        }
        let mut rows: Vec<OfficeSheetRow> = Vec::with_capacity(self.window_rows);
        for mut run in self.window {
            if run.cells.len() < col_width {
                run.cells.resize(col_width, String::new());
            }
            for offset in 1..run.count {
                rows.push(OfficeSheetRow {
                    row_number: run.first_row.saturating_add(offset - 1),
                    cells: run.cells.clone(),
                });
            }
            rows.push(OfficeSheetRow {
                row_number: run.first_row.saturating_add(run.count - 1),
                cells: run.cells,
            });
        }
        OfficeSheet {
            name: self.name,
            headers: self.headers,
            rows,
            total_rows: self.total_rows,
            truncated_rows: self.truncated_rows,
            truncated_cols: self.truncated_cols,
        }
    }
}

// ---------------------------------------------------------------------------
// XLSX / XLS preview extractor (calamine)
// ---------------------------------------------------------------------------

fn read_excel_preview(
    path: &Path,
    bytes_read: u64,
    is_zip_xlsx: bool,
    sheet_hint: Option<u32>,
    row_hint: Option<u32>,
) -> Option<PreviewOffice> {
    if is_zip_xlsx {
        // Enforce zip-bomb limits before handing the file to calamine.
        let _guard = open_safe_zip(path, DocumentFormat::Xlsx)?;
    }

    let mut workbook = open_workbook_auto(path).ok()?;
    let all_names = workbook.sheet_names();
    if all_names.is_empty() {
        return None;
    }

    let mut truncated = all_names.len() > MAX_SHEETS;
    let take_count = all_names.len().min(MAX_SHEETS);
    let active_sheet = sheet_hint
        .and_then(|s| s.checked_sub(1))
        .map(|idx| (idx as usize).min(take_count.saturating_sub(1)))
        .unwrap_or(0);

    let mut sheets = Vec::with_capacity(take_count);
    for (sheet_idx, name) in all_names.iter().take(take_count).enumerate() {
        let Ok(range) = workbook.worksheet_range(name) else {
            continue;
        };
        let hint_for_sheet = if sheet_idx == active_sheet {
            row_hint
        } else {
            None
        };
        let mut collector = SheetWindowCollector::new(name.clone(), hint_for_sheet);
        let start_row = range.start().map_or(0, |(r, _)| r);
        for (offset, row) in range.rows().enumerate() {
            let row_number = start_row.saturating_add(offset as u32).saturating_add(1);
            let mut cells = Vec::with_capacity(row.len().min(MAX_COLS_PER_SHEET));
            let mut row_trunc_cols = false;
            for (col_idx, cell) in row.iter().enumerate() {
                let text = cell.to_string();
                let trimmed = text.trim();
                if col_idx >= MAX_COLS_PER_SHEET {
                    if !trimmed.is_empty() {
                        row_trunc_cols = true;
                        break;
                    }
                    continue;
                }
                cells.push(truncate_chars(trimmed, MAX_CELL_CHARS));
            }
            collector.push_row(row_number, cells, row_trunc_cols);
        }
        let sheet = collector.finish();
        if sheet.truncated_rows || sheet.truncated_cols {
            truncated = true;
        }
        sheets.push(sheet);
    }

    if sheets.is_empty() {
        return None;
    }
    let resolved_active = active_sheet.min(sheets.len().saturating_sub(1));

    Some(PreviewOffice::Spreadsheet {
        sheets,
        active_sheet: resolved_active,
        truncated,
        bytes_read,
    })
}

// ---------------------------------------------------------------------------
// ODS preview extractor (zip_support + xml)
// ---------------------------------------------------------------------------

fn read_ods_preview(
    path: &Path,
    bytes_read: u64,
    sheet_hint: Option<u32>,
    row_hint: Option<u32>,
) -> Option<PreviewOffice> {
    let mut archive = open_safe_zip(path, DocumentFormat::Odt)?;
    if odf_is_encrypted(&mut archive) {
        return None;
    }
    let content_xml = read_zip_xml(&mut archive, "content.xml", DocumentFormat::Odt)?;

    let desired_active_sheet = sheet_hint
        .and_then(|s| s.checked_sub(1))
        .map(|idx| idx as usize)
        .unwrap_or(0);

    let mut sheets: Vec<OfficeSheet> = Vec::new();
    let mut truncated = false;
    let mut total_tables_seen = 0usize;

    let mut collector: Option<SheetWindowCollector> = None;
    let mut current_row_num: u32 = 1;
    let mut in_row = false;
    let mut row_repeat: u32 = 1;
    let mut row_cells: Vec<String> = Vec::new();
    let mut row_col_cursor: usize = 0;
    let mut row_trunc_cols = false;

    let mut in_cell = false;
    let mut cell_repeat: usize = 1;
    let mut cell_text = String::new();
    let mut in_cell_p = false;

    for event in Events::new_preserving_whitespace(&content_xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "table" => {
                    total_tables_seen = total_tables_seen.saturating_add(1);
                    if sheets.len() < MAX_SHEETS {
                        let sheet_idx = sheets.len();
                        let sheet_name = attribute(attrs, "name")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("Sheet {}", sheet_idx + 1));
                        let hint_for_sheet = if sheet_idx == desired_active_sheet {
                            row_hint
                        } else {
                            None
                        };
                        collector = Some(SheetWindowCollector::new(sheet_name, hint_for_sheet));
                        current_row_num = 1;
                    } else {
                        truncated = true;
                        collector = None;
                    }
                }
                "table-row" if collector.is_some() => {
                    row_repeat = attribute(attrs, "number-rows-repeated")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(1)
                        .max(1);
                    if self_closing {
                        current_row_num = current_row_num.saturating_add(row_repeat);
                    } else {
                        in_row = true;
                        row_cells.clear();
                        row_col_cursor = 0;
                        row_trunc_cols = false;
                    }
                }
                "table-cell" | "covered-table-cell" if in_row => {
                    let repeat = attribute(attrs, "number-columns-repeated")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(1)
                        .max(1);
                    if self_closing || local_name(name) == "covered-table-cell" {
                        // Never materialize trailing empty cells; just advance cursor.
                        row_col_cursor = row_col_cursor.saturating_add(repeat);
                    } else {
                        in_cell = true;
                        cell_repeat = repeat;
                        cell_text.clear();
                        in_cell_p = false;
                    }
                }
                "p" if in_cell && !self_closing => {
                    if !cell_text.is_empty() {
                        cell_text.push(' ');
                    }
                    in_cell_p = true;
                }
                "s" if in_cell_p => {
                    let count = attribute(attrs, "c")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 32);
                    for _ in 0..count {
                        cell_text.push(' ');
                    }
                }
                "tab" | "line-break" if in_cell_p => {
                    cell_text.push(' ');
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "p" if in_cell => {
                    in_cell_p = false;
                }
                "table-cell" if in_cell => {
                    in_cell = false;
                    in_cell_p = false;
                    let cleaned = truncate_chars(cell_text.trim(), MAX_CELL_CHARS);
                    if cleaned.is_empty() {
                        row_col_cursor = row_col_cursor.saturating_add(cell_repeat);
                    } else {
                        if row_col_cursor >= MAX_COLS_PER_SHEET {
                            row_trunc_cols = true;
                        } else {
                            // Backfill skipped empty cells up to row_col_cursor.
                            if row_cells.len() < row_col_cursor {
                                row_cells.resize(row_col_cursor, String::new());
                            }
                            let end_col = row_col_cursor.saturating_add(cell_repeat);
                            if end_col > MAX_COLS_PER_SHEET {
                                row_trunc_cols = true;
                            }
                            let limit = end_col.min(MAX_COLS_PER_SHEET);
                            while row_cells.len() < limit {
                                row_cells.push(cleaned.clone());
                            }
                        }
                        row_col_cursor = row_col_cursor.saturating_add(cell_repeat);
                    }
                    cell_text.clear();
                }
                "table-row" if in_row => {
                    in_row = false;
                    if let Some(col) = collector.as_mut() {
                        if row_cells.is_empty() {
                            // Empty filler row: advance row number without allocating.
                            current_row_num = current_row_num.saturating_add(row_repeat);
                        } else {
                            let bounded_repeat = row_repeat.min(MAX_ODS_NON_EMPTY_ROW_REPEAT);
                            if row_repeat > MAX_ODS_NON_EMPTY_ROW_REPEAT {
                                col.truncated_rows = true;
                            }
                            // One run, not one push per repeat: a repeated row
                            // used to clone its cells up to 2,000 times.
                            col.push_repeated_row(
                                current_row_num,
                                bounded_repeat,
                                std::mem::take(&mut row_cells),
                                row_trunc_cols,
                            );
                            current_row_num = current_row_num.saturating_add(row_repeat);
                        }
                    }
                }
                "table" => {
                    if let Some(col) = collector.take() {
                        let sheet = col.finish();
                        if sheet.truncated_rows || sheet.truncated_cols {
                            truncated = true;
                        }
                        sheets.push(sheet);
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if in_cell_p && cell_text.len() < MAX_CELL_CHARS * 4 {
                    cell_text.push_str(text.as_ref());
                }
            }
        }
    }

    if total_tables_seen > MAX_SHEETS {
        truncated = true;
    }
    if sheets.is_empty() {
        return None;
    }
    let active_sheet = desired_active_sheet.min(sheets.len().saturating_sub(1));

    Some(PreviewOffice::Spreadsheet {
        sheets,
        active_sheet,
        truncated,
        bytes_read,
    })
}

// ---------------------------------------------------------------------------
// Presentation helpers (PPTX + ODP)
// ---------------------------------------------------------------------------

fn slide_window_bounds(total_slides: usize, slide_hint: Option<u32>) -> (usize, usize, u32) {
    if total_slides == 0 {
        return (0, 0, 1);
    }
    let active_1 = slide_hint.unwrap_or(1).clamp(1, total_slides as u32);
    if total_slides <= MAX_SLIDES {
        return (0, total_slides, active_1);
    }
    let active_0 = (active_1 - 1) as usize;
    let half = MAX_SLIDES / 2;
    let mut start = active_0.saturating_sub(half);
    if start + MAX_SLIDES > total_slides {
        start = total_slides - MAX_SLIDES;
    }
    (start, start + MAX_SLIDES, active_1)
}

fn read_archive_thumbnail(archive: &mut ZipArchive<File>, candidates: &[&str]) -> Option<String> {
    let names = zip_support::entry_names(archive);
    for candidate in candidates {
        if let Some(actual) = names
            .iter()
            .find(|name| name.eq_ignore_ascii_case(candidate))
            && let Some(bytes) = read_zip_bytes_within_limit(archive, actual, MAX_THUMBNAIL_BYTES)
            && let Some(mime) = safe_raster_mime(actual, &bytes)
        {
            return Some(format!("data:{mime};base64,{}", encode_base64(&bytes)));
        }
    }
    None
}

fn numbered_zip_parts(
    archive: &ZipArchive<File>,
    prefix: &str,
    suffix: &str,
) -> Vec<(u32, String)> {
    let mut parts: Vec<(u32, String)> = archive
        .file_names()
        .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
        .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
        .filter_map(|name| {
            let number = name[prefix.len()..name.len() - suffix.len()]
                .parse::<u32>()
                .ok()?;
            Some((number, name))
        })
        .collect();
    parts.sort_by_key(|(number, _)| *number);
    parts
}

fn read_pptx_preview(
    path: &Path,
    bytes_read: u64,
    slide_hint: Option<u32>,
) -> Option<PreviewOffice> {
    let mut archive = open_safe_zip(path, DocumentFormat::Pptx)?;
    let slide_parts = numbered_zip_parts(&archive, "ppt/slides/slide", ".xml");
    if slide_parts.is_empty() {
        return None;
    }

    let thumbnail_data_url = read_archive_thumbnail(
        &mut archive,
        &[
            "docProps/thumbnail.jpeg",
            "docProps/thumbnail.jpg",
            "docProps/thumbnail.png",
        ],
    );

    let (win_start, win_end, active_slide) = slide_window_bounds(slide_parts.len(), slide_hint);
    let mut truncated = slide_parts.len() > MAX_SLIDES;
    let mut total_text_bytes = 0usize;
    let mut slides = Vec::with_capacity(win_end.saturating_sub(win_start));

    for (display_idx, (part_num, part_name)) in slide_parts[win_start..win_end].iter().enumerate() {
        let slide_number = (win_start + display_idx + 1) as u32;
        if total_text_bytes >= MAX_SLIDE_TEXT_BYTES {
            truncated = true;
            break;
        }
        let Some(xml) = read_zip_xml(&mut archive, part_name, DocumentFormat::Pptx) else {
            continue;
        };
        let (title, items, slide_bytes, items_truncated) = parse_pptx_slide(&xml);
        if items_truncated {
            truncated = true;
        }
        total_text_bytes = total_text_bytes.saturating_add(slide_bytes);

        let notes = find_pptx_notes_target(&mut archive, *part_num)
            .and_then(|notes_path| read_zip_xml(&mut archive, &notes_path, DocumentFormat::Pptx))
            .and_then(|notes_xml| parse_pptx_notes(&notes_xml));
        if let Some(ref n) = notes {
            total_text_bytes = total_text_bytes.saturating_add(n.len());
        }

        slides.push(OfficeSlide {
            number: slide_number,
            title,
            items,
            notes,
        });
    }

    if slides.is_empty() {
        return None;
    }

    Some(PreviewOffice::Presentation {
        slides,
        active_slide,
        thumbnail_data_url,
        truncated,
        bytes_read,
    })
}

fn find_pptx_notes_target(archive: &mut ZipArchive<File>, slide_part_num: u32) -> Option<String> {
    let rels_path = format!("ppt/slides/_rels/slide{slide_part_num}.xml.rels");
    if let Some(rels_xml) = read_zip_xml(archive, &rels_path, DocumentFormat::Pptx) {
        let rels = parse_opc_rels(&rels_xml, "ppt/slides");
        for target in rels.values() {
            if target.starts_with("ppt/notesSlides/notesSlide") && target.ends_with(".xml") {
                return Some(target.clone());
            }
        }
    }
    let fallback = format!("ppt/notesSlides/notesSlide{slide_part_num}.xml");
    zip_support::has_entry(archive, &fallback).then_some(fallback)
}

fn parse_pptx_slide(xml: &str) -> (Option<String>, Vec<OfficeSlideItem>, usize, bool) {
    let mut title: Option<String> = None;
    let mut items: Vec<OfficeSlideItem> = Vec::new();
    let mut text_bytes = 0usize;
    let mut truncated = false;

    let mut is_title_shape = false;
    let mut is_body_shape = false;
    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Option<Vec<String>> = None;
    let mut current_cell: Option<String> = None;

    let mut in_p = false;
    let mut p_level: Option<u8> = None;
    let mut p_has_bullet = false;
    let mut p_no_bullet = false;
    let mut in_t = false;
    let mut p_buf = String::new();

    for event in Events::new_preserving_whitespace(xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "sp" => {
                    is_title_shape = false;
                    is_body_shape = false;
                }
                "ph" => {
                    let ph_type = attribute(attrs, "type").unwrap_or("body");
                    match ph_type {
                        "title" | "ctrTitle" => {
                            is_title_shape = true;
                            is_body_shape = false;
                        }
                        "sldNum" | "ftr" | "dt" => {
                            is_title_shape = false;
                            is_body_shape = false;
                        }
                        _ => {
                            is_body_shape = true;
                        }
                    }
                }
                "tbl" => {
                    in_table = true;
                    table_rows.clear();
                }
                "tr" if in_table => {
                    if table_rows.len() < MAX_SLIDE_TABLE_ROWS {
                        current_row = Some(Vec::new());
                    } else {
                        current_row = None;
                    }
                }
                "tc" if in_table => {
                    if let Some(row) = current_row.as_ref()
                        && row.len() < MAX_SLIDE_TABLE_COLS
                    {
                        current_cell = Some(String::new());
                    } else {
                        current_cell = None;
                    }
                }
                "p" => {
                    if in_table {
                        if let Some(cell) = current_cell.as_mut()
                            && !cell.is_empty()
                        {
                            cell.push(' ');
                        }
                    } else if !self_closing {
                        in_p = true;
                        p_level = None;
                        p_has_bullet = false;
                        p_no_bullet = false;
                        p_buf.clear();
                    }
                }
                "pPr" if in_p => {
                    if let Some(lvl) = attribute(attrs, "lvl").and_then(|v| v.parse::<u8>().ok()) {
                        p_level = Some(lvl.min(5));
                    }
                }
                "buChar" | "buAutoNum" if in_p => {
                    p_has_bullet = true;
                }
                "buNone" if in_p => {
                    p_no_bullet = true;
                }
                "t" if !self_closing => {
                    in_t = true;
                }
                "br" if !in_table && in_p => {
                    p_buf.push('\n');
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "t" => in_t = false,
                "p" if !in_table && in_p => {
                    in_p = false;
                    let cleaned = p_buf.trim();
                    if !cleaned.is_empty() {
                        if is_title_shape && title.is_none() {
                            text_bytes = text_bytes.saturating_add(cleaned.len());
                            title = Some(cleaned.to_string());
                        } else if items.len() < MAX_SLIDE_ITEMS {
                            text_bytes = text_bytes.saturating_add(cleaned.len());
                            let as_bullet = !p_no_bullet
                                && (p_has_bullet || p_level.is_some() || is_body_shape);
                            if as_bullet {
                                items.push(OfficeSlideItem::Bullet {
                                    depth: p_level.unwrap_or(0),
                                    text: cleaned.to_string(),
                                });
                            } else {
                                items.push(OfficeSlideItem::Paragraph {
                                    text: cleaned.to_string(),
                                });
                            }
                        } else {
                            truncated = true;
                        }
                    }
                    p_buf.clear();
                }
                "tc" if in_table => {
                    if let (Some(row), Some(cell)) = (current_row.as_mut(), current_cell.take()) {
                        row.push(truncate_chars(cell.trim(), MAX_CELL_CHARS));
                    }
                }
                "tr" if in_table => {
                    if let Some(row) = current_row.take()
                        && row.iter().any(|c| !c.is_empty())
                    {
                        table_rows.push(row);
                    }
                }
                "tbl" if in_table => {
                    in_table = false;
                    if !table_rows.is_empty() {
                        if items.len() < MAX_SLIDE_ITEMS {
                            let rows = std::mem::take(&mut table_rows);
                            let len: usize =
                                rows.iter().flat_map(|r| r.iter()).map(String::len).sum();
                            text_bytes = text_bytes.saturating_add(len);
                            items.push(OfficeSlideItem::Table { rows });
                        } else {
                            truncated = true;
                        }
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if !in_t {
                    continue;
                }
                if in_table {
                    if let Some(cell) = current_cell.as_mut()
                        && cell.len() < MAX_CELL_CHARS * 4
                    {
                        cell.push_str(text.as_ref());
                    }
                } else if in_p {
                    p_buf.push_str(text.as_ref());
                }
            }
        }
    }

    (title, items, text_bytes, truncated)
}

fn parse_pptx_notes(xml: &str) -> Option<String> {
    let mut skip_shape = false;
    let mut in_t = false;
    let mut p_buf = String::new();
    let mut paragraphs: Vec<String> = Vec::new();

    for event in Events::new_preserving_whitespace(xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => match local_name(name) {
                "sp" => skip_shape = false,
                "ph" => {
                    if matches!(
                        attribute(attrs, "type"),
                        Some("sldNum" | "sldImg" | "hdr" | "ftr" | "dt")
                    ) {
                        skip_shape = true;
                    }
                }
                "p" if !skip_shape => p_buf.clear(),
                "t" if !skip_shape && !self_closing => in_t = true,
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "t" => in_t = false,
                "p" if !skip_shape => {
                    let cleaned = p_buf.trim();
                    if !cleaned.is_empty() {
                        paragraphs.push(cleaned.to_string());
                    }
                    p_buf.clear();
                }
                _ => {}
            },
            Event::Text(text) => {
                if in_t && !skip_shape {
                    p_buf.push_str(text.as_ref());
                }
            }
        }
    }

    if paragraphs.is_empty() {
        None
    } else {
        Some(truncate_chars(&paragraphs.join("\n"), 4_096))
    }
}

// ---------------------------------------------------------------------------
// ODP preview extractor (zip_support + xml)
// ---------------------------------------------------------------------------

/// What one `draw:page` of an ODP `content.xml` is (SPEC-0008 §5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OdpPreviewPage {
    Slide,
    Notes,
    Ignored,
}

fn read_odp_preview(
    path: &Path,
    bytes_read: u64,
    slide_hint: Option<u32>,
) -> Option<PreviewOffice> {
    let mut archive = open_safe_zip(path, DocumentFormat::Odt)?;
    if odf_is_encrypted(&mut archive) {
        return None;
    }
    let content_xml = read_zip_xml(&mut archive, "content.xml", DocumentFormat::Odt)?;
    let thumbnail_data_url = read_archive_thumbnail(
        &mut archive,
        &[
            "Thumbnails/thumbnail.png",
            "Thumbnails/thumbnail.jpg",
            "Thumbnails/thumbnail.jpeg",
        ],
    );

    let mut all_slides: Vec<OfficeSlide> = Vec::new();
    let mut in_presentation = false;
    let mut in_page = false;
    let mut page_depth = 0usize;
    let mut page_kind = OdpPreviewPage::Slide;
    let mut notes_pages = 0u32;
    let mut notes_thumbnail: Option<u32> = None;
    // Standalone notes pages: (slide number, paragraphs), attached after the scan.
    let mut standalone_notes: Vec<(u32, Vec<String>)> = Vec::new();
    let mut in_notes = false;
    let mut in_title_frame = false;
    let mut list_depth = 0usize;
    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Option<Vec<String>> = None;
    let mut current_cell: Option<String> = None;

    let mut slide_title: Option<String> = None;
    let mut slide_items: Vec<OfficeSlideItem> = Vec::new();
    let mut slide_notes: Vec<String> = Vec::new();
    // Paragraph depth: a paragraph can nest another (`text:note-body`), whose
    // text belongs to the outer paragraph.
    let mut p_depth = 0usize;
    let mut nested_p = false;
    let mut p_buf = String::new();
    let mut truncated = false;
    let mut total_text_bytes = 0usize;

    for event in Events::new_preserving_whitespace(&content_xml) {
        match event {
            Event::Start {
                name,
                attrs,
                self_closing,
            } => {
                let local = local_name(name);
                if local == "presentation" && name.starts_with("office:") {
                    in_presentation = true;
                    continue;
                }
                if !in_presentation {
                    continue;
                }
                match local {
                    "page" => {
                        if page_depth > 0 {
                            if !self_closing {
                                page_depth = page_depth.saturating_add(1);
                            }
                            continue;
                        }
                        // SPEC-0008 §5.2: as the extractor does, a handout page is
                        // not a slide, and a notes page belongs to the slide its
                        // thumbnail names (else the slide at its position).
                        let kind = match attribute(attrs, "class") {
                            Some(class)
                                if class.eq_ignore_ascii_case("handout")
                                    || class.eq_ignore_ascii_case("handout-master") =>
                            {
                                OdpPreviewPage::Ignored
                            }
                            Some(class) if class.eq_ignore_ascii_case("notes") => {
                                OdpPreviewPage::Notes
                            }
                            _ => OdpPreviewPage::Slide,
                        };
                        if kind == OdpPreviewPage::Notes {
                            notes_pages = notes_pages.saturating_add(1);
                            notes_thumbnail = None;
                        }
                        if self_closing {
                            if kind == OdpPreviewPage::Slide {
                                // An empty slide still takes its number.
                                let number =
                                    u32::try_from(all_slides.len() + 1).unwrap_or(u32::MAX);
                                all_slides.push(OfficeSlide {
                                    number,
                                    title: None,
                                    items: Vec::new(),
                                    notes: None,
                                });
                            }
                            continue;
                        }
                        page_depth = 1;
                        page_kind = kind;
                        in_page = kind != OdpPreviewPage::Ignored;
                        in_notes = kind == OdpPreviewPage::Notes;
                        in_title_frame = false;
                        list_depth = 0;
                        in_table = false;
                        slide_title = None;
                        slide_items.clear();
                        slide_notes.clear();
                        p_depth = 0;
                        p_buf.clear();
                    }
                    "page-thumbnail" if in_page && page_kind == OdpPreviewPage::Notes => {
                        notes_thumbnail = attribute(attrs, "page-number")
                            .and_then(|value| value.parse::<u32>().ok())
                            .filter(|value| *value > 0);
                    }
                    "notes" if in_page && !self_closing => {
                        in_notes = true;
                    }
                    "frame" if in_page && !in_notes && !self_closing => {
                        in_title_frame = attribute(attrs, "class")
                            .is_some_and(|c| c.eq_ignore_ascii_case("title"));
                    }
                    "list" if in_page && !in_notes && !self_closing => {
                        list_depth = list_depth.saturating_add(1);
                    }
                    "table" if in_page && !in_notes => {
                        in_table = true;
                        table_rows.clear();
                    }
                    "table-row" if in_table => {
                        if table_rows.len() < MAX_SLIDE_TABLE_ROWS {
                            current_row = Some(Vec::new());
                        } else {
                            current_row = None;
                        }
                    }
                    "table-cell" if in_table => {
                        if let Some(row) = current_row.as_ref()
                            && row.len() < MAX_SLIDE_TABLE_COLS
                        {
                            if self_closing {
                                if let Some(r) = current_row.as_mut() {
                                    r.push(String::new());
                                }
                            } else {
                                current_cell = Some(String::new());
                            }
                        } else {
                            current_cell = None;
                        }
                    }
                    "p" if in_page && !self_closing => {
                        if in_table {
                            if let Some(cell) = current_cell.as_mut()
                                && !cell.is_empty()
                            {
                                cell.push(' ');
                            }
                        } else {
                            if p_depth == 0 {
                                p_buf.clear();
                                nested_p = false;
                            } else {
                                p_buf.push(' ');
                                nested_p = true;
                            }
                            p_depth = p_depth.saturating_add(1);
                        }
                    }
                    "s" if p_depth > 0 => {
                        let count = attribute(attrs, "c")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 32);
                        for _ in 0..count {
                            p_buf.push(' ');
                        }
                    }
                    "tab" | "line-break" if p_depth > 0 => p_buf.push(' '),
                    _ => {}
                }
            }
            Event::End { name } => {
                let local = local_name(name);
                if local == "presentation" && name.starts_with("office:") {
                    in_presentation = false;
                    continue;
                }
                if !in_presentation || page_depth == 0 {
                    continue;
                }
                if local == "page" {
                    page_depth -= 1;
                    if page_depth > 0 {
                        continue;
                    }
                    match page_kind {
                        OdpPreviewPage::Slide => {
                            let number = u32::try_from(all_slides.len() + 1).unwrap_or(u32::MAX);
                            let notes = (!slide_notes.is_empty())
                                .then(|| truncate_chars(&slide_notes.join("\n"), 4_096));
                            all_slides.push(OfficeSlide {
                                number,
                                title: slide_title.take(),
                                items: std::mem::take(&mut slide_items),
                                notes,
                            });
                        }
                        OdpPreviewPage::Notes => {
                            standalone_notes.push((
                                notes_thumbnail.unwrap_or(notes_pages),
                                std::mem::take(&mut slide_notes),
                            ));
                        }
                        OdpPreviewPage::Ignored => {}
                    }
                    in_page = false;
                    in_notes = false;
                    continue;
                }
                if !in_page {
                    continue;
                }
                match local {
                    "notes" if page_kind == OdpPreviewPage::Slide => in_notes = false,
                    "frame" => in_title_frame = false,
                    "list" => list_depth = list_depth.saturating_sub(1),
                    "p" if !in_table && p_depth > 1 => {
                        p_depth -= 1;
                        p_buf.push(' ');
                    }
                    "p" if !in_table && p_depth == 1 => {
                        p_depth = 0;
                        let collapsed;
                        let cleaned = if nested_p {
                            collapsed = p_buf.split_whitespace().collect::<Vec<_>>().join(" ");
                            collapsed.as_str()
                        } else {
                            p_buf.trim()
                        };
                        if !cleaned.is_empty() {
                            if in_notes {
                                slide_notes.push(cleaned.to_string());
                            } else if in_title_frame && slide_title.is_none() {
                                slide_title = Some(cleaned.to_string());
                            } else if slide_items.len() < MAX_SLIDE_ITEMS {
                                if list_depth > 0 {
                                    slide_items.push(OfficeSlideItem::Bullet {
                                        depth: (list_depth.saturating_sub(1)).min(5) as u8,
                                        text: cleaned.to_string(),
                                    });
                                } else {
                                    slide_items.push(OfficeSlideItem::Paragraph {
                                        text: cleaned.to_string(),
                                    });
                                }
                            } else {
                                truncated = true;
                            }
                        }
                        p_buf.clear();
                    }
                    "table-cell" if in_table => {
                        if let (Some(row), Some(cell)) = (current_row.as_mut(), current_cell.take())
                        {
                            row.push(truncate_chars(cell.trim(), MAX_CELL_CHARS));
                        }
                    }
                    "table-row" if in_table => {
                        if let Some(row) = current_row.take()
                            && row.iter().any(|c| !c.is_empty())
                        {
                            table_rows.push(row);
                        }
                    }
                    "table" if in_table => {
                        in_table = false;
                        if !table_rows.is_empty() {
                            if slide_items.len() < MAX_SLIDE_ITEMS {
                                slide_items.push(OfficeSlideItem::Table {
                                    rows: std::mem::take(&mut table_rows),
                                });
                            } else {
                                truncated = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(text) => {
                if !in_presentation || !in_page {
                    continue;
                }
                if in_table {
                    if let Some(cell) = current_cell.as_mut()
                        && cell.len() < MAX_CELL_CHARS * 4
                    {
                        cell.push_str(text.as_ref());
                    }
                } else if p_depth > 0 {
                    p_buf.push_str(text.as_ref());
                }
            }
        }
    }

    for (slide, paragraphs) in standalone_notes {
        if paragraphs.is_empty() {
            continue;
        }
        let Some(target) = slide
            .checked_sub(1)
            .and_then(|index| all_slides.get_mut(usize::try_from(index).ok()?))
        else {
            continue;
        };
        let joined = match target.notes.take() {
            Some(existing) => format!("{existing}\n{}", paragraphs.join("\n")),
            None => paragraphs.join("\n"),
        };
        target.notes = Some(truncate_chars(&joined, 4_096));
    }

    if all_slides.is_empty() {
        return None;
    }

    let (win_start, win_end, active_slide) = slide_window_bounds(all_slides.len(), slide_hint);
    if all_slides.len() > MAX_SLIDES {
        truncated = true;
    }

    let mut slides = Vec::with_capacity(win_end.saturating_sub(win_start));
    for slide in all_slides
        .into_iter()
        .skip(win_start)
        .take(win_end - win_start)
    {
        let slide_len = slide.title.as_ref().map_or(0, String::len)
            + slide.notes.as_ref().map_or(0, String::len)
            + slide
                .items
                .iter()
                .map(|item| match item {
                    OfficeSlideItem::Paragraph { text } | OfficeSlideItem::Bullet { text, .. } => {
                        text.len()
                    }
                    OfficeSlideItem::Table { rows } => {
                        rows.iter().flat_map(|r| r.iter()).map(String::len).sum()
                    }
                })
                .sum::<usize>();
        if total_text_bytes >= MAX_SLIDE_TEXT_BYTES && !slides.is_empty() {
            truncated = true;
            break;
        }
        total_text_bytes = total_text_bytes.saturating_add(slide_len);
        slides.push(slide);
    }

    Some(PreviewOffice::Presentation {
        slides,
        active_slide,
        thumbnail_data_url,
        truncated,
        bytes_read,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use zip::write::SimpleFileOptions;

    fn temp_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("seeky-office-preview-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir.join(name)
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).expect("create zip");
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        for (name, data) in entries {
            writer.start_file(*name, options).expect("start zip entry");
            writer.write_all(data).expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }

    fn tiny_png() -> Vec<u8> {
        // Minimal valid 1x1 PNG header + signature for magic check & base64 roundtrip.
        vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE,
        ]
    }

    // SPEC-0002-R68
    #[test]
    fn office_preview_extracts_docx_structure_and_bounded_raster_images() {
        let path = temp_path("sample.docx");
        let png = tiny_png();
        let oversized_png = {
            let mut v = tiny_png();
            v.resize(MAX_EMBEDDED_IMAGE_BYTES + 16, 0x42);
            v
        };
        let svg_bytes = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";

        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="media/chart.png"/>
  <Relationship Id="rId2" Target="media/vector.svg"/>
  <Relationship Id="rId3" Target="media/huge.png"/>
</Relationships>"#;
        let numbering = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
  <w:num w:numId="7"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>"#;
        let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Quarterly Report</w:t></w:r></w:p>
    <w:p>
      <w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r>
      <w:r><w:t xml:space="preserve"> and </w:t></w:r>
      <w:r><w:rPr><w:i/></w:rPr><w:t>italic</w:t></w:r>
      <w:r><w:t xml:space="preserve"> </w:t></w:r>
      <w:r><w:rPr><w:rFonts w:ascii="Consolas"/></w:rPr><w:t>fn_code()</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="7"/></w:numPr></w:pPr>
      <w:r><w:t>First numbered item</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tr><w:tc><w:p><w:r><w:t>Quarter</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Total</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>Q1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>420</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
    <w:p>
      <w:r><w:drawing><wp:docPr descr="Revenue chart"/><a:blip r:embed="rId1"/></w:drawing></w:r>
      <w:r><w:drawing><wp:docPr descr="Blocked SVG"/><a:blip r:embed="rId2"/></w:drawing></w:r>
      <w:r><w:drawing><wp:docPr descr="Huge PNG"/><a:blip r:embed="rId3"/></w:drawing></w:r>
    </w:p>
  </w:body>
</w:document>"#;

        write_zip(
            &path,
            &[
                ("word/document.xml", doc_xml),
                ("word/_rels/document.xml.rels", rels),
                ("word/numbering.xml", numbering),
                ("word/media/chart.png", &png),
                ("word/media/vector.svg", svg_bytes),
                ("word/media/huge.png", &oversized_png),
            ],
        );

        let preview = read_office_preview(&path, None, None, None).expect("docx preview");
        let debug = format!("{preview:?}");
        assert!(!debug.contains("Quarterly Report"));
        assert!(!debug.contains("fn_code"));

        let PreviewOffice::Document {
            blocks, truncated, ..
        } = preview
        else {
            panic!("expected Document variant");
        };
        assert!(!truncated);
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[0],
            OfficeDocBlock::Heading {
                level: 1,
                text: "Quarterly Report".to_string()
            }
        );
        let OfficeDocBlock::Paragraph { runs } = &blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(runs.iter().any(|r| r.bold && r.text == "Bold"));
        assert!(runs.iter().any(|r| r.italic && r.text == "italic"));
        assert!(runs.iter().any(|r| r.code && r.text == "fn_code()"));
        assert_eq!(
            runs_plain_text(runs),
            "Bold and italic fn_code()",
            "whitespace-only runs must be preserved"
        );
        assert!(matches!(
            &blocks[2],
            OfficeDocBlock::ListItem {
                ordered: true,
                depth: 1,
                ..
            }
        ));
        assert_eq!(
            blocks[3],
            OfficeDocBlock::Table {
                rows: vec![
                    vec!["Quarter".to_string(), "Total".to_string()],
                    vec!["Q1".to_string(), "420".to_string()],
                ],
                truncated_rows: false,
            }
        );
        assert!(matches!(
            &blocks[4],
            OfficeDocBlock::Image { mime, alt, .. }
                if mime == "image/png" && alt.as_deref() == Some("Revenue chart")
        ));

        let _ = std::fs::remove_file(&path);
    }

    // SPEC-0002-R68
    #[test]
    fn office_preview_extracts_odt_structure_and_blocks_svg_images() {
        let path = temp_path("sample.odt");
        let png = tiny_png();
        let fake_png_svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
        let content_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
  xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
  xmlns:xlink="http://www.w3.org/1999/xlink">
  <office:automatic-styles>
    <style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
    <text:list-style style:name="L1"><text:list-level-style-number text:level="1"/></text:list-style>
  </office:automatic-styles>
  <office:body><office:text>
    <text:h text:outline-level="2">Resumo Executivo</text:h>
    <text:p>Texto com <text:span text:style-name="T1">negrito</text:span>.</text:p>
    <text:list text:style-name="L1"><text:list-item><text:p>Item um</text:p></text:list-item></text:list>
    <table:table><table:table-row><table:table-cell><text:p>Col A</text:p></table:table-cell></table:table-row></table:table>
    <text:p>
      <draw:frame><draw:image xlink:href="Pictures/ok.png"/><svg:title>Diagrama</svg:title></draw:frame>
      <draw:frame><draw:image xlink:href="Pictures/disguised.png"/><svg:title>Evil SVG</svg:title></draw:frame>
    </text:p>
  </office:text></office:body>
</office:document-content>"#;

        write_zip(
            &path,
            &[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                ("content.xml", content_xml),
                ("Pictures/ok.png", &png),
                ("Pictures/disguised.png", fake_png_svg),
            ],
        );

        let preview = read_office_preview(&path, None, None, None).expect("odt preview");
        let PreviewOffice::Document { blocks, .. } = preview else {
            panic!("expected Document variant");
        };
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[0],
            OfficeDocBlock::Heading {
                level: 2,
                text: "Resumo Executivo".to_string()
            }
        );
        assert!(matches!(
            &blocks[2],
            OfficeDocBlock::ListItem { ordered: true, .. }
        ));
        assert!(matches!(&blocks[3], OfficeDocBlock::Table { .. }));
        assert!(matches!(
            &blocks[4],
            OfficeDocBlock::Image { mime, alt, .. }
                if mime == "image/png" && alt.as_deref() == Some("Diagrama")
        ));

        let _ = std::fs::remove_file(&path);
    }

    // SPEC-0002-R68
    #[test]
    fn office_preview_extracts_xlsx_and_ods_sheets_with_row_hint_windowing() {
        // 1) Synthetic XLSX with 2 sheets and 260 rows on Sheet 2.
        let xlsx_path = temp_path("sample.xlsx");
        let mut sheet2_rows = String::from(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>ID</t></is></c><c r="B1" t="inlineStr"><is><t>Note</t></is></c></row>"#,
        );
        for r in 2..=260u32 {
            sheet2_rows.push_str(&format!(
                r#"<row r="{r}"><c r="A{r}" t="n"><v>{r}</v></c><c r="B{r}" t="inlineStr"><is><t>Row {r}</t></is></c></row>"#
            ));
        }
        let sheet2_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet2_rows}</sheetData></worksheet>"#
        );
        let sheet1_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>Metric</t></is></c><c r="B1" t="inlineStr"><is><t>Value</t></is></c></row>
  <row r="2"><c r="A2" t="inlineStr"><is><t>Users</t></is></c><c r="B2" t="n"><v>99</v></c></row>
</sheetData></worksheet>"#;
        let content_types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;
        let root_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
        let wb_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Summary" sheetId="1" r:id="rId1"/>
    <sheet name="Ledger" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;
        let wb_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>"#;

        write_zip(
            &xlsx_path,
            &[
                ("[Content_Types].xml", content_types),
                ("_rels/.rels", root_rels),
                ("xl/workbook.xml", wb_xml),
                ("xl/_rels/workbook.xml.rels", wb_rels),
                ("xl/worksheets/sheet1.xml", sheet1_xml),
                ("xl/worksheets/sheet2.xml", sheet2_xml.as_bytes()),
            ],
        );

        let preview = read_office_preview(&xlsx_path, Some(2), Some(230), None).expect("xlsx");
        let PreviewOffice::Spreadsheet {
            sheets,
            active_sheet,
            truncated,
            ..
        } = preview
        else {
            panic!("expected Spreadsheet");
        };
        assert_eq!(active_sheet, 1);
        assert!(truncated);
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[1].name, "Ledger");
        assert_eq!(sheets[1].total_rows, 260);
        assert!(sheets[1].truncated_rows);
        assert_eq!(sheets[1].rows.len(), MAX_ROWS_PER_SHEET);
        assert!(
            sheets[1].rows.iter().any(|r| r.row_number == 230),
            "window must include row_hint 230"
        );
        let _ = std::fs::remove_file(&xlsx_path);

        // 2) Synthetic ODS with huge filler repeat counts and 250 data rows.
        let ods_path = temp_path("sample.ods");
        let mut ods_rows = String::from(
            r#"<table:table-row><table:table-cell><text:p>Code</text:p></table:table-cell><table:table-cell><text:p>Label</text:p></table:table-cell><table:table-cell table:number-columns-repeated="16384"/></table:table-row>"#,
        );
        for r in 2..=251u32 {
            ods_rows.push_str(&format!(
                r#"<table:table-row><table:table-cell><text:p>C{r}</text:p></table:table-cell><table:table-cell><text:p>Item {r}</text:p></table:table-cell></table:table-row>"#
            ));
        }
        // Huge empty filler row at the end (must never materialize!).
        ods_rows.push_str(r#"<table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>"#);
        let ods_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Orcamento">{ods_rows}</table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#
        );
        write_zip(
            &ods_path,
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.spreadsheet",
                ),
                ("content.xml", ods_xml.as_bytes()),
            ],
        );

        let ods_preview = read_office_preview(&ods_path, Some(1), Some(240), None).expect("ods");
        let PreviewOffice::Spreadsheet {
            sheets,
            active_sheet,
            truncated,
            ..
        } = ods_preview
        else {
            panic!("expected Spreadsheet");
        };
        assert_eq!(active_sheet, 0);
        assert!(truncated);
        assert_eq!(sheets[0].name, "Orcamento");
        assert_eq!(sheets[0].total_rows, 251);
        assert_eq!(sheets[0].rows.len(), MAX_ROWS_PER_SHEET);
        assert!(sheets[0].rows.iter().any(|r| r.row_number == 240));
        let _ = std::fs::remove_file(&ods_path);
    }

    // SPEC-0002-R68
    #[test]
    fn office_preview_extracts_pptx_and_odp_slides_notes_and_thumbnail() {
        let png = tiny_png();

        // 1) Synthetic PPTX
        let pptx_path = temp_path("deck.pptx");
        let slide1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:sp><p:nvSpPr><p:nvPr><p:ph type="ctrTitle"/></p:nvPr></p:nvSpPr>
      <p:txBody><a:p><a:r><a:t>Launch Deck</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
      <p:txBody>
        <a:p><a:pPr lvl="0"/><a:r><a:t>Key milestone</a:t></a:r></a:p>
        <a:p><a:pPr lvl="1"/><a:r><a:t>Sub bullet</a:t></a:r></a:p>
      </p:txBody>
    </p:sp>
    <a:tbl><a:tr><a:tc><a:txBody><a:p><a:r><a:t>Cell A</a:t></a:r></a:p></a:txBody></a:tc></a:tr></a:tbl>
  </p:spTree></p:cSld>
</p:sld>"#;
        let notes1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
         xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>1</a:t></a:r></a:p></p:txBody></p:sp>
    <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Mention Q4 target</a:t></a:r></a:p></p:txBody></p:sp>
  </p:spTree></p:cSld>
</p:notes>"#;
        let slide1_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="../notesSlides/notesSlide1.xml"/>
</Relationships>"#;

        write_zip(
            &pptx_path,
            &[
                ("ppt/slides/slide1.xml", slide1),
                ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
                ("ppt/notesSlides/notesSlide1.xml", notes1),
                ("docProps/thumbnail.png", &png),
            ],
        );

        let pptx = read_office_preview(&pptx_path, None, None, Some(1)).expect("pptx");
        let PreviewOffice::Presentation {
            slides,
            active_slide,
            thumbnail_data_url,
            ..
        } = pptx
        else {
            panic!("expected Presentation");
        };
        assert_eq!(active_slide, 1);
        assert!(
            thumbnail_data_url
                .as_deref()
                .is_some_and(|u| u.starts_with("data:image/png;base64,"))
        );
        assert_eq!(slides.len(), 1);
        assert_eq!(slides[0].title.as_deref(), Some("Launch Deck"));
        assert_eq!(slides[0].notes.as_deref(), Some("Mention Q4 target"));
        assert!(matches!(
            &slides[0].items[0],
            OfficeSlideItem::Bullet { depth: 0, text } if text == "Key milestone"
        ));
        assert!(matches!(
            &slides[0].items[1],
            OfficeSlideItem::Bullet { depth: 1, text } if text == "Sub bullet"
        ));
        assert!(matches!(&slides[0].items[2], OfficeSlideItem::Table { .. }));
        let _ = std::fs::remove_file(&pptx_path);

        // 2) Synthetic ODP
        let odp_path = temp_path("deck.odp");
        let odp_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:presentation>
    <draw:page draw:name="page1">
      <draw:frame presentation:class="title"><draw:text-box><text:p>Slide Um</text:p></draw:text-box></draw:frame>
      <draw:frame presentation:class="outline"><draw:text-box><text:list><text:list-item><text:p>Ponto principal</text:p></text:list-item></text:list></draw:text-box></draw:frame>
      <presentation:notes><draw:frame><draw:text-box><text:p>Nota do apresentador</text:p></draw:text-box></draw:frame></presentation:notes>
    </draw:page>
  </office:presentation></office:body>
</office:document-content>"#;
        write_zip(
            &odp_path,
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.presentation",
                ),
                ("content.xml", odp_xml),
                ("Thumbnails/thumbnail.png", &png),
            ],
        );

        let odp = read_office_preview(&odp_path, None, None, Some(1)).expect("odp");
        let PreviewOffice::Presentation {
            slides,
            thumbnail_data_url,
            ..
        } = odp
        else {
            panic!("expected Presentation");
        };
        assert!(thumbnail_data_url.is_some());
        assert_eq!(slides.len(), 1);
        assert_eq!(slides[0].title.as_deref(), Some("Slide Um"));
        assert_eq!(slides[0].notes.as_deref(), Some("Nota do apresentador"));
        assert!(matches!(
            &slides[0].items[0],
            OfficeSlideItem::Bullet { depth: 0, text } if text == "Ponto principal"
        ));
        let _ = std::fs::remove_file(&odp_path);
    }

    // SPEC-0008 §5.2: the preview pages an ODP as the extractor does: a handout
    // page is no slide, a standalone notes page joins the slide its thumbnail
    // names, and a paragraph that nests another (a footnote) keeps all its text.
    #[test]
    fn odp_preview_skips_handouts_and_attaches_notes_pages() {
        let path = temp_path("pages.odp");
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:presentation>
    <draw:page draw:name="page1">
      <draw:frame presentation:class="title"><draw:text-box><text:p>Slide Um</text:p></draw:text-box></draw:frame>
      <draw:frame presentation:class="outline"><draw:text-box><text:p>Before<text:note><text:note-body><text:p>Footnote</text:p></text:note-body></text:note> after.</text:p></draw:text-box></draw:frame>
    </draw:page>
    <draw:page presentation:class="handout"><draw:frame><draw:text-box><text:p>Handout text</text:p></draw:text-box></draw:frame></draw:page>
    <draw:page draw:name="page2">
      <draw:frame presentation:class="title"><draw:text-box><text:p>Slide Dois</text:p></draw:text-box></draw:frame>
    </draw:page>
    <draw:page presentation:class="notes">
      <draw:page-thumbnail draw:page-number="2"/>
      <draw:frame presentation:class="notes"><draw:text-box><text:p>Notes for two</text:p></draw:text-box></draw:frame>
    </draw:page>
  </office:presentation></office:body>
</office:document-content>"#;
        write_zip(
            &path,
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.presentation",
                ),
                ("content.xml", xml),
            ],
        );
        let preview = read_office_preview(&path, None, None, Some(1)).expect("odp");
        let PreviewOffice::Presentation { slides, .. } = preview else {
            panic!("expected Presentation");
        };
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            slides.iter().map(|slide| slide.number).collect::<Vec<_>>(),
            vec![1, 2],
            "the handout and notes pages are not slides"
        );
        assert_eq!(slides[0].title.as_deref(), Some("Slide Um"));
        assert!(matches!(
            &slides[0].items[0],
            OfficeSlideItem::Paragraph { text } if text == "Before Footnote after."
        ));
        assert_eq!(slides[1].title.as_deref(), Some("Slide Dois"));
        assert_eq!(slides[1].notes.as_deref(), Some("Notes for two"));
    }

    // SPEC-0002-R68
    #[test]
    fn office_preview_rejects_zip_bomb_malformed_and_oversized_containers() {
        // 1) Corrupted / truncated bytes never panic.
        for ext in ["docx", "odt", "xlsx", "xls", "ods", "pptx", "odp"] {
            let p = temp_path(&format!("corrupt.{ext}"));
            std::fs::write(&p, b"not a valid office container").expect("write corrupt");
            assert_eq!(read_office_preview(&p, None, None, None), None);
            let _ = std::fs::remove_file(&p);
        }

        // 2) Encrypted ODF container rejected cleanly.
        let enc_odt = temp_path("encrypted.odt");
        write_zip(
            &enc_odt,
            &[
                ("content.xml", b"ciphertext"),
                (
                    "META-INF/manifest.xml",
                    b"<manifest><file-entry><encryption-data/></file-entry></manifest>",
                ),
            ],
        );
        assert_eq!(read_office_preview(&enc_odt, None, None, None), None);
        let _ = std::fs::remove_file(&enc_odt);

        // 3) Zip bomb exceeding MAX_XML_ENTRY_BYTES (16 MiB) rejected before decompression.
        let bomb_path = temp_path("bomb.docx");
        {
            let file = File::create(&bomb_path).expect("create bomb");
            let mut writer = zip::ZipWriter::new(file);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            writer
                .start_file("word/document.xml", opts)
                .expect("start bomb entry");
            let chunk = vec![b'A'; 1024 * 1024];
            for _ in 0..17 {
                writer.write_all(&chunk).expect("write bomb chunk");
            }
            writer.finish().expect("finish bomb");
        }
        assert_eq!(read_office_preview(&bomb_path, None, None, None), None);
        let _ = std::fs::remove_file(&bomb_path);
    }

    // A run of repeated rows yields exactly the sheet that pushing each row on
    // its own yields: same header, kept rows and numbers, totals, and flags,
    // with and without a row hint, before, across, and past the window's end.
    #[test]
    fn sheet_window_runs_match_one_push_per_row() {
        let runs: [(u32, u32, &str); 8] = [
            (1, 3, "head"),
            (4, 1, "a"),
            (5, 2_000, "b"),
            (2_005, 1, "c"),
            (2_006, 150, "d"),
            (4_000, 3, "e"),
            (4_003, 300, "f"),
            (9_000, 1, "g"),
        ];
        for hint in [
            None,
            Some(5),
            Some(150),
            Some(2_100),
            Some(4_200),
            Some(50_000),
        ] {
            let mut by_run = SheetWindowCollector::new("S".to_string(), hint);
            let mut by_row = SheetWindowCollector::new("S".to_string(), hint);
            for (first_row, count, value) in runs {
                let cells = vec![value.to_string(), String::new()];
                by_run.push_repeated_row(first_row, count, cells.clone(), false);
                for offset in 0..count {
                    by_row.push_row(first_row + offset, cells.clone(), false);
                }
            }
            let (by_run, by_row) = (by_run.finish(), by_row.finish());
            assert!(by_run == by_row, "hint {hint:?}: run and row pushes differ");
            assert!(by_run.rows.len() <= MAX_ROWS_PER_SHEET, "hint {hint:?}");
        }
    }

    // Regression: every repeat of a non-empty ODS row (up to 2,000 per row)
    // cloned its cells into the window, so a 63 KB sheet of 20,000 repeated
    // rows took 28 s to preview with no deadline. Runs make it linear in the
    // XML; the generous bound fails only on the old per-repeat work.
    #[test]
    fn ods_preview_of_many_repeated_rows_stays_fast() {
        let mut rows = String::from(
            r#"<table:table-row><table:table-cell><text:p>Header</text:p></table:table-cell></table:table-row>"#,
        );
        for index in 0..20_000 {
            rows.push_str(&format!(
                r#"<table:table-row table:number-rows-repeated="2000"><table:table-cell table:number-columns-repeated="32"><text:p>v{index}</text:p></table:table-cell></table:table-row>"#
            ));
        }
        let content = format!(
            r#"<office:document-content><office:body><office:spreadsheet><table:table table:name="Repeats">{rows}</table:table></office:spreadsheet></office:body></office:document-content>"#
        );
        let path = temp_path("repeats.ods");
        write_zip(
            &path,
            &[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.spreadsheet",
                ),
                ("content.xml", content.as_bytes()),
            ],
        );
        let started = std::time::Instant::now();
        let preview = read_office_preview(&path, Some(1), Some(5), None);
        let elapsed = started.elapsed();
        let _ = std::fs::remove_file(&path);
        let Some(PreviewOffice::Spreadsheet { sheets, .. }) = preview else {
            panic!("expected a spreadsheet preview");
        };
        let sheet = &sheets[0];
        assert_eq!(sheet.rows.len(), MAX_ROWS_PER_SHEET);
        assert_eq!(sheet.rows[0].row_number, 2);
        assert!(sheet.rows.iter().all(|row| row.cells[0] == "v0"));
        assert!(sheet.truncated_rows);
        assert!(
            elapsed < std::time::Duration::from_secs(10),
            "preview took {elapsed:?}"
        );
    }
}
