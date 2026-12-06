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

const GRACE_SECS: i64 = 24 * 60 * 60;

fn now_secs() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

/// A cut-off no orphan has reached: the grace period has not passed.
fn within_grace() -> i64 {
    now_secs() - GRACE_SECS
}

/// A cut-off every orphan has reached: the grace period has passed.
fn after_grace() -> i64 {
    now_secs() + 10
}

fn sweep_once(store: &Store, older_than_secs: i64, limit: u32) {
    store
        .writer()
        .submit(WriteCommand::SweepCacheOrphans {
            older_than_secs,
            limit,
        })
        .unwrap()
        .wait()
        .unwrap();
}

/// Sweep until nothing is pending at `older_than_secs`; returns the batches.
fn sweep_all(store: &Store, older_than_secs: i64, limit: u32) -> usize {
    let mut batches = 0;
    while store
        .read()
        .unwrap()
        .cache_sweep_pending(older_than_secs)
        .unwrap()
    {
        sweep_once(store, older_than_secs, limit);
        batches += 1;
        assert!(batches < 1_000, "the sweep terminates");
    }
    batches
}

fn vector_of(index: usize) -> Vec<f32> {
    let mut values = vec![0.0; 4];
    values[index % 4] = 1.0;
    values
}

// SPEC-0007-R51, ADR-0065: a deleted file's unshared cache row survives the
// grace period and is pruned after it; its orphan record goes too.
#[test]
fn deleted_file_cache_rows_are_pruned_after_grace() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    let a = corpus.join("a.txt");
    write_file_with_vector(&store, &root_id, &a, "a", "alpha body", vector_of(0))?;
    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id,
            rel_path: "a.txt".into(),
        })?
        .wait()?;
    assert_eq!(cache_count(&test_dir), 1);

    sweep_all(&store, within_grace(), 1_000);
    assert_eq!(cache_count(&test_dir), 1, "kept within the grace period");
    assert_eq!(orphan_count(&test_dir), 1);

    sweep_all(&store, after_grace(), 1_000);
    assert_eq!(cache_count(&test_dir), 0, "pruned after the grace period");
    assert_eq!(orphan_count(&test_dir), 0);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R24/R51: two files share one cache row; deleting one of them
// leaves the row, because the other still references it.
#[test]
fn shared_cache_row_survives_deletion_of_one_copy() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    for name in ["a.txt", "b.txt"] {
        write_file_with_vector(
            &store,
            &root_id,
            &corpus.join(name),
            name,
            "shared body",
            vector_of(1),
        )?;
    }
    assert_eq!(cache_count(&test_dir), 1);
    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id,
            rel_path: "a.txt".into(),
        })?
        .wait()?;
    sweep_all(&store, after_grace(), 1_000);
    assert_eq!(cache_count(&test_dir), 1, "the shared row stays");
    assert_eq!(orphan_count(&test_dir), 0, "its orphan record is settled");
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R28/R51: a delete followed by a create of the same content (an
// unpaired move) references the key again; the sweep must not prune it.
#[test]
fn orphan_referenced_again_is_not_pruned() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("old.txt"),
        "old",
        "moved body",
        vector_of(2),
    )?;
    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id: root_id.clone(),
            rel_path: "old.txt".into(),
        })?
        .wait()?;
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("new.txt"),
        "new",
        "moved body",
        vector_of(2),
    )?;
    sweep_all(&store, after_grace(), 1_000);
    assert_eq!(cache_count(&test_dir), 1, "the re-referenced row stays");
    assert_eq!(orphan_count(&test_dir), 0);
    store.shutdown()?;
    Ok(())
}

// ADR-0065 decision 3: one batch settles at most `limit` orphan records.
#[test]
fn orphan_sweep_is_bounded_per_batch() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    for index in 0..5 {
        let name = format!("f{index}.txt");
        write_file_with_vector(
            &store,
            &root_id,
            &corpus.join(&name),
            &name,
            &format!("body number {index}"),
            vector_of(index),
        )?;
        store
            .writer()
            .submit(WriteCommand::RemovePath {
                root_id: root_id.clone(),
                rel_path: name,
            })?
            .wait()?;
    }
    assert_eq!(orphan_count(&test_dir), 5);

    sweep_once(&store, after_grace(), 2);
    assert_eq!(orphan_count(&test_dir), 3, "one batch settles two records");
    assert_eq!(cache_count(&test_dir), 3);
    assert_eq!(
        sweep_all(&store, after_grace(), 2),
        2,
        "the rest in two more"
    );
    assert_eq!(cache_count(&test_dir), 0);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R51: sweeping again changes nothing and fails nothing.
