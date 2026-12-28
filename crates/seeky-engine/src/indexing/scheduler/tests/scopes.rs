//! Scopes: the jobs that a caller waits for, and the jobs that a cancel holds
//! back (SPEC-0007-R12, R41).

use super::*;
use crate::indexing::{JobHandle, ReconcileScope};
use seeky_core::GovernorMode;

pub(super) type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A harness with files on disk, whose first job is done and whose lanes pause: a
/// lane that is choosing a job when the pause comes would still take it.
pub(super) fn paused(name: &str, files: &[&str]) -> Result<Harness, Box<dyn std::error::Error>> {
    let harness = Harness::new(
        name,
        SchedulerConfig::default(),
        Vec::new(),
        Reply::Done,
        None,
        false,
    )?;
    let waiting = || harness.counts().map_or(1, |counts| counts[0].pending);
    assert!(wait_until(|| waiting() == 0), "first job");
    for file in files {
        std::fs::write(harness._dir.join("corpus").join(file), "a note")?;
    }
    set_mode(&harness, GovernorMode::Paused);
    let wakes = || harness.scheduler.lane_wakes().map(|lane| lane.announced);
    let before = wakes();
    let pause = || {
        harness.scheduler.wake();
        // No thread runs the visual lane.
        (0..2).all(|lane| wakes()[lane] > before[lane])
    };
    assert!(wait_until(pause), "the lanes pause");
    Ok(harness)
}

fn set_mode(harness: &Harness, mode: GovernorMode) {
    let governor = &harness.scheduler.inner.governor;
    governor.set_mode(mode).expect("a mode of this build");
    harness.scheduler.wake();
}

/// What a handle answers. One that never does fails the test.
pub(super) fn answer(handle: JobHandle) -> IndexSummary {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(handle.wait()));
    receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the scope ends")
}

pub(super) fn job(harness: &Harness, name: &str, lane: Lane, generation: GenerationId) -> NewJob {
    NewJob {
        root_id: harness.root.clone(),
        rel_path: RelPath(name.into()),
        lane,
        trigger: JobTrigger::Watcher,
        priority: seeky_core::BAND_WATCHER,
        generation,
        enqueued_at_ms: harness.clock.now_ms(),
    }
}

pub(super) fn ran(harness: &Harness, name: &str) -> bool {
    let ran = harness.executor.ran.lock().expect("ran");
    ran.iter().any(|job| job.rel_path.as_str() == name)
}

/// The files that the only scope still waits for.
fn waits_for(harness: &Harness) -> Vec<String> {
    let scopes = harness.scheduler.inner.control.scopes.0.lock();
    let scopes = scopes.expect("scopes");
    assert_eq!(scopes.len(), 1);
    let keys = &scopes[0].state.lock().expect("state").keys;
    let mut files: Vec<String> = keys.iter().map(|key| key.rel_path.0.clone()).collect();
    files.sort();
    files
}

/// The next job parks at the gate and then ends with `reply`.
pub(super) fn park_next(harness: &Harness, reply: Reply) -> Arc<Gate> {
    let gate = Gate::new();
    *harness.executor.park_at.lock().expect("park") = Some((2, gate.clone()));
    *harness.executor.replies.lock().expect("replies") = VecDeque::from([reply]);
    gate
}

/// Add a folder with one file, and give the id of the folder.
pub(super) fn add_folder(
    harness: &Harness,
    name: &str,
    file: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let folder = harness._dir.join(name);
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join(file), "a note")?;
    let path = folder.to_string_lossy().into_owned();
    let add = WriteCommand::AddRoot { path };
    harness.store.writer().submit(add)?.wait()?;
    let roots = harness.store.read()?.list_roots()?;
    let added = roots.into_iter().find(|root| root.path.ends_with(name));
    Ok(added.expect("the folder").id)
}

fn remove_folder(harness: &Harness, root: &str) -> TestResult {
    harness
        .store
        .writer()
        .submit(WriteCommand::RemoveRoot { id: root.into() })?
        .wait()?;
    harness.scheduler.on_root_removed(root);
    Ok(())
}

// SPEC-0007-R41: a scope ends, and so does the memory of its jobs.
#[test]
fn a_scope_that_ended_is_forgotten() -> TestResult {
    let harness = paused("scope-ended", &["a.txt", "b.txt"])?;
    set_mode(&harness, GovernorMode::Default);
    for _ in 0..2 {
        let handle = harness.scheduler.reindex(ReindexScope::All)?;
        assert_eq!(answer(handle).files, 2);
        let scopes = harness.scheduler.inner.control.scopes.0.lock();
        assert_eq!(scopes.expect("scopes").len(), 0);
    }
    harness.finish();
    Ok(())
}

