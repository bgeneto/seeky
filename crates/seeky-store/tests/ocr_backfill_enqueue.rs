//! OCR backfill re-enqueue is idempotent (SPEC-0009-R31, SPEC-0007-R46): a
//! file that already has a pending semantic job in the active generation is
//! not a candidate, so a repeated capability transition or a restart rewrites
//! no pending row.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    BAND_OCR_BACKFILL, FileSignature, GenerationId, JobTrigger, Lane, NewJob, RelPath,
};
use seeky_store::{OcrCommit, Store, WriteCommand};

const ACTIVE: GenerationId = GenerationId(7);
const OTHER: GenerationId = GenerationId(8);

/// A store with one root and the named files, each found image-only by the
/// fast lane (no OCR provenance), so each is an OCR candidate.
fn image_only_store(test_dir: &TestDir, names: &[&str]) -> (Store, String) {
    let store = open(test_dir).unwrap();
    let root = test_dir.path().join("docs");
    std::fs::create_dir_all(&root).unwrap();
    let root_id = add_root(&store, &root).unwrap();
    for name in names {
        write_file(&store, &root_id, &root.join(name), name, "x").unwrap();
    }
    let connection = raw(test_dir);
    for name in names {
        insert_job(
            &connection,
            &root_id,
            name,
            "fast",
            0,
            "done",
            Some("image_only"),
        );
    }
    (store, root_id)
}

fn insert_job(
    connection: &rusqlite::Connection,
    root_id: &str,
    rel_path: &str,
    lane: &str,
    generation: i64,
    state: &str,
    error: Option<&str>,
) {
    connection
        .execute(
            "INSERT INTO jobs (root_id, rel_path, lane, generation_id, state, trigger,
                 priority, attempts, last_error_kind, enqueued_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'BulkScan', 4, 0, ?6, 0)",
            rusqlite::params![root_id, rel_path, lane, generation, state, error],
        )
        .unwrap();
}

fn candidates(store: &Store) -> Vec<String> {
    store
        .read()
        .unwrap()
        .ocr_reocr_candidates(None, ACTIVE)
        .unwrap()
        .into_iter()
        .map(|(_, rel_path)| rel_path)
        .collect()
}

/// What the engine does on a capability transition: enqueue every candidate
/// as an `OcrBackfill` semantic job in the active generation.
fn reenqueue(store: &Store, now_ms: i64) -> usize {
    let found = store
        .read()
        .unwrap()
        .ocr_reocr_candidates(None, ACTIVE)
        .unwrap();
    let jobs: Vec<NewJob> = found
        .iter()
        .map(|(root_id, rel_path)| NewJob {
            root_id: root_id.clone(),
            rel_path: RelPath::from(rel_path.as_str()),
            lane: Lane::Semantic,
            trigger: JobTrigger::OcrBackfill,
            priority: BAND_OCR_BACKFILL,
            generation: ACTIVE,
            enqueued_at_ms: now_ms,
        })
        .collect();
    let count = jobs.len();
    if count > 0 {
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(jobs))
            .unwrap()
            .wait()
            .unwrap();
    }
    count
}

