//! The versioned asset cache, its metadata, and atomic writes
//! (SPEC-0013-R10, R11).
//!
//! Layout (SPEC-0013 §4.6), all under `<data-dir>/assets/`:
//!
//! ```text
//! manifests/<channel>/<manifest-sha256>/manifest.json[.sig]
//! <class>/<asset-id>/<version>/...        immutable once installed
//! tmp/<class>/<asset-id>/<role>.part      resumable download scratch
//! provisioned.json                        the active set, written atomically
//! provisioning-record.json                the clean-VM record (R30)
//! bundles.json                            imported offline bundles (R13)
//! .provisioning.lock                      one provisioner per data directory
//! ```
//!
//! Cache paths are derived from the manifest's *IDs* (class, asset ID,
//! version), never from a manifest path string, and every joined segment is
//! checked again here even though the manifest parser already refused absolute
//! paths and `..` segments (SPEC-0013-R1, R11).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use seeky_core::{AssetClass, AssetEntry, AssetFile, AssetId, FileRole, sha256_hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ProvisionError;

/// The metadata layout this build writes and reads.
pub(crate) const ASSET_CACHE_FORMAT: u16 = 1;

/// The active-set metadata file name.
pub(crate) const METADATA_FILE: &str = "provisioned.json";
/// The clean-VM provisioning record file name (R30).
pub(crate) const RECORD_FILE: &str = "provisioning-record.json";
/// The imported-bundle index file name (R13).
pub(crate) const BUNDLE_INDEX_FILE: &str = "bundles.json";
/// The note about a refused OCR pack (R49).
const REFUSED_PACK_FILE: &str = "refused-ocr-pack.json";
/// The advisory single-instance lock file name (§5.7).
pub(crate) const LOCK_FILE: &str = ".provisioning.lock";

/// How long a `tmp/` entry may live before it is treated as abandoned.
pub(crate) const TMP_MAX_AGE_SECS: u64 = 24 * 60 * 60;

/// One file of an installed asset, with a path relative to the asset's version
/// directory so the metadata never contains a user or absolute path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledFile {
    /// The file's role in the asset.
    pub role: FileRole,
    /// Path relative to the asset's version directory, POSIX-separated.
    pub rel_path: String,
    /// Declared size in bytes.
    pub bytes: u64,
    /// SHA-256 the file was verified against.
    #[serde(with = "digest_hex")]
    pub sha256: [u8; 32],
}

/// One installed asset of the active set.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledAsset {
    /// The asset ID.
    pub id: AssetId,
    /// The asset class.
    pub class: AssetClass,
    /// The installed version.
    pub version: String,
    /// The asset's files.
    pub files: Vec<InstalledFile>,
    /// When the asset was installed, in Unix seconds.
    pub installed_at_unix_s: u64,
}

impl InstalledAsset {
    /// The asset's total installed bytes.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }

    /// The file with the given role.
    #[must_use]
    pub fn file(&self, role: FileRole) -> Option<&InstalledFile> {
        self.files.iter().find(|file| file.role == role)
    }
}

/// The last known-good set kept for rollback while its files still exist
/// (SPEC-0013 §4.6, R11).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousSet {
    /// The channel the set belongs to.
    pub channel: String,
    /// The manifest that installed it.
    pub manifest_id: String,
    /// SHA-256 of that manifest's bytes.
    #[serde(with = "digest_hex")]
    pub manifest_sha256: [u8; 32],
    /// The set's assets.
    pub assets: Vec<InstalledAsset>,
}

/// The active installed set (`provisioned.json`, SPEC-0013 §4.6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvisionedMetadata {
    /// The metadata layout version.
    pub format: u16,
    /// The channel this set belongs to.
    pub channel: String,
    /// The manifest that installed this set.
    pub manifest_id: String,
    /// SHA-256 of the exact verified manifest bytes.
    #[serde(with = "digest_hex")]
    pub manifest_sha256: [u8; 32],
    /// The installed assets, ordered by asset ID.
    pub assets: Vec<InstalledAsset>,
    /// The previous set, only while its files exist.
    #[serde(default)]
    pub previous: Option<PreviousSet>,
}

impl ProvisionedMetadata {
    /// An empty set for a channel with no manifest yet.
    #[must_use]
    pub fn empty(channel: impl Into<String>) -> Self {
        Self {
            format: ASSET_CACHE_FORMAT,
            channel: channel.into(),
            manifest_id: String::new(),
            manifest_sha256: [0; 32],
            assets: Vec::new(),
            previous: None,
        }
    }

