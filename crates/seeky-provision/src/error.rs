//! Typed provisioning errors (SPEC-0013-R1, R2, R7, R16).
//!
//! Every variant describes *what* failed and names an asset or a field, never
//! a filesystem path, a document, or a user identifier: an error can be
//! forwarded to the shell or written to a diagnostics record (SPEC-0013 §5.6).

use thiserror::Error;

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

/// Why a manifest signature was refused (SPEC-0013-R2).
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

/// A provisioning failure (SPEC-0013-R16; WP-6.1 defines the manifest and
/// signature subset).
#[derive(Debug, Error)]
pub enum ProvisionError {
    /// The manifest failed parsing or validation.
    #[error("{0}")]
    ManifestInvalid(#[from] ManifestError),
    /// The signature was missing, malformed, from an unknown key, or wrong.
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
}

impl ProvisionError {
    /// Build a `SignatureRejected` error.
    pub(crate) fn signature(reason: SignatureRejection) -> Self {
        Self::SignatureRejected { reason }
    }
}
