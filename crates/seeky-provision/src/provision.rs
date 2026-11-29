//! The provisioner: planning, resumable download, atomic install, the versioned
//! cache, repair, offline bundles, capabilities, and the clean-VM record
//! (SPEC-0013 §4.3, R8-R19, R21, R29, R30).
//!
//! The verification order is fixed (SPEC-0013 §5.2): `signing_key_id` → the
//! signature over the exact bytes → schema → platform → asset hash → the
//! `model.json` pin (which is just another hash) → parity at load. Nothing is
//! planned, downloaded, or activated before the signature verifies, and every
//! write is either a rename from `tmp/` or a rename of a complete metadata file.

#[cfg(test)]
use std::collections::VecDeque;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use seeky_core::{
    AssetClass, AssetEntry, AssetId, CapabilityFailure, CapabilityKind, CapabilityState,
    DependencyLicense, FileRole, ProvisionCapabilities, ThirdPartyNotices, sha256_from_hex,
    sha256_hex,
};
use sha2::{Digest, Sha256};

use crate::ProvisionError;
use crate::bundle::{self, BundleEntry};
use crate::cache::{
    self, ASSET_CACHE_FORMAT, AssetPaths, BundleAssetRef, BundleIndex, BundleRecord,
    InstalledAsset, InstalledFile, PreviousSet, ProvisionedMetadata, asset_digest, file_matches,
    relative_file_path, remove_asset_version,
};
use crate::capability::{
    SemanticParity, capability_for_class, derive_capabilities, publish_transitions,
};
use crate::download::DownloadContext;
use crate::events::{ProvisionEvent, ProvisionEventSink};
use crate::licensing::LicenseGate;
use crate::notices::{self, NoticesError};
use crate::selection::{SkippedAsset, TargetProfile, select_assets};
use crate::signature::{VerifiedManifest, Verifier};
use crate::transport::{
    Clock, GetRequest, HttpTransport, Jitter, RetryPolicy, Sleeper, SystemJitter, ThreadSleeper,
};

/// The largest manifest this client reads.
const MANIFEST_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// The largest signature file this client reads.
const SIGNATURE_MAX_BYTES: u64 = 4 * 1024;
/// An instance lock older than this is treated as abandoned (§5.7).
const LOCK_MAX_AGE_SECS: u64 = 24 * 60 * 60;

/// Configuration for one provisioner (SPEC-0013 §4.3, §4.8).
#[derive(Clone, Debug)]
pub struct ProvisionConfig {
    /// The app data directory; the cache lives in `assets/` below it.
    pub data_dir: PathBuf,
    /// `SEEKY_ASSET_BASE_URL`: the bucket or a development override.
    pub base_url: String,
    /// The running application version, compared with `minimum_app_version`.
    pub app_version: String,
    /// The channel (`stable` unless configured otherwise).
    pub channel: String,
    /// The development signature override, debug builds only (SPEC-0013-R3).
    pub allow_dev_unsigned: bool,
    /// The explicit review flag for a `review_required` licence (SPEC-0013-R25).
    ///
    /// This is the same gate SPEC-0005's
    /// `SessionConfig.allow_review_required_license` and the publisher's
    /// `--allow-review-required` use: without it, a `review_required` asset is
    /// refused; a forbidden licence is refused either way.
    pub allow_review_required_license: bool,
    /// The tuning keys WP-6.2 owns (SPEC-0013 §4.8).
    pub tuning: ProvisionTuning,
}

impl ProvisionConfig {
    /// A configuration with the defaults of SPEC-0013 §4.8.
    #[must_use]
    pub fn new(
        data_dir: impl Into<PathBuf>,
        base_url: impl Into<String>,
        app_version: impl Into<String>,
        channel: impl Into<String>,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            base_url: base_url.into(),
            app_version: app_version.into(),
            channel: channel.into(),
            allow_dev_unsigned: false,
            allow_review_required_license: false,
            tuning: ProvisionTuning::default(),
        }
    }
}

/// The provisioning tuning keys WP-6.2 owns (SPEC-0013 §4.8).
#[derive(Clone, Copy, Debug)]
pub struct ProvisionTuning {
    /// Parallel asset downloads (`provisioning.max_concurrency`, default 3).
    pub max_concurrency: usize,
    /// Attempts and backoff per file (`provisioning.retry_limit`, §4.8).
    pub retry: RetryPolicy,
    /// Slack kept free beyond the downloaded bytes (default 64 MiB).
    pub free_space_margin_bytes: u64,
    /// Re-hash the active set on load (`provisioning.verify_on_load`).
    pub verify_on_load: bool,
}

impl Default for ProvisionTuning {
    fn default() -> Self {
        Self {
            max_concurrency: 3,
            retry: RetryPolicy::default(),
            free_space_margin_bytes: 64 * 1024 * 1024,
            verify_on_load: true,
        }
    }
}

/// The free-space probe, so a test can simulate a full disk (SPEC-0013-R14).
pub trait FreeSpaceProbe: Send + Sync {
    /// Bytes available for `data_dir`.
    ///
    /// # Errors
    ///
    /// `Io` when the volume cannot be queried.
    fn available_bytes(&self, data_dir: &Path) -> Result<u64, ProvisionError>;
}

/// The production probe.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fs4FreeSpaceProbe;

impl FreeSpaceProbe for Fs4FreeSpaceProbe {
    fn available_bytes(&self, data_dir: &Path) -> Result<u64, ProvisionError> {
        fs4::available_space(data_dir)
            .map_err(|error| ProvisionError::io("checking free space", &error))
    }
}

/// Which installed asset versions a live index generation still needs
/// (SPEC-0013-R11: a superseded version is removed only when nothing references
/// it).
pub trait AssetRetention: Send + Sync {
    /// Whether a live index generation references this asset version.
    fn is_live(&self, asset: &AssetId, version: &str) -> bool;
}

/// A retention policy that references nothing; the default until the engine
/// composes one.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRetention;

impl AssetRetention for NoRetention {
    fn is_live(&self, _asset: &AssetId, _version: &str) -> bool {
        false
    }
}

/// The work one provisioning run has to do (SPEC-0013 §4.3).
#[derive(Clone, Debug, PartialEq)]
pub struct ProvisionPlan {
    /// The manifest this plan was made from.
    pub manifest_id: String,
    /// SHA-256 of that manifest's exact bytes.
    pub manifest_sha256: [u8; 32],
    /// Assets that need at least one file.
    pub to_download: Vec<AssetEntry>,
    /// Assets that are already installed and hash-valid.
    pub already_valid: Vec<AssetEntry>,
    /// Assets that do not match this machine (SPEC-0013-R7).
    pub skipped: Vec<SkippedAsset>,
    /// Bytes still to fetch, excluding the free-space margin.
    pub required_bytes: u64,
}

impl ProvisionPlan {
    /// Whether there is nothing to download.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.to_download.is_empty()
    }
}

/// What one provisioning run did (SPEC-0013 §4.3).
#[derive(Clone, Debug, PartialEq)]
pub struct ProvisionOutcome {
    /// The assets this run installed or refreshed.
    pub installed: Vec<AssetId>,
    /// The verified digest of each installed asset.
    pub verified_sha256: Vec<(AssetId, [u8; 32])>,
    /// Bytes fetched from the source.
    pub bytes_downloaded: u64,
    /// Wall-clock milliseconds the run took.
    pub elapsed_ms: u64,
    /// The capability set afterwards.
    pub capabilities: ProvisionCapabilities,
}

/// The result for one asset of a repair run (SPEC-0013-R12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetRepair {
    /// Every file hashed correctly; nothing was fetched.
    Valid,
    /// Missing or corrupt files were re-downloaded.
    Repaired {
        /// How many files were replaced.
        files: usize,
        /// How many bytes were fetched.
        bytes: u64,
    },
    /// The asset could not be repaired from the manifest.
    Failed {
        /// Why the repair could not finish.
        reason: CapabilityFailure,
    },
}