// SPEC-0007-R41, R69: a file is excluded while a lane works on it. Its job goes with
// it, also when the lane has kept a part of the file and means to go on later.
#[test]
fn a_scope_does_not_wait_for_a_file_that_is_excluded_meanwhile() -> TestResult {
    for part in [false, true] {
        let harness = paused("scope-excluded", &["a.txt"])?;
        super::changes::exclude(&harness, "a.txt")?;
        let handle = harness.scheduler.reindex(ReindexScope::All)?;
        assert_eq!(waits_for(&harness), ["a.txt"]);
        if part {
            let setting = ("theme".to_owned(), "dark".to_owned());
            let commit = WriteCommand::Settings(vec![setting]);
            let commit = harness.store.writer().submit(commit)?;
            *harness.executor.part.lock().expect("part") = Some(commit);
        }
        let read_exclusions = super::changes::read_exclusions(&harness);
        *harness.executor.meanwhile.lock().expect("meanwhile") =
            Some(Box::new(move |_: &IndexJob| read_exclusions()));
        set_mode(&harness, GovernorMode::Default);
        answer(handle);
        assert!(ran(&harness, "a.txt"), "the lane worked on it");
        let known = harness.store.read()?.known_rel_paths(&harness.root)?;
        assert_eq!(known, [""; 0], "a part: {part}");
        harness.finish();
    }
    Ok(())
}