/// Every semantic job row with the columns a rewrite would touch.
fn semantic_rows(test_dir: &TestDir) -> Vec<String> {
    let connection = raw(test_dir);
    let mut statement = connection
        .prepare(
            "SELECT rel_path, generation_id, state, trigger, priority, attempts,
                    COALESCE(not_before, -1), enqueued_at, updated_seq
             FROM jobs WHERE lane = 'semantic' ORDER BY id",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(format!(
                "{}|{}|{}|{}|{}|{}|{}|{}|{}",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

// SPEC-0009-R31: a file with a pending semantic job in the active generation
// is skipped; one with no semantic row, a terminal row, or a pending row in
// another generation is still a candidate.
#[test]
fn reocr_candidates_skips_files_already_pending_in_active_generation() {
    let test_dir = TestDir::new().unwrap();
    let names = ["absent.pdf", "pending.pdf", "other.pdf", "done.pdf"];
    let (store, root_id) = image_only_store(&test_dir, &names);
    let connection = raw(&test_dir);
    insert_job(
        &connection,
        &root_id,
        "pending.pdf",
        "semantic",
        ACTIVE.0,
        "pending",
        None,
    );
    insert_job(
        &connection,
        &root_id,
        "other.pdf",
        "semantic",
        OTHER.0,
        "pending",
        None,
    );
    insert_job(
        &connection,
        &root_id,
        "done.pdf",
        "semantic",
        ACTIVE.0,
        "done",
        None,
    );
    drop(connection);

    assert_eq!(
        candidates(&store),
        vec![
            "absent.pdf".to_string(),
            "done.pdf".to_string(),
            "other.pdf".to_string()
        ]
    );
    store.shutdown().unwrap();
}

// SPEC-0009-R31 / SPEC-0007-R46: the first transition enqueues the candidates
// as `OcrBackfill`; a second transition (or a restart) finds no candidate and
// changes no row, not even its sequence or enqueue instant.
#[test]
fn repeated_capability_ready_rewrites_no_pending_row() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = image_only_store(&test_dir, &["new.pdf", "done.pdf"]);
    let connection = raw(&test_dir);
    insert_job(
        &connection,
        &root_id,
        "done.pdf",
        "semantic",
        ACTIVE.0,
        "done",
        None,
    );
    drop(connection);

    assert_eq!(reenqueue(&store, 100), 2);
    let first = semantic_rows(&test_dir);
    let backfill = JobTrigger::OcrBackfill.as_str();
    assert!(
        first.iter().all(|row| row.contains(&format!(
            "|{}|pending|{backfill}|{BAND_OCR_BACKFILL}|",
            ACTIVE.0
        ))),
        "both files are pending OCR backfill: {first:?}"
    );

    assert_eq!(reenqueue(&store, 200), 0, "no file is a candidate twice");
    assert_eq!(semantic_rows(&test_dir), first);
    store.shutdown().unwrap();
}

// Regression: a `partial_ocred` file whose pages were all already attempted
// (permanent per-page failure) must not be re-enqueued on every startup, while
// a `partial_ocred` file deferred by a pass budget (fewer `ocr_pages` rows than
// `pages_total`) must still be resumed.
#[test]
fn partial_ocred_only_reenqueues_when_unattempted_pages_remain() {
    let test_dir = TestDir::new().unwrap();
    let names = ["deferred.pdf", "permanent-partial.pdf"];
    let (store, root_id) = image_only_store(&test_dir, &names);
    let connection = raw(&test_dir);

    for (name, attempted_pages) in [("deferred.pdf", 1_i64), ("permanent-partial.pdf", 2_i64)] {
        let file_id: i64 = connection
            .query_row(
                "SELECT id FROM files WHERE root_id = ?1 AND rel_path = ?2",
                rusqlite::params![&root_id, name],
                |row| row.get(0),
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO ocr_files (
                    file_id, engine_id, engine_revision, preprocessing_version,
                    outcome, pages_total, pages_ocred, updated_at
                 ) VALUES (?1, 'eng', 'rev1', 1, 'partial_ocred', 2, 1, 0)",
                rusqlite::params![file_id],
            )
            .unwrap();
        for page in 1..=attempted_pages {
            connection
                .execute(
                    "INSERT INTO ocr_pages (
                        file_id, page, engine_id, engine_revision, preprocessing_version,
                        mean_confidence, raster_sha256, text_sha256, characters, updated_at,
                        source_size, source_modified_ns
                     ) SELECT id, ?2, 'eng', 'rev1', 1, NULL, X'01', X'02', 0, 0,
                              size, modified_ns FROM files WHERE id = ?1",
                    rusqlite::params![file_id, page],
                )
                .unwrap();
        }
    }
    drop(connection);

    let found: Vec<String> = store
        .read()
        .unwrap()
        .ocr_reocr_candidates(Some(1), ACTIVE)
        .unwrap()
        .into_iter()
        .map(|(_, rel_path)| rel_path)
        .collect();
    assert_eq!(
        found,
        vec!["deferred.pdf".to_string()],
        "only the budget-deferred partial_ocred file has unattempted pages left"
    );
    store.shutdown().unwrap();
}

