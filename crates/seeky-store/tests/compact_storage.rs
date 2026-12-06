//! Compact schema v11 tests (SPEC-0006-R41, R42; SPEC-0007-R53, R54;
//! ADR-0066).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{Bm25Parameters, Coverage, LexicalQuery, UnitFilter};
use seeky_store::WriteCommand;

fn scalar<T>(connection: &rusqlite::Connection, sql: &str) -> T
where
    T: rusqlite::types::FromSql,
{
    connection
        .query_row(sql, [], |row| row.get::<_, T>(0))
        .unwrap()
}

#[test]
fn embedding_cache_is_rowid_table_without_overflow_for_384d_f16() -> TestResult {
    // SPEC-0006-R41: 8 KiB pages, a rowid cache, and inline 768-byte vectors.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.shutdown()?;
    let connection = raw(&test_dir);
    assert_eq!(scalar::<i64>(&connection, "PRAGMA page_size"), 8192);
    assert_eq!(scalar::<i64>(&connection, "PRAGMA auto_vacuum"), 2);
    let ddl: String = connection
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'embedding_cache'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!ddl.to_uppercase().contains("WITHOUT ROWID"));
    assert!(ddl.contains("UNIQUE (space_key, embed_key)"));
    let pages_before: i64 = scalar(&connection, "PRAGMA page_count");
    let vector = vec![0_u8; 384 * 2];
    for row in 0..200_i64 {
        connection
            .execute(
                "INSERT INTO embedding_cache(
                   space_key, embed_key, encoding, dimension, vector, created_at
                 ) VALUES ('space', ?1, 'f16le', 384, ?2, 0)",
                rusqlite::params![row.to_le_bytes().to_vec(), vector],
            )
            .unwrap();
    }
    let pages_after: i64 = scalar(&connection, "PRAGMA page_count");
    assert!(
        pages_after - pages_before < 30,
        "200 × 768-byte vectors must pack, not spill: {} pages",
        pages_after - pages_before
    );
    let file_contents: i64 = scalar(
        &connection,
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'file_contents'",
    );
    assert_eq!(file_contents, 0);
    Ok(())
}

#[test]
fn contentless_delete_fts5_deletes_rebuilds_and_scores_custom_bm25() -> TestResult {
    // SPEC-0006-R23/R42: delete by rowid, rebuild from compressed passages,
    // and the explicit BM25 pair.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let path = root.join("note.txt");
    write_file(
        &store,
        &root_id,
        &path,
        "note",
        "renewal contract renewal budget",
    )?;

    let query = LexicalQuery {
        text: "\"renew\"*".to_string(),
    };
    let snapshot = store.read()?;
    let lexical = snapshot.lexical()?.expect("lexical index");
    let default_hits = lexical.search(&query, UnitFilter::All, 10)?;
    assert_eq!(default_hits.len(), 1);
    let explicit = lexical.search_with_bm25(
        &query,
        Some(Bm25Parameters::FTS5_DEFAULT),
        UnitFilter::All,
        10,
    )?;
    assert_eq!(explicit.len(), 1);
    assert!(
        (default_hits[0].score - explicit[0].score).abs() < 1e-9,
        "the Rust term counter matches FTS5 for the default pair: {} vs {}",
        default_hits[0].score,
        explicit[0].score
    );
    let tuned = lexical.search_with_bm25(
        &query,
        Some(Bm25Parameters { k1: 0.0, b: 0.0 }),
        UnitFilter::All,
        10,
    )?;
    assert_eq!(tuned.len(), 1);
    assert!(tuned[0].score.is_finite() && tuned[0].score > 0.0);
    drop(snapshot);

    let file = store
        .read()?
        .file_id_by_rel_path(&root_id, "note.txt")?
        .expect("file id");
    store
        .writer()
        .submit(WriteCommand::DeleteFile(file))?
        .wait()?;
    let snapshot = store.read()?;
    assert!(
        snapshot
            .lexical()?
            .expect("lexical")
            .search(&query, UnitFilter::All, 10)?
            .is_empty(),
        "contentless DELETE removes the row"
    );
    drop(snapshot);

    write_file(
        &store,
        &root_id,
        &path,
        "note",
        "renewal contract renewal budget",
    )?;
    // Remove the FTS rows behind the writer's back; the rebuild must restore
    // them from `passages.text_zstd`.
    {
        let connection = raw(&test_dir);
        connection
            .execute_batch("DELETE FROM lexical_fts_1;")
            .unwrap();
    }
    let snapshot = store.read()?;
    assert!(
        snapshot
            .lexical()?
            .expect("lexical")
            .search(&query, UnitFilter::All, 10)?
            .is_empty()
    );
    drop(snapshot);
    store
        .writer()
        .submit(WriteCommand::RebuildLexical)?
        .wait()?;
    let snapshot = store.read()?;
    assert_eq!(
        snapshot
            .lexical()?
            .expect("lexical")
            .search(&query, UnitFilter::All, 10)?
            .len(),
        1,
        "the rebuild streams decompressed passages"
    );
    Ok(())
}

