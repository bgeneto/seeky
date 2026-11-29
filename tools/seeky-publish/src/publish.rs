//! The publish contract (SPEC-0013-R5) and its CI-only entry point (R32).
//!
//! Order is the contract: hash every artifact, upload immutable keys, verify
//! each key by re-downloading and re-hashing it, then sign, then publish
//! `manifest.json.sig`, then `manifest.json` last.

use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::manifest::{self, AssetView, ManifestView};
use crate::store::{ObjectStore, StoreError, is_contained_key};

/// SPDX identifiers ADR-0022 allows in a shipped or published asset.
const ALLOWED_SPDX: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "MPL-2.0",
    "CC0-1.0",
    "CC-BY-4.0",
];

/// Refused by ADR-0022 even when the review flag is set.
const FORBIDDEN_SPDX_PREFIXES: &[&str] = &[
    "GPL", "AGPL", "LGPL", "CC-BY-NC", "CC-BY-ND", "CC-BY-SA", "SSPL", "BUSL",
];

/// A publish failure. Display never carries a filesystem path.
#[derive(Debug, Error)]
pub enum PublishError {
    /// The manifest file could not be read.
    #[error("the manifest file could not be read")]
    ManifestUnreadable,
    /// The manifest does not satisfy the publish contract.
    #[error("manifest rejected: {reason}")]
    ManifestInvalid {
        /// Why the manifest was refused.
        reason: &'static str,
    },
    /// The manifest names a different signing key than the one supplied.
    #[error("manifest names signing key `{manifest}` but the supplied key is `{supplied}`")]
    KeyIdMismatch {
        /// The manifest's `signing_key_id`.
        manifest: String,
        /// The key ID the caller supplied.
        supplied: String,
    },
    /// An asset lacks licence or notice metadata.
    #[error("asset `{asset}` lacks licence or notice metadata")]
    MissingNotice {
        /// The offending asset ID.
        asset: String,
    },
    /// An asset's licence is not ADR-0022-allowed.
    #[error("asset `{asset}` licence `{spdx}` is not ADR-0022-allowed")]
    LicenseNotAllowed {
        /// The offending asset ID.
        asset: String,
        /// The declared SPDX identifier.
        spdx: String,
    },
    /// A review-required licence was refused without the explicit flag.
    #[error("asset `{asset}` needs the explicit review-required licence flag")]
    ReviewRequiredLicenseRefused {
        /// The offending asset ID.
        asset: String,
    },
    /// A manifest path or digest the publisher will not upload.
    #[error("asset `{asset}` declares an unsafe path or digest")]
    UnsafeArtifact {
        /// The offending asset ID.
        asset: String,
    },
    /// An artifact could not be read from the source directory.
    #[error("asset `{asset}` artifact `{path}` could not be read")]
    ArtifactUnreadable {
        /// The offending asset ID.
        asset: String,
        /// The manifest path.
        path: String,
    },
    /// An artifact differs from its declared size or digest.
    #[error("asset `{asset}` artifact `{path}` does not match its declared size or digest")]
    ArtifactMismatch {
        /// The offending asset ID.
        asset: String,
        /// The manifest path.
        path: String,
    },
    /// An immutable key already holds different bytes.
    #[error("key `{key}` already exists with different bytes")]
    KeyOverwriteRefused {
        /// The immutable object key.
        key: String,
    },
    /// A re-downloaded asset is missing or differs from what was uploaded.
    #[error("re-downloaded key `{key}` does not match the uploaded bytes")]
    RedownloadMismatch {
        /// The object key.
        key: String,
    },
    /// The object store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Publish-time policy switches.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PublishPolicy {
    /// Install/publish a `review_required` licence only through this explicit
    /// flag (the same gate as SPEC-0013-R25). Forbidden licences still fail.
    pub allow_review_required_license: bool,
}

/// One publish invocation.
#[derive(Clone, Copy, Debug)]
pub struct PublishRequest<'a> {
    /// Directory that holds the artifacts at their manifest paths.
    pub source_dir: &'a Path,
    /// The manifest document to publish.
    pub manifest_path: &'a Path,
    /// The key ID the signing key belongs to; must match the manifest.
    pub signing_key_id: &'a str,
    /// The signing key, supplied by the caller; this crate never generates one.
    pub signing_key: &'a SigningKey,
    /// Publish policy.
    pub policy: PublishPolicy,
}

/// What a successful publish wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishOutcome {
    /// Key of the published manifest (written last).
    pub manifest_key: String,
    /// Key of the published detached signature.
    pub signature_key: String,
    /// SHA-256 of the exact published manifest bytes.
    pub manifest_sha256: [u8; 32],
    /// Number of assets published.
    pub assets: usize,
    /// Number of artifact files published.
    pub files: usize,
    /// Immutable keys that already held identical bytes and were reused.
    pub reused_keys: Vec<String>,
}

