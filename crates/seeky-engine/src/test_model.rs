//! Test-only fixture that materializes the local `gety-embed-v0` artifact as a
//! Model Manifest v1 directory (SPEC-0005-R19, ADR-0029).
//!
//! Absolute paths and model weights never enter the repository: the directory
//! is generated under the process temp directory, and every manifest path is
//! relative. Gety discovery exists only here, in test-only code.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[path = "test_model_vectors.rs"]
mod test_model_vectors;

/// Fixture schema/content marker version; bump when the generated manifest or
/// any fixture file changes shape.
const FIXTURE_VERSION: &str = "seeky-gety-fixture-v2";

/// The fixture directory is materialized exactly once per process.
static FIXTURE: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// Local artifact root, honouring the same overrides as the PoC.
pub fn gety_model_root() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SEEKY_GETY_MODEL_DIR") {
        let path = PathBuf::from(path);
        return path.join("tokenizer.json").is_file().then_some(path);
    }
    let base = gety_data_dir()?
        .join("models")
        .join("gety-ai")
        .join("gety-embed-v0");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(base)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("tokenizer.json").is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}

/// Local ONNX Runtime shared library.
pub fn ort_library() -> Option<PathBuf> {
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
    let path = gety_data_dir()?.join("ep").join(name);
    path.is_file().then_some(path)
}

fn gety_data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|path| PathBuf::from(path).join("ai.gety").join("data"))
}

/// Materialize the manifest fixture once per process, under a directory that is
/// unique to this process and validated by a content marker.
///
/// Two test threads cannot race: the directory is created inside a `OnceLock`.
/// Two processes cannot race: the directory name contains the process ID. A
/// stale fixture from an older model artifact or fixture shape is detected by
/// the marker (source weights and tokenizer digests plus [`FIXTURE_VERSION`])
/// and rebuilt; the marker is written last, so a partially written fixture is
/// never reused.
pub fn manifest_dir() -> Result<PathBuf, String> {
    FIXTURE.get_or_init(materialize).clone()
}

