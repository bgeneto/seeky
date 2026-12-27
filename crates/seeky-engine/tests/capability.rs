//! Engine-side capability wiring (SPEC-0013-R17, R18, R19, R20, R21).
//!
//! The provisioner owns the capability value and its transition events; the
//! engine reads the value, reports parity-on-load, forwards events to the
//! shell's sink, gates the dense stage on the capability, and serves per-root
//! coverage from the store. A fake provisioner reuses the real
//! `derive_capabilities`, so the derivation under test is the one WP-6.2
//! shipped.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, lexical_engine, write_documents};
use seeky_core::{
    ActiveModelDescriptor, AssetClass, AssetId, CancelToken, CapabilityFailure, CapabilityKind,
    CapabilityState, GovernorHint, InferError, Modality, ModelRole, Precision, ProviderKind,
    TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Engine, ProvisionCapabilities, ProvisionEvent, ProvisionEventSink, ProvisionSnapshot,
    ProvisionStatusSource, ProvisioningLink, SearchRequest, SemanticParity,
};
use seeky_provision::{InstalledAsset, ProvisionedMetadata, derive_capabilities};
use std::sync::{Arc, Mutex, RwLock};

/// A sink that keeps the events the engine forwards, for tests.
#[derive(Default)]
struct RecordingProvisionSink {
    events: Mutex<Vec<ProvisionEvent>>,
}

impl RecordingProvisionSink {
    fn named(&self, name: &str) -> Vec<ProvisionEvent> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.as_str() == name)
            .cloned()
            .collect()
    }

    fn events(&self) -> Vec<ProvisionEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl ProvisionEventSink for RecordingProvisionSink {
    fn send(&self, event: ProvisionEvent) {
        self.events.lock().unwrap().push(event);
    }
}

/// A fake provisioner: it holds an installed set and a parity result and
/// derives the capability value with the real [`derive_capabilities`].
///
/// It emits exactly one `CapabilityChanged` per transition through the sink it
/// was given — the contract the real provisioner implements (SPEC-0013-R18).
struct FakeProvisioner {
    metadata: ProvisionedMetadata,
    parity: Mutex<SemanticParity>,
    failures: Mutex<Vec<(CapabilityKind, CapabilityFailure)>>,
    sink: RwLock<Option<Arc<dyn ProvisionEventSink>>>,
}

impl FakeProvisioner {
    fn new(assets: &[(&str, AssetClass)]) -> Self {
        let mut metadata = ProvisionedMetadata::empty("stable");
        for (id, class) in assets {
            metadata.assets.push(InstalledAsset {
                id: AssetId((*id).to_owned()),
                class: *class,
                version: "1.0".to_owned(),
                files: Vec::new(),
                installed_at_unix_s: 0,
            });
        }
        Self {
            metadata,
            parity: Mutex::new(SemanticParity::NotRun),
            failures: Mutex::new(Vec::new()),
            sink: RwLock::new(None),
        }
    }

    fn with_sink(self, sink: Arc<dyn ProvisionEventSink>) -> Self {
        *self.sink.write().unwrap() = Some(sink);
        self
    }

    fn report_failure(&self, kind: CapabilityKind, failure: CapabilityFailure) {
        let before = self.capabilities();
        self.failures.lock().unwrap().push((kind, failure));
        let after = self.capabilities();
        self.publish(&before, &after);
    }

    fn publish(&self, before: &ProvisionCapabilities, after: &ProvisionCapabilities) {
        let sink = self.sink.read().unwrap().clone();
        let Some(sink) = sink else {
            return;
        };
        for kind in CapabilityKind::ALL {
            if before.state(kind) == after.state(kind) {
                continue;
            }
            sink.send(ProvisionEvent::CapabilityChanged {
                kind,
                state: after.state(kind).clone(),
            });
        }
    }
}

