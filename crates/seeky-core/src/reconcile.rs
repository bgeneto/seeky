//! Startup reconcile vocabulary (SPEC-0007 §5.6, R27-R30).
//!
//! Reconcile compares the filesystem with the committed file signatures and
//! enqueues only the differences. These types are the plain-data seam between
//! the engine's walk and the store's file rows; they carry no document text and
//! no path in any observability payload (SPEC-0007-R39).
//!
//! [`ReconcileReport`] is private-safe by construction: counts, durations, and
//! typed reasons only. The paths live in [`ReconcileFile`], which is persisted
//! data read by the engine and never emitted.

use crate::FileId;
use crate::indexing::JobErrorKind;
use serde::{Deserialize, Serialize};

/// One committed file row as the reconcile walk reads it.
///
/// `file_key` is the operating system's stable identity when it exposes one
/// (SPEC-0007-R28); `None` means the walk cannot distinguish a rename from a
/// delete plus a create and takes the cache-backed path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReconcileFile {
    /// Internal file row identifier, kept across a recognized rename.
    pub file_id: FileId,
    /// Absolute path in OS form.
    pub path: String,
    /// Root-relative path with `/` separators.
    pub rel_path: String,
    /// Committed size in bytes.
    pub size: i64,
    /// Committed modification time in UTC nanoseconds.
    pub modified_ns: i64,
    /// Committed OS identity, when the platform exposed one.
    pub file_key: Option<String>,
}

/// What one reconcile run observed and changed (SPEC-0007 §5.6).
///
/// Every field is a count, a duration, or a typed reason; no path or content
/// ever appears here (SPEC-0007-R39).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReconcileReport {
    /// Roots walked.
    pub roots: u64,
    /// Files and directories the walk visited.
    pub scanned: u64,
    /// Files whose committed signature is unchanged.
    pub unchanged: u64,
    /// Files the walk found and the store did not have.
    pub created: u64,
    /// Files whose committed signature differs.
    pub modified: u64,
    /// Committed rows whose path the walk did not see.
    pub removed: u64,
    /// Renames recognized by OS identity.
    pub renamed: u64,
    /// Jobs enqueued (fast and semantic lanes together).
    pub enqueued: u64,
    /// Directories the walk could not read; their stored entries were kept.
    pub unreadable: u64,
    /// True when the run stopped at a batch boundary because it was cancelled.
    pub cancelled: bool,
    /// True when at least one root could not be walked completely.
    pub degraded: bool,
    /// Typed reason when a root could not be walked at all.
    pub failed: Option<JobErrorKind>,
    /// Wall-clock duration of the run.
    pub duration_ms: u64,
}

impl ReconcileReport {
    /// Whether the run enqueued no work and changed nothing.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        self.created == 0
            && self.modified == 0
            && self.removed == 0
            && self.renamed == 0
            && self.enqueued == 0
            && !self.cancelled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0007-R39: the report carries counts and a typed reason only.
    #[test]
    fn report_carries_no_path_or_content() {
        let report = ReconcileReport {
            roots: 1,
            scanned: 2,
            unchanged: 1,
            created: 1,
            failed: Some(JobErrorKind::Io),
            ..ReconcileReport::default()
        };
        let rendered = format!("{report:?}");
        assert!(
            !rendered.contains('/') && !rendered.contains('\\'),
            "{rendered}"
        );
        assert!(rendered.contains("io"));
    }

    // SPEC-0007-R27: an unchanged walk is a no-op.
    #[test]
    fn unchanged_walk_is_a_noop() {
        let report = ReconcileReport {
            scanned: 10,
            unchanged: 10,
            ..ReconcileReport::default()
        };
        assert!(report.is_noop());
        assert!(
            !ReconcileReport {
                created: 1,
                ..report
            }
            .is_noop()
        );
    }
}
