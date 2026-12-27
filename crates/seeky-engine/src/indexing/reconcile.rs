//! Startup reconcile: a bounded parallel stat walk, whole-second signature
//! comparison, identity-backed rename recognition, and a cancellable,
//! resumable run (SPEC-0007 §5.6, R27-R30, R37).
//!
//! The walk never opens a user file, never holds a store lock across I/O, and
//! commits its differences through the single writer, so a search issued while
//! it runs returns the last committed results (SPEC-0007-R18, R27).
//!
//! OS change journals (USN, FSEvents) are gated accelerators: this build has no
//! journal source, [`JournalMode`] has only `Off`, and every run is the stat
//! walk (SPEC-0007-R29). The screen that justifies keeping it is committed in
//! `docs/benchmarks/results/2026-11-29-reconcile/`.

use super::governor::Governor;
use super::removal::{check_in_reach, remove_files};
use super::scheduler::queue_jobs;
use super::{Clock, EventBus, FileKey, IndexerError, Pages};
use crate::exclusions::RootExclusions;
use seeky_core::{
    BAND_RECONCILE, EntityKind, FileId, FileSignature, GenerationId, GovernorMode, IndexerEvent,
    JobErrorKind, JobState, JobTrigger, Lane, NewJob, ReconcileFile, ReconcileReport,
    ReconcileState, RelPath, Root, RootId,
};
use seeky_store::{ReadSnapshot, Store, StoreError, WriteCommand};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Which roots one reconcile run covers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReconcileScope {
    /// Every registered root.
    All,
    /// One root, when a watcher resumes.
    Root(RootId),
}

/// One scope covering a queued request and a new one: the same root stays
/// that root, anything else widens to every root.
fn merge_scope(queued: Option<ReconcileScope>, next: ReconcileScope) -> ReconcileScope {
    match (queued, next) {
        (None, next) => next,
        (Some(ReconcileScope::Root(a)), ReconcileScope::Root(b)) if a == b => {
            ReconcileScope::Root(a)
        }
        _ => ReconcileScope::All,
    }
}

/// `indexing.reconcile.journal` (SPEC-0007 §4.7, R29).
///
/// Only `Off` exists: an accelerator needs an accepted ADR with a benchmark
/// report, so this build has no journal code path.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum JournalMode {
    /// The parallel stat walk; the only mode this build compiles.
    #[default]
    Off,
}

/// Reconcile knobs (SPEC-0007 §4.7).
#[derive(Clone, Copy, Debug)]
pub struct ReconcileConfig {
    /// `indexing.reconcile.parallelism`: `max(2, min(8, physical_cores / 2))`.
    pub parallelism: usize,
    /// `indexing.reconcile.journal`.
    pub journal: JournalMode,
    /// `indexing.reconcile.full_walk_every_hours`; the journal screen still runs
    /// a periodic full walk, so the value is recorded even while off.
    pub full_walk_every_hours: u64,
    /// Difference batch committed through one writer transaction.
    pub batch_size: usize,
}

impl Default for ReconcileConfig {
    fn default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(std::num::NonZero::get)
            .unwrap_or(2);
        Self {
            parallelism: (cores / 2).clamp(2, 8),
            journal: JournalMode::Off,
            full_walk_every_hours: 168,
            batch_size: 256,
        }
    }
}

/// The files one rename pass paired, the files still to create, and the jobs
/// to arm again for the paired ones.
type RenameOutcome<'a> = (HashSet<FileId>, Vec<&'a ObservedFile>, Vec<NewJob>);

/// One file the walk observed.
#[derive(Clone, Debug)]
pub(super) struct ObservedFile {
    pub(super) path: String,
    pub(super) rel_path: String,
    pub(super) signature: FileSignature,
    pub(super) file_key: Option<FileKey>,
}

/// What one root's walk produced.
#[derive(Default)]
pub(super) struct WalkResult {
    pub(super) files: Vec<ObservedFile>,
    /// Folders that could not be read, or not to the end.
    pub(super) unreadable: HashSet<PathBuf>,
    scanned: u64,
}

impl WalkResult {
    /// The stored files that the walk did not find.
    ///
    /// Nothing is known about what is below a folder that could not be read, so
    /// those files are not missing: a folder out of reach is degraded, never
    /// emptied (SPEC-0007-R73).
    pub(super) fn missing<'a>(&self, stored: &'a [ReconcileFile]) -> Vec<&'a ReconcileFile> {
        let seen: HashSet<&str> = self.files.iter().map(|file| file.path.as_str()).collect();
        stored
            .iter()
            .filter(|file| !seen.contains(file.path.as_str()))
            .filter(|file| {
                !Path::new(&file.path)
                    .ancestors()
                    .any(|folder| self.unreadable.contains(folder))
            })
            .collect()
    }
}

#[derive(Default)]
struct QueueState {
    dirs: VecDeque<PathBuf>,
    active: usize,
}

#[derive(Default)]
struct RunState {
    running: bool,
    deferred: bool,
    /// The store's pages are unchecked: a run over every root is owed
    /// (SPEC-0007-R64).
    held: bool,
    /// A request made while a run was active (SPEC-0007-R63).
    queued: Option<ReconcileScope>,
    /// Whether a `spawn` thread owns the run and will take `queued`.
    thread_active: bool,
    cancel: Option<Arc<AtomicBool>>,
    last: Option<ReconcileReport>,
    failed: Option<JobErrorKind>,
    /// Test hook: cancel after this many committed difference batches
    /// (SPEC-0007-R30's interruption shape).
    cancel_after_batches: Option<u64>,
}

/// A test-only gate inside the walk, so a search can be issued while the
/// workers are paused between directories. Production runs with `after == 0`.
#[derive(Default)]
struct PauseGate {
    after: AtomicU64,
    seen: AtomicU64,
    state: Mutex<GateState>,
    cv: Condvar,
}

#[derive(Default)]
struct GateState {
    paused: bool,
    /// Set once the gate has paused (and then been released); a later tick must
    /// not pause again until the gate is reset.
    done: bool,
}

