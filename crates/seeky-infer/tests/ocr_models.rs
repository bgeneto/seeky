//! The OCR models on real ONNX Runtime (SPEC-0009-R2, R7, R9; ADR-0049,
//! ADR-0130).
//!
//! Opt-in (`--features hw-tests`): it needs the ONNX Runtime library
//! (`SEEKY_ORT_LIB`) and the directory of an OCR pack (`SEEKY_OCR_DIR`, a
//! debug-only development override). The id in the pack's `model.json` chooses
//! the reference, so the same tests check each model. The comparison with the
//! graphics card needs `SEEKY_WEBGPU_LIB` too. Model weights are never
//! committed; the page images in `tests/fixtures/ocr/` are synthetic (original
//! sentences set in Libertinus Serif, SIL OFL 1.1), and `reference.json` records
//! what RapidOCR reads on them with the settings of each pack (`tools/model-export`
//! `ocr_reference`).

#![cfg(feature = "hw-tests")]
#![allow(clippy::unwrap_used, clippy::print_stderr)]

use seeky_core::{
    CancelToken, EncodedImageFormat, ImageInput, OcrEngine, ProviderKind, ProviderPolicy,
    SessionConfig,
};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig, ValidatedManifest, dev_ocr_dir_override};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PAGES: [&str; 3] = ["en-lines", "pt-lines", "blank"];
/// The model of ADR-0130, which some tests are about.
const SUMOOCR: &str = "ocr/sumoocr-tiny";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr")
}

