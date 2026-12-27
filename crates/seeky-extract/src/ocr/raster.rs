//! Candidate-only page rasterization (SPEC-0009-R16).
//!
//! One render call produces one page. Non-candidates are never rendered.
//! The driver keeps at most `ocr.concurrency` page images alive, then applies
//! the manifest recipe's spatial size. Channel normalization (mean, std,
//! layout) stays with the OCR session: `ImageInput::Rgb8` is unnormalized RGB.

use seeky_core::{ImagePreprocessingSpec, Interpolation, ResizePolicy};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long the drawing of a page usually may take (SPEC-0009-R18).
pub const USUAL_PAGE_TIME: Duration = Duration::from_secs(20);

/// Raster settings for one OCR pass. Values are the caller's configuration.
#[derive(Clone, Debug)]
pub struct OcrRasterConfig {
    /// `ocr.page_dpi`. Provisional default 300.
    pub dpi: u16,
    /// `ocr.concurrency`. At least one slot is used so a page can be rendered.
    pub concurrency: u8,
    /// `ocr.max_pixels_per_page`.
    pub max_pixels_per_page: u32,
    /// `ocr.preprocessing_version`, recorded on the page image.
    pub preprocessing_version: u32,
    /// Manifest preprocessing recipe. `None` keeps the DPI-sized RGB raster.
    pub recipe: Option<ImagePreprocessingSpec>,
}

impl OcrRasterConfig {
    /// Provisional defaults from SPEC-0009 §4.5. The recipe is supplied by the
    /// active manifest, not compiled in.
    #[must_use]
    pub fn provisional() -> Self {
        Self {
            dpi: 300,
            concurrency: 1,
            max_pixels_per_page: 16_777_216,
            preprocessing_version: 1,
            recipe: None,
        }
    }

    /// The request a renderer sees for this config.
    #[must_use]
    pub fn request(&self) -> RasterRequest<'_> {
        RasterRequest {
            dpi: self.dpi,
            max_pixels: self.max_pixels_per_page,
            preprocessing_version: self.preprocessing_version,
            recipe: self.recipe.as_ref(),
            time: USUAL_PAGE_TIME,
        }
    }
}

/// What one render call is asked to produce.
#[derive(Clone, Copy, Debug)]
pub struct RasterRequest<'a> {
    /// Target DPI. PDF points are 1/72 inch.
    pub dpi: u16,
    /// Pixel cap checked before a bitmap is kept.
    pub max_pixels: u32,
    /// Preprocessing version recorded on the page.
    pub preprocessing_version: u32,
    /// Spatial recipe. The renderer returns a DPI raster; the driver resizes.
    pub recipe: Option<&'a ImagePreprocessingSpec>,
    /// How long the drawing of the page may take, waiting included.
    pub time: Duration,
}

/// One rendered page. Pixels are not included in `Debug`.
pub struct PageImage {
    /// One-based page number.
    pub page: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGB8, length `width * height * 3`.
    pub rgb: Vec<u8>,
    /// DPI the raster was requested at.
    pub dpi: u16,
    /// Preprocessing version from the config.
    pub preprocessing_version: u32,
    tracker: Option<FlightGuard>,
}

impl std::fmt::Debug for PageImage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PageImage")
            .field("page", &self.page)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgb.len())
            .field("dpi", &self.dpi)
            .finish()
    }
}

impl PageImage {
    /// Build a page image whose buffer matches `width * height * 3`.
    pub fn new(
        page: u32,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
        dpi: u16,
        preprocessing_version: u32,
    ) -> Result<Self, RasterError> {
        if width == 0 || height == 0 || !rgb_len_matches(width, height, rgb.len()) {
            return Err(RasterError::Render);
        }
        Ok(Self {
            page,
            width,
            height,
            rgb,
            dpi,
            preprocessing_version,
            tracker: None,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn tracked(
        page: u32,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
        dpi: u16,
        preprocessing_version: u32,
        flight: &Arc<Flight>,
    ) -> Result<Self, RasterError> {
        let mut image = Self::new(page, width, height, rgb, dpi, preprocessing_version)?;
        image.tracker = Some(flight.enter());
        Ok(image)
    }

    #[must_use]
    pub fn byte_len(&self) -> u64 {
        u64::try_from(self.rgb.len()).unwrap_or(u64::MAX)
    }
}

/// Counts live [`PageImage`] values for the concurrency tests.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct Flight {
    current: AtomicUsize,
    high: AtomicUsize,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Flight {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            current: AtomicUsize::new(0),
            high: AtomicUsize::new(0),
        })
    }

