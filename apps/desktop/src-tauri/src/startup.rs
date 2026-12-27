//! The startup gate (ADR-0095) and the rebuild of a damaged index (ADR-0123,
//! SPEC-0014-R125 and R150).
//!
//! The gate and the order of the steps take the index as [`IndexOps`], so their
//! tests need no window and no index. Nothing here polls: a waiter sleeps on the
//! condition variable until the gate settles.

use crate::{diagnostics, logging, projections, tray};
use seeky_engine::{Engine, EngineError, RebuildFailure, StoreComponent, StoreError};
use serde::Serialize;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, State};

/// The reply of `rebuild_damaged_index` while the gate offers no rebuild.
const REBUILD_REFUSED: &str = "rebuild-refused";

/// Why the start failed, as `await_engine_ready` rejects with it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "code", rename_all = "kebab-case")]
pub(crate) enum StartupFailure {
    /// `folders` are those a rebuild keeps, `None` when they cannot be read.
    IndexDamaged {
        folders: Option<Vec<String>>,
    },
    Failed,
}

/// The startup gate's phase (ADR-0095).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum StartupPhase {
    /// Opening, or rebuilding, the index off the Tauri main thread.
    #[default]
    Starting,
    /// `Engine` is managed; every command state is available.
    Ready,
    /// The open failed; the frontend shows why.
    Failed(StartupFailure),
}

/// ADR-0095: the shell returns from `setup` before the engine is open, so the
/// window can paint. The frontend waits here before mounting the application.
#[derive(Clone, Default)]
pub(crate) struct StartupGate {
    phase: Arc<(Mutex<StartupPhase>, Condvar)>,
}

impl StartupGate {
    fn lock(&self) -> MutexGuard<'_, StartupPhase> {
        // The guard holds no half-written state, so a poisoned one is usable.
        self.phase.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Only a starting gate takes a new phase: a late event never moves a
    /// settled one.
    pub(crate) fn set(&self, phase: StartupPhase) {
        let mut current = self.lock();
        if *current == StartupPhase::Starting {
            *current = phase;
        }
        self.phase.1.notify_all();
    }

    /// Start again, which only a damaged index allows. One step under the lock:
    /// of two calls one gets the folders that the gate had, and every later
    /// waiter waits.
    fn restart_for_rebuild(&self) -> Option<Option<Vec<String>>> {
        let mut current = self.lock();
        let StartupPhase::Failed(StartupFailure::IndexDamaged { folders }) = &mut *current else {
            return None;
        };
        let folders = folders.take();
        *current = StartupPhase::Starting;
        Some(folders)
    }

    /// Block until the gate settles.
    fn wait(&self) -> Result<(), StartupFailure> {
        let mut current = self.lock();
        loop {
            match &*current {
                StartupPhase::Starting => {
                    current = self
                        .phase
                        .1
                        .wait(current)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                StartupPhase::Ready => return Ok(()),
                StartupPhase::Failed(failure) => return Err(failure.clone()),
            }
        }
    }
}

/// What the start and the rebuild do with the index.
pub(crate) trait IndexOps {
    type Opened;
    /// Open the engine as the start does.
    fn open(&self) -> anyhow::Result<Self::Opened>;
    /// The folders that a rebuild keeps (`Engine::damaged_index`).
    fn damaged_folders(&self) -> Result<Option<Vec<PathBuf>>, RebuildFailure>;
    /// `Engine::rebuild_damaged_index`.
    fn rebuild(&self, without_folders: bool) -> Result<(), RebuildFailure>;
    /// Everything that follows a successful open, before the gate is ready.
    fn publish(&self, opened: Self::Opened);
}

fn is_damage(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<EngineError>(),
        Some(EngineError::Storage(StoreError::Corrupt {
            component: StoreComponent::Database,
        }))
    )
}

/// `Engine::open` reports an `index.lock` that another process holds as
/// `WouldBlock` (SPEC-0007-R13).
fn is_held_lock(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<EngineError>(),
        Some(EngineError::Io(io)) if io.kind() == std::io::ErrorKind::WouldBlock
    )
}

