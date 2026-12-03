//! The release asset path (SPEC-0013-R22): an installed asset set resolves to
//! the ONNX Runtime library, the model pack, PDFium, and the WebGPU plugin by
//! asset ID, with no environment variable and no path taken from a manifest
//! string.
//!
//! The fixture writes a real `<data-dir>/assets/` tree — `provisioned.json` plus
//! the files it names — the way the provisioner leaves it after a first run.
//! Nothing here reads the network, the process environment, or a home path.

use std::path::{Path, PathBuf};

use seeky_core::{AssetClass, AssetId, FileRole};
use seeky_provision::{
    AssetPaths, InstalledAsset, InstalledAssets, InstalledFile, ProvisionedMetadata,
    onnxruntime_library_name,
};
use sha2::{Digest, Sha256};

/// A per-test directory under the process temp directory.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-resolver-{tag}-{}", std::process::id()));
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

/// One file of a fixture asset, with the bytes its metadata entry pins.
struct FixtureFile {
    role: FileRole,
    rel_path: &'static str,
    bytes: Vec<u8>,
}

fn file(role: FileRole, rel_path: &'static str, bytes: &[u8]) -> FixtureFile {
    FixtureFile {
        role,
        rel_path,
        bytes: bytes.to_vec(),
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Install one fixture asset under `<data-dir>/assets/` and return the metadata
/// entry the provisioner would record (§4.6).
fn install(
    data_dir: &Path,
    class: AssetClass,
    id: &str,
    version: &str,
    files: Vec<FixtureFile>,
) -> InstalledAsset {
    let paths = AssetPaths::new(data_dir.to_path_buf());
    let asset_id = AssetId(id.to_owned());
    let directory = paths.asset_dir(class, &asset_id, version);
    std::fs::create_dir_all(&directory).expect("asset directory");
    let mut installed = Vec::with_capacity(files.len());
    for entry in files {
        let target = directory.join(entry.rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("file directory");
        }
        std::fs::write(&target, &entry.bytes).expect("write asset file");
        installed.push(InstalledFile {
            role: entry.role,
            rel_path: entry.rel_path.to_owned(),
            bytes: entry.bytes.len() as u64,
            sha256: sha256(&entry.bytes),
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

/// Write `provisioned.json` for the installed assets.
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

/// The runtime and the model pack of a minimal installed set.
fn installed_set(data_dir: &Path) -> (InstalledAsset, InstalledAsset) {
    let runtime = install(
        data_dir,
        AssetClass::Runtime,
        "runtime/onnxruntime/1.32.0-windows-x64",
        "1.32.0",
        vec![
            file(
                FileRole::RuntimeLib,
                onnxruntime_library_name(),
                b"installed runtime",
            ),
            file(FileRole::License, "LICENSE.txt", b"MIT"),
            file(FileRole::Notice, "SEEKY-NOTICE.txt", b"notice"),
        ],
    );
    let model = install(
        data_dir,
        AssetClass::EmbeddingModel,
        "embed/bekko-a8m/c721113d",
        "c721113d",
        vec![
            file(FileRole::ModelJson, "model.json", b"{\"revision\":\"x\"}"),
            file(FileRole::Tokenizer, "tokenizer.json", b"{}"),
            file(FileRole::Onnx, "text_published_mixed.onnx", b"graph"),
        ],
    );
    write_metadata(data_dir, vec![runtime.clone(), model.clone()]);
    (runtime, model)
}

// SPEC-0013-R22: the runtime library, the model pack, PDFium, and the WebGPU
// plugin each resolve from the installed set by asset ID.
#[test]
fn installed_assets_resolve_runtime_model_pdfium_and_webgpu_by_id() {
    let scratch = Scratch::new("resolve");
    let (runtime, model) = installed_set(scratch.path());
    let pdfium = install(
        scratch.path(),
        AssetClass::Runtime,
        "pdfium/1.0.0-windows-x64",
        "1.0.0",
        vec![file(FileRole::RuntimeLib, "pdfium.dll", b"pdfium")],
    );
    let webgpu = install(
        scratch.path(),
        AssetClass::ExecutionProvider,
        "ep/webgpu/0.6.0-windows-x64",
        "0.6.0",
        vec![file(
            FileRole::RuntimeLib,
            "onnxruntime_providers_webgpu.dll",
            b"plugin",
        )],
    );
    write_metadata(
        scratch.path(),
        vec![runtime.clone(), model.clone(), pdfium.clone(), webgpu],
    );

    let installed = InstalledAssets::read(scratch.path());
    assert_eq!(installed.assets().len(), 4);
    assert!(!installed.is_empty());

    let library = installed.runtime_library().expect("runtime library");
    assert_eq!(
        library.file_name().unwrap_or_default(),
        onnxruntime_library_name()
    );
    assert!(library.is_file());
    assert_eq!(
        library,
        installed
            .file_path(&runtime.id, FileRole::RuntimeLib)
            .expect("runtime file")
    );

    let model_dir = installed.embedding_model_dir().expect("model directory");
    assert!(model_dir.join("model.json").is_file());
    // The directory is derived from the class, ID, and version only (§4.6).
    assert!(model_dir.ends_with("embedding-model/embed/bekko-a8m/c721113d"));

    assert_eq!(
        installed.pdfium_library(),
        installed.file_path(&pdfium.id, FileRole::RuntimeLib)
    );
    assert!(
        installed
            .webgpu_library()
            .expect("webgpu plugin")
            .ends_with("onnxruntime_providers_webgpu.dll")
    );
    // Nothing reranks by default (ADR-0027).
    assert!(installed.rerank_model_dir().is_none());
}

// SPEC-0013-R22: nothing installed is not a failure. Every resolution is
// `None`, and the lexical-first capability set keeps working (R17, §5.3).
#[test]
fn no_installed_set_resolves_nothing() {
    let scratch = Scratch::new("empty");
    let installed = InstalledAssets::read(scratch.path());
    assert!(installed.is_empty());
    assert!(installed.runtime_library().is_none());
    assert!(installed.embedding_model_dir().is_none());
    assert!(installed.rerank_model_dir().is_none());
    assert!(installed.pdfium_library().is_none());
    assert!(installed.webgpu_library().is_none());
}

// SPEC-0013-R22, §5.3: torn metadata, and metadata naming a file the disk no
// longer holds, both resolve to `None` rather than a path to nothing.
#[test]
fn torn_or_stale_metadata_resolves_nothing() {
    let scratch = Scratch::new("stale");
    let (_, model) = installed_set(scratch.path());
    let paths = AssetPaths::new(scratch.path().to_path_buf());

    std::fs::write(paths.metadata_path(), b"{ not json").expect("torn metadata");
    let torn = InstalledAssets::read(scratch.path());
    assert!(torn.is_empty());
    assert!(torn.runtime_library().is_none());

    write_metadata(scratch.path(), vec![model.clone()]);
    let installed = InstalledAssets::read(scratch.path());
    let model_dir = installed.embedding_model_dir().expect("model directory");
    std::fs::remove_file(model_dir.join("model.json")).expect("remove model.json");
    let after = InstalledAssets::read(scratch.path());
    assert!(
        after.asset(&model.id).is_some(),
        "the entry is still recorded"
    );
    assert!(
        after.embedding_model_dir().is_none(),
        "a metadata entry whose file is gone does not resolve"
    );
}

// SPEC-0013-R22: a record written by an older build nests its files below the
// asset directory (`models/<kind>/<name>/<revision>/model.json`, licences under
// `licenses/`). The model directory a Model Manifest v1 load takes is the one
// that holds the installed `model.json`, not the asset root — returning the
// root made every model load fail, so no backend could be chosen and the
// configuration snapshot could not be read.
#[test]
fn nested_pack_layout_resolves_the_directory_holding_model_json() {
    let scratch = Scratch::new("nested");
    let model = install(
        scratch.path(),
        AssetClass::EmbeddingModel,
        "embed/bekko-a8m/c721113d",
        "c721113d",
        vec![
            file(
                FileRole::ModelJson,
                "models/embedding/bekko-a8m/c721113d/model.json",
                b"{\"revision\":\"x\"}",
            ),
            file(
                FileRole::Onnx,
                "models/embedding/bekko-a8m/c721113d/text_published_mixed.onnx",
                b"graph",
            ),
            file(
                FileRole::License,
                "licenses/embed-bekko-a8m/LICENSE.txt",
                b"MIT",
            ),
        ],
    );
    let reranker = install(
        scratch.path(),
        AssetClass::RerankerModel,
        "rerank/hs-rerank-1/6bc7caf4",
        "6bc7caf4",
        vec![file(
            FileRole::ModelJson,
            "models/reranker/hs-rerank-1/6bc7caf4/model.json",
            b"{\"revision\":\"y\"}",
        )],
    );
    write_metadata(scratch.path(), vec![model, reranker]);
    let installed = InstalledAssets::read(scratch.path());

    let model_dir = installed.embedding_model_dir().expect("model directory");
    assert!(model_dir.join("model.json").is_file());
    assert!(model_dir.ends_with("models/embedding/bekko-a8m/c721113d"));

    let rerank_dir = installed.rerank_model_dir().expect("reranker directory");
    assert!(rerank_dir.join("model.json").is_file());
    assert!(rerank_dir.ends_with("models/reranker/hs-rerank-1/6bc7caf4"));
}