    pub(crate) fn current(&self) -> usize {
        self.current.load(Ordering::SeqCst)
    }

    pub(crate) fn high(&self) -> usize {
        self.high.load(Ordering::SeqCst)
    }

    fn enter(self: &Arc<Self>) -> FlightGuard {
        let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.high.fetch_max(now, Ordering::SeqCst);
        FlightGuard {
            flight: Arc::clone(self),
        }
    }
}

struct FlightGuard {
    flight: Arc<Flight>,
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        self.flight.current.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Why one page was not rasterized. No path and no pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RasterError {
    /// The file cannot be read right now: another program holds it, or its disk
    /// went away. This says nothing about the page.
    Unreadable(std::io::ErrorKind),
    /// PDFium or the page could not be rendered.
    Render,
    /// The library that reads the pages is missing or does not load. This says
    /// nothing about the file.
    NoReader,
    /// The DPI size or the recipe canvas exceeds the pixel cap.
    TooLarge,
    /// The page took longer than its time.
    Timeout,
}

/// One candidate's raster result. The image itself is not retained here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RasterAttempt {
    /// The page was rendered and handed to the callback.
    Rendered { page: u32 },
    /// The page was a candidate and the renderer refused it.
    Failed { page: u32, error: RasterError },
}

/// Renders exactly one page per call (SPEC-0009-R16).
pub trait PageRasterizer: Send + Sync {
    /// Rasterize `page` (1-based) at `request.dpi`. Do not resize to the recipe.
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError>;

    /// How many pages the document has, so the OCR pass can tell an empty page
    /// from a page it never considered (SPEC-0009-R11, R18).
    ///
    /// # Errors
    ///
    /// A typed [`RasterError`] when the document cannot be opened; never a
    /// panic and never a guessed count.
    fn page_count(&self) -> Result<u32, RasterError>;
}

/// What one candidate step produced. `E` is the file-level abort of the guard.
pub(crate) enum RasterStep<E> {
    Ready(PageImage),
    Failed(RasterError),
    Stop(E),
}

/// Attempts plus an optional file-level stop.
pub(crate) struct RasterDrive<E> {
    pub attempts: Vec<RasterAttempt>,
    pub stopped: Option<E>,
}

/// Rasterize only `candidates`, one page per call, holding at most
/// `config.concurrency` images.
pub fn rasterize_candidates(
    pages: &[u32],
    candidates: &[u32],
    rasterizer: &dyn PageRasterizer,
    config: &OcrRasterConfig,
    on_page: impl FnMut(&PageImage),
) -> Vec<RasterAttempt> {
    drive_candidates(
        pages,
        candidates,
        config,
        |page, request| -> RasterStep<()> {
            match rasterizer.render(page, request) {
                Ok(image) => RasterStep::Ready(image),
                Err(error) => RasterStep::Failed(error),
            }
        },
        on_page,
    )
    .attempts
}

