//! Narrow Tauri shell commands for document preview (SPEC-0002 §13, SPEC-0014 §3.13).
//!
//! Every command takes only IDs and primitives — never paths, queries, or
//! document text.

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use seeky_engine::{PreviewInfo, PreviewPage, TextContextWindow};
use tauri::State;
use tauri::ipc::Response;

use crate::{Engine, run_blocking};

#[tauri::command]
pub(crate) async fn get_preview_context(
    state: State<'_, Engine>,
    id: String,
    chunk_id: Option<i64>,
    snippet_start_utf8: Option<usize>,
    snippet_end_utf8: Option<usize>,
    max_bytes: Option<usize>,
) -> Result<Option<TextContextWindow>, String> {
    let engine = state.inner().clone();
    run_blocking("get_preview_context", move || {
        engine
            .preview_text_context(
                &id,
                chunk_id,
                snippet_start_utf8,
                snippet_end_utf8,
                max_bytes,
            )
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_preview_info(
    state: State<'_, Engine>,
    id: String,
) -> Result<Option<PreviewInfo>, String> {
    let engine = state.inner().clone();
    run_blocking("get_preview_info", move || {
        engine.preview_info(&id).map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_preview_page(
    state: State<'_, Engine>,
    id: String,
    page: u32,
    max_width: u32,
) -> Result<Response, String> {
    let engine = state.inner().clone();
    let bytes = run_blocking("get_preview_page", move || {
        let Some(rendered) = engine
            .preview_page(&id, page, max_width)
            .map_err(|error| error.to_string())?
        else {
            return Ok(Vec::new());
        };
        encode_preview_png(&rendered).ok_or_else(|| "preview encode failed".to_string())
    })
    .await?;
    Ok(Response::new(bytes))
}

/// Fast PNG encoding of a rendered `PreviewPage` (ADR-0084).
pub(crate) fn encode_preview_png(page: &PreviewPage) -> Option<Vec<u8>> {
    let expected = usize::try_from(page.width)
        .ok()?
        .checked_mul(usize::try_from(page.height).ok()?)?
        .checked_mul(3)?;
    if page.width == 0 || page.height == 0 || page.rgb.len() != expected {
        return None;
    }
    let mut out = Vec::with_capacity(page.rgb.len() / 2);
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    encoder
        .write_image(&page.rgb, page.width, page.height, ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0014-R117, R119
    #[test]
    fn fast_png_encoder_produces_valid_png_for_preview_page() {
        let page = PreviewPage {
            page: 1,
            page_count: 3,
            width: 4,
            height: 2,
            rgb: vec![120; 4 * 2 * 3],
        };
        let png = encode_preview_png(&page).expect("encode png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        // Mismatched buffer length is refused cleanly without panicking.
        let invalid = PreviewPage {
            page: 1,
            page_count: 1,
            width: 4,
            height: 2,
            rgb: vec![1, 2, 3],
        };
        assert!(encode_preview_png(&invalid).is_none());
    }

    // SPEC-0014-R119
    #[test]
    fn preview_commands_take_only_ids_and_primitives() {
        let src = include_str!("preview.rs");
        let commands_only = src.split("#[cfg(test)]").next().unwrap_or(src);
        for forbidden in ["PathBuf", "&Path", "std::path", "std::fs"] {
            assert!(
                !commands_only.contains(forbidden),
                "preview shell commands must not take or touch {forbidden}"
            );
        }
    }
}
