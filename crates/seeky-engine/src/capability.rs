//! Engine-side capability wiring (SPEC-0013-R17, R18, R20, R21).
//!
//! The provisioner owns the capability value: it derives the states from the
//! installed set and the parity result, and emits exactly one
//! `CapabilityChanged` per transition through the sink it was opened with
//! (WP-6.2). The engine reads that value, tells the provisioner what
//! parity-on-load found, and hands it the forwarding sink the shell
//! implements. No v1 `Engine` method, `EngineStatus` field, or `EngineEvents`
//! method changes: the provisioner-owned sink is the only path for provisioning
//! events, and the public engine-level `Capabilities` surface is API v2
//! (SPEC-0013-R31).
//!
//! Filename and lexical search need no asset and are ready from the first
//! start ([ADR-0018](../../../docs/adr/0018-lexical-first-availability.md)),
//! so the engine reports them ready even when no provisioner is attached.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use std::collections::HashSet;

use seeky_core::{
    ActiveModelDescriptor, AssetClass, AssetEntry, AssetId, CancelToken, CapabilityKind,
    CapabilityState, DependencyLicense, FileRole, PlatformArch, PlatformOs, PlatformReq,
    ProvisionCapabilities, SpaceRecipe, ThirdPartyNotices,
};
use seeky_provision::{
    InstalledAssets, LicenseGate, NoticesError, OcrPackProof, OcrUpdateDue, ProvisionError,
    ProvisionEvent, ProvisionEventSink, ProvisionOperation, ProvisionOutcome, ProvisionPlan,
    ProvisionSnapshot, Provisioner, RepairOutcome, SemanticParity, TargetProfile, build_notices,
    embedded_manifest_bytes, parse_manifest,
};
use seeky_store::GenerationSnapshot;

/// One optional pack the settings surface may offer (SPEC-0014-R46).
///
/// The value is path-free: an asset identifier, the capability kind, the
/// manifest's download size, and the SPDX licence. `license_file` and
/// `notice_file` stay in the manifest. A pack that the installed build's
/// manifest does not name is absent, not rendered as unavailable.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionalPack {
    /// Manifest asset identifier. Not a filesystem path (SPEC-0013-R11).
    pub id: String,
    /// `"ocr"` or `"visual"`.
    pub kind: String,
    /// Sum of the manifest file sizes, in bytes. Nothing is downloaded.
    pub bytes: u64,
    /// Installed size on disk in bytes (SPEC-0014-R80, SPEC-0013-R45).
    /// Raw-file packs install the exact bytes they download.
    #[serde(default)]
    pub installed_bytes: u64,
    /// SPDX licence expression from the manifest. Not a path.
    pub spdx: String,
    /// Whether the provisioner reports the asset installed. Default is off.
    pub installed: bool,
    /// The manifest platform, used by the engine to hide packs for another OS
    /// or architecture. Not part of the shell's path-free projection.
    #[serde(skip)]
    pub platform: Option<PlatformReq>,
}

impl OptionalPack {
    /// Whether this pack's manifest entry can run on `os`/`arch`.
    #[must_use]
    pub fn is_for(&self, os: PlatformOs, arch: PlatformArch) -> bool {
        self.platform.as_ref().is_none_or(|platform| {
            (platform.os == PlatformOs::Any || platform.os == os)
                && (platform.arch == PlatformArch::Any || platform.arch == arch)
        })
    }
}

/// One asset of the first-run default set, as the shell renders it.
///
/// Path-free by construction: the asset ID, its class token, the version, the
/// SPDX licence, the declared bytes, and whether the installed set already holds
/// it (SPEC-0013-R11, R6, R43). The digest and the manifest's file path stay in
/// the manifest: the shell names an asset, never a file.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultSetRow {
    /// Manifest asset identifier.
    pub id: String,
    /// `runtime`, `embedding-model`, or `reranker-model`.
    pub class: String,
    /// The asset version, for display only.
    pub version: String,
    /// SPDX licence expression from the manifest.
    pub spdx: String,
    /// Sum of the manifest file sizes, in bytes.
    pub bytes: u64,
    /// Whether the installed set already holds this asset.
    pub installed: bool,
}

/// One asset the manifest names but this machine cannot run (SPEC-0013-R7).
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultSetSkipped {
    /// Manifest asset identifier.
    pub id: String,
    /// `platform_mismatch` or `hardware_mismatch`.
    pub reason: String,
}

/// The first-run default set a plan would install (SPEC-0013 §5.1, R6, R43).
///
/// It answers "what is missing, how big is it, and under which licence", so the
/// Folders screen can show the plan before anything is downloaded. ADR-0018:
/// nothing here gates the app — filename and lexical search are already usable.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultSetPlan {
    /// The manifest the plan was made from.
    pub manifest_id: String,
    /// One row per asset of the default set, ordered by asset ID.
    pub rows: Vec<DefaultSetRow>,
    /// Assets this plan would download.
    pub download_count: usize,
    /// Bytes still to fetch, excluding the free-space margin.
    pub download_bytes: u64,
    /// Assets the manifest names but this machine cannot run, with the reason
    /// token (`platform_mismatch`, `hardware_mismatch`).
    pub skipped: Vec<DefaultSetSkipped>,
}