// SPEC-0007-R62: a recipe sweep is as weak as OCR backfill. Onto a pending
// row it changes nothing; a finished row is re-armed with the upgrade trigger.
#[test]
fn extractor_upgrade_leaves_pending_rows_and_rearms_done_rows() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = image_only_store(&test_dir, &["done.docx"]);
    let connection = raw(&test_dir);
    insert_job(
        &connection,
        &root_id,
        "pending.docx",
        "fast",
        0,
        "pending",
        None,
    );
    connection
        .execute(
            "UPDATE jobs SET attempts = 2, not_before = 99 WHERE rel_path = 'pending.docx'",
            [],
        )
        .unwrap();
    let job = |rel_path: &str| NewJob {
        root_id: root_id.clone(),
        rel_path: RelPath(rel_path.into()),
        lane: Lane::Fast,
        generation: GenerationId(0),
        priority: BAND_OCR_BACKFILL,
        trigger: JobTrigger::ExtractorUpgrade,
        enqueued_at_ms: 5,
    };
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![
            job("pending.docx"),
            job("done.docx"),
        ]))
        .unwrap()
        .wait()
        .unwrap();
    let row = |rel_path: &str| -> (String, String, i64, i64) {
        connection
            .query_row(
                "SELECT state, trigger, priority, attempts FROM jobs
                  WHERE root_id = ?1 AND rel_path = ?2 AND lane = 'fast'",
                rusqlite::params![root_id, rel_path],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap()
    };
    assert_eq!(
        row("pending.docx"),
        ("pending".to_string(), "BulkScan".to_string(), 4, 2),
        "the pending row is untouched"
    );
    let (state, trigger, priority, _) = row("done.docx");
    assert_eq!(
        (state.as_str(), trigger.as_str(), priority),
        ("pending", "ExtractorUpgrade", i64::from(BAND_OCR_BACKFILL))
    );
}

/// One stored page of the scans of the next test.
#[derive(Clone, Copy)]
struct Page {
    engine: &'static str,
    /// What the size and the second of the file have beyond those of the page;
    /// `None`: the page does not say which version it was read from.
    version: Option<(i64, i64)>,
    failed: bool,
    /// Seconds after the last reading of the file at which the page was read.
    read_after: i64,
}

const GOOD: Page = Page {
    engine: "eng",
    version: Some((0, 0)),
    failed: false,
    read_after: 5,
};

fn insert_scan(connection: &rusqlite::Connection, name: &str, page: Page) {
    connection
        .execute(
            "INSERT INTO ocr_files (
                file_id, engine_id, engine_revision, preprocessing_version,
                outcome, pages_total, pages_ocred, updated_at
             ) SELECT id, 'eng', 'rev1', 1, 'ocred', 1, 1, 0 FROM files WHERE rel_path = ?1",
            rusqlite::params![name],
        )
        .unwrap();
    let (size, seconds) = page.version.unzip();
    let text_sha256 = if page.failed { [0_u8; 32] } else { [2_u8; 32] };
    let nanos = seconds.map(|seconds| seconds * 1_000_000_000 + 1);
    connection
        .execute(
            "INSERT INTO ocr_pages (
                file_id, page, engine_id, engine_revision, preprocessing_version,
                mean_confidence, raster_sha256, text_sha256, characters, updated_at,
                source_size, source_modified_ns
             ) SELECT id, 1, ?2, 'rev1', 1, NULL, X'01', ?3, 0, indexed_at + ?4,
                      size + ?5, modified_ns + ?6 FROM files WHERE rel_path = ?1",
            rusqlite::params![name, page.engine, text_sha256, page.read_after, size, nanos],
        )
        .unwrap();
}

fn found(store: &Store) -> Vec<String> {
    found_with(store, 1)
}

fn found_with(store: &Store, preprocessing: u32) -> Vec<String> {
    store
        .read()
        .unwrap()
        .ocr_reocr_candidates(Some(preprocessing), ACTIVE)
        .unwrap()
        .into_iter()
        .map(|(_, rel_path)| rel_path)
        .collect()
}

/// What a pass does with the only page of a scan whose picture is as it was: the
/// page keeps its text and takes the version of the file.
fn compare(store: &Store, connection: &rusqlite::Connection, name: &str) {
    let (file_id, version) = connection
        .query_row(
            "SELECT id, size, modified_ns FROM files WHERE rel_path = ?1",
            [name],
            |row| {
                let version = FileSignature {
                    size: row.get(1)?,
                    modified_ns: row.get(2)?,
                };
                Ok((row.get::<_, i64>(0)?, version))
            },
        )
        .unwrap();
    let commit = OcrCommit {
        file_id,
        engine_id: "eng".to_string(),
        engine_revision: "rev1".to_string(),
        preprocessing_version: 1,
        outcome: "ocred".to_string(),
        pages_total: 1,
        pages_ocred: 1,
        version,
        pages: Vec::new(),
        confirmed_pages: vec![1],
        expected_row: Some(version),
        passages: Vec::new(),
        replaced_pages: Vec::new(),
        doc_context: None,
    };
    store
        .writer()
        .submit(WriteCommand::CommitOcr(commit))
        .unwrap()
        .wait()
        .unwrap();
}

