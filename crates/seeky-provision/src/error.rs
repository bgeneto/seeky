//! Typed provisioning errors (SPEC-0013-R1, R2, R7, R8, R9, R13, R14, R16).
//!
//! Every variant describes *what* failed and names an asset or a field, never
//! a filesystem path, a document, or a user identifier: an error can be
//! forwarded to the shell or written to a diagnostics record (SPEC-0013 §5.6).
//! The [`ProvisionError::kind`] projection is what events and the provisioning
//! record carry, so a payload never reaches a log line by accident.

use std::io;

use seeky_core::{AssetId, FileRole};
use thiserror::Error;

use crate::licensing::LicenseRefusal;

/// A manifest that cannot be parsed or does not satisfy schema v2.
#[derive(Debug, Error)]
pub enum ManifestError {
    /// The bytes are not JSON or do not match the v2 field set.
    #[error("manifest is not valid v2 JSON (line {line}, column {column})")]
    Malformed {
        /// One-based line of the parse failure.
        line: usize,
        /// One-based column of the parse failure.
        column: usize,
    },
    /// The declared schema version is not the one this build reads.
    #[error("unsupported asset-manifest schema version {found}; this build reads schema 2")]
    UnsupportedSchema {
        /// The version found in the manifest.
        found: u16,
    },
    /// A required scalar field is empty.
    #[error("manifest field `{field}` is empty")]
    InvalidField {
        /// The offending field.
        field: &'static str,
    },
    /// An asset ID is not a safe relative identifier.
    #[error("asset `{asset}` is not a relative POSIX identifier without `.` or `..` segments")]
    InvalidAssetId {
        /// The offending asset ID.
        asset: String,
    },
    /// Two assets share one ID.
    #[error("asset `{asset}` is listed more than once")]
    DuplicateAssetId {
        /// The duplicated asset ID.
        asset: String,
    },
    /// A path is absolute, a URL, or escapes its root.
    #[error("asset `{asset}` field `{field}` is not a contained relative POSIX path")]
    InvalidPath {
        /// The offending asset ID.
        asset: String,
        /// The offending manifest field.
        field: &'static str,
    },
    /// One asset declares the same file role twice.
    #[error("asset `{asset}` declares file role `{role}` more than once")]
    DuplicateFileRole {
        /// The offending asset ID.
        asset: String,
        /// The duplicated role.
        role: &'static str,
    },
    /// One asset declares the same file path twice.
    #[error("asset `{asset}` declares the same file path more than once")]
    DuplicateFilePath {
        /// The offending asset ID.
        asset: String,
    },
    /// One digest is declared with two different byte sizes.
    #[error("asset `{asset}` declares one SHA-256 with two different sizes")]
    DuplicateFileDigest {
        /// The offending asset ID.
        asset: String,
    },
    /// A model asset does not pin its `model.json`.
    #[error("model asset `{asset}` must pin a `model_json` file (SPEC-0013-R1)")]
    MissingModelJson {
        /// The offending asset ID.
        asset: String,
    },
    /// A licence upstream URL is not HTTP(S).
    #[error("asset `{asset}` declares a licence `upstream_url` that is not an HTTP(S) URL")]
    InvalidUpstreamUrl {
        /// The offending asset ID.
        asset: String,
    },
    /// The generation timestamp is not RFC 3339 UTC.
    #[error("manifest field `generated_at` is not an RFC 3339 UTC timestamp")]
    InvalidTimestamp,
    /// An app version is not dotted numeric.
    #[error("manifest field `{field}` is not a dotted numeric app version")]
    InvalidAppVersion {
        /// The offending field.
        field: &'static str,
    },
    /// Declared file sizes overflow the byte counter.
    #[error("asset `{asset}` declares a byte total that overflows u64")]
    ByteSizeOverflow {
        /// The offending asset ID.
        asset: String,
    },
}

