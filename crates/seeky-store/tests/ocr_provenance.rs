//! The OCR provenance tables' migration step (SPEC-0009-R19, R21; SPEC-0006
//! §4.2's OCR step, which this build realizes as `user_version` 5).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use rusqlite::OptionalExtension;
use seeky_core::{
    Coverage, FileId, FileSignature, GenerationId, JobErrorKind, JobId, JobOutcome, JobTrigger,
    Lane, NewJob, PartialReason, RelPath,
};
use seeky_store::{
    OcrCommit, OcrPageRecord, OcrPassageRecord, Store, StoreConfig, StoreError, VolumeDiskSpace,
    WriteCommand,
};

/// Every row of one table, in a stable order, as one comparable string.
fn dump(connection: &rusqlite::Connection, query: &str) -> Vec<String> {
    let mut statement = connection.prepare(query).unwrap();
    let columns = statement.column_count();
    let rows = statement
        .query_map([], |row| {
            let mut parts = Vec::with_capacity(columns);
            for index in 0..columns {
                let value: rusqlite::types::Value = row.get(index)?;
                let value = match value {
                    rusqlite::types::Value::Blob(bytes) => {
                        zstd::bulk::decompress(&bytes, 8 * 1024 * 1024)
                            .ok()
                            .and_then(|decoded| String::from_utf8(decoded).ok())
                            .map_or_else(
                                || rusqlite::types::Value::Blob(bytes),
                                rusqlite::types::Value::Text,
                            )
                    }
                    other => other,
                };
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

// SPEC-0009-R21 / SPEC-0006 §4.2: schema v11 carries the two OCR tables and a
// reopen rewrites no existing row.
#[test]
fn ocr_step_adds_tables_and_leaves_existing_rows_unchanged() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    assert_eq!(
        user_version(&connection),
        seeky_store::LATEST_SCHEMA_VERSION
    );
    let before_tables = table_names(&connection);
    assert!(before_tables.contains(&"ocr_files".to_string()));
    assert!(before_tables.contains(&"ocr_pages".to_string()));
    let before = [
        dump(
            &connection,
            "SELECT id, doc_id, rel_path, size FROM files ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, file_id, ordinal, text_zstd, source FROM passages ORDER BY id",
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

    let store = open(&test_dir).unwrap();
    store.shutdown().unwrap();
    let connection = raw(&test_dir);
    let after_tables = table_names(&connection);
    assert_eq!(after_tables, before_tables);
    let after = [
        dump(
            &connection,
            "SELECT id, doc_id, rel_path, size FROM files ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, file_id, ordinal, text_zstd, source FROM passages ORDER BY id",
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
    assert_eq!(after, before, "reopening rewrites no existing row");
    // The tables carry exactly the columns SPEC-0009 §4.3 names, and the two of
    // SPEC-0006-R80.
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
            "source_size",
            "source_modified_ns",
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
fn v5_binary_refuses_a_v6_store() {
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

/// One OCR page row for the tests below.
fn page_record(page: u32, characters: u32, raster: u8) -> OcrPageRecord {
    OcrPageRecord {
        page,
        mean_confidence: Some(0.9),
        raster_sha256: [raster; 32],
        text_sha256: [raster.wrapping_add(1); 32],
        characters,
    }
}

fn ocr_commit(
    file_id: i64,
    pages: Vec<OcrPageRecord>,
    passages: Vec<OcrPassageRecord>,
) -> OcrCommit {
    OcrCommit {
        file_id,
        engine_id: "ocr/ppocrv6-tiny".to_string(),
        engine_revision: "2ba1506".to_string(),
        preprocessing_version: 1,
        outcome: "ocred".to_string(),
        pages_total: u32::try_from(pages.len()).unwrap_or(u32::MAX),
        pages_ocred: u32::try_from(passages.len()).unwrap_or(u32::MAX),
        pages,
        passages,
        version: FileSignature {
            size: 0,
            modified_ns: 0,
        },
        confirmed_pages: Vec::new(),
        expected_row: None,
        replaced_pages: Vec::new(),
        doc_context: None,
    }
}

fn commit_ocr(store: &seeky_store::Store, commit: OcrCommit) {
    store
        .writer()
        .submit(seeky_store::WriteCommand::CommitOcr(commit))
        .unwrap()
        .wait()
        .unwrap();
}

/// The id of the seeded file.
fn seeded_file_id(test_dir: &TestDir) -> i64 {
    let connection = raw(test_dir);
    connection
        .query_row("SELECT id FROM files ORDER BY id LIMIT 1", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap()
}

// SPEC-0009-R19, R21: an OCR result becomes `source = 'ocr'` passages plus
// per-page and per-file provenance, beside the text layer, not over it.
#[test]
fn ocr_persistence_writes_source_ocr_passages_and_provenance() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    commit_ocr(
        &store,
        ocr_commit(
            file_id,
            vec![page_record(1, 16, 1), page_record(2, 17, 2)],
            vec![
                OcrPassageRecord {
                    page: 1,
                    text: "page one transcribed".to_string(),
                },
                OcrPassageRecord {
                    page: 2,
                    text: "page two transcribed".to_string(),
                },
            ],
        ),
    );

    let connection = raw(&test_dir);
    assert_eq!(
        dump(
            &connection,
            "SELECT source, page, text_zstd FROM passages ORDER BY source, ordinal"
        ),
        vec![
            "Text(\"extracted\")|Null|Text(\"first line\")".to_string(),
            "Text(\"extracted\")|Null|Text(\"second line\")".to_string(),
            "Text(\"ocr\")|Integer(1)|Text(\"page one transcribed\")".to_string(),
            "Text(\"ocr\")|Integer(2)|Text(\"page two transcribed\")".to_string(),
        ]
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT engine_id, engine_revision, preprocessing_version, outcome,
                    pages_total, pages_ocred FROM ocr_files"
        ),
        vec![
            "Text(\"ocr/ppocrv6-tiny\")|Text(\"2ba1506\")|Integer(1)|Text(\"ocred\")|Integer(2)|Integer(2)"
                .to_string()
        ]
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT page, characters, mean_confidence, length(raster_sha256),
                    length(text_sha256) FROM ocr_pages ORDER BY page"
        ),
        vec![
            "Integer(1)|Integer(16)|Real(0.8999999761581421)|Integer(32)|Integer(32)".to_string(),
            "Integer(2)|Integer(17)|Real(0.8999999761581421)|Integer(32)|Integer(32)".to_string(),
        ]
    );
    // The provenance read path returns the same page text the store holds.
    let snapshot = store.read().unwrap();
    let (file, pages) = snapshot
        .ocr_provenance(seeky_core::FileId(file_id))
        .unwrap();
    let file = file.expect("a file row");
    assert_eq!(file.engine_id, "ocr/ppocrv6-tiny");
    assert_eq!(file.outcome, "ocred");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1].page, 2);
    assert_eq!(
        pages[1].stored_text.as_deref(),
        Some("page two transcribed"),
        "the read joins the page's OCR passage text"
    );
}

// ADR-0058 decisions 7 and 9, SPEC-0008-R26/R29: OCR is the extraction path
// for an image-only file, so a completed OCR pass makes its coverage complete
// and removes it from the truncated count. A legacy `hard_skip` row left by an
// older build reads the same way, without rewriting the database.
#[test]
fn ocr_completion_makes_coverage_complete_and_repairs_a_stale_row() {
    let test_dir = TestDir::new().unwrap();
    let store = open(&test_dir).unwrap();
    let corpus = test_dir.path().join("docs");
    std::fs::create_dir_all(&corpus).unwrap();
    let root_id = add_root(&store, &corpus).unwrap();
    let path = corpus.join("scanned.pdf");
    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file: file_record(&root_id, &path, "scanned", ""),
            passages: Vec::new(),
            coverage: Coverage::partial(PartialReason::HardSkip),
            pending_job: None,
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let file_id = seeded_file_id(&test_dir);

    commit_ocr(
        &store,
        ocr_commit(
            file_id,
            vec![page_record(1, 16, 1), page_record(2, 17, 2)],
            vec![
                OcrPassageRecord {
                    page: 1,
                    text: "page one transcribed".to_string(),
                },
                OcrPassageRecord {
                    page: 2,
                    text: "page two transcribed".to_string(),
                },
            ],
        ),
    );

    let coverage = store
        .read()
        .unwrap()
        .file_coverage(FileId(file_id))
        .unwrap()
        .expect("a coverage row");
    assert!(coverage.complete, "OCR completed the source");
    assert_eq!(coverage.reason, None);
    assert_eq!(coverage.chars_indexed, 33);
    assert_eq!(coverage.chars_total, Some(33));
    assert_eq!(coverage.pages_indexed, 2);
    assert_eq!(coverage.pages_total, Some(2));
    let text = store
        .read()
        .unwrap()
        .coverage()
        .unwrap()
        .into_iter()
        .find(|entry| entry.channel.0 == "text")
        .expect("text coverage");
    assert_eq!(text.files_truncated, 0, "the OCR'd file is not partial");
    assert_eq!(text.files_skipped, 0, "it has searchable content");
    assert_eq!(text.files_total, 1);

    // Simulate the row an older build left behind: the OCR outcome is the
    // authority, so both the document projection and the health counts agree.
    raw(&test_dir)
        .execute(
            "UPDATE file_coverage
                SET complete = 0, reason = 'hard_skip', chars_indexed = 0,
                    chars_total = NULL, pages_indexed = 0, pages_total = NULL
              WHERE file_id = ?1",
            [file_id],
        )
        .unwrap();
    let stale = store
        .read()
        .unwrap()
        .file_coverage(FileId(file_id))
        .unwrap()
        .expect("a coverage row");
    assert!(
        stale.complete,
        "a legacy hard-skip row reads as OCR-complete"
    );
    assert_eq!(stale.reason, None);
    let store = common::recount(&test_dir, store).unwrap();
    let text = store
        .read()
        .unwrap()
        .coverage()
        .unwrap()
        .into_iter()
        .find(|entry| entry.channel.0 == "text")
        .expect("text coverage");
    assert_eq!(text.files_truncated, 0);
    assert_eq!(text.files_skipped, 0);
}

// SPEC-0009-R21: the OCR write leaves every pre-existing file, passage,
// generation, channel, and index-instance row exactly as it was.
#[test]
fn ocr_persistence_leaves_existing_rows_unchanged() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    let connection = raw(&test_dir);
    let before = (
        dump(
            &connection,
            "SELECT id, doc_id, rel_path, size FROM files ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, file_id, ordinal, text_zstd, source FROM passages ORDER BY id",
        ),
        dump(&connection, "SELECT id, state FROM generations ORDER BY id"),
        dump(
            &connection,
            "SELECT id, modalities FROM channels ORDER BY id",
        ),
        dump(
            &connection,
            "SELECT id, kind, location FROM index_instances ORDER BY id",
        ),
    );
    drop(connection);

    commit_ocr(
        &store,
        ocr_commit(
            file_id,
            vec![page_record(1, 5, 3)],
            vec![OcrPassageRecord {
                page: 1,
                text: "scanned".to_string(),
            }],
        ),
    );

    let connection = raw(&test_dir);
    assert_eq!(
        dump(
            &connection,
            "SELECT id, doc_id, rel_path, size FROM files ORDER BY id"
        ),
        before.0,
        "the file row is untouched"
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT id, file_id, ordinal, text_zstd, source FROM passages
             WHERE source = 'extracted' ORDER BY id"
        ),
        before.1,
        "the text layer keeps every passage, text, and ordinal"
    );
    assert_eq!(
        dump(&connection, "SELECT id, state FROM generations ORDER BY id"),
        before.2,
        "no generation appears"
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT id, modalities FROM channels ORDER BY id"
        ),
        before.3,
        "no channel appears"
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT id, kind, location FROM index_instances ORDER BY id"
        ),
        before.4,
        "no index instance appears"
    );
}

// SPEC-0009-R20: re-OCRing a changed page replaces that page's text and
// provenance and leaves the unchanged page's alone.
#[test]
fn ocr_commit_replaces_changed_pages_only() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    commit_ocr(
        &store,
        ocr_commit(
            file_id,
            vec![page_record(1, 16, 1), page_record(2, 16, 2)],
            vec![
                OcrPassageRecord {
                    page: 1,
                    text: "page one first pass".to_string(),
                },
                OcrPassageRecord {
                    page: 2,
                    text: "page two first pass".to_string(),
                },
            ],
        ),
    );
    let mut second = ocr_commit(
        file_id,
        vec![page_record(2, 17, 9)],
        vec![OcrPassageRecord {
            page: 2,
            text: "page two second pass".to_string(),
        }],
    );
    second.replaced_pages = vec![2];
    commit_ocr(&store, second);

    let connection = raw(&test_dir);
    assert_eq!(
        dump(
            &connection,
            "SELECT page, text_zstd FROM passages WHERE source = 'ocr' ORDER BY page"
        ),
        vec![
            "Integer(1)|Text(\"page one first pass\")".to_string(),
            "Integer(2)|Text(\"page two second pass\")".to_string(),
        ],
        "the changed page is replaced, the unchanged one is kept"
    );
    assert_eq!(
        dump(
            &connection,
            "SELECT page, characters FROM ocr_pages ORDER BY page"
        ),
        vec![
            "Integer(1)|Integer(16)".to_string(),
            "Integer(2)|Integer(17)".to_string(),
        ]
    );
    assert_eq!(
        dump(&connection, "SELECT COUNT(*) FROM ocr_files"),
        vec!["Integer(1)".to_string()],
        "one file row, replaced in place"
    );
}

