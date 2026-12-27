//! Data files have no vectors (ADR-0116, SPEC-0006-R81): their rows are
//! complete without them, no build targets them, no promotion waits for them,
//! and the vectors of an older version leave in the background.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use common::{
    FakeExternal, TestDir, TestResult, add_root, embedded, open, open_with, raw, recount,
    semantic_recipe, write_file,
};
use seeky_core::{
    BackendChoice, ChannelId, GenerationConflict, GenerationId, GenerationRecipe, Metric, UnitRef,
};
use seeky_store::{
    CountingPace, DATA_VECTOR_BATCH, FLAT_INT8_MMAP, Store, StoreError, TestHooks, WriteCommand,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DIMENSION: u32 = 4;

/// A recipe of the production vector backend, which lives outside SQLite, in
/// the space of one model.
fn flat_recipe(space: &str) -> GenerationRecipe {
    let mut recipe = semantic_recipe(DIMENSION);
    recipe.space.as_mut().expect("a space").space_id = space.to_string();
    recipe.vectors[0].backend = BackendChoice {
        backend: FLAT_INT8_MMAP.into(),
        backend_version: 1,
        config: "{\"probe_floor\":64,\"probe_multiplier\":4}".into(),
    };
    recipe.vectors[0].encoding = "int8".into();
    recipe.vectors[0].metric = Metric::Dot;
    recipe
}

/// Files of `lines` passages each, in one root of an open store.
fn write_files(
    test_dir: &TestDir,
    store: &Store,
    files: &[(&str, usize)],
) -> Result<(), Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(store, &corpus)?;
    for (name, lines) in files {
        let content: Vec<String> = (0..*lines)
            .map(|line| format!("{name} passage {line}"))
            .collect();
        write_file(store, &root, &corpus.join(name), name, &content.join("\n"))?;
    }
    Ok(())
}

