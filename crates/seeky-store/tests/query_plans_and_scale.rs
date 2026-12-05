//! Regression tests for SQLite query plans, bind-variable scale limits,
//! N+1 elimination, and RemoveRoot cache cleanup.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    FileId, FileSet, FilenameQuery, LexicalQuery, Modality, PassageId, QueryVector, UnitFilter,
    UnitRef,
};
use seeky_store::WriteCommand;

fn explain_plan(conn: &rusqlite::Connection, sql: &str) -> String {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    stmt.query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .map(|row| row.unwrap())
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn large_file_set_exceeding_sqlite_variable_limit_does_not_fail_search() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    let path = corpus.join("target-report.txt");
    write_file_with_vector(
        &store,
        &root_id,
        &path,
        "target-report",
        "quarterly budget summary for local search",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;

    let snapshot = store.read()?;
    let file_id = snapshot
        .file_ids_under_path(&root_id, &path)?
        .into_iter()
        .next()
        .expect("file id");

    // 33,000 IDs exceeds SQLite's default SQLITE_MAX_VARIABLE_NUMBER (32,766).
    let mut ids: Vec<FileId> = (100_000..133_000).map(FileId).collect();
    ids.push(file_id);
    let large_filter = FileSet::new(ids);
    let filter = UnitFilter::Files(&large_filter);

    let lexical = snapshot
        .lexical()?
        .expect("lexical")
        .search(
            &LexicalQuery {
                text: "quarterly".into(),
            },
            filter,
            10,
        )
        .expect("lexical search with >32766 allowed files must succeed");
    assert_eq!(lexical.len(), 1);

    let filename = snapshot
        .filename()?
        .expect("filename")
        .search(
            &FilenameQuery {
                text: "target".into(),
            },
            filter,
            10,
        )
        .expect("filename search with >32766 allowed files must succeed");
    assert_eq!(filename.len(), 1);

    let vector_index = snapshot.vector(Modality::Text)?.expect("vector");
    let vector = vector_index
        .search(
            &QueryVector {
                space_key: vector_index.space().space_key.as_str(),
                values: &[1.0, 0.0, 0.0, 0.0],
            },
            filter,
            10,
        )
        .expect("vector search with >32766 allowed files must succeed");
    assert_eq!(vector.len(), 1);
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

#[test]
fn hot_queries_use_covering_indexes_not_full_table_scans() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.shutdown()?;

    let conn = raw(&test_dir);
    let df_plan = explain_plan(
        &conn,
        "SELECT text_hash, COUNT(DISTINCT file_id) FROM passages
         WHERE text_hash IN (x'01', x'02') GROUP BY text_hash",
    );
    assert!(
        df_plan.contains("idx_passages_text_hash"),
        "passage_document_frequencies must use idx_passages_text_hash, got: {df_plan}"
    );

    let indexed_at_plan = explain_plan(&conn, "SELECT MAX(indexed_at) FROM files");
    assert!(
        indexed_at_plan.contains("idx_files_indexed_at"),
        "last_indexed_at must use idx_files_indexed_at, got: {indexed_at_plan}"
    );

    let lang_plan = explain_plan(
        &conn,
        "SELECT DISTINCT language FROM files WHERE language IS NOT NULL AND language != '' ORDER BY language",
    );
    assert!(
        lang_plan.contains("idx_files_language"),
        "document_languages must use idx_files_language, got: {lang_plan}"
    );

    let vec_delete_plan = explain_plan(
        &conn,
        "DELETE FROM vector_entries WHERE instance_id = 1 AND unit_kind = 'passage' AND unit_id = 1",
    );
    assert!(
        vec_delete_plan.contains("SEARCH vector_entries USING PRIMARY KEY"),
        "vector delete must seek PK, got: {vec_delete_plan}"
    );
    Ok(())
}

#[test]
fn instant_stage_queries_avoid_full_table_scans() -> TestResult {
    // SPEC-0007-R49/S2 hardening: the filename join reaches ordinal-0 passages
    // through the partial index instead of scanning every passage.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.shutdown()?;
    let conn = raw(&test_dir);
    let plan = explain_plan(
        &conn,
        "SELECT f.id FROM passages p
         JOIN files f ON f.id = p.file_id
         WHERE p.ordinal = 0 AND instr(lower(f.title), 'report') > 0
         ORDER BY f.modified DESC, f.title, p.id LIMIT 20",
    );
    assert!(
        !plan.contains("SCAN passages"),
        "filename lookup must not scan every passage, got: {plan}"
    );
    assert!(
        plan.contains("idx_passages_ordinal_zero"),
        "filename lookup must use the ordinal-0 index, got: {plan}"
    );
    Ok(())
}

#[test]
fn hydration_batches_passage_reads() -> TestResult {
    // One `IN (...)` statement hydrates every requested passage.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    for index in 0..80 {
        write_file(
            &store,
            &root_id,
            &corpus.join(format!("doc-{index}.txt")),
            &format!("doc-{index}"),
            &format!("passage body {index}"),
        )?;
    }
    let snapshot = store.read()?;
    let ids: Vec<PassageId> = (0..80)
        .filter_map(|index| {
            snapshot
                .file_ids_under_path(&root_id, &corpus.join(format!("doc-{index}.txt")))
                .ok()
                .and_then(|files| files.into_iter().next())
        })
        .filter_map(|file| {
            seeky_core::Hydration::ordinal_zero_passages(&snapshot, &[file])
                .ok()
                .and_then(|mut passages| passages.pop().flatten())
        })
        .collect();
    assert_eq!(ids.len(), 80);
    let hydrated = seeky_core::Hydration::hydrate(&snapshot, &ids)?;
    assert_eq!(hydrated.len(), 80);
    assert_eq!(hydrated[0].chunk_id, ids[0].0);
    assert_eq!(hydrated[79].chunk_id, ids[79].0);
    Ok(())
}

