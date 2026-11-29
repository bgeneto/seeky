//! SPEC-0005-R28 cross-language contract.
//!
//! The fixture in `tests/fixtures/emitted-manifest/` was produced, unedited by
//! hand, by `tools/model-export emit-manifest` from a synthetic candidate (see
//! `PROVENANCE.md`). These tests prove the emitted `model.json` and
//! `parity_text.jsonl` load through the `seeky-infer` API with no manual edits:
//! the hardware-free path parses, validates, verifies every file hash, and
//! derives the descriptor on every CI run; the `hw-tests` path creates the real
//! ONNX Runtime CPU session and passes parity-on-load.
//!
//! Hardware-free tests are the contract; the real-ORT test is opt-in because
//! CI has no ONNX Runtime library (SPEC-0005 §6.1, AGENTS.md §5).

#![allow(clippy::unwrap_used)]

use seeky_core::ProviderPolicy;
use seeky_infer::{SessionConfig, describe_model};
use std::path::{Path, PathBuf};

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("emitted-manifest")
}

// SPEC-0005-R28
#[test]
fn emitted_manifest_loads_and_describes_without_editing() {
    let descriptor = describe_model(
        &fixture_dir(),
        ProviderPolicy::Auto,
        &SessionConfig::default(),
    )
    .expect("the emitted manifest must validate unmodified");

    assert_eq!(descriptor.id, "fixture/tiny-embed/v1");
    assert_eq!(descriptor.revision, "2026.11.r1");
    assert_eq!(descriptor.component, "text");
    assert_eq!(descriptor.dimension, Some(4));
    assert_eq!(
        descriptor.space_id.as_deref(),
        Some("fixture/tiny/2026.11.r1")
    );
    assert_eq!(descriptor.variant_id, "text-fp32");
    assert_eq!(descriptor.provider, seeky_core::ProviderKind::Cpu);
    let parity_group = descriptor
        .parity_group
        .as_deref()
        .expect("the emitted variant carries a parity group");
    assert!(parity_group.starts_with("pg-v1-"), "{parity_group}");
    // The descriptor is path-free (SPEC-0005-R7).
    assert!(
        !format!("{descriptor:?}").contains(&fixture_dir().to_string_lossy().to_string()),
        "descriptor leaked a local path"
    );
}

// SPEC-0005-R28 (real ORT CPU session; parity-on-load)
#[cfg(feature = "hw-tests")]
#[test]
#[allow(clippy::print_stderr)] // a skipped hardware test must say why
fn emitted_manifest_loads_in_seeky_infer() {
    use seeky_core::NoopEventSink;
    use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
    use std::sync::Arc;

    let Some(library) = ort_library() else {
        eprintln!("skipping emitted_manifest_loads_in_seeky_infer: no ONNX Runtime library");
        return;
    };
    let cache = std::env::temp_dir().join(format!("seeky-r28-cache-{}", std::process::id()));
    std::fs::create_dir_all(&cache).expect("cache dir");
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: library,
            cache_dir: cache.clone(),
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");

    let manifest = registry
        .inspect_manifest(&fixture_dir(), false)
        .expect("inspect the emitted manifest");
    let embedder = registry
        .load_text_embedder(&manifest, &SessionConfig::default())
        .expect("the emitted variant must pass parity-on-load");

    // The emitted parity vectors are real model outputs: a query through the
    // loaded session reproduces them within the declared tolerance.
    let vector = embedder.embed_query("alpha beta").expect("embed query");
    assert_eq!(vector.values.len(), 4);
    assert!(vector.values.iter().all(|value| value.is_finite()));
    assert!(vector.parity_group.is_some());
    assert_eq!(vector.space_id, "fixture/tiny/2026.11.r1");
    let norm: f32 = vector.values.iter().map(|value| value * value).sum();
    assert!(
        (norm - 1.0).abs() < 1e-4,
        "normalized vector, norm^2 = {norm}"
    );

    let passages = embedder
        .embed_passages(&["gamma", "alpha"], &seeky_core::CancelToken::new())
        .expect("embed passages");
    assert_eq!(passages.len(), 2);

    drop(embedder);
    let _ = std::fs::remove_dir_all(&cache);
}

#[cfg(feature = "hw-tests")]
fn ort_library() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SEEKY_ORT_DLL") {
        return Some(PathBuf::from(path));
    }
    let name = if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    };
    std::env::var_os("APPDATA")
        .map(|base| {
            PathBuf::from(base)
                .join("ai.gety")
                .join("data")
                .join("ep")
                .join(name)
        })
        .filter(|path| path.is_file())
}
