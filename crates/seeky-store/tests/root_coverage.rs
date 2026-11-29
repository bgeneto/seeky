//! Per-root semantic coverage (SPEC-0013-R19).
//!
//! Every reading is exact and comes from the committed state: the store counts
//! the active semantic generation's passages and the ones that carry a vector
//! for it. A root with nothing to embed is complete; a store with no model has
//! no generation and reports `0.0`, which is a reading, not an error.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use common::*;
use seeky_core::{PassageId, UnitRef};

/// Embed the given passages of the active text generation.
fn embed_passages(
    store: &seeky_store::Store,
    passages: &[(i64, String)],
) -> Result<(), Box<dyn std::error::Error>> {
    let generation = {
        let snapshot = store.read()?;
        snapshot.text().expect("text generation").generation
    };
    let entries = passages
        .iter()
        .map(|(id, text)| {
            embedded(
                UnitRef::Passage(PassageId(*id)),
                text,
                vec![1.0, 0.0, 0.0, 0.0],
            )
        })
        .collect();
    store
        .writer()
        .submit(seeky_store::WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

fn passage_ids(
    store: &seeky_store::Store,
    root_id: &str,
    path: &std::path::Path,
) -> Vec<(i64, String)> {
    let snapshot = store.read().expect("snapshot");
    let file = snapshot
        .file_ids_under_path(root_id, path)
        .expect("file ids")
        .into_iter()
        .next()
        .expect("file row");
    snapshot
        .passages_for_file(file)
        .expect("passages")
        .into_iter()
        .map(|passage| (passage.id, passage.text))
        .collect()
}

// SPEC-0013-R19: coverage uses the exact counts of the committed state.
#[test]
fn root_coverage_uses_exact_counts() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let path = test_dir.join("corpus").join("notice.txt");
    write_file(
        &store,
        &root,
        &path,
        "notice",
        "first passage line\nsecond passage line\nthird passage line",
    )?;
    let passages = passage_ids(&store, &root, &path);
    assert_eq!(passages.len(), 3);
    embed_passages(&store, &passages[..2])?;

    let coverage = store.root_coverage()?;
    assert_eq!(coverage.len(), 1);
    let reading = &coverage[0];
    assert_eq!(reading.root_id, root);
    assert_eq!(reading.passages_total, 3, "exact total, not an estimate");
    assert_eq!(reading.passages_embedded, 2, "exact embedded count");
    assert!(reading.generation_id.is_some());
    assert!((reading.coverage - 2.0 / 3.0).abs() < 1e-12);
    assert!(!reading.is_complete());
    Ok(())
}

// SPEC-0013-R19: a root with nothing to embed is complete.
#[test]
fn root_coverage_of_empty_root_is_complete() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("empty"))?;
    store.ensure_text_generation(semantic_recipe(4))?;

    let coverage = store.root_coverage()?;
    assert_eq!(coverage.len(), 1);
    assert_eq!(coverage[0].root_id, root);
    assert_eq!(coverage[0].passages_total, 0);
    assert_eq!(coverage[0].passages_embedded, 0);
    assert_eq!(coverage[0].coverage, 1.0);
    assert!(coverage[0].is_complete());
    Ok(())
}

// SPEC-0013-R19: no active semantic generation reads as zero, not an error.
#[test]
fn root_coverage_without_generation_is_zero() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    // The as-built generation is lexical-only: it declares no embedding space.
    write_file(
        &store,
        &root,
        &test_dir.join("corpus").join("a.txt"),
        "a",
        "one line",
    )?;

    let coverage = store.root_coverage()?;
    assert_eq!(coverage.len(), 1);
    assert_eq!(coverage[0].root_id, root);
    assert_eq!(coverage[0].generation_id, None);
    assert_eq!(coverage[0].passages_total, 0);
    assert_eq!(coverage[0].passages_embedded, 0);
    assert_eq!(coverage[0].coverage, 0.0);
    Ok(())
}

// SPEC-0013-R19: one reading per root, each against the active generation.
#[test]
fn root_coverage_is_per_root_and_generation() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first = add_root(&store, &test_dir.join("first"))?;
    let second = add_root(&store, &test_dir.join("second"))?;
    let generation = store.ensure_text_generation(semantic_recipe(4))?;
    let first_path = test_dir.join("first").join("a.txt");
    let second_path = test_dir.join("second").join("b.txt");
    write_file(&store, &first, &first_path, "a", "alpha one\nalpha two")?;
    write_file(&store, &second, &second_path, "b", "beta one")?;
    embed_passages(&store, &passage_ids(&store, &first, &first_path))?;

    let coverage = store.root_coverage()?;
    assert_eq!(coverage.len(), 2);
    let first_reading = coverage
        .iter()
        .find(|reading| reading.root_id == first)
        .expect("first root");
    assert_eq!(first_reading.passages_total, 2);
    assert_eq!(first_reading.passages_embedded, 2);
    assert_eq!(first_reading.coverage, 1.0);
    let second_reading = coverage
        .iter()
        .find(|reading| reading.root_id == second)
        .expect("second root");
    assert_eq!(second_reading.passages_total, 1);
    assert_eq!(second_reading.passages_embedded, 0);
    assert_eq!(second_reading.coverage, 0.0);
    for reading in &coverage {
        assert_eq!(reading.generation_id, Some(generation.0));
    }
    Ok(())
}

