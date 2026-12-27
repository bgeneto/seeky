//! Checks that run after the store is open (ADR-0096, SPEC-0006-R61).
//!
//! The caller opens with `defer_checks` and runs the checks itself, so every
//! test decides when they happen: no thread, no clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, raw};
use seeky_core::{StorageEvent, StoreComponent};
use seeky_store::{
    FailPoint, LATEST_SCHEMA_VERSION, Store, StoreConfig, StoreError, TestHooks, WriteCommand,
    report_open_failure,
};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;

fn open_deferred(dir: &TestDir, checks: &Arc<AtomicU64>) -> Result<Store, StoreError> {
    Store::open_with(
        StoreConfig {
            defer_checks: true,
            ..common::config(dir)
        },
        common::disk(),
        TestHooks {
            quick_checks: Some(checks.clone()),
            ..TestHooks::default()
        },
    )
}

fn counter() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(0))
}

/// A closed store with a few searchable files and no clean-shutdown stamp.
fn killed_store() -> Result<TestDir, Box<dyn std::error::Error>> {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, &corpus)?;
    for index in 0..12 {
        let name = format!("doc-{index:02}.txt");
        let body = format!("alpha document {index}\nbeta line {index}");
        common::write_file(&store, &root, &corpus.join(&name), &name, &body)?;
    }
    store.shutdown()?;
    std::fs::remove_file(stamp(&dir))?;
    Ok(dir)
}

fn stamp(dir: &TestDir) -> std::path::PathBuf {
    dir.data_dir().join(".clean-shutdown")
}

fn marker(dir: &TestDir) -> std::path::PathBuf {
    dir.data_dir().join(".database-damaged")
}

/// Overwrite the root page of `table`, as a bad sector would.
fn damage_table(dir: &TestDir, table: &str) -> TestResult {
    let (page, size): (u64, u64) = {
        let connection = raw(dir);
        connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        let page: i64 = connection.query_row(
            "SELECT rootpage FROM sqlite_master WHERE name = ?1",
            [table],
            |row| row.get(0),
        )?;
        let size: i64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0))?;
        (page.try_into()?, size.try_into()?)
    };
    let path = dir.data_dir().join("seeky.db");
    let mut bytes = std::fs::read(&path)?;
    let start = usize::try_from((page - 1) * size)?;
    bytes[start..start + usize::try_from(size)?].fill(0xFF);
    std::fs::write(&path, &bytes)?;
    Ok(())
}

fn is_corrupt(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Corrupt {
            component: StoreComponent::Database
        }
    )
}

fn alpha_hits(store: &Store) -> usize {
    let snapshot = store.read().expect("snapshot");
    common::lexical_ids(&snapshot, "alpha", 50)
        .expect("lexical search")
        .len()
}

// SPEC-0006-R61, R60: search works before the check; the stamp waits for it.
#[test]
fn deferred_open_checks_the_pages_later() -> TestResult {
    let dir = killed_store()?;
    let checks = counter();
    let store = open_deferred(&dir, &checks)?;
    assert_eq!(checks.load(Ordering::Relaxed), 0, "the open checks nothing");
    assert!(store.page_check_pending());
    assert_eq!(alpha_hits(&store), 12, "search does not wait");

    let mut sound = 0;
    let report = store.run_deferred_checks(|| sound += 1)?;
    assert!(report.finished);
    assert_eq!(report.rebuilt, 0);
    assert_eq!((sound, checks.load(Ordering::Relaxed)), (1, 1));
    assert!(!store.page_check_pending());
    store.shutdown()?;
    assert!(stamp(&dir).is_file(), "a checked store is stamped");

    // The stamped store owes nothing, and the signal still comes.
    let store = open_deferred(&dir, &checks)?;
    assert!(!store.page_check_pending());
    let mut sound = 0;
    assert!(store.run_deferred_checks(|| sound += 1)?.finished);
    assert_eq!((sound, checks.load(Ordering::Relaxed)), (1, 1));
    store.shutdown()?;
    Ok(())
}

