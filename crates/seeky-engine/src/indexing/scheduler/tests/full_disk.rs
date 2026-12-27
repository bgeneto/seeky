//! What waits while the disk has no room, and what follows when it has some
//! again (SPEC-0007-R33).

use super::changes::{commit, commit_with, exclude, read_exclusions, report};
use super::scopes::{TestResult, add_folder, job, park_next, ran};
use super::*;
use crate::diagnostics::capture::{capture, named};
use crate::indexing::ReconcileScope;
use crate::indexing::fake_volume::{GIB, MIB, Volume};
use seeky_core::PauseReason;
use seeky_store::{PassageRecord, StoreError};

/// A harness on a volume of its own, whose first job has ended.
fn on_a_volume(
    name: &str,
    config: SchedulerConfig,
) -> Result<(Harness, Volume), Box<dyn std::error::Error>> {
    let volume = Volume::new();
    let dir = TestDir::new(name)?;
    let config_of_store = StoreConfig::new(dir.join("data"));
    let store = Store::open_with(config_of_store, Arc::new(volume.clone()), volume.hooks())?;
    let harness = Harness::over(dir, store, config, Vec::new(), Reply::Done, None, false)?;
    let waiting = || harness.counts().map_or(1, |counts| counts[0].pending);
    // The lane has also told how the job ended.
    let ended = || waiting() == 0 && lane_drained(&harness.scheduler.inner, Lane::Fast);
    assert!(wait_until(ended), "first job");
    Ok((harness, volume))
}

/// The same with lanes that have stopped, so that only the test changes something.
fn without_lanes(name: &str) -> Result<(Harness, Volume), Box<dyn std::error::Error>> {
    let (harness, volume) = on_a_volume(name, SchedulerConfig::default())?;
    let _ = harness.scheduler.shutdown(Duration::from_secs(8));
    Ok((harness, volume))
}

fn paused(harness: &Harness) -> [Option<PauseReason>; 3] {
    harness.scheduler.lanes().map(|lane| lane.paused)
}

/// The pipeline waits for room.
fn waits(harness: &Harness) -> bool {
    let full = Some(PauseReason::DiskFull);
    wait_until(|| paused(harness) == [full, full, None])
}

/// The pipeline looks at the free space a few times more.
fn looks_again(harness: &Harness, volume: &Volume) {
    for _ in 0..3 {
        let before = volume.looks.load(Ordering::SeqCst);
        harness.scheduler.wake();
        let looked = || volume.looks.load(Ordering::SeqCst) > before;
        assert!(wait_until(looked), "the pipeline looks at the free space");
    }
}

/// The next jobs end with `reply`, and the disk refuses the first commit of each. The
/// lanes hear of the saved exclusions only while they work.
fn refuse_the_next_jobs(harness: &Harness, volume: &Volume, reply: Reply) {
    volume.free.store(0, Ordering::SeqCst);
    let volume = volume.clone();
    let read_exclusions = read_exclusions(harness);
    let full = Box::new(move |_: &IndexJob| {
        read_exclusions();
        volume.refuse_after(0);
    });
    *harness.executor.meanwhile.lock().expect("meanwhile") = Some(full);
    let mut replies = harness.executor.replies.lock().expect("replies");
    *replies = VecDeque::from(vec![reply; 9]);
}

fn enqueue(harness: &Harness, jobs: Vec<NewJob>) -> TestResult {
    let enqueue = WriteCommand::EnqueueJobs(jobs);
    harness.store.writer().submit(enqueue)?.wait()?;
    Ok(())
}

/// How the jobs ended that somebody was told about.
fn told(events: &Receiver<IndexerEvent>) -> Vec<JobOutcome> {
    let ended = |event| match event {
        IndexerEvent::JobFinished { outcome, .. } => Some(outcome),
        _ => None,
    };
    events.try_iter().filter_map(ended).collect()
}