/// What one repair run did (SPEC-0013-R12).
#[derive(Clone, Debug, PartialEq)]
pub struct RepairOutcome {
    /// Per-asset outcomes, ordered by asset ID.
    pub assets: Vec<(AssetId, AssetRepair)>,
    /// Bytes fetched during the repair.
    pub bytes_downloaded: u64,
    /// The asset the user can repair again, when one still needs it (R21).
    pub offer: Option<RepairOffer>,
    /// The capability set afterwards.
    pub capabilities: ProvisionCapabilities,
}

/// An offer to repair one asset, naming the asset ID and never a path
/// (SPEC-0013-R21).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepairOffer {
    /// The asset to repair.
    pub asset: AssetId,
    /// Why it needs repair.
    pub failure: CapabilityFailure,
}

/// The identity of an imported offline bundle: its manifest ID (§4.7).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BundleId(pub String);

impl BundleId {
    /// The identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for BundleId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What one bundle import did (SPEC-0013-R13).
#[derive(Clone, Debug, PartialEq)]
pub struct BundleOutcome {
    /// The bundle's identity.
    pub bundle: BundleId,
    /// The assets the bundle installed.
    pub installed: Vec<AssetId>,
    /// Bytes taken from the bundle.
    pub bytes_installed: u64,
    /// The capability set afterwards.
    pub capabilities: ProvisionCapabilities,
}

/// The active installed set as the engine sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledSet {
    /// The channel.
    pub channel: String,
    /// The manifest that installed the set.
    pub manifest_id: String,
    /// SHA-256 of that manifest's bytes.
    pub manifest_sha256: [u8; 32],
    /// The assets, ordered by asset ID.
    pub assets: Vec<InstalledAsset>,
    /// The rollback set, while its files exist.
    pub previous: Option<PreviousSet>,
}

impl InstalledSet {
    /// Whether no asset is installed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    /// The installed asset with the given ID.
    #[must_use]
    pub fn asset(&self, id: &AssetId) -> Option<&InstalledAsset> {
        self.assets.iter().find(|asset| &asset.id == id)
    }

    /// Whether an asset of the given class is installed.
    #[must_use]
    pub fn has_class(&self, class: AssetClass) -> bool {
        self.assets.iter().any(|asset| asset.class == class)
    }
}

/// One stage's timing, for the provisioning record (SPEC-0013-R30).
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageTiming {
    /// The stage name.
    pub stage: String,
    /// Milliseconds the stage took.
    pub elapsed_ms: u64,
}

/// The machine-readable provisioning record (SPEC-0013-R30).
///
/// It names the manifest, the channel, the installed assets and their digests,
/// the capability states, and the stage timings. It contains no document
/// content, user path, host name, or account data.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvisioningRecord {
    /// The record layout version.
    pub format: u16,
    /// The active channel.
    pub channel: String,
    /// The active manifest ID.
    pub manifest_id: String,
    /// SHA-256 of the manifest's bytes.
    pub manifest_sha256: String,
    /// The installed assets.
    pub assets: Vec<RecordAsset>,
    /// The capability states.
    pub capabilities: Vec<RecordCapability>,
    /// Per-stage timings.
    pub stages: Vec<StageTiming>,
    /// When the record was written, in Unix seconds.
    pub generated_at_unix_s: u64,
    /// The development signature override, when one was in force.
    pub dev_override: bool,
}

/// One asset in the provisioning record.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordAsset {
    /// The asset ID.
    pub id: String,
    /// The asset class.
    pub class: String,
    /// The installed version.
    pub version: String,
    /// The asset's digest.
    pub sha256: String,
    /// The asset's installed bytes.
    pub bytes: u64,
}

/// One capability in the provisioning record.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordCapability {
    /// The capability name.
    pub kind: String,
    /// Its state.
    pub state: String,
    /// The failure kind, when it failed.
    pub failure: Option<String>,
}

/// The provisioner (SPEC-0013 §4.3).
pub struct Provisioner {
    config: ProvisionConfig,
    paths: AssetPaths,
    transport: Arc<dyn HttpTransport>,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    jitter: Arc<dyn Jitter>,
    verifier: Verifier,
    sink: Arc<dyn ProvisionEventSink>,
    free_space: Arc<dyn FreeSpaceProbe>,
    retention: Arc<dyn AssetRetention>,
    state: Mutex<State>,
}

struct State {
    metadata: ProvisionedMetadata,
    capabilities: ProvisionCapabilities,
    manifest: Option<VerifiedManifest>,
    parity: SemanticParity,
    dev_override: bool,
    stages: Vec<StageTiming>,
    bundles: BundleIndex,
    #[cfg(test)]
    crash_points: VecDeque<CrashPoint>,
}

/// The crash points the fault-injection tests arm (SPEC-0013 §6.1).
///
/// The production build has the enum and a no-op hook only; there is no queue,
/// no setter, and no way to reach them from outside this crate's tests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CrashPoint {
    AfterDownload,
    AfterVerify,
    BeforeRename,
    AfterRename,
    BeforeMetadataWrite,
    DuringMetadataWrite,
}