// SPEC-0007-R52: a rename keeps the file row, so its OCR provenance and its
// OCR passages stay; nothing has to be OCR'd again.
#[test]
fn renamed_ocr_file_keeps_ocr_rows() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    commit_ocr(
        &store,
        ocr_commit(
            file_id,
            vec![page_record(1, 16, 1)],
            vec![OcrPassageRecord {
                page: 1,
                text: "page one transcribed".to_string(),
            }],
        ),
    );
    let before = {
        let connection = raw(&test_dir);
        (
            dump(&connection, "SELECT * FROM ocr_files"),
            dump(&connection, "SELECT * FROM ocr_pages ORDER BY page"),
            dump(
                &connection,
                "SELECT source, page, text_zstd FROM passages ORDER BY source, ordinal",
            ),
        )
    };

    let new_path = test_dir
        .path()
        .join("docs")
        .join("scans")
        .join("renamed.txt");
    store
        .writer()
        .submit(WriteCommand::RenameFile {
            id: FileId(file_id),
            rel_path: "scans/renamed.txt".to_string(),
            path: new_path.to_string_lossy().to_string(),
        })
        .unwrap()
        .wait()
        .unwrap();

    let connection = raw(&test_dir);
    let after = (
        dump(&connection, "SELECT * FROM ocr_files"),
        dump(&connection, "SELECT * FROM ocr_pages ORDER BY page"),
        dump(
            &connection,
            "SELECT source, page, text_zstd FROM passages ORDER BY source, ordinal",
        ),
    );
    assert_eq!(after, before, "OCR rows and passages are untouched");
    let rel_path: String = connection
        .query_row(
            "SELECT rel_path FROM files WHERE id = ?1",
            [file_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rel_path, "scans/renamed.txt");
    let (file, pages) = store
        .read()
        .unwrap()
        .ocr_provenance(FileId(file_id))
        .unwrap();
    assert!(file.is_some());
    assert_eq!(pages.len(), 1);
}

