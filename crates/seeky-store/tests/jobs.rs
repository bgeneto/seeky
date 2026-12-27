//! Durable job rows: identity and coalescing, terminal outcomes, backoff, ready
//! ordering, and the v3 migration (SPEC-0007-R9, R10, R21).
//!
//! The legacy shape is frozen here, never taken from the current schema code, so
//! the migration test keeps testing the migration and not itself.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    BAND_BULK, BAND_OCR_BACKFILL, BAND_RECENT, BAND_USER_OPEN, BAND_WATCHER, GenerationId,
    JobErrorKind, JobOutcome, JobTrigger, Lane, NewJob, RelPath,
};
use seeky_store::WriteCommand;

fn job(
    root: &str,
    rel_path: &str,
    lane: Lane,
    trigger: JobTrigger,
    priority: i32,
    generation: i64,
    enqueued_at_ms: i64,
) -> NewJob {
    NewJob {
        root_id: root.to_string(),
        rel_path: RelPath::from(rel_path),
        lane,
        trigger,
        priority,
        generation: GenerationId(generation),
        enqueued_at_ms,
    }
}

fn enqueue(
    store: &seeky_store::Store,
    jobs: Vec<NewJob>,
) -> Result<(), Box<dyn std::error::Error>> {
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(jobs))?
        .wait()?;
    Ok(())
}

// SPEC-0006-R38: backfill excludes only pending semantic work for this generation.
#[test]
fn backfill_targets_matches_rebuild_with_per_file_pending_exclusion() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    let root = add_root(&store, &corpus)?;
    let generation = store.ensure_text_generation(semantic_recipe(4))?;
    for name in ["pending.txt", "other-lane.txt", "unqueued.txt"] {
        write_file(&store, &root, &corpus.join(name), name, "one passage")?;
    }
    enqueue(
        &store,
        vec![
            job(
                &root,
                "pending.txt",
                Lane::Semantic,
                JobTrigger::Watcher,
                BAND_WATCHER,
                generation.0,
                0,
            ),
            job(
                &root,
                "other-lane.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                generation.0,
                0,
            ),
        ],
    )?;

    let snapshot = store.read()?;
    let mut expected = Vec::new();
    for (root, path) in snapshot.rebuild_targets(generation)? {
        if !snapshot
            .job_row(&root, &path, Lane::Semantic, generation)?
            .is_some_and(|row| row.state == seeky_core::JobState::Pending)
        {
            expected.push((root, path));
        }
    }
    assert_eq!(expected.len(), 2);
    assert_eq!(snapshot.backfill_targets(generation)?, expected);
    Ok(())
}

/// End the pending job of one key.
fn finish(
    store: &seeky_store::Store,
    root: &str,
    rel_path: &str,
    lane: Lane,
    generation: GenerationId,
    outcome: JobOutcome,
) -> Result<(), Box<dyn std::error::Error>> {
    let row = store.read()?.job_row(root, rel_path, lane, generation)?;
    let id = row.ok_or("a job row")?.id;
    store
        .writer()
        .submit(WriteCommand::FinishJob { id, outcome })?
        .wait()?;
    Ok(())
}

