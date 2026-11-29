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
    ModelJson,
    Tokenizer,
    Onnx,
    Parity,
    License,
    Notice,
    Other,
}

impl FileRole {
    /// Wire representation used by the manifest.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RuntimeLib => "runtime_lib",
            Self::ModelJson => "model_json",
            Self::Tokenizer => "tokenizer",
            Self::Onnx => "onnx",
            Self::Parity => "parity",
            Self::License => "license",
            Self::Notice => "notice",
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
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetManifest {
    pub schema: u16,
    pub channel: String,
    pub manifest_id: String,
    pub generated_at: String,
    pub minimum_app_version: String,
    pub signing_key_id: String,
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
}
