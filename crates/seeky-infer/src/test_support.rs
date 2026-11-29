//! Hermetic test helpers: temporary directories and synthetic manifests.
//!
//! Test-only. Fixtures are generated at runtime so no model weights,
//! third-party tokenizer JSON, or absolute paths are committed.

use crate::tokens::TokenizerBackend;
use seeky_core::ArtifactFile;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// SYNTHETIC model weights used by manifest and runtime tests.
pub(crate) const ONNX_WEIGHTS: &[u8] = b"synthetic-onnx-weights-v1";
/// SYNTHETIC external data file.
pub(crate) const ONNX_EXTERNAL_DATA: &[u8] = b"synthetic-onnx-external-data-v1";
/// SYNTHETIC tokenizer file.
pub(crate) const TOKENIZER_JSON: &[u8] = b"{\"version\":\"1.0\",\"model\":{\"type\":\"BPE\"}}";
/// SYNTHETIC license text.
pub(crate) const LICENSE_TEXT: &[u8] = b"synthetic fixture license (MIT)";
/// SYNTHETIC notice text.
pub(crate) const NOTICE_TEXT: &[u8] = b"synthetic fixture notice";
/// SYNTHETIC vision component weights.
pub(crate) const VISION_WEIGHTS: &[u8] = b"synthetic-vision-onnx-weights-v1";

/// Pixel bytes of the synthetic 2x2 RGB image used by vision tests.
pub(crate) const VISION_PIXELS: [u8; 12] = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];

/// Deterministic fake vision embedding for [`VISION_PIXELS`].
///
/// Mirrors `FakeRunner::vision`: the fixture's expected vector must match the
/// fake runner, never a real model.
pub(crate) fn fake_image_embedding(dimension: usize) -> Vec<f32> {
    let sum: f32 = VISION_PIXELS.iter().map(|byte| f32::from(*byte)).sum();
    let mut vector: Vec<f32> = (0..dimension)
        .map(|column| (sum % 97.0) / 97.0 + column as f32 / 97.0)
        .collect();
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    for value in &mut vector {
        *value /= norm;
    }
    vector
}

/// The image parity line matching [`fake_image_embedding`].
pub(crate) fn image_parity_jsonl(dimension: usize) -> Vec<u8> {
    let mut base64 = String::new();
    for chunk in VISION_PIXELS.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        for shift in [18, 12, 6, 0] {
            let index = ((triple >> shift) & 0x3f) as usize;
            base64.push(
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[index] as char,
            );
        }
    }
    let expected = fake_image_embedding(dimension);
    serde_json::json!({
        "id": "v0",
        "kind": "image",
        "image_base64": base64,
        "format": "rgb8",
        "width": 2,
        "height": 2,
        "expected": expected,
    })
    .to_string()
    .into_bytes()
}

/// One parity line used by the base manifest.
pub(crate) fn base_parity_jsonl() -> Vec<u8> {
    br#"{"id":"p0","kind":"query","text":"hello world","expected":[1.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0]}
{"id":"p1","kind":"passage","text":"hello passage","expected":[0.0,1.0,0.0,0.0,0.0,0.0,0.0,0.0]}"#
        .to_vec()
}

/// SHA-256 artifact entry for `path` and `bytes`.
pub(crate) fn artifact(path: &str, bytes: &[u8]) -> ArtifactFile {
    ArtifactFile {
        path: path.to_string(),
        bytes: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    }
}

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

/// Per-test temporary directory, removed on drop.
pub(crate) struct TestDir(PathBuf);

impl TestDir {
    pub(crate) fn new(name: &str) -> Self {
        let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "seeky-infer-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create test dir");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Write `bytes` under `dir/relative` and return its artifact entry.
pub(crate) fn write_artifact(dir: &Path, relative: &str, bytes: &[u8]) -> ArtifactFile {
    let path = dir.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent");
    }
    std::fs::write(&path, bytes).expect("write artifact");
    artifact(relative, bytes)
}

/// Manifest JSON for the synthetic text embedder fixture.
///
/// Every digest matches the bytes written by [`write_model_dir`].
pub(crate) fn base_manifest_json() -> String {
    serde_json::to_string_pretty(&base_manifest_value()).expect("serialize fixture manifest")
}

