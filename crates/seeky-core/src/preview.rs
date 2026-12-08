//! Preview DTOs and shared constants (SPEC-0002 §13, ADR-0084).

use serde::Serialize;

/// Default maximum UTF-8 bytes returned by `Engine::preview_text_context`.
pub const DEFAULT_PREVIEW_CONTEXT_MAX_BYTES: usize = 8_192;

/// Hard upper bound on `max_bytes` for `Engine::preview_text_context`.
pub const MAX_PREVIEW_CONTEXT_BYTES: usize = 16_384;

/// Minimum window size allowed when callers pass a small `max_bytes`.
pub const MIN_PREVIEW_CONTEXT_BYTES: usize = 256;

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
