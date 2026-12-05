//! Chunking wiring for the index pipeline (WP-2.10, SPEC-0008-R17-R21).
//!
//! The deployed pipeline chunks with the as-built fixed character window
//! (`seeky_extract::chunk_text`). A benchmark run may select another boundary
//! policy with `SEEKY_CHUNK_PROFILE` (a development override, like
//! `SEEKY_MODEL_DIR` and `SEEKY_ORT_LIB`): the engine parses it once when it
//! opens and refuses to run on a profile it cannot read, so a mistyped
//! benchmark never silently measures the default.
//!
//! A profile selects only the chunking plan. The extraction is always the
//! SPEC-0008 structured in-process extractor behind the hardened seam; the
//! retired as-built text façade produced text only and is gone (WP-3.4). The
//! seam, its deadline, its memory cap, and its panic boundary are the same with
//! or without a profile.
//!
//! The heading path is a property of the extractor's chunks
//! (`seeky_extract::Chunk::heading_path`) and of the embedding-input format
//! (SPEC-0008-R18, `seeky_extract::embedding_input`). The store's
//! `PassageRecord` does not carry a heading path yet, so the deployed pipeline
//! embeds passage text alone; a plan's heading paths are computed and available
//! for the dense lane the day that record grows the field.

use crate::EngineError;
use seeky_extract::ChunkPlan;

/// The deployed chunking plan: structure-aware 384/48 with the heading header
/// (ADR-0068). `SEEKY_CHUNK_PROFILE` remains a benchmark override.
pub const DEFAULT_PLAN: ChunkPlan = ChunkPlan::STRUCTURE_DEFAULT;

/// Environment override that selects a non-default chunking profile.
pub const PROFILE_ENV: &str = "SEEKY_CHUNK_PROFILE";

/// Parse the benchmark chunking profile.
///
/// `None` or an empty value is the deployed path (the as-built character
/// window). A value that does not parse is an error, so a mistyped benchmark
/// fails the open instead of measuring something else.
pub fn resolve_plan(spec: Option<&str>) -> Result<Option<ChunkPlan>, EngineError> {
    match spec.map(str::trim).filter(|spec| !spec.is_empty()) {
        None => Ok(None),
        Some(spec) => ChunkPlan::parse(spec)
            .map(Some)
            .map_err(|error| EngineError::InvalidInput(format!("{PROFILE_ENV}: {error}"))),
    }
}

#[cfg(test)]
mod tests;