/// The phase of a damaged index, with the folders as they are read now, or as
/// they were `known` while nobody can ask, for example because of a held lock.
fn damaged(ops: &impl IndexOps, known: Option<Vec<String>>) -> StartupPhase {
    let folders = ops.damaged_folders().map_or(known, |folders| {
        folders.map(|folders| {
            folders
                .iter()
                .map(|folder| folder.to_string_lossy().into_owned())
                .collect()
        })
    });
    StartupPhase::Failed(StartupFailure::IndexDamaged { folders })
}

fn ready<O: IndexOps>(gate: &StartupGate, ops: &O, opened: O::Opened) {
    ops.publish(opened);
    gate.set(StartupPhase::Ready);
}

/// Open the index and settle the starting gate. Returns whether it is ready.
pub(crate) fn start(gate: &StartupGate, ops: &impl IndexOps) -> bool {
    let settle = || match ops.open() {
        Ok(opened) => {
            ready(gate, ops, opened);
            true
        }
        Err(error) => {
            gate.set(if is_damage(&error) {
                damaged(ops, None)
            } else {
                StartupPhase::Failed(StartupFailure::Failed)
            });
            false
        }
    };
    // A panic must not leave the window waiting on a starting gate.
    panic::catch_unwind(AssertUnwindSafe(settle)).unwrap_or_else(|_| {
        gate.set(StartupPhase::Failed(StartupFailure::Failed));
        false
    })
}

/// SPEC-0014-R150: what `rebuild_damaged_index` does on its worker thread.
fn rebuild(
    gate: &StartupGate,
    ops: &impl IndexOps,
    without_folders: bool,
) -> Result<(), &'static str> {
    let Some(known) = gate.restart_for_rebuild() else {
        return Err(REBUILD_REFUSED);
    };
    // The button stays: the index is still damaged.
    let refuse = |failure: RebuildFailure| {
        gate.set(damaged(ops, known));
        Err(failure.code())
    };
    match ops.open() {
        // For example a read error that has passed: nothing is rebuilt.
        Ok(opened) => ready(gate, ops, opened),
        Err(error) if is_damage(&error) => {
            if let Err(failure) = ops.rebuild(without_folders) {
                return refuse(failure);
            }
            start(gate, ops);
        }
        Err(error) if is_held_lock(&error) => return refuse(RebuildFailure::IndexInUse),
        Err(_) => gate.set(StartupPhase::Failed(StartupFailure::Failed)),
    }
    Ok(())
}

/// The one way of this process to the index, at the start and after a rebuild.
#[derive(Clone)]
pub(crate) struct EngineStart {
    pub(crate) app: AppHandle,
    pub(crate) data_dir: PathBuf,
    pub(crate) app_started: Instant,
    pub(crate) started_hidden: bool,
}

impl IndexOps for EngineStart {
    type Opened = Engine;

    fn open(&self) -> anyhow::Result<Engine> {
        let step = Instant::now();
        crate::open_engine(&self.app, &self.data_dir)
            .inspect(|_| {
                tracing::info!(
                    target: "seeky::startup",
                    step = "setup.engine_open",
                    elapsed_ms = step.elapsed().as_millis() as u64,
                    since_run_ms = self.app_started.elapsed().as_millis() as u64,
                );
            })
            .inspect_err(|error| {
                tracing::error!(
                    target: "seeky::startup",
                    error = %error,
                    "engine open failed"
                );
                logging::flush(Duration::from_secs(2));
            })
    }

    fn damaged_folders(&self) -> Result<Option<Vec<PathBuf>>, RebuildFailure> {
        Engine::damaged_index(&crate::engine_config(&self.app, &self.data_dir))
    }

    fn rebuild(&self, without_folders: bool) -> Result<(), RebuildFailure> {
        let config = crate::engine_config(&self.app, &self.data_dir);
        Engine::rebuild_damaged_index(&config, without_folders)
    }