#[test]
fn idle_incremental_vacuum_reclaims_freed_pages() -> TestResult {
    // SPEC-0007-R54: bounded incremental vacuum after an idle sweep.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    {
        let connection = raw(&test_dir);
        connection
            .execute_batch(
                "CREATE TABLE scratch(value BLOB);
                 WITH RECURSIVE rows(n) AS (
                   SELECT 1 UNION ALL SELECT n + 1 FROM rows WHERE n < 3000
                 )
                 INSERT INTO scratch SELECT randomblob(7000) FROM rows;",
            )
            .unwrap();
        connection.execute_batch("DROP TABLE scratch;").unwrap();
    }
    let freed: i64 = {
        let connection = raw(&test_dir);
        scalar(&connection, "PRAGMA freelist_count")
    };
    assert!(freed > 0, "deleting the table leaves freelist pages");
    store
        .writer()
        .submit(WriteCommand::IncrementalVacuum { pages: 100_000 })?
        .wait()?;
    let connection = raw(&test_dir);
    let remaining: i64 = scalar(&connection, "PRAGMA freelist_count");
    assert_eq!(remaining, 0, "the bounded vacuum releases the freelist");
    Ok(())
}

// SPEC-0007-R54: the bounded vacuum asks for the whole budget in one statement.
// A build that honours the page count releases it there, a zero budget touches
// nothing at all, and the pages released never exceed the pages requested.
#[test]
fn incremental_vacuum_reclaims_freelist_without_redundant_statements() -> TestResult {
    let test_dir = TestDir::new()?;
    let statements = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let hooks = seeky_store::TestHooks {
        vacuum_statements: Some(statements.clone()),
        ..seeky_store::TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    {
        let connection = raw(&test_dir);
        connection.execute_batch(
            "CREATE TABLE scratch(value BLOB);
             WITH RECURSIVE rows(n) AS (
               SELECT 1 UNION ALL SELECT n + 1 FROM rows WHERE n < 3000
             )
             INSERT INTO scratch SELECT randomblob(7000) FROM rows;",
        )?;
        connection.execute_batch("DROP TABLE scratch;")?;
    }
    let freed: i64 = {
        let connection = raw(&test_dir);
        scalar(&connection, "PRAGMA freelist_count")
    };
    assert!(freed > 16, "deleting the table leaves freelist pages");

    // A zero budget releases nothing and issues no statement.
    statements.store(0, std::sync::atomic::Ordering::SeqCst);
    store
        .writer()
        .submit(WriteCommand::IncrementalVacuum { pages: 0 })?
        .wait()?;
    assert_eq!(
        statements.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "a zero budget costs no statement"
    );
    let unchanged: i64 = {
        let connection = raw(&test_dir);
        scalar(&connection, "PRAGMA freelist_count")
    };
    assert_eq!(unchanged, freed, "a zero budget reclaims nothing");

    // Eight pages released for eight requested, and never more.
    statements.store(0, std::sync::atomic::Ordering::SeqCst);
    store
        .writer()
        .submit(WriteCommand::IncrementalVacuum { pages: 8 })?
        .wait()?;
    let after: i64 = {
        let connection = raw(&test_dir);
        scalar(&connection, "PRAGMA freelist_count")
    };
    assert_eq!(after, freed - 8, "exactly the requested budget is released");
    let issued = statements.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        (1..=8).contains(&issued),
        "eight pages cost at most eight statements, not a fixed budget loop: {issued}"
    );

    // Nothing left to free: no further statement.
    statements.store(0, std::sync::atomic::Ordering::SeqCst);
    store
        .writer()
        .submit(WriteCommand::IncrementalVacuum { pages: 8 })?
        .wait()?;
    let drained: i64 = {
        let connection = raw(&test_dir);
        scalar(&connection, "PRAGMA freelist_count")
    };
    let released = after - drained;
    assert_eq!(released, 8, "the second request releases its budget too");
    let issued = statements.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        (1..=u64::try_from(released).unwrap_or(0)).contains(&issued),
        "no statement without a page: {issued} statements released {released} pages"
    );
    store.shutdown()?;
    Ok(())
}