// SPEC-0007-R9: while a new generation is built, a file has a semantic job in
// each of the two, and what happens to one of them leaves the other as it is.
#[test]
fn active_and_building_generations_hold_separate_jobs() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let root = add_root(&store, &test_dir.join("corpus"))?;
    let active = store.ensure_text_generation(semantic_recipe(4))?;
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(semantic_recipe(8)))?
        .wait()?;
    let building = store.read()?.building_generations()?[0];
    assert_ne!(active, building);
    let queue = |generation: GenerationId, trigger, priority| {
        let lane = Lane::Semantic;
        let new = job(&root, "a.txt", lane, trigger, priority, generation.0, 1);
        enqueue(&store, vec![new])
    };
    let row = |generation| -> Result<seeky_core::IndexJob, Box<dyn std::error::Error>> {
        let snapshot = store.read()?;
        let row = snapshot.job_row(&root, "a.txt", Lane::Semantic, generation)?;
        Ok(row.ok_or("a job row")?)
    };
    let ready = |generation| -> Result<Vec<seeky_core::IndexJob>, Box<dyn std::error::Error>> {
        Ok(store
            .read()?
            .ready_jobs(Lane::Semantic, Some(generation), 10)?)
    };

    queue(active, JobTrigger::BulkScan, BAND_BULK)?;
    queue(building, JobTrigger::GenerationBuild, BAND_BULK)?;
    let background = row(building)?;
    assert_ne!(row(active)?.id, background.id);
    assert_eq!(ready(active)?, [row(active)?]);
    assert_eq!(ready(building)?, [row(building)?]);

    let first = row(active)?.id;
    queue(active, JobTrigger::Watcher, BAND_WATCHER)?;
    let changed = row(active)?;
    assert_eq!((changed.id, changed.trigger), (first, JobTrigger::Watcher));
    assert_eq!(row(building)?, background, "a change of the other");

    let done = JobOutcome::Done {
        passages: 1,
        embedded: 1,
        cached: 0,
    };
    finish(&store, &root, "a.txt", Lane::Semantic, active, done)?;
    let served = row(active)?;
    assert_eq!(served.state, seeky_core::JobState::Done);
    assert_eq!(row(building)?, background, "the end of the other");
    assert_eq!(ready(building)?, [background]);

    let failed = JobOutcome::Failed {
        reason: JobErrorKind::Inference,
        attempts: 5,
    };
    finish(&store, &root, "a.txt", Lane::Semantic, building, failed)?;
    assert_eq!(row(building)?.state, seeky_core::JobState::Failed);
    assert_eq!(row(active)?, served, "a failure of the other");
    Ok(())
}

// SPEC-0007-R21: the files that a build still lacks are looked for again and
// again, so one that cannot get a vector must not come back each time.
#[test]
fn a_file_is_untried_until_a_job_ends_on_it_as_it_is() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    let root = add_root(&store, &corpus)?;
    let generation = store.ensure_text_generation(semantic_recipe(4))?;
    write_file(&store, &root, &corpus.join("a.txt"), "a", "one passage")?;
    let queue = |lane: Lane, generation: i64| {
        let trigger = JobTrigger::Watcher;
        let new = job(&root, "a.txt", lane, trigger, BAND_WATCHER, generation, 0);
        enqueue(&store, vec![new])
    };
    let end = |lane: Lane, generation: i64, outcome: JobOutcome| {
        finish(
            &store,
            &root,
            "a.txt",
            lane,
            GenerationId(generation),
            outcome,
        )
    };
    let untried = || -> Result<usize, Box<dyn std::error::Error>> {
        Ok(store.read()?.untried_targets(generation)?.len())
    };
    let done = JobOutcome::Done {
        passages: 1,
        embedded: 0,
        cached: 0,
    };

    assert_eq!(untried()?, 1, "no job saw the file");
    queue(Lane::Semantic, generation.0)?;
    assert_eq!(untried()?, 0, "a job will see it");
    for outcome in [
        JobOutcome::Failed {
            reason: JobErrorKind::Inference,
            attempts: 5,
        },
        JobOutcome::Skipped {
            reason: JobErrorKind::ModelUnavailable,
        },
        done,
    ] {
        end(Lane::Semantic, generation.0, outcome)?;
        assert_eq!(untried()?, 0, "{outcome:?} ended on the file as it is");
        queue(Lane::Fast, 0)?;
        assert_eq!(untried()?, 1, "the file changes");
        end(Lane::Fast, 0, done)?;
        assert_eq!(untried()?, 1, "the file changed");
        queue(Lane::Semantic, generation.0)?;
        assert_eq!(untried()?, 0);
    }
    assert_eq!(
        store.read()?.rebuild_targets(generation)?.len(),
        1,
        "its vector is still missing"
    );
    Ok(())
}