fn ort_library() -> Option<PathBuf> {
    std::env::var_os("SEEKY_ORT_LIB")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

fn webgpu_library() -> Option<PathBuf> {
    std::env::var_os("SEEKY_WEBGPU_LIB")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

/// The runtime and the pack under test, or `None` with a message.
fn pack(tag: &str) -> Option<(ModelRegistry, ValidatedManifest)> {
    let (Some(library), Some(model_dir)) = (ort_library(), dev_ocr_dir_override()) else {
        eprintln!("skipping {tag}: set SEEKY_ORT_LIB and SEEKY_OCR_DIR");
        return None;
    };
    let cache = std::env::temp_dir().join(format!("seeky-ocr-hw-{}-{tag}", std::process::id()));
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: library,
            cache_dir: cache,
            // ONNX Runtime keeps what the first start in the process names, so
            // every test names the card's plugin, also those on the processor.
            webgpu_library_path: webgpu_library(),
        },
        Arc::new(seeky_core::NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("the OCR manifest");
    Some((registry, manifest))
}

fn load(
    registry: &ModelRegistry,
    manifest: &ValidatedManifest,
    config: &SessionConfig,
) -> Arc<dyn OcrEngine> {
    registry
        .load_ocr_engine(manifest, config)
        .expect("load the OCR engine")
}

/// The id of the pack's model and its engine as the product loads it.
fn engine(tag: &str) -> Option<(String, Arc<dyn OcrEngine>)> {
    let (registry, manifest) = pack(tag)?;
    let engine = load(&registry, &manifest, &SessionConfig::default());
    Some((manifest.manifest().id.clone(), engine))
}

/// Whether the test about one model may run with the pack that is given.
fn is_about(tag: &str, model: &str, wanted: &str) -> bool {
    if model != wanted {
        eprintln!("skipping {tag}: SEEKY_OCR_DIR names {model}, not {wanted}");
    }
    model == wanted
}

/// What the reference runtime reads with the pack of `model`, by page.
fn reference(model: &str) -> serde_json::Value {
    let bytes = std::fs::read(fixtures().join("reference.json")).expect("reference.json");
    let mut all: serde_json::Value = serde_json::from_slice(&bytes).expect("reference json");
    let part = all[model].take();
    assert!(part.is_object(), "reference.json has no part for {model}");
    part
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
fn ocr_matches_the_reference_runtime() {
    let Some((model, engine)) = engine("parity") else {
        return;
    };
    let reference = reference(&model);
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
        // Exactly the screening recipe, which pads lines as Seeky does, though
        // to other widths, and within one CER point of the reference runtime
        // run line by line, which pads nothing: there the old model misses a
        // full stop.
        let expected = reference[name]["reference"].as_str().expect("reference");
        assert_eq!(result.text, expected, "{name}: parity");
        let unpadded = reference[name]["reference_line_by_line"]
            .as_str()
            .expect("line-by-line reference");
        let error = cer(unpadded, &result.text);
        eprintln!(
            "{name}: CER vs line by line {error:.4} ({:?})",
            result.mean_confidence
        );
        assert!(
            error <= 0.01,
            "{name}: CER {error:.4} vs the reference line by line"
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
    let (Some((_, first)), Some((_, second))) = (engine("determinism-a"), engine("determinism-b"))
    else {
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

fn read_page(engine: &Arc<dyn OcrEngine>, name: &str) -> String {
    let bytes = page(name);
    let input = ImageInput::Encoded {
        format: EncodedImageFormat::Png,
        bytes: &bytes,
    };
    engine
        .recognize_page_detailed(input, &CancelToken::new())
        .expect("transcribe the fixture page")
        .text
}

// SPEC-0009-R2, R7; ADR-0130: the FP32 graphs that Seeky ships read the pages as
// the published INT8 graphs do in another runtime, and as they were written.
#[test]
fn sumoocr_reads_the_reference_page() {
    let tag = "sumoocr-reference";
    let Some((model, engine)) = engine(tag) else {
        return;
    };
    if !is_about(tag, &model, SUMOOCR) {
        return;
    }
    let reference = reference(SUMOOCR);
    for name in PAGES {
        let text = read_page(&engine, name);
        for key in ["reference_line_by_line", "truth"] {
            let expected = reference[name][key].as_str().expect("expected text");
            let error = cer(expected, &text);
            eprintln!("{name}: CER vs {key} {error:.4}");
            assert!(error <= 0.01, "{name}: CER {error:.4} vs {key}: {text:?}");
        }
    }
}

/// How far the confidence of a line may be apart between the processor and the
/// card. The largest gap measured on these pages is 0.000002 (RTX 3090); batches
/// that pad a line to another width gave 0.017.
const CARD_CONFIDENCE_TOLERANCE: f32 = 0.001;

// SPEC-0009-R9, R35; ADR-0130: the processor and the card give the same text,
// though they share the lines of a page out in batches of other sizes.
#[test]
fn sumoocr_reads_the_same_on_processor_and_card() {
    let tag = "sumoocr-card";
    if webgpu_library().is_none() {
        eprintln!("skipping {tag}: set SEEKY_WEBGPU_LIB");
        return;
    }
    let Some((registry, manifest)) = pack(tag) else {
        return;
    };
    if !is_about(tag, &manifest.manifest().id, SUMOOCR) {
        return;
    }
    if registry.webgpu_adapter_choices().is_empty() {
        eprintln!("skipping {tag}: no graphics card for WebGPU");
        return;
    }
    let on = |provider| {
        let config = SessionConfig {
            provider_policy: ProviderPolicy::Explicit(provider),
            ..SessionConfig::default()
        };
        load(&registry, &manifest, &config)
    };
    let (processor, card) = (on(ProviderKind::Cpu), on(ProviderKind::WebGpu));
    assert_eq!(card.active_provider(), ProviderKind::WebGpu);
    // The page of the speed test has many lines of many widths.
    let (width, height, pixels) = seeky_infer::speed_test_page();
    let fixtures: Vec<(&str, Vec<u8>)> = PAGES.iter().map(|name| (*name, page(name))).collect();
    let mut inputs: Vec<(&str, ImageInput<'_>)> = fixtures
        .iter()
        .map(|(name, bytes)| {
            let format = EncodedImageFormat::Png;
            (*name, ImageInput::Encoded { format, bytes })
        })
        .collect();
    inputs.push((
        "speed test",
        ImageInput::Rgb8 {
            width,
            height,
            bytes: &pixels,
        },
    ));
    let cancel = CancelToken::new();
    for (name, input) in inputs {
        let read = |engine: &Arc<dyn OcrEngine>| {
            engine
                .recognize_page_detailed(input, &cancel)
                .expect("transcribe the page")
        };
        let (expected, result) = (read(&processor), read(&card));
        assert_eq!(result.text, expected.text, "{name}");
        assert_eq!(result.lines.len(), expected.lines.len(), "{name}");
        let gap = result
            .lines
            .iter()
            .zip(&expected.lines)
            .map(|(a, b)| (a.confidence.unwrap_or(0.0) - b.confidence.unwrap_or(0.0)).abs())
            .fold(0.0f32, f32::max);
        eprintln!(
            "{name}: {} lines, largest confidence gap {gap:.6}",
            result.lines.len()
        );
        assert!(
            gap <= CARD_CONFIDENCE_TOLERANCE,
            "{name}: confidence gap {gap}"
        );
    }
}
