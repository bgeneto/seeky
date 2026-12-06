//! Pre-release schema reset tests (SPEC-0006-R2, R6; ADR-0066, plan D4).
//!
//! Seeky has not been released publicly, so a database below schema v11 is
//! deleted and recreated instead of migrated, and no retired copy is kept. The
//! PoC fixture is built from the frozen DDL in `tests/fixtures/poc-v1.sql`,
//! never from the current schema code.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;

fn quarantine_entries(test_dir: &TestDir) -> Vec<std::path::PathBuf> {
    let directory = test_dir.data_dir().join("quarantine");
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect()
}

#[test]
fn pre_release_schema_quarantines_and_recreates_at_v11() -> TestResult {
    // SPEC-0006-R2/R6: a PoC store is recreated in place, never migrated and
    // never copied aside (plan D4).
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let store = open(&test_dir)?;
    let snapshot = store.read()?;
    assert!(snapshot.list_roots()?.is_empty(), "the new store is empty");
    assert_eq!(snapshot.counts()?.documents, 0);
    drop(snapshot);
    drop(store);

    let connection = raw(&test_dir);
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version as u32, seeky_store::LATEST_SCHEMA_VERSION);
    let has_documents: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'documents'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(has_documents, 0);
    drop(connection);

    assert!(
        quarantine_entries(&test_dir).is_empty(),
        "no retired database copy is kept"
    );
    Ok(())
}

#[test]
fn pre_release_poc_fingerprint_is_quarantined() -> TestResult {
    // SPEC-0006-R6: `user_version` 0 plus the PoC fingerprint is schema 1.
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let store = open(&test_dir)?;
    drop(store);
    assert!(quarantine_entries(&test_dir).is_empty());
    let connection = raw(&test_dir);
    let tables: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'chunks'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0, "the PoC tables are not copied");
    Ok(())
}

#[test]
fn pre_release_data_is_not_read_into_the_new_store() -> TestResult {
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let store = open(&test_dir)?;
    let snapshot = store.read()?;
    assert!(snapshot.get_setting("backend")?.is_none());
    assert_eq!(snapshot.counts()?.documents, 0);
    assert_eq!(snapshot.counts()?.chunks, 0);
    Ok(())
}

#[test]
fn the_text_channel_and_generation_are_created_once() -> TestResult {
    // SPEC-0006 section 4.2: channel `text`, generation 1 active.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    drop(store);
    let connection = raw(&test_dir);
    let channels: i64 = connection
        .query_row("SELECT COUNT(*) FROM channels", [], |row| row.get(0))
        .unwrap();
    assert_eq!(channels, 1);
    let generations: i64 = connection
        .query_row("SELECT COUNT(*) FROM generations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(generations, 1);
    let state: String = connection
        .query_row("SELECT state FROM generations WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(state, "active");
    let instances: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_instances WHERE location = 'sqlite'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(instances, 2, "one lexical and one filename instance");
    let fts_units: i64 = connection
        .query_row(
            "SELECT units FROM index_instances WHERE kind = 'lexical'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(fts_units, 0);
    Ok(())
}
