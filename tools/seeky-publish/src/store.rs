//! The object-store seam the publisher writes through.
//!
//! Production (R2) is a CI step wired by the maintainer; this crate ships only
//! the trait and a local-directory implementation, so no credential and no
//! object-storage client exist in the repository (SPEC-0013-R4).

use thiserror::Error;

/// A write failure. Display never carries a filesystem path.
#[derive(Debug, Error)]
pub enum StoreError {
    /// A create-only put found the key already present.
    #[error("key already exists")]
    KeyExists,
    /// The key is not a contained relative object key.
    #[error("key is not a contained relative object key")]
    InvalidKey,
    /// The store could not read or write.
    #[error("object store i/o failed")]
    Io,
    /// The fake store used by tests was told to corrupt this read.
    #[error("object store returned different bytes")]
    Corrupted,
}

/// The publisher's write surface.
///
/// `put` overwrites (it publishes the channel's mutable manifest head);
/// `put_new` is create-only for immutable asset keys.
pub trait ObjectStore {
    /// Read a key, or `None` when it does not exist.
    ///
    /// # Errors
    ///
    /// Any [`StoreError`].
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError>;

    /// Write a key, overwriting an existing value.
    ///
    /// # Errors
    ///
    /// Any [`StoreError`].
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), StoreError>;

    /// Write a key only when it does not exist.
    ///
    /// # Errors
    ///
    /// `StoreError::KeyExists` when the key is present, plus any [`StoreError`].
    fn put_new(&self, key: &str, bytes: &[u8]) -> Result<(), StoreError>;
}

/// Whether `key` is a contained relative object key.
#[must_use]
pub fn is_contained_key(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('/')
        && !key
            .chars()
            .any(|character| character == '\\' || character == ':' || character.is_control())
        && key
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}