/// Publish `request` through `store` (SPEC-0013-R5).
///
/// # Errors
///
/// Any [`PublishError`]; nothing is signed or published when an asset fails
/// validation, hashing, upload, or the re-download check.
pub fn publish(
    store: &dyn ObjectStore,
    request: &PublishRequest<'_>,
) -> Result<PublishOutcome, PublishError> {
    let bytes =
        std::fs::read(request.manifest_path).map_err(|_| PublishError::ManifestUnreadable)?;
    let (document, view) = manifest::parse(&bytes)?;
    if view.signing_key_id != request.signing_key_id {
        return Err(PublishError::KeyIdMismatch {
            manifest: view.signing_key_id,
            supplied: request.signing_key_id.to_owned(),
        });
    }

    // Licence and notice metadata first: refuse before touching the store.
    for asset in &view.assets {
        check_license(asset, request.policy)?;
    }

    // Hash every artifact before any upload.
    let artifacts = collect_artifacts(&view, request.source_dir)?;

    // Upload under immutable keys, refusing a differing existing value.
    let mut reused_keys = Vec::new();
    for artifact in &artifacts {
        match store.get(&artifact.key)? {
            Some(existing) if existing == artifact.bytes => reused_keys.push(artifact.key.clone()),
            Some(_) => {
                return Err(PublishError::KeyOverwriteRefused {
                    key: artifact.key.clone(),
                });
            }
            None => store
                .put_new(&artifact.key, &artifact.bytes)
                .map_err(|error| {
                    if matches!(error, StoreError::KeyExists) {
                        PublishError::KeyOverwriteRefused {
                            key: artifact.key.clone(),
                        }
                    } else {
                        PublishError::Store(error)
                    }
                })?,
        }
    }

    // Verify by re-download and re-hash before signing anything.
    for artifact in &artifacts {
        let downloaded =
            store
                .get(&artifact.key)?
                .ok_or_else(|| PublishError::RedownloadMismatch {
                    key: artifact.key.clone(),
                })?;
        if downloaded != artifact.bytes || sha256(&downloaded) != artifact.sha256 {
            return Err(PublishError::RedownloadMismatch {
                key: artifact.key.clone(),
            });
        }
    }

    // Sign the canonical bytes only after every asset verified.
    let canonical = manifest::canonical_bytes(&document);
    let signature = request.signing_key.sign(&canonical);
    let signature_key = format!("manifests/{}/manifest.json.sig", view.channel);
    let manifest_key = format!("manifests/{}/manifest.json", view.channel);
    store.put(&signature_key, hex(&signature.to_bytes()).as_bytes())?;
    store.put(&manifest_key, &canonical)?;

    Ok(PublishOutcome {
        manifest_key,
        signature_key,
        manifest_sha256: sha256(&canonical),
        assets: view.assets.len(),
        files: artifacts.len(),
        reused_keys,
    })
}

struct Artifact {
    key: String,
    bytes: Vec<u8>,
    sha256: [u8; 32],
}

fn collect_artifacts(
    view: &ManifestView,
    source_dir: &Path,
) -> Result<Vec<Artifact>, PublishError> {
    let mut artifacts = Vec::new();
    for asset in &view.assets {
        let mut seen = std::collections::HashSet::new();
        for file in &asset.files {
            if !is_contained_key(&file.path) || !is_lower_hex_64(&file.sha256) {
                return Err(PublishError::UnsafeArtifact {
                    asset: asset.id.clone(),
                });
            }
            if !seen.insert(file.path.as_str()) {
                return Err(PublishError::UnsafeArtifact {
                    asset: asset.id.clone(),
                });
            }
            let bytes = std::fs::read(source_dir.join(&file.path)).map_err(|_| {
                PublishError::ArtifactUnreadable {
                    asset: asset.id.clone(),
                    path: file.path.clone(),
                }
            })?;
            if bytes.len() as u64 != file.bytes || hex(&sha256(&bytes)) != file.sha256 {
                return Err(PublishError::ArtifactMismatch {
                    asset: asset.id.clone(),
                    path: file.path.clone(),
                });
            }
            artifacts.push(Artifact {
                key: file.path.clone(),
                sha256: sha256(&bytes),
                bytes,
            });
        }
    }
    Ok(artifacts)
}

