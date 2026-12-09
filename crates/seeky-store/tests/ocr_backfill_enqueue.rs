//! OCR backfill re-enqueue is idempotent (SPEC-0009-R31, SPEC-0007-R46): a
//! file that already has a pending semantic job in the active generation is
//! not a candidate, so a repeated capability transition or a restart rewrites
//! no pending row.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{BAND_OCR_BACKFILL, GenerationId, JobTrigger, Lane, NewJob, RelPath};
use seeky_store::{Store, WriteCommand};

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
                        mean_confidence, raster_sha256, text_sha256, characters, updated_at
                     ) VALUES (?1, ?2, 'eng', 'rev1', 1, NULL, X'01', X'02', 0, 0)",
                    rusqlite::params![file_id, page],
                )
                .unwrap();
        }
    }
    drop(connection);

    let found: Vec<String> = store
        .read()
        .unwrap()
        .ocr_reocr_candidates(Some(("eng", "rev1", 1)), ACTIVE)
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