impl ProvisionStatusSource for FakeProvisioner {
    fn capabilities(&self) -> ProvisionCapabilities {
        let mut capabilities = derive_capabilities(&self.metadata, &self.parity.lock().unwrap());
        for (kind, failure) in self.failures.lock().unwrap().iter() {
            capabilities.states.retain(|(seen, _)| seen != kind);
            capabilities
                .states
                .push((*kind, CapabilityState::Failed(failure.clone())));
        }
        ProvisionCapabilities::new(capabilities.states)
    }

    fn set_semantic_parity(&self, parity: SemanticParity) {
        let before = self.capabilities();
        *self.parity.lock().unwrap() = parity;
        let after = self.capabilities();
        self.publish(&before, &after);
    }

    fn snapshot(&self) -> ProvisionSnapshot {
        let mut snapshot = seeky_provision::snapshot(&self.metadata, &self.parity.lock().unwrap());
        // The fake layers explicit failures over the derived value, exactly as
        // its `capabilities` does, so the snapshot's capability half equals it.
        snapshot.capabilities = self.capabilities();
        snapshot
    }
}

/// A deterministic embedder whose declared space a test chooses.
struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
}

impl FakeEmbedder {
    fn with_space(space_id: Option<&str>) -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-capability".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(4),
                space_id: space_id.map(str::to_owned),
                parity_group: Some("pg-fake".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
        }
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![0.0_f32; 4];
        for (index, byte) in text.bytes().enumerate() {
            values[index % 4] += f32::from(byte);
        }
        TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for FakeEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        4
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(self.vector(text))
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|text| self.vector(text)).collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn installed_semantic_assets() -> Vec<(&'static str, AssetClass)> {
    vec![
        ("runtime/onnxruntime/1.22.0", AssetClass::Runtime),
        ("embed/example/2026.12", AssetClass::EmbeddingModel),
    ]
}

fn lexical_engine_with_link(
    test_dir: &TestDir,
    link: Arc<ProvisioningLink>,
) -> Result<Engine, Box<dyn std::error::Error>> {
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    engine.attach_provisioning(link);
    Ok(engine)
}

/// SPEC-0013-R17: filename and lexical search are ready before any asset.
#[test]
fn lexical_is_ready_before_any_asset() -> common::TestResult {
    let test_dir = TestDir::new("capability-lexical-first")?;
    // No provisioner at all: the engine still reports the install-time truth.
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let capabilities = engine.capabilities();
    assert!(capabilities.is_ready(CapabilityKind::Filename));
    assert!(capabilities.is_ready(CapabilityKind::Lexical));
    assert_eq!(
        capabilities.state(CapabilityKind::Semantic),
        &CapabilityState::Unavailable
    );
    engine.shutdown()?;

    // A provisioner over an empty installed set derives the same value.
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink));
    let source = Arc::new(FakeProvisioner::new(&[]).with_sink(link.sink()));
    link.attach(source);
    let engine = lexical_engine_with_link(&test_dir, link)?;
    assert!(engine.capabilities().is_ready(CapabilityKind::Lexical));
    assert_eq!(
        engine.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Unavailable
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R17: semantic becomes ready only with verified assets and a
/// passed parity check.
#[test]
fn semantic_requires_verified_assets_and_parity() -> common::TestResult {
    let test_dir = TestDir::new("capability-semantic-gate")?;
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink));
    let source =
        Arc::new(FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()));
    link.attach(source.clone());
    let engine = lexical_engine_with_link(&test_dir, link.clone())?;

    // Installed assets alone are not enough.
    assert_eq!(
        engine.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning
    );
    source.set_semantic_parity(SemanticParity::Passed);
    assert!(engine.capabilities().is_ready(CapabilityKind::Semantic));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R17: the capability state comes from the installed set, so it
