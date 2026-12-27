//! Checks that a caller may run after the store is open (ADR-0096).
//!
//! The page check and the FTS5 integrity method read the whole index, so an
//! engine that sets [`StoreConfig::defer_checks`](crate::StoreConfig) opens
//! without them and calls [`Store::run_deferred_checks`] on a thread of its own.
//! Until they pass, the store writes no clean-shutdown stamp.

use crate::error::sqlite_to_store_error;
use crate::flat_vector::{FLAT_INT8_MMAP, SegmentCheck, verify_segments};
use crate::writer::live_instances;
use crate::{FailPoint, Result, Store, StoreError, WriteCommand};
use rusqlite::{Connection, InterruptHandle};
use seeky_core::{IndexKind, StoreComponent};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Present while the last page check, or the count of the files, found damage:
/// the next open checks every page before it returns, whatever its caller asked
/// for.
const DAMAGE_MARKER_FILE: &str = ".database-damaged";

pub(crate) fn damage_marker_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DAMAGE_MARKER_FILE)
}

/// Whether the marker is there. A lookup that fails is an error and never "no"
/// (SPEC-0006-R82).
pub(crate) fn damage_marker_exists(data_dir: &Path, fail_point: Option<FailPoint>) -> Result<bool> {
    if fail_point == Some(FailPoint::MarkerLookup) {
        return Err(StoreError::Io(std::io::ErrorKind::PermissionDenied));
    }
    damage_marker_path(data_dir)
        .try_exists()
        .map_err(|error| StoreError::Io(error.kind()))
}

pub(crate) fn remove_damage_marker(data_dir: &Path) {
    let _ = std::fs::remove_file(damage_marker_path(data_dir));
}

fn write_damage_marker(data_dir: &Path) {
    // Never truncated: a committed rebuild keeps the identity of the database
    // that it replaces in the marker (SPEC-0006-R82).
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(damage_marker_path(data_dir))
        .and_then(|marker| marker.sync_all());
    if let Err(error) = written {
        tracing::warn!(kind = ?error.kind(), "the damage marker could not be written");
    }
}

/// Whether `error` says that the pages are bad. If so, the marker makes the next
/// open look at every page before it returns.
pub(crate) fn mark_if_damage(data_dir: &Path, error: &StoreError) -> bool {
    let damage = is_damage(error);
    if damage {
        write_damage_marker(data_dir);
    }
    damage
}

/// What a failed open reports (SPEC-0006-R18). Damage leaves the marker and is
/// `Corrupt { Database }`, however the open met it; every other error passes
/// unchanged.
///
/// [`Store::open`](crate::Store::open) does this itself. It is public for damage
/// that a caller meets while it opens what is built on the store.
pub fn report_open_failure(data_dir: &Path, error: StoreError) -> StoreError {
    if !mark_if_damage(data_dir, &error) {
        return error;
    }
    tracing::error!(error = %error, "the open found a damaged database");
    StoreError::Corrupt {
        component: StoreComponent::Database,
    }
}

/// Which checks of this open are still owed, and how to stop them.
pub(crate) struct Checks {
    /// The pages were not checked, or the check failed.
    pages: AtomicBool,
    /// The FTS5 integrity method has not passed.
    lexical: AtomicBool,
    /// A recovery step after the page check failed. The next open skips that
    /// step after a clean stop, so this run must not look like one.
    unrecovered: AtomicBool,
    cancelled: AtomicBool,
    /// The connection that runs a check right now.
    running: Mutex<Option<InterruptHandle>>,
}

impl Checks {
    pub(crate) fn new(pages: bool, lexical: bool) -> Self {
        Self {
            pages: AtomicBool::new(pages),
            lexical: AtomicBool::new(lexical),
            unrecovered: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            running: Mutex::new(None),
        }
    }

    /// Whether the clean-shutdown stamp may say that the database is checked
    /// (SPEC-0006-R60).
    pub(crate) fn settled(&self) -> bool {
        !self.pages.load(Ordering::SeqCst)
            && !self.lexical.load(Ordering::SeqCst)
            && !self.unrecovered.load(Ordering::SeqCst)
    }

    /// Whether the pages of this open are still unchecked.
    pub(crate) fn pages_pending(&self) -> bool {
        self.pages.load(Ordering::SeqCst)
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(running) = self.running.lock()
            && let Some(handle) = running.as_ref()
        {
            handle.interrupt();
        }
    }

