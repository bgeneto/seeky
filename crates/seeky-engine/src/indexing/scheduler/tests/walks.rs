//! What a walk queues (SPEC-0007 §5.6, R75).

use super::changes::commit;
use super::scopes::{TestResult, answer, job, paused};
use super::*;
use crate::indexing::ReconcileScope;
use seeky_core::GovernorMode;

// SPEC-0007-R75: a walk asks again what the last jobs of a file could not read, for the
// same lane and index and with the same trigger. The text that comes needs vectors. What
// has an answer, a good one or not, is not asked again.
#[test]
fn a_walk_asks_again_only_what_a_job_could_not_read() -> TestResult {
    use JobErrorKind::{Busy, Corrupt, Inference, Io, Vanished};
    use JobTrigger::{BulkScan, ExtractorUpgrade, Watcher};
    let files = [
        "both.txt",
        "broken.txt",
        "scan.txt",
        "text.txt",
        "vector.txt",
    ];
    for by_hand in [false, true] {
        let harness = paused("unread-jobs", &files)?;
        let write = |command| harness.store.writer().submit(command)?.wait();
        let active = harness.store.ensure_text_generation(space_recipe("one"))?;
        write(WriteCommand::BeginGeneration(space_recipe("two")))?;
        let building = harness.store.read()?.building_generations()?[0];
        let fast = (Lane::Fast, GenerationId(0));
        let served = (Lane::Semantic, active);
        let next = (Lane::Semantic, building);

        for name in files {
            commit(&harness, name)?;
        }
        for (name, (lane, generation), trigger, reason) in [
            ("both.txt", fast, BulkScan, Vanished),
            ("both.txt", next, BulkScan, Busy),
            ("broken.txt", fast, Watcher, Corrupt),
            ("scan.txt", served, Watcher, Vanished),
            ("text.txt", fast, ExtractorUpgrade, Io),
            ("vector.txt", served, Watcher, Inference),
        ] {
            let job = job(&harness, name, lane, generation);
            write(WriteCommand::EnqueueJobs(vec![NewJob { trigger, ..job }]))?;
            let snapshot = harness.store.read()?;
            let row = snapshot.job_row(&harness.root, name, lane, generation)?;
            let id = row.expect("the job").id;
            let attempts = 5;
            let outcome = match reason {
                Vanished | Corrupt => JobOutcome::Skipped { reason },
                _ => JobOutcome::Failed { reason, attempts },
            };
            write(WriteCommand::FinishJob { id, outcome })?;
        }

        if by_hand {
            let handle = harness.scheduler.reindex(ReindexScope::All)?;
            harness.scheduler.cancel(&ReindexScope::All);
            assert_eq!(answer(handle).unchanged, 2, "the files with an answer");
        } else {
            let reconcile = harness.scheduler.inner.reconcile.clone();
            reconcile.run_locked(&ReconcileScope::All);
        }

        let snapshot = harness.store.read()?;
        let mut waiting = Vec::new();
        for name in files {
            for (lane, generation) in [fast, served, next] {
                let row = snapshot.job_row(&harness.root, name, lane, generation)?;
                if let Some(row) = row.filter(|row| row.state == JobState::Pending) {
                    let band = band_for_change(row.trigger, harness.clock.now_ms(), None, None);
                    assert_eq!((row.priority, row.attempts), (band, 0), "{name}");
                    waiting.push((name, (lane, generation), row.trigger));
                }
            }
        }
        let expected = [
            ("both.txt", fast, BulkScan),
            ("both.txt", served, BulkScan),
            ("both.txt", next, BulkScan),
            ("scan.txt", served, Watcher),
            ("text.txt", fast, ExtractorUpgrade),
            ("text.txt", served, ExtractorUpgrade),
        ];
        assert_eq!(waiting, expected, "by hand: {by_hand}");
        drop(snapshot);
        harness.finish();
    }
    Ok(())
}

// SPEC-0007 §5.6: the fast lane takes the files of a folder in the order of their paths,
// after a reindex by hand and after a reconcile.
#[test]
fn the_files_of_a_folder_reach_the_lane_in_the_order_of_their_paths() -> TestResult {
    let files = ["a.txt", "b/1.txt", "b/a/2.txt", "c.txt", "d/3.txt", "e.txt"];
    for by_hand in [false, true] {
        let harness = paused("lane-order", &[])?;
        for name in files {
            let path = harness._dir.join("corpus").join(name);
            std::fs::create_dir_all(path.parent().expect("parent"))?;
            std::fs::write(path, "a note")?;
        }
        let go = || {
            let governor = &harness.scheduler.inner.governor;
            governor.set_mode(GovernorMode::Default).expect("mode");
            harness.scheduler.wake();
        };

        if by_hand {
            let handle = harness.scheduler.reindex(ReindexScope::All)?;
            go();
            answer(handle);
        } else {
            let reconcile = harness.scheduler.inner.reconcile.clone();
            reconcile.run_locked(&ReconcileScope::All);
            go();
            let waiting = || harness.counts().map_or(1, |counts| counts[0].pending);
            assert!(wait_until(|| waiting() == 0), "the jobs end");
        }

        let ran = harness.executor.ran.lock().expect("ran").clone();
        // The harness has a job of its own from its start.
        let ran: Vec<&str> = ran
            .iter()
            .map(|job| job.rel_path.as_str())
            .filter(|name| *name != "job.txt")
            .collect();
        assert_eq!(ran, files, "by hand: {by_hand}");
        harness.finish();
    }
    Ok(())
}