    /// The asset with the given ID.
    #[must_use]
    pub fn asset(&self, id: &AssetId) -> Option<&InstalledAsset> {
        self.assets.iter().find(|asset| &asset.id == id)
    }

    /// Whether an asset of the given class is installed.
    #[must_use]
    pub fn has_class(&self, class: AssetClass) -> bool {
        self.assets.iter().any(|asset| asset.class == class)
    }

    /// The set as the rollback body.
    #[must_use]
    pub fn as_previous(&self) -> PreviousSet {
        PreviousSet {
            channel: self.channel.clone(),
            manifest_id: self.manifest_id.clone(),
            manifest_sha256: self.manifest_sha256,
            assets: self.assets.clone(),
        }
    }

    /// Replace this set's body with `body`, keeping the format version.
    #[must_use]
    pub fn from_previous(body: &PreviousSet) -> Self {
        Self {
            format: ASSET_CACHE_FORMAT,
            channel: body.channel.clone(),
            manifest_id: body.manifest_id.clone(),
            manifest_sha256: body.manifest_sha256,
            assets: body.assets.clone(),
            previous: None,
        }
    }
}

/// One imported offline bundle (R13).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleRecord {
    /// The bundle's `manifest_id`.
    pub bundle_id: String,
    /// SHA-256 of the bundle's manifest bytes.
    #[serde(with = "digest_hex")]
    pub manifest_sha256: [u8; 32],
    /// The assets the bundle installed.
    pub assets: Vec<BundleAssetRef>,
}

/// One asset a bundle provides.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleAssetRef {
    /// The asset ID.
    pub id: AssetId,
    /// The asset class, so removal can derive the cache path.
    pub class: AssetClass,
    /// The asset's version in the bundle.
    pub version: String,
}

/// The imported-bundle index (`bundles.json`).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleIndex {
    /// The index layout version.
    pub format: u16,
    /// The imported bundles, ordered by bundle ID.
    pub bundles: Vec<BundleRecord>,
}

impl BundleIndex {
    /// An empty index.
    #[must_use]
    pub(crate) fn empty() -> Self {
        Self {
            format: ASSET_CACHE_FORMAT,
            bundles: Vec::new(),
        }
    }
}

/// The cache root and the paths derived from it.
#[derive(Clone, Debug)]
pub struct AssetPaths {
    root: PathBuf,
}