/// survives a restart.
#[test]
fn capability_state_survives_restart_from_installed_set() -> common::TestResult {
    let test_dir = TestDir::new("capability-restart")?;
    let first = {
        let link = Arc::new(ProvisioningLink::new(Arc::new(
            RecordingProvisionSink::default(),
        )));
        link.attach(Arc::new(
            FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()),
        ));
        let engine = lexical_engine_with_link(&test_dir, link)?;
        let capabilities = engine.capabilities();
        engine.shutdown()?;
        capabilities
    };
    assert!(first.is_ready(CapabilityKind::Lexical));
    assert_eq!(
        first.state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning
    );

    // A new process opens the same installed set and reads the same value.
    let link = Arc::new(ProvisioningLink::new(Arc::new(
        RecordingProvisionSink::default(),
    )));
    link.attach(Arc::new(
        FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()),
    ));
    let engine = lexical_engine_with_link(&test_dir, link)?;
    assert_eq!(engine.capabilities(), first);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R17, R19: the engine exposes the provisioner's capability and
/// path-free coverage snapshot, and its capability half is the same value the
/// engine reports.
#[test]
fn provision_snapshot_reports_capabilities_and_coverage() -> common::TestResult {
    let test_dir = TestDir::new("capability-snapshot")?;
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink));
    let source =
        Arc::new(FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()));
    link.attach(source.clone());
    let engine = lexical_engine_with_link(&test_dir, link)?;

    let snapshot = engine.provision_snapshot();
    assert_eq!(snapshot.capabilities, engine.capabilities());
    let embedding = snapshot
        .coverage
        .iter()
        .find(|row| row.class == seeky_core::AssetClass::EmbeddingModel)
        .expect("embedding coverage");
    assert!(embedding.installed);
    assert_eq!(embedding.assets, 1);
    let ocr = snapshot
        .coverage
        .iter()
        .find(|row| row.class == seeky_core::AssetClass::OcrPack)
        .expect("ocr coverage");
    assert!(!ocr.installed);
    assert_eq!(
        engine.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning
    );

    // Parity moves the capability half to Ready; coverage is unchanged.
    source.set_semantic_parity(SemanticParity::Passed);
    let snapshot = engine.provision_snapshot();
    assert_eq!(snapshot.capabilities, engine.capabilities());
    assert!(snapshot.capabilities.is_ready(CapabilityKind::Semantic));
    assert_eq!(
        snapshot
            .coverage
            .iter()
            .find(|row| row.class == seeky_core::AssetClass::EmbeddingModel)
            .expect("embedding coverage")
            .assets,
        1
    );

    // The snapshot carries no path or user identifier.
    let text = format!("{snapshot:?}");
    assert!(!text.contains(&test_dir.0.to_string_lossy().to_string()));
    assert!(!text.contains('\\'));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R18: exactly one `CapabilityChanged` per transition, forwarded to
/// the shell sink, and none for a recomputation that changes nothing.
#[test]
fn capability_change_emits_one_event_per_transition() -> common::TestResult {
    let test_dir = TestDir::new("capability-events")?;
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink.clone()));
    let source =
        Arc::new(FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()));
    link.attach(source.clone());
    let engine = lexical_engine_with_link(&test_dir, link)?;

    source.set_semantic_parity(SemanticParity::Passed);
    let events = sink.named("capability_changed");
    assert_eq!(events.len(), 1, "one event for one transition");
    match &events[0] {
        ProvisionEvent::CapabilityChanged { kind, state } => {
            assert_eq!(*kind, CapabilityKind::Semantic);
            assert_eq!(state, &CapabilityState::Ready);
        }
        other => panic!("unexpected event {other:?}"),
    }
    assert!(engine.capabilities().is_ready(CapabilityKind::Semantic));

    // The same parity again changes nothing and emits nothing.
    source.set_semantic_parity(SemanticParity::Passed);
    assert_eq!(sink.named("capability_changed").len(), 1);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R18: a capability event carries a kind, a state, and a typed