// SPEC-0008-R31, SPEC-0006-R38: the passages that a code file lacks on purpose
// are the ones of the text that its job saw.
#[test]
fn a_code_file_lacks_vectors_again_after_it_changed() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    let root = add_root(&store, &corpus)?;
    let generation = store.ensure_text_generation(semantic_recipe(4))?;
    let path = corpus.join("main.rs");
    write_file(&store, &root, &path, "main", "fn main() {}")?;
    let done = JobOutcome::Done {
        passages: 1,
        embedded: 0,
        cached: 0,
    };
    let queue = |lane: Lane, generation: i64| {
        let trigger = JobTrigger::Watcher;
        let new = job(&root, "main.rs", lane, trigger, BAND_WATCHER, generation, 0);
        enqueue(&store, vec![new])
    };
    queue(Lane::Semantic, generation.0)?;
    finish(&store, &root, "main.rs", Lane::Semantic, generation, done)?;
    assert!(store.read()?.rebuild_targets(generation)?.is_empty());

    queue(Lane::Fast, 0)?;
    write_file(&store, &root, &path, "main", "// It stops.\nfn stop() {}")?;
    finish(&store, &root, "main.rs", Lane::Fast, GenerationId(0), done)?;
    let missing = store.read()?.rebuild_targets(generation)?;
    assert_eq!(missing, [(root.clone(), "main.rs".to_string())]);

    queue(Lane::Semantic, generation.0)?;
    finish(&store, &root, "main.rs", Lane::Semantic, generation, done)?;
    assert!(store.read()?.rebuild_targets(generation)?.is_empty());
    Ok(())
}

#[test]
fn job_rows_are_keyed_by_root_path_lane_and_generation() -> TestResult {
    // SPEC-0007-R9: one row per key; a repeated enqueue updates in place.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;

    enqueue(
        &store,
        vec![
            job(
                &root,
                "a.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                10,
            ),
            // The same key again, from a different trigger.
            job(
                &root,
                "a.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                20,
            ),
            // The same path in another lane and another generation is another row.
            job(
                &root,
                "a.txt",
                Lane::Semantic,
                JobTrigger::Watcher,
                BAND_WATCHER,
                1,
                30,
            ),
            job(
                &root,
                "a.txt",
                Lane::Semantic,
                JobTrigger::Watcher,
                BAND_WATCHER,
                2,
                40,
            ),
        ],
    )?;

    let snapshot = store.read()?;
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].pending, 1, "the fast lane holds one row");
    assert_eq!(counts[1].pending, 2, "two generations hold two rows");
    drop(snapshot);
    Ok(())
}

#[test]
fn new_change_updates_one_pending_job() -> TestResult {
    // SPEC-0007-R9: the trigger escalates, the band strengthens, attempts and
    // the backoff reset, and the enqueue instant is kept so aging is not reset.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    enqueue(
        &store,
        vec![job(
            &root,
            "a.txt",
            Lane::Fast,
            JobTrigger::Watcher,
            BAND_BULK,
            0,
            10,
        )],
    )?;
    store
        .writer()
        .submit(WriteCommand::DeferJob {
            id: seeky_core::JobId(1),
            attempts: 3,
            not_before_ms: 5,
            reason: JobErrorKind::Busy,
        })?
        .wait()?;
    enqueue(
        &store,
        vec![job(
            &root,
            "a.txt",
            Lane::Fast,
            JobTrigger::UserOpened,
            BAND_RECENT,
            0,
            99,
        )],
    )?;

    let snapshot = store.read()?;
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].pending, 1);
    assert_eq!(counts[0].in_backoff, 0, "the new change clears the backoff");
    drop(snapshot);

    let connection = raw(&test_dir);
    let (trigger, priority, attempts, not_before, enqueued_at): (
        String,
        i64,
        i64,
        Option<i64>,
        i64,
    ) = connection
        .query_row(
            "SELECT trigger, priority, attempts, not_before, enqueued_at FROM jobs WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(trigger, "UserOpened", "a user trigger escalates the job");
    assert_eq!(priority, i64::from(BAND_RECENT));
    assert_eq!(attempts, 0, "the file version changed");
    assert_eq!(not_before, None);
    assert_eq!(enqueued_at, 10, "aging is not reset by a re-submission");
    Ok(())
}

/// `(trigger, priority, attempts, not_before, last_error_kind, enqueued_at)` of
/// one job row.
type RowState = (String, i64, i64, Option<i64>, Option<String>, i64);