// SPEC-0006-R56 / ADR-0081: CommitOcr persists files.doc_context and indexes it
// into FTS5 on passage ordinal 0 while leaving passages.text_zstd verbatim.
#[test]
fn ocr_commit_populates_doc_context_and_fts_without_mutating_passage_text() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    // Remove the seeded extracted passage so the first OCR passage becomes ordinal 0.
    let conn = raw(&test_dir);
    conn.execute("DELETE FROM passages WHERE file_id = ?1", [file_id])
        .unwrap();
    drop(conn);

    let mut commit = ocr_commit(
        file_id,
        vec![page_record(1, 32, 1)],
        vec![OcrPassageRecord {
            page: 1,
            text: "DANFE ENERGIA REF 10/2026".to_string(),
        }],
    );
    commit.doc_context = Some("2026-10 outubro october 2026".to_string());
    commit_ocr(&store, commit);

    use seeky_core::Hydration;
    let snapshot = store.read().unwrap();
    assert_eq!(
        snapshot
            .file_doc_context(FileId(file_id))
            .unwrap()
            .as_deref(),
        Some("2026-10 outubro october 2026")
    );
    let lexical = snapshot
        .lexical()
        .unwrap()
        .unwrap()
        .search(
            &seeky_core::LexicalQuery::of_words("outubro", seeky_core::WordStart::Never),
            seeky_core::UnitFilter::All,
            10,
        )
        .unwrap()
        .passages;
    assert!(
        !lexical.is_empty(),
        "FTS5 on ordinal 0 must match bilingual doc_context term 'outubro'"
    );
    let hydrated = snapshot.hydrate(&[lexical[0].unit]).unwrap();
    assert_eq!(
        hydrated[0].text, "DANFE ENERGIA REF 10/2026",
        "passages.text_zstd must stay verbatim without doc_context"
    );
    assert_eq!(
        hydrated[0].doc_context.as_deref(),
        Some("2026-10 outubro october 2026")
    );
}

// SPEC-0006-R56 / ADR-0081: mixed text+OCR file merges new OCR doc_context
// entries without duplicating existing ones and refreshes ordinal 0 FTS5.
#[test]
fn ocr_commit_merges_doc_context_on_mixed_text_and_ocr_file() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    let conn = raw(&test_dir);
    conn.execute(
        "UPDATE files SET doc_context = ?2 WHERE id = ?1",
        rusqlite::params![file_id, "2026-09 setembro september 2026"],
    )
    .unwrap();
    drop(conn);

    let mut commit = ocr_commit(
        file_id,
        vec![page_record(2, 24, 2)],
        vec![OcrPassageRecord {
            page: 2,
            text: "ANEXO FATURA 10/2026".to_string(),
        }],
    );
    commit.doc_context =
        Some("2026-09 setembro september 2026 ; 2026-10 outubro october 2026".to_string());
    commit_ocr(&store, commit);

    let snapshot = store.read().unwrap();
    assert_eq!(
        snapshot
            .file_doc_context(FileId(file_id))
            .unwrap()
            .as_deref(),
        Some("2026-09 setembro september 2026 ; 2026-10 outubro october 2026")
    );
    let lexical = snapshot
        .lexical()
        .unwrap()
        .unwrap()
        .search(
            &seeky_core::LexicalQuery::of_words("outubro", seeky_core::WordStart::Never),
            seeky_core::UnitFilter::All,
            10,
        )
        .unwrap()
        .passages;
    assert!(
        !lexical.is_empty(),
        "existing ordinal 0 FTS5 row must be refreshed with merged doc_context"
    );
}

// SPEC-0006-R56 / ADR-0081: existing OCR files with NULL doc_context backfill
// once without re-OCR and refresh ordinal-0 FTS5.
#[test]
fn existing_ocr_files_backfill_doc_context_once_without_reocr() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    let file_id = seeded_file_id(&test_dir);
    let conn = raw(&test_dir);
    conn.execute("DELETE FROM passages WHERE file_id = ?1", [file_id])
        .unwrap();
    drop(conn);

    // Commit an OCR passage without doc_context (simulating pre-ADR-0081 DB).
    commit_ocr(
        &store,
        ocr_commit(
            file_id,
            vec![page_record(1, 30, 1)],
            vec![OcrPassageRecord {
                page: 1,
                text: "CONTA ENERGIA 10/2026".to_string(),
            }],
        ),
    );
    assert!(
        store
            .read()
            .unwrap()
            .ocr_doc_context_backfill_needed()
            .unwrap()
    );

    let written = store
        .repair_ocr_doc_context(
            || false,
            |pages| {
                assert_eq!(pages[0].text, "CONTA ENERGIA 10/2026");
                Some("2026-10 outubro october 2026".to_string())
            },
        )
        .unwrap();
    assert_eq!(written, 1);

    let snapshot = store.read().unwrap();
    assert!(!snapshot.ocr_doc_context_backfill_needed().unwrap());
    assert_eq!(
        snapshot
            .file_doc_context(FileId(file_id))
            .unwrap()
            .as_deref(),
        Some("2026-10 outubro october 2026")
    );
    let lexical = snapshot
        .lexical()
        .unwrap()
        .unwrap()
        .search(
            &seeky_core::LexicalQuery::of_words("outubro", seeky_core::WordStart::Never),
            seeky_core::UnitFilter::All,
            10,
        )
        .unwrap()
        .passages;
    assert!(
        !lexical.is_empty(),
        "backfilled OCR doc_context must be searchable via FTS5"
    );
}

// SPEC-0006-R56 / ADR-0081: once marked complete, backfill is a no-op across reopens.
#[test]
fn ocr_doc_context_backfill_is_idempotent_across_reopens() {
    let test_dir = TestDir::new().unwrap();
    let store = seeded(&test_dir);
    assert!(
        store
            .read()
            .unwrap()
            .ocr_doc_context_backfill_needed()
            .unwrap()
    );
    assert_eq!(repair_dates(&store), 0);
    assert!(
        !store
            .read()
            .unwrap()
            .ocr_doc_context_backfill_needed()
            .unwrap()
    );
    drop(store);

    let reopened = open(&test_dir).unwrap();
    assert!(
        !reopened
            .read()
            .unwrap()
            .ocr_doc_context_backfill_needed()
            .unwrap(),
        "backfill completion marker must persist across store reopens"
    );
}

fn stored_identity(test_dir: &TestDir, file_id: i64) -> Option<Vec<u8>> {
    raw(test_dir)
        .query_row(
            "SELECT content_hash FROM files WHERE id = ?1",
            [file_id],
            |row| row.get(0),
        )
        .unwrap()
}

// SPEC-0006-R71
#[test]
fn equal_recognized_text_of_files_of_different_size_is_not_one_identity() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("a.png", 100), ("b.png", 101), ("c.png", 100)]);
    for id in &ids {
        commit_ocr(&store, pages_commit(*id, &[(1, "recibo")]));
    }
    let identity = |index: usize| stored_identity(&test_dir, ids[index]).expect("an identity");
    assert_ne!(identity(0), identity(1));
    assert_eq!(identity(0), identity(2), "a true copy of a scan");

    // The fast lane reads `c.png` again, now one byte longer; its pages stay.
    let root = test_dir.path().join("docs");
    let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    let mut file = file_record(&root_id, &root.join("c.png"), "c.png", "");
    file.size = 101;
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file,
            passages: Vec::new(),
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(identity(2), identity(1), "the identity has the new size");
}

