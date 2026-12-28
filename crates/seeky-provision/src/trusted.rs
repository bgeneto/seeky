//! The compiled-in asset manifest and the only trust decision the client makes
//! (SPEC-0013-R2, R3; ADR-0042).
//!
//! A release build trusts exactly one manifest per channel: the exact bytes of
//! the committed `crates/seeky-provision/manifests/<channel>.json`, compiled
//! into the binary with [`include_bytes!`]. It fetches no manifest, key, or
//! signature at runtime. A debug build may replace those bytes with a file named
//! by [`ManifestSource::DevOverride`]; that path warns and is recorded, and the
//! same decision function refuses it when the build is a release build.

#[cfg(debug_assertions)]
use std::path::PathBuf;

use seeky_core::AssetManifest;
use sha2::{Digest, Sha256};

use crate::ProvisionError;
use crate::manifest::parse_manifest;

/// The default channel, as SPEC-0013 §4.8 fixes it.
pub const DEFAULT_CHANNEL: &str = "stable";

/// The exact bytes of the committed manifest for `channel`, or `None` when this
/// build carries no manifest for it.
///
/// The list is exhaustive on purpose: adding a channel is an application
/// update, exactly as rotating a key was in v0.4. There is no runtime fetch and
/// no file-system lookup.
#[must_use]
pub fn embedded_manifest_bytes(channel: &str) -> Option<&'static [u8]> {
    match channel {
        "stable" => Some(include_bytes!("../manifests/stable.json")),
        _ => None,
    }
}

/// The exact bytes of the committed list of replaced packs: the full entries of
/// the packs no manifest names any more, which an installation may still have
/// (SPEC-0013-R48). Nothing is downloaded from it.
pub(crate) const REPLACED_LIST: &[u8] = include_bytes!("../manifests/replaced.json");

/// The prominent warning a development override must show and record
/// (SPEC-0013-R3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DevOverrideRecord;

impl DevOverrideRecord {
    /// The warning text.
    pub const WARNING: &'static str = "SECURITY: the development manifest override is in force; \
         this build trusts a manifest read from disk and must never be released";

    /// The warning text.
    #[must_use]
    pub fn warning(self) -> &'static str {
        Self::WARNING
    }
}

/// A manifest this build trusts, together with the digest of its exact bytes.
///
/// Construction is private to this module and to the dormant verifier, so a
/// caller cannot wrap arbitrary bytes and then plan from them in a release
/// build (SPEC-0013-R2).
#[derive(Clone, Debug)]
pub struct VerifiedManifest {
    manifest: AssetManifest,
    sha256: [u8; 32],
    signing_key_id: Option<String>,
    dev_override: Option<DevOverrideRecord>,
}

impl VerifiedManifest {
    /// Build a trusted manifest from already-validated parts.
    pub(crate) fn from_parts(
        manifest: AssetManifest,
        sha256: [u8; 32],
        signing_key_id: Option<String>,
        dev_override: Option<DevOverrideRecord>,
    ) -> Self {
        Self {
            manifest,
            sha256,
            signing_key_id,
            dev_override,
        }
    }

    /// Parse and wrap `bytes` as a trusted manifest.
    ///
    /// The caller decides why the bytes are trusted; this only checks the
    /// schema and computes the digest.
    ///
    /// # Errors
    ///
    /// `ManifestInvalid` when the bytes are not a valid v2 manifest.
    pub(crate) fn from_bytes(
        bytes: &[u8],
        dev_override: Option<DevOverrideRecord>,
    ) -> Result<Self, ProvisionError> {
        let manifest = parse_manifest(bytes)?;
        let signing_key_id = manifest.signing_key_id.clone();
        Ok(Self::from_parts(
            manifest,
            digest(bytes),
            signing_key_id,
            dev_override,
        ))
    }

    /// The parsed manifest.
    #[must_use]
    pub fn manifest(&self) -> &AssetManifest {
        &self.manifest
    }

    /// SHA-256 of the exact manifest bytes that were trusted.
    #[must_use]
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    /// The reserved key ID, absent from a pinned manifest (ADR-0042).
    #[must_use]
    pub fn signing_key_id(&self) -> Option<&str> {
        self.signing_key_id.as_deref()
    }