fn row_state(test_dir: &TestDir, rel_path: &str) -> RowState {
    raw(test_dir)
        .query_row(
            "SELECT trigger, priority, attempts, not_before, last_error_kind, enqueued_at
             FROM jobs WHERE rel_path = ?1",
            [rel_path],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap()
}

#[test]
fn coalescing_never_escalates_with_ocr_backfill() -> TestResult {
    // SPEC-0007-R46: `OcrBackfill` is the weakest trigger. Enqueued onto a
    // pending row it changes nothing — not the trigger, the band, the
    // attempts, the backoff, or the enqueue instant; onto a terminal row it
    // re-arms the row at its own band.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    let semantic = |rel_path: &str, trigger: JobTrigger, priority: i32, at: i64| {
        job(&root, rel_path, Lane::Semantic, trigger, priority, 1, at)
    };
    enqueue(
        &store,
        vec![
            semantic("bulk.pdf", JobTrigger::BulkScan, BAND_BULK, 10),
            semantic(
                "backfill.pdf",
                JobTrigger::OcrBackfill,
                BAND_OCR_BACKFILL,
                10,
            ),
            semantic("done.pdf", JobTrigger::BulkScan, BAND_BULK, 10),
        ],
    )?;
    store
        .writer()
        .submit(WriteCommand::DeferJob {
            id: seeky_core::JobId(1),
            attempts: 2,
            not_before_ms: 50,
            reason: JobErrorKind::Busy,
        })?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::FinishJob {
            id: seeky_core::JobId(3),
            outcome: JobOutcome::Done {
                passages: 1,
                embedded: 0,
                cached: 0,
            },
        })?
        .wait()?;
    let bulk_before = row_state(&test_dir, "bulk.pdf");
    let backfill_before = row_state(&test_dir, "backfill.pdf");

    enqueue(
        &store,
        ["bulk.pdf", "backfill.pdf", "done.pdf"]
            .into_iter()
            .map(|rel_path| semantic(rel_path, JobTrigger::OcrBackfill, BAND_OCR_BACKFILL, 99))
            .collect(),
    )?;

    assert_eq!(row_state(&test_dir, "bulk.pdf"), bulk_before);
    assert_eq!(row_state(&test_dir, "backfill.pdf"), backfill_before);
    let (trigger, priority, attempts, _, _, enqueued_at) = row_state(&test_dir, "done.pdf");
    assert_eq!(trigger, JobTrigger::OcrBackfill.as_str());
    assert_eq!(priority, i64::from(BAND_OCR_BACKFILL));
    assert_eq!(attempts, 0);
    assert_eq!(
        enqueued_at, 99,
        "a terminal row re-arms with a fresh instant"
    );
    Ok(())
}

#[test]
fn user_open_escalates_a_pending_ocr_backfill_row() -> TestResult {
    // SPEC-0007-R46: a stronger change on a file with a pending `OcrBackfill`
    // row escalates it as for any trigger, keeping its enqueue instant.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    enqueue(
        &store,
        vec![job(
            &root,
            "scan.pdf",
            Lane::Semantic,
            JobTrigger::OcrBackfill,
            BAND_OCR_BACKFILL,
            1,
            10,
        )],
    )?;
    enqueue(
        &store,
        vec![job(
            &root,
            "scan.pdf",
            Lane::Semantic,
            JobTrigger::UserOpened,
            BAND_USER_OPEN,
            1,
            99,
        )],
    )?;
    let (trigger, priority, _, _, _, enqueued_at) = row_state(&test_dir, "scan.pdf");
    assert_eq!(trigger, JobTrigger::UserOpened.as_str());
    assert_eq!(priority, i64::from(BAND_USER_OPEN));
    assert_eq!(enqueued_at, 10);
    Ok(())
}

#[test]
fn terminal_job_rearms_in_place() -> TestResult {
    // SPEC-0007-R9: a done/skipped/failed row is re-armed, never duplicated.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    enqueue(
        &store,
        vec![job(
            &root,
            "a.txt",
            Lane::Fast,
            JobTrigger::Watcher,
            BAND_WATCHER,
            0,
            10,
        )],
    )?;
    store
        .writer()
        .submit(WriteCommand::FinishJob {
            id: seeky_core::JobId(1),
            outcome: JobOutcome::Done {
                passages: 2,
                embedded: 0,
                cached: 0,
            },
        })?
        .wait()?;
    assert_eq!(store.read()?.job_counts()?[0].done, 1);

    enqueue(
        &store,
        vec![job(
            &root,
            "a.txt",
            Lane::Fast,
            JobTrigger::UserReindex,
            BAND_RECENT,
            0,
            55,
        )],
    )?;
    let snapshot = store.read()?;
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].done, 0);
    assert_eq!(counts[0].pending, 1, "one row, re-armed");
    let ready = snapshot.ready_jobs(Lane::Fast, None, 10)?;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].id.0, 1, "the same row keeps its id");
    assert_eq!(
        ready[0].enqueued_at_ms, 55,
        "a new version starts a new age"
    );
    Ok(())
}

