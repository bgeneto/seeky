//! One-page PDF rasterization through the PDFium binding `seeky-extract`
//! already owns (SPEC-0009-R16).
//!
//! Each call opens the document, renders that page at the requested DPI, and
//! drops the bitmap before returning. The driver applies the preprocessing
//! recipe, so this renderer does not resize.

use crate::formats::pdf::pdfium_library;
use crate::ocr::raster::{
    PageImage, PageRasterizer, RasterError, RasterRequest, exceeds_pixel_cap, pixels_for_points,
};
use pdfium_render::prelude::PdfRenderConfig;
use std::path::PathBuf;

/// Rasterizes one PDF page at a time through PDFium.
pub struct PdfiumRasterizer {
    library: PathBuf,
    pdf: PathBuf,
}

impl PdfiumRasterizer {
    /// Bind to the PDFium library the text extractor already uses.
    ///
    /// The first successful bind in the process wins, matching the text path.
    #[must_use]
    pub fn new(library: PathBuf, pdf: PathBuf) -> Self {
        Self { library, pdf }
    }
}

impl PageRasterizer for PdfiumRasterizer {
    fn page_count(&self) -> Result<u32, RasterError> {
        let pdfium = pdfium_library(&self.library).map_err(|_| RasterError::Render)?;
        let document = pdfium
            .load_pdf_from_file(&self.pdf, None)
            .map_err(|_| RasterError::Render)?;
        u32::try_from(document.pages().len()).map_err(|_| RasterError::Render)
    }

    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        if page == 0 || request.dpi == 0 {
            return Err(RasterError::Render);
        }
        let pdfium = pdfium_library(&self.library).map_err(|_| RasterError::Render)?;
        let document = pdfium
            .load_pdf_from_file(&self.pdf, None)
            .map_err(|_| RasterError::Render)?;
        let index = i32::try_from(page.saturating_sub(1)).map_err(|_| RasterError::Render)?;
        let pdf_page = document
            .pages()
            .get(index)
            .map_err(|_| RasterError::Render)?;
        let width =
            pixels_for_points(pdf_page.width().value, request.dpi).ok_or(RasterError::Render)?;
        let height =
            pixels_for_points(pdf_page.height().value, request.dpi).ok_or(RasterError::Render)?;
        if exceeds_pixel_cap(width, height, request.max_pixels) {
            return Err(RasterError::TooLarge);
        }
        let scale = f32::from(request.dpi) / 72.0;
        let rendered = pdf_page
            .render_with_config(&PdfRenderConfig::new().scale_page_by_factor(scale))
            .map_err(|_| RasterError::Render)?;
        let pixel_width = u32::try_from(rendered.width()).map_err(|_| RasterError::Render)?;
        let pixel_height = u32::try_from(rendered.height()).map_err(|_| RasterError::Render)?;
        if pixel_width == 0
            || pixel_height == 0
            || exceeds_pixel_cap(pixel_width, pixel_height, request.max_pixels)
        {
            return Err(if pixel_width == 0 || pixel_height == 0 {
                RasterError::Render
            } else {
                RasterError::TooLarge
            });
        }
        let rgba = rendered.as_rgba_bytes();
        let expected = u64::from(pixel_width)
            .saturating_mul(u64::from(pixel_height))
            .saturating_mul(4);
        if u64::try_from(rgba.len()).unwrap_or(u64::MAX) != expected {
            return Err(RasterError::Render);
        }
        let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
        for pixel in rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&pixel[..3]);
        }
        PageImage::new(
            page,
            pixel_width,
            pixel_height,
            rgb,
            request.dpi,
            request.preprocessing_version,
        )
    }
}