// SPEC-0007-R33: a full disk refuses what Seeky saw. When there is room, Seeky
// looks at every folder again, so nothing of it is lost.
#[test]
fn what_a_full_disk_refused_follows_when_there_is_room() -> TestResult {
    type Happens = fn(&Harness);
    let cases: [(&str, Happens); 4] = [
        ("changes", |harness| {
            report(harness, "new.txt", ChangeKind::Created);
            report(harness, "old.txt", ChangeKind::Removed);
        }),
        ("a rename", |harness| {
            let from = RelPath("old.txt".into());
            report(harness, "new.txt", ChangeKind::Renamed { from });
        }),
        ("a walk", |harness| {
            harness.scheduler.start_reconcile(ReconcileScope::All);
        }),
        (
            "a walk that is asked for while the disk is full",
            |harness| {
                report(harness, "new.txt", ChangeKind::Created);
                assert!(waits(harness), "the disk is full");
                harness.scheduler.start_reconcile(ReconcileScope::All);
            },
        ),
    ];
    for (what, happens) in cases {
        let (harness, volume) = on_a_volume("full-refused", SchedulerConfig::default())?;
        commit(&harness, "old.txt")?;
        let corpus = harness._dir.join("corpus");
        std::fs::write(corpus.join("new.txt"), "a note")?;
        volume.fill();

        happens(&harness);
        assert!(waits(&harness), "{what}");
        let known = || harness.store.read()?.known_rel_paths(&harness.root);
        assert_eq!(known()?, ["old.txt"], "{what}: the disk took nothing");

        volume.make_room();
        harness.scheduler.wake();
        let taken_in = || {
            let snapshot = harness.store.read()?;
            let old = snapshot.file_id_by_rel_path(&harness.root, "old.txt")?;
            let job = snapshot.job_row(&harness.root, "new.txt", Lane::Fast, GenerationId(0))?;
            let ended = job.is_some_and(|job| job.state == JobState::Done);
            seeky_store::Result::Ok(old.is_none() && ended)
        };
        assert!(wait_until(|| taken_in().unwrap_or(false)), "{what}");
        assert_eq!(paused(&harness), [None; 3], "{what}");
        harness.finish();
    }
    Ok(())
}

// SPEC-0007-R33: while the disk is full, only what the user asks for is tried.
#[test]
fn a_full_disk_is_left_alone() -> TestResult {
    let (harness, volume) = on_a_volume("full-alone", SchedulerConfig::default())?;
    add_folder(&harness, "other", "b.txt")?;
    std::fs::write(harness._dir.join("corpus").join("a.txt"), "a note")?;
    volume.fill();
    let walk = harness.scheduler.reconcile_blocking(&ReconcileScope::All);
    assert_eq!(walk.failed, Some(JobErrorKind::Store));
    assert_eq!(walk.roots, 1, "the next folder would find no room either");
    assert!(waits(&harness));

    let tries = || volume.tries.load(Ordering::SeqCst);
    let before = (tries(), harness.scheduler.reconcile_runs());
    report(&harness, "a.txt", ChangeKind::Created);
    harness.scheduler.start_reconcile(ReconcileScope::All);
    let _ = harness
        .scheduler
        .wait_for_reconcile(Duration::from_secs(60));
    looks_again(&harness, &volume);
    assert_eq!((tries(), harness.scheduler.reconcile_runs()), before);

    let save = || {
        assert!(wait_until(|| !harness.store.writes_paused()));
        let setting = ("theme".to_owned(), "dark".to_owned());
        let save = WriteCommand::Settings(vec![setting]);
        harness.store.writer().submit(save)?.wait()
    };
    assert!(matches!(save(), Err(StoreError::DiskFull)));
    volume.make_room();
    assert!(save().is_ok(), "nobody has looked at the disk since");
    harness.finish();
    Ok(())
}

// SPEC-0007-R33, R72: a lane that has nothing to do until there is room looks at
// neither the power source nor the memory by the clock.
#[test]
fn a_lane_that_waits_for_room_sleeps() -> TestResult {
    let (harness, volume) = without_lanes("full-sleeps")?;
    let inner = &harness.scheduler.inner;
    let jobs_wait = |fast: bool, semantic: bool| {
        *inner.drained.lock().expect("drained") = [!fast, !semantic, true];
    };
    let watch = || {
        [Lane::Fast, Lane::Semantic]
            .map(|lane| next_deadline(inner, lane, Rest::Held, 0) == Some(WATCH_MS))
    };
    jobs_wait(true, false);
    assert_eq!(watch(), [false, true], "the memory, during a fast job");
    jobs_wait(false, true);
    assert_eq!(watch(), [true, true], "the power, during a semantic job");

    jobs_wait(true, true);
    inner.room.full();
    assert_eq!(watch(), [false, false], "the disk is full");
    volume.make_room();
    assert_eq!(inner.room.look(), Over::All);
    assert_eq!(watch(), [true, true], "there is room");

    jobs_wait(false, true);
    inner.room.low(0, 0);
    assert_eq!(watch(), [false, false], "only the build has work");
    assert_eq!(paused(&harness)[1], Some(PauseReason::DiskFull));
    let note = harness.row()?;
    let works = (Lane::Semantic, JobKey::of(&note));
    inner.in_flight.lock().expect("jobs").insert(note.id, works);
    assert_eq!(watch(), [true, true], "another file gets its vectors");
    assert_eq!(paused(&harness), [None; 3], "the lane works");
    harness.finish();
    Ok(())
}