impl PauseGate {
    fn tick(&self, count: u64) {
        let after = self.after.load(Ordering::Relaxed);
        if after == 0 {
            return;
        }
        let seen = self.seen.fetch_add(count, Ordering::Relaxed) + count;
        if seen < after {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.done || state.paused {
            return;
        }
        state.done = true;
        state.paused = true;
        self.cv.notify_all();
        while state.paused {
            let waited = match self.cv.wait_timeout(state, Duration::from_millis(50)) {
                Ok(waited) => waited,
                Err(poisoned) => poisoned.into_inner(),
            };
            state = waited.0;
        }
    }

    fn wait_until_paused(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        loop {
            if state.paused {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            let waited = match self.cv.wait_timeout(state, Duration::from_millis(50)) {
                Ok(waited) => waited,
                Err(poisoned) => poisoned.into_inner(),
            };
            state = waited.0;
        }
    }

    fn is_paused(&self) -> bool {
        self.state.lock().map(|state| state.paused).unwrap_or(false)
    }

    fn release(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.paused = false;
        }
        self.cv.notify_all();
    }

    fn reset(&self, after: Option<u64>) {
        self.after.store(after.unwrap_or(0), Ordering::Relaxed);
        self.seen.store(0, Ordering::Relaxed);
        if let Ok(mut state) = self.state.lock() {
            state.paused = false;
            state.done = false;
        }
        self.cv.notify_all();
    }
}

/// Owns the reconcile state and serializes runs against the bulk walk.
pub(crate) struct ReconcileCoordinator {
    store: Store,
    governor: Arc<Governor>,
    events: Arc<EventBus>,
    clock: Arc<dyn Clock>,
    config: ReconcileConfig,
    /// Shared with the scheduler so a settings change applies to the next walk.
    code_indexing: Arc<AtomicBool>,
    /// Live `index.image_ocr` flag (ADR-0078).
    image_ocr: AtomicBool,
    run_lock: Mutex<()>,
    /// Whether a [`RunGuard`] holds `run_lock`. Trying the lock instead would
    /// make two readers see a walk in each other.
    held: AtomicBool,
    state: Mutex<RunState>,
    done: Condvar,
    scanned: AtomicU64,
    pause: PauseGate,
    /// Roots whose walk completed in this process (SPEC-0017-R13).
    walked: Mutex<HashSet<String>>,
    /// Runs finished in this process; the cache sweep runs after each one
    /// (SPEC-0007-R51, ADR-0065 decision 3).
    finished_runs: AtomicU64,
    /// The build's extraction recipes for the per-root upgrade sweep
    /// (SPEC-0007-R62, ADR-0091); unset, the sweep is off.
    recipes: std::sync::OnceLock<Arc<dyn seeky_core::ExtractionService>>,
}

impl ReconcileCoordinator {
    pub(crate) fn new(
        store: Store,
        governor: Arc<Governor>,
        events: Arc<EventBus>,
        clock: Arc<dyn Clock>,
        config: ReconcileConfig,
        code_indexing: Arc<AtomicBool>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            governor,
            events,
            clock,
            config,
            code_indexing,
            image_ocr: AtomicBool::new(false),
            run_lock: Mutex::new(()),
            held: AtomicBool::new(false),
            state: Mutex::new(RunState::default()),
            done: Condvar::new(),
            scanned: AtomicU64::new(0),
            pause: PauseGate::default(),
            walked: Mutex::new(HashSet::new()),
            finished_runs: AtomicU64::new(0),
            recipes: std::sync::OnceLock::new(),
        })
    }

    /// Give the coordinator the build's recipe source so each successful root
    /// reconcile runs the upgrade sweep (SPEC-0007-R62). The first call wins.
    pub(crate) fn set_recipe_source(&self, source: Arc<dyn seeky_core::ExtractionService>) {
        let _ = self.recipes.set(source);
    }

    /// Update the live `index.image_ocr` setting (ADR-0078).
    pub(crate) fn set_image_ocr(&self, enabled: bool) {
        self.image_ocr.store(enabled, Ordering::Release);
    }

    /// Runs finished in this process.
    pub(crate) fn finished_runs(&self) -> u64 {
        self.finished_runs.load(Ordering::Acquire)
    }

    /// Record that a walk of `root_id` completed (SPEC-0017-R13).
    pub(crate) fn mark_walked(&self, root_id: &str) {
        if let Ok(mut walked) = self.walked.lock() {
            walked.insert(root_id.to_string());
        }
    }

    /// Whether a walk of `root_id` completed in this process.
    pub(crate) fn walked(&self, root_id: &str) -> bool {
        self.walked
            .lock()
            .map(|walked| walked.contains(root_id))
            .unwrap_or(false)
    }

    /// Whether a walk runs now: a reconcile, or a reindex holding the run
    /// lock.
    pub(crate) fn walking(&self) -> bool {
        let running = self
            .state
            .lock()
            .map(|state| state.running)
            .unwrap_or(false);
        running || self.held.load(Ordering::SeqCst)
    }

    /// The status snapshot's reconcile view (SPEC-0007-R14).
    pub(crate) fn state(&self) -> ReconcileState {
        let Ok(state) = self.state.lock() else {
            return ReconcileState::Idle;
        };
        if state.running {
            ReconcileState::Walking {
                scanned: self.scanned.load(Ordering::Relaxed),
            }
        } else if let Some(reason) = state.failed {
            ReconcileState::Failed { reason }
        } else {
            ReconcileState::Idle
        }
    }

    /// Start a run on a background thread.
    ///
    /// `running` is set before the thread starts, so `wait_for_idle` cannot
    /// observe the pre-run gap. A paused governor defers the run to resume
    /// (SPEC-0007 §5.6).
    ///
    /// A request made while a run is active is queued, merged with any other
    /// queued request, and run by the same thread right after the active run
    /// (SPEC-0007-R63): a rescan or a degraded-watcher reconcile must not be
    /// dropped because another walk happened to be running.
    ///
    /// While the store's pages are unchecked or the disk is full nothing starts: a
    /// run over every root follows (SPEC-0007 R33, R64).
    pub(crate) fn spawn(self: &Arc<Self>, scope: ReconcileScope) {
        self.start(scope, false);
    }

    /// Whether a full disk holds the runs back. A run over every root follows
    /// (SPEC-0007-R33).
    pub(super) fn no_room(&self) -> bool {
        super::room::no_room(&self.store, &self.governor)
    }

    /// Hold every run back until the store's pages are checked. A caller that
    /// waits for the startup run waits for the check as well.
    pub(crate) fn hold_for_page_check(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.held = true;
        }
    }

    /// The pages are sound: run over every root.
    pub(crate) fn page_check_passed(self: &Arc<Self>) {
        self.start(ReconcileScope::All, true);
    }

    /// The pages are damaged, or the engine stops first: no run follows the
    /// check, so nobody waits for one.
    pub(crate) fn drop_owed_run(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.held = false;
        }
        self.done.notify_all();
    }

    fn start(self: &Arc<Self>, scope: ReconcileScope, check_passed: bool) {
        let scope = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if check_passed {
                state.held = false;
                self.done.notify_all();
            } else if state.held {
                return;
            }
            let control = self.governor.control();
            if control.pages() == Pages::Damaged || control.is_stopping() || self.no_room() {
                return;
            }
            // This run takes the place of one that waited for the end of a pause.
            let scope = if std::mem::take(&mut state.deferred) {
                ReconcileScope::All
            } else {
                scope
            };
            if state.running {
                state.queued = Some(merge_scope(state.queued.take(), scope));
                return;
            }
            if self.governor.status().mode == GovernorMode::Paused {
                state.deferred = true;
                return;
            }
            let scope = merge_scope(state.queued.take(), scope);
            state.running = true;
            state.thread_active = true;
            state.cancel = Some(Arc::new(AtomicBool::new(false)));
            state.failed = None;
            self.scanned.store(0, Ordering::SeqCst);
            scope
        };
        let coordinator = Arc::clone(self);
        if std::thread::Builder::new()
            .name("seeky-reconcile".to_string())
            .spawn(move || {
                let mut scope = scope;
                loop {
                    coordinator.governor.place_this_thread();
                    Arc::clone(&coordinator).run_locked(&scope);
                    match coordinator.claim_queued() {
                        Some(next) => scope = next,
                        None => break,
                    }
                }
            })
            .is_err()
        {
            if let Ok(mut state) = self.state.lock() {
                state.thread_active = false;
            }
            self.finish(ReconcileReport::default());
        }
    }

    /// The queued scope `finish` handed off to this thread, or `None` when the
    /// thread is done (it then stops owning the coordinator).
    fn claim_queued(&self) -> Option<ReconcileScope> {
        let Ok(mut state) = self.state.lock() else {
            return None;
        };
        if state.running
            && let Some(next) = state.queued.take()
        {
            return Some(next);
        }
        state.thread_active = false;
        None
    }

    /// Run one reconcile synchronously.
    ///
    /// It waits for any active run and then walks, so tests and the v1
    /// `MissingOnly` scope observe a completed run.
    pub(crate) fn run_blocking(&self, scope: &ReconcileScope) -> ReconcileReport {
        self.governor.control().wait_for_page_check(None);
        if !self.governor.control().pages_sound() {
            return ReconcileReport::default();
        }
        let _guard = self.lock_run();
        if self.governor.status().mode == GovernorMode::Paused {
            if let Ok(mut state) = self.state.lock() {
                state.deferred = true;
            }
            return ReconcileReport::default();
        }
        self.begin(scope);
        self.execute(scope)
    }

    /// Wait for the current run, or the next one that starts, to finish.
    pub(crate) fn wait_for_idle(&self, timeout: Duration) -> Option<ReconcileReport> {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock().ok()?;
        while state.running || state.held {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let waited = self.done.wait_timeout(state, deadline - now).ok()?;
            state = waited.0;
        }
        state.last
    }

    /// Cancel the active run at its next batch boundary (SPEC-0007-R30).
    pub(crate) fn cancel(&self) {
        if let Ok(state) = self.state.lock()
            && let Some(cancel) = &state.cancel
        {
            cancel.store(true, Ordering::SeqCst);
        }
        // A paused walk must be able to observe the cancellation.
        self.pause.release();
    }

    /// Resume a run deferred by a paused governor.
    pub(crate) fn resume_deferred(self: &Arc<Self>) {
        let deferred = self.state.lock().is_ok_and(|state| state.deferred);
        if deferred && self.governor.status().mode != GovernorMode::Paused {
            self.spawn(ReconcileScope::All);
        }
    }

    /// Set the interruption point for the R30 resumption test.
    pub(crate) fn set_cancel_after_batches(&self, batches: Option<u64>) {
        if let Ok(mut state) = self.state.lock() {
            state.cancel_after_batches = batches;
        }
    }

    /// Test hook: pause the walk after `after` scanned entries.
    pub(crate) fn set_pause_after_scanned(&self, after: Option<u64>) {
        self.pause.reset(after);
    }

    /// Test hook: wait until the walk reached the pause.
    pub(crate) fn wait_until_paused(&self, timeout: Duration) -> bool {
        self.pause.wait_until_paused(timeout)
    }
    /// Test hook: whether the walk is paused.
    pub(crate) fn is_paused(&self) -> bool {
        self.pause.is_paused()
    }

    /// Test hook: release a paused walk.
    pub(crate) fn release_pause(&self) {
        self.pause.release();
    }

    /// Serialize a bulk walk with a reconcile run (one discovery pass at a
    /// time, so a v1 `index_path` racing the startup walk cannot double-walk).
    pub(crate) fn lock_run(&self) -> RunGuard<'_> {
        let walk = self.run_lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.held.store(true, Ordering::SeqCst);
        RunGuard {
            _walk: walk,
            coordinator: self,
        }
    }

    // The scheduler owns the `Arc`; this is the thread body.
    pub(crate) fn run_locked(self: Arc<Self>, scope: &ReconcileScope) {
        let _guard = self.lock_run();
        self.execute(scope);
    }

    fn begin(&self, scope: &ReconcileScope) {
        self.pause.release();
        if let Ok(mut state) = self.state.lock() {
            state.running = true;
            state.deferred &= *scope != ReconcileScope::All;
            state.cancel = Some(Arc::new(AtomicBool::new(false)));
            state.failed = None;
        }
        self.scanned.store(0, Ordering::SeqCst);
    }

    fn cancel_token(&self) -> Arc<AtomicBool> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.cancel.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)))
    }

    fn cancel_after(&self) -> Option<u64> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.cancel_after_batches)
    }

    fn execute(&self, scope: &ReconcileScope) -> ReconcileReport {
        let started = Instant::now();
        let cancel = self.cancel_token();
        let cancel_after = self.cancel_after();
        let mut report = ReconcileReport::default();
        let roots = self.roots_for(scope);
        let generation = self.active_generation();
        let mut batches = 0_u64;
        'roots: for root in roots {
            if cancel.load(Ordering::SeqCst) {
                report.cancelled = true;
                break;
            }
            report.roots += 1;
            let exclusions = self.governor.control().exclusions.root(&root.id);
            if exclusions.blocked() {
                // Without its exclusions the walk would take in what the user
                // left out, and remove nothing it should (SPEC-0007-R70).
                report.failed = Some(JobErrorKind::Busy);
                report.degraded = true;
                continue;
            }
            let Ok(walk) = self.walk(&root, &exclusions, &cancel) else {
                report.failed = Some(JobErrorKind::Io);
                report.degraded = true;
                continue;
            };
            self.scanned.fetch_add(walk.scanned, Ordering::Relaxed);
            if cancel.load(Ordering::SeqCst) {
                report.cancelled = true;
                break 'roots;
            }
            report.scanned += walk.scanned;
            if !walk.unreadable.is_empty() {
                report.degraded = true;
                report.unreadable += u64::try_from(walk.unreadable.len()).unwrap_or(u64::MAX);
            }
            let stored = {
                let Ok(snapshot) = self.store.read() else {
                    report.failed = Some(JobErrorKind::Store);
                    report.degraded = true;
                    continue;
                };
                match snapshot.reconcile_files(&root.id) {
                    Ok(files) => files,
                    Err(_) => {
                        report.failed = Some(JobErrorKind::Store);
                        report.degraded = true;
                        continue;
                    }
                }
            };
            let applied = self.apply_root(
                &root,
                &stored,
                &walk,
                generation,
                &cancel,
                cancel_after,
                &mut batches,
                &mut report,
            );
            if let Err(error) = &applied {
                report.failed = Some(match error {
                    IndexerError::Io(_) => JobErrorKind::Io,
                    _ => JobErrorKind::Store,
                });
                report.degraded = true;
                if self.no_room() {
                    // The other roots would not find any either.
                    break;
                }
            }
            if cancel.load(Ordering::SeqCst) {
                report.cancelled = true;
                break 'roots;
            }
            if applied.is_ok() {
                self.mark_walked(&root.id);
                // SPEC-0007-R62: only an available, fully reconciled root is
                // swept; an offline root keeps its old table until it returns.
                if self
                    .sweep_stale_extractions(&root, generation, &cancel, &mut report)
                    .is_err()
                {
                    report.failed = Some(JobErrorKind::Store);
                    report.degraded = true;
                }
                if cancel.load(Ordering::SeqCst) {
                    report.cancelled = true;
                    break 'roots;
                }
            }
        }
        report.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.finish(report);
        report
    }

    /// Walk one root. The reconcile and a manual reindex see a folder in the
    /// same way (SPEC-0007 §5.6).
    ///
    /// # Errors
    ///
    /// The folder is out of reach. Nothing is known about its files then, so its
    /// entries stay (SPEC-0007-R73).
    pub(super) fn walk(
        &self,
        root: &Root,
        exclusions: &RootExclusions,
        cancel: &AtomicBool,
    ) -> std::io::Result<WalkResult> {
        let span = tracing::info_span!("index.scan", files = tracing::field::Empty);
        let _entered = span.enter();
        let rules = WalkRules {
            root: Path::new(&root.path),
            exclusions,
            code_indexing: self.code_indexing.load(Ordering::Acquire),
            image_ocr: self.image_ocr.load(Ordering::Acquire),
        };
        let place = || self.governor.place_this_thread();
        let walk = walk_root(&rules, self.config.parallelism, cancel, &self.pause, &place)?;
        span.record("files", walk.files.len());
        if !walk.unreadable.is_empty() {
            tracing::warn!(
                folders = walk.unreadable.len(),
                "folders that cannot be read keep their entries"
            );
        }
        Ok(walk)
    }

    /// Note how the walk of a manual reindex ended: it is the last scan of
    /// [`Self::state`] like any other.
    pub(super) fn note_reindex(&self, failed: Option<JobErrorKind>) {
        if let Ok(mut state) = self.state.lock() {
            state.failed = failed;
        }
    }

    /// The per-root extractor upgrade sweep (SPEC-0007-R62, ADR-0091).
    ///
    /// Compares the root's stored recipe table with the build's. Equal tables
    /// cost one row read and no job. Otherwise every stale row of the root is
    /// enqueued with `ExtractorUpgrade` in batches, and only then is the root's
    /// table stored, so an interrupted sweep runs again at the next reconcile;
    /// its pending rows coalesce without change.
    fn sweep_stale_extractions(
        &self,
        root: &Root,
        generation: Option<GenerationId>,
        cancel: &AtomicBool,
        report: &mut ReconcileReport,
    ) -> Result<(), IndexerError> {
        let Some(source) = self.recipes.get() else {
            return Ok(());
        };
        let families = recipe_families(source.as_ref());
        // Canonical JSON `{name: [with_text, without_text]}`. It is only
        // compared as text, so an older or newer build sees another table,
        // sweeps once, and finds what is stale for it.
        let table: std::collections::BTreeMap<&str, [u32; 2]> = families
            .iter()
            .map(|family| {
                let versions = family.current;
                (family.name, [versions.with_text, versions.without_text])
            })
            .collect();
        let table = serde_json::to_string(&table).unwrap_or_default();
        let stale = {
            let snapshot = self.store.read()?;
            if snapshot.root_extract_recipes(&root.id)?.as_deref() == Some(table.as_str()) {
                return Ok(());
            }
            let selectors: Vec<seeky_store::StaleSelector<'_>> = families
                .iter()
                .map(|family| seeky_store::StaleSelector {
                    label: family.format.label(),
                    extensions: &family.extensions,
                    other_extensions: &family.other_extensions,
                    current: family.current,
                })
                .collect();
            snapshot.stale_extractions(&root.id, &selectors, usize::MAX)?
        };
        let now = self.clock.now_ms();
        let mut jobs: Vec<NewJob> = Vec::with_capacity(stale.len() * 2);
        for (_, rel_path) in &stale {
            jobs.extend(jobs_for(
                &root.id,
                &RelPath(rel_path.clone()),
                JobTrigger::ExtractorUpgrade,
                seeky_core::BAND_OCR_BACKFILL,
                generation,
                now,
            ));
        }
        for batch in jobs.chunks(self.config.batch_size.max(1)) {
            if cancel.load(Ordering::SeqCst) {
                return Ok(());
            }
            let control = self.governor.control();
            queue_jobs(&self.store, control, batch.to_vec(), None)?;
            report.enqueued += u64::try_from(batch.len()).unwrap_or(u64::MAX);
            std::thread::yield_now();
        }
        self.store
            .writer()
            .submit(WriteCommand::RecordRootExtractRecipes {
                root_id: root.id.clone(),
                recipes: table,
            })?
            .wait()?;
        tracing::info!(
            files = stale.len(),
            jobs = jobs.len(),
            "index.extractor_upgrade.sweep"
        );
        Ok(())
    }

    fn roots_for(&self, scope: &ReconcileScope) -> Vec<Root> {
        let Ok(snapshot) = self.store.read() else {
            return Vec::new();
        };
        match scope {
            ReconcileScope::All => snapshot.list_roots().unwrap_or_default(),
            ReconcileScope::Root(id) => snapshot.get_root(id).ok().flatten().into_iter().collect(),
        }
    }

    fn active_generation(&self) -> Option<GenerationId> {
        active_text(&self.store.read().ok()?)
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_root(
        &self,
        root: &Root,
        stored: &[ReconcileFile],
        walk: &WalkResult,
        generation: Option<GenerationId>,
        cancel: &AtomicBool,
        cancel_after: Option<u64>,
        batches: &mut u64,
        report: &mut ReconcileReport,
    ) -> Result<(), IndexerError> {
        let now = self.clock.now_ms();
        let mut stored_by_path: HashMap<&str, &ReconcileFile> =
            HashMap::with_capacity(stored.len());
        for file in stored {
            stored_by_path.insert(file.path.as_str(), file);
        }
        let mut created: Vec<&ObservedFile> = Vec::new();
        let mut modified: Vec<&ObservedFile> = Vec::new();
        let mut unread = unread_jobs(&self.store.read()?, &root.id, now)?;
        let mut again: Vec<NewJob> = Vec::new();
        for file in &walk.files {
            match stored_by_path.get(file.path.as_str()) {
                Some(committed) if signature_matches(committed, file) => {
                    report.unchanged += 1;
                    again.extend(unread.remove(&file.rel_path).unwrap_or_default());
                }
                Some(_) => modified.push(file),
                None => created.push(file),
            }
        }

        let missing = walk.missing(stored);
        let (paired, still_created, after_rename) =
            self.apply_renames(&root.id, &missing, created, generation, now, report)?;
        created = still_created;
        let missing: Vec<String> = missing
            .into_iter()
            .filter(|file| !paired.contains(&file.file_id))
            .map(|file| file.rel_path.clone())
            .collect();
        // Before the new jobs: a folder can have taken the name of a file, and
        // the removal of a path reaches what is below it.
        let removed = remove_files(
            &self.store,
            self.governor.control(),
            root,
            &missing,
            &walk.files,
            || !cancel.load(Ordering::SeqCst),
        )?;
        report.removed += u64::try_from(removed).unwrap_or(u64::MAX);
        report.created += u64::try_from(created.len()).unwrap_or(u64::MAX);
        report.modified += u64::try_from(modified.len()).unwrap_or(u64::MAX);

        let mut jobs: Vec<NewJob> = Vec::new();
        for file in created.into_iter().chain(modified) {
            jobs.extend(jobs_for(
                &root.id,
                &RelPath(file.rel_path.clone()),
                JobTrigger::Reconcile,
                BAND_RECONCILE,
                generation,
                now,
            ));
        }
        jobs.extend(after_rename);
        jobs.extend(again);

        for batch in jobs.chunks(self.config.batch_size.max(1)) {
            if cancel.load(Ordering::SeqCst) {
                report.cancelled = true;
                return Ok(());
            }
            let control = self.governor.control();
            queue_jobs(&self.store, control, batch.to_vec(), None)?;
            report.enqueued += u64::try_from(batch.len()).unwrap_or(u64::MAX);
            *batches += 1;
            maybe_abort_after_batch(*batches);
            if cancel_after.is_some_and(|limit| *batches >= limit) {
                cancel.store(true, Ordering::SeqCst);
                report.cancelled = true;
                return Ok(());
            }
            std::thread::yield_now();
        }
        Ok(())
    }

    /// Recognize renames by the persisted OS identity. Only a file with an
    /// unchanged signature is paired: its rename is a path update, and the
    /// jobs of the old path that still wait are armed at the new one
    /// (SPEC-0007-R23, R28). A changed file is removed and created.
    fn apply_renames<'a>(
        &self,
        root_id: &str,
        missing: &[&ReconcileFile],
        created: Vec<&'a ObservedFile>,
        generation: Option<GenerationId>,
        now: i64,
        report: &mut ReconcileReport,
    ) -> Result<RenameOutcome<'a>, IndexerError> {
        let mut by_key: HashMap<&str, Vec<&ReconcileFile>> = HashMap::new();
        for file in missing {
            if let Some(key) = file.file_key.as_deref() {
                by_key.entry(key).or_default().push(file);
            }
        }
        for files in by_key.values_mut() {
            files.sort_by_key(|file| file.file_id.0);
        }
        let mut paired: HashSet<FileId> = HashSet::new();
        let mut still_created = Vec::new();
        let mut waiting = Vec::new();
        for file in created {
            let Some(key) = file.file_key.map(FileKey::to_hex) else {
                still_created.push(file);
                continue;
            };
            let Some(candidates) = by_key.get_mut(key.as_str()) else {
                still_created.push(file);
                continue;
            };
            let Some(position) = candidates.iter().position(|candidate| {
                !paired.contains(&candidate.file_id) && signature_matches(candidate, file)
            }) else {
                still_created.push(file);
                continue;
            };
            if std::fs::symlink_metadata(&file.path).is_err() {
                // Renamed again, or deleted, since the walk saw it. The watcher
                // follows it.
                continue;
            }
            let old = candidates.remove(position);
            // Read before the rename takes the ended jobs away from the old
            // path.
            let jobs = jobs_for(
                root_id,
                &RelPath(file.rel_path.clone()),
                JobTrigger::Reconcile,
                BAND_RECONCILE,
                generation,
                now,
            );
            let to_arm = jobs_to_arm_again(&self.store.read()?, (root_id, &old.rel_path), jobs)?;
            let renamed = self
                .store
                .writer()
                .submit(WriteCommand::RenameFile {
                    id: old.file_id,
                    rel_path: file.rel_path.clone(),
                    path: file.path.clone(),
                })?
                .wait();
            match renamed {
                Ok(_) => {}
                Err(StoreError::NotFound(EntityKind::File)) => {
                    // The watcher removed the old name first.
                    still_created.push(file);
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
            paired.insert(old.file_id);
            waiting.extend(to_arm);
            report.renamed += 1;
        }
        Ok((paired, still_created, waiting))
    }

    fn finish(&self, report: ReconcileReport) {
        self.pause.release();
        self.finished_runs.fetch_add(1, Ordering::AcqRel);
        let paused = self.governor.status().mode == GovernorMode::Paused;
        let stopping = self.governor.control().is_stopping();
        if let Ok(mut state) = self.state.lock() {
            state.failed = report.failed;
            state.last = Some(report);
            if stopping || self.no_room() {
                state.queued = None;
            }
            // Hand a queued request to the spawn thread without a gap, so
            // `wait_for_idle` waits for it too. A paused governor defers it.
            if state.queued.is_some() && state.thread_active && !paused {
                state.cancel = Some(Arc::new(AtomicBool::new(false)));
                state.failed = None;
                self.scanned.store(0, Ordering::SeqCst);
            } else {
                if state.queued.is_some() && paused {
                    state.queued = None;
                    state.deferred = true;
                }
                state.running = false;
                state.cancel = None;
            }
        }
        self.done.notify_all();
        self.governor.control().wake();
        self.events.emit(IndexerEvent::ReconcileFinished {
            scanned: report.scanned,
            enqueued: report.enqueued,
            duration_ms: report.duration_ms,
        });
    }
}