impl DefaultSetPlan {
    /// Whether the installed set already holds everything the plan needs.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.download_count == 0
    }
}

/// Project one provisioner plan into the path-free first-run view.
#[must_use]
pub fn default_set_plan_of(plan: &ProvisionPlan) -> DefaultSetPlan {
    let installing: HashSet<&str> = plan
        .to_download
        .iter()
        .map(|asset| asset.id.as_str())
        .collect();
    let mut rows: Vec<DefaultSetRow> = plan
        .to_download
        .iter()
        .chain(plan.already_valid.iter())
        .map(|asset| DefaultSetRow {
            id: asset.id.to_string(),
            class: asset.class.as_str().to_owned(),
            version: asset.version.clone(),
            spdx: asset.license.spdx.clone(),
            bytes: asset.total_bytes().unwrap_or(u64::MAX),
            installed: !installing.contains(asset.id.as_str()),
        })
        .collect();
    rows.sort_by(|left, right| left.id.cmp(&right.id));
    DefaultSetPlan {
        manifest_id: plan.manifest_id.clone(),
        rows,
        download_count: plan.to_download.len(),
        download_bytes: plan.required_bytes,
        skipped: plan
            .skipped
            .iter()
            .map(|skipped| DefaultSetSkipped {
                id: skipped.id.to_string(),
                reason: skipped.reason.as_str().to_owned(),
            })
            .collect(),
    }
}

/// Optional packs named by a manifest (SPEC-0014-R46).
///
/// The settings packs are the CPU OCR pack, the visual pack, and the WebGPU
/// execution-provider pack. Every other class is ignored. The list is ordered
/// by kind, then asset id. An asset whose sizes overflow `u64` is omitted
/// rather than wrapping.
#[must_use]
pub fn optional_packs_of(assets: &[AssetEntry], installed: &HashSet<String>) -> Vec<OptionalPack> {
    let mut packs = Vec::new();
    for asset in assets {
        let kind = match asset.class {
            AssetClass::OcrPack => "ocr",
            AssetClass::VisualPack => "visual",
            AssetClass::RerankerModel => "rerank",
            AssetClass::ExecutionProvider if asset.provider.eq_ignore_ascii_case("webgpu") => {
                "webgpu"
            }
            _ => continue,
        };
        let Some(bytes) = asset.total_bytes() else {
            continue;
        };
        packs.push(OptionalPack {
            id: asset.id.to_string(),
            kind: kind.to_owned(),
            bytes,
            installed_bytes: bytes,
            spdx: asset.license.spdx.clone(),
            installed: installed.contains(asset.id.as_str()),
            platform: Some(asset.platform.clone()),
        });
    }
    packs.sort_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| left.id.cmp(&right.id))
    });
    packs
}

/// Optional packs of the manifest compiled into this build.
///
/// Reads the embedded bytes only. It does not open a socket and does not
/// change the OCR capability (ADR-0049).
#[must_use]
pub fn optional_packs_from_embedded() -> Vec<OptionalPack> {
    let Some(bytes) = embedded_manifest_bytes(seeky_provision::DEFAULT_CHANNEL) else {
        return Vec::new();
    };
    let Ok(manifest) = parse_manifest(bytes) else {
        return Vec::new();
    };
    optional_packs_of(&manifest.assets, &HashSet::new())
}

/// Notices for the embedded manifest when no provisioner is attached.
///
/// Installed assets are empty: nothing has been provisioned. `dependencies`
/// are the compiled-in licences the caller supplies. The document is the same
/// builder `Provisioner::notices` uses (SPEC-0013-R26).
///
/// # Errors
///
/// [`NoticesError::NoVerifiedManifest`] when this build has no embedded
/// manifest, and [`NoticesError::Violation`] when a dependency fails the
/// ADR-0022 gate.
pub fn notices_from_embedded(
    dependencies: &[DependencyLicense],
) -> Result<ThirdPartyNotices, NoticesError> {
    let bytes = embedded_manifest_bytes(seeky_provision::DEFAULT_CHANNEL)
        .ok_or(NoticesError::NoVerifiedManifest)?;
    let manifest = parse_manifest(bytes).map_err(|_| NoticesError::NoVerifiedManifest)?;
    build_notices(&manifest.manifest_id, &[], dependencies, LicenseGate::new())
        .map_err(NoticesError::from)
}