fn materialize() -> Result<PathBuf, String> {
    let source =
        gety_model_root().ok_or("gety-embed-v0 not found; run with --features hw-tests")?;
    let weights_bytes = std::fs::read(source.join("onnx").join("model_uint8.onnx"))
        .map_err(|error| error.to_string())?;
    let tokenizer_bytes =
        std::fs::read(source.join("tokenizer.json")).map_err(|error| error.to_string())?;
    let marker = format!(
        "{FIXTURE_VERSION} weights={} tokenizer={}\n",
        sha256_hex(&weights_bytes),
        sha256_hex(&tokenizer_bytes)
    );
    let dir = std::env::temp_dir().join(format!("{FIXTURE_VERSION}-{}", std::process::id()));
    if fixture_is_current(&dir, &marker) {
        return Ok(dir);
    }
    if dir.exists() {
        // Only this process owns this path, so removing it cannot disturb
        // another test run.
        std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    }
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("model_uint8.onnx"), &weights_bytes)
        .map_err(|error| error.to_string())?;
    std::fs::write(dir.join("tokenizer.json"), &tokenizer_bytes)
        .map_err(|error| error.to_string())?;
    std::fs::write(
        dir.join("LICENSE.txt"),
        b"test-only fixture generated from a local, non-shipped artifact;\n\
          see docs/research/gety for local provenance notes\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        dir.join("NOTICE.txt"),
        b"test-only fixture; not distributed. The manifest SPDX value is a\n\
          placeholder required by the fail-closed validator, not a licensing\n\
          claim for any shipped asset.\n",
    )
    .map_err(|error| error.to_string())?;

    let weights = artifact(&dir, "model_uint8.onnx");
    let tokenizer = artifact(&dir, "tokenizer.json");
    let parity = parity_json()?;
    std::fs::write(dir.join("parity_text.jsonl"), &parity).map_err(|error| error.to_string())?;
    let parity_file = artifact(&dir, "parity_text.jsonl");

    // The local artifact's license is not established in the repository. The
    // manifest schema has no "unknown" license state and the validator is
    // fail-closed, so a placeholder SPDX identifier is used *for this test-only
    // fixture only*; `use_policy_note` records that it is not a licensing claim.
    let manifest = serde_json::json!({
        "schema_version": 1,
        "id": "gety-embed-v0",
        "revision": "unversioned",
        "role": "embedding",
        "modalities": ["text"],
        "space_id": "gety-embed-v0/unversioned",
        "default_channel": "text",
        "languages": ["pt", "en"],
        "license": {
            "spdx": "MIT",
            "status": "allowed",
            "license_file": "LICENSE.txt",
            "notice_file": "NOTICE.txt",
            "upstream_url": null,
            "use_policy_note": "TEST-ONLY FIXTURE: not shipped; SPDX is a placeholder required by the validator, not a licensing claim; local artifact provenance in docs/research/gety"
        },
        "components": [{
            "name": "text",
            "modality": "text",
            "io": {
                "inputs": [
                    {"name": "input_ids", "dtype": "i64", "role": "input_ids"},
                    {"name": "attention_mask", "dtype": "i64", "role": "attention_mask"}
                ],
                "outputs": [
                    {"name": "sentence_embedding", "dtype": "f32", "role": "embeddings"}
                ],
                "pooling": "in_graph",
                "normalize": true,
                "metric": "cosine",
                "dimension": 384,
                "truncatable_to": [256, 128],
                "output_activation": "none"
            },
            "tokenizer": {
                "revision": "gety-tokenizer-v0",
                "files": [{
                    "path": tokenizer["path"],
                    "bytes": tokenizer["bytes"],
                    "sha256": tokenizer["sha256"]
                }],
                "padding_side": "right",
                "pad_id": 1,
                "bos_id": 0,
                "eos_id": 2,
                "max_tokens": 512,
                "add_special_tokens": true,
                "pair_format": null
            },
            "prompts": {
                "query": null,
                "passage": null,
                "instruction": null,
                "fixed_transcription_prompt": null
            },
            "image_preprocessing": null,
            "decode": null,
            "variants": [{
                "variant_id": "int8-cpu",
                "precision": "int8_weight_only",
                "providers": ["cpu"],
                "shape_mode": {"kind": "dynamic"},
                "files": [{
                    "path": weights["path"],
                    "bytes": weights["bytes"],
                    "sha256": weights["sha256"]
                }],
                "parity_group": "pg-v1-gety",
                "ep_hints": null
            }],
            "parity": {
                "vectors_file": {
                    "path": parity_file["path"],
                    "bytes": parity_file["bytes"],
                    "sha256": parity_file["sha256"]
                },
                "reference_precision": "fp32",
                "metric": "cosine",
                "load_check_tolerance": 0.99,
                "thresholds": {
                    "min_mean_cosine": 0.99,
                    "min_neighbor_recall_at_100": 0.98,
                    "max_ndcg10_drop_points": 0.5,
                    "min_kendall_tau_b": null,
                    "max_cer_delta_points": null,
                    "min_cross_modal_recall_at_10": null
                }
            }
        }]
    });
    std::fs::write(
        dir.join("model.json"),
        serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    // Written last: a directory is reusable only when every file and this
    // marker are complete and match the current source artifact.
    std::fs::write(dir.join("fixture.marker"), &marker).map_err(|error| error.to_string())?;
    Ok(dir)
}

/// A fixture directory is current only when the marker matches and the
/// manifest exists (the marker is written after the manifest).
fn fixture_is_current(dir: &Path, marker: &str) -> bool {
    let existing = std::fs::read_to_string(dir.join("fixture.marker"));
    matches!(existing.as_deref(), Ok(value) if value == marker) && dir.join("model.json").is_file()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// Pinned expected vectors measured once from the PoC ONNX path; the 1e-6
/// `golden_hybrid_cpu` test is the normative parity proof.
const PARITY_QUERIES: &[(&str, &str)] = &[
    ("query", "contract renewal terms"),
    ("passage", "The contract renewal term is twelve months."),
];

fn parity_json() -> Result<Vec<u8>, String> {
    let mut lines = Vec::new();
    for (kind, text) in PARITY_QUERIES {
        let expected = expected_vector(text);
        lines.push(
            serde_json::json!({"id": text, "kind": kind, "text": text, "expected": expected})
                .to_string(),
        );
    }
    Ok(format!("{}\n", lines.join("\n")).into_bytes())
}

/// Expected vector for `text`, pinned from the pre-change PoC output.
fn expected_vector(text: &str) -> &'static [f32] {
    match text {
        "contract renewal terms" => test_model_vectors::QUERY,
        "The contract renewal term is twelve months." => test_model_vectors::PASSAGE,
        _ => panic!("no pinned vector for fixture text"),
    }
}

fn artifact(dir: &Path, relative: &str) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(dir.join(relative)).expect("fixture artifact");
    serde_json::json!({
        "path": relative,
        "bytes": bytes.len(),
        "sha256": format!("{:x}", Sha256::digest(&bytes)),
    })
}
