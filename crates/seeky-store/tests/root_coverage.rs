//! Per-root semantic coverage (SPEC-0013-R19).
//!
//! Every reading is exact and comes from the committed state: the store counts
//! the active semantic generation's passages and the ones that carry a vector
//! for it. A root with nothing to embed is complete; a store with no model has
//! no generation and reports `0.0`, which is a reading, not an error.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use common::*;
use seeky_core::{
    GenerationId, JobErrorKind, JobOutcome, JobState, JobTrigger, Lane, NewJob, PassageId, RelPath,
    UnitRef,
};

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
    let (test_dir, store, generation, root) = seed_coverage(1)?;
    let mut samples = Vec::with_capacity(20);
    for _ in 0..3 {
        let _ = store.root_coverage()?;
    }
    for _ in 0..20 {
        let started = std::time::Instant::now();
        let coverage = store.root_coverage()?;
        samples.push(started.elapsed());
        assert_eq!(coverage.len(), 1);
        assert_eq!(coverage[0].root_id, root);
        assert_eq!(coverage[0].passages_total, 100_000);
        assert_eq!(coverage[0].passages_embedded, 50_000);
    }
    let (_, p95) = percentiles(&mut samples);
    println!(
        "coverage_poll passages=100000 roots=1 reads=20 p95_ms={:.3}",
        p95.as_secs_f64() * 1000.0
    );
    assert!(
        p95 <= std::time::Duration::from_millis(5),
        "coverage read p95 {p95:?} exceeds the 5 ms budget at 100 000 passages"
    );
    let _ = (test_dir, generation);
    Ok(())
}

fn seed_coverage(
    root_count: usize,
) -> Result<
    (
        TestDir,
        seeky_store::Store,
        seeky_core::GenerationId,
        String,
    ),
    Box<dyn std::error::Error>,
> {
    const FILES: usize = 1_000;
    const PASSAGES_PER_FILE: usize = 100;
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let mut roots = Vec::new();
    for index in 0..root_count {
        roots.push(add_root(
            &store,
            &test_dir.join(&format!("corpus-{index}")),
        )?);
    }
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
                rusqlite::params![format!("doc-{file:05}"), roots[file % roots.len()], path],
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
    let store = recount(&test_dir, store)?;

    Ok((
        test_dir,
        store,
        seeky_core::GenerationId(generation),
        roots.remove(0),
    ))
}

fn percentiles(samples: &mut [std::time::Duration]) -> (std::time::Duration, std::time::Duration) {
    samples.sort_unstable();
    (
        samples[samples.len() / 2],
        samples[(samples.len() - 1) * 95 / 100],
    )
}

#[test]
#[ignore = "PERF-1/PERF-6 microbenchmark; run with --release --ignored"]
fn two_root_coverage_and_backfill_microbenchmarks() -> TestResult {
    let (_test_dir, store, generation, _) = seed_coverage(2)?;
    let mut coverage_times = Vec::new();
    let mut old_backfill_times = Vec::new();
    let mut new_backfill_times = Vec::new();
    for index in 0..23 {
        let start = std::time::Instant::now();
        let coverage = store.root_coverage()?;
        let coverage_time = start.elapsed();
        assert_eq!(coverage.len(), 2);
        assert!(
            coverage
                .iter()
                .all(|root| root.passages_total == 50_000 && root.passages_embedded == 25_000)
        );

        let snapshot = store.read()?;
        let start = std::time::Instant::now();
        let mut historical = Vec::new();
        for (root, path) in snapshot.rebuild_targets(generation)? {
            if !snapshot
                .job_row(&root, &path, seeky_core::Lane::Semantic, generation)?
                .is_some_and(|row| row.state == seeky_core::JobState::Pending)
            {
                historical.push((root, path));
            }
        }
        let old_time = start.elapsed();
        let start = std::time::Instant::now();
        let current = snapshot.backfill_targets(generation)?;
        let new_time = start.elapsed();
        assert_eq!(current.len(), 1_000);
        assert_eq!(current, historical);
        if index >= 3 {
            coverage_times.push(coverage_time);
            old_backfill_times.push(old_time);
            new_backfill_times.push(new_time);
        }
    }
    for (operation, times) in [
        ("root_coverage_2_roots_100000_passages", &mut coverage_times),
        ("backfill_1000_files_before", &mut old_backfill_times),
        ("backfill_1000_files_after", &mut new_backfill_times),
    ] {
        let (p50, p95) = percentiles(times);
        println!(
            "{operation} p50_ms={:.3} p95_ms={:.3}",
            p50.as_secs_f64() * 1000.0,
            p95.as_secs_f64() * 1000.0
        );
    }
    Ok(())
}

