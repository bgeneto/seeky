//! Idle lanes (SPEC-0007-R72, ADR-0102). The lanes of these tests sleep for ten
//! minutes, so only a wake-up or a deadline lets a test pass.

use super::*;
use crate::indexing::{LaneWakes, WakeCause, earliest};
use seeky_core::{GovernorMode, PauseReason};

const TEN_MINUTES: u64 = 600_000;

fn long_sleep() -> SchedulerConfig {
    SchedulerConfig {
        longest_sleep_ms: [TEN_MINUTES; 3],
        ..SchedulerConfig::default()
    }
}

/// A harness whose first job is done and whose lanes are asleep.
fn asleep(name: &str, config: SchedulerConfig) -> Result<Harness, Box<dyn std::error::Error>> {
    let harness = Harness::new(name, config, Vec::new(), Reply::Done, None, false)?;
    assert!(wait_until(|| harness.executor.calls() == 1), "first job");
    // On a busy computer a lane can also be quiet because it does not get its turn.
    let inner = &harness.scheduler.inner;
    let no_work = || [Lane::Fast, Lane::Semantic].map(|lane| lane_drained(inner, lane));
    assert!(
        wait_until(|| no_work() == [true; 2]),
        "the lanes find no work"
    );
    quiet(&harness);
    Ok(harness)
}

/// Wait until no lane woke up for a while.
fn quiet(harness: &Harness) {
    let mut last = (harness.scheduler.lane_wakes(), Instant::now());
    assert!(
        wait_until(|| {
            let now = harness.scheduler.lane_wakes();
            if now != last.0 {
                last = (now, Instant::now());
            }
            last.1.elapsed() > Duration::from_millis(200)
        }),
        "the lanes go to sleep"
    );
}

fn job(harness: &Harness, name: &str, lane: Lane) -> NewJob {
    NewJob {
        root_id: harness.root.clone(),
        rel_path: RelPath(name.into()),
        lane,
        trigger: JobTrigger::Watcher,
        priority: seeky_core::BAND_WATCHER,
        generation: GenerationId(0),
        enqueued_at_ms: harness.clock.now_ms(),
    }
}

fn enqueue(harness: &Harness, jobs: Vec<NewJob>) -> Result<(), Box<dyn std::error::Error>> {
    harness
        .store
        .writer()
        .submit(WriteCommand::EnqueueJobs(jobs))?
        .wait()?;
    Ok(())
}

fn nothing_missed(harness: &Harness) {
    let missed: u64 = harness
        .scheduler
        .lane_wakes()
        .iter()
        .map(|wakes| wakes.missed)
        .sum();
    assert_eq!(missed, 0, "every job was announced");
}

// SPEC-0007-R72: the counter is not consumed, so one lane cannot take the
// wake-up of another.
#[test]
fn a_wake_up_reaches_a_lane_that_was_busy() {
    let control = Control::new();
    let (idle, busy) = (control.heard(), control.heard());
    control.wake();
    let limit = Duration::from_secs(60);
    assert_eq!(control.wait_past(idle, limit), WakeCause::Announced);
    assert_eq!(control.wait_past(busy, limit), WakeCause::Announced);
}

#[test]
fn a_wake_up_between_the_look_and_the_sleep_is_kept() {
    let control = Control::new();
    let heard = control.heard();
    // The lane looks for work here and finds none.
    control.signal().commit(seeky_store::CommitStep::Committing);
    control.signal().commit(seeky_store::CommitStep::Visible);
    assert_eq!(
        control.wait_past(heard, Duration::from_secs(60)),
        WakeCause::Announced
    );
    assert_eq!(
        control.wait_past(control.heard(), Duration::from_millis(1)),
        WakeCause::Timed,
        "nothing new since then"
    );
}

proptest::proptest! {
    // SPEC-0007-R72: two lanes, and a writer that makes work visible in two
    // steps, in any order. A lane that sleeps although there is work always has
    // a wake-up still to come from a commit that is not finished.
    #[test]
    fn no_order_of_events_leaves_ready_work_asleep(
        steps in proptest::collection::vec(0_u8..8, 1..200)
    ) {
        let control = Control::new();
        let signal = control.signal();
        let mut work = [0_u32; 2];
        // Seen by a reader, but not announced yet.
        let mut committing = false;
        let mut visible = false;
        // What each lane knew before it looked, when the look found nothing.
        let mut empty_look: [Option<crate::indexing::Heard>; 2] = [None; 2];
        let mut heard = [control.heard(); 2];
        for step in steps {
            let lane = usize::from(step & 1);
            match step >> 1 {
                0 if !committing => {
                    signal.commit(seeky_store::CommitStep::Committing);
                    committing = true;
                }
                0 if !visible => {
                    work = [work[0] + 1, work[1] + 1];
                    visible = true;
                }
                0 => {
                    signal.commit(seeky_store::CommitStep::Visible);
                    (committing, visible) = (false, false);
                }
                1 => {
                    heard[lane] = control.heard();
                    empty_look[lane] = None;
                }
                2 if work[lane] > 0 => {
                    work[lane] -= 1;
                    empty_look[lane] = None;
                }
                2 => empty_look[lane] = Some(heard[lane]),
                _ => control.wake(),
            }
            for lane in 0..2 {
                if let Some(heard) = empty_look[lane]
                    && work[lane] > 0
                {
                    proptest::prop_assert!(
                        signal.moved(heard) || committing,
                        "lane {lane} would sleep"
                    );
                }
            }
        }
    }
}