/// Holds the one walk that may run. Its end is a wake-up: the cache sweep, the
/// vacuum, the full-text merge, and the clean stamp wait for it (SPEC-0007-R72).
pub(crate) struct RunGuard<'a> {
    _walk: MutexGuard<'a, ()>,
    coordinator: &'a ReconcileCoordinator,
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.coordinator.held.store(false, Ordering::SeqCst);
        self.coordinator.governor.control().wake();
    }
}

/// The jobs one difference needs: the fast lane always, and the active text
/// generation's semantic lane when one is live (SPEC-0007 §5.2-§5.3) and the
/// file gets vectors (SPEC-0007-R17).
pub(super) fn jobs_for(
    root_id: &str,
    rel_path: &RelPath,
    trigger: JobTrigger,
    band: i32,
    generation: Option<GenerationId>,
    now_ms: i64,
) -> Vec<NewJob> {
    let mut jobs = vec![NewJob {
        root_id: root_id.to_string(),
        rel_path: rel_path.clone(),
        lane: Lane::Fast,
        trigger,
        priority: band,
        generation: GenerationId(0),
        enqueued_at_ms: now_ms,
    }];
    if let Some(generation) =
        generation.filter(|_| !super::ingress::is_data_path(rel_path.as_str()))
    {
        jobs.push(NewJob {
            root_id: root_id.to_string(),
            rel_path: rel_path.clone(),
            lane: Lane::Semantic,
            trigger,
            priority: band,
            generation,
            enqueued_at_ms: now_ms,
        });
    }
    jobs
}

