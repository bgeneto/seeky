//! Bounded Markdown source reading for preview (SPEC-0002-R67, ADR-0088).
//!
//! Uses `crate::read::read_prefix` and `crate::read::decode` so it inherits
//! Seeky's encoding detection and binary rejection without logging paths or
//! content (`SPEC-0017`).

use seeky_core::{
    CancelToken, DEFAULT_PREVIEW_SOURCE_MAX_BYTES, MAX_PREVIEW_SOURCE_BYTES,
    MIN_PREVIEW_SOURCE_BYTES, PreviewKind, PreviewSource,
};
use std::path::Path;

/// Clamp a caller-supplied `max_bytes` to the preview source bounds.
#[must_use]
pub fn clamp_preview_source_bytes(max_bytes: Option<usize>) -> usize {
    max_bytes
        .unwrap_or(DEFAULT_PREVIEW_SOURCE_MAX_BYTES)
        .clamp(MIN_PREVIEW_SOURCE_BYTES, MAX_PREVIEW_SOURCE_BYTES)
}

/// Read and decode at most `max_bytes` (clamped to `1 KiB..=512 KiB`) from a
/// text-based source file, returning `(decoded_text, truncated, bytes_read)`.
pub(crate) fn read_bounded_source(
    path: &Path,
    max_bytes: Option<usize>,
) -> Option<(String, bool, u64)> {
    let cap = clamp_preview_source_bytes(max_bytes);
    let probe_limit = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
    let cancel = CancelToken::new();
    let mut bytes = crate::read::read_prefix(path, probe_limit, &cancel).ok()?;
    let truncated = bytes.len() > cap;
    if truncated {
        bytes.truncate(cap);
        trim_trailing_incomplete_sequence(&mut bytes);
    }
    let decoded = crate::read::decode(&bytes).ok()?;
    Some((decoded.text, truncated, decoded.bytes_read))
}

/// Read bounded Markdown source for visual preview (SPEC-0002-R67).
#[must_use]
pub fn read_markdown_preview(path: &Path, max_bytes: Option<usize>) -> Option<PreviewSource> {
    let (content, truncated, bytes_read) = read_bounded_source(path, max_bytes)?;
    Some(PreviewSource {
        kind: PreviewKind::Markdown,
        content,
        truncated,
        bytes_read,
    })
}

/// Avoid cutting a UTF-8 multi-byte character or UTF-16 code unit in half at
/// the truncation boundary.
fn trim_trailing_incomplete_sequence(bytes: &mut Vec<u8>) {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        if bytes.len() % 2 == 1 {
            bytes.pop();
        }
        return;
    }
    // Trim up to 3 trailing bytes if they form an incomplete UTF-8 sequence.
    let len = bytes.len();
    let check_start = len.saturating_sub(4);
    let tail = &bytes[check_start..];
    if let Err(err) = std::str::from_utf8(tail)
        && err.error_len().is_none()
    {
        bytes.truncate(check_start + err.valid_up_to());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0002-R67
    #[test]
    fn preview_markdown_source_enforces_byte_cap_and_flags_truncation() {
        let dir = std::env::temp_dir().join(format!("seeky-md-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        let small_path = dir.join("small.md");
        std::fs::write(&small_path, "# Hello\n\nCafé com açúcar.\n").expect("write small");
        let small = read_markdown_preview(&small_path, None).expect("small preview");
        assert_eq!(small.kind, PreviewKind::Markdown);
        assert!(!small.truncated);
        assert!(small.content.contains("Café com açúcar."));
        assert_eq!(
            small.bytes_read as usize,
            "# Hello\n\nCafé com açúcar.\n".len()
        );

        // Write a file larger than MIN_PREVIEW_SOURCE_BYTES and request cap = 1024.
        let large_path = dir.join("large.md");
        let body = "linha com acentuação é à ç ã õ\n".repeat(120);
        std::fs::write(&large_path, &body).expect("write large");
        let capped = read_markdown_preview(&large_path, Some(1024)).expect("capped preview");
        assert!(capped.truncated);
        assert!(capped.bytes_read <= 1024);
        assert!(!capped.content.contains('\u{FFFD}'));

        // Hard cap clamps requests above MAX_PREVIEW_SOURCE_BYTES (512 KiB).
        assert_eq!(
            clamp_preview_source_bytes(Some(10 * 1024 * 1024)),
            MAX_PREVIEW_SOURCE_BYTES
        );
        assert_eq!(
            clamp_preview_source_bytes(Some(16)),
            MIN_PREVIEW_SOURCE_BYTES
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
