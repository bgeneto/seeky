//! The engine's additive provider surface: forwarding, diagnostics bounds,
//! `providers.*` plumbing, CPU-only `Auto`, and the frozen v1 payload
//! (SPEC-0012 §4.3, §4.5, R4, R11, R12; SPEC-0002-R25).
//!
//! Hardware-free: the provider layer has no registered vendor EP in 1.0, so
//! `Auto` must answer CPU and the surface must stay additive.

mod common;

use common::{NoopEvents, TestDir, lexical_engine, write_documents};
use seeky_core::GovernorMode;
use seeky_engine::{
    Engine, EngineError, MAX_RETAINED_PROVIDER_EVENTS, ProviderEvent, ProviderKind, ProviderPolicy,
    ProviderRefusal, ProviderState, SearchRequest, SequencedProviderEventSink,
};
use std::sync::{Arc, Mutex};

fn open_engine(test_dir: &TestDir) -> Result<Engine, Box<dyn std::error::Error>> {
    lexical_engine(test_dir, Arc::new(NoopEvents))
}

#[derive(Default)]
struct CaptureSink {
    events: Mutex<Vec<(u64, ProviderEvent)>>,
}

impl SequencedProviderEventSink for CaptureSink {
    fn on_provider_event(&self, seq: u64, event: &ProviderEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push((seq, event.clone()));
        }
    }
}

// SPEC-0012-R4: with no provisioned or measured provider, the engine's own
// provider view is the CPU baseline.
#[test]
fn provider_surface_starts_cpu_only() -> common::TestResult {
    let test_dir = TestDir::new("provider-cpu-only")?;
    let engine = open_engine(&test_dir)?;
    let availability = engine.provider_availability();
    assert_eq!(
        availability.len(),
        1,
        "no vendor EP is registered: {availability:?}"
    );
    assert_eq!(availability[0].id.kind, ProviderKind::Cpu);
    assert_eq!(availability[0].state, ProviderState::Loaded);
    assert!(engine.provider_measurements().records.is_empty());
    let diagnostics = engine.provider_diagnostics();
    assert_eq!(
        diagnostics.schema_version,
        seeky_core::PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
    );
    assert!(diagnostics.events.is_empty());
    assert_eq!(engine.provider_settings().policy, None);
    // The v1 lexical engine has no installed runtime to probe with: a typed
    // error that names the missing asset (SPEC-0013-R22), never a panic, a
    // fabricated profile, or a message about an environment variable.
    match engine.detect_hardware() {
        Err(EngineError::AssetUnavailable(asset)) => assert_eq!(asset, "runtime"),
        other => panic!("expected a typed asset error, got {other:?}"),
    }
    engine.shutdown()?;
    Ok(())
}

// SPEC-0012-R11: every event reaches the shell sink and the retained
// diagnostics are bounded.
#[test]
fn provider_events_forward_and_diagnostics_are_bounded() -> common::TestResult {
    let test_dir = TestDir::new("provider-forwarding")?;
    let engine = open_engine(&test_dir)?;
    let sink = Arc::new(CaptureSink::default());
    engine.set_provider_event_sink(Arc::clone(&sink) as Arc<dyn SequencedProviderEventSink>);
    let total = MAX_RETAINED_PROVIDER_EVENTS + 5;
    for index in 0..total {
        engine.emit_provider_event_for_test(&ProviderEvent::CompiledCacheMiss {
            provider: seeky_engine::ProviderId::cpu(),
            variant_id: format!("variant-{index}"),
        });
    }
    let forwarded = sink.events.lock().expect("sink").clone();
    assert_eq!(forwarded.len(), total);
    assert!(
        forwarded.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1),
        "events reach the shell in sequence order (R47)"
    );
    let diagnostics = engine.provider_diagnostics();
    assert_eq!(diagnostics.events.len(), MAX_RETAINED_PROVIDER_EVENTS);
    assert_eq!(
        diagnostics.first_seq,
        forwarded[total - MAX_RETAINED_PROVIDER_EVENTS].0,
        "first_seq numbers the oldest retained event (R47)"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0012-R11, SPEC-0002-R25: the additive surface changes no v1 payload.
#[test]
fn provider_surface_changes_no_v1_payload() -> common::TestResult {
    let test_dir = TestDir::new("provider-v1-payload")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = open_engine(&test_dir)?;
    let before = engine.status()?;
    let before_keys = status_keys(&before);
    let before_json = serde_json::to_value(&before)?;

    let _ = engine.provider_availability();
    let _ = engine.provider_measurements();
    let _ = engine.provider_diagnostics();
    let _ = engine.provider_settings();
    engine.set_provider_event_sink(Arc::new(NoopProviderSink));

    engine.index_path(&corpus)?;
    let response = engine.search(&SearchRequest {
        query: "private-document-token".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(!response.semantic_used, "lexical mode stays lexical");
    assert_eq!(
        before_keys,
        vec![
            "available_backends",
            "backend",
            "backend_label",
            "counts",
            "db_path",
            "engine",
            "health",
            "model_ready",
            "model_root",
            "npu_model",
            "pdfium",
            "roots",
        ]
    );
    let after = engine.status()?;
    assert_eq!(status_keys(&after), before_keys);
    // `health` advances with indexing, so compare the non-volatile half.
    let after_json = serde_json::to_value(&after)?;
    for key in [
        "backend",
        "backend_label",
        "available_backends",
        "npu_model",
    ] {
        assert_eq!(before_json[key], after_json[key], "{key} changed");
    }
    let response_keys: Vec<String> = {
        let payload = serde_json::to_value(&response)?;
        payload
            .as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect()
    };
    assert_eq!(
        response_keys,
        vec!["backend", "hits", "semantic_used", "took_ms"]
    );
    engine.shutdown()?;
    Ok(())
}

fn status_keys(status: &seeky_engine::EngineStatus) -> Vec<String> {
    let mut keys: Vec<String> = serde_json::to_value(status)
        .expect("status json")
        .as_object()
        .expect("object")
        .keys()
        .cloned()
        .collect();
    keys.sort_unstable();
    keys
}

struct NoopProviderSink;

impl SequencedProviderEventSink for NoopProviderSink {
    fn on_provider_event(&self, _seq: u64, _event: &ProviderEvent) {}
}

// SPEC-0012-R12: a policy change persists, applies to sessions created
// afterwards, and rejects an unknown name with a typed error.
#[test]
fn provider_policy_change_is_persisted_and_typed() -> common::TestResult {
    let test_dir = TestDir::new("provider-policy")?;
    let engine = open_engine(&test_dir)?;
    engine.set_provider_policy_from_str("cpu")?;
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
    );
    let error = engine
        .set_provider_policy_from_str("definitely-not-a-provider")
        .expect_err("unknown policy");
    assert!(matches!(error, EngineError::InvalidInput(_)), "{error:?}");
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu)),
        "a rejected value leaves the setting alone"
    );
    engine.shutdown()?;

    // A new engine over the same data directory reads the persisted value.
    let reopened = open_engine(&test_dir)?;
    assert_eq!(
        reopened.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
    );
    reopened.shutdown()?;
    Ok(())
}