/// Of the jobs for the new path of a renamed file, those to arm: the job of the
/// old path still waits, or it ended only because the file had already left
/// that path. Any other ended job moved with the file, and arming it again
/// would run it again (SPEC-0007-R52). A data file never had a semantic job, so
/// one that is now of another kind gets it (SPEC-0007-R17).
pub(super) fn jobs_to_arm_again(
    snapshot: &ReadSnapshot,
    (old_root, old_rel_path): (&str, &str),
    jobs: Vec<NewJob>,
) -> seeky_store::Result<Vec<NewJob>> {
    let mut again = Vec::with_capacity(jobs.len());
    for job in jobs {
        let old = snapshot.job_row(old_root, old_rel_path, job.lane, job.generation)?;
        let never_had_one =
            job.lane == Lane::Semantic && super::ingress::is_data_path(old_rel_path);
        if never_had_one
            || old.is_some_and(|old| {
                old.state == JobState::Pending || old.last_error == Some(JobErrorKind::Vanished)
            })
        {
            again.push(job);
        }
    }
    Ok(again)
}

/// The text generation that answers queries, once it has a vector space.
pub(super) fn active_text(snapshot: &ReadSnapshot) -> Option<GenerationId> {
    let text = snapshot.text()?;
    text.space_key.as_ref()?;
    Some(text.generation)
}