/// Why a manifest source was refused (SPEC-0013-R2, R3, ADR-0042).
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ManifestRejection {
    /// A release build was asked to trust a manifest from anywhere but the
    /// bytes compiled into it.
    #[error("a release build trusts only the manifest compiled into the application")]
    ForeignSource,
}

/// Why a manifest signature was refused (SPEC-0013-R2).
///
/// Dormant: the pinned-manifest release path never produces this error
/// (ADR-0042). It remains for a future remote catalog and the non-shipping
/// SPEC-0015 helper.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SignatureRejection {
    /// The signature file is absent or empty.
    #[error("the signature file is missing")]
    MissingSignature,
    /// The signature file is not exactly 128 lowercase hex characters.
    #[error("the signature file is not exactly 128 lowercase hexadecimal characters")]
    MalformedSignature,
    /// The untrusted bytes did not expose a readable key ID.
    #[error("the manifest does not expose a readable `signing_key_id`")]
    MalformedKeyHint,
    /// The key ID is not in the compiled-in trusted set.
    #[error("signing key `{key_id}` is not in the compiled-in trusted set")]
    UnknownSigningKey {
        /// The key ID the untrusted manifest named.
        key_id: String,
    },
    /// The signature does not verify over the exact manifest bytes.
    #[error("the signature does not verify over the manifest bytes with the trusted key")]
    KeyDoesNotVerify,
}

/// Why an offline bundle was refused (SPEC-0013-R13).
#[derive(Debug, Error, PartialEq, Eq)]
pub enum BundleRejection {
    /// The file is not a ZIP archive at all.
    #[error("the offline bundle is not a readable ZIP archive")]
    NotAnArchive,
    /// The archive ended before an entry's declared bytes did.
    #[error("the offline bundle is truncated")]
    Truncated,
    /// An entry uses a feature this reader refuses (encryption, a data
    /// descriptor, or a compression method other than `store`).
    #[error("the offline bundle uses an unsupported entry feature (method {method})")]
    UnsupportedEntry {
        /// The ZIP compression method the entry declared.
        method: u16,
    },
    /// An entry's name is absolute or escapes the archive root.
    #[error("the offline bundle has an entry that escapes the bundle root")]
    EscapesBundleRoot,
    /// The archive carries no `manifest.json` or no `manifest.json.sig`.
    #[error("the offline bundle does not carry a signed manifest")]
    MissingManifest,
    /// An entry's header or name is internally inconsistent.
    #[error("the offline bundle is malformed")]
    Malformed,
    /// The bundle's channel is not the channel of the installed set.
    #[error("the offline bundle is for channel `{bundle}`, not the installed channel `{active}`")]
    ChannelMismatch {
        /// The channel the bundle's manifest names.
        bundle: String,
        /// The channel the installed set belongs to.
        active: String,
    },
    /// A file the bundle's manifest names is absent from the archive.
    #[error(
        "the offline bundle is missing the `{}` file of asset `{asset}`",
        role_label(.role)
    )]
    EntryMissing {
        /// The asset whose file is missing.
        asset: AssetId,
        /// The missing file role.
        role: FileRole,
    },
    /// An entry is larger than this reader accepts.
    #[error("the offline bundle carries an entry larger than the supported limit")]
    ArchiveTooLarge,
    /// A file the bundle's manifest names is larger than the manifest declares.
    #[error(
        "the offline bundle's `{}` file of asset `{asset}` is larger than declared",
        role_label(.role)
    )]
    EntryTooLarge {
        /// The asset whose file is oversized.
        asset: AssetId,
        /// The oversized file role.
        role: FileRole,
    },
    /// No imported bundle carries this identifier.
    #[error("no imported offline bundle has the identifier `{bundle}`")]
    UnknownBundle {
        /// The bundle identifier no record matches.
        bundle: String,
    },
}