// SPEC-0006-R72
#[test]
fn recognizing_page_one_again_keeps_the_name() {
    use seeky_core::{FilenameQuery, PassageId, UnitFilter, UnitRef};
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato assinado.pdf", 900)]);
    let file = FileId(ids[0]);
    let named = || -> Vec<(FileId, UnitRef)> {
        let snapshot = store.read().unwrap();
        let names = snapshot.filename().unwrap().unwrap();
        names
            .search(&FilenameQuery::scored("contrato"), UnitFilter::All, 10)
            .unwrap()
            .files
            .into_iter()
            .map(|hit| (hit.file, hit.unit))
            .collect()
    };
    let first = || UnitRef::Passage(PassageId(places(&test_dir, file.0)[0].2));
    assert_eq!(
        named(),
        [(file, UnitRef::File(file))],
        "no page is read yet"
    );

    commit_ocr(
        &store,
        pages_commit(file.0, &[(1, "capa"), (2, "clausula")]),
    );
    let before = first();
    assert_eq!(named(), [(file, before)]);

    commit_ocr(&store, pages_commit(file.0, &[(1, "capa nova")]));
    assert_ne!(first(), before, "page 1 has another passage now");
    assert_eq!(named(), [(file, first())]);

    // Nothing is left on page 1, so the passage of page 2 stands first.
    let mut emptied = pages_commit(file.0, &[(1, "")]);
    emptied.passages.clear();
    emptied.replaced_pages = vec![1];
    commit_ocr(&store, emptied);
    assert_eq!(places(&test_dir, file.0)[0].1, 2);
    assert_eq!(named(), [(file, first())]);
}

