//! Provisioning data types: the asset manifest v2 and its supporting types
//! (SPEC-0013 §4.2).
//!
//! Parsing, validation, hashing, and signature verification live in
//! `seeky-provision`, because `serde_json` and the crypto crate are
//! dependencies of that crate only (SPEC-0001 §4.4). This module holds only
//! data, its serde shape, and pure helpers over that data.
//!
//! Requirement IDs refer to
//! `docs/specs/SPEC-0013-provisioning-and-distribution.md`.
//!
//! `CpuIsaLevel` is the value type SPEC-0012 §4.1 defines for the hardware
//! profile. It is declared here with that exact shape because the manifest
//! platform requirement needs it before WP-5.1 lands; WP-5.1 reuses this
//! definition instead of duplicating it (SPEC-0013 §4).

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::LicenseStatus;
use crate::infer::ProviderId;

/// Current asset-manifest schema version (SPEC-0013-R1).
pub const ASSET_MANIFEST_SCHEMA_VERSION: u16 = 2;

/// Stable asset identity, for example `"embed/example-multilingual/2026.12"`.
///
/// The value is a manifest identifier, never a filesystem path: the cache path
/// is derived from it by `seeky-provision`, not read from the manifest
/// (SPEC-0013-R11).
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetId(pub String);

impl AssetId {
    /// The identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What an asset provides (SPEC-0013 §4.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AssetClass {
    Runtime,
    ExecutionProvider,
    EmbeddingModel,
    RerankerModel,
    OcrPack,
    VisualPack,
    Notices,
}

impl AssetClass {
    /// Wire representation used by the manifest.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::ExecutionProvider => "execution-provider",
            Self::EmbeddingModel => "embedding-model",
            Self::RerankerModel => "reranker-model",
            Self::OcrPack => "ocr-pack",
            Self::VisualPack => "visual-pack",
            Self::Notices => "notices",
        }
    }

    /// Whether this class carries a model and therefore must pin a
    /// `model_json` file (SPEC-0013-R1).
    #[must_use]
    pub fn is_model(self) -> bool {
        matches!(
            self,
            Self::EmbeddingModel | Self::RerankerModel | Self::OcrPack | Self::VisualPack
        )
    }
}

/// Role of one file inside an asset (SPEC-0013 §4.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    RuntimeLib,
    /// A runtime data file that sits beside the main library, such as the DXC
    /// shader compiler the Windows WebGPU plugin loads (SPEC-0013-R39).
    RuntimeData,
    /// A secondary runtime file, such as the Agility SDK core (SPEC-0013-R39).
    RuntimeAuxiliary,
    ModelJson,
    Tokenizer,
    Onnx,
    Parity,
    License,
    /// The Seeky asset's own NOTICE.
    Notice,
    /// An upstream third-party notice that ships beside the asset's own
    /// NOTICE, such as the WebGPU plugin's `ThirdPartyNotices.txt`.
    ThirdPartyNotice,
    Other,
}

impl FileRole {
    /// Wire representation used by the manifest.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeLib => "runtime_lib",
            Self::RuntimeData => "runtime_data",
            Self::RuntimeAuxiliary => "runtime_auxiliary",
            Self::ModelJson => "model_json",
            Self::Tokenizer => "tokenizer",
            Self::Onnx => "onnx",
            Self::Parity => "parity",
            Self::License => "license",
            Self::Notice => "notice",
            Self::ThirdPartyNotice => "third_party_notice",
            Self::Other => "other",
        }
    }
}

/// One file of an asset, always a relative POSIX path under the asset base URL.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetFile {
    pub role: FileRole,
    pub path: String,
    pub bytes: u64,
    #[serde(with = "sha256_hex")]
    pub sha256: [u8; 32],
}

/// Platform an asset supports; `Any` matches every target.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformOs {
    Windows,
    #[serde(rename = "macos")]
    MacOs,
    Linux,
    Any,
    Other,
}

impl PlatformOs {
    /// Wire representation used by the manifest.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Linux => "linux",
            Self::Any => "any",
            Self::Other => "other",
        }
    }
}

/// Architecture an asset supports; `Any` matches every target.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformArch {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "aarch64")]
    Aarch64,
    Any,
    Other,
}

