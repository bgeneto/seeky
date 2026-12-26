//! The OCR provenance tables' migration step (SPEC-0009-R19, R21; SPEC-0006
//! §4.2's OCR step, which this build realizes as `user_version` 5).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{Coverage, FileId, PartialReason};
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
    let snapshot = store.read().unwrap();
    assert!(snapshot.ocr_doc_context_backfill_needed().unwrap());
    let missing = snapshot.ocr_files_missing_doc_context().unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].0, FileId(file_id));
    drop(snapshot);

    store
        .writer()
        .submit(WriteCommand::BackfillOcrDocContext(vec![(
            file_id,
            "2026-10 outubro october 2026".to_string(),
        )]))
        .unwrap()
        .wait()
        .unwrap();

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
    store
        .writer()
        .submit(WriteCommand::BackfillOcrDocContext(Vec::new()))
        .unwrap()
        .wait()
        .unwrap();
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

/// One recognized page of the tests below: its number and its text.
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

/// A store with one picture-only file of `size` bytes, as the fast lane leaves
/// it for each of `names`.
fn scans(test_dir: &TestDir, names: &[(&str, i64)]) -> (Store, Vec<i64>) {
    let store = open(test_dir).unwrap();
    let root = test_dir.path().join("docs");
    std::fs::create_dir_all(&root).unwrap();
    let root_id = add_root(&store, &root).unwrap();
    let ids = names
        .iter()
        .map(|(name, size)| {
            let mut file = file_record(&root_id, &root.join(name), name, "");
            file.size = *size;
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
            raw(test_dir)
                .query_row("SELECT MAX(id) FROM files", [], |row| row.get(0))
                .unwrap()
        })
        .collect();
    (store, ids)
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

/// `(ordinal, page, passage id)` of one file, in the order of the ordinals.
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
fn a_page_recognized_again_keeps_its_place() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    let mut commit = pages_commit(file_id, &[(1, "capa"), (2, "clausula"), (3, "anexo")]);
    commit.doc_context = Some("outubro".to_string());
    commit_ocr(&store, commit);
    let before = places(&test_dir, file_id);
    let identity = stored_identity(&test_dir, file_id);

    commit_ocr(&store, pages_commit(file_id, &[(1, "capa")]));

    let after = places(&test_dir, file_id);
    assert_eq!(
        after.iter().map(|(o, p, _)| (*o, *p)).collect::<Vec<_>>(),
        vec![(0, 1), (1, 2), (2, 3)]
    );
    assert_eq!(after[1..], before[1..], "the other pages keep their ids");
    assert_eq!(full_text(&store, "outubro"), vec![after[0].2]);
    assert_eq!(full_text(&store, "clausula"), vec![after[1].2]);
    assert_eq!(stored_identity(&test_dir, file_id), identity);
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

/// Give each passage of a file that has no vector one, as the semantic lane
/// does.
fn embed_missing(store: &Store, test_dir: &TestDir, file_id: i64) {
    use seeky_core::{PassageId, UnitRef};
    let generation = store.read().unwrap().text().unwrap().generation;
    let have = with_vector(store, file_id);
    let entries = places(test_dir, file_id)
        .into_iter()
        .filter(|(_, _, id)| !have.contains(id))
        .map(|(_, _, id)| {
            embedded(
                UnitRef::Passage(PassageId(id)),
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
    let mut have: Vec<i64> = snapshot
        .indexed_passage_ids_for_file(generation, FileId(file_id))
        .unwrap()
        .into_iter()
        .collect();
    have.sort_unstable();
    have
}

// SPEC-0006-R72, R71: the first passage is embedded and indexed in its own way,
// so it is made again when another passage takes the first place.
#[test]
fn a_new_first_page_makes_only_the_first_passages_again() {
    let test_dir = TestDir::new().unwrap();
    let (store, ids) = scans(&test_dir, &[("contrato.pdf", 900)]);
    let file_id = ids[0];
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let mut commit = pages_commit(file_id, &[(2, "clausula"), (3, "anexo")]);
    commit.doc_context = Some("outubro".to_string());
    commit_ocr(&store, commit);
    embed_missing(&store, &test_dir, file_id);
    let before = places(&test_dir, file_id);
    let (page_2, page_3) = (before[0].2, before[1].2);
    assert_eq!(full_text(&store, "outubro"), vec![page_2]);

    // Page 1 had no text; now it has.
    commit_ocr(&store, pages_commit(file_id, &[(1, "capa")]));
    let page_1 = places(&test_dir, file_id)[0].2;
    assert_eq!(
        places(&test_dir, file_id),
        vec![(0, 1, page_1), (1, 2, page_2), (2, 3, page_3)]
    );
    assert_eq!(with_vector(&store, file_id), vec![page_3]);
    assert_eq!(full_text(&store, "outubro"), vec![page_1]);
    assert_eq!(full_text(&store, "clausula"), vec![page_2]);

    // Page 1 loses its text again: page 2 is the first one.
    embed_missing(&store, &test_dir, file_id);
    let mut commit = pages_commit(file_id, &[]);
    commit.replaced_pages = vec![1];
    commit_ocr(&store, commit);
    assert_eq!(
        places(&test_dir, file_id),
        vec![(0, 2, page_2), (1, 3, page_3)]
    );
    assert_eq!(with_vector(&store, file_id), vec![page_3]);
    assert_eq!(full_text(&store, "outubro"), vec![page_2]);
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
