//! Narrow Tauri shell commands for document preview (SPEC-0002 §13, SPEC-0014 §3.13).
//!
//! Every command takes only IDs and primitives — never paths, queries, or
//! document text.

use seeky_engine::TextContextWindow;
use tauri::State;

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