fn check_license(asset: &AssetView, policy: PublishPolicy) -> Result<(), PublishError> {
    let license = &asset.license;
    if license.spdx.trim().is_empty()
        || license.license_file.trim().is_empty()
        || license.notice_file.trim().is_empty()
    {
        return Err(PublishError::MissingNotice {
            asset: asset.id.clone(),
        });
    }
    let spdx = license.spdx.trim();
    let forbidden = FORBIDDEN_SPDX_PREFIXES
        .iter()
        .any(|prefix| spdx.to_ascii_uppercase().starts_with(prefix));
    if forbidden {
        return Err(PublishError::LicenseNotAllowed {
            asset: asset.id.clone(),
            spdx: spdx.to_owned(),
        });
    }
    match license.status.trim() {
        "allowed" => {
            let allowed = ALLOWED_SPDX
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(spdx));
            if allowed {
                Ok(())
            } else {
                Err(PublishError::LicenseNotAllowed {
                    asset: asset.id.clone(),
                    spdx: spdx.to_owned(),
                })
            }
        }
        "review_required" if policy.allow_review_required_license => Ok(()),
        "review_required" => Err(PublishError::ReviewRequiredLicenseRefused {
            asset: asset.id.clone(),
        }),
        _ => Err(PublishError::LicenseNotAllowed {
            asset: asset.id.clone(),
            spdx: spdx.to_owned(),
        }),
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
    }
    text
}

fn is_lower_hex_64(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// A CLI failure: an exit code and a message the binary prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Human-readable failure.
    pub message: String,
    /// Process exit code.
    pub code: i32,
}

impl Failure {
    pub(crate) fn usage(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 2,
        }
    }

    pub(crate) fn publish(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 1,
        }
    }

    pub(crate) fn notices(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 1,
        }
    }
}

/// Run the publisher binary over a local directory store.
///
/// This entry point exists so the maintainer can exercise the contract
/// end-to-end; it never generates a key and never contacts a network.
///
/// # Errors
///
/// A [`Failure`] with a usage (exit code 2) or publish (exit code 1) message.
pub fn run(args: &[String]) -> Result<PublishOutcome, Failure> {
    let options = Options::parse(args)?;
    let seed = read_key_file(&options.key_file)?;
    let signing_key = SigningKey::from_bytes(&seed);
    let store = crate::LocalDirStore::new(&options.store_dir);
    publish(
        &store,
        &PublishRequest {
            source_dir: &options.source_dir,
            manifest_path: &options.manifest,
            signing_key_id: &options.key_id,
            signing_key: &signing_key,
            policy: options.policy,
        },
    )
    .map_err(|error| Failure::publish(error.to_string()))
}

struct Options {
    manifest: PathBuf,
    source_dir: PathBuf,
    store_dir: PathBuf,
    key_id: String,
    key_file: PathBuf,
    policy: PublishPolicy,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, Failure> {
        let mut manifest = None;
        let mut source_dir = None;
        let mut store_dir = None;
        let mut key_id = None;
        let mut key_file = None;
        let mut policy = PublishPolicy::default();
        let mut index = 0;
        while index < args.len() {
            let flag = args[index].as_str();
            match flag {
                "--allow-review-required" => {
                    policy.allow_review_required_license = true;
                    index += 1;
                    continue;
                }
                "--manifest" | "--source-dir" | "--store-dir" | "--key-id" | "--key-file" => {}
                other => {
                    return Err(Failure::usage(format!(
                        "unknown argument `{other}`; expected --manifest, --source-dir, \
                         --store-dir, --key-id, --key-file, [--allow-review-required]"
                    )));
                }
            }
            let value = args
                .get(index + 1)
                .ok_or_else(|| Failure::usage(format!("`{flag}` needs a value")))?;
            match flag {
                "--manifest" => manifest = Some(PathBuf::from(value)),
                "--source-dir" => source_dir = Some(PathBuf::from(value)),
                "--store-dir" => store_dir = Some(PathBuf::from(value)),
                "--key-id" => key_id = Some(value.clone()),
                "--key-file" => key_file = Some(PathBuf::from(value)),
                _ => {}
            }
            index += 2;
        }
        let missing = |name: &str| Failure::usage(format!("missing required `{name}`"));
        Ok(Self {
            manifest: manifest.ok_or_else(|| missing("--manifest"))?,
            source_dir: source_dir.ok_or_else(|| missing("--source-dir"))?,
            store_dir: store_dir.ok_or_else(|| missing("--store-dir"))?,
            key_id: key_id.ok_or_else(|| missing("--key-id"))?,
            key_file: key_file.ok_or_else(|| missing("--key-file"))?,
            policy,
        })
    }
}

/// Read a 32-byte Ed25519 seed from a file of exactly 64 lowercase hex
/// characters. The file is a CI secret; it is never logged.
fn read_key_file(path: &Path) -> Result<[u8; 32], Failure> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| Failure::usage("the signing-key file could not be read"))?;
    let text = text.trim();
    if !is_lower_hex_64(text) {
        return Err(Failure::usage(
            "the signing-key file must contain exactly 64 lowercase hex characters \
             (a 32-byte Ed25519 seed); this tool never generates a key",
        ));
    }
    let mut seed = [0_u8; 32];
    for (index, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let high = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| Failure::usage("the signing-key file is not lowercase hexadecimal"))?;
        let low = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| Failure::usage("the signing-key file is not lowercase hexadecimal"))?;
        seed[index] = ((high as u8) << 4) | low as u8;
    }
    Ok(seed)
}
