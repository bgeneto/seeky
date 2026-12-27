//! The indexing control plane end to end: the instance lock, the status
//! snapshot, durable job replay, the ingress gate, live removal, and the typed
//! event and error surfaces (SPEC-0007 R9, R12-R14, R35-R42).
//!
//! Hardware-free: the engine runs in its lexical mode, the corpus is synthetic,
//! and no test sleeps as a synchronization mechanism.
#![allow(clippy::unwrap_used)]

mod common;

use common::{GatedExtraction, RecordingEvents, TestDir, lexical_engine, write_documents};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractInput, ExtractLimits, ExtractionService, FileClass,
    GenerationConflict, GovernorMode, GovernorStatus, IndexError, IndexerEvent, InferError,
    JobTrigger, Lane, PauseReason, ProviderIdentity, ProviderPolicy, ReindexScope, RelPath,
    StoreError,
};
use seeky_engine::indexing::{
    ChangeKind, FileChangeEvent, IndexerError, InstanceLock, InstanceLockError, ReconcileScope,
};
use seeky_engine::{
    Engine, EngineError, EngineEvents, IndexSummary, SearchRequest, TestWatchError,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The deadline is for a hang: a loaded machine can be very slow.
const PATIENCE: Duration = Duration::from_secs(60);

/// Wait for a condition the scheduler reaches asynchronously. Yields between
/// checks instead of sleeping.
fn wait_until(condition: impl FnMut() -> bool) -> bool {
    wait_until_timeout(PATIENCE, condition)
}

fn wait_until_timeout(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn write(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::write(path, text)?;
    Ok(())
}

/// A lexical engine that reads files only while the test lets it.
fn gated_engine(
    test_dir: &TestDir,
    events: Arc<dyn EngineEvents>,
    reads: &Arc<GatedExtraction>,
) -> Result<Engine, EngineError> {
    Engine::open_lexical_with_extraction_for_test(common::config(test_dir), events, reads.clone())
}

/// Add a folder and then write `files` notes in it. Nobody watches it, so only the
/// test says when they are read.
fn unwatched_folder(
    engine: &Engine,
    folder: &Path,
    files: usize,
) -> Result<ReindexScope, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(folder)?;
    let root = engine.add_root(folder)?;
    engine.set_root_watching(&root.id, false)?;
    write_documents(folder, files)?;
    Ok(ReindexScope::Root(root.id))
}

/// Call `index_path` on its own thread. The channel gives the answer, so a call
/// that never returns fails the test instead of holding it.
fn index_in_background(engine: &Engine, folder: &Path) -> Receiver<Result<IndexSummary, String>> {
    let (sender, answer) = std::sync::mpsc::channel();
    let (engine, folder) = (engine.clone(), folder.to_path_buf());
    std::thread::spawn(move || {
        sender.send(
            engine
                .index_path(&folder)
                .map_err(|error| error.to_string()),
        )
    });
    answer
}

// SPEC-0007-R13: a refused open creates only the lock file.
#[test]
fn refused_open_creates_only_the_lock_file() -> common::TestResult {
    let test_dir = TestDir::new("lock-refused")?;
    let data_dir = test_dir.join("data");
    std::fs::create_dir_all(&data_dir)?;
    let _held = InstanceLock::acquire(&data_dir).map_err(|_| "first lock")?;
    let refused = InstanceLock::acquire(&data_dir);
    assert!(matches!(refused, Err(InstanceLockError::Held)));

    let engine =
        Engine::open_lexical_for_test(common::config(&test_dir), Arc::new(common::NoopEvents));
    match engine {
        Err(EngineError::Io(kind)) => assert_eq!(kind.kind(), std::io::ErrorKind::WouldBlock),
        Err(other) => panic!("unexpected error {other:?}"),
        Ok(_) => panic!("a second engine must not open"),
    }
    let entries: Vec<String> = std::fs::read_dir(&data_dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        entries,
        vec!["index.lock".to_string()],
        "only the lock file"
    );
    Ok(())
}

// SPEC-0007-R13: the second open fails before the store is touched.
#[test]
fn second_engine_open_is_refused_before_the_store_opens() -> common::TestResult {
    let test_dir = TestDir::new("lock-second")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;
    let second =
        || Engine::open_lexical_for_test(common::config(&test_dir), Arc::new(common::NoopEvents));
    assert!(matches!(second(), Err(EngineError::Io(_))));

    // The live engine writes to its store at any time, so the file is compared
    // while only the lock is held.
    engine.shutdown()?;
    let data_dir = test_dir.join("data");
    let _held = InstanceLock::acquire(&data_dir).map_err(|_| "first lock")?;
    let db = data_dir.join("seeky.db");
    let before = std::fs::read(&db)?;
    assert!(matches!(second(), Err(EngineError::Io(_))));
    assert_eq!(std::fs::read(&db)?, before, "the store file is unchanged");
    Ok(())
}

// SPEC-0007-R13: closing the session releases the lock for the next one.
#[test]
fn advisory_lock_is_released_on_shutdown() -> common::TestResult {
    let test_dir = TestDir::new("lock-release")?;
    let first = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    first.shutdown()?;
    let second = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    second.shutdown()?;
    Ok(())
}

/// Set only in the child process `advisory_lock_is_released_on_shutdown_and_on_kill`
/// spawns: the data directory whose engine the child opens and then holds.
const LOCK_HOLDER_DATA_DIR: &str = "SEEKY_TEST_LOCK_HOLDER_DATA_DIR";
const LOCK_HELD: &str = "seeky-test-lock-held";

/// The child half of the kill test. In a normal run the variable is unset and
/// this test does nothing; in the child it opens the engine, reports that the
/// lock is held, and blocks on stdin until the parent kills it.
#[test]
fn lock_holder_child_process() -> common::TestResult {
    use std::io::Write;
    let Some(data_dir) = std::env::var_os(LOCK_HOLDER_DATA_DIR) else {
        return Ok(());
    };
    let config = seeky_engine::EngineConfig {
        data_dir: PathBuf::from(data_dir),
        resource_dir: None,
    };
    let engine = Engine::open_lexical_for_test(config, Arc::new(common::NoopEvents))?;
    let mut stdout = std::io::stdout();
    writeln!(stdout, "{LOCK_HELD}")?;
    stdout.flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R13: the lock is released both when the session closes and when
// its process is killed without a shutdown, so the next open succeeds.
#[test]
fn advisory_lock_is_released_on_shutdown_and_on_kill() -> common::TestResult {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let test_dir = TestDir::new("lock-kill")?;
    let data_dir = test_dir.join("data");
    lexical_engine(&test_dir, Arc::new(common::NoopEvents))?.shutdown()?;

    let mut child = Command::new(std::env::current_exe()?)
        .args(["--exact", "lock_holder_child_process", "--nocapture"])
        .env(LOCK_HOLDER_DATA_DIR, &data_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("child stdout")?;
    // Reads until the child reports the lock; EOF (a child that failed to
    // open) ends the scan instead of hanging.
    let held = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.trim() == LOCK_HELD);
    if !held {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the child process never held the lock".into());
    }
    let refused = InstanceLock::acquire(&data_dir);
    assert!(
        matches!(refused, Err(InstanceLockError::Held)),
        "the child holds the lock while it runs"
    );

    child.kill()?;
    child.wait()?;
    let after_kill = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    after_kill.shutdown()?;
    Ok(())
}

// SPEC-0007-R14: the status says what the job rows on disk say, about the files
// that are done and the files that wait.
#[test]
fn index_status_matches_job_rows() -> common::TestResult {
    let test_dir = TestDir::new("status-rows")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary = engine.index_path(&corpus)?;
    assert_eq!(summary.files, 2, "summary={summary:?}");

    let control = engine.index_control();
    let status = control.status();
    assert_eq!(status.lanes[0].pending, 0, "the fast lane drained");
    assert_eq!(status.lanes[0].failed, 0);
    assert_eq!(status.queued_since_ms, None);

    let other = unwatched_folder(&engine, &test_dir.join("other"), 3)?;
    control.set_mode(GovernorMode::Paused)?;
    drop(control.reindex(other)?);
    assert!(engine.wait_for_changes_for_test(PATIENCE));
    let status = control.status();
    assert_eq!(status.lanes[0].pending, 3);
    engine.shutdown()?;

    let store = seeky_store::Store::open(
        seeky_store::StoreConfig::new(test_dir.join("data")),
        Arc::new(seeky_store::VolumeDiskSpace::new(test_dir.join("data"))),
    )?;
    let snapshot = store.read()?;
    let rows = snapshot.job_counts()?[0];
    assert_eq!((rows.pending, rows.done, rows.failed), (3, 2, 0));
    assert_eq!(snapshot.queued_since_ms()?, status.queued_since_ms);
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R14: the status comes from the store alone. When the folder is gone from
// the disk, with files done and files waiting, it says the same, and no file is read.
#[test]
fn index_status_reads_no_user_files() -> common::TestResult {
    let test_dir = TestDir::new("status-no-reads")?;
    let reads = GatedExtraction::new();
    let engine = gated_engine(&test_dir, Arc::new(common::NoopEvents), &reads)?;
    let control = engine.index_control();
    let folder = test_dir.join("corpus");
    let scope = unwatched_folder(&engine, &folder, 2)?;
    assert_eq!(control.reindex(scope.clone())?.wait().files, 2);
    control.set_mode(GovernorMode::Paused)?;
    for name in ["a.txt", "b.txt", "c.txt"] {
        write(
            &folder.join(name),
            "This text waits until the lane goes on.",
        )?;
    }
    drop(control.reindex(scope)?);
    assert!(engine.wait_for_changes_for_test(PATIENCE));

    // All but the measured speed, which falls with time.
    let facts = || {
        let status = control.status();
        let lanes = status
            .lanes
            .map(|lane| (lane.pending, lane.in_flight, lane.failed, lane.paused));
        let stored = (status.coverage, status.queued_since_ms);
        (lanes, stored, status.cache, status.reconcile)
    };
    let before = facts();
    assert_eq!(before.0[0].0, 3, "three files wait");
    assert_eq!(before.1.0[0].files_total, 2, "two files are done");
    let read = reads.given();
    std::fs::rename(&folder, test_dir.join("gone"))?;
    assert_eq!(facts(), before);
    assert_eq!(reads.given(), read);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R14/R17: coverage is per generation and counts the committed state.
#[test]
fn index_status_coverage_is_per_generation() -> common::TestResult {
    let test_dir = TestDir::new("status-coverage")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;
    let status = engine.index_control().status();
    assert_eq!(status.coverage.len(), 1, "one live text generation");
    let coverage = &status.coverage[0];
    assert!(coverage.active, "the bootstrap generation serves queries");
    assert_eq!(coverage.files_total, 2);
    assert_eq!(coverage.passages_total, 2);
    assert_eq!(
        coverage.passages_embedded, 0,
        "a lexical-only engine embeds nothing"
    );
    assert_eq!(coverage.files_complete, 0);
    assert_eq!(coverage.files_partial, 2);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R14, SPEC-0014-R36: the v2 reindex path updates the health
// timestamp and activity, so the Folders panel is current without a restart.
#[test]
fn reindex_updates_health_without_a_restart() -> common::TestResult {
    let test_dir = TestDir::new("health-reindex")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    assert_eq!(
        engine.status()?.health.last_indexed_at,
        None,
        "a fresh engine has indexed nothing"
    );

    // ADR-0092: a reindex leaves a watcher issue alone.
    engine.inject_watch_error_for_test(&root.id, &seeky_engine::TestWatchError::WatchLimit)?;
    let handle = engine
        .index_control()
        .reindex(ReindexScope::Root(root.id.clone()))?;
    handle.wait();
    // The scan of the added folder may still queue the file once more, so one
    // status has to show the end of all work.
    let mut status = engine.status()?;
    assert!(
        wait_until(|| {
            let Ok(now) = engine.status() else {
                return false;
            };
            status = now;
            !status.health.indexing
                && status.health.pending == 0
                && status.health.last_indexed_at.is_some()
                && engine
                    .index_control()
                    .status()
                    .coverage
                    .iter()
                    .any(|coverage| coverage.files_total == 1)
        }),
        "the v2 reindex and its end are visible without a restart: {:?}",
        engine.index_control().status()
    );
    assert!(
        status.health.issues.iter().any(|issue| {
            issue.domain == seeky_engine::HealthIssueDomain::Watcher
                && issue.root_id.as_deref() == Some(root.id.as_str())
        }),
        "the reindex did not clear the watcher issue: {:?}",
        status.health.issues
    );
    assert_eq!(status.health.errors, 0);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R9: a pending job row replayed on the next session is processed
// without a reindex call.
#[test]
fn pending_jobs_replay_after_a_restart() -> common::TestResult {
    let test_dir = TestDir::new("replay")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(
        &corpus.join("renewal.txt"),
        "The contract renewal term is twelve months and this sentence is long enough.",
    )?;

    // Seed the durable row the way a killed session leaves it: a root, a job,
    // and no engine holding the directory.
    let root_id = {
        let store = seeky_store::Store::open(
            seeky_store::StoreConfig::new(test_dir.join("data")),
            Arc::new(seeky_store::VolumeDiskSpace::new(test_dir.join("data"))),
        )?;
        store
            .writer()
            .submit(seeky_store::WriteCommand::AddRoot {
                path: corpus.to_string_lossy().to_string(),
            })?
            .wait()?;
        let root_id = {
            let snapshot = store.read()?;
            snapshot
                .list_roots()?
                .into_iter()
                .next()
                .map(|root| root.id)
                .ok_or("root")?
        };
        store
            .writer()
            .submit(seeky_store::WriteCommand::EnqueueJobs(vec![
                seeky_core::NewJob {
                    root_id: root_id.clone(),
                    rel_path: RelPath("renewal.txt".into()),
                    lane: Lane::Fast,
                    trigger: JobTrigger::Watcher,
                    priority: seeky_core::BAND_WATCHER,
                    generation: seeky_core::GenerationId(0),
                    enqueued_at_ms: seeky_engine::indexing::now_ms(),
                },
            ]))?
            .wait()?;
        store.shutdown()?;
        root_id
    };
    assert!(!root_id.is_empty());

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let indexed = wait_until(|| {
        engine
            .index_control()
            .status()
            .coverage
            .first()
            .is_some_and(|coverage| coverage.files_total == 1)
    });
    assert!(indexed, "the replayed job must index the file");
    let response = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
    })?;
    assert!(!response.hits.is_empty(), "the file is findable");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R40: a source file is not accepted while code indexing is off.
#[test]
fn code_file_change_is_not_accepted_while_code_indexing_is_off() -> common::TestResult {
    let test_dir = TestDir::new("ingress-code")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(
        &corpus.join("notes.txt"),
        "The annual budget covers local search and this sentence is long enough.",
    )?;
    write(
        &corpus.join("main.rs"),
        "fn main() { let renewal_budget = 42; println!(\"{renewal_budget}\"); }",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary = engine.index_path(&corpus)?;
    assert_eq!(
        summary.files, 1,
        "only the document is accepted: {summary:?}"
    );
    assert!(summary.unchanged == 0);
    let response = engine.search(&SearchRequest {
        query: "main".into(),
        limit: Some(10),
    })?;
    assert!(response.hits.iter().all(|hit| hit.title != "main"));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R40: a document is accepted with code indexing off.
#[test]
fn document_change_is_accepted_with_code_indexing_off() -> common::TestResult {
    let test_dir = TestDir::new("ingress-document")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(
        &corpus.join("renewal.txt"),
        "The contract renewal term is twelve months and this sentence is long enough.",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary = engine.index_path(&corpus)?;
    assert_eq!(summary.files, 1);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R40/R42: a rename to an unaccepted extension removes the old entry
// and creates no new one.
#[test]
fn unsupported_extension_change_is_not_accepted_and_removes_the_old_entry() -> common::TestResult {
    let test_dir = TestDir::new("ingress-extension")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let path = corpus.join("renewal.txt");
    write(
        &path,
        "The contract renewal term is twelve months and this sentence is long enough.",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.index_path(&corpus)?;
    assert_eq!(engine.index_control().status().coverage[0].files_total, 1);

    // The watcher reports the rename; the old path leaves the index.
    std::fs::rename(&path, corpus.join("renewal.exe"))?;
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root.id.clone(),
        rel_path: RelPath("renewal.exe".into()),
        kind: ChangeKind::Renamed {
            from: RelPath("renewal.txt".into()),
        },
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
    let removed = wait_until(|| engine.index_control().status().coverage[0].files_total == 0);
    assert!(removed, "the old entry is gone");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R42: a removed path is deleted from every index and finishes its
// pending jobs as `Skipped { Vanished }`.
#[test]
fn removed_file_is_deleted_from_every_index() -> common::TestResult {
    let test_dir = TestDir::new("removal")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.index_path(&corpus)?;
    let before = engine.index_control().status().coverage[0].files_total;
    assert_eq!(before, 2);

    std::fs::remove_file(corpus.join("document-00.txt"))?;
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root.id.clone(),
        rel_path: RelPath("document-00.txt".into()),
        kind: ChangeKind::Removed,
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
    let after = wait_until(|| engine.index_control().status().coverage[0].files_total == 1);
    assert!(after, "the removed file left every index");
    let response = engine.search(&SearchRequest {
        query: "\"document-00\"".into(),
        limit: Some(10),
    })?;
    assert!(
        response
            .hits
            .iter()
            .all(|hit| !hit.path.ends_with("document-00.txt")),
        "a deleted file is absent from the next snapshot"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R35: events are typed, carry a lane and a reason, and never a path.
#[test]
fn indexer_events_are_typed_and_carry_lane_and_reason() -> common::TestResult {
    let test_dir = TestDir::new("events-typed")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let events = engine.index_control().subscribe();
    engine.index_path(&corpus)?;
    let mut saw_job = false;
    let mut saw_drain = false;
    // `index_path` returns when the scope tracker resolves, and `run_job`
    // resolves it right after publishing `JobFinished`. A lane publishes
    // `BacklogDrained` from its next idle pass, which is after that, so drain
    // the receiver until both events arrive instead of once on return.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !(saw_job && saw_drain) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Ok(event) = events.recv_timeout(remaining) else {
            break;
        };
        match event {
            IndexerEvent::JobFinished { lane, outcome, .. } => {
                assert_eq!(lane, Lane::Fast);
                assert_eq!(outcome.state(), seeky_core::JobState::Done);
                saw_job = true;
            }
            IndexerEvent::BacklogDrained { lane } => {
                // Both lanes report a drain; the semantic lane is idle because
                // a lexical-only engine never enqueues semantic jobs.
                assert!(matches!(lane, Lane::Fast | Lane::Semantic));
                saw_drain = true;
            }
            other => {
                let rendered = format!("{other:?}");
                assert!(!rendered.contains(&corpus.to_string_lossy().to_string()));
                assert!(!rendered.contains("document-00"));
            }
        }
    }
    assert!(saw_job, "a job completion event is emitted");
    assert!(saw_drain, "a drained event is emitted");
    engine.shutdown()?;
    Ok(())
}

/// The names of the folders and of the files in the tests below, and their text.
const PRIVATE: &str = "zz-private-7f3a";

/// A number, a flag, a typed kind, or a word that is written in the program. Text
/// that is made while it runs is a `String` or a path, which is not `Copy`, so an
/// event or an error with such a field does not compile here.
fn no_text<T: Copy + 'static>(_: T) {}

/// Every field of every event. No `_` and no `..`: a new event, or a new field,
/// does not compile without a decision here.
fn ids_and_counts_only(event: &IndexerEvent) {
    match event {
        IndexerEvent::ModeChanged { status, reason } => {
            let GovernorStatus {
                mode,
                reason: last,
                power,
                indexing_provider: ProviderIdentity { kind, device, ep },
                ceilings,
                allow_discrete_gpu,
            } = status;
            no_text((*mode, *last, *reason, *power, *kind));
            no_text((*ceilings, *allow_discrete_gpu));
            // The hardware, such as `"0"` or `"openvino"`.
            for id in device.iter().chain(ep) {
                assert!(id.chars().all(char::is_alphanumeric), "{id}");
            }
        }
        IndexerEvent::Progress { lane, done, total } => no_text((*lane, *done, *total)),
        IndexerEvent::JobFinished { lane, outcome, ocr } => no_text((*lane, *outcome, *ocr)),
        IndexerEvent::LanePaused { lane, reason } => no_text((*lane, *reason)),
        IndexerEvent::LaneResumed { lane } | IndexerEvent::BacklogDrained { lane } => {
            no_text(*lane);
        }
        IndexerEvent::ReconcileFinished {
            scanned,
            enqueued,
            duration_ms,
        } => no_text((*scanned, *enqueued, *duration_ms)),
    }
}

/// What the engine tells its listeners in one run: the payloads of v1, and the
/// events. All kinds happen but the pause of a lane, which depends on the machine.
fn what_a_run_tells()
-> Result<(Arc<RecordingEvents>, Vec<IndexerEvent>), Box<dyn std::error::Error>> {
    // The data folder is in this folder too.
    let test_dir = TestDir::new(PRIVATE)?;
    let corpus = test_dir.join("corpus");
    let v1 = Arc::new(RecordingEvents::default());
    let engine = lexical_engine(&test_dir, v1.clone())?;
    let control = engine.index_control();
    let receiver = control.subscribe();

    std::fs::create_dir_all(&corpus)?;
    write(&corpus.join(format!("{PRIVATE}.txt")), PRIVATE)?;
    write(&corpus.join(format!("{PRIVATE}.docx")), "not a document")?;
    let root = engine.add_root(&corpus)?;
    engine.index_path(&corpus)?;
    engine.inject_watch_error_for_test(
        &root.id,
        &TestWatchError::PermissionDenied(corpus.join("closed")),
    )?;
    // A change that cannot be taken in, because it is outside the folder.
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root.id,
        rel_path: RelPath(format!("../{PRIVATE}.txt")),
        kind: ChangeKind::Modified,
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
    assert_eq!(control.reconcile(ReconcileScope::All).scanned, 2);
    control.set_mode(GovernorMode::Paused)?;

    let (mut events, mut kinds) = (Vec::new(), HashSet::new());
    while kinds.len() < 5 {
        let event = receiver
            .recv_timeout(PATIENCE)
            .map_err(|_| format!("a kind of event is missing: {events:?}"))?;
        if !matches!(
            event,
            IndexerEvent::LanePaused { .. } | IndexerEvent::LaneResumed { .. }
        ) {
            kinds.insert(std::mem::discriminant(&event));
        }
        events.push(event);
    }
    engine.shutdown()?;
    events.extend(receiver.try_iter());
    Ok((v1, events))
}

// SPEC-0007-R35: an event holds ids, counts, durations, and typed reasons.
#[test]
fn indexer_progress_events_carry_ids_and_counts_only() -> common::TestResult {
    let (_, events) = what_a_run_tells()?;
    events.iter().for_each(ids_and_counts_only);
    Ok(())
}

// SPEC-0007-R39: the health of v1 names the folder that cannot be watched, for the
// screen (ADR-0092). Nothing that v2 tells holds a name or a text.
#[test]
fn only_the_v1_payloads_may_carry_a_path() -> common::TestResult {
    let (v1, events) = what_a_run_tells()?;
    let health = format!("{:?}", v1.health.lock().unwrap());
    assert!(health.contains(PRIVATE), "{health}");
    for event in &events {
        let event = format!("{event:?}");
        assert!(!event.contains(PRIVATE), "{event}");
    }
    Ok(())
}

/// One error of each kind. Where the engine reads something, its name and its
/// text hold `PRIVATE`.
fn one_error_of_each_kind() -> Result<Vec<IndexerError>, Box<dyn std::error::Error>> {
    let test_dir = TestDir::new(PRIVATE)?;
    let missing = test_dir.join("missing");

    let data_dir = common::config(&test_dir).data_dir;
    std::fs::create_dir_all(&data_dir)?;
    let held = InstanceLock::acquire(&data_dir).map_err(|_| "the first lock")?;
    let busy = InstanceLock::acquire(&data_dir).err().ok_or("two locks")?;
    drop(held);

    write(&data_dir.join("seeky.db"), &PRIVATE.repeat(1_000))?;
    let opened =
        Engine::open_lexical_for_test(common::config(&test_dir), Arc::new(common::NoopEvents));
    let Err(EngineError::Storage(store)) = opened else {
        return Err("a file that is no database was opened".into());
    };

    let document = test_dir.join("private.docx");
    write(&document, PRIVATE)?;
    let input = ExtractInput {
        path: &document,
        format: DocumentFormat::Docx,
        class: FileClass::Document,
    };
    let extraction = seeky_extract::InProcessExtraction::new()
        .extract(
            &input,
            &ExtractLimits::for_format(input.format),
            &CancelToken::new(),
        )
        .err()
        .ok_or("a broken document was read")?;

    let model = seeky_infer::describe_model(
        &missing,
        ProviderPolicy::Auto,
        &seeky_infer::SessionConfig::default(),
    );
    let inference = model.err().ok_or("a missing model was read")?;
    let io = std::fs::read_dir(&missing)
        .err()
        .ok_or("a missing folder")?;
    Ok(vec![
        busy.into(),
        IndexerError::ModeRejected,
        IndexerError::InvalidScope,
        IndexerError::InvalidRelPath,
        IndexerError::ExclusionsUnreadable,
        store.into(),
        inference.into(),
        extraction.into(),
        io.into(),
    ])
}

/// Every field of every error, as in [`ids_and_counts_only`].
fn typed_error(error: &IndexerError) {
    match error {
        IndexerError::InstanceBusy
        | IndexerError::ModeRejected
        | IndexerError::InvalidScope
        | IndexerError::InvalidRelPath
        | IndexerError::ExclusionsUnreadable => {}
        IndexerError::Store(error) => typed_store_error(error),
        IndexerError::Inference(error) => typed_inference_error(error),
        IndexerError::Extraction(error) => no_text(*error),
        IndexerError::Io(kind) => no_text(*kind),
    }
}

fn typed_store_error(error: &StoreError) {
    match error {
        StoreError::UnrecognizedSchema
        | StoreError::DiskFull
        | StoreError::WriterClosed
        | StoreError::WritesPaused
        | StoreError::StaleJob => {}
        StoreError::SchemaTooNew { found, supported } => no_text((*found, *supported)),
        StoreError::MigrationFailed { from, to } => no_text((*from, *to)),
        StoreError::Corrupt { component } => no_text(*component),
        StoreError::InsufficientDisk { needed, available } => no_text((*needed, *available)),
        StoreError::GenerationConflict(conflict) => match conflict {
            // The channel is `"text"` or `"visual"`.
            GenerationConflict::ChannelActive(_) | GenerationConflict::NoActive(_) => {}
            GenerationConflict::NotBuilding(id)
            | GenerationConflict::NotActive(id)
            | GenerationConflict::NotCaughtUp(id)
            | GenerationConflict::BelowCoverage(id) => no_text(*id),
            GenerationConflict::ComponentNotAllowed {
                channel: _,
                component,
            }
            | GenerationConflict::ComponentRequired {
                channel: _,
                component,
            } => no_text(*component),
        },
        StoreError::NotFound(entity) => no_text(*entity),
        StoreError::Sqlite(code) => no_text(*code),
        StoreError::Io(kind) => no_text(*kind),
        StoreError::Index(error) => match error {
            IndexError::NonFiniteVector
            | IndexError::SpaceMismatch
            | IndexError::DiskFull
            | IndexError::InvalidBm25Parameters => {}
            IndexError::DimensionMismatch { expected, got } => no_text((*expected, *got)),
            IndexError::Corrupt { kind } | IndexError::Unavailable { kind } => no_text(*kind),
            IndexError::Io(kind) => no_text(*kind),
            IndexError::Backend { backend, code } => no_text((*backend, *code)),
        },
    }
}

fn typed_inference_error(error: &InferError) {
    match error {
        // The licence that a model file names, and the shapes of two tensors.
        InferError::LicenseRejected { spdx: _ }
        | InferError::ShapeMismatch {
            expected: _,
            got: _,
        } => {}
        InferError::InvalidAssetPath | InferError::NonFiniteOutput | InferError::Cancelled => {}
        InferError::ManifestInvalid { reason, field } => no_text((*reason, *field)),
        InferError::MissingAsset { kind } | InferError::ChecksumMismatch { kind } => {
            no_text(*kind);
        }
        InferError::ComponentNotFound { component } => no_text(*component),
        InferError::NoCompatibleVariant { provider }
        | InferError::ProviderUnavailable { provider } => no_text(*provider),
        InferError::InvalidTruncationDimension { requested } => no_text(*requested),
        InferError::ParityFailed {
            provider,
            measured,
            required,
        } => no_text((*provider, *measured, *required)),
        InferError::Tokenizer { kind } => no_text(*kind),
        InferError::InvalidImage { reason } => no_text(*reason),
        InferError::Runtime { provider, code } => no_text((*provider, *code)),
        InferError::Io(kind) => no_text(*kind),
    }
}

// SPEC-0007-R36: a failure is one of the kinds, never a message.
#[test]
fn pipeline_errors_are_typed_without_free_text() -> common::TestResult {
    one_error_of_each_kind()?.iter().for_each(typed_error);
    Ok(())
}

// SPEC-0007-R39: no indexer error carries a path or user text.
#[test]
fn indexer_errors_contain_no_sentinels() -> common::TestResult {
    for error in one_error_of_each_kind()? {
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains(PRIVATE), "leaked sentinel: {rendered}");
        assert!(
            !rendered.contains('\\') && !rendered.contains('/'),
            "{rendered}"
        );
    }
    Ok(())
}

// SPEC-0007-R35: the frozen v1 payload keeps its fields.
#[test]
fn v1_index_progress_keeps_file_and_message() {
    let progress = seeky_engine::IndexProgress {
        phase: "extract".into(),
        current: 1,
        total: 2,
        file: "C:/docs/renewal.txt".into(),
        message: "Indexing renewal.txt".into(),
    };
    assert_eq!(progress.file, "C:/docs/renewal.txt");
    assert_eq!(progress.message, "Indexing renewal.txt");
    // The v2 events have no such fields at all.
    let event = IndexerEvent::LanePaused {
        lane: Lane::Semantic,
        reason: PauseReason::MemoryPressure,
    };
    assert!(!format!("{event:?}").contains("C:/docs"));
}

// SPEC-0007-R12: a cancel stops the lane at the file that it has. Every file that
// is not done stays queued, none has failed, and the next session does them.
#[test]
fn cancel_stops_at_a_batch_boundary_and_leaves_jobs_pending() -> common::TestResult {
    let test_dir = TestDir::new("cancel-pending")?;
    let reads = GatedExtraction::new();
    let engine = gated_engine(&test_dir, Arc::new(common::NoopEvents), &reads)?;
    let control = engine.index_control();
    let cancelled = unwatched_folder(&engine, &test_dir.join("corpus"), 8)?;
    let other = unwatched_folder(&engine, &test_dir.join("other"), 1)?;

    let held = reads.gate.lock().unwrap();
    let handle = control.reindex(cancelled.clone())?;
    assert!(
        wait_until(|| reads.given().len() == 1),
        "the lane has a file"
    );
    control.cancel(&cancelled);
    assert!(handle.wait().cancelled);
    drop(held);

    // The lane goes on with what was not cancelled, and only with that.
    assert_eq!(control.reindex(other)?.wait().files, 1);
    assert_eq!(reads.given().len(), 2);
    let lane = control.status().lanes[0];
    assert_eq!((lane.pending, lane.failed), (8, 0));
    engine.shutdown()?;

    let engine = gated_engine(&test_dir, Arc::new(common::NoopEvents), &reads)?;
    let control = engine.index_control();
    assert!(wait_until(|| {
        let lane = control.status().lanes[0];
        lane.pending + lane.in_flight == 0
    }));
    assert_eq!(reads.given().len(), 2 + 8);
    assert_eq!(control.status().lanes[0].failed, 0);
    let roots = engine.status()?.roots;
    let files: i64 = roots.iter().map(|root| root.documents).sum();
    assert_eq!(files, 8 + 1);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R41: `index_path` queues the files for the lanes and waits. A second
// call waits for its turn: there is never a second pipeline.
#[test]
fn index_path_runs_through_the_scheduler_and_is_single_flight() -> common::TestResult {
    let test_dir = TestDir::new("single-flight")?;
    let corpus = test_dir.join("corpus");
    let reads = GatedExtraction::new();
    let events = Arc::new(RecordingEvents::default());
    let engine = gated_engine(&test_dir, events.clone(), &reads)?;
    unwatched_folder(&engine, &corpus, 4)?;

    let held = reads.gate.lock().unwrap();
    let first = index_in_background(&engine, &corpus);
    assert!(wait_until(|| reads.given().len() == 1), "a file is read");
    let lane = engine.index_control().status().lanes[0];
    assert_eq!((lane.pending, lane.in_flight), (4, 1), "by the lane");
    let second = index_in_background(&engine, &corpus);
    assert!(first.try_recv().is_err(), "the call waits for the lane");
    drop(held);

    let first = first.recv_timeout(PATIENCE)??;
    let second = second.recv_timeout(PATIENCE)??;
    assert_eq!((first.files, first.unchanged), (4, 0));
    assert_eq!((second.files, second.unchanged), (0, 4));
    assert_eq!(reads.given().len(), 4, "no file is read twice");
    let progress = events.progress.lock().unwrap();
    let phases: Vec<&str> = progress.iter().map(|event| event.phase.as_str()).collect();
    assert_eq!(phases, ["queued", "done", "queued", "done"]);
    drop(progress);
    assert_eq!(engine.status()?.roots.len(), 1);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R41: a cancel answers at once the call whose file a lane has, and the
// call that still waits for its turn. What was queued stays queued.
#[test]
fn cancel_indexing_cancels_the_scope_and_unblocks_index_path() -> common::TestResult {
    let test_dir = TestDir::new("cancel-unblocks")?;
    let (corpus, other) = (test_dir.join("corpus"), test_dir.join("other"));
    let reads = GatedExtraction::new();
    let engine = gated_engine(&test_dir, Arc::new(common::NoopEvents), &reads)?;
    let control = engine.index_control();
    unwatched_folder(&engine, &corpus, 4)?;
    std::fs::create_dir_all(&other)?;

    let held = reads.gate.lock().unwrap();
    let first = index_in_background(&engine, &corpus);
    assert!(
        wait_until(|| reads.given().len() == 1),
        "the lane has a file"
    );
    let second = index_in_background(&engine, &other);
    // A call adds its folder before it waits for its turn.
    let folders = || engine.status().map_or(0, |status| status.roots.len());
    assert!(wait_until(|| folders() == 2));
    engine.cancel_indexing();
    for call in [first, second] {
        let summary = call.recv_timeout(PATIENCE)??;
        assert_eq!((summary.files, summary.cancelled), (0, true));
    }
    drop(held);
    assert!(wait_until(|| control.status().lanes[0].in_flight == 0));
    let lane = control.status().lanes[0];
    assert_eq!((lane.pending, lane.failed), (4, 0));

    // The cancel was for the calls of that time. The lane takes up what it held
    // back at once, so the walk can find a file that is done.
    for (folder, files) in [(&corpus, 4), (&other, 0)] {
        let summary = index_in_background(&engine, folder).recv_timeout(PATIENCE)??;
        let done = summary.files + summary.unchanged;
        assert_eq!((done, summary.cancelled), (files, false));
    }
    assert_eq!(reads.given().len(), 1 + 4);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R1/Q5: the user pause is a persisted boolean, never a mode.
#[test]
fn user_pause_survives_a_restart() -> common::TestResult {
    let test_dir = TestDir::new("pause-restart")?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.index_control().set_mode(GovernorMode::Paused)?;
    assert_eq!(engine.index_control().mode().mode, GovernorMode::Paused);
    engine.shutdown()?;
    let reopened = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    assert_eq!(reopened.index_control().mode().mode, GovernorMode::Paused);
    // Resuming is one call and clears the persisted setting.
    reopened.index_control().set_mode(GovernorMode::Default)?;
    reopened.shutdown()?;
    let again = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    assert_eq!(again.index_control().mode().mode, GovernorMode::Default);
    again.shutdown()?;
    Ok(())
}

// SPEC-0007-R41: `index_path` starts watching when the root's setting is on.
#[test]
fn index_path_starts_watching_when_enabled() -> common::TestResult {
    let test_dir = TestDir::new("watch-enabled")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 1)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;
    let status = engine.status()?;
    let root = status.roots.first().expect("root");
    assert!(root.watch_enabled);
    assert!(status.health.watching);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R41: the v1 payload shape is unchanged.
#[test]
fn v1_index_path_payload_is_unchanged() -> common::TestResult {
    let test_dir = TestDir::new("payload")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary: seeky_engine::IndexSummary = engine.index_path(&corpus)?;
    assert_eq!(summary.scanned, 2);
    assert_eq!(summary.files, 2);
    assert!(summary.chunks >= 2);
    assert_eq!(summary.unchanged, 0);
    assert_eq!(summary.errors, 0);
    assert_eq!(summary.removed, 0);
    assert!(!summary.cancelled);
    // A second pass is unchanged, not duplicated.
    let again = engine.index_path(&corpus)?;
    assert_eq!(again.files, 0);
    assert_eq!(again.unchanged, 2);
    engine.shutdown()?;
    Ok(())
}

// The test directory helper lives in `common`; keep the import used when a
// configuration path is needed.
#[allow(dead_code)]
fn data_dir_of(test_dir: &TestDir) -> PathBuf {
    test_dir.join("data")
}

// SPEC-0007-R38: shutdown returns within its budget, leaves unfinished work as
// pending jobs, and never loses a committed file; the next session finishes the
// backlog without duplicating a row.
#[test]
fn shutdown_finishes_or_requeues_within_budget() -> common::TestResult {
    let test_dir = TestDir::new("shutdown-budget")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 300)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    for index in 0..300 {
        engine.submit_index_change_for_test(FileChangeEvent {
            root_id: root.id.clone(),
            rel_path: RelPath(format!("document-{index:02}.txt")),
            kind: ChangeKind::Created,
            observed_at_ms: seeky_engine::indexing::now_ms(),
            file_key: None,
        });
    }
    // Stop while the pipeline still has work, not after a fully drained run.
    let _ = wait_until(|| {
        let status = engine.index_control().status();
        status.lanes[0].pending + status.lanes[0].in_flight > 0
    });
    let started = Instant::now();
    engine.shutdown()?;
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "shutdown returns within the budget (took {:?})",
        started.elapsed()
    );

    let reopened = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let _ = reopened
        .index_control()
        .wait_for_reconcile(Duration::from_secs(60));
    // Replaying hundreds of files includes per-file writes on the CI runner.
    // The shutdown budget above is independent of this fixture's drain time.
    let converged = wait_until_timeout(Duration::from_secs(60), || {
        let status = reopened.index_control().status();
        status
            .coverage
            .first()
            .is_some_and(|coverage| coverage.files_total == 300)
            && status.lanes[0].pending == 0
            && status.lanes[0].in_flight == 0
    });
    assert!(
        converged,
        "the replayed backlog converges: {:?}",
        reopened.index_control().status()
    );
    assert_eq!(reopened.index_control().status().lanes[0].failed, 0);
    reopened.shutdown()?;

    let data_dir = test_dir.join("data");
    let store = seeky_store::Store::open(
        seeky_store::StoreConfig::new(data_dir.clone()),
        Arc::new(seeky_store::VolumeDiskSpace::new(data_dir)),
    )?;
    let snapshot = store.read()?;
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].pending, 0, "{counts:?}");
    assert_eq!(counts[0].failed, 0, "{counts:?}");
    assert_eq!(counts[0].done, 300, "one completed fast job per file");
    let root_id = snapshot.list_roots()?.first().expect("root").id.clone();
    assert_eq!(
        snapshot.file_paths_under_root(&root_id)?.len(),
        300,
        "every committed file is present exactly once"
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}