/// Jobs by the path of their file.
pub(super) type JobsByPath = HashMap<String, Vec<NewJob>>;

/// What a walk asks again of the files that it finds as they were. The last job
/// could not reach the file, its disk, or the database, and nothing about the
/// file changes when that is over (SPEC-0007-R75).
pub(super) fn unread_jobs(
    snapshot: &ReadSnapshot,
    root_id: &str,
    now_ms: i64,
) -> Result<JobsByPath, StoreError> {
    let active = active_text(snapshot);
    let mut by_path = JobsByPath::new();
    for job in snapshot.unread_jobs(root_id)? {
        let (path, trigger) = (&job.rel_path, job.trigger);
        // The trigger stays: it says whether the pages of a scan may be old
        // (SPEC-0009-R33).
        let band = seeky_core::band_for_change(trigger, now_ms, None, None);
        let jobs = by_path.entry(path.0.clone()).or_default();
        if job.lane == Lane::Fast {
            jobs.extend(jobs_for(root_id, path, trigger, band, active, now_ms));
        } else {
            jobs.push(NewJob {
                root_id: root_id.to_string(),
                rel_path: path.clone(),
                lane: job.lane,
                trigger,
                priority: band,
                generation: job.generation,
                enqueued_at_ms: now_ms,
            });
        }
    }
    Ok(by_path)
}

/// One semantic-lane job for a path, with no fast job (SPEC-0009-R14).
///
/// R14's re-enqueue adds no scheduler rule: the row is the semantic half of
/// [`jobs_for`] with the caller's trigger (`OcrBackfill` for OCR candidates,
/// `CapabilityReady` for model-failure retries), so an existing enqueue path
/// carries it and no file is re-extracted.
#[must_use]
pub(super) fn semantic_job_for(
    root_id: &str,
    rel_path: &RelPath,
    trigger: JobTrigger,
    band: i32,
    generation: GenerationId,
    now_ms: i64,
) -> NewJob {
    NewJob {
        root_id: root_id.to_string(),
        rel_path: rel_path.clone(),
        lane: Lane::Semantic,
        trigger,
        priority: band,
        generation,
        enqueued_at_ms: now_ms,
    }
}

