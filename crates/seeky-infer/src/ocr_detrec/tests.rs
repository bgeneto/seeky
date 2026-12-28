//! Hardware-free tests of the detection + recognition OCR engine through the
//! registry loader with fake sessions (SPEC-0009-R2, R7, R8, R9, R29).

use super::*;
use crate::ModelRegistry;
use crate::fake::{FakeFactory, FakeRunner};
use crate::session::SessionLimits;
use crate::session::SessionSpec;
use crate::test_support::{TestDir, write_artifact};
use seeky_core::{
    InferEventSink, ModelRole, NoopEventSink, OcrTier, SessionConfig, TensorDtype, TensorSpec,
    Workload,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// SYNTHETIC detector and recognizer weights (never a real model).
const DET_WEIGHTS: &[u8] = b"synthetic-ocr-det-weights-v1";
const REC_WEIGHTS: &[u8] = b"synthetic-ocr-rec-weights-v1";
/// Dictionary of the fake recognizer: classes are blank, the letters, space.
const DICTIONARY: &str = "A\nB\nC\nE\nI\nK\nN\nO\nP\nR\nT\nV\n";

fn class_of(character: char) -> usize {
    if character == ' ' {
        return DICTIONARY.lines().count() + 1;
    }
    DICTIONARY
        .lines()
        .position(|entry| entry.starts_with(character))
        .map_or(0, |index| index + 1)
}

fn classes() -> usize {
    DICTIONARY.lines().count() + 2
}

pub(crate) fn ocr_manifest_value() -> serde_json::Value {
    let preprocessing =
        |recipe: &str, policy: &str, width: u32, height: u32, mean: f32, std: f32| {
            serde_json::json!({
                "recipe_id": recipe,
                "resize_policy": policy,
                "width": width,
                "height": height,
                "interpolation": "bilinear",
                "color_space": "bgr",
                "rescale_factor": 1.0 / 255.0,
                "mean": [mean, mean, mean],
                "std": [std, std, std],
                "layout": "nchw",
                "token_budget": null
            })
        };
    let io = |output_role: &str| {
        serde_json::json!({
            "inputs": [{"name": "x", "dtype": "f32", "role": "pixel_values"}],
            "outputs": [{"name": "fetch_name_0", "dtype": "f32", "role": output_role}],
            "pooling": "none",
            "normalize": false,
            "metric": null,
            "dimension": null,
            "truncatable_to": [],
            "output_activation": "none"
        })
    };
    let variant = |file: &str, bytes: &[u8]| {
        serde_json::json!([{
            "variant_id": "fp32-cpu",
            "precision": "fp32",
            "providers": ["cpu"],
            "shape_mode": {"kind": "dynamic"},
            "files": [crate::test_support::artifact(file, bytes)],
            "parity_group": "pg-ocr-v1",
            "ep_hints": null
        }])
    };
    let parity = serde_json::json!({
        "vectors_file": crate::test_support::artifact("parity.jsonl", PARITY),
        "reference_precision": "fp32",
        "metric": "exact_text",
        "load_check_tolerance": 0.0,
        "thresholds": {
            "min_mean_cosine": null,
            "min_neighbor_recall_at_100": null,
            "max_ndcg10_drop_points": null,
            "min_kendall_tau_b": null,
            "max_cer_delta_points": 0.0,
            "min_cross_modal_recall_at_10": null
        }
    });
    serde_json::json!({
        "schema_version": 1,
        "id": "ocr/fixture-detrec",
        "revision": "det1-rec1",
        "role": "ocr_recognize",
        "modalities": ["image"],
        "space_id": null,
        "default_channel": null,
        "languages": ["en", "pt"],
        "license": {
            "spdx": "MIT",
            "status": "allowed",
            "license_file": "LICENSE.txt",
            "notice_file": "NOTICE.txt",
            "upstream_url": null,
            "use_policy_note": null
        },
        "components": [
            {
                "name": "det",
                "modality": "image",
                "io": io("boxes"),
                "tokenizer": null,
                "prompts": null,
                "image_preprocessing": preprocessing("det-v1", "shortest_edge", 736, 736, 0.5, 0.5),
                "decode": null,
                "ocr": {
                    "kind": "db_detector",
                    "page_max_side": 2000,
                    "page_min_side": 30,
                    "size_multiple": 32,
                    "binarize_threshold": 0.2,
                    "box_threshold": 0.4,
                    "unclip_ratio": 1.4,
                    "max_candidates": 3000,
                    "min_box_side": 3.0,
                    "dilate": true,
                    "line_y_tolerance": 10,
                    "rotate_tall_crop_ratio": 1.5
                },
                "variants": variant("det.onnx", DET_WEIGHTS),
                "parity": parity.clone()
            },
            {
                "name": "rec",
                "modality": "image",
                "io": io("recognition_logits"),
                "tokenizer": null,
                "prompts": null,
                "image_preprocessing": preprocessing("rec-v1", "exact", 320, 48, 0.5, 0.5),
                "decode": null,
                "ocr": {
                    "kind": "ctc_recognizer",
                    "dictionary": crate::test_support::artifact("rec_dict.txt", DICTIONARY.as_bytes()),
                    "blank_index": 0,
                    "append_space": true,
                    "min_line_score": 0.5
                },
                "variants": variant("rec.onnx", REC_WEIGHTS),
                "parity": parity
            }
        ]
    })
}

const PARITY: &[u8] = br#"{"id":"page-0","kind":"ocr_image","expected_text":"ABC"}"#;

pub(crate) fn write_ocr_dir(root: &TestDir, manifest: &serde_json::Value) -> PathBuf {
    let dir = root.path().join("ocr");
    std::fs::create_dir_all(&dir).expect("ocr dir");
    write_artifact(&dir, "det.onnx", DET_WEIGHTS);
    write_artifact(&dir, "rec.onnx", REC_WEIGHTS);
    write_artifact(&dir, "rec_dict.txt", DICTIONARY.as_bytes());
    write_artifact(&dir, "parity.jsonl", PARITY);
    write_artifact(&dir, "LICENSE.txt", crate::test_support::LICENSE_TEXT);
    write_artifact(&dir, "NOTICE.txt", crate::test_support::NOTICE_TEXT);
    std::fs::write(
        dir.join("model.json"),
        serde_json::to_string_pretty(manifest).expect("manifest json"),
    )
    .expect("write manifest");
    dir
}

/// Fake detector: two text bars, the lower one listed first in the map so
/// reading order is the engine's work, not the fake's.
#[derive(Clone, Copy)]
enum DetScript {
    TwoBars,
    /// Enough lines for the page of the speed test.
    ManyBars,
    Blank,
}

fn fake_detector(script: DetScript) -> FakeRunner {
    FakeRunner::new(
        ProviderKind::Cpu,
        Workload::Indexing,
        Box::new(move |inputs: &[NamedTensor], outputs: &[TensorSpec]| {
            let (height, width) = match inputs[0].shape.as_slice() {
                [_, _, h, w] => (*h, *w),
                _ => (0, 0),
            };
            let mut map = vec![0.0f32; width * height];
            let bars = match script {
                DetScript::TwoBars => vec![(0.55, 0.65, 0.10, 0.80), (0.15, 0.25, 0.10, 0.60)],
                DetScript::ManyBars => (0..12)
                    .map(|bar| f64::from(bar) * 0.075 + 0.05)
                    .map(|top| (top, top + 0.02, 0.10, 0.80))
                    .collect(),
                DetScript::Blank => Vec::new(),
            };
            {
                for &(top, bottom, left, right) in &bars {
                    let rows = (height as f64 * top) as usize..(height as f64 * bottom) as usize;
                    for y in rows {
                        let cols = (width as f64 * left) as usize..(width as f64 * right) as usize;
                        for x in cols {
                            map[y * width + x] = 0.9;
                        }
                    }
                }
            }
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![1, 1, height, width],
                map,
            )])
        }),
    )
}

