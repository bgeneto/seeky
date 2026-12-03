//! Resolve an installed asset set to concrete paths by asset ID
//! (SPEC-0013-R22).
//!
//! A release build has no environment variable to name the ONNX Runtime
//! library, the model pack, PDFium, or a reranker pack: it resolves each one
//! from what the provisioner installed, by asset ID and file role. This module
//! is that resolver. It reads the active set's metadata once, derives every
//! path from the asset's class, ID, and version — never from a manifest string
//! or a user path (SPEC-0013-R11) — and it checks that the file exists, so a
//! torn or stale metadata entry yields `None` instead of a path to nothing.
//!
//! It is deliberately cheap and fallible-free, because it runs at start:
//! missing, torn, or unparsable metadata is an empty set (SPEC-0013 §5.3), and
//! nothing here hashes a byte (that is R12's repair), opens a socket, or takes
//! the provisioner lock. The resolver never installs, downloads, or activates
//! anything: it reports only files the provisioner already verified and
//! installed, which are exactly the files the manifest compiled into the build
//! pins (R2).

use std::path::{Path, PathBuf};

use seeky_core::{AssetClass, AssetId, FileRole};

use crate::cache::{AssetPaths, InstalledAsset, ProvisionedMetadata};

/// The asset-ID prefixes the resolver recognises for the two components that
/// are not models (SPEC-0013 §4.9, R22).
const PDFIUM_ID_PREFIX: &str = "pdfium/";
const WEBGPU_ID_PREFIX: &str = "ep/webgpu/";

/// The installed asset set of one data directory, resolved by asset ID.
#[derive(Clone, Debug)]
pub struct InstalledAssets {
    paths: AssetPaths,
    metadata: ProvisionedMetadata,
}

impl InstalledAssets {
    /// Read the active set of `data_dir`.
    ///
    /// The cache root is `<data-dir>/assets` (§4.6). A data directory with no
    /// installed set, or one whose `provisioned.json` is torn, yields an empty
    /// set: startup keeps working and the capability model reports the
    /// lexical-first default (R17, §5.3).
    #[must_use]
    pub fn read(data_dir: &Path) -> Self {
        let paths = AssetPaths::new(data_dir.to_path_buf());
        let metadata = crate::cache::read_metadata(&paths)
            .unwrap_or_else(|| ProvisionedMetadata::empty(crate::DEFAULT_CHANNEL));
        Self { paths, metadata }
    }

    /// The same view over metadata a caller already read.
    #[must_use]
    pub fn over(paths: AssetPaths, metadata: ProvisionedMetadata) -> Self {
        Self { paths, metadata }
    }

    /// Every installed asset, ordered by asset ID.
    #[must_use]
    pub fn assets(&self) -> &[InstalledAsset] {
        &self.metadata.assets
    }