/// What an installation can do before any asset exists (SPEC-0013-R17).
///
/// Everything else is `Unavailable` until the provisioner derives it from a
/// verified installed set; semantic and rerank additionally need a passed
/// parity-on-load (SPEC-0005-R17).
#[must_use]
pub fn lexical_first_capabilities() -> ProvisionCapabilities {
    ProvisionCapabilities::new([
        (CapabilityKind::Filename, CapabilityState::Ready),
        (CapabilityKind::Lexical, CapabilityState::Ready),
    ])
}

/// What the engine needs from provisioning (SPEC-0013-R17, R18).
///
/// Implemented by [`seeky_provision::Provisioner`] and by test fakes. The
/// engine never invents a capability state: it reads this value and reports
/// the parity result back, so the provisioner stays the single source of truth
/// and of the transition events.
pub trait ProvisionStatusSource: Send + Sync + 'static {
    /// The current capability value (R18).
    fn capabilities(&self) -> ProvisionCapabilities;
    /// Report parity-on-load for the installed semantic assets
    /// (SPEC-0005-R17, SPEC-0013-R17).
    fn set_semantic_parity(&self, parity: SemanticParity);
    /// The capability value plus path-free installed coverage (R17-R19).
    ///
    /// The default keeps the capability value and reports no coverage, so a
    /// test double that only knows capabilities stays valid; the real
    /// [`Provisioner`] overrides it with its installed set.
    fn snapshot(&self) -> ProvisionSnapshot {
        ProvisionSnapshot {
            capabilities: self.capabilities(),
            coverage: Vec::new(),
        }
    }

    /// The deterministic notices document (SPEC-0013-R26).
    ///
    /// The default is "no manifest", so a test double that only knows
    /// capabilities stays valid. [`Provisioner`] forwards to
    /// [`Provisioner::notices`].
    fn notices(
        &self,
        _dependencies: &[DependencyLicense],
    ) -> Result<ThirdPartyNotices, NoticesError> {
        Err(NoticesError::NoVerifiedManifest)
    }

    /// Optional packs with size and licence (SPEC-0014-R46).
    ///
    /// The default is an empty list: a pack the source does not name is not
    /// invented. Nothing is downloaded.
    fn optional_packs(&self) -> Vec<OptionalPack> {
        Vec::new()
    }

    /// Plan one opt-in pack by provider (SPEC-0013-R39–R41).
    ///
    /// The default refuses: a test double that only knows capabilities does
    /// not pretend to install a pack.
    fn plan_pack(
        &self,
        _profile: &TargetProfile,
        _provider: &str,
    ) -> Result<ProvisionPlan, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Plan the opt-in CPU reranker pack (WP-4.8, D-0177).
    fn plan_reranker_pack(
        &self,
        _profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Install a pack plan atomically (SPEC-0013-R41).
    fn install_pack(
        &self,
        _plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Plan the first-run default set for a target profile (SPEC-0013-R6,
    /// R43).
    ///
    /// The default refuses: a test double that only knows capabilities does not
    /// pretend to plan an install.
    fn plan_default_set(&self, _profile: &TargetProfile) -> Result<ProvisionPlan, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// The default set as the interface shows it (SPEC-0014-R157); never
    /// applied.
    fn plan_default_set_to_show(
        &self,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.plan_default_set(profile)
    }

    /// Attach what proves a new OCR pack (SPEC-0013-R49).
    fn set_ocr_pack_proof(&self, _proof: Arc<dyn OcrPackProof>) {}

    /// Remove what an earlier update left (SPEC-0013-R49, R52). `opened` is the
    /// folder of the text model that this run of the engine has opened.
    fn sweep_left_packs(&self, _opened: Option<&Path>) {}

    /// Whether the installed text pack is to be renewed (SPEC-0013-R52).
    fn text_renewal_due(&self) -> bool {
        false
    }

    /// Install the new text pack of the same model, and nothing else
    /// (SPEC-0013-R52).
    fn renew_text_pack(
        &self,
        _profile: &TargetProfile,
        _cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// The update of a replaced OCR pack that is due (SPEC-0013-R50).
    fn ocr_update_due(&self, _profile: &TargetProfile) -> Option<OcrUpdateDue> {
        None
    }

    /// Plan the update of a replaced OCR pack: that pack and nothing else.
    fn plan_ocr_update(&self, _profile: &TargetProfile) -> Result<ProvisionPlan, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Apply that plan; `cancel` ends the download.
    fn apply_ocr_update(
        &self,
        _plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
        _cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Download, verify, and install a default-set plan (SPEC-0013-R8-R11).
    fn apply_default_set(
        &self,
        _plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Verify installed assets and re-download missing or corrupt files
    /// without touching valid ones (SPEC-0013-R12, SPEC-0014-R61).
    fn repair(&self, _sink: &dyn ProvisionEventSink) -> Result<RepairOutcome, ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// Remove one installed pack (SPEC-0013-R41).
    fn remove_pack(&self, _id: &AssetId) -> Result<(), ProvisionError> {
        Err(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })
    }

    /// The installed WebGPU plugin path, when the pack is present
    /// (SPEC-0012-R39).
    fn webgpu_library(&self) -> Option<PathBuf> {
        None
    }

    /// The installed ONNX Runtime library, resolved by asset ID
    /// (SPEC-0013-R22, R43).
    ///
    /// The default is `None`, so a test double that only knows capabilities
    /// keeps working; the real [`Provisioner`] answers from the installed set.
    fn runtime_library(&self) -> Option<PathBuf> {
        None
    }

    /// The installed model pack directory, resolved by asset ID
    /// (SPEC-0013-R22).
    fn model_dir(&self) -> Option<PathBuf> {
        None
    }

    /// The installed PDFium library, resolved by asset ID (SPEC-0013-R22).
    fn pdfium_library(&self) -> Option<PathBuf> {
        None
    }

    /// The installed reranker pack directory, resolved by asset ID (WP-4.8, D-0177).
    fn rerank_model_dir(&self) -> Option<PathBuf> {
        None
    }
}

impl ProvisionStatusSource for Provisioner {
    fn capabilities(&self) -> ProvisionCapabilities {
        Provisioner::capabilities(self)
    }

    fn set_semantic_parity(&self, parity: SemanticParity) {
        Provisioner::set_semantic_parity(self, parity);
    }

    fn plan_default_set_to_show(
        &self,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        let manifest = self.manifest().ok_or(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })?;
        Provisioner::plan_to_show(self, &manifest, profile)
    }

    fn set_ocr_pack_proof(&self, proof: Arc<dyn OcrPackProof>) {
        Provisioner::set_ocr_pack_proof(self, proof);
    }

    fn sweep_left_packs(&self, opened: Option<&Path>) {
        Provisioner::sweep_left_packs(self, opened);
    }

    fn text_renewal_due(&self) -> bool {
        Provisioner::text_renewal_due(self)
    }

    fn renew_text_pack(
        &self,
        profile: &TargetProfile,
        cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Provisioner::renew_text_pack(self, profile, cancel)
    }

    fn ocr_update_due(&self, profile: &TargetProfile) -> Option<OcrUpdateDue> {
        Provisioner::ocr_update_due(self, profile)
    }

    fn plan_ocr_update(&self, profile: &TargetProfile) -> Result<ProvisionPlan, ProvisionError> {
        let manifest = self.manifest().ok_or(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })?;
        self.plan_optional_pack(&manifest, profile, AssetClass::OcrPack, "cpu")
    }

    fn apply_ocr_update(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
        cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        self.apply_cancellable(plan, sink, cancel)
    }

    fn snapshot(&self) -> ProvisionSnapshot {
        Provisioner::snapshot(self)
    }

    fn notices(
        &self,
        dependencies: &[DependencyLicense],
    ) -> Result<ThirdPartyNotices, NoticesError> {
        // SPEC-0013-R26: the engine forwards the provisioner's document. The
        // licence gate is the provisioner's own (R25). No download.
        Provisioner::notices(self, dependencies, self.license_gate())
    }

    fn optional_packs(&self) -> Vec<OptionalPack> {
        let installed = self
            .installed_set()
            .assets
            .iter()
            .map(|asset| asset.id.as_str().to_owned())
            .collect();
        // SPEC-0013-R48: an installed replaced pack is a row like any other.
        optional_packs_of(&self.listed_assets(), &installed)
    }

    fn plan_pack(
        &self,
        profile: &TargetProfile,
        provider: &str,
    ) -> Result<ProvisionPlan, ProvisionError> {
        let manifest = self.manifest().ok_or(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })?;
        Provisioner::plan_pack(self, &manifest, profile, provider)
    }

    fn plan_reranker_pack(&self, profile: &TargetProfile) -> Result<ProvisionPlan, ProvisionError> {
        let manifest = self.manifest().ok_or(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })?;
        Provisioner::plan_reranker_pack(self, &manifest, profile)
    }

    fn install_pack(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Provisioner::apply(self, plan, sink)
    }

    fn remove_pack(&self, id: &AssetId) -> Result<(), ProvisionError> {
        Provisioner::remove_pack(self, id)
    }

    fn plan_default_set(&self, profile: &TargetProfile) -> Result<ProvisionPlan, ProvisionError> {
        let manifest = self.manifest().ok_or(ProvisionError::ManifestUnavailable {
            asset: None,
            status: None,
        })?;
        Provisioner::plan(self, &manifest, profile)
    }

    fn apply_default_set(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        Provisioner::apply(self, plan, sink)
    }

    fn repair(&self, sink: &dyn ProvisionEventSink) -> Result<RepairOutcome, ProvisionError> {
        Provisioner::repair(self, sink)
    }

    fn webgpu_library(&self) -> Option<PathBuf> {
        let installed = self.installed_set();
        let asset = installed.assets.iter().find(|asset| {
            asset.class == AssetClass::ExecutionProvider
                && asset.id.as_str().starts_with("ep/webgpu/")
        })?;
        asset.file(FileRole::RuntimeLib)?;
        self.file_path(&asset.id, FileRole::RuntimeLib)
    }

    fn runtime_library(&self) -> Option<PathBuf> {
        // SPEC-0013-R22: the installed set, by asset ID, exactly as the engine
        // resolves it before the provisioner is attached.
        InstalledAssets::read(&self.config().data_dir).runtime_library()
    }

    fn model_dir(&self) -> Option<PathBuf> {
        InstalledAssets::read(&self.config().data_dir).embedding_model_dir()
    }

    fn pdfium_library(&self) -> Option<PathBuf> {
        InstalledAssets::read(&self.config().data_dir).pdfium_library()
    }

    fn rerank_model_dir(&self) -> Option<PathBuf> {
        InstalledAssets::read(&self.config().data_dir).rerank_model_dir()
    }
}