/// Frames the fake recognizer emits per line: a character then a blank,
/// padded with blanks so every row of one batch shares the frame count.
const FAKE_FRAMES: usize = 32;

/// Encode one scripted line as `[frames, classes]` probabilities.
fn encode_frames(line: &str, prob: f32, class_count: usize) -> Vec<f32> {
    let mut values = vec![0.0f32; FAKE_FRAMES * class_count];
    let mut frame = 0;
    for character in line.chars() {
        if frame + 1 >= FAKE_FRAMES {
            break;
        }
        values[frame * class_count + class_of(character).min(class_count - 1)] = prob;
        // The blank frame (class 0) separates repeats, as CTC requires.
        values[(frame + 1) * class_count] = prob;
        frame += 2;
    }
    values
}

/// Fake recognizer: emits one row per requested line, taking them from
/// `lines` in order, with probability `prob` on the char and blank frames.
///
/// A row is content-independent, so a batched call and a batch-of-one call
/// decode the same text when the scripted lines are the same.
fn fake_recognizer(lines: Vec<&'static str>, prob: f32, class_count: usize) -> FakeRunner {
    let cursor = AtomicUsize::new(0);
    FakeRunner::new(
        ProviderKind::Cpu,
        Workload::Indexing,
        Box::new(move |inputs: &[NamedTensor], outputs: &[TensorSpec]| {
            let batch = inputs
                .first()
                .and_then(|input| input.shape.first())
                .copied()
                .unwrap_or(1)
                .max(1);
            let mut values = Vec::with_capacity(batch * FAKE_FRAMES * class_count);
            for _ in 0..batch {
                let index = cursor.fetch_add(1, Ordering::SeqCst);
                let line = lines.get(index).copied().unwrap_or("");
                values.extend(encode_frames(line, prob, class_count));
            }
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![batch, FAKE_FRAMES, class_count],
                values,
            )])
        }),
    )
}

/// Fake recognizer whose row text encodes the line's own content width, so a
/// batched call and a batch-of-one call can be compared for parity: padding
/// never changes the count of ink columns.
fn content_recognizer(class_count: usize) -> FakeRunner {
    FakeRunner::new(
        ProviderKind::Cpu,
        Workload::Indexing,
        Box::new(move |inputs: &[NamedTensor], outputs: &[TensorSpec]| {
            let shape = inputs[0].shape.clone();
            // The fixture recipe is NCHW `[batch, 3, h, w]`, so channel 0 of
            // row 0 starts at the row's base and each column is one value on.
            let (rows, width, row_stride) = match shape.as_slice() {
                [rows, _, height, width] => (*rows, *width, 3 * height * width),
                _ => (1, 1, 3),
            };
            let values = inputs[0].f32_values()?.to_vec();
            let mut encoded = Vec::with_capacity(rows * FAKE_FRAMES * class_count);
            for row in 0..rows {
                let base = row * row_stride;
                let ink = (0..width)
                    .filter(|x| values.get(base + x).is_some_and(|value| *value != 0.0))
                    .count();
                let letter = (b'A' + (ink % 12) as u8) as char;
                encoded.extend(encode_frames(&letter.to_string(), 0.9, class_count));
            }
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![rows, FAKE_FRAMES, class_count],
                encoded,
            )])
        }),
    )
}

/// Fake recognizer that reads the same text in every line, as often as asked.
fn steady_recognizer() -> FakeRunner {
    FakeRunner::new(
        ProviderKind::Cpu,
        Workload::Indexing,
        Box::new(|inputs: &[NamedTensor], outputs: &[TensorSpec]| {
            let rows = inputs[0].shape.first().copied().unwrap_or(1);
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![rows, FAKE_FRAMES, classes()],
                encode_frames("AB", 0.9, classes()).repeat(rows),
            )])
        }),
    )
}

struct Fixture {
    _root: TestDir,
    dir: PathBuf,
    factory: Arc<FakeFactory>,
    engine: Arc<dyn OcrEngine>,
}

