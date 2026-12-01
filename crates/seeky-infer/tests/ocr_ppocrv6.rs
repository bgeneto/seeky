//! PP-OCRv6 tiny detection + recognition on real ONNX Runtime
//! (SPEC-0009-R2, R7, R9; ADR-0049).
//!
//! Opt-in (`--features hw-tests`): it needs the ONNX Runtime library
//! (`SEEKY_ORT_LIB`) and the PP-OCRv6 tiny OCR manifest directory
//! (`SEEKY_OCR_DIR`, a debug-only development override). Model weights are
//! never committed; the page images in `tests/fixtures/ocr/` are synthetic
//! (original sentences set in Libertinus Serif, SIL OFL 1.1), and
//! `reference.json` records the RapidOCR reference runtime's output for them
//! with the screening recipe (`tools/model-export` `ocr_run._new_engine`).

#![cfg(feature = "hw-tests")]
#![allow(clippy::unwrap_used, clippy::print_stderr)]

use seeky_core::{CancelToken, EncodedImageFormat, ImageInput, OcrEngine, SessionConfig};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig, dev_ocr_dir_override};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PAGES: [&str; 3] = ["en-lines", "pt-lines", "blank"];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr")
}

fn ort_library() -> Option<PathBuf> {
    std::env::var_os("SEEKY_ORT_LIB")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

fn engine(tag: &str) -> Option<Arc<dyn OcrEngine>> {
    let (Some(library), Some(model_dir)) = (ort_library(), dev_ocr_dir_override()) else {
        eprintln!("skipping {tag}: set SEEKY_ORT_LIB and SEEKY_OCR_DIR");
        return None;
    };
    let cache = std::env::temp_dir().join(format!("seeky-ocr-hw-{}-{tag}", std::process::id()));
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: library,
            cache_dir: cache,
            webgpu_library_path: None,
        },
        Arc::new(seeky_core::NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("PP-OCRv6 tiny manifest");
    Some(
        registry
            .load_ocr_engine(&manifest, &SessionConfig::default())
            .expect("load the OCR engine"),
    )
}

fn reference() -> serde_json::Value {
    let bytes = std::fs::read(fixtures().join("reference.json")).expect("reference.json");
    serde_json::from_slice(&bytes).expect("reference json")
}

fn page(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join(format!("{name}.png"))).expect("fixture page")
}

/// Character error rate: Levenshtein distance over reference length.
fn cer(reference: &str, hypothesis: &str) -> f64 {
    let left: Vec<char> = reference.chars().collect();
    let right: Vec<char> = hypothesis.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.iter().enumerate() {
        let mut current = vec![i + 1; right.len() + 1];
        for (j, b) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(a != b);
            current[j + 1] = substitution.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        previous = current;
    }
    let distance = previous[right.len()] as f64;
    if left.is_empty() {
        distance
    } else {
        distance / left.len() as f64
    }
}

// SPEC-0009-R2, R7: the Rust pipeline reproduces the reference runtime.
#[test]
fn ppocrv6_tiny_matches_the_reference_runtime() {
    let Some(engine) = engine("parity") else {
        return;
    };
    let reference = reference();
    let cancel = CancelToken::new();
    for name in PAGES {
        let bytes = page(name);
        let result = engine
            .recognize_page_detailed(
                ImageInput::Encoded {
                    format: EncodedImageFormat::Png,
                    bytes: &bytes,
                },
                &cancel,
            )
            .expect("transcribe the fixture page");
        // The Rust engine recognizes each line on its own (its text never
        // depends on the other lines of the page), so it must equal the
        // reference runtime run line by line exactly, and stay within one
        // CER point of the screening recipe, which batches six lines.
        let expected = reference[name]["reference_line_by_line"]
            .as_str()
            .expect("line-by-line reference");
        assert_eq!(result.text, expected, "{name}: line-by-line parity");
        let screening = reference[name]["reference"].as_str().expect("reference");
        let error = cer(screening, &result.text);
        eprintln!(
            "{name}: CER vs screening reference {error:.4} ({:?})",
            result.mean_confidence
        );
        assert!(
            error <= 0.01,
            "{name}: CER {error:.4} vs the screening recipe"
        );
        if expected.is_empty() {
            assert!(result.lines.is_empty(), "blank page produced text");
            assert_eq!(result.mean_confidence, None);
        } else {
            assert_eq!(result.lines.len(), expected.lines().count());
            assert!(result.mean_confidence.is_some());
        }
    }
}

// SPEC-0009-R9
#[test]
fn ocr_transcription_is_byte_identical_across_runs() {
    let (Some(first), Some(second)) = (engine("determinism-a"), engine("determinism-b")) else {
        return;
    };
    let cancel = CancelToken::new();
    for name in PAGES {
        let bytes = page(name);
        let input = ImageInput::Encoded {
            format: EncodedImageFormat::Png,
            bytes: &bytes,
        };
        let runs = [
            first
                .recognize_page_detailed(input, &cancel)
                .expect("run 1"),
            first
                .recognize_page_detailed(input, &cancel)
                .expect("run 2"),
            second
                .recognize_page_detailed(input, &cancel)
                .expect("run 3"),
        ];
        for run in &runs[1..] {
            assert_eq!(run.text.as_bytes(), runs[0].text.as_bytes(), "{name}");
            let lines: Vec<&str> = run.lines.iter().map(|line| line.text.as_str()).collect();
            let first_lines: Vec<&str> = runs[0]
                .lines
                .iter()
                .map(|line| line.text.as_str())
                .collect();
            assert_eq!(lines, first_lines, "{name}: line order");
        }
    }
}