impl Provisioner {
    /// Open a provisioner over a data directory.
    ///
    /// Reading the metadata never fails: a torn or unparsable file leaves the
    /// active set empty and the caller rebuilds it from the cache
    /// (SPEC-0013-R10, §5.3).
    ///
    /// # Errors
    ///
    /// `Io` when the cache layout cannot be created.
    pub fn open(
        config: ProvisionConfig,
        transport: Arc<dyn HttpTransport>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ProvisionError> {
        let paths = AssetPaths::new(&config.data_dir);
        paths.ensure_layout()?;
        cache::prune_stale_tmp(&paths, clock.now_unix_s());
        let metadata = cache::read_metadata(&paths)
            .unwrap_or_else(|| ProvisionedMetadata::empty(config.channel.clone()));
        let capabilities = derive_capabilities(&metadata, &SemanticParity::NotRun);
        let bundles = cache::read_bundle_index(&paths);
        let (verifier, dev_override) = build_verifier(&config);
        Ok(Self {
            paths,
            transport,
            clock,
            sleeper: Arc::new(ThreadSleeper),
            jitter: Arc::new(SystemJitter::default()),
            verifier,
            sink: Arc::new(()),
            free_space: Arc::new(Fs4FreeSpaceProbe),
            retention: Arc::new(NoRetention),
            state: Mutex::new(State {
                metadata,
                capabilities,
                manifest: None,
                parity: SemanticParity::NotRun,
                dev_override,
                stages: Vec::new(),
                bundles,
                #[cfg(test)]
                crash_points: VecDeque::new(),
            }),
            config,
        })
    }

    /// Replace the event sink used by calls outside [`Provisioner::apply`].
    #[must_use]
    pub fn with_sink(mut self, sink: Arc<dyn ProvisionEventSink>) -> Self {
        self.sink = sink;
        self
    }

    /// Replace the free-space probe.
    #[must_use]
    pub fn with_free_space_probe(mut self, probe: Arc<dyn FreeSpaceProbe>) -> Self {
        self.free_space = probe;
        self
    }

    /// Replace the retention policy.
    #[must_use]
    pub fn with_retention(mut self, retention: Arc<dyn AssetRetention>) -> Self {
        self.retention = retention;
        self
    }

    /// Replace the sleeper (tests never wait).
    #[must_use]
    pub fn with_sleeper(mut self, sleeper: Arc<dyn Sleeper>) -> Self {
        self.sleeper = sleeper;
        self
    }

    /// Replace the jitter source.
    #[must_use]
    pub fn with_jitter(mut self, jitter: Arc<dyn Jitter>) -> Self {
        self.jitter = jitter;
        self
    }

    /// Replace the manifest verifier (tests use their own key set).
    #[must_use]
    pub fn with_verifier(mut self, verifier: Verifier) -> Self {
        self.verifier = verifier;
        self
    }

    /// The configuration this provisioner runs with.
    #[must_use]
    pub fn config(&self) -> &ProvisionConfig {
        &self.config
    }

    /// The ADR-0022 licence gate this configuration expresses
    /// (SPEC-0013-R25).
    #[must_use]
    pub fn license_gate(&self) -> LicenseGate {
        LicenseGate {
            allow_review_required: self.config.allow_review_required_license,
        }
    }

    /// The deterministic third-party notices document for the active set
    /// (SPEC-0013-R26).
    ///
    /// Covers every asset the installed set names (looked up in the verified
    /// manifest) and every dependency in `dependencies`. The shell renders it;
    /// the notices *view* is SPEC-0014 / WP-7.6's screen.
    ///
    /// # Errors
    ///
    /// [`NoticesError::NoVerifiedManifest`] when no manifest was loaded yet,
    /// [`NoticesError::UncataloguedAsset`] when the cache holds an asset the
    /// manifest does not describe, and [`NoticesError::Violation`] when an
    /// entry fails the ADR-0022 gate (a forbidden licence, a missing licence,
    /// or a `review_required` entry without
    /// [`LicenseGate::allow_review_required`]).
    pub fn notices(
        &self,
        dependencies: &[DependencyLicense],
        gate: LicenseGate,
    ) -> Result<ThirdPartyNotices, NoticesError> {
        let manifest = self.manifest().ok_or(NoticesError::NoVerifiedManifest)?;
        let installed = self.installed_set();
        // Every installed asset must be covered, so an asset the manifest does
        // not describe is an inconsistency, not an omission.
        for asset in &installed.assets {
            if !manifest
                .manifest()
                .assets
                .iter()
                .any(|candidate| candidate.id == asset.id)
            {
                return Err(NoticesError::UncataloguedAsset {
                    asset: asset.id.clone(),
                });
            }
        }
        let assets: Vec<AssetEntry> = manifest
            .manifest()
            .assets
            .iter()
            .filter(|asset| installed.asset(&asset.id).is_some())
            .cloned()
            .collect();
        notices::build_notices(
            &manifest.manifest().manifest_id,
            &assets,
            dependencies,
            gate,
        )
        .map_err(NoticesError::from)
    }

    /// The cache layout.
    #[must_use]
    pub fn paths(&self) -> &AssetPaths {
        &self.paths
    }

    /// The current capability set (SPEC-0013-R18).
    #[must_use]
    pub fn capabilities(&self) -> ProvisionCapabilities {
        self.state().capabilities.clone()
    }

    /// The active installed set.
    #[must_use]
    pub fn installed_set(&self) -> InstalledSet {
        let state = self.state();
        InstalledSet {
            channel: state.metadata.channel.clone(),
            manifest_id: state.metadata.manifest_id.clone(),
            manifest_sha256: state.metadata.manifest_sha256,
            assets: state.metadata.assets.clone(),
            previous: state.metadata.previous.clone(),
        }
    }

    /// The absolute directory of an installed asset, derived from its IDs.
    #[must_use]
    pub fn asset_path(&self, id: &AssetId) -> Option<PathBuf> {
        let state = self.state();
        let asset = state.metadata.asset(id)?;
        Some(self.paths.asset_dir(asset.class, &asset.id, &asset.version))
    }

    /// The absolute path of one installed file.
    #[must_use]
    pub fn file_path(&self, id: &AssetId, role: FileRole) -> Option<PathBuf> {
        let state = self.state();
        let asset = state.metadata.asset(id)?;
        let file = asset.file(role)?;
        Some(self.paths.installed_file(asset, file))
    }

    /// Where the provisioning record is written.
    #[must_use]
    pub fn record_path(&self) -> PathBuf {
        self.paths.record_path()
    }

    /// Load the channel manifest from the cache, or fetch and verify it.
    ///
    /// The signature is checked over the exact bytes before anything else from
    /// the document is read (SPEC-0013-R2); when the source is unreachable or
    /// fails, the cached manifest keeps the installation working
    /// (`ManifestUnavailable`, §5.6).
    ///
    /// # Errors
    ///
    /// `SignatureRejected` for a bad signature, `ManifestInvalid` for a bad
    /// document, `VersionMismatch` for a manifest for a newer app, and
    /// `ManifestUnavailable`/`Offline` when no manifest can be obtained.
    pub fn load_cached_or_fetch_manifest(&self) -> Result<VerifiedManifest, ProvisionError> {
        let cached = self.read_cached_manifest();
        let etag = self.read_etag();
        let manifest_url = crate::download::asset_url(&self.config.base_url, "manifest.json");

        let mut from_cache = false;
        let (bytes, signature) = match self
            .transport
            .get(&manifest_url, GetRequest::conditional(etag.clone()))
        {
            Ok(response) if response.status == 304 => {
                let Some((cached_bytes, cached_signature, _)) = cached.clone() else {
                    return Err(ProvisionError::ManifestUnavailable {
                        asset: None,
                        status: Some(304),
                    });
                };
                from_cache = true;
                (cached_bytes, cached_signature)
            }
            Ok(response) if response.status == 200 => {
                let bytes = read_limited(response.body, MANIFEST_MAX_BYTES, None)?;
                let signature_url =
                    crate::download::asset_url(&self.config.base_url, "manifest.json.sig");
                let signature = match self.transport.get(&signature_url, GetRequest::whole()) {
                    Ok(response) if response.status == 200 => {
                        read_limited(response.body, SIGNATURE_MAX_BYTES, None)?
                    }
                    Ok(response) => {
                        return Err(ProvisionError::ManifestUnavailable {
                            asset: None,
                            status: Some(response.status),
                        });
                    }
                    Err(error) => {
                        return Err(RetryPolicy::transport_error(error, None));
                    }
                };
                (bytes, signature)
            }
            Ok(response) => {
                let Some((cached_bytes, cached_signature, _)) = cached.clone() else {
                    return Err(ProvisionError::ManifestUnavailable {
                        asset: None,
                        status: Some(response.status),
                    });
                };
                from_cache = true;
                (cached_bytes, cached_signature)
            }
            Err(error) => {
                let Some((cached_bytes, cached_signature, _)) = cached.clone() else {
                    return Err(RetryPolicy::transport_error(error, None));
                };
                from_cache = true;
                (cached_bytes, cached_signature)
            }
        };

        // Signature first, then schema and compatibility (SPEC-0013 §5.2).
        let verified = self
            .verifier
            .load_manifest(&bytes, &signature, &self.config.app_version)?;
        self.store_manifest(&verified, &bytes, &signature, etag.as_deref())?;

        let dev_override = verified.dev_override_record().is_some();
        {
            let mut state = self.state();
            state.manifest = Some(verified.clone());
            state.dev_override = dev_override;
        }
        self.sink.send(ProvisionEvent::ManifestFetched {
            manifest_id: verified.manifest().manifest_id.clone(),
            digest: verified.sha256(),
            from_cache,
        });
        Ok(verified)
    }

    /// The verified manifest this provisioner last loaded, if any.
    #[must_use]
    pub fn manifest(&self) -> Option<VerifiedManifest> {
        self.state().manifest.clone()
    }

    /// Refuse the first asset the ADR-0022 licence gate rejects
    /// (SPEC-0013-R25).
    fn check_licences<'a>(
        &self,
        assets: impl IntoIterator<Item = &'a AssetEntry>,
    ) -> Result<(), ProvisionError> {
        let gate = self.license_gate();
        for asset in assets {
            gate.check_asset(asset)
                .map_err(|reason| ProvisionError::LicenseRefused {
                    asset: asset.id.clone(),
                    reason,
                })?;
        }
        Ok(())
    }