impl PlatformArch {
    /// Wire representation used by the manifest.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Any => "any",
            Self::Other => "other",
        }
    }
}

/// Instruction-set level, identical to SPEC-0012 §4.1's hardware value.
///
/// It is informational for indexing and a requirement in a manifest entry: an
/// asset whose `isa_min` the running CPU does not support is skipped
/// (SPEC-0013-R7).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuIsaLevel {
    Baseline,
    #[serde(rename = "avx2")]
    Avx2,
    #[serde(rename = "avx512")]
    Avx512,
    #[serde(rename = "avx512_vnni")]
    Avx512Vnni,
    #[serde(rename = "amx")]
    Amx,
    #[serde(rename = "neon")]
    Neon,
    #[serde(rename = "neon_dotprod")]
    NeonDotProd,
}

impl CpuIsaLevel {
    /// Whether a CPU at `self` can run code that requires `minimum`.
    ///
    /// Baseline code runs everywhere; the two families are otherwise
    /// incomparable, so an x86 requirement never matches an ARM profile and
    /// vice versa.
    #[must_use]
    pub fn supports(self, minimum: Self) -> bool {
        if minimum == Self::Baseline {
            return true;
        }
        self.family() == minimum.family() && self.rank() >= minimum.rank()
    }

    /// Instruction-set family (`0` = baseline, `1` = x86, `2` = ARM).
    const fn family(self) -> u8 {
        match self {
            Self::Baseline => 0,
            Self::Avx2 | Self::Avx512 | Self::Avx512Vnni | Self::Amx => 1,
            Self::Neon | Self::NeonDotProd => 2,
        }
    }

    /// Rank inside the family, ascending.
    const fn rank(self) -> u8 {
        match self {
            Self::Baseline => 0,
            Self::Avx2 => 1,
            Self::Avx512 => 2,
            Self::Avx512Vnni => 3,
            Self::Amx => 4,
            Self::Neon => 1,
            Self::NeonDotProd => 2,
        }
    }
}

/// Platform requirement of an asset.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformReq {
    pub os: PlatformOs,
    pub arch: PlatformArch,
    #[serde(default)]
    pub isa_min: Option<CpuIsaLevel>,
}

/// Hardware requirement beyond platform and ISA (for example an NPU vendor).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareReq {
    pub vendor: String,
    #[serde(default)]
    pub driver_min: Option<String>,
}

/// Licence and notice metadata of one asset (SPEC-0013-R25, ADR-0022).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetLicense {
    pub spdx: String,
    pub status: LicenseStatus,
    pub license_file: String,
    pub notice_file: String,
    #[serde(default)]
    pub upstream_url: Option<String>,
}

/// One redistributed asset named by the manifest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetEntry {
    pub id: AssetId,
    pub class: AssetClass,
    pub version: String,
    pub provider: String,
    pub platform: PlatformReq,
    #[serde(default)]
    pub hardware: Option<HardwareReq>,
    pub license: AssetLicense,
    pub files: Vec<AssetFile>,
}

impl AssetEntry {
    /// Sum of the declared file sizes.
    ///
    /// # Errors
    ///
    /// Returns `None` when the sum would overflow `u64`; callers turn that into
    /// a typed manifest error rather than wrapping.
    #[must_use]
    pub fn total_bytes(&self) -> Option<u64> {
        self.files
            .iter()
            .try_fold(0_u64, |total, file| total.checked_add(file.bytes))
    }

    /// Whether the entry pins a `model_json` file.
    #[must_use]
    pub fn has_model_json(&self) -> bool {
        self.files
            .iter()
            .any(|file| file.role == FileRole::ModelJson)
    }
}

/// Asset manifest v2 (SPEC-0013 §4.1).
///
/// Field order is the canonical order the publisher emits, so serializing this
/// type produces the canonical form; verification, however, always uses the
/// exact bytes of the received `manifest.json` (SPEC-0013-R1, R2).
///
/// `signing_key_id` is optional and absent from a pinned manifest
/// (ADR-0042). It is reserved for a future remote catalog and is never
/// serialized when absent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetManifest {
    pub schema: u16,
    pub channel: String,
    pub manifest_id: String,
    pub generated_at: String,
    pub minimum_app_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_key_id: Option<String>,
    pub assets: Vec<AssetEntry>,
}