#[test]
fn permanent_and_exhausted_outcomes_are_terminal() -> TestResult {
    // SPEC-0007-R10: skipped and failed are terminal and counted apart.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    enqueue(
        &store,
        vec![
            job(
                &root,
                "a.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                1,
            ),
            job(
                &root,
                "b.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                2,
            ),
        ],
    )?;
    for (id, outcome) in [
        (
            1,
            JobOutcome::Skipped {
                reason: JobErrorKind::Encrypted,
            },
        ),
        (
            2,
            JobOutcome::Failed {
                reason: JobErrorKind::Busy,
                attempts: 5,
            },
        ),
    ] {
        store
            .writer()
            .submit(WriteCommand::FinishJob {
                id: seeky_core::JobId(id),
                outcome,
            })?
            .wait()?;
    }
    let snapshot = store.read()?;
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].skipped, 1);
    assert_eq!(counts[0].failed, 1);
    assert!(snapshot.ready_jobs(Lane::Fast, None, 10)?.is_empty());
    drop(snapshot);
    let connection = raw(&test_dir);
    let reason: String = connection
        .query_row("SELECT last_error_kind FROM jobs WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(reason, "encrypted", "the reason is typed, never free text");
    let attempts: i64 = connection
        .query_row("SELECT attempts FROM jobs WHERE id = 2", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(attempts, 5);
    Ok(())
}

#[test]
fn model_unavailable_failures_are_listed_and_rearmable() -> TestResult {
    // Regression: semantic jobs that failed only because no model was loaded
    // are found, and a re-enqueue makes them pending with fresh attempts.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    let semantic = |path: &str, at: i64| {
        job(
            &root,
            path,
            Lane::Semantic,
            JobTrigger::BulkScan,
            BAND_WATCHER,
            2,
            at,
        )
    };
    enqueue(
        &store,
        vec![
            semantic("a.txt", 1),
            semantic("b.txt", 2),
            semantic("c.txt", 3),
        ],
    )?;
    for (id, reason) in [(1, JobErrorKind::ModelUnavailable), (2, JobErrorKind::Busy)] {
        store
            .writer()
            .submit(WriteCommand::FinishJob {
                id: seeky_core::JobId(id),
                outcome: JobOutcome::Failed {
                    reason,
                    attempts: 4,
                },
            })?
            .wait()?;
    }
    let failed = store.read()?.semantic_jobs_failed_for_model()?;
    assert_eq!(
        failed,
        vec![(root.clone(), "a.txt".to_string(), GenerationId(2))],
        "only the model_unavailable failure is listed"
    );

    enqueue(&store, vec![semantic("a.txt", 10)])?;
    assert!(store.read()?.semantic_jobs_failed_for_model()?.is_empty());
    let connection = raw(&test_dir);
    let (state, attempts): (String, i64) = connection
        .query_row("SELECT state, attempts FROM jobs WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!((state.as_str(), attempts), ("pending", 0));
    Ok(())
}

// SPEC-0007-R75: the jobs of one folder that ended because the file, its disk, or the
// database was out of reach. Not those that found something out about the file, those
// that a model can do again, those that wait, and those of another folder.
#[test]
fn jobs_that_left_their_file_unread_are_listed_per_folder() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let mut roots = Vec::new();
    for name in ["one", "two"] {
        let folder = test_dir.join(name);
        std::fs::create_dir_all(&folder)?;
        roots.push(add_root(&store, &folder)?);
    }
    let lanes = [
        (Lane::Fast, GenerationId(0)),
        (Lane::Semantic, GenerationId(2)),
    ];
    let trigger = JobTrigger::Watcher;
    let queue = |root: &str, name: &str, (lane, generation): (Lane, GenerationId)| {
        let job = job(root, name, lane, trigger, BAND_WATCHER, generation.0, 1);
        enqueue(&store, vec![job])
    };
    for root in &roots {
        for (reason, (lane, generation)) in JobErrorKind::ALL
            .into_iter()
            .flat_map(|reason| lanes.map(|lane| (reason, lane)))
        {
            queue(root, reason.as_str(), (lane, generation))?;
            let outcome = if reason.is_transient() {
                JobOutcome::Failed {
                    reason,
                    attempts: 5,
                }
            } else {
                JobOutcome::Skipped { reason }
            };
            finish(&store, root, reason.as_str(), lane, generation, outcome)?;
        }
        // This one waits for its next try.
        queue(root, "waits", lanes[0])?;
        let row = store
            .read()?
            .job_row(root, "waits", lanes[0].0, lanes[0].1)?;
        store
            .writer()
            .submit(WriteCommand::DeferJob {
                id: row.ok_or("a job row")?.id,
                attempts: 2,
                not_before_ms: 4_000_000_000_000_000,
                reason: JobErrorKind::Io,
            })?
            .wait()?;
    }

    for root in &roots {
        let mut unread = Vec::new();
        for job in store.read()?.unread_jobs(root)? {
            assert_eq!((&job.root_id, job.trigger), (root, trigger));
            unread.push((job.rel_path.0, job.lane.as_str(), job.generation.0));
        }
        unread.sort();
        let expected: Vec<_> = ["busy", "io", "permission_denied", "store", "vanished"]
            .into_iter()
            .flat_map(|reason| [(reason, "fast", 0), (reason, "semantic", 2)])
            .map(|(reason, lane, generation)| (reason.to_string(), lane, generation))
            .collect();
        assert_eq!(unread, expected);
    }
    Ok(())
}

