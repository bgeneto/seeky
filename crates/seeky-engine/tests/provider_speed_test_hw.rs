//! Hardware-gated speed-test rebuild check (SPEC-0012-R50, R51).
//!
//! Run on a machine with the native WebGPU plugin and ONNX Runtime 1.32:
//!
//! ```text
//! SEEKY_ORT_LIB=<onnxruntime.dll> \
//! SEEKY_WEBGPU_LIB=<onnxruntime_providers_webgpu.dll> \
//! SEEKY_MODEL_DIR=<deployed model dir> \
//! cargo test -p seeky-engine --features hw-tests --test provider_speed_test_hw -- --nocapture
//! ```
//!
//! The speed test's probe loads report no `ProviderSelected` (R50); the
//! post-measurement rebuild loads the embedder under the configured policy, so
//! the only text-embedder choices reported are the rebuild's (R51).
#![cfg(feature = "hw-tests")]
#![allow(clippy::print_stderr)] // test diagnostics in `--nocapture` runs

mod common;

use common::{NoopEvents, TestDir, config};
use seeky_engine::{Engine, ProviderEvent, ProviderKind, SequencedProviderEventSink, Workload};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct CaptureSink {
    events: Mutex<Vec<ProviderEvent>>,
}

impl SequencedProviderEventSink for CaptureSink {
    fn on_provider_event(&self, _seq: u64, event: &ProviderEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event.clone());
        }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

// SPEC-0012-R51
#[test]
fn speed_test_leaves_the_embedder_loaded_under_the_configured_policy() -> common::TestResult {
    let (Some(ort), Some(plugin), Some(model_dir)) = (
        env_path("SEEKY_ORT_LIB"),
        env_path("SEEKY_WEBGPU_LIB"),
        env_path("SEEKY_MODEL_DIR"),
    ) else {
        eprintln!("skipped: SEEKY_ORT_LIB, SEEKY_WEBGPU_LIB, SEEKY_MODEL_DIR are not all set");
        return Ok(());
    };
    let test_dir = TestDir::new("provider-speed-test-hw")?;
    let engine = Engine::open_with_provider_paths_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Some(model_dir),
        Some(ort),
        Some(plugin),
    )?;
    // The configured policy is explicit CPU, so the rebuild must load CPU
    // whatever the speed test measured.
    engine.set_provider_policy_from_str("cpu")?;
    let sink = Arc::new(CaptureSink::default());
    engine.set_provider_event_sink(Arc::clone(&sink) as Arc<dyn SequencedProviderEventSink>);

    let report = engine.benchmark_providers()?;
    eprintln!("speed test report: {report:#?}");

    let chosen: Vec<(Workload, ProviderKind)> = sink
        .events
        .lock()
        .expect("sink")
        .iter()
        .filter_map(|event| match event {
            ProviderEvent::ProviderSelected {
                component,
                workload,
                provider,
                ..
            } if component == "text" => Some((*workload, provider.kind)),
            _ => None,
        })
        .collect();
    assert_eq!(
        chosen,
        vec![
            (Workload::Query, ProviderKind::Cpu),
            (Workload::Indexing, ProviderKind::Cpu)
        ],
        "only the rebuild reports a text-embedder choice, under the policy"
    );
    engine.shutdown()?;
    Ok(())
}
