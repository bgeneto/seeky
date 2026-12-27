//! Runs the integrity checks that `Engine::open` deferred, on one thread of
//! their own (SPEC-0007-R64, SPEC-0006-R61, ADR-0096).

use crate::indexing::Control;
use seeky_core::StoreComponent;
use seeky_store::{Store, StoreError};
use std::time::{Duration, Instant};

/// How long to wait before a page check that could not run is tried again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// What one attempt found out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Attempt {
    /// Nothing is left to do in this run.
    Finished,
    /// The pages are damaged.
    Damaged,
    /// The pages are still unchecked, for a reason that says nothing about them.
    TryAgain,
}

/// Start the checks. `sound` runs when the pages are known to be sound, before
/// the slower checks of the full-text and vector indexes; `damaged` runs instead
/// when they are not.
pub(crate) fn spawn(
    store: Store,
    control: Control,
    sound: impl Fn() + Send + 'static,
    damaged: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    #[cfg(test)]
    let hold = tests::take_hold();
    std::thread::Builder::new()
        .name("seeky-store-checks".to_owned())
        .spawn(move || {
            #[cfg(test)]
            tests::wait_for_release(hold.as_ref(), &control);
            let sound = || {
                if !control.is_stopping() {
                    sound();
                }
            };
            run(&control, RETRY_AFTER, || attempt(&store, &sound), damaged);
            // The full-text merge and the clean stamp wait for the checks.
            control.wake();
        })
}

fn run(
    control: &Control,
    retry_after: Duration,
    mut attempt: impl FnMut() -> Attempt,
    damaged: impl FnOnce(),
) {
    while !control.is_stopping() {
        match attempt() {
            Attempt::Finished => return,
            Attempt::Damaged => return damaged(),
            Attempt::TryAgain => {
                control.wait_for_page_check(Some(Instant::now() + retry_after));
            }
        }
    }
}

