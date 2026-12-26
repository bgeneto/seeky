//! Environment variables that change what Seeky does, for developers only.
//!
//! The released program reads none of them, and its file does not contain their names
//! (SPEC-0015-R30). `SEEKY_LOG` and `SEEKY_STARTUP_LOG` are for everybody; the shell reads them.

use std::ffi::OsString;

/// A variable for debug builds: where a file lies, or where a test stops the program.
#[inline]
#[must_use]
pub fn development_variable(name: &str) -> Option<OsString> {
    if cfg!(debug_assertions) {
        std::env::var_os(name)
    } else {
        None
    }
}

/// A variable for measurements, which also has to work in a release build. Only `seeky-bench`
/// turns on the feature that reads it.
#[inline]
#[must_use]
pub fn measurement_variable(name: &str) -> Option<String> {
    if cfg!(feature = "measurement-variables") {
        std::env::var(name).ok()
    } else {
        None
    }
}
