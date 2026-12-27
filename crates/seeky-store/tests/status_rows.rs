//! Counting the files of an upgraded store and of a new generation while the
//! store is in use (ADR-0097, SPEC-0006-R63, R65).
//!
//! `one_per_command` makes the writer count exactly one file before it takes
//! each command, so the tests decide how far the count is without a clock.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use common::{TestDir, TestResult, raw};
use seeky_core::StorageEvent;
use seeky_store::{CountingPace, Store, StoreConfig, StoreError, TestHooks, WriteCommand};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::Duration;

const FILES: usize = 12;
const HOUR: Duration = Duration::from_secs(3600);

fn one_per_command() -> CountingPace {
    CountingPace {
        files: 1,
        time: HOUR,
        pause: HOUR,
        at_least_every: Duration::ZERO,
        retry: Duration::ZERO,
    }
}

/// Open as the application does: checks deferred, the count paced.
fn open_paced(dir: &TestDir, counting: CountingPace) -> Result<Store, StoreError> {
    open_counting_checks(dir, counting, &Arc::new(AtomicU64::new(0)))
}

fn open_counting_checks(
    dir: &TestDir,
    counting: CountingPace,
    page_checks: &Arc<AtomicU64>,
) -> Result<Store, StoreError> {
    Store::open_with(
        StoreConfig {
            defer_checks: true,
            ..common::config(dir)
        },
        common::disk(),
        TestHooks {
            quick_checks: Some(page_checks.clone()),
            counting,
            ..TestHooks::default()
        },
    )
}

fn path(dir: &TestDir, index: usize) -> PathBuf {
    dir.join("corpus").join(format!("doc-{index:02}.txt"))
}

fn write(store: &Store, dir: &TestDir, index: usize, lines: usize) -> TestResult {
    let root = store
        .read()?
        .get_root_by_path(&dir.join("corpus").to_string_lossy())?
        .unwrap();
    let body = "a line of text\n".repeat(lines);
    common::write_file(store, &root.id, &path(dir, index), "doc", &body)?;
    Ok(())
}

/// A store with `FILES` files of two passages, the first passage of each one
/// embedded. The caller closes it.
fn filled_store(dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let store = common::open(dir)?;
    let root = common::add_root(&store, &dir.join("corpus"))?;
    store.ensure_text_generation(common::semantic_recipe(4))?;
    for index in 0..FILES {
        write(&store, dir, index, 2)?;
        common::write_first_passage_vector(
            &store,
            &root,
            &path(dir, index),
            "a line of text",
            vec![1.0, 0.0, 0.0, 0.0],
        )?;
    }
    Ok(store)
}

const DROP_PAGE_VERSIONS: &str = "
    ALTER TABLE ocr_pages DROP COLUMN source_size;
    ALTER TABLE ocr_pages DROP COLUMN source_modified_ns;
    PRAGMA user_version = 15;";

/// Turn a closed store into what schema 15 leaves behind after a clean stop.
fn downgrade_to_v15(dir: &TestDir) -> TestResult {
    let connection = raw(dir);
    connection.execute_batch(DROP_PAGE_VERSIONS)?;
    connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    drop(connection);
    write_stamp(dir)
}