#[test]
fn a_deadline_that_has_passed_does_not_count() {
    assert_eq!(earliest([], 0), None);
    assert_eq!(earliest([None, Some(0), Some(-7)], 0), None);
    assert_eq!(earliest([Some(900), None, Some(-7), Some(30)], 5), Some(30));
}

// The lane looked for work before this one was due, and asks for its next
// deadline after it.
#[test]
fn a_deadline_that_passes_during_the_look_is_due_now() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(earliest([Some(900), Some(-7)], 20), Some(1));
    let harness = asleep("idle-look", long_sleep())?;
    let failed = job(&harness, "failed.txt", Lane::Fast);
    // Stops the lanes, which would run it.
    let _ = harness.scheduler.shutdown(Duration::from_secs(8));
    enqueue(&harness, vec![failed])?;
    let snapshot = harness.store.read()?;
    let row = snapshot
        .job_row(&harness.root, "failed.txt", Lane::Fast, GenerationId(0))?
        .ok_or("row")?;
    drop(snapshot);
    harness
        .store
        .writer()
        .submit(WriteCommand::DeferJob {
            id: row.id,
            attempts: 1,
            not_before_ms: now_ms() - 10,
            reason: JobErrorKind::Io,
        })?
        .wait()?;
    let inner = &harness.scheduler.inner;
    // A look that began just now still covers the last few milliseconds.
    assert!(inner.control.heard().since_ms() >= 5);
    let next = |since_look_ms| {
        next_deadline(inner, Lane::Fast, Rest::Drained, since_look_ms).filter(|ms| *ms < WATCH_MS)
    };
    assert_eq!(next(0), None, "it was ready before the look");
    assert_eq!(next(60_000), Some(1), "it became ready during the look");
    harness.finish();
    Ok(())
}

// A wait that is shorter than the pace of the commits still ends in time.
#[test]
fn a_commit_does_not_stretch_a_short_wait() {
    let control = Control::new();
    // Several tries, because a busy computer can stop the thread for longer.
    let in_time = (0..20).any(|_| {
        let heard = control.heard();
        control.signal().commit(seeky_store::CommitStep::Committing);
        let cause = control.wait_past(heard, Duration::ZERO);
        assert_eq!(cause, WakeCause::Announced);
        heard.since_ms() < 45
    });
    assert!(in_time, "it does not wait for the pace of 50 ms");
}

#[test]
fn a_new_job_starts_without_a_poll() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-new-job", long_sleep())?;
    enqueue(&harness, vec![job(&harness, "new.txt", Lane::Fast)])?;
    assert!(wait_until(|| harness.executor.calls() == 2));
    nothing_missed(&harness);
    harness.finish();
    Ok(())
}

#[test]
fn semantic_work_starts_after_its_fast_job() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-semantic", long_sleep())?;
    enqueue(
        &harness,
        vec![
            job(&harness, "both.txt", Lane::Semantic),
            job(&harness, "both.txt", Lane::Fast),
        ],
    )?;
    assert!(wait_until(|| harness.executor.calls() == 3));
    nothing_missed(&harness);
    harness.finish();
    Ok(())
}

#[test]
fn a_retry_starts_when_it_is_due() -> Result<(), Box<dyn std::error::Error>> {
    let harness = Harness::new(
        "idle-retry",
        SchedulerConfig {
            backoff_base_ms: 1_000,
            ..long_sleep()
        },
        vec![Reply::Fail(JobErrorKind::Io)],
        Reply::Done,
        None,
        false,
    )?;
    assert!(wait_until(|| harness.executor.calls() == 1));
    let failed = Instant::now();
    assert!(wait_until(|| harness.executor.calls() == 2), "the retry");
    assert!(
        failed.elapsed() >= Duration::from_millis(500),
        "not before it is due"
    );
    nothing_missed(&harness);
    harness.finish();
    Ok(())
}