fn load(det: DetScript, lines: Vec<&'static str>, prob: f32, class_count: usize) -> Fixture {
    let root = TestDir::new("ocr-detrec");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    let lines = Mutex::new(Some(lines));
    let factory = Arc::new(FakeFactory::new(move |spec: &SessionSpec| {
        if spec.file.ends_with("det.onnx") {
            Ok(Box::new(fake_detector(det)) as Box<dyn SessionRunner>)
        } else {
            let script = lines
                .lock()
                .ok()
                .and_then(|mut lines| lines.take())
                .unwrap_or_default();
            Ok(Box::new(fake_recognizer(script, prob, class_count)) as Box<dyn SessionRunner>)
        }
    }));
    let registry = registry(&root, Arc::clone(&factory));
    let manifest = registry.inspect_manifest(&dir, false).expect("manifest");
    let engine = registry
        .load_ocr_engine(&manifest, &SessionConfig::default())
        .expect("ocr engine");
    Fixture {
        _root: root,
        dir,
        factory,
        engine,
    }
}

fn registry(root: &TestDir, factory: Arc<FakeFactory>) -> ModelRegistry {
    struct NoTokenizers;
    impl crate::tokens::TokenizerFactory for NoTokenizers {
        fn create(
            &self,
            _spec: &seeky_core::TokenizerSpec,
            _path: &Path,
        ) -> Result<Arc<dyn crate::tokens::TokenizerBackend>> {
            Err(InferError::ComponentNotFound {
                component: "tokenizer",
            })
        }
    }
    let sink: Arc<dyn InferEventSink> = Arc::new(NoopEventSink);
    ModelRegistry::with_factory(
        root.path().join("cache"),
        sink,
        factory,
        Arc::new(NoTokenizers),
    )
}

static WHITE_PAGE: [u8; 200 * 100 * 3] = [255; 200 * 100 * 3];

fn page() -> ImageInput<'static> {
    ImageInput::Rgb8 {
        width: 200,
        height: 100,
        bytes: &WHITE_PAGE,
    }
}

// SPEC-0009-R2, R7
#[test]
fn model_backed_tier_loads_one_family_only() {
    let fixture = load(DetScript::TwoBars, vec!["AB", "C"], 0.9, classes());
    let specs = fixture.factory.specs();
    assert_eq!(specs.len(), 2, "exactly one detector and one recognizer");
    assert!(specs[0].file.ends_with("det.onnx"));
    assert!(specs[1].file.ends_with("rec.onnx"));
    assert!(specs.iter().all(|spec| spec.workload == Workload::Indexing));
    let engine = &fixture.engine;
    assert_eq!(
        engine.identity(),
        &OcrCapabilityIdentity::Asset {
            asset_id: "ocr/fixture-detrec".into(),
            revision: "det1-rec1".into(),
        }
    );
    let descriptor = engine.descriptor().expect("model-backed descriptor");
    assert_eq!(descriptor.role, ModelRole::OcrRecognize);
    assert_eq!(descriptor.component, "rec");
    assert_eq!(engine.tier(), OcrTier::CpuDefault);
    assert_eq!(engine.supported_languages(), ["en", "pt"]);
}

/// The sessions of an OCR engine carry the threads and the place of the plan of
/// `mode`, here for an efficient core and for a performance core.
fn assert_ocr_follows_the_plan(mode: seeky_core::GovernorMode) {
    let cpu = |number: u8, class: u8| seeky_core::LogicalCpu {
        id: u32::from(number),
        group: 0,
        number,
        core: u32::from(number),
        class,
    };
    let topology = seeky_core::CpuTopology::new(vec![cpu(0, 1), cpu(1, 0), cpu(2, 0)]);
    let plan = seeky_core::thread_plan(&topology, mode, seeky_core::Processor::Cpu);
    let config = SessionConfig {
        indexing_intra_op_threads: plan.threads,
        indexing_placement: plan.placement,
        ..SessionConfig::default()
    };
    let root = TestDir::new("ocr-planned");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    let factory = Arc::new(FakeFactory::new(|_spec: &SessionSpec| {
        Ok(Box::new(fake_detector(DetScript::Blank)) as Box<dyn SessionRunner>)
    }));
    let registry = registry(&root, Arc::clone(&factory));
    let manifest = registry.inspect_manifest(&dir, false).expect("manifest");
    registry
        .load_ocr_engine(&manifest, &config)
        .expect("ocr engine");
    let specs = factory.specs();
    assert_eq!(specs.len(), 2);
    for spec in specs {
        assert_eq!(spec.intra_op_threads, plan.threads);
        assert_eq!(spec.placement, plan.placement);
    }
}

// SPEC-0007-R77
#[test]
fn default_mode_places_indexing_threads() {
    assert_ocr_follows_the_plan(seeky_core::GovernorMode::Default);
}

// SPEC-0007-R77, R3
#[test]
fn full_speed_places_indexing_threads() {
    assert_ocr_follows_the_plan(seeky_core::GovernorMode::FullSpeed);
}

// SPEC-0009-R8, R9
#[test]
fn detrec_engine_transcribes_lines_in_reading_order() {
    let fixture = load(
        DetScript::TwoBars,
        vec!["ABC", "BOOK PRINT"],
        0.9,
        classes(),
    );
    let page_text = fixture
        .engine
        .recognize_page_detailed(page(), &CancelToken::new())
        .expect("page");
    // The upper bar is recognized first although the fake lists it second.
    assert_eq!(page_text.text, "ABC\nBOOK PRINT");
    assert_eq!(page_text.lines.len(), 2);
    assert_eq!(page_text.lines[0].text, "ABC");
    let confidence = page_text.mean_confidence.expect("scored lines");
    assert!((confidence - 0.9).abs() < 1e-5);
}

