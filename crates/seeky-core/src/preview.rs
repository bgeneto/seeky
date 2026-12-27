//! Preview DTOs and shared constants (SPEC-0002 §13, ADR-0084).

use serde::Serialize;

/// Default maximum UTF-8 bytes returned by `Engine::preview_text_context`.
pub const DEFAULT_PREVIEW_CONTEXT_MAX_BYTES: usize = 8_192;

/// Hard upper bound on `max_bytes` for `Engine::preview_text_context`.
pub const MAX_PREVIEW_CONTEXT_BYTES: usize = 16_384;

/// Minimum window size allowed when callers pass a small `max_bytes`.
pub const MIN_PREVIEW_CONTEXT_BYTES: usize = 256;

/// Default maximum bytes read for Markdown/HTML source preview (SPEC-0002-R67, ADR-0088).
pub const DEFAULT_PREVIEW_SOURCE_MAX_BYTES: usize = 256 * 1024;

/// Hard upper bound on bytes read for Markdown/HTML source preview (512 KiB).
pub const MAX_PREVIEW_SOURCE_BYTES: usize = 512 * 1024;

/// Minimum byte cap allowed when callers pass a small `max_bytes` for source preview.
pub const MIN_PREVIEW_SOURCE_BYTES: usize = 1_024;

/// Hard pixel ceiling for any rendered preview page or decoded preview image
/// (ADR-0084 red line #6: 6,000,000 pixels ≈ 18 MiB RGB8).
pub const PREVIEW_MAX_PIXELS: u32 = 6_000_000;

/// Minimum target pixel width accepted by `Engine::preview_page`.
pub const PREVIEW_MIN_WIDTH: u32 = 64;

/// Maximum target pixel width accepted by `Engine::preview_page`.
pub const PREVIEW_MAX_WIDTH: u32 = 4_096;

/// Bounded surrounding text window around a search hit's winning passage
/// (SPEC-0002-R63).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextContextWindow {
    pub before: String,
    pub snippet: String,
    pub after: String,
    pub leading_truncated: bool,
    pub trailing_truncated: bool,
    /// True when `snippet` was aligned to the winning passage; false when
    /// returning a fallback opening window (e.g. Instant/Hybrid without snippet
    /// or stale/invalid chunk offsets).
    pub aligned: bool,
}

/// Preview surface supported by a document (SPEC-0002-R64).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewKind {
    Pdf,
    Image,
    Markdown,
    Html,
    Document,
    Spreadsheet,
    Presentation,
    Text,
}

/// Lightweight preview capability projection for one document (SPEC-0002-R64).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PreviewInfo {
    pub kind: PreviewKind,
    pub pages: Option<u32>,
}

/// One rendered preview page or oriented standalone image (SPEC-0002-R65).
///
/// Pixel bytes are never included in `Debug` output or serialized directly to JSON.
#[derive(Clone, PartialEq, Eq)]
pub struct PreviewPage {
    pub page: u32,
    pub page_count: u32,
    pub width: u32,
    pub height: u32,
    /// RGB8 bytes, length `width * height * 3`.
    pub rgb: Vec<u8>,
}

impl std::fmt::Debug for PreviewPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreviewPage")
            .field("page", &self.page)
            .field("page_count", &self.page_count)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgb.len())
            .finish()
    }
}

/// Normalized `[0.0, 1.0]` rectangle in rendered top-left image space
/// (SPEC-0002-R66, ADR-0084).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Matched highlight boxes for one rendered PDF page (SPEC-0002-R66).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PreviewPageHighlights {
    pub page: u32,
    pub page_count: u32,
    pub has_text_layer: bool,
    pub rects: Vec<NormalizedRect>,
}

/// Bounded raw text source returned for Markdown preview (SPEC-0002-R67, ADR-0088).
///
/// Document content is redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PreviewSource {
    pub kind: PreviewKind,
    pub content: String,
    pub truncated: bool,
    pub bytes_read: u64,
}