impl AssetPaths {
    /// The cache root for a data directory: `<data-dir>/assets`.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            root: data_dir.into().join("assets"),
        }
    }

    /// The cache root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Create the directories every write needs.
    ///
    /// # Errors
    ///
    /// An `Io` error when the layout cannot be created.
    pub(crate) fn ensure_layout(&self) -> Result<(), ProvisionError> {
        for directory in [self.root.clone(), self.tmp_root(), self.manifests_root()] {
            fs::create_dir_all(&directory)
                .map_err(|error| ProvisionError::io("creating the asset cache", &error))?;
        }
        Ok(())
    }

    /// The resumable-download scratch directory.
    #[must_use]
    pub fn tmp_root(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// The verified-manifest cache root.
    #[must_use]
    pub fn manifests_root(&self) -> PathBuf {
        self.root.join("manifests")
    }

    /// A channel's manifest directory.
    #[must_use]
    pub fn manifests_dir(&self, channel: &str) -> PathBuf {
        segment(&self.manifests_root(), channel)
    }

    /// One verified manifest directory, keyed by its digest.
    #[must_use]
    pub fn manifest_dir(&self, channel: &str, sha256: &[u8; 32]) -> PathBuf {
        self.manifests_dir(channel).join(sha256_hex(sha256))
    }

    /// The pointer to the newest cached manifest of a channel.
    #[must_use]
    pub fn manifest_pointer(&self, channel: &str) -> PathBuf {
        self.manifests_dir(channel).join("current")
    }

    /// The active-set metadata file.
    #[must_use]
    pub fn metadata_path(&self) -> PathBuf {
        self.root.join(METADATA_FILE)
    }

    /// The note about a refused OCR pack.
    pub(crate) fn refused_pack_path(&self) -> PathBuf {
        self.root.join(REFUSED_PACK_FILE)
    }

    /// The provisioning record file.
    #[must_use]
    pub fn record_path(&self) -> PathBuf {
        self.root.join(RECORD_FILE)
    }

    /// The imported-bundle index file.
    #[must_use]
    pub fn bundle_index_path(&self) -> PathBuf {
        self.root.join(BUNDLE_INDEX_FILE)
    }

    /// The single-instance lock file.
    #[must_use]
    pub fn lock_path(&self) -> PathBuf {
        self.root.join(LOCK_FILE)
    }

    /// The directory that holds one asset class.
    #[must_use]
    pub fn class_dir(&self, class: AssetClass) -> PathBuf {
        self.root.join(class.as_str())
    }

    /// The immutable version directory of one asset (SPEC-0013-R11).
    ///
    /// Derived from the class, the asset ID, and the version only; a manifest's
    /// file path never influences it. The version appears **once** and is always
    /// the last segment: the shipped manifest IDs are `<kind>/<name>/<version>`,
    /// so the trailing ID segment is replaced by the version instead of being
    /// repeated, and an ID that does not mirror its version is used as-is with
    /// the version appended.
    #[must_use]
    pub fn asset_dir(&self, class: AssetClass, id: &AssetId, version: &str) -> PathBuf {
        let id_text = id.as_str();
        let (parent, last) = id_text
            .rsplit_once('/')
            .map_or(("", id_text), |(parent, last)| (parent, last));
        let stem = if last == version { parent } else { id_text };
        let base = if stem.is_empty() {
            self.class_dir(class)
        } else {
            segment(&self.class_dir(class), stem)
        };
        segment(&base, version)
    }

    /// The scratch file of one file of one asset.
    #[must_use]
    pub fn tmp_file(&self, asset: &AssetEntry, role: FileRole) -> PathBuf {
        let directory = segment(&self.tmp_root(), asset.class.as_str());
        let directory = segment(&directory, asset.id.as_str());
        directory.join(format!("{}.part", role.as_str()))
    }

    /// Where a file of an installed pack is put before its check (R51). Not
    /// [`AssetPaths::tmp_file`]: a download writes on to what it finds there,
    /// and through a hard link that is the installed file.
    pub(crate) fn taken_file(&self, asset: &AssetEntry, role: FileRole) -> PathBuf {
        self.tmp_file(asset, role).with_extension("taken")
    }

    /// The absolute path of one installed file.
    #[must_use]
    pub fn installed_file(&self, asset: &InstalledAsset, file: &InstalledFile) -> PathBuf {
        segment(
            &self.asset_dir(asset.class, &asset.id, &asset.version),
            &file.rel_path,
        )
    }
}

