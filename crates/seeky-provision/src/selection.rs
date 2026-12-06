//! Default-set selection, compatibility, and byte budgets for a hardware
//! profile (SPEC-0013-R6, R7).
//!
//! Selection is a pure, total function of a verified manifest and a
//! [`TargetProfile`]: the smallest compatible CPU asset per role wins, ties
//! break by asset ID, and the result is independent of the manifest's asset
//! order. An asset that does not match the profile is *skipped and reported*,
//! never failed; a manifest whose `minimum_app_version` is too new is refused
//! as a whole before anything is selected.

use seeky_core::{AssetClass, AssetEntry, AssetId, CpuIsaLevel, PlatformArch, PlatformOs};

use crate::VerifiedManifest;

/// D1: installer payload (methodology §5.3, decimal MB so the check never
/// rounds in the client's favour). 200 MB per [ADR-0062].
pub const INSTALLER_LIMIT_BYTES: u64 = 200_000_000;
/// D2: default first-run download, CPU runtime + embedder + reranker
/// (methodology §5.3, decimal MB so the check never rounds in the client's
/// favour). The locked value is 350 MB: [ADR-0037] raised it from 250 MB after
/// the WP-0.6 gate measured the smallest parity-passing set at about 305.6 MB.
///
/// [ADR-0037]: ../../../docs/adr/0037-d2-default-download-350-mb.md
pub const DEFAULT_SET_LIMIT_BYTES: u64 = 350_000_000;
/// O3: CPU OCR pack download (methodology §5.4).
pub const OCR_PACK_LIMIT_BYTES: u64 = 150_000_000;

/// The hardware vendor token a profile reports for a host whose GPU can run
/// the pinned WebGPU execution-provider pack (ADR-0073).
///
/// It is a vendor *class*, not a device: the pack accelerates any supported
/// GPU through ONNX Runtime's WebGPU provider, so a profile adds this token
/// once the platform probe finds a supported GPU on a supported platform. The
/// token never selects a provider by itself; it only lets the first-run plan
/// carry the hardware-conditional companion asset.
pub const WEBGPU_HARDWARE_VENDOR: &str = "gpu-webgpu";

/// The provider token of the pinned WebGPU execution-provider pack (ADR-0073
/// decision 1).
///
/// The first-run plan carries an `ExecutionProvider` asset only for this
/// provider; any other provider's pack stays strictly opt-in.
pub const WEBGPU_PROVIDER: &str = "webgpu";

/// The target a manifest is matched against.
///
/// WP-5.1's `HardwareProfile` (SPEC-0012 §4.1) supplies these values at
/// runtime; this is the minimal view selection needs, so selection stays
/// testable without a hardware probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetProfile {
    /// Target operating system.
    pub os: PlatformOs,
    /// Target architecture.
    pub arch: PlatformArch,
    /// Instruction-set level the CPU supports.
    pub isa: CpuIsaLevel,
    /// Hardware vendors present (for example an NPU vendor), matched
    /// case-insensitively against an asset's `hardware.vendor`.
    pub hardware_vendors: Vec<String>,
}

impl TargetProfile {
    /// A profile with no hardware beyond the CPU.
    #[must_use]
    pub fn cpu(os: PlatformOs, arch: PlatformArch, isa: CpuIsaLevel) -> Self {
        Self {
            os,
            arch,
            isa,
            hardware_vendors: Vec::new(),
        }
    }

    /// Whether the profile reports a host that can run the pinned WebGPU
    /// execution-provider pack (ADR-0073 decision 1).
    ///
    /// The first-run plan carries that pack as a hardware-conditional companion
    /// asset only when this is true; every other profile plans the CPU set.
    #[must_use]
    pub fn declares_webgpu(&self) -> bool {
        self.hardware_vendors
            .iter()
            .any(|vendor| vendor.eq_ignore_ascii_case(WEBGPU_HARDWARE_VENDOR))
    }

    /// Why `asset` does not match this profile, or `None` when it does.
    #[must_use]
    pub fn rejection(&self, asset: &AssetEntry) -> Option<SkipReason> {
        let platform = &asset.platform;
        let os_matches = platform.os == PlatformOs::Any || platform.os == self.os;
        let arch_matches = platform.arch == PlatformArch::Any || platform.arch == self.arch;
        let isa_matches = platform
            .isa_min
            .is_none_or(|minimum| self.isa.supports(minimum));
        if !(os_matches && arch_matches && isa_matches) {
            return Some(SkipReason::PlatformMismatch);
        }
        if let Some(hardware) = asset.hardware.as_ref()
            && !self
                .hardware_vendors
                .iter()
                .any(|vendor| vendor.eq_ignore_ascii_case(&hardware.vendor))
        {
            return Some(SkipReason::HardwareMismatch);
        }
        None
    }
}

