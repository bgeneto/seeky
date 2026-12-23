//! Audited read-only memory maps for external index components (ADR-0067).
//!
//! With `page_check`, this is the only module in `seeky-store` allowed to
//! contain `unsafe` (SPEC-0001 §5.3). The wrapper accepts an already-open file,
//! validates the length the caller requested against the file metadata, and
//! exposes an immutable byte slice for the map's whole lifetime. It never maps a
//! file for write, and it never maps a file the writer can mutate in place:
//! component snapshots are versioned and published by an atomic manifest rename.

use crate::{Result, StoreError};
use memmap2::Mmap;
use seeky_core::StoreComponent;
use std::fs::File;
use std::path::Path;

/// One immutable, read-only memory map.
pub(crate) struct ReadOnlyMap {
    map: Mmap,
}

impl ReadOnlyMap {
    /// Map `path` read-only and return exactly `len` bytes.
    ///
    /// # Errors
    ///
    /// `StoreError::Corrupt` when the file is shorter than `len` or empty, and
    /// `StoreError::Io` for an open or map failure.
    pub(crate) fn open(path: &Path, len: usize) -> Result<Self> {
        let file = File::open(path).map_err(|error| StoreError::Io(error.kind()))?;
        let size = file
            .metadata()
            .map_err(|error| StoreError::Io(error.kind()))?
            .len();
        if usize::try_from(size).unwrap_or(usize::MAX) < len || len == 0 {
            return Err(StoreError::Corrupt {
                component: StoreComponent::Index,
            });
        }
        // SAFETY: `File::open` returned a read-only handle and the length check
        // above proves the requested range exists at map time. The map is
        // immutable, no writer extends or rewrites a published version, and the
        // `Mmap` keeps the mapping alive for every slice this wrapper exposes.
        #[allow(unsafe_code)]
        let map = unsafe { Mmap::map(&file) }.map_err(|error| StoreError::Io(error.kind()))?;
        if map.len() < len {
            return Err(StoreError::Corrupt {
                component: StoreComponent::Index,
            });
        }
        Ok(Self { map })
    }

    /// The mapped bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.map
    }
}
