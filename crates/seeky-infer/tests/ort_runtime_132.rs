//! SPEC-0013-R43 (`hw-tests`): the pinned ONNX Runtime 1.32.0 runtime asset
//! reproduces the deployed pack's CPU reference vectors before the upgrade
//! ships.
//!
//! Run it on a machine that has the installed asset set, i.e. the 1.32 runtime
//! and the deployed model pack:
//!
//! ```text
//! SEEKY_ORT_LIB=<onnxruntime.dll|libonnxruntime.so|libonnxruntime.dylib> \
//! SEEKY_MODEL_DIR=<the deployed model directory> \
//! cargo test -p seeky-infer --features hw-tests --test ort_runtime_132 -- --nocapture
//! ```
//!
//! It is invisible to a default build: the file is behind the `hw-tests`
//! feature, so a hardware-free build compiles no test from it and CI never runs
//! it. The hardware lane runs it, and the WP-5.11 WebGPU gate reuses the same
//! runtime asset.
//!
//! The comparison is SPEC-0005 §4.1's tuple, not a new tolerance: the pack's own
//! `parity.vectors_file` and `parity.load_check_tolerance` (`metric: cosine`)
//! decide, with §4.3's per-vector slack. A runtime whose CPU provider does not
//! reproduce those vectors fails here, before the pin ships.
#![cfg(feature = "hw-tests")]
#![allow(clippy::print_stderr)] // test diagnostics in `--nocapture` runs

use std::path::{Path, PathBuf};
use std::sync::Arc;

use seeky_core::{CancelToken, NoopEventSink, ProviderKind, SessionConfig, Workload};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};

/// SPEC-0005 §4.3: the per-vector slack below the mean tolerance.
const PER_VECTOR_SLACK: f64 = 0.02;

/// The tolerance a pack that declares none falls back to (§4.1's documented
/// default for a `cosine` metric).
const DEFAULT_TOLERANCE: f64 = 0.99;

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// One reference vector of the pack's parity file (SPEC-0005 §4.1).
struct Reference {
    id: String,
    workload: Workload,
    text: String,
    expected: Vec<f32>,
}

/// `model.json`'s `parity` block for the text component.
struct ParitySpec {
    /// Path of the vectors file, relative to the model directory.
    vectors: PathBuf,
    tolerance: f64,
}

/// Read the text component's parity block from `model.json`.
fn parity_spec(model_dir: &Path) -> ParitySpec {
    let document: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(model_dir.join("model.json")).expect("model.json reads"),
    )
    .expect("model.json is JSON");
    let component = document["components"]
        .as_array()
        .and_then(|components| {
            components.iter().find(|component| {
                component["modality"].as_str() == Some("text") && component["parity"].is_object()
            })
        })
        .expect("the pack has a text component with a parity block");
    let parity = &component["parity"];
    let vectors = parity["vectors_file"]["path"]
        .as_str()
        .expect("the parity block names its vectors file");
    let tolerance = parity["load_check_tolerance"]
        .as_f64()
        .unwrap_or(DEFAULT_TOLERANCE);
    ParitySpec {
        vectors: PathBuf::from(vectors),
        tolerance,
    }
}

/// Parse the parity JSONL: one `{ id, kind, text, expected }` object per line
/// (the same schema `seeky-infer` validates at load).
fn read_references(path: &Path) -> Vec<Reference> {
    let text = std::fs::read_to_string(path).expect("the parity vectors file reads");
    let mut records = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line).expect("a parity line is JSON");
        let kind = value["kind"].as_str().unwrap_or_default();
        let workload = match kind {
            "query" => Workload::Query,
            "passage" => Workload::Indexing,
            // This asset is the text embedder: other record kinds belong to the
            // reranker, the sparse channel, or the OCR pack.
            _ => continue,
        };
        let expected: Vec<f32> = value["expected"]
            .as_array()
            .expect("a text record carries its reference vector")
            .iter()
            .map(|value| value.as_f64().expect("a reference component") as f32)
            .collect();
        records.push(Reference {
            id: value["id"].as_str().unwrap_or_default().to_owned(),
            workload,
            text: value["text"].as_str().unwrap_or_default().to_owned(),
            expected,
        });
    }
    records
}