/// SPEC-0013-R19 gate "Coverage poll": one read stays under 5 ms at about
/// 100 000 passages on T1. It is a report generator, not a regression test:
/// its numbers only mean something against the declared hardware tier and a
/// release build, so it is run explicitly with `--release --ignored`.
///
/// The rows are written in one SQLite transaction rather than through the write
/// queue, because the budget belongs to the read.
#[test]
#[ignore = "SPEC-0013-R19 Coverage poll gate; run with --release --ignored on T1, WP-6.3"]
fn coverage_read_p95_is_within_budget() -> TestResult {
    const FILES: usize = 1_000;
    const PASSAGES_PER_FILE: usize = 100;
    const READS: usize = 20;

    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let (generation, chunking, instance) = {
        let connection = raw(&test_dir);
        let (generation, chunking): (i64, i64) = connection.query_row(
            "SELECT id, chunking_id FROM generations
             WHERE channel_id = 'text' AND state = 'active' AND space_key IS NOT NULL",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let instance: i64 = connection.query_row(
            "SELECT gc.instance_id FROM generation_components gc
             JOIN index_instances i ON i.id = gc.instance_id
             WHERE gc.generation_id = ?1 AND i.kind = 'vector' LIMIT 1",
            [generation],
            |row| row.get(0),
        )?;
        (generation, chunking, instance)
    };
    {
        let mut connection = raw(&test_dir);
        let transaction = connection.transaction()?;
        for file in 0..FILES {
            let path = test_dir
                .join("corpus")
                .join(format!("file-{file:05}.txt"))
                .to_string_lossy()
                .to_string();
            transaction.execute(
                "INSERT INTO files(
                   doc_id, root_id, rel_path, path, title, ext, size, modified,
                   modified_ns, indexed_at)
                 VALUES (?1, ?2, ?3, ?3, 'file', 'txt', 1, 1, 1, 1)",
                rusqlite::params![format!("doc-{file:05}"), root, path],
            )?;
            let file_id = transaction.last_insert_rowid();
            for passage in 0..PASSAGES_PER_FILE {
                transaction.execute(
                    "INSERT INTO passages(
                       file_id, chunking_id, ordinal, text, start_offset, end_offset)
                     VALUES (?1, ?2, ?3, 'passage text', 0, 12)",
                    rusqlite::params![file_id, chunking, passage as i64],
                )?;
                let passage_id = transaction.last_insert_rowid();
                // Half the passages are embedded, so the join is the real path.
                if passage % 2 == 0 {
                    transaction.execute(
                        "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
                         VALUES (?1, 'passage', ?2, x'00')",
                        rusqlite::params![instance, passage_id],
                    )?;
                }
            }
        }
        transaction.commit()?;
    }

    let mut samples = Vec::with_capacity(READS + 3);
    for _ in 0..3 {
        let _ = store.root_coverage()?;
    }
    for _ in 0..READS {
        let started = std::time::Instant::now();
        let coverage = store.root_coverage()?;
        samples.push(started.elapsed());
        assert_eq!(coverage.len(), 1);
        assert_eq!(coverage[0].root_id, root);
        assert_eq!(
            coverage[0].passages_total,
            (FILES * PASSAGES_PER_FILE) as u64
        );
        assert_eq!(
            coverage[0].passages_embedded,
            (FILES * PASSAGES_PER_FILE / 2) as u64
        );
    }
    samples.sort();
    let index = ((samples.len() as f64 - 1.0) * 0.95).round() as usize;
    let p95 = samples[index.min(samples.len() - 1)];
    println!(
        "{{\"gate\":\"coverage_poll\",\"passages\":{},\"roots\":1,\"reads\":{READS},\
         \"p95_ms\":{:.3}}}",
        FILES * PASSAGES_PER_FILE,
        p95.as_secs_f64() * 1_000.0
    );
    assert!(
        p95 <= std::time::Duration::from_millis(5),
        "coverage read p95 {p95:?} exceeds the 5 ms budget at 100 000 passages"
    );
    let _ = generation;
    Ok(())
}