    /// Plan a run: what to fetch, what is already valid, and whether there is
    /// room for it (SPEC-0013-R7, R14, R25).
    ///
    /// # Errors
    ///
    /// `LicenseRefused` before anything is planned for an asset whose licence
    /// or notice metadata is missing or not allowed by ADR-0022,
    /// `InsufficientSpace` before anything is downloaded, and `Io` when the
    /// cache or the volume cannot be inspected.
    pub fn plan(
        &self,
        manifest: &VerifiedManifest,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        let selection = select_assets(manifest, profile);
        self.check_licences(selection.selected.iter())?;
        let mut to_download = Vec::new();
        let mut already_valid = Vec::new();
        let mut required_bytes = 0_u64;

        for asset in selection.selected {
            let missing = self.missing_files(&asset)?;
            if missing.is_empty() {
                already_valid.push(asset);
                continue;
            }
            required_bytes = required_bytes.saturating_add(
                asset
                    .files
                    .iter()
                    .filter(|file| missing.contains(&file.role))
                    .map(|file| file.bytes)
                    .fold(0_u64, u64::saturating_add),
            );
            to_download.push(asset);
        }

        if required_bytes > 0 {
            let available = self.free_space.available_bytes(&self.config.data_dir)?;
            let required_with_margin =
                required_bytes.saturating_add(self.config.tuning.free_space_margin_bytes);
            if available < required_with_margin {
                return Err(ProvisionError::InsufficientSpace {
                    required_bytes: required_with_margin,
                    available_bytes: available,
                });
            }
        }

        Ok(ProvisionPlan {
            manifest_id: manifest.manifest().manifest_id.clone(),
            manifest_sha256: manifest.sha256(),
            to_download,
            already_valid,
            skipped: selection.skipped,
            required_bytes,
        })
    }

    /// Download, verify, and install everything the plan names
    /// (SPEC-0013-R8, R9, R10, R11, R29).
    ///
    /// The previous set stays active until the new one is verified and
    /// activated; a superseded version is removed only after the metadata write
    /// that clears `previous` and only when no live generation references it.
    ///
    /// # Errors
    ///
    /// Any download, checksum, I/O, or activation failure. The active set is
    /// unchanged unless the failure happens after activation.
    pub fn apply(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        // SPEC-0013-R25: refuse an asset the gate rejects before the lock, the
        // first request, or any write.
        self.check_licences(plan.to_download.iter().chain(plan.already_valid.iter()))?;
        let started = Instant::now();
        let _lock = InstanceLock::acquire(&self.paths, self.clock.now_unix_s())?;
        let previous = self.snapshot_metadata();

        for skipped in &plan.skipped {
            sink.send(ProvisionEvent::AssetSkipped {
                id: skipped.id.clone(),
                reason: skipped.reason,
            });
        }

        let ordered = order_for_download(&plan.to_download);
        let now = self.clock.now_unix_s();
        let installed = self.install_all(&ordered, sink, now)?;

        let mut assets = previous.assets.clone();
        // The manifest is authoritative for the classes it selects: an asset of a
        // planned class whose ID is no longer selected is superseded, even when
        // its ID changed with its version (the publisher's `<id>/<version>` form).
        let planned: Vec<(AssetClass, AssetId)> = plan
            .already_valid
            .iter()
            .chain(plan.to_download.iter())
            .map(|asset| (asset.class, asset.id.clone()))
            .collect();
        assets.retain(|existing| {
            !planned
                .iter()
                .any(|(class, id)| *class == existing.class && *id != existing.id)
        });

        let mut verified_sha256 = Vec::new();
        // Assets whose files were already on disk (an earlier run installed them
        // but never wrote the metadata) become part of the active set too.
        for asset in &plan.already_valid {
            let record = installed_record(asset, now);
            assets.retain(|existing| existing.id != record.id);
            assets.push(record);
        }
        for (asset, _) in &installed {
            assets.retain(|existing| existing.id != asset.id);
            assets.push(asset.clone());
            verified_sha256.push((asset.id.clone(), installed_asset_digest(asset)));
        }
        assets.sort_by(|left, right| left.id.cmp(&right.id));

        let mut next = ProvisionedMetadata {
            format: ASSET_CACHE_FORMAT,
            channel: self.config.channel.clone(),
            manifest_id: plan.manifest_id.clone(),
            manifest_sha256: plan.manifest_sha256,
            assets,
            previous: if previous.assets.is_empty() {
                None
            } else {
                Some(previous.as_previous())
            },
        };

        // Crash point: the new files exist, the metadata does not yet name them.
        self.hit(CrashPoint::BeforeMetadataWrite);
        if self.armed(CrashPoint::DuringMetadataWrite) {
            // A torn metadata write: the temporary file is complete, the rename
            // never happens.
            let bytes = serde_json::to_vec(&next).map_err(|_| {
                ProvisionError::io_kind(
                    "encoding the installed set",
                    std::io::ErrorKind::InvalidData,
                )
            })?;
            let temporary = self
                .paths
                .metadata_path()
                .with_file_name("provisioned.json.tmp");
            fs::write(&temporary, bytes)
                .map_err(|error| ProvisionError::io("writing the installed set", &error))?;
            self.hit(CrashPoint::DuringMetadataWrite);
        }
        cache::write_metadata(&self.paths, &next)?;

        // Verify the activated set before the previous one may be dropped.
        let activated = self.verify_installed(&next.assets)?;
        if let Some((asset, role)) = activated.first() {
            // Activation failed: restore the previous set and report (R29).
            cache::write_metadata(&self.paths, &previous)?;
            let error = ProvisionError::ChecksumMismatch {
                asset: asset.clone(),
                role: *role,
            };
            sink.send(ProvisionEvent::ProvisionFailed {
                id: Some(asset.clone()),
                error: error.kind(),
            });
            return Err(error);
        }

        next.previous = None;
        cache::write_metadata(&self.paths, &next)?;
        {
            let mut state = self.state();
            state.metadata = next.clone();
        }
        self.remove_superseded(&previous, &next)?;

        let bytes_downloaded = installed.iter().map(|(_, bytes)| *bytes).sum();
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        {
            let mut state = self.state();
            state.stages.push(StageTiming {
                stage: "download_and_install".to_owned(),
                elapsed_ms,
            });
        }
        let capabilities = self.recompute_capabilities(sink);

        Ok(ProvisionOutcome {
            installed: installed.into_iter().map(|(asset, _)| asset.id).collect(),
            verified_sha256,
            bytes_downloaded,
            elapsed_ms,
            capabilities,
        })
    }

    /// Re-hash the active set and re-download only the missing or corrupt files
    /// (SPEC-0013-R12).
    ///
    /// Repair never touches another version directory, never changes the index
    /// generation, and leaves lexical search `Ready` throughout.
    ///
    /// # Errors
    ///
    /// `ManifestUnavailable` when no verified manifest is cached, and any
    /// download, checksum, or I/O failure.
    pub fn repair(&self, sink: &dyn ProvisionEventSink) -> Result<RepairOutcome, ProvisionError> {
        let started = Instant::now();
        let _lock = InstanceLock::acquire(&self.paths, self.clock.now_unix_s())?;
        let manifest = self.cached_manifest_verified()?;
        let metadata = self.snapshot_metadata();
        let mut outcomes = Vec::new();
        let mut bytes_downloaded = 0_u64;
        let mut offer: Option<RepairOffer> = None;
        let mut refreshed = metadata.assets.clone();

        for installed in &metadata.assets {
            let Some(entry) = manifest
                .manifest()
                .assets
                .iter()
                .find(|asset| asset.id == installed.id)
            else {
                let reason = CapabilityFailure::RepairRequired(installed.id.clone());
                outcomes.push((
                    installed.id.clone(),
                    AssetRepair::Failed {
                        reason: reason.clone(),
                    },
                ));
                offer = Some(RepairOffer {
                    asset: installed.id.clone(),
                    failure: reason,
                });
                continue;
            };

            let corrupt = self.corrupt_files(installed)?;
            if corrupt.is_empty() {
                outcomes.push((installed.id.clone(), AssetRepair::Valid));
                continue;
            }

            // The dependent capability is Provisioning until the repair ends.
            self.demote_to_provisioning(entry.class, sink);

            let context = self.download_context();
            let mut repaired_files = 0_usize;
            let mut repaired_bytes = 0_u64;
            for file in &entry.files {
                if !corrupt.contains(&file.role) {
                    continue;
                }
                let relative = relative_file_path(entry, file);
                let destination = self
                    .paths
                    .asset_dir(entry.class, &entry.id, &entry.version)
                    .join(&relative);
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent).map_err(|error| {
                        ProvisionError::io("creating an asset directory", &error)
                    })?;
                }
                context.fetch(entry, file, sink)?;
                let temporary = self.paths.tmp_file(entry, file.role);
                cache::install_file(&temporary, &destination)?;
                repaired_files += 1;
                repaired_bytes = repaired_bytes.saturating_add(file.bytes);
            }

