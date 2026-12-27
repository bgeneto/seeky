//! Engine surfaces WP-7.6 projects into Settings (SPEC-0014 R45, R46, R63,
//! SPEC-0008-R6, SPEC-0012 R9, R10, R12).
//!
//! Hardware-free: lexical engines, no ONNX runtime, no network. The rejecting
//! transport makes a provisioner open fail closed if anything tries to fetch.

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::{
    BAND_BULK, CapabilityKind, CapabilityState, DependencyLicense, GenerationId, GovernorMode,
    Lane, ProviderKind, ProviderPolicy, SearchRequest,
};
use seeky_engine::{
    Engine, EngineError, ProvisionCapabilities, ProvisionEventSink, ProvisionStatusSource,
    ProvisioningLink, SemanticParity, lexical_first_capabilities,
};
use seeky_provision::{
    GetRequest, GetResponse, HttpTransport, ProvisionConfig, ProvisionEvent, Provisioner,
    SystemClock, TransportError,
};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace};
use std::sync::Arc;

#[derive(Default)]
struct DropSink;

impl ProvisionEventSink for DropSink {
    fn send(&self, _event: ProvisionEvent) {}
}

#[test]
fn speed_test_resolves_a_text_model_provisioned_after_engine_open() -> common::TestResult {
    struct InstalledModel(std::path::PathBuf);

    impl ProvisionStatusSource for InstalledModel {
        fn capabilities(&self) -> ProvisionCapabilities {
            lexical_first_capabilities()
        }

        fn set_semantic_parity(&self, _: SemanticParity) {}

        fn model_dir(&self) -> Option<std::path::PathBuf> {
            Some(self.0.clone())
        }
    }

    let test_dir = TestDir::new("speed-test-late-model")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(matches!(
        engine.benchmark_providers(),
        Err(EngineError::AssetUnavailable("model"))
    ));
    let model = test_dir.join("model");
    std::fs::create_dir(&model)?;
    let provisioning = Arc::new(ProvisioningLink::new(Arc::new(DropSink)));
    provisioning.attach(Arc::new(InstalledModel(model)));
    engine.attach_provisioning(provisioning);

    // Finding the model advances to the next prerequisite without loading ORT.
    assert!(matches!(
        engine.benchmark_providers(),
        Err(EngineError::AssetUnavailable("webgpu"))
    ));
    engine.shutdown()?;
    Ok(())
}

struct RejectingTransport;

impl HttpTransport for RejectingTransport {
    fn get(&self, _url: &str, _request: GetRequest) -> Result<GetResponse, TransportError> {
        Err(TransportError::Offline)
    }
}

fn golden(name: &str) -> serde_json::Value {
    let text = match name {
        "capabilities-projection.json" => {
            include_str!("golden/capabilities-projection.json")
        }
        "provider-diagnostics-view.json" => {
            include_str!("golden/provider-diagnostics-view.json")
        }
        "notices-empty-assets.json" => include_str!("golden/notices-empty-assets.json"),
        "notices-shell.json" => include_str!("golden/notices-shell.json"),
        "provider-policy.json" => include_str!("golden/provider-policy.json"),
        "webgpu-offer-dismissed.json" => include_str!("golden/webgpu-offer-dismissed.json"),
        "background-gpu-off.json" => include_str!("golden/background-gpu-off.json"),
        "code-indexing-default.json" => include_str!("golden/code-indexing-default.json"),
        other => panic!("unknown golden {other}"),
    };
    serde_json::from_str(text).expect(name)
}

fn assert_path_free(value: &serde_json::Value) {
    let json = value.to_string();
    for banned in [
        "C:\\",
        "c:\\",
        "/home/",
        "/Users/",
        "\\\\?\\",
        "license_file",
        "notice_file",
        "Documents",
    ] {
        assert!(!json.contains(banned), "projection leaked {banned}: {json}");
    }
}

fn open_store(test_dir: &TestDir) -> seeky_store::Result<Store> {
    let dir = test_dir.join("data");
    Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )
}

fn write_corpus(test_dir: &TestDir) -> std::path::PathBuf {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus).expect("corpus");
    std::fs::write(
        corpus.join("note.txt"),
        "The annual maintenance budget is approved for twelve months.\n",
    )
    .expect("document");
    std::fs::write(
        corpus.join("main.rs"),
        "fn main() {\n    let coderustmarmot = 1;\n    // source file indexed only when the setting is on\n}\n",
    )
    .expect("source");
    corpus
}

