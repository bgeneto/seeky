//! The publish contract (SPEC-0013-R5) and its CI-only entry point (R32).
//!
//! Order is the contract: hash every artifact, upload each one under its
//! lowercase SHA-256 name to the draft release `assets-<manifest_id>`, verify
//! every upload by re-downloading and re-hashing it, and only then write the
//! canonical manifest for a pull request. An existing asset name is never
//! replaced.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::manifest::{self, ManifestView, ManifestWriter};
use crate::store::{ReleaseStore, StoreError, is_contained_name};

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

/// A publish failure. Display never carries a filesystem path or a credential.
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
    /// An immutable asset name already holds different bytes.
    #[error("asset `{name}` already exists with different bytes")]
    KeyOverwriteRefused {
        /// The immutable asset name.
        name: String,
    },
    /// A re-downloaded asset is missing or differs from what was uploaded.
    #[error("re-downloaded asset `{name}` does not match the uploaded bytes")]
    RedownloadMismatch {
        /// The asset name.
        name: String,
    },
    /// The release store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The manifest could not be written.
    #[error("the pinned manifest could not be written")]
    ManifestWrite,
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
    /// Publish policy.
    pub policy: PublishPolicy,
}

/// What a successful publish wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishOutcome {
    /// The draft release tag: `assets-<manifest_id>`.
    pub tag: String,
    /// The repository-relative manifest path the writer used, when known.
    pub manifest_path: String,
    /// SHA-256 of the exact canonical manifest bytes.
    pub manifest_sha256: [u8; 32],
    /// Number of assets published.
    pub assets: usize,
    /// Number of artifact files published.
    pub files: usize,
    /// Asset names that already held identical bytes and were reused.
    pub reused_names: Vec<String>,
}

/// Publish `request` through `store`, writing the manifest last through
/// `writer` (SPEC-0013-R5).
///
/// # Errors
///
/// Any [`PublishError`]; nothing is uploaded and no manifest is written when an
/// asset fails validation, hashing, upload, or the re-download check.
pub fn publish(
    store: &dyn ReleaseStore,
    writer: &dyn ManifestWriter,
    request: &PublishRequest<'_>,
) -> Result<PublishOutcome, PublishError> {
    let bytes =
        std::fs::read(request.manifest_path).map_err(|_| PublishError::ManifestUnreadable)?;
    let (document, view) = manifest::parse(&bytes)?;
    let tag = manifest::release_tag(&view.manifest_id);

    // Licence and notice metadata first: refuse before touching the store.
    for asset in &view.assets {
        check_license(asset, request.policy)?;
    }

    // Hash every artifact before any upload.
    let artifacts = collect_artifacts(&view, request.source_dir)?;

    store.ensure_draft(&tag)?;

    // Upload under immutable names, refusing a differing existing value.
    let mut reused_names = Vec::new();
    for artifact in &artifacts {
        match store.get(&tag, &artifact.name)? {
            Some(existing) if existing == artifact.bytes => {
                reused_names.push(artifact.name.clone());
            }
            Some(_) => {
                return Err(PublishError::KeyOverwriteRefused {
                    name: artifact.name.clone(),
                });
            }
            None => store
                .upload_new(&tag, &artifact.name, &artifact.bytes)
                .map_err(|error| {
                    if matches!(error, StoreError::KeyExists) {
                        PublishError::KeyOverwriteRefused {
                            name: artifact.name.clone(),
                        }
                    } else {
                        PublishError::Store(error)
                    }
                })?,
        }
    }

    // Verify every upload by re-downloading and re-hashing it.
    for artifact in &artifacts {
        let downloaded =
            store
                .get(&tag, &artifact.name)?
                .ok_or_else(|| PublishError::RedownloadMismatch {
                    name: artifact.name.clone(),
                })?;
        if downloaded != artifact.bytes || sha256(&downloaded) != artifact.sha256 {
            return Err(PublishError::RedownloadMismatch {
                name: artifact.name.clone(),
            });
        }
    }

    // The manifest is written last, as the file a maintainer merges.
    let canonical = manifest::canonical_bytes(&document);
    writer
        .write(&view.channel, &canonical)
        .map_err(|_| PublishError::ManifestWrite)?;

    Ok(PublishOutcome {
        tag,
        manifest_path: manifest::RepoManifestWriter::relative_path(&view.channel)
            .to_string_lossy()
            .replace('\\', "/"),
        manifest_sha256: sha256(&canonical),
        assets: view.assets.len(),
        files: artifacts.len(),
        reused_names,
    })
}

