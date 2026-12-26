//! PDFium page counting and clean base-page rendering for preview (SPEC-0002-R64, R65).

use crate::formats::pdf::pdfium_library;
use crate::preview::clamp_preview_dimensions;
use pdfium_render::prelude::{PdfDocument, PdfPageRenderRotation, PdfRenderConfig};
use seeky_core::{
    FileSignature, MAX_HIGHLIGHT_RECTS, MAX_MARKS, Mark, Marker, NormalizedRect,
    PREVIEW_MAX_PIXELS, PreviewPage, PreviewPageHighlights,
};
use std::path::{Path, PathBuf};

/// Identity key for the preview worker's single open-document slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfFileKey {
    pub path: PathBuf,
    pub modified_ns: i64,
    pub len: i64,
}

impl PdfFileKey {
    /// Build a cache key from the file's current filesystem metadata.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let signature = FileSignature::from_metadata(&metadata);
        Some(Self {
            path: path.to_path_buf(),
            modified_ns: signature.modified_ns,
            len: signature.size,
        })
    }
}

/// Single-slot open-document holder for the dedicated preview worker.
///
/// Generic over `D` so slot reuse and eviction on `(path, modified_ns, len)`
/// change are testable without PDFium.
pub struct PdfPreviewSlot<D> {
    open: Option<(PdfFileKey, D)>,
}

impl<D> Default for PdfPreviewSlot<D> {
    fn default() -> Self {
        Self::new()
    }
}

impl<D> PdfPreviewSlot<D> {
    #[must_use]
    pub const fn new() -> Self {
        Self { open: None }
    }

    /// Borrow the cached document when `key` matches, or drop the old slot and
    /// open the new one.
    pub fn get_or_open(
        &mut self,
        key: &PdfFileKey,
        open: impl FnOnce(&Path) -> Option<D>,
    ) -> Option<&D> {
        let matches = self.open.as_ref().is_some_and(|(cached, _)| cached == key);
        if !matches {
            self.open = None;
            let doc = open(&key.path)?;
            self.open = Some((key.clone(), doc));
        }
        self.open.as_ref().map(|(_, doc)| doc)
    }

    /// Clear the held document handle.
    pub fn evict(&mut self) {
        self.open = None;
    }
}

/// Clamp a 1-based requested page number into `1..=page_count`.
#[must_use]
pub const fn clamp_preview_page(requested: u32, page_count: u32) -> Option<u32> {
    if page_count == 0 {
        return None;
    }
    if requested < 1 {
        Some(1)
    } else if requested > page_count {
        Some(page_count)
    } else {
        Some(requested)
    }
}

/// Compute PDFium target `(width_px, height_px)` from page point dimensions,
/// honoring `max_width` and `max_pixels`.
#[must_use]
pub fn fit_pdf_page_pixels(
    width_pt: f32,
    height_pt: f32,
    max_width: u32,
    max_pixels: u32,
) -> Option<(u32, u32)> {
    if !width_pt.is_finite()
        || !height_pt.is_finite()
        || width_pt <= 0.0
        || height_pt <= 0.0
        || max_width == 0
        || max_pixels == 0
    {
        return None;
    }
    let scale = f64::from(max_width) / f64::from(width_pt);
    let mut dst_w = (f64::from(width_pt) * scale).round().max(1.0);
    let mut dst_h = (f64::from(height_pt) * scale).round().max(1.0);
    let pixels = dst_w * dst_h;
    if pixels > f64::from(max_pixels) {
        let factor = (f64::from(max_pixels) / pixels).sqrt();
        dst_w = (dst_w * factor).floor().max(1.0);
        dst_h = (dst_h * factor).floor().max(1.0);
    }
    let w = u32::try_from(dst_w as u64).ok()?;
    let h = u32::try_from(dst_h as u64).ok()?;
    if w == 0 || h == 0 || u64::from(w).saturating_mul(u64::from(h)) > u64::from(max_pixels) {
        return None;
    }
    Some((w, h))
}

/// Single-thread PDFium preview session holding one open-document slot
/// (SPEC-0002-R64, R65). Not `Send`/`Sync` because `PdfDocument` wraps raw
/// PDFium handles; lives on `seeky-engine`'s dedicated preview worker thread.
#[derive(Default)]
pub struct PdfPreviewSession {
    slot: PdfPreviewSlot<PdfDocument<'static>>,
}

