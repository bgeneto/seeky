//! A page reader library that does not load. In a program of its own, because
//! the first load of a process stands for all later ones.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_extract::{PageRasterizer, PdfiumRasterizer, RasterError};

// SPEC-0009-R40 (F122): a library that does not load says nothing about a file.
#[test]
fn a_page_reader_that_does_not_load_is_not_a_broken_file() {
    let rasterizer = PdfiumRasterizer::new("no-such-folder/pdfium".into(), "scan.pdf".into());
    assert_eq!(rasterizer.page_count(), Err(RasterError::NoReader));
}
