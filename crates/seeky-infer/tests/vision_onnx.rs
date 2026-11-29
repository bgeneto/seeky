//! Real-ONNX-Runtime vision test on a tiny synthetic graph (SPEC-0005-R21,
//! R22, R23).
//!
//! The graph is a single `Reshape` from `pixel_values [1,2,2,3]` to
//! `[1,12]`; it has no weights (about 150 bytes), so it proves the Rust
//! preprocessing and the ORT session path end to end without shipping a model.
//! The test is opt-in (`--features hw-tests`) because CI has no ONNX Runtime
//! library (AGENTS.md section 5).

#![cfg(feature = "hw-tests")]
#![allow(clippy::unwrap_used, clippy::print_stderr)]

use seeky_core::{ImageInput, SessionConfig};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PIXELS: [u8; 12] = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];

fn artifact(dir: &Path, relative: &str) -> serde_json::Value {
    let bytes = std::fs::read(dir.join(relative)).expect("fixture artifact");
    serde_json::json!({
        "path": relative,
        "bytes": bytes.len(),
        "sha256": format!("{:x}", Sha256::digest(&bytes)),
    })
}

fn normalized_pixels() -> Vec<f32> {
    let values: Vec<f32> = PIXELS.iter().map(|byte| f32::from(*byte)).collect();
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    values.into_iter().map(|value| value / norm).collect()
}

fn base64(bytes: &[u8]) -> String {
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for index in 0..4 {
            output.push(alphabet[((triple >> (18 - index * 6)) & 0x3f) as usize] as char);
        }
    }
    output
}

fn build_vision_model(dir: &Path) {
    std::fs::create_dir_all(dir).expect("model dir");
    std::fs::write(dir.join("vision_fp32.onnx"), reshape_onnx_model()).expect("onnx");
    std::fs::write(
        dir.join("LICENSE.txt"),
        b"synthetic fixture license (MIT)\n",
    )
    .expect("license");
    std::fs::write(dir.join("NOTICE.txt"), b"synthetic fixture notice\n").expect("notice");
    let weights = artifact(dir, "vision_fp32.onnx");
    let license = artifact(dir, "LICENSE.txt");
    let notice = artifact(dir, "NOTICE.txt");
    let parity_line = serde_json::json!({
        "id": "v0",
        "kind": "image",
        "image_base64": base64(&PIXELS),
        "format": "rgb8",
        "width": 2,
        "height": 2,
        "expected": normalized_pixels(),
    })
    .to_string();
    std::fs::write(dir.join("parity_vision.jsonl"), &parity_line).expect("parity");
    let parity = artifact(dir, "parity_vision.jsonl");
    let manifest = serde_json::json!({
        "schema_version": 1,
        "id": "embed/vision-fixture/v1",
        "revision": "r1",
        "role": "embedding",
        "modalities": ["image"],
        "space_id": "fixture/vision/r1",
        "default_channel": "visual",
        "languages": ["multilingual"],
        "license": {
            "spdx": "MIT",
            "status": "allowed",
            "license_file": license["path"],
            "notice_file": notice["path"],
            "upstream_url": null,
            "use_policy_note": null
        },
        "components": [{
            "name": "vision",
            "modality": "image",
            "io": {
                "inputs": [{"name": "pixel_values", "dtype": "f32", "role": "pixel_values"}],
                "outputs": [{"name": "image_embedding", "dtype": "f32", "role": "embeddings"}],
                "pooling": "in_graph",
                "normalize": true,
                "metric": "cosine",
                "dimension": 12,
                "truncatable_to": [],
                "output_activation": "none"
            },
            "tokenizer": null,
            "prompts": null,
            "image_preprocessing": {
                "recipe_id": "img-exact2-rgb-raw-nhwc-v1",
                "resize_policy": "exact",
                "width": 2,
                "height": 2,
                "interpolation": "bilinear",
                "color_space": "rgb",
                "rescale_factor": 1.0,
                "mean": [0.0, 0.0, 0.0],
                "std": [1.0, 1.0, 1.0],
                "layout": "nhwc",
                "token_budget": null
            },
            "decode": null,
            "variants": [{
                "variant_id": "fp32-cpu",
                "precision": "fp32",
                "providers": ["cpu"],
                "shape_mode": {"kind": "dynamic"},
                "files": [{"path": weights["path"], "bytes": weights["bytes"], "sha256": weights["sha256"]}],
                "parity_group": "pg-vision-fixture",
                "ep_hints": null
            }],
            "parity": {
                "vectors_file": {"path": parity["path"], "bytes": parity["bytes"], "sha256": parity["sha256"]},
                "reference_precision": "fp32",
                "metric": "cosine",
                "load_check_tolerance": 0.99,
                "thresholds": {
                    "min_mean_cosine": 0.99,
                    "min_neighbor_recall_at_100": null,
                    "max_ndcg10_drop_points": null,
                    "min_kendall_tau_b": null,
                    "max_cer_delta_points": null,
                    "min_cross_modal_recall_at_10": null
                }
            }
        }]
    });
    std::fs::write(
        dir.join("model.json"),
        serde_json::to_vec_pretty(&manifest).expect("manifest"),
    )
    .expect("model.json");
}

