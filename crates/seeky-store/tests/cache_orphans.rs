//! Embedding-cache orphans: the schema step that records them and the sweep
//! that reclaims unreferenced cache rows after the grace period
//! (SPEC-0007-R51, ADR-0065, SPEC-0006 schema step 10).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;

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