#[test]
fn resume_starts_the_lanes() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-resume", long_sleep())?;
    let governor = Arc::clone(&harness.scheduler.inner.governor);
    governor.set_mode(GovernorMode::Paused)?;
    enqueue(&harness, vec![job(&harness, "paused.txt", Lane::Fast)])?;
    quiet(&harness);
    assert_eq!(harness.executor.calls(), 1, "paused");
    governor.set_mode(GovernorMode::Default)?;
    assert!(wait_until(|| harness.executor.calls() == 2), "resumed");

    // The same for a pause of one lane: disk, battery, memory, or page check.
    governor.add_lane_pause_and_emit(Lane::Fast, PauseReason::DiskFull);
    enqueue(&harness, vec![job(&harness, "disk.txt", Lane::Fast)])?;
    quiet(&harness);
    assert_eq!(harness.executor.calls(), 2, "the disk is full");
    governor.clear_lane_pause_and_emit(Lane::Fast, PauseReason::DiskFull);
    assert!(wait_until(|| harness.executor.calls() == 3), "space again");
    nothing_missed(&harness);
    harness.finish();
    Ok(())
}

#[test]
fn the_end_of_a_speed_test_starts_the_lanes() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-speed-test", long_sleep())?;
    let (guard, _) = harness.scheduler.begin_benchmark(Duration::from_secs(5));
    enqueue(&harness, vec![job(&harness, "held.txt", Lane::Fast)])?;
    quiet(&harness);
    assert_eq!(harness.executor.calls(), 1, "held");
    drop(guard);
    assert!(wait_until(|| harness.executor.calls() == 2));
    nothing_missed(&harness);
    harness.finish();
    Ok(())
}

// The idle ticks look at `walking` and `query_active`, so the lane has to look
// again after both ended.
#[test]
fn the_end_of_a_search_or_a_walk_is_a_wake_up() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-walk", long_sleep())?;
    let inner = &harness.scheduler.inner;
    let walk = inner.reconcile.lock_run();
    let heard = inner.control.heard();
    assert!(inner.reconcile.walking());
    drop(walk);
    assert!(!inner.reconcile.walking());
    assert!(inner.control.signal().moved(heard));
    let search = harness.scheduler.query_guard();
    let heard = inner.control.heard();
    drop(search);
    assert!(inner.control.signal().moved(heard));
    harness.finish();
    Ok(())
}

// SPEC-0007 R59, R68, R72: the memory goes at its time, not at a poll.
#[test]
fn idle_memory_goes_without_a_poll() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-memory", long_sleep())?;
    let ticks = || harness.executor.idle_ticks.load(Ordering::SeqCst);
    *harness.executor.release_at.lock().expect("release") =
        Some((harness.clock.clone(), harness.clock.now_ms() + 400));
    let before = ticks();
    harness.scheduler.wake();
    assert!(wait_until(|| ticks() >= before + 2), "tick at the deadline");
    assert!(harness.scheduler.lane_wakes()[1].deadline >= 1);
    harness.finish();
    Ok(())
}

// A task that cannot run although it is due must not turn the lane into a busy
// loop.
#[test]
fn a_deadline_that_stays_due_does_not_spin() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-spin", long_sleep())?;
    *harness.executor.release_at.lock().expect("release") =
        Some((harness.clock.clone(), harness.clock.now_ms() + 50));
    // The deadline is in the past, and the executor never takes it.
    harness.clock.advance(100);
    harness.scheduler.wake();
    quiet(&harness);
    harness.finish();
    Ok(())
}

#[test]
fn an_exit_does_not_wait_for_a_deadline() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-exit", long_sleep())?;
    let started = Instant::now();
    let report = harness.scheduler.shutdown(Duration::from_secs(8));
    assert!(report.completed, "every thread ended, the disk thread too");
    assert!(started.elapsed() < Duration::from_secs(4));
    harness.finish();
    Ok(())
}

// Work without an announcement: a cancelled job that becomes ready again.
#[test]
fn the_safety_check_finds_unannounced_work() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep(
        "idle-safety",
        SchedulerConfig {
            longest_sleep_ms: [1_000; 3],
            ..SchedulerConfig::default()
        },
    )?;
    let hidden = job(&harness, "hidden.txt", Lane::Fast);
    let key = JobKey::of_new(&hidden);
    let control = &harness.scheduler.inner.control;
    control.cancel_keys([key.clone()]);
    enqueue(&harness, vec![hidden])?;
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(harness.executor.calls(), 1, "a cancelled job does not run");
    control.uncancel(&key);
    assert!(wait_until(|| harness.executor.calls() == 2), "found anyway");
    assert_eq!(harness.scheduler.lane_wakes()[0].missed, 1, "and reported");
    harness.finish();
    Ok(())
}