// SPEC-0006-R71, SPEC-0002-R70: an index of an older version gets the
// identities once, in batches, and goes on where it stopped.
#[test]
fn an_older_index_gets_the_identity_of_its_scans_once() {
    let test_dir = TestDir::new().unwrap();
    let names = [("scan.png", 100), ("foto.png", 100), ("misto.png", 100)];
    let (store, ids) = scans(&test_dir, &names);
    let (scan, photo, recognized) = (ids[0], ids[1], ids[2]);
    commit_ocr(&store, pages_commit(scan, &[(1, "recibo")]));
    commit_ocr(&store, pages_commit(recognized, &[(1, "nota")]));

    let root = test_dir.path().join("docs");
    let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    let document = |name: &str, chars: u64, pages: u32, complete: bool| {
        let mut coverage = Coverage::complete();
        coverage.chars_indexed = chars;
        coverage.pages_indexed = pages;
        coverage.complete = complete;
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file: file_record(&root_id, &root.join(name), name, name),
                passages: passages(name),
                coverage,
                pending_job: None,
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();
        raw(&test_dir)
            .query_row("SELECT MAX(id) FROM files", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    // One reading gives 100 characters and 10 pages here.
    let whole = document("inteiro.txt", 100, 10, true);
    let long = document("longo.txt", 101, 0, true);
    let thick = document("grosso.pdf", 50, 11, true);
    let cut = document("cortado.txt", 50, 0, false);
    store.shutdown().unwrap();

    // What an older version wrote, and no mark of the repair.
    let empty = blake3::hash(b"").as_bytes().to_vec();
    let last_part = blake3::hash(b"a last part").as_bytes().to_vec();
    let connection = raw(&test_dir);
    for (ids, hash) in [
        (vec![scan, photo], &empty),
        (vec![recognized, long, thick, cut], &last_part),
    ] {
        for id in ids {
            connection
                .execute(
                    "UPDATE files SET content_hash = ?2, simhash = 7 WHERE id = ?1",
                    rusqlite::params![id, hash],
                )
                .unwrap();
        }
    }
    let whole_before = stored_identity(&test_dir, whole);
    drop(connection);

    let reopen = || {
        Store::open(
            StoreConfig {
                one_reading: seeky_store::OneReading {
                    max_chars: 100,
                    max_pages: 10,
                },
                ..config(&test_dir)
            },
            disk(),
        )
        .unwrap()
    };
    let is_done = |store: &Store| {
        let sets = store.derived_sets().unwrap();
        let set = sets
            .iter()
            .find(|set| set.name == "file_identities")
            .expect("the set of the identities");
        assert_eq!(set.version.len(), 64, "a SHA-256");
        set.current
    };
    let one_batch = |store: &Store| {
        store
            .writer()
            .submit(WriteCommand::RepairFileIdentities { max_files: 1 })
            .unwrap()
            .wait()
            .unwrap();
    };

    let store = reopen();
    assert!(!is_done(&store));
    one_batch(&store);
    assert!(!is_done(&store), "more files are left");
    assert_ne!(stored_identity(&test_dir, scan), Some(empty.clone()));
    assert_eq!(stored_identity(&test_dir, cut), Some(last_part.clone()));
    store.shutdown().unwrap();

    let store = reopen();
    assert!(
        store
            .wait_for_derived_sets(std::time::Duration::from_secs(60))
            .unwrap()
    );
    assert!(is_done(&store));
    assert_eq!(stored_identity(&test_dir, photo), None);
    assert_eq!(stored_identity(&test_dir, whole), whole_before);
    for id in [scan, recognized, long, thick, cut] {
        let identity = stored_identity(&test_dir, id).expect("an identity");
        assert!(identity != empty && identity != last_part, "file {id}");
        let simhash: Option<i64> = raw(&test_dir)
            .query_row("SELECT simhash FROM files WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(simhash, None, "file {id}");
    }

    // The second run writes nothing.
    raw(&test_dir)
        .execute_batch(
            "CREATE TABLE writes(what TEXT);
             CREATE TRIGGER file_written AFTER UPDATE ON files
             BEGIN INSERT INTO writes VALUES ('file'); END;
             CREATE TRIGGER mark_written AFTER UPDATE ON store_meta
             WHEN new.key LIKE 'file_identity%'
             BEGIN INSERT INTO writes VALUES ('mark'); END;
             CREATE TRIGGER mark_added AFTER INSERT ON store_meta
             WHEN new.key LIKE 'file_identity%'
             BEGIN INSERT INTO writes VALUES ('mark'); END;",
        )
        .unwrap();
    one_batch(&store);
    store.shutdown().unwrap();
    let written: i64 = raw(&test_dir)
        .query_row("SELECT COUNT(*) FROM writes", [], |row| row.get(0))
        .unwrap();
    assert_eq!(written, 0);
}

// SPEC-0006-R72: the document context is part of the first passage's full text
// and vector, so both are made again when the context changes.
#[test]
fn a_new_document_context_makes_the_first_passage_again() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let mut commit = pages_commit(file_id, &[(1, "capa"), (3, "anexo")]);
    commit.doc_context = Some("outubro".to_string());
    commit_ocr(&store, commit);
    embed_missing(&store, &test_dir, file_id);
    let before = places(&test_dir, file_id);
    let (page_1, page_3) = (before[0].2, before[1].2);
    assert!(full_text(&store, "novembro").is_empty());

    let mut commit = pages_commit(file_id, &[(2, "clausula")]);
    commit.doc_context = Some("novembro".to_string());
    commit_ocr(&store, commit);

    assert_eq!(places(&test_dir, file_id)[0], (0, 1, page_1));
    assert_eq!(full_text(&store, "novembro"), vec![page_1]);
    assert_eq!(full_text(&store, "capa"), vec![page_1], "its text stays");
    assert_eq!(with_vector(&store, file_id), vec![page_3]);
}

/// The version the row of every scan of these tests has.
fn version(size: i64) -> FileSignature {
    FileSignature {
        size,
        modified_ns: 1_700_000_000_000_000_000,
    }
}

/// Recognized pages of `file_id` with these texts, every one read.
fn pages_commit(file_id: i64, pages: &[(u32, &str)]) -> OcrCommit {
    ocr_commit(
        file_id,
        pages
            .iter()
            .map(|(page, text)| page_record(*page, u32::try_from(text.len()).unwrap(), 1))
            .collect(),
        pages
            .iter()
            .map(|(page, text)| OcrPassageRecord {
                page: *page,
                text: (*text).to_string(),
            })
            .collect(),
    )
}

fn try_commit(store: &Store, commit: OcrCommit) -> Result<(), StoreError> {
    store
        .writer()
        .submit(WriteCommand::CommitOcr(commit))?
        .wait()
        .map(|_| ())
}

/// The reading of a file that found pictures only, or that was read before:
/// no text, and a row of this `size`.
fn commit_scan(store: &Store, root_id: &str, path: &std::path::Path, size: i64) {
    let name = path.file_name().unwrap().to_str().unwrap();
    let mut file = file_record(root_id, path, name, "");
    file.size = size;
    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file,
            passages: Vec::new(),
            coverage: Coverage::partial(PartialReason::HardSkip),
            pending_job: None,
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
}

fn file_id_of(test_dir: &TestDir, rel_path: &str) -> i64 {
    raw(test_dir)
        .query_row(
            "SELECT id FROM files WHERE rel_path = ?1",
            [rel_path],
            |row| row.get(0),
        )
        .unwrap()
}

fn root_of(test_dir: &TestDir, file_id: i64) -> String {
    raw(test_dir)
        .query_row(
            "SELECT root_id FROM files WHERE id = ?1",
            [file_id],
            |row| row.get(0),
        )
        .unwrap()
}

/// A store with one root and one file without text for each name and size.
fn scans(test_dir: &TestDir, files: &[(&str, i64)]) -> (Store, Vec<i64>) {
    let store = open(test_dir).unwrap();
    let root = test_dir.path().join("docs");
    std::fs::create_dir_all(&root).unwrap();
    let root_id = add_root(&store, &root).unwrap();
    let ids = files
        .iter()
        .map(|(name, size)| {
            commit_scan(&store, &root_id, &root.join(name), *size);
            file_id_of(test_dir, name)
        })
        .collect();
    (store, ids)
}

/// `(ordinal, page, id)` of the passages of a file, in order.
fn places(test_dir: &TestDir, file_id: i64) -> Vec<(i64, i64, i64)> {
    let connection = raw(test_dir);
    let mut statement = connection
        .prepare("SELECT ordinal, page, id FROM passages WHERE file_id = ?1 ORDER BY ordinal")
        .unwrap();
    statement
        .query_map([file_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

/// The passages that the full-text index finds for `word`, by id.
fn full_text(store: &Store, word: &str) -> Vec<i64> {
    let mut ids: Vec<i64> = store
        .read()
        .unwrap()
        .lexical()
        .unwrap()
        .unwrap()
        .search(
            &seeky_core::LexicalQuery::of_words(word, seeky_core::WordStart::Never),
            seeky_core::UnitFilter::All,
            10,
        )
        .unwrap()
        .passages
        .into_iter()
        .map(|hit| hit.unit.0)
        .collect();
    ids.sort_unstable();
    ids
}

/// Give every passage of a file that has no vector one.
fn embed_missing(store: &Store, test_dir: &TestDir, file_id: i64) {
    let generation = store.read().unwrap().text().unwrap().generation;
    let has = with_vector(store, file_id);
    let entries: Vec<_> = places(test_dir, file_id)
        .into_iter()
        .map(|(_, _, id)| id)
        .filter(|id| !has.contains(id))
        .map(|id| {
            embedded(
                seeky_core::UnitRef::Passage(seeky_core::PassageId(id)),
                &format!("passage {id}"),
                vec![1.0, 0.0, 0.0, 0.0],
            )
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
}

/// The passages of a file that have a vector, by id.
fn with_vector(store: &Store, file_id: i64) -> Vec<i64> {
    let snapshot = store.read().unwrap();
    let generation = snapshot.text().unwrap().generation;
    let mut ids: Vec<i64> = snapshot
        .indexed_passage_ids_for_file(generation, FileId(file_id))
        .unwrap()
        .into_iter()
        .collect();
    ids.sort_unstable();
    ids
}

fn page_rows(store: &Store, file_id: i64) -> Vec<seeky_store::OcrPageRow> {
    store
        .read()
        .unwrap()
        .ocr_provenance(FileId(file_id))
        .unwrap()
        .1
}

// SPEC-0009-R40: a page that the file no longer has goes with its text, its
// row in the full text, its vector, and its page row.
#[test]
fn a_commit_removes_pages_that_are_gone() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    commit_ocr(
        &store,
        pages_commit(file_id, &[(1, "capa"), (2, "clausula"), (3, "anexo")]),
    );
    embed_missing(&store, &test_dir, file_id);
    let before = places(&test_dir, file_id);

    let mut commit = pages_commit(file_id, &[]);
    commit.replaced_pages = vec![3];
    commit_ocr(&store, commit);

    assert_eq!(places(&test_dir, file_id), before[..2].to_vec());
    assert_eq!(with_vector(&store, file_id), vec![before[0].2, before[1].2]);
    assert!(full_text(&store, "anexo").is_empty());
    let pages: Vec<i64> = page_rows(&store, file_id).iter().map(|p| p.page).collect();
    assert_eq!(pages, vec![1, 2]);
}

// SPEC-0009-R40: a page that was compared keeps its text and engine, takes the
// version of this file, and counts for the coverage; a page of another version
// does not count.
#[test]
fn a_confirmed_page_keeps_its_text_and_gets_the_new_version() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    let mut first = pages_commit(file_id, &[(1, "capa"), (2, "clausula"), (3, "anexo")]);
    first.version = version(900);
    first.outcome = "partial_ocred".to_string();
    first.pages_total = 5;
    commit_ocr(&store, first);
    let passages = places(&test_dir, file_id);

    let mut second = pages_commit(file_id, &[(4, "verso")]);
    second.version = version(901);
    second.confirmed_pages = vec![1];
    second.outcome = "partial_ocred".to_string();
    second.pages_total = 5;
    commit_ocr(&store, second);

    let rows = page_rows(&store, file_id);
    let sources: Vec<_> = rows.iter().map(|row| row.source).collect();
    assert_eq!(
        sources,
        [901, 900, 900, 901].map(|size| Some(version(size)))
    );
    assert_eq!(rows[0].stored_text.as_deref(), Some("capa"));
    assert_eq!(rows[0].engine_id, "ocr/ppocrv6-tiny");
    assert_eq!(rows[0].engine_revision, "2ba1506");
    assert_eq!(rows[0].preprocessing_version, 1);
    assert_eq!(places(&test_dir, file_id)[..3], passages[..]);
    // The stored row: a read takes its page count from `ocr_files`.
    assert_eq!(
        dump(
            &raw(&test_dir),
            "SELECT pages_indexed, chars_indexed, next_page FROM file_coverage"
        ),
        vec!["Integer(2)|Integer(9)|Integer(3)".to_string()],
        "`capa` and `verso`"
    );
}

// SPEC-0009-R20: a long scan that two models read, each a part of it, has the
// pages of both.
#[test]
fn coverage_counts_the_pages_of_every_model() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    for (engine, page, text) in [("old", 1, "capa"), ("new", 2, "verso")] {
        let mut commit = pages_commit(file_id, &[(page, text)]);
        commit.engine_id = format!("{engine}-engine");
        commit.engine_revision = format!("{engine}-revision");
        commit.version = version(900);
        commit.outcome = "partial_ocred".to_string();
        commit.pages_total = 3;
        commit_ocr(&store, commit);
    }

    let engines: Vec<_> = page_rows(&store, file_id)
        .into_iter()
        .map(|row| row.engine_id)
        .collect();
    assert_eq!(engines, ["old-engine", "new-engine"]);
    assert_eq!(
        dump(
            &raw(&test_dir),
            "SELECT pages_indexed, chars_indexed, next_page FROM file_coverage"
        ),
        vec!["Integer(2)|Integer(9)|Integer(3)".to_string()],
        "`capa` and `verso`"
    );
}

// SPEC-0009-R40 (F116, F117): a result read from a file that the index has
// since replaced, or dropped, is written nowhere.
#[test]
fn an_ocr_result_of_an_older_file_is_refused() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    let root = test_dir.path().join("docs");
    let root_id = root_of(&test_dir, file_id);
    let result_of = |size: i64| {
        let mut commit = pages_commit(file_id, &[(1, "capa")]);
        commit.expected_row = Some(version(size));
        commit
    };
    try_commit(&store, result_of(900)).unwrap();
    let written = || {
        let connection = raw(&test_dir);
        [
            "SELECT id, file_id, ordinal, text_zstd FROM passages ORDER BY id",
            "SELECT * FROM ocr_pages ORDER BY file_id, page",
            "SELECT id, doc_context FROM files ORDER BY id",
        ]
        .map(|query| dump(&connection, query))
    };

    // The same file, changed.
    commit_scan(&store, &root_id, &root.join("contrato.pdf"), 901);
    let before = written();
    let refused = try_commit(&store, result_of(900));
    assert!(matches!(refused, Err(StoreError::StaleJob)), "{refused:?}");
    assert_eq!(written(), before);

    // The number of the file belongs to another one.
    store
        .writer()
        .submit(WriteCommand::DeleteFile(FileId(file_id)))
        .unwrap()
        .wait()
        .unwrap();
    let gone = try_commit(&store, result_of(901));
    assert!(matches!(gone, Err(StoreError::StaleJob)), "{gone:?}");
    write_file(
        &store,
        &root_id,
        &root.join("note.txt"),
        "note",
        "other text",
    )
    .unwrap();
    assert_eq!(file_id_of(&test_dir, "note.txt"), file_id, "the number");
    let before = written();
    let refused = try_commit(&store, result_of(901));
    assert!(matches!(refused, Err(StoreError::StaleJob)), "{refused:?}");
    assert_eq!(written(), before);
}

// SPEC-0009-R40, R34: a pass takes the version of the file from the disk. When the
// index reaches that version while the pass runs, the file did not change, and its
// result is stored: the page is not recognized a second time.
#[test]
fn a_result_of_the_version_that_the_index_reached_meanwhile_is_stored() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    let root = test_dir.path().join("docs");
    let root_id = root_of(&test_dir, file_id);
    let result_of = |read: i64| {
        let mut commit = pages_commit(file_id, &[(1, "capa")]);
        commit.version = version(read);
        commit.expected_row = Some(version(900));
        commit
    };

    commit_scan(&store, &root_id, &root.join("contrato.pdf"), 901);
    try_commit(&store, result_of(901)).unwrap();
    assert_eq!(page_rows(&store, file_id)[0].source, Some(version(901)));

    // A version that has a text of its own gets no recognized text beside it:
    // the job starts again and finds that there is nothing to recognize.
    let text = "a text layer";
    write_file(
        &store,
        &root_id,
        &root.join("contrato.pdf"),
        "contrato",
        text,
    )
    .unwrap();
    let refused = try_commit(&store, result_of(i64::try_from(text.len()).unwrap()));
    assert!(matches!(refused, Err(StoreError::StaleJob)), "{refused:?}");
}

#[derive(Debug, PartialEq)]
struct SemanticJob {
    id: i64,
    state: String,
    attempts: i64,
    not_before: Option<i64>,
    error: Option<String>,
}

fn semantic_job(test_dir: &TestDir, rel_path: &str) -> Option<SemanticJob> {
    raw(test_dir)
        .query_row(
            "SELECT id, state, attempts, not_before, last_error_kind FROM jobs
              WHERE rel_path = ?1 AND lane = 'semantic'",
            [rel_path],
            |row| {
                Ok(SemanticJob {
                    id: row.get(0)?,
                    state: row.get(1)?,
                    attempts: row.get(2)?,
                    not_before: row.get(3)?,
                    error: row.get(4)?,
                })
            },
        )
        .optional()
        .unwrap()
}

fn submit(store: &Store, command: WriteCommand) -> Result<(), StoreError> {
    store.writer().submit(command)?.wait().map(|_| ())
}

fn enqueue_semantic(store: &Store, root_id: &str, rel_path: &str, generation: GenerationId) {
    let job = NewJob {
        root_id: root_id.to_string(),
        rel_path: RelPath::from(rel_path),
        lane: Lane::Semantic,
        trigger: JobTrigger::Watcher,
        priority: 2,
        generation,
        enqueued_at_ms: 1,
    };
    submit(store, WriteCommand::EnqueueJobs(vec![job])).unwrap();
}

// SPEC-0009-R40 (F116): the commit of a changed file, a scan or a text, gives
// its semantic jobs a new number and sets them waiting, whether an old run has
// them or has ended them. The old run then finds no job of its own.
#[test]
fn a_changed_file_gets_new_semantic_jobs() {
    let test_dir = TestDir::new().unwrap();
    let (store, _) = scans(&test_dir, &[("scan.pdf", 900)]);
    let generation = store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let root = test_dir.path().join("docs");
    let root_id = root_of(&test_dir, file_id_of(&test_dir, "scan.pdf"));
    let text = root.join("note.txt");
    write_file(&store, &root_id, &text, "note", "first text").unwrap();
    enqueue_semantic(&store, &root_id, "scan.pdf", generation);
    enqueue_semantic(&store, &root_id, "note.txt", generation);
    let commit_both = || {
        commit_scan(&store, &root_id, &root.join("scan.pdf"), 901);
        write_file(&store, &root_id, &text, "note", "second text").unwrap();
    };
    let ids = || ["scan.pdf", "note.txt"].map(|name| semantic_job(&test_dir, name).unwrap().id);

    // The old run is running: its job waits.
    let old = ids();
    let seq = store.job_queue_seq();
    commit_both();
    let new = ids();
    assert!(
        new[0] > old[0].max(old[1]) && new[1] > new[0],
        "{old:?} {new:?}"
    );
    assert!(store.job_queue_seq() > seq);
    // It ends, or is put off: the job of the new number stays as it is.
    let waiting = SemanticJob {
        id: new[0],
        state: "pending".to_string(),
        attempts: 0,
        not_before: None,
        error: None,
    };
    let done = JobOutcome::Done {
        passages: 0,
        embedded: 0,
        cached: 0,
    };
    let old_job = JobId(old[0]);
    submit(
        &store,
        WriteCommand::FinishJob {
            id: old_job,
            outcome: done,
        },
    )
    .unwrap();
    let put_off = WriteCommand::DeferJob {
        id: old_job,
        attempts: 3,
        not_before_ms: 99,
        reason: JobErrorKind::Store,
    };
    submit(&store, put_off).unwrap();
    assert_eq!(semantic_job(&test_dir, "scan.pdf"), Some(waiting));
    let embedded_by_old = WriteCommand::CommitEmbeddings {
        generation,
        entries: Vec::new(),
        jobs_done: vec![old_job],
    };
    let refused = submit(&store, embedded_by_old);
    assert!(matches!(refused, Err(StoreError::StaleJob)), "{refused:?}");

    // The old run ended before the file was read: done, or failed for good.
    let [scan, note] = ids();
    let finished = WriteCommand::FinishJob {
        id: JobId(scan),
        outcome: done,
    };
    submit(&store, finished).unwrap();
    let put_off = WriteCommand::DeferJob {
        id: JobId(note),
        attempts: 2,
        not_before_ms: 99,
        reason: JobErrorKind::Store,
    };
    submit(&store, put_off).unwrap();
    commit_both();
    for (name, old) in [("scan.pdf", scan), ("note.txt", note)] {
        let job = semantic_job(&test_dir, name).unwrap();
        assert!(job.id > old, "{name}: {job:?}");
        assert_eq!(
            (job.state.as_str(), job.attempts, job.not_before, job.error),
            ("pending", 0, None, None),
            "{name}"
        );
    }

    // A file without a semantic job gets none.
    let other = root.join("other.txt");
    write_file(&store, &root_id, &other, "other", "first text").unwrap();
    write_file(&store, &root_id, &other, "other", "second text").unwrap();
    assert_eq!(semantic_job(&test_dir, "other.txt"), None);
}

// SPEC-0006-R56 (F113): a scan has the dates of the text that it has now.
#[test]
fn the_dates_of_a_replaced_text_leave_with_it() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let dated = |text: &str, date: Option<&str>| {
        let mut commit = pages_commit(file_id, &[(1, text)]);
        commit.doc_context = date.map(str::to_string);
        commit
    };
    let stored = || {
        store
            .read()
            .unwrap()
            .file_doc_context(FileId(file_id))
            .unwrap()
    };
    commit_ocr(&store, dated("capa", Some("outubro")));
    embed_missing(&store, &test_dir, file_id);

    commit_ocr(&store, dated("capa nova", Some("maio")));
    let passage = places(&test_dir, file_id)[0].2;
    assert_eq!(stored().as_deref(), Some("maio"));
    assert!(full_text(&store, "outubro").is_empty());
    assert_eq!(full_text(&store, "maio"), vec![passage]);

    // A commit that only compares pages: the same dates, and nothing is made
    // again; then no date at all.
    embed_missing(&store, &test_dir, file_id);
    let mut confirm = pages_commit(file_id, &[]);
    confirm.confirmed_pages = vec![1];
    confirm.doc_context = Some("maio".to_string());
    commit_ocr(&store, confirm.clone());
    assert_eq!(with_vector(&store, file_id), vec![passage]);
    confirm.doc_context = None;
    commit_ocr(&store, confirm);
    assert_eq!(stored(), None);
    assert!(full_text(&store, "maio").is_empty());
    assert!(with_vector(&store, file_id).is_empty());
}

// SPEC-0006-R72: a page that is recognized again keeps its place, and the
// first passage keeps the context of its document.
#[test]
fn a_page_recognized_again_keeps_its_place() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    let mut first = pages_commit(file_id, &[(1, "capa"), (2, "clausula"), (3, "anexo")]);
    first.doc_context = Some("outubro".to_string());
    commit_ocr(&store, first);
    let before = places(&test_dir, file_id);
    let identity = stored_identity(&test_dir, file_id);

    let mut again = pages_commit(file_id, &[(1, "capa")]);
    again.doc_context = Some("outubro".to_string());
    commit_ocr(&store, again);

    let after = places(&test_dir, file_id);
    assert_eq!(
        after.iter().map(|(o, p, _)| (*o, *p)).collect::<Vec<_>>(),
        vec![(0, 1), (1, 2), (2, 3)]
    );
    assert_eq!(
        &after[1..],
        &before[1..],
        "the other passages are as they were"
    );
    assert_eq!(full_text(&store, "outubro"), vec![after[0].2]);
    assert_eq!(full_text(&store, "clausula"), vec![after[1].2]);
    assert_eq!(stored_identity(&test_dir, file_id), identity);
}