impl std::fmt::Debug for PreviewSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreviewSource")
            .field("kind", &self.kind)
            .field("content_len", &self.content.len())
            .field("truncated", &self.truncated)
            .field("bytes_read", &self.bytes_read)
            .finish()
    }
}

/// Sanitized and highlighted HTML payload for locked-down iframe preview
/// (SPEC-0002-R67, ADR-0088).
///
/// Document HTML is redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PreviewHtml {
    pub html: String,
    pub truncated: bool,
    pub bytes_read: u64,
    pub match_count: u32,
    pub has_first_hit: bool,
    /// True when the passage was found and `id="seeky-passage"` marks where it
    /// begins (SPEC-0002-R81).
    pub has_passage: bool,
    /// True when scripts or remote visual assets (stylesheets, fonts, images,
    /// frames, CSS `@import`/`url(...)`) were stripped during sanitization.
    /// Plain outbound `<a href>` hyperlinks do not set this flag.
    pub external_resources_blocked: bool,
}

impl std::fmt::Debug for PreviewHtml {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreviewHtml")
            .field("html_len", &self.html.len())
            .field("truncated", &self.truncated)
            .field("bytes_read", &self.bytes_read)
            .field("match_count", &self.match_count)
            .field("has_first_hit", &self.has_first_hit)
            .field("has_passage", &self.has_passage)
            .field(
                "external_resources_blocked",
                &self.external_resources_blocked,
            )
            .finish()
    }
}

/// One styled text run inside an Office/ODF document paragraph or list item
/// (SPEC-0002-R68, ADR-0089). Text is redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct OfficeTextRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

impl std::fmt::Debug for OfficeTextRun {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OfficeTextRun")
            .field("text_len", &self.text.len())
            .field("bold", &self.bold)
            .field("italic", &self.italic)
            .field("code", &self.code)
            .finish()
    }
}

/// One structural block extracted from a `.docx` or `.odt` document
/// (SPEC-0002-R68, ADR-0089). Content is redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OfficeDocBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        runs: Vec<OfficeTextRun>,
    },
    ListItem {
        ordered: bool,
        depth: u8,
        runs: Vec<OfficeTextRun>,
    },
    Table {
        rows: Vec<Vec<String>>,
        truncated_rows: bool,
    },
    Image {
        mime: String,
        data_base64: String,
        alt: Option<String>,
    },
}

impl std::fmt::Debug for OfficeDocBlock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Heading { level, text } => formatter
                .debug_struct("Heading")
                .field("level", level)
                .field("text_len", &text.len())
                .finish(),
            Self::Paragraph { runs } => formatter
                .debug_struct("Paragraph")
                .field("run_count", &runs.len())
                .finish(),
            Self::ListItem {
                ordered,
                depth,
                runs,
            } => formatter
                .debug_struct("ListItem")
                .field("ordered", ordered)
                .field("depth", depth)
                .field("run_count", &runs.len())
                .finish(),
            Self::Table {
                rows,
                truncated_rows,
            } => formatter
                .debug_struct("Table")
                .field("row_count", &rows.len())
                .field("truncated_rows", truncated_rows)
                .finish(),
            Self::Image {
                mime,
                data_base64,
                alt,
            } => formatter
                .debug_struct("Image")
                .field("mime", mime)
                .field("base64_len", &data_base64.len())
                .field("has_alt", &alt.is_some())
                .finish(),
        }
    }
}

/// One numbered spreadsheet row (SPEC-0002-R68, ADR-0089).
/// Cell text is redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct OfficeSheetRow {
    /// 1-based spreadsheet row number (row 1 is the header row).
    pub row_number: u32,
    pub cells: Vec<String>,
}

impl std::fmt::Debug for OfficeSheetRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OfficeSheetRow")
            .field("row_number", &self.row_number)
            .field("cell_count", &self.cells.len())
            .finish()
    }
}

