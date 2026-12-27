//! Startup-critical-path counters (plan `2026-12-11-startup-critical-path`).
//!
//! These tests use the store's test seams to prove which work the open path
//! does. They are not timing tests: a counter is deterministic on every host.

mod common;

use common::{TestDir, TestResult};
use seeky_store::TestHooks;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

fn counter() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(0))
}

fn count(counter: &Arc<AtomicU64>) -> u64 {
    counter.load(Ordering::Relaxed)
}

/// SPEC-0006-R18 and the WP-8.2 recovery path: an open without a clean-shutdown
/// stamp runs exactly one `quick_check`; a clean reopen pays none.
#[test]
fn quick_check_counter_counts_an_unclean_open() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = common::open(&dir)?;
        let root = common::add_root(&store, &corpus)?;
        common::write_file(
            &store,
            &root,
            &corpus.join("doc.txt"),
            "doc",
            "a small corpus",
        )?;
        store.shutdown()?;
    }

    // Simulate an OS shutdown or a kill: the previous run wrote no stamp.
    std::fs::remove_file(dir.data_dir().join(".clean-shutdown"))?;

    let unclean = counter();
    {
        let store = common::open_with(
            &dir,
            TestHooks {
                quick_checks: Some(unclean.clone()),
                ..TestHooks::default()
            },
        )?;
        store.shutdown()?;
    }
    assert_eq!(count(&unclean), 1, "an unclean open must run quick_check");

    let clean = counter();
    {
        let store = common::open_with(
            &dir,
            TestHooks {
                quick_checks: Some(clean.clone()),
                ..TestHooks::default()
            },
        )?;
        store.shutdown()?;
    }
    assert_eq!(count(&clean), 0, "a stamped open must skip quick_check");
    Ok(())
}

fn lexical_instance(store: &seeky_store::Store) -> i64 {
    store
        .read()
        .expect("snapshot")
        .text()
        .and_then(|generation| generation.lexical.instance())
        .map(|instance| instance.instance_id)
        .expect("a ready lexical instance")
}

fn drop_high_df_memos(dir: &TestDir) -> TestResult {
    let connection = rusqlite::Connection::open(dir.data_dir().join("seeky.db"))?;
    connection.execute("DELETE FROM store_meta WHERE key LIKE 'high_df_v2:%'", [])?;
    Ok(())
}

fn overwrite_high_df_memo(dir: &TestDir, value: &str) -> TestResult {
    let connection = rusqlite::Connection::open(dir.data_dir().join("seeky.db"))?;
    connection.execute(
        "INSERT OR REPLACE INTO store_meta(key, value)
         SELECT 'high_df_v2:' || id, ?1 FROM index_instances WHERE kind = 'lexical'",
        [value],
    )?;
    Ok(())
}

/// ADR-0095: a cold open publishes no set and starts no vocabulary walk; the
/// writer builds it asynchronously and persists the memo for the next open.
#[test]
fn cold_high_df_warm_runs_on_the_writer_and_publishes() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.5),
                high_df_min_passages: Some(1),
                ..TestHooks::default()
            },
        )?;
        let root = common::add_root(&store, &corpus)?;
        common::write_file(
            &store,
            &root,
            &corpus.join("doc.txt"),
            "doc",
            "um documento de teste",
        )?;
        store.shutdown()?;
    }
    // Simulate a store that predates the memo (or a deleted cache row).
    drop_high_df_memos(&dir)?;

    let scans = counter();
    let store = common::open_with(
        &dir,
        TestHooks {
            high_df_ratio: Some(0.5),
            high_df_min_passages: Some(1),
            high_df_scans: Some(scans.clone()),
            ..TestHooks::default()
        },
    )?;
    let instance = lexical_instance(&store);
    assert!(
        store.high_df_cached_units(instance).is_none(),
        "a cold open must not publish a set from nowhere"
    );
    assert_eq!(count(&scans), 0, "the open path must not scan");

    // The engine calls this after open; the store itself never warms on the
    // open thread. The shrink command behind it is the deterministic barrier.
    store.warm_high_df();
    store
        .writer()
        .submit(seeky_store::WriteCommand::ShrinkMemory)?
        .wait()?;
    assert_eq!(count(&scans), 1, "the writer warm scans once");
    assert_eq!(
        store.high_df_cached_units(instance),
        Some(1),
        "the warm publishes the set for the first search"
    );
    store.shutdown()?;
    Ok(())
}