fn attempt(store: &Store, sound: &impl Fn()) -> Attempt {
    match store.run_deferred_checks(sound) {
        // A cancelled run ends here too: the application is closing.
        Ok(_) => Attempt::Finished,
        Err(error) if !store.page_check_pending() => {
            tracing::warn!(error = %error, "an index check or its repair failed; the next start tries again");
            Attempt::Finished
        }
        Err(StoreError::Corrupt {
            component: StoreComponent::Database,
        }) => Attempt::Damaged,
        Err(error) => {
            tracing::warn!(error = %error, "the page check could not run; indexing waits for it");
            Attempt::TryAgain
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, EngineConfig, EngineEvents, HealthIssueKind, IndexHealth, IndexProgress};
    use seeky_core::{PauseReason, SearchRequest};
    use seeky_store::{AnalyzerPolicy, AnalyzerRouting};
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};

    thread_local! {
        static HOLD: RefCell<Option<Receiver<()>>> = const { RefCell::new(None) };
    }

    /// Make the next engine opened on this thread wait for the returned sender
    /// before it checks anything.
    fn hold_next_checks() -> Sender<()> {
        let (release, held) = channel();
        HOLD.with(|slot| *slot.borrow_mut() = Some(held));
        release
    }

    pub(super) fn take_hold() -> Option<Receiver<()>> {
        HOLD.with(|slot| slot.borrow_mut().take())
    }

    pub(super) fn wait_for_release(hold: Option<&Receiver<()>>, control: &Control) {
        while let Some(hold) = hold
            && !control.is_stopping()
            && matches!(
                hold.recv_timeout(Duration::from_millis(5)),
                Err(RecvTimeoutError::Timeout)
            )
        {}
    }

    struct NoopEvents;
    impl EngineEvents for NoopEvents {
        fn index_progress(&self, _progress: &IndexProgress) {}
        fn index_health(&self, _health: &IndexHealth) {}
    }

    const PATIENCE: Duration = Duration::from_secs(30);

    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + PATIENCE;
        while !condition() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    struct Scratch(PathBuf);

    impl Scratch {
        /// A closed index of one document that looks like a kill ended it.
        fn killed(tag: &str) -> Self {
            Self::killed_after(tag, |_| {})
        }

        /// The same, after `more` changed the index.
        fn killed_after(tag: &str, more: impl FnOnce(&Engine)) -> Self {
            let directory =
                std::env::temp_dir().join(format!("seeky-checks-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            let scratch = Self(directory);
            std::fs::create_dir_all(scratch.corpus()).expect("scratch dir");
            scratch.write("note.txt", "the annual budget note");
            let engine = scratch.open();
            engine.index_path(&scratch.corpus()).expect("index");
            more(&engine);
            engine.shutdown().expect("shutdown");
            std::fs::remove_file(scratch.stamp()).expect("a clean stop leaves a stamp");
            scratch
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.corpus().join(name), text).expect("document");
        }

        fn open(&self) -> Engine {
            let config = EngineConfig {
                data_dir: self.0.join("data"),
                resource_dir: None,
            };
            Engine::open_lexical_for_test(config, Arc::new(NoopEvents)).expect("engine")
        }

        fn corpus(&self) -> PathBuf {
            self.0.join("corpus")
        }

        fn stamp(&self) -> PathBuf {
            self.0.join("data").join(".clean-shutdown")
        }

        /// Make the header claim one more free page than there is: the open and
        /// a search do not look at it, the page check does.
        fn damage(&self) {
            const FREE_PAGES: std::ops::Range<usize> = 36..40;
            let path = self.0.join("data").join("seeky.db");
            let mut bytes = std::fs::read(&path).expect("read");
            let count: [u8; 4] = bytes[FREE_PAGES].try_into().expect("four bytes");
            let wrong = u32::from_be_bytes(count) + 1;
            bytes[FREE_PAGES].copy_from_slice(&wrong.to_be_bytes());
            std::fs::write(&path, bytes).expect("write");
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn pauses(engine: &Engine) -> Vec<Option<PauseReason>> {
        engine
            .index_control()
            .status()
            .lanes
            .iter()
            .map(|lane| lane.paused)
            .collect()
    }

    fn finds(engine: &Engine, query: &str) -> bool {
        let request = SearchRequest {
            query: query.to_owned(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        };
        let response = engine.search(&request).expect("search");
        !response.hits.is_empty()
    }

    // SPEC-0007-R64: after a kill, search answers, a switch answers, and no job
    // or reconcile starts until the pages passed; then the index catches up.
    #[test]
    fn lanes_wait_for_the_page_check_after_a_kill() {
        let scratch = Scratch::killed("wait");
        scratch.write("added.txt", "the quarterly forecast");
        let release = hold_next_checks();
        let engine = scratch.open();

        assert_eq!(pauses(&engine), [Some(PauseReason::Verifying); 3]);
        assert!(finds(&engine, "budget"), "search does not wait");
        let log = scratch.0.join("data").join("seeky.db-wal");
        let written = std::fs::metadata(log).map_or(0, |file| file.len());
        assert_eq!(written, 0, "the open wrote to the database");
        engine.set_code_indexing(true).expect("a switch answers");
        assert_eq!(
            engine.index_control().status().lanes[0].pending,
            0,
            "the new file is not even noticed yet"
        );
        assert!(!finds(&engine, "forecast"));

        release.send(()).expect("the checks wait");
        let caught_up = engine.index_control().wait_for_reconcile(PATIENCE);
        assert_eq!(caught_up.map(|report| report.created), Some(1));
        assert!(wait_until(|| finds(&engine, "forecast")));
        assert_eq!(pauses(&engine), [None; 3]);
        assert!(wait_until(|| engine.store_checks_ended_for_test()));
        engine.shutdown().expect("shutdown");
        assert!(scratch.stamp().is_file(), "a checked index is stamped");
    }

    // SPEC-0007-R64, SPEC-0008-R6: a class that is switched off during the check
    // leaves the index, also when its folder is away and no reconcile sees it.
    #[test]
    fn a_class_switched_off_during_the_check_is_removed() {
        let source = |scratch: &Scratch| scratch.corpus().join("source.rs");
        let scratch = Scratch::killed_after("class", |engine| {
            let corpus = PathBuf::from(engine.list_roots().expect("roots").remove(0).path);
            std::fs::write(corpus.join("source.rs"), "fn quarterly() {}\n").expect("source");
            engine.set_code_indexing(true).expect("switch on");
            assert!(engine.wait_for_class_changes(PATIENCE));
            assert!(wait_until(|| finds(engine, "quarterly")));
        });
        assert!(source(&scratch).is_file());
        // Windows refuses for a moment while a virus scanner reads a new file.
        let away = scratch.0.join("away");
        assert!(wait_until(
            || std::fs::rename(scratch.corpus(), &away).is_ok()
        ));
        let release = hold_next_checks();
        let engine = scratch.open();
        engine.set_code_indexing(false).expect("a switch answers");
        let documents = || engine.status().expect("status").counts.documents;
        assert_eq!(documents(), 2, "nothing is removed yet");

        release.send(()).expect("the checks wait");
        assert!(engine.wait_for_class_changes(PATIENCE));
        assert_eq!(documents(), 1);
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0007-R64: an index left with another analyzer is changed back, but
    // only after its pages passed.
    #[test]
    fn a_changed_analyzer_waits_for_the_page_check() {
        let scratch = Scratch::killed_after("analyzer", |engine| {
            let corpus = PathBuf::from(engine.list_roots().expect("roots").remove(0).path);
            for name in ["renewal.txt", "notice.txt"] {
                let text = "The renewal of the agreement was signed by both parties, and \
                            the notice of the renewal was sent to the tenants in the morning.";
                std::fs::write(corpus.join(name), text).expect("document");
            }
            std::fs::remove_file(corpus.join("note.txt")).expect("removed");
            engine.index_path(&corpus).expect("index");
            let routing = engine
                .apply_analyzer_policy(AnalyzerPolicy::ByDocumentLanguage)
                .expect("routing");
            assert_ne!(routing, AnalyzerRouting::Uniform);
            assert!(finds(engine, "renewing"), "the English analyzer stems");
        });
        let release = hold_next_checks();
        let engine = scratch.open();
        let log = scratch.0.join("data").join("seeky.db-wal");
        let written = std::fs::metadata(log).map_or(0, |file| file.len());
        assert_eq!(written, 0, "the open wrote to the database");
        assert!(finds(&engine, "renewing"));

        release.send(()).expect("the checks wait");
        assert!(wait_until(|| !finds(&engine, "renewing")));
        assert!(finds(&engine, "renewal"));
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0007-R64, SPEC-0006-R71, R81: the writer leaves a repair undone while
    // the pages are unchecked. Nobody asks for it in a circle: it returns, and
    // runs after the check.
    #[test]
    fn a_repair_waits_for_the_page_check_and_does_not_spin() {
        let scratch = Scratch::killed("repairs");
        std::fs::remove_dir_all(scratch.0.join("data")).expect("the index of an engine");
        let data = scratch.0.join("data");
        let store = Store::open(
            seeky_store::StoreConfig::new(data.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(data)),
        )
        .expect("a store that no engine has repaired");
        store.shutdown().expect("shutdown");
        std::fs::remove_file(scratch.stamp()).expect("a clean stop leaves a stamp");

        let release = hold_next_checks();
        let engine = Arc::new(scratch.open());
        let asked = Arc::clone(&engine);
        let repair = std::thread::spawn(move || asked.repair_older_index_for_test().is_ok());
        assert!(wait_until(|| repair.is_finished()), "it asks in a circle");
        assert!(repair.join().expect("the repair"));
        assert!(!engine.wait_for_backfills_for_test(Duration::ZERO));

        release.send(()).expect("the checks wait");
        assert!(engine.wait_for_backfills_for_test(PATIENCE));
        let engine = Arc::into_inner(engine).expect("the repair has ended");
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0007-R64, ADR-0096 decision 5: damage ends indexing for the run, and
    // nobody waits for work that cannot happen.
    #[test]
    fn page_damage_stops_the_lanes_and_reports_an_issue() {
        let scratch = Scratch::killed("damage");
        scratch.damage();
        let release = hold_next_checks();
        let engine = scratch.open();
        let issues = || {
            let health = engine.status().expect("status").health;
            health
                .issues
                .iter()
                .map(|issue| issue.kind)
                .collect::<Vec<_>>()
        };
        assert!(issues().is_empty());
        std::thread::scope(|scope| {
            // Asked before the damage is known: it must come back as well.
            let waiting = scope.spawn(|| engine.index_path(&scratch.corpus()));
            release.send(()).expect("the checks wait");
            assert!(wait_until(
                || issues().contains(&HealthIssueKind::DatabaseDamaged)
            ));
            let _ = waiting.join().expect("the caller returned");
        });
        assert_eq!(pauses(&engine), [Some(PauseReason::WritesPaused); 3]);
        assert!(finds(&engine, "budget"), "sound pages still answer");

        scratch.write("late.txt", "a late arrival");
        assert!(engine.index_path(&scratch.corpus()).is_err());
        assert!(
            issues().contains(&HealthIssueKind::DatabaseDamaged),
            "a later run does not hide it"
        );
        engine.shutdown().expect("shutdown");
        assert!(!scratch.stamp().exists());
    }

    // SPEC-0007-R64: closing Seeky does not wait for the checks, and a check
    // that did not finish is owed to the next start.
    #[test]
    fn shutdown_cancels_the_store_checks() {
        let scratch = Scratch::killed("cancel");
        let _release = hold_next_checks();
        let engine = scratch.open();
        let started = Instant::now();
        engine.shutdown().expect("shutdown");
        let budget = crate::indexing::SchedulerConfig::default().shutdown_budget_ms;
        assert!(started.elapsed() < Duration::from_millis(budget));
        assert!(!scratch.stamp().exists());

        let engine = scratch.open();
        assert!(wait_until(|| engine.store_checks_ended_for_test()));
        assert_eq!(pauses(&engine), [None; 3]);
        engine.shutdown().expect("shutdown");
        assert!(scratch.stamp().is_file());
    }

    // ADR-0096 decision 5: an error that says nothing about the pages is not
    // damage; the check runs again.
    #[test]
    fn a_check_that_could_not_run_is_tried_again() {
        let control = Control::new();
        control.set_pages(crate::indexing::Pages::Unchecked);
        let mut attempts = vec![Attempt::Finished, Attempt::TryAgain, Attempt::TryAgain];
        let next = || attempts.pop().expect("no attempt after the last one");
        run(&control, Duration::from_millis(1), next, || {
            panic!("not damage")
        });
        assert!(attempts.is_empty());
        assert!(!control.pages_sound(), "only the signal releases the lanes");

        // A stop ends the wait for the next attempt.
        control.stop();
        run(&control, PATIENCE, || panic!("stopped"), || {});
    }
}