// SPEC-0009-R41 (F65) with R40: a scan is searched for when a page of it was
// read from another version of the file, or from a version that is not known and
// that may be another one, not when another engine read it (R20). Once compared,
// it is not found again.
#[test]
fn pages_of_an_unknown_version_are_compared_once() {
    let unknown = Page {
        version: None,
        ..GOOD
    };
    let other_size = Page {
        version: Some((1, 0)),
        ..GOOD
    };
    let cases = [
        ("good.pdf", GOOD, false),
        (
            "failed.pdf",
            Page {
                failed: true,
                ..unknown
            },
            true,
        ),
        (
            "same-second.pdf",
            Page {
                read_after: 0,
                ..unknown
            },
            true,
        ),
        (
            "read-before.pdf",
            Page {
                read_after: -5,
                ..unknown
            },
            true,
        ),
        ("read-after.pdf", unknown, false),
        ("other-size.pdf", other_size, true),
        (
            "other-time.pdf",
            Page {
                version: Some((0, 1)),
                ..GOOD
            },
            true,
        ),
        (
            "other-engine.pdf",
            Page {
                engine: "old",
                ..GOOD
            },
            false,
        ),
        ("empty.pdf", other_size, true),
        ("renamed.pdf", other_size, true),
        ("damaged.pdf", other_size, false),
    ];
    let test_dir = TestDir::new().unwrap();
    let names: Vec<&str> = cases.iter().map(|(name, ..)| *name).collect();
    let (store, _) = image_only_store(&test_dir, &names);
    let connection = raw(&test_dir);
    for (name, page, _) in cases {
        insert_scan(&connection, name, page);
    }
    // Which reading a file had: without a text, none at all, or a failed one.
    connection
        .execute_batch(
            "UPDATE jobs SET last_error_kind = 'empty' WHERE rel_path = 'empty.pdf';
             DELETE FROM jobs WHERE rel_path = 'renamed.pdf';
             UPDATE jobs SET last_error_kind = 'damaged' WHERE rel_path = 'damaged.pdf';",
        )
        .unwrap();

    let mut expected: Vec<String> = cases
        .iter()
        .filter(|(.., wanted)| *wanted)
        .map(|(name, ..)| (*name).to_string())
        .collect();
    expected.sort();
    assert_eq!(found(&store), expected);

    for name in &expected {
        compare(&store, &connection, name);
    }
    assert_eq!(found(&store), Vec::<String>::new());
    store.shutdown().unwrap();
}

// SPEC-0006-R80: before schema 16 no page has a version, and the search for
// files that need OCR waits.
#[test]
fn the_search_for_files_waits_for_schema_16() {
    let test_dir = TestDir::new().unwrap();
    let (store, _) = image_only_store(&test_dir, &["scan.pdf"]);
    assert_eq!(candidates(&store), vec!["scan.pdf".to_string()]);
    raw(&test_dir)
        .execute_batch(
            "ALTER TABLE ocr_pages DROP COLUMN source_size;
             ALTER TABLE ocr_pages DROP COLUMN source_modified_ns;
             PRAGMA user_version = 15;",
        )
        .unwrap();
    assert_eq!(candidates(&store), Vec::<String>::new());
    store.shutdown().unwrap();
}

// SPEC-0009-R40 (F121): a changed scan whose last reading ended without a word about
// pictures, as after a rename, is searched for. One whose reading waits or failed, or
// which has text of its own, is not.
#[test]
fn a_changed_scan_whose_reading_ended_done_is_searched_for() {
    let names = [
        "renamed.pdf",
        "waiting.pdf",
        "damaged.pdf",
        "typed.pdf",
        "back.pdf",
    ];
    let test_dir = TestDir::new().unwrap();
    let (store, _) = image_only_store(&test_dir, &names);
    let connection = raw(&test_dir);
    let changed = Page {
        version: Some((1, 0)),
        ..GOOD
    };
    for name in names {
        insert_scan(&connection, name, changed);
    }
    connection
        .execute_batch(
            "DELETE FROM passages WHERE file_id IN
                 (SELECT id FROM files WHERE rel_path <> 'typed.pdf');
             UPDATE jobs SET last_error_kind = NULL;
             UPDATE jobs SET state = 'pending' WHERE rel_path = 'waiting.pdf';
             UPDATE jobs SET state = 'failed', last_error_kind = 'damaged'
              WHERE rel_path = 'damaged.pdf';
             UPDATE jobs SET state = 'skipped', last_error_kind = 'vanished'
              WHERE rel_path = 'back.pdf';",
        )
        .unwrap();

    // The name of the last one was away for a while.
    assert_eq!(found(&store), ["back.pdf", "renamed.pdf"]);
}