    /// Run one check that [`Self::cancel`] can interrupt; `None` when it did.
    ///
    /// The handle is published before the flag is read, so a cancellation
    /// either finds the handle or is seen here. An interrupt that arrives before
    /// the first statement runs has no effect, so a caller that waits for the
    /// end cancels until it comes.
    fn interruptible<T>(
        &self,
        connection: &Connection,
        check: impl FnOnce(&Connection) -> Result<T>,
    ) -> Option<Result<T>> {
        if let Ok(mut running) = self.running.lock() {
            *running = Some(connection.get_interrupt_handle());
        }
        let outcome = (!self.cancelled()).then(|| check(connection));
        if let Ok(mut running) = self.running.lock() {
            *running = None;
        }
        outcome.filter(|outcome| outcome.is_ok() || !self.cancelled())
    }
}

/// What [`Store::run_deferred_checks`] did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CheckReport {
    /// Every owed check ran; `false` when the run was cancelled.
    pub finished: bool,
    /// Index instances found damaged and rebuilt.
    pub rebuilt: usize,
}

impl Store {
    /// Whether the page check of this open has not passed (SPEC-0006-R61).
    #[must_use]
    pub fn page_check_pending(&self) -> bool {
        self.inner.checks.pages_pending()
    }

    /// Run the checks that [`Store::open`](Store::open) deferred
    /// (SPEC-0006-R61). Blocks until they end or are cancelled.
    ///
    /// `pages_sound` runs once the pages are known to be sound and the recovery
    /// that waited for them is done; it does not run after a cancellation or
    /// when the pages are not known to be sound.
    ///
    /// # Errors
    ///
    /// - `Corrupt { Database }` when the pages are damaged. The check wrote
    ///   nothing to the database, and the next open checks before it returns.
    /// - Any other error while [`Self::page_check_pending`] is still true: the
    ///   check did not finish and may be called again.
    /// - After `pages_sound` ran, the first check or repair that did not
    ///   succeed. A damaged instance stays invalid and the next open tries again.
    pub fn run_deferred_checks(&self, pages_sound: impl FnOnce()) -> Result<CheckReport> {
        let checks = &self.inner.checks;
        let mut report = CheckReport::default();
        if self.page_check_pending() && !self.check_pages()? {
            return Ok(report);
        }
        if checks.cancelled() {
            return Ok(report);
        }
        pages_sound();

        // One check that fails to run does not keep the others from running.
        let mut failed = None;
        let mut damaged = Vec::new();
        let lexical = if checks.lexical.load(Ordering::SeqCst) {
            self.check_lexical()
        } else {
            Ok(Some(Vec::new()))
        };
        let lexical_checked = lexical.is_ok();
        let segments = self.check_segments();
        let segments_checked = matches!(&segments, Ok(Some(_)));
        if matches!(&segments, Ok(Some(damaged)) if damaged.is_empty()) {
            self.components_verified();
        }
        for outcome in [lexical, segments] {
            match outcome {
                Ok(Some(instances)) => damaged.extend(instances),
                Ok(None) => return Ok(report),
                Err(error) => failed = failed.or(Some(error)),
            }
        }
        for instance in damaged {
            self.writer
                .submit(WriteCommand::InvalidateInstance(instance))?
                .wait()?;
        }
        report.rebuilt = self.rebuild_invalid()?;
        if checks.cancelled() {
            return Ok(report);
        }
        if lexical_checked {
            checks.lexical.store(false, Ordering::SeqCst);
        }
        if segments_checked {
            // Damaged components were rebuilt.
            self.components_verified();
        }
        if let Some(error) = failed {
            return Err(error);
        }
        report.finished = true;
        Ok(report)
    }

    fn components_verified(&self) {
        if let Some(external) = &self.inner.external {
            external.components_verified();
        }
    }

    /// Stop [`Self::run_deferred_checks`] without waiting for it. The checks
    /// stay owed, so this run writes no clean-shutdown stamp.
    pub fn cancel_deferred_checks(&self) {
        self.inner.checks.cancel();
        if let Some(external) = &self.inner.external {
            external.cancel_rebuild();
        }
    }