// SPEC-0008-R6, SPEC-0014-R63: the setting is off until the user turns it on.
#[test]
fn code_indexing_defaults_off() -> common::TestResult {
    let test_dir = TestDir::new("code-index-default")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let value = serde_json::to_value(engine.code_indexing())?;
    assert_eq!(value, golden("code-indexing-default.json"));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0008-R6: turning the setting on enqueues existing source files at
// background priority (band 4) and leaves the document in place.
#[test]
fn enabling_code_indexing_enqueues_background_jobs() -> common::TestResult {
    let test_dir = TestDir::new("code-index-on")?;
    let corpus = write_corpus(&test_dir);
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    let before = engine.search(&SearchRequest {
        query: "coderustmarmot".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        before.hits.is_empty(),
        "source was indexed while the setting was off: {before:?}"
    );
    engine.index_control().set_mode(GovernorMode::Paused)?;
    assert!(engine.set_code_indexing(true)?);
    common::settle_class_changes(&engine);
    let document = engine.search(&SearchRequest {
        query: "maintenance".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        document
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("note.txt")),
        "the document was removed when source indexing was enabled: {document:?}"
    );
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.into_iter().next().expect("root");
    let job = snapshot
        .job_row(&root.id, "main.rs", Lane::Fast, GenerationId(0))?
        .expect("the source file was enqueued");
    assert_eq!(job.priority, BAND_BULK, "background priority is band 4");
    assert_eq!(job.state, seeky_core::JobState::Pending);
    let paths = snapshot.file_paths_under_root(&root.id)?;
    assert!(
        paths.iter().any(|path| path.ends_with("note.txt")),
        "document row missing: {paths:?}"
    );
    assert!(
        paths.iter().all(|path| !path.ends_with("main.rs")),
        "the source file was committed instead of queued: {paths:?}"
    );
    store.shutdown()?;

    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(reopened.code_indexing(), "the setting persists");
    reopened.shutdown()?;
    Ok(())
}

// SPEC-0008-R6: turning the setting off removes source entries and keeps
// documents. Later scans honour the live flag, so enabling before a scan
// indexes the source file.
#[test]
fn disabling_code_indexing_removes_the_entries() -> common::TestResult {
    let test_dir = TestDir::new("code-index-off")?;
    let corpus = write_corpus(&test_dir);
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(engine.set_code_indexing(true)?);
    common::settle_class_changes(&engine);
    assert!(engine.code_indexing());
    let summary = engine.index_path(&corpus)?;
    let indexed = engine.search(&SearchRequest {
        query: "coderustmarmot".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        indexed.hits.iter().any(|hit| hit.path.ends_with("main.rs")),
        "enabling the setting did not index the source file: {indexed:?} summary={summary:?}"
    );
    assert!(!engine.set_code_indexing(false)?);
    common::settle_class_changes(&engine);
    let source = engine.search(&SearchRequest {
        query: "coderustmarmot".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        source.hits.is_empty(),
        "disabling the setting left the source entry: {source:?}"
    );
    let document = engine.search(&SearchRequest {
        query: "maintenance".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        document
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("note.txt")),
        "disabling source indexing removed the document: {document:?}"
    );
    engine.shutdown()?;

    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!reopened.code_indexing());
    reopened.shutdown()?;
    Ok(())
}

// SPEC-0008-R6: a source file's job that an enabled session queued, and a lane
// claims after the setting was turned off, settles as skipped with no
// extraction and leaves no row and no filename entry behind.
#[test]
fn code_job_claimed_after_disabling_creates_no_row() -> common::TestResult {
    let test_dir = TestDir::new("code-index-lane-gate")?;
    let corpus = write_corpus(&test_dir);
    std::fs::remove_file(corpus.join("note.txt"))?;
    {
        let store = open_store(&test_dir)?;
        store
            .writer()
            .submit(seeky_store::WriteCommand::AddRoot {
                path: corpus.to_string_lossy().to_string(),
            })?
            .wait()?;
        let root_id = store
            .read()?
            .list_roots()?
            .into_iter()
            .next()
            .ok_or("the root was not recorded")?
            .id;
        store
            .writer()
            .submit(seeky_store::WriteCommand::EnqueueJobs(vec![
                seeky_core::NewJob {
                    root_id,
                    rel_path: seeky_core::RelPath("main.rs".into()),
                    lane: Lane::Fast,
                    trigger: seeky_core::JobTrigger::BulkScan,
                    priority: BAND_BULK,
                    generation: GenerationId(0),
                    enqueued_at_ms: seeky_engine::indexing::now_ms(),
                },
            ]))?
            .wait()?;
        store.shutdown()?;
    }

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!engine.code_indexing(), "the setting defaults off");
    let _ = engine
        .index_control()
        .wait_for_reconcile(std::time::Duration::from_secs(30));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        let status = engine.index_control().status();
        if status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let source = engine.search(&SearchRequest {
        query: "coderustmarmot".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        source.hits.is_empty(),
        "a claimed source file was indexed while the setting was off: {source:?}"
    );
    let by_name = engine.search(&SearchRequest {
        query: "main".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        by_name.hits.is_empty(),
        "the source file kept a filename entry: {by_name:?}"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0012-R12: the policy applies in-process. Explicit WebGPU is stored and
// does not register a WebGPU provider or move Auto off CPU (SPEC-0012-R4, R34).
#[test]
fn set_provider_policy_applies_without_restart_and_does_not_register_webgpu() -> common::TestResult
{
    let test_dir = TestDir::new("provider-policy-surface")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.set_provider_policy(ProviderPolicy::Explicit(ProviderKind::Cpu))?;
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::Cpu))
    );
    let view = serde_json::json!({ "policy": "cpu" });
    assert_eq!(view, golden("provider-policy.json"));
    assert!(
        provider_kinds(&engine)
            .iter()
            .all(|kind| *kind == ProviderKind::Cpu)
    );

    engine.set_provider_policy(ProviderPolicy::Explicit(ProviderKind::WebGpu))?;
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
    );
    assert!(
        provider_kinds(&engine)
            .iter()
            .all(|kind| *kind == ProviderKind::Cpu),
        "Explicit WebGPU must not register a WebGPU provider: {:?}",
        provider_kinds(&engine)
    );
    engine.set_provider_policy(ProviderPolicy::Auto)?;
    assert_eq!(
        engine.provider_settings().policy,
        Some(ProviderPolicy::Auto)
    );
    assert!(
        provider_kinds(&engine)
            .iter()
            .all(|kind| *kind == ProviderKind::Cpu)
    );
    engine.shutdown()?;

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.set_provider_policy(ProviderPolicy::Explicit(ProviderKind::WebGpu))?;
    engine.shutdown()?;
    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert_eq!(
        reopened.provider_settings().policy,
        Some(ProviderPolicy::Explicit(ProviderKind::WebGpu))
    );
    assert!(
        provider_kinds(&reopened)
            .iter()
            .all(|kind| *kind == ProviderKind::Cpu)
    );
    reopened.shutdown()?;
    Ok(())
}

fn provider_kinds(engine: &Engine) -> Vec<ProviderKind> {
    engine
        .provider_availability()
        .into_iter()
        .map(|provider| provider.id.kind)
        .collect()
}

// SPEC-0012-R9, SPEC-0014-R68: the switch persists. It does not change which
// provider is available.
#[test]
fn set_use_gpu_for_background_indexing_persists_only() -> common::TestResult {
    let test_dir = TestDir::new("background-gpu")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!engine.use_gpu_for_background_indexing());
    let before = provider_kinds(&engine);
    assert!(engine.set_use_gpu_for_background_indexing(true)?);
    engine.shutdown()?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(engine.use_gpu_for_background_indexing());
    assert!(!engine.set_use_gpu_for_background_indexing(false)?);
    assert_eq!(provider_kinds(&engine), before);
    assert_eq!(
        serde_json::to_value(engine.use_gpu_for_background_indexing())?,
        golden("background-gpu-off.json")
    );
    engine.shutdown()?;
    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!reopened.use_gpu_for_background_indexing());
    reopened.shutdown()?;
    Ok(())
}