/// Scans that an engine that is no longer there has read, with the outcomes
/// that a pass leaves. `unfinished` are the ones that wait for a page or for an
/// engine whatever read them.
fn read_by_the_old_model(test_dir: &TestDir) -> (Store, Vec<String>) {
    // Name, outcome, pages of the file, stored pages, one of them failed.
    let finished: [(&str, &str, i64, i64, bool); 4] = [
        ("read.pdf", "ocred", 2, 2, false),
        ("one-page-failed.pdf", "partial_ocred", 2, 2, true),
        ("all-pages-failed.pdf", "failed", 1, 1, true),
        ("not-opened.pdf", "failed", 0, 0, false),
    ];
    let unfinished: [(&str, &str, i64, i64, bool); 3] = [
        ("pages-left.pdf", "partial_ocred", 2, 1, false),
        ("waits-image-only.pdf", "image_only", 1, 0, false),
        ("waits-unavailable.pdf", "unavailable", 1, 0, false),
    ];
    let all: Vec<_> = finished.iter().chain(&unfinished).copied().collect();
    let names: Vec<&str> = all.iter().map(|(name, ..)| *name).collect();
    let (store, _) = image_only_store(test_dir, &names);
    let connection = raw(test_dir);
    for (name, outcome, total, stored, failed) in all {
        connection
            .execute(
                "INSERT INTO ocr_files (
                    file_id, engine_id, engine_revision, preprocessing_version,
                    outcome, pages_total, pages_ocred, updated_at
                 ) SELECT id, 'old-engine', 'old-revision', 1, ?2, ?3, ?4, 0
                     FROM files WHERE rel_path = ?1",
                rusqlite::params![name, outcome, total, stored],
            )
            .unwrap();
        for page in 1..=stored {
            let text_sha256 = if failed && page == stored {
                [0_u8; 32]
            } else {
                [2_u8; 32]
            };
            connection
                .execute(
                    "INSERT INTO ocr_pages (
                        file_id, page, engine_id, engine_revision, preprocessing_version,
                        mean_confidence, raster_sha256, text_sha256, characters, updated_at,
                        source_size, source_modified_ns
                     ) SELECT id, ?2, 'old-engine', 'old-revision', 1, NULL, X'01', ?3, 0, 0,
                              size, modified_ns FROM files WHERE rel_path = ?1",
                    rusqlite::params![name, page, text_sha256],
                )
                .unwrap();
        }
    }
    let mut unfinished: Vec<String> = unfinished
        .iter()
        .map(|(name, ..)| (*name).to_string())
        .collect();
    unfinished.sort();
    (store, unfinished)
}

// SPEC-0009-R20, R31: the engine that read a file decides nothing. Only a file
// that would wait with any engine is searched for.
#[test]
fn another_ocr_model_queues_no_file() {
    let test_dir = TestDir::new().unwrap();
    let (store, unfinished) = read_by_the_old_model(&test_dir);
    assert_eq!(found(&store), unfinished);
    // Without an engine there is no preprocessing version to compare with.
    assert_eq!(candidates(&store), unfinished);
    store.shutdown().unwrap();
}

// SPEC-0009-R20: another preprocessing version reads everything again, and it is
// enough that one page is of another one.
#[test]
fn another_preprocessing_version_queues_the_file() {
    let test_dir = TestDir::new().unwrap();
    let (store, _) = read_by_the_old_model(&test_dir);
    assert_eq!(found_with(&store, 2).len(), 7, "every file of the index");

    let before = found(&store);
    raw(&test_dir)
        .execute(
            "UPDATE ocr_pages SET preprocessing_version = 2
              WHERE page = 1 AND file_id = (SELECT id FROM files WHERE rel_path = 'read.pdf')",
            [],
        )
        .unwrap();
    let mut expected = before;
    expected.push("read.pdf".to_string());
    expected.sort();
    assert_eq!(found(&store), expected);
    store.shutdown().unwrap();
}
