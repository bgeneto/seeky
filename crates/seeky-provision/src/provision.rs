//! The provisioner: planning, resumable download, atomic install, the versioned
//! cache, repair, offline bundles, capabilities, and the clean-VM record
//! (SPEC-0013 §4.3, R8-R19, R21, R29, R30).
//!
//! The verification order is fixed (SPEC-0013 §5.2, ADR-0042): the manifest
//! compiled into the build → schema → platform → asset hash → the `model.json`
//! pin (which is just another hash) → parity at load. Nothing is planned,
//! downloaded, or activated unless the trusted manifest pins it, no request
//! carries a manifest, a key, or a signature, and every write is either a
//! rename from `tmp/` or a rename of a complete metadata file.

use std::collections::BTreeSet;
#[cfg(test)]
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use seeky_core::{
    AssetClass, AssetEntry, AssetFile, AssetId, AssetManifest, CancelToken, CapabilityFailure,
    CapabilityKind, CapabilityState, DependencyLicense, FileRole, ProvisionCapabilities,
    ThirdPartyNotices, sha256_hex,
};
use sha2::{Digest, Sha256};

use crate::ProvisionError;
use crate::bundle;
use crate::cache::{
    self, ASSET_CACHE_FORMAT, AssetPaths, BundleAssetRef, BundleIndex, BundleRecord,
    InstalledAsset, InstalledFile, PreviousSet, ProvisionedMetadata, asset_digest, file_matches,
    has_size, relative_file_path, remove_asset_version,
};
use crate::cancel::Cancellable;
use crate::capability::{
    SemanticParity, capability_for_class, derive_capabilities, publish_transitions,
};
use crate::download::{AssetDownload, DownloadContext};
use crate::events::{ProvisionEvent, ProvisionEventSink};
use crate::licensing::LicenseGate;
#[cfg(test)]
use crate::manifest::check_app_compatibility;
use crate::manifest::parse_replaced;
use crate::notices::{self, NoticesError};
use crate::selection::{SkippedAsset, TargetProfile, WEBGPU_PROVIDER, select_assets, select_pack};
use crate::transport::{
    Clock, HttpTransport, Jitter, RetryPolicy, Sleeper, SystemJitter, ThreadSleeper,
};
use crate::trusted::{ManifestSource, REPLACED_LIST, VerifiedManifest};

/// A legacy timestamp-only lock older than this is treated as abandoned (§5.7).
const LOCK_MAX_AGE_SECS: u64 = 24 * 60 * 60;

/// Configuration for one provisioner (SPEC-0013 §4.3, §4.8).
#[derive(Clone, Debug)]
pub struct ProvisionConfig {
    /// The app data directory; the cache lives in `assets/` below it.
    pub data_dir: PathBuf,
    /// The compile-time asset sources (SPEC-0013 §4.8). Every file is fetched
    /// as `<source>/<sha256>`; the first source that succeeds wins and a
    /// further mirror may be added later.
    pub sources: Vec<String>,
    /// The running application version, compared with `minimum_app_version`.
    pub app_version: String,
    /// The channel (`stable` unless configured otherwise).
    pub channel: String,
    /// The debug-only manifest override (SPEC-0013-R3). The field does not
    /// exist in a release build, so no release code path can set it.
    #[cfg(debug_assertions)]
    pub dev_manifest: Option<PathBuf>,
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
        source: impl Into<String>,
        app_version: impl Into<String>,
        channel: impl Into<String>,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            sources: vec![source.into()],
            app_version: app_version.into(),
            channel: channel.into(),
            #[cfg(debug_assertions)]
            dev_manifest: None,
            allow_review_required_license: false,
            tuning: ProvisionTuning::default(),
        }
    }

    /// Replace the source list with `sources`.
    #[must_use]
    pub fn with_sources(mut self, sources: impl IntoIterator<Item = String>) -> Self {
        self.sources = sources.into_iter().collect();
        self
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
    /// The new OCR pack that does not work on this computer: its files are
    /// deleted and the old pack stays (SPEC-0013-R49).
    pub refused: Option<AssetId>,
    /// The new OCR pack that could not be proved: the old pack stays, and the
    /// new files wait for a later run (SPEC-0013-R49).
    pub unproved: Option<AssetId>,
}

/// Whether a new OCR pack may take the place of the installed one
/// (SPEC-0013-R49).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Proof {
    /// It loaded and read the page.
    Works,
    /// It did not, on a computer that can tell.
    Broken,
    /// Nothing is known about it: no runtime, or too little memory.
    CannotTell,
}

/// What the engine brings to prove a new OCR pack (SPEC-0013-R49).
pub trait OcrPackProof: Send + Sync {
    /// Load the pack in the folder `new` and read a page with it. `installed`
    /// is the folder of the pack in use.
    fn check(&self, new: &Path, installed: &Path) -> Proof;
}

/// The OCR pack that a plan installs.
fn ocr_pack_of(plan: &ProvisionPlan) -> Option<&AssetEntry> {
    plan.already_valid
        .iter()
        .chain(&plan.to_download)
        .find(|asset| asset.class == AssetClass::OcrPack)
}

/// An update of a replaced OCR pack that may run by itself (SPEC-0013-R50).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OcrUpdateDue {
    /// This version of the app has refused the new pack, so only a user action
    /// downloads it again.
    pub refused: bool,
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
    /// Entry names the import did not install (a README, a file the manifest
    /// does not pin, or a file of an asset whose other files were absent).
    pub ignored: Vec<String>,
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

/// An installed asset the manifest no longer names, and the one of the manifest
/// that takes its place (SPEC-0013-R48).
#[derive(Clone, Debug, PartialEq)]
pub struct Replacement {
    /// The installed asset, as the list of replaced packs describes it.
    pub installed: AssetEntry,
    /// The asset of the manifest with the same class.
    pub successor: AssetEntry,
}

