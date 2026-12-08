//! Preview rendering helpers for PDFs, standalone images, Markdown, HTML,
//! and structured Office/OpenDocument files (SPEC-0002 §13, ADR-0084, ADR-0088, ADR-0089).

pub mod html;
pub mod image;
pub mod markdown;
pub mod office;
pub mod pdf;

use seeky_core::PreviewKind;

pub use office::read_office_preview;

/// Map a file extension to its preview kind (aligned with ADR-0078, ADR-0084, ADR-0088, and ADR-0089).
#[must_use]
pub fn preview_kind_for_ext(ext: &str) -> PreviewKind {
    let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    match normalized.as_str() {
        "pdf" => PreviewKind::Pdf,
        "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "bmp" => PreviewKind::Image,
        "md" | "markdown" => PreviewKind::Markdown,
        "html" | "htm" => PreviewKind::Html,
        "docx" | "odt" => PreviewKind::Document,
        "xlsx" | "xls" | "ods" => PreviewKind::Spreadsheet,
        "pptx" | "odp" => PreviewKind::Presentation,
        _ => PreviewKind::Text,
    }
}

/// Compute bounded `(width, height)` fitting both `max_width` and `max_pixels`
/// without upscaling past source dimensions.
#[must_use]
pub fn clamp_preview_dimensions(
    src_width: u32,
    src_height: u32,
    max_width: u32,
    max_pixels: u32,
) -> Option<(u32, u32)> {
    if src_width == 0 || src_height == 0 || max_width == 0 || max_pixels == 0 {
        return None;
    }
    let mut scale = 1.0_f64;
    if src_width > max_width {
        scale = f64::from(max_width) / f64::from(src_width);
    }
    let scaled_w = (f64::from(src_width) * scale).round().max(1.0);
    let scaled_h = (f64::from(src_height) * scale).round().max(1.0);
    let pixels = scaled_w * scaled_h;
    if pixels > f64::from(max_pixels) {
        let factor = (f64::from(max_pixels) / pixels).sqrt();
        scale *= factor;
    }
    let dst_w = (f64::from(src_width) * scale).floor().max(1.0) as u32;
    let dst_h = (f64::from(src_height) * scale).floor().max(1.0) as u32;
    if u64::from(dst_w).saturating_mul(u64::from(dst_h)) > u64::from(max_pixels) {
        return None;
    }
    Some((dst_w, dst_h))
}