// SPEC-0009-R37: the bench reports the stages apart, so one page carries its
// detection and recognition wall-clock beside the page total, and timing it
// changes nothing a reader sees.
#[test]
fn ocr_result_reports_detection_and_recognition_durations() {
    let fixture = load(
        DetScript::TwoBars,
        vec!["ABC", "BOOK PRINT"],
        0.9,
        classes(),
    );
    let page_text = fixture
        .engine
        .recognize_page_detailed(page(), &CancelToken::new())
        .expect("page");
    let stage_timings = page_text
        .stage_timings
        .expect("the model-backed engine times its stages");
    assert!(
        !stage_timings.detection.is_zero(),
        "the detector pass is measured: {stage_timings:?}"
    );
    assert!(
        !stage_timings.recognition.is_zero(),
        "the recognizer batches are measured: {stage_timings:?}"
    );
    assert!(
        stage_timings.detection + stage_timings.recognition <= stage_timings.page,
        "both stages happen inside the page: {stage_timings:?}"
    );
    assert_eq!(page_text.text, "ABC\nBOOK PRINT");
    assert_eq!(page_text.lines.len(), 2);
}

// SPEC-0009-R8
#[test]
fn recognize_page_returns_the_detailed_text() {
    let first = load(DetScript::TwoBars, vec!["AB", "C"], 0.9, classes());
    let second = load(DetScript::TwoBars, vec!["AB", "C"], 0.9, classes());
    let text = first
        .engine
        .recognize_page(page(), &CancelToken::new())
        .expect("text");
    let detailed = second
        .engine
        .recognize_page_detailed(page(), &CancelToken::new())
        .expect("detailed");
    assert_eq!(text, detailed.text);
}

// SPEC-0009-R9 (hardware-free half; the hw-tests run proves it on ORT)
#[test]
fn identical_inputs_give_identical_transcriptions() {
    let runs: Vec<OcrPageText> = (0..2)
        .map(|_| {
            load(DetScript::TwoBars, vec!["PIANO", "TREK"], 0.8, classes())
                .engine
                .recognize_page_detailed(page(), &CancelToken::new())
                .expect("page")
        })
        .collect();
    assert_eq!(runs[0], runs[1]);
}

// SPEC-0009-R13 support: a blank page has no lines and no confidence.
#[test]
fn blank_page_yields_no_lines_and_no_confidence() {
    let fixture = load(DetScript::Blank, vec![], 0.9, classes());
    let page_text = fixture
        .engine
        .recognize_page_detailed(page(), &CancelToken::new())
        .expect("blank page");
    assert!(page_text.text.is_empty());
    assert!(page_text.lines.is_empty());
    assert_eq!(page_text.mean_confidence, None);
}

#[test]
fn low_confidence_lines_are_dropped() {
    let fixture = load(DetScript::TwoBars, vec!["AB", "C"], 0.3, classes());
    let page_text = fixture
        .engine
        .recognize_page_detailed(page(), &CancelToken::new())
        .expect("page");
    assert!(page_text.lines.is_empty());
}

#[test]
fn recognizer_class_count_mismatch_is_a_typed_error() {
    let fixture = load(DetScript::TwoBars, vec!["AB"], 0.9, classes() + 3);
    assert!(matches!(
        fixture
            .engine
            .recognize_page_detailed(page(), &CancelToken::new()),
        Err(InferError::ShapeMismatch { .. })
    ));
}

#[test]
fn cancelled_page_is_a_typed_error() {
    let fixture = load(DetScript::TwoBars, vec!["AB"], 0.9, classes());
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        fixture.engine.recognize_page_detailed(page(), &cancel),
        Err(InferError::Cancelled)
    ));
}

// SPEC-0009-R9, AGENTS.md section 6: malformed input never panics.
#[test]
fn malformed_images_are_typed_errors_and_never_panic() {
    let fixture = load(DetScript::TwoBars, vec!["AB", "C"], 0.9, classes());
    let engine = &fixture.engine;
    let cancel = CancelToken::new();
    let cases = [
        ImageInput::Rgb8 {
            width: 2,
            height: 2,
            bytes: &[1, 2, 3],
        },
        ImageInput::Rgb8 {
            width: 0,
            height: 0,
            bytes: &[],
        },
        ImageInput::Encoded {
            format: seeky_core::EncodedImageFormat::Png,
            bytes: &[],
        },
        ImageInput::Encoded {
            format: seeky_core::EncodedImageFormat::Png,
            bytes: &[0x89, b'P', b'N', b'G', 0, 0, 0, 0],
        },
        ImageInput::Encoded {
            format: seeky_core::EncodedImageFormat::Jpeg,
            bytes: &[0xff, 0xd8, 0xff, 0x00],
        },
    ];
    for case in cases {
        assert!(matches!(
            engine.recognize_page_detailed(case, &cancel),
            Err(InferError::InvalidImage { .. })
        ));
    }
    // Deterministic pseudo-random garbage in every encoded format.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    for round in 0..64 {
        let length = 1 + (round * 37) % 300;
        let bytes: Vec<u8> = (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        for format in [
            seeky_core::EncodedImageFormat::Png,
            seeky_core::EncodedImageFormat::Jpeg,
            seeky_core::EncodedImageFormat::Webp,
        ] {
            let result = engine.recognize_page_detailed(
                ImageInput::Encoded {
                    format,
                    bytes: &bytes,
                },
                &cancel,
            );
            assert!(result.is_err(), "garbage decoded as an image");
        }
    }
    // A sliver whose limit-side resize would be enormous is refused, typed.
    let sliver = vec![0u8; 400 * 3];
    assert!(matches!(
        engine.recognize_page_detailed(
            ImageInput::Rgb8 {
                width: 1,
                height: 400,
                bytes: &sliver,
            },
            &cancel,
        ),
        Err(InferError::InvalidImage {
            reason: ImageErrorReason::Oversized
        })
    ));
    // Tiny but valid pages are processed or refused, never a panic.
    for (width, height) in [(1usize, 1usize), (3, 3), (40, 30)] {
        let bytes = vec![0u8; width * height * 3];
        let _ = engine.recognize_page_detailed(
            ImageInput::Rgb8 {
                width: width as u32,
                height: height as u32,
                bytes: &bytes,
            },
            &cancel,
        );
    }
}