// SPEC-0007-R52, SPEC-0013-R19: `MoveFile` keeps the row, its passages, and
// its vectors, replaces a row already at the destination, and both roots'
// coverage follows the move at once.
#[test]
fn move_file_updates_root_and_coverage() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first = add_root(&store, &test_dir.join("first"))?;
    let second = add_root(&store, &test_dir.join("second"))?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let source = test_dir.join("first").join("notice.txt");
    write_file(
        &store,
        &first,
        &source,
        "notice",
        "first passage line\nsecond passage line\nthird passage line",
    )?;
    let destination = test_dir.join("second").join("notice.txt");
    write_file(&store, &second, &destination, "notice", "stale copy line")?;
    let passages = passage_ids(&store, &first, &source);
    embed_passages(&store, &passages)?;
    let stale = passage_ids(&store, &second, &destination);
    embed_passages(&store, &stale)?;
    let id = {
        let snapshot = store.read()?;
        snapshot
            .file_id_by_rel_path(&first, "notice.txt")?
            .expect("file row")
    };

    store
        .writer()
        .submit(seeky_store::WriteCommand::MoveFile {
            id,
            root_id: second.clone(),
            rel_path: "notice.txt".to_string(),
            path: destination.to_string_lossy().to_string(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    assert_eq!(snapshot.file_id_by_rel_path(&first, "notice.txt")?, None);
    assert_eq!(
        snapshot.file_id_by_rel_path(&second, "notice.txt")?,
        Some(id),
        "the moved row replaced the stale one and kept its id"
    );
    let moved: Vec<(i64, String)> = snapshot
        .passages_for_file(id)?
        .into_iter()
        .map(|passage| (passage.id, passage.text))
        .collect();
    assert_eq!(moved, passages, "the passages moved with the row");
    drop(snapshot);
    let coverage = store.root_coverage()?;
    let of = |root: &str| {
        coverage
            .iter()
            .find(|reading| reading.root_id == root)
            .expect("a reading per root")
    };
    assert_eq!(of(&first).passages_total, 0);
    assert_eq!(of(&second).passages_total, 3);
    assert_eq!(of(&second).passages_embedded, 3, "vectors moved too");
    Ok(())
}

/// Enqueue one job, and end it when `outcome` says how.
fn add_job(
    store: &seeky_store::Store,
    root: &str,
    rel_path: &str,
    (lane, generation): (Lane, GenerationId),
    outcome: Option<JobOutcome>,
) -> TestResult {
    store
        .writer()
        .submit(seeky_store::WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root.to_string(),
            rel_path: RelPath(rel_path.to_string()),
            lane,
            generation,
            trigger: JobTrigger::Watcher,
            priority: 0,
            enqueued_at_ms: 1,
        }]))?
        .wait()?;
    if let Some(outcome) = outcome {
        let job = store
            .read()?
            .job_row(root, rel_path, lane, generation)?
            .expect("job row");
        store
            .writer()
            .submit(seeky_store::WriteCommand::FinishJob {
                id: job.id,
                outcome,
            })?
            .wait()?;
    }
    Ok(())
}

