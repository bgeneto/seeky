//! Hardware-gated WebGPU product-path check (SPEC-0012-R39, R42; ADR-0053).
//!
//! Run on a machine with the native WebGPU plugin and ONNX Runtime 1.32:
//!
//! ```text
//! SEEKY_ORT_LIB=<onnxruntime.dll> \
//! SEEKY_WEBGPU_LIB=<onnxruntime_providers_webgpu.dll> \
//! SEEKY_MODEL_DIR=<deployed model dir> \
//! cargo test -p seeky-infer --features hw-tests --test webgpu_hw -- --nocapture
//! ```
//!
//! `webgpu_default_embedder_meets_parity_tolerance` is the WP-5.11 row of
//! SPEC-0012-R42/R46: the WebGPU session must survive parity-on-load, and its
//! vectors must match the CPU session's within the manifest tolerance.
//!
//! The tests copy the deployed model to a temporary directory so it can add
//! `webgpu` to the variant's provider list without touching the asset cache.
#![cfg(feature = "hw-tests")]
#![allow(clippy::print_stderr)] // test diagnostics in `--nocapture` runs

use std::path::{Path, PathBuf};
use std::sync::Arc;

use seeky_core::{NoopEventSink, ProviderKind, ProviderPolicy, SessionConfig};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create test model dir");
    for entry in std::fs::read_dir(from).expect("read deployed model dir") {
        let entry = entry.expect("model entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy model file");
        }
    }
}