/// The link between the engine, the provisioner, and the shell's sink
/// (SPEC-0013-R17, R18).
///
/// The shell creates one, hands [`ProvisioningLink::sink`] to
/// `Provisioner::with_sink`, attaches the open provisioner, and attaches the
/// link to the engine. Every provisioning event the provisioner emits is then
/// forwarded to the shell unchanged, exactly once, and the engine reads the
/// same capability value the shell sees.
pub struct ProvisioningLink {
    sink: Arc<dyn ProvisionEventSink>,
    source: RwLock<Option<Arc<dyn ProvisionStatusSource>>>,
}

struct OperationSink<'a> {
    sink: &'a dyn ProvisionEventSink,
    operation: ProvisionOperation,
}

impl ProvisionEventSink for OperationSink<'_> {
    fn send(&self, event: ProvisionEvent) {
        self.sink.send_for(self.operation, event);
    }
}

impl ProvisioningLink {
    /// A link that forwards to `sink`.
    #[must_use]
    pub fn new(sink: Arc<dyn ProvisionEventSink>) -> Self {
        Self {
            sink,
            source: RwLock::new(None),
        }
    }

    /// The provisioner-owned sink to hand to `Provisioner::with_sink`.
    #[must_use]
    pub fn sink(self: &Arc<Self>) -> Arc<dyn ProvisionEventSink> {
        Arc::clone(self) as Arc<dyn ProvisionEventSink>
    }