    /// Whether nothing is installed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.metadata.assets.is_empty()
    }

    /// The installed asset with this ID.
    #[must_use]
    pub fn asset(&self, id: &AssetId) -> Option<&InstalledAsset> {
        self.metadata.asset(id)
    }

    /// The version directory of an installed asset.
    #[must_use]
    pub fn asset_dir(&self, id: &AssetId) -> Option<PathBuf> {
        let asset = self.asset(id)?;
        Some(self.paths.asset_dir(asset.class, &asset.id, &asset.version))
    }

    /// The path of one installed file, when the asset and the file exist.
    ///
    /// The file must be on disk: a metadata entry whose bytes are gone is not a
    /// usable path, and returning one would fail later, deeper, with a worse
    /// error.
    #[must_use]
    pub fn file_path(&self, id: &AssetId, role: FileRole) -> Option<PathBuf> {
        let asset = self.asset(id)?;
        let file = asset.file(role)?;
        let path = self.paths.installed_file(asset, file);
        path.is_file().then_some(path)
    }

    /// The installed assets of one class.
    fn of_class(&self, class: AssetClass) -> impl Iterator<Item = &InstalledAsset> {
        self.metadata
            .assets
            .iter()
            .filter(move |asset| asset.class == class)
    }

    /// The first installed asset whose file with `role` exists, by asset ID.
    fn first_file<'a>(
        &self,
        assets: impl Iterator<Item = &'a InstalledAsset>,
        role: FileRole,
    ) -> Option<PathBuf> {
        assets
            .filter(|asset| asset.file(role).is_some())
            .find_map(|asset| self.file_path(&asset.id, role))
    }

    /// The ONNX Runtime core library of the installed set
    /// (SPEC-0013-R22, R43).
    ///
    /// One runtime asset per platform is pinned (R43), so this is the single
    /// `Runtime` asset with a `runtime_lib` file. The CPU build is also the
    /// WebGPU provider's runtime: the plugin is an `ExecutionProvider` asset, so
    /// installing or removing it never changes this path (ADR-0053 decision 5).
    #[must_use]
    pub fn runtime_library(&self) -> Option<PathBuf> {
        self.first_file(self.of_class(AssetClass::Runtime), FileRole::RuntimeLib)
    }

    /// The embedding-model directory of the installed set (SPEC-0013-R22).
    ///
    /// The directory is what a Model Manifest v1 load takes, and its
    /// `model.json` is the pin the manifest carries (R1). A record written by
    /// an older build may still nest its files below the asset directory
    /// (older packs placed `model.json` under
    /// `models/<kind>/<name>/<revision>/`), so the manifest directory is the
    /// one that holds the installed `model.json`, never the asset root.
    #[must_use]
    pub fn embedding_model_dir(&self) -> Option<PathBuf> {
        self.model_json_dir(AssetClass::EmbeddingModel)
    }

    /// The reranker pack directory of the installed set, when one is installed.
    ///
    /// Nothing reranks by default (ADR-0027, SPEC-0010-R48): an absent pack is
    /// the delivered default, not an error.
    #[must_use]
    pub fn rerank_model_dir(&self) -> Option<PathBuf> {
        self.model_json_dir(AssetClass::RerankerModel)
    }

    /// The directory holding the installed `model.json` of the first asset of
    /// `class` that has one, when that file is on disk.
    fn model_json_dir(&self, class: AssetClass) -> Option<PathBuf> {
        let asset = self
            .of_class(class)
            .find(|asset| asset.file(FileRole::ModelJson).is_some())?;
        let model_json = self.file_path(&asset.id, FileRole::ModelJson)?;
        model_json.parent().map(Path::to_path_buf)
    }

    /// The CPU OCR pack directory of the installed set, resolved by asset ID
    /// (SPEC-0009-R6, SPEC-0013-R22, ADR-0049).
    ///
    /// Returns `None` when no OCR pack is installed; scanned pages stay
    /// `ImageOnly` until the pack arrives.
    #[must_use]
    pub fn ocr_pack_dir(&self) -> Option<PathBuf> {
        let asset = self.of_class(AssetClass::OcrPack).next()?;
        let dir = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
        dir.is_dir().then_some(dir)
    }

    /// The PDFium library of the installed set, when one is installed
    /// (SPEC-0013-R22).
    ///
    /// PDFium is identified by its asset-ID prefix and its `runtime_lib` role,
    /// so no platform-specific file name is hardcoded here. With no PDFium asset
    /// installed the result is `None`, the engine falls back to the copy the
    /// installer ships beside the binary (R24), and PDF extraction reports its
    /// typed error while lexical search keeps working.
    #[must_use]
    pub fn pdfium_library(&self) -> Option<PathBuf> {
        self.first_file(
            self.metadata
                .assets
                .iter()
                .filter(|asset| asset.id.as_str().starts_with(PDFIUM_ID_PREFIX)),
            FileRole::RuntimeLib,
        )
    }

    /// The WebGPU execution-provider plugin of the installed set, when the
    /// opt-in pack is present (SPEC-0012-R39).
    #[must_use]
    pub fn webgpu_library(&self) -> Option<PathBuf> {
        self.first_file(
            self.metadata.assets.iter().filter(|asset| {
                asset.class == AssetClass::ExecutionProvider
                    && asset.id.as_str().starts_with(WEBGPU_ID_PREFIX)
            }),
            FileRole::RuntimeLib,
        )
    }
}

/// The library file name of an ONNX Runtime core runtime for this platform
/// (SPEC-0013 §4.9).
///
/// Public so packaging, tests, and the resolver can name the file they expect
/// without duplicating the table.
#[must_use]
pub fn onnxruntime_library_name() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}