impl PdfPreviewSession {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slot: PdfPreviewSlot::new(),
        }
    }

    /// Return the page count of `path`, reusing the held document handle when
    /// `(path, modified_ns, len)` is unchanged.
    #[must_use]
    pub fn page_count(&mut self, library: &Path, path: &Path) -> Option<u32> {
        let key = PdfFileKey::from_path(path)?;
        pdf_page_count(library, &key, &mut self.slot)
    }

    /// Render one clamped page of `path`, reusing the held document handle.
    #[must_use]
    pub fn render_page(
        &mut self,
        library: &Path,
        path: &Path,
        requested_page: u32,
        max_width: u32,
        max_pixels: u32,
    ) -> Option<PreviewPage> {
        let key = PdfFileKey::from_path(path)?;
        render_pdf_preview_page(
            library,
            &key,
            requested_page,
            max_width,
            max_pixels,
            &mut self.slot,
        )
    }

    /// Evict the currently held PDF document handle.
    pub fn evict(&mut self) {
        self.slot.evict();
    }

    /// Extract normalized `[0, 1]` top-left highlight boxes for the matches of
    /// `marks` on one clamped PDF page.
    #[must_use]
    pub fn page_highlights(
        &mut self,
        library: &Path,
        path: &Path,
        requested_page: u32,
        marks: &[Mark],
    ) -> Option<PreviewPageHighlights> {
        let key = PdfFileKey::from_path(path)?;
        pdf_page_highlights(library, &key, requested_page, marks, &mut self.slot)
    }
}

/// Page crop/media bounds in unrotated PDF user space (bottom-left origin).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBox {
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

const fn rotation_degrees(rotation: PdfPageRenderRotation) -> u16 {
    match rotation {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 90,
        PdfPageRenderRotation::Degrees180 => 180,
        PdfPageRenderRotation::Degrees270 => 270,
    }
}

/// Convert a PDF user-space character rectangle (bottom-left origin, Y upward)
/// inside `crop` with clockwise `rotation_deg` (`0`, `90`, `180`, `270`) into a
/// normalized `[0.0, 1.0]` rectangle in rendered top-left image space.
#[must_use]
pub fn pdf_rect_to_normalized_top_left(
    left: f32,
    bottom: f32,
    right: f32,
    top: f32,
    crop: PageBox,
    rotation_deg: u16,
) -> Option<NormalizedRect> {
    if ![
        left,
        bottom,
        right,
        top,
        crop.left,
        crop.bottom,
        crop.right,
        crop.top,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }
    let crop_w = crop.right - crop.left;
    let crop_h = crop.top - crop.bottom;
    if crop_w <= 0.0 || crop_h <= 0.0 {
        return None;
    }

    let min_x = left.min(right);
    let max_x = left.max(right);
    let min_y = bottom.min(top);
    let max_y = bottom.max(top);

    let u0 = ((min_x - crop.left) / crop_w).clamp(0.0, 1.0);
    let u1 = ((max_x - crop.left) / crop_w).clamp(0.0, 1.0);
    let v0 = ((min_y - crop.bottom) / crop_h).clamp(0.0, 1.0);
    let v1 = ((max_y - crop.bottom) / crop_h).clamp(0.0, 1.0);

    let (x0, y0, x1, y1) = match rotation_deg % 360 {
        90 => (v0, u0, v1, u1),
        180 => (1.0 - u1, v0, 1.0 - u0, v1),
        270 => (1.0 - v1, 1.0 - u1, 1.0 - v0, 1.0 - u0),
        _ => (u0, 1.0 - v1, u1, 1.0 - v0),
    };

    let rx = x0.min(x1).clamp(0.0, 1.0);
    let ry = y0.min(y1).clamp(0.0, 1.0);
    let rx2 = x0.max(x1).clamp(0.0, 1.0);
    let ry2 = y0.max(y1).clamp(0.0, 1.0);
    let width = rx2 - rx;
    let height = ry2 - ry;
    if width <= 1e-6 || height <= 1e-6 {
        return None;
    }

    Some(NormalizedRect {
        x: rx,
        y: ry,
        width,
        height,
    })
}

