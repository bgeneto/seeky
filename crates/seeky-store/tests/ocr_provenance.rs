//! The OCR provenance tables' migration step (SPEC-0009-R19, R21; SPEC-0006
//! §4.2's OCR step, which this build realizes as `user_version` 5).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_store::{Store, StoreConfig, StoreError, VolumeDiskSpace};

/// Every row of one table, in a stable order, as one comparable string.
fn dump(connection: &rusqlite::Connection, query: &str) -> Vec<String> {
    let mut statement = connection.prepare(query).unwrap();
    let columns = statement.column_count();
    let rows = statement
        .query_map([], |row| {
            let mut parts = Vec::with_capacity(columns);
            for index in 0..columns {
                let value: rusqlite::types::Value = row.get(index)?;
                parts.push(format!("{value:?}"));
            }
            Ok(parts.join("|"))
        })
        .unwrap();
    rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
}

fn user_version(connection: &rusqlite::Connection) -> u32 {
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    u32::try_from(version).unwrap()
}

fn table_names(connection: &rusqlite::Connection) -> Vec<String> {
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn column_names(connection: &rusqlite::Connection, table: &str) -> Vec<String> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

/// A store with one root, one file, its passages, and a search-history row.
fn seeded(test_dir: &TestDir) -> Store {
    let store = open(test_dir).unwrap();
    let root = test_dir.path().join("docs");
    std::fs::create_dir_all(&root).unwrap();
    let root_id = add_root(&store, &root).unwrap();
    write_file(
        &store,
        &root_id,
        &root.join("report.txt"),
        "report",
        "first line\nsecond line",
    )
    .unwrap();
    store
}

/// Put a store back to `user_version` 4 by dropping what later steps added.
fn rewind_to_v4(connection: &rusqlite::Connection) {
    connection
        .execute_batch(
            "DROP TABLE ocr_pages;
             DROP TABLE ocr_files;
             PRAGMA user_version = 4;",
        )
        .unwrap();
}

// SPEC-0009-R21 / SPEC-0006 §4.2: the OCR step adds the two tables and nothing
// else, and every pre-existing row is unchanged.
#[test]
fn ocr_step_adds_tables_and_leaves_existing_rows_unchanged() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    rewind_to_v4(&connection);
    let before_tables = table_names(&connection);
    assert!(!before_tables.contains(&"ocr_files".to_string()));
    assert!(!before_tables.contains(&"ocr_pages".to_string()));
    let before = [
        dump(
            &connection,
            "SELECT id, doc_id, rel_path, size FROM files ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, file_id, ordinal, text, source FROM passages ORDER BY id",
        ),
        dump(&connection, "SELECT id, path FROM roots ORDER BY id"),
        dump(
            &connection,
            "SELECT id, channel_id, state FROM generations ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, kind, location FROM index_instances ORDER BY id",
        ),
    ];
    drop(connection);

    // Reopening applies the one forward step.
    let store = open(&test_dir).unwrap();
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    assert_eq!(
        user_version(&connection),
        seeky_store::LATEST_SCHEMA_VERSION
    );
    let after_tables = table_names(&connection);
    let mut expected = before_tables.clone();
    expected.push("ocr_files".to_string());
    expected.push("ocr_pages".to_string());
    expected.sort();
    assert_eq!(after_tables, expected);
    let after = [
        dump(
            &connection,
            "SELECT id, doc_id, rel_path, size FROM files ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, file_id, ordinal, text, source FROM passages ORDER BY id",
        ),
        dump(&connection, "SELECT id, path FROM roots ORDER BY id"),
        dump(
            &connection,
            "SELECT id, channel_id, state FROM generations ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, kind, location FROM index_instances ORDER BY id",
        ),
    ];
    assert_eq!(after, before, "the step rewrites no existing row");
    // The tables carry exactly the columns SPEC-0009 §4.3 names.
    assert_eq!(
        column_names(&connection, "ocr_files"),
        vec![
            "file_id",
            "engine_id",
            "engine_revision",
            "preprocessing_version",
            "outcome",
            "pages_total",
            "pages_ocred",
            "updated_at",
        ]
    );
    assert_eq!(
        column_names(&connection, "ocr_pages"),
        vec![
            "file_id",
            "page",
            "engine_id",
            "engine_revision",
            "preprocessing_version",
            "mean_confidence",
            "raster_sha256",
            "text_sha256",
            "characters",
            "updated_at",
        ]
    );
}