// SPEC-0007 R33, R64: what waits for room goes on only after the pages were checked.
#[test]
fn room_does_not_end_the_wait_for_the_page_check() -> TestResult {
    let (harness, volume) = without_lanes("full-unchecked")?;
    let inner = &harness.scheduler.inner;
    let goes_on = Arc::new(AtomicUsize::new(0));
    let hook = Arc::clone(&goes_on);
    harness.scheduler.on_room_again(move || {
        hook.fetch_add(1, Ordering::SeqCst);
    });
    let times = || goes_on.load(Ordering::SeqCst);
    inner.control.set_pages(crate::indexing::Pages::Unchecked);
    inner.room.full();
    volume.make_room();
    look_for_room(inner);
    assert_eq!((times(), inner.room.is_full()), (0, true));

    inner.control.set_pages(crate::indexing::Pages::Sound);
    look_for_room(inner);
    assert_eq!((times(), inner.room.is_full()), (1, false));
    look_for_room(inner);
    assert_eq!(times(), 1);
    harness.finish();
    Ok(())
}

// SPEC-0007-R33, SPEC-0006-R39: a build that did not begin waits for all the room that
// it needs, and the least that has to stay free.
#[test]
fn a_build_waits_for_all_that_it_needs() -> TestResult {
    let (harness, volume) = without_lanes("full-needs")?;
    let room = &harness.scheduler.inner.room;
    let looks = |free| {
        volume.free.store(free, Ordering::SeqCst);
        room.look()
    };
    room.low(5 * GIB, 0);
    assert_eq!(looks(6 * GIB + 16 * MIB - 1), Over::Nothing);
    assert_eq!(looks(6 * GIB + 16 * MIB), Over::Build);
    assert_eq!(looks(200 * GIB), Over::Nothing, "it is over once");
    harness.finish();
    Ok(())
}

// SPEC-0007-R33: the pipeline hears of a refusal a moment later. When there is room
// again by then, the refusal does not begin the wait anew.
#[test]
fn a_late_refusal_does_not_prolong_the_wait() -> TestResult {
    let (harness, volume) = without_lanes("full-late")?;
    let room = &harness.scheduler.inner.room;
    let refused = |name| matches!(commit(&harness, name), Err(error) if error.is::<StoreError>());
    volume.fill();
    assert!(refused("a.txt"));
    room.full();
    assert!(refused("b.txt"));
    volume.make_room();
    assert_eq!(room.look(), Over::Nothing, "one refusal is on its way");
    room.full();
    assert_eq!(room.look(), Over::All);
    harness.finish();
    Ok(())
}