// ADR-0096 decision 2: a file that lost its end is checked before the open
// returns, whatever the caller asked for.
#[test]
fn a_shortened_file_is_checked_at_once() -> TestResult {
    let dir = killed_store()?;
    let path = dir.data_dir().join("seeky.db");
    let file = std::fs::OpenOptions::new().write(true).open(&path)?;
    file.set_len(file.metadata()?.len() - 4_096)?;
    drop(file);
    let checks = counter();
    assert!(open_deferred(&dir, &checks).is_err_and(|error| is_corrupt(&error)));
    assert_eq!(checks.load(Ordering::Relaxed), 1);
    Ok(())
}

// SPEC-0006-R61, R60: a disk that fills up during the recovery stops writes, not
// the signal; the recovery is owed to the next open, so nothing is stamped.
#[test]
fn full_disk_during_recovery_still_gives_the_signal() -> TestResult {
    let dir = killed_store()?;
    let store = Store::open_with(
        StoreConfig {
            defer_checks: true,
            ..common::config(&dir)
        },
        common::disk(),
        TestHooks {
            fail_point: Some(FailPoint::SqliteFull),
            ..TestHooks::default()
        },
    )?;
    let events = store.subscribe();
    let mut sound = 0;
    let _ = store.run_deferred_checks(|| sound += 1);
    assert_eq!(events.try_recv().ok(), Some(StorageEvent::DiskFull));
    assert_eq!(sound, 1);
    assert!(!store.page_check_pending());
    store.shutdown()?;
    assert!(!stamp(&dir).exists());
    Ok(())
}