#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("buffer").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// SPEC-0009-R29
#[test]
fn ocr_spans_and_errors_contain_no_page_content() {
    const SENTINEL: &str = "PRIVATE TOKEN";
    let fixture = load(
        DetScript::TwoBars,
        vec![SENTINEL, "CONTRACT"],
        0.9,
        classes(),
    );
    let buffer = Buffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .without_time()
        .with_ansi(false)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
        .with_writer(move || writer.clone())
        .finish();
    let page_text = tracing::subscriber::with_default(subscriber, || {
        let page_text = fixture
            .engine
            .recognize_page_detailed(page(), &CancelToken::new())
            .expect("page");
        let cancel = CancelToken::new();
        cancel.cancel();
        let error = fixture
            .engine
            .recognize_page_detailed(page(), &cancel)
            .expect_err("cancelled");
        tracing::error!(error = %error, "ocr failed");
        page_text
    });
    assert!(page_text.text.contains(SENTINEL), "the fake really ran");
    let logged = String::from_utf8(buffer.0.lock().expect("buffer").clone()).expect("utf8");
    assert!(logged.contains("infer.ocr.page"), "span captured: {logged}");
    let dir = fixture.dir.to_string_lossy().to_string();
    for banned in [SENTINEL, "CONTRACT", dir.as_str(), "rec_dict"] {
        assert!(!logged.contains(banned), "span leaked {banned}: {logged}");
    }
}

fn mutate(edit: impl FnOnce(&mut serde_json::Value)) -> Result<crate::ValidatedManifest> {
    let root = TestDir::new("ocr-manifest");
    let mut value = ocr_manifest_value();
    edit(&mut value);
    let dir = write_ocr_dir(&root, &value);
    crate::manifest::inspect_manifest(&dir, false)
}

fn violation_field(result: Result<crate::ValidatedManifest>) -> &'static str {
    match result {
        Err(InferError::ManifestInvalid { field, .. }) => field,
        other => panic!("expected a manifest violation, got {other:?}"),
    }
}

// SPEC-0009-R2, R5, P8: the recipe is validated fail-closed.
#[test]
fn ocr_manifest_validation_errors_are_typed() {
    assert!(mutate(|_| {}).is_ok(), "the fixture manifest is valid");
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][0]["ocr"] = serde_json::Value::Null;
        })),
        "ocr"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][0]["image_preprocessing"]["resize_policy"] = "exact".into();
        })),
        "image_preprocessing.resize_policy"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][0]["ocr"]["box_threshold"] = 1.5.into();
        })),
        "ocr.threshold"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][0]["ocr"]["unclip_ratio"] = 0.0.into();
        })),
        "ocr.geometry"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][0]["ocr"]["page_max_side"] = 10.into();
        })),
        "ocr.page"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][0]["io"]["outputs"][0]["role"] = "logits".into();
        })),
        "components.io.outputs"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][1]["ocr"]["dictionary"]["sha256"] = "XYZ".into();
        })),
        "sha256"
    );
    assert_eq!(
        violation_field(mutate(|value| {
            value["components"][1]["ocr"]["min_line_score"] = (-0.1).into();
        })),
        "ocr.min_line_score"
    );
    // Two detectors is a second family member, not one family (R2).
    assert_eq!(
        violation_field(mutate(|value| {
            let detector = value["components"][0]["ocr"].clone();
            value["components"][1]["ocr"] = detector;
            value["components"][1]["io"]["outputs"][0]["role"] = "boxes".into();
            value["components"][1]["image_preprocessing"]["resize_policy"] = "shortest_edge".into();
        })),
        "components.ocr"
    );
    // An OCR recipe on a non-OCR role is refused.
    assert_eq!(
        violation_field(mutate(|value| {
            value["role"] = "rerank".into();
        })),
        "ocr"
    );
    // Unknown recipe fields are refused, not ignored.
    assert!(matches!(
        mutate(|value| {
            value["components"][0]["ocr"]["temperature"] = 0.7.into();
        }),
        Err(InferError::ManifestInvalid { .. })
    ));
}

#[test]
fn loader_verifies_the_dictionary_and_refuses_other_roles() {
    let root = TestDir::new("ocr-dict");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    std::fs::write(dir.join("rec_dict.txt"), b"tampered\n").expect("tamper");
    let factory = Arc::new(FakeFactory::new(|_spec: &SessionSpec| {
        Ok(Box::new(fake_detector(DetScript::Blank)) as Box<dyn SessionRunner>)
    }));
    let registry = registry(&root, Arc::clone(&factory));
    let manifest = registry.inspect_manifest(&dir, false).expect("manifest");
    assert!(matches!(
        registry.load_ocr_engine(&manifest, &SessionConfig::default()),
        Err(InferError::ChecksumMismatch { .. })
    ));
    assert!(factory.specs().is_empty(), "no session before verification");

    let mut detector_only = ocr_manifest_value();
    detector_only["role"] = "ocr_detect".into();
    let components = detector_only["components"]
        .as_array_mut()
        .expect("components");
    components.truncate(1);
    let other = TestDir::new("ocr-det-only");
    let dir = write_ocr_dir(&other, &detector_only);
    let manifest = registry
        .inspect_manifest(&dir, false)
        .expect("det manifest");
    assert!(matches!(
        registry.load_ocr_engine(&manifest, &SessionConfig::default()),
        Err(InferError::ManifestInvalid { field: "role", .. })
    ));
}

// SPEC-0013-R22: the development override is ignored by release builds.
#[test]
fn ocr_dir_override_is_debug_only() {
    let value = Some(std::ffi::OsString::from("C:/ocr/override"));
    assert_eq!(ocr_dir_override(value.clone(), false), None);
    assert_eq!(
        ocr_dir_override(value, true),
        Some(PathBuf::from("C:/ocr/override"))
    );
    assert_eq!(ocr_dir_override(None, true), None);
}