/// Merge adjacent normalized boxes belonging to the same line of text inside one
/// matched phrase/token so overlays look like continuous strokes instead of per-glyph fragments.
#[must_use]
pub fn merge_line_rects(rects: &[NormalizedRect]) -> Vec<NormalizedRect> {
    let mut merged: Vec<NormalizedRect> = Vec::new();
    for &rect in rects {
        if let Some(last) = merged.last_mut() {
            let last_cy = last.y + last.height * 0.5;
            let curr_cy = rect.y + rect.height * 0.5;
            let max_h = last.height.max(rect.height);
            let same_row = (last_cy - curr_cy).abs() <= max_h * 0.55;
            let vert_overlap =
                (last.y + last.height).min(rect.y + rect.height) - last.y.max(rect.y);
            let gap = rect.x - (last.x + last.width);
            let reverse_gap = last.x - (rect.x + rect.width);
            let horizontally_adjacent = gap <= max_h * 1.8
                && reverse_gap <= max_h * 1.8
                && gap >= -last.width.max(rect.width);
            if same_row && vert_overlap >= 0.0 && horizontally_adjacent {
                let nx0 = last.x.min(rect.x).clamp(0.0, 1.0);
                let ny0 = last.y.min(rect.y).clamp(0.0, 1.0);
                let nx1 = (last.x + last.width)
                    .max(rect.x + rect.width)
                    .clamp(0.0, 1.0);
                let ny1 = (last.y + last.height)
                    .max(rect.y + rect.height)
                    .clamp(0.0, 1.0);
                *last = NormalizedRect {
                    x: nx0,
                    y: ny0,
                    width: nx1 - nx0,
                    height: ny1 - ny0,
                };
                continue;
            }
        }
        merged.push(rect);
    }
    merged
}

/// Pure character-box matcher over extracted PDFium characters and their
/// unrotated user-space bounding rectangles.
#[must_use]
pub fn highlight_rects_for_chars(
    chars: &[char],
    boxes: &[Option<[f32; 4]>],
    crop: PageBox,
    rotation_deg: u16,
    marks: &[Mark],
) -> (bool, Vec<NormalizedRect>) {
    let has_text_layer = chars.iter().any(|ch| !ch.is_whitespace());
    if !has_text_layer {
        return (false, Vec::new());
    }
    let marks = &marks[..marks.len().min(MAX_MARKS)];
    let ranges = Marker::new(marks).ranges(chars, MAX_HIGHLIGHT_RECTS);
    if ranges.is_empty() {
        return (true, Vec::new());
    }

    let mut out = Vec::new();
    for (start, end) in ranges {
        let mut match_rects = Vec::new();
        for idx in start..end.min(boxes.len()) {
            if chars[idx].is_whitespace() {
                continue;
            }
            let Some([left, bottom, right, top]) = boxes[idx] else {
                continue;
            };
            if let Some(rect) =
                pdf_rect_to_normalized_top_left(left, bottom, right, top, crop, rotation_deg)
            {
                match_rects.push(rect);
            }
        }
        for rect in merge_line_rects(&match_rects) {
            out.push(rect);
            if out.len() >= MAX_HIGHLIGHT_RECTS {
                return (true, out);
            }
        }
    }
    (true, out)
}