// SPEC-0006-R56, R72: when a commit makes another passage the first one, the
// full text and the vector of the two are made again, and of no other.
#[test]
fn a_new_first_page_makes_only_the_first_passages_again() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let dated = |pages: &[(u32, &str)]| {
        let mut commit = pages_commit(file_id, pages);
        commit.doc_context = Some("outubro".to_string());
        commit
    };
    commit_ocr(&store, dated(&[(2, "clausula"), (3, "anexo")]));
    embed_missing(&store, &test_dir, file_id);
    let [(_, _, page_2), (_, _, page_3)] = places(&test_dir, file_id)[..] else {
        panic!("two passages");
    };
    assert_eq!(full_text(&store, "outubro"), vec![page_2]);

    commit_ocr(&store, dated(&[(1, "capa")]));
    let page_1 = places(&test_dir, file_id)[0].2;
    assert_eq!(
        places(&test_dir, file_id),
        vec![(0, 1, page_1), (1, 2, page_2), (2, 3, page_3)]
    );
    assert_eq!(with_vector(&store, file_id), vec![page_3]);
    assert_eq!(full_text(&store, "outubro"), vec![page_1]);
    assert_eq!(full_text(&store, "clausula"), vec![page_2]);

    embed_missing(&store, &test_dir, file_id);
    let mut gone = dated(&[]);
    gone.replaced_pages = vec![1];
    commit_ocr(&store, gone);
    assert_eq!(
        places(&test_dir, file_id),
        vec![(0, 2, page_2), (1, 3, page_3)]
    );
    assert_eq!(with_vector(&store, file_id), vec![page_3]);
    assert_eq!(full_text(&store, "outubro"), vec![page_2]);
}