// SPEC-0007-R10, R41: a job that waits for its next try is not over. The scope
// waits with it, and only how the job ended is told.
#[test]
fn a_scope_waits_for_the_next_try_of_its_job() -> TestResult {
    let harness = paused("scope-retry", &["a.txt"])?;
    let events = harness.scheduler.subscribe();
    let handle = harness.scheduler.reindex(ReindexScope::All)?;
    *harness.executor.replies.lock().expect("replies") =
        VecDeque::from([Reply::Fail(JobErrorKind::Busy)]);
    set_mode(&harness, GovernorMode::Default);
    let failed_once = || {
        let snapshot = harness.store.read().ok()?;
        let row = snapshot.job_row(&harness.root, "a.txt", Lane::Fast, GenerationId(0));
        Some(row.ok()??.attempts == 1)
    };
    assert!(wait_until(|| failed_once() == Some(true)));

    harness
        .clock
        .advance(SchedulerConfig::default().backoff_cap_ms);
    harness.scheduler.wake();
    let summary = answer(handle);
    assert_eq!((summary.files, summary.errors), (1, 0));
    let ended = |event: &IndexerEvent| matches!(event, IndexerEvent::JobFinished { .. });
    assert_eq!(events.try_iter().filter(ended).count(), 1);
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: a cancel can come while the walk prepares its next jobs.
#[test]
fn nothing_is_queued_for_a_cancelled_scope() -> TestResult {
    let harness = paused("scope-cancelled", &[])?;
    let (scope, summary) = ScopeTracker::new(ReindexScope::All);
    scope.cancel();
    let late = job(&harness, "late.txt", Lane::Fast, GenerationId(0));
    let control = &harness.scheduler.inner.control;
    queue_jobs(&harness.store, control, vec![late], Some(&scope))?;
    assert!(summary.recv()?.cancelled);
    assert_eq!(harness.counts()?[0].pending, 0);
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: a cancelled job waits until somebody asks for its file again,
// and the automatic check does.
#[test]
fn a_check_takes_up_what_a_cancel_held_back() -> TestResult {
    let harness = paused("scope-check", &["a.txt"])?;
    let handle = harness.scheduler.reindex(ReindexScope::All)?;
    harness.scheduler.cancel(&ReindexScope::All);
    assert!(answer(handle).cancelled);

    // `a.txt` is a new file of the user, so it goes before this one if it may.
    let other = job(&harness, "other.txt", Lane::Fast, GenerationId(0));
    harness.scheduler.queue_jobs(vec![other])?;
    set_mode(&harness, GovernorMode::Default);
    assert!(wait_until(|| ran(&harness, "other.txt")));
    assert!(!ran(&harness, "a.txt"), "the cancel holds");

    harness.scheduler.reconcile_blocking(&ReconcileScope::All);
    assert!(wait_until(|| ran(&harness, "a.txt")));
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: a cancel is for one scope, also when another one waits for the
// same files.
#[test]
fn a_cancel_leaves_the_jobs_of_another_scope() -> TestResult {
    let harness = paused("scope-other", &["a.txt", "b.txt"])?;
    let folder = ReindexScope::Root(harness.root.clone());
    let all = harness.scheduler.reindex(ReindexScope::All)?;
    let one = harness.scheduler.reindex(folder.clone())?;
    harness.scheduler.cancel(&folder);
    assert!(answer(one).cancelled);

    set_mode(&harness, GovernorMode::Default);
    let all = answer(all);
    assert_eq!((all.files, all.cancelled), (2, false));
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: a job that runs for two scopes stops only with the last one.
#[test]
fn a_cancel_leaves_a_running_job_of_another_scope() -> TestResult {
    let harness = paused("scope-running", &["a.txt"])?;
    let folder = ReindexScope::Root(harness.root.clone());
    let all = harness.scheduler.reindex(ReindexScope::All)?;
    let one = harness.scheduler.reindex(folder.clone())?;
    let snapshot = harness.store.read()?;
    let running = snapshot.ready_jobs(Lane::Fast, None, 1)?.remove(0);
    drop(snapshot);
    let control = &harness.scheduler.inner.control;
    let (token, _guard) = control.cancel_token(&running);

    harness.scheduler.cancel(&folder);
    assert!(answer(one).cancelled);
    assert!(!token.is_cancelled(), "the other scope still waits");
    harness.scheduler.cancel(&ReindexScope::All);
    assert!(answer(all).cancelled);
    assert!(token.is_cancelled());
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: every choice of a job reads past the jobs that are held back.
// The jobs of a folder that was removed during its first scan are gone, so they
// may not slow down the folders that stay.
#[test]
fn a_removed_folder_holds_no_job_back() -> TestResult {
    let harness = paused("scope-removed", &["a.txt", "b.txt", "c.txt"])?;
    let gate = park_next(&harness, Reply::Stop);
    let handle = harness.scheduler.reindex(ReindexScope::All)?;
    set_mode(&harness, GovernorMode::Default);
    assert!(wait_until(|| harness.executor.calls() == 2), "a lane works");

    remove_folder(&harness, &harness.root)?;
    assert_eq!(answer(handle).files, 0);
    let held_back = || harness.scheduler.inner.control.cancelled_len();
    assert_eq!(held_back(), 1, "the job that the lane has is told to stop");
    gate.release();
    assert!(wait_until(|| held_back() == 0), "and then it is gone too");
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: a lane can come back late from a cancelled job, for example from
// a network folder that is down. What it found is not the end of the job.
#[test]
fn a_cancelled_job_stays_pending_whatever_it_found() -> TestResult {
    let harness = paused("scope-late", &["a.txt"])?;
    let gate = park_next(&harness, Reply::Fail(JobErrorKind::Corrupt));
    let handle = harness.scheduler.reindex(ReindexScope::All)?;
    set_mode(&harness, GovernorMode::Default);
    assert!(wait_until(|| harness.executor.calls() == 2), "a lane works");
    harness.scheduler.cancel(&ReindexScope::All);
    assert!(answer(handle).cancelled);
    gate.release();
    let in_flight = || {
        harness
            .scheduler
            .inner
            .in_flight
            .lock()
            .map(|ids| ids.len())
    };
    assert!(wait_until(|| in_flight().is_ok_and(|jobs| jobs == 0)));
    let row = harness
        .store
        .read()?
        .job_row(&harness.root, "a.txt", Lane::Fast, GenerationId(0))?;
    let row = row.expect("the row of a.txt");
    assert_eq!((row.state, row.attempts), (JobState::Pending, 0));
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: the same when the folder of that job is gone. The numbers of its
// jobs are given again, here to the files of a folder that the user adds.
#[test]
fn a_late_result_of_a_removed_folder_ends_no_other_job() -> TestResult {
    let harness = paused("scope-late-removed", &["a.txt"])?;
    let gate = park_next(&harness, Reply::Skip(JobErrorKind::Vanished));
    let _scope = harness.scheduler.reindex(ReindexScope::All)?;
    set_mode(&harness, GovernorMode::Default);
    assert!(wait_until(|| harness.executor.calls() == 2), "a lane works");
    let old = harness.executor.ran.lock().expect("ran")[1].clone();
    remove_folder(&harness, &harness.root)?;

    let second = add_folder(&harness, "second", "b.txt")?;
    let new: Vec<NewJob> = ["b.txt", "c.txt"]
        .into_iter()
        .map(|name| NewJob {
            root_id: second.clone(),
            ..job(&harness, name, Lane::Fast, GenerationId(0))
        })
        .collect();
    harness.scheduler.queue_jobs(new)?;
    let same_number = {
        let snapshot = harness.store.read()?;
        ["b.txt", "c.txt"].into_iter().find(|name| {
            let row = snapshot.job_row(&second, name, Lane::Fast, GenerationId(0));
            row.is_ok_and(|row| row.is_some_and(|row| row.id == old.id))
        })
    };
    let same_number = same_number.expect("a new job has the number of the old one");
    gate.release();
    harness.scheduler.wake();
    assert!(wait_until(|| ran(&harness, same_number)));
    harness.finish();
    Ok(())
}

// SPEC-0007-R12: the same for the files that a cancel held back.
#[test]
fn a_removed_file_is_not_held_back() -> TestResult {
    let harness = paused("scope-held-back", &["a.txt", "b.txt"])?;
    let handle = harness.scheduler.reindex(ReindexScope::All)?;
    harness.scheduler.cancel(&ReindexScope::All);
    assert!(answer(handle).cancelled);
    let held_back = || harness.scheduler.inner.control.cancelled_len();
    assert_eq!(held_back(), 2);

    let root = harness.store.read()?.list_roots()?.remove(0);
    remove_path(&harness.scheduler.inner, &root, &RelPath("a.txt".into()))?;
    assert_eq!(held_back(), 1);
    remove_folder(&harness, &harness.root)?;
    assert_eq!(held_back(), 0);
    harness.finish();
    Ok(())
}

// SPEC-0007-R42: the watcher reports a folder that is gone by its own name.
#[test]
fn a_scope_does_not_wait_for_files_below_a_removed_folder() -> TestResult {
    let harness = paused("scope-below", &["a.txt"])?;
    let below = harness._dir.join("corpus").join("a");
    std::fs::create_dir_all(&below)?;
    std::fs::write(below.join("b.txt"), "a note")?;
    let _scope = harness.scheduler.reindex(ReindexScope::All)?;
    assert_eq!(waits_for(&harness), ["a.txt", "a/b.txt"]);
    let root = harness.store.read()?.list_roots()?.remove(0);
    remove_path(&harness.scheduler.inner, &root, &RelPath("a".into()))?;
    assert_eq!(waits_for(&harness), ["a.txt"]);
    harness.finish();
    Ok(())
}

// SPEC-0007-R41: the user removes a folder while all of them are read again.
#[test]
fn a_folder_removed_during_a_reindex_does_not_stop_the_others() -> TestResult {
    let harness = paused("scope-two-folders", &["a.txt"])?;
    add_folder(&harness, "second", "b.txt")?;
    let first = harness.store.read()?.list_roots()?[0].id.clone();
    let stays = if first == harness.root {
        "b.txt"
    } else {
        "a.txt"
    };
    let scheduler = &harness.scheduler;
    scheduler.set_reconcile_pause_after_scanned(Some(1));
    let handle = std::thread::scope(|scope| {
        let reindex = scope.spawn(|| scheduler.reindex(ReindexScope::All));
        assert!(scheduler.wait_for_reconcile_pause(Duration::from_secs(60)));
        let removed = remove_folder(&harness, &first);
        scheduler.release_reconcile_pause();
        removed?;
        Ok::<_, Box<dyn std::error::Error>>(reindex.join().expect("reindex")?)
    })?;
    assert_eq!(waits_for(&harness), [stays]);
    set_mode(&harness, GovernorMode::Default);
    assert_eq!(answer(handle).files, 1);
    harness.finish();
    Ok(())
}

// SPEC-0007-R41, R21: the jobs of a generation end with it, and no lane runs
// them. Nobody may wait for them then.
#[test]
fn a_scope_ends_when_its_generation_does() -> TestResult {
    let harness = paused("scope-generation", &[])?;
    let write = |command| harness.store.writer().submit(command)?.wait();
    let old = harness.store.ensure_text_generation(space_recipe("one"))?;
    let (scope, summary) = ScopeTracker::new(ReindexScope::All);
    let waits = job(&harness, "a.txt", Lane::Semantic, old);
    let control = &harness.scheduler.inner.control;
    control.scopes.add(scope.clone());
    queue_jobs(&harness.store, control, vec![waits], Some(&scope))?;
    scope.finish_walk();

    write(WriteCommand::BeginGeneration(space_recipe("two")))?;
    let new = harness.store.read()?.building_generations()?[0];
    write(WriteCommand::Promote(new))?;
    set_mode(&harness, GovernorMode::Default);
    let summary = summary.recv_timeout(Duration::from_secs(60))?;
    assert_eq!((summary.files, summary.cancelled), (0, false));
    assert!(!ran(&harness, "a.txt"));
    harness.finish();
    Ok(())
}

// SPEC-0007-R38, R41: no lane works after an exit began, so nobody may wait.
#[test]
fn an_exit_answers_who_waits_for_a_scope() -> TestResult {
    let harness = paused("scope-exit", &["a.txt"])?;
    let before = harness.scheduler.reindex(ReindexScope::All)?;
    let _ = harness.scheduler.shutdown(Duration::from_secs(60));
    assert!(answer(before).cancelled);
    let after = harness.scheduler.reindex(ReindexScope::All)?;
    assert!(answer(after).cancelled);
    assert_eq!(harness.counts()?[0].pending, 1, "for the next session");
    harness.finish();
    Ok(())
}
