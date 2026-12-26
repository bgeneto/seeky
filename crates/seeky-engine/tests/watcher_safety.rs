//! Watcher safety, typed watcher issues, and recovery end to end
//! (SPEC-0007-R63, ADR-0092; issue #213).
//!
//! Hardware-free: lexical engines and synthetic corpora. Failures are
//! injected through the engine's test hooks, which deliver them through the
//! real watch worker; `flush_watcher_for_test` is a barrier, and the recovery
//! clock is advanced explicitly. No test sleeps as synchronization.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{RecordingEvents, TestDir, lexical_engine, write_documents};
use seeky_core::{GovernorMode, ReindexScope};
use seeky_engine::{
    Engine, HealthIssue, HealthIssueDomain, HealthIssueKind, Root, TestWatchError, TestWatchEvent,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

/// Every lane drained and no reconcile running.
fn settle(engine: &Engine) -> bool {
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    wait_until(|| {
        let status = engine.index_control().status();
        status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    })
}

/// Every path of a root that has a row or a waiting job.
fn known_paths(engine: &Engine, root: &Root) -> Vec<String> {
    let mut known = engine.known_paths_for_test(&root.id).expect("known paths");
    known.sort();
    known
}

fn files_total(engine: &Engine) -> u64 {
    engine
        .index_control()
        .status()
        .coverage
        .first()
        .map_or(0, |coverage| coverage.files_total)
}

fn issues(engine: &Engine) -> Vec<HealthIssue> {
    engine.status().expect("status").health.issues
}

fn watcher_issue(engine: &Engine, root: &Root) -> Option<HealthIssue> {
    issues(engine).into_iter().find(|issue| {
        issue.domain == HealthIssueDomain::Watcher && issue.root_id.as_deref() == Some(&root.id)
    })
}

fn assert_no_index_error(engine: &Engine) {
    let health = engine.status().expect("status").health;
    assert_eq!(
        health.errors, 0,
        "a watcher issue never counts as an index error"
    );
    assert!(
        health
            .issues
            .iter()
            .all(|issue| issue.domain != HealthIssueDomain::Indexing),
        "{:?}",
        health.issues
    );
}

fn watch_enabled(engine: &Engine, root: &Root) -> bool {
    engine
        .list_roots()
        .expect("roots")
        .into_iter()
        .find(|stored| stored.id == root.id)
        .expect("root")
        .watch_enabled
}

/// A watched root with a few documents, settled.
fn watched_root(name: &str) -> Result<(TestDir, Engine, Root), Box<dyn std::error::Error>> {
    let test_dir = TestDir::new(name)?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 3)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    assert!(root.watch_enabled, "watching is on by default");
    engine
        .index_control()
        .reindex(ReindexScope::Root(root.id.clone()))?
        .wait();
    engine.flush_watcher_for_test()?;
    assert!(wait_until(|| settle(&engine) && files_total(&engine) == 3));
    Ok((test_dir, engine, root))
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

// SPEC-0007-R63: a root containing a symlink back to itself, inside an
// included folder that no exclusion prunes, watches without any issue (the
// field case of issue #213). Where the OS refuses to create the symlink
// (Windows without developer mode), the injected loop error still proves it.
#[test]
fn symlink_loop_in_an_included_non_pruned_subdirectory_is_not_a_health_issue() -> TestResult {
    let test_dir = TestDir::new("watch-symlink-loop")?;
    let corpus = test_dir.join("corpus");
    let included = corpus.join("Documents").join("projects");
    std::fs::create_dir_all(&included)?;
    write_documents(&corpus, 2)?;
    let linked = symlink_dir(&corpus, &included.join("back-to-root")).is_ok();
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.flush_watcher_for_test()?;
    assert!(settle(&engine));
    assert!(engine.is_watching_root_for_test(&root.id));
    assert!(
        issues(&engine).is_empty(),
        "linked={linked}: {:?}",
        issues(&engine)
    );

    engine.inject_watch_error_for_test(
        &root.id,
        &TestWatchError::SymlinkLoop(included.join("back-to-root")),
    )?;
    assert!(engine.is_watching_root_for_test(&root.id));
    assert!(issues(&engine).is_empty(), "{:?}", issues(&engine));
    assert_no_index_error(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: permission denied under an included folder keeps the
// watcher and marks the root partial; it is never an index error.
#[test]
fn permission_error_in_an_included_folder_degrades_watcher_not_index() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-permission")?;
    engine.inject_watch_error_for_test(
        &root.id,
        &TestWatchError::PermissionDenied(test_dir.join("corpus").join("private")),
    )?;
    let issue = watcher_issue(&engine, &root).expect("a watcher issue");
    assert_eq!(issue.kind, HealthIssueKind::Partial);
    assert_eq!(
        issue.retry_at_unix_s, None,
        "a partial root retries on request"
    );
    assert!(engine.is_watching_root_for_test(&root.id));
    assert_no_index_error(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: the same, past the backoff: no timer retry, the watcher
// stays, and the issue stays partial.
#[test]
fn partial_watch_keeps_watcher_and_marks_partial() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-partial")?;
    let denied = TestWatchError::PermissionDenied(Path::new(&root.path).join("private"));
    engine.inject_watch_error_for_test(&root.id, &denied)?;
    engine.inject_watch_error_for_test(&root.id, &denied)?;
    engine.advance_watch_clock_for_test(Duration::from_secs(3600))?;
    let issue = watcher_issue(&engine, &root).expect("still partial");
    assert_eq!(issue.kind, HealthIssueKind::Partial);
    assert_eq!(issue.occurrences, 2);
    assert!(engine.is_watching_root_for_test(&root.id));
    // A permission error under an excluded folder is ignored entirely.
    engine.inject_watch_error_for_test(
        &root.id,
        &TestWatchError::PermissionDenied(Path::new(&root.path).join(".cache").join("x")),
    )?;
    assert_eq!(watcher_issue(&engine, &root).expect("issue").occurrences, 2);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: the watch limit drops the root's watcher, raises a typed
// issue with a retry time, and keeps the user's preference.
#[test]
fn watch_limit_sets_watcher_issue_and_keeps_preference() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-limit")?;
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    let issue = watcher_issue(&engine, &root).expect("a watcher issue");
    assert_eq!(issue.kind, HealthIssueKind::ResourceLimit);
    assert!(issue.retry_at_unix_s.is_some());
    assert!(issue.root_path.is_some(), "the UI names the folder");
    assert!(!engine.is_watching_root_for_test(&root.id));
    assert!(watch_enabled(&engine, &root));
    assert_no_index_error(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: a watch that cannot start never writes watch_enabled =
// false; the next open retries and watches.
#[test]
fn watcher_failure_does_not_persist_watch_enabled_false() -> TestResult {
    let test_dir = TestDir::new("watch-persist")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let root = {
        let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
        engine.fail_next_watch_starts_for_test(&[TestWatchError::StartFailed]);
        let root = engine.add_root(&corpus)?;
        assert!(root.watch_enabled);
        assert!(watch_enabled(&engine, &root));
        assert_eq!(
            watcher_issue(&engine, &root).expect("issue").kind,
            HealthIssueKind::Unavailable
        );
        assert!(settle(&engine));
        engine.shutdown()?;
        root
    };
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    assert!(watch_enabled(&engine, &root));
    assert!(engine.is_watching_root_for_test(&root.id));
    assert!(watcher_issue(&engine, &root).is_none());
    assert!(settle(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: removing the root clears its watcher issue.
#[test]
fn watcher_issue_clears_on_root_removal() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-remove")?;
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    assert!(watcher_issue(&engine, &root).is_some());
    assert!(settle(&engine));
    engine.remove_root(&root.id)?;
    assert!(issues(&engine).is_empty(), "{:?}", issues(&engine));
    // No retry or fallback survives the root.
    engine.advance_watch_clock_for_test(Duration::from_secs(3 * 3600))?;
    assert!(issues(&engine).is_empty());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: turning watching back on clears the issue when the watcher
// starts; turning it off clears it too.
#[test]
fn watcher_issue_clears_on_successful_watch_toggle() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-toggle")?;
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    assert!(watcher_issue(&engine, &root).is_some());
    let stored = engine.set_root_watching(&root.id, true)?;
    assert!(stored.watch_enabled);
    assert!(watcher_issue(&engine, &root).is_none());
    assert!(engine.is_watching_root_for_test(&root.id));

    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    assert!(watcher_issue(&engine, &root).is_some());
    let stored = engine.set_root_watching(&root.id, false)?;
    assert!(!stored.watch_enabled, "an explicit choice is persisted");
    assert!(watcher_issue(&engine, &root).is_none());
    assert!(settle(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: Retry (set_root_watching(id, true)) re-installs a partial
// root's running watcher and clears its issue.
#[test]
fn retry_now_restarts_watching() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-retry-now")?;
    engine.inject_watch_error_for_test(
        &root.id,
        &TestWatchError::PermissionDenied(test_dir.join("corpus").join("private")),
    )?;
    assert!(watcher_issue(&engine, &root).is_some());
    let runs = engine.reconcile_runs_for_test();
    engine.set_root_watching(&root.id, true)?;
    assert!(watcher_issue(&engine, &root).is_none());
    assert!(engine.is_watching_root_for_test(&root.id));
    assert!(settle(&engine));
    assert!(
        engine.reconcile_runs_for_test() > runs,
        "a resumed root reconciles"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: a failed retry backs off; a later retry recovers without a
// restart and clears the issue.
#[test]
fn degraded_watch_retries_with_backoff_and_recovers() -> TestResult {
    let test_dir = TestDir::new("watch-backoff")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.fail_next_watch_starts_for_test(&[
        TestWatchError::StartFailed,
        TestWatchError::StartFailed,
    ]);
    let root = engine.add_root(&corpus)?;
    let first = watcher_issue(&engine, &root).expect("unavailable");
    assert_eq!(first.kind, HealthIssueKind::Unavailable);
    let first_retry = first.retry_at_unix_s.expect("a retry time");
    assert!(first_retry - first.last_at_unix_s >= 29);

    // +30 s: the first retry fails again and backs off to 2 min.
    engine.advance_watch_clock_for_test(Duration::from_secs(30))?;
    let second = watcher_issue(&engine, &root).expect("still unavailable");
    assert_eq!(second.occurrences, 2);
    let second_retry = second.retry_at_unix_s.expect("a retry time");
    assert!(second_retry - second.last_at_unix_s >= 119, "{second:?}");
    assert!(!engine.is_watching_root_for_test(&root.id));

    // +2 min: the retry succeeds.
    engine.advance_watch_clock_for_test(Duration::from_secs(120))?;
    assert!(watcher_issue(&engine, &root).is_none());
    assert!(engine.is_watching_root_for_test(&root.id));
    assert!(watch_enabled(&engine, &root));
    assert!(settle(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: an unavailable root's watcher is dropped, and while it stays
// down the fallback reconcile still picks up a new file.
#[test]
fn unavailable_watch_drops_watcher_and_falls_back() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-fallback")?;
    let before = files_total(&engine);
    engine.fail_next_watch_starts_for_test(&[
        TestWatchError::StartFailed,
        TestWatchError::StartFailed,
        TestWatchError::StartFailed,
    ]);
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::StartFailed)?;
    assert!(!engine.is_watching_root_for_test(&root.id));
    assert!(settle(&engine), "the catch-up reconcile ends");
    std::fs::write(
        test_dir.join("corpus").join("arrived-while-unwatched.txt"),
        "A renewal clause that arrived while live updates were down.",
    )?;
    assert_eq!(files_total(&engine), before, "nothing watches the root");
    engine.advance_watch_clock_for_test(Duration::from_secs(600))?;
    assert!(
        wait_until(|| settle(&engine) && files_total(&engine) == before + 1),
        "the fallback reconcile found the file"
    );
    assert!(
        !engine.is_watching_root_for_test(&root.id),
        "retries still fail"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: the fallback reconcile goes through the scheduler, so a
// paused governor defers it until resume.
#[test]
fn periodic_reconcile_respects_pause_and_governor() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-fallback-pause")?;
    let before = files_total(&engine);
    engine.fail_next_watch_starts_for_test(&[
        TestWatchError::WatchLimit,
        TestWatchError::WatchLimit,
        TestWatchError::WatchLimit,
    ]);
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    assert!(settle(&engine));
    engine.index_control().set_mode(GovernorMode::Paused)?;
    std::fs::write(
        test_dir.join("corpus").join("arrived-while-paused.txt"),
        "A renewal clause that arrived while indexing was paused.",
    )?;
    let runs = engine.reconcile_runs_for_test();
    engine.advance_watch_clock_for_test(Duration::from_secs(600))?;
    assert_eq!(engine.reconcile_runs_for_test(), runs, "paused: deferred");
    assert_eq!(files_total(&engine), before);
    engine.index_control().set_mode(GovernorMode::Default)?;
    assert!(
        wait_until(|| settle(&engine) && files_total(&engine) == before + 1),
        "resume runs the deferred reconcile"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: a rescan flag (lost events) reconciles its root.
#[test]
fn rescan_flag_triggers_a_reconcile() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-rescan")?;
    let before = files_total(&engine);
    // Stop live updates so only the reconcile can find the file.
    engine.set_root_watching(&root.id, false)?;
    assert!(settle(&engine));
    std::fs::write(
        test_dir.join("corpus").join("lost-event.txt"),
        "A renewal clause whose create event the OS dropped.",
    )?;
    let runs = engine.reconcile_runs_for_test();
    engine.inject_watch_rescan_for_test(&root.id)?;
    assert!(
        wait_until(|| settle(&engine) && files_total(&engine) == before + 1),
        "the rescan reconciled the root"
    );
    assert!(engine.reconcile_runs_for_test() > runs);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R20, R63: events that find no room are dropped, and a walk of their
// folder finds what they told of.
#[test]
fn a_flood_of_watched_changes_loses_no_file() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-flood")?;
    let corpus = test_dir.join("corpus");
    // Only the events below go to the worker.
    engine.set_root_watching(&root.id, false)?;
    assert!(settle(&engine));
    let mut expected = vec!["document-01.txt".to_string(), "document-02.txt".to_string()];
    let mut events = vec![TestWatchEvent::Remove(corpus.join("document-00.txt"))];
    std::fs::remove_file(corpus.join("document-00.txt"))?;
    for index in 0..20 {
        let name = format!("new-{index:02}.txt");
        std::fs::write(corpus.join(&name), "A renewal clause in a flood of files.")?;
        events.push(TestWatchEvent::Create(corpus.join(&name)));
        expected.push(name);
    }
    let runs = engine.reconcile_runs_for_test();
    engine.limit_watch_queue_for_test(4);
    engine.report_watch_events_for_test(&root.id, events);
    assert!(
        wait_until(|| known_paths(&engine, &root) == expected),
        "the walk finds each file whose event was dropped"
    );
    assert!(settle(&engine));
    assert!(engine.reconcile_runs_for_test() > runs);
    assert!(issues(&engine).is_empty(), "{:?}", issues(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: the new files of a batch that asks for a walk are left to the
// walk. A removal does not wait for it.
#[test]
fn a_walk_takes_in_the_new_files_of_its_batch() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-walk-batch")?;
    // The watcher reports paths below the stored one.
    let corpus = Path::new(&root.path);
    engine.set_root_watching(&root.id, false)?;
    assert!(settle(&engine));
    let (gone, new) = (corpus.join("document-00.txt"), corpus.join("new.txt"));
    std::fs::remove_file(&gone)?;
    std::fs::write(&new, "A renewal clause next to a lost event.")?;
    let control = engine.index_control();
    control.set_reconcile_pause_after_scanned(Some(1));
    engine.submit_watch_events_for_test(
        &root.id,
        vec![
            TestWatchEvent::Remove(gone),
            TestWatchEvent::Create(new),
            TestWatchEvent::Rescan,
        ],
    )?;
    assert!(control.wait_for_reconcile_pause(Duration::from_secs(30)));
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(30)));
    let left = ["document-01.txt", "document-02.txt"];
    assert_eq!(known_paths(&engine, &root), left);
    control.release_reconcile_pause();
    assert!(settle(&engine));
    assert_eq!(known_paths(&engine, &root), [left[0], left[1], "new.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: a rescan sets no health issue.
#[test]
fn rescan_does_not_set_a_health_issue() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-rescan-health")?;
    engine.inject_watch_rescan_for_test(&root.id)?;
    engine.inject_watch_rescan_for_test(&root.id)?;
    assert!(issues(&engine).is_empty(), "{:?}", issues(&engine));
    assert!(engine.is_watching_root_for_test(&root.id));
    assert!(settle(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: a reconcile requested while another runs is queued and run
// after it, never dropped.
#[test]
fn reconcile_requested_during_a_run_is_queued_not_dropped() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-reconcile-queue")?;
    let control = engine.index_control();
    let runs = engine.reconcile_runs_for_test();
    control.set_reconcile_pause_after_scanned(Some(1));
    engine.inject_watch_rescan_for_test(&root.id)?;
    assert!(control.wait_for_reconcile_pause(Duration::from_secs(10)));
    engine.inject_watch_rescan_for_test(&root.id)?;
    control.release_reconcile_pause();
    control.set_reconcile_pause_after_scanned(None);
    assert!(settle(&engine));
    assert_eq!(engine.reconcile_runs_for_test(), runs + 2);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: whatever the watcher does, the index error count and the
// indexing domain stay clean.
#[test]
fn degraded_watcher_never_reports_an_index_error() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-no-index-error")?;
    for error in [
        TestWatchError::SymlinkLoop(test_dir.join("corpus").join("loop")),
        TestWatchError::PathNotFound(test_dir.join("corpus").join("gone.txt")),
        TestWatchError::PermissionDenied(test_dir.join("corpus").join("private")),
        TestWatchError::Internal,
        TestWatchError::WatchLimit,
    ] {
        engine.inject_watch_error_for_test(&root.id, &error)?;
        assert_no_index_error(&engine);
    }
    assert!(settle(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: an unresolved degradation stays visible, as a watcher issue,
// through reconciles and a reindex.
#[test]
fn unresolved_degradation_stays_visible_with_watcher_copy() -> TestResult {
    let (_test_dir, engine, root) = watched_root("watch-unresolved")?;
    engine.fail_next_watch_starts_for_test(&[
        TestWatchError::WatchLimit,
        TestWatchError::WatchLimit,
        TestWatchError::WatchLimit,
    ]);
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    engine.advance_watch_clock_for_test(Duration::from_secs(600))?;
    assert!(settle(&engine));
    engine
        .index_control()
        .reindex(ReindexScope::Root(root.id.clone()))?
        .wait();
    assert!(settle(&engine));
    let issue = watcher_issue(&engine, &root).expect("still visible");
    assert_eq!(issue.domain, HealthIssueDomain::Watcher);
    assert_eq!(issue.kind, HealthIssueKind::ResourceLimit);
    assert_no_index_error(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: the v1 index run clears only indexing issues; the watcher
// issue of a root whose watch still fails survives it.
#[test]
fn reindex_does_not_clear_watcher_issue() -> TestResult {
    let (test_dir, engine, root) = watched_root("watch-reindex")?;
    engine.inject_watch_error_for_test(&root.id, &TestWatchError::WatchLimit)?;
    engine.fail_next_watch_starts_for_test(&[TestWatchError::WatchLimit]);
    let summary = engine.index_path(&test_dir.join("corpus"))?;
    assert_eq!(summary.errors, 0);
    let issue = watcher_issue(&engine, &root).expect("the watcher issue survives");
    assert_eq!(issue.kind, HealthIssueKind::ResourceLimit);
    assert_no_index_error(&engine);
    assert!(settle(&engine));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63, ADR-0092 §7: a panic in the watch worker is caught; the
// worker restarts, every root is reconciled, the worker's issue is raised
// and then cleared, and later events are processed.
#[test]
fn watch_worker_exit_degrades_and_restarts() -> TestResult {
    let test_dir = TestDir::new("watch-worker-restart")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let events = Arc::new(RecordingEvents::default());
    let engine = lexical_engine(&test_dir, events.clone())?;
    let root = engine.add_root(&corpus)?;
    engine.flush_watcher_for_test()?;
    assert!(settle(&engine));
    let runs = engine.reconcile_runs_for_test();

    engine.panic_next_watch_batch_for_test();
    engine.flush_watcher_for_test()?; // the batch that panics afterwards
    engine.flush_watcher_for_test()?; // answered by the restarted worker
    assert_eq!(engine.watch_worker_restarts_for_test(), 1);
    assert!(settle(&engine));
    assert!(
        engine.reconcile_runs_for_test() > runs,
        "every root reconciles"
    );
    let raised = events.health.lock().unwrap().iter().any(|health| {
        health.issues.iter().any(|issue| {
            issue.domain == HealthIssueDomain::Watcher
                && issue.kind == HealthIssueKind::Internal
                && issue.root_id.is_none()
        })
    });
    assert!(raised, "the worker's issue was visible while it restarted");
    assert!(issues(&engine).is_empty(), "{:?}", issues(&engine));

    // The restarted worker still applies batches.
    engine.inject_watch_rescan_for_test(&root.id)?;
    assert!(settle(&engine));
    assert!(engine.is_watching_root_for_test(&root.id));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R63: the changes of a batch that could not be applied are not lost;
// the folder is walked and the file is found.
#[test]
fn a_failed_watch_batch_reconciles_its_folder() -> TestResult {
    let test_dir = TestDir::new("watch-batch-failure")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(RecordingEvents::default()))?;
    engine.add_root(&corpus)?;
    engine.flush_watcher_for_test()?;
    assert!(settle(&engine));
    let runs = engine.reconcile_runs_for_test();

    engine.fail_next_watch_batch_for_test();
    std::fs::write(corpus.join("written-now.txt"), "a new document")?;
    // The two documents that were there before come from the walk alone.
    assert!(wait_until(|| files_total(&engine) == 3));
    assert!(settle(&engine));
    assert!(engine.reconcile_runs_for_test() > runs);
    engine.shutdown()?;
    Ok(())
}