/// Serde adapter for the lowercase hex SHA-256 in `files[].sha256`.
///
/// The manifest stores the digest as 64 lowercase hex characters; the public
/// type keeps the 32 raw bytes (SPEC-0013 §4.2). Uppercase, truncated, and
/// non-hex values are rejected here so every parsed digest is well formed.
mod sha256_hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    const HEX: &[u8; 16] = b"0123456789abcdef";

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], serializer: S) -> Result<S::Ok, S::Error> {
        let mut text = String::with_capacity(64);
        for byte in bytes {
            text.push(char::from(HEX[usize::from(byte >> 4)]));
            text.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        serializer.serialize_str(&text)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
        let text = <&str>::deserialize(deserializer)?;
        decode(text)
            .ok_or_else(|| D::Error::custom("sha256 must be 64 lowercase hexadecimal characters"))
    }

    pub(crate) fn decode(text: &str) -> Option<[u8; 32]> {
        if text.len() != 64 {
            return None;
        }
        let mut bytes = [0_u8; 32];
        for (index, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let high = nibble(pair[0])?;
            let low = nibble(pair[1])?;
            bytes[index] = (high << 4) | low;
        }
        Some(bytes)
    }

    fn nibble(character: u8) -> Option<u8> {
        match character {
            b'0'..=b'9' => Some(character - b'0'),
            b'a'..=b'f' => Some(character - b'a' + 10),
            _ => None,
        }
    }
}

/// What the engine can do right now (SPEC-0013 §4.4, R17).
///
/// `Filename` and `Lexical` are `Ready` at install with no provisioned asset
/// ([ADR-0018](../../docs/adr/0018-lexical-first-availability.md)); every other
/// capability depends on verified assets or on a hardware/OS probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityKind {
    Filename,
    Lexical,
    Semantic,
    Rerank,
    Ocr,
    Visual,
    Npu,
}

impl CapabilityKind {
    /// Every capability, in a stable order.
    pub const ALL: [Self; 7] = [
        Self::Filename,
        Self::Lexical,
        Self::Semantic,
        Self::Rerank,
        Self::Ocr,
        Self::Visual,
        Self::Npu,
    ];

    /// Stable label used by events, records, and the shell.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Filename => "filename",
            Self::Lexical => "lexical",
            Self::Semantic => "semantic",
            Self::Rerank => "rerank",
            Self::Ocr => "ocr",
            Self::Visual => "visual",
            Self::Npu => "npu",
        }
    }

    /// Whether the capability is available with no provisioned asset at all.
    #[must_use]
    pub fn needs_no_asset(self) -> bool {
        matches!(self, Self::Filename | Self::Lexical)
    }
}

/// The state of one capability (SPEC-0013 §4.4, R17).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityState {
    /// The assets or hardware it needs are absent.
    Unavailable,
    /// Its assets are being installed, verified, or parity-checked.
    Provisioning,
    /// It is usable now.
    Ready,
    /// It cannot become usable without a repair, an app update, or hardware.
    Failed(CapabilityFailure),
}

impl CapabilityState {
    /// Whether the capability is usable.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    /// Stable label used by events and records.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Provisioning => "provisioning",
            Self::Ready => "ready",
            Self::Failed(_) => "failed",
        }
    }
}

/// Why a capability failed (SPEC-0013 §4.4, R21).
///
/// Every variant names an asset ID, a provider, or nothing at all; none carries
/// a filesystem path, document content, or an installation identifier.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityFailure {
    /// A required asset is not installed.
    AssetMissing(AssetId),
    /// An installed asset failed its hash check.
    AssetCorrupt(AssetId),
    /// The manifest signature was refused.
    SignatureRejected,
    /// Parity-on-load rejected the provider (SPEC-0005-R17).
    ParityRejected { provider: ProviderId },
    /// No compatible asset exists for this platform.
    UnsupportedPlatform,
    /// A repair would restore the capability.
    RepairRequired(AssetId),
}