#[test]
fn orphan_sweep_is_idempotent() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("keep.txt"),
        "keep",
        "kept body",
        vector_of(0),
    )?;
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("gone.txt"),
        "gone",
        "gone body",
        vector_of(1),
    )?;
    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id,
            rel_path: "gone.txt".into(),
        })?
        .wait()?;
    sweep_all(&store, after_grace(), 1_000);
    let state = (cache_count(&test_dir), orphan_count(&test_dir));
    assert_eq!(state, (1, 0));
    sweep_once(&store, after_grace(), 1_000);
    sweep_once(&store, after_grace(), 1_000);
    assert_eq!((cache_count(&test_dir), orphan_count(&test_dir)), state);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R51: a cache row can stop being referenced without a delete. A
// re-embedded unit overwrites its vector entry, and a cache-only write (a
// cross-file window's companion passage) may never be followed by the unit's
// own commit; both must record an orphan, or the row leaks for good.
#[test]
fn overwrite_vector_entry_and_aborted_cache_record_orphans() -> TestResult {
    let test_dir = TestDir::new()?;
    let (store, root_id, corpus) = store_with_corpus(&test_dir);
    let path = corpus.join("note.txt");
    write_file(&store, &root_id, &path, "note", "note body")?;
    let (generation, passage) = {
        let snapshot = store.read()?;
        let generation = snapshot.text().expect("text").generation;
        let file = snapshot
            .file_ids_under_path(&root_id, &path)?
            .into_iter()
            .next()
            .expect("file row");
        let passage = seeky_core::Hydration::ordinal_zero_passages(&snapshot, &[file])?
            .into_iter()
            .flatten()
            .next()
            .expect("passage");
        (generation, passage)
    };
    let unit = seeky_core::UnitRef::Passage(passage);
    let commit = |input: &str| -> TestResult {
        store
            .writer()
            .submit(WriteCommand::CommitEmbeddings {
                generation,
                entries: vec![embedded(unit, input, vector_of(0))],
                jobs_done: Vec::new(),
            })?
            .wait()?;
        Ok(())
    };

    // 1. The same unit embedded twice: the first cache row stops being
    //    referenced by the overwritten vector entry.
    commit("first embedding input")?;
    assert_eq!(cache_count(&test_dir), 1);
    assert_eq!(orphan_count(&test_dir), 0);
    commit("second embedding input")?;
    assert_eq!(cache_count(&test_dir), 2, "both rows exist for now");
    assert_eq!(
        orphan_count(&test_dir),
        1,
        "the overwritten key is recorded"
    );
    sweep_all(&store, after_grace(), 1_000);
    assert_eq!(
        cache_count(&test_dir),
        1,
        "only the row the entry references stays"
    );
    assert_eq!(orphan_count(&test_dir), 0);

    // 2. A cache-only write nothing references: its own commit never lands.
    store
        .writer()
        .submit(WriteCommand::CacheEmbeddings {
            generation,
            entries: vec![("aborted companion input".to_string(), vector_of(1))],
        })?
        .wait()?;
    assert_eq!(cache_count(&test_dir), 2);
    assert_eq!(
        orphan_count(&test_dir),
        1,
        "the cache-only row is recorded as a candidate"
    );
    sweep_all(&store, after_grace(), 1_000);
    assert_eq!(
        cache_count(&test_dir),
        1,
        "an unreferenced pre-warm is reclaimed after the grace period"
    );
    assert_eq!(orphan_count(&test_dir), 0);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R51 (property): whatever files are written and deleted, after any
// sweep every vector entry still finds its cache row.
#[test]
fn sweep_never_deletes_a_referenced_cache_row() {
    use proptest::prelude::*;
    use proptest::test_runner::{Config, TestRunner};

    let mut runner = TestRunner::new(Config {
        cases: 16,
        ..Config::default()
    });
    let ops = prop::collection::vec((0_usize..6, 0_usize..3, any::<bool>()), 1..24);
    runner
        .run(&ops, |ops| {
            let test_dir = TestDir::new().unwrap();
            let (store, root_id, corpus) = store_with_corpus(&test_dir);
            for (file, body, delete) in ops {
                let name = format!("f{file}.txt");
                if delete {
                    store
                        .writer()
                        .submit(WriteCommand::RemovePath {
                            root_id: root_id.clone(),
                            rel_path: name,
                        })
                        .unwrap()
                        .wait()
                        .unwrap();
                } else {
                    write_file_with_vector(
                        &store,
                        &root_id,
                        &corpus.join(&name),
                        &name,
                        &format!("body {body}"),
                        vector_of(body),
                    )
                    .unwrap();
                }
            }
            sweep_all(&store, after_grace(), 3);
            let dangling: i64 = raw(&test_dir)
                .query_row(
                    "SELECT count(*) FROM vector_entries ve
                     JOIN index_instances i ON i.id = ve.instance_id
                     WHERE NOT EXISTS (
                       SELECT 1 FROM embedding_cache c
                       WHERE c.space_key = i.space_key AND c.embed_key = ve.embed_key)",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            store.shutdown().unwrap();
            prop_assert_eq!(dangling, 0);
            Ok(())
        })
        .unwrap();
}
