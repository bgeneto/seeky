//! The release asset path, end to end (SPEC-0013-R22, WP-6.8, audit B1).
//!
//! A release build used to fail with "ONNX Runtime not configured; set
//! SEEKY_ORT_LIB" because nothing mapped the installed asset set to the engine's
//! paths. This test is the audit's proof: with **no environment variable** and
//! only an installed fixture asset set on disk, a release-config engine resolves
//! the ONNX Runtime library, the model pack, and PDFium from that set, loads a
//! model over it, and answers a semantic query.
//!
//! Hardware-free by construction: the fixture's runtime library is a plain file
//! (no real ONNX Runtime is loaded), and the text embedder is the test double the
//! engine's own hardware-free suite uses. The semantic path under test is the
//! engine's: model directory, query embedding, dense stage, response.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use seeky_core::{
    ActiveModelDescriptor, AssetClass, AssetEntry, AssetId, CancelToken, FileRole, GovernorHint,
    Modality, ModelRole, Precision, ProviderKind, SearchRequest, TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Engine, EngineConfig, EngineError, EngineEvents, IndexHealth, IndexProgress,
    ProvisionCapabilities, ProvisionStatusSource,
};
use seeky_infer::Error as InferError;
use seeky_provision::{
    AssetPaths, BuildKind, InstalledAsset, InstalledFile, ProvisionEventSink, ProvisionOutcome,
    ProvisionPlan, ProvisionedMetadata, SemanticParity, TargetProfile, onnxruntime_library_name,
};
use sha2::{Digest, Sha256};

/// A per-test directory under the process temp directory.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-release-assets-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("scratch dir");
        Self(directory)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}
    fn index_health(&self, _health: &IndexHealth) {}
}

/// A deterministic 4-dimension embedder that counts the queries it embeds.
struct CountingEmbedder {
    descriptor: ActiveModelDescriptor,
    queries: Arc<AtomicUsize>,
}