// ADR-0053 decisions 1, 6, 11; SPEC-0012-R39, R42: WebGPU runs the shipped CPU
// OCR graphs and falls back cleanly to CPU when a WebGPU session fails to load.
#[test]
fn explicit_webgpu_reuses_cpu_ocr_variant_and_falls_back_on_failure() {
    let root = TestDir::new("ocr-webgpu");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    let factory = Arc::new(FakeFactory::new(|_spec: &SessionSpec| {
        Ok(Box::new(fake_detector(DetScript::Blank)) as Box<dyn SessionRunner>)
    }));
    let reg = registry(&root, Arc::clone(&factory));
    let manifest = reg.inspect_manifest(&dir, false).expect("manifest");
    let _engine = reg
        .load_ocr_engine(
            &manifest,
            &SessionConfig {
                provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("WebGPU loads the shipped CPU OCR graphs");
    let specs = factory.specs();
    assert_eq!(specs.len(), 2, "detector and recognizer sessions");
    assert!(
        specs.iter().all(|s| s.provider == ProviderKind::WebGpu),
        "both OCR sessions must target WebGPU"
    );

    // Fallback: if WebGPU session creation fails, load_ocr_engine falls back to CPU.
    let failing = Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        if spec.provider == ProviderKind::WebGpu {
            return Err(InferError::ProviderUnavailable {
                provider: ProviderKind::WebGpu,
            });
        }
        Ok(Box::new(fake_detector(DetScript::Blank)) as Box<dyn SessionRunner>)
    }));
    let reg_fallback = registry(&root, Arc::clone(&failing));
    let manifest = reg_fallback
        .inspect_manifest(&dir, false)
        .expect("manifest");
    let _engine = reg_fallback
        .load_ocr_engine(
            &manifest,
            &SessionConfig {
                provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("falls back to CPU when WebGPU fails");
    let fb_specs = failing.specs();
    assert!(
        fb_specs
            .iter()
            .filter(|s| s.provider == ProviderKind::Cpu)
            .count()
            == 2,
        "both OCR sessions fall back to CPU"
    );
}

fn parity_io() -> ComponentIo {
    ComponentIo {
        inputs: vec![TensorSpec {
            name: "x".to_string(),
            dtype: TensorDtype::F32,
            role: TensorRole::PixelValues,
        }],
        outputs: vec![TensorSpec {
            name: "logits".to_string(),
            dtype: TensorDtype::F32,
            role: TensorRole::RecognitionLogits,
        }],
        pooling: seeky_core::PoolingMode::None,
        normalize: false,
        metric: None,
        dimension: None,
        truncatable_to: Vec::new(),
        output_activation: seeky_core::OutputActivation::None,
    }
}

fn parity_preprocessing() -> ImagePreprocessingSpec {
    ImagePreprocessingSpec {
        recipe_id: "rec-v1".to_string(),
        resize_policy: seeky_core::ResizePolicy::Exact,
        width: 320,
        height: 48,
        interpolation: seeky_core::Interpolation::Bilinear,
        color_space: ColorSpace::Bgr,
        rescale_factor: 1.0 / 255.0,
        mean: [0.5; 3],
        std: [0.5; 3],
        layout: seeky_core::ImageLayout::Nchw,
        token_budget: None,
    }
}

/// One synthetic line of `ink` content pixels (a white bar on black).
fn prepared_line(ink: usize) -> PreparedLine {
    let height = 48;
    let data = vec![255u8; ink * height * 3];
    let image = Raster::new(ink, height, data).expect("a raster");
    let (_, padded) = line_widths(image.width, image.height, 48, 320);
    PreparedLine { image, padded }
}

fn counted(runner: FakeRunner) -> (Mutex<Box<dyn SessionRunner>>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counting = CountedRunner {
        inner: runner,
        calls: Arc::clone(&calls),
    };
    (
        Mutex::new(Box::new(counting) as Box<dyn SessionRunner>),
        calls,
    )
}

struct CountedRunner {
    inner: FakeRunner,
    calls: Arc<AtomicUsize>,
}

impl SessionRunner for CountedRunner {
    fn run(&mut self, inputs: &[NamedTensor], outputs: &[TensorSpec]) -> Result<Vec<NamedTensor>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.run(inputs, outputs)
    }

    fn reconfigure(&mut self, limits: SessionLimits) -> Result<()> {
        self.inner.reconfigure(limits)
    }
}

// SPEC-0009-R35, plan S4.3: width-bucketed line batching changes how many lines
// share one `rec` call, never the decoded text. Batch-1 is the baseline on the
// same synthetic inputs.
#[test]
fn ocr_rec_batches_lines_by_width_bucket_with_parity() {
    let lines = vec![
        prepared_line(40),
        prepared_line(120),
        prepared_line(60),
        prepared_line(300),
    ];
    let io = parity_io();
    let preprocessing = parity_preprocessing();
    let table = CharacterTable::from_dictionary(
        DICTIONARY.as_bytes(),
        &seeky_core::CtcRecognizerSpec {
            dictionary: crate::test_support::artifact("rec_dict.txt", DICTIONARY.as_bytes()),
            blank_index: 0,
            append_space: true,
            min_line_score: 0.5,
        },
    )
    .expect("table");

    let recognize = |limit: usize| {
        let (session, calls) = counted(content_recognizer(classes()));
        let decoded = recognize_prepared(
            &Recognizer {
                session: &session,
                io: &io,
                preprocessing: &preprocessing,
                table: &table,
                limit,
                provider: ProviderKind::Cpu,
            },
            &lines,
            &CancelToken::new(),
        )
        .expect("recognized");
        (decoded, calls.load(Ordering::SeqCst))
    };
    let (batched, batched_calls) = recognize(4);
    let (single, single_calls) = recognize(1);

    assert_eq!(batched.len(), lines.len());
    assert_eq!(
        batched
            .iter()
            .map(|(text, _)| text.clone())
            .collect::<Vec<_>>(),
        single
            .iter()
            .map(|(text, _)| text.clone())
            .collect::<Vec<_>>(),
        "batching never changes the decoded text"
    );
    assert_eq!(single_calls, lines.len(), "batch-1 is one call per line");
    assert_eq!(batched_calls, 1, "one call for four lines in one bucket");
    assert!(
        batched
            .iter()
            .all(|(text, score)| !text.is_empty() && *score > 0.5)
    );

    // A line of another width is a call of its own, whatever the ceiling.
    let wide = vec![prepared_line(40), prepared_line(1_800), prepared_line(60)];
    assert_eq!(line_batches(&wide, 16), [vec![0, 2], vec![1]]);

    // The ceiling: 16 lines on WebGPU, 4 on CPU, and the rollback knob.
    assert_eq!(rec_batch_limit(ProviderKind::WebGpu, None), 16);
    assert_eq!(rec_batch_limit(ProviderKind::Cpu, None), 4);
    assert_eq!(rec_batch_limit(ProviderKind::WebGpu, Some("1")), 1);
    assert_eq!(rec_batch_limit(ProviderKind::Cpu, Some(" 8 ")), 8);
    assert_eq!(rec_batch_limit(ProviderKind::Cpu, Some("garbage")), 4);
    assert_eq!(
        rec_batch_limit(
            ProviderKind::Cpu,
            std::env::var(OCR_REC_MAX_BATCH_ENV).ok().as_deref()
        ),
        rec_batch_limit(
            ProviderKind::Cpu,
            std::env::var(OCR_REC_MAX_BATCH_ENV).ok().as_deref()
        )
    );
}