    pub(crate) fn operation_sink(
        &self,
        operation: ProvisionOperation,
    ) -> impl ProvisionEventSink + '_ {
        OperationSink {
            sink: self.sink.as_ref(),
            operation,
        }
    }

    /// Attach the open provisioner.
    pub fn attach(&self, source: Arc<dyn ProvisionStatusSource>) {
        if let Ok(mut slot) = self.source.write() {
            *slot = Some(source);
        }
    }

    /// Attach what proves a new OCR pack to the attached source.
    pub(crate) fn set_ocr_pack_proof(&self, proof: Arc<dyn OcrPackProof>) {
        if let Some(source) = self.source.read().ok().and_then(|slot| slot.clone()) {
            source.set_ocr_pack_proof(proof);
        }
    }

    /// The attached source, for a call that takes long: no lock is held on it.
    fn source(&self) -> Result<Arc<dyn ProvisionStatusSource>, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.clone())
            .ok_or(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            })
    }

    pub(crate) fn ocr_update_due(&self, profile: &TargetProfile) -> Option<OcrUpdateDue> {
        self.source().ok()?.ocr_update_due(profile)
    }

    pub(crate) fn plan_ocr_update(
        &self,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.source()?.plan_ocr_update(profile)
    }

    pub(crate) fn apply_ocr_update(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
        cancel: &CancelToken,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        self.source()?.apply_ocr_update(plan, sink, cancel)
    }

    /// Have the attached source remove what an earlier update left.
    pub(crate) fn sweep_left_packs(&self, opened: Option<&Path>) {
        if let Some(source) = self.source.read().ok().and_then(|slot| slot.clone()) {
            source.sweep_left_packs(opened);
        }
    }

    /// The current capability value, or the lexical-first default when no
    /// provisioner is attached yet.
    #[must_use]
    pub fn capabilities(&self) -> ProvisionCapabilities {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.capabilities()))
            .unwrap_or_else(lexical_first_capabilities)
    }

    /// The attached source's notices document (SPEC-0013-R26).
    ///
    /// `NoVerifiedManifest` when nothing is attached or the source has not
    /// loaded a manifest. The engine then uses the embedded manifest.
    pub fn notices(
        &self,
        dependencies: &[DependencyLicense],
    ) -> Result<ThirdPartyNotices, NoticesError> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.notices(dependencies)))
            .unwrap_or(Err(NoticesError::NoVerifiedManifest))
    }

    /// Optional packs from the attached source, or an empty list when none is
    /// attached (SPEC-0014-R46). The caller falls back to the embedded manifest.
    #[must_use]
    pub fn optional_packs(&self) -> Vec<OptionalPack> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.optional_packs()))
            .unwrap_or_default()
    }

    /// Plan one opt-in pack by provider (SPEC-0013-R39–R41).
    pub fn plan_pack(
        &self,
        profile: &TargetProfile,
        provider: &str,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| {
                source
                    .as_ref()
                    .map(|source| source.plan_pack(profile, provider))
            })
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// Plan the opt-in CPU reranker pack through the attached provisioner (WP-4.8, D-0177).
    pub fn plan_reranker_pack(
        &self,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| {
                source
                    .as_ref()
                    .map(|source| source.plan_reranker_pack(profile))
            })
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// The installed reranker pack directory from the attached provisioner.
    #[must_use]
    pub fn rerank_model_dir(&self) -> Option<PathBuf> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().and_then(|source| source.rerank_model_dir()))
    }

    /// Install a pack plan through the attached provisioner.
    pub fn install_pack(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| {
                source
                    .as_ref()
                    .map(|source| source.install_pack(plan, sink))
            })
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// Plan the first-run default set through the attached provisioner
    /// (SPEC-0013-R6, R43).
    pub fn plan_default_set(
        &self,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| {
                source
                    .as_ref()
                    .map(|source| source.plan_default_set(profile))
            })
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// The default set as the interface shows it, through the attached
    /// provisioner (SPEC-0014-R157).
    pub fn plan_default_set_to_show(
        &self,
        profile: &TargetProfile,
    ) -> Result<ProvisionPlan, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| {
                source
                    .as_ref()
                    .map(|source| source.plan_default_set_to_show(profile))
            })
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// Download, verify, and install a default-set plan through the attached
    /// provisioner (SPEC-0013-R8-R11).
    pub fn apply_default_set(
        &self,
        plan: &ProvisionPlan,
        sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| {
                source
                    .as_ref()
                    .map(|source| source.apply_default_set(plan, sink))
            })
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// Verify installed assets and repair corrupt or missing files through the
    /// attached provisioner (SPEC-0013-R12, SPEC-0014-R61).
    pub fn repair(&self, sink: &dyn ProvisionEventSink) -> Result<RepairOutcome, ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.repair(sink)))
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// Remove one installed pack through the attached provisioner.
    pub fn remove_pack(&self, id: &AssetId) -> Result<(), ProvisionError> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.remove_pack(id)))
            .unwrap_or(Err(ProvisionError::ManifestUnavailable {
                asset: None,
                status: None,
            }))
    }

    /// The installed WebGPU plugin path, if the pack is present.
    #[must_use]
    pub fn webgpu_library(&self) -> Option<PathBuf> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().and_then(|source| source.webgpu_library()))
    }

    /// The installed ONNX Runtime library (SPEC-0013-R22, R43).
    ///
    /// Read after a first-run install, so an engine that opened with nothing
    /// provisioned can still load the runtime once it arrives.
    #[must_use]
    pub fn runtime_library(&self) -> Option<PathBuf> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().and_then(|source| source.runtime_library()))
    }

    /// The installed model pack directory (SPEC-0013-R22).
    #[must_use]
    pub fn model_dir(&self) -> Option<PathBuf> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().and_then(|source| source.model_dir()))
    }

    /// The installed PDFium library (SPEC-0013-R22).
    #[must_use]
    pub fn pdfium_library(&self) -> Option<PathBuf> {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().and_then(|source| source.pdfium_library()))
    }

    /// Whether a provisioner is attached.
    #[must_use]
    pub fn is_attached(&self) -> bool {
        self.source
            .read()
            .ok()
            .is_some_and(|source| source.is_some())
    }

    /// The capability value plus path-free installed coverage, or the
    /// lexical-first default with no coverage when no provisioner is attached
    /// (SPEC-0013-R17-R19).
    #[must_use]
    pub fn snapshot(&self) -> ProvisionSnapshot {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.snapshot()))
            .unwrap_or_else(|| ProvisionSnapshot {
                capabilities: lexical_first_capabilities(),
                coverage: Vec::new(),
            })
    }

    /// Report parity-on-load to the attached provisioner. A link with no
    /// provisioner has nothing to tell.
    pub fn report_semantic_parity(&self, parity: SemanticParity) {
        if let Ok(source) = self.source.read()
            && let Some(source) = source.as_ref()
        {
            source.set_semantic_parity(parity);
        }
    }
}

