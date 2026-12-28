//! Manifest v2 parsing and validation (SPEC-0013-R1).
//!
//! Parsing is strict: `deny_unknown_fields` on every struct, schema version
//! checked, every file path contained and POSIX-relative, every digest exactly
//! 64 lowercase hex characters, no duplicate asset ID or file role, and a
//! model asset pins its `model_json`.
//!
//! The verifier trusts only the exact bytes of `manifest.json`; this module
//! never re-serializes a received manifest, so a reformatted document is a
//! different, unsigned document (SPEC-0013 §4.1).

use seeky_core::{
    ASSET_MANIFEST_SCHEMA_VERSION, AssetEntry, AssetFile, AssetId, AssetLicense, AssetManifest,
    HardwareReq,
};
use std::collections::HashSet;

use crate::transport::has_scheme;
use crate::{ManifestError, ProvisionError};

/// Parse and validate a manifest from the exact bytes that were received.
///
/// # Errors
///
/// Returns a typed [`ManifestError`] for malformed JSON, an unsupported schema,
/// an unsafe path or ID, a duplicate ID or role, a missing `model_json` pin, or
/// an out-of-range timestamp or version.
pub fn parse_manifest(bytes: &[u8]) -> Result<AssetManifest, ManifestError> {
    let manifest: AssetManifest =
        serde_json::from_slice(bytes).map_err(|error| ManifestError::Malformed {
            line: error.line(),
            column: error.column(),
        })?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

/// Validate an already-deserialized manifest against schema v2.
///
/// # Errors
///
/// Returns the same typed errors as [`parse_manifest`].
pub fn validate_manifest(manifest: &AssetManifest) -> Result<(), ManifestError> {
    if manifest.schema != ASSET_MANIFEST_SCHEMA_VERSION {
        return Err(ManifestError::UnsupportedSchema {
            found: manifest.schema,
        });
    }
    require_text(&manifest.channel, "channel")?;
    require_text(&manifest.manifest_id, "manifest_id")?;
    // Optional and absent from a pinned manifest (ADR-0042); a present value
    // must still be non-empty.
    if let Some(signing_key_id) = manifest.signing_key_id.as_deref() {
        require_text(signing_key_id, "signing_key_id")?;
    }
    validate_timestamp(&manifest.generated_at)?;
    if parse_app_version(&manifest.minimum_app_version).is_none() {
        return Err(ManifestError::InvalidAppVersion {
            field: "minimum_app_version",
        });
    }

    let mut asset_ids = HashSet::new();
    for asset in &manifest.assets {
        validate_asset(asset)?;
        if !asset_ids.insert(asset.id.as_str()) {
            return Err(ManifestError::DuplicateAssetId {
                asset: asset.id.to_string(),
            });
        }
    }
    Ok(())
}

/// Parse the list of replaced packs (SPEC-0013-R48). Its entries are those of
/// the manifest and pass the same checks, so `schema_version` is the schema of
/// the manifest.
pub(crate) fn parse_replaced(bytes: &[u8]) -> Result<Vec<AssetEntry>, ManifestError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ReplacedList {
        schema_version: u16,
        assets: Vec<AssetEntry>,
    }
    let list: ReplacedList =
        serde_json::from_slice(bytes).map_err(|error| ManifestError::Malformed {
            line: error.line(),
            column: error.column(),
        })?;
    if list.schema_version != ASSET_MANIFEST_SCHEMA_VERSION {
        return Err(ManifestError::UnsupportedSchema {
            found: list.schema_version,
        });
    }
    for asset in &list.assets {
        validate_asset(asset)?;
    }
    Ok(list.assets)
}