impl CountingEmbedder {
    fn new(queries: Arc<AtomicUsize>) -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-release-asset".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(4),
                space_id: Some("fake/release".into()),
                parity_group: Some("pg-fake".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            queries,
        }
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![0.0_f32; 4];
        for (index, byte) in text.bytes().enumerate() {
            values[index % 4] += f32::from(byte);
        }
        TaggedVector {
            space_id: "fake/release".into(),
            parity_group: Some("pg-fake".into()),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for CountingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        4
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.queries.fetch_add(1, Ordering::SeqCst);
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

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Install one fixture asset under `<data-dir>/assets/` (§4.6) and return its
/// metadata entry.
fn install(
    data_dir: &Path,
    class: AssetClass,
    id: &str,
    version: &str,
    files: &[(FileRole, &str, &[u8])],
) -> InstalledAsset {
    let paths = AssetPaths::new(data_dir.to_path_buf());
    let asset_id = AssetId(id.to_owned());
    let directory = paths.asset_dir(class, &asset_id, version);
    std::fs::create_dir_all(&directory).expect("asset directory");
    let mut installed = Vec::with_capacity(files.len());
    for (role, name, bytes) in files {
        std::fs::write(directory.join(name), bytes).expect("asset file");
        installed.push(InstalledFile {
            role: *role,
            rel_path: (*name).to_owned(),
            bytes: bytes.len() as u64,
            sha256: sha256(bytes),
        });
    }
    InstalledAsset {
        id: asset_id,
        class,
        version: version.to_owned(),
        files: installed,
        installed_at_unix_s: 1_764_547_200,
    }
}

fn write_metadata(data_dir: &Path, assets: Vec<InstalledAsset>) {
    let paths = AssetPaths::new(data_dir.to_path_buf());
    std::fs::create_dir_all(paths.root()).expect("cache root");
    let metadata = ProvisionedMetadata {
        assets,
        ..ProvisionedMetadata::empty("stable")
    };
    std::fs::write(
        paths.metadata_path(),
        serde_json::to_vec(&metadata).expect("metadata serializes"),
    )
    .expect("write metadata");
}

/// The installed fixture set: the runtime library, the embedder pack, and a
/// PDFium asset, exactly as a finished first run leaves them.
fn installed_set(data_dir: &Path) {
    let runtime = install(
        data_dir,
        AssetClass::Runtime,
        "runtime/onnxruntime/1.32.0-windows-x64",
        "1.32.0",
        &[
            (
                FileRole::RuntimeLib,
                onnxruntime_library_name(),
                b"fixture runtime",
            ),
            (FileRole::License, "LICENSE.txt", b"MIT"),
            (FileRole::Notice, "SEEKY-NOTICE.txt", b"notice"),
        ],
    );
    let model = install(
        data_dir,
        AssetClass::EmbeddingModel,
        "embed/bekko-a8m/c721113d",
        "c721113d",
        &[
            (
                FileRole::ModelJson,
                "model.json",
                b"{\"revision\":\"fixture\"}",
            ),
            (FileRole::Tokenizer, "tokenizer.json", b"{}"),
            (
                FileRole::Onnx,
                "text_published_mixed.onnx",
                b"fixture graph",
            ),
            (FileRole::Parity, "parity_text.jsonl", b"{}\n"),
        ],
    );
    let pdfium = install(
        data_dir,
        AssetClass::Runtime,
        "pdfium/1.0.0-windows-x64",
        "1.0.0",
        &[(
            FileRole::RuntimeLib,
            seeky_engine::pdfium_library_name(),
            b"fixture pdfium",
        )],
    );
    write_metadata(data_dir, vec![runtime, model, pdfium]);
}

/// The audit's B1 proof: no environment variable, an installed set, and a
/// release-config engine that reaches semantic search.
#[test]
fn release_engine_reaches_semantic_search_with_no_environment_variable() {
    for variable in [
        "SEEKY_ORT_LIB",
        "SEEKY_MODEL_DIR",
        "SEEKY_PDFIUM_DLL",
        "SEEKY_WEBGPU_LIB",
        "SEEKY_RERANK_DIR",
    ] {
        assert!(
            std::env::var_os(variable).is_none(),
            "{variable} must not be set: the proof is that no override is needed"
        );
    }

    let scratch = Scratch::new("proof");
    let data_dir = scratch.path().join("data");
    installed_set(&data_dir);
    let config = EngineConfig {
        data_dir: data_dir.clone(),
        resource_dir: None,
    };

    // 1. A release build resolves every path it needs from the installed set.
    let resolved = config
        .resolve_for(BuildKind::Release)
        .expect("resolution succeeds");
    let assets = data_dir.join("assets");
    let runtime = resolved.ort_lib.clone().expect("runtime library");
    let model_dir = resolved.model_dir.clone().expect("model pack");
    let pdfium = resolved.pdfium_dll.clone().expect("pdfium");
    for (label, path) in [
        ("runtime", &runtime),
        ("model", &model_dir),
        ("pdfium", &pdfium),
    ] {
        assert!(
            path.is_file() || path.is_dir(),
            "{label} resolves to a file"
        );
        assert!(
            path.starts_with(&assets),
            "{label} stays inside the installed asset cache"
        );
    }
    assert_eq!(
        runtime.file_name().unwrap_or_default(),
        onnxruntime_library_name()
    );
    assert!(model_dir.join("model.json").is_file());

    // 2. An engine opened over that data directory adopts the resolved model
    //    directory: the engine reports it as its model root.
    let queries = Arc::new(AtomicUsize::new(0));
    let engine = Engine::open_with_embedder_for_test(
        config,
        Arc::new(NoopEvents),
        Arc::new(CountingEmbedder::new(Arc::clone(&queries))),
    )
    .expect("the engine opens over the installed set");
    let status = engine.status().expect("status");
    assert_eq!(
        status.model_root.as_deref(),
        Some(model_dir.to_string_lossy().as_ref())
    );
    assert_eq!(status.pdfium, pdfium.to_string_lossy());
    assert!(status.model_ready);

    // 3. Semantic search runs: a document is indexed, the query is embedded by
    //    the model the asset set provided, and the hit comes back.
    let corpus = scratch.path().join("corpus");
    std::fs::create_dir_all(&corpus).expect("corpus");
    std::fs::write(
        corpus.join("note.txt"),
        b"The installed asset set makes this document searchable semantically.",
    )
    .expect("note");
    engine.add_root(&corpus).expect("add root");
    engine.index_path(&corpus).expect("index");

    let response = engine
        .search(&SearchRequest {
            query: "installed asset set".to_string(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        })
        .expect("search");
    assert!(!response.hits.is_empty(), "the document is found");
    assert_eq!(response.backend, "CPU");
    assert!(
        queries.load(Ordering::SeqCst) > 0,
        "the semantic path embedded the query"
    );
    engine.shutdown().expect("shutdown");
}

/// The audit's B1 failure, now typed: with nothing installed and no override, the
/// engine says which asset is missing instead of naming an environment variable.
#[test]
fn missing_installed_set_reports_the_asset_that_is_missing() {
    let scratch = Scratch::new("missing");
    let config = EngineConfig {
        data_dir: scratch.path().join("data"),
        resource_dir: None,
    };
    for variable in ["SEEKY_ORT_LIB", "SEEKY_MODEL_DIR"] {
        assert!(std::env::var_os(variable).is_none(), "{variable} is unset");
    }
    let resolved = config
        .resolve_for(BuildKind::Release)
        .expect("resolution succeeds");
    assert!(resolved.ort_lib.is_none());
    assert!(resolved.model_dir.is_none());
    assert!(resolved.pdfium_dll.is_none());

    let engine = Engine::open(config, Arc::new(NoopEvents)).expect("the lexical engine opens");
    let error = engine
        .detect_hardware()
        .expect_err("no runtime is installed");
    assert!(
        matches!(error, EngineError::AssetUnavailable("runtime")),
        "the failure is typed, not a message about an environment variable: {error}"
    );
    assert_eq!(error.to_string(), "asset unavailable: runtime");
    // Lexical search still works with nothing installed (ADR-0018).
    assert!(
        engine
            .capabilities()
            .is_ready(seeky_core::CapabilityKind::Lexical)
    );
    engine.shutdown().expect("shutdown");
}

// SPEC-0013-R17/R20/R24: use the normal engine and the v1 indexing facade
// with no model or runtime, as on the first launch of the desktop app.
#[test]
fn lexical_search_on_a_clean_profile_with_no_assets() -> Result<(), Box<dyn std::error::Error>> {
    let scratch = Scratch::new("lexical-first");
    let corpus = scratch.path().join("corpus");
    std::fs::create_dir(&corpus)?;
    std::fs::write(
        corpus.join("parcels.txt"),
        "The synthetic report records archaeology findings and preserves the artifacts.",
    )?;
    let config = EngineConfig {
        data_dir: scratch.path().join("data"),
        resource_dir: None,
    };
    let engine = Engine::open_with_provider_paths_for_test(
        config.clone(),
        Arc::new(NoopEvents),
        None,
        None,
        None,
    )?;
    assert_eq!(engine.index_path(&corpus)?.files, 1);
    engine.shutdown()?;

    let engine =
        Engine::open_with_provider_paths_for_test(config, Arc::new(NoopEvents), None, None, None)?;
    for query in ["parcels.txt", "archaeology"] {
        let response = engine.search(&SearchRequest {
            query: query.to_string(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        })?;
        assert!(!response.semantic_used);
        assert_eq!(
            response.hits.first().map(|hit| hit.title.as_str()),
            Some("parcels")
        );
    }
    engine.shutdown()?;
    Ok(())
}

/// A provisioner stand-in that plans and applies a fixed default set, recording
/// what the engine asked for.
struct PlannedSource {
    plan: ProvisionPlan,
    applied: std::sync::Mutex<Vec<usize>>,
}

impl ProvisionStatusSource for PlannedSource {
    fn capabilities(&self) -> ProvisionCapabilities {
        seeky_engine::lexical_first_capabilities()
    }

    fn set_semantic_parity(&self, _parity: SemanticParity) {}

    fn plan_default_set(
        &self,
        _profile: &TargetProfile,
    ) -> Result<ProvisionPlan, seeky_provision::ProvisionError> {
        Ok(self.plan.clone())
    }

    fn apply_default_set(
        &self,
        plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, seeky_provision::ProvisionError> {
        self.applied
            .lock()
            .expect("lock")
            .push(plan.to_download.len());
        Ok(ProvisionOutcome {
            installed: plan
                .to_download
                .iter()
                .map(|asset| asset.id.clone())
                .collect(),
            verified_sha256: Vec::new(),
            bytes_downloaded: plan.required_bytes,
            elapsed_ms: 0,
            capabilities: seeky_engine::lexical_first_capabilities(),
            refused: None,
            unproved: None,
        })
    }
}

/// One manifest asset for a plan, path-free.
fn planned_asset(id: &str, class: AssetClass, version: &str, bytes: u64) -> AssetEntry {
    AssetEntry {
        id: AssetId(id.to_owned()),
        class,
        version: version.to_owned(),
        provider: "cpu".to_owned(),
        platform: seeky_core::PlatformReq {
            os: seeky_core::PlatformOs::Windows,
            arch: seeky_core::PlatformArch::X86_64,
            isa_min: None,
        },
        hardware: None,
        license: seeky_core::AssetLicense {
            spdx: "MIT".to_owned(),
            status: seeky_core::LicenseStatus::Allowed,
            license_file: "licenses/example/LICENSE.txt".to_owned(),
            notice_file: "licenses/example/NOTICE.txt".to_owned(),
            upstream_url: Some("https://example.invalid/upstream".to_owned()),
        },
        files: vec![seeky_core::AssetFile {
            role: FileRole::RuntimeLib,
            path: format!("{id}/file.bin"),
            bytes,
            sha256: [7u8; 32],
        }],
    }
}

fn plan_with(assets: Vec<AssetEntry>) -> ProvisionPlan {
    ProvisionPlan {
        manifest_id: "stable-2026.12.01".to_owned(),
        manifest_sha256: [9u8; 32],
        required_bytes: assets
            .iter()
            .map(|asset| asset.total_bytes().unwrap_or(0))
            .sum(),
        to_download: assets,
        already_valid: Vec::new(),
        skipped: Vec::new(),
    }
}

/// SPEC-0013 §5.1, R6, R43: the first-run plan states what is missing, its
/// size, and its licence, and carries no path.
#[test]
fn first_run_plan_is_path_free_and_names_what_is_missing() {
    let scratch = Scratch::new("plan");
    let runtime = planned_asset(
        "runtime/onnxruntime/1.32.0-windows-x64",
        AssetClass::Runtime,
        "1.32.0",
        23_012_181,
    );
    let model = planned_asset(
        "embed/bekko-a8m/c721113d",
        AssetClass::EmbeddingModel,
        "c721113d",
        164_668_758,
    );
    let plan = plan_with(vec![runtime, model]);
    let expected_bytes = plan.required_bytes;
    let source = Arc::new(PlannedSource {
        plan,
        applied: std::sync::Mutex::new(Vec::new()),
    });
    let link = Arc::new(seeky_engine::ProvisioningLink::new(Arc::new(())));
    link.attach(source);
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: scratch.path().join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )
    .expect("lexical engine");
    engine.attach_provisioning(link);

    let plan = engine.plan_first_run().expect("the plan is available");
    assert_eq!(plan.manifest_id, "stable-2026.12.01");
    assert_eq!(plan.rows.len(), 2);
    assert_eq!(plan.download_count, 2);
    assert_eq!(plan.download_bytes, expected_bytes);
    assert!(!plan.is_complete());
    let classes: Vec<&str> = plan.rows.iter().map(|row| row.class.as_str()).collect();
    assert_eq!(classes, ["embedding-model", "runtime"]);
    assert!(plan.rows.iter().all(|row| row.spdx == "MIT"));
    assert!(plan.rows.iter().all(|row| !row.installed));
    // Each row carries bytes and a licence, never a filesystem path.
    let document = serde_json::to_string(&plan).expect("serialize");
    assert!(!document.contains(":\\"), "{document}");
    assert!(
        !document.contains("file.bin"),
        "no manifest file path leaks"
    );
    engine.shutdown().expect("shutdown");
}

/// SPEC-0013 §5.1, R8-R11: the apply a command runs recomputes the plan and
/// installs it; ADR-0018: the engine stays open and lexical throughout.
#[test]
fn first_run_apply_installs_the_planned_set() {
    let scratch = Scratch::new("apply");
    let runtime = planned_asset(
        "runtime/onnxruntime/1.32.0-windows-x64",
        AssetClass::Runtime,
        "1.32.0",
        1_000,
    );
    let plan = plan_with(vec![runtime]);
    let source = Arc::new(PlannedSource {
        plan,
        applied: std::sync::Mutex::new(Vec::new()),
    });
    let link = Arc::new(seeky_engine::ProvisioningLink::new(Arc::new(())));
    link.attach(Arc::clone(&source) as Arc<dyn ProvisionStatusSource>);
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: scratch.path().join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )
    .expect("lexical engine");
    engine.attach_provisioning(link);

    let outcome = engine.apply_first_run().expect("the install runs");
    assert_eq!(outcome.installed.len(), 1);
    assert_eq!(outcome.bytes_downloaded, 1_000);
    assert_eq!(
        source.applied.lock().expect("lock").as_slice(),
        [1],
        "the engine asked the provisioner to apply the plan it planned"
    );
    assert!(
        engine
            .capabilities()
            .is_ready(seeky_core::CapabilityKind::Lexical)
    );
    engine.shutdown().expect("shutdown");
}

/// Regression test: after `apply_first_run` installs the default set, the
/// engine immediately attempts to activate the installed text embedder (instead
/// of leaving the active semantic generation uncreated until a restart or query).
#[test]
fn first_run_apply_activates_installed_embedder_without_blocking_lexical() {
    struct ProbingSource {
        plan: ProvisionPlan,
        model_dir_lookups: AtomicUsize,
    }

    impl ProvisionStatusSource for ProbingSource {
        fn capabilities(&self) -> ProvisionCapabilities {
            seeky_engine::lexical_first_capabilities()
        }

        fn set_semantic_parity(&self, _parity: SemanticParity) {}

        fn plan_default_set(
            &self,
            _profile: &TargetProfile,
        ) -> Result<ProvisionPlan, seeky_provision::ProvisionError> {
            Ok(self.plan.clone())
        }

        fn apply_default_set(
            &self,
            plan: &ProvisionPlan,
            _sink: &dyn ProvisionEventSink,
        ) -> Result<ProvisionOutcome, seeky_provision::ProvisionError> {
            Ok(ProvisionOutcome {
                installed: plan
                    .to_download
                    .iter()
                    .map(|asset| asset.id.clone())
                    .collect(),
                verified_sha256: Vec::new(),
                bytes_downloaded: plan.required_bytes,
                elapsed_ms: 0,
                capabilities: seeky_engine::lexical_first_capabilities(),
                refused: None,
                unproved: None,
            })
        }

        fn model_dir(&self) -> Option<PathBuf> {
            self.model_dir_lookups.fetch_add(1, Ordering::SeqCst);
            None
        }
    }

    let scratch = Scratch::new("apply-activates-embedder");
    let model = planned_asset(
        "embed/bekko-a8m/c721113d",
        AssetClass::EmbeddingModel,
        "c721113d",
        1_000,
    );
    let source = Arc::new(ProbingSource {
        plan: plan_with(vec![model]),
        model_dir_lookups: AtomicUsize::new(0),
    });
    let link = Arc::new(seeky_engine::ProvisioningLink::new(Arc::new(())));
    link.attach(Arc::clone(&source) as Arc<dyn ProvisionStatusSource>);
    let engine = Engine::open(
        EngineConfig {
            data_dir: scratch.path().join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )
    .expect("engine");
    engine.attach_provisioning(link);

    let before = source.model_dir_lookups.load(Ordering::SeqCst);
    let outcome = engine.apply_first_run().expect("the install runs");
    assert_eq!(outcome.installed.len(), 1);
    assert!(
        source.model_dir_lookups.load(Ordering::SeqCst) > before,
        "apply_first_run must attempt to activate the installed text embedder"
    );
    assert!(
        engine
            .capabilities()
            .is_ready(seeky_core::CapabilityKind::Lexical)
    );
    engine.shutdown().expect("shutdown");
}

/// SPEC-0013 §5.1: with no provisioner attached the command says so, and the
/// app keeps working lexically (ADR-0018).
#[test]
fn first_run_commands_without_a_provisioner_are_typed() {
    let scratch = Scratch::new("no-provisioner");
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: scratch.path().join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )
    .expect("lexical engine");
    match engine.plan_first_run() {
        Err(EngineError::ModelUnavailable(message)) => {
            assert_eq!(message, "no provisioner is attached");
        }
        other => panic!("expected a typed error, got {other:?}"),
    }
    assert!(engine.apply_first_run().is_err());
    assert!(
        engine
            .capabilities()
            .is_ready(seeky_core::CapabilityKind::Lexical)
    );
    engine.shutdown().expect("shutdown");
}

/// A provisioner stub that exposes one installable WebGPU pack for the current
/// host platform and records `plan_pack` / `install_pack` calls.
struct WebgpuPackSource {
    pack: seeky_engine::OptionalPack,
    plan: ProvisionPlan,
    planned_profiles: std::sync::Mutex<Vec<TargetProfile>>,
    installed_count: AtomicUsize,
}

impl ProvisionStatusSource for WebgpuPackSource {
    fn capabilities(&self) -> ProvisionCapabilities {
        seeky_engine::lexical_first_capabilities()
    }

    fn set_semantic_parity(&self, _parity: SemanticParity) {}

    fn optional_packs(&self) -> Vec<seeky_engine::OptionalPack> {
        vec![self.pack.clone()]
    }

    fn plan_pack(
        &self,
        profile: &TargetProfile,
        provider: &str,
    ) -> Result<ProvisionPlan, seeky_provision::ProvisionError> {
        assert_eq!(provider, "webgpu");
        self.planned_profiles
            .lock()
            .expect("lock")
            .push(profile.clone());
        Ok(self.plan.clone())
    }

    fn install_pack(
        &self,
        plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, seeky_provision::ProvisionError> {
        self.installed_count.fetch_add(1, Ordering::SeqCst);
        Ok(ProvisionOutcome {
            installed: plan
                .to_download
                .iter()
                .map(|asset| asset.id.clone())
                .collect(),
            verified_sha256: Vec::new(),
            bytes_downloaded: plan.required_bytes,
            elapsed_ms: 0,
            capabilities: seeky_engine::lexical_first_capabilities(),
            refused: None,
            unproved: None,
        })
    }
}

/// Regression: installing the opt-in WebGPU pack must not require ONNX Runtime
/// to be installed first (SPEC-0013-R39–R41). Previously `install_webgpu_pack`
/// called `detect_hardware()` via `target_profile()`, which failed with
/// `AssetUnavailable("runtime")` on a fresh lexical-only install.
#[test]
fn webgpu_pack_installs_without_onnx_runtime() {
    let scratch = Scratch::new("webgpu-without-ort");
    let (os, arch) = (
        if cfg!(target_os = "windows") {
            seeky_core::PlatformOs::Windows
        } else if cfg!(target_os = "macos") {
            seeky_core::PlatformOs::MacOs
        } else {
            seeky_core::PlatformOs::Linux
        },
        if cfg!(target_arch = "aarch64") {
            seeky_core::PlatformArch::Aarch64
        } else {
            seeky_core::PlatformArch::X86_64
        },
    );
    let mut entry = planned_asset(
        "ep/webgpu/0.6.0-host",
        AssetClass::ExecutionProvider,
        "0.6.0",
        42_000_000,
    );
    entry.provider = "webgpu".to_owned();
    entry.platform = seeky_core::PlatformReq {
        os,
        arch,
        isa_min: None,
    };
    let source = Arc::new(WebgpuPackSource {
        pack: seeky_engine::OptionalPack {
            id: entry.id.as_str().to_owned(),
            kind: "webgpu".to_owned(),
            bytes: 42_000_000,
            installed_bytes: 0,
            spdx: "MIT".to_owned(),
            installed: false,
            platform: Some(seeky_core::PlatformReq {
                os,
                arch,
                isa_min: None,
            }),
        },
        plan: plan_with(vec![entry]),
        planned_profiles: std::sync::Mutex::new(Vec::new()),
        installed_count: AtomicUsize::new(0),
    });
    let link = Arc::new(seeky_engine::ProvisioningLink::new(Arc::new(())));
    link.attach(Arc::clone(&source) as Arc<dyn ProvisionStatusSource>);

    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: scratch.path().join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )
    .expect("lexical engine");
    engine.attach_provisioning(link);

    engine
        .install_webgpu_pack()
        .expect("WebGPU pack installs without requiring ORT to be provisioned first");
    assert_eq!(source.installed_count.load(Ordering::SeqCst), 1);
    let profiles = source.planned_profiles.lock().expect("lock");
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].os, os);
    assert_eq!(profiles[0].arch, arch);
    engine.shutdown().expect("shutdown");
}