/// The provisioner (SPEC-0013 §4.3).
pub struct Provisioner {
    config: ProvisionConfig,
    paths: AssetPaths,
    transport: Arc<dyn HttpTransport>,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    jitter: Arc<dyn Jitter>,
    sink: Arc<dyn ProvisionEventSink>,
    free_space: Arc<dyn FreeSpaceProbe>,
    retention: Arc<dyn AssetRetention>,
    /// The list of replaced packs (SPEC-0013-R48).
    replaced: Vec<AssetEntry>,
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
    /// What proves a new OCR pack; attached after the open.
    proof: Option<Arc<dyn OcrPackProof>>,
    #[cfg(test)]
    test_manifest: Option<VerifiedManifest>,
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
    /// `Io` when the cache layout cannot be created, and `ManifestInvalid` for
    /// a list of replaced packs this build cannot read.
    pub fn open(
        config: ProvisionConfig,
        transport: Arc<dyn HttpTransport>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ProvisionError> {
        let paths = AssetPaths::new(&config.data_dir);
        paths.ensure_layout()?;
        let now = clock.now_unix_s();
        cache::prune_stale_tmp(&paths, now);
        let metadata = cache::read_metadata(&paths)
            .unwrap_or_else(|| ProvisionedMetadata::empty(config.channel.clone()));
        // An older build repeated the model directory under the asset's
        // version directory; compact it before any model path is resolved.
        let metadata = compact_model_layout(&paths, metadata, now);
        let capabilities = derive_capabilities(&metadata, &SemanticParity::NotRun);
        let bundles = cache::read_bundle_index(&paths);
        let replaced = parse_replaced(REPLACED_LIST)?;
        Ok(Self {
            replaced,
            paths,
            transport,
            clock,
            sleeper: Arc::new(ThreadSleeper),
            jitter: Arc::new(SystemJitter::default()),
            sink: Arc::new(()),
            free_space: Arc::new(Fs4FreeSpaceProbe),
            retention: Arc::new(NoRetention),
            state: Mutex::new(State {
                metadata,
                capabilities,
                manifest: None,
                parity: SemanticParity::NotRun,
                dev_override: false,
                stages: Vec::new(),
                bundles,
                proof: None,
                #[cfg(test)]
                test_manifest: None,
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

    /// Replace the list of replaced packs that is compiled into this build, so
    /// that a test can put its own entries in (SPEC-0013-R48).
    #[must_use]
    pub fn with_replaced_packs(mut self, replaced: Vec<AssetEntry>) -> Self {
        self.replaced = replaced;
        self
    }

    /// Attach what proves a new OCR pack (SPEC-0013-R49). With nothing
    /// attached, no pack takes the place of an installed one.
    pub fn set_ocr_pack_proof(&self, proof: Arc<dyn OcrPackProof>) {
        self.state().proof = Some(proof);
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

    /// Inject a trusted manifest in tests, so the harness does not need a
    /// development override and its record stays free of the override flag.
    #[cfg(test)]
    #[must_use]
    pub fn with_test_manifest(self, manifest: VerifiedManifest) -> Self {
        self.state().test_manifest = Some(manifest);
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
    /// manifest, then in the list of replaced packs) and every dependency in
    /// `dependencies`. The shell renders it; the notices *view* is SPEC-0014 /
    /// WP-7.6's screen.
    ///
    /// # Errors
    ///
    /// [`NoticesError::NoVerifiedManifest`] when no manifest was loaded yet,
    /// [`NoticesError::UncataloguedAsset`] when the cache holds an asset
    /// neither the manifest nor the list describes, and
    /// [`NoticesError::Violation`] when an entry fails the ADR-0022 gate (a
    /// forbidden licence, a missing licence, or a `review_required` entry
    /// without [`LicenseGate::allow_review_required`]).
    pub fn notices(
        &self,
        dependencies: &[DependencyLicense],
        gate: LicenseGate,
    ) -> Result<ThirdPartyNotices, NoticesError> {
        let manifest = self.manifest().ok_or(NoticesError::NoVerifiedManifest)?;
        let installed = self.installed_set();
        // Every installed asset must be covered, so an asset that nothing
        // describes is an inconsistency, not an omission.
        let assets = installed
            .assets
            .iter()
            .map(|asset| {
                self.entry_of(manifest.manifest(), &asset.id)
                    .cloned()
                    .ok_or_else(|| NoticesError::UncataloguedAsset {
                        asset: asset.id.clone(),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        notices::build_notices(
            &manifest.manifest().manifest_id,
            &assets,
            dependencies,
            gate,
        )
        .map_err(NoticesError::from)
    }

    /// The installed asset of `class` that is replaced, and the asset of the
    /// manifest that takes its place (SPEC-0013-R48).
    #[must_use]
    pub fn replaced_by(&self, class: AssetClass) -> Option<Replacement> {
        let manifest = self.manifest()?;
        self.replaced_installed()
            .into_iter()
            .filter(|old| old.class == class)
            .find_map(|installed| {
                let successor = successor_of(manifest.manifest(), &installed)?.clone();
                Some(Replacement {
                    installed,
                    successor,
                })
            })
    }

    /// The entries the list of packs is made from (SPEC-0014-R46): those of the
    /// manifest and the installed replaced ones (SPEC-0013-R48). The OCR pack
    /// that replaces an installed one is left out, because its row would say
    /// that OCR is not installed.
    #[must_use]
    pub fn listed_assets(&self) -> Vec<AssetEntry> {
        let Some(manifest) = self.manifest() else {
            return Vec::new();
        };
        let mut assets = manifest.manifest().assets.clone();
        if let Some(replacement) = self.replaced_by(AssetClass::OcrPack) {
            assets.retain(|asset| asset.id != replacement.successor.id);
        }
        assets.extend(self.replaced_installed());
        assets
    }

    /// The installed assets that are replaced: the list of replaced packs names
    /// them and the manifest does not.
    fn replaced_installed(&self) -> Vec<AssetEntry> {
        let Some(manifest) = self.manifest() else {
            return Vec::new();
        };
        let installed = self.installed_set();
        self.replaced
            .iter()
            .filter(|old| installed.asset(&old.id).is_some())
            .filter(|old| {
                manifest
                    .manifest()
                    .assets
                    .iter()
                    .all(|new| new.id != old.id)
            })
            .cloned()
            .collect()
    }

    /// What describes an installed asset: the manifest, or the list of replaced
    /// packs for one the manifest does not name.
    fn entry_of<'a>(&'a self, manifest: &'a AssetManifest, id: &AssetId) -> Option<&'a AssetEntry> {
        manifest
            .assets
            .iter()
            .chain(&self.replaced)
            .find(|asset| asset.id == *id)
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

    /// The capability value and path-free installed coverage in one snapshot
    /// (SPEC-0013-R17-R19). The engine reads this instead of composing the two
    /// halves itself, so the provisioner stays the single source of truth.
    #[must_use]
    pub fn snapshot(&self) -> crate::ProvisionSnapshot {
        let state = self.state();
        crate::capability::snapshot(&state.metadata, &state.parity)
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

    /// Load the manifest compiled into this build.
    ///
    /// There is no network request for a manifest, a key, or a signature
    /// (SPEC-0013-R2, ADR-0042). A debug build may name another file through
    /// [`ProvisionConfig::dev_manifest`]; that path warns and is recorded, and
    /// the trust decision refuses it in a release build (R3).
    ///
    /// # Errors
    ///
    /// `ManifestUnavailable` when this build carries no manifest for the
    /// channel, `ManifestRejected` for a foreign source in a release build,
    /// `ManifestInvalid` for malformed bytes, `VersionMismatch` for a manifest
    /// that requires a newer application, and `Io` for an unreadable
    /// development file.
    pub fn load_manifest(&self) -> Result<VerifiedManifest, ProvisionError> {
        #[cfg(test)]
        {
            // Drop the state lock before recording the manifest below.
            let injected = { self.state().test_manifest.clone() };
            if let Some(manifest) = injected {
                check_app_compatibility(&manifest, &self.config.app_version)?;
                self.install_manifest_state(&manifest);
                return Ok(manifest);
            }
        }

        let source = self.manifest_source();
        let verified = crate::trusted::load_trusted_manifest(
            &self.config.channel,
            source,
            &self.config.app_version,
        )?;
        self.install_manifest_state(&verified);
        Ok(verified)
    }

    /// The manifest source this build may use (SPEC-0013-R3).
    fn manifest_source(&self) -> ManifestSource {
        #[cfg(debug_assertions)]
        if let Some(path) = self.config.dev_manifest.clone() {
            return ManifestSource::DevOverride(path);
        }
        ManifestSource::Embedded
    }

    /// Record the loaded manifest and tell the sink.
    fn install_manifest_state(&self, verified: &VerifiedManifest) {
        {
            let mut state = self.state();
            state.manifest = Some(verified.clone());
            state.dev_override = verified.dev_override_record().is_some();
        }
        self.sink.send(ProvisionEvent::ManifestFetched {
            manifest_id: verified.manifest().manifest_id.clone(),
            digest: verified.sha256(),
            from_cache: false,
        });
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
        self.plan_set(manifest, profile, false)
    }

    /// The default set as the interface shows it (SPEC-0014-R157): an installed
    /// replaced OCR pack counts as installed, unless something else of the set
    /// is missing, because an apply then downloads the new OCR pack too. The
    /// optional WebGPU companion does not count for this. Not a plan to apply.
    ///
    /// # Errors
    ///
    /// As [`Provisioner::plan`].
    pub fn plan_to_show(
        &self,
        manifest: &VerifiedManifest,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.plan_set(manifest, profile, true)
    }

    fn plan_set(
        &self,
        manifest: &VerifiedManifest,
        profile: &TargetProfile,
        shown: bool,
    ) -> Result<ProvisionPlan, ProvisionError> {
        let selection = select_assets(manifest, profile);
        // Reranker packs stay opt-in: only `plan_reranker_pack` selects them.
        // Execution-provider packs are opt-in too, with one exception: ADR-0073
        // makes the pinned WebGPU pack a hardware-conditional companion of the
        // first-run set, so a profile that reports a supported GPU plans that
        // one provider here and every other profile plans exactly the CPU set
        // (ADR-0053 decision 9, D-0137 / D-0177). Another provider's pack - an
        // NPU provider, when one exists - is never planned by default.
        let companion_webgpu = profile.declares_webgpu();
        let selected: Vec<AssetEntry> = selection
            .selected
            .into_iter()
            .filter(|asset| match asset.class {
                AssetClass::RerankerModel => false,
                AssetClass::ExecutionProvider => {
                    companion_webgpu && asset.provider.eq_ignore_ascii_case(WEBGPU_PROVIDER)
                }
                _ => true,
            })
            .collect();
        self.check_licences(selected.iter())?;
        let mut incomplete = Vec::new();
        let mut already_valid = Vec::new();

        for asset in selected {
            let missing = self.missing_files(&asset)?;
            if missing.is_empty() {
                already_valid.push(asset);
                continue;
            }
            let bytes = self.bytes_to_download(&asset, &missing);
            incomplete.push((asset, bytes));
        }

        // Before the free space is checked: a disk too full for an update that
        // runs by itself is no error of the view.
        // SPEC-0013-R52: a whole text pack that will be renewed counts as
        // installed. Before the OCR rule, which looks at what is left.
        if shown
            && let Some(renewal) = self.renewable_text_pack()
            && self.is_on_disk(&renewal.installed.id)
        {
            let (renewed, rest): (Vec<_>, Vec<_>) = incomplete
                .into_iter()
                .partition(|(asset, _)| asset.id == renewal.successor.id);
            already_valid.extend(renewed.into_iter().map(|(asset, _)| asset));
            incomplete = rest;
        }
        if shown
            && self.replaced_by(AssetClass::OcrPack).is_some()
            && incomplete.iter().all(|(asset, _)| {
                matches!(
                    asset.class,
                    AssetClass::OcrPack | AssetClass::ExecutionProvider
                )
            })
        {
            let (packs, rest): (Vec<_>, Vec<_>) = incomplete
                .into_iter()
                .partition(|(asset, _)| asset.class == AssetClass::OcrPack);
            already_valid.extend(packs.into_iter().map(|(asset, _)| asset));
            incomplete = rest;
        }
        let required_bytes = incomplete
            .iter()
            .map(|(_, bytes)| *bytes)
            .fold(0_u64, u64::saturating_add);
        let to_download: Vec<AssetEntry> = incomplete.into_iter().map(|(asset, _)| asset).collect();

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

    /// Plan one opt-in execution-provider pack (SPEC-0013-R39–R41).
    ///
    /// The pack is selected by class and provider for this platform, never by
    /// the default plan. The returned plan always contains exactly that one
    /// asset (or no download when it is already valid), so `apply` installs it
    /// without touching the CPU runtime or any model.
    ///
    /// # Errors
    ///
    /// `UnsupportedPlatform` when the manifest has no matching pack for this
    /// machine, `LicenseRefused` when its licence is not `allowed`, and
    /// `InsufficientSpace` before a download.
    pub fn plan_pack(
        &self,
        manifest: &VerifiedManifest,
        profile: &TargetProfile,
        provider: &str,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.plan_optional_pack(manifest, profile, AssetClass::ExecutionProvider, provider)
    }

    /// Plan the opt-in CPU reranker pack (WP-4.8, D-0177).
    ///
    /// Never included in the default first-run plan; installed on demand when
    /// the user opts into progressive reranking.
    ///
    /// # Errors
    ///
    /// `UnsupportedPlatform` when the manifest names no compatible CPU reranker,
    /// `LicenseRefused` when its licence is not `allowed`, and
    /// `InsufficientSpace` before a download.
    pub fn plan_reranker_pack(
        &self,
        manifest: &VerifiedManifest,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.plan_optional_pack(manifest, profile, AssetClass::RerankerModel, "cpu")
    }

    /// The update that is due (SPEC-0013-R50): the installed set names a
    /// replaced OCR pack, and the ONNX Runtime of the manifest.
    #[must_use]
    pub fn ocr_update_due(&self, profile: &TargetProfile) -> Option<OcrUpdateDue> {
        let new = self.replaced_by(AssetClass::OcrPack)?.successor;
        let runtime = select_assets(&self.manifest()?, profile)
            .selected
            .into_iter()
            .find(|asset| asset.class == AssetClass::Runtime)?;
        self.installed_set()
            .asset(&runtime.id)
            .is_some_and(|installed| installed.version == runtime.version)
            .then(|| OcrUpdateDue {
                refused: self.is_refused(&new.id, &new.version),
            })
    }

    /// Whether the installed text pack is a replaced one and the pack of the
    /// manifest runs the same model (SPEC-0013-R52).
    #[must_use]
    pub fn text_renewal_due(&self) -> bool {
        self.renewable_text_pack().is_some()
    }

    fn renewable_text_pack(&self) -> Option<Replacement> {
        self.replaced_by(AssetClass::EmbeddingModel)
            .filter(|pack| same_model(&pack.successor, &pack.installed))
    }

    /// Whether every file that the record names for `id` is there with its size.
    fn is_on_disk(&self, id: &AssetId) -> bool {
        self.installed_set().asset(id).is_some_and(|pack| {
            pack.files
                .iter()
                .all(|file| has_size(&self.paths.installed_file(pack, file), file.bytes))
        })
    }

    /// Install the text pack of the manifest in place of a replaced one with the
    /// same model, and nothing else (SPEC-0013-R52). No event is sent. A file
    /// that the installed pack has and that cannot be taken ends the renewal
    /// before its first request, and the installed pack stays. When no renewal
    /// is due, nothing is done and the outcome names nothing.
    ///
    /// # Errors
    ///
    /// `ChecksumMismatch` for such a file, and otherwise as
    /// [`Provisioner::plan_optional_pack`] and [`Provisioner::apply_cancellable`].
    pub fn renew_text_pack(
        &self,
        profile: &TargetProfile,
        cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        let (Some(manifest), Some(renewal)) = (self.manifest(), self.renewable_text_pack()) else {
            return Ok(ProvisionOutcome {
                installed: Vec::new(),
                verified_sha256: Vec::new(),
                bytes_downloaded: 0,
                elapsed_ms: 0,
                capabilities: self.capabilities(),
                refused: None,
                unproved: None,
            });
        };
        let provider = &renewal.successor.provider;
        let plan =
            self.plan_optional_pack(&manifest, profile, AssetClass::EmbeddingModel, provider)?;
        self.apply_until(&plan, &(), Some(cancel), Unchanged::MustBeTaken)
    }

    /// Plan one opt-in pack of the given class and provider.
    pub fn plan_optional_pack(
        &self,
        manifest: &VerifiedManifest,
        profile: &TargetProfile,
        class: AssetClass,
        provider: &str,
    ) -> Result<ProvisionPlan, ProvisionError> {
        let asset = select_pack(manifest, profile, class, provider).ok_or_else(|| {
            ProvisionError::UnsupportedPlatform {
                asset: AssetId(format!("{}/{provider}", class.as_str())),
            }
        })?;
        self.check_licences(std::iter::once(&asset))?;
        let missing = self.missing_files(&asset)?;
        let required_bytes = self.bytes_to_download(&asset, &missing);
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
        let (to_download, already_valid) = if missing.is_empty() {
            (Vec::new(), vec![asset])
        } else {
            (vec![asset], Vec::new())
        };
        Ok(ProvisionPlan {
            manifest_id: manifest.manifest().manifest_id.clone(),
            manifest_sha256: manifest.sha256(),
            to_download,
            already_valid,
            skipped: Vec::new(),
            required_bytes,
        })
    }

    /// Remove one installed opt-in pack (SPEC-0013-R41).
    ///
    /// Only that asset's version directory and metadata entry are removed; the
    /// CPU runtime, models, indexes, and every other installed asset stay. An
    /// asset that is not installed is a no-op.
    ///
    /// # Errors
    ///
    /// `Io` when the version directory or metadata cannot be written, and
    /// `Busy` while another install runs.
    pub fn remove_pack(&self, id: &AssetId) -> Result<(), ProvisionError> {
        let _lock = InstanceLock::acquire(&self.paths, self.clock.now_unix_s())?;
        let mut metadata = self.snapshot_metadata();
        let Some(position) = metadata.assets.iter().position(|asset| asset.id == *id) else {
            return Ok(());
        };
        let asset = metadata.assets.remove(position);
        if let Some(previous) = metadata.previous.as_mut() {
            previous.assets.retain(|candidate| candidate.id != *id);
            if previous.assets.is_empty() {
                metadata.previous = None;
            }
        }
        cache::write_metadata(&self.paths, &metadata)?;
        self.state().metadata = metadata;
        self.recompute_capabilities(self.sink.as_ref());
        remove_asset_version(&self.paths, asset.class, &asset.id, &asset.version)?;
        Ok(())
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
        self.apply_until(plan, sink, None, Unchanged::OrDownloaded)
    }

    /// [`Self::apply`] that `cancel` ends while it downloads: before a request,
    /// in a request or a read, and in the waits between tries. Once every file is
    /// verified, the change is made (SPEC-0013-R50).
    ///
    /// # Errors
    ///
    /// As [`Self::apply`], and `Cancelled`.
    pub fn apply_cancellable(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
        cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        self.apply_until(plan, sink, Some(cancel), Unchanged::OrDownloaded)
    }

    fn apply_until(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
        cancel: Option<&CancelToken>,
        unchanged: Unchanged,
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
        sink.send(ProvisionEvent::DownloadPlanned {
            bytes: plan.required_bytes,
        });
        let now = self.clock.now_unix_s();
        let cancel = cancel.map(|cancel| {
            let inner = Arc::clone(&self.transport);
            (cancel, Cancellable::new(inner, cancel.clone()))
        });
        let installed = self.install_all(&ordered, sink, now, cancel.as_ref(), unchanged)?;

        // SPEC-0013-R49: before the record names it, a new OCR pack proves
        // itself. One that does not stays out of the set, and the old one in it.
        let held = self.unproved_ocr_pack(plan, &previous);
        let taken = |id: &AssetId| held.is_none_or(|(held, _)| held.id != *id);
        self.note_refusal(plan, held);

        let mut assets = previous.assets.clone();
        // The manifest is authoritative for the classes it selects: an asset of a
        // planned class whose ID is no longer selected is superseded, even when
        // its ID changed with its version (the publisher's `<id>/<version>` form).
        let planned: Vec<(AssetClass, AssetId)> = plan
            .already_valid
            .iter()
            .chain(plan.to_download.iter())
            .filter(|asset| taken(&asset.id))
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
        for asset in plan.already_valid.iter().filter(|asset| taken(&asset.id)) {
            let record = installed_record(asset, now);
            assets.retain(|existing| existing.id != record.id);
            assets.push(record);
        }
        for (asset, _) in installed.iter().filter(|(asset, _)| taken(&asset.id)) {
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

        let held_as = |proof: Proof| {
            held.filter(|(_, why)| *why == proof)
                .map(|(pack, _)| pack.id.clone())
        };
        Ok(ProvisionOutcome {
            installed: installed
                .into_iter()
                .map(|(asset, _)| asset.id)
                .filter(|id| taken(id))
                .collect(),
            verified_sha256,
            bytes_downloaded,
            elapsed_ms,
            capabilities,
            refused: held_as(Proof::Broken),
            unproved: held_as(Proof::CannotTell),
        })
    }

    /// The OCR pack of `plan` that may not take the place of the installed one,
    /// and why (SPEC-0013-R49). A first pack, and one the set names already,
    /// need no proof.
    fn unproved_ocr_pack<'a>(
        &self,
        plan: &'a ProvisionPlan,
        previous: &ProvisionedMetadata,
    ) -> Option<(&'a AssetEntry, Proof)> {
        let new = ocr_pack_of(plan)?;
        if previous.asset(&new.id).is_some() {
            return None;
        }
        let old = previous
            .assets
            .iter()
            .find(|asset| asset.class == AssetClass::OcrPack)?;
        // Not under the state lock: the proof takes seconds, and may ask this
        // provisioner.
        let proof = self.state().proof.clone();
        let verdict = proof.map_or(Proof::CannotTell, |proof| {
            proof.check(
                &self.paths.asset_dir(new.class, &new.id, &new.version),
                &self.paths.asset_dir(old.class, &old.id, &old.version),
            )
        });
        (verdict != Proof::Works).then_some((new, verdict))
    }

    /// Delete the files of a refused pack and note that it was refused; forget an
    /// older note about a pack that was not refused this time (SPEC-0013-R49).
    fn note_refusal(&self, plan: &ProvisionPlan, held: Option<(&AssetEntry, Proof)>) {
        if let Some((pack, Proof::Broken)) = held {
            let note = cache::RefusedPack {
                id: pack.id.clone(),
                version: pack.version.clone(),
                app_version: self.config.app_version.clone(),
            };
            let removed = remove_asset_version(&self.paths, pack.class, &pack.id, &pack.version);
            for result in [removed, cache::write_refused_pack(&self.paths, &note)] {
                if let Err(error) = result {
                    tracing::warn!(
                        kind = error.kind().as_str(),
                        "a refused OCR pack is not put away yet"
                    );
                }
            }
        } else if let Some(pack) = ocr_pack_of(plan)
            && cache::read_refused_pack(&self.paths)
                .is_some_and(|note| note.id == pack.id && note.version == pack.version)
        {
            cache::remove_file_quietly(&self.paths.refused_pack_path());
        }
    }

    /// Whether this version of the app has refused the pack (SPEC-0013-R49).
    #[must_use]
    pub fn is_refused(&self, id: &AssetId, version: &str) -> bool {
        cache::read_refused_pack(&self.paths).is_some_and(|note| {
            note.id == *id && note.version == version && note.app_version == self.config.app_version
        })
    }

    /// Remove the folders that an earlier update left: of replaced OCR and text
    /// packs and of the refused OCR pack, when the installed set does not name
    /// them (SPEC-0013-R49, R52). `opened` is the folder of the text model that
    /// this run of the engine has opened; it stays. Does nothing while another
    /// installation runs.
    pub fn sweep_left_packs(&self, opened: Option<&Path>) {
        // Most starts have nothing to remove, and then the lock is not taken.
        if self.left_packs(opened).is_empty() {
            return;
        }
        let Ok(_lock) = InstanceLock::acquire(&self.paths, self.clock.now_unix_s()) else {
            return;
        };
        for (class, id, version) in self.left_packs(opened) {
            if let Err(error) = cache::retire_asset_version(&self.paths, class, &id, &version) {
                tracing::warn!(kind = error.kind().as_str(), "a left pack stays for now");
            }
        }
    }

    fn left_packs(&self, opened: Option<&Path>) -> Vec<(AssetClass, AssetId, String)> {
        let installed = cache::read_metadata(&self.paths)
            .map(|metadata| metadata.assets)
            .unwrap_or_default();
        let named: Vec<PathBuf> = installed
            .iter()
            .map(|asset| self.paths.asset_dir(asset.class, &asset.id, &asset.version))
            .collect();
        let refused = cache::read_refused_pack(&self.paths)
            .map(|note| (AssetClass::OcrPack, note.id, note.version));
        self.replaced
            .iter()
            .filter(|asset| {
                matches!(
                    asset.class,
                    AssetClass::OcrPack | AssetClass::EmbeddingModel
                )
            })
            .map(|asset| (asset.class, asset.id.clone(), asset.version.clone()))
            .chain(refused)
            .filter(|(class, id, version)| {
                let folder = self.paths.asset_dir(*class, id, version);
                // An empty or torn record names no pack of the class, and the
                // only one that is left may be any of them.
                installed.iter().any(|asset| asset.class == *class)
                    && folder.is_dir()
                    && !named.iter().any(|named| named.starts_with(&folder))
                    && !opened.is_some_and(|opened| opened.starts_with(&folder))
                    && !self.retention.is_live(id, version)
            })
            .collect()
    }

    /// The files of `installed` with a `corrupt` role that `new` names with the
    /// same role, size, and hash, each with its installed path (R52).
    fn still_named<'a>(
        &self,
        new: &'a AssetEntry,
        installed: &InstalledAsset,
        corrupt: &[FileRole],
    ) -> Vec<(&'a AssetFile, PathBuf)> {
        installed
            .files
            .iter()
            .filter(|have| corrupt.contains(&have.role))
            .filter_map(|have| {
                let file = new.files.iter().find(|file| {
                    file.role == have.role && file.bytes == have.bytes && file.sha256 == have.sha256
                })?;
                Some((file, self.paths.installed_file(installed, have)))
            })
            .collect()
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
        let manifest = self.trusted_manifest()?;
        let metadata = self.snapshot_metadata();
        let mut outcomes = Vec::new();
        let mut bytes_downloaded = 0_u64;
        let mut offer: Option<RepairOffer> = None;
        let mut refreshed = metadata.assets.clone();

        let mut repairs = Vec::with_capacity(metadata.assets.len());
        let mut total = 0_u64;
        for installed in &metadata.assets {
            let entry = manifest
                .manifest()
                .assets
                .iter()
                .find(|asset| asset.id == installed.id);
            let replaced = self.replaced.iter().find(|old| old.id == installed.id);
            let corrupt = if entry.is_some() || replaced.is_some() {
                self.corrupt_files(installed)?
            } else {
                Vec::new()
            };
            // What to fetch, from which entry, and where it goes.
            let pending = if let Some(entry) = entry {
                let directory = self.paths.asset_dir(entry.class, &entry.id, &entry.version);
                let files: Vec<_> = entry
                    .files
                    .iter()
                    .filter(|file| corrupt.contains(&file.role))
                    .map(|file| (file, directory.join(relative_file_path(entry, file))))
                    .collect();
                Some((entry, files))
            } else {
                // SPEC-0013-R52: the damaged files of a replaced pack that the
                // manifest still names.
                replaced
                    .and_then(|old| successor_of(manifest.manifest(), old))
                    .map(|new| (new, self.still_named(new, installed, &corrupt)))
                    .filter(|(_, files)| !files.is_empty())
            };
            if let Some((_, files)) = &pending {
                total += files.iter().map(|(file, _)| file.bytes).sum::<u64>();
            }
            repairs.push((installed, corrupt.is_empty(), pending));
        }
        sink.send(ProvisionEvent::DownloadPlanned { bytes: total });

        for (installed, valid, pending) in repairs {
            let Some((entry, files)) = pending else {
                // SPEC-0013-R48: a replaced pack is checked against its record
                // and never fetched; a damaged one has its successor offered.
                let replaced = self.replaced.iter().find(|old| old.id == installed.id);
                if replaced.is_some() && valid {
                    outcomes.push((installed.id.clone(), AssetRepair::Valid));
                    continue;
                }
                let offered = replaced
                    .and_then(|old| successor_of(manifest.manifest(), old))
                    .map_or(&installed.id, |new| &new.id)
                    .clone();
                outcomes.push((
                    installed.id.clone(),
                    AssetRepair::Failed {
                        reason: CapabilityFailure::RepairRequired(installed.id.clone()),
                    },
                ));
                offer = Some(RepairOffer {
                    failure: CapabilityFailure::RepairRequired(offered.clone()),
                    asset: offered,
                });
                continue;
            };

            if valid {
                outcomes.push((installed.id.clone(), AssetRepair::Valid));
                continue;
            }

            // The dependent capability is Provisioning until the repair ends.
            self.demote_to_provisioning(entry.class, sink);

            let context = self.download_context();
            let mut repaired_files = 0_usize;
            let mut repaired_bytes = 0_u64;
            let bytes = files.iter().map(|(file, _)| file.bytes).sum();
            let mut transfer = AssetDownload::new(entry, bytes, sink);
            let fetch_result: Result<(), ProvisionError> = (|| {
                for (file, destination) in files {
                    if let Some(parent) = destination.parent() {
                        fs::create_dir_all(parent).map_err(|error| {
                            ProvisionError::io("creating an asset directory", &error)
                        })?;
                    }
                    transfer.fetch(&context, file)?;
                    let temporary = self.paths.tmp_file(entry, file.role);
                    cache::install_file(&temporary, &destination)?;
                    repaired_files += 1;
                    repaired_bytes = repaired_bytes.saturating_add(file.bytes);
                }
                Ok(())
            })();
            if let Err(error) = fetch_result {
                // Always restore capabilities on error so a failed repair
                // never leaves a capability stuck in `Provisioning`.
                self.recompute_capabilities(sink);
                return Err(error);
            }

            bytes_downloaded = bytes_downloaded.saturating_add(repaired_bytes);
            // A replaced pack was mended from the entry that replaces it.
            let own_entry = entry.id == installed.id;
            let remaining = self.corrupt_files(installed)?;
            if remaining.is_empty() {
                let (sha256, version) = if own_entry {
                    (asset_digest(entry), entry.version.clone())
                } else {
                    (installed_asset_digest(installed), installed.version.clone())
                };
                sink.send(ProvisionEvent::AssetVerified {
                    id: installed.id.clone(),
                    sha256,
                });
                sink.send(ProvisionEvent::AssetInstalled {
                    id: installed.id.clone(),
                    version,
                });
                if let Some(record) = refreshed.iter_mut().find(|asset| asset.id == installed.id) {
                    record.installed_at_unix_s = self.clock.now_unix_s();
                }
                outcomes.push((
                    installed.id.clone(),
                    AssetRepair::Repaired {
                        files: repaired_files,
                        bytes: repaired_bytes,
                    },
                ));
            } else {
                let failed: fn(AssetId) -> CapabilityFailure = if own_entry {
                    CapabilityFailure::AssetCorrupt
                } else {
                    CapabilityFailure::RepairRequired
                };
                outcomes.push((
                    installed.id.clone(),
                    AssetRepair::Failed {
                        reason: failed(installed.id.clone()),
                    },
                ));
                offer = Some(RepairOffer {
                    asset: entry.id.clone(),
                    failure: failed(entry.id.clone()),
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
    /// A bundle is a ZIP whose entries are named by lowercase SHA-256 hex. An
    /// entry is installed only when its name and computed SHA-256 both equal a
    /// file of the trusted manifest; every other entry is reported as ignored.
    /// An asset is installed only when every one of its files is present, so a
    /// partial asset is never activated.
    ///
    /// # Errors
    ///
    /// `BundleRejected` for a malformed, escaping, or duplicate-entry archive,
    /// `ChecksumMismatch` for an entry named by a pinned digest that does not
    /// hash to it, and the same I/O failures as a download.
    pub fn import_bundle(&self, path: &Path) -> Result<BundleOutcome, ProvisionError> {
        let _lock = InstanceLock::acquire(&self.paths, self.clock.now_unix_s())?;
        let entries = bundle::read_bundle(path)?;
        let verified = self.trusted_manifest()?;
        let manifest = verified.manifest().clone();
        // SPEC-0013-R25 applies to a bundle exactly as it does to a download.
        self.check_licences(manifest.assets.iter())?;

        let by_name: std::collections::HashMap<&str, &crate::BundleEntry> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry))
            .collect();

        // Validate every entry whose name is a digest the manifest pins. A
        // pinned name with different bytes is tampering, not an ignorable
        // extra.
        for asset in &manifest.assets {
            for file in &asset.files {
                let name = sha256_hex(&file.sha256);
                let Some(entry) = by_name.get(name.as_str()) else {
                    continue;
                };
                let digest: [u8; 32] = Sha256::digest(&entry.bytes).into();
                if entry.bytes.len() as u64 != file.bytes || digest != file.sha256 {
                    return Err(ProvisionError::ChecksumMismatch {
                        asset: asset.id.clone(),
                        role: file.role,
                    });
                }
            }
        }

        let now = self.clock.now_unix_s();
        let mut installed = Vec::new();
        let mut installed_names = std::collections::HashSet::new();
        let mut bytes_installed = 0_u64;
        for asset in &manifest.assets {
            // A partial asset is skipped as a whole; its entries stay ignored.
            if asset
                .files
                .iter()
                .any(|file| !by_name.contains_key(sha256_hex(&file.sha256).as_str()))
            {
                continue;
            }
            let asset_dir = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
            let mut files = Vec::new();
            for file in &asset.files {
                let name = sha256_hex(&file.sha256);
                let entry = by_name
                    .get(name.as_str())
                    .expect("every file was checked present");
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
                installed_names.insert(name);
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
        let ignored: Vec<String> = entries
            .iter()
            .filter(|entry| !installed_names.contains(&entry.name))
            .map(|entry| entry.name.clone())
            .collect();

        let previous = self.snapshot_metadata();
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
        let mut record = index
            .bundles
            .iter()
            .find(|bundle| bundle.bundle_id == manifest.manifest_id)
            .cloned()
            .unwrap_or(BundleRecord {
                bundle_id: manifest.manifest_id.clone(),
                manifest_sha256: verified.sha256(),
                assets: Vec::new(),
            });
        for asset in &installed {
            if !record
                .assets
                .iter()
                .any(|known| known.id == asset.id && known.version == asset.version)
            {
                record.assets.push(BundleAssetRef {
                    id: asset.id.clone(),
                    class: asset.class,
                    version: asset.version.clone(),
                });
            }
        }
        index
            .bundles
            .retain(|bundle| bundle.bundle_id != manifest.manifest_id);
        index.bundles.push(record);
        index
            .bundles
            .sort_by(|left, right| left.bundle_id.cmp(&right.bundle_id));
        cache::write_bundle_index(&self.paths, &index)?;
        self.state().bundles = index;

        let capabilities = self.recompute_capabilities(&());
        Ok(BundleOutcome {
            bundle: BundleId(manifest.manifest_id),
            installed: installed.into_iter().map(|asset| asset.id).collect(),
            ignored,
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
    /// Every asset the cached manifest and the list of replaced packs name is
    /// hashed; only files that verify are recorded, and the affected
    /// capabilities stay `Provisioning` until a later verification succeeds.
    ///
    /// # Errors
    ///
    /// `ManifestInvalid`, `ManifestRejected`, or `ManifestUnavailable` when no
    /// trusted manifest can be read, plus `Io`.
    pub fn rebuild_from_cache(&self) -> Result<InstalledSet, ProvisionError> {
        let manifest = self.trusted_manifest()?;
        let now = self.clock.now_unix_s();
        let named = &manifest.manifest().assets;
        // SPEC-0013-R48: a replaced pack that is complete goes first. With the
        // pack that replaces it also complete, a change was not proved, because
        // a proved one deletes the old files (R49).
        let replaced: Vec<(&AssetEntry, InstalledAsset)> = self
            .replaced
            .iter()
            .filter(|old| named.iter().all(|new| new.id != old.id))
            .filter_map(|old| Some((old, self.complete_record(old, now)?)))
            .collect();
        let mut assets: Vec<InstalledAsset> = named
            .iter()
            .filter(|new| !replaced.iter().any(|(old, _)| takes_the_place_of(new, old)))
            .filter_map(|new| self.complete_record(new, now))
            .collect();
        assets.extend(replaced.into_iter().map(|(_, record)| record));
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
            sources: &self.config.sources,
            paths: &self.paths,
            after_body,
            replaced: &self.replaced,
            cancel: None,
        }
    }

    /// The record of an asset whose every file is in the cache and hashes
    /// correctly.
    fn complete_record(&self, asset: &AssetEntry, now: u64) -> Option<InstalledAsset> {
        let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
        asset
            .files
            .iter()
            .all(|file| {
                let path = directory.join(relative_file_path(asset, file));
                file_matches(&path, file.bytes, &file.sha256)
            })
            .then(|| installed_record(asset, now))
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
        cancel: Option<&(&CancelToken, Cancellable)>,
        unchanged: Unchanged,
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
                    .push(self.install_one(asset, sink, now, cancel, unchanged));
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
                            let outcome = self.install_one(asset, sink, now, cancel, unchanged);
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

    /// The bytes of the `missing` files of `asset` that no installed pack has
    /// with the right size (R51). The apply checks the hash.
    fn bytes_to_download(&self, asset: &AssetEntry, missing: &[FileRole]) -> u64 {
        let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
        asset
            .files
            .iter()
            .filter(|file| missing.contains(&file.role))
            .filter(|file| {
                let destination = directory.join(relative_file_path(asset, file));
                !self
                    .installed_copies(asset.class, file, &destination)
                    .iter()
                    .any(|path| has_size(path, file.bytes))
            })
            .map(|file| file.bytes)
            .fold(0_u64, u64::saturating_add)
    }

    /// Where the installed set records the bytes of `file` in a pack of `class`,
    /// other than at `destination` itself.
    fn installed_copies(
        &self,
        class: AssetClass,
        file: &AssetFile,
        destination: &Path,
    ) -> Vec<PathBuf> {
        let state = self.state();
        let packs = state.metadata.assets.iter();
        packs
            .filter(|pack| pack.class == class)
            .flat_map(|pack| {
                pack.files
                    .iter()
                    .filter(|have| have.bytes == file.bytes && have.sha256 == file.sha256)
                    .map(|have| self.paths.installed_file(pack, have))
            })
            .filter(|path| path != destination)
            .collect()
    }

    /// Install `file` from an installed pack that has it (R51). `false` when
    /// it has to be downloaded.
    fn take_installed(
        &self,
        asset: &AssetEntry,
        file: &AssetFile,
        destination: &Path,
        unchanged: Unchanged,
    ) -> Result<bool, ProvisionError> {
        let scratch = self.paths.taken_file(asset, file.role);
        let sources = self.installed_copies(asset.class, file, destination);
        let installed_has_it = !sources.is_empty();
        for source in sources {
            if link_or_copy(&source, &scratch) && file_matches(&scratch, file.bytes, &file.sha256) {
                cache::install_file(&scratch, destination)?;
                return Ok(true);
            }
            cache::remove_file_quietly(&scratch);
        }
        if installed_has_it && unchanged == Unchanged::MustBeTaken {
            return Err(ProvisionError::ChecksumMismatch {
                asset: asset.id.clone(),
                role: file.role,
            });
        }
        Ok(false)
    }

    /// Fetch and install the missing files of one asset.
    fn install_one(
        &self,
        asset: &AssetEntry,
        sink: &dyn ProvisionEventSink,
        now: u64,
        cancel: Option<&(&CancelToken, Cancellable)>,
        unchanged: Unchanged,
    ) -> Result<(InstalledAsset, u64), ProvisionError> {
        let after_body = || {
            self.hit(CrashPoint::AfterDownload);
        };
        let mut context = self.download_context_with(Some(&after_body));
        if let Some((token, transport)) = cancel {
            context.cancel = Some(token);
            context.transport = transport;
        }
        let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
        let mut files = Vec::with_capacity(asset.files.len());
        let mut downloaded = 0_u64;
        let mut planned: Vec<_> = asset
            .files
            .iter()
            .map(|file| {
                let relative = relative_file_path(asset, file);
                let destination = directory.join(&relative);
                let missing = !file_matches(&destination, file.bytes, &file.sha256);
                (file, relative, destination, missing)
            })
            .collect();
        // R51: taken before the first request of the pack. What is left in
        // `missing` is downloaded.
        for (file, _, destination, missing) in &mut planned {
            if *missing {
                *missing = !self.take_installed(asset, file, destination, unchanged)?;
            }
        }
        let bytes = planned
            .iter()
            .filter(|(_, _, _, missing)| *missing)
            .map(|(file, _, _, _)| file.bytes)
            .sum();
        let mut transfer = AssetDownload::new(asset, bytes, sink);

        for (file, relative, destination, missing) in planned {
            if missing {
                let temporary = self.paths.tmp_file(asset, file.role);
                transfer.fetch(&context, file)?;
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
            // SPEC-0013-R52: the running engine may still open a replaced text
            // pack. A later start removes it.
            let kept_text = asset.class == AssetClass::EmbeddingModel
                && self.replaced.iter().any(|old| old.id == asset.id);
            if still_active || kept_text || self.retention.is_live(&asset.id, &asset.version) {
                continue;
            }
            let directory = self.paths.asset_dir(asset.class, &asset.id, &asset.version);
            let shadows_a_live_asset = active_dirs
                .iter()
                .any(|live| *live != directory && live.starts_with(&directory));
            if shadows_a_live_asset {
                continue;
            }
            cache::retire_asset_version(&self.paths, asset.class, &asset.id, &asset.version)?;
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

    fn trusted_manifest(&self) -> Result<VerifiedManifest, ProvisionError> {
        if let Some(manifest) = self.state().manifest.clone() {
            return Ok(manifest);
        }
        self.load_manifest()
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

/// Compact the duplicated model directory an earlier build left in the cache
/// (SPEC-0013 §4.6).
///
/// The version directory already ends in the model revision, so the
/// `models/<kind>/<name>/<revision>/` prefix recorded under it is duplication.
/// Compaction moves those files to the version root and rewrites their
/// `rel_path` in `provisioned.json`, one asset at a time and atomically.
///
/// Best effort: a busy cache (another provisioner), a file mapped by a running
/// model, or a read-only directory leaves that asset as it was. The old layout
/// resolves, so the app still opens; the next start retries. A set with a
/// pending rollback is left alone, because compacting it would invalidate the
/// rollback paths; the next successful apply clears `previous`.
fn compact_model_layout(
    paths: &AssetPaths,
    metadata: ProvisionedMetadata,
    now: u64,
) -> ProvisionedMetadata {
    match try_compact_model_layout(paths, &metadata, now) {
        Ok(compacted) => compacted,
        Err(error) => {
            tracing::warn!(
                kind = error.kind().as_str(),
                "asset cache layout compaction skipped"
            );
            metadata
        }
    }
}

fn try_compact_model_layout(
    paths: &AssetPaths,
    metadata: &ProvisionedMetadata,
    now: u64,
) -> Result<ProvisionedMetadata, ProvisionError> {
    if metadata.previous.is_some()
        || metadata
            .assets
            .iter()
            .all(|asset| cache::recorded_model_root(asset).is_none())
    {
        return Ok(metadata.clone());
    }
    let _lock = match InstanceLock::acquire(paths, now) {
        Ok(lock) => lock,
        Err(ProvisionError::Busy) => return Ok(metadata.clone()),
        Err(error) => return Err(error),
    };

    let mut compacted = metadata.clone();
    for index in 0..compacted.assets.len() {
        if let Err(error) = compact_asset_layout(paths, &mut compacted, index) {
            tracing::warn!(
                kind = error.kind().as_str(),
                "asset cache layout compaction left one asset unchanged"
            );
        }
    }
    Ok(compacted)
}

/// Move one asset's files out of a repeated model directory and record it.
fn compact_asset_layout(
    paths: &AssetPaths,
    metadata: &mut ProvisionedMetadata,
    index: usize,
) -> Result<(), ProvisionError> {
    let asset = metadata.assets[index].clone();
    let Some(root) = cache::recorded_model_root(&asset) else {
        return Ok(());
    };
    let directory = paths.asset_dir(asset.class, &asset.id, &asset.version);
    let mut updated = asset.clone();
    let mut moves = Vec::new();

    for file in &mut updated.files {
        let Some(desired) = cache::relative_to_root(&file.rel_path, root) else {
            continue;
        };
        let desired = desired.to_owned();
        let from = directory.join(&file.rel_path);
        let to = directory.join(&desired);
        if from == to {
            continue;
        }
        if to.is_file() {
            // A previous run moved the file but crashed before the metadata
            // write; the record only needs the new path.
            if file_matches(&to, file.bytes, &file.sha256) {
                file.rel_path = desired;
                continue;
            }
            return Ok(());
        }
        if !file_matches(&from, file.bytes, &file.sha256) {
            // Missing or corrupt: the normal repair path owns this asset.
            return Ok(());
        }
        moves.push((from, to));
        file.rel_path = desired;
    }
    if updated.files == asset.files {
        return Ok(());
    }

    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (from, to) in &moves {
        let moved = match to.parent() {
            Some(parent) => fs::create_dir_all(parent).and_then(|()| fs::rename(from, to)),
            None => fs::rename(from, to),
        };
        if let Err(error) = moved {
            roll_back_moves(&done);
            return Err(ProvisionError::io("compacting an asset directory", &error));
        }
        done.push((from.clone(), to.clone()));
    }

    metadata.assets[index] = updated;
    if let Err(error) = cache::write_metadata(paths, metadata) {
        metadata.assets[index] = asset;
        roll_back_moves(&done);
        return Err(error);
    }
    cache::prune_empty_dirs(&directory);
    Ok(())
}

/// Undo the renames of a compaction that could not be recorded.
fn roll_back_moves(moves: &[(PathBuf, PathBuf)]) {
    for (from, to) in moves.iter().rev() {
        let _ = fs::rename(to, from);
    }
}

/// What an apply does with a file that an installed pack has and that cannot
/// be taken from it (SPEC-0013-R51, R52).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Unchanged {
    OrDownloaded,
    /// The apply ends before the first request of the pack.
    MustBeTaken,
}

/// Put the content of `from` at `scratch`: a hard link, or a copy where the
/// drive has none.
fn link_or_copy(from: &Path, scratch: &Path) -> bool {
    cache::remove_file_quietly(scratch);
    // A copy onto a link that stayed would write into the installed file.
    if scratch.exists() {
        return false;
    }
    if let Some(parent) = scratch.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    fs::hard_link(from, scratch).is_ok() || fs::copy(from, scratch).is_ok()
}

/// The asset of the manifest that takes the place of a replaced one: the same
/// class, for the same provider and platform.
fn successor_of<'a>(manifest: &'a AssetManifest, old: &AssetEntry) -> Option<&'a AssetEntry> {
    manifest
        .assets
        .iter()
        .find(|new| takes_the_place_of(new, old))
}

fn takes_the_place_of(new: &AssetEntry, old: &AssetEntry) -> bool {
    new.class == old.class
        && new.provider == old.provider
        && new.platform.os == old.platform.os
        && new.platform.arch == old.platform.arch
}

/// Whether `new` runs the model of `old` (SPEC-0013-R52): only what describes
/// the model may differ.
fn same_model(new: &AssetEntry, old: &AssetEntry) -> bool {
    let model = |asset: &AssetEntry| -> BTreeSet<(FileRole, u64, [u8; 32])> {
        let described = |role| {
            matches!(
                role,
                FileRole::ModelJson
                    | FileRole::Parity
                    | FileRole::License
                    | FileRole::Notice
                    | FileRole::ThirdPartyNotice
            )
        };
        asset
            .files
            .iter()
            .filter(|file| !described(file.role))
            .map(|file| (file.role, file.bytes, file.sha256))
            .collect()
    };
    takes_the_place_of(new, old) && model(new) == model(old)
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

/// The advisory single-instance lock (§5.7), backed by an OS advisory file
/// lock (`File::try_lock`) so a process crash releases it immediately without
/// a 24-hour lockout or a TOCTOU race, while still honouring legacy
/// timestamp-only lock files.
struct InstanceLock {
    file: Option<fs::File>,
    path: PathBuf,
}

impl InstanceLock {
    fn acquire(paths: &AssetPaths, now: u64) -> Result<Self, ProvisionError> {
        let path = paths.lock_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                ProvisionError::io("creating the provisioning lock directory", &error)
            })?;
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| ProvisionError::io("taking the provisioning lock", &error))?;
        match file.try_lock() {
            Ok(()) => {
                use std::io::{Read, Seek, SeekFrom, Write};
                let mut existing = String::new();
                let _ = file.read_to_string(&mut existing);
                let trimmed = existing.trim();
                // A lock file written by this implementation carries `pid=` and
                // is guarded by `try_lock()`, so reaching here proves the prior
                // holder exited. A bare timestamp file (no `pid=`) falls back
                // to the age check for backwards compatibility.
                if !trimmed.is_empty()
                    && !trimmed.contains("pid=")
                    && let Ok(started) = trimmed.parse::<u64>()
                    && now.saturating_sub(started) < LOCK_MAX_AGE_SECS
                {
                    return Err(ProvisionError::Busy);
                }
                let _ = file.set_len(0);
                let _ = file.seek(SeekFrom::Start(0));
                let _ = writeln!(file, "{now} pid={}", std::process::id());
                Ok(Self {
                    file: Some(file),
                    path,
                })
            }
            Err(fs::TryLockError::WouldBlock) => Err(ProvisionError::Busy),
            Err(fs::TryLockError::Error(error)) => {
                Err(ProvisionError::io("taking the provisioning lock", &error))
            }
        }
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // Release the handle before removing the file (required on Windows).
        let _ = self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests;