// SPEC-0006-R61: the high-DF memo is a write, so it waits for the page check.
#[test]
fn high_df_memo_waits_for_the_page_check() -> TestResult {
    let dir = killed_store()?;
    raw(&dir).execute("DELETE FROM store_meta WHERE key LIKE '%high_df%'", [])?;
    let scans = counter();
    let store = Store::open_with(
        StoreConfig {
            defer_checks: true,
            ..common::config(&dir)
        },
        common::disk(),
        TestHooks {
            high_df_min_passages: Some(1),
            high_df_scans: Some(scans.clone()),
            ..TestHooks::default()
        },
    )?;
    // A write that waits for its reply also waits for the warm before it.
    let settle = || {
        store
            .writer()
            .submit(WriteCommand::Settings(Vec::new()))
            .and_then(seeky_store::Pending::wait)
    };
    store.warm_high_df();
    settle()?;
    // SPEC-0002-R70: a caller that waits is told that the set is not ready.
    assert!(!store.wait_for_derived_sets(std::time::Duration::from_millis(50))?);
    assert_eq!(scans.load(Ordering::Relaxed), 0);
    assert!(store.run_deferred_checks(|| {})?.finished);
    settle()?;
    assert!(scans.load(Ordering::Relaxed) > 0);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R67: a merge rewrites the index, so it waits for both checks, and
// the merge that was due still is.
#[test]
fn merge_waits_for_the_store_checks() -> TestResult {
    let dir = killed_store()?;
    let steps = counter();
    let store = Store::open_with(
        StoreConfig {
            defer_checks: true,
            ..common::config(&dir)
        },
        common::disk(),
        TestHooks {
            lexical_merge_steps: Some(steps.clone()),
            ..TestHooks::default()
        },
    )?;
    let merge = || {
        store
            .writer()
            .submit(WriteCommand::MergeLexical { pages: 64 })
            .and_then(seeky_store::Pending::wait)
    };
    assert!(!store.lexical_merge_due());
    merge()?;
    assert_eq!(steps.load(Ordering::Relaxed), 0);
    assert!(store.run_deferred_checks(|| {})?.finished);
    assert!(store.lexical_merge_due());
    merge()?;
    assert_eq!(steps.load(Ordering::Relaxed), 1);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R60: neither shutdown nor the idle tick calls an unchecked store
// clean.
#[test]
fn cancelled_checks_leave_no_stamp() -> TestResult {
    let dir = killed_store()?;
    let store = open_deferred(&dir, &counter())?;
    store.request_clean_stamp();
    store.cancel_deferred_checks();
    let report = store.run_deferred_checks(|| panic!("cancelled checks prove nothing"))?;
    assert!(!report.finished);
    assert!(store.page_check_pending());
    store.request_clean_stamp();
    store.shutdown()?;
    assert!(!stamp(&dir).exists());
    assert!(!marker(&dir).exists(), "a cancellation is not damage");
    Ok(())
}

// SPEC-0006-R18, R61: damage found after the open is reported, nothing is
// repaired, and the next open looks before it returns.
#[test]
fn background_page_damage_reports_corrupt() -> TestResult {
    let dir = killed_store()?;
    damage_table(&dir, "embedding_cache")?;
    let checks = counter();
    let store = open_deferred(&dir, &checks)?;
    let error = store
        .run_deferred_checks(|| panic!("the pages are damaged"))
        .expect_err("damage");
    assert!(is_corrupt(&error), "{error:?}");
    assert!(store.page_check_pending(), "the check never passed");
    store.shutdown()?;
    assert!(!stamp(&dir).exists());
    assert!(marker(&dir).is_file());

    let before = std::fs::read(dir.data_dir().join("seeky.db"))?;
    let error = open_deferred(&dir, &checks).expect_err("the damage is known");
    assert!(is_corrupt(&error), "{error:?}");
    assert_eq!(checks.load(Ordering::Relaxed), 2, "checked inside the open");
    assert!(
        marker(&dir).is_file(),
        "the marker stays until a check passes"
    );
    assert!(
        before == std::fs::read(dir.data_dir().join("seeky.db"))?,
        "a refused open leaves the database as it is"
    );
    Ok(())
}

// SPEC-0006-R61: the marker goes once the pages pass, so one bad read does not
// slow every later open.
#[test]
fn marker_is_removed_when_the_pages_pass() -> TestResult {
    let dir = killed_store()?;
    std::fs::write(marker(&dir), b"")?;
    let checks = counter();
    let store = open_deferred(&dir, &checks)?;
    assert_eq!(checks.load(Ordering::Relaxed), 1);
    assert!(!store.page_check_pending());
    assert!(!marker(&dir).exists());
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R61: a migration rewrites tables, so it never runs on pages that
// nobody looked at.
#[test]
fn migration_after_a_kill_checks_pages_first() -> TestResult {
    let dir = killed_store()?;
    raw(&dir).execute_batch("PRAGMA user_version = 13;")?;
    damage_table(&dir, "embedding_cache")?;
    let checks = counter();
    let error = open_deferred(&dir, &checks).expect_err("damaged pages");
    assert!(is_corrupt(&error), "{error:?}");
    assert_eq!(checks.load(Ordering::Relaxed), 1);
    let version: i64 = raw(&dir).query_row("PRAGMA user_version", [], |row| row.get(0))?;
    assert_eq!(version, 13, "nothing was migrated");
    Ok(())
}

// ADR-0096 decision 9: rows are deleted only once the pages passed.
#[test]
fn recovery_waits_for_the_page_check() -> TestResult {
    let dir = killed_store()?;
    raw(&dir).execute(
        "INSERT INTO embedding_cache
           (space_key, embed_key, encoding, dimension, vector, created_at)
         VALUES ('gone', x'01', 'i8', 1, x'00', 0)",
        [],
    )?;
    let cached = || -> i64 {
        raw(&dir)
            .query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))
            .unwrap()
    };
    let store = open_deferred(&dir, &counter())?;
    assert_eq!(cached(), 1, "the open collects nothing");
    store.run_deferred_checks(|| assert_eq!(cached(), 0, "collected before the signal"))?;
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R61, R19: damage inside the inverted index costs a rebuild from the
// passages, not the store.
#[test]
fn fts_damage_is_found_and_rebuilt_in_the_background() -> TestResult {
    let dir = killed_store()?;
    let damaged = raw(&dir).execute(
        "UPDATE lexical_fts_1_data SET block = zeroblob(length(block)) WHERE id > 10",
        [],
    )?;
    assert!(damaged > 0, "the fixture has segments to damage");
    assert!(
        is_corrupt(&common::open(&dir).expect_err("the full check")),
        "without deferral the open still refuses"
    );

    let store = open_deferred(&dir, &counter())?;
    let mut sound = false;
    let report = store.run_deferred_checks(|| sound = true)?;
    assert!(sound, "the pages themselves are sound");
    assert!(report.finished);
    assert_eq!(report.rebuilt, 1);
    assert_eq!(alpha_hits(&store), 12, "the rebuilt index answers");
    store.shutdown()?;
    assert!(stamp(&dir).is_file());
    common::open(&dir)?.shutdown()?;
    Ok(())
}

// SPEC-0006-R61: an instance that an earlier run left invalid is rebuilt too,
// also after a clean stop.
#[test]
fn an_instance_left_invalid_is_rebuilt() -> TestResult {
    let dir = killed_store()?;
    common::open(&dir)?.shutdown()?;
    raw(&dir).execute(
        "UPDATE index_instances SET state = 'invalid' WHERE kind = 'lexical'",
        [],
    )?;
    let store = open_deferred(&dir, &counter())?;
    let lexical_ready = |store: &Store| {
        let snapshot = store.read().expect("snapshot");
        snapshot
            .text()
            .is_some_and(|text| text.lexical.instance().is_some())
    };
    assert!(!lexical_ready(&store));
    let report = store.run_deferred_checks(|| {})?;
    assert_eq!(report.rebuilt, 1);
    assert!(lexical_ready(&store));
    assert_eq!(alpha_hits(&store), 12);
    store.shutdown()?;
    Ok(())
}

/// What the store logs.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Log;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// A file that is not a database, where the database should be.
fn not_a_database() -> Result<TestDir, Box<dyn std::error::Error>> {
    let dir = TestDir::new()?;
    std::fs::create_dir_all(dir.data_dir())?;
    std::fs::write(dir.data_dir().join("seeky.db"), [7_u8; 8_192])?;
    Ok(dir)
}

// SPEC-0006-R18: wherever the open meets the damage, it says so in the same way
// and the next open knows it.
#[test]
fn an_open_that_fails_on_damage_leaves_the_marker() -> TestResult {
    let log = Log::default();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_ansi(false)
            .finish(),
    )?;

    // The first read of the file.
    let dir = not_a_database()?;
    let error = common::open(&dir).expect_err("not a database");
    assert!(is_corrupt(&error), "{error:?}");
    assert!(marker(&dir).is_file());
    let logged = String::from_utf8(log.0.lock().unwrap().clone())?;
    assert!(logged.contains("sqlite_code=26"), "{logged}");
    let name = dir.path().file_name().unwrap().to_string_lossy();
    assert!(!logged.contains(name.as_ref()), "no path: {logged}");

    // The page check inside the open.
    let dir = killed_store()?;
    damage_table(&dir, "embedding_cache")?;
    assert!(!marker(&dir).exists());
    let error = common::open(&dir).expect_err("damaged pages");
    assert!(is_corrupt(&error), "{error:?}");
    assert!(marker(&dir).is_file());

    // A read after the check was put off.
    let dir = killed_store()?;
    damage_table(&dir, "generations")?;
    let checks = counter();
    let error = open_deferred(&dir, &checks).expect_err("damaged page");
    assert!(is_corrupt(&error), "{error:?}");
    assert_eq!(checks.load(Ordering::Relaxed), 0, "not the page check");
    assert!(marker(&dir).is_file());

    // A marker that cannot be written does not hide the damage.
    let dir = not_a_database()?;
    std::fs::create_dir(marker(&dir))?;
    let error = common::open(&dir).expect_err("not a database");
    assert!(is_corrupt(&error), "{error:?}");
    Ok(())
}

// SPEC-0006-R18: a page that the disk does not return is damage (ADR-0096
// decision 5).
#[test]
fn a_page_that_cannot_be_read_is_reported_as_damage() -> TestResult {
    use rusqlite::ffi;
    for code in [
        ffi::SQLITE_IOERR_READ,
        ffi::SQLITE_IOERR_SHORT_READ,
        ffi::SQLITE_IOERR_DATA,
        ffi::SQLITE_IOERR_CORRUPTFS,
        ffi::SQLITE_IOERR_IN_PAGE,
    ] {
        let dir = TestDir::new()?;
        std::fs::create_dir_all(dir.data_dir())?;
        let error = report_open_failure(&dir.data_dir(), StoreError::Sqlite(code));
        assert!(is_corrupt(&error), "{code}: {error:?}");
        assert!(marker(&dir).is_file(), "{code}");
    }

    // Windows refuses a read of a locked range, which SQLite reports as it
    // reports a bad sector. Elsewhere a lock does not stop a read.
    #[cfg(windows)]
    {
        let dir = killed_store()?;
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.data_dir().join("seeky.db"))?;
        held.lock()?;
        let error = common::open(&dir).expect_err("the file cannot be read");
        assert!(is_corrupt(&error), "{error:?}");
        assert!(marker(&dir).is_file());
        held.unlock()?;

        common::open(&dir)?.shutdown()?;
        assert!(!marker(&dir).exists(), "the read error has passed");
    }
    Ok(())
}

