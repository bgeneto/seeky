//! The single-instance advisory lock (SPEC-0007-R13, §4.2).
//!
//! One scheduler per data directory. The lock is taken **before** the store
//! opens, so a refused open creates no store file at all, and the operating
//! system releases it when the process exits or is killed. It is a small
//! audited wrapper over `std::fs::File::try_lock` (an OS advisory lock), which
//! keeps the dependency set unchanged (ADR-0022).

use std::fs::{File, OpenOptions};
use std::path::Path;

/// Why an instance lock could not be taken.
#[derive(Debug)]
pub enum InstanceLockError {
    /// Another live process holds it.
    Held,
    /// The lock file could not be created or opened.
    Io(std::io::ErrorKind),
}

/// An exclusive advisory lock on `<data-dir>/index.lock`.
///
/// The file is created empty and never written. The lock is released when the
/// last handle closes, which is also what a kill does.
#[derive(Debug)]
pub struct InstanceLock {
    #[allow(dead_code)]
    file: File,
}

impl InstanceLock {
    /// Take the lock, creating the data directory and the lock file if needed.
    ///
    /// # Errors
    ///
    /// `Held` when another process (or another handle) holds it; `Io` for any
    /// filesystem failure, reduced to its kind so no path leaks.
    pub fn acquire(data_dir: &Path) -> Result<Self, InstanceLockError> {
        std::fs::create_dir_all(data_dir).map_err(|error| kind_of(&error))?;
        let path = data_dir.join("index.lock");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| kind_of(&error))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(InstanceLockError::Held),
            Err(std::fs::TryLockError::Error(error)) => Err(InstanceLockError::Io(error.kind())),
        }
    }

    /// The file the lock is held on; the lock outlives the borrow.
    #[must_use]
    pub fn path_hint(&self) -> &'static str {
        "index.lock"
    }
}

fn kind_of(error: &std::io::Error) -> InstanceLockError {
    InstanceLockError::Io(error.kind())
}
