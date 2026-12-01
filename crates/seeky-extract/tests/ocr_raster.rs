//! SPEC-0009-R16: only candidate pages are rendered, at the configured DPI
//! and the manifest's preprocessing recipe.

use seeky_core::{ColorSpace, ImageLayout, ImagePreprocessingSpec, Interpolation, ResizePolicy};
use seeky_extract::{
    OcrRasterConfig, PageImage, PageRasterizer, RasterError, RasterRequest, rasterize_candidates,
    scan_candidates,
};
use std::sync::Mutex;

struct CountingRenderer {
    pages: Mutex<Vec<u32>>,
    dpis: Mutex<Vec<u16>>,
    recipes: Mutex<Vec<String>>,
}

impl PageRasterizer for CountingRenderer {
    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(2)
    }

    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        self.pages.lock().expect("pages").push(page);
        self.dpis.lock().expect("dpi").push(request.dpi);
        self.recipes.lock().expect("recipe").push(
            request
                .recipe
                .map(|recipe| recipe.recipe_id.clone())
                .unwrap_or_default(),
        );
        PageImage::new(
            page,
            1,
            1,
            vec![4, 5, 6],
            request.dpi,
            request.preprocessing_version,
        )
    }
}

fn recipe() -> ImagePreprocessingSpec {
    ImagePreprocessingSpec {
        recipe_id: "ocr-v1".into(),
        resize_policy: ResizePolicy::Exact,
        width: 3,
        height: 5,
        interpolation: Interpolation::Bilinear,
        color_space: ColorSpace::Rgb,
        rescale_factor: 1.0,
        mean: [0.0, 0.0, 0.0],
        std: [1.0, 1.0, 1.0],
        layout: ImageLayout::Nhwc,
        token_budget: None,
    }
}

// SPEC-0009-R16: text length selects candidates, and only those pages are
// rendered, at the configured DPI and the declared recipe canvas.
#[test]
fn only_candidate_pages_are_rendered() {
    let chars = [80_u32, 10, 0, 40];
    let candidates = scan_candidates(&chars, 40);
    assert_eq!(candidates, vec![2, 3]);
    let pages: Vec<u32> = (1..=4).collect();
    let renderer = CountingRenderer {
        pages: Mutex::new(Vec::new()),
        dpis: Mutex::new(Vec::new()),
        recipes: Mutex::new(Vec::new()),
    };
    let config = OcrRasterConfig {
        recipe: Some(recipe()),
        ..OcrRasterConfig::provisional()
    };
    let widths = Mutex::new(Vec::new());
    rasterize_candidates(&pages, &candidates, &renderer, &config, |image| {
        widths.lock().expect("widths").push(image.width);
    });
    assert_eq!(*renderer.pages.lock().expect("pages"), vec![2, 3]);
    assert!(
        renderer
            .dpis
            .lock()
            .expect("dpi")
            .iter()
            .all(|dpi| *dpi == 300)
    );
    assert!(
        renderer
            .recipes
            .lock()
            .expect("recipe")
            .iter()
            .all(|recipe| recipe == "ocr-v1")
    );
    assert_eq!(*widths.lock().expect("widths"), vec![3, 3]);
}