fn passage_ids(test_dir: &TestDir, name: &str) -> Vec<i64> {
    let connection = raw(test_dir);
    let mut statement = connection
        .prepare(
            "SELECT p.id FROM passages p JOIN files f ON f.id = p.file_id
             WHERE f.title = ?1 ORDER BY p.id",
        )
        .unwrap();
    statement
        .query_map([name], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Commit one vector for every passage of `names`, as the semantic lane of an
/// older version did for data files too.
fn embed(
    test_dir: &TestDir,
    store: &Store,
    generation: GenerationId,
    names: &[&str],
) -> TestResult {
    let entries = names
        .iter()
        .flat_map(|name| passage_ids(test_dir, name))
        .map(|id| {
            embedded(
                UnitRef::Passage(seeky_core::PassageId(id)),
                &format!("input {id}"),
                vec![1.0, 0.5, 0.25, (id % 7) as f32 / 7.0],
            )
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

fn active(store: &Store) -> GenerationId {
    store
        .generation_status()
        .unwrap()
        .into_iter()
        .find(|status| status.channel == ChannelId::text())
        .and_then(|status| status.active)
        .expect("an active text generation")
}

fn begin(store: &Store, recipe: GenerationRecipe) -> Result<GenerationId, StoreError> {
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))?
        .wait()?;
    Ok(store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == ChannelId::text())
        .and_then(|status| status.building)
        .expect("a building generation"))
}

fn promote(store: &Store, generation: GenerationId) -> Result<(), StoreError> {
    store
        .writer()
        .submit(WriteCommand::Promote(generation))?
        .wait()?;
    Ok(())
}

/// `(embedded, complete)` of one file's status row in one generation.
fn row(test_dir: &TestDir, generation: GenerationId, name: &str) -> (i64, bool) {
    raw(test_dir)
        .query_row(
            "SELECT s.embedded, s.complete FROM file_semantic s
             JOIN files f ON f.id = s.file_id
             WHERE s.generation_id = ?1 AND f.title = ?2",
            rusqlite::params![generation.0, name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

/// Every vector entry of the named files, with its cache key.
fn vectors_of(test_dir: &TestDir, name: &str) -> Vec<(i64, i64, Vec<u8>)> {
    let connection = raw(test_dir);
    let mut statement = connection
        .prepare(
            "SELECT v.instance_id, v.unit_id, v.embed_key FROM vector_entries v
             JOIN passages p ON p.id = v.unit_id AND v.unit_kind = 'passage'
             JOIN files f ON f.id = p.file_id
             WHERE f.title = ?1 ORDER BY 1, 2",
        )
        .unwrap();
    statement
        .query_map([name], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn count(test_dir: &TestDir, sql: &str) -> i64 {
    raw(test_dir).query_row(sql, [], |row| row.get(0)).unwrap()
}

// SPEC-0006-R81: the row is complete when the passages are committed, with a
// model and without one.
#[test]
fn a_data_file_is_complete_without_vectors() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(DIMENSION))?;
    write_files(&test_dir, &store, &[("report.json", 3), ("notes.txt", 2)])?;
    let generation = active(&store);

    assert_eq!(row(&test_dir, generation, "report.json"), (0, true));
    assert_eq!(row(&test_dir, generation, "notes.txt"), (0, false));
    let coverage = store.read()?.coverage()?;
    assert_eq!(coverage[0].files_total, 2);
    assert_eq!(coverage[0].files_complete, 1);
    // What a folder owes is what the message of SPEC-0014 counts.
    assert_eq!(coverage[0].passages_total, 2);
    assert_eq!(store.root_coverage()?[0].passages_total, 2);
    store.shutdown()?;

    // Without a model no row of another file can be complete.
    let lexical = TestDir::new()?;
    let store = open(&lexical)?;
    write_files(&lexical, &store, &[("report.json", 3), ("notes.txt", 2)])?;
    let generation = active(&store);
    assert_eq!(row(&lexical, generation, "report.json"), (0, true));
    assert_eq!(row(&lexical, generation, "notes.txt"), (0, false));
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R81: neither a new model nor the backfill of the active generation
// takes a data file.
#[test]
fn data_files_are_never_a_target_of_a_build() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(flat_recipe("test/space"))?;
    write_files(
        &test_dir,
        &store,
        &[("report.JSON", 3), ("export.csv", 2), ("notes.txt", 2)],
    )?;
    let generation = active(&store);
    let building = begin(&store, flat_recipe("test/other"))?;

    let snapshot = store.read()?;
    let names = |targets: Vec<(String, String)>| -> Vec<String> {
        targets.into_iter().map(|(_, rel_path)| rel_path).collect()
    };
    assert_eq!(names(snapshot.rebuild_targets(building)?), ["notes.txt"]);
    assert_eq!(names(snapshot.backfill_targets(generation)?), ["notes.txt"]);
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R81: in both live generations, in bounded transactions, through the
// path of every removed vector, and nothing else changes.
#[test]
fn the_vectors_of_data_files_leave_in_batches() -> TestResult {
    let test_dir = TestDir::new()?;
    let external = Arc::new(FakeExternal::new(
        test_dir.join("applied.txt"),
        test_dir.data_dir().join("seeky.db"),
    ));
    let store = open_with(
        &test_dir,
        TestHooks {
            external: Some(external.clone()),
            ..TestHooks::default()
        },
    )?;
    store.ensure_text_generation(flat_recipe("test/space"))?;
    write_files(
        &test_dir,
        &store,
        &[("report.json", 5), ("trace.log", 2), ("notes.txt", 3)],
    )?;
    let generation = active(&store);
    let all = ["report.json", "trace.log", "notes.txt"];
    embed(&test_dir, &store, generation, &all)?;
    let building = begin(&store, flat_recipe("test/other"))?;
    embed(&test_dir, &store, building, &all)?;
    assert_eq!(count(&test_dir, "SELECT COUNT(*) FROM vector_entries"), 20);
    let notes = vectors_of(&test_dir, "notes.txt");
    let data: Vec<i64> = ["report.json", "trace.log"]
        .iter()
        .flat_map(|name| passage_ids(&test_dir, name))
        .collect();

    let mut steps = 0;
    let mut before = 20;
    loop {
        let left = store.remove_data_vectors(4)?;
        steps += 1;
        let after = count(&test_dir, "SELECT COUNT(*) FROM vector_entries");
        assert!(before - after <= 4, "{before} to {after} in one step");
        before = after;
        if !left {
            break;
        }
        assert!(steps < 100, "it does not end");
    }

    assert!(steps >= 4, "14 entries at 4 a step: {steps}");
    assert_eq!(before, 6, "the vectors of notes.txt, twice");
    assert_eq!(vectors_of(&test_dir, "notes.txt"), notes);
    assert!(vectors_of(&test_dir, "report.json").is_empty());
    assert!(vectors_of(&test_dir, "trace.log").is_empty());
    for generation in [generation, building] {
        assert_eq!(row(&test_dir, generation, "report.json"), (0, true));
        assert_eq!(row(&test_dir, generation, "trace.log"), (0, true));
        assert_eq!(row(&test_dir, generation, "notes.txt"), (3, true));
    }
    assert_eq!(store.read()?.counts()?.embeddings, 6);
    assert_eq!(
        count(
            &test_dir,
            "SELECT SUM(units) FROM index_instances WHERE kind = 'vector'"
        ),
        6
    );
    assert_eq!(
        count(&test_dir, "SELECT COUNT(*) FROM embedding_cache_orphans"),
        14,
        "every released key waits for the sweep"
    );
    assert_eq!(count(&test_dir, "SELECT COUNT(*) FROM index_outbox"), 0);
    let applied = external.applied_keys();
    for id in &data {
        assert!(
            applied.contains(&format!("passage:{id}/delete")),
            "passage {id} left the external index: {applied:?}"
        );
    }
    assert_eq!(
        applied.iter().filter(|key| key.ends_with("delete")).count(),
        data.len(),
        "only the data passages: {applied:?}"
    );

    // Nothing left: the question is answered without a write.
    let committed = store.commit_seq();
    assert!(!store.remove_data_vectors(4)?);
    assert_eq!(store.commit_seq(), committed);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R35, R81: the gate counts no data file on either side, so a new
// model does not wait until the old vectors are gone.
#[test]
fn a_new_model_is_promoted_while_the_old_one_still_has_vectors_of_data_files() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(flat_recipe("test/space"))?;
    write_files(&test_dir, &store, &[("report.json", 5), ("notes.txt", 3)])?;
    let generation = active(&store);
    embed(&test_dir, &store, generation, &["report.json", "notes.txt"])?;
    assert_eq!(
        count(
            &test_dir,
            "SELECT COUNT(*) FROM index_instances WHERE kind = 'vector' AND location != 'sqlite'"
        ),
        1,
        "the backend under test keeps its own unit count"
    );

    let building = begin(&store, flat_recipe("test/other"))?;
    let refused = promote(&store, building).expect_err("notes.txt has no vector yet");
    assert!(
        matches!(
            refused,
            StoreError::GenerationConflict(GenerationConflict::BelowCoverage(_))
        ),
        "{refused:?}"
    );
    embed(&test_dir, &store, building, &["notes.txt"])?;
    promote(&store, building)?;

    assert_eq!(active(&store), building);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R81, R64: an older version left the row partial and no job; the
// next open makes the rows again by the new rules.
#[test]
fn a_partial_row_of_a_data_file_becomes_complete_at_the_next_open() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(DIMENSION))?;
    write_files(&test_dir, &store, &[("report.json", 3), ("notes.txt", 2)])?;
    let generation = active(&store);
    store.shutdown()?;
    // What the rows of version 2 say of the same files.
    let connection = raw(&test_dir);
    connection.execute_batch(
        "UPDATE file_semantic SET complete = 0;
         UPDATE root_semantic SET complete = 0, passages = 5;
         UPDATE store_meta SET value = '2' WHERE key = 'status_rows_version';
         DELETE FROM jobs;",
    )?;
    drop(connection);

    let store = open(&test_dir)?;

    assert_eq!(row(&test_dir, generation, "report.json"), (0, true));
    assert_eq!(row(&test_dir, generation, "notes.txt"), (0, false));
    assert_eq!(store.read()?.coverage()?[0].passages_total, 2);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R81: while the rows are made again they cannot name the files, so
// the answer is "something is left" until they can.
#[test]
fn the_vectors_leave_also_while_the_rows_are_made_again() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(DIMENSION))?;
    write_files(
        &test_dir,
        &store,
        &[("a.txt", 1), ("b.txt", 1), ("c.json", 2), ("d.txt", 1)],
    )?;
    let generation = active(&store);
    embed(&test_dir, &store, generation, &["c.json", "d.txt"])?;
    // Before the close, so that the close still leaves the pages checked.
    raw(&test_dir).execute(
        "DELETE FROM store_meta WHERE key = 'status_rows_version'",
        [],
    )?;
    store.shutdown()?;
    let mut config = common::config(&test_dir);
    config.defer_checks = true;
    // One file a step, and no step of the writer's own during the test.
    let pace = CountingPace {
        files: 1,
        time: Duration::MAX,
        pause: Duration::from_secs(600),
        at_least_every: Duration::from_secs(600),
        retry: Duration::from_secs(600),
    };
    let store = Store::open_with(
        config,
        common::disk(),
        TestHooks {
            counting: pace,
            ..TestHooks::default()
        },
    )?;
    assert!(
        !store.page_check_pending(),
        "the fixture was closed cleanly"
    );

    assert!(store.data_vectors_left()?, "not every row is made");
    let mut steps = 0;
    while store.remove_data_vectors(DATA_VECTOR_BATCH)? {
        steps += 1;
        assert!(steps < 100, "it does not end");
    }

    assert!(steps >= 2, "the rows take several steps: {steps}");
    assert!(vectors_of(&test_dir, "c.json").is_empty());
    assert_eq!(vectors_of(&test_dir, "d.txt").len(), 1);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R81: the question reads the status rows and the files, never the
// passages or vectors, so it costs little when nothing is left. It is asked of
// 100,000 passages here, and the time is printed.
#[test]
fn the_question_about_data_vectors_is_answered_at_100000_passages() -> TestResult {
    const FILES: i64 = 10_000;
    const PASSAGES_PER_FILE: i64 = 10;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(DIMENSION))?;
    write_files(&test_dir, &store, &[("seed.txt", 1)])?;
    // Files with vectors that are no data files are the worst case: each row
    // needs a look at its file. Half are data files without vectors.
    raw(&test_dir).execute_batch(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {FILES})
         INSERT INTO files(doc_id, root_id, rel_path, path, title, ext, size, modified, indexed_at)
         SELECT 'doc-' || i, f.root_id, 'f' || i, 'p' || i, 'f' || i,
                CASE i % 2 WHEN 0 THEN 'txt' ELSE 'json' END, 1, 1, 1
         FROM n, files f WHERE f.title = 'seed.txt';
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n
                                 WHERE i < {PASSAGES_PER_FILE} - 1)
         INSERT INTO passages(file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset)
         SELECT f.id, p.chunking_id, n.i, p.text_zstd, 0, 1
         FROM files f, n, passages p WHERE f.title LIKE 'f%';
         INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
         SELECT i.id, 'passage', p.id, CAST('k' || p.id AS BLOB)
         FROM passages p JOIN files f ON f.id = p.file_id, index_instances i
         WHERE f.ext = 'txt' AND f.title LIKE 'f%' AND i.kind = 'vector';"
    ))?;
    let store = recount(&test_dir, store)?;
    assert_eq!(
        count(&test_dir, "SELECT COUNT(*) FROM passages"),
        FILES * PASSAGES_PER_FILE + 1
    );

    let started = Instant::now();
    for _ in 0..10 {
        assert!(!store.data_vectors_left()?);
    }
    let each = started.elapsed() / 10;

    eprintln!("data_vectors_left at 100000 passages in {FILES} files: {each:?}");
    store.shutdown()?;
    Ok(())
}
