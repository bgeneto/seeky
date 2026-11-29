//! PoC -> v2 migration tests (SPEC-0006-R4, R5).
//!
//! The PoC database is built from the frozen DDL fixture in
//! `tests/fixtures/poc-v1.sql`, never from the current schema code.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;

#[test]
fn poc_db_migrates_without_loss() -> TestResult {
    // SPEC-0006-R4
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let store = open(&test_dir)?;
    let snapshot = store.read()?;

    // Roots keep identity and watch state.
    let roots = snapshot.list_roots()?;
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, "root-1");
    assert_eq!(roots[0].documents, 4);
    assert!(roots[0].watch_enabled);

    // Documents become files with their PoC DocId and a root-relative path.
    let connection = raw(&test_dir);
    let rows: Vec<(String, String, String, i64, i64)> = {
        let mut statement = connection
            .prepare("SELECT doc_id, rel_path, title, size, modified_ns FROM files ORDER BY id")
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].0, "doc-0");
    assert_eq!(rows[0].1, "renewal.txt");
    assert_eq!(rows[0].2, "renewal");
    assert_eq!(rows[0].4, 1_700_000_000_000_000_000);
    assert!(!rows[0].1.contains('\\'), "rel_path uses '/' separators");

    // Chunks keep their IDs as passages under the PoC chunking.
    let chunking: (i64, String) = connection
        .query_row("SELECT id, chunking_key FROM chunkings", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(chunking.1, "poc-v1");
    let passages: Vec<(i64, i64, String)> = {
        let mut statement = connection
            .prepare("SELECT id, ordinal, text FROM passages ORDER BY id")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(passages.len(), 4);
    assert_eq!(passages[0].0, 1, "the first PoC chunk id is preserved");
    assert_eq!(passages[0].1, 0);
    assert!(passages[0].2.contains("renewal"));

    // Document text survives in `file_contents`.
    let contents: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM file_contents WHERE text LIKE '%renewal%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(contents, 1);

    // Settings survive; the always-present channel and generation exist.
    let backend = snapshot.get_setting("backend")?;
    assert_eq!(backend.as_deref(), Some("cpu"));
    let generation = snapshot.text().expect("active text generation");
    assert!(generation.lexical.is_ready());
    assert!(generation.filename.is_ready());
    assert!(generation.vectors.is_empty());
    assert_eq!(generation.space_key, None);
    Ok(())
}

#[test]
fn poc_migration_preserves_lexical_and_filename_results() -> TestResult {
    // SPEC-0006-R4: identical ranked units and scores.
    let test_dir = TestDir::new()?;
    let db_path = seed_poc(&test_dir);
    let queries = [
        "renewal",
        "contract renewal",
        "budget",
        "atlas",
        "notice",
        "zzznoresult",
    ];
    let mut before = Vec::new();
    for query in queries {
        let terms: Vec<String> = query
            .split(|character: char| !character.is_alphanumeric())
            .filter(|term| term.chars().count() >= 2)
            .map(|term| format!("\"{term}\"*"))
            .collect();
        let fts = terms.join(" OR ");
        before.push((
            poc_bm25(&db_path, &fts, 20),
            poc_filename(&db_path, query, 20),
        ));
    }

    let store = open(&test_dir)?;
    let snapshot = store.read()?;
    for (index, query) in queries.iter().enumerate() {
        let terms: Vec<String> = query
            .split(|character: char| !character.is_alphanumeric())
            .filter(|term| term.chars().count() >= 2)
            .map(|term| format!("\"{term}\"*"))
            .collect();
        let fts = terms.join(" OR ");
        let lexical: Vec<(i64, f64)> = if fts.is_empty() {
            Vec::new()
        } else {
            lexical_bm25(&snapshot, &fts, 20)?
        };
        let filename = filename_passage_ids(&snapshot, query, 20)?;
        assert_eq!(
            lexical.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            before[index]
                .0
                .iter()
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            "lexical ranking changed for {query:?}"
        );
        for ((_, expected), (_, actual)) in before[index].0.iter().zip(&lexical) {
            // SPEC-0006 section 4.4 fixes the trait score at f32, so the PoC
            // f64 value is compared exactly at that precision.
            assert!(
                f64::from(*expected as f32) == *actual,
                "lexical score changed for {query:?}: {expected} vs {actual}"
            );
        }
        assert_eq!(
            filename, before[index].1,
            "filename ranking changed for {query:?}"
        );
    }
    Ok(())
}

#[test]
fn poc_vectors_are_not_imported() -> TestResult {
    // SPEC-0006-R5: PoC embeddings are dropped, never carried into a space.
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
    let store = open(&test_dir)?;
    drop(store);
    let connection = raw(&test_dir);
    let embeddings_table: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'embeddings'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(embeddings_table, 0);
    for table in ["vector_entries", "embedding_cache", "index_outbox"] {
        let rows: i64 = connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0, "{table} must stay empty after migration");
    }
    let vector_instances: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_instances WHERE kind = 'vector'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(vector_instances, 0);
    Ok(())
}

#[test]
fn the_text_channel_and_generation_are_created_once() -> TestResult {
    // SPEC-0006 section 4.2 PoC mapping: channel `text`, generation 1 active.
    let test_dir = TestDir::new()?;
    seed_poc(&test_dir);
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
    assert_eq!(fts_units, 4);
    Ok(())
}