// SPEC-0007-R52, SPEC-0013-R19: the ended jobs move with a file, so the numbers
// of both roots that depend on them are right after the move. A waiting job
// stays for the caller, and an old record at the destination goes.
#[test]
fn a_moved_file_takes_its_ended_jobs_to_the_counts_of_the_new_root() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first = add_root(&store, &test_dir.join("first"))?;
    let second = add_root(&store, &test_dir.join("second"))?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let generation = store.read()?.text().expect("text generation").generation;
    let code = test_dir.join("first").join("tool.rs");
    write_file(
        &store,
        &first,
        &code,
        "tool",
        "fn first() {}\nfn second() {}",
    )?;
    write_file(
        &store,
        &first,
        &test_dir.join("first").join("blank.txt"),
        "blank",
        "",
    )?;
    // One passage of the source file is left out on purpose (ADR-0075), and
    // the done job says so.
    embed_passages(&store, &passage_ids(&store, &first, &code)[..1])?;

    let fast = (Lane::Fast, GenerationId(0));
    let semantic = (Lane::Semantic, generation);
    let skipped = |reason| Some(JobOutcome::Skipped { reason });
    let done = Some(JobOutcome::Done {
        passages: 2,
        embedded: 1,
        cached: 0,
    });
    add_job(&store, &first, "tool.rs", semantic, done)?;
    add_job(
        &store,
        &first,
        "blank.txt",
        fast,
        skipped(JobErrorKind::Empty),
    )?;
    add_job(&store, &first, "blank.txt", semantic, None)?;
    // Work that waits at the destination gives way to an ended job.
    add_job(&store, &second, "tool.rs", semantic, None)?;
    // What is left of earlier files at the destination.
    add_job(
        &store,
        &second,
        "blank.txt",
        fast,
        skipped(JobErrorKind::Corrupt),
    )?;
    add_job(
        &store,
        &second,
        "blank.txt",
        semantic,
        skipped(JobErrorKind::Corrupt),
    )?;

    let readings = |store: &seeky_store::Store| -> Result<_, Box<dyn std::error::Error>> {
        let passages: Vec<(String, u64, u64)> = store
            .root_coverage()?
            .into_iter()
            .map(|root| (root.root_id, root.passages_embedded, root.passages_total))
            .collect();
        let skipped: Vec<(JobErrorKind, u64)> = store.read()?.coverage()?[0]
            .skipped_reasons
            .iter()
            .map(|row| (row.reason, row.files))
            .collect();
        Ok((passages, skipped))
    };
    let expected = |of_first: u64, of_second: u64| {
        let mut passages = vec![
            (first.clone(), of_first, of_first),
            (second.clone(), of_second, of_second),
        ];
        passages.sort();
        (passages, vec![(JobErrorKind::Empty, 1)])
    };
    assert_eq!(readings(&store)?, expected(1, 0));

    for name in ["tool.rs", "blank.txt"] {
        let id = store
            .read()?
            .file_id_by_rel_path(&first, name)?
            .expect("file row");
        let path = test_dir.join("second").join(name);
        store
            .writer()
            .submit(seeky_store::WriteCommand::MoveFile {
                id,
                root_id: second.clone(),
                rel_path: name.to_string(),
                path: path.to_string_lossy().to_string(),
            })?
            .wait()?;
    }

    assert_eq!(readings(&store)?, expected(0, 1));
    let snapshot = store.read()?;
    let state = |root: &str, rel_path: &str, (lane, generation): (Lane, GenerationId)| {
        snapshot
            .job_row(root, rel_path, lane, generation)
            .unwrap()
            .map(|job| (job.state, job.last_error))
    };
    assert_eq!(state(&first, "tool.rs", semantic), None);
    assert_eq!(state(&first, "blank.txt", fast), None);
    assert_eq!(
        state(&first, "blank.txt", semantic),
        Some((JobState::Pending, None))
    );
    assert_eq!(
        state(&second, "blank.txt", fast),
        Some((JobState::Skipped, Some(JobErrorKind::Empty)))
    );
    assert_eq!(state(&second, "blank.txt", semantic), None);
    let done = Some((JobState::Done, None));
    assert_eq!(state(&second, "tool.rs", semantic), done);
    drop(snapshot);

    // The same place again, written another way: the jobs are still there.
    let id = store
        .read()?
        .file_id_by_rel_path(&second, "tool.rs")?
        .expect("file row");
    store
        .writer()
        .submit(seeky_store::WriteCommand::RenameFile {
            id,
            rel_path: "tool.rs".to_string(),
            path: test_dir
                .join("second")
                .join("Tool.rs")
                .to_string_lossy()
                .to_string(),
        })?
        .wait()?;
    let job = store
        .read()?
        .job_row(&second, "tool.rs", Lane::Semantic, generation)?;
    assert_eq!(job.map(|job| (job.state, job.last_error)), done);
    Ok(())
}