/// Mutable manifest document for tests that vary one field.
pub(crate) fn base_manifest_value() -> serde_json::Value {
    let weights = artifact("text_fp32.onnx", ONNX_WEIGHTS);
    let data = artifact("text_fp32.onnx.data", ONNX_EXTERNAL_DATA);
    let tokenizer = artifact("tokenizer.json", TOKENIZER_JSON);
    let parity = artifact("parity_text.jsonl", &base_parity_jsonl());
    let license = artifact("LICENSE.txt", LICENSE_TEXT);
    let notice = artifact("NOTICE.txt", NOTICE_TEXT);
    serde_json::json!({
        "schema_version": 1,
        "id": "embed/fixture-mini/v1",
        "revision": "2026.11.r1",
        "role": "embedding",
        "modalities": ["text"],
        "space_id": "fixture-mini/2026.11.r1",
        "default_channel": "text",
        "languages": ["pt", "en"],
        "license": {
            "spdx": "MIT",
            "status": "allowed",
            "license_file": license.path,
            "notice_file": notice.path,
            "upstream_url": "https://example.invalid/models/fixture-mini",
            "use_policy_note": null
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
                "dimension": 8,
                "truncatable_to": [4, 2],
                "output_activation": "none"
            },
            "tokenizer": {
                "revision": "tok-v1",
                "files": [{
                    "path": tokenizer.path,
                    "bytes": tokenizer.bytes,
                    "sha256": tokenizer.sha256
                }],
                "padding_side": "right",
                "pad_id": 1,
                "bos_id": 0,
                "eos_id": 2,
                "max_tokens": 512,
                "add_special_tokens": true,
                "pair_format": null
            },
            "prompts": {"query": null, "passage": null, "instruction": null, "fixed_transcription_prompt": null},
            "image_preprocessing": null,
            "decode": null,
            "variants": [{
                "variant_id": "fp32-cpu",
                "precision": "fp32",
                "providers": ["cpu"],
                "shape_mode": {"kind": "dynamic"},
                "files": [
                    {"path": weights.path, "bytes": weights.bytes, "sha256": weights.sha256},
                    {"path": data.path, "bytes": data.bytes, "sha256": data.sha256}
                ],
                "parity_group": "pg-v1-fp32ref",
                "ep_hints": null
            }],
            "parity": {
                "vectors_file": {
                    "path": parity.path,
                    "bytes": parity.bytes,
                    "sha256": parity.sha256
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
    })
}

/// Write the fixture model directory and return its path.
pub(crate) fn write_model_dir(root: &TestDir, name: &str, manifest_json: &str) -> PathBuf {
    let dir = root.path().join(name);
    std::fs::create_dir_all(&dir).expect("model dir");
    write_artifact(&dir, "text_fp32.onnx", ONNX_WEIGHTS);
    write_artifact(&dir, "text_fp32.onnx.data", ONNX_EXTERNAL_DATA);
    write_artifact(&dir, "tokenizer.json", TOKENIZER_JSON);
    write_artifact(&dir, "parity_text.jsonl", &base_parity_jsonl());
    write_artifact(&dir, "LICENSE.txt", LICENSE_TEXT);
    write_artifact(&dir, "NOTICE.txt", NOTICE_TEXT);
    std::fs::write(dir.join("model.json"), manifest_json).expect("write manifest");
    dir
}

/// Expected vector of `FakeRunner::embedding` for `text`, unit-normalized.
///
/// Parity fixtures must match the deterministic fake, not a real model.
pub(crate) fn fake_embedding(text: &str, dimension: usize) -> Vec<f32> {
    let tokenizer = crate::tokens::FakeTokenizer::new(512);
    let ids = tokenizer.encode_single(text).expect("encode").ids;
    let sum: i64 = ids.iter().map(|id| i64::from(*id)).sum();
    let mut values: Vec<f32> = (0..dimension)
        .map(|column| ((sum % 97) as f32 + column as f32) / 97.0)
        .collect();
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    for value in &mut values {
        *value /= norm;
    }
    values
}

/// Write a model directory whose `parity.jsonl` matches the fake embedder.
pub(crate) fn write_fake_parity_model(root: &TestDir, name: &str) -> PathBuf {
    const DIMENSION: usize = 8;
    let query = fake_embedding("hello world", DIMENSION);
    let passage = fake_embedding("hello passage", DIMENSION);
    let parity = serde_json::json!({
        "id": "p0", "kind": "query", "text": "hello world", "expected": query,
    })
    .to_string();
    let parity_passage = serde_json::json!({
        "id": "p1", "kind": "passage", "text": "hello passage", "expected": passage,
    })
    .to_string();
    let parity = format!("{parity}\n{parity_passage}\n");
    let mut value = base_manifest_value();
    value["components"][0]["parity"]["vectors_file"] = serde_json::json!({
        "path": "parity_text.jsonl",
        "bytes": parity.len(),
        "sha256": format!("{:x}", Sha256::digest(parity.as_bytes())),
    });
    let json = serde_json::to_string_pretty(&value).expect("manifest json");
    let dir = write_model_dir(root, name, &json);
    std::fs::write(dir.join("parity_text.jsonl"), parity).expect("write parity");
    dir
}

/// Manifest value of a unified multimodal embedding model.
///
/// The text component is the base fixture; the vision component shares its
/// `space_id`, dimension, and truncation list (SPEC-0005-R20).
pub(crate) fn multimodal_manifest_value() -> serde_json::Value {
    let mut value = base_manifest_value();
    value["modalities"] = serde_json::json!(["text", "image"]);
    let vision = artifact("vision_fp32.onnx", VISION_WEIGHTS);
    let parity = artifact("parity_vision.jsonl", &image_parity_jsonl(8));
    let component = serde_json::json!({
        "name": "vision",
        "modality": "image",
        "io": {
            "inputs": [{"name": "pixel_values", "dtype": "f32", "role": "pixel_values"}],
            "outputs": [{"name": "image_embedding", "dtype": "f32", "role": "embeddings"}],
            "pooling": "in_graph",
            "normalize": true,
            "metric": "cosine",
            "dimension": 8,
            "truncatable_to": [4, 2],
            "output_activation": "none"
        },
        "tokenizer": null,
        "prompts": null,
        "image_preprocessing": {
            "recipe_id": "img-exact2-rgb-rescale-nchw-v1",
            "resize_policy": "exact",
            "width": 2,
            "height": 2,
            "interpolation": "bilinear",
            "color_space": "rgb",
            "rescale_factor": 1.0,
            "mean": [0.0, 0.0, 0.0],
            "std": [1.0, 1.0, 1.0],
            "layout": "nchw",
            "token_budget": 4
        },
        "decode": null,
        "variants": [{
            "variant_id": "fp32-cpu",
            "precision": "fp32",
            "providers": ["cpu"],
            "shape_mode": {"kind": "dynamic"},
            "files": [{"path": vision.path, "bytes": vision.bytes, "sha256": vision.sha256}],
            "parity_group": "pg-v1-fp32ref",
            "ep_hints": null
        }],
        "parity": {
            "vectors_file": {
                "path": parity.path,
                "bytes": parity.bytes,
                "sha256": parity.sha256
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
                "min_cross_modal_recall_at_10": 0.98
            }
        }
    });
    value["components"]
        .as_array_mut()
        .expect("components")
        .push(component);
    value
}

/// Write a multimodal model directory; the vision pack is optional (R22).
pub(crate) fn write_multimodal_model_dir(
    root: &TestDir,
    name: &str,
    with_vision_pack: bool,
) -> PathBuf {
    let parity = image_parity_jsonl(8);
    let mut value = multimodal_manifest_value();
    let vision_file = artifact("vision_fp32.onnx", VISION_WEIGHTS);
    value["components"][1]["variants"][0]["files"][0] = serde_json::json!({
        "path": vision_file.path,
        "bytes": vision_file.bytes,
        "sha256": vision_file.sha256,
    });
    value["components"][1]["parity"]["vectors_file"] = serde_json::json!({
        "path": "parity_vision.jsonl",
        "bytes": parity.len(),
        "sha256": format!("{:x}", Sha256::digest(&parity)),
    });
    // The text component's parity must match the fake text embedder.
    let query = fake_embedding("hello world", 8);
    let passage = fake_embedding("hello passage", 8);
    let text_parity = format!(
        "{}\n{}\n",
        serde_json::json!({"id": "p0", "kind": "query", "text": "hello world", "expected": query}),
        serde_json::json!({"id": "p1", "kind": "passage", "text": "hello passage", "expected": passage})
    );
    value["components"][0]["parity"]["vectors_file"] = serde_json::json!({
        "path": "parity_text.jsonl",
        "bytes": text_parity.len(),
        "sha256": format!("{:x}", Sha256::digest(text_parity.as_bytes())),
    });
    let json = serde_json::to_string_pretty(&value).expect("manifest json");
    let dir = write_model_dir(root, name, &json);
    std::fs::write(dir.join("parity_text.jsonl"), text_parity).expect("write text parity");
    if with_vision_pack {
        write_artifact(&dir, "vision_fp32.onnx", VISION_WEIGHTS);
        std::fs::write(dir.join("parity_vision.jsonl"), parity).expect("write vision parity");
    }
    dir
}