/// The width one line is padded to when it is recognized on its own, worked out
/// apart from the planner.
fn width_alone(line: &PreparedLine) -> usize {
    line.padded.div_ceil(REC_WIDTH_BUCKET) * REC_WIDTH_BUCKET
}

proptest::proptest! {
    // SPEC-0009-R35: a batch pads to one width, and that is the width each of
    // its lines would be padded to alone.
    #[test]
    fn lines_of_another_padded_width_never_share_a_batch(
        widths in proptest::collection::vec(1usize..2_000, 0..64),
        limit in 0usize..20,
    ) {
        let lines: Vec<PreparedLine> = widths
            .iter()
            .map(|&padded| PreparedLine {
                image: Raster::new(1, 1, vec![0; 3]).expect("a raster"),
                padded,
            })
            .collect();
        let batches = line_batches(&lines, limit);
        let limit = limit.max(1);
        let mut per_width = std::collections::BTreeMap::<usize, usize>::new();
        for line in &lines {
            *per_width.entry(width_alone(line)).or_default() += 1;
        }
        for batch in &batches {
            proptest::prop_assert!(!batch.is_empty() && batch.len() <= limit);
            let width = width_alone(&lines[batch[0]]);
            proptest::prop_assert!(batch.iter().all(|&index| width_alone(&lines[index]) == width));
        }
        let mut seen: Vec<usize> = batches.iter().flatten().copied().collect();
        seen.sort_unstable();
        proptest::prop_assert_eq!(seen, (0..lines.len()).collect::<Vec<_>>());
        // No more calls than one width needs.
        let calls: usize = per_width.values().map(|count| count.div_ceil(limit)).sum();
        proptest::prop_assert_eq!(batches.len(), calls);
    }
}

// SPEC-0009-R35: the recognizer is given the same numbers for a line, whatever
// else is on the page, so it reads the same text.
#[test]
fn a_line_gets_the_same_input_tensor_alone_and_in_any_batch() {
    // Each line has its own gray, which names it in a recorded row.
    let line = |ink: usize, gray: u8| {
        let image = Raster::new(ink, 48, vec![gray; ink * 48 * 3]).expect("a raster");
        let (_, padded) = line_widths(image.width, image.height, 48, 320);
        PreparedLine { image, padded }
    };
    let table = CharacterTable::from_dictionary(
        DICTIONARY.as_bytes(),
        &seeky_core::CtcRecognizerSpec {
            dictionary: crate::test_support::artifact("rec_dict.txt", DICTIONARY.as_bytes()),
            blank_index: 0,
            append_space: true,
            min_line_score: 0.5,
        },
    )
    .expect("table");
    let io = parity_io();
    let preprocessing = parity_preprocessing();
    // The tensor row of every line, by the first value of the row.
    let rows = |lines: &[PreparedLine], limit: usize| {
        type Rows = std::collections::BTreeMap<u32, (Vec<usize>, Vec<f32>)>;
        let seen = Arc::new(Mutex::new(Rows::new()));
        let record = Arc::clone(&seen);
        let class_count = classes();
        let session: Mutex<Box<dyn SessionRunner>> = Mutex::new(Box::new(FakeRunner::new(
            ProviderKind::Cpu,
            Workload::Indexing,
            Box::new(move |inputs: &[NamedTensor], outputs: &[TensorSpec]| {
                let shape = inputs[0].shape.clone();
                let batch = shape[0];
                let values = inputs[0].f32_values()?;
                for row in values.chunks_exact(values.len() / batch) {
                    record
                        .lock()
                        .expect("rows")
                        .insert(row[0].to_bits(), (shape[1..].to_vec(), row.to_vec()));
                }
                Ok(vec![NamedTensor::f32(
                    &outputs[0].name,
                    vec![batch, FAKE_FRAMES, class_count],
                    encode_frames("A", 0.9, class_count).repeat(batch),
                )])
            }),
        )));
        recognize_prepared(
            &Recognizer {
                session: &session,
                io: &io,
                preprocessing: &preprocessing,
                table: &table,
                limit,
                provider: ProviderKind::Cpu,
            },
            lines,
            &CancelToken::new(),
        )
        .expect("recognized");
        seen.lock().expect("rows").clone()
    };
    // Widths on both sides of a bucket edge, and close enough to share a batch
    // under a looser rule.
    let page: Vec<PreparedLine> = [40, 300, 330, 340, 500, 700]
        .into_iter()
        .zip(1u8..)
        .map(|(ink, gray)| line(ink, gray * 30))
        .collect();
    let alone: std::collections::BTreeMap<_, _> = page
        .iter()
        .flat_map(|line| rows(std::slice::from_ref(line), 1))
        .collect();
    assert_eq!(alone.len(), page.len());
    for limit in [2, 4, 16] {
        let together = rows(&page, limit);
        assert_eq!(together.len(), page.len(), "limit {limit}");
        for (gray, (shape, values)) in &together {
            assert_eq!(&alone[gray].0, shape, "limit {limit}");
            assert!(alone[gray].1 == *values, "limit {limit}: other values");
        }
    }
}