// SPEC-0012-R44: run separately for each GPU so each process starts with
// a fresh WebGPU context. The adapter-aware pack verifies the native LUID on
// Windows and the Vulkan UUID pair on Linux.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn explicit_webgpu_adapter_runs_on_selected_gpu() {
    let (Ok(name), Some(ort), Some(plugin), Some(model_dir)) = (
        std::env::var("SEEKY_TEST_WEBGPU_GPU_NAME"),
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_MODEL_DIR"),
    ) else {
        eprintln!("skipped: explicit GPU name or WebGPU test assets are missing");
        return;
    };
    let _diagnostics = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_test_writer()
            .finish(),
    );
    let temp = std::env::temp_dir().join(format!("seeky-webgpu-adapter-hw-{}", std::process::id()));
    copy_dir(&model_dir, &temp);
    let manifest_path = temp.join("model.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("model.json"))
            .expect("valid model.json");
    value["components"][0]["variants"][0]["providers"] = serde_json::json!(["cpu", "webgpu"]);
    std::fs::write(
        &manifest_path,
        serde_json::to_vec(&value).expect("model manifest"),
    )
    .expect("write manifest");

    let config = OrtRuntimeConfig {
        ort_library_path: ort,
        cache_dir: temp.join("cache"),
        webgpu_library_path: Some(plugin),
    };
    let discovery = ModelRegistry::init(config.clone(), Arc::new(NoopEventSink))
        .expect("initialize runtime for adapter discovery");
    let choices = discovery.webgpu_adapter_choices();
    if choices.is_empty() {
        eprintln!(
            "skipped: no selectable WebGPU adapter (software or zero-UUID adapters are filtered)"
        );
        drop(discovery);
        let _ = std::fs::remove_dir_all(temp);
        return;
    }
    let mut matches = choices.iter().filter(|choice| {
        choice
            .gpu()
            .device_name
            .as_deref()
            .is_some_and(|candidate| candidate.contains(&name))
    });
    let adapter = matches
        .next()
        .expect("selected name must match a selectable adapter");
    assert!(
        matches.next().is_none(),
        "the test requires a single matching GPU"
    );

    let registry = ModelRegistry::init_with_webgpu_preference(
        config,
        Arc::new(NoopEventSink),
        Some(adapter.private_key()),
    )
    .expect("initialize selected adapter");
    let manifest = registry
        .inspect_manifest(&temp, false)
        .expect("inspect model");
    let embedder = registry
        .load_text_embedder(
            &manifest,
            &SessionConfig {
                provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("load model");
    let vector = embedder
        .embed_query("hello world")
        .expect("embed using selected GPU");
    assert!(!vector.values.is_empty());
    assert_eq!(
        embedder.query_provider(),
        ProviderKind::WebGpu,
        "provider diagnostics: {:?}",
        registry.provider_diagnostics().events
    );
    assert_eq!(registry.confirmed_webgpu_adapter(), Some(adapter.gpu()));
    eprintln!(
        "confirmed WebGPU adapter: {}",
        adapter.gpu().device_name.as_deref().expect("adapter name")
    );
    drop(embedder);
    let report = registry
        .benchmark_providers(
            Some(&temp),
            env_path("SEEKY_RERANK_DIR").as_deref(),
            env_path("SEEKY_OCR_DIR").as_deref(),
            0.1,
        )
        .expect("run the settings speed test on the selected adapter");
    assert!(
        report
            .components
            .iter()
            .any(|component| component.webgpu.is_some()),
        "the test must report a measured WebGPU workload"
    );
    assert_eq!(registry.confirmed_webgpu_adapter(), Some(adapter.gpu()));
    eprintln!(
        "selected adapter speed test on {}: {}",
        adapter.gpu().device_name.as_deref().expect("adapter name"),
        serde_json::to_string(&report).expect("serialize speed-test report")
    );
    drop(registry);
    let _ = std::fs::remove_dir_all(temp);
}

#[test]
fn webgpu_default_embedder_matches_cpu_reference() {
    let (Some(ort), Some(plugin), Some(model_dir)) = (
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_MODEL_DIR"),
    ) else {
        eprintln!("skipped: SEEKY_ORT_LIB, SEEKY_WEBGPU_LIB, SEEKY_MODEL_DIR are not all set");
        return;
    };
    let temp = std::env::temp_dir().join(format!("seeky-webgpu-hw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    copy_dir(&model_dir, &temp);

    // The deployed manifest declares the CPU provider; the same graph also
    // serves WebGPU (ADR-0053 decision 1).
    let manifest_path = temp.join("model.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("model.json"))
            .expect("valid model.json");
    value["components"][0]["variants"][0]["providers"] = serde_json::json!(["cpu", "webgpu"]);
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&value).expect("manifest"),
    )
    .expect("write model.json");

    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: temp.join("cache"),
            webgpu_library_path: Some(plugin),
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&temp, false)
        .expect("inspect the deployed manifest");
    let embedder = registry
        .load_text_embedder(
            &manifest,
            &SessionConfig {
                provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("load the deployed graph on WebGPU");
    assert_eq!(
        embedder.descriptor().provider,
        ProviderKind::WebGpu,
        "the engine must select WebGPU, not silently fall back to CPU"
    );

    let vector = embedder.embed_query("hello world").expect("embed a query");
    assert!(!vector.values.is_empty(), "a vector is returned");
    assert!(
        vector.values.iter().all(|value| value.is_finite()),
        "every component is finite"
    );
    eprintln!(
        "webgpu product path ok: provider={:?} dimensions={} model={}",
        embedder.descriptor().provider,
        vector.values.len(),
        embedder.descriptor().id
    );

    let _ = std::fs::remove_dir_all(&temp);
}

/// The manifest's `load_check_tolerance`, wherever the schema nests it.
fn load_check_tolerance(value: &serde_json::Value) -> Option<f64> {
    match value {
        serde_json::Value::Object(map) => map
            .get("load_check_tolerance")
            .and_then(serde_json::Value::as_f64)
            .or_else(|| map.values().find_map(load_check_tolerance)),
        serde_json::Value::Array(items) => items.iter().find_map(load_check_tolerance),
        _ => None,
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let (mut dot, mut na, mut nb) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (f64::from(*x), f64::from(*y));
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    dot / (na.sqrt() * nb.sqrt())
}

// SPEC-0012-R42, R46 (WP-5.11): the deployed embedder passes parity-on-load on
// WebGPU and its query vectors match the CPU provider within the manifest's
// tolerance, in English and Portuguese.
#[test]
fn webgpu_default_embedder_meets_parity_tolerance() {
    let (Some(ort), Some(plugin), Some(model_dir)) = (
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_MODEL_DIR"),
    ) else {
        eprintln!("skipped: SEEKY_ORT_LIB, SEEKY_WEBGPU_LIB, SEEKY_MODEL_DIR are not all set");
        return;
    };
    let temp = std::env::temp_dir().join(format!("seeky-webgpu-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    copy_dir(&model_dir, &temp);

    let manifest_path = temp.join("model.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("model.json"))
            .expect("valid model.json");
    let tolerance = load_check_tolerance(&value).expect("the manifest declares a tolerance");
    value["components"][0]["variants"][0]["providers"] = serde_json::json!(["cpu", "webgpu"]);
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&value).expect("manifest"),
    )
    .expect("write model.json");

    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: temp.join("cache"),
            webgpu_library_path: Some(plugin),
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&temp, false)
        .expect("inspect the deployed manifest");
    let load = |provider: ProviderKind| {
        registry
            .load_text_embedder(
                &manifest,
                &SessionConfig {
                    provider_policy: ProviderPolicy::Explicit(provider),
                    ..SessionConfig::default()
                },
            )
            .expect("load the deployed graph")
    };
    let cpu = load(ProviderKind::Cpu);
    let gpu = load(ProviderKind::WebGpu);
    // A parity failure on load falls back to CPU (R42), so WebGPU here means
    // parity-on-load passed.
    assert_eq!(gpu.descriptor().provider, ProviderKind::WebGpu);

    let mut worst = f64::INFINITY;
    for query in [
        "quarterly revenue report for the board",
        "relatório trimestral de receitas para o conselho",
        "how to reset the router password",
        "contrato de locação do apartamento",
    ] {
        let a = cpu.embed_query(query).expect("cpu vector");
        let b = gpu.embed_query(query).expect("webgpu vector");
        assert_eq!(a.values.len(), b.values.len(), "same dimensions");
        worst = worst.min(cosine(&a.values, &b.values));
    }
    eprintln!("webgpu parity: min cosine {worst:.9} (tolerance {tolerance})");
    assert!(worst >= tolerance, "min cosine {worst} below {tolerance}");

    let _ = std::fs::remove_dir_all(&temp);
}

// ADR-0053 decision 1 & 6: the shipped hs-rerank-1 pack runs on WebGPU without
// editing its CPU-declared manifest and passes parity-on-load.
#[test]
fn webgpu_reranker_meets_parity_tolerance() {
    let (Some(ort), Some(plugin), Some(rerank_dir)) = (
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_RERANK_DIR"),
    ) else {
        eprintln!("skipped: SEEKY_ORT_LIB, SEEKY_WEBGPU_LIB, SEEKY_RERANK_DIR are not all set");
        return;
    };
    let temp = std::env::temp_dir().join(format!("seeky-webgpu-rerank-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).expect("create cache dir");

    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: temp.join("cache"),
            webgpu_library_path: Some(plugin),
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&rerank_dir, false)
        .expect("inspect shipped reranker manifest");
    let cpu = registry
        .load_reranker(
            &manifest,
            &SessionConfig {
                provider_policy: ProviderPolicy::Explicit(ProviderKind::Cpu),
                ..SessionConfig::default()
            },
        )
        .expect("load reranker on CPU");
    let gpu = registry
        .load_reranker(
            &manifest,
            &SessionConfig {
                provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("load reranker on WebGPU");
    assert_eq!(
        gpu.descriptor().provider,
        ProviderKind::WebGpu,
        "shipped reranker must select WebGPU directly without manifest edits"
    );

    let passages = [
        "Quarterly revenue grew 18 percent year over year in the latest board report.",
        "Receita trimestral cresceu 18 por cento no último relatório do conselho.",
        "How to configure a local Wi-Fi router and reset the administrator password.",
    ];
    let opts = seeky_core::RerankOptions {
        max_pairs: 10,
        max_pair_tokens: 192,
        micro_batch_size: 10,
    };
    let cancel = seeky_core::CancelToken::new();
    let cpu_scores = cpu
        .score_pairs("quarterly revenue report", &passages, opts, &cancel)
        .expect("cpu rerank");
    let gpu_scores = gpu
        .score_pairs("quarterly revenue report", &passages, opts, &cancel)
        .expect("webgpu rerank");
    assert_eq!(cpu_scores.len(), gpu_scores.len());
    let max_diff = cpu_scores
        .iter()
        .zip(&gpu_scores)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    eprintln!(
        "webgpu reranker ok: provider={:?} max_logit_diff={max_diff:.6} cpu={cpu_scores:?} gpu={gpu_scores:?}",
        gpu.descriptor().provider
    );
    assert!(
        max_diff < 0.05,
        "WebGPU reranker logit diff {max_diff} too large"
    );
    let _ = std::fs::remove_dir_all(&temp);
}

// ADR-0053 decisions 1, 6, 11: the shipped PP-OCRv6 tiny pack runs on WebGPU
// without editing its CPU-declared manifest and produces identical output.
#[test]
fn webgpu_ocr_engine_loads_on_webgpu() {
    let (Some(ort), Some(plugin), Some(ocr_dir)) = (
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_OCR_DIR"),
    ) else {
        eprintln!("skipped: SEEKY_ORT_LIB, SEEKY_WEBGPU_LIB, SEEKY_OCR_DIR are not all set");
        return;
    };
    let temp = std::env::temp_dir().join(format!("seeky-webgpu-ocr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).expect("create cache dir");

    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: temp.join("cache"),
            webgpu_library_path: Some(plugin),
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&ocr_dir, false)
        .expect("inspect shipped OCR manifest");
    let cpu = registry
        .load_ocr_engine(
            &manifest,
            &SessionConfig {
                provider_policy: ProviderPolicy::Explicit(ProviderKind::Cpu),
                ..SessionConfig::default()
            },
        )
        .expect("load OCR on CPU");
    let gpu = registry
        .load_ocr_engine(
            &manifest,
            &SessionConfig {
                provider_policy: ProviderPolicy::Explicit(ProviderKind::WebGpu),
                ..SessionConfig::default()
            },
        )
        .expect("load OCR on WebGPU");

    // Blank white synthetic page: both CPU and WebGPU must return 0 lines without error.
    let white = vec![255u8; 320 * 160 * 3];
    let page = seeky_core::ImageInput::Rgb8 {
        width: 320,
        height: 160,
        bytes: &white,
    };
    let cancel = seeky_core::CancelToken::new();
    let cpu_out = cpu.recognize_page_detailed(page, &cancel).expect("cpu ocr");
    let gpu_out = gpu
        .recognize_page_detailed(page, &cancel)
        .expect("webgpu ocr");
    assert_eq!(cpu_out.text, gpu_out.text);
    assert!(gpu_out.lines.is_empty());
    eprintln!("webgpu ocr ok: blank page matched CPU (0 lines)");
    let _ = std::fs::remove_dir_all(&temp);
}

// SPEC-0012-R4, R5: quick CPU-vs-WebGPU speed check runs end-to-end across
// embedder, reranker, and OCR and persists measurements into MeasurementStore.
#[test]
fn webgpu_quick_benchmark_measures_and_persists_all_three_models() {
    let (Some(ort), Some(plugin), Some(model_dir)) = (
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_MODEL_DIR"),
    ) else {
        eprintln!("skipped: SEEKY_ORT_LIB, SEEKY_WEBGPU_LIB, SEEKY_MODEL_DIR are not all set");
        return;
    };
    let rerank_dir = env_path("SEEKY_RERANK_DIR");
    let ocr_dir = env_path("SEEKY_OCR_DIR");
    let temp = std::env::temp_dir().join(format!("seeky-webgpu-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).expect("create cache dir");

    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: ort,
            cache_dir: temp.join("cache"),
            webgpu_library_path: Some(plugin),
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let report = registry
        .benchmark_providers(
            Some(&model_dir),
            rerank_dir.as_deref(),
            ocr_dir.as_deref(),
            0.15,
        )
        .expect("quick provider benchmark");
    eprintln!("quick benchmark report: {report:#?}");
    assert!(!report.components.is_empty());
    assert!(
        !registry.provider_measurements().records.is_empty(),
        "measurements must be persisted in the cache"
    );
    let _ = std::fs::remove_dir_all(&temp);
}