/// The same, with a table that cannot get a column, so the step to 16 fails.
fn downgrade_to_v15_that_cannot_be_upgraded(dir: &TestDir) -> TestResult {
    downgrade_to_v15(dir)?;
    let connection = raw(dir);
    connection.execute_batch(
        "ALTER TABLE ocr_pages RENAME TO ocr_pages_kept;
         CREATE VIEW ocr_pages AS SELECT * FROM ocr_pages_kept;
         CREATE TRIGGER ocr_pages_delete INSTEAD OF DELETE ON ocr_pages BEGIN SELECT 1; END;
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    drop(connection);
    write_stamp(dir)
}

fn has_page_versions(dir: &TestDir) -> bool {
    raw(dir)
        .prepare("SELECT source_size, source_modified_ns FROM ocr_pages")
        .is_ok()
}

/// Turn a closed store into what 0.7.7 leaves behind after a clean stop.
fn downgrade_to_v14(dir: &TestDir) -> TestResult {
    let connection = raw(dir);
    connection.execute_batch(DROP_PAGE_VERSIONS)?;
    connection.execute_batch(
        "DROP TABLE file_semantic;
         DROP TABLE root_semantic;
         DROP INDEX idx_jobs_backoff;
         ALTER TABLE generations DROP COLUMN counted_through;
         DELETE FROM store_meta WHERE key LIKE 'total_%' OR key = 'status_rows_version';
         PRAGMA user_version = 14;
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    drop(connection);
    write_stamp(dir)
}

/// Run `sql` next to a writer that tries its failed step again without a pause.
fn execute_patiently(dir: &TestDir, sql: &str) -> TestResult {
    let connection = raw(dir);
    connection.busy_timeout(Duration::from_secs(60))?;
    connection.execute_batch(sql)?;
    Ok(())
}

/// The clean-shutdown stamp of the database file as it is.
fn write_stamp(dir: &TestDir) -> TestResult {
    let path = dir.data_dir().join("seeky.db");
    let header = std::fs::read(&path)?;
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
    let metadata = std::fs::metadata(&path)?;
    let modified = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)?;
    std::fs::write(
        dir.data_dir().join(".clean-shutdown"),
        format!(
            "v2 {} {} {} {} {}\n",
            metadata.len(),
            modified.as_secs(),
            modified.subsec_nanos(),
            number(24),
            number(60)
        ),
    )?;
    Ok(())
}

fn schema_version(dir: &TestDir) -> i64 {
    raw(dir)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

/// Files that the active generation has no row for yet.
fn uncounted(dir: &TestDir) -> usize {
    let left: i64 = raw(dir)
        .query_row(
            "SELECT COUNT(f.id) FROM generations g
             LEFT JOIN files f ON f.id > g.counted_through
             WHERE g.state = 'active'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    usize::try_from(left).unwrap()
}

/// Whether the active generation still says that it is being counted.
fn counting(dir: &TestDir) -> bool {
    raw(dir)
        .query_row(
            "SELECT counted_through IS NOT NULL FROM generations WHERE state = 'active'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// The status of a store without its rows: no error, and no number that could
/// be taken for a result.
fn assert_reads_say_counting(store: &Store) -> TestResult {
    let coverage = store.read()?.coverage()?;
    assert_eq!(coverage.len(), 1);
    assert!(coverage[0].counting);
    assert_eq!(
        (coverage[0].files_total, coverage[0].passages_total),
        (0, 0)
    );
    let roots = store.root_coverage()?;
    assert_eq!(roots.len(), 1);
    assert!(roots[0].counting && !roots[0].is_complete());
    Ok(())
}

/// A command that changes no file.
fn command(store: &Store) -> Result<(), StoreError> {
    let setting = ("k".to_string(), "v".to_string());
    store
        .writer()
        .submit(WriteCommand::Settings(vec![setting]))?
        .wait()
        .map(|_| ())
}

/// Send commands until every file is counted and the totals are stored. Returns
/// how many it took.
fn finish_count(store: &Store, dir: &TestDir) -> Result<usize, StoreError> {
    let mut commands = 0;
    while counting(dir) {
        assert!(commands < 5 * FILES, "the count makes no progress");
        command(store)?;
        commands += 1;
    }
    command(store)?;
    Ok(commands)
}

/// Every total, and every row and sum of a live generation.
fn rows(dir: &TestDir) -> Vec<String> {
    let connection = raw(dir);
    let mut statement = connection
        .prepare(
            "SELECT 'file ' || generation_id || ' ' || file_id || ' ' || passages || ' '
                    || embedded || ' ' || complete FROM file_semantic
             WHERE generation_id IN (SELECT id FROM generations
                                     WHERE state IN ('active', 'building'))
             UNION ALL
             SELECT 'root ' || generation_id || ' ' || files || ' ' || passages || ' '
                    || embedded || ' ' || complete FROM root_semantic
             WHERE generation_id IN (SELECT id FROM generations
                                     WHERE state IN ('active', 'building'))
             UNION ALL
             SELECT key || ' ' || value FROM store_meta WHERE key LIKE 'total_%'
             ORDER BY 1",
        )
        .unwrap();
    let rows = statement.query_map([], |row| row.get(0)).unwrap();
    rows.collect::<rusqlite::Result<_>>().unwrap()
}

/// Close the store, and compare its rows with those of a complete new count.
fn assert_rows_match_a_new_count(store: Store, dir: &TestDir) -> TestResult {
    store.shutdown()?;
    let kept = rows(dir);
    assert!(kept.iter().any(|row| row.starts_with("total_vectors")));
    raw(dir).execute(
        "DELETE FROM store_meta WHERE key = 'status_rows_version'",
        [],
    )?;
    common::open(dir)?.shutdown()?;
    assert_eq!(kept, rows(dir));
    Ok(())
}

// SPEC-0006-R60, R63: after a clean stop of 0.7.7 the open runs no page check,
// creates the tables, and counts for one step only.
#[test]
fn v14_store_upgrades_without_blocking_open() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;

    let page_checks = Arc::new(AtomicU64::new(0));
    let pace = CountingPace {
        at_least_every: HOUR,
        ..one_per_command()
    };
    let store = open_counting_checks(&dir, pace, &page_checks)?;
    assert_eq!(page_checks.load(Ordering::Relaxed), 0);
    assert!(!store.page_check_pending());
    assert_eq!(schema_version(&dir), 16);
    assert_eq!(uncounted(&dir), FILES - 1, "one step of one file");
    store.shutdown()?;

    let pace = CountingPace {
        files: usize::MAX,
        ..one_per_command()
    };
    let store = open_paced(&dir, pace)?;
    assert!(!counting(&dir), "a small index is counted in the open");
    command(&store)?;
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R63: a migration never runs on pages that nobody looked at, and the
// open does not wait for that look.
#[test]
fn v14_store_is_upgraded_after_the_deferred_page_check() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;
    std::fs::remove_file(dir.data_dir().join(".clean-shutdown"))?;

    let store = open_paced(&dir, one_per_command())?;
    assert!(store.page_check_pending());
    write(&store, &dir, FILES, 3)?;
    command(&store)?;
    assert_eq!(schema_version(&dir), 14, "the pages are not checked yet");
    assert_reads_say_counting(&store)?;

    store.run_deferred_checks(|| {})?;
    command(&store)?;
    command(&store)?;
    assert_eq!(schema_version(&dir), 16);
    finish_count(&store, &dir)?;
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R63, SPEC-0013-R19: without a model there is no generation to look
// up, and at v14 no table to look in.
#[test]
fn v14_store_without_a_model_has_a_coverage() -> TestResult {
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    common::add_root(&store, &dir.join("corpus"))?;
    write(&store, &dir, 0, 2)?;
    store.shutdown()?;
    downgrade_to_v14(&dir)?;
    std::fs::remove_file(dir.data_dir().join(".clean-shutdown"))?;

    let store = open_paced(&dir, one_per_command())?;
    assert_eq!(schema_version(&dir), 14);
    let roots = store.root_coverage()?;
    assert_eq!(roots.len(), 1);
    assert_eq!((roots[0].generation_id, roots[0].counting), (None, false));
    assert!(!roots[0].is_complete());
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R63: an upgrade that fails, for example because the disk is full,
// leaves a store that works.
#[test]
fn failed_upgrade_opens_at_v14_and_is_tried_again() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;
    // A table with the name of the new index makes the step fail.
    raw(&dir).execute_batch("CREATE TABLE idx_jobs_backoff (x INTEGER);")?;

    common::open(&dir)?.shutdown()?;
    assert_eq!(schema_version(&dir), 14);
    let store = open_paced(&dir, one_per_command())?;
    write(&store, &dir, FILES, 3)?;
    assert_eq!(schema_version(&dir), 14);
    assert_eq!(store.read()?.counts()?.documents, FILES as i64 + 1);
    assert_reads_say_counting(&store)?;

    execute_patiently(&dir, "DROP TABLE idx_jobs_backoff;")?;
    command(&store)?;
    command(&store)?;
    assert_eq!(schema_version(&dir), 16);
    finish_count(&store, &dir)?;
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R80: after a clean stop at v15 the open adds the columns itself.
#[test]
fn a_v15_store_is_upgraded_by_the_open_after_a_clean_stop() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v15(&dir)?;

    let page_checks = Arc::new(AtomicU64::new(0));
    let store = open_counting_checks(&dir, one_per_command(), &page_checks)?;
    assert_eq!(page_checks.load(Ordering::Relaxed), 0);
    assert_eq!(schema_version(&dir), 16);
    assert!(store.page_versions_known());
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R80, R61: after an unclean stop the open does not wait, and the
// columns are there before the caller hears that the pages are sound.
#[test]
fn a_v15_store_is_upgraded_after_the_deferred_page_check() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v15(&dir)?;
    std::fs::remove_file(dir.data_dir().join(".clean-shutdown"))?;

    let store = open_paced(&dir, one_per_command())?;
    let events = store.subscribe();
    assert!(store.page_check_pending());
    write(&store, &dir, FILES, 3)?;
    command(&store)?;
    assert_eq!(schema_version(&dir), 15, "the pages are not checked yet");
    assert!(!store.page_versions_known());

    let mut signals = 0;
    store.run_deferred_checks(|| {
        signals += 1;
        assert_eq!(schema_version(&dir), 16);
        assert!(store.page_versions_known());
    })?;
    assert_eq!(signals, 1);
    command(&store)?;
    assert!(has_page_versions(&dir));
    let ready = events
        .try_iter()
        .filter(|event| *event == StorageEvent::PageVersionsReady)
        .count();
    assert_eq!(ready, 1);
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R80: a step that fails leaves a store at v15 that works and stops
// with a valid stamp, and the writer tries again.
#[test]
fn a_failed_upgrade_to_16_is_tried_again() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v15_that_cannot_be_upgraded(&dir)?;
    let stamp = dir.data_dir().join(".clean-shutdown");

    let store = open_paced(&dir, one_per_command())?;
    write(&store, &dir, FILES, 3)?;
    assert_eq!(schema_version(&dir), 15);
    assert!(!store.page_versions_known());
    assert_eq!(store.read()?.counts()?.documents, FILES as i64 + 1);
    assert!(!store.root_coverage()?[0].counting, "v15 has its rows");
    store.shutdown()?;
    assert!(stamp.is_file());

    // After an unclean stop the failed step does not count as failed recovery.
    std::fs::remove_file(&stamp)?;
    let store = open_paced(&dir, one_per_command())?;
    let mut signals = 0;
    assert!(store.run_deferred_checks(|| signals += 1)?.finished);
    assert_eq!(signals, 1);
    assert!(!store.page_versions_known());
    store.shutdown()?;
    assert!(stamp.is_file());

    let page_checks = Arc::new(AtomicU64::new(0));
    let store = open_counting_checks(&dir, one_per_command(), &page_checks)?;
    assert_eq!(page_checks.load(Ordering::Relaxed), 0);
    let events = store.subscribe();
    execute_patiently(
        &dir,
        "BEGIN IMMEDIATE;
         DROP VIEW ocr_pages;
         ALTER TABLE ocr_pages_kept RENAME TO ocr_pages;
         COMMIT;",
    )?;
    // Nothing is asked of the store: the writer tries again on its own.
    while events.recv_timeout(Duration::from_secs(60))? != StorageEvent::PageVersionsReady {}
    assert!(store.page_versions_known());
    assert_eq!(schema_version(&dir), 16);
    assert!(has_page_versions(&dir));
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R65: the cursor is stored with the rows, so a kill loses at most
// the step that was running.
#[test]
fn interrupted_backfill_resumes() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;

    let store = open_paced(&dir, one_per_command())?;
    for _ in 0..4 {
        command(&store)?;
    }
    store.simulate_crash_for_test()?;
    let left = uncounted(&dir);
    assert!((FILES - 6..=FILES - 5).contains(&left), "left: {left}");

    let store = open_paced(&dir, one_per_command())?;
    assert_eq!(uncounted(&dir), left, "nothing before the page check");
    store.run_deferred_checks(|| {})?;
    let commands = finish_count(&store, &dir)?;
    assert!(commands <= left + 1, "{commands} commands for {left} files");
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R65: under constant load the commands go on between the steps, and
// the steps between the commands.
#[test]
fn counting_does_not_hold_back_commands() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;
    let store = open_paced(&dir, one_per_command())?;

    let queued: Vec<_> = (0..4)
        .map(|_| {
            store
                .writer()
                .submit(WriteCommand::WarmHighDf { exact: false })
                .expect("queue")
        })
        .collect();
    for pending in queued {
        pending.wait()?;
    }
    // One step in the open and one before each command; the next one may
    // already have run. The writer takes what waits as one batch.
    let left = uncounted(&dir);
    assert!((FILES - 6..FILES - 1).contains(&left), "left: {left}");
    store.shutdown()?;
    Ok(())
}

// SPEC-0006-R65: a new generation has rows of its own.
#[test]
fn a_new_generation_is_counted() -> TestResult {
    let dir = TestDir::new()?;
    drop(filled_store(&dir)?);
    // A slow computer must not end the first step of the count early.
    let whole = CountingPace {
        time: HOUR,
        ..CountingPace::default()
    };
    let store = open_paced(&dir, whole)?;
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(common::semantic_recipe(8)))?
        .wait()?;
    let building = |sql: &str| -> i64 {
        raw(&dir)
            .query_row(
                &format!("SELECT {sql} FROM generations WHERE state = 'building'"),
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(
        building("counted_through IS NULL"),
        1,
        "a small index is counted in the command"
    );
    assert_eq!(
        building("(SELECT passages FROM root_semantic WHERE generation_id = id)"),
        2 * FILES as i64
    );
    assert_rows_match_a_new_count(store, &dir)?;

    let store = open_paced(&dir, one_per_command())?;
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(common::semantic_recipe(16)))?
        .wait()?;
    assert_eq!(building("counted_through IS NOT NULL"), 1);
    for _ in 0..=FILES {
        command(&store)?;
    }
    assert_eq!(building("counted_through IS NULL"), 1);
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R65: files written, changed, and deleted during the count, on both
// sides of the cursor.
#[test]
fn rows_written_while_counting_are_exact() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;
    let store = open_paced(&dir, one_per_command())?;
    let root = store.read()?.list_roots()?[0].id.clone();
    let remove = |index: usize| {
        store
            .writer()
            .submit(WriteCommand::RemovePath {
                root_id: root.clone(),
                rel_path: format!("doc-{index:02}.txt"),
            })?
            .wait()
    };
    write(&store, &dir, 0, 5)?;
    remove(1)?;
    remove(FILES - 1)?;
    write(&store, &dir, FILES - 2, 1)?;
    write(&store, &dir, FILES, 4)?;
    assert!(counting(&dir), "the changes came during the count");
    finish_count(&store, &dir)?;
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R65: status rows are never worth a user's write.
#[test]
fn a_failed_counting_step_fails_no_command() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    downgrade_to_v14(&dir)?;
    let pace = CountingPace {
        at_least_every: HOUR,
        ..one_per_command()
    };
    open_paced(&dir, pace)?.shutdown()?;
    let left = uncounted(&dir);
    assert_eq!(left, FILES - 1);
    raw(&dir).execute_batch(
        "CREATE TRIGGER broken BEFORE INSERT ON file_semantic
         BEGIN SELECT RAISE(ABORT, 'no'); END;
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    write_stamp(&dir)?;

    let store = open_paced(&dir, one_per_command())?;
    assert!(!store.page_check_pending(), "nothing else holds the count");
    let before = rows(&dir);
    for _ in 0..3 {
        command(&store)?;
    }
    assert_eq!(uncounted(&dir), left);
    assert_eq!(rows(&dir), before);

    execute_patiently(&dir, "DROP TRIGGER broken;")?;
    finish_count(&store, &dir)?;
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R64: the collection of the open itself removes vectors that no
// command counted.
#[test]
fn totals_are_exact_after_the_open_collects() -> TestResult {
    let dir = TestDir::new()?;
    let store = filled_store(&dir)?;
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(common::semantic_recipe(8)))?
        .wait()?;
    let generation: i64 = raw(&dir).query_row(
        "SELECT id FROM generations WHERE state = 'building'",
        [],
        |row| row.get(0),
    )?;
    store
        .writer()
        .submit(WriteCommand::Abandon(seeky_core::GenerationId(generation)))?
        .wait()?;
    store.shutdown()?;
    // An abandoned generation with vectors is what a stopped build leaves.
    raw(&dir).execute(
        "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
         SELECT MAX(i.id), 'passage', p.id, x'00' FROM passages p, index_instances i
         WHERE i.kind = 'vector' GROUP BY p.id",
        [],
    )?;
    raw(&dir).execute(
        "UPDATE store_meta SET value = value + ?1 WHERE key = 'total_vectors'",
        [2 * FILES as i64],
    )?;

    let store = common::open(&dir)?;
    assert_eq!(store.read()?.counts()?.embeddings, FILES as i64);
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R61, R64: neither do vectors without a passage, which an older build
// left, stay in the totals when the check after a kill removes them.
#[test]
fn totals_are_exact_after_dead_rows_are_pruned() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    raw(&dir).execute_batch(
        "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
         SELECT MAX(id), 'passage', 900000000, x'00' FROM index_instances
         WHERE kind = 'vector';
         UPDATE store_meta SET value = value + 1 WHERE key = 'total_vectors';",
    )?;
    std::fs::remove_file(dir.data_dir().join(".clean-shutdown"))?;

    let store = open_paced(&dir, CountingPace::default())?;
    store.run_deferred_checks(|| {})?;
    assert_eq!(store.read()?.counts()?.embeddings, FILES as i64);
    assert_rows_match_a_new_count(store, &dir)
}

// SPEC-0006-R64: SQLite may give up a whole transaction when one command fails.
// The totals are stored, so a part of such a batch must not reach the disk.
#[test]
fn a_lost_transaction_fails_its_whole_batch() -> TestResult {
    let dir = TestDir::new()?;
    filled_store(&dir)?.shutdown()?;
    raw(&dir).execute_batch(
        "CREATE TRIGGER lose_the_transaction BEFORE INSERT ON files WHEN NEW.title = 'lost'
         BEGIN SELECT RAISE(ROLLBACK, 'lost'); END;",
    )?;
    let armed = Arc::new(AtomicBool::new(true));
    let (inside, release) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let (hook_armed, hook_inside, hook_release) = (armed.clone(), inside.clone(), release.clone());
    let store = common::open_with(
        &dir,
        TestHooks {
            before_commit: Some(Arc::new(move || {
                if hook_armed.swap(false, Ordering::SeqCst) {
                    hook_inside.wait();
                    hook_release.wait();
                }
            })),
            ..TestHooks::default()
        },
    )?;
    let root = store.read()?.list_roots()?[0].id.clone();
    let writer = store.writer();
    let first = writer.submit(WriteCommand::Settings(vec![("k".into(), "v".into())]))?;
    inside.wait();
    // They wait together behind the first command, so they become one batch.
    let batch = ["before", "lost", "after"]
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let file = common::file_record(&root, &path(&dir, FILES + index), title, "text");
            writer.submit(WriteCommand::CommitFile {
                file,
                passages: common::passages("text"),
                jobs_done: Vec::new(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    release.wait();
    first.wait()?;
    for pending in batch {
        assert!(pending.wait().is_err());
    }
    assert_eq!(store.read()?.counts()?.documents, FILES as i64);

    write(&store, &dir, FILES + 3, 2)?;
    assert_eq!(store.read()?.counts()?.documents, FILES as i64 + 1);
    assert_rows_match_a_new_count(store, &dir)
}

/// A store of 0.7.7 after a clean stop, with damage in an index page that only
/// the last file needs.
fn damaged_v14_store() -> Result<TestDir, Box<dyn std::error::Error>> {
    let dir = TestDir::new()?;
    let store = filled_store(&dir)?;
    // Enough passages for pages of their own.
    write(&store, &dir, FILES, 5_000)?;
    store.shutdown()?;
    downgrade_to_v14(&dir)?;
    let page: i64 = raw(&dir).query_row(
        "SELECT pageno FROM dbstat WHERE name = 'idx_passages_chunking' AND pagetype = 'leaf'
         ORDER BY path DESC LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    let database = dir.data_dir().join("seeky.db");
    let mut bytes = std::fs::read(&database)?;
    let size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    let start = (usize::try_from(page)? - 1) * size;
    bytes[start..start + size].fill(0xFF);
    std::fs::write(&database, &bytes)?;
    write_stamp(&dir)?;
    Ok(dir)
}

/// The next open looks at every page before it returns.
fn assert_damage_is_known(dir: &TestDir) -> TestResult {
    assert!(dir.data_dir().join(".database-damaged").is_file());
    let page_checks = Arc::new(AtomicU64::new(0));
    let error = open_counting_checks(dir, one_per_command(), &page_checks).expect_err("damage");
    assert!(matches!(error, StoreError::Corrupt { .. }), "{error:?}");
    assert_eq!(page_checks.load(Ordering::Relaxed), 1);
    Ok(())
}

// SPEC-0006-R61, R65: damage that only the count meets is not kept to the log.
#[test]
fn damage_found_by_the_count_is_checked_by_the_next_open() -> TestResult {
    let dir = damaged_v14_store()?;
    let store = open_paced(&dir, one_per_command())?;
    for _ in 0..FILES + 1 {
        command(&store)?;
    }
    assert_reads_say_counting(&store)?;
    store.shutdown()?;
    assert_damage_is_known(&dir)?;

    // The same in the step that the open runs itself.
    let dir = damaged_v14_store()?;
    let pace = CountingPace {
        files: usize::MAX,
        ..one_per_command()
    };
    let error = open_paced(&dir, pace).expect_err("damage");
    assert!(matches!(error, StoreError::Corrupt { .. }), "{error:?}");
    assert_damage_is_known(&dir)
}

/// What the rows cost the writer: commits and embeddings per second with the
/// rows kept, and with them switched off.
#[test]
#[ignore = "SPEC-0006-R64 microbenchmark; run with --release --ignored"]
fn writer_microbenchmark() -> TestResult {
    const ROUNDS: usize = 5;
    const BATCH: usize = 400;
    let mut rates = [Vec::new(), Vec::new()];
    for round in 0..2 * ROUNDS {
        let dir = TestDir::new()?;
        let store = filled_store(&dir)?;
        let off = round % 2 == 1;
        if off {
            raw(&dir).execute(
                "DELETE FROM store_meta WHERE key = 'status_rows_version'",
                [],
            )?;
        }
        let root = store.read()?.list_roots()?[0].id.clone();
        let started = std::time::Instant::now();
        for index in 0..BATCH {
            write(&store, &dir, FILES + index, 35)?;
            common::write_first_passage_vector(
                &store,
                &root,
                &path(&dir, FILES + index),
                "a line of text",
                vec![1.0, 0.0, 0.0, 0.0],
            )?;
        }
        rates[usize::from(off)].push(BATCH as f64 / started.elapsed().as_secs_f64());
        store.shutdown()?;
    }
    for (name, rates) in ["kept", "off"].iter().zip(&mut rates) {
        rates.sort_by(f64::total_cmp);
        println!(
            "status rows {name}: median {:.0} files/s, min {:.0}, max {:.0}",
            rates[ROUNDS / 2],
            rates[0],
            rates[ROUNDS - 1]
        );
    }
    Ok(())
}