// SPEC-0009-R21: the step creates no generation, channel, vector, or index
// instance, so nothing is reindexed and no embedding channel appears.
#[test]
fn ocr_never_creates_a_generation_or_channel() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    rewind_to_v4(&connection);
    let generations = dump(&connection, "SELECT id, state FROM generations ORDER BY id");
    let channels = dump(
        &connection,
        "SELECT id, modalities FROM channels ORDER BY id",
    );
    let instances = dump(
        &connection,
        "SELECT id, kind, location FROM index_instances ORDER BY id",
    );
    let vectors = dump(&connection, "SELECT count(*) FROM vector_entries");
    drop(connection);

    let store = open(&test_dir).unwrap();
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    assert_eq!(
        dump(&connection, "SELECT id, state FROM generations ORDER BY id"),
        generations
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT id, modalities FROM channels ORDER BY id"
        ),
        channels
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT id, kind, location FROM index_instances ORDER BY id"
        ),
        instances
    );
    assert_eq!(
        dump(&connection, "SELECT count(*) FROM vector_entries"),
        vectors
    );
}

// SPEC-0006-R6 / SPEC-0009-R21: a binary that stops at the previous step
// refuses a newer store without writing to it.
#[test]
fn v4_binary_refuses_a_v5_store() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    connection
        .execute_batch(&format!(
            "PRAGMA user_version = {}",
            seeky_store::LATEST_SCHEMA_VERSION + 1
        ))
        .unwrap();
    drop(connection);
    let path = test_dir.data_dir().join("seeky.db");
    let before = std::fs::read(&path).unwrap();
    let error = Store::open(
        StoreConfig::new(test_dir.data_dir()),
        std::sync::Arc::new(VolumeDiskSpace::new(test_dir.data_dir())),
    )
    .unwrap_err();
    match error {
        StoreError::SchemaTooNew { found, supported } => {
            assert_eq!(found, seeky_store::LATEST_SCHEMA_VERSION + 1);
            assert_eq!(supported, seeky_store::LATEST_SCHEMA_VERSION);
        }
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
    assert_eq!(std::fs::read(&path).unwrap(), before, "no write on refusal");
}

// SPEC-0009-R19: a page row is unique per (file, page), so a re-OCR replaces
// the record instead of duplicating it.
#[test]
fn ocr_page_rows_are_unique_per_file_and_page() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    let file_id: i64 = connection
        .query_row("SELECT id FROM files LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let insert = "INSERT INTO ocr_pages(
        file_id, page, engine_id, engine_revision, preprocessing_version,
        mean_confidence, raster_sha256, text_sha256, characters, updated_at
      ) VALUES (?1, ?2, 'ocr/ppocrv6-tiny', '2ba1506', 1, 0.9, ?3, ?4, 5, 1)";
    connection
        .execute(
            insert,
            rusqlite::params![file_id, 1_i64, vec![1_u8; 32], vec![2_u8; 32]],
        )
        .unwrap();
    // A second write of the same page replaces it.
    connection
        .execute(
            "INSERT OR REPLACE INTO ocr_pages(
               file_id, page, engine_id, engine_revision, preprocessing_version,
               mean_confidence, raster_sha256, text_sha256, characters, updated_at
             ) VALUES (?1, ?2, 'ocr/ppocrv6-tiny', '2ba1506', 1, 0.7, ?3, ?4, 9, 2)",
            rusqlite::params![file_id, 1_i64, vec![3_u8; 32], vec![4_u8; 32]],
        )
        .unwrap();
    let rows = dump(
        &connection,
        "SELECT page, characters, mean_confidence FROM ocr_pages ORDER BY page",
    );
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].contains("Real(9.0)") || rows[0].contains("Integer(9)"),
        "{rows:?}"
    );
}