            let remaining = self.corrupt_files(installed)?;
            if remaining.is_empty() {
                if let Some(record) = refreshed.iter_mut().find(|asset| asset.id == installed.id) {
                    record.installed_at_unix_s = self.clock.now_unix_s();
                }
                bytes_downloaded = bytes_downloaded.saturating_add(repaired_bytes);
                outcomes.push((
                    installed.id.clone(),
                    AssetRepair::Repaired {
                        files: repaired_files,
                        bytes: repaired_bytes,
                    },
                ));
            } else {
                let reason = CapabilityFailure::AssetCorrupt(installed.id.clone());
                outcomes.push((
                    installed.id.clone(),
                    AssetRepair::Failed {
                        reason: reason.clone(),
                    },
                ));
                offer = Some(RepairOffer {
                    asset: installed.id.clone(),
                    failure: reason,
                });
            }
        }

        let mut next = metadata.clone();
        next.assets = refreshed;
        cache::write_metadata(&self.paths, &next)?;
        {
            let mut state = self.state();
            state.metadata = next;
            state.stages.push(StageTiming {
                stage: "repair".to_owned(),
                elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
        }
        let capabilities = self.recompute_capabilities(sink);
        outcomes.sort_by(|left, right| left.0.cmp(&right.0));

        Ok(RepairOutcome {
            assets: outcomes,
            bytes_downloaded,
            offer,
            capabilities,
        })
    }

    /// Import an offline bundle (SPEC-0013-R13, §4.7).
    ///
    /// The bundle's manifest signature is verified first, then every entry's
    /// containment and SHA-256; the verified files are installed atomically and
    /// become the active set, exactly as an online run would.
    ///
    /// # Errors
    ///
    /// `BundleRejected` for a malformed, tampered, escaping, or wrong-channel
    /// bundle, plus the same signature, checksum, and I/O failures as a
    /// download.
    pub fn import_bundle(&self, path: &Path) -> Result<BundleOutcome, ProvisionError> {
        let _lock = InstanceLock::acquire(&self.paths, self.clock.now_unix_s())?;
        let entries = bundle::read_bundle(path)?;
        let Some(manifest_bytes) = entry_bytes(&entries, bundle::MANIFEST_NAME) else {
            return Err(ProvisionError::BundleRejected {
                reason: crate::BundleRejection::MissingManifest,
            });
        };
        let Some(signature) = entry_bytes(&entries, bundle::SIGNATURE_NAME) else {
            return Err(ProvisionError::BundleRejected {
                reason: crate::BundleRejection::MissingManifest,
            });
        };
        let verified =
            self.verifier
                .load_manifest(manifest_bytes, signature, &self.config.app_version)?;
        let manifest = verified.manifest().clone();

        let previous = self.snapshot_metadata();
        let active_channel = if previous.assets.is_empty() {
            self.config.channel.clone()
        } else {
            previous.channel.clone()
        };
        if manifest.channel != self.config.channel || manifest.channel != active_channel {
            return Err(ProvisionError::BundleRejected {
                reason: crate::BundleRejection::ChannelMismatch {
                    bundle: manifest.channel.clone(),
                    active: active_channel,
                },
            });
        }
        // SPEC-0013-R25 applies to a bundle exactly as it does to a download.
        self.check_licences(manifest.assets.iter())?;

        let now = self.clock.now_unix_s();
        let mut installed = Vec::new();
        let mut bytes_installed = 0_u64;
        for asset in &manifest.assets {
            let asset_dir = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
            let mut files = Vec::new();
            for file in &asset.files {
                let Some(entry) = entries.iter().find(|entry| entry.name == file.path) else {
                    return Err(ProvisionError::BundleRejected {
                        reason: crate::BundleRejection::EntryMissing {
                            asset: asset.id.clone(),
                            role: file.role,
                        },
                    });
                };
                if entry.bytes.len() as u64 > file.bytes {
                    return Err(ProvisionError::BundleRejected {
                        reason: crate::BundleRejection::EntryTooLarge {
                            asset: asset.id.clone(),
                            role: file.role,
                        },
                    });
                }
                let digest: [u8; 32] = Sha256::digest(&entry.bytes).into();
                if entry.bytes.len() as u64 != file.bytes || digest != file.sha256 {
                    return Err(ProvisionError::ChecksumMismatch {
                        asset: asset.id.clone(),
                        role: file.role,
                    });
                }
                let relative = relative_file_path(asset, file);
                let destination = asset_dir.join(&relative);
                let temporary = self.paths.tmp_file(asset, file.role);
                if let Some(parent) = temporary.parent() {
                    fs::create_dir_all(parent).map_err(|error| {
                        ProvisionError::io("creating a scratch directory", &error)
                    })?;
                }
                fs::write(&temporary, &entry.bytes)
                    .map_err(|error| ProvisionError::io("writing a bundle entry", &error))?;
                cache::install_file(&temporary, &destination)?;
                bytes_installed = bytes_installed.saturating_add(file.bytes);
                files.push(InstalledFile {
                    role: file.role,
                    rel_path: relative,
                    bytes: file.bytes,
                    sha256: file.sha256,
                });
            }
            files.sort_by_key(|file| file.role);
            installed.push(InstalledAsset {
                id: asset.id.clone(),
                class: asset.class,
                version: asset.version.clone(),
                files,
                installed_at_unix_s: now,
            });
        }

        let mut assets = installed.clone();
        assets.sort_by(|left, right| left.id.cmp(&right.id));
        let next = ProvisionedMetadata {
            format: ASSET_CACHE_FORMAT,
            channel: manifest.channel.clone(),
            manifest_id: manifest.manifest_id.clone(),
            manifest_sha256: verified.sha256(),
            assets,
            previous: if previous.assets.is_empty() {
                None
            } else {
                Some(previous.as_previous())
            },
        };
        cache::write_metadata(&self.paths, &next)?;
        // Activation: hash what is on disk before the previous set may go.
        if let Some((asset, role)) = self.verify_installed(&next.assets)?.first() {
            cache::write_metadata(&self.paths, &previous)?;
            return Err(ProvisionError::ChecksumMismatch {
                asset: asset.clone(),
                role: *role,
            });
        }
        let mut activated = next;
        activated.previous = None;
        cache::write_metadata(&self.paths, &activated)?;
        {
            let mut state = self.state();
            state.metadata = activated.clone();
            state.manifest = Some(verified.clone());
        }
        self.remove_superseded(&previous, &activated)?;

        let mut index = cache::read_bundle_index(&self.paths);
        index
            .bundles
            .retain(|bundle| bundle.bundle_id != manifest.manifest_id);
        index.bundles.push(BundleRecord {
            bundle_id: manifest.manifest_id.clone(),
            manifest_sha256: verified.sha256(),
            assets: installed
                .iter()
                .map(|asset| BundleAssetRef {
                    id: asset.id.clone(),
                    class: asset.class,
                    version: asset.version.clone(),
                })
                .collect(),
        });
        index
            .bundles
            .sort_by(|left, right| left.bundle_id.cmp(&right.bundle_id));
        cache::write_bundle_index(&self.paths, &index)?;
        self.state().bundles = index;

        let capabilities = self.recompute_capabilities(&());
        Ok(BundleOutcome {
            bundle: BundleId(manifest.manifest_id),
            installed: installed.into_iter().map(|asset| asset.id).collect(),
            bytes_installed,
            capabilities,
        })
    }

    /// Remove the assets an imported bundle provided that the active set does
    /// not require (SPEC-0013-R13).
    ///
    /// # Errors
    ///
    /// `BundleRejected::UnknownBundle` for an identifier this data directory
    /// never imported, plus `Io` when a version directory cannot be removed.
    pub fn remove_bundle(&self, bundle: &BundleId) -> Result<(), ProvisionError> {
        let _lock = InstanceLock::acquire(&self.paths, self.clock.now_unix_s())?;
        let mut index = cache::read_bundle_index(&self.paths);
        let Some(position) = index
            .bundles
            .iter()
            .position(|record| record.bundle_id == bundle.0)
        else {
            return Err(ProvisionError::BundleRejected {
                reason: crate::BundleRejection::UnknownBundle {
                    bundle: bundle.0.clone(),
                },
            });
        };
        let record = index.bundles.remove(position);
        let active = self.snapshot_metadata();
        for bundle_asset in &record.assets {
            let required = active
                .assets
                .iter()
                .any(|asset| asset.id == bundle_asset.id && asset.version == bundle_asset.version);
            let keeps_rollback = active.previous.as_ref().is_some_and(|previous| {
                previous.assets.iter().any(|asset| {
                    asset.id == bundle_asset.id && asset.version == bundle_asset.version
                })
            });
            if required
                || keeps_rollback
                || self
                    .retention
                    .is_live(&bundle_asset.id, &bundle_asset.version)
            {
                continue;
            }
            remove_asset_version(
                &self.paths,
                bundle_asset.class,
                &bundle_asset.id,
                &bundle_asset.version,
            )?;
        }
        cache::write_bundle_index(&self.paths, &index)?;
        self.state().bundles = index;
        Ok(())
    }

    /// Report the inference layer's parity result for the installed model
    /// (SPEC-0005-R17, SPEC-0013-R17).
    ///
    /// Emits one `CapabilityChanged` per transition through the provisioner's
    /// own sink.
    pub fn set_semantic_parity(&self, parity: SemanticParity) {
        {
            let mut state = self.state();
            state.parity = parity;
        }
        let sink = Arc::clone(&self.sink);
        self.recompute_capabilities(sink.as_ref());
    }

    /// Report that a capability's asset is missing, corrupt, or failed parity
    /// (SPEC-0013-R21).
    ///
    /// The dependent capability becomes `Failed`, lexical search stays `Ready`,
    /// and the index generation and vector space are untouched.
    pub fn report_capability_failure(&self, kind: CapabilityKind, failure: CapabilityFailure) {
        let sink = Arc::clone(&self.sink);
        let (next, previous) = {
            let state = self.state();
            let mut next = state.capabilities.clone();
            next.states.retain(|(seen, _)| *seen != kind);
            next.states.push((kind, CapabilityState::Failed(failure)));
            let next = ProvisionCapabilities::new(next.states);
            (next, state.capabilities.clone())
        };
        let published = publish_transitions(&previous, next, sink.as_ref());
        self.state().capabilities = published;
    }

    /// Write the clean-VM provisioning record (SPEC-0013-R30).
    ///
    /// # Errors
    ///
    /// `Io` when the record cannot be written.
    pub fn write_record(&self) -> Result<(), ProvisionError> {
        let record = self.build_record();
        let bytes = serde_json::to_vec_pretty(&record).map_err(|_| {
            ProvisionError::io_kind(
                "encoding the provisioning record",
                std::io::ErrorKind::InvalidData,
            )
        })?;
        cache::write_atomic(
            &self.paths.record_path(),
            &bytes,
            "writing the provisioning record",
        )
    }

    /// The provisioning record this provisioner would write.
    #[must_use]
    pub fn build_record(&self) -> ProvisioningRecord {
        let state = self.state();
        let assets = state
            .metadata
            .assets
            .iter()
            .map(|asset| RecordAsset {
                id: asset.id.to_string(),
                class: asset.class.as_str().to_owned(),
                version: asset.version.clone(),
                sha256: sha256_hex(&installed_asset_digest(asset)),
                bytes: asset.total_bytes(),
            })
            .collect();
        let capabilities = state
            .capabilities
            .states
            .iter()
            .map(|(kind, capability)| RecordCapability {
                kind: kind.as_str().to_owned(),
                state: capability.as_str().to_owned(),
                failure: match capability {
                    CapabilityState::Failed(failure) => Some(failure.as_str().to_owned()),
                    _ => None,
                },
            })
            .collect();
        ProvisioningRecord {
            format: ASSET_CACHE_FORMAT,
            channel: state.metadata.channel.clone(),
            manifest_id: state.metadata.manifest_id.clone(),
            manifest_sha256: sha256_hex(&state.metadata.manifest_sha256),
            assets,
            capabilities,
            stages: state.stages.clone(),
            generated_at_unix_s: self.clock.now_unix_s(),
            dev_override: state.dev_override,
        }
    }

    /// Rebuild the active set from the cache after a torn metadata file
    /// (SPEC-0013-R10, §5.3).
    ///
    /// Every asset the cached manifest names is hashed; only files that verify
    /// are recorded, and the affected capabilities stay `Provisioning` until a
    /// later verification succeeds.
    ///
    /// # Errors
    ///
    /// `ManifestInvalid`, `SignatureRejected`, or `ManifestUnavailable` when no
    /// verified manifest can be read, plus `Io`.
    pub fn rebuild_from_cache(&self) -> Result<InstalledSet, ProvisionError> {
        let manifest = self.cached_manifest_verified()?;
        let now = self.clock.now_unix_s();
        let mut assets = Vec::new();
        for asset in &manifest.manifest().assets {
            let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
            if !directory.is_dir() {
                continue;
            }
            let mut files = Vec::new();
            for file in &asset.files {
                let relative = relative_file_path(asset, file);
                let path = directory.join(&relative);
                if !file_matches(&path, file.bytes, &file.sha256) {
                    continue;
                }
                files.push(InstalledFile {
                    role: file.role,
                    rel_path: relative,
                    bytes: file.bytes,
                    sha256: file.sha256,
                });
            }
            if files.len() != asset.files.len() {
                continue;
            }
            files.sort_by_key(|file| file.role);
            assets.push(InstalledAsset {
                id: asset.id.clone(),
                class: asset.class,
                version: asset.version.clone(),
                files,
                installed_at_unix_s: now,
            });
        }
        assets.sort_by(|left, right| left.id.cmp(&right.id));
        let metadata = ProvisionedMetadata {
            format: ASSET_CACHE_FORMAT,
            channel: manifest.manifest().channel.clone(),
            manifest_id: manifest.manifest().manifest_id.clone(),
            manifest_sha256: manifest.sha256(),
            assets,
            previous: None,
        };
        cache::write_metadata(&self.paths, &metadata)?;
        {
            let mut state = self.state();
            state.metadata = metadata;
            state.manifest = Some(manifest);
        }
        Ok(self.installed_set())
    }

    // --- internals ---------------------------------------------------------

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn snapshot_metadata(&self) -> ProvisionedMetadata {
        self.state().metadata.clone()
    }

    fn download_context(&self) -> DownloadContext<'_> {
        self.download_context_with(None)
    }

    fn download_context_with<'a>(
        &'a self,
        after_body: Option<&'a dyn Fn()>,
    ) -> DownloadContext<'a> {
        DownloadContext {
            transport: self.transport.as_ref(),
            sleeper: self.sleeper.as_ref(),
            jitter: self.jitter.as_ref(),
            retry: self.config.tuning.retry,
            base_url: &self.config.base_url,
            paths: &self.paths,
            after_body,
        }
    }

    /// The files of `asset` that are absent or do not hash correctly.
    fn missing_files(&self, asset: &AssetEntry) -> Result<Vec<FileRole>, ProvisionError> {
        let state = self.state();
        let recorded = state.metadata.asset(&asset.id);
        let trusted = !self.config.tuning.verify_on_load
            && recorded.is_some_and(|record| record.version == asset.version);
        drop(state);

        let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
        let mut missing = Vec::new();
        for file in &asset.files {
            let path = directory.join(relative_file_path(asset, file));
            if trusted || file_matches(&path, file.bytes, &file.sha256) {
                continue;
            }
            missing.push(file.role);
        }
        Ok(missing)
    }

    /// The files of an installed asset that are absent or do not hash correctly.
    fn corrupt_files(&self, asset: &InstalledAsset) -> Result<Vec<FileRole>, ProvisionError> {
        let mut corrupt = Vec::new();
        for file in &asset.files {
            let path = self.paths.installed_file(asset, file);
            if !file_matches(&path, file.bytes, &file.sha256) {
                corrupt.push(file.role);
            }
        }
        Ok(corrupt)
    }

    /// Hash every file of the given assets; return the first mismatch.
    fn verify_installed(
        &self,
        assets: &[InstalledAsset],
    ) -> Result<Vec<(AssetId, FileRole)>, ProvisionError> {
        let mut problems = Vec::new();
        for asset in assets {
            for role in self.corrupt_files(asset)? {
                problems.push((asset.id.clone(), role));
            }
        }
        Ok(problems)
    }

    fn install_all(
        &self,
        assets: &[AssetEntry],
        sink: &dyn ProvisionEventSink,
        now: u64,
    ) -> Result<Vec<(InstalledAsset, u64)>, ProvisionError> {
        let results: Mutex<Vec<Result<(InstalledAsset, u64), ProvisionError>>> =
            Mutex::new(Vec::new());
        let concurrency = self
            .config
            .tuning
            .max_concurrency
            .max(1)
            .min(assets.len().max(1));
        if concurrency <= 1 || assets.len() <= 1 {
            for asset in assets {
                results
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(self.install_one(asset, sink, now));
            }
        } else {
            let next = AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..concurrency {
                    scope.spawn(|| {
                        loop {
                            let index = next.fetch_add(1, Ordering::SeqCst);
                            let Some(asset) = assets.get(index) else {
                                break;
                            };
                            let outcome = self.install_one(asset, sink, now);
                            results
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .push(outcome);
                        }
                    });
                }
            });
        }

        let mut installed = Vec::new();
        let mut failure: Option<ProvisionError> = None;
        for result in results
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            match result {
                Ok(pair) => installed.push(pair),
                Err(error) => failure = failure.or(Some(error)),
            }
        }
        if let Some(error) = failure {
            sink.send(ProvisionEvent::ProvisionFailed {
                id: None,
                error: error.kind(),
            });
            return Err(error);
        }
        installed.sort_by(|left, right| left.0.id.cmp(&right.0.id));
        Ok(installed)
    }

    /// Fetch and install the missing files of one asset.
    fn install_one(
        &self,
        asset: &AssetEntry,
        sink: &dyn ProvisionEventSink,
        now: u64,
    ) -> Result<(InstalledAsset, u64), ProvisionError> {
        sink.send(ProvisionEvent::AssetDownloadStarted {
            id: asset.id.clone(),
            bytes: asset.total_bytes().unwrap_or(u64::MAX),
        });
        let after_body = || {
            self.hit(CrashPoint::AfterDownload);
        };
        let context = self.download_context_with(Some(&after_body));
        let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
        let mut files = Vec::with_capacity(asset.files.len());
        let mut downloaded = 0_u64;

        for file in &asset.files {
            let relative = relative_file_path(asset, file);
            let destination = directory.join(&relative);
            let temporary = self.paths.tmp_file(asset, file.role);
            if !file_matches(&destination, file.bytes, &file.sha256) {
                let _report = context.fetch(asset, file, sink)?;
                self.hit(CrashPoint::AfterVerify);
                self.hit(CrashPoint::BeforeRename);
                cache::install_file(&temporary, &destination)?;
                self.hit(CrashPoint::AfterRename);
                downloaded = downloaded.saturating_add(file.bytes);
            }
            files.push(InstalledFile {
                role: file.role,
                rel_path: relative,
                bytes: file.bytes,
                sha256: file.sha256,
            });
        }
        files.sort_by_key(|file| file.role);

        let digest = asset_digest(asset);
        sink.send(ProvisionEvent::AssetVerified {
            id: asset.id.clone(),
            sha256: digest,
        });
        sink.send(ProvisionEvent::AssetInstalled {
            id: asset.id.clone(),
            version: asset.version.clone(),
        });
        Ok((
            InstalledAsset {
                id: asset.id.clone(),
                class: asset.class,
                version: asset.version.clone(),
                files,
                installed_at_unix_s: now,
            },
            downloaded,
        ))
    }

    /// Remove versions of the previous set that the active set no longer names.
    ///
    /// A directory is never removed when it contains a directory the active set
    /// still uses: an asset ID whose trailing segment is not its version gets
    /// the version appended, so a malformed manifest could otherwise place one
    /// asset's version directory inside another's and the removal would take
    /// the live files with it.
    fn remove_superseded(
        &self,
        previous: &ProvisionedMetadata,
        active: &ProvisionedMetadata,
    ) -> Result<(), ProvisionError> {
        let active_dirs: Vec<PathBuf> = active
            .assets
            .iter()
            .map(|asset| self.paths.asset_dir(asset.class, &asset.id, &asset.version))
            .collect();
        for asset in &previous.assets {
            let still_active = active
                .assets
                .iter()
                .any(|candidate| candidate.id == asset.id && candidate.version == asset.version);
            if still_active || self.retention.is_live(&asset.id, &asset.version) {
                continue;
            }
            let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
            let shadows_a_live_asset = active_dirs
                .iter()
                .any(|live| *live != directory && live.starts_with(&directory));
            if shadows_a_live_asset {
                continue;
            }
            remove_asset_version(&self.paths, asset.class, &asset.id, &asset.version)?;
        }
        Ok(())
    }

    fn recompute_capabilities(&self, sink: &dyn ProvisionEventSink) -> ProvisionCapabilities {
        let (metadata, parity, previous) = {
            let state = self.state();
            (
                state.metadata.clone(),
                state.parity.clone(),
                state.capabilities.clone(),
            )
        };
        let next = derive_capabilities(&metadata, &parity);
        let published = publish_transitions(&previous, next, sink);
        self.state().capabilities = published.clone();
        published
    }

    fn demote_to_provisioning(&self, class: AssetClass, sink: &dyn ProvisionEventSink) {
        let Some(kind) = capability_for_class(class) else {
            return;
        };
        let (next, previous) = {
            let state = self.state();
            let mut states = state.capabilities.states.clone();
            states.retain(|(seen, _)| *seen != kind);
            states.push((kind, CapabilityState::Provisioning));
            (
                ProvisionCapabilities::new(states),
                state.capabilities.clone(),
            )
        };
        let published = publish_transitions(&previous, next, sink);
        self.state().capabilities = published;
    }

    fn cached_manifest_verified(&self) -> Result<VerifiedManifest, ProvisionError> {
        if let Some(manifest) = self.state().manifest.clone() {
            return Ok(manifest);
        }
        let (bytes, signature, _) =
            self.read_cached_manifest()
                .ok_or(ProvisionError::ManifestUnavailable {
                    asset: None,
                    status: None,
                })?;
        let verified = self
            .verifier
            .load_manifest(&bytes, &signature, &self.config.app_version)?;
        self.state().manifest = Some(verified.clone());
        Ok(verified)
    }

    fn read_cached_manifest(&self) -> Option<(Vec<u8>, Vec<u8>, [u8; 32])> {
        let channel = self.cached_channel();
        let pointer = fs::read_to_string(self.paths.manifest_pointer(&channel)).ok()?;
        let digest = sha256_from_hex(pointer.trim())?;
        let directory = self.paths.manifest_dir(&channel, &digest);
        let bytes = fs::read(directory.join(bundle::MANIFEST_NAME)).ok()?;
        let signature = fs::read(directory.join(bundle::SIGNATURE_NAME)).ok()?;
        Some((bytes, signature, digest))
    }

    fn cached_channel(&self) -> String {
        let metadata = self.snapshot_metadata();
        if metadata.channel.is_empty() {
            self.config.channel.clone()
        } else {
            metadata.channel
        }
    }

    fn read_etag(&self) -> Option<String> {
        let channel = self.cached_channel();
        let etag = fs::read_to_string(self.paths.manifests_dir(&channel).join("etag")).ok()?;
        let etag = etag.trim();
        (!etag.is_empty()).then(|| etag.to_owned())
    }

    fn store_manifest(
        &self,
        verified: &VerifiedManifest,
        bytes: &[u8],
        signature: &[u8],
        etag: Option<&str>,
    ) -> Result<(), ProvisionError> {
        let channel = verified.manifest().channel.clone();
        let directory = self.paths.manifest_dir(&channel, &verified.sha256());
        fs::create_dir_all(&directory)
            .map_err(|error| ProvisionError::io("caching the manifest", &error))?;
        cache::write_atomic(
            &directory.join(bundle::MANIFEST_NAME),
            bytes,
            "caching the manifest",
        )?;
        cache::write_atomic(
            &directory.join(bundle::SIGNATURE_NAME),
            signature,
            "caching the signature",
        )?;
        cache::write_atomic(
            &self.paths.manifest_pointer(&channel),
            sha256_hex(&verified.sha256()).as_bytes(),
            "recording the cached manifest",
        )?;
        if let Some(etag) = etag {
            cache::write_atomic(
                &self.paths.manifests_dir(&channel).join("etag"),
                etag.as_bytes(),
                "recording the manifest tag",
            )?;
        }
        Ok(())
    }

    /// Arm a crash point (tests only; the production build has no queue).
    #[cfg(test)]
    fn arm(&self, point: CrashPoint) {
        self.state().crash_points.push_back(point);
    }

    /// Whether `point` is the next armed crash point.
    #[cfg(test)]
    fn armed(&self, point: CrashPoint) -> bool {
        let mut state = self.state();
        if state.crash_points.front().copied() == Some(point) {
            state.crash_points.pop_front();
            return true;
        }
        false
    }

    /// Stop at a crash point when a test armed it.
    #[cfg(test)]
    fn hit(&self, point: CrashPoint) -> bool {
        if !self.armed(point) {
            return false;
        }
        panic!("crash point {point:?}");
    }

    #[cfg(not(test))]
    fn hit(&self, _point: CrashPoint) -> bool {
        false
    }

    #[cfg(not(test))]
    fn armed(&self, _point: CrashPoint) -> bool {
        false
    }
}

