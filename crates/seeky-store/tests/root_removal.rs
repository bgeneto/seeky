//! A folder removal that an exit stopped (ADR-0099, SPEC-0006-R69).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, raw};
use seeky_core::{Coverage, EntityKind, GenerationId, JobTrigger, Lane, NewJob, RelPath};
use seeky_store::{Store, StoreError, WriteCommand};
use std::path::PathBuf;

const FILES: usize = 6;

/// Two folders with `FILES` files of 10 passages and one vector each.
struct World {
    dir: TestDir,
    store: Store,
    paths: [PathBuf; 2],
    roots: [String; 2],
}

fn name(file: usize) -> String {
    format!("doc-{file}.txt")
}

fn job(root: &str, file: usize) -> NewJob {
    NewJob {
        root_id: root.to_owned(),
        rel_path: RelPath(name(file)),
        lane: Lane::Fast,
        trigger: JobTrigger::Watcher,
        priority: 2,
        generation: GenerationId(0),
        enqueued_at_ms: 1,
    }
}

impl World {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let dir = TestDir::new()?;
        let store = common::open(&dir)?;
        store.ensure_text_generation(common::semantic_recipe(4))?;
        let paths = [dir.join("removed"), dir.join("kept")];
        let mut roots = [String::new(), String::new()];
        for (which, path) in paths.iter().enumerate() {
            std::fs::create_dir_all(path)?;
            roots[which] = common::add_root(&store, path)?;
            for file in 0..FILES {
                // Both folders have the same first line, so they share a vector.
                let mut body = format!("alpha document {file}\n");
                for line in 1..10 {
                    body += &format!("beta line {line} of {file} in {which}\n");
                }
                common::write_file_with_vector(
                    &store,
                    &roots[which],
                    &path.join(name(file)),
                    &name(file),
                    &body,
                    vec![1.0, 0.0, 0.0, 0.0],
                )?;
            }
        }
        Ok(Self {
            dir,
            store,
            paths,
            roots,
        })
    }

    fn submit(&self, command: WriteCommand) -> Result<(), StoreError> {
        self.store.writer().submit(command)?.wait().map(|_| ())
    }

    fn record(&self) -> Result<(), StoreError> {
        self.submit(WriteCommand::RecordRootRemoval {
            id: self.roots[0].clone(),
        })
    }

    fn finish(&self) -> Result<usize, StoreError> {
        let mut steps = 0;
        while self.store.read()?.root_removal_pending()? {
            self.submit(WriteCommand::FinishRootRemovals { max_passages: 15 })?;
            steps += 1;
            assert!(steps < 100, "the removal must come to an end");
        }
        Ok(steps)
    }

    fn count(&self, sql: &str) -> i64 {
        raw(&self.dir).query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn files_of(&self, root: usize) -> i64 {
        raw(&self.dir)
            .query_row(
                "SELECT COUNT(*) FROM files WHERE root_id = ?1",
                [&self.roots[root]],
                |row| row.get(0),
            )
            .unwrap()
    }
}

fn is_not_found(outcome: &Result<(), StoreError>) -> bool {
    matches!(outcome, Err(StoreError::NotFound(EntityKind::Root)))
}

#[test]
fn recorded_removal_hides_the_folder() -> TestResult {
    // SPEC-0006-R69.
    let world = World::new()?;
    world.record()?;
    let snapshot = world.store.read()?;
    let kept = &world.roots[1];
    let listed: Vec<String> = snapshot.list_roots()?.into_iter().map(|r| r.id).collect();
    assert_eq!(&listed, std::slice::from_ref(kept));
    assert!(snapshot.get_root(&world.roots[0])?.is_none());
    let path = world.paths[0].to_string_lossy();
    assert!(snapshot.get_root_by_path(&path)?.is_none());
    assert!(snapshot.root_path(&world.roots[0])?.is_none());
    assert_eq!(snapshot.counts()?.roots, 1);
    let covered: Vec<String> = world
        .store
        .root_coverage()?
        .into_iter()
        .map(|coverage| coverage.root_id)
        .collect();
    assert_eq!(&covered, std::slice::from_ref(kept));

    // Nothing brings a file of it back.
    let file = world.paths[0].join("late.txt");
    let written = common::write_file(&world.store, &world.roots[0], &file, "late", "alpha late");
    assert!(is_not_found(&written.map(|_| ())));
    let from = world.paths[1].join(name(0));
    let moved = snapshot.file_ids_under_path(kept, &from)?[0];
    assert!(is_not_found(&world.submit(WriteCommand::MoveFile {
        id: moved,
        root_id: world.roots[0].clone(),
        rel_path: "moved.txt".into(),
        path: world.paths[0].join("moved.txt").to_string_lossy().into(),
    })));
    assert_eq!(world.files_of(0), FILES as i64);
    assert!(is_not_found(&world.submit(
        WriteCommand::RecordRootRemoval {
            id: "unknown".into()
        }
    )));
    Ok(())
}