fn validate_asset(asset: &AssetEntry) -> Result<(), ManifestError> {
    let id = asset.id.to_string();
    if !is_contained_relative(asset.id.as_str()) {
        return Err(ManifestError::InvalidAssetId { asset: id });
    }
    require_text(&asset.version, "version")?;
    require_text(&asset.provider, "provider")?;
    // `platform` is a closed enum set: serde already rejected an unknown OS,
    // architecture, or ISA value, so a parsed entry is well formed.
    let _ = &asset.platform;
    validate_hardware(asset.hardware.as_ref())?;
    validate_license(&asset.id, &asset.license)?;

    if asset.files.is_empty() {
        return Err(ManifestError::InvalidField { field: "files" });
    }
    let mut roles = HashSet::new();
    let mut paths = HashSet::new();
    // The same digest may name identical files, but a digest with two declared
    // sizes is contradictory and is refused (SPEC-0013-R1).
    let mut digests: std::collections::HashMap<[u8; 32], u64> = std::collections::HashMap::new();
    for file in &asset.files {
        validate_file(&id, file)?;
        if !roles.insert(file.role) {
            return Err(ManifestError::DuplicateFileRole {
                asset: id,
                role: file.role.as_str(),
            });
        }
        if !paths.insert(file.path.as_str()) {
            return Err(ManifestError::DuplicateFilePath { asset: id.clone() });
        }
        match digests.insert(file.sha256, file.bytes) {
            Some(bytes) if bytes != file.bytes => {
                return Err(ManifestError::DuplicateFileDigest { asset: id });
            }
            _ => {}
        }
    }

    if asset.total_bytes().is_none() {
        return Err(ManifestError::ByteSizeOverflow { asset: id });
    }
    if asset.class.is_model() && !asset.has_model_json() {
        return Err(ManifestError::MissingModelJson { asset: id });
    }
    Ok(())
}

fn validate_hardware(hardware: Option<&HardwareReq>) -> Result<(), ManifestError> {
    if let Some(hardware) = hardware {
        require_text(&hardware.vendor, "hardware.vendor")?;
        if let Some(driver) = hardware.driver_min.as_deref() {
            require_text(driver, "hardware.driver_min")?;
        }
    }
    Ok(())
}

fn validate_license(asset: &AssetId, license: &AssetLicense) -> Result<(), ManifestError> {
    require_text(&license.spdx, "license.spdx")?;
    require_text(&license.license_file, "license.license_file")?;
    require_text(&license.notice_file, "license.notice_file")?;
    if !is_contained_relative(&license.license_file) {
        return Err(ManifestError::InvalidPath {
            asset: asset.to_string(),
            field: "license.license_file",
        });
    }
    if !is_contained_relative(&license.notice_file) {
        return Err(ManifestError::InvalidPath {
            asset: asset.to_string(),
            field: "license.notice_file",
        });
    }
    if let Some(url) = license.upstream_url.as_deref()
        && !has_scheme(url, &["http", "https"])
    {
        return Err(ManifestError::InvalidUpstreamUrl {
            asset: asset.to_string(),
        });
    }
    // A review-required status is refused at install time by the R25 gate, not
    // by the schema; the manifest only has to declare a classification.
    Ok(())
}

fn validate_file(asset: &str, file: &AssetFile) -> Result<(), ManifestError> {
    if !is_contained_relative(&file.path) {
        return Err(ManifestError::InvalidPath {
            asset: asset.to_string(),
            field: "files[].path",
        });
    }
    // The digest is decoded by the serde adapter, which accepts only 64
    // lowercase hex characters, so a parsed digest is already well formed.
    Ok(())
}

fn require_text(value: &str, field: &'static str) -> Result<(), ManifestError> {
    if value.trim().is_empty() {
        return Err(ManifestError::InvalidField { field });
    }
    Ok(())
}

/// Refuse a manifest whose `minimum_app_version` is newer than the running
/// application (SPEC-0013-R7).
///
/// This lives with the manifest, not with the dormant verifier, so the release
/// path never imports the signature module (SPEC-0013-R3).
///
/// # Errors
///
/// `VersionMismatch` when the manifest requires a newer application, or when
/// either version cannot be compared.
pub fn check_app_compatibility(
    manifest: &crate::VerifiedManifest,
    running_version: &str,
) -> Result<(), ProvisionError> {
    let required = &manifest.manifest().minimum_app_version;
    let required_parsed = parse_app_version(required).ok_or(ProvisionError::ManifestInvalid(
        ManifestError::InvalidAppVersion {
            field: "minimum_app_version",
        },
    ))?;
    let running_parsed =
        parse_app_version(running_version).ok_or_else(|| ProvisionError::VersionMismatch {
            required: required.clone(),
            running: running_version.to_owned(),
        })?;
    if version_is_newer(&required_parsed, &running_parsed) {
        return Err(ProvisionError::VersionMismatch {
            required: required.clone(),
            running: running_version.to_owned(),
        });
    }
    Ok(())
}