// SPEC-0012-R7: an OCR WebGPU session that creates cleanly but fails on its
// initial load-time probe falls back to CPU and caches the refusal.
#[test]
fn ocr_non_cpu_probe_failure_falls_back_to_cpu() {
    struct FailRun;
    impl SessionRunner for FailRun {
        fn run(
            &mut self,
            _inputs: &[crate::session::NamedTensor],
            _outputs: &[seeky_core::TensorSpec],
        ) -> Result<Vec<crate::session::NamedTensor>> {
            Err(InferError::Runtime {
                provider: ProviderKind::WebGpu,
                code: -1,
            })
        }

        fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
            Ok(())
        }
    }

    let root = TestDir::new("ocr-webgpu-probe-fail");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    let factory = Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        if spec.provider == ProviderKind::WebGpu {
            return Ok(Box::new(FailRun) as Box<dyn SessionRunner>);
        }
        Ok(Box::new(fake_detector(DetScript::Blank)) as Box<dyn SessionRunner>)
    }));
    let reg = registry(&root, Arc::clone(&factory));
    let manifest = reg.inspect_manifest(&dir, false).expect("manifest");
    let config = SessionConfig {
        provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
        ..SessionConfig::default()
    };
    let engine = reg
        .load_ocr_engine(&manifest, &config)
        .expect("falls back to CPU when WebGPU OCR probe fails");
    assert_eq!(
        engine.descriptor().expect("descriptor").provider,
        ProviderKind::Cpu
    );

    let webgpu_after_first = factory
        .specs()
        .iter()
        .filter(|s| s.provider == ProviderKind::WebGpu)
        .count();
    assert_eq!(webgpu_after_first, 2, "det + rec created once on WebGPU");

    // Second load must skip WebGPU because the refusal is cached.
    let second = reg
        .load_ocr_engine(&manifest, &config)
        .expect("second load serves CPU directly");
    assert_eq!(
        second.descriptor().expect("descriptor").provider,
        ProviderKind::Cpu
    );
    let webgpu_after_second = factory
        .specs()
        .iter()
        .filter(|s| s.provider == ProviderKind::WebGpu)
        .count();
    assert_eq!(
        webgpu_after_second, webgpu_after_first,
        "refused WebGPU OCR provider is not re-entered"
    );
}

// SPEC-0012-R7: even when `det` succeeds on a blank page (zero boxes), a broken
// `rec` session on WebGPU must be caught by `probe_sessions` on load and fall
// back cleanly to CPU.
#[test]
fn ocr_non_cpu_rec_probe_failure_falls_back_to_cpu() {
    struct FailRecRun;
    impl SessionRunner for FailRecRun {
        fn run(
            &mut self,
            _inputs: &[crate::session::NamedTensor],
            _outputs: &[seeky_core::TensorSpec],
        ) -> Result<Vec<crate::session::NamedTensor>> {
            Err(InferError::Runtime {
                provider: ProviderKind::WebGpu,
                code: -1,
            })
        }

        fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
            Ok(())
        }
    }

    let root = TestDir::new("ocr-webgpu-rec-probe-fail");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    let factory = Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        if spec.provider == ProviderKind::WebGpu && spec.file.to_string_lossy().contains("rec") {
            return Ok(Box::new(FailRecRun) as Box<dyn SessionRunner>);
        }
        Ok(Box::new(fake_detector(DetScript::Blank)) as Box<dyn SessionRunner>)
    }));
    let reg = registry(&root, Arc::clone(&factory));
    let manifest = reg.inspect_manifest(&dir, false).expect("manifest");
    let engine = reg
        .load_ocr_engine(
            &manifest,
            &SessionConfig {
                provider_policy: seeky_core::ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("rec probe failure must fall back to CPU");
    assert_eq!(
        engine.descriptor().expect("descriptor").provider,
        ProviderKind::Cpu
    );
}

// SPEC-0012-R72: the OCR part of the speed test asks for no session of another
// model and leaves the records of the others.
#[test]
fn the_ocr_speed_test_loads_no_other_model() {
    let root = TestDir::new("ocr-speed-test");
    let dir = write_ocr_dir(&root, &ocr_manifest_value());
    let factory = Arc::new(FakeFactory::new(|spec: &SessionSpec| {
        Ok(Box::new(if spec.file.ends_with("det.onnx") {
            fake_detector(DetScript::ManyBars)
        } else {
            steady_recognizer()
        }) as Box<dyn SessionRunner>)
    }));
    let registry = registry(&root, Arc::clone(&factory));
    let of_the_text_model = seeky_core::WorkloadMeasurement {
        schema_version: seeky_core::MEASUREMENT_SCHEMA_VERSION,
        provider: seeky_core::ProviderId::cpu(),
        workload: Workload::Query,
        model_revision: "text-r1".into(),
        variant_id: "fp32-cpu".into(),
        ort_version: registry.ort_version().into(),
        device_fingerprint: registry.device_fingerprint().into(),
        driver_version: None,
        metric: seeky_core::WorkloadMetric::QueryLatency {
            p50_us: 1,
            p95_us: 1,
        },
        peak_rss_bytes: None,
        energy: seeky_core::EnergySample {
            microjoules_per_item: None,
        },
        measured_at_unix_s: 1,
        spread: None,
        samples: 3,
        capped: false,
    };
    registry
        .record_measurement(of_the_text_model.clone())
        .expect("record");

    let report = registry
        .benchmark_providers(None, None, Some(&dir), 0.2)
        .expect("speed test");

    let measured: Vec<_> = report.components.iter().map(|c| c.component).collect();
    assert_eq!(measured, [seeky_core::BenchmarkComponentKind::Ocr]);
    assert!(report.embedder_winners.is_none());
    for spec in factory.specs() {
        assert!(spec.file.ends_with("det.onnx") || spec.file.ends_with("rec.onnx"));
    }
    let records = registry.provider_measurements().records;
    assert!(records.contains(&of_the_text_model));
    assert!(records.iter().any(|r| r.model_revision == "det1-rec1"));
}