/// ADR-0095: a memo written by the previous process is published at open with
/// zero `fts5vocab` walks, before the asynchronous warm barrier.
#[test]
fn store_open_loads_a_valid_high_df_memo_without_a_vocabulary_scan() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.5),
                high_df_min_passages: Some(1),
                ..TestHooks::default()
            },
        )?;
        let root = common::add_root(&store, &corpus)?;
        common::write_file(
            &store,
            &root,
            &corpus.join("doc.txt"),
            "doc",
            "um documento de teste",
        )?;
        store.shutdown()?;
    }

    let scans = counter();
    let store = common::open_with(
        &dir,
        TestHooks {
            high_df_ratio: Some(0.5),
            high_df_min_passages: Some(1),
            high_df_scans: Some(scans.clone()),
            ..TestHooks::default()
        },
    )?;
    let instance = lexical_instance(&store);
    assert_eq!(
        store.high_df_cached_units(instance),
        Some(1),
        "the memo is published immediately at open"
    );
    store
        .writer()
        .submit(seeky_store::WriteCommand::ShrinkMemory)?
        .wait()?;
    assert_eq!(count(&scans), 0, "a valid memo needs no writer scan");
    store.shutdown()?;
    Ok(())
}

/// ADR-0095: an idle checkpoint writes the same clean-shutdown stamp as an
/// explicit shutdown, so a later process kill skips `quick_check`.
#[test]
fn idle_stamp_survives_a_kill_and_skips_quick_check() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, &corpus)?;
    common::write_file(
        &store,
        &root,
        &corpus.join("doc.txt"),
        "doc",
        "um documento de teste",
    )?;
    store.request_clean_stamp();
    // The following maintenance command is the deterministic completion
    // barrier; the stamp command precedes it in the writer queue.
    store
        .writer()
        .submit(seeky_store::WriteCommand::ShrinkMemory)?
        .wait()?;
    assert!(
        dir.data_dir().join(".clean-shutdown").is_file(),
        "the idle checkpoint must write the stamp"
    );
    store.simulate_crash_for_test()?;

    let quick = counter();
    let reopened = common::open_with(
        &dir,
        TestHooks {
            quick_checks: Some(quick.clone()),
            ..TestHooks::default()
        },
    )?;
    reopened.shutdown()?;
    assert_eq!(
        count(&quick),
        0,
        "a verified idle stamp must skip quick_check after a kill"
    );
    Ok(())
}

/// ADR-0095: a write after the idle stamp changes the file state, so a later
/// kill still runs `quick_check` instead of trusting the old stamp.
#[test]
fn dirty_write_after_idle_stamp_runs_quick_check() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, &corpus)?;
    common::write_file(
        &store,
        &root,
        &corpus.join("doc.txt"),
        "doc",
        "um documento de teste",
    )?;
    store.request_clean_stamp();
    store
        .writer()
        .submit(seeky_store::WriteCommand::ShrinkMemory)?
        .wait()?;
    common::write_file(
        &store,
        &root,
        &corpus.join("doc-2.txt"),
        "doc-2",
        "outro documento depois do carimbo",
    )?;
    store.simulate_crash_for_test()?;

    let quick = counter();
    let reopened = common::open_with(
        &dir,
        TestHooks {
            quick_checks: Some(quick.clone()),
            ..TestHooks::default()
        },
    )?;
    reopened.shutdown()?;
    assert_eq!(
        count(&quick),
        1,
        "a write after the stamp must invalidate it"
    );
    Ok(())
}