/// Dates as these tests make them: each word that starts with "date", in the
/// order of the pages.
fn dates_of(pages: &[OcrPassageRecord]) -> Option<String> {
    let words: Vec<&str> = pages
        .iter()
        .flat_map(|page| page.text.split_whitespace())
        .filter(|word| word.starts_with("date"))
        .collect();
    (!words.is_empty()).then(|| words.join(" ; "))
}

fn repair_dates(store: &Store) -> usize {
    store.repair_ocr_doc_context(|| false, dates_of).unwrap()
}

fn repair_needed(store: &Store) -> bool {
    store
        .read()
        .unwrap()
        .ocr_doc_context_backfill_needed()
        .unwrap()
}

fn doc_context(store: &Store, file_id: i64) -> Option<String> {
    store
        .read()
        .unwrap()
        .file_doc_context(FileId(file_id))
        .unwrap()
}

/// Commit these pages of a scan with these dates, whatever its text says.
fn commit_dated(store: &Store, file_id: i64, pages: &[(u32, &str)], dates: Option<&str>) {
    let mut commit = pages_commit(file_id, pages);
    commit.doc_context = dates.map(str::to_string);
    commit_ocr(store, commit);
}

// SPEC-0006-R56: dates in an index that belong to no stored page are repaired
// once from the stored text, and so is a scan without a first passage (F118).
#[test]
fn old_dates_of_scans_are_repaired_once() {
    let test_dir = TestDir::new().unwrap();
    let names = ["stale.pdf", "right.pdf", "headless.pdf", "mixed.pdf"];
    let (store, ids) = scans(&test_dir, &names.map(|name| (name, 900)));
    let [stale, right, headless, mixed] = [ids[0], ids[1], ids[2], ids[3]];
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let mixed_path = test_dir.path().join("docs").join("mixed.pdf");
    let root_id = root_of(&test_dir, mixed);
    write_file(&store, &root_id, &mixed_path, "mixed", "own text").unwrap();

    commit_dated(
        &store,
        stale,
        &[(1, "alpha dateA"), (2, "beta dateB")],
        Some("dateGone ; dateA"),
    );
    commit_dated(&store, right, &[(1, "gamma dateC")], Some("dateC"));
    commit_dated(
        &store,
        headless,
        &[(1, "delta"), (2, "epsilon dateD")],
        None,
    );
    commit_dated(&store, mixed, &[(2, "zeta dateE")], None);
    // As an older build left them.
    let connection = raw(&test_dir);
    connection
        .execute(
            "UPDATE passages SET page = 1 WHERE file_id = ?1 AND source <> 'ocr'",
            [mixed],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE passages SET ordinal = ordinal + 5 WHERE file_id = ?1",
            [headless],
        )
        .unwrap();
    for (file_id, dates) in [(headless, "dateD"), (mixed, "dateOwn")] {
        connection
            .execute(
                "UPDATE files SET doc_context = ?2 WHERE id = ?1",
                rusqlite::params![file_id, dates],
            )
            .unwrap();
    }
    drop(connection);
    for file_id in &ids {
        embed_missing(&store, &test_dir, *file_id);
    }
    let right_before = (places(&test_dir, right), with_vector(&store, right));
    let first_of_headless = places(&test_dir, headless)[0].2;
    assert!(!full_text(&store, "dateD").contains(&first_of_headless));

    // An exit after one file: the next start goes on.
    let asked = std::cell::Cell::new(0);
    let written = store
        .repair_ocr_doc_context(|| asked.replace(asked.get() + 1) == 1, dates_of)
        .unwrap();
    assert_eq!(written, 1);
    assert!(repair_needed(&store));
    assert_eq!(repair_dates(&store), 2);
    assert!(!repair_needed(&store));

    assert_eq!(doc_context(&store, stale).as_deref(), Some("dateA ; dateB"));
    assert!(full_text(&store, "dateGone").is_empty());
    let stale_passages = places(&test_dir, stale);
    assert!(full_text(&store, "dateB").contains(&stale_passages[0].2));
    assert_eq!(with_vector(&store, stale), vec![stale_passages[1].2]);

    assert_eq!(doc_context(&store, right).as_deref(), Some("dateC"));
    assert_eq!(
        (places(&test_dir, right), with_vector(&store, right)),
        right_before
    );

    let headless_passages = places(&test_dir, headless);
    assert_eq!(
        headless_passages
            .iter()
            .map(|(ordinal, page, _)| (*ordinal, *page))
            .collect::<Vec<_>>(),
        vec![(0, 1), (1, 2)]
    );
    assert!(full_text(&store, "dateD").contains(&first_of_headless));
    assert_eq!(with_vector(&store, headless), vec![headless_passages[1].2]);

    assert_eq!(
        doc_context(&store, mixed).as_deref(),
        Some("dateOwn ; dateE")
    );

    let jobs = || names.map(|name| semantic_job(&test_dir, name).map(|job| (job.id, job.state)));
    let queued = jobs();
    for (name, job) in names.iter().zip(&queued) {
        let expected = (*name != "right.pdf").then_some("pending");
        assert_eq!(job.as_ref().map(|(_, state)| state.as_str()), expected);
    }

    let untouched = |store: &Store| {
        let again = store
            .repair_ocr_doc_context(|| false, |_| panic!("the repair runs once"))
            .unwrap();
        assert_eq!(again, 0);
        assert_eq!(jobs(), queued);
    };
    untouched(&store);
    drop(store);
    untouched(&open(&test_dir).unwrap());
}