#[test]
fn deferred_job_is_not_ready_until_its_instant() -> TestResult {
    // SPEC-0007-R10: a transient failure parks the job with its attempts.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    enqueue(
        &store,
        vec![job(
            &root,
            "a.txt",
            Lane::Fast,
            JobTrigger::Watcher,
            BAND_WATCHER,
            0,
            1,
        )],
    )?;
    store
        .writer()
        .submit(WriteCommand::DeferJob {
            id: seeky_core::JobId(1),
            attempts: 2,
            not_before_ms: 4_000_000_000_000_000,
            reason: JobErrorKind::Busy,
        })?
        .wait()?;
    let snapshot = store.read()?;
    assert!(
        snapshot.ready_jobs(Lane::Fast, None, 10)?.is_empty(),
        "a job in backoff is not ready"
    );
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].in_backoff, 1);
    drop(snapshot);
    let connection = raw(&test_dir);
    let (state, attempts, reason): (String, i64, String) = connection
        .query_row(
            "SELECT state, attempts, last_error_kind FROM jobs WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(state, "pending", "a deferral is not terminal");
    assert_eq!(attempts, 2);
    assert_eq!(reason, "busy");
    Ok(())
}

#[test]
fn ready_jobs_are_ordered_by_priority_then_age() -> TestResult {
    // SPEC-0007-R11: the durable read order is (priority, enqueue, id).
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    enqueue(
        &store,
        vec![
            job(
                &root,
                "bulk.txt",
                Lane::Fast,
                JobTrigger::BulkScan,
                BAND_BULK,
                0,
                1,
            ),
            job(
                &root,
                "user.txt",
                Lane::Fast,
                JobTrigger::UserOpened,
                BAND_RECENT,
                0,
                50,
            ),
            job(
                &root,
                "watcher.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                10,
            ),
        ],
    )?;
    let snapshot = store.read()?;
    let ready = snapshot.ready_jobs(Lane::Fast, None, 10)?;
    let paths: Vec<&str> = ready.iter().map(|job| job.rel_path.as_str()).collect();
    assert_eq!(paths, vec!["user.txt", "watcher.txt", "bulk.txt"]);
    assert_eq!(snapshot.queued_since_ms()?, Some(1));
    Ok(())
}

#[test]
fn prune_jobs_is_root_scoped() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first = test_dir.join("one");
    let second = test_dir.join("two");
    std::fs::create_dir_all(&first)?;
    std::fs::create_dir_all(&second)?;
    let one = add_root(&store, &first)?;
    let two = add_root(&store, &second)?;
    enqueue(
        &store,
        vec![
            job(
                &one,
                "a.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                1,
            ),
            job(
                &two,
                "a.txt",
                Lane::Fast,
                JobTrigger::Watcher,
                BAND_WATCHER,
                0,
                1,
            ),
        ],
    )?;
    store
        .writer()
        .submit(WriteCommand::PruneJobs {
            root_id: one.clone(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    assert_eq!(snapshot.job_counts()?[0].pending, 1);
    assert!(
        snapshot
            .ready_jobs(Lane::Fast, None, 10)?
            .iter()
            .all(|job| job.root_id == two)
    );
    Ok(())
}