/// A provisioning failure (SPEC-0013-R16).
/// The taxonomy is SPEC-0013 §5.6. `Display` never contains a filesystem path,
/// document content, or an installation identifier; the payload is an asset ID,
/// a role, a status code, or a byte count.
#[derive(Debug, Error)]
pub enum ProvisionError {
    /// The manifest failed parsing or validation.
    #[error("{0}")]
    ManifestInvalid(#[from] ManifestError),
    /// A manifest came from a source a release build may not trust.
    #[error("asset manifest rejected: {reason}; report this build defect")]
    ManifestRejected {
        /// The reason the manifest source was refused.
        reason: ManifestRejection,
    },
    /// The signature was missing, malformed, from an unknown key, or wrong.
    ///
    /// Dormant, like the verifier: no release code path produces it
    /// (SPEC-0013-R3, ADR-0042).
    #[error("manifest signature rejected: {reason}")]
    SignatureRejected {
        /// The reason the signature was refused.
        reason: SignatureRejection,
    },
    /// The manifest requires a newer application than the running one.
    #[error("manifest requires app version {required}, newer than the running build {running}")]
    VersionMismatch {
        /// The manifest's `minimum_app_version`.
        required: String,
        /// The running application version.
        running: String,
    },
    /// No network, or a connection that dropped mid-body.
    #[error(
        "the asset source is unreachable{}; retry, or import an offline bundle",
        asset_note(.asset)
    )]
    Offline {
        /// The asset that could not be fetched, when one was being fetched.
        asset: Option<AssetId>,
    },
    /// The asset source refused or failed the request.
    #[error(
        "the asset source could not provide {}{}; retry later",
        asset_note(.asset),
        status_note(.status)
    )]
    ManifestUnavailable {
        /// The asset that could not be fetched, when one was being fetched.
        asset: Option<AssetId>,
        /// The HTTP status the source returned, when it returned one.
        status: Option<u16>,
    },
    /// The asset source redirected to a non-HTTPS URL (SPEC-0013-R15).
    #[error(
        "the asset source redirected to a non-HTTPS URL{}; the redirect was refused, so this \
         source cannot be used",
        asset_note(.asset)
    )]
    InsecureRedirect {
        /// The asset whose request was redirected.
        asset: Option<AssetId>,
    },
    /// A downloaded file does not hash to the manifest's digest.
    #[error(
        "hash mismatch for the `{}` file of asset `{asset}` after the allowed retries; retry \
         provisioning or run repair",
        role_label(.role)
    )]
    ChecksumMismatch {
        /// The asset whose file does not match.
        asset: AssetId,
        /// The file role that does not match.
        role: FileRole,
    },
    /// The asset does not support this platform or hardware.
    #[error("asset `{asset}` does not support this platform or hardware")]
    UnsupportedPlatform {
        /// The incompatible asset.
        asset: AssetId,
    },
    /// The asset failed the ADR-0022 licence and notice gate (SPEC-0013-R25).
    #[error("asset `{asset}` was refused by the licence gate: {reason}")]
    LicenseRefused {
        /// The refused asset.
        asset: AssetId,
        /// Why the metadata or licence was refused.
        reason: LicenseRefusal,
    },
    /// Free space is below the required bytes plus the safety margin.
    #[error(
        "not enough free space: {required_bytes} bytes are required (including the margin) but \
         only {available_bytes} are available"
    )]
    InsufficientSpace {
        /// Required bytes, including the configured margin.
        required_bytes: u64,
        /// Bytes the volume reports as available.
        available_bytes: u64,
    },
    /// Another provisioner already holds the data directory.
    #[error("another provisioning run is using this data directory; wait for it to finish")]
    Busy,
    /// A download that was told to end (SPEC-0013-R50).
    #[error("the download was ended")]
    Cancelled,
    /// A disk operation failed.
    #[error("disk I/O error while {operation} ({kind}); retry, or check the disk")]
    Io {
        /// What the provisioner was doing, for example `writing an asset file`.
        operation: &'static str,
        /// The underlying error kind; never a path or a message.
        kind: io::ErrorKind,
    },
    /// An offline bundle was refused.
    #[error("offline bundle rejected: {reason}")]
    BundleRejected {
        /// The reason the bundle was refused.
        reason: BundleRejection,
    },
}

