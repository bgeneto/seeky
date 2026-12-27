//! The rebuild of a damaged index (ADR-0122, SPEC-0006-R82). Both calls run
//! while no engine is open, hold `index.lock` until they return (SPEC-0007-R13),
//! and leave no thread or timer behind.

use crate::diagnostics;
use crate::engine::{Engine, EngineConfig, store_config};
use crate::indexing::{InstanceLock, InstanceLockError};
use seeky_store::{RebuildError, Salvage, TestHooks, read_kept, rebuild_damaged_store};
use std::path::PathBuf;
use std::time::Instant;

/// Why a damaged index was not read or rebuilt. No variant names a file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RebuildFailure {
    /// Another process holds the index lock, or has a file of the index open.
    #[error("another program is using the index")]
    IndexInUse,
    /// The new index does not fit on the disk.
    #[error("the disk is full")]
    DiskFull,
    /// The caller expects the folders, and they cannot be read.
    #[error("the folders cannot be read")]
    FoldersUnreadable,
    /// Anything else; the log has the cause.
    #[error("the index could not be rebuilt")]
    RebuildFailed,
}

impl RebuildFailure {
    /// The stable token of the failure.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::IndexInUse => "index-in-use",
            Self::DiskFull => "disk-full",
            Self::FoldersUnreadable => "folders-unreadable",
            Self::RebuildFailed => "rebuild-failed",
        }
    }
}

impl From<&RebuildError> for RebuildFailure {
    fn from(error: &RebuildError) -> Self {
        match error {
            RebuildError::InUse => Self::IndexInUse,
            RebuildError::DiskFull => Self::DiskFull,
            RebuildError::FoldersUnreadable => Self::FoldersUnreadable,
            RebuildError::NoMarker | RebuildError::Other(_) => Self::RebuildFailed,
        }
    }
}

fn lock(config: &EngineConfig) -> Result<InstanceLock, RebuildFailure> {
    InstanceLock::acquire(&config.data_dir).map_err(|error| match error {
        InstanceLockError::Held => RebuildFailure::IndexInUse,
        InstanceLockError::Io(_) => RebuildFailure::RebuildFailed,
    })
}

impl Engine {
    /// The folders that [`Self::rebuild_damaged_index`] keeps, or `None` when
    /// they cannot be read from the damaged index.
    ///
    /// # Errors
    ///
    /// `IndexInUse` while another process holds the index, and `RebuildFailed`
    /// when the answer is not known, for example because a file cannot be
    /// reached.
    pub fn damaged_index(config: &EngineConfig) -> Result<Option<Vec<PathBuf>>, RebuildFailure> {
        let _lock = lock(config)?;
        match read_kept(&config.data_dir) {
            Ok(Salvage::Kept { folders, .. }) => Ok(Some(
                folders
                    .into_iter()
                    .map(|folder| PathBuf::from(folder.path))
                    .collect(),
            )),
            Ok(Salvage::Lost(_)) => Ok(None),
            Err(error) => {
                tracing::warn!(error = %error, "the damaged index could not be read");
                Err(RebuildFailure::RebuildFailed)
            }
        }
    }

    /// Replace a damaged index with an empty one that has the same folders and
    /// settings. The next open indexes the folders again.
    ///
    /// Call it only when an open has just failed on damage, with no engine open.
    /// `without_folders` says that the person agreed to start without folders;
    /// folders that can be read are kept all the same.
    ///
    /// # Errors
    ///
    /// See [`RebuildFailure`]. A rebuild that stopped before its commit left the
    /// index as it was.
    pub fn rebuild_damaged_index(
        config: &EngineConfig,
        without_folders: bool,
    ) -> Result<(), RebuildFailure> {
        let started = Instant::now();
        let _lock = lock(config)
            .inspect_err(|failure| diagnostics::index_rebuild(Err((*failure, None)), started))?;
        match rebuild_damaged_store(
            &store_config(&config.data_dir),
            without_folders,
            &TestHooks::default(),
        ) {
            Ok(rebuilt) => {
                diagnostics::index_rebuild(Ok(rebuilt), started);
                Ok(())
            }
            Err(error) => {
                let failure = RebuildFailure::from(&error);
                diagnostics::index_rebuild(Err((failure, Some(&error))), started);
                Err(failure)
            }
        }
    }
}