// SPEC-0012 §4.5: the v1 backend selector keeps one provider-policy source of
// truth.
#[test]
fn set_backend_writes_the_provider_policy_setting() -> common::TestResult {
    let test_dir = TestDir::new("provider-backend-policy")?;
    let engine = open_engine(&test_dir)?;
    engine.set_backend(seeky_engine::Backend::Npu)?;
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::OpenVino))
    );
    engine.set_backend(seeky_engine::Backend::Auto)?;
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Auto)
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0012-R11: engine-emitted refusals survive the forwarding loop without
// leaking paths or content.
#[test]
fn forwarded_refusals_carry_public_identifiers_only() -> common::TestResult {
    let test_dir = TestDir::new("provider-refusal-privacy")?;
    let engine = open_engine(&test_dir)?;
    engine.emit_provider_event_for_test(&ProviderEvent::ProviderRefused {
        provider: seeky_engine::ProviderId::cpu(),
        reason: ProviderRefusal::NotProvisioned,
        scope: None,
    });
    let json = serde_json::to_string(&engine.provider_diagnostics())?;
    for banned in [
        "C:\\",
        "/home/",
        "\\\\?\\",
        "Documents",
        "private-document-token",
    ] {
        assert!(!json.contains(banned), "leaked {banned}: {json}");
    }
    engine.shutdown()?;
    Ok(())
}

// SPEC-0012-R56, plan S4.1: while the governor is `Paused` the text embedder
// holds only the CPU placeholder for `Indexing`, so `Paused -> Default` must ask
// its components to rebuild before the next job is claimed; without that, a
// machine whose `Auto` measured the WebGPU pack faster keeps indexing on the
// placeholder's CPU session until a restart. A pause itself changes no session,
// so it reloads nothing.
#[test]
fn paused_to_default_rebuilds_indexing_session_for_auto_gpu() -> common::TestResult {
    let test_dir = TestDir::new("paused-resume-rebuild")?;
    let engine = open_engine(&test_dir)?;
    let control = engine.index_control();
    assert_eq!(
        control.mode_change_rebuilds(),
        0,
        "opening the engine rebuilds nothing through the governor"
    );
    control.set_mode(GovernorMode::Paused)?;
    assert_eq!(
        control.mode_change_rebuilds(),
        0,
        "a pause leaves the query session and every lane alone"
    );
    control.set_mode(GovernorMode::Default)?;
    assert_eq!(
        control.mode_change_rebuilds(),
        1,
        "resuming rebuilds the sessions built while paused"
    );
    // Resuming again after a second pause rebuilds again: the placeholder never
    // outlives the pause that created it.
    control.set_mode(GovernorMode::Paused)?;
    control.set_mode(GovernorMode::Default)?;
    assert_eq!(control.mode_change_rebuilds(), 2);
    engine.shutdown()?;
    Ok(())
}