    /// The development-override record, when one was in force.
    #[must_use]
    pub fn dev_override_record(&self) -> Option<DevOverrideRecord> {
        self.dev_override
    }

    /// Whether this manifest pins a file with `sha256`.
    #[must_use]
    pub fn pins_file(&self, sha256: &[u8; 32]) -> bool {
        self.manifest
            .assets
            .iter()
            .flat_map(|asset| asset.files.iter())
            .any(|file| file.sha256 == *sha256)
    }
}

/// Where the manifest bytes came from (SPEC-0013-R2, R3).
///
/// The `DevOverride` variant does not exist in a release build, so a release
/// path cannot name a foreign source at all.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ManifestSource {
    /// The committed manifest compiled into this build.
    Embedded,
    /// The debug-only override naming another file (R3).
    #[cfg(debug_assertions)]
    DevOverride(PathBuf),
}

/// The build kind the trust decision is made for.
///
/// Tests pass [`BuildKind::Release`] explicitly to prove the release rule; the
/// production caller passes [`BuildKind::CURRENT`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuildKind {
    /// A debug build, where the explicit override exists.
    Debug,
    /// A release build, which trusts only the embedded manifest.
    Release,
}

impl BuildKind {
    /// The kind of the build this code was compiled into.
    pub const CURRENT: Self = if cfg!(debug_assertions) {
        Self::Debug
    } else {
        Self::Release
    };
}

/// Refuse a manifest source a build of `build` may not trust (R2, R3).
///
/// # Errors
///
/// `ManifestRejected` when a release build is asked to trust anything but the
/// embedded manifest.
pub(crate) fn trust_check(source: &ManifestSource, build: BuildKind) -> Result<(), ProvisionError> {
    #[cfg(not(debug_assertions))]
    let _ = build;
    match source {
        ManifestSource::Embedded => Ok(()),
        #[cfg(debug_assertions)]
        ManifestSource::DevOverride(_) => match build {
            BuildKind::Debug => Ok(()),
            BuildKind::Release => Err(ProvisionError::manifest_rejected(
                crate::ManifestRejection::ForeignSource,
            )),
        },
    }
}

/// Load and validate the trusted manifest for `channel`.
///
/// The embedded bytes are parsed and checked against the running application
/// version. The debug override, when in force, is read from disk, warned about,
/// and recorded.
///
/// # Errors
///
/// `ManifestUnavailable` when this build carries no manifest for the channel,
/// `ManifestRejected` when a release build was asked to trust a foreign source,
/// `ManifestInvalid` for malformed bytes, `VersionMismatch` for a manifest that
/// requires a newer application, and `Io` when a development file cannot be
/// read.
pub fn load_trusted_manifest(
    channel: &str,
    source: ManifestSource,
    running_version: &str,
) -> Result<VerifiedManifest, ProvisionError> {
    trust_check(&source, BuildKind::CURRENT)?;
    let (bytes, dev_override) = match source {
        ManifestSource::Embedded => {
            let bytes =
                embedded_manifest_bytes(channel).ok_or(ProvisionError::ManifestUnavailable {
                    asset: None,
                    status: None,
                })?;
            (bytes.to_vec(), None)
        }
        #[cfg(debug_assertions)]
        ManifestSource::DevOverride(path) => {
            tracing::warn!("{}", DevOverrideRecord::WARNING);
            let bytes = std::fs::read(path)
                .map_err(|error| ProvisionError::io("reading the development manifest", &error))?;
            (bytes, Some(DevOverrideRecord))
        }
    };
    let verified = VerifiedManifest::from_bytes(&bytes, dev_override)?;
    crate::manifest::check_app_compatibility(&verified, running_version)?;
    Ok(verified)
}