/// The files that share their recipe versions: a format, or the extensions of a
/// format that have versions of their own.
struct RecipeFamily {
    /// The name in the root's stored table.
    name: &'static str,
    format: seeky_core::DocumentFormat,
    extensions: Vec<&'static str>,
    /// The format's extensions that are in another family.
    other_extensions: Vec<&'static str>,
    current: seeky_core::RecipeVersions,
}

/// The families of the formats that `source` can extract. TIFF is a family of
/// its own among the images, also while the numbers are equal (SPEC-0008-R38).
fn recipe_families(source: &dyn seeky_core::ExtractionService) -> Vec<RecipeFamily> {
    let image = seeky_core::DocumentFormat::Image;
    let mut families = Vec::new();
    for format in seeky_core::DocumentFormat::ALL {
        let (tiff, rest): (Vec<&str>, Vec<&str>) = seeky_core::SUPPORTED_EXTENSIONS
            .iter()
            .filter(|entry| entry.format == format)
            .map(|entry| entry.extension)
            .partition(|extension| {
                format == image && seeky_core::TIFF_EXTENSIONS.contains(extension)
            });
        if let Some(current) = source.recipe_versions(format, "") {
            families.push(RecipeFamily {
                name: format.label(),
                format,
                extensions: rest.clone(),
                other_extensions: tiff.clone(),
                current,
            });
        }
        if let Some(&extension) = tiff.first()
            && let Some(current) = source.recipe_versions(format, extension)
        {
            families.push(RecipeFamily {
                name: "tiff",
                format,
                extensions: tiff,
                other_extensions: rest,
                current,
            });
        }
    }
    families
}

/// The reconcile skip rule: size and whole-second mtime, plus identity when
/// both sides have one (SPEC-0007-R27).
fn signature_matches(committed: &ReconcileFile, observed: &ObservedFile) -> bool {
    let committed_signature = FileSignature {
        size: committed.size,
        modified_ns: committed.modified_ns,
    };
    if !committed_signature.same_whole_second(&observed.signature) {
        return false;
    }
    match (committed.file_key.as_deref(), observed.file_key) {
        (Some(persisted), Some(now)) => persisted == now.to_hex(),
        _ => true,
    }
}

/// A test-only process abort after a committed reconcile batch, mirroring the
/// store's crash-test fail points (SPEC-0007 §6.1, R37).
fn maybe_abort_after_batch(batch: u64) {
    let asked = seeky_core::development_variable("SEEKY_RECONCILE_ABORT_AFTER_BATCH");
    if asked.is_some_and(|asked| asked == *batch.to_string()) {
        std::process::abort();
    }
}

/// What a walk takes in below one root.
struct WalkRules<'a> {
    root: &'a Path,
    exclusions: &'a RootExclusions,
    code_indexing: bool,
    image_ocr: bool,
}

/// What the listing of one folder gave. The default is a folder that could not
/// be opened.
#[derive(Default)]
struct Listing {
    files: Vec<ObservedFile>,
    entries: u64,
    /// Every entry was seen. After an error nothing is known about the rest.
    complete: bool,
}