#[test]
fn remove_root_prunes_unshared_embedding_cache_and_keeps_shared_entries() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let root_a_dir = test_dir.join("root-a");
    let root_b_dir = test_dir.join("root-b");
    std::fs::create_dir_all(&root_a_dir)?;
    std::fs::create_dir_all(&root_b_dir)?;
    let root_a = add_root(&store, &root_a_dir)?;
    let root_b = add_root(&store, &root_b_dir)?;

    let shared_text = "shared passage kept by root b";
    let unique_text = "unique passage only in root a";
    write_file_with_vector(
        &store,
        &root_a,
        &root_a_dir.join("unique.txt"),
        "unique",
        unique_text,
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    write_file_with_vector(
        &store,
        &root_a,
        &root_a_dir.join("shared.txt"),
        "shared",
        shared_text,
        vec![0.0, 1.0, 0.0, 0.0],
    )?;
    write_file_with_vector(
        &store,
        &root_b,
        &root_b_dir.join("shared.txt"),
        "shared",
        shared_text,
        vec![0.0, 1.0, 0.0, 0.0],
    )?;

    let cache_before: i64 =
        raw(&test_dir).query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))?;
    assert_eq!(cache_before, 2);

    store
        .writer()
        .submit(WriteCommand::RemoveRoot { id: root_a })?
        .wait()?;

    let cache_after: i64 =
        raw(&test_dir).query_row("SELECT COUNT(*) FROM embedding_cache", [], |row| row.get(0))?;
    assert_eq!(
        cache_after, 1,
        "unshared embedding_cache rows of the removed root must be pruned while shared rows stay"
    );
    store.shutdown()?;
    Ok(())
}

#[test]
fn coverage_handles_multiple_vector_instances_without_overcounting() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    let path = corpus.join("multi.txt");
    write_file_with_vector(
        &store,
        &root_id,
        &path,
        "multi",
        "single passage body",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    // Add a second vector instance linked to the same active generation with
    // the same passage indexed in both instances.
    let ext_id = install_external_vector_instance(&test_dir, &store)?;
    {
        let conn = raw(&test_dir);
        let (passage_id, embed_key): (i64, Vec<u8>) = conn.query_row(
            "SELECT unit_id, embed_key FROM vector_entries LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        conn.execute(
            "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
             VALUES (?1, 'passage', ?2, ?3)",
            rusqlite::params![ext_id, passage_id, embed_key],
        )?;
    }

    let snapshot = store.read()?;
    let text = snapshot
        .coverage()?
        .into_iter()
        .find(|entry| entry.channel.0 == "text")
        .expect("text coverage");
    assert_eq!(text.passages_total, 1);
    assert_eq!(text.passages_embedded, 1);
    assert_eq!(text.files_complete, 1);
    assert_eq!(text.files_partial, 0);
    drop(snapshot);
    let _ = (PassageId(0), UnitRef::Passage(PassageId(0)));
    store.shutdown()?;
    Ok(())
}