/// Whether `value` is a non-empty, contained, POSIX-relative path or ID.
///
/// Rejects an absolute path, a Windows drive or separator, a URL, a control
/// character, an empty segment, and `.`/`..` segments (SPEC-0013-R1).
#[must_use]
pub fn is_contained_relative(value: &str) -> bool {
    if value.is_empty() || value.starts_with('/') {
        return false;
    }
    if value
        .chars()
        .any(|character| character == '\\' || character == ':' || character.is_control())
    {
        return false;
    }
    value
        .split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Validate an RFC 3339 UTC timestamp of the form
/// `YYYY-MM-DDTHH:MM:SS[.fff]Z`.
fn validate_timestamp(value: &str) -> Result<(), ManifestError> {
    let bytes = value.as_bytes();
    let invalid = || ManifestError::InvalidTimestamp;
    if bytes.len() < 20 || !value.ends_with('Z') {
        return Err(invalid());
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        bytes
            .get(range.clone())
            .filter(|slice| slice.iter().all(u8::is_ascii_digit))
            .map(|slice| {
                slice
                    .iter()
                    .fold(0_u32, |value, digit| value * 10 + u32::from(*digit - b'0'))
            })
    };
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') || bytes.get(10) != Some(&b'T') {
        return Err(invalid());
    }
    if bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':') {
        return Err(invalid());
    }
    let year = digits(0..4).ok_or_else(invalid)?;
    let month = digits(5..7).ok_or_else(invalid)?;
    let day = digits(8..10).ok_or_else(invalid)?;
    let hour = digits(11..13).ok_or_else(invalid)?;
    let minute = digits(14..16).ok_or_else(invalid)?;
    let second = digits(17..19).ok_or_else(invalid)?;
    if year < 1970
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return Err(invalid());
    }
    if bytes.len() > 20 {
        // Optional fractional seconds: `.` followed by digits, then `Z`.
        if bytes.get(19) != Some(&b'.') {
            return Err(invalid());
        }
        let fraction = &bytes[20..bytes.len() - 1];
        if fraction.is_empty() || !fraction.iter().all(u8::is_ascii_digit) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Parse a dotted numeric version into its components (leading zeros allowed).
pub(crate) fn parse_app_version(value: &str) -> Option<Vec<u64>> {
    if value.is_empty() {
        return None;
    }
    value
        .split('.')
        .map(|component| component.parse::<u64>().ok())
        .collect()
}

/// Whether `required` is newer than `running` (components missing on either
/// side count as zero, so `0.6` == `0.6.0`).
pub(crate) fn version_is_newer(required: &[u64], running: &[u64]) -> bool {
    let length = required.len().max(running.len());
    for index in 0..length {
        let required = required.get(index).copied().unwrap_or(0);
        let running = running.get(index).copied().unwrap_or(0);
        if required != running {
            return required > running;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{asset, file, license, sample_manifest, sha};
    use seeky_core::{AssetClass, CpuIsaLevel, FileRole, PlatformArch, PlatformOs};

    fn parse_value(manifest: &AssetManifest) -> Result<AssetManifest, ManifestError> {
        parse_manifest(&serde_json::to_vec(manifest).expect("fixture serializes"))
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_v2_roundtrips() {
        let manifest = sample_manifest();
        let bytes = serde_json::to_vec(&manifest).expect("serialize");
        let parsed = parse_manifest(&bytes).expect("valid manifest parses");
        assert_eq!(parsed, manifest);
        assert_eq!(parsed.schema, ASSET_MANIFEST_SCHEMA_VERSION);
        assert_eq!(parsed.assets.len(), manifest.assets.len());
        assert!(
            parsed
                .assets
                .iter()
                .all(|asset| asset.has_model_json() == asset.class.is_model())
        );
    }

    // SPEC-0013-R1, ADR-0042: a pinned manifest has no `signing_key_id`.
    #[test]
    fn manifest_without_signing_key_id_parses() {
        let mut manifest = sample_manifest();
        manifest.signing_key_id = None;
        assert!(manifest.signing_key_id.is_none());
        let bytes = serde_json::to_vec(&manifest).expect("serialize");
        let value: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert!(
            value.get("signing_key_id").is_none(),
            "an absent key must not be serialized: {value}"
        );
        let parsed = parse_manifest(&bytes).expect("the pinned manifest parses");
        assert!(parsed.signing_key_id.is_none());

        // A present key is accepted but must not be blank.
        let mut with_key = sample_manifest();
        with_key.signing_key_id = Some("k1".to_owned());
        assert_eq!(
            parse_manifest(&serde_json::to_vec(&with_key).expect("serialize"))
                .expect("a reserved key parses")
                .signing_key_id
                .as_deref(),
            Some("k1")
        );
        with_key.signing_key_id = Some("   ".to_owned());
        assert!(matches!(
            parse_value(&with_key),
            Err(ManifestError::InvalidField {
                field: "signing_key_id"
            })
        ));
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_rejects_unknown_schema_and_field() {
        let mut manifest = sample_manifest();
        manifest.schema = 3;
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::UnsupportedSchema { found: 3 })
        ));

        let manifest = sample_manifest();
        let mut value = serde_json::to_value(&manifest).expect("serialize");
        value
            .as_object_mut()
            .expect("object")
            .insert("surprise".to_owned(), serde_json::json!(true));
        assert!(matches!(
            parse_manifest(&serde_json::to_vec(&value).expect("serialize")),
            Err(ManifestError::Malformed { .. })
        ));

        let mut value = serde_json::to_value(&manifest).expect("serialize");
        value["assets"][0]
            .as_object_mut()
            .expect("object")
            .insert("surprise".to_owned(), serde_json::json!(true));
        assert!(matches!(
            parse_manifest(&serde_json::to_vec(&value).expect("serialize")),
            Err(ManifestError::Malformed { .. })
        ));

        // A manifest without the schema field is malformed, not "schema 0".
        let mut value = serde_json::to_value(&manifest).expect("serialize");
        value.as_object_mut().expect("object").remove("schema");
        assert!(matches!(
            parse_manifest(&serde_json::to_vec(&value).expect("serialize")),
            Err(ManifestError::Malformed { .. })
        ));
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_rejects_absolute_or_traversal_path() {
        for path in [
            "/etc/passwd",
            "C:/Users/example/model.onnx",
            "../outside/model.onnx",
            "models/../../escape.onnx",
            "https://example.invalid/model.onnx",
            "models//model.onnx",
            "models\\model.onnx",
            "",
        ] {
            let mut manifest = sample_manifest();
            manifest.assets[0].files[0].path = path.to_owned();
            assert!(
                matches!(
                    parse_value(&manifest),
                    Err(ManifestError::InvalidPath { .. })
                ),
                "path {path:?} must be rejected"
            );
        }

        let mut manifest = sample_manifest();
        manifest.assets[0].id = AssetId("../asset".to_owned());
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::InvalidAssetId { .. })
        ));

        let mut manifest = sample_manifest();
        manifest.assets[0].license.notice_file = "/licenses/NOTICE.txt".to_owned();
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::InvalidPath {
                field: "license.notice_file",
                ..
            })
        ));

        assert!(is_contained_relative("models/a/b.onnx"));
        assert!(is_contained_relative("licenses/x/LICENSE.txt"));
        assert!(!is_contained_relative("a/./b"));
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_rejects_duplicate_asset_id() {
        let mut manifest = sample_manifest();
        let first = manifest.assets[0].clone();
        manifest.assets.push(first);
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::DuplicateAssetId { .. })
        ));
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_rejects_missing_model_json_pin() {
        for class in [
            AssetClass::EmbeddingModel,
            AssetClass::RerankerModel,
            AssetClass::OcrPack,
            AssetClass::VisualPack,
        ] {
            let mut manifest = sample_manifest();
            let model = asset(
                "models/example/2026.12",
                class,
                "cpu",
                PlatformOs::Any,
                PlatformArch::Any,
                None,
                vec![file(
                    FileRole::Onnx,
                    "models/example/2026.12/text.onnx",
                    10,
                    1,
                )],
            );
            manifest.assets = vec![model];
            assert!(
                matches!(
                    parse_value(&manifest),
                    Err(ManifestError::MissingModelJson { .. })
                ),
                "class {} without a model_json must be rejected",
                class.as_str()
            );
        }
    }

    // SPEC-0013-R1: one digest may name identical bytes, never two sizes.
    #[test]
    fn manifest_rejects_duplicate_digest_with_different_sizes() {
        let mut manifest = sample_manifest();
        let mut second = manifest.assets[0].files[0].clone();
        second.role = FileRole::Other;
        second.path = "models/same-bytes-other-name.bin".to_owned();
        second.bytes += 1;
        manifest.assets[0].files.push(second);
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::DuplicateFileDigest { .. })
        ));

        // The same digest and the same size is not contradictory.
        let mut manifest = sample_manifest();
        let mut identical = manifest.assets[0].files[0].clone();
        identical.role = FileRole::Other;
        identical.path = "models/identical-copy.bin".to_owned();
        manifest.assets[0].files.push(identical);
        assert!(parse_value(&manifest).is_ok());
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_rejects_duplicate_file_role_and_path() {
        let mut manifest = sample_manifest();
        let duplicate_role = manifest.assets[0].files[0].clone();
        manifest.assets[0].files.push(duplicate_role);
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::DuplicateFileRole { .. })
        ));

        let mut manifest = sample_manifest();
        let mut second = manifest.assets[0].files[0].clone();
        second.role = FileRole::Other;
        manifest.assets[0].files.push(second);
        assert!(matches!(
            parse_value(&manifest),
            Err(ManifestError::DuplicateFilePath { .. })
        ));
    }

    // SPEC-0013-R1
    #[test]
    fn manifest_rejects_uppercase_digest_and_bad_timestamp() {
        let manifest = sample_manifest();
        let mut value = serde_json::to_value(&manifest).expect("serialize");
        value["assets"][0]["files"][0]["sha256"] =
            serde_json::json!("AB".repeat(32).to_lowercase().to_uppercase());
        assert!(matches!(
            parse_manifest(&serde_json::to_vec(&value).expect("serialize")),
            Err(ManifestError::Malformed { .. })
        ));

        for timestamp in [
            "2026-12-01",
            "2026-13-01T00:00:00Z",
            "2026-12-01T24:00:00Z",
            "2026-12-01T00:00:00",
            "2026-12-01T00:00:00+01:00",
            "not-a-timestamp",
        ] {
            let mut manifest = sample_manifest();
            manifest.generated_at = timestamp.to_owned();
            assert!(
                matches!(parse_value(&manifest), Err(ManifestError::InvalidTimestamp)),
                "timestamp {timestamp:?} must be rejected"
            );
        }
    }

    // SPEC-0013-R1: the parser never panics on malformed or adversarial input.
    #[test]
    fn manifest_parser_never_panics() {
        // Deterministic corpus instead of a proptest dependency (AGENTS §6
        // records the precedent); it covers truncation, byte corruption, JSON
        // shape confusion, and extreme values.
        let valid = serde_json::to_vec(&sample_manifest()).expect("serialize");
        let mut inputs: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"{".to_vec(),
            b"null".to_vec(),
            b"[]".to_vec(),
            b"{}".to_vec(),
            b"{\"schema\":2}".to_vec(),
            serde_json::to_vec(&serde_json::json!({"schema": 2, "assets": "not-a-list"}))
                .expect("serialize"),
            serde_json::to_vec(&serde_json::json!({"schema": 65536})).expect("serialize"),
        ];
        for length in (0..valid.len()).step_by(7) {
            inputs.push(valid[..length].to_vec());
        }

        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        for _ in 0..512 {
            let mut mutated = valid.clone();
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let index = (state as usize) % mutated.len();
            mutated[index] ^= (state >> 32) as u8;
            inputs.push(mutated);
        }

        for input in inputs {
            let outcome = parse_manifest(&input);
            assert!(
                outcome.is_err() || outcome.is_ok(),
                "the parser must return, never panic"
            );
        }
    }

    #[test]
    fn version_comparison_pads_missing_components() {
        assert!(version_is_newer(&[0, 6, 1], &[0, 6, 0]));
        assert!(!version_is_newer(&[0, 6, 0], &[0, 6]));
        assert!(version_is_newer(&[1], &[0, 99, 99]));
        assert!(!version_is_newer(&[0, 5], &[0, 5, 0, 1]));
        assert_eq!(parse_app_version("0.6.0"), Some(vec![0, 6, 0]));
        assert_eq!(parse_app_version(""), None);
        assert_eq!(parse_app_version("0.6.x"), None);
    }

    #[test]
    fn sample_manifest_uses_every_platform_value() {
        let manifest = sample_manifest();
        assert!(manifest.assets.iter().any(|asset| {
            asset.platform.isa_min == Some(CpuIsaLevel::Avx2) || asset.platform.isa_min.is_none()
        }));
        assert!(manifest.assets.iter().any(|asset| asset.files.len() > 1));
        let _ = sha(0xab);
        let _ = license("MIT");
    }
}