impl CapabilityFailure {
    /// Stable label of the failure kind, without its payload.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AssetMissing(_) => "asset_missing",
            Self::AssetCorrupt(_) => "asset_corrupt",
            Self::SignatureRejected => "signature_rejected",
            Self::ParityRejected { .. } => "parity_rejected",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::RepairRequired(_) => "repair_required",
        }
    }

    /// The asset the failure refers to, when it refers to one.
    #[must_use]
    pub fn asset(&self) -> Option<&AssetId> {
        match self {
            Self::AssetMissing(id) | Self::AssetCorrupt(id) | Self::RepairRequired(id) => Some(id),
            Self::SignatureRejected | Self::ParityRejected { .. } | Self::UnsupportedPlatform => {
                None
            }
        }
    }
}

/// The current capability states (SPEC-0013 §4.4, R18).
///
/// `states` always names every [`CapabilityKind`] exactly once, in
/// [`CapabilityKind::ALL`] order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProvisionCapabilities {
    pub states: Vec<(CapabilityKind, CapabilityState)>,
}

impl ProvisionCapabilities {
    /// Build a set of states, filling anything unlisted with
    /// [`CapabilityState::Unavailable`] and dropping duplicates (the first
    /// entry wins), so the stored vector never contradicts itself.
    #[must_use]
    pub fn new(states: impl IntoIterator<Item = (CapabilityKind, CapabilityState)>) -> Self {
        let mut collected = Vec::new();
        for (kind, state) in states {
            if collected.iter().any(|(seen, _)| *seen == kind) {
                continue;
            }
            collected.push((kind, state));
        }
        for kind in CapabilityKind::ALL {
            if !collected.iter().any(|(seen, _)| *seen == kind) {
                collected.push((kind, CapabilityState::Unavailable));
            }
        }
        collected.sort_by_key(|(kind, _)| *kind);
        Self { states: collected }
    }

    /// The state of one capability.
    #[must_use]
    pub fn state(&self, kind: CapabilityKind) -> &CapabilityState {
        self.states
            .iter()
            .find(|(seen, _)| *seen == kind)
            .map_or(&CapabilityState::Unavailable, |(_, state)| state)
    }

    /// Whether one capability is usable.
    #[must_use]
    pub fn is_ready(&self, kind: CapabilityKind) -> bool {
        self.state(kind).is_ready()
    }

    /// The capabilities that are usable right now.
    #[must_use]
    pub fn ready(&self) -> Vec<CapabilityKind> {
        self.states
            .iter()
            .filter(|(_, state)| state.is_ready())
            .map(|(kind, _)| *kind)
            .collect()
    }
}

/// Semantic coverage of one index root (SPEC-0013 §4.4, R19).
///
/// The counts are exact numbers read from the store, never estimates.
/// `coverage` is `embedded / total`, `1.0` when `total == 0`, and `0.0` when no
/// generation is active or the store is still counting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootCoverage {
    /// Opaque engine root ID; never a path.
    pub root_id: String,
    /// The active semantic generation, or `None` when the root has none.
    pub generation_id: Option<i64>,
    /// Passages in the root that have a vector or still owe one: not those that
    /// a finished source file leaves out on purpose (ADR-0075).
    pub passages_total: u64,
    /// Passages that carry a vector for the active generation.
    pub passages_embedded: u64,
    /// `embedded / total`, `1.0` for an empty root, `0.0` without a generation.
    pub coverage: f64,
    /// The store has not counted every file yet (SPEC-0006-R65). The counts and
    /// `coverage` are zero then, also for an empty root, and say nothing.
    #[serde(default)]
    pub counting: bool,
}

impl RootCoverage {
    /// Build a coverage reading from exact counts (SPEC-0013-R19).
    #[must_use]
    pub fn new(
        root_id: impl Into<String>,
        generation_id: Option<i64>,
        passages_total: u64,
        passages_embedded: u64,
    ) -> Self {
        Self {
            root_id: root_id.into(),
            generation_id,
            passages_total,
            passages_embedded,
            coverage: coverage_ratio(generation_id, passages_total, passages_embedded),
            counting: false,
        }
    }

    /// The reading for a generation whose files are still being counted.
    #[must_use]
    pub fn counting(root_id: impl Into<String>, generation_id: i64) -> Self {
        Self {
            coverage: 0.0,
            counting: true,
            ..Self::new(root_id, Some(generation_id), 0, 0)
        }
    }

    /// Whether this root is fully embedded for its active generation.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.coverage >= 1.0
    }
}

