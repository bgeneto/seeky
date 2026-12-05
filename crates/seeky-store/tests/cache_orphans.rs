//! Embedding-cache orphans: the schema step that records them and the sweep
//! that reclaims unreferenced cache rows after the grace period
//! (SPEC-0007-R51, ADR-0065, SPEC-0006 schema step 10).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_store::{Store, WriteCommand};
use std::path::PathBuf;

fn has_object(test_dir: &TestDir, kind: &str, name: &str) -> bool {
    raw(test_dir)
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = ?1 AND name = ?2",
            rusqlite::params![kind, name],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

fn has_orphan_schema(test_dir: &TestDir) -> bool {
    has_object(test_dir, "table", "embedding_cache_orphans")
        && has_object(test_dir, "index", "idx_embedding_cache_orphans_age")
        && has_object(test_dir, "index", "idx_vector_entries_embed_key")
}

fn user_version(test_dir: &TestDir) -> i64 {
    raw(test_dir)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

// SPEC-0006-R2/R3 (step 10), SPEC-0007-R51: a new store has the orphan table
// and both indexes; a v9 store gains them on open, and opening again changes
// nothing.
#[test]
fn schema_upgrade_adds_cache_orphans_and_embed_key_index() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.shutdown()?;
    assert!(has_orphan_schema(&test_dir), "a new store has step 10");

    raw(&test_dir).execute_batch(
        "DROP INDEX idx_vector_entries_embed_key;
         DROP INDEX idx_embedding_cache_orphans_age;
         DROP TABLE embedding_cache_orphans;
         PRAGMA user_version = 9;",
    )?;
    let store = open(&test_dir)?;
    store.shutdown()?;
    assert!(has_orphan_schema(&test_dir), "the v9 store was upgraded");
    assert_eq!(
        user_version(&test_dir),
        i64::from(seeky_store::LATEST_SCHEMA_VERSION)
    );

    // Idempotent: a second open of the upgraded store is a no-op.
    let store = open(&test_dir)?;
    store.shutdown()?;
    assert!(has_orphan_schema(&test_dir));
    assert_eq!(
        user_version(&test_dir),
        i64::from(seeky_store::LATEST_SCHEMA_VERSION)
    );
    Ok(())
}

fn orphan_count(test_dir: &TestDir) -> i64 {
    raw(test_dir)
        .query_row("SELECT count(*) FROM embedding_cache_orphans", [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn cache_count(test_dir: &TestDir) -> i64 {
    raw(test_dir)
        .query_row("SELECT count(*) FROM embedding_cache", [], |row| row.get(0))
        .unwrap()
}

/// A store with a promoted 4-d text generation and one root at `corpus/`.
fn store_with_corpus(test_dir: &TestDir) -> (Store, String, PathBuf) {
    let store = open(test_dir).unwrap();
    store.ensure_text_generation(semantic_recipe(4)).unwrap();
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root_id = add_root(&store, &corpus).unwrap();
    (store, root_id, corpus)
}

// SPEC-0007-R51: deleting a file, removing its path, or re-committing it with
// new content records the released cache key; nothing is pruned yet.
#[test]
fn vector_deletes_record_cache_orphans() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    let a = corpus.join("a.txt");
    let b = corpus.join("b.txt");
    write_file_with_vector(
        &store,
        &root_id,
        &a,
        "a",
        "alpha body",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    write_file_with_vector(
        &store,
        &root_id,
        &b,
        "b",
        "beta body",
        vec![0.0, 1.0, 0.0, 0.0],
    )?;
    assert_eq!(orphan_count(&test_dir), 0);

    // A re-commit with new content re-chunks and releases the old key.
    write_file(&store, &root_id, &a, "a", "alpha rewritten")?;
    assert_eq!(orphan_count(&test_dir), 1, "re-chunk releases one key");

    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id: root_id.clone(),
            rel_path: "b.txt".into(),
        })?
        .wait()?;
    assert_eq!(
        orphan_count(&test_dir),
        2,
        "a removed path releases its key"
    );
    assert_eq!(
        cache_count(&test_dir),
        2,
        "the cache rows wait for the sweep"
    );

    // Root removal prunes at once and records nothing (ADR-0065 decision 4).
    write_file_with_vector(
        &store,
        &root_id,
        &a,
        "a",
        "gamma body",
        vec![0.0, 0.0, 1.0, 0.0],
    )?;
    let before = orphan_count(&test_dir);
    store
        .writer()
        .submit(WriteCommand::RemoveRoot { id: root_id })?
        .wait()?;
    assert!(
        orphan_count(&test_dir) <= before,
        "RemoveRoot adds no orphan"
    );
    store.shutdown()?;
    Ok(())
}