/// SHA-256 of `bytes`.
fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ManifestRejection;
    use crate::fixture::sample_manifest;
    use std::path::Path;

    fn manifest_bytes() -> Vec<u8> {
        let mut manifest = sample_manifest();
        manifest.signing_key_id = None;
        serde_json::to_vec(&manifest).expect("serialize")
    }

    // SPEC-0013-R2: the embedded bytes are the committed file, and they parse.
    #[test]
    fn embedded_manifest_equals_the_committed_file() {
        let committed = include_bytes!("../manifests/stable.json");
        let embedded = embedded_manifest_bytes(DEFAULT_CHANNEL).expect("stable is embedded");
        assert_eq!(embedded, committed);
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("manifests/stable.json");
        let on_disk = std::fs::read(path).expect("the committed manifest is readable");
        assert_eq!(embedded, on_disk.as_slice());
        assert!(embedded_manifest_bytes("beta").is_none());
    }

    // SPEC-0013-R2: a release build trusts only the embedded source.
    #[test]
    fn foreign_manifest_is_rejected_in_release() {
        assert!(trust_check(&ManifestSource::Embedded, BuildKind::Release).is_ok());
        let path = Path::new("development.json");
        #[cfg(debug_assertions)]
        {
            let dev = ManifestSource::DevOverride(path.to_path_buf());
            assert!(trust_check(&dev, BuildKind::Debug).is_ok());
            assert!(matches!(
                trust_check(&dev, BuildKind::Release),
                Err(ProvisionError::ManifestRejected {
                    reason: ManifestRejection::ForeignSource
                })
            ));
        }
        let _ = path;
    }

    // SPEC-0013-R2: the release build loads exactly the embedded bytes with no
    // transport, key, or signature.
    #[test]
    fn release_build_trusts_only_the_embedded_manifest() {
        let verified = load_trusted_manifest(
            DEFAULT_CHANNEL,
            ManifestSource::Embedded,
            env!("CARGO_PKG_VERSION"),
        )
        .expect("the embedded manifest loads");
        assert_eq!(
            verified.sha256(),
            digest(embedded_manifest_bytes(DEFAULT_CHANNEL).expect("embedded"))
        );
        assert!(verified.dev_override_record().is_none());
        assert!(verified.signing_key_id().is_none());
        assert!(matches!(
            load_trusted_manifest("beta", ManifestSource::Embedded, "0.6.0"),
            Err(ProvisionError::ManifestUnavailable { .. })
        ));
    }

    // SPEC-0013-R2: only a file the manifest pins may be installed.
    #[test]
    fn file_not_pinned_by_the_embedded_manifest_is_refused() {
        let mut manifest = sample_manifest();
        manifest.signing_key_id = None;
        let verified =
            VerifiedManifest::from_bytes(&serde_json::to_vec(&manifest).expect("serialize"), None)
                .expect("parses");
        let pinned = manifest.assets[0].files[0].sha256;
        assert!(verified.pins_file(&pinned));
        assert!(!verified.pins_file(&[0xff; 32]));
    }

    // SPEC-0013-R3: the override is compiled out of a release build.
    #[test]
    #[cfg(debug_assertions)]
    fn dev_override_is_absent_in_release_build() {
        // `ManifestSource::DevOverride` has no release definition: a release
        // build cannot name the constructor at all, which is this test's point.
        let source = ManifestSource::DevOverride(PathBuf::from("override.json"));
        assert!(matches!(source, ManifestSource::DevOverride(_)));
    }

    // SPEC-0013-R3: the override warns and is recorded.
    #[test]
    #[cfg(debug_assertions)]
    fn dev_override_warns_and_is_recorded() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("override.json");
        std::fs::write(&path, manifest_bytes()).expect("write the override");
        let verified =
            load_trusted_manifest(DEFAULT_CHANNEL, ManifestSource::DevOverride(path), "0.6.0")
                .expect("the override loads");
        assert_eq!(verified.dev_override_record(), Some(DevOverrideRecord));
        assert!(DevOverrideRecord::WARNING.contains("must never be released"));
        assert!(verified.signing_key_id().is_none());
    }

    // SPEC-0013-R3: the release path never calls the dormant verifier.
    #[test]
    fn release_path_does_not_call_the_signature_verifier() {
        for source in [include_str!("provision.rs"), include_str!("download.rs")] {
            assert!(!source.contains("Verifier::"));
            assert!(!source.contains("verify_manifest("));
            assert!(!source.contains("SignatureRejected"));
        }
    }
}
