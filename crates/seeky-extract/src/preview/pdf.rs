//! PDFium page counting and clean base-page rendering for preview (SPEC-0002-R64, R65).

use crate::formats::pdf::pdfium_library;
use crate::preview::clamp_preview_dimensions;
use pdfium_render::prelude::{PdfDocument, PdfRenderConfig};
use seeky_core::{FileSignature, PREVIEW_MAX_PIXELS, PreviewPage};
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
}