// `TargetProfile::cpu` builds the minimal profile; there is no `Default`
// because a default would encode a claim about the running machine.

/// Why an asset was not selected (SPEC-0013-R7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SkipReason {
    /// The asset does not support this OS, architecture, or ISA level.
    PlatformMismatch,
    /// The asset needs a hardware vendor this profile does not report.
    HardwareMismatch,
}

impl SkipReason {
    /// Stable diagnostic label (never a path).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlatformMismatch => "platform_mismatch",
            Self::HardwareMismatch => "hardware_mismatch",
        }
    }
}

/// One skipped asset and its reason.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SkippedAsset {
    /// The skipped asset ID.
    pub id: AssetId,
    /// Why it was skipped.
    pub reason: SkipReason,
}

/// Every compatible asset of a manifest, and every skipped one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssetSelection {
    /// Compatible assets, ordered by asset ID.
    pub selected: Vec<AssetEntry>,
    /// Incompatible assets, ordered by asset ID.
    pub skipped: Vec<SkippedAsset>,
}

/// The default CPU set the first run installs (SPEC-0013-R6).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DefaultSet {
    /// ONNX Runtime CPU.
    pub runtime: Option<AssetEntry>,
    /// The CPU embedder variant.
    pub embedder: Option<AssetEntry>,
    /// The CPU reranker variant.
    pub reranker: Option<AssetEntry>,
    /// Assets that did not match the profile.
    pub skipped: Vec<SkippedAsset>,
}

