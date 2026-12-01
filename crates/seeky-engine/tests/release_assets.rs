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
    ActiveModelDescriptor, AssetClass, AssetId, CancelToken, FileRole, GovernorHint, Modality,
    ModelRole, Precision, ProviderKind, SearchRequest, TaggedVector, TextEmbedder,
};
use seeky_engine::{Engine, EngineConfig, EngineError, EngineEvents, IndexHealth, IndexProgress};
use seeky_infer::Error as InferError;
use seeky_provision::{
    AssetPaths, BuildKind, InstalledAsset, InstalledFile, ProvisionedMetadata,
    onnxruntime_library_name,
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