/// Cosine similarity of two equal-length vectors, or `None` when either has a
/// zero norm or the lengths differ.
fn cosine(left: &[f32], right: &[f32]) -> Option<f64> {
    if left.len() != right.len() || left.is_empty() {
        return None;
    }
    let mut dot = 0.0_f64;
    let mut left_norm = 0.0_f64;
    let mut right_norm = 0.0_f64;
    for (a, b) in left.iter().zip(right) {
        let (a, b) = (f64::from(*a), f64::from(*b));
        dot += a * b;
        left_norm += a * a;
        right_norm += b * b;
    }
    (left_norm > 0.0 && right_norm > 0.0).then(|| dot / (left_norm.sqrt() * right_norm.sqrt()))
}

/// SPEC-0013-R43: the CPU execution provider of ONNX Runtime 1.32.0 reproduces
/// the deployed pack's reference vectors within SPEC-0005's tuple.
#[test]
fn cpu_provider_of_1_32_matches_previous_reference() {
    let (Some(ort), Some(model_dir)) = (env_path("SEEKY_ORT_LIB"), env_path("SEEKY_MODEL_DIR"))
    else {
        eprintln!("skipped: SEEKY_ORT_LIB and SEEKY_MODEL_DIR are not both set");
        return;
    };
    let spec = parity_spec(&model_dir);
    let records = read_references(&model_dir.join(&spec.vectors));
    assert!(
        !records.is_empty(),
        "the pack's parity file carries at least one text reference"
    );

    let cache = std::env::temp_dir().join(format!("seeky-ort132-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: cache.clone(),
            webgpu_library_path: None,
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime from the installed 1.32 asset");
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("inspect the deployed pack");
    // Loading runs the pack's own parity check (SPEC-0005-R17); a CPU mismatch
    // refuses the load here.
    let embedder = registry
        .load_text_embedder(
            &manifest,
            &SessionConfig {
                provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::Cpu),
                ..SessionConfig::default()
            },
        )
        .expect("load the deployed graph on the 1.32 CPU provider");
    assert_eq!(
        embedder.descriptor().provider,
        ProviderKind::Cpu,
        "the CPU provider is the one under test"
    );
    assert_eq!(
        embedder.dimension() as usize,
        records[0].expected.len(),
        "the reference vector length is the pack's declared dimension"
    );

    // The explicit comparison, with the pack's own tolerance and §4.3's slack.
    let cancel = CancelToken::new();
    let mut measured = Vec::with_capacity(records.len());
    for reference in &records {
        let vector = match reference.workload {
            Workload::Query => embedder.embed_query(&reference.text),
            _ => embedder
                .embed_passages(&[reference.text.as_str()], &cancel)
                .map(|mut vectors| vectors.remove(0)),
        }
        .expect("the CPU provider embeds the reference text");
        assert!(
            vector.values.iter().all(|value| value.is_finite()),
            "{}: every component is finite",
            reference.id
        );
        let similarity = cosine(&vector.values, &reference.expected)
            .unwrap_or_else(|| panic!("{}: the reference vector is comparable", reference.id));
        assert!(
            similarity >= spec.tolerance - PER_VECTOR_SLACK,
            "{}: cosine {similarity:.6} is below {:.6}",
            reference.id,
            spec.tolerance - PER_VECTOR_SLACK
        );
        measured.push(similarity);
    }
    let mean = measured.iter().sum::<f64>() / measured.len() as f64;
    eprintln!(
        "ort 1.32 CPU parity: {} records, mean cosine {mean:.6}, tolerance {:.6}",
        measured.len(),
        spec.tolerance
    );
    assert!(
        mean >= spec.tolerance,
        "mean cosine {mean:.6} is below the pack's tolerance {:.6}",
        spec.tolerance
    );

    let _ = std::fs::remove_dir_all(&cache);
}
