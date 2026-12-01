//! Schema versioning and migration tests (SPEC-0006-R2, R3, R6).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{StoreComponent, StoreError};
use seeky_store::{FailPoint, Store, StoreConfig, TestHooks};

fn user_version(test_dir: &TestDir) -> u32 {
    let connection = raw(test_dir);
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    version as u32
}

fn schema_version(test_dir: &TestDir) -> i64 {
    let connection = raw(test_dir);
    connection
        .query_row("PRAGMA schema_version", [], |row| row.get(0))
        .unwrap()
}

fn table_exists(test_dir: &TestDir, name: &str) -> bool {
    let connection = raw(test_dir);
    connection
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get::<_, String>(0),
        )
        .is_ok()
}

// SPEC-0008-R15 (inspection): block languages are extraction-time metadata
// only; `passages` has no language column in v1, while `files.language`
// persists the document language.
#[test]
fn passages_have_no_language_column() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    drop(store);
    let connection = raw(&test_dir);
    let columns = |table: &str| -> Vec<String> {
        let mut statement = connection
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let passages = columns("passages");
    assert!(!passages.is_empty(), "the passages table exists");
    assert!(
        passages
            .iter()
            .all(|column| !column.to_ascii_lowercase().contains("lang")),
        "passages carries no language column: {passages:?}"
    );
    assert!(
        columns("files").iter().any(|column| column == "language"),
        "the document language lives on files"
    );
    Ok(())
}

#[test]
fn empty_db_gets_latest_schema() -> TestResult {
    // SPEC-0006-R2
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    drop(store);
    assert_eq!(user_version(&test_dir), seeky_store::LATEST_SCHEMA_VERSION);
    assert!(table_exists(&test_dir, "files"));
    assert!(table_exists(&test_dir, "passages"));
    assert!(table_exists(&test_dir, "generations"));
    assert!(table_exists(&test_dir, "embedding_cache"));
    // The text channel and its active generation exist from the start.
    let connection = raw(&test_dir);
    let channel: String = connection
        .query_row("SELECT id FROM channels", [], |row| row.get(0))
        .unwrap();
    assert_eq!(channel, "text");
    let state: String = connection
        .query_row("SELECT state FROM generations WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(state, "active");
    Ok(())
}

#[test]
fn current_db_open_runs_no_ddl() -> TestResult {
    // SPEC-0006-R2: a current database is opened with no DDL at all.
    let test_dir = TestDir::new()?;
    drop(open(&test_dir)?);
    let before = schema_version(&test_dir);
    drop(open(&test_dir)?);
    assert_eq!(schema_version(&test_dir), before);
    assert_eq!(user_version(&test_dir), seeky_store::LATEST_SCHEMA_VERSION);
    Ok(())
}

#[test]
fn newer_schema_is_refused_without_writes() -> TestResult {
    // SPEC-0006-R6
    let test_dir = TestDir::new()?;
    drop(open(&test_dir)?);
    {
        let connection = raw(&test_dir);
        connection
            .execute_batch("PRAGMA user_version = 99")
            .unwrap();
    }
    // A refused open must not run DDL or write a row. The main database file's
    // bytes are not the invariant: closing a WAL reader may checkpoint a frame
    // without changing the schema, so the check is the logical state a write
    // would move (the schema version, the user version, and the store's rows).
    let before = (
        schema_version(&test_dir),
        user_version(&test_dir),
        row_counts(&test_dir),
    );
    let error = Store::open(config(&test_dir), disk()).expect_err("must refuse");
    assert!(matches!(
        error,
        StoreError::SchemaTooNew {
            found: 99,
            supported: seeky_store::LATEST_SCHEMA_VERSION
        }
    ));
    let after = (
        schema_version(&test_dir),
        user_version(&test_dir),
        row_counts(&test_dir),
    );
    assert_eq!(before, after, "a newer schema must not be written to");
    assert_eq!(user_version(&test_dir), 99);
    Ok(())
}

/// The row counts of the tables a refused open could touch.
fn row_counts(test_dir: &TestDir) -> (i64, i64, i64) {
    let connection = raw(test_dir);
    let count = |table: &str| -> i64 {
        connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    (count("store_meta"), count("settings"), count("files"))
}

#[test]
fn unknown_schema_is_refused_without_writes() -> TestResult {
    // SPEC-0006-R6: non-empty, user_version 0, matching no fingerprint.
    let test_dir = TestDir::new()?;
    std::fs::create_dir_all(test_dir.data_dir()).unwrap();
    let db_path = test_dir.data_dir().join("seeky.db");
    {
        let connection = rusqlite::Connection::open(&db_path).unwrap();
        connection
            .execute_batch("CREATE TABLE something_else (x INTEGER);")
            .unwrap();
    }
    let before = std::fs::read(&db_path).unwrap();
    let error = Store::open(config(&test_dir), disk()).expect_err("must refuse");
    assert!(matches!(error, StoreError::UnrecognizedSchema));
    assert_eq!(std::fs::read(&db_path).unwrap(), before);
    Ok(())
}

#[test]
fn failed_migration_leaves_db_at_previous_version() -> TestResult {
    // SPEC-0006-R3: a failing step rolls back and keeps the PoC contents.
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let hooks = TestHooks {
        fail_point: Some(FailPoint::MigrationStep),
        ..TestHooks::default()
    };
    let error = open_with(&test_dir, hooks).expect_err("migration must fail");
    assert!(matches!(
        error,
        StoreError::MigrationFailed { from: 1, to: 2 }
    ));
    assert_eq!(user_version(&test_dir), 0);
    assert!(table_exists(&test_dir, "documents"));
    assert!(table_exists(&test_dir, "chunks_fts"));
    assert!(!table_exists(&test_dir, "files"));
    let connection = raw(&test_dir);
    let documents: i64 = connection
        .query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))
        .unwrap();
    assert_eq!(documents, 4);
    Ok(())
}