/// The `for asset ...` clause an error message adds when it names an asset.
fn asset_note(asset: &Option<AssetId>) -> String {
    asset
        .as_ref()
        .map(|id| format!(" for asset `{id}`"))
        .unwrap_or_default()
}

/// The ` (HTTP ...)` clause an error message adds when it has a status.
fn status_note(status: &Option<u16>) -> String {
    status
        .map(|status| format!(" (HTTP {status})"))
        .unwrap_or_default()
}

/// The wire label of a file role, for error text.
fn role_label(role: &FileRole) -> &'static str {
    role.as_str()
}

impl ProvisionError {
    /// Build a `SignatureRejected` error.
    pub(crate) fn signature(reason: SignatureRejection) -> Self {
        Self::SignatureRejected { reason }
    }

    /// Build a `ManifestRejected` error.
    ///
    /// Only the debug build can name a foreign source, so the constructor is
    /// compiled out of a release build.
    #[cfg(debug_assertions)]
    pub(crate) fn manifest_rejected(reason: ManifestRejection) -> Self {
        Self::ManifestRejected { reason }
    }

    /// Build an `Io` error from an underlying failure.
    pub(crate) fn io(operation: &'static str, error: &io::Error) -> Self {
        Self::Io {
            operation,
            kind: error.kind(),
        }
    }

    /// Build a typed I/O error from a bare error kind.
    pub(crate) fn io_kind(operation: &'static str, kind: io::ErrorKind) -> Self {
        Self::Io { operation, kind }
    }

    /// Build an `Offline` error.
    pub(crate) fn offline(asset: Option<AssetId>) -> Self {
        Self::Offline { asset }
    }

    /// Whether retrying the same operation can succeed without the user acting.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Offline { .. } => true,
            Self::ManifestUnavailable { status, .. } => status.is_none_or(|status| status >= 500),
            Self::Io { kind, .. } => matches!(
                kind,
                io::ErrorKind::Interrupted
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::Other
            ),
            Self::ManifestInvalid(_)
            | Self::ManifestRejected { .. }
            | Self::SignatureRejected { .. }
            | Self::InsecureRedirect { .. }
            | Self::VersionMismatch { .. }
            | Self::ChecksumMismatch { .. }
            | Self::UnsupportedPlatform { .. }
            | Self::LicenseRefused { .. }
            | Self::InsufficientSpace { .. }
            | Self::Busy
            | Self::Cancelled
            | Self::BundleRejected { .. } => false,
        }
    }

    /// The payload-free kind carried by `ProvisionEvent::ProvisionFailed` and
    /// the provisioning record (SPEC-0013 §4.5, R30).
    #[must_use]
    pub fn kind(&self) -> ProvisionErrorKind {
        match self {
            Self::ManifestInvalid(_) => ProvisionErrorKind::ManifestInvalid,
            Self::ManifestRejected { .. } => ProvisionErrorKind::ManifestRejected,
            Self::SignatureRejected { .. } => ProvisionErrorKind::SignatureRejected,
            Self::InsecureRedirect { .. } => ProvisionErrorKind::InsecureRedirect,
            Self::VersionMismatch { .. } => ProvisionErrorKind::VersionMismatch,
            Self::Offline { .. } => ProvisionErrorKind::Offline,
            Self::ManifestUnavailable { .. } => ProvisionErrorKind::ManifestUnavailable,
            Self::ChecksumMismatch { .. } => ProvisionErrorKind::ChecksumMismatch,
            Self::UnsupportedPlatform { .. } => ProvisionErrorKind::UnsupportedPlatform,
            Self::LicenseRefused { .. } => ProvisionErrorKind::LicenseRefused,
            Self::InsufficientSpace { .. } => ProvisionErrorKind::InsufficientSpace,
            Self::Busy => ProvisionErrorKind::Busy,
            Self::Cancelled => ProvisionErrorKind::Cancelled,
            Self::Io { .. } => ProvisionErrorKind::Io,
            Self::BundleRejected { .. } => ProvisionErrorKind::BundleRejected,
        }
    }
}