// SPEC-0007-R33, SPEC-0006-R15: a commit that began while the disk was full can be
// refused after the pipeline saw room. That begins no new wait, which would look for
// even more room, and end after half an hour.
#[test]
fn a_refusal_from_before_there_was_room_begins_no_wait() -> TestResult {
    let volume = Volume::new();
    let dir = TestDir::new("full-before")?;
    let held = Arc::new(std::sync::Barrier::new(2));
    let holds = Arc::new(AtomicBool::new(false));
    let mut hooks = volume.hooks();
    let refuses = hooks.before_commit_sql.take().expect("the hook");
    let (hold, by) = (Arc::clone(&holds), Arc::clone(&held));
    hooks.before_commit_sql = Some(Arc::new(move || {
        let sql = refuses();
        if hold.swap(false, Ordering::SeqCst) {
            // The commit has begun, and then it waits for the test.
            by.wait();
            by.wait();
        }
        sql
    }));
    let store = Store::open_with(
        StoreConfig::new(dir.join("data")),
        Arc::new(volume.clone()),
        hooks,
    )?;
    let config = SchedulerConfig::default();
    let harness = Harness::over(dir, store, config, Vec::new(), Reply::Done, None, false)?;
    let _ = harness.scheduler.shutdown(Duration::from_secs(8));
    let room = &harness.scheduler.inner.room;
    let save = || {
        let setting = ("theme".to_owned(), "dark".to_owned());
        let settings = WriteCommand::Settings(vec![setting]);
        harness.store.writer().submit(settings)
    };

    volume.fill();
    room.full();
    holds.store(true, Ordering::SeqCst);
    let refused = save()?;
    held.wait();
    volume.make_room();
    let over = room.look();
    held.wait();
    assert_eq!(over, Over::All);
    assert!(matches!(refused.wait(), Err(StoreError::DiskFull)));
    room.refused();
    assert!(!room.is_full(), "there is room");
    assert!(save()?.wait().is_ok());
    harness.finish();
    Ok(())
}

// SPEC-0007-R33: a refusal is told a moment later, and no job is claimed until then.
#[test]
fn a_lane_claims_nothing_before_a_refusal_is_told() -> TestResult {
    let (harness, volume) = on_a_volume("full-told", SchedulerConfig::default())?;
    let calls = || harness.executor.calls();
    refuse_the_next_jobs(&harness, &volume, Reply::Done);
    let works = Arc::new(std::sync::Barrier::new(2));
    let mut meanwhile = harness.executor.meanwhile.lock().expect("meanwhile");
    let refuse = meanwhile.take().expect("the refusal");
    let lane = Arc::clone(&works);
    let begun = AtomicBool::new(false);
    *meanwhile = Some(Box::new(move |job: &IndexJob| {
        refuse(job);
        if !begun.swap(true, Ordering::SeqCst) {
            lane.wait();
            lane.wait();
        }
    }));
    drop(meanwhile);
    enqueue(
        &harness,
        vec![
            job(&harness, "a.txt", Lane::Fast, GenerationId(0)),
            job(&harness, "b.txt", Lane::Fast, GenerationId(0)),
        ],
    )?;
    works.wait();
    let untold = harness.scheduler.inner.room.hold();
    let idle = || harness.executor.fast_idle_ticks.load(Ordering::SeqCst);
    let before = idle();
    works.wait();
    assert!(wait_until(|| harness.store.writes_paused()), "a refusal");
    let next = || idle() > before || calls() > 2;
    assert!(wait_until(next), "the lane rests");
    assert_eq!(calls(), 2, "no other job was claimed");
    drop(untold);
    assert!(waits(&harness), "it is told");
    assert_eq!(calls(), 2);
    harness.finish();
    Ok(())
}

// SPEC-0007-R33: the log says once that something waits for room, however often the
// disk refuses something meanwhile.
#[test]
fn a_wait_for_room_is_logged_once() -> TestResult {
    let (harness, volume) = without_lanes("full-logged")?;
    let room = &harness.scheduler.inner.room;
    let refused_twice = || {
        capture(|| {
            for _ in 0..2 {
                room.full();
                room.low(0, 0);
            }
        })
    };
    for _ in 0..2 {
        let events = refused_twice();
        for name in ["store.disk_full", "store.low_disk"] {
            assert_eq!(named(&events, name).len(), 1, "{name}");
        }
        volume.free.fetch_add(100 * GIB, Ordering::SeqCst);
        assert_eq!(room.look(), Over::All);
    }
    harness.finish();
    Ok(())
}

