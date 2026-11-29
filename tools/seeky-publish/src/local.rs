//! A directory-backed [`ObjectStore`] for exercising the publisher locally.
//!
//! It is not a distribution mechanism: the real bucket is written only by the
//! maintainer-triggered CI job (SPEC-0013-R32), which supplies its own
//! `ObjectStore` implementation.

use std::fs;
use std::path::{Path, PathBuf};

use crate::store::{ObjectStore, StoreError, is_contained_key};

/// Stores objects as files under a root directory.
#[derive(Debug, Clone)]
pub struct LocalDirStore {
    root: PathBuf,
}

impl LocalDirStore {
    /// Use `root` as the object root; the directory is created on first write.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, key: &str) -> Result<PathBuf, StoreError> {
        if !is_contained_key(key) {
            return Err(StoreError::InvalidKey);
        }
        Ok(self.root.join(key))
    }
}

impl ObjectStore for LocalDirStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let path = self.path(key)?;
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(StoreError::Io),
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), StoreError> {
        write(&self.path(key)?, bytes, false)
    }

    fn put_new(&self, key: &str, bytes: &[u8]) -> Result<(), StoreError> {
        write(&self.path(key)?, bytes, true)
    }
}

fn write(path: &Path, bytes: &[u8], create_only: bool) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| StoreError::Io)?;
    }
    if create_only {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    StoreError::KeyExists
                } else {
                    StoreError::Io
                }
            })?;
        std::io::Write::write_all(&mut file, bytes).map_err(|_| StoreError::Io)
    } else {
        fs::write(path, bytes).map_err(|_| StoreError::Io)
    }
}