    /// Runs at most once in a process: a ready gate never starts again.
    fn publish(&self, engine: Engine) {
        let app = &self.app;
        // SPEC-0014 §4.8.2: the `provider-diagnostics` and `index-event`
        // channels. Additive to the frozen v1 `index-progress`/`index-health`
        // sink, which they neither replace nor duplicate.
        engine.set_provider_event_sink(Arc::new(projections::tauri_provider_sink(app.clone())));
        projections::spawn_index_event_forwarder(&engine, app.clone());
        // SPEC-0017-R7: what this run is on, off the setup thread.
        diagnostics::spawn_startup_record(engine.clone(), self.data_dir.clone());
        app.manage(engine.clone());
        // The tray exists before the engine; align its Pause/Resume label
        // with the governor the engine just loaded.
        tray::refresh_pause_label(app);
        tracing::info!(
            target: "seeky::startup",
            step = "setup.engine_ready",
            since_run_ms = self.app_started.elapsed().as_millis() as u64,
        );
        crate::spawn_post_show_activation(
            app.clone(),
            self.app_started,
            engine,
            self.started_hidden,
        );
    }
}

/// ADR-0095: resolve when the background engine open is ready.
#[tauri::command]
pub(crate) async fn await_engine_ready(gate: State<'_, StartupGate>) -> Result<(), StartupFailure> {
    let gate = gate.inner().clone();
    tauri::async_runtime::spawn_blocking(move || gate.wait())
        .await
        .unwrap_or(Err(StartupFailure::Failed))
}

