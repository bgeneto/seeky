//! Checks that run after the store is open (ADR-0096, SPEC-0006-R61).
//!
//! The caller opens with `defer_checks` and runs the checks itself, so every
//! test decides when they happen: no thread, no clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, raw};
use seeky_core::{StorageEvent, StoreComponent};
use seeky_store::{FailPoint, Store, StoreConfig, StoreError, TestHooks, WriteCommand};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
