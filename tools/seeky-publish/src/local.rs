//! A directory-backed [`ReleaseStore`] for exercising the publisher locally.
//!
//! It is not a distribution mechanism: the real draft release is written only
//! by the maintainer-triggered CI job with its own token (SPEC-0013-R5, R32).

use std::fs;
use std::path::{Path, PathBuf};

use crate::store::{ReleaseStore, StoreError, is_contained_name};

/// Stores each release as a directory named by its tag.
#[derive(Debug, Clone)]
pub struct LocalDirStore {
    root: PathBuf,
}

impl LocalDirStore {
    /// Use `root` as the release root; the directory is created on first write.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn release_dir(&self, tag: &str) -> Result<PathBuf, StoreError> {
        if !is_contained_name(tag) {
            return Err(StoreError::InvalidKey);
        }
        Ok(self.root.join(tag))
    }

    fn asset_path(&self, tag: &str, name: &str) -> Result<PathBuf, StoreError> {
        if !is_contained_name(name) {
            return Err(StoreError::InvalidKey);
        }
        Ok(self.release_dir(tag)?.join(name))
    }
}

impl ReleaseStore for LocalDirStore {
    fn ensure_draft(&self, tag: &str) -> Result<(), StoreError> {
        let directory = self.release_dir(tag)?;
        fs::create_dir_all(directory).map_err(|_| StoreError::Io)
    }

    fn get(&self, tag: &str, name: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let path = self.asset_path(tag, name)?;
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(StoreError::Io),
        }
    }

    fn upload_new(&self, tag: &str, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        write_new(&self.asset_path(tag, name)?, bytes)
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| StoreError::Io)?;
    }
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
}