/// Join one POSIX-relative value onto `base`, refusing an escape (R1, R11).
///
/// The manifest parser already rejects absolute paths and `.`/`..` segments;
/// this is the defence in depth that keeps every write inside the cache root
/// even for a value that reached the cache another way (a bundle entry, a
/// reconstructed record).
#[must_use]
pub(crate) fn safe_join(base: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty() {
        return None;
    }
    let mut path = base.to_path_buf();
    for part in relative.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains('\\')
            || part.contains(':')
        {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

/// Join `relative` under `base`, falling back to a digest-named child when the
/// value is not a contained relative path.
fn segment(base: &Path, relative: &str) -> PathBuf {
    safe_join(base, relative).unwrap_or_else(|| {
        // Unreachable for a parsed manifest (SPEC-0013-R1 validates every ID and
        // path). Keeping the write inside the cache root matters more than the
        // name, so a hostile value becomes an opaque digest.
        let digest: [u8; 32] = Sha256::digest(relative.as_bytes()).into();
        base.join(format!("unsafe-{}", &sha256_hex(&digest)[..16]))
    })
}

/// The directory that holds the asset's `model_json` pin, when it has one.
///
/// A model pack ships its files under `models/<kind>/<name>/<revision>/`, and
/// that directory is the model root the loader takes. `None` covers assets
/// without a model (runtime, execution-provider plugin) and a pack whose
/// `model.json` already sits at the asset root.
fn model_root(asset: &AssetEntry) -> Option<&str> {
    let model_json = asset
        .files
        .iter()
        .find(|file| file.role == FileRole::ModelJson)?;
    let (root, _) = model_json.path.rsplit_once('/')?;
    (!root.is_empty()).then_some(root)
}

/// `path` below `root`, only when `root` is a whole leading directory.
///
/// The slash check keeps `models/example` from matching `models/example-old/`.
#[must_use]
pub(crate) fn relative_to_root<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    path.strip_prefix(root)?.strip_prefix('/')
}

/// The model directory recorded for an installed asset, when it has one.
///
/// This is read from the installed record rather than a manifest so a legacy
/// cache can be compacted before a manifest is loaded (SPEC-0013 §4.6).
#[must_use]
pub(crate) fn recorded_model_root(asset: &InstalledAsset) -> Option<&str> {
    let model_json = asset
        .files
        .iter()
        .find(|file| file.role == FileRole::ModelJson)?;
    let (root, _) = model_json.rel_path.rsplit_once('/')?;
    (!root.is_empty()).then_some(root)
}

/// The path of `file` relative to its asset's version directory.
///
/// A model asset is rooted at its `model_json` directory: the version
/// directory already ends in the model revision, so repeating
/// `models/<kind>/<name>/<revision>/` under it is pure duplication
/// (SPEC-0013 §4.6). Files outside the model directory, such as `licenses/`,
/// keep their manifest path and never collide with a model file.
///
/// Other assets keep the previous rule: all files normally share one
/// directory, the longest common leading path is stripped, and an asset whose
/// files live in different directories keeps the differing tails.
#[must_use]
pub(crate) fn relative_file_path(asset: &AssetEntry, file: &AssetFile) -> String {
    if let Some(root) = model_root(asset) {
        return relative_to_root(&file.path, root)
            .unwrap_or(&file.path)
            .to_owned();
    }

    let target: Vec<&str> = file.path.split('/').collect();
    let mut prefix = target.len().saturating_sub(1);
    for other in &asset.files {
        if other.path == file.path {
            continue;
        }
        let other_path: Vec<&str> = other.path.split('/').collect();
        let shared = target
            .iter()
            .zip(other_path.iter())
            .take_while(|(left, right)| left == right)
            .count();
        prefix = prefix.min(shared);
    }
    let relative = target[prefix..].join("/");
    if relative.is_empty() {
        file.role.as_str().to_owned()
    } else {
        relative
    }
}

/// SHA-256 of one file.
///
/// # Errors
///
/// An `Io` error when the file cannot be read.
pub(crate) fn hash_file(path: &Path) -> Result<[u8; 32], ProvisionError> {
    let mut file =
        File::open(path).map_err(|error| ProvisionError::io("reading an asset file", &error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut file, &mut buffer)
            .map_err(|error| ProvisionError::io("reading an asset file", &error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

/// Whether `path` has exactly `bytes` bytes and hashes to `expected`.
#[must_use]
pub(crate) fn file_matches(path: &Path, bytes: u64, expected: &[u8; 32]) -> bool {
    has_size(path, bytes) && matches!(hash_file(path), Ok(digest) if &digest == expected)
}

/// Whether a file of `bytes` bytes is at `path`. Nothing is read.
#[must_use]
pub(crate) fn has_size(path: &Path, bytes: u64) -> bool {
    fs::metadata(path).is_ok_and(|found| found.is_file() && found.len() == bytes)
}

/// Write `bytes` to `path` through a temporary file and a rename (R10).
///
/// The temporary file is flushed before the rename, so a crash either leaves
/// the previous file intact or the complete new one.
pub(crate) fn write_atomic(
    path: &Path,
    bytes: &[u8],
    operation: &'static str,
) -> Result<(), ProvisionError> {
    let parent = path
        .parent()
        .ok_or_else(|| ProvisionError::io_kind(operation, std::io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(parent).map_err(|error| ProvisionError::io(operation, &error))?;
    let temporary = path.with_file_name(format!(
        "{}.tmp",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "metadata".to_owned())
    ));
    {
        let mut file =
            File::create(&temporary).map_err(|error| ProvisionError::io(operation, &error))?;
        file.write_all(bytes)
            .map_err(|error| ProvisionError::io(operation, &error))?;
        file.sync_all()
            .map_err(|error| ProvisionError::io(operation, &error))?;
    }
    fs::rename(&temporary, path).map_err(|error| ProvisionError::io(operation, &error))
}

/// Read the active-set metadata.
///
/// A missing, torn, or unparsable file yields `None` so the caller rebuilds the
/// set from the cache instead of aborting startup (SPEC-0013-R10, §5.3).
#[must_use]
pub(crate) fn read_metadata(paths: &AssetPaths) -> Option<ProvisionedMetadata> {
    let bytes = fs::read(paths.metadata_path()).ok()?;
    let metadata: ProvisionedMetadata = serde_json::from_slice(&bytes).ok()?;
    if metadata.format != ASSET_CACHE_FORMAT {
        return None;
    }
    Some(metadata)
}

/// Write the active-set metadata atomically (SPEC-0013-R10).
pub(crate) fn write_metadata(
    paths: &AssetPaths,
    metadata: &ProvisionedMetadata,
) -> Result<(), ProvisionError> {
    let bytes = serde_json::to_vec(metadata).map_err(|_| {
        ProvisionError::io_kind(
            "encoding the installed set",
            std::io::ErrorKind::InvalidData,
        )
    })?;
    write_atomic(&paths.metadata_path(), &bytes, "writing the installed set")
}

/// Read the imported-bundle index; a torn index yields an empty one.
#[must_use]
pub(crate) fn read_bundle_index(paths: &AssetPaths) -> BundleIndex {
    let Ok(bytes) = fs::read(paths.bundle_index_path()) else {
        return BundleIndex::empty();
    };
    match serde_json::from_slice::<BundleIndex>(&bytes) {
        Ok(index) if index.format == ASSET_CACHE_FORMAT => index,
        _ => BundleIndex::empty(),
    }
}

/// Write the imported-bundle index atomically.
pub(crate) fn write_bundle_index(
    paths: &AssetPaths,
    index: &BundleIndex,
) -> Result<(), ProvisionError> {
    let bytes = serde_json::to_vec(index).map_err(|_| {
        ProvisionError::io_kind("encoding the bundle index", std::io::ErrorKind::InvalidData)
    })?;
    write_atomic(
        &paths.bundle_index_path(),
        &bytes,
        "writing the bundle index",
    )
}

/// Move a verified file into the immutable version directory (SPEC-0013-R10).
///
/// The caller has already hashed the file; this is the rename that makes it
/// visible, and it is the only step that publishes bytes into the cache.
pub(crate) fn install_file(from: &Path, to: &Path) -> Result<(), ProvisionError> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| ProvisionError::io("creating an asset directory", &error))?;
    }
    if to.exists() {
        fs::remove_file(to)
            .map_err(|error| ProvisionError::io("replacing an asset file", &error))?;
    }
    fs::rename(from, to).map_err(|error| ProvisionError::io("installing an asset file", &error))
}

/// Remove empty directories below `root`, deepest first, leaving `root`.
///
/// A directory is only removed when it is empty, so a cache compaction can
/// clean up the parents an older layout left without touching a file.
pub(crate) fn prune_empty_dirs(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let directories: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    for directory in directories {
        prune_empty_dirs(&directory);
        let _ = fs::remove_dir(&directory);
    }
}

/// The new OCR pack that failed its proof, and the version of the app that
/// refused it (SPEC-0013-R49). A file of its own: the readers of
/// `provisioned.json` refuse a field that they do not know.
#[derive(Serialize, Deserialize)]
pub(crate) struct RefusedPack {
    pub(crate) id: AssetId,
    pub(crate) version: String,
    pub(crate) app_version: String,
}

/// The note about a refused pack; one that cannot be read counts as none.
pub(crate) fn read_refused_pack(paths: &AssetPaths) -> Option<RefusedPack> {
    serde_json::from_slice(&fs::read(paths.refused_pack_path()).ok()?).ok()
}

/// Write the note about a refused pack.
pub(crate) fn write_refused_pack(
    paths: &AssetPaths,
    refused: &RefusedPack,
) -> Result<(), ProvisionError> {
    let bytes = serde_json::to_vec(refused).map_err(|_| {
        ProvisionError::io_kind("encoding a refused pack", std::io::ErrorKind::InvalidData)
    })?;
    write_atomic(&paths.refused_pack_path(), &bytes, "writing a refused pack")
}

/// Delete one asset version directory (superseded, or repaired from scratch).
pub(crate) fn remove_asset_version(
    paths: &AssetPaths,
    class: AssetClass,
    id: &AssetId,
    version: &str,
) -> Result<(), ProvisionError> {
    remove_version_directory(paths, class, id, version, false)
}

/// Retire a version that has already been replaced in the installed set.
pub(crate) fn retire_asset_version(
    paths: &AssetPaths,
    class: AssetClass,
    id: &AssetId,
    version: &str,
) -> Result<(), ProvisionError> {
    remove_version_directory(paths, class, id, version, true)
}

fn remove_version_directory(
    paths: &AssetPaths,
    class: AssetClass,
    id: &AssetId,
    version: &str,
    superseded: bool,
) -> Result<(), ProvisionError> {
    let directory = paths.asset_dir(class, id, version);
    match fs::remove_dir_all(&directory) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error)
            if cfg!(windows)
                && superseded
                && matches!(
                    class,
                    AssetClass::ExecutionProvider
                        | AssetClass::OcrPack
                        | AssetClass::EmbeddingModel
                )
                && matches!(error.raw_os_error(), Some(5 | 32)) =>
        {
            // Windows can hold a loaded DLL for the lifetime of the process,
            // and a file of a model while a program reads it (R49). The
            // replacement was already verified and committed at this point.
            tracing::debug!(
                class = class.as_str(),
                "a superseded asset could not be deleted"
            );
            Ok(())
        }
        Err(error) => Err(ProvisionError::io("removing a superseded asset", &error)),
    }
}

/// Delete a scratch file, ignoring an absent one.
pub(crate) fn remove_file_quietly(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Remove scratch entries older than [`TMP_MAX_AGE_SECS`] (§5.3).
///
/// Cancellation leaves a partial file for resume, so age is the only signal
/// that an entry is abandoned.
pub(crate) fn prune_stale_tmp(paths: &AssetPaths, now_unix_s: u64) {
    prune_dir_at(&paths.tmp_root(), now_unix_s, 6);
}

fn prune_dir_at(directory: &Path, now_unix_s: u64, depth: u8) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            if depth > 0 {
                prune_dir_at(&entry.path(), now_unix_s, depth - 1);
            }
            let empty = fs::read_dir(entry.path())
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if empty {
                let _ = fs::remove_dir(entry.path());
            }
            continue;
        }
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or(now_unix_s);
        if now_unix_s.saturating_sub(modified) >= TMP_MAX_AGE_SECS {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The digest of one asset: SHA-256 over its files' digests in manifest order.
///
/// The manifest has no per-asset digest of its own; this is the stable value
/// `AssetVerified` and the provisioning record carry (SPEC-0013 §4.5, R30).
#[must_use]
pub(crate) fn asset_digest(asset: &AssetEntry) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for file in &asset.files {
        hasher.update(file.sha256);
    }
    hasher.finalize().into()
}

mod digest_hex {
    use seeky_core::{sha256_from_hex, sha256_hex};
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&sha256_hex(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
        let text = String::deserialize(deserializer)?;
        sha256_from_hex(&text)
            .ok_or_else(|| D::Error::custom("digest must be 64 lowercase hexadecimal characters"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{asset, file, model_files};
    use seeky_core::{AssetClass, CpuIsaLevel, PlatformArch, PlatformOs, sha256_hex};
    use std::io::Read;

    // SPEC-0013-R11: the cache path comes from IDs, never from manifest paths,
    // and the version appears once.
    #[test]
    fn cache_path_is_derived_from_ids_not_manifest_strings() {
        let paths = AssetPaths::new("data");
        let id = AssetId("embed/example-multilingual/2026.12".to_owned());
        let directory = paths.asset_dir(AssetClass::EmbeddingModel, &id, "2026.12");
        // The shipped asset IDs are `<kind>/<name>/<version>`, so the ID already
        // carries the version and the path must not repeat it.
        assert_eq!(
            directory,
            PathBuf::from("data")
                .join("assets")
                .join("embedding-model")
                .join("embed")
                .join("example-multilingual")
                .join("2026.12")
        );
        assert!(!directory.to_string_lossy().ends_with("2026.12\\2026.12"));

        // An ID that does not end with its version keeps the version segment.
        let runtime = AssetId("runtimes/onnxruntime".to_owned());
        assert_eq!(
            paths.asset_dir(AssetClass::Runtime, &runtime, "1.22.0"),
            PathBuf::from("data")
                .join("assets")
                .join("runtime")
                .join("runtimes")
                .join("onnxruntime")
                .join("1.22.0")
        );

        // The version is part of the path either way, and version directories of
        // one asset never collapse into each other.
        let newer = paths.asset_dir(AssetClass::EmbeddingModel, &id, "2027.01");
        assert_ne!(directory, newer);
        assert!(newer.ends_with(Path::new("2027.01")));

        // Two manifests that name different source paths for one ID and version
        // install into the same directory.
        let first = asset(
            "embed/example-multilingual/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            model_files("models/embedding/example/2026.12", 10, 0x22),
        );
        let mut second = first.clone();
        second.files = model_files("elsewhere/other/2026.12", 10, 0x22);
        assert_eq!(
            paths.asset_dir(first.class, &first.id, &first.version),
            paths.asset_dir(second.class, &second.id, &second.version)
        );

        // An absolute or traversal value never escapes the cache root.
        let hostile = AssetId("../../escape".to_owned());
        let escaped = paths.asset_dir(AssetClass::Runtime, &hostile, "1");
        assert!(escaped.starts_with(paths.class_dir(AssetClass::Runtime)));
        assert!(!escaped.to_string_lossy().contains(".."));
        assert!(safe_join(Path::new("root"), "../outside").is_none());
        assert!(safe_join(Path::new("root"), "a//b").is_none());
        assert!(safe_join(Path::new("root"), "a\\b").is_none());
        assert!(safe_join(Path::new("root"), "C:/a").is_none());
    }

    // SPEC-0013-R10: a torn metadata file is ignored, not fatal.
    #[test]
    fn torn_provisioned_json_is_rebuilt_from_cache() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");

        assert!(read_metadata(&paths).is_none(), "missing metadata is empty");
        fs::write(paths.metadata_path(), b"{\"format\": 1, \"chan").expect("write torn file");
        assert!(read_metadata(&paths).is_none(), "torn metadata is ignored");
        fs::write(paths.metadata_path(), b"{\"format\": 99}").expect("write future format");
        assert!(read_metadata(&paths).is_none(), "unknown format is ignored");

        let metadata = ProvisionedMetadata::empty("stable");
        write_metadata(&paths, &metadata).expect("write metadata");
        assert_eq!(read_metadata(&paths), Some(metadata));
        // No stray temporary file remains.
        let leftovers: Vec<_> = fs::read_dir(paths.root())
            .expect("read root")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    // SPEC-0013-R11: metadata roundtrips with a rollback body and no paths.
    #[test]
    fn metadata_roundtrips_with_a_previous_set() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");

        let installed = InstalledAsset {
            id: AssetId("runtime/onnxruntime/1.22.0".to_owned()),
            class: AssetClass::Runtime,
            version: "1.22.0".to_owned(),
            files: vec![InstalledFile {
                role: FileRole::RuntimeLib,
                rel_path: "onnxruntime.dll".to_owned(),
                bytes: 4,
                sha256: [0x11; 32],
            }],
            installed_at_unix_s: 1_764_547_200,
        };
        let metadata = ProvisionedMetadata {
            format: ASSET_CACHE_FORMAT,
            channel: "stable".to_owned(),
            manifest_id: "stable-2026.12.01".to_owned(),
            manifest_sha256: [0xab; 32],
            assets: vec![installed.clone()],
            previous: Some(PreviousSet {
                channel: "stable".to_owned(),
                manifest_id: "stable-2026.11.01".to_owned(),
                manifest_sha256: [0xcd; 32],
                assets: vec![installed],
            }),
        };
        write_metadata(&paths, &metadata).expect("write metadata");
        let text = fs::read_to_string(paths.metadata_path()).expect("read metadata");
        assert!(text.contains(&sha256_hex(&[0xab; 32])));
        assert!(!text.contains("C:\\"));
        assert!(!text.contains("data/assets"));
        let read = read_metadata(&paths).expect("metadata parses");
        assert_eq!(read, metadata);
        let previous = read.as_previous();
        assert_eq!(previous.manifest_id, "stable-2026.12.01");
        assert_eq!(
            ProvisionedMetadata::from_previous(&previous).assets,
            read.assets
        );
    }

    // SPEC-0013-R10: a rename publishes a file, and a missing parent is created.
    #[test]
    fn install_file_creates_the_version_directory() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let source = paths.tmp_root().join("payload.part");
        fs::write(&source, b"payload").expect("write source");

        let installed = InstalledAsset {
            id: AssetId("runtime/onnxruntime/1.22.0".to_owned()),
            class: AssetClass::Runtime,
            version: "1.22.0".to_owned(),
            files: vec![],
            installed_at_unix_s: 0,
        };
        let destination = paths
            .asset_dir(installed.class, &installed.id, &installed.version)
            .join("onnxruntime.dll");
        install_file(&source, &destination).expect("install");

        let mut contents = Vec::new();
        File::open(&destination)
            .expect("open installed")
            .read_to_end(&mut contents)
            .expect("read installed");
        assert_eq!(contents, b"payload");
        assert!(!source.exists(), "the scratch file moved");
        assert!(!file_matches(&destination, 7, &[0x00; 32]));
        assert!(file_matches(
            &destination,
            7,
            &hash_file(&destination).expect("hash")
        ));
    }

    // SPEC-0013 §4.6: the file path is relative to the version directory.
    #[test]
    fn relative_file_path_strips_the_shared_directory() {
        let model = asset(
            "embed/example/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            Some(CpuIsaLevel::Avx2),
            model_files("models/embedding/example/2026.12", 10, 0x22),
        );
        for file in &model.files {
            let relative = relative_file_path(&model, file);
            assert!(!relative.contains('/'), "{relative} should be a bare name");
            assert!(relative.ends_with(file.path.rsplit('/').next().expect("last segment")));
        }

        // Files in different directories keep their differing tails.
        let mut spread = model.clone();
        spread.files = vec![
            file(FileRole::License, "licenses/a/LICENSE.txt", 4, 1),
            file(FileRole::Notice, "notices/a/NOTICE.txt", 4, 2),
        ];
        assert_eq!(
            relative_file_path(&spread, &spread.files[0]),
            "licenses/a/LICENSE.txt"
        );
    }

    // Regression: the shipped model packs also carry `licenses/` files outside
    // the model directory. The old common-prefix rule saw two roots, stripped
    // nothing, and repeated `models/<kind>/<name>/<revision>/` under the
    // version directory. The model directory is the version directory.
    #[test]
    fn model_assets_do_not_repeat_the_model_directory() {
        let mut model = asset(
            "embed/example/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            model_files("models/embedding/example/2026.12", 10, 0x22),
        );
        model.files.push(file(
            FileRole::License,
            "licenses/example/LICENSE.txt",
            4,
            0x33,
        ));

        let relative = |role: FileRole| {
            let file = model
                .files
                .iter()
                .find(|file| file.role == role)
                .expect("role present");
            relative_file_path(&model, file)
        };
        assert_eq!(relative(FileRole::ModelJson), "model.json");
        assert_eq!(relative(FileRole::Onnx), "text_int8.onnx");
        assert_eq!(
            relative(FileRole::License),
            "licenses/example/LICENSE.txt",
            "a file outside the model directory keeps its path"
        );

        let directory = AssetPaths::new("data").asset_dir(model.class, &model.id, &model.version);
        assert_eq!(
            directory.join(relative(FileRole::ModelJson)),
            PathBuf::from("data")
                .join("assets")
                .join("embedding-model")
                .join("embed")
                .join("example")
                .join("2026.12")
                .join("model.json")
        );
    }

    #[test]
    fn stale_tmp_entries_are_pruned_by_age() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let stale = paths.tmp_root().join("stale.part");
        fs::write(&stale, b"x").expect("write stale");
        let now = crate::transport::Clock::now_unix_s(&crate::transport::SystemClock);
        prune_stale_tmp(&paths, now);
        assert!(stale.exists(), "a fresh file is kept");
        prune_stale_tmp(&paths, now + TMP_MAX_AGE_SECS + 60);
        assert!(!stale.exists(), "an abandoned file is removed");

        // Three-segment asset id (`embed/bekko-a8m/2026.12`) nests 4 levels
        // under `tmp_root`; pruning must descend deep enough to remove it.
        let nested = paths
            .tmp_root()
            .join("embedding-model")
            .join("embed")
            .join("bekko-a8m")
            .join("2026.12")
            .join("onnx.part");
        fs::create_dir_all(nested.parent().expect("parent")).expect("mkdir");
        fs::write(&nested, b"partial").expect("write nested");
        prune_stale_tmp(&paths, now + TMP_MAX_AGE_SECS + 60);
        assert!(!nested.exists(), "deeply nested stale .part must be pruned");
    }

    #[test]
    fn asset_digest_is_stable_over_the_files() {
        let mut model = asset(
            "embed/example/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            model_files("models/embedding/example/2026.12", 10, 0x22),
        );
        for (index, file) in model.files.iter_mut().enumerate() {
            file.sha256 = [index as u8; 32];
        }
        let first = asset_digest(&model);
        assert_eq!(asset_digest(&model), first, "the digest is stable");
        let mut reordered = model.clone();
        reordered.files.reverse();
        assert_ne!(asset_digest(&model), asset_digest(&reordered));
    }
}
