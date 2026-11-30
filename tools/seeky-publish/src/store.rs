//! The release-store seam the publisher writes through (SPEC-0013-R5,
//! ADR-0042).
//!
//! Production is a GitHub draft release `assets-<manifest_id>` written by the
//! maintainer-triggered workflow with the job's own token
//! ([`crate::GhReleaseStore`]); [`crate::LocalDirStore`] and the in-test fake
//! implement the same trait so the publish contract is hermetic. No
//! credential lives in this crate.

use thiserror::Error;

/// A release-store failure. Display never carries a filesystem path or a
/// credential.
#[derive(Debug, Error)]
pub enum StoreError {
    /// A create-only upload found the asset name already present.
    #[error("asset already exists")]
    KeyExists,
    /// The name is not a safe single asset name.
    #[error("asset name is not a contained relative key")]
    InvalidKey,
    /// The store could not read or write.
    #[error("release store i/o failed")]
    Io,
    /// The fake store used by tests was told to corrupt this read.
    #[error("release store returned different bytes")]
    Corrupted,
    /// The tag names a published release; automation only writes a draft.
    #[error("release is not a draft")]
    NotDraft,
}

/// The publisher's write surface for one draft release.
///
/// `upload_new` is create-only: a published asset name is never replaced
/// (SPEC-0013-R5, ADR-0042 decision 4).
pub trait ReleaseStore {
    /// Create the draft release `tag` when it does not exist; an existing
    /// draft is reused, never published.
    ///
    /// # Errors
    ///
    /// Any [`StoreError`].
    fn ensure_draft(&self, tag: &str) -> Result<(), StoreError>;

    /// Read an asset of release `tag` by name, or `None` when it does not
    /// exist. This is also the re-download used to verify an upload.
    ///
    /// # Errors
    ///
    /// Any [`StoreError`].
    fn get(&self, tag: &str, name: &str) -> Result<Option<Vec<u8>>, StoreError>;

    /// Upload an asset under `name` to release `tag` only when that name does
    /// not exist.
    ///
    /// # Errors
    ///
    /// `StoreError::KeyExists` when the name is present, plus any [`StoreError`].
    fn upload_new(&self, tag: &str, name: &str, bytes: &[u8]) -> Result<(), StoreError>;
}

/// Whether `name` is a contained relative asset name.
#[must_use]
pub fn is_contained_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name
            .chars()
            .any(|character| character == '\\' || character == ':' || character.is_control())
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}
