//! The OCR backfill repair step (SPEC-0007-R47): pending semantic
//! `CapabilityReady` jobs of OCR files are demoted to `OcrBackfill` at band 5,
//! and every other row is left as it was.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{BAND_OCR_BACKFILL, JobTrigger};
use seeky_store::Store;

/// The schema version just before the repair step (v7 -> v8). Rewinding a
/// newer store to it replays the repair and every later additive step.
const PREVIOUS: u32 = 7;

fn user_version(connection: &rusqlite::Connection) -> u32 {
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    u32::try_from(version).unwrap()
}

/// Every job row, in id order, as `rel_path|lane|state|trigger|priority|attempts|error`.
fn jobs(connection: &rusqlite::Connection) -> Vec<String> {
    let mut statement = connection
        .prepare(
            "SELECT rel_path, lane, generation_id, state, trigger, priority, attempts,
                    COALESCE(last_error_kind, '-')
             FROM jobs ORDER BY id",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(format!(
                "{}|{}|{}|{}|{}|{}|{}|{}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

/// One store with a root and three text files: `scan.pdf` has OCR
/// provenance, `image.pdf` was found image-only by the fast lane, and
/// `notes.txt` is plain text.
fn seeded(test_dir: &TestDir) -> String {
    let store = open(test_dir).unwrap();
    let root = test_dir.path().join("docs");
    std::fs::create_dir_all(&root).unwrap();
    let root_id = add_root(&store, &root).unwrap();
    for name in ["scan.pdf", "image.pdf", "notes.txt"] {
        write_file(&store, &root_id, &root.join(name), name, "some text").unwrap();
    }
    store.shutdown().unwrap();
    root_id
}

/// `(rel_path, lane, generation_id, state, trigger, priority, attempts,
/// last_error_kind)` of one inserted job.
type JobRow = (
    &'static str,
    &'static str,
    i64,
    &'static str,
    &'static str,
    i64,
    i64,
    Option<&'static str>,
);

/// The job rows the repair must sort: escalated OCR rows (demoted) next to
/// rows it must leave alone.
fn insert_jobs(connection: &rusqlite::Connection, root_id: &str) {
    let file_id: i64 = connection
        .query_row(
            "SELECT id FROM files WHERE rel_path = 'scan.pdf'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO ocr_files (file_id, engine_id, engine_revision,
                 preprocessing_version, outcome, pages_total, pages_ocred, updated_at)
             VALUES (?1, 'ocr', 'r1', 1, 'PartialOcred', 10, 4, 0)",
            [file_id],
        )
        .unwrap();
    let rows: &[JobRow] = &[
        // Escalated OCR rows: demoted.
        (
            "scan.pdf",
            "semantic",
            1,
            "pending",
            "CapabilityReady",
            3,
            0,
            None,
        ),
        (
            "image.pdf",
            "semantic",
            1,
            "pending",
            "CapabilityReady",
            3,
            2,
            Some("model_unavailable"),
        ),
        // The image-only marker on the fast lane: unchanged.
        (
            "image.pdf",
            "fast",
            0,
            "done",
            "BulkScan",
            4,
            1,
            Some("image_only"),
        ),
        // A model-failure retry of a plain text file: unchanged.
        (
            "notes.txt",
            "semantic",
            1,
            "pending",
            "CapabilityReady",
            3,
            1,
            Some("model_unavailable"),
        ),
        // An OCR file's semantic job that is not pending: unchanged.
        (
            "scan.pdf",
            "semantic",
            2,
            "done",
            "CapabilityReady",
            3,
            0,
            None,
        ),
        // An OCR file's pending semantic job with another trigger: unchanged.
        ("image.pdf", "semantic", 2, "pending", "Watcher", 1, 0, None),
        // An OCR file's fast-lane job: unchanged.
        (
            "scan.pdf",
            "fast",
            0,
            "pending",
            "CapabilityReady",
            3,
            0,
            None,
        ),
    ];
    for (rel_path, lane, generation, state, trigger, priority, attempts, error) in rows {
        connection
            .execute(
                "INSERT INTO jobs (root_id, rel_path, lane, generation_id, state, trigger,
                     priority, attempts, last_error_kind, enqueued_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
                rusqlite::params![
                    root_id, rel_path, lane, generation, state, trigger, priority, attempts, error
                ],
            )
            .unwrap();
    }
}

fn expected_after_repair() -> Vec<String> {
    let backfill = JobTrigger::OcrBackfill.as_str();
    let band = BAND_OCR_BACKFILL;
    vec![
        format!("scan.pdf|semantic|1|pending|{backfill}|{band}|0|-"),
        format!("image.pdf|semantic|1|pending|{backfill}|{band}|2|model_unavailable"),
        "image.pdf|fast|0|done|BulkScan|4|1|image_only".to_string(),
        "notes.txt|semantic|1|pending|CapabilityReady|3|1|model_unavailable".to_string(),
        "scan.pdf|semantic|2|done|CapabilityReady|3|0|-".to_string(),
        "image.pdf|semantic|2|pending|Watcher|1|0|-".to_string(),
        "scan.pdf|fast|0|pending|CapabilityReady|3|0|-".to_string(),
    ]
}

/// Reopen the store, letting it migrate, and close it again.
fn reopen(test_dir: &TestDir) {
    let store: Store = open(test_dir).unwrap();
    store.shutdown().unwrap();
}

// SPEC-0007-R47: the repair demotes exactly the escalated OCR rows (an OCR
// provenance row or an `image_only` fast-lane job) and keeps model-failure
// retries of other files, and every row that is not a pending semantic
// `CapabilityReady` job, as they were.
#[test]
fn migration_demotes_escalated_ocr_rows_and_keeps_model_retries() {
    let test_dir = TestDir::new().unwrap();
    let root_id = seeded(&test_dir);
    let connection = raw(&test_dir);
    insert_jobs(&connection, &root_id);
    connection
        .execute_batch(&format!("PRAGMA user_version = {PREVIOUS}"))
        .unwrap();
    drop(connection);

    reopen(&test_dir);
    let connection = raw(&test_dir);
    assert_eq!(
        user_version(&connection),
        seeky_store::LATEST_SCHEMA_VERSION
    );
    assert_eq!(jobs(&connection), expected_after_repair());
}

// SPEC-0007-R47: running the repair again changes nothing.
#[test]
fn ocr_backfill_repair_is_idempotent() {
    let test_dir = TestDir::new().unwrap();
    let root_id = seeded(&test_dir);
    let connection = raw(&test_dir);
    insert_jobs(&connection, &root_id);
    connection
        .execute_batch(&format!("PRAGMA user_version = {PREVIOUS}"))
        .unwrap();
    drop(connection);
    reopen(&test_dir);
    let first = jobs(&raw(&test_dir));

    // Rewind the version only, so the step runs a second time.
    raw(&test_dir)
        .execute_batch(&format!("PRAGMA user_version = {PREVIOUS}"))
        .unwrap();
    reopen(&test_dir);
    let connection = raw(&test_dir);
    assert_eq!(
        user_version(&connection),
        seeky_store::LATEST_SCHEMA_VERSION
    );
    assert_eq!(jobs(&connection), first);
    assert_eq!(first, expected_after_repair());
}

// SPEC-0007-R47 / SPEC-0006-R3: a store two steps behind upgrades through the
// query-index step and then the repair step, one transaction each.
#[test]
fn previous_schema_upgrades_through_the_ocr_backfill_step() {
    let test_dir = TestDir::new().unwrap();
    let root_id = seeded(&test_dir);
    let connection = raw(&test_dir);
    insert_jobs(&connection, &root_id);
    connection
        .execute_batch(&format!(
            "DROP INDEX idx_passages_text_hash;
             DROP INDEX idx_files_indexed_at;
             DROP INDEX idx_files_language;
             PRAGMA user_version = {};",
            PREVIOUS - 1
        ))
        .unwrap();
    drop(connection);

    reopen(&test_dir);
    let connection = raw(&test_dir);
    assert_eq!(
        user_version(&connection),
        seeky_store::LATEST_SCHEMA_VERSION
    );
    let indexes: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index'
             AND name IN ('idx_passages_text_hash', 'idx_files_indexed_at', 'idx_files_language')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexes, 3);
    assert_eq!(jobs(&connection), expected_after_repair());
}
