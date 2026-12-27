//! Narrow Tauri shell commands for document preview (SPEC-0002 §13, SPEC-0014 §3.13).
//!
//! Every command takes only IDs and primitives, never paths. The marks and the
//! passage of a preview are text of the query and of a document: they are never
//! logged.

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use seeky_engine::{
    Mark, PreviewHtml, PreviewInfo, PreviewOffice, PreviewPage, PreviewPageHighlights,
    PreviewSource, TextContextWindow,
};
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

#[tauri::command]
pub(crate) async fn get_preview_page_highlights(
    state: State<'_, Engine>,
    id: String,
    page: u32,
    marks: Vec<Mark>,
) -> Result<Option<PreviewPageHighlights>, String> {
    let engine = state.inner().clone();
    run_blocking("get_preview_page_highlights", move || {
        engine
            .preview_page_highlights(&id, page, &marks)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_preview_markdown(
    state: State<'_, Engine>,
    id: String,
    max_bytes: Option<usize>,
) -> Result<Option<PreviewSource>, String> {
    let engine = state.inner().clone();
    run_blocking("get_preview_markdown", move || {
        engine
            .preview_markdown_source(&id, max_bytes)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_preview_html(
    state: State<'_, Engine>,
    id: String,
    marks: Vec<Mark>,
    max_bytes: Option<usize>,
    passage: Option<String>,
) -> Result<Option<PreviewHtml>, String> {
    let engine = state.inner().clone();
    run_blocking("get_preview_html", move || {
        engine
            .preview_html(&id, &marks, passage.as_deref(), max_bytes)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn get_preview_office(
    state: State<'_, Engine>,
    id: String,
    sheet_hint: Option<u32>,
    row_hint: Option<u32>,
    slide_hint: Option<u32>,
) -> Result<Option<PreviewOffice>, String> {
    let engine = state.inner().clone();
    run_blocking("get_preview_office", move || {
        engine
            .preview_office(&id, sheet_hint, row_hint, slide_hint)
            .map_err(|error| error.to_string())
    })
    .await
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

    // SPEC-0014 / ADR-0084: p95 fit-width PDF page render + fast PNG encode <= 300 ms
    #[cfg(feature = "hw-tests")]
    #[test]
    fn preview_page_render_p95_meets_the_budget() {
        struct NoopEvents;
        impl seeky_engine::EngineEvents for NoopEvents {
            fn index_progress(&self, _progress: &seeky_engine::IndexProgress) {}
            fn index_health(&self, _health: &seeky_engine::IndexHealth) {}
        }

        let tauri_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo_root = tauri_dir.join("..").join("..").join("..");
        let pdfium_lib = tauri_dir
            .join("resources")
            .join("pdfium")
            .join("pdfium.dll");
        if !pdfium_lib.exists() {
            tracing::info!("skipping hw-test: pdfium.dll not present");
            return;
        }
        let fixture_pdf = repo_root
            .join("crates")
            .join("seeky-extract")
            .join("tests")
            .join("fixtures")
            .join("multi_page.pdf");
        let root = std::env::temp_dir().join(format!("seeky-hw-preview-{}", std::process::id()));
        let docs = root.join("docs");
        let data_dir = root.join("data");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&docs).expect("create docs");
        std::fs::create_dir_all(&data_dir).expect("create data");
        std::fs::copy(&fixture_pdf, docs.join("multi_page.pdf")).expect("copy pdf");

        let cfg = seeky_engine::EngineConfig {
            data_dir,
            resource_dir: Some(tauri_dir),
        };
        let engine =
            seeky_engine::Engine::open(cfg, std::sync::Arc::new(NoopEvents)).expect("open engine");
        engine.index_path(&docs).expect("index pdf");

        let doc_id = loop {
            let status = engine.status().expect("status");
            if status.counts.documents > 0 {
                let res = engine
                    .search(&seeky_engine::SearchRequest {
                        query: "page".to_string(),
                        limit: Some(5),
                        utc_offset_minutes: None,
                        typing: false,
                    })
                    .expect("search");
                if let Some(hit) = res.hits.first() {
                    break hit.doc_id.clone();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let info = engine
            .preview_info(&doc_id)
            .expect("info")
            .expect("pdf info");
        let pages = info.pages.unwrap_or(1).max(1);

        // Warm once so lazy worker spawn & PDFium DLL load are separated from steady page flips.
        let _ = engine.preview_page(&doc_id, 1, 960).expect("warmup");

        let mut idle_samples_ms = Vec::new();
        for idx in 0..20u32 {
            let page = (idx % pages) + 1;
            let started = std::time::Instant::now();
            let rendered = engine
                .preview_page(&doc_id, page, 960)
                .expect("preview page")
                .expect("rendered");
            let png = encode_preview_png(&rendered).expect("encode png");
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            idle_samples_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        idle_samples_ms.sort_by(f64::total_cmp);
        let idle_p50 = idle_samples_ms[idle_samples_ms.len() / 2];
        let idle_p95 =
            idle_samples_ms[((idle_samples_ms.len() * 95) / 100).min(idle_samples_ms.len() - 1)];

        // Also exercise PDFium highlight extraction on page 1.
        let _ = engine
            .preview_page_highlights(
                &doc_id,
                1,
                &[Mark {
                    text: "page".into(),
                    start: false,
                }],
            )
            .expect("highlights");

        tracing::info!(
            idle_p50_ms = idle_p50,
            idle_p95_ms = idle_p95,
            pages,
            "preview_page_render_p95_meets_the_budget"
        );
        assert!(
            idle_p95 <= 300.0,
            "fit-width page render + fast PNG p95 {idle_p95:.2}ms exceeded 300ms budget"
        );

        engine.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(&root);
    }
}