// SPEC-0007-R33: while the disk is full no job is tried. The pipeline goes on when
// clearly more is free than at the refusal, and at the latest after half an hour.
#[test]
fn a_full_disk_is_tried_again_when_there_is_room() -> TestResult {
    let (harness, volume) = on_a_volume("full-waits", SchedulerConfig::default())?;
    let events = harness.scheduler.subscribe();
    let calls = || harness.executor.calls();
    let free = |bytes| volume.free.store(bytes, Ordering::SeqCst);
    refuse_the_next_jobs(&harness, &volume, Reply::Done);
    enqueue(
        &harness,
        vec![job(&harness, "a.txt", Lane::Fast, GenerationId(0))],
    )?;
    assert!(waits(&harness), "the end of the job finds no room");
    assert_eq!(calls(), 2);

    looks_again(&harness, &volume);
    free(16 * MIB - 1);
    looks_again(&harness, &volume);
    assert_eq!(calls(), 2, "too little was freed");

    // More was freed, and it is not enough either.
    free(16 * MIB);
    harness.scheduler.wake();
    assert!(wait_until(|| calls() == 3), "there may be room now");
    assert!(waits(&harness), "there was not");
    looks_again(&harness, &volume);
    harness.clock.advance(30 * 60 * 1000 - 1);
    looks_again(&harness, &volume);
    assert_eq!(calls(), 3, "nothing was freed");

    // The number can be wrong.
    harness.clock.advance(1);
    harness.scheduler.wake();
    assert!(wait_until(|| calls() == 4), "the longest wait is over");
    assert!(waits(&harness), "the disk is still full");
    let row = || -> Result<IndexJob, Box<dyn std::error::Error>> {
        let snapshot = harness.store.read()?;
        let row = snapshot.job_row(&harness.root, "a.txt", Lane::Fast, GenerationId(0))?;
        Ok(row.expect("the job"))
    };
    let waiting = row()?;
    assert_eq!((waiting.state, waiting.attempts), (JobState::Pending, 0));
    assert_eq!(told(&events), [], "the job is not over");

    *harness.executor.meanwhile.lock().expect("meanwhile") = None;
    volume.make_room();
    harness.scheduler.wake();
    assert!(wait_until(|| paused(&harness) == [None; 3]));
    assert!(wait_until(
        || row().is_ok_and(|row| row.state == JobState::Done)
    ));
    assert_eq!(calls(), 5);
    harness.finish();
    assert_eq!(told(&events).len(), 1, "it is over once");
    Ok(())
}

// SPEC-0007-R33: however a job ends, the full disk does not take note of it. The job
// stays as it was, nobody hears that it is over, and it runs again.
#[test]
fn a_job_whose_end_finds_no_room_is_not_over() -> TestResult {
    use JobErrorKind::{Busy, Corrupt};
    let pending = (JobState::Pending, 1);
    for (what, reply, max_attempts, ends) in [
        ("skipped", Reply::Skip(Corrupt), 5, (JobState::Skipped, 0)),
        ("tried again later", Reply::Fail(Busy), 5, pending),
        ("given up", Reply::Fail(Busy), 1, (JobState::Failed, 0)),
        ("excluded meanwhile", Reply::Done, 5, (JobState::Skipped, 0)),
    ] {
        let config = SchedulerConfig {
            max_attempts,
            ..SchedulerConfig::default()
        };
        let (harness, volume) = on_a_volume("full-end", config)?;
        let events = harness.scheduler.subscribe();
        if what == "excluded meanwhile" {
            exclude(&harness, "a.txt")?;
        }
        refuse_the_next_jobs(&harness, &volume, reply);
        let note = job(&harness, "a.txt", Lane::Fast, GenerationId(0));
        enqueue(&harness, vec![note])?;
        assert!(waits(&harness), "{what}");
        let row = || -> Result<_, Box<dyn std::error::Error>> {
            let snapshot = harness.store.read()?;
            let row = snapshot.job_row(&harness.root, "a.txt", Lane::Fast, GenerationId(0))?;
            let row = row.expect("the job");
            Ok(((row.state, row.attempts), row.last_error))
        };
        assert_eq!(row()?, ((JobState::Pending, 0), None), "{what}");
        assert_eq!(told(&events), [], "{what}");

        *harness.executor.meanwhile.lock().expect("meanwhile") = None;
        volume.make_room();
        harness.scheduler.wake();
        let ended = || row().is_ok_and(|(end, _)| end == ends);
        assert!(wait_until(ended), "{what}: {:?}", row()?);
        harness.finish();
    }
    Ok(())
}