// SPEC-0012-R10, SPEC-0014-R69: dismissal persists and reset allows the offer
// again. Neither call downloads or changes capabilities.
#[test]
fn dismiss_webgpu_pack_offer_persists_and_resets() -> common::TestResult {
    let test_dir = TestDir::new("webgpu-offer")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!engine.webgpu_offer_dismissed());
    let capabilities = engine.capabilities();
    engine.dismiss_webgpu_pack_offer()?;
    assert!(engine.webgpu_offer_dismissed());
    assert_eq!(engine.capabilities(), capabilities);
    assert_eq!(
        serde_json::to_value(engine.webgpu_offer_dismissed())?,
        golden("webgpu-offer-dismissed.json")
    );
    engine.shutdown()?;

    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(reopened.webgpu_offer_dismissed());
    reopened.reset_webgpu_pack_offer()?;
    assert!(!reopened.webgpu_offer_dismissed());
    reopened.shutdown()?;

    let again = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!again.webgpu_offer_dismissed());
    again.shutdown()?;
    Ok(())
}

// SPEC-0013-R26, SPEC-0014-R45: `Engine::notices` forwards `Provisioner::notices`.
#[test]
fn get_notices_forwards_the_provisioner_document() -> common::TestResult {
    let test_dir = TestDir::new("notices-forward")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let dependencies = vec![DependencyLicense {
        name: "serde".to_owned(),
        version: "1.0.0".to_owned(),
        spdx: Some("MIT".to_owned()),
        upstream_url: None,
    }];
    let unattached = engine.notices(&dependencies)?;
    let unattached_json = serde_json::to_value(&unattached)?;
    assert_eq!(unattached_json, golden("notices-empty-assets.json"));
    assert_path_free(&unattached_json);

    let provisioner = Arc::new(
        Provisioner::open(
            ProvisionConfig::new(
                test_dir.join("assets"),
                "https://example.invalid",
                env!("CARGO_PKG_VERSION"),
                "stable",
            ),
            Arc::new(RejectingTransport),
            Arc::new(SystemClock) as Arc<dyn seeky_provision::Clock>,
        )
        .expect("provisioner"),
    );
    provisioner.load_manifest().expect("embedded manifest");
    let direct = provisioner
        .notices(&dependencies, provisioner.license_gate())
        .expect("provisioner notices");
    let link = Arc::new(ProvisioningLink::new(Arc::new(DropSink)));
    link.attach(provisioner);
    engine.attach_provisioning(link);
    let forwarded = engine.notices(&dependencies)?;
    assert_eq!(forwarded, direct, "the engine must forward the provisioner");
    assert_eq!(serde_json::to_value(&forwarded)?, unattached_json);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0014-R46: pack size and licence ride on the capabilities projection.
// This build's manifest names the CPU OCR pack (D-0181) and the host's WebGPU
// execution-provider pack, no visual pack, and reading them does not change
// the OCR capability or download anything.
#[test]
fn optional_packs_are_on_the_capabilities_projection_and_off_by_default() -> common::TestResult {
    let test_dir = TestDir::new("optional-packs")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert_eq!(
        engine.capabilities().state(CapabilityKind::Ocr),
        &CapabilityState::Unavailable
    );
    let mut projection = serde_json::json!({
        "capabilities": engine.capabilities(),
        "packs": engine.optional_packs(),
    });
    // The pack id names the host, so the golden keeps the platform-neutral
    // shape; the pack itself is asserted below.
    assert_path_free(&projection);
    let packs = engine.optional_packs();
    let mut kinds: Vec<&str> = packs.iter().map(|pack| pack.kind.as_str()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["ocr", "rerank", "webgpu"]);
    projection["packs"] = serde_json::json!([]);
    assert_eq!(projection, golden("capabilities-projection.json"));
    assert!(engine.optional_packs().iter().all(|pack| !pack.installed));
    assert!(
        engine
            .optional_packs()
            .iter()
            .all(|pack| pack.kind != "visual")
    );
    assert_eq!(
        engine.capabilities().state(CapabilityKind::Ocr),
        &CapabilityState::Unavailable,
        "reading packs must not change the OCR default"
    );
    let diagnostics = serde_json::json!({
        "schema_version": engine.provider_diagnostics().schema_version,
        "first_seq": engine.provider_diagnostics().first_seq,
        "events": engine.provider_diagnostics().events,
        "providers": engine.provider_availability(),
    });
    assert_eq!(diagnostics, golden("provider-diagnostics-view.json"));
    assert_path_free(&diagnostics);
    let shell = engine.notices(&[])?;
    assert_eq!(serde_json::to_value(&shell)?, golden("notices-shell.json"));
    assert_path_free(&serde_json::to_value(&shell)?);
    engine.shutdown()?;
    Ok(())
}

// WP-4.8 / U5 (D-0177): progressive reranking defaults off, persists across
// reopen, and toggles `ranking_config().rerank.enabled` (10x1 budget).
#[test]
fn reranking_setting_defaults_off_and_persists_across_reopen() -> common::TestResult {
    let test_dir = TestDir::new("reranking-toggle")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(!engine.reranking_enabled());
    assert!(!engine.ranking_config().rerank.enabled);
    assert_eq!(engine.ranking_config().rerank.documents, 10);
    assert_eq!(engine.ranking_config().rerank.passages_per_document, 1);
    assert_eq!(engine.ranking_config().rerank.max_pairs, 10);

    let enabled = engine.set_reranking_enabled(true)?;
    assert!(enabled);
    assert!(engine.reranking_enabled());
    assert!(engine.ranking_config().rerank.enabled);
    engine.shutdown()?;

    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(reopened.reranking_enabled());
    assert!(reopened.ranking_config().rerank.enabled);

    let disabled = reopened.set_reranking_enabled(false)?;
    assert!(!disabled);
    assert!(!reopened.reranking_enabled());
    assert!(!reopened.ranking_config().rerank.enabled);
    reopened.shutdown()?;
    Ok(())
}
