//! Startup-critical-path counters (plan `2026-12-11-startup-critical-path`).
//!
//! These tests use the store's test seams to prove which work the open path
//! does. They are not timing tests: a counter is deterministic on every host.

mod common;

use common::{TestDir, TestResult};
use seeky_store::TestHooks;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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

/// ADR-0070 / SPEC-0006-R44: a cold open builds the high-DF set on the writer
/// connection, so the vocabulary is walked once. Wave 2 changes this to zero
/// scans at open (the persisted memo) plus an asynchronous writer warm.
#[test]
fn high_df_scan_counter_counts_a_cold_open() -> TestResult {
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
    {
        let store = common::open_with(
            &dir,
            TestHooks {
                high_df_ratio: Some(0.5),
                high_df_min_passages: Some(1),
                high_df_scans: Some(scans.clone()),
                ..TestHooks::default()
            },
        )?;
        store.shutdown()?;
    }
    assert_eq!(
        count(&scans),
        1,
        "the current open path walks the FTS vocabulary once"
    );
    Ok(())
}