/// Extract highlight rectangles for `marks` on one clamped PDF page using
/// PDFium `PdfPageText::chars()`.
#[must_use]
pub fn pdf_page_highlights(
    library: &Path,
    key: &PdfFileKey,
    requested_page: u32,
    marks: &[Mark],
    slot: &mut PdfPreviewSlot<PdfDocument<'static>>,
) -> Option<PreviewPageHighlights> {
    let pdfium = pdfium_library(library).ok()?;
    let doc = slot.get_or_open(key, |path| pdfium.load_pdf_from_file(path, None).ok())?;
    let page_count = u32::try_from(doc.pages().len()).ok()?;
    let page = clamp_preview_page(requested_page, page_count)?;
    let index = i32::try_from(page - 1).ok()?;
    let pdf_page = doc.pages().get(index).ok()?;

    let rotation_deg = pdf_page.rotation().map(rotation_degrees).unwrap_or(0);
    let boundary_rect = pdf_page
        .boundaries()
        .crop()
        .or_else(|_| pdf_page.boundaries().media())
        .map(|box_bounds| box_bounds.bounds);
    let crop = match boundary_rect {
        Ok(bounds) => PageBox {
            left: bounds.left().value,
            bottom: bounds.bottom().value,
            right: bounds.right().value,
            top: bounds.top().value,
        },
        Err(_) => PageBox {
            left: 0.0,
            bottom: 0.0,
            right: pdf_page.width().value,
            top: pdf_page.height().value,
        },
    };

    let Ok(text_page) = pdf_page.text() else {
        return Some(PreviewPageHighlights {
            page,
            page_count,
            has_text_layer: false,
            rects: Vec::new(),
        });
    };

    let mut chars = Vec::new();
    let mut boxes = Vec::new();
    for ch in text_page.chars().iter() {
        let Some(unicode) = ch.unicode_char() else {
            continue;
        };
        let bounds = ch.loose_bounds().ok().map(|r| {
            [
                r.left().value,
                r.bottom().value,
                r.right().value,
                r.top().value,
            ]
        });
        chars.push(unicode);
        boxes.push(bounds);
    }

    let (has_text_layer, rects) =
        highlight_rects_for_chars(&chars, &boxes, crop, rotation_deg, marks);
    Some(PreviewPageHighlights {
        page,
        page_count,
        has_text_layer,
        rects,
    })
}

/// Return the page count of a PDF using PDFium and the worker's open slot.
#[must_use]
pub fn pdf_page_count(
    library: &Path,
    key: &PdfFileKey,
    slot: &mut PdfPreviewSlot<PdfDocument<'static>>,
) -> Option<u32> {
    let pdfium = pdfium_library(library).ok()?;
    let doc = slot.get_or_open(key, |path| pdfium.load_pdf_from_file(path, None).ok())?;
    u32::try_from(doc.pages().len()).ok()
}