/// The coverage fraction for a set of exact counts (SPEC-0013-R19).
///
/// A root with no semantic generation has nothing to embed, so its coverage is
/// `0.0`; a root with no passages is fully covered; otherwise the fraction is
/// clamped to `[0, 1]` so a transient count skew never reports more than
/// complete.
#[must_use]
pub fn coverage_ratio(
    generation_id: Option<i64>,
    passages_total: u64,
    passages_embedded: u64,
) -> f64 {
    if generation_id.is_none() {
        return 0.0;
    }
    if passages_total == 0 {
        return 1.0;
    }
    let ratio = passages_embedded as f64 / passages_total as f64;
    ratio.clamp(0.0, 1.0)
}

/// Encode a SHA-256 digest as the 64 lowercase hex characters the manifest
/// uses.
#[must_use]
pub fn sha256_hex(bytes: &[u8; 32]) -> String {
    let mut text = String::with_capacity(64);
    for byte in bytes {
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
    }
    text
}

/// Decode a 64-character lowercase hex SHA-256, rejecting anything else.
#[must_use]
pub fn sha256_from_hex(text: &str) -> Option<[u8; 32]> {
    sha256_hex::decode(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_roundtrips_and_rejects_uppercase_or_short_text() {
        let digest = [0xab_u8; 32];
        let text = sha256_hex(&digest);
        assert_eq!(text.len(), 64);
        assert_eq!(sha256_from_hex(&text), Some(digest));
        assert_eq!(sha256_from_hex(&text.to_uppercase()), None);
        assert_eq!(sha256_from_hex(&text[..63]), None);
        assert_eq!(sha256_from_hex(&format!("{text}0")), None);
        assert_eq!(sha256_from_hex(&"g".repeat(64)), None);
    }

    #[test]
    fn isa_support_is_within_a_family_and_baseline_is_universal() {
        assert!(CpuIsaLevel::Amx.supports(CpuIsaLevel::Avx2));
        assert!(CpuIsaLevel::Avx2.supports(CpuIsaLevel::Baseline));
        assert!(CpuIsaLevel::NeonDotProd.supports(CpuIsaLevel::Neon));
        assert!(!CpuIsaLevel::Avx2.supports(CpuIsaLevel::Avx512));
        assert!(!CpuIsaLevel::Neon.supports(CpuIsaLevel::Avx2));
        assert!(!CpuIsaLevel::Avx2.supports(CpuIsaLevel::Neon));
    }

    #[test]
    fn asset_class_model_detection_covers_every_model_class() {
        assert!(AssetClass::EmbeddingModel.is_model());
        assert!(AssetClass::RerankerModel.is_model());
        assert!(AssetClass::OcrPack.is_model());
        assert!(AssetClass::VisualPack.is_model());
        assert!(!AssetClass::Runtime.is_model());
        assert!(!AssetClass::ExecutionProvider.is_model());
        assert!(!AssetClass::Notices.is_model());
    }

    // SPEC-0013-R19: coverage uses the exact counts it was given.
    #[test]
    fn coverage_uses_exact_counts() {
        let coverage = RootCoverage::new("root-a", Some(7), 1_000, 250);
        assert_eq!(coverage.passages_total, 1_000);
        assert_eq!(coverage.passages_embedded, 250);
        assert!((coverage.coverage - 0.25).abs() < f64::EPSILON);
        assert!(!coverage.is_complete());

        let skewed = RootCoverage::new("root-a", Some(7), 10, 11);
        assert!((skewed.coverage - 1.0).abs() < f64::EPSILON);
    }

    // SPEC-0013-R19: an empty root is complete, not undefined.
    #[test]
    fn coverage_of_empty_root_is_complete() {
        let coverage = RootCoverage::new("root-empty", Some(3), 0, 0);
        assert!((coverage.coverage - 1.0).abs() < f64::EPSILON);
        assert!(coverage.is_complete());
        assert!((coverage_ratio(Some(3), 0, 0) - 1.0).abs() < f64::EPSILON);
    }

    // SPEC-0013-R19: no active generation is zero coverage, not an error.
    #[test]
    fn coverage_without_generation_is_zero() {
        let coverage = RootCoverage::new("root-b", None, 500, 500);
        assert_eq!(coverage.coverage, 0.0);
        assert!(!coverage.is_complete());
        // Even an empty root without a generation reports zero.
        assert_eq!(RootCoverage::new("root-b", None, 0, 0).coverage, 0.0);
    }

    // SPEC-0013-R19, SPEC-0006-R65: zero counts are not an empty root while the
    // store counts, and a payload of an older build has no such field.
    #[test]
    fn counting_coverage_is_never_complete() {
        let coverage = RootCoverage::counting("root-a", 7);
        assert!(coverage.counting);
        assert_eq!(coverage.generation_id, Some(7));
        assert_eq!(
            (coverage.passages_total, coverage.passages_embedded),
            (0, 0)
        );
        assert_eq!(coverage.coverage, 0.0);
        assert!(!coverage.is_complete());

        let old = r#"{"root_id":"a","generation_id":7,"passages_total":4,
                      "passages_embedded":4,"coverage":1.0}"#;
        let old: RootCoverage = serde_json::from_str(old).unwrap();
        assert!(!old.counting);
    }

    // SPEC-0013-R19: each root and generation is reported separately.
    #[test]
    fn coverage_is_per_root_and_generation() {
        let first = RootCoverage::new("root-a", Some(1), 100, 40);
        let second = RootCoverage::new("root-b", Some(2), 100, 90);
        let third = RootCoverage::new("root-a", Some(3), 100, 100);
        assert!((first.coverage - 0.4).abs() < f64::EPSILON);
        assert!((second.coverage - 0.9).abs() < f64::EPSILON);
        assert!((third.coverage - 1.0).abs() < f64::EPSILON);
        assert_ne!(first.generation_id, third.generation_id);
    }

    // SPEC-0013-R17/R18: every capability is named exactly once, in order.
    #[test]
    fn capability_set_names_every_capability_once() {
        let mut capabilities = ProvisionCapabilities::new([
            (CapabilityKind::Semantic, CapabilityState::Provisioning),
            (CapabilityKind::Lexical, CapabilityState::Ready),
            (
                CapabilityKind::Lexical,
                CapabilityState::Failed(CapabilityFailure::UnsupportedPlatform),
            ),
            (CapabilityKind::Filename, CapabilityState::Ready),
        ]);
        assert_eq!(capabilities.states.len(), CapabilityKind::ALL.len());
        assert_eq!(
            capabilities
                .states
                .iter()
                .map(|(kind, _)| *kind)
                .collect::<Vec<_>>(),
            CapabilityKind::ALL.to_vec()
        );
        // The first entry wins over a later duplicate.
        assert!(capabilities.is_ready(CapabilityKind::Lexical));
        assert!(capabilities.is_ready(CapabilityKind::Filename));
        assert_eq!(
            capabilities.state(CapabilityKind::Semantic),
            &CapabilityState::Provisioning
        );
        assert_eq!(
            capabilities.ready(),
            vec![CapabilityKind::Filename, CapabilityKind::Lexical]
        );

        // A failure names an asset but never a path.
        capabilities = ProvisionCapabilities::new([(
            CapabilityKind::Semantic,
            CapabilityState::Failed(CapabilityFailure::AssetCorrupt(AssetId(
                "embed/example/2026.12".to_owned(),
            ))),
        )]);
        let state = capabilities.state(CapabilityKind::Semantic);
        assert_eq!(state.as_str(), "failed");
        match state {
            CapabilityState::Failed(failure) => {
                assert_eq!(failure.as_str(), "asset_corrupt");
                assert_eq!(
                    failure.asset().map(AssetId::as_str),
                    Some("embed/example/2026.12")
                );
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn capability_states_carry_stable_labels() {
        assert_eq!(CapabilityState::Ready.as_str(), "ready");
        assert_eq!(CapabilityState::Provisioning.as_str(), "provisioning");
        assert_eq!(CapabilityState::Unavailable.as_str(), "unavailable");
        assert_eq!(CapabilityKind::Semantic.as_str(), "semantic");
        assert!(CapabilityKind::Filename.needs_no_asset());
        assert!(CapabilityKind::Lexical.needs_no_asset());
        assert!(!CapabilityKind::Semantic.needs_no_asset());
        assert_eq!(
            CapabilityFailure::ParityRejected {
                provider: crate::infer::ProviderId::cpu()
            }
            .as_str(),
            "parity_rejected"
        );
    }
}