/// SPEC-0002-R70, SPEC-0006-R44: a set that other rules made, or that was made
/// at another size of the index, is not current. A caller can wait for the
/// right one, and the next open finds it.
#[test]
fn an_index_with_an_old_derived_set_becomes_current() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let open = |scans: &Arc<AtomicU64>| {
        common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.5),
                high_df_min_passages: Some(1),
                high_df_scans: Some(Arc::clone(scans)),
                ..TestHooks::default()
            },
        )
    };
    let is_current = |store: &seeky_store::Store| -> Result<bool, seeky_store::StoreError> {
        let sets = store.derived_sets()?;
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].name, "common_terms");
        assert_eq!(sets[1].name, "file_identities");
        assert_eq!(sets[0].version.len(), 64, "a SHA-256");
        Ok(sets[0].current)
    };
    let store = open(&counter())?;
    let root = common::add_root(&store, &corpus)?;
    let add = |store: &seeky_store::Store, index: usize| {
        common::write_file(
            store,
            &root,
            &corpus.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &format!("documento {index} de teste"),
        )
    };
    for index in 0..10 {
        add(&store, index)?;
    }
    let instance = lexical_instance(&store);
    store.shutdown()?;

    // A row of a former build: the right size, and no version of its rules.
    overwrite_high_df_memo(
        &dir,
        r#"{"units_at_build":10,"dropped":["teste"],"whole_words":[]}"#,
    )?;
    let scans = counter();
    let store = open(&scans)?;
    assert!(!is_current(&store)?, "other rules made the set");
    assert!(store.wait_for_derived_sets(Duration::from_secs(60))?);
    assert!(is_current(&store)?);
    assert_eq!(count(&scans), 1);

    // One more passage is inside the band of 20%, so the application keeps the
    // set. Two indexes of one corpus have equal sets only at one size.
    add(&store, 10)?;
    assert_eq!(store.high_df_cached_units(instance), Some(10));
    assert!(!is_current(&store)?, "the set is of ten passages");
    assert!(store.wait_for_derived_sets(Duration::from_secs(60))?);
    assert_eq!(store.high_df_cached_units(instance), Some(11));
    // A set that is current is not made again.
    assert!(store.wait_for_derived_sets(Duration::ZERO)?);
    assert_eq!(count(&scans), 2);
    store.shutdown()?;

    let scans = counter();
    let store = open(&scans)?;
    assert!(is_current(&store)?, "the next open finds the set");
    assert_eq!(count(&scans), 0);
    store.shutdown()?;
    Ok(())
}

/// ADR-0095: an unparseable or out-of-band memo is ignored, never trusted and
/// never fatal; the asynchronous warm replaces it.
#[test]
fn stale_or_corrupt_memo_starts_empty_and_warms() -> TestResult {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.5),
                high_df_min_passages: Some(1),
                ..TestHooks::default()
            },
        )?;
        let root = common::add_root(&store, &corpus)?;
        common::write_file(
            &store,
            &root,
            &corpus.join("doc.txt"),
            "doc",
            "um documento de teste",
        )?;
        store.shutdown()?;
    }

    for value in [
        "not json at all",
        r#"{"units_at_build":1000,"dropped":["de"],"whole_words":[]}"#,
    ] {
        overwrite_high_df_memo(&dir, value)?;
        let scans = counter();
        let store = common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.5),
                high_df_min_passages: Some(1),
                high_df_scans: Some(scans.clone()),
                ..TestHooks::default()
            },
        )?;
        let instance = lexical_instance(&store);
        assert!(
            store.high_df_cached_units(instance).is_none(),
            "a bad memo must not be published: {value}"
        );
        assert_eq!(count(&scans), 0, "the open path must not scan: {value}");
        store.warm_high_df();
        store
            .writer()
            .submit(seeky_store::WriteCommand::ShrinkMemory)?
            .wait()?;
        assert_eq!(count(&scans), 1, "the warm replaces the memo: {value}");
        assert_eq!(store.high_df_cached_units(instance), Some(1), "{value}");
        store.shutdown()?;
    }
    Ok(())
}