/// The payload-free form of [`ProvisionError`] carried by events and records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProvisionErrorKind {
    /// No network, or a dropped connection.
    Offline,
    /// The asset source refused or failed the request.
    ManifestUnavailable,
    /// The manifest failed parsing or validation.
    ManifestInvalid,
    /// The manifest came from a source a release build may not trust.
    ManifestRejected,
    /// The manifest signature was refused (dormant, ADR-0042).
    SignatureRejected,
    /// The asset source redirected to a non-HTTPS URL.
    InsecureRedirect,
    /// A downloaded file does not match its pinned digest.
    ChecksumMismatch,
    /// The asset does not support this platform or hardware.
    UnsupportedPlatform,
    /// The asset failed the ADR-0022 licence and notice gate.
    LicenseRefused,
    /// Not enough free space for the set plus the margin.
    InsufficientSpace,
    /// The manifest requires a newer application.
    VersionMismatch,
    /// Another provisioner holds the data directory.
    Busy,
    /// A disk operation failed.
    Io,
    /// An offline bundle was refused.
    BundleRejected,
    /// A download was told to end.
    Cancelled,
}

impl ProvisionErrorKind {
    /// Stable label for events, logs, and the provisioning record.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::ManifestUnavailable => "manifest_unavailable",
            Self::ManifestInvalid => "manifest_invalid",
            Self::ManifestRejected => "manifest_rejected",
            Self::SignatureRejected => "signature_rejected",
            Self::InsecureRedirect => "insecure_redirect",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::LicenseRefused => "license_refused",
            Self::InsufficientSpace => "insufficient_space",
            Self::VersionMismatch => "version_mismatch",
            Self::Busy => "busy",
            Self::Io => "io",
            Self::BundleRejected => "bundle_rejected",
            Self::Cancelled => "cancelled",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_asset() -> AssetId {
        AssetId("embed/example-multilingual/2026.12".to_owned())
    }

    // SPEC-0013-R16: every failure is typed and tells the user what to do.
    #[test]
    fn provision_errors_are_typed_and_actionable() {
        let cases: Vec<(ProvisionError, ProvisionErrorKind, &str)> = vec![
            (
                ProvisionError::offline(Some(sample_asset())),
                ProvisionErrorKind::Offline,
                "retry",
            ),
            (
                ProvisionError::ManifestUnavailable {
                    asset: None,
                    status: Some(503),
                },
                ProvisionErrorKind::ManifestUnavailable,
                "retry later",
            ),
            (
                ProvisionError::ChecksumMismatch {
                    asset: sample_asset(),
                    role: FileRole::Onnx,
                },
                ProvisionErrorKind::ChecksumMismatch,
                "repair",
            ),
            (
                ProvisionError::UnsupportedPlatform {
                    asset: sample_asset(),
                },
                ProvisionErrorKind::UnsupportedPlatform,
                "platform",
            ),
            (
                ProvisionError::LicenseRefused {
                    asset: sample_asset(),
                    reason: LicenseRefusal::MissingMetadata,
                },
                ProvisionErrorKind::LicenseRefused,
                "licence",
            ),
            (
                ProvisionError::InsufficientSpace {
                    required_bytes: 10,
                    available_bytes: 5,
                },
                ProvisionErrorKind::InsufficientSpace,
                "free space",
            ),
            (ProvisionError::Busy, ProvisionErrorKind::Busy, "wait"),
            (
                ProvisionError::io_kind("writing an asset", io::ErrorKind::StorageFull),
                ProvisionErrorKind::Io,
                "disk",
            ),
            (
                ProvisionError::VersionMismatch {
                    required: "0.9.0".to_owned(),
                    running: "0.6.0".to_owned(),
                },
                ProvisionErrorKind::VersionMismatch,
                "app",
            ),
            (
                ProvisionError::manifest_rejected(ManifestRejection::ForeignSource),
                ProvisionErrorKind::ManifestRejected,
                "report",
            ),
            (
                ProvisionError::signature(SignatureRejection::KeyDoesNotVerify),
                ProvisionErrorKind::SignatureRejected,
                "signature",
            ),
            (
                ProvisionError::BundleRejected {
                    reason: BundleRejection::EscapesBundleRoot,
                },
                ProvisionErrorKind::BundleRejected,
                "bundle",
            ),
        ];
        for (error, kind, hint) in cases {
            assert_eq!(error.kind(), kind);
            let text = error.to_string();
            assert!(
                text.to_lowercase().contains(hint),
                "`{text}` should tell the user what to do ({hint})"
            );
            assert!(!text.contains('\0'));
        }
    }