pub(crate) fn drive_candidates<E>(
    pages: &[u32],
    candidates: &[u32],
    config: &OcrRasterConfig,
    mut step: impl FnMut(u32, &RasterRequest<'_>) -> RasterStep<E>,
    mut on_page: impl FnMut(&PageImage),
) -> RasterDrive<E> {
    let request = config.request();
    let slots = usize::from(config.concurrency.max(1));
    let mut held: Vec<PageImage> = Vec::new();
    let mut drive = RasterDrive {
        attempts: Vec::new(),
        stopped: None,
    };
    for page in selected_pages(pages, candidates) {
        while held.len() >= slots {
            held.remove(0);
        }
        match step(page, &request) {
            RasterStep::Stop(error) => {
                drive.stopped = Some(error);
                break;
            }
            RasterStep::Failed(error) => drive.attempts.push(RasterAttempt::Failed { page, error }),
            RasterStep::Ready(image) => match apply_spatial_recipe(image, &request) {
                Ok(image) => {
                    on_page(&image);
                    drive.attempts.push(RasterAttempt::Rendered { page });
                    held.push(image);
                }
                Err(error) => drive.attempts.push(RasterAttempt::Failed { page, error }),
            },
        }
    }
    drive
}

fn selected_pages(pages: &[u32], candidates: &[u32]) -> Vec<u32> {
    let mut chosen = Vec::new();
    for page in pages {
        if *page == 0 || !candidates.contains(page) || chosen.contains(page) {
            continue;
        }
        chosen.push(*page);
    }
    chosen
}

/// Pixel size of a PDF length at `dpi`. `None` when the input cannot be a page.
#[must_use]
pub fn pixels_for_points(points: f32, dpi: u16) -> Option<u32> {
    if !points.is_finite() || points <= 0.0 || dpi == 0 {
        return None;
    }
    let pixels = (f64::from(points) * f64::from(dpi) / 72.0).round();
    if !pixels.is_finite() || pixels < 1.0 || pixels > f64::from(u32::MAX) {
        return None;
    }
    u32::try_from(pixels as u64).ok()
}

/// The scale at which a page of `width` by `height` points is drawn: `dpi`,
/// or less when that gives more than `max_pixels` (SPEC-0009-R16, ADR-0107).
/// `None` when the input cannot be a page.
pub(crate) fn page_scale(width: f32, height: f32, dpi: u16, max_pixels: u32) -> Option<f32> {
    let (full_w, full_h) = (
        pixels_for_points(width, dpi)?,
        pixels_for_points(height, dpi)?,
    );
    if !exceeds_pixel_cap(full_w, full_h, max_pixels) {
        // Exactly this value: stored page hashes depend on the pixels.
        return Some(f32::from(dpi) / 72.0);
    }
    // The positive root of (width * s + 1) * (height * s + 1) = max_pixels.
    // The renderer rounds each side; one more pixel on each leaves room.
    let (sum, area) = (
        f64::from(width) + f64::from(height),
        f64::from(width) * f64::from(height),
    );
    let root = (sum * sum + 4.0 * area * (f64::from(max_pixels) - 1.0)).sqrt();
    let scale = ((root - sum) / (2.0 * area)) as f32;
    (scale > 0.0).then_some(scale)
}

pub(crate) fn exceeds_pixel_cap(width: u32, height: u32, cap: u32) -> bool {
    match u64::from(width).checked_mul(u64::from(height)) {
        Some(pixels) => pixels > u64::from(cap),
        None => true,
    }
}

fn rgb_len_matches(width: u32, height: u32, len: usize) -> bool {
    let expected = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(3);
    u64::try_from(len).unwrap_or(u64::MAX) == expected
}

pub(crate) fn apply_spatial_recipe(
    image: PageImage,
    request: &RasterRequest<'_>,
) -> Result<PageImage, RasterError> {
    let PageImage {
        page,
        width,
        height,
        rgb,
        dpi,
        preprocessing_version,
        tracker,
    } = image;
    let Some(recipe) = request.recipe else {
        if exceeds_pixel_cap(width, height, request.max_pixels) {
            return Err(RasterError::TooLarge);
        }
        return Ok(PageImage {
            page,
            width,
            height,
            rgb,
            dpi,
            preprocessing_version,
            tracker,
        });
    };
    if recipe.width == 0 || recipe.height == 0 {
        return Err(RasterError::Render);
    }
    if exceeds_pixel_cap(recipe.width, recipe.height, request.max_pixels) {
        return Err(RasterError::TooLarge);
    }
    let source = image::RgbImage::from_raw(width, height, rgb).ok_or(RasterError::Render)?;
    let resized = resize_to_canvas(&source, recipe)?;
    let (width, height) = resized.dimensions();
    Ok(PageImage {
        page,
        width,
        height,
        rgb: resized.into_raw(),
        dpi,
        preprocessing_version,
        tracker,
    })
}

fn filter_for(interpolation: Interpolation) -> image::imageops::FilterType {
    match interpolation {
        Interpolation::Bilinear => image::imageops::FilterType::Triangle,
        Interpolation::Bicubic => image::imageops::FilterType::CatmullRom,
    }
}

fn resize_to_canvas(
    source: &image::RgbImage,
    recipe: &ImagePreprocessingSpec,
) -> Result<image::RgbImage, RasterError> {
    let filter = filter_for(recipe.interpolation);
    let (canvas_w, canvas_h) = (recipe.width, recipe.height);
    match recipe.resize_policy {
        ResizePolicy::Exact => {
            if source.dimensions() == (canvas_w, canvas_h) {
                return Ok(source.clone());
            }
            Ok(image::imageops::resize(source, canvas_w, canvas_h, filter))
        }
        ResizePolicy::ShortestEdge | ResizePolicy::LongestEdge | ResizePolicy::Letterbox => {
            let (source_w, source_h) = source.dimensions();
            let (scaled_w, scaled_h) = match recipe.resize_policy {
                ResizePolicy::ShortestEdge => {
                    scale_to_edge(source_w, source_h, canvas_w.min(canvas_h), true)
                }
                ResizePolicy::LongestEdge => {
                    scale_to_edge(source_w, source_h, canvas_w.max(canvas_h), false)
                }
                ResizePolicy::Letterbox => letterbox_size(source_w, source_h, canvas_w, canvas_h),
                ResizePolicy::Exact => (canvas_w, canvas_h),
            };
            let scaled = if source.dimensions() == (scaled_w, scaled_h) {
                source.clone()
            } else {
                image::imageops::resize(source, scaled_w.max(1), scaled_h.max(1), filter)
            };
            Ok(place_on_canvas(&scaled, canvas_w, canvas_h))
        }
    }
}

fn scale_to_edge(width: u32, height: u32, target: u32, shortest: bool) -> (u32, u32) {
    let short_side = width.min(height).max(1);
    let long_side = width.max(height).max(1);
    let reference = if shortest { short_side } else { long_side };
    if target == 0 {
        return (1, 1);
    }
    let width_scaled = u64::from(width.max(1)) * u64::from(target) / u64::from(reference);
    let height_scaled = u64::from(height.max(1)) * u64::from(target) / u64::from(reference);
    (
        u32::try_from(width_scaled.max(1)).unwrap_or(u32::MAX),
        u32::try_from(height_scaled.max(1)).unwrap_or(u32::MAX),
    )
}

fn letterbox_size(width: u32, height: u32, canvas_w: u32, canvas_h: u32) -> (u32, u32) {
    let width = width.max(1);
    let height = height.max(1);
    let scale =
        (f64::from(canvas_w) / f64::from(width)).min(f64::from(canvas_h) / f64::from(height));
    let scaled_w = (f64::from(width) * scale).round().max(1.0);
    let scaled_h = (f64::from(height) * scale).round().max(1.0);
    (
        u32::try_from(scaled_w as u64).unwrap_or(u32::MAX),
        u32::try_from(scaled_h as u64).unwrap_or(u32::MAX),
    )
}

fn place_on_canvas(image: &image::RgbImage, width: u32, height: u32) -> image::RgbImage {
    let mut canvas = image::RgbImage::new(width, height);
    let (source_w, source_h) = image.dimensions();
    let copy_w = source_w.min(width);
    let copy_h = source_h.min(height);
    let source_x = (source_w - copy_w) / 2;
    let source_y = (source_h - copy_h) / 2;
    let target_x = (width - copy_w) / 2;
    let target_y = (height - copy_h) / 2;
    for y in 0..copy_h {
        for x in 0..copy_w {
            let pixel = image.get_pixel(source_x + x, source_y + y);
            canvas.put_pixel(target_x + x, target_y + y, *pixel);
        }
    }
    canvas
}

/// Records which pages a test renderer was asked for.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Default)]
pub(crate) struct RecordingRasterizer {
    pub pages: Mutex<Vec<u32>>,
    pub dpis: Mutex<Vec<u16>>,
    pub recipes: Mutex<Vec<Option<String>>>,
    pub flight: Option<Arc<Flight>>,
}

impl PageRasterizer for RecordingRasterizer {
    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(2)
    }

    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        self.pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(page);
        self.dpis
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.dpi);
        self.recipes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.recipe.map(|recipe| recipe.recipe_id.clone()));
        let rgb = vec![9, 8, 7];
        if let Some(flight) = &self.flight {
            PageImage::tracked(
                page,
                1,
                1,
                rgb,
                request.dpi,
                request.preprocessing_version,
                flight,
            )
        } else {
            PageImage::new(page, 1, 1, rgb, request.dpi, request.preprocessing_version)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{ColorSpace, ImageLayout};

    fn recipe(width: u32, height: u32) -> ImagePreprocessingSpec {
        ImagePreprocessingSpec {
            recipe_id: "ocr-v1".into(),
            resize_policy: ResizePolicy::Exact,
            width,
            height,
            interpolation: Interpolation::Bilinear,
            color_space: ColorSpace::Rgb,
            rescale_factor: 1.0,
            mean: [0.0, 0.0, 0.0],
            std: [1.0, 1.0, 1.0],
            layout: ImageLayout::Nhwc,
            token_budget: None,
        }
    }

    // SPEC-0009-R16: a page that is not a candidate is never rendered.
    #[test]
    fn non_candidate_pages_never_rasterised() {
        let rasterizer = RecordingRasterizer::default();
        let config = OcrRasterConfig::provisional();
        let attempts = rasterize_candidates(&[1, 2, 3, 4], &[2, 4], &rasterizer, &config, |_| {});
        assert_eq!(
            attempts,
            vec![
                RasterAttempt::Rendered { page: 2 },
                RasterAttempt::Rendered { page: 4 },
            ]
        );
        assert_eq!(*rasterizer.pages.lock().expect("pages"), vec![2, 4]);
    }

    // SPEC-0009-R16: live page images stay within ocr.concurrency, and a
    // concurrency of 1 renders the next page only after the previous drop.
    #[test]
    fn page_images_in_flight_never_exceed_concurrency() {
        for concurrency in [1_u8, 2] {
            let flight = Flight::new();
            let rasterizer = RecordingRasterizer {
                flight: Some(Arc::clone(&flight)),
                ..RecordingRasterizer::default()
            };
            let config = OcrRasterConfig {
                concurrency,
                ..OcrRasterConfig::provisional()
            };
            let pages: Vec<u32> = (1..=5).collect();
            let attempts = rasterize_candidates(&pages, &pages, &rasterizer, &config, |_| {});
            assert_eq!(attempts.len(), 5);
            assert!(
                flight.high() <= usize::from(concurrency),
                "concurrency {concurrency} held {}",
                flight.high()
            );
            assert_eq!(flight.current(), 0, "page images outlived the pass");
        }
    }

    // SPEC-0009-R16: DPI is points * dpi / 72, and the recipe sets the canvas.
    #[test]
    fn raster_dpi_and_recipe_set_the_page_size() {
        assert_eq!(pixels_for_points(72.0, 300), Some(300));
        assert_eq!(pixels_for_points(612.0, 300), Some(2550));
        assert_eq!(pixels_for_points(792.0, 300), Some(3300));
        assert_eq!(pixels_for_points(72.0, 0), None);

        let image = PageImage::new(1, 2, 2, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], 300, 1)
            .expect("image");
        let spec = recipe(4, 3);
        let request = RasterRequest {
            dpi: 300,
            max_pixels: 16_777_216,
            preprocessing_version: 1,
            recipe: Some(&spec),
            time: USUAL_PAGE_TIME,
        };
        let resized = apply_spatial_recipe(image, &request).expect("resize");
        assert_eq!((resized.width, resized.height), (4, 3));
        assert_eq!(resized.rgb.len(), 36);
    }

    // SPEC-0009-R16, ADR-0107: the size of a page is no reason to refuse it.
    #[test]
    fn a_page_above_the_pixel_cap_is_drawn_smaller() {
        const CAP: u32 = 16_777_216;
        // What PDFium draws: each side scaled and rounded by itself.
        let drawn = |points: f32, scale: f32| (points * scale).round() as u64;
        let pages: [(f32, f32); 7] = [
            (595.0, 842.0),       // A4
            (842.0, 1_191.0),     // A3
            (2_384.0, 3_370.0),   // A0
            (14_400.0, 14_400.0), // the largest page of a PDF
            (2_480.0, 3_508.0),   // a scan stored with one pixel per point
            (14_400.0, 12.0),
            (3.0, 14_400.0),
        ];
        let sweep = (1..=120_u16)
            .flat_map(|w| (1..=120_u16).map(move |h| (f32::from(w) * 119.9, f32::from(h) * 120.1)));
        for (width, height) in pages.into_iter().chain(sweep) {
            for (dpi, cap) in [(300, CAP), (72, CAP), (600, CAP), (300, 1_000_000)] {
                let full = f32::from(dpi) / 72.0;
                let scale = page_scale(width, height, dpi, cap).expect("a page");
                let pixels = drawn(width, scale) * drawn(height, scale);
                let at_full = drawn(width, full) * drawn(height, full);
                let case = format!("{width}x{height} at {dpi}, cap {cap}");
                assert!(pixels <= u64::from(cap), "{case}: {pixels}");
                if at_full <= u64::from(cap) {
                    // The same pixels as before: stored page hashes depend on them.
                    assert_eq!(scale, full, "{case}");
                } else if width.min(height) * scale >= 100.0 {
                    // As large as the cap allows, apart from the rounding room.
                    assert!(pixels >= u64::from(cap) / 100 * 97, "{case}: {pixels}");
                }
            }
        }
        for (width, height) in [(0.0, 10.0), (10.0, -1.0), (f32::NAN, 10.0)] {
            assert_eq!(page_scale(width, height, 300, CAP), None);
        }
        assert_eq!(page_scale(595.0, 842.0, 0, CAP), None);
    }
}