impl ProvisionEventSink for ProvisioningLink {
    fn send(&self, event: ProvisionEvent) {
        self.sink.send(event);
    }
}

/// Canonical key of the model's text embedding space, when it declares one
/// (SPEC-0013-R20).
#[must_use]
pub fn model_space_key(descriptor: &ActiveModelDescriptor) -> Option<String> {
    let space: SpaceRecipe = descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION)?;
    seeky_store::space_key(&space).ok()
}

/// Whether the loaded model may answer a dense query for the active generation
/// (SPEC-0013-R20).
///
/// The generation's recipe names one embedding space; a model that declares no
/// space, or a different one, never contributes a dense query vector. Search
/// then returns filename and lexical results instead of comparing vectors from
/// two spaces (ADR-0019, ADR-0023).
#[must_use]
pub fn model_matches_generation(
    descriptor: &ActiveModelDescriptor,
    generation: Option<&GenerationSnapshot>,
) -> bool {
    let Some(generation) = generation else {
        return false;
    };
    match (model_space_key(descriptor), generation.space_key.as_deref()) {
        (Some(model), Some(active)) => model == active,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A sink that keeps the events, for tests.
    #[derive(Default)]
    struct RecordingSink(Mutex<Vec<ProvisionEvent>>);

    impl RecordingSink {
        fn events(&self) -> Vec<ProvisionEvent> {
            self.0.lock().expect("sink lock").clone()
        }
    }

    impl ProvisionEventSink for RecordingSink {
        fn send(&self, event: ProvisionEvent) {
            self.0.lock().expect("sink lock").push(event);
        }
    }

    fn descriptor(space_id: Option<&str>) -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: seeky_core::ModelRole::Embedding,
            id: "fake-embedder".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: seeky_core::Modality::Text,
            variant_id: "fake".into(),
            precision: seeky_core::Precision::Fp32,
            provider: seeky_core::ProviderKind::Cpu,
            dimension: Some(4),
            space_id: space_id.map(str::to_string),
            parity_group: Some("pg-fake".into()),
            tokenizer_revision: Some("fake-tokenizer".into()),
            preprocessing: "fake".into(),
            sha256: "0".repeat(64),
        }
    }

    fn generation(space_key: Option<&str>) -> GenerationSnapshot {
        GenerationSnapshot {
            generation: seeky_core::GenerationId(1),
            channel: seeky_core::ChannelId::text(),
            lexical: seeky_store::Retriever::Absent,
            filename: seeky_store::Retriever::Absent,
            vectors: Vec::new(),
            space_key: space_key.map(str::to_string),
            recipe_key: "rk".into(),
        }
    }

    // SPEC-0013-R17: filename and lexical are ready before any asset.
    #[test]
    fn lexical_first_capabilities_are_ready_without_assets() {
        let capabilities = lexical_first_capabilities();
        assert!(capabilities.is_ready(CapabilityKind::Filename));
        assert!(capabilities.is_ready(CapabilityKind::Lexical));
        assert_eq!(
            capabilities.state(CapabilityKind::Semantic),
            &CapabilityState::Unavailable
        );
        assert!(!capabilities.is_ready(CapabilityKind::Npu));
    }

    // SPEC-0013-R18: an unattached link reports lexical-first and drops no
    // event silently.
    #[test]
    fn unattached_link_reports_lexical_first_and_forwards_events() {
        let sink = Arc::new(RecordingSink::default());
        let link = Arc::new(ProvisioningLink::new(sink.clone()));
        assert!(link.capabilities().is_ready(CapabilityKind::Lexical));
        link.report_semantic_parity(SemanticParity::Passed);
        assert!(
            sink.events().is_empty(),
            "no provisioner, nothing to report"
        );

        let event = ProvisionEvent::CapabilityChanged {
            kind: CapabilityKind::Semantic,
            state: CapabilityState::Ready,
        };
        link.send(event.clone());
        assert_eq!(sink.events(), vec![event]);
    }

    /// A source that records the parity it was told.
    struct ParitySource {
        capabilities: ProvisionCapabilities,
        parity: Mutex<Option<SemanticParity>>,
    }

    impl ProvisionStatusSource for ParitySource {
        fn capabilities(&self) -> ProvisionCapabilities {
            self.capabilities.clone()
        }

        fn set_semantic_parity(&self, parity: SemanticParity) {
            *self.parity.lock().expect("parity lock") = Some(parity);
        }
    }

    // SPEC-0013-R18: the link reads the attached source and reports parity to
    // it, so the provisioner stays the single owner of the value.
    #[test]
    fn attached_link_reads_the_source_and_reports_parity() {
        let sink = Arc::new(RecordingSink::default());
        let link = Arc::new(ProvisioningLink::new(sink));
        let capabilities = ProvisionCapabilities::new([
            (CapabilityKind::Filename, CapabilityState::Ready),
            (CapabilityKind::Lexical, CapabilityState::Ready),
            (CapabilityKind::Semantic, CapabilityState::Provisioning),
        ]);
        let source = Arc::new(ParitySource {
            capabilities: capabilities.clone(),
            parity: Mutex::new(None),
        });
        link.attach(source.clone());
        assert_eq!(link.capabilities(), capabilities);
        link.report_semantic_parity(SemanticParity::Passed);
        assert_eq!(
            *source.parity.lock().expect("parity lock"),
            Some(SemanticParity::Passed)
        );
    }

    // SPEC-0013-R20: a model whose space differs from the recipe's never
    // serves a dense query.
    #[test]
    fn model_matches_only_the_recipe_it_names() {
        let active = generation(Some(
            model_space_key(&descriptor(Some("fake/test")))
                .as_deref()
                .expect("key"),
        ));
        assert!(model_matches_generation(
            &descriptor(Some("fake/test")),
            Some(&active)
        ));
        assert!(!model_matches_generation(
            &descriptor(Some("fake/other")),
            Some(&active)
        ));
        assert!(!model_matches_generation(&descriptor(None), Some(&active)));
        assert!(!model_matches_generation(
            &descriptor(Some("fake/test")),
            Some(&generation(None))
        ));
        assert!(!model_matches_generation(
            &descriptor(Some("fake/test")),
            None
        ));
    }

    fn pack(
        class: seeky_core::AssetClass,
        id: &str,
        bytes: u64,
        spdx: &str,
    ) -> seeky_core::AssetEntry {
        use seeky_core::{
            AssetFile, AssetId, AssetLicense, FileRole, LicenseStatus, PlatformArch, PlatformOs,
            PlatformReq,
        };
        seeky_core::AssetEntry {
            id: AssetId(id.to_owned()),
            class,
            version: "1".to_owned(),
            provider: "cpu".to_owned(),
            platform: PlatformReq {
                os: PlatformOs::Any,
                arch: PlatformArch::Any,
                isa_min: None,
            },
            hardware: None,
            license: AssetLicense {
                spdx: spdx.to_owned(),
                status: LicenseStatus::Allowed,
                license_file: format!("licenses/{id}/LICENSE.txt"),
                notice_file: format!("licenses/{id}/NOTICE.txt"),
                upstream_url: None,
            },
            files: vec![AssetFile {
                role: FileRole::Onnx,
                path: format!("models/{id}/model.onnx"),
                bytes,
                sha256: [0; 32],
            }],
        }
    }

    // SPEC-0014-R46: a pack entry carries its download size and SPDX licence,
    // is off until installed, and a class the manifest does not name is absent.
    // The licence file path never leaves the projection.
    #[test]
    fn pack_entry_shows_size_and_licence_and_omits_an_absent_pack() {
        use seeky_core::AssetClass;
        let assets = vec![
            pack(AssetClass::EmbeddingModel, "embed/text", 9, "MIT"),
            pack(AssetClass::OcrPack, "ocr/example", 1_200, "Apache-2.0"),
        ];
        let packs = optional_packs_of(&assets, &std::collections::HashSet::new());
        assert_eq!(packs.len(), 1, "the embedding model is not a settings pack");
        assert_eq!(packs[0].kind, "ocr");
        assert_eq!(packs[0].id, "ocr/example");
        assert_eq!(packs[0].bytes, 1_200);
        assert_eq!(packs[0].spdx, "Apache-2.0");
        assert!(!packs[0].installed, "optional packs are off by default");
        assert!(packs.iter().all(|pack| pack.kind != "visual"));
        let json = serde_json::to_string(&packs).expect("serializes");
        assert!(!json.contains("license_file"));
        assert!(!json.contains("notice_file"));
        assert!(!json.contains("models/"));

        let mut installed = std::collections::HashSet::new();
        installed.insert("ocr/example".to_owned());
        assert!(optional_packs_of(&assets, &installed)[0].installed);
    }

    // SPEC-0013-R39–R40, SPEC-0014-R80: the WebGPU execution-provider pack is
    // a settings pack, and its manifest platform never crosses the wire.
    #[test]
    fn webgpu_pack_entry_is_platform_filtered() {
        use seeky_core::{AssetClass, PlatformArch, PlatformOs, PlatformReq};
        let mut webgpu = pack(
            AssetClass::ExecutionProvider,
            "ep/webgpu/0.6.0-windows-x64",
            43_000_000,
            "MIT",
        );
        webgpu.provider = "webgpu".to_owned();
        webgpu.platform = PlatformReq {
            os: PlatformOs::Windows,
            arch: PlatformArch::X86_64,
            isa_min: None,
        };
        let packs = optional_packs_of(&[webgpu], &std::collections::HashSet::new());
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].kind, "webgpu");
        assert_eq!(packs[0].spdx, "MIT");
        assert!(packs[0].is_for(PlatformOs::Windows, PlatformArch::X86_64));
        assert!(!packs[0].is_for(PlatformOs::Linux, PlatformArch::X86_64));
        let json = serde_json::to_string(&packs).expect("serializes");
        assert!(!json.contains("platform"), "the platform stays internal");
    }
}