/// reason — never a path, document content, or installation identifier.
#[test]
fn capability_event_contains_no_paths_or_content() -> common::TestResult {
    let test_dir = TestDir::new("capability-event-privacy")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink.clone()));
    let source =
        Arc::new(FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()));
    link.attach(source.clone());
    let engine = lexical_engine_with_link(&test_dir, link)?;

    source.set_semantic_parity(SemanticParity::Passed);
    source.report_failure(
        CapabilityKind::Semantic,
        CapabilityFailure::AssetCorrupt(AssetId("embed/example/2026.12".to_owned())),
    );
    let events = sink.events();
    assert_eq!(events.len(), 2);
    for event in &events {
        let text = format!("{event:?}");
        assert!(!text.contains('\\'), "no filesystem separator: {text}");
        assert!(
            !text.contains(&test_dir.0.to_string_lossy().to_string()),
            "no root path: {text}"
        );
        assert!(
            !text.contains("private-document-token"),
            "no content: {text}"
        );
    }
    // The reason names the asset, not its location (SPEC-0013-R21).
    let failure = CapabilityFailure::AssetCorrupt(AssetId("embed/example/2026.12".to_owned()));
    assert_eq!(
        failure.asset().map(AssetId::to_string),
        Some("embed/example/2026.12".to_owned())
    );
    assert!(!failure.as_str().contains('/'));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R21: a failed asset demotes its capability, lexical search keeps
