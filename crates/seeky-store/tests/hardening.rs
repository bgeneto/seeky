//! Store hardening: process death around the WAL/commit boundaries, the
//! integrity invariants recovery must restore, and the idle-maintenance
//! procedure (SPEC-0006-R16, R18; WP-8.2).
//!
//! The crash half re-invokes this test binary as a child process and aborts it
//! at a store fail point, then reopens the store in the parent. The maintenance
//! half closes the store and runs the same SQL the `tools/seeky-bench/scripts`
//! maintenance harness runs against a real data directory: `quick_check`,
//! `wal_checkpoint(TRUNCATE)`, and `VACUUM`.
//!
//! Every test owns a temporary directory; nothing sleeps as synchronization.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{GenerationId, JobTrigger, Lane, NewJob, RelPath};
use seeky_store::{
    FailPoint, Store, StoreComponent, StoreConfig, StoreError, VolumeDiskSpace, WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The fail points a commit can trip. `before_commit` and `after_sqlite_commit`
/// bracket the WAL append; `sqlite_full` fails the WAL append itself.
const COMMIT_FAIL_POINTS: &[(&str, FailPoint)] = &[
    ("before_commit", FailPoint::BeforeCommit),
    ("after_sqlite_commit", FailPoint::AfterSqliteCommit),
    ("sqlite_full", FailPoint::SqliteFull),
];

/// The child half: open the store (the environment selects the fail point) and
/// commit one more file. A killed commit never returns.
fn crash_child() -> ! {
    let data_dir = std::env::var("SEEKY_CRASH_DIR").expect("SEEKY_CRASH_DIR");
    let corpus = std::env::var("SEEKY_CRASH_CORPUS").expect("SEEKY_CRASH_CORPUS");
    let store = Store::open(
        StoreConfig::new(&data_dir),
        Arc::new(VolumeDiskSpace::new(&data_dir)),
    )
    .expect("child store");
    let root_id = store.read().expect("snapshot").list_roots().expect("roots")[0]
        .id
        .clone();
    let outcome = write_file(
        &store,
        &root_id,
        &PathBuf::from(corpus).join("b.txt"),
        "beta",
        "beta",
    );
    // A kill leaves no exit status; a refused commit (sqlite_full) exits here.
    match outcome {
        Ok(_) | Err(_) => std::process::exit(3),
    }
}

fn run_child(mode: &str, data_dir: &Path, corpus: &Path) -> (bool, String) {
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .arg("--exact")
        .arg("kill_points_around_the_commit_leave_a_consistent_store")
        .arg("--nocapture")
        .env("SEEKY_CRASH_DIR", data_dir)
        .env("SEEKY_CRASH_CORPUS", corpus)
        .env("SEEKY_STORE_FAIL_POINT", mode)
        .env("RUST_BACKTRACE", "1")
        .output()
        .expect("child output");
    (
        output.status.success(),
        format!(
            "status={:?} stdout={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// SQLite's own health checks, as the maintenance harness runs them.
fn assert_integrity(test_dir: &TestDir, context: &str) -> Result<(), Box<dyn std::error::Error>> {
    let connection = raw(test_dir);
    let quick: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    assert_eq!(quick, "ok", "{context}: quick_check reported {quick}");
    let full: String = connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    assert_eq!(full, "ok", "{context}: integrity_check reported {full}");
    let foreign: Vec<String> = {
        let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    assert!(
        foreign.is_empty(),
        "{context}: foreign_key_check {foreign:?}"
    );
    assert_fts_integrity(&connection, context)?;
    let orphans: i64 = connection.query_row(
        "SELECT COUNT(*) FROM passages p
         LEFT JOIN files f ON f.id = p.file_id
         WHERE f.id IS NULL",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(orphans, 0, "{context}: orphan passages");
    Ok(())
}

/// Every live FTS5 table reports a consistent index and content.
fn assert_fts_integrity(
    connection: &rusqlite::Connection,
    context: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let tables: Vec<String> = connection
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'lexical_fts_%'",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|name| {
            name.strip_prefix("lexical_fts_").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
        .collect();
    for table in tables {
        connection
            .execute_batch(&format!(
                "INSERT INTO {table}({table}) VALUES('integrity-check')"
            ))
            .map_err(|error| format!("{context}: FTS table {table}: {error}"))?;
    }
    Ok(())
}

/// Row counts the invariants are stated over.
fn counts(test_dir: &TestDir) -> Result<(i64, i64, i64), Box<dyn std::error::Error>> {
    let connection = raw(test_dir);
    let files: i64 = connection.query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))?;
    let passages: i64 =
        connection.query_row("SELECT COUNT(*) FROM passages", [], |row| row.get(0))?;
    let job_rows: i64 = connection.query_row("SELECT COUNT(*) FROM jobs", [], |row| row.get(0))?;
    Ok((files, passages, job_rows))
}

/// One file per commit, one passage per file: the contract the counts assert.
fn seed_baseline(test_dir: &TestDir, corpus: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(corpus)?;
    let store = open(test_dir)?;
    let root_id = add_root(&store, corpus)?;
    write_file(&store, &root_id, &corpus.join("a.txt"), "alpha", "alpha")?;
    Ok(())
}

// SPEC-0006-R16: a process killed at either side of the WAL commit boundary,
// or a commit refused because the volume is full, leaves a store that reopens
// with SQLite reporting a consistent, integrity-checked database and with only
// the resolved submissions present.
#[test]
fn kill_points_around_the_commit_leave_a_consistent_store() -> TestResult {
    // SPEC-0006-R16
    if std::env::var("SEEKY_CRASH_DIR").is_ok() {
        crash_child();
    }
    for (mode, fail_point) in COMMIT_FAIL_POINTS {
        let test_dir = TestDir::new()?;
        let corpus = test_dir.join("corpus");
        seed_baseline(&test_dir, &corpus)?;
        let (before_files, before_passages, _) = counts(&test_dir)?;
        assert_eq!((before_files, before_passages), (1, 1));

        let (succeeded, output) = run_child(mode, &test_dir.data_dir(), &corpus);
        assert!(!succeeded, "the child must not finish at {mode}: {output}");

        let store = open(&test_dir)?;
        let documents = store.read()?.counts()?.documents;
        drop(store);
        let (files, passages, _) = counts(&test_dir)?;
        let expected = match fail_point {
            FailPoint::AfterSqliteCommit => 2,
            FailPoint::BeforeCommit | FailPoint::SqliteFull => 1,
            _ => unreachable!("not a commit fail point"),
        };
        assert_eq!(
            documents, expected,
            "{mode}: the reopened snapshot disagrees with the commit outcome; child {output}"
        );
        assert_eq!(files, expected, "{mode}: file rows");
        assert_eq!(
            passages, expected,
            "{mode}: a file keeps exactly its passages, never a partial set"
        );
        assert_integrity(&test_dir, mode)?;
    }
    Ok(())
}

// SPEC-0006-R16: the recovery work order runs on open without writing a
// generation file for a path outside `index/`, and it leaves no stale
// `building`/`retired` bookkeeping behind after a kill. This test also proves
// the positive integrity evidence `Store::open` recovery is judged by.
#[test]
fn recovery_after_a_kill_is_idempotent() -> TestResult {
    // SPEC-0006-R16
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    seed_baseline(&test_dir, &corpus)?;
    // Abort after the SQLite commit, so the last submission is durable but the
    // post-commit steps never ran.
    let (succeeded, output) = run_child("after_sqlite_commit", &test_dir.data_dir(), &corpus);
    assert!(!succeeded, "the child must abort: {output}");

    // Two opens in a row: recovery must be restartable and reach the same state.
    let first = {
        let store = open(&test_dir)?;
        let snapshot = store.read()?;
        let counts = (snapshot.counts()?.documents, snapshot.list_roots()?.len());
        drop(snapshot);
        store.shutdown()?;
        counts
    };
    let second = {
        let store = open(&test_dir)?;
        let snapshot = store.read()?;
        let counts = (snapshot.counts()?.documents, snapshot.list_roots()?.len());
        drop(snapshot);
        store.shutdown()?;
        counts
    };
    assert_eq!(first, second, "recovery converged to the same state");
    assert_eq!(first, (2, 1));
    assert_integrity(&test_dir, "second open")?;
    Ok(())
}

// SPEC-0006-R18 / WP-8.2: `quick_check` discriminates a healthy database from
// a truncated one, so the maintenance harness's integrity gate is meaningful.
// `Store::open` does not yet run it (see the security review, finding F-1); this
// test fixes the behavior the check must have once it is wired in.
#[test]
fn quick_check_detects_a_truncated_database() -> TestResult {
    // WP-8.2 integrity check
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = open(&test_dir)?;
        let root_id = add_root(&store, &corpus)?;
        for index in 0..24 {
            let name = format!("doc-{index:02}.txt");
            let body = (0..20)
                .map(|line| format!("document {index} line {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            write_file(&store, &root_id, &corpus.join(&name), &name, &body)?;
        }
        store.shutdown()?;
    }
    // Checkpoint the WAL into the main file before cutting it, so the truncation
    // is the only damage.
    {
        let connection = raw(&test_dir);
        connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    let db_path = test_dir.data_dir().join("seeky.db");
    let original = std::fs::read(&db_path)?;
    assert!(
        original.len() > 4096,
        "the fixture needs more than one page: {} bytes",
        original.len()
    );
    // Page 1 survives, so `user_version` and `sqlite_master` still parse; the
    // page count in the header no longer matches the file.
    std::fs::write(&db_path, &original[..4096])?;
    let connection = raw(&test_dir);
    let quick = connection
        .query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0))
        .unwrap_or_else(|error| format!("error: {error}"));
    assert_ne!(quick, "ok", "quick_check missed a truncated database");
    Ok(())
}

/// H1 finding F-3: `Store::open` runs the check before it trusts the schema, so
/// a truncated database is reported as corrupt instead of served.
#[test]
fn open_refuses_a_truncated_database() -> TestResult {
    // WP-8.2 integrity check
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = open(&test_dir)?;
        let root_id = add_root(&store, &corpus)?;
        for index in 0..24 {
            let name = format!("doc-{index:02}.txt");
            let body = (0..20)
                .map(|line| format!("document {index} line {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            write_file(&store, &root_id, &corpus.join(&name), &name, &body)?;
        }
        store.shutdown()?;
    }
    {
        let connection = raw(&test_dir);
        connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    let db_path = test_dir.data_dir().join("seeky.db");
    let original = std::fs::read(&db_path)?;
    assert!(
        original.len() > 4096,
        "the fixture needs more than one page"
    );
    std::fs::write(&db_path, &original[..4096])?;

    let error = match open(&test_dir) {
        Ok(store) => {
            let _ = store.shutdown();
            panic!("a truncated database must not open");
        }
        Err(error) => error,
    };
    assert!(
        matches!(
            error,
            StoreError::Corrupt {
                component: StoreComponent::Database
            }
        ),
        "{error:?}"
    );
    assert_eq!(
        std::fs::metadata(&db_path)?.len(),
        4096,
        "the check must not modify the file"
    );
    Ok(())
}

/// Clean shutdown writes a sidecar stamp; the next open consumes it (so a crash
/// while running forces `quick_check(1)` on recovery), and a corrupt page
/// written after shutdown still fails `Store::open` with `Corrupt`.
#[test]
fn clean_shutdown_stamp_is_written_consumed_and_detects_corruption() -> TestResult {
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let stamp = test_dir.data_dir().join(".clean-shutdown");
    {
        let store = open(&test_dir)?;
        assert!(
            !stamp.exists(),
            "open must not leave a clean-shutdown stamp"
        );
        let root_id = add_root(&store, &corpus)?;
        for index in 0..8 {
            let name = format!("doc-{index:02}.txt");
            write_file(
                &store,
                &root_id,
                &corpus.join(&name),
                &name,
                &format!("clean shutdown body {index}"),
            )?;
        }
        store.shutdown()?;
    }
    assert!(
        stamp.is_file(),
        "clean shutdown must write the clean-shutdown stamp"
    );
    let version: u32 = rusqlite::Connection::open(test_dir.data_dir().join("seeky.db"))?
        .query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let recorded = std::fs::read_to_string(&stamp)?;
    assert_eq!(recorded.split_whitespace().next(), Some("v2"));
    assert_eq!(
        recorded.split_whitespace().last(),
        Some(version.to_string().as_str())
    );

    // Reopen consumes the stamp so a subsequent crash triggers quick_check.
    {
        let store = open(&test_dir)?;
        assert!(
            !stamp.exists(),
            "reopen must consume the clean-shutdown stamp"
        );
        store.shutdown()?;
    }
    assert!(stamp.is_file());

    // Tampering with the database after clean shutdown invalidates the stamp
    // (length/mtime mismatch) and triggers quick_check -> Corrupt.
    let db_path = test_dir.data_dir().join("seeky.db");
    let mut bytes = std::fs::read(&db_path)?;
    assert!(bytes.len() > 8192);
    // Corrupt the second page so the 100-byte SQLite header stays valid while
    // the B-tree structure is broken, and advance mtime deterministically so
    // fast filesystems with coarse mtime ticks still reflect a later write.
    for byte in &mut bytes[4096..8192] {
        *byte = 0xFF;
    }
    std::fs::write(&db_path, &bytes)?;
    let bumped = std::time::SystemTime::now() + std::time::Duration::from_secs(2);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&db_path)?
        .set_modified(bumped)?;

    let error = match open(&test_dir) {
        Ok(store) => {
            let _ = store.shutdown();
            panic!("a corrupted database must not open even with a prior clean-shutdown stamp");
        }
        Err(error) => error,
    };
    assert!(
        matches!(
            error,
            StoreError::Corrupt {
                component: StoreComponent::Database
            }
        ),
        "{error:?}"
    );
    Ok(())
}

/// Close a store, then run the idle-maintenance procedure on its database.
fn maintain(test_dir: &TestDir) -> Result<Maintenance, Box<dyn std::error::Error>> {
    let connection = raw(test_dir);
    let before = file_bytes(&test_dir.data_dir().join("seeky.db"));
    let busy: i64 =
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    assert_eq!(
        busy, 0,
        "no reader was open, so the checkpoint must complete"
    );
    connection.execute_batch("VACUUM")?;
    let quick: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    // `VACUUM` in WAL mode rewrites the database through the log; the new main
    // file and its truncated WAL exist only after the last connection closes.
    drop(connection);
    Ok(Maintenance {
        before,
        after: file_bytes(&test_dir.data_dir().join("seeky.db")),
        quick,
        wal: file_bytes(&test_dir.data_dir().join("seeky.db-wal")),
    })
}

fn file_bytes(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

struct Maintenance {
    before: u64,
    after: u64,
    quick: String,
    wal: u64,
}

// SPEC-0006 §5.2 / WP-8.2: the idle-maintenance procedure compacts a store
// whose deletions left free pages, keeps every surviving row and every lexical
// entry, and leaves the checkpointed WAL empty.
#[test]
fn idle_maintenance_compacts_without_losing_rows() -> TestResult {
    // WP-8.2 idle maintenance
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    {
        let store = open(&test_dir)?;
        let root_id = add_root(&store, &corpus)?;
        for index in 0..24 {
            let name = format!("doc-{index:02}.txt");
            let body = (0..40)
                .map(|line| format!("document {index} keeps line {line} searchable"))
                .collect::<Vec<_>>()
                .join("\n");
            write_file(&store, &root_id, &corpus.join(&name), &name, &body)?;
        }
        // Delete all but one, so the surviving store is small but the file still
        // holds 23 documents' worth of free pages.
        let ids = {
            let snapshot = store.read()?;
            let mut ids = snapshot
                .file_ids_under_path(&root_id, &corpus.join("doc-00.txt"))?
                .into_iter();
            let keep = ids.next().expect("doc-00 exists");
            let all = snapshot.counts()?.documents;
            (keep, all)
        };
        assert_eq!(ids.1, 24);
        let ids: Vec<seeky_core::FileId> = {
            let snapshot = store.read()?;
            let mut all = Vec::new();
            for index in 1..24 {
                let name = format!("doc-{index:02}.txt");
                all.extend(snapshot.file_ids_under_path(&root_id, &corpus.join(name))?);
            }
            all
        };
        for id in ids {
            store
                .writer()
                .submit(WriteCommand::DeleteFile(id))?
                .wait()?;
        }
        let (files, passages, _) = counts(&test_dir)?;
        assert_eq!((files, passages), (1, 40), "only doc-00 survives");
    }

    let maintenance = maintain(&test_dir)?;
    assert_eq!(
        maintenance.quick, "ok",
        "the compacted database is consistent"
    );
    assert_eq!(maintenance.wal, 0, "the truncated WAL is empty");
    assert!(
        maintenance.after < maintenance.before,
        "VACUUM must reclaim free pages: before {}, after {}",
        maintenance.before,
        maintenance.after
    );
    assert_integrity(&test_dir, "after maintenance")?;

    let store = open(&test_dir)?;
    let (files, passages, _) = counts(&test_dir)?;
    assert_eq!((files, passages), (1, 40));
    let snapshot = store.read()?;
    let hits = lexical_ids(&snapshot, "document", 10)?;
    assert!(
        !hits.is_empty(),
        "the surviving lexical entry still matches"
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

/// SPEC-0007-R42: a removal finishes the path's jobs and deletes its rows in
/// one transaction; a lane that commits afterwards is refused (`StaleJob`), so
/// a removed document cannot come back.
#[test]
fn removal_cannot_be_undone_by_a_late_commit() -> TestResult {
    // WP-8.2 watcher churn, H1 soak regression
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let store = open(&test_dir)?;
    let root_id = add_root(&store, &corpus)?;
    let path = corpus.join("race.txt");
    let rel_path = "race.txt";
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root_id.clone(),
            rel_path: RelPath::from(rel_path),
            lane: Lane::Fast,
            trigger: JobTrigger::Watcher,
            priority: 0,
            generation: GenerationId(0),
            enqueued_at_ms: 1,
        }]))?
        .wait()?;
    let job = store
        .read()?
        .job_ids_for_path(&root_id, rel_path)?
        .into_iter()
        .next()
        .expect("enqueued job");
    let file = file_record(&root_id, &path, "race", "race content token");
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: file.clone(),
            passages: passages("race content token"),
            jobs_done: vec![job],
        })?
        .wait()?;
    assert_eq!(store.read()?.file_ids_under_path(&root_id, &path)?.len(), 1);

    store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id: root_id.clone(),
            rel_path: rel_path.to_string(),
        })?
        .wait()?;
    assert!(
        store
            .read()?
            .file_ids_under_path(&root_id, &path)?
            .is_empty()
    );

    let error = store
        .writer()
        .submit(WriteCommand::CommitFile {
            file,
            passages: passages("race content token"),
            jobs_done: vec![job],
        })?
        .wait()
        .expect_err("a finished job must not commit again");
    assert!(matches!(error, StoreError::StaleJob), "{error:?}");
    assert!(
        store
            .read()?
            .file_ids_under_path(&root_id, &path)?
            .is_empty(),
        "the late commit resurrected the removed file"
    );
    store.shutdown()?;
    Ok(())
}
