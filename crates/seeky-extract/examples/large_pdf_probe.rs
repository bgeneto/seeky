//! Internal measurement tool for ADR-0058's large-PDF limits.
//!
//! It runs the real `InProcessExtraction` with `ExtractLimits::for_format(Pdf)`
//! and prints counts only: bytes, pages, characters, blocks, coverage, and
//! elapsed milliseconds. It never prints document text or a path.
//!
//! ```text
//! cargo run -p seeky-extract --release --example large_pdf_probe -- \
//!   <pdf> <pdfium-library>
//! ```

#![allow(clippy::print_stdout)]

use seeky_core::{
    CancelToken, DocumentFormat, ExtractInput, ExtractLimits, ExtractionService, FileClass,
};
use seeky_extract::InProcessExtraction;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let pdf = args.next().ok_or("usage: large_pdf_probe <pdf> <pdfium>")?;
    let dll = args.next().ok_or("usage: large_pdf_probe <pdf> <pdfium>")?;
    let service = InProcessExtraction::with_pdfium(PathBuf::from(&dll));
    let limits = ExtractLimits::for_format(DocumentFormat::Pdf);
    let input = ExtractInput {
        path: Path::new(&pdf),
        format: DocumentFormat::Pdf,
        class: FileClass::Document,
    };
    let started = Instant::now();
    let document = service.extract(&input, &limits, &CancelToken::new())?;
    println!(
        "{}",
        serde_json::json!({
            "elapsed_ms": started.elapsed().as_millis(),
            "file_bytes": document.stats.bytes_read,
            "pages": document.stats.pages,
            "chars": document.stats.chars,
            "blocks": document.stats.blocks,
            "complete": document.partial.coverage.complete,
            "next_page": document.partial.coverage.next_page,
            "reason": document.partial.coverage.reason,
        })
    );
    Ok(())
}