#[test]
fn recorded_removal_leaves_no_job() -> TestResult {
    // SPEC-0006-R69: neither the jobs from before nor new ones; those of other
    // folders in the same command stay.
    let world = World::new()?;
    let jobs = || vec![job(&world.roots[0], 0), job(&world.roots[1], 0)];
    let queued = |root: usize| -> Result<bool, StoreError> {
        Ok(world
            .store
            .read()?
            .job_row(&world.roots[root], &name(0), Lane::Fast, GenerationId(0))?
            .is_some())
    };
    world.submit(WriteCommand::EnqueueJobs(vec![job(&world.roots[0], 0)]))?;
    assert!(queued(0)?);
    world.record()?;
    assert!(!queued(0)?);
    world.submit(WriteCommand::EnqueueJobs(jobs()))?;
    assert!(!queued(0)?);
    assert!(queued(1)?);
    Ok(())
}

#[test]
fn recorded_removal_is_finished_in_steps() -> TestResult {
    // SPEC-0006-R69, also after a restart between two steps.
    let mut world = World::new()?;
    world.record()?;
    // One file has 10 passages, so 15 allow two.
    world.submit(WriteCommand::FinishRootRemovals { max_passages: 15 })?;
    assert_eq!(world.files_of(0), FILES as i64 - 2);
    world.store.shutdown()?;
    world.store = common::open(&world.dir)?;
    assert!(world.store.read()?.get_root(&world.roots[0])?.is_none());
    // A step always makes progress.
    world.submit(WriteCommand::FinishRootRemovals { max_passages: 0 })?;
    assert_eq!(world.files_of(0), FILES as i64 - 3);
    assert_eq!(world.finish()?, 2);

    assert_eq!(world.count("SELECT COUNT(*) FROM roots"), 1);
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), FILES as i64);
    assert_eq!(
        world.count("SELECT COUNT(*) FROM passages"),
        10 * FILES as i64
    );
    assert_eq!(
        world.count("SELECT COUNT(*) FROM vector_entries"),
        FILES as i64
    );
    assert_eq!(
        world.count("SELECT COUNT(*) FROM embedding_cache"),
        FILES as i64,
        "the kept folder uses the same vectors"
    );
    let hits = common::lexical_ids(&world.store.read()?, "alpha", 100)?;
    assert_eq!(hits.len(), FILES);
    // Nothing is left to do.
    world.submit(WriteCommand::FinishRootRemovals { max_passages: 15 })?;
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), FILES as i64);
    Ok(())
}

#[test]
fn adding_the_folder_again_cancels_its_removal() -> TestResult {
    // SPEC-0006-R69: the files that are left are kept with their vectors.
    let world = World::new()?;
    world.submit(WriteCommand::RecordRootExtractRecipes {
        root_id: world.roots[0].clone(),
        recipes: "current".into(),
    })?;
    world.submit(WriteCommand::SetRootWatching {
        id: world.roots[0].clone(),
        enabled: false,
    })?;
    world.record()?;
    world.submit(WriteCommand::FinishRootRemovals { max_passages: 15 })?;
    let root = common::add_root(&world.store, &world.paths[0])?;
    assert_eq!(root, world.roots[0]);
    assert!(!world.store.read()?.root_removal_pending()?);
    world.submit(WriteCommand::FinishRootRemovals { max_passages: 15 })?;
    assert_eq!(world.files_of(0), FILES as i64 - 2);
    assert_eq!(
        world.count("SELECT COUNT(*) FROM vector_entries"),
        2 * FILES as i64 - 2
    );
    assert_eq!(world.store.read()?.root_extract_recipes(&root)?, None);
    let again = world.store.read()?.get_root(&root)?;
    assert!(again.is_some_and(|root| root.watch_enabled), "as a new one");
    let file = world.paths[0].join(name(0));
    common::write_file(&world.store, &root, &file, "again", "alpha again")?;
    assert_eq!(world.files_of(0), FILES as i64 - 1);
    Ok(())
}

#[test]
fn folder_added_again_finishes_its_partial_files() -> TestResult {
    // SPEC-0006-R69: the jobs that would have finished them are gone.
    let world = World::new()?;
    let root = &world.roots[0];
    let commit = |file: usize, complete: bool, lossy: u32| {
        let body = format!("alpha part {file}");
        let path = world.paths[0].join(name(file));
        let mut record = common::file_record(root, &path, &name(file), &body);
        record.lossy_replacements = lossy;
        world.submit(WriteCommand::CommitFileWithCoverage {
            file: record,
            passages: common::passages(&body),
            coverage: Coverage {
                complete,
                ..Coverage::default()
            },
            pending_job: None,
            jobs_done: Vec::new(),
        })
    };
    commit(0, true, 0)?;
    commit(1, false, 0)?;
    commit(2, true, 3)?;
    world.record()?;
    common::add_root(&world.store, &world.paths[0])?;
    let snapshot = world.store.read()?;
    for file in 0..FILES {
        let queued = snapshot
            .job_row(root, &name(file), Lane::Fast, GenerationId(0))?
            .is_some();
        assert_eq!(queued, file == 1 || file == 2, "file {file}");
    }
    Ok(())
}