// SPEC-0007 R51, R54, R65, ADR-0095: each idle task says when it is due.
#[test]
fn every_idle_task_has_a_deadline() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-tasks", long_sleep())?;
    let inner = Arc::clone(&harness.scheduler.inner);
    // Stops the lanes, whose ticks would set the same times.
    let _ = harness.scheduler.shutdown(Duration::from_secs(8));
    let now_ms = harness.clock.now_ms();
    let config = inner.config;
    let set = |sweep: Option<i64>, vacuum, stamp, merge| {
        inner.cache_sweep.lock().expect("sweep").last_ms = sweep;
        inner.vacuum.lock().expect("vacuum").last_ms = vacuum;
        inner.stamp.lock().expect("stamp").last_ms = stamp;
        inner.merge.lock().expect("merge").last_ms = merge;
    };
    let next = || earliest(housekeeping_in_ms(&inner), 0);
    set(None, None, None, None);
    assert_eq!(next(), None, "a first run is due at once");
    set(Some(now_ms), None, None, None);
    assert_eq!(next(), Some(config.cache_sweep_interval_ms));
    inner.cache_sweep.lock().expect("sweep").unfinished = true;
    assert_eq!(next(), Some(SWEEP_PAUSE_MS), "the rest of a sweep");
    inner.cache_sweep.lock().expect("sweep").unfinished = false;
    set(None, Some(now_ms), None, None);
    assert_eq!(next(), Some(config.cache_sweep_interval_ms));
    inner.vacuum.lock().expect("vacuum").retry = true;
    assert_eq!(next(), Some(config.vacuum_interval_ms), "pages are left");
    set(None, None, Some(now_ms), None);
    assert_eq!(next(), Some(config.stamp_interval_ms));
    // The merge is in `idle_merge_runs_only_when_idle_and_stops_when_nothing_is_due`.
    harness.finish();
    Ok(())
}

// SPEC-0007 R5, R72: the power source is read when it can change something.
#[test]
fn the_power_source_is_watched_only_while_it_matters() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-power", long_sleep())?;
    let inner = &harness.scheduler.inner;
    // Stops the lanes, which would change what this test sets.
    let _ = harness.scheduler.shutdown(Duration::from_secs(8));
    assert!(!watches_power(inner), "nothing to index");
    inner
        .governor
        .add_lane_pause_and_emit(Lane::Semantic, PauseReason::BatteryPolicy);
    assert!(watches_power(inner), "power would end the pause");
    inner
        .governor
        .clear_lane_pause_and_emit(Lane::Semantic, PauseReason::BatteryPolicy);
    clear_drained(&harness.scheduler.inner, Lane::Semantic);
    assert!(watches_power(inner), "a semantic job can take long");
    // The memory is watched during a long job of the fast lane, too.
    let watched = || next_deadline(inner, Lane::Semantic, Rest::Held, 0) == Some(WATCH_MS);
    inner.drained.lock().expect("drained")[lane_slot(Lane::Semantic)] = true;
    assert!(!watched(), "both lanes are idle");
    clear_drained(inner, Lane::Fast);
    assert!(watched());
    harness.finish();
    Ok(())
}

// After standby the clock is far ahead. The first look runs what became due, and
// the safety check brings that look within 30 s if nothing else does.
#[test]
fn a_clock_jump_runs_what_became_due() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-jump", long_sleep())?;
    let stamped = || {
        harness
            .scheduler
            .inner
            .stamp
            .lock()
            .ok()
            .and_then(|state| state.last_ms)
    };
    assert!(wait_until(|| stamped().is_some()), "the first stamp");
    harness.clock.advance(8 * 3_600_000);
    harness.scheduler.wake();
    assert!(wait_until(|| stamped() == Some(harness.clock.now_ms())));
    harness.finish();
    Ok(())
}

// SPEC-0007-R72: with real sleeps an idle engine is quiet.
#[test]
fn an_idle_engine_sleeps() -> Result<(), Box<dyn std::error::Error>> {
    let harness = asleep("idle-quiet", long_sleep())?;
    let before = harness.scheduler.lane_wakes();
    std::thread::sleep(Duration::from_secs(2));
    let after = harness.scheduler.lane_wakes();
    let count = |wakes: LaneWakes| wakes.announced + wakes.deadline + wakes.safety;
    let woke: u64 = (0..3)
        .map(|lane| count(after[lane]) - count(before[lane]))
        .sum();
    assert!(woke <= 4, "{woke} wake-ups in two seconds");
    harness.finish();
    Ok(())
}