/// Read at most `limit` bytes from a body.
fn read_limited(
    mut body: Box<dyn Read + Send>,
    limit: u64,
    asset: Option<&AssetId>,
) -> Result<Vec<u8>, ProvisionError> {
    let mut buffer = Vec::new();
    let mut chunk = vec![0_u8; 64 * 1024];
    loop {
        let read = body
            .read(&mut chunk)
            .map_err(|_| ProvisionError::offline(asset.cloned()))?;
        if read == 0 {
            return Ok(buffer);
        }
        if buffer.len() as u64 + read as u64 > limit {
            return Err(ProvisionError::io_kind(
                "reading a manifest",
                std::io::ErrorKind::InvalidData,
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

/// Find one bundle entry's bytes.
fn entry_bytes<'a>(entries: &'a [BundleEntry], name: &str) -> Option<&'a [u8]> {
    entries
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| entry.bytes.as_slice())
}

/// The digest recorded for an installed asset: SHA-256 over its file digests.
fn installed_asset_digest(asset: &InstalledAsset) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for file in &asset.files {
        hasher.update(file.sha256);
    }
    hasher.finalize().into()
}

/// The installed record a manifest entry produces once its files are verified.
fn installed_record(asset: &AssetEntry, now: u64) -> InstalledAsset {
    let mut files: Vec<InstalledFile> = asset
        .files
        .iter()
        .map(|file| InstalledFile {
            role: file.role,
            rel_path: relative_file_path(asset, file),
            bytes: file.bytes,
            sha256: file.sha256,
        })
        .collect();
    files.sort_by_key(|file| file.role);
    InstalledAsset {
        id: asset.id.clone(),
        class: asset.class,
        version: asset.version.clone(),
        files,
        installed_at_unix_s: now,
    }
}

/// Order a download queue so the runtime and embedder finish before the
/// reranker (SPEC-0013 §5.1 step 6).
fn order_for_download(assets: &[AssetEntry]) -> Vec<AssetEntry> {
    let priority = |class: AssetClass| match class {
        AssetClass::Runtime => 0_u8,
        AssetClass::ExecutionProvider => 1,
        AssetClass::EmbeddingModel => 2,
        AssetClass::RerankerModel => 3,
        AssetClass::OcrPack => 4,
        AssetClass::VisualPack => 5,
        AssetClass::Notices => 6,
    };
    let mut ordered = assets.to_vec();
    ordered.sort_by(|left, right| {
        priority(left.class)
            .cmp(&priority(right.class))
            .then_with(|| left.id.cmp(&right.id))
    });
    ordered
}

/// Build the verifier, honouring the debug-only override (SPEC-0013-R3).
fn build_verifier(config: &ProvisionConfig) -> (Verifier, bool) {
    #[cfg(debug_assertions)]
    {
        if config.allow_dev_unsigned
            && let Some(token) = crate::DevUnsigned::explicit(true)
        {
            return (Verifier::dev_unsigned(token), true);
        }
        (Verifier::production(), false)
    }
    #[cfg(not(debug_assertions))]
    {
        if config.allow_dev_unsigned {
            tracing::warn!(
                "the development signature override does not exist in a release build; \
                 manifest signatures are verified"
            );
        }
        (Verifier::production(), false)
    }
}

/// The advisory single-instance lock (§5.7).
struct InstanceLock {
    path: PathBuf,
}

impl InstanceLock {
    fn acquire(paths: &AssetPaths, now: u64) -> Result<Self, ProvisionError> {
        let path = paths.lock_path();
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                let _ = writeln!(file, "{now}");
                Ok(Self { path })
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.trim().parse::<u64>().ok())
                    .is_none_or(|started| now.saturating_sub(started) >= LOCK_MAX_AGE_SECS);
                if !stale {
                    return Err(ProvisionError::Busy);
                }
                let _ = fs::remove_file(&path);
                match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(mut file) => {
                        use std::io::Write;
                        let _ = writeln!(file, "{now}");
                        Ok(Self { path })
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        Err(ProvisionError::Busy)
                    }
                    Err(error) => Err(ProvisionError::io("taking the provisioning lock", &error)),
                }
            }
            Err(error) => Err(ProvisionError::io("taking the provisioning lock", &error)),
        }
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests;