/// SPEC-0014-R150: rebuild a damaged index and open it, in this process.
#[tauri::command]
pub(crate) async fn rebuild_damaged_index(
    gate: State<'_, StartupGate>,
    engine_start: State<'_, EngineStart>,
    without_folders: bool,
) -> Result<(), &'static str> {
    let (gate, ops) = (gate.inner().clone(), engine_start.inner().clone());
    let after = gate.clone();
    tauri::async_runtime::spawn_blocking(move || rebuild(&gate, &ops, without_folders))
        .await
        .unwrap_or_else(|_| {
            // The worker panicked: no waiter may stay on a starting gate.
            after.set(StartupPhase::Failed(StartupFailure::Failed));
            Err(RebuildFailure::RebuildFailed.code())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::io::ErrorKind;

    type Folders = Result<Option<Vec<PathBuf>>, RebuildFailure>;

    /// An index that answers from a script and records what is asked of it.
    struct FakeIndex {
        gate: StartupGate,
        opens: RefCell<VecDeque<anyhow::Result<()>>>,
        folders: RefCell<Folders>,
        rebuilds: RefCell<VecDeque<Result<(), RebuildFailure>>>,
        during_open: Cell<Option<Box<dyn FnOnce()>>>,
        calls: RefCell<Vec<&'static str>>,
    }

    impl FakeIndex {
        fn new(gate: &StartupGate) -> Self {
            Self {
                gate: gate.clone(),
                opens: RefCell::default(),
                folders: RefCell::new(Ok(Some(vec![PathBuf::from("notes")]))),
                rebuilds: RefCell::default(),
                during_open: Cell::default(),
                calls: RefCell::default(),
            }
        }

        fn opens(self, opens: impl IntoIterator<Item = anyhow::Result<()>>) -> Self {
            self.opens.borrow_mut().extend(opens);
            self
        }

        fn rebuilds(self, rebuilds: impl IntoIterator<Item = Result<(), RebuildFailure>>) -> Self {
            self.rebuilds.borrow_mut().extend(rebuilds);
            self
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.borrow().clone()
        }
    }

    impl IndexOps for FakeIndex {
        type Opened = ();

        fn open(&self) -> anyhow::Result<()> {
            self.calls.borrow_mut().push("open");
            if let Some(during) = self.during_open.take() {
                during();
            }
            self.opens.borrow_mut().pop_front().expect("an open")
        }

        fn damaged_folders(&self) -> Folders {
            self.calls.borrow_mut().push("folders");
            self.folders.borrow().clone()
        }

        fn rebuild(&self, without_folders: bool) -> Result<(), RebuildFailure> {
            self.calls.borrow_mut().push(if without_folders {
                "rebuild without folders"
            } else {
                "rebuild"
            });
            self.rebuilds.borrow_mut().pop_front().expect("a rebuild")
        }

        fn publish(&self, (): ()) {
            // No window may mount before the engine is managed.
            assert_eq!(*self.gate.lock(), StartupPhase::Starting);
            self.calls.borrow_mut().push("publish");
        }
    }

    /// An open error as the shell gets it.
    fn open_error(error: EngineError) -> anyhow::Error {
        anyhow::Error::new(error).context("open seeky engine")
    }

    fn corrupt(component: StoreComponent) -> anyhow::Error {
        open_error(EngineError::Storage(StoreError::Corrupt { component }))
    }

    fn damage() -> anyhow::Error {
        corrupt(StoreComponent::Database)
    }

    fn io(kind: ErrorKind) -> anyhow::Error {
        open_error(EngineError::Io(kind.into()))
    }

    fn newer_index() -> anyhow::Error {
        open_error(EngineError::Storage(StoreError::SchemaTooNew {
            found: 99,
            supported: 1,
        }))
    }

    fn damaged_with(folders: &[&str]) -> StartupFailure {
        StartupFailure::IndexDamaged {
            folders: Some(folders.iter().map(ToString::to_string).collect()),
        }
    }

    /// A gate that a start on a damaged index has left.
    fn damaged_gate() -> StartupGate {
        let gate = StartupGate::default();
        gate.set(StartupPhase::Failed(damaged_with(&["old"])));
        gate
    }

    /// What a waiter gets from a gate that has to be settled by now. A gate
    /// that was left starting fails the test and does not hang it.
    fn settled(gate: &StartupGate) -> Result<(), StartupFailure> {
        assert_ne!(*gate.lock(), StartupPhase::Starting);
        gate.wait()
    }

    /// ADR-0095: the gate resolves for a waiter that starts before or after
    /// the engine thread settles, and a failure is visible to the frontend.
    #[test]
    fn startup_gate_reports_ready_and_failure() {
        let gate = StartupGate::default();
        let waiter = gate.clone();
        let handle = std::thread::spawn(move || waiter.wait());
        gate.set(StartupPhase::Ready);
        assert!(handle.join().expect("waiter thread").is_ok());
        // A late event cannot move a terminal gate.
        gate.set(StartupPhase::Failed(StartupFailure::Failed));
        assert!(gate.wait().is_ok());

        let failed = StartupGate::default();
        failed.set(StartupPhase::Failed(StartupFailure::Failed));
        assert!(failed.wait().is_err());
    }

    // SPEC-0014-R150
    #[test]
    fn startup_gate_names_a_damaged_index() {
        let cases = [
            (
                Ok(Some(vec![PathBuf::from("notes"), PathBuf::from("mail")])),
                serde_json::json!({"code": "index-damaged", "folders": ["notes", "mail"]}),
            ),
            (
                Ok(None),
                serde_json::json!({"code": "index-damaged", "folders": null}),
            ),
            (
                Err(RebuildFailure::RebuildFailed),
                serde_json::json!({"code": "index-damaged", "folders": null}),
            ),
        ];
        for (folders, expected) in cases {
            let gate = StartupGate::default();
            let index = FakeIndex::new(&gate).opens([Err(damage())]);
            *index.folders.borrow_mut() = folders;
            assert!(!start(&gate, &index));
            let failure = settled(&gate).expect_err("a failed start");
            assert_eq!(serde_json::to_value(failure).expect("json"), expected);
        }

        let others = [
            newer_index(),
            corrupt(StoreComponent::Index),
            open_error(EngineError::Storage(StoreError::DiskFull)),
            io(ErrorKind::WouldBlock),
            io(ErrorKind::PermissionDenied),
            anyhow::anyhow!("database is corrupt"),
        ];
        for error in others {
            let gate = StartupGate::default();
            let index = FakeIndex::new(&gate).opens([Err(error)]);
            assert!(!start(&gate, &index));
            let failure = settled(&gate).expect_err("a failed start");
            assert_eq!(
                serde_json::to_value(failure).expect("json"),
                serde_json::json!({"code": "failed"})
            );
            assert_eq!(index.calls(), ["open"]);
        }

        let gate = StartupGate::default();
        let index = FakeIndex::new(&gate).opens([Ok(())]);
        assert!(start(&gate, &index));
        assert_eq!(settled(&gate), Ok(()));
        assert_eq!(index.calls(), ["open", "publish"]);
    }

    // ADR-0095: a panic on the start thread must not leave the window waiting.
    #[test]
    fn a_panic_while_opening_settles_the_gate() {
        let gate = StartupGate::default();
        let index = FakeIndex::new(&gate);
        index
            .during_open
            .set(Some(Box::new(|| panic!("the open panics"))));
        assert!(!start(&gate, &index));
        assert_eq!(settled(&gate), Err(StartupFailure::Failed));
    }

    // SPEC-0014-R150
    #[test]
    fn startup_gate_starts_again_only_for_a_rebuild() {
        for settled in [
            StartupPhase::Starting,
            StartupPhase::Ready,
            StartupPhase::Failed(StartupFailure::Failed),
        ] {
            let gate = StartupGate::default();
            gate.set(settled.clone());
            assert_eq!(gate.restart_for_rebuild(), None, "{settled:?}");
            assert_eq!(*gate.lock(), settled);
        }

        let gate = damaged_gate();
        gate.set(StartupPhase::Ready);
        assert_eq!(settled(&gate), Err(damaged_with(&["old"])));
        assert_eq!(gate.restart_for_rebuild(), Some(Some(vec!["old".into()])));
        assert_eq!(*gate.lock(), StartupPhase::Starting);
        assert_eq!(gate.restart_for_rebuild(), None);
        gate.set(StartupPhase::Ready);
        assert_eq!(settled(&gate), Ok(()));
    }

    // SPEC-0014-R150
    #[test]
    fn a_second_rebuild_call_is_refused() {
        let gate = damaged_gate();
        let index = FakeIndex::new(&gate).opens([Ok(())]);
        let second = gate.clone();
        index.during_open.set(Some(Box::new(move || {
            let untouched = FakeIndex::new(&second);
            assert_eq!(rebuild(&second, &untouched, true), Err("rebuild-refused"));
            assert!(untouched.calls().is_empty());
        })));
        assert_eq!(rebuild(&gate, &index, false), Ok(()));
        assert_eq!(index.calls(), ["open", "publish"]);
    }

    // SPEC-0014-R150
    #[test]
    fn a_refused_rebuild_can_be_tried_again() {
        let gate = damaged_gate();
        let index = FakeIndex::new(&gate)
            .opens([Err(damage()), Err(damage()), Ok(())])
            .rebuilds([Err(RebuildFailure::DiskFull), Ok(())]);
        assert_eq!(rebuild(&gate, &index, false), Err("disk-full"));
        // The folders are those of now, not those of the start.
        assert_eq!(settled(&gate), Err(damaged_with(&["notes"])));
        assert_eq!(rebuild(&gate, &index, false), Ok(()));
        assert_eq!(settled(&gate), Ok(()));
        assert_eq!(
            index.calls(),
            [
                "open", "rebuild", "folders", "open", "rebuild", "open", "publish"
            ]
        );
    }

    // SPEC-0014-R150
    #[test]
    fn a_window_that_reloads_waits_for_the_rebuild() {
        let gate = damaged_gate();
        let index = FakeIndex::new(&gate)
            .opens([Err(damage()), Ok(())])
            .rebuilds([Ok(())]);
        let (reload, waiter) = (gate.clone(), Arc::new(Mutex::new(None)));
        let spawned = Arc::clone(&waiter);
        index.during_open.set(Some(Box::new(move || {
            // Were the gate not starting, the waiter would get the old failure.
            assert_eq!(*reload.lock(), StartupPhase::Starting);
            *spawned.lock().expect("waiter") = Some(std::thread::spawn(move || reload.wait()));
        })));
        assert_eq!(rebuild(&gate, &index, false), Ok(()));
        assert_eq!(settled(&gate), Ok(()));
        let waiter = waiter.lock().expect("waiter").take().expect("spawned");
        assert_eq!(waiter.join().expect("waiter thread"), Ok(()));
    }

    // SPEC-0014-R150
    #[test]
    fn an_index_that_opens_after_all_is_not_rebuilt() {
        let gate = damaged_gate();
        let index = FakeIndex::new(&gate).opens([Ok(())]);
        assert_eq!(rebuild(&gate, &index, true), Ok(()));
        assert_eq!(settled(&gate), Ok(()));
        assert_eq!(index.calls(), ["open", "publish"]);
    }

    // SPEC-0014-R150
    #[test]
    fn the_rebuild_command_is_refused_unless_the_index_is_damaged() {
        for phase in [
            StartupPhase::Starting,
            StartupPhase::Ready,
            StartupPhase::Failed(StartupFailure::Failed),
        ] {
            let gate = StartupGate::default();
            gate.set(phase.clone());
            let index = FakeIndex::new(&gate);
            assert_eq!(rebuild(&gate, &index, true), Err("rebuild-refused"));
            assert!(index.calls().is_empty(), "{phase:?}");
            assert_eq!(*gate.lock(), phase);
        }
    }

    // SPEC-0014-R150
    #[test]
    fn every_failure_of_a_rebuild_has_its_code() {
        for (failure, code) in [
            (RebuildFailure::IndexInUse, "index-in-use"),
            (RebuildFailure::DiskFull, "disk-full"),
            (RebuildFailure::FoldersUnreadable, "folders-unreadable"),
            (RebuildFailure::RebuildFailed, "rebuild-failed"),
        ] {
            let gate = damaged_gate();
            let index = FakeIndex::new(&gate)
                .opens([Err(damage())])
                .rebuilds([Err(failure)]);
            assert_eq!(rebuild(&gate, &index, true), Err(code));
            assert_eq!(settled(&gate), Err(damaged_with(&["notes"])));
            assert_eq!(
                index.calls(),
                ["open", "rebuild without folders", "folders"]
            );
        }

        // A held lock at the first open: nothing is rebuilt, and the folders
        // stay those that were read before.
        let gate = damaged_gate();
        let index = FakeIndex::new(&gate).opens([Err(io(ErrorKind::WouldBlock))]);
        *index.folders.borrow_mut() = Err(RebuildFailure::IndexInUse);
        assert_eq!(rebuild(&gate, &index, false), Err("index-in-use"));
        assert_eq!(settled(&gate), Err(damaged_with(&["old"])));
        assert_eq!(index.calls(), ["open", "folders"]);

        // Any other failure of the first open is the failure of the start.
        let gate = damaged_gate();
        let index = FakeIndex::new(&gate).opens([Err(newer_index())]);
        assert_eq!(rebuild(&gate, &index, false), Ok(()));
        assert_eq!(settled(&gate), Err(StartupFailure::Failed));
        assert_eq!(index.calls(), ["open"]);

        // After a rebuild the gate has the reason of the last open.
        for (last, expected) in [
            (damage(), damaged_with(&["notes"])),
            (newer_index(), StartupFailure::Failed),
            (io(ErrorKind::WouldBlock), StartupFailure::Failed),
        ] {
            let gate = damaged_gate();
            let index = FakeIndex::new(&gate)
                .opens([Err(damage()), Err(last)])
                .rebuilds([Ok(())]);
            assert_eq!(rebuild(&gate, &index, false), Ok(()));
            assert_eq!(settled(&gate), Err(expected));
        }
    }
}