struct Artifact {
    name: String,
    bytes: Vec<u8>,
    sha256: [u8; 32],
}

fn collect_artifacts(
    view: &ManifestView,
    source_dir: &Path,
) -> Result<Vec<Artifact>, PublishError> {
    let mut artifacts: Vec<Artifact> = Vec::new();
    for asset in &view.assets {
        let mut seen = std::collections::HashSet::new();
        for file in &asset.files {
            if !is_contained_name(&file.path) || !is_lower_hex_64(&file.sha256) {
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
            let digest = sha256(&bytes);
            let name = hex(&digest);
            // Two manifest files with one digest are one release asset.
            if let Some(existing) = artifacts.iter_mut().find(|item| item.name == name) {
                if existing.bytes != bytes {
                    return Err(PublishError::UnsafeArtifact {
                        asset: asset.id.clone(),
                    });
                }
                continue;
            }
            artifacts.push(Artifact {
                name,
                bytes,
                sha256: digest,
            });
        }
    }
    Ok(artifacts)
}

fn check_license(
    asset: &crate::manifest::AssetView,
    policy: PublishPolicy,
) -> Result<(), PublishError> {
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

/// Run the publisher binary.
///
/// `--store gh` uses the job's GitHub token through `gh`; `--store dir` writes
/// to `--store-dir` for a local check. No key is ever read or generated.
///
/// # Errors
///
/// A [`Failure`] with a usage (exit code 2) or publish (exit code 1) message.
pub fn run(args: &[String]) -> Result<PublishOutcome, Failure> {
    let options = Options::parse(args)?;
    let writer = match options.manifest_out {
        Some(path) => Box::new(crate::PathManifestWriter::new(path)) as Box<dyn ManifestWriter>,
        None => Box::new(crate::RepoManifestWriter::new(".")) as Box<dyn ManifestWriter>,
    };
    let request = PublishRequest {
        source_dir: &options.source_dir,
        manifest_path: &options.manifest,
        policy: options.policy,
    };
    match options.store {
        StoreKind::Gh => {
            let store = crate::GhReleaseStore::new(options.repo);
            publish(&store, writer.as_ref(), &request)
                .map_err(|error| Failure::publish(error.to_string()))
        }
        StoreKind::Dir => {
            let store_dir = options
                .store_dir
                .ok_or_else(|| Failure::usage("`--store dir` needs `--store-dir`"))?;
            let store = crate::LocalDirStore::new(store_dir);
            publish(&store, writer.as_ref(), &request)
                .map_err(|error| Failure::publish(error.to_string()))
        }
    }
}

enum StoreKind {
    Gh,
    Dir,
}

struct Options {
    manifest: PathBuf,
    source_dir: PathBuf,
    store: StoreKind,
    store_dir: Option<PathBuf>,
    manifest_out: Option<PathBuf>,
    repo: Option<String>,
    policy: PublishPolicy,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, Failure> {
        let mut manifest = None;
        let mut source_dir = None;
        let mut store = StoreKind::Dir;
        let mut store_dir = None;
        let mut manifest_out = None;
        let mut repo = None;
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
                "--manifest" | "--source-dir" | "--store" | "--store-dir" | "--manifest-out"
                | "--repo" => {}
                other => {
                    return Err(Failure::usage(format!(
                        "unknown argument `{other}`; expected --manifest, --source-dir, \
                         --store gh|dir, --store-dir, --manifest-out, --repo, \
                         [--allow-review-required]"
                    )));
                }
            }
            let value = args
                .get(index + 1)
                .ok_or_else(|| Failure::usage(format!("`{flag}` needs a value")))?;
            match flag {
                "--manifest" => manifest = Some(PathBuf::from(value)),
                "--source-dir" => source_dir = Some(PathBuf::from(value)),
                "--store" if value == "gh" => store = StoreKind::Gh,
                "--store" if value == "dir" => store = StoreKind::Dir,
                "--store" => {
                    return Err(Failure::usage("`--store` must be `gh` or `dir`".to_owned()));
                }
                "--store-dir" => store_dir = Some(PathBuf::from(value)),
                "--manifest-out" => manifest_out = Some(PathBuf::from(value)),
                "--repo" => repo = Some(value.clone()),
                _ => {}
            }
            index += 2;
        }
        let missing = |name: &str| Failure::usage(format!("missing required `{name}`"));
        Ok(Self {
            manifest: manifest.ok_or_else(|| missing("--manifest"))?,
            source_dir: source_dir.ok_or_else(|| missing("--source-dir"))?,
            store,
            store_dir,
            manifest_out,
            repo,
            policy,
        })
    }
}
