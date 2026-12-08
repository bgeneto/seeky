//! Preview DTOs and shared constants (SPEC-0002 §13, ADR-0084).

use serde::Serialize;

/// Default maximum UTF-8 bytes returned by `Engine::preview_text_context`.
pub const DEFAULT_PREVIEW_CONTEXT_MAX_BYTES: usize = 8_192;

/// Hard upper bound on `max_bytes` for `Engine::preview_text_context`.
pub const MAX_PREVIEW_CONTEXT_BYTES: usize = 16_384;

/// Minimum window size allowed when callers pass a small `max_bytes`.
pub const MIN_PREVIEW_CONTEXT_BYTES: usize = 256;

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