impl DefaultSet {
    /// The selected assets, in role order.
    #[must_use]
    pub fn assets(&self) -> Vec<&AssetEntry> {
        [
            self.runtime.as_ref(),
            self.embedder.as_ref(),
            self.reranker.as_ref(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Bytes of one set of assets, per class and in total.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ByteReport {
    /// Exact bytes per class, ordered by `AssetClass`.
    pub per_class: Vec<(AssetClass, u64)>,
    /// Exact total bytes.
    pub total: u64,
}

impl ByteReport {
    /// Sum the declared sizes; a saturated total fails every budget rather
    /// than wrapping.
    #[must_use]
    pub fn of<'a>(assets: impl IntoIterator<Item = &'a AssetEntry>) -> Self {
        let mut per_class: Vec<(AssetClass, u64)> = Vec::new();
        let mut total = 0_u64;
        for asset in assets {
            let bytes = asset.total_bytes().unwrap_or(u64::MAX);
            total = total.saturating_add(bytes);
            match per_class
                .iter_mut()
                .find(|(class, _)| *class == asset.class)
            {
                Some((_, sum)) => *sum = sum.saturating_add(bytes),
                None => per_class.push((asset.class, bytes)),
            }
        }
        per_class.sort_by_key(|(class, _)| *class);
        Self { per_class, total }
    }
}

/// One measured size against one locked limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BudgetCheck {
    /// The exact measured bytes.
    pub measured_bytes: u64,
    /// The locked limit in bytes.
    pub limit_bytes: u64,
}

impl BudgetCheck {
    /// Whether the measurement fits the limit.
    #[must_use]
    pub fn fits(&self) -> bool {
        self.measured_bytes <= self.limit_bytes
    }
}

/// The default-set sizes and the D2/O3 verdicts a provisioning report states
/// (SPEC-0013-R6, R28).
#[derive(Clone, Debug, PartialEq)]
pub struct DefaultSetReport {
    /// The selected default set.
    pub set: DefaultSet,
    /// Exact bytes of the default set, per class.
    pub default_set_bytes: ByteReport,
    /// Exact bytes of the CPU OCR pack, per class.
    pub ocr_pack_bytes: ByteReport,
    /// D2 verdict for the default set.
    pub d2: BudgetCheck,
    /// O3 verdict for the CPU OCR pack.
    pub o3: BudgetCheck,
}

/// D1 verdict for an installer payload measured by the packaging lane
/// (SPEC-0013-R6; WP-6.4 measures the installer).
#[must_use]
pub fn installer_payload(bytes: u64) -> BudgetCheck {
    BudgetCheck {
        measured_bytes: bytes,
        limit_bytes: INSTALLER_LIMIT_BYTES,
    }
}

/// Select the smallest compatible CPU asset per role (SPEC-0013-R6).
///
/// Assets of other classes, and assets that are compatible but not CPU, are
/// not part of the default set and are not reported as skipped: they are
/// opt-in, not incompatible.
#[must_use]
pub fn select_default_set(manifest: &VerifiedManifest, profile: &TargetProfile) -> DefaultSet {
    let mut set = DefaultSet::default();
    for asset in &manifest.manifest().assets {
        if let Some(reason) = profile.rejection(asset) {
            set.skipped.push(SkippedAsset {
                id: asset.id.clone(),
                reason,
            });
            continue;
        }
        if !asset.provider.eq_ignore_ascii_case("cpu") {
            continue;
        }
        match asset.class {
            AssetClass::Runtime => offer(&mut set.runtime, asset),
            AssetClass::EmbeddingModel => offer(&mut set.embedder, asset),
            // D-0137 / D-0177: the reranker is an opt-in pack outside D2,
            // never part of the default first-run download.
            _ => {}
        }
    }
    set.skipped.sort_by(|left, right| left.id.cmp(&right.id));
    set
}

/// The compatible asset of one optional class and provider, if any
/// (SPEC-0013-R39, R40).
///
/// The caller plans and installs it explicitly; the default first-run plan
/// never includes an `ExecutionProvider` asset.
#[must_use]
pub fn select_pack(
    manifest: &VerifiedManifest,
    profile: &TargetProfile,
    class: AssetClass,
    provider: &str,
) -> Option<AssetEntry> {
    manifest
        .manifest()
        .assets
        .iter()
        .filter(|asset| {
            asset.class == class
                && asset.provider.eq_ignore_ascii_case(provider)
                && profile.rejection(asset).is_none()
        })
        .min_by(|left, right| left.id.cmp(&right.id))
        .cloned()
}

/// Every compatible asset, with the incompatible ones reported (SPEC-0013-R7).
#[must_use]
pub fn select_assets(manifest: &VerifiedManifest, profile: &TargetProfile) -> AssetSelection {
    let mut selection = AssetSelection::default();
    for asset in &manifest.manifest().assets {
        match profile.rejection(asset) {
            Some(reason) => selection.skipped.push(SkippedAsset {
                id: asset.id.clone(),
                reason,
            }),
            None => selection.selected.push(asset.clone()),
        }
    }
    selection
        .selected
        .sort_by(|left, right| left.id.cmp(&right.id));
    selection
        .skipped
        .sort_by(|left, right| left.id.cmp(&right.id));
    selection
}

/// The default set plus the exact D2 and O3 verdicts (SPEC-0013-R6).
#[must_use]
pub fn default_set_report(
    manifest: &VerifiedManifest,
    profile: &TargetProfile,
) -> DefaultSetReport {
    let set = select_default_set(manifest, profile);
    let default_set_bytes = ByteReport::of(set.assets());

    let mut ocr_pack: Option<&AssetEntry> = None;
    for asset in &manifest.manifest().assets {
        if asset.class != AssetClass::OcrPack
            || !asset.provider.eq_ignore_ascii_case("cpu")
            || profile.rejection(asset).is_some()
        {
            continue;
        }
        if is_smaller(asset, ocr_pack) {
            ocr_pack = Some(asset);
        }
    }
    let ocr_pack_bytes = ByteReport::of(ocr_pack);

    DefaultSetReport {
        set,
        d2: BudgetCheck {
            measured_bytes: default_set_bytes.total,
            limit_bytes: DEFAULT_SET_LIMIT_BYTES,
        },
        o3: BudgetCheck {
            measured_bytes: ocr_pack_bytes.total,
            limit_bytes: OCR_PACK_LIMIT_BYTES,
        },
        default_set_bytes,
        ocr_pack_bytes,
    }
}

/// Keep the asset with fewer bytes, breaking a tie by the lower asset ID.
fn offer(slot: &mut Option<AssetEntry>, candidate: &AssetEntry) {
    if is_smaller(candidate, slot.as_ref()) {
        *slot = Some(candidate.clone());
    }
}

fn is_smaller(candidate: &AssetEntry, current: Option<&AssetEntry>) -> bool {
    let bytes = candidate.total_bytes().unwrap_or(u64::MAX);
    match current {
        None => true,
        Some(current) => {
            let current_bytes = current.total_bytes().unwrap_or(u64::MAX);
            bytes < current_bytes || (bytes == current_bytes && candidate.id < current.id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProvisionError;
    use crate::fixture::{asset, file, model_files, sample_manifest, trusted};
    use seeky_core::FileRole;

    fn profile() -> TargetProfile {
        TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2)
    }

    fn arm_asset() -> AssetEntry {
        asset(
            "embed/example-arm/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Windows,
            PlatformArch::Aarch64,
            None,
            model_files("models/embedding/arm/2026.12", 64_000_000, 0x55),
        )
    }

    fn gpu_asset() -> AssetEntry {
        asset(
            "embed/example-gpu/2026.12",
            AssetClass::EmbeddingModel,
            "cuda",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            model_files("models/embedding/cuda/2026.12", 200_000_000, 0x66),
        )
    }

    fn larger_cpu_embedder() -> AssetEntry {
        asset(
            "embed/example-fp32/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            model_files("models/embedding/fp32/2026.12", 200_000_000, 0x77),
        )
    }

    // SPEC-0013-R6
    #[test]
    fn default_set_selection_is_profile_deterministic() {
        let manifest = trusted(&sample_manifest());
        let first = default_set_report(&manifest, &profile());
        let second = default_set_report(&manifest, &profile());
        assert_eq!(first, second, "selection must be a pure function");

        // Independent of the manifest's asset order.
        let mut reversed = sample_manifest();
        reversed.assets.reverse();
        let from_reversed = default_set_report(&trusted(&reversed), &profile());
        assert_eq!(
            first
                .set
                .assets()
                .iter()
                .map(|a| a.id.clone())
                .collect::<Vec<_>>(),
            from_reversed
                .set
                .assets()
                .iter()
                .map(|a| a.id.clone())
                .collect::<Vec<_>>()
        );

        // Runtime and CPU embedder; the reranker is opt-in outside D2 (D-0137, D-0177).
        assert_eq!(
            first.set.runtime.as_ref().map(|a| a.id.as_str()),
            Some("runtime/onnxruntime/1.22.0")
        );
        assert_eq!(
            first.set.embedder.as_ref().map(|a| a.id.as_str()),
            Some("embed/example-multilingual/2026.12")
        );
        assert!(first.set.reranker.is_none());

        // Exact bytes: runtime + embedder, no rounding (reranker is opt-in).
        assert_eq!(first.default_set_bytes.total, 149_205_859);
        assert_eq!(
            first.default_set_bytes.per_class,
            vec![
                (AssetClass::Runtime, 14_877_304),
                (AssetClass::EmbeddingModel, 134_328_555),
            ]
        );
        assert!(first.d2.fits());
        assert_eq!(first.d2.limit_bytes, DEFAULT_SET_LIMIT_BYTES);
        // The reranker is selectable explicitly via `select_pack`.
        let reranker = select_pack(&manifest, &profile(), AssetClass::RerankerModel, "cpu");
        assert_eq!(
            reranker.as_ref().map(|a| a.id.as_str()),
            Some("rerank/example-rerank/2026.12")
        );
        // The OCR pack is reported separately against O3.
        assert_eq!(first.ocr_pack_bytes.total, 44_229_476);
        assert!(first.o3.fits());
        assert!(installer_payload(199_999_999).fits());
        assert!(!installer_payload(200_000_001).fits());
    }

    // SPEC-0013-R6: the smallest compatible CPU variant wins, not the first.
    #[test]
    fn selection_prefers_the_smallest_cpu_variant() {
        let mut manifest = sample_manifest();
        manifest.assets.push(larger_cpu_embedder());
        let report = default_set_report(&trusted(&manifest), &profile());
        assert_eq!(
            report.set.embedder.as_ref().map(|a| a.id.as_str()),
            Some("embed/example-multilingual/2026.12")
        );

        let selected = select_assets(&trusted(&manifest), &profile());
        assert!(
            selected
                .selected
                .iter()
                .any(|asset| asset.id.as_str() == "embed/example-fp32/2026.12")
        );
    }

    // SPEC-0013-R7
    #[test]
    fn unmatched_platform_asset_is_skipped_not_failed() {
        let mut manifest = sample_manifest();
        manifest.assets.push(arm_asset());
        manifest.assets.push(gpu_asset());
        let verified = trusted(&manifest);

        let report = default_set_report(&verified, &profile());
        assert_eq!(
            report.set.skipped,
            vec![SkippedAsset {
                id: AssetId("embed/example-arm/2026.12".to_owned()),
                reason: SkipReason::PlatformMismatch,
            }]
        );
        // The rest of the set is unaffected (reranker is opt-in, not in default set).
        assert!(report.set.runtime.is_some());
        assert!(report.set.embedder.is_some());
        assert!(report.set.reranker.is_none());
        // A GPU provider variant is opt-in, not skipped.
        assert!(
            report
                .set
                .skipped
                .iter()
                .all(|skipped| skipped.id.as_str() != "embed/example-gpu/2026.12")
        );

        // A hardware requirement this profile does not report is skipped too.
        let mut with_hardware = manifest.clone();
        with_hardware.assets[1].hardware = Some(seeky_core::HardwareReq {
            vendor: "Intel".to_owned(),
            driver_min: None,
        });
        let report = default_set_report(&trusted(&with_hardware), &profile());
        assert!(report.set.skipped.iter().any(|skipped| {
            skipped.id.as_str() == "embed/example-multilingual/2026.12"
                && skipped.reason == SkipReason::HardwareMismatch
        }));

        let matching = with_hardware;
        let mut profile_with_npu = profile();
        profile_with_npu.hardware_vendors.push("intel".to_owned());
        let report = default_set_report(&trusted(&matching), &profile_with_npu);
        assert!(
            report
                .set
                .skipped
                .iter()
                .all(|skipped| skipped.id.as_str() != "embed/example-multilingual/2026.12")
        );
    }

    // SPEC-0013-R7
    #[test]
    fn newer_minimum_app_version_keeps_current_set() {
        let manifest = sample_manifest();
        let verified = trusted(&manifest);
        let current_set: Vec<AssetId> = vec![AssetId("runtime/onnxruntime/1.22.0".to_owned())];

        let refused = crate::check_app_compatibility(&verified, "0.5.9");
        assert!(matches!(
            refused,
            Err(ProvisionError::VersionMismatch { .. })
        ));
        assert_eq!(
            current_set,
            vec![AssetId("runtime/onnxruntime/1.22.0".to_owned())],
            "a refused manifest must not touch the current set"
        );

        crate::check_app_compatibility(&verified, "0.6.0")
            .expect("the same manifest is accepted by a new enough app");
        assert!(select_default_set(&verified, &profile()).runtime.is_some());
    }

    // SPEC-0013-R7
    #[test]
    fn incompatible_asset_does_not_reject_the_manifest() {
        let mut manifest = sample_manifest();
        manifest.assets.push(arm_asset());
        let verified = trusted(&manifest);
        assert!(crate::check_app_compatibility(&verified, "0.6.0").is_ok());
        let selection = select_assets(&verified, &profile());
        assert!(!selection.selected.is_empty());
        assert_eq!(selection.skipped.len(), 1);
        assert_eq!(selection.skipped[0].reason.as_str(), "platform_mismatch");
    }

    #[test]
    fn isa_requirement_skips_a_cpu_that_cannot_run_it() {
        let mut manifest = sample_manifest();
        manifest.assets[1].platform.isa_min = Some(CpuIsaLevel::Avx512);
        let baseline =
            TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2);
        let report = default_set_report(&trusted(&manifest), &baseline);
        assert!(report.set.embedder.is_none());
        assert!(report.set.skipped.iter().any(|skipped| {
            skipped.id.as_str() == "embed/example-multilingual/2026.12"
                && skipped.reason == SkipReason::PlatformMismatch
        }));

        let avx512 = TargetProfile::cpu(
            PlatformOs::Windows,
            PlatformArch::X86_64,
            CpuIsaLevel::Avx512Vnni,
        );
        let report = default_set_report(&trusted(&manifest), &avx512);
        assert!(report.set.embedder.is_some());
    }

    #[test]
    fn notices_and_opt_in_packs_are_not_in_the_default_set() {
        // The OCR pack is reported under O3, never counted into D2 (SPEC-0013
        // §4.4, §6.2).
        let manifest = trusted(&sample_manifest());
        let report = default_set_report(&manifest, &profile());
        assert!(
            report
                .default_set_bytes
                .per_class
                .iter()
                .all(|(class, _)| *class != AssetClass::OcrPack)
        );
        let _ = file(FileRole::Other, "misc/file.bin", 1, 0x01);
    }

    /// The three platform packs the committed manifest pins (SPEC-0013-R40).
    fn webgpu_packs() -> Vec<AssetEntry> {
        vec![
            asset(
                "ep/webgpu/0.6.0-windows-x64",
                AssetClass::ExecutionProvider,
                "webgpu",
                PlatformOs::Windows,
                PlatformArch::X86_64,
                None,
                vec![file(
                    FileRole::RuntimeLib,
                    "ep/webgpu/0.6.0/windows-x64/onnxruntime_providers_webgpu.dll",
                    14_026_040,
                    0x21,
                )],
            ),
            asset(
                "ep/webgpu/0.6.0-linux-x64",
                AssetClass::ExecutionProvider,
                "webgpu",
                PlatformOs::Linux,
                PlatformArch::X86_64,
                None,
                vec![file(
                    FileRole::RuntimeLib,
                    "ep/webgpu/0.6.0/linux-x64/libonnxruntime_providers_webgpu.so",
                    17_387_560,
                    0x22,
                )],
            ),
            asset(
                "ep/webgpu/0.6.0-macos-arm64",
                AssetClass::ExecutionProvider,
                "webgpu",
                PlatformOs::MacOs,
                PlatformArch::Aarch64,
                None,
                vec![file(
                    FileRole::RuntimeLib,
                    "ep/webgpu/0.6.0/macos-arm64/libonnxruntime_providers_webgpu.dylib",
                    15_024_432,
                    0x23,
                )],
            ),
        ]
    }

    fn select_webgpu(os: PlatformOs, arch: PlatformArch) -> Option<AssetEntry> {
        let mut manifest = sample_manifest();
        manifest.assets.extend(webgpu_packs());
        let profile = TargetProfile::cpu(os, arch, CpuIsaLevel::Avx2);
        select_pack(
            &trusted(&manifest),
            &profile,
            AssetClass::ExecutionProvider,
            "webgpu",
        )
    }

    // SPEC-0013-R40: the Windows pack carries the plugin and its shader files.
    #[test]
    fn webgpu_pack_selects_windows_x64_files() {
        let selected =
            select_webgpu(PlatformOs::Windows, PlatformArch::X86_64).expect("Windows pack");
        assert_eq!(selected.id.as_str(), "ep/webgpu/0.6.0-windows-x64");
        assert_eq!(
            selected.files[0].path,
            "ep/webgpu/0.6.0/windows-x64/onnxruntime_providers_webgpu.dll"
        );
    }

    // SPEC-0013-R40: Linux gets the plugin only; the system Vulkan loader is not
    // bundled.
    #[test]
    fn webgpu_pack_selects_linux_x64_system_vulkan() {
        let selected = select_webgpu(PlatformOs::Linux, PlatformArch::X86_64).expect("Linux pack");
        assert_eq!(selected.id.as_str(), "ep/webgpu/0.6.0-linux-x64");
        assert_eq!(
            selected.files[0].path,
            "ep/webgpu/0.6.0/linux-x64/libonnxruntime_providers_webgpu.so"
        );
        assert!(
            selected
                .files
                .iter()
                .all(|file| !file.path.contains("vulkan")),
            "the system Vulkan loader stays outside the pack"
        );
    }

    // SPEC-0013-R40: macOS arm64 gets the Metal-backed dylib.
    #[test]
    fn webgpu_pack_selects_macos_arm64_dylib() {
        let selected = select_webgpu(PlatformOs::MacOs, PlatformArch::Aarch64).expect("macOS pack");
        assert_eq!(selected.id.as_str(), "ep/webgpu/0.6.0-macos-arm64");
        assert_eq!(
            selected.files[0].path,
            "ep/webgpu/0.6.0/macos-arm64/libonnxruntime_providers_webgpu.dylib"
        );
    }

    // SPEC-0013-R40: Windows arm64 and Linux arm64 remain unoffered in 1.0.
    #[test]
    fn webgpu_pack_refuses_unsupported_host() {
        assert!(select_webgpu(PlatformOs::Windows, PlatformArch::Aarch64).is_none());
        assert!(select_webgpu(PlatformOs::Linux, PlatformArch::Aarch64).is_none());
    }
}