// SPEC-0006-R18: only damage may lead to a marker, and from there to a rebuild.
#[test]
fn other_open_failures_leave_no_marker() -> TestResult {
    // Another process holds the database.
    let dir = killed_store()?;
    let holder = raw(&dir);
    holder.execute_batch("PRAGMA locking_mode=EXCLUSIVE;")?;
    let _: i64 = holder.query_row("SELECT COUNT(*) FROM roots", [], |row| row.get(0))?;
    let error = common::open(&dir).expect_err("locked");
    assert!(
        matches!(error, StoreError::Sqlite(code) if code & 0xFF == rusqlite::ffi::SQLITE_BUSY),
        "{error:?}"
    );
    assert!(!marker(&dir).exists());

    // The database cannot be opened for access.
    let dir = TestDir::new()?;
    std::fs::create_dir_all(dir.data_dir().join("seeky.db"))?;
    let error = common::open(&dir).expect_err("no access");
    assert!(!is_corrupt(&error), "{error:?}");
    assert!(!marker(&dir).exists());

    // A newer Seeky wrote the index.
    let dir = killed_store()?;
    raw(&dir).pragma_update(None, "user_version", LATEST_SCHEMA_VERSION + 1)?;
    let error = common::open(&dir).expect_err("newer");
    assert!(
        matches!(error, StoreError::SchemaTooNew { .. }),
        "{error:?}"
    );
    assert!(!marker(&dir).exists());

    // A full disk, and a derived index that is wrong while the pages are not.
    for failure in [
        StoreError::DiskFull,
        StoreError::Corrupt {
            component: StoreComponent::Index,
        },
    ] {
        let dir = TestDir::new()?;
        std::fs::create_dir_all(dir.data_dir())?;
        let text = failure.to_string();
        assert_eq!(
            report_open_failure(&dir.data_dir(), failure).to_string(),
            text
        );
        assert!(!marker(&dir).exists(), "{text}");
    }
    Ok(())
}

// SPEC-0006-R18, R6: the damage of an index that this build cannot read anyway
// is not reported, and a rebuild is not offered for it.
#[test]
fn a_damaged_index_of_a_newer_seeky_is_reported_as_newer() -> TestResult {
    let dir = killed_store()?;
    raw(&dir).pragma_update(None, "user_version", LATEST_SCHEMA_VERSION + 1)?;
    damage_table(&dir, "embedding_cache")?;
    let checks = counter();
    let newer = |result: Result<Store, StoreError>| match result {
        Err(StoreError::SchemaTooNew { found, supported }) => {
            assert_eq!((found, supported), (supported + 1, LATEST_SCHEMA_VERSION));
        }
        other => panic!("expected SchemaTooNew, got {:?}", other.map(|_| ())),
    };
    newer(open_deferred(&dir, &checks));
    newer(Store::open_with(
        common::config(&dir),
        common::disk(),
        TestHooks {
            quick_checks: Some(checks.clone()),
            ..TestHooks::default()
        },
    ));
    assert_eq!(checks.load(Ordering::Relaxed), 0, "no page check");
    assert!(!marker(&dir).exists());
    Ok(())
}