#[test]
fn each_migration_step_is_one_transaction() -> TestResult {
    // SPEC-0006-R3: the failed step left neither the v2 tables nor
    // user_version, and a clean reopen applies each forward step in its own
    // transaction (1 -> 2, then 2 -> 3).
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let hooks = TestHooks {
        fail_point: Some(FailPoint::MigrationStep),
        ..TestHooks::default()
    };
    assert!(open_with(&test_dir, hooks).is_err());
    assert!(!table_exists(&test_dir, "files"));
    assert_eq!(user_version(&test_dir), 0);

    let store = open(&test_dir)?;
    drop(store);
    assert_eq!(user_version(&test_dir), seeky_store::LATEST_SCHEMA_VERSION);
    let connection = raw(&test_dir);
    let documents: i64 = connection
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .unwrap();
    assert_eq!(documents, 4);
    Ok(())
}

#[test]
fn a_poc_fingerprint_is_recognized_without_a_version() -> TestResult {
    // SPEC-0006 section 4.2: user_version 0 plus the PoC tables is schema 1.
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let store = open(&test_dir)?;
    drop(store);
    assert_eq!(user_version(&test_dir), seeky_store::LATEST_SCHEMA_VERSION);
    let connection = raw(&test_dir);
    let settings: String = connection
        .query_row(
            "SELECT value FROM settings WHERE key = 'backend'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(settings, "cpu");
    Ok(())
}

#[test]
fn a_zero_length_file_is_an_empty_database() -> TestResult {
    // SPEC-0006-R2: an empty file is not corruption.
    let test_dir = TestDir::new()?;
    std::fs::create_dir_all(test_dir.data_dir()).unwrap();
    std::fs::write(test_dir.data_dir().join("seeky.db"), b"").unwrap();
    let store = open(&test_dir)?;
    drop(store);
    assert_eq!(user_version(&test_dir), seeky_store::LATEST_SCHEMA_VERSION);
    Ok(())
}

#[test]
fn corrupt_component_errors_are_typed() -> TestResult {
    // SPEC-0006-R12: no panic and a typed component on an unusable database.
    let test_dir = TestDir::new()?;
    std::fs::create_dir_all(test_dir.data_dir()).unwrap();
    std::fs::write(test_dir.data_dir().join("seeky.db"), vec![0x5au8; 4096]).unwrap();
    let error = Store::open(config(&test_dir), disk()).expect_err("must refuse");
    assert!(
        matches!(
            error,
            StoreError::Corrupt {
                component: StoreComponent::Database
            } | StoreError::Sqlite(_)
        ),
        "unexpected error: {error:?}"
    );
    Ok(())
}

#[test]
fn the_config_keeps_its_documented_defaults() {
    let config = StoreConfig::default();
    assert_eq!(config.reader_pool_size, 4);
    assert_eq!(config.max_batch_units, 512);
    assert_eq!(config.max_batch_ms, 500);
    assert_eq!(config.writer_queue, 1024);
}
