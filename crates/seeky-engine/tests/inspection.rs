//! Inspection test for the engine side of SPEC-0005-R22 and SPEC-0006-R28.
//!
//! The text query path loads only the text component and asks the store for
//! the text-modality vector instance; no engine source names the vision
//! capability. This is the wiring half of the requirement; the proving tests
//! live in `seeky-infer` and `seeky-store`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

fn engine_sources() -> String {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&directory)
        .expect("read src")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    files
        .iter()
        .map(|path| std::fs::read_to_string(path).expect("read source"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn text_path_never_loads_a_vision_component() {
    let source = engine_sources();
    for forbidden in ["load_vision_embedder", "VisionEmbedder", "ImageInput"] {
        assert!(
            !source.contains(forbidden),
            "the engine must not name {forbidden} on the text path (SPEC-0005-R22)"
        );
    }
    assert!(
        source.contains("load_text_embedder"),
        "the engine loads the text component"
    );
    assert!(
        source.contains("Modality::Text"),
        "the engine asks the store for the text-modality instance only (SPEC-0006-R28)"
    );
}

/// The fast-lane executor's body, from `fn fast(` to `fn semantic(`.
fn fast_lane_source() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("indexing")
        .join("lanes.rs");
    let source = std::fs::read_to_string(path).expect("read lanes.rs");
    let start = source.find("    fn fast(").expect("the fast lane");
    let end = source
        .find("    fn semantic(")
        .expect("the semantic lane follows it");
    source[start..end].to_string()
}

// SPEC-0007-R15: the fast lane opens no inference session and consults no
// embedder; it commits with the store writer alone (inspection of the executor).
#[test]
fn fast_lane_opens_no_inference_session() {
    let fast = fast_lane_source();
    for forbidden in ["embedder", "embed_passages", "TextEmbedder", "InferError"] {
        assert!(
            !fast.contains(forbidden),
            "the fast lane must not name {forbidden} (SPEC-0007-R15)"
        );
    }
    assert!(
        fast.contains("CommitFile"),
        "the fast lane commits through the store writer"
    );
}