// SPEC-0007-R33: a commit finds no room, and a small write would still fit after it.
// The job is as it was all the same: it does not count as tried.
#[test]
fn a_commit_that_finds_no_room_is_no_try() -> TestResult {
    let (harness, volume) = without_lanes("full-commit")?;
    let note = job(&harness, "job.txt", Lane::Fast, GenerationId(0));
    enqueue(&harness, vec![note])?;
    let note = harness.row()?;
    let inner = &harness.scheduler.inner;
    let works = (Lane::Fast, JobKey::of(&note));
    inner.in_flight.lock().expect("jobs").insert(note.id, works);

    volume.refuse_after(0);
    let setting = ("theme".to_owned(), "dark".to_owned());
    let commit = WriteCommand::Settings(vec![setting]);
    let pending = harness.store.writer().submit(commit)?;
    assert!(wait_until(|| harness.store.writes_paused()));
    volume.make_room();
    harness.store.resume_writes()?;
    let mut commit = Some(InFlightCommit {
        pending,
        job: note.clone(),
        outcome: JobOutcome::Done {
            passages: 1,
            embedded: 0,
            cached: 0,
        },
        ocr: None,
        companions: Vec::new(),
        partial: false,
    });
    flush_commit(inner, Lane::Fast, &mut commit);
    assert_eq!(harness.row()?, note);
    let taken = inner.in_flight.lock().expect("jobs").len();
    assert_eq!(taken, 0, "a lane can take it again");
    harness.finish();
    Ok(())
}

// SPEC-0007-R33, SPEC-0006-R39: too little room for the build of a new generation
// holds back that build, and nothing else.
#[test]
fn a_low_disk_holds_back_only_the_build() -> TestResult {
    let (harness, volume) = on_a_volume("low-disk", SchedulerConfig::default())?;
    let write = |command| harness.store.writer().submit(command)?.wait();
    // The build goes on only while the other lane is idle.
    let gate = park_next(&harness, Reply::Done);
    let first = job(&harness, "first.txt", Lane::Fast, GenerationId(0));
    enqueue(&harness, vec![first])?;
    assert!(wait_until(|| ran(&harness, "first.txt")));
    let active = harness.store.ensure_text_generation(space_recipe("one"))?;
    let passage = PassageRecord {
        ordinal: 0,
        text: "text".into(),
        page: None,
        start: 0,
        end: 4,
        token_len: None,
        locator: None,
        heading_path: None,
    };
    // Without a file that needs its vectors, the build would end at once.
    commit_with(&harness, "old.txt", vec![passage])?;
    write(WriteCommand::BeginGeneration(space_recipe("two")))?;
    let building = harness.store.read()?.building_generations()?[0];
    let commit_vectors = || {
        write(WriteCommand::CommitEmbeddings {
            generation: building,
            entries: Vec::new(),
            jobs_done: Vec::new(),
        })
    };
    let events = harness.scheduler.subscribe();
    volume.free.store(GIB - 1, Ordering::SeqCst);
    let refused = commit_vectors();
    assert!(matches!(refused, Err(StoreError::InsufficientDisk { .. })));
    let low = [None, Some(PauseReason::DiskFull), None];
    assert!(wait_until(|| paused(&harness) == low), "the user sees why");
    gate.release();

    enqueue(
        &harness,
        vec![
            job(&harness, "old.txt", Lane::Semantic, building),
            job(&harness, "new.txt", Lane::Fast, GenerationId(0)),
            job(&harness, "new.txt", Lane::Semantic, active),
        ],
    )?;
    let pending = || {
        harness
            .counts()
            .map(|counts| counts.map(|lane| lane.pending))
    };
    let only_the_build = || pending().is_ok_and(|pending| pending == [0, 1, 0]);
    assert!(wait_until(only_the_build), "{:?}", pending()?);
    volume.free.store(GIB + 15 * MIB, Ordering::SeqCst);
    looks_again(&harness, &volume);
    assert!(!ran(&harness, "old.txt"), "the build waits");
    assert!(wait_until(|| paused(&harness) == low));

    volume.free.store(GIB + 16 * MIB, Ordering::SeqCst);
    harness.scheduler.wake();
    assert!(wait_until(|| ran(&harness, "old.txt")), "the build goes on");
    assert_eq!(paused(&harness), [None; 3]);
    harness.finish();
    let told: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            IndexerEvent::LanePaused { lane, reason } => Some((lane, Some(reason))),
            IndexerEvent::LaneResumed { lane } => Some((lane, None)),
            _ => None,
        })
        .filter(|(lane, _)| *lane == Lane::Semantic)
        .collect();
    let (waits, goes_on) = (Some(PauseReason::DiskFull), None);
    assert_eq!(told, [(Lane::Semantic, waits), (Lane::Semantic, goes_on)]);
    Ok(())
}