    /// The page check and the recovery that waits for it; `false` when it was
    /// cancelled.
    fn check_pages(&self) -> Result<bool> {
        let started = Instant::now();
        if let Some(quick_checks) = &self.inner.hooks.quick_checks {
            quick_checks.fetch_add(1, Ordering::Relaxed);
        }
        let connection = crate::page_check::open(&self.inner.data_dir.join("seeky.db"))?;
        let Some(outcome) = self
            .inner
            .checks
            .interruptible(&connection, crate::quick_check)
        else {
            return Ok(false);
        };
        drop(connection);
        tracing::info!(
            target: "seeky::startup",
            step = "store.deferred_page_check",
            sound = outcome.is_ok(),
            elapsed_ms = started.elapsed().as_millis() as u64,
        );
        if let Err(error) = outcome {
            if !mark_if_damage(&self.inner.data_dir, &error) {
                return Err(error);
            }
            tracing::error!(error = %error, "the page check found a damaged database");
            return Err(StoreError::Corrupt {
                component: StoreComponent::Database,
            });
        }
        self.inner.checks.pages.store(false, Ordering::SeqCst);
        // What the open left out, in its order. A step that fails, also because
        // the disk is full, leaves its work for the next open and is not a
        // reason to keep indexing stopped.
        for command in [
            WriteCommand::ReplayOutbox,
            WriteCommand::CollectGarbage,
            WriteCommand::PruneDeadRows,
        ] {
            let outcome = self
                .writer
                .submit(command)
                .and_then(crate::writer::Pending::wait);
            if let Err(error) = outcome {
                self.inner.checks.unrecovered.store(true, Ordering::SeqCst);
                tracing::warn!(error = %error, "recovery after the page check failed");
            }
        }
        // The schema steps that waited for the pages. A failed one is not a
        // failed recovery: the next open reads the version the store has, and
        // the writer tries again.
        let upgraded = self
            .writer
            .submit(WriteCommand::UpgradeSchema)
            .and_then(crate::writer::Pending::wait);
        if let Err(error) = upgraded {
            mark_if_damage(&self.inner.data_dir, &error);
            tracing::warn!(error = %error, "the store could not be upgraded; trying again later");
        }
        self.warm_high_df();
        Ok(true)
    }

    /// The in-SQLite lexical instances whose inverted index is damaged; `None`
    /// when the check was cancelled.
    fn check_lexical(&self) -> Result<Option<Vec<i64>>> {
        let started = Instant::now();
        let connection = self.inner.readers.acquire()?;
        let mut damaged = Vec::new();
        for instance in live_instances(&connection)? {
            if instance.kind != IndexKind::Lexical
                || instance.location != "sqlite"
                || instance.invalid
            {
                continue;
            }
            let table = crate::lexical_table_name(instance.id);
            let Some(outcome) = self.inner.checks.interruptible(&connection, |connection| {
                lexical_is_sound(connection, &table)
            }) else {
                return Ok(None);
            };
            if !outcome? {
                damaged.push(instance.id);
            }
        }
        self.inner.readers.release(connection);
        tracing::info!(
            target: "seeky::startup",
            step = "store.deferred_lexical_check",
            damaged = damaged.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
        );
        Ok(Some(damaged))
    }

    /// The external vector instances with a file that is gone or does not have
    /// its recorded checksum; `None` when the check was cancelled.
    ///
    /// The open checked the checksums itself unless its caller deferred them.
    fn check_segments(&self) -> Result<Option<Vec<i64>>> {
        if !self.inner.config.defer_checks {
            return Ok(Some(Vec::new()));
        }
        let started = Instant::now();
        let connection = self.inner.readers.acquire()?;
        let instances = live_instances(&connection)?;
        self.inner.readers.release(connection);
        let mut damaged = Vec::new();
        for instance in instances {
            if instance.invalid
                || instance.kind != IndexKind::Vector
                || instance.backend != FLAT_INT8_MMAP
            {
                continue;
            }
            let directory =
                crate::generations::safe_index_path(&self.inner.index_dir, &instance.location)?;
            match verify_segments(&directory, &|| self.inner.checks.cancelled()) {
                SegmentCheck::Sound => {}
                SegmentCheck::Missing | SegmentCheck::Damaged => damaged.push(instance.id),
                SegmentCheck::Cancelled => return Ok(None),
            }
        }
        tracing::info!(
            target: "seeky::startup",
            step = "store.deferred_segment_check",
            damaged = damaged.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
        );
        Ok(Some(damaged))
    }