/// working, and the reason names the asset, never a path.
#[test]
fn failed_asset_demotes_capability_and_keeps_lexical() -> common::TestResult {
    let test_dir = TestDir::new("capability-downgrade")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink.clone()));
    let source =
        Arc::new(FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()));
    link.attach(source.clone());
    let engine = lexical_engine_with_link(&test_dir, link)?;
    source.set_semantic_parity(SemanticParity::Passed);
    engine.index_path(&corpus)?;

    source.report_failure(
        CapabilityKind::Semantic,
        CapabilityFailure::AssetCorrupt(AssetId("embed/example/2026.12".to_owned())),
    );
    let capabilities = engine.capabilities();
    assert!(matches!(
        capabilities.state(CapabilityKind::Semantic),
        CapabilityState::Failed(CapabilityFailure::AssetCorrupt(_))
    ));
    assert!(capabilities.is_ready(CapabilityKind::Filename));
    assert!(capabilities.is_ready(CapabilityKind::Lexical));

    // Lexical search still answers while the capability is failed.
    let response = engine.search(&SearchRequest {
        query: "document".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(!response.hits.is_empty());
    assert!(!response.semantic_used);
    assert_eq!(sink.named("capability_changed").len(), 2);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R20: while semantic is not ready, search returns filename and
/// lexical results and no error.
#[test]
fn search_works_during_provisioning() -> common::TestResult {
    let test_dir = TestDir::new("capability-provisioning-search")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let sink = Arc::new(RecordingProvisionSink::default());
    let link = Arc::new(ProvisioningLink::new(sink));
    let source =
        Arc::new(FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()));
    link.attach(source);
    let engine = lexical_engine_with_link(&test_dir, link)?;
    engine.index_path(&corpus)?;
    assert_eq!(
        engine.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning
    );

    let response = engine.search(&SearchRequest {
        query: "document".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(!response.hits.is_empty());
    assert!(
        !response.semantic_used,
        "no dense stage during provisioning"
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R20: a model that is not the one the active generation's recipe
/// names never contributes a query vector.
#[test]
fn search_never_uses_a_model_different_from_the_recipe() -> common::TestResult {
    let test_dir = TestDir::new("capability-space-guard")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    {
        // The generation records the space of the first model.
        let engine = Engine::open_with_embedder_for_test(
            config(&test_dir),
            Arc::new(NoopEvents),
            Arc::new(FakeEmbedder::with_space(Some("fake/first"))),
        )?;
        engine.index_path(&corpus)?;
        engine.shutdown()?;
    }
    // A different model (it declares no space) must not answer with its vectors
    // against the recorded space.
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::with_space(None)),
    )?;
    let response = engine.search(&SearchRequest {
        query: "document".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        !response.semantic_used,
        "a model that is not the recipe's model never serves dense"
    );
    assert!(!response.hits.is_empty(), "lexical results still arrive");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R19: coverage is read from the store per root.
#[test]
fn semantic_coverage_is_reported_per_root() -> common::TestResult {
    let test_dir = TestDir::new("capability-coverage")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    let roots = engine.list_roots()?;
    let coverage = engine.semantic_coverage()?;
    assert_eq!(coverage.len(), roots.len());
    assert_eq!(coverage[0].root_id, roots[0].id);
    // A lexical-only profile has no semantic generation: zero, not an error.
    assert_eq!(coverage[0].generation_id, None);
    assert_eq!(coverage[0].coverage, 0.0);
    engine.shutdown()?;
    Ok(())
}

#[test]
fn semantic_coverage_invalidates_when_roots_commit() -> common::TestResult {
    let test_dir = TestDir::new("capability-coverage-commit")?;
    let first = test_dir.join("first");
    let second = test_dir.join("second");
    write_documents(&first, 1)?;
    write_documents(&second, 1)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let first = engine.add_root(&first)?;
    assert_eq!(engine.semantic_coverage()?, engine.semantic_coverage()?);
    let second = engine.add_root(&second)?;
    assert_eq!(engine.semantic_coverage()?.len(), 2);
    engine.remove_root(&first.id)?;
    let coverage = engine.semantic_coverage()?;
    assert_eq!(coverage.len(), 1);
    assert_eq!(coverage[0].root_id, second.id);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R18: the v1 status payload keeps exactly its v1 fields.
#[test]
fn v1_status_payload_is_unchanged() -> common::TestResult {
    let test_dir = TestDir::new("v1-status-payload")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let status = serde_json::to_value(engine.status()?)?;
    let mut keys: Vec<&str> = status
        .as_object()
        .expect("status object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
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
    let text = status.to_string();
    assert!(!text.contains("capabilit"));
    assert!(!text.contains("coverage"));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0013-R20: the v1 search response keeps its shape during provisioning.
#[test]
fn v1_search_response_shape_is_unchanged_during_provisioning() -> common::TestResult {
    let test_dir = TestDir::new("capability-v1-search")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let link = Arc::new(ProvisioningLink::new(Arc::new(
        RecordingProvisionSink::default(),
    )));
    link.attach(Arc::new(
        FakeProvisioner::new(&installed_semantic_assets()).with_sink(link.sink()),
    ));
    let engine = lexical_engine_with_link(&test_dir, link)?;
    engine.index_path(&corpus)?;
    let response = engine.search(&SearchRequest {
        query: "document".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    let payload = serde_json::to_value(&response)?;
    let mut keys: Vec<&str> = payload
        .as_object()
        .expect("response object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["backend", "hits", "semantic_used", "took_ms"]);
    engine.shutdown()?;
    Ok(())
}

/// The engine source, for the inspection half of R18.
fn engine_sources() -> (String, String) {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let capability = std::fs::read_to_string(directory.join("capability.rs")).expect("capability");
    let engine = std::fs::read_to_string(directory.join("engine.rs")).expect("engine");
    (capability, engine)
}

/// SPEC-0013-R18 inspection: capability events travel through the
/// provisioner-owned sink, and `EngineEvents` gains no method.
#[test]
fn capability_events_use_the_provisioner_sink() {
    let (capability, engine) = engine_sources();
    assert!(
        capability.contains("impl ProvisionEventSink for ProvisioningLink"),
        "the engine forwards through the provisioner-owned sink"
    );
    assert!(
        capability.contains("self.sink.send(event)"),
        "forwarding is one event in, one event out"
    );

    let start = engine.find("pub trait EngineEvents").expect("EngineEvents");
    let end = engine[start..]
        .find("\n}\n")
        .map(|offset| start + offset)
        .expect("the trait ends");
    let trait_source = &engine[start..end];
    assert!(trait_source.contains("fn index_progress"));
    assert!(trait_source.contains("fn index_health"));
    assert!(
        !trait_source.to_ascii_lowercase().contains("provision")
            && !trait_source.to_ascii_lowercase().contains("capabilit"),
        "EngineEvents keeps its v1 methods (SPEC-0002 §4.1)"
    );
}