#[test]
fn commit_file_segment_uses_coverage_chars_not_document_text() -> TestResult {
    // SPEC-0007-R53: the second segment's offset starts after the recorded
    // character cursor, not after a stored document copy.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let path = root.join("cursor.txt");
    let first = "cursor first";
    let mut coverage = Coverage::complete();
    coverage.chars_indexed = first.chars().count() as u64;
    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file: file_record(&root_id, &path, "cursor", first),
            passages: passages(first),
            coverage,
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let second = "cursor second";
    let mut coverage = Coverage::complete();
    coverage.chars_indexed = second.chars().count() as u64;
    store
        .writer()
        .submit(WriteCommand::CommitFileSegment {
            file: file_record(&root_id, &path, "cursor", second),
            passages: passages(second),
            coverage,
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let connection = raw(&test_dir);
    let start: i64 = connection.query_row(
        "SELECT start_offset FROM passages ORDER BY ordinal DESC LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(start, first.chars().count() as i64 + 1);
    Ok(())
}

#[test]
fn incremental_ocr_tracks_extracted_chars_without_file_contents() -> TestResult {
    // SPEC-0007-R53: the segment cursor and preview use stored metadata only.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let path = root.join("partial.txt");
    let first = "alpha beta";
    let mut coverage = Coverage::complete();
    coverage.chars_indexed = first.chars().count() as u64;
    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file: file_record(&root_id, &path, "partial", first),
            passages: passages(first),
            coverage,
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let second = "gamma delta";
    let mut coverage = Coverage::complete();
    coverage.chars_indexed = second.chars().count() as u64;
    store
        .writer()
        .submit(WriteCommand::CommitFileSegment {
            file: file_record(&root_id, &path, "partial", second),
            passages: passages(second),
            coverage,
            pending_job: None,
            jobs_done: Vec::new(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    let file = snapshot
        .file_id_by_rel_path(&root_id, "partial.txt")?
        .expect("file id");
    let doc_id: String = {
        let connection = raw(&test_dir);
        connection
            .query_row("SELECT doc_id FROM files WHERE id = ?1", [file.0], |row| {
                row.get(0)
            })
            .unwrap()
    };
    let document = snapshot.document(&doc_id)?.expect("document");
    assert_eq!(document.content, format!("{first}\n{second}"));
    let extracted: i64 = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT extracted_chars FROM file_coverage WHERE file_id = ?1",
                [file.0],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert!(extracted >= (first.chars().count() + second.chars().count()) as i64);
    let file_contents: i64 = {
        let connection = raw(&test_dir);
        scalar(
            &connection,
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'file_contents'",
        )
    };
    assert_eq!(file_contents, 0);
    Ok(())
}

#[test]
fn document_preview_reconstructs_overlapping_passages_without_file_contents() -> TestResult {
    // SPEC-0006-R42: the preview comes from ordered decompressed passages.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let root_id = add_root(&store, &root)?;
    let path = root.join("overlap.txt");
    write_file(&store, &root_id, &path, "overlap", "abcdefghij")?;
    let snapshot = store.read()?;
    let store_file = snapshot
        .file_id_by_rel_path(&root_id, "overlap.txt")?
        .expect("file id");
    let doc_id: String = {
        let connection = raw(&test_dir);
        connection
            .query_row(
                "SELECT doc_id FROM files WHERE id = ?1",
                [store_file.0],
                |row| row.get(0),
            )
            .unwrap()
    };
    drop(snapshot);
    {
        let connection = raw(&test_dir);
        connection
            .execute("DELETE FROM passages WHERE file_id = ?1", [store_file.0])
            .unwrap();
        for (id, text, start, end) in [
            (9_001_i64, "abcdefghij", 0_i64, 10_i64),
            (9_002, "fghijklmno", 5, 15),
            (9_003, "klmnopqrst", 10, 20),
        ] {
            connection
                .execute(
                    "INSERT INTO passages(
                       id, file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset
                     ) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        id,
                        store_file.0,
                        id - 9_001,
                        zstd::bulk::compress(text.as_bytes(), 3).unwrap(),
                        start,
                        end
                    ],
                )
                .unwrap();
        }
    }
    let snapshot = store.read()?;
    assert_eq!(
        snapshot.document(&doc_id)?.expect("document").content,
        "abcdefghijklmnopqrst"
    );
    Ok(())
}

#[test]
fn v11_open_prunes_quarantine_and_recreate_cleans_index_dir() -> TestResult {
    let test_dir = TestDir::new()?;
    let data_dir = test_dir.data_dir();
    let quarantine = data_dir.join("quarantine");
    std::fs::create_dir_all(&quarantine)?;
    std::fs::write(quarantine.join("old.db"), b"retired backup")?;

    let store = open(&test_dir)?;
    assert!(
        !quarantine.exists(),
        "opening a v11 store prunes any leftover quarantine directory"
    );
    store.shutdown()?;

    let stale_component = data_dir.join("index/components/stale");
    std::fs::create_dir_all(&stale_component)?;
    std::fs::write(stale_component.join("v0.rows"), b"stale payload")?;
    let stamp = data_dir.join(".clean-shutdown");
    std::fs::write(&stamp, b"stale stamp")?;

    seeky_store::Store::quarantine_and_recreate(&config(&test_dir))?;
    assert!(
        !data_dir.join("index").exists(),
        "quarantine_and_recreate removes the stale index directory"
    );
    assert!(
        !stamp.exists(),
        "quarantine_and_recreate removes the stale clean-shutdown stamp"
    );
    Ok(())
}