    /// Rebuild the live instances that are marked invalid, whoever marked them;
    /// returns how many.
    fn rebuild_invalid(&self) -> Result<usize> {
        let connection = self.inner.readers.acquire()?;
        let invalid: Vec<_> = live_instances(&connection)?
            .into_iter()
            .filter(|instance| instance.invalid)
            .collect();
        self.inner.readers.release(connection);
        let lexical = invalid
            .iter()
            .filter(|instance| instance.kind == IndexKind::Lexical && instance.location == "sqlite")
            .map(|instance| (WriteCommand::RebuildLexicalInstance(instance.id), 1));
        // One command rebuilds every invalid external vector instance.
        let vectors = invalid
            .iter()
            .filter(|instance| instance.kind == IndexKind::Vector && instance.location != "sqlite")
            .count();
        let commands =
            lexical.chain((vectors > 0).then_some((WriteCommand::RebuildInvalidExternal, vectors)));
        let mut rebuilt = 0;
        for (command, instances) in commands {
            if self.inner.checks.cancelled() {
                break;
            }
            let started = Instant::now();
            let outcome = self.writer.submit(command)?.wait();
            if outcome.is_err() && self.inner.checks.cancelled() {
                break;
            }
            outcome?;
            rebuilt += instances;
            tracing::warn!(
                instances,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "rebuilt a damaged index from the stored passages or vectors"
            );
        }
        Ok(rebuilt)
    }
}

/// Whether `error` says that the database is damaged (ADR-0096 decision 5): the
/// one place that decides it. A page that cannot be read is as bad as one with
/// the wrong content; a lock or a lack of memory says nothing about the pages,
/// and neither does a derived index that is wrong.
pub(crate) fn is_damage(error: &StoreError) -> bool {
    use rusqlite::ffi;
    match error {
        StoreError::Corrupt {
            component: StoreComponent::Database,
        } => true,
        StoreError::Sqlite(code) => [
            ffi::SQLITE_IOERR_READ,
            ffi::SQLITE_IOERR_SHORT_READ,
            ffi::SQLITE_IOERR_DATA,
            ffi::SQLITE_IOERR_CORRUPTFS,
            ffi::SQLITE_IOERR_IN_PAGE,
        ]
        .contains(code),
        _ => false,
    }
}

/// Run the FTS5 integrity method of one table. It reads the table only.
fn lexical_is_sound(connection: &Connection, table: &str) -> Result<bool> {
    let result = connection
        .query_row(&format!("PRAGMA quick_check(\"{table}\")"), [], |row| {
            row.get::<_, String>(0)
        })
        .map_err(sqlite_to_store_error);
    match result {
        Ok(result) => Ok(result == "ok"),
        Err(StoreError::Corrupt { .. }) => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0006-R61: only an error about the pages counts as damage; the check
    // may run again after any other.
    #[test]
    fn only_unreadable_pages_count_as_damage() {
        use rusqlite::ffi;
        assert!(is_damage(&StoreError::Corrupt {
            component: StoreComponent::Database
        }));
        assert!(is_damage(&StoreError::Sqlite(ffi::SQLITE_IOERR_READ)));
        for code in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_NOMEM,
            ffi::SQLITE_IOERR_NOMEM,
            ffi::SQLITE_CANTOPEN,
            ffi::SQLITE_INTERRUPT,
        ] {
            assert!(!is_damage(&StoreError::Sqlite(code)), "{code}");
        }
        assert!(!is_damage(&StoreError::WriterClosed));
    }

    // SPEC-0006-R61, R65: a page that the disk cannot return is damage too; the
    // counting steps met it as an error to try again.
    #[test]
    fn an_unreadable_page_leaves_the_marker() {
        use rusqlite::ffi;
        let dir = tempfile::tempdir().unwrap();
        assert!(!mark_if_damage(
            dir.path(),
            &StoreError::Sqlite(ffi::SQLITE_BUSY)
        ));
        assert!(!damage_marker_exists(dir.path(), None).unwrap());
        assert!(mark_if_damage(
            dir.path(),
            &StoreError::Sqlite(ffi::SQLITE_IOERR_READ)
        ));
        assert!(damage_marker_exists(dir.path(), None).unwrap());
    }

    // SPEC-0006-R61: a check ends while SQLite is still reading.
    #[test]
    fn a_running_check_is_interrupted() {
        let checks = Checks::new(true, true);
        let endless = |connection: &Connection| {
            connection
                .query_row(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n)
                     SELECT count(*) FROM n",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(sqlite_to_store_error)
        };
        std::thread::scope(|scope| {
            let running = scope.spawn(|| {
                let connection = Connection::open_in_memory().expect("connection");
                checks.interruptible(&connection, endless)
            });
            while !running.is_finished() {
                checks.cancel();
                std::thread::yield_now();
            }
            assert!(running.join().expect("the check returned").is_none());
        });
        assert!(!checks.settled());
    }
}