/// Render one clamped page of a PDF to RGB8 without baked-in highlights.
#[must_use]
pub fn render_pdf_preview_page(
    library: &Path,
    key: &PdfFileKey,
    requested_page: u32,
    max_width: u32,
    max_pixels: u32,
    slot: &mut PdfPreviewSlot<PdfDocument<'static>>,
) -> Option<PreviewPage> {
    let capped_pixels = max_pixels.min(PREVIEW_MAX_PIXELS);
    if max_width == 0 || capped_pixels == 0 {
        return None;
    }
    let pdfium = pdfium_library(library).ok()?;
    let doc = slot.get_or_open(key, |path| pdfium.load_pdf_from_file(path, None).ok())?;
    let page_count = u32::try_from(doc.pages().len()).ok()?;
    let page = clamp_preview_page(requested_page, page_count)?;
    let index = i32::try_from(page - 1).ok()?;
    let pdf_page = doc.pages().get(index).ok()?;

    let (target_w, target_h) = fit_pdf_page_pixels(
        pdf_page.width().value,
        pdf_page.height().value,
        max_width,
        capped_pixels,
    )?;
    let scale = (target_w as f32) / pdf_page.width().value.max(1.0);
    let rendered = pdf_page
        .render_with_config(&PdfRenderConfig::new().scale_page_by_factor(scale))
        .ok()?;
    let rendered_w = u32::try_from(rendered.width()).ok()?;
    let rendered_h = u32::try_from(rendered.height()).ok()?;
    if rendered_w == 0 || rendered_h == 0 {
        return None;
    }
    let rgba = rendered.as_rgba_bytes();
    let expected_rgba = usize::try_from(rendered_w)
        .ok()?
        .checked_mul(usize::try_from(rendered_h).ok()?)?
        .checked_mul(4)?;
    if rgba.len() != expected_rgba {
        return None;
    }
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for pixel in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&pixel[..3]);
    }

    // Defensive check in case PDFium rounded a pixel dimension past the ceiling.
    if u64::from(rendered_w).saturating_mul(u64::from(rendered_h)) > u64::from(capped_pixels) {
        let (safe_w, safe_h) =
            clamp_preview_dimensions(rendered_w, rendered_h, max_width, capped_pixels)?;
        let image = image::RgbImage::from_raw(rendered_w, rendered_h, rgb)?;
        let downscaled = image::DynamicImage::ImageRgb8(image).resize_exact(
            safe_w,
            safe_h,
            image::imageops::FilterType::Triangle,
        );
        let rgb8 = downscaled.to_rgb8();
        return Some(PreviewPage {
            page,
            page_count,
            width: rgb8.width(),
            height: rgb8.height(),
            rgb: rgb8.into_raw(),
        });
    }

    let _ = target_h;
    Some(PreviewPage {
        page,
        page_count,
        width: rendered_w,
        height: rendered_h,
        rgb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use seeky_core::MAX_MARKS;

    // SPEC-0002-R65
    #[test]
    fn preview_page_clamps_page_to_document_range() {
        assert_eq!(clamp_preview_page(0, 12), Some(1));
        assert_eq!(clamp_preview_page(1, 12), Some(1));
        assert_eq!(clamp_preview_page(5, 12), Some(5));
        assert_eq!(clamp_preview_page(99, 12), Some(12));
        assert_eq!(clamp_preview_page(1, 0), None);
    }

    // SPEC-0002-R65
    #[test]
    fn preview_page_reuses_open_pdf_across_page_flips_and_evicts_on_change() {
        let mut opens = 0usize;
        let mut slot: PdfPreviewSlot<&'static str> = PdfPreviewSlot::new();
        let key_v1 = PdfFileKey {
            path: PathBuf::from("report.pdf"),
            modified_ns: 1_000,
            len: 500,
        };
        for _ in 1..=5 {
            let doc = slot
                .get_or_open(&key_v1, |_| {
                    opens += 1;
                    Some("v1")
                })
                .expect("open v1");
            assert_eq!(*doc, "v1");
        }
        assert_eq!(opens, 1, "consecutive page flips reuse open handle");

        // File modification or size change evicts and reopens.
        let key_v2 = PdfFileKey {
            path: PathBuf::from("report.pdf"),
            modified_ns: 2_000,
            len: 500,
        };
        let doc2 = slot
            .get_or_open(&key_v2, |_| {
                opens += 1;
                Some("v2")
            })
            .expect("reopen v2");
        assert_eq!(*doc2, "v2");
        assert_eq!(opens, 2);

        // Another document evicts the previous one.
        let key_other = PdfFileKey {
            path: PathBuf::from("other.pdf"),
            modified_ns: 1_000,
            len: 200,
        };
        let doc3 = slot
            .get_or_open(&key_other, |_| {
                opens += 1;
                Some("other")
            })
            .expect("open other");
        assert_eq!(*doc3, "other");
        assert_eq!(opens, 3);

        slot.evict();
        let _ = slot.get_or_open(&key_other, |_| {
            opens += 1;
            Some("other-reopened")
        });
        assert_eq!(opens, 4);
    }

    // SPEC-0002-R65
    #[test]
    fn preview_page_respects_pixel_caps() {
        let (w, h) = fit_pdf_page_pixels(612.0, 792.0, 4000, PREVIEW_MAX_PIXELS).expect("fit");
        assert!(
            u64::from(w) * u64::from(h) <= u64::from(PREVIEW_MAX_PIXELS),
            "{w}x{h} must fit 6M pixel cap"
        );
        let (small_w, small_h) =
            fit_pdf_page_pixels(612.0, 792.0, 800, PREVIEW_MAX_PIXELS).expect("800w");
        assert_eq!(small_w, 800);
        assert!(small_h > 1000 && small_h < 1100);
        assert!(fit_pdf_page_pixels(0.0, 792.0, 800, PREVIEW_MAX_PIXELS).is_none());
        assert!(fit_pdf_page_pixels(612.0, 792.0, 0, PREVIEW_MAX_PIXELS).is_none());
    }

    fn mark(text: &str) -> Mark {
        Mark {
            text: text.into(),
            start: false,
        }
    }

    fn glyph_boxes_for_line(
        text: &str,
        y_bottom: f32,
        y_top: f32,
    ) -> (Vec<char>, Vec<Option<[f32; 4]>>) {
        let chars: Vec<char> = text.chars().collect();
        let mut boxes = Vec::with_capacity(chars.len());
        for (idx, ch) in chars.iter().enumerate() {
            if ch.is_whitespace() {
                boxes.push(None);
            } else {
                let x0 = 50.0 + (idx as f32) * 10.0;
                boxes.push(Some([x0, y_bottom, x0 + 9.0, y_top]));
            }
        }
        (chars, boxes)
    }

    // SPEC-0002-R66
    #[test]
    fn pdf_preview_highlights_literal_and_folded_terms() {
        let (chars, boxes) = glyph_boxes_for_line("Relatório Anual de Orçamento", 700.0, 712.0);
        let crop = PageBox {
            left: 0.0,
            bottom: 0.0,
            right: 500.0,
            top: 800.0,
        };
        let marks = [mark("relatorio"), mark("ORC\u{0327}AMENTO")];
        let (has_text, rects) = highlight_rects_for_chars(&chars, &boxes, crop, 0, &marks);
        assert!(has_text);
        assert_eq!(
            rects.len(),
            2,
            "expected 2 merged word rects, got {rects:?}"
        );
        // First match is "Relatório" (9 chars merged into one rect).
        assert!((rects[0].x - 50.0 / 500.0).abs() < 1e-4);
        assert!((rects[0].y - (1.0 - 712.0 / 800.0)).abs() < 1e-4);
        assert!((rects[0].width - 89.0 / 500.0).abs() < 1e-4);
        // Second match is "Orçamento".
        assert!(rects[1].x > rects[0].x + rects[0].width);
    }

    // SPEC-0002-R66
    #[test]
    fn pdf_preview_highlight_rects_stay_normalized_and_handle_rotation_and_cropbox() {
        let crop = PageBox {
            left: 100.0,
            bottom: 50.0,
            right: 500.0,
            top: 650.0,
        };
        // Unrotated top-left point in CropBox: x in [100, 140] (u=[0.0, 0.1]),
        // y in [590, 650] (v=[0.9, 1.0]).
        let mut all_rects = Vec::new();
        for rotation in [0u16, 90, 180, 270] {
            let rect = pdf_rect_to_normalized_top_left(100.0, 590.0, 140.0, 650.0, crop, rotation)
                .expect("valid rect");
            assert!(rect.x >= 0.0 && rect.x <= 1.0);
            assert!(rect.y >= 0.0 && rect.y <= 1.0);
            assert!(rect.width > 0.0 && rect.x + rect.width <= 1.0 + 1e-5);
            assert!(rect.height > 0.0 && rect.y + rect.height <= 1.0 + 1e-5);
            all_rects.push((rotation, rect));
        }

        // Verify exact rotated quadrant positions for top-left unrotated corner (u=[0,0.1], v=[0.9,1]):
        // 0° -> top-left (x=0.0, y=0.0)
        assert!((all_rects[0].1.x - 0.0).abs() < 1e-4);
        assert!((all_rects[0].1.y - 0.0).abs() < 1e-4);
        // 90° clockwise -> moves to top-right (x=0.9, y=0.0)
        assert!((all_rects[1].1.x - 0.9).abs() < 1e-4);
        assert!((all_rects[1].1.y - 0.0).abs() < 1e-4);
        // 180° -> moves to bottom-right (x=0.9, y=0.9)
        assert!((all_rects[2].1.x - 0.9).abs() < 1e-4);
        assert!((all_rects[2].1.y - 0.9).abs() < 1e-4);
        // 270° clockwise -> moves to bottom-left (x=0.0, y=0.9)
        assert!((all_rects[3].1.x - 0.0).abs() < 1e-4);
        assert!((all_rects[3].1.y - 0.9).abs() < 1e-4);

        // Out-of-bounds glyphs are clamped cleanly to [0.0, 1.0].
        let clamped =
            pdf_rect_to_normalized_top_left(-200.0, 0.0, 999.0, 999.0, crop, 0).expect("clamped");
        assert_eq!(clamped.x, 0.0);
        assert_eq!(clamped.y, 0.0);
        assert!((clamped.width - 1.0).abs() < 1e-5);
        assert!((clamped.height - 1.0).abs() < 1e-5);
    }

    // SPEC-0002-R66
    #[test]
    fn pdf_preview_without_a_text_layer_returns_no_highlights() {
        let crop = PageBox {
            left: 0.0,
            bottom: 0.0,
            right: 612.0,
            top: 792.0,
        };
        let (has_text, rects) =
            highlight_rects_for_chars(&[' ', '\n'], &[None, None], crop, 0, &[mark("budget")]);
        assert!(!has_text);
        assert!(rects.is_empty());
    }

    // SPEC-0002-R66
    #[test]
    fn pdf_preview_semantic_only_hit_gets_no_invented_mark() {
        let (chars, boxes) = glyph_boxes_for_line(
            "Quarterly revenue exceeded forecast projections.",
            700.0,
            712.0,
        );
        let crop = PageBox {
            left: 0.0,
            bottom: 0.0,
            right: 612.0,
            top: 792.0,
        };
        // Semantic query matches conceptually without literal/folded overlap;
        // an empty list or a mark that is not in the text yields no rectangle.
        let (has_text, empty_rects) = highlight_rects_for_chars(&chars, &boxes, crop, 0, &[]);
        assert!(has_text);
        assert!(empty_rects.is_empty());

        let (_, synonym_rects) =
            highlight_rects_for_chars(&chars, &boxes, crop, 0, &[mark("orcamento")]);
        assert!(synonym_rects.is_empty());
    }

    // SPEC-0002-R66
    #[test]
    fn pdf_preview_highlight_terms_and_rects_are_bounded() {
        let mut text = String::new();
        for _ in 0..300 {
            text.push_str("needle ");
        }
        let (chars, boxes) = glyph_boxes_for_line(&text, 700.0, 712.0);
        let crop = PageBox {
            left: 0.0,
            bottom: 0.0,
            right: 25_000.0,
            top: 800.0,
        };
        // Of more than 64 marks only the first 64 count; more than 128 matches
        // are capped.
        let mut marks: Vec<Mark> = (0..MAX_MARKS)
            .map(|idx| mark(&format!("absent_{idx}")))
            .collect();
        marks[0] = mark("needle");
        let (has_text, rects) = highlight_rects_for_chars(&chars, &boxes, crop, 0, &marks);
        assert!(has_text);
        assert_eq!(rects.len(), MAX_HIGHLIGHT_RECTS);

        marks[0] = mark("absent");
        marks.push(mark("needle"));
        let (_, beyond_ignored) = highlight_rects_for_chars(&chars, &boxes, crop, 0, &marks);
        assert!(beyond_ignored.is_empty());
    }

    // SPEC-0002-R66, R76
    #[test]
    fn pdf_preview_marks_a_plural_and_no_part_of_a_word() {
        let (chars, boxes) = glyph_boxes_for_line("Os contratos, o atacado e a data", 700.0, 712.0);
        let crop = PageBox {
            left: 0.0,
            bottom: 0.0,
            right: 612.0,
            top: 792.0,
        };
        let marks = [mark("contratos"), mark("ata")];
        let (_, rects) = highlight_rects_for_chars(&chars, &boxes, crop, 0, &marks);
        assert_eq!(rects.len(), 1, "{rects:?}");
        // "contratos": nine boxes from the fourth on.
        assert!((rects[0].x - 80.0 / 612.0).abs() < 1e-4);
        assert!((rects[0].width - 89.0 / 612.0).abs() < 1e-4);
    }

    proptest! {
        // SPEC-0002-R76: any text and any marks.
        #[test]
        fn any_text_and_marks_give_sorted_separate_ranges_inside_the_text(
            // Mostly a few letters, so that marks are found and overlap.
            text in "(a|b| |a|b| |索|引|-|\u{301}|[áẞ\u{130}ไ่.]|\\PC){0,40}",
            marks in proptest::collection::vec(
                ("(a|b| |a|b|索|引|[ásßไ.\\-]|\\PC){0,4}", proptest::bool::ANY),
                0..8,
            ),
            max in 0_usize..10,
        ) {
            let chars: Vec<char> = text.chars().collect();
            let marks: Vec<Mark> = marks
                .into_iter()
                .map(|(text, start)| Mark { text, start })
                .collect();
            let ranges = Marker::new(&marks).ranges(&chars, max);
            prop_assert!(ranges.len() <= max);
            let mut after = 0;
            for (n, &(start, end)) in ranges.iter().enumerate() {
                prop_assert!(n == 0 || start > after, "{ranges:?}");
                prop_assert!(start < end && end <= chars.len(), "{ranges:?}");
                after = end;
            }
        }
    }
}