impl WalkRules<'_> {
    /// Read the entries of one folder; `enter` gets each folder to walk next.
    fn list(
        &self,
        entries: impl Iterator<Item = std::io::Result<std::fs::DirEntry>>,
        cancel: &AtomicBool,
        mut enter: impl FnMut(PathBuf),
    ) -> Listing {
        let mut listing = Listing {
            complete: true,
            ..Listing::default()
        };
        for entry in entries {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let Ok(entry) = entry else {
                listing.complete = false;
                break;
            };
            listing.entries += 1;
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let relative = crate::indexer::relative_rel_path(self.root, &path);
            if self
                .exclusions
                .excludes_found(relative.as_str(), file_type.is_dir())
            {
                continue;
            }
            if file_type.is_dir() {
                if !entry
                    .metadata()
                    .is_ok_and(|metadata| crate::indexer::is_hidden_metadata(&metadata))
                {
                    enter(path);
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Some(class) = super::ingress::class_of_rel_path(relative.as_str()) else {
                continue;
            };
            if (class == super::ingress::FileClass::Code && !self.code_indexing)
                || (class == super::ingress::FileClass::Image && !self.image_ocr)
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if crate::indexer::is_hidden_metadata(&metadata) {
                continue;
            }
            listing.files.push(ObservedFile {
                path: path.to_string_lossy().to_string(),
                rel_path: relative.as_str().to_string(),
                signature: FileSignature::from_metadata(&metadata),
                file_key: FileKey::of_metadata(&metadata),
            });
        }
        listing
    }
}

/// Walk one root with bounded parallelism and no store lock held (SPEC-0007
/// §5.6 steps 1-2). An error means that the root itself is out of reach.
fn walk_root(
    rules: &WalkRules<'_>,
    parallelism: usize,
    cancel: &AtomicBool,
    pause: &PauseGate,
    before_each_folder: &(dyn Fn() + Sync),
) -> std::io::Result<WalkResult> {
    check_in_reach(rules.root)?;
    let queue = Mutex::new(QueueState {
        dirs: VecDeque::from([rules.root.to_path_buf()]),
        active: 0,
    });
    let ready = Condvar::new();
    let found = Mutex::new(WalkResult::default());
    std::thread::scope(|scope| {
        for _ in 0..parallelism.clamp(1, 32) {
            scope.spawn(|| {
                walk_worker(
                    rules,
                    &queue,
                    &ready,
                    &found,
                    cancel,
                    pause,
                    before_each_folder,
                );
            });
        }
    });
    let mut result = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    // The threads end in any order, and the same folder has to give the same index
    // each time.
    result
        .files
        .sort_unstable_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(result)
}

fn walk_worker(
    rules: &WalkRules<'_>,
    queue: &Mutex<QueueState>,
    ready: &Condvar,
    found: &Mutex<WalkResult>,
    cancel: &AtomicBool,
    pause: &PauseGate,
    before_each_folder: &(dyn Fn() + Sync),
) {
    loop {
        let directory = {
            let Ok(mut state) = queue.lock() else {
                return;
            };
            loop {
                if cancel.load(Ordering::SeqCst) {
                    ready.notify_all();
                    return;
                }
                if let Some(directory) = state.dirs.pop_front() {
                    state.active += 1;
                    break directory;
                }
                if state.active == 0 {
                    ready.notify_all();
                    return;
                }
                let waited = match ready.wait_timeout(state, Duration::from_millis(50)) {
                    Ok(waited) => waited,
                    Err(poisoned) => poisoned.into_inner(),
                };
                state = waited.0;
            }
        };
        before_each_folder();
        let listing = std::fs::read_dir(&directory)
            .map(|entries| {
                rules.list(entries, cancel, |folder| {
                    if let Ok(mut state) = queue.lock() {
                        state.dirs.push_back(folder);
                        drop(state);
                        ready.notify_one();
                    }
                })
            })
            .unwrap_or_default();
        let entries = listing.entries;
        if let Ok(mut found) = found.lock() {
            found.files.extend(listing.files);
            found.scanned += entries;
            if !listing.complete {
                found.unreadable.insert(directory);
            }
        }
        pause.tick(entries);
        {
            let Ok(mut state) = queue.lock() else {
                return;
            };
            state.active = state.active.saturating_sub(1);
        }
        ready.notify_all();
        std::thread::yield_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{Lane, PauseReason};

    // SPEC-0007-R29: no journal is enabled by default; the walk is the only
    // reconcile path in this build.
    #[test]
    fn journal_accelerator_is_off_by_default() {
        let config = ReconcileConfig::default();
        assert_eq!(config.journal, JournalMode::Off);
        assert!(config.parallelism >= 2 && config.parallelism <= 8);
        assert_eq!(config.full_walk_every_hours, 168);
    }

    /// A coordinator over an empty store in a folder of its own.
    struct Scratch {
        dir: PathBuf,
        store: Store,
        control: crate::indexing::Control,
        coordinator: Arc<ReconcileCoordinator>,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            use crate::indexing::{Clock, Control, SystemPower};
            let dir =
                std::env::temp_dir().join(format!("seeky-reconcile-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("docs")).expect("scratch dir");
            let store = Store::open(
                seeky_store::StoreConfig::new(dir.join("data")),
                Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
            )
            .expect("store");
            let events = Arc::new(EventBus::default());
            let control = Control::new();
            let clock: Arc<dyn Clock> = Arc::new(crate::indexing::FakeClock::new(1_000));
            let governor = Governor::new(
                seeky_core::GovernorCeilings::default(),
                Arc::new(SystemPower),
                events.clone(),
                control.clone(),
                clock.clone(),
                false,
            );
            let coordinator = ReconcileCoordinator::new(
                store.clone(),
                governor,
                events,
                clock,
                ReconcileConfig::default(),
                Arc::new(AtomicBool::new(false)),
            );
            Self {
                dir,
                store,
                control,
                coordinator,
            }
        }

        /// A file with the given name in the scratch folder, as a walk sees it,
        /// with an identity that every system gives here.
        fn seen(&self, name: &str) -> ObservedFile {
            ObservedFile {
                path: self.dir.join("docs").join(name).display().to_string(),
                rel_path: name.into(),
                signature: FileSignature {
                    size: 10,
                    modified_ns: 1_700_000_000_000_000_000,
                },
                file_key: Some(FileKey([7; 16])),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = self.store.clone().shutdown();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// As if a thread were in the middle of a run.
    fn pretend_to_run(coordinator: &ReconcileCoordinator, queued: Option<ReconcileScope>) {
        let mut state = coordinator.state.lock().expect("state");
        state.running = true;
        state.thread_active = true;
        state.queued = queued;
    }

    // SPEC-0007-R33, R64: a run that was queued behind the one that a shutdown cancels
    // or that a full disk ends does not start. After the full disk one follows.
    #[test]
    fn a_queued_run_is_dropped_when_the_engine_stops() {
        for (what, dropped) in [("goes on", false), ("stops", true), ("full", true)] {
            let scratch = Scratch::new(&format!("stop-{what}"));
            let coordinator = &scratch.coordinator;
            pretend_to_run(coordinator, Some(ReconcileScope::All));
            if what == "stops" {
                scratch.control.stop();
            } else if what == "full" {
                let governor = &coordinator.governor;
                governor.add_lane_pause_and_emit(Lane::Fast, PauseReason::DiskFull);
            }
            coordinator.finish(ReconcileReport::default());
            assert_eq!(coordinator.claim_queued().is_none(), dropped, "{what}");
        }
    }

    // SPEC-0007 §5.6: a run that waits for the end of a pause covers every folder. One
    // that starts first for a single folder does not take that away.
    #[test]
    fn a_run_that_waits_for_the_end_of_a_pause_is_not_lost() {
        let scratch = Scratch::new("deferred");
        let coordinator = &scratch.coordinator;
        let mode = |mode| coordinator.governor.set_mode(mode).expect("mode");
        let deferred = || coordinator.state.lock().expect("state").deferred;
        let one = ReconcileScope::Root("one".into());
        mode(GovernorMode::Paused);
        coordinator.spawn(ReconcileScope::All);
        assert!(deferred());
        mode(GovernorMode::Default);
        let _ = coordinator.run_blocking(&one);
        assert!(deferred(), "it still waits");
        let _ = coordinator.run_blocking(&ReconcileScope::All);
        assert!(!deferred(), "every folder was looked at");

        mode(GovernorMode::Paused);
        coordinator.spawn(one.clone());
        assert!(deferred());
        mode(GovernorMode::Default);
        pretend_to_run(coordinator, None);
        coordinator.spawn(one);
        coordinator.finish(ReconcileReport::default());
        assert_eq!(coordinator.claim_queued(), Some(ReconcileScope::All));
        assert!(!deferred(), "this run takes its place");
    }

    // SPEC-0007-R73: when the listing of a folder ends with an error, the files
    // that it did not show are unknown, not missing.
    #[test]
    fn a_listing_that_ends_with_an_error_is_not_complete() {
        let scratch = Scratch::new("listing");
        let folder = scratch.dir.join("docs");
        for name in ["a.txt", "b.txt"] {
            std::fs::write(folder.join(name), "text").expect("file");
        }
        let rules = WalkRules {
            root: &folder,
            exclusions: &RootExclusions::default(),
            code_indexing: false,
            image_ocr: false,
        };
        let list = |broken: Option<std::io::Error>| {
            let entries = std::fs::read_dir(&folder).expect("folder");
            let entries = entries.chain(broken.map(Err));
            rules.list(entries, &AtomicBool::new(false), |_| {})
        };
        let whole = list(None);
        assert!(whole.complete);
        assert_eq!(whole.files.len(), 2);
        let broken = list(Some(std::io::ErrorKind::Other.into()));
        assert!(!broken.complete);
        assert_eq!(broken.files.len(), 2, "what it did show counts");
    }

    // SPEC-0007 §5.6: the same folder gives its files in the same order, the order of
    // their paths, however many threads walk it.
    #[test]
    fn a_walk_gives_its_files_in_the_order_of_their_paths() {
        let scratch = Scratch::new("order");
        let folder = scratch.dir.join("docs");
        let files = ["a.txt", "b/1.txt", "b/a/2.txt", "c.txt", "d/3.txt", "e.txt"];
        for name in files {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, "text").expect("file");
        }
        let rules = WalkRules {
            root: &folder,
            exclusions: &RootExclusions::default(),
            code_indexing: false,
            image_ocr: false,
        };
        for threads in [1, 8] {
            let cancel = AtomicBool::new(false);
            let walk =
                walk_root(&rules, threads, &cancel, &PauseGate::default(), &|| {}).expect("walk");
            let found: Vec<&str> = walk
                .files
                .iter()
                .map(|file| file.rel_path.as_str())
                .collect();
            assert_eq!(found, files, "threads: {threads}");
        }
    }

    // SPEC-0007-R23, R28, R52: a rename that reconcile finds arms only the jobs
    // that had not ended; an ended one moved with the file and keeps what it
    // recorded. A file that changed as well is not paired, and is read again.
    // The identity is constructed, so this runs on every system.
    #[test]
    fn a_paired_rename_arms_only_the_jobs_that_had_not_ended() {
        use seeky_core::JobOutcome;
        use seeky_store::WriteCommand;

        let scratch = Scratch::new("rename-jobs");
        let (dir, store) = (&scratch.dir, &scratch.store);
        let submit = |command| {
            store
                .writer()
                .submit(command)
                .expect("submit")
                .wait()
                .expect("write");
        };
        submit(WriteCommand::AddRoot {
            path: dir.join("docs").to_string_lossy().to_string(),
        });
        let root = store.read().expect("read").list_roots().expect("roots")[0].clone();

        let fast = (Lane::Fast, GenerationId(0));
        let semantic = (Lane::Semantic, GenerationId(1));
        let skipped = |reason| Some(JobOutcome::Skipped { reason });
        // What each file holds when its rename is found. `None`: still waiting.
        let before = [
            ("scan", skipped(JobErrorKind::ImageOnly), None),
            (
                "empty",
                skipped(JobErrorKind::Empty),
                skipped(JobErrorKind::Empty),
            ),
            // The job ran after the file had left, before the walk found it.
            (
                "gone",
                skipped(JobErrorKind::Vanished),
                skipped(JobErrorKind::Empty),
            ),
            (
                "changed",
                skipped(JobErrorKind::Empty),
                skipped(JobErrorKind::Empty),
            ),
        ];
        let mut walk = WalkResult::default();
        for (key, (name, of_fast, of_semantic)) in (1_u8..).zip(&before) {
            let old = dir.join("docs").join(format!("{name}.txt"));
            std::fs::write(&old, name).expect("file");
            let metadata = std::fs::metadata(&old).expect("metadata");
            let prepared = crate::indexer::file_row(&old, &metadata);
            let mut file = crate::indexing::lanes::file_record_of(&root.id, &prepared);
            file.file_key = Some(FileKey([key; 16]).to_hex());
            submit(WriteCommand::CommitFile {
                file,
                passages: Vec::new(),
                jobs_done: Vec::new(),
            });
            for ((lane, generation), outcome) in [(fast, of_fast), (semantic, of_semantic)] {
                let rel_path = RelPath(format!("{name}.txt"));
                submit(WriteCommand::EnqueueJobs(vec![NewJob {
                    root_id: root.id.clone(),
                    rel_path: rel_path.clone(),
                    lane,
                    generation,
                    trigger: JobTrigger::Watcher,
                    priority: BAND_RECONCILE,
                    enqueued_at_ms: 0,
                }]));
                if let Some(outcome) = *outcome {
                    let job = store
                        .read()
                        .expect("read")
                        .job_row(&root.id, rel_path.as_str(), lane, generation)
                        .expect("job row")
                        .expect("job");
                    submit(WriteCommand::FinishJob {
                        id: job.id,
                        outcome,
                    });
                }
            }
            let new = dir.join("docs").join(format!("{name}-new.txt"));
            std::fs::rename(&old, &new).expect("rename");
            let mut signature = FileSignature::from_metadata(&metadata);
            if *name == "changed" {
                signature.size += 1;
            }
            walk.files.push(ObservedFile {
                path: new.to_string_lossy().to_string(),
                rel_path: format!("{name}-new.txt"),
                signature,
                file_key: Some(FileKey([key; 16])),
            });
        }

        let stored = store
            .read()
            .expect("read")
            .reconcile_files(&root.id)
            .expect("stored files");
        let mut report = ReconcileReport::default();
        scratch
            .coordinator
            .apply_root(
                &root,
                &stored,
                &walk,
                Some(GenerationId(1)),
                &AtomicBool::new(false),
                None,
                &mut 0,
                &mut report,
            )
            .expect("apply");
        assert_eq!((report.renamed, report.created, report.removed), (3, 1, 1));

        let snapshot = store.read().expect("read");
        let after = |name: &str| {
            [fast, semantic].map(|(lane, generation)| {
                snapshot
                    .job_row(&root.id, &format!("{name}-new.txt"), lane, generation)
                    .expect("job row")
                    .map(|job| (job.state, job.last_error))
            })
        };
        let waits = Some((JobState::Pending, None));
        let ended = |reason| Some((JobState::Skipped, Some(reason)));
        let kept = ended(JobErrorKind::Empty);
        assert_eq!(after("scan"), [ended(JobErrorKind::ImageOnly), waits]);
        assert_eq!(after("empty"), [kept, kept]);
        assert_eq!(after("gone"), [waits, kept]);
        assert_eq!(after("changed"), [waits, waits]);
    }

    // SPEC-0007-R28: a walk is old news when its renames are applied. A row
    // that the watcher removed meanwhile does not fail the run, and a file that
    // has moved on is left to the watcher.
    #[test]
    fn a_rename_that_is_old_news_does_not_fail_the_run() {
        let scratch = Scratch::new("rename");
        let gone = ReconcileFile {
            file_id: FileId(99),
            path: scratch.seen("old.txt").path,
            rel_path: "old.txt".into(),
            size: 10,
            modified_ns: 1_700_000_000_000_000_000,
            file_key: Some(FileKey([7; 16]).to_hex()),
        };
        let seen = scratch.seen("new.txt");
        let mut report = ReconcileReport::default();
        let mut apply = || {
            scratch
                .coordinator
                .apply_renames("root", &[&gone], vec![&seen], None, 0, &mut report)
                .map(|(paired, created, waiting)| (paired.len(), created.len(), waiting.len()))
        };
        // The file is not there any more: there is nothing to do.
        assert!(matches!(apply(), Ok((0, 0, 0))));
        // It is there, and the row of its old name is not: a new file.
        std::fs::write(&seen.path, "0123456789").expect("file");
        assert!(matches!(apply(), Ok((0, 1, 0))));
        assert_eq!(report.renamed, 0);
    }

    // SPEC-0007-R28: the persisted identity is the rename signal; without it,
    // the walk falls back to a delete plus a create.
    #[test]
    fn rename_pairing_requires_a_persisted_identity() {
        let stored = ReconcileFile {
            file_id: FileId(1),
            path: "C:/docs/a.txt".into(),
            rel_path: "a.txt".into(),
            size: 10,
            modified_ns: 1_700_000_000_000_000_000,
            file_key: Some("00112233445566778899aabbccddeeff".into()),
        };
        let observed = ObservedFile {
            path: "C:/docs/b.txt".into(),
            rel_path: "b.txt".into(),
            signature: FileSignature {
                size: 10,
                modified_ns: 1_700_000_000_000_000_000,
            },
            file_key: Some(FileKey([
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff,
            ])),
        };
        assert!(signature_matches(&stored, &observed));
        let no_key = ObservedFile {
            file_key: None,
            ..observed
        };
        assert!(signature_matches(&stored, &no_key));
    }

    // SPEC-0007-R17: the walk pairs a rename also across extensions. A data file
    // had no semantic job, so none of the old path says that one is due. The
    // Windows walk reads no identity, so the pairing itself is not run here.
    #[test]
    fn a_data_file_renamed_to_text_is_due_a_semantic_job() {
        let dir = std::env::temp_dir().join(format!(
            "seeky-reconcile-data-rename-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.join("data")),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.clone())),
        )
        .expect("store");
        let snapshot = store.read().expect("read");
        let lanes_due = |old: &str, new: &str| {
            let jobs = jobs_for(
                "root",
                &RelPath(new.to_owned()),
                JobTrigger::Watcher,
                BAND_RECONCILE,
                Some(GenerationId(1)),
                0,
            );
            jobs_to_arm_again(&snapshot, ("root", old), jobs)
                .expect("jobs")
                .iter()
                .map(|job| job.lane)
                .collect::<Vec<_>>()
        };

        assert_eq!(lanes_due("report.json", "report.txt"), [Lane::Semantic]);
        assert_eq!(lanes_due("notes.txt", "plan.txt"), []);
        assert_eq!(lanes_due("report.json", "export.csv"), []);
        drop(snapshot);
        store.shutdown().expect("shutdown");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // SPEC-0007-R27: sub-second timestamp noise does not re-index a file.
    #[test]
    fn whole_second_compare_ignores_sub_second_noise() {
        let stored = ReconcileFile {
            file_id: FileId(1),
            path: "C:/docs/a.txt".into(),
            rel_path: "a.txt".into(),
            size: 10,
            modified_ns: 1_700_000_000_100_000_000,
            file_key: None,
        };
        let observed = ObservedFile {
            path: "C:/docs/a.txt".into(),
            rel_path: "a.txt".into(),
            signature: FileSignature {
                size: 10,
                modified_ns: 1_700_000_000_900_000_000,
            },
            file_key: None,
        };
        assert!(signature_matches(&stored, &observed));
        let changed = ObservedFile {
            signature: FileSignature {
                size: 11,
                modified_ns: 1_700_000_000_900_000_000,
            },
            ..observed
        };
        assert!(!signature_matches(&stored, &changed));
    }
}