// SPEC-0006-R56: a commit between the read and the write made the dates of the
// file anew, so the repair leaves it.
#[test]
fn the_repair_of_dates_leaves_a_file_committed_meanwhile() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("reread.pdf", 900), ("redated.pdf", 900)]);
    let [reread, redated] = [ids[0], ids[1]];
    commit_dated(&store, reread, &[(1, "alpha dateA")], Some("dateOld"));
    commit_dated(&store, redated, &[(1, "beta dateB")], Some("dateOld"));

    store
        .repair_ocr_doc_context(
            || false,
            |pages| {
                if pages[0].text.starts_with("alpha") {
                    // The same dates, other passages.
                    commit_dated(&store, reread, &[(1, "omega")], Some("dateOld"));
                } else {
                    // The same passages, other dates.
                    raw(&test_dir)
                        .execute(
                            "UPDATE files SET doc_context = 'dateNew' WHERE id = ?1",
                            [redated],
                        )
                        .unwrap();
                }
                dates_of(pages)
            },
        )
        .unwrap();

    assert_eq!(doc_context(&store, reread).as_deref(), Some("dateOld"));
    assert_eq!(doc_context(&store, redated).as_deref(), Some("dateNew"));
    assert!(!repair_needed(&store));
}

/// Make the stored text of one page one that cannot be read.
fn spoil_passage(test_dir: &TestDir, file_id: i64, page: u32) {
    raw(test_dir)
        .execute(
            "UPDATE passages SET text_zstd = X'00' WHERE file_id = ?1 AND page = ?2",
            rusqlite::params![file_id, page],
        )
        .unwrap();
}

// SPEC-0009-R19 (F123): one passage that cannot be read does not hide what else is
// stored, and a page of the file can still be written.
#[test]
fn a_passage_that_cannot_be_read_does_not_fail_the_read() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("scan.pdf", 900)]);
    let file_id = ids[0];
    commit_dated(
        &store,
        file_id,
        &[(1, "alpha dateA"), (2, "beta dateB")],
        Some("dateA ; dateB"),
    );
    spoil_passage(&test_dir, file_id, 1);

    let pages = page_rows(&store, file_id);
    assert_eq!(pages[0].stored_text, None);
    assert!(pages[0].characters > 0);
    assert_eq!(pages[1].stored_text.as_deref(), Some("beta dateB"));

    // The first passage gets another context, and its text cannot be read.
    commit_dated(&store, file_id, &[(2, "gamma dateC")], Some("dateC"));
    assert_eq!(doc_context(&store, file_id).as_deref(), Some("dateC"));
    assert_eq!(
        page_rows(&store, file_id)[1].stored_text.as_deref(),
        Some("gamma dateC")
    );
}

// SPEC-0009-R40 (F123): a commit that records a page takes its old text, also when it
// has no new one and does not name the page as replaced.
#[test]
fn a_recorded_page_without_text_takes_the_old_one() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("scan.pdf", 900)]);
    let file_id = ids[0];
    commit_ocr(&store, pages_commit(file_id, &[(1, "alpha"), (2, "beta")]));

    let mut blank = pages_commit(file_id, &[]);
    blank.pages = vec![page_record(1, 0, 3)];
    commit_ocr(&store, blank);

    let left: Vec<i64> = places(&test_dir, file_id)
        .into_iter()
        .map(|(_, page, _)| page)
        .collect();
    assert_eq!(left, vec![2]);
    assert!(full_text(&store, "alpha").is_empty());
}

// SPEC-0006-R56 (F124): a file whose text cannot be read has had its turn; it does not
// make the repair run again at each start.
#[test]
fn an_unreadable_passage_does_not_repeat_the_repair() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("broken.pdf", 900), ("stale.pdf", 900)]);
    let [broken, stale] = [ids[0], ids[1]];
    commit_dated(&store, broken, &[(1, "alpha dateA")], Some("dateOld"));
    commit_dated(&store, stale, &[(1, "beta dateB")], Some("dateOld"));
    spoil_passage(&test_dir, broken, 1);

    assert_eq!(repair_dates(&store), 1);

    assert!(!repair_needed(&store));
    assert_eq!(doc_context(&store, stale).as_deref(), Some("dateB"));
    assert_eq!(doc_context(&store, broken).as_deref(), Some("dateOld"));
}

// SPEC-0006-R71, R72, R56: the repair of dates numbers a scan that has no first
// passage. The table of names and the identity follow that order.
#[test]
fn a_scan_that_the_repair_numbers_gets_its_first_passage_and_identity() {
    use seeky_core::{FilenameQuery, PassageId, UnitFilter, UnitRef};
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("headless.pdf", 900), ("intact.pdf", 900)]);
    let [headless, intact] = [ids[0], ids[1]];
    for file_id in &ids {
        commit_dated(&store, *file_id, &[(1, "alpha"), (2, "beta")], None);
    }
    let identity = stored_identity(&test_dir, intact);
    store.shutdown().unwrap();
    // As an older build left it: no passage with the ordinal 0, page 2 before
    // page 1, and the identity of that order.
    let connection = raw(&test_dir);
    connection
        .execute(
            "UPDATE passages SET ordinal = 10 - page WHERE file_id = ?1",
            [headless],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE files SET content_hash = X'00' WHERE id = ?1",
            [headless],
        )
        .unwrap();
    drop(connection);

    let store = open(&test_dir).unwrap();
    let named = || -> Vec<UnitRef> {
        let snapshot = store.read().unwrap();
        let names = snapshot.filename().unwrap().unwrap();
        names
            .search(&FilenameQuery::scored("headless"), UnitFilter::All, 10)
            .unwrap()
            .files
            .into_iter()
            .map(|hit| hit.unit)
            .collect()
    };
    assert_eq!(
        named(),
        [UnitRef::File(FileId(headless))],
        "no first passage"
    );

    assert_eq!(repair_dates(&store), 1);

    let page_1 = places(&test_dir, headless)[0].2;
    assert_eq!(named(), [UnitRef::Passage(PassageId(page_1))]);
    assert_eq!(stored_identity(&test_dir, headless), identity);
}