    // SPEC-0013-R16: no error text carries a path, a file name, or content.
    #[test]
    fn error_text_contains_no_path_or_content() {
        let errors = vec![
            ProvisionError::manifest_rejected(ManifestRejection::ForeignSource),
            ProvisionError::offline(Some(sample_asset())),
            ProvisionError::ManifestUnavailable {
                asset: Some(sample_asset()),
                status: Some(403),
            },
            ProvisionError::ChecksumMismatch {
                asset: sample_asset(),
                role: FileRole::Onnx,
            },
            ProvisionError::LicenseRefused {
                asset: sample_asset(),
                reason: LicenseRefusal::ForbiddenSpdx {
                    spdx: "GPL-3.0-only".to_owned(),
                },
            },
            ProvisionError::InsufficientSpace {
                required_bytes: 1,
                available_bytes: 0,
            },
            ProvisionError::Io {
                operation: "writing an asset",
                kind: io::ErrorKind::PermissionDenied,
            },
            ProvisionError::BundleRejected {
                reason: BundleRejection::EntryMissing {
                    asset: sample_asset(),
                    role: FileRole::Parity,
                },
            },
        ];
        for error in errors {
            let text = error.to_string();
            assert!(!text.contains("C:\\"), "no drive path in `{text}`");
            assert!(!text.contains("/home/"), "no home path in `{text}`");
            assert!(!text.contains("Users"), "no user directory in `{text}`");
            assert!(!text.contains(".part"), "no temporary name in `{text}`");
            assert!(!text.contains(".onnx"), "no file name in `{text}`");
        }
    }

    #[test]
    fn retryability_matches_the_taxonomy() {
        assert!(
            ProvisionError::ManifestUnavailable {
                asset: None,
                status: Some(500)
            }
            .is_retryable()
        );
        assert!(
            !ProvisionError::ManifestUnavailable {
                asset: None,
                status: Some(403)
            }
            .is_retryable()
        );
        assert!(!ProvisionError::Busy.is_retryable());
        assert!(
            !ProvisionError::InsufficientSpace {
                required_bytes: 2,
                available_bytes: 1
            }
            .is_retryable()
        );
        assert!(ProvisionError::io_kind("reading", io::ErrorKind::TimedOut).is_retryable());
        assert!(!ProvisionError::io_kind("writing", io::ErrorKind::StorageFull).is_retryable());
    }

    #[test]
    fn error_kind_labels_are_stable() {
        assert_eq!(ProvisionErrorKind::Io.as_str(), "io");
        assert_eq!(ProvisionErrorKind::Busy.as_str(), "busy");
        assert_eq!(
            ProvisionErrorKind::SignatureRejected.as_str(),
            "signature_rejected"
        );
    }
}