/// One worksheet preview inside a `.xlsx`, `.xls`, or `.ods` workbook
/// (SPEC-0002-R68, ADR-0089). Sheet name and cells are redacted from `Debug`
/// output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct OfficeSheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<OfficeSheetRow>,
    pub total_rows: u32,
    pub truncated_rows: bool,
    pub truncated_cols: bool,
}

impl std::fmt::Debug for OfficeSheet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OfficeSheet")
            .field("name_len", &self.name.len())
            .field("header_count", &self.headers.len())
            .field("row_count", &self.rows.len())
            .field("total_rows", &self.total_rows)
            .field("truncated_rows", &self.truncated_rows)
            .field("truncated_cols", &self.truncated_cols)
            .finish()
    }
}

/// One content item inside a presentation slide (SPEC-0002-R68, ADR-0089).
/// Text is redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OfficeSlideItem {
    Paragraph { text: String },
    Bullet { depth: u8, text: String },
    Table { rows: Vec<Vec<String>> },
}

impl std::fmt::Debug for OfficeSlideItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paragraph { text } => formatter
                .debug_struct("Paragraph")
                .field("text_len", &text.len())
                .finish(),
            Self::Bullet { depth, text } => formatter
                .debug_struct("Bullet")
                .field("depth", depth)
                .field("text_len", &text.len())
                .finish(),
            Self::Table { rows } => formatter
                .debug_struct("Table")
                .field("row_count", &rows.len())
                .finish(),
        }
    }
}

/// One slide inside a `.pptx` or `.odp` presentation (SPEC-0002-R68, ADR-0089).
/// Titles, items, and notes are redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct OfficeSlide {
    pub number: u32,
    pub title: Option<String>,
    pub items: Vec<OfficeSlideItem>,
    pub notes: Option<String>,
}

impl std::fmt::Debug for OfficeSlide {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OfficeSlide")
            .field("number", &self.number)
            .field("has_title", &self.title.is_some())
            .field("item_count", &self.items.len())
            .field("has_notes", &self.notes.is_some())
            .finish()
    }
}

/// Bounded structured preview payload for Office and OpenDocument files
/// (SPEC-0002-R68, ADR-0089).
///
/// Document text, cell values, slide titles/notes, and image bytes are
/// redacted from `Debug` output (SPEC-0017).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PreviewOffice {
    Document {
        blocks: Vec<OfficeDocBlock>,
        truncated: bool,
        bytes_read: u64,
    },
    Spreadsheet {
        sheets: Vec<OfficeSheet>,
        active_sheet: usize,
        truncated: bool,
        bytes_read: u64,
    },
    Presentation {
        slides: Vec<OfficeSlide>,
        active_slide: u32,
        thumbnail_data_url: Option<String>,
        truncated: bool,
        bytes_read: u64,
    },
}

impl std::fmt::Debug for PreviewOffice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Document {
                blocks,
                truncated,
                bytes_read,
            } => formatter
                .debug_struct("PreviewOffice::Document")
                .field("block_count", &blocks.len())
                .field("truncated", truncated)
                .field("bytes_read", bytes_read)
                .finish(),
            Self::Spreadsheet {
                sheets,
                active_sheet,
                truncated,
                bytes_read,
            } => formatter
                .debug_struct("PreviewOffice::Spreadsheet")
                .field("sheet_count", &sheets.len())
                .field("active_sheet", active_sheet)
                .field("truncated", truncated)
                .field("bytes_read", bytes_read)
                .finish(),
            Self::Presentation {
                slides,
                active_slide,
                thumbnail_data_url,
                truncated,
                bytes_read,
            } => formatter
                .debug_struct("PreviewOffice::Presentation")
                .field("slide_count", &slides.len())
                .field("active_slide", active_slide)
                .field("has_thumbnail", &thumbnail_data_url.is_some())
                .field("truncated", truncated)
                .field("bytes_read", bytes_read)
                .finish(),
        }
    }
}