/// A minimal ONNX `Reshape` graph: `pixel_values [1,2,2,3]` -> `[1,12]`.
fn reshape_onnx_model() -> Vec<u8> {
    fn varint(mut value: u64, out: &mut Vec<u8>) {
        while value >= 0x80 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }
    fn tag(field: u32, wire: u32, out: &mut Vec<u8>) {
        varint(u64::from((field << 3) | wire), out);
    }
    fn varint_field(field: u32, value: u64, out: &mut Vec<u8>) {
        tag(field, 0, out);
        varint(value, out);
    }
    fn bytes_field(field: u32, bytes: &[u8], out: &mut Vec<u8>) {
        tag(field, 2, out);
        varint(bytes.len() as u64, out);
        out.extend_from_slice(bytes);
    }
    fn string_field(field: u32, value: &str, out: &mut Vec<u8>) {
        bytes_field(field, value.as_bytes(), out);
    }
    fn value_info(name: &str, dims: &[u64]) -> Vec<u8> {
        let mut info = Vec::new();
        string_field(1, name, &mut info);
        let mut tensor_type = Vec::new();
        varint_field(1, 1, &mut tensor_type); // FLOAT
        let mut shape = Vec::new();
        for dim in dims {
            let mut dimension = Vec::new();
            varint_field(1, *dim, &mut dimension);
            bytes_field(1, &dimension, &mut shape);
        }
        bytes_field(2, &shape, &mut tensor_type);
        let mut type_proto = Vec::new();
        bytes_field(1, &tensor_type, &mut type_proto);
        bytes_field(2, &type_proto, &mut info);
        info
    }

    let mut model = Vec::new();
    varint_field(1, 8, &mut model); // ir_version
    let mut opset = Vec::new();
    varint_field(2, 17, &mut opset); // OperatorSetIdProto.version
    bytes_field(8, &opset, &mut model);

    let mut graph = Vec::new();
    let mut node = Vec::new();
    string_field(1, "pixel_values", &mut node);
    string_field(1, "shape", &mut node);
    string_field(2, "image_embedding", &mut node);
    string_field(4, "Reshape", &mut node);
    bytes_field(1, &node, &mut graph);
    string_field(2, "vision_reshape", &mut graph);

    let mut tensor = Vec::new();
    varint_field(1, 2, &mut tensor); // dims [2]
    varint_field(2, 7, &mut tensor); // INT64
    string_field(8, "shape", &mut tensor);
    let mut raw = Vec::new();
    raw.extend_from_slice(&1i64.to_le_bytes());
    raw.extend_from_slice(&12i64.to_le_bytes());
    bytes_field(9, &raw, &mut tensor);
    bytes_field(5, &tensor, &mut graph);

    bytes_field(11, &value_info("pixel_values", &[1, 2, 2, 3]), &mut graph);
    bytes_field(12, &value_info("image_embedding", &[1, 12]), &mut graph);
    bytes_field(7, &graph, &mut model);
    model
}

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

// SPEC-0005-R21, R22, R23: real ORT vision session end to end.
#[test]
fn vision_onnx_parity_and_lazy_reload() {
    let Some(library) = ort_library() else {
        eprintln!("skipping vision_onnx_parity_and_lazy_reload: no ONNX Runtime library");
        return;
    };
    let root = std::env::temp_dir().join(format!(
        "seeky-vision-onnx-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let model_dir = root.join("model");
    build_vision_model(&model_dir);
    let cache = root.join("cache");
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: library,
            cache_dir: cache,
        },
        Arc::new(seeky_core::NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("inspect the synthetic vision manifest");
    let vision = registry
        .load_vision_embedder(&manifest, &SessionConfig::default())
        .expect("parity-on-load passes on the synthetic graph");
    let vector = vision
        .embed_image_query(ImageInput::Rgb8 {
            width: 2,
            height: 2,
            bytes: &PIXELS,
        })
        .expect("embed image");
    assert_eq!(vector.values.len(), 12);
    assert_eq!(vector.space_id, "fixture/vision/r1");
    assert_eq!(vector.modality, seeky_core::Modality::Image);
    let norm = vector
        .values
        .iter()
        .map(|value| value * value)
        .sum::<f32>()
        .sqrt();
    assert!((norm - 1.0).abs() < 1e-4);
    vision.unload();
    let again = vision
        .embed_image_query(ImageInput::Rgb8 {
            width: 2,
            height: 2,
            bytes: &PIXELS,
        })
        .expect("a vision call after unload reloads lazily");
    assert_eq!(again.values.len(), 12);
    drop(vision);
    let _ = std::fs::remove_dir_all(&root);
}
