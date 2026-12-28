//! The durable scheduler: ingress, priorities and aging, lanes, cancellation,
//! replay, shutdown, and the status snapshot (SPEC-0007 §4.2, §5.2, §5.7, R9-R14,
//! R31-R34, R38-R42).
//!
//! One scheduler per data directory, guaranteed by the instance lock. Ingress is
//! `submit`/`reindex`; nothing writes a job row directly. Jobs are read from the
//! store, kept in flight in memory, and finished by the lane that ran them, so a
//! replay is harmless by construction (§5.2 "Idempotency without a transactional
//! claim").

use super::removal::{check_in_reach, remove_files};
use super::room::{Over, Room};
use super::{
    ChangeKind, Clock, Control, EventBus, FileChangeEvent, IndexMetrics, IndexerError, JobKey,
    LaneExecutor,
};
use crate::indexing::Pages;
use crate::indexing::governor::Governor;
use crate::indexing::rate::{RateMeter, eta_seconds};
use seeky_core::{
    FileSignature, GenerationId, IndexStatus, IndexSummary, IndexerEvent, JobId, JobOutcome,
    JobTrigger, Lane, LaneStatus, NewJob, Processor, ReindexScope, RelPath, band_for_change,
};
use seeky_store::{Store, WriteCommand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Every lane, for the pauses that concern the store as a whole.
const ALL_LANES: [Lane; 3] = [Lane::Fast, Lane::Semantic, Lane::Visual];
/// Changes that wait for the ingest thread before a watcher has to wait.
const INTAKE_CAPACITY: usize = 1024;

/// How long a speed test waits for in-flight indexing windows to yield before
/// it runs anyway and records that it was contended (SPEC-0012-R60).
pub(crate) const BENCHMARK_QUIESCE_WAIT: Duration = Duration::from_millis(2_000);

/// Scheduler knobs (SPEC-0007 §4.7). Every value has an owner; the defaults are
/// WP-3.1's.
#[derive(Clone, Copy, Debug)]
pub struct SchedulerConfig {
    /// `indexing.jobs.max_attempts`.
    pub max_attempts: u32,
    /// `indexing.jobs.backoff_base_ms`.
    pub backoff_base_ms: i64,
    /// `indexing.jobs.backoff_cap_ms`.
    pub backoff_cap_ms: i64,
    /// `indexing.jobs.aging_ms`.
    pub aging_ms: i64,
    /// The longest an idle lane sleeps, by lane, when no wake-up and no deadline
    /// comes first (SPEC-0007-R72). Never a test synchronization point.
    pub longest_sleep_ms: [u64; 3],
    /// Ready rows fetched per claim, so aging can be applied.
    pub ready_window: usize,
    /// `indexing.shutdown_budget_ms`.
    pub shutdown_budget_ms: u64,
    /// Startup reconcile knobs (SPEC-0007 §4.7, WP-3.6).
    pub reconcile: super::ReconcileConfig,
    /// Embedding-cache orphan grace in seconds (ADR-0065: 24 h).
    pub cache_orphan_grace_secs: i64,
    /// Least time between idle cache sweeps when no reconcile finished
    /// (ADR-0065: one hour).
    pub cache_sweep_interval_ms: i64,
    /// Orphan records per sweep batch (ADR-0065: 1,000).
    pub cache_sweep_batch: u32,
    /// Sweep batches per idle tick; the rest continues on the next tick.
    pub cache_sweep_batches_per_tick: u32,
    /// Freelist pages one idle bounded `incremental_vacuum` releases
    /// (SPEC-0007-R54). 1,024 pages is 8 MiB at the store's 8 KiB page size.
    pub vacuum_pages_per_tick: u32,
    /// Least time between idle vacuum batches while the freelist stays
    /// non-empty, so freed pages go within minutes instead of an hour.
    pub vacuum_interval_ms: i64,
    /// Least time between idle clean-shutdown stamp refreshes while both lanes
    /// stay drained (ADR-0095). Five minutes: a normal OS shutdown finds a
    /// verified checkpoint without a per-tick write.
    pub stamp_interval_ms: i64,
    /// `indexing.merge.pages_per_step`: full-text index pages one idle merge step
    /// writes (ADR-0098). 256 pages took 43 ms at the median and 190 ms at the
    /// longest in an index of 100,000 pages.
    pub merge_pages_per_step: u32,
    /// `indexing.merge.tick_ms`: time after which a tick starts no more steps.
    pub merge_tick_ms: u64,
    /// `indexing.merge.pause_ms`: least time between two ticks with steps.
    pub merge_pause_ms: i64,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            backoff_base_ms: 500,
            backoff_cap_ms: 60_000,
            aging_ms: 60_000,
            longest_sleep_ms: [30_000; 3],
            ready_window: 64,
            shutdown_budget_ms: 2_000,
            reconcile: super::ReconcileConfig::default(),
            cache_orphan_grace_secs: 24 * 60 * 60,
            cache_sweep_interval_ms: 60 * 60 * 1_000,
            cache_sweep_batch: 1_000,
            cache_sweep_batches_per_tick: 8,
            vacuum_pages_per_tick: 1_024,
            vacuum_interval_ms: 30_000,
            stamp_interval_ms: 300_000,
            merge_pages_per_step: 256,
            merge_tick_ms: 250,
            merge_pause_ms: 1_000,
        }
    }
}

/// When the idle bounded vacuum last ran and whether pages are left
/// (SPEC-0007-R54).
#[derive(Debug, Default)]
struct VacuumState {
    /// Clock time of the last vacuum batch, `None` before the first.
    last_ms: Option<i64>,
    /// The last batch made progress and left free pages, so re-arm at
    /// `vacuum_interval_ms` instead of the regular idle interval.
    retry: bool,
}

/// When the idle clean-shutdown stamp last ran (ADR-0095).
#[derive(Debug, Default)]
struct StampState {
    /// Clock time of the last stamp attempt, `None` before the first.
    last_ms: Option<i64>,
}

/// When the idle full-text merge last ran (SPEC-0007-R65).
#[derive(Debug, Default)]
struct MergeState {
    /// Clock time of the last tick with a step, `None` before the first.
    last_ms: Option<i64>,
}

/// When the idle cache sweep last ran (SPEC-0007-R51).
#[derive(Debug, Default)]
struct CacheSweepState {
    /// Clock time of the last sweep tick, `None` before the first.
    last_ms: Option<i64>,
    /// Reconcile runs seen at the last tick.
    reconciles_seen: u64,
    /// A tick stopped with work left; continue at the next idle tick.
    unfinished: bool,
}

/// What a shutdown managed to do (SPEC-0007-R38).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShutdownReport {
    /// True when every lane thread stopped inside the budget.
    pub completed: bool,
    /// Jobs the lanes abandoned; they stay pending and replay next session.
    pub abandoned: u64,
}

struct TrackerState {
    /// The jobs that the scope waits for.
    keys: HashSet<JobKey>,
    summary: IndexSummary,
    ended: bool,
    /// Set when the scope's walk has queued everything; only then can the scope
    /// end with no job left.
    walk_finished: bool,
}

/// The scopes that callers wait for, until they end. Whatever finishes a job or
/// takes it away tells them (SPEC-0007-R41).
#[derive(Default)]
pub(crate) struct Scopes(Mutex<Vec<Arc<ScopeTracker>>>);

impl Scopes {
    fn add(&self, scope: Arc<ScopeTracker>) {
        if let Ok(mut scopes) = self.0.lock() {
            scopes.push(scope);
        }
    }

    /// Show each scope to `tell`, and forget the ones that ended.
    pub(super) fn tell(&self, tell: impl Fn(&ScopeTracker)) {
        if let Ok(mut scopes) = self.0.lock() {
            scopes.retain(|scope| {
                tell(scope);
                scope.unless_ended(|_| ())
            });
        }
    }

    /// The scopes that have queued everything and wait for the lanes.
    fn walked(&self) -> Vec<Arc<ScopeTracker>> {
        let mut walked = Vec::new();
        if let Ok(scopes) = self.0.lock() {
            for scope in scopes.iter() {
                scope.unless_ended(|state| {
                    if state.walk_finished {
                        walked.push(scope.clone());
                    }
                });
            }
        }
        walked
    }
}

/// One reindex scope's progress.
pub(crate) struct ScopeTracker {
    scope: ReindexScope,
    state: Mutex<TrackerState>,
    cancelled: AtomicBool,
    sender: Mutex<Option<Sender<IndexSummary>>>,
}

impl ScopeTracker {
    fn new(scope: ReindexScope) -> (Arc<Self>, Receiver<IndexSummary>) {
        let (sender, receiver) = std::sync::mpsc::channel();
        (
            Arc::new(Self {
                scope,
                state: Mutex::new(TrackerState {
                    keys: HashSet::new(),
                    summary: IndexSummary::default(),
                    ended: false,
                    walk_finished: false,
                }),
                cancelled: AtomicBool::new(false),
                sender: Mutex::new(Some(sender)),
            }),
            receiver,
        )
    }

    /// Change the state of a scope that has not ended, and return whether it was
    /// so. A cancel comes before or after the change, never in the middle.
    fn unless_ended(&self, change: impl FnOnce(&mut TrackerState)) -> bool {
        match self.state.lock() {
            Ok(mut state) if !state.ended => {
                change(&mut state);
                true
            }
            _ => false,
        }
    }

    /// Wait for jobs that are about to be queued: a lane can finish one before
    /// the enqueue returns (SPEC-0007 §5.2). Returns false when the scope has
    /// ended, and nothing may be queued for it then (R12).
    fn add(&self, control: &Control, keys: impl IntoIterator<Item = JobKey>) -> bool {
        self.unless_ended(|state| {
            for key in keys {
                control.uncancel(&key);
                state.keys.insert(key);
            }
        })
    }

    /// Note the files the walk visited.
    fn scanned(&self, count: usize) {
        self.unless_ended(|state| state.summary.scanned += count);
    }

    /// The walk queued everything; the scope ends now if no job is left.
    fn finish_walk(&self) {
        self.unless_ended(|state| {
            state.walk_finished = true;
            self.end_when_done(state);
        });
    }

    fn on_job(&self, key: &JobKey, outcome: JobOutcome) {
        self.unless_ended(|state| {
            if !state.keys.remove(key) {
                return;
            }
            match outcome {
                JobOutcome::Done { passages, .. } => {
                    state.summary.files += 1;
                    state.summary.chunks += usize::try_from(passages).unwrap_or(0);
                }
                JobOutcome::Skipped { .. } => state.summary.skipped += 1,
                JobOutcome::Failed { .. } => state.summary.errors += 1,
            }
            self.end_when_done(state);
        });
    }

    fn removed(&self, count: usize) {
        self.unless_ended(|state| state.summary.removed += count);
    }

    fn unchanged(&self) {
        self.unless_ended(|state| state.summary.unchanged += 1);
    }

    /// Folders of the scope that could not be read.
    fn folders_failed(&self, count: usize) {
        self.unless_ended(|state| state.summary.errors += count);
    }

    /// Do not wait for these jobs any more: they are gone.
    pub(super) fn drop_keys(&self, gone: impl Fn(&JobKey) -> bool) {
        self.unless_ended(|state| {
            state.keys.retain(|key| !gone(key));
            self.end_when_done(state);
        });
    }

    /// End the scope before its work is done. Returns the jobs that it still
    /// waited for.
    fn cancel(&self) -> HashSet<JobKey> {
        self.cancelled.store(true, Ordering::SeqCst);
        let mut left = HashSet::new();
        self.unless_ended(|state| {
            left = std::mem::take(&mut state.keys);
            state.summary.cancelled = true;
            self.end(state);
        });
        left
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn end_when_done(&self, state: &mut TrackerState) {
        if state.walk_finished && state.keys.is_empty() {
            self.end(state);
        }
    }

    fn end(&self, state: &mut TrackerState) {
        state.ended = true;
        if let Ok(mut sender) = self.sender.lock()
            && let Some(sender) = sender.take()
        {
            let _ = sender.send(state.summary.clone());
        }
    }
}

/// Queue jobs. Whoever queues a job wants it done, so a cancel from before does
/// not hold it back any more (SPEC-0007 §5.2). Nothing is queued for a scope that
/// was cancelled meanwhile (R12).
pub(super) fn queue_jobs(
    store: &Store,
    control: &Control,
    jobs: Vec<NewJob>,
    scope: Option<&ScopeTracker>,
) -> seeky_store::Result<()> {
    let keys = jobs.iter().map(JobKey::of_new);
    if let Some(scope) = scope {
        if !scope.add(control, keys) {
            return Ok(());
        }
    } else {
        keys.for_each(|key| control.uncancel(&key));
    }
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(jobs))?
        .wait()?;
    Ok(())
}

/// What the ingest thread receives.
enum Intake {
    Change(FileChangeEvent),
    Move(CrossRootMove),
    /// Answered once everything before it is applied.
    Barrier(std::sync::mpsc::Sender<()>),
    Stop,
}

/// A file the watcher batch paired across two indexed roots: removed from one
/// and created in the other with the same name (SPEC-0007-R52). Crate-private,
/// so the public `ChangeKind` does not change.
#[derive(Clone, Debug)]
pub(crate) struct CrossRootMove {
    /// Root the file left.
    pub(crate) from_root: String,
    /// Its root-relative path there.
    pub(crate) from: RelPath,
    /// Root the file arrived in.
    pub(crate) to_root: String,
    /// Its root-relative path there.
    pub(crate) to: RelPath,
    /// When the watcher saw it.
    pub(crate) observed_at_ms: i64,
}

type RoomAgainHook = Box<dyn Fn() + Send + Sync>;

struct Inner {
    store: Store,
    governor: Arc<Governor>,
    executor: Arc<dyn LaneExecutor>,
    events: Arc<EventBus>,
    control: Control,
    clock: Arc<dyn Clock>,
    config: SchedulerConfig,
    metrics: Arc<IndexMetrics>,
    memory: Arc<dyn crate::indexing::MemoryGauge>,
    intake: SyncSender<Intake>,
    intake_rx: Mutex<Option<Receiver<Intake>>>,
    /// Store events for the disk thread; `None` ends it.
    disk: std::sync::mpsc::Sender<Option<seeky_core::StorageEvent>>,
    disk_rx: Mutex<Option<Receiver<Option<seeky_core::StorageEvent>>>>,
    /// What waits for room on the disk (SPEC-0007-R33).
    room: Room,
    /// What the engine does when there is room again.
    room_again: std::sync::OnceLock<RoomAgainHook>,
    /// What the engine does when OCR work can run (SPEC-0006-R80).
    page_versions_ready: std::sync::OnceLock<RoomAgainHook>,
    /// In-flight jobs and their lanes, so the status reports each lane's own
    /// count (SPEC-0007-R14), and so a lane stops when its job is gone.
    in_flight: Mutex<std::collections::HashMap<JobId, (Lane, JobKey)>>,
    /// Per-lane wall-clock throughput: jobs settled per second, so it divides
    /// into `pending` (SPEC-0007-R43).
    rates: Mutex<[RateMeter; 3]>,
    drained: Mutex<[bool; 3]>,
    /// The last commit after which the idle vector lane looked for files that a
    /// build lacks (SPEC-0007-R21).
    build_looked_at: AtomicU64,
    /// SPEC-0017-R12: the stranded-backlog check's throttle and de-dupe.
    stall: Mutex<crate::generations::StallMonitor>,
    /// SPEC-0017-R10/R13: the summary cadence and the unscanned-root check.
    diagnostics: Mutex<LaneDiagnostics>,
    /// Live `index.code_indexing` flag (ADR-0024). Shared with reconcile so a
    /// settings change is visible to the next accept and the next walk.
    code_indexing: Arc<AtomicBool>,
    /// Live `index.image_ocr` flag (ADR-0078). Kept in sync with reconcile.
    image_ocr: Arc<AtomicBool>,
    reconcile: Arc<super::ReconcileCoordinator>,
    /// The idle embedding-cache sweep's cadence (SPEC-0007-R51).
    cache_sweep: Mutex<CacheSweepState>,
    /// The idle bounded vacuum's cadence (SPEC-0007-R54).
    vacuum: Mutex<VacuumState>,
    /// The idle clean-shutdown stamp's cadence (ADR-0095).
    stamp: Mutex<StampState>,
    /// The idle full-text merge's cadence (ADR-0098).
    merge: Mutex<MergeState>,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// How often each idle lane woke up, and why.
    wakes: [super::WakeCounter; 3],
}

/// Coverage reads of the current thread, so a test can prove that a path does
/// not depend on them.
#[cfg(test)]
pub(crate) mod coverage_reads {
    use std::cell::Cell;

    thread_local! {
        static READS: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn note() {
        READS.with(|reads| reads.set(reads.get() + 1));
    }

    pub(crate) fn on_this_thread() -> u64 {
        READS.with(Cell::get)
    }
}

/// What the store says about one commit.
#[derive(Default)]
struct StoredStatus {
    backlog: [seeky_core::JobBacklog; 3],
    queued_since: Option<i64>,
    coverage: Vec<seeky_core::ChannelCoverage>,
}

impl Inner {
    /// Read in one snapshot and not cached: the store keeps these numbers, and
    /// the read costs milliseconds at any index size (ADR-0097).
    fn stored_status(&self) -> seeky_store::Result<StoredStatus> {
        let snapshot = self.store.read()?;
        #[cfg(test)]
        coverage_reads::note();
        Ok(StoredStatus {
            backlog: snapshot.job_backlog()?,
            queued_since: snapshot.queued_since_ms()?,
            coverage: snapshot.coverage()?,
        })
    }

    /// Tell the scopes how a job ended.
    fn job_ended(&self, job: &seeky_core::IndexJob, outcome: JobOutcome) {
        let key = JobKey::of(job);
        self.control.uncancel(&key);
        self.control
            .scopes
            .tell(|scope| scope.on_job(&key, outcome));
    }

    /// These jobs left the queue with their files. A lane that has one of them
    /// stops at its next boundary.
    fn forget_jobs(&self, gone: impl Fn(&JobKey) -> bool) {
        self.control.forget_jobs(&gone);
        if let Ok(in_flight) = self.in_flight.lock() {
            let keys = in_flight.values().map(|(_, key)| key);
            self.control
                .cancel_keys(keys.filter(|key| gone(key)).cloned());
        }
    }
}

/// The scheduler handle; cheap to clone through `Arc` at the call sites.
pub struct Scheduler {
    inner: Arc<Inner>,
}

impl Scheduler {
    /// Construct the scheduler without spawning its background threads yet.
    ///
    /// Call [`Self::start_threads`] once every closure the executor holds (such
    /// as the lazy embedder source) is bound, so no lane can claim a job before
    /// engine state is wired.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_unstarted(
        store: Store,
        governor: Arc<Governor>,
        executor: Arc<dyn LaneExecutor>,
        events: Arc<EventBus>,
        control: Control,
        clock: Arc<dyn Clock>,
        config: SchedulerConfig,
        code_indexing: Arc<AtomicBool>,
        metrics: Arc<IndexMetrics>,
        memory: Arc<dyn crate::indexing::MemoryGauge>,
        reconcile: Arc<super::ReconcileCoordinator>,
    ) -> Scheduler {
        let (intake, receiver) = std::sync::mpsc::sync_channel(INTAKE_CAPACITY);
        let image_ocr = Arc::new(AtomicBool::new(false));
        let (disk, disk_rx) = std::sync::mpsc::channel();
        let events_of_the_store = disk.clone();
        store.subscribe_with(move |event| events_of_the_store.send(Some(event.clone())).is_ok());
        let signal = control.signal();
        store.on_commit(move |step| signal.commit(step));
        control.share_class_switches(Arc::clone(&code_indexing), Arc::clone(&image_ocr));
        let room = Room::new(
            store.clone(),
            Arc::clone(&governor),
            Arc::clone(&events),
            Arc::clone(&clock),
        );
        let inner = Arc::new(Inner {
            store,
            governor,
            executor,
            events,
            control,
            clock,
            config,
            metrics,
            memory,
            intake,
            intake_rx: Mutex::new(Some(receiver)),
            disk,
            disk_rx: Mutex::new(Some(disk_rx)),
            room,
            room_again: std::sync::OnceLock::new(),
            page_versions_ready: std::sync::OnceLock::new(),
            in_flight: Mutex::new(std::collections::HashMap::new()),
            rates: Mutex::new(Default::default()),
            drained: Mutex::new([false; 3]),
            build_looked_at: AtomicU64::new(0),
            stall: Mutex::new(crate::generations::StallMonitor::default()),
            diagnostics: Mutex::new(LaneDiagnostics::default()),
            code_indexing,
            image_ocr,
            reconcile,
            cache_sweep: Mutex::new(CacheSweepState::default()),
            vacuum: Mutex::new(VacuumState::default()),
            stamp: Mutex::new(StampState::default()),
            merge: Mutex::new(MergeState::default()),
            threads: Mutex::new(Vec::new()),
            wakes: Default::default(),
        });
        Scheduler { inner }
    }

    /// Spawn the ingest, lane, and disk-pressure threads. Idempotent: a second
    /// call after the threads are running is a no-op.
    pub(crate) fn start_threads(&self, startup: impl FnOnce() + Send + 'static) {
        let receiver = match self.inner.intake_rx.lock() {
            Ok(mut slot) => slot.take(),
            Err(_) => None,
        };
        let Some(receiver) = receiver else {
            return;
        };
        let mut threads = Vec::new();
        let ingest_inner = self.inner.clone();
        if let Ok(handle) = std::thread::Builder::new()
            .name("seeky-index-ingest".to_string())
            .spawn(move || {
                startup();
                ingest_loop(&ingest_inner, &receiver);
            })
        {
            threads.push(handle);
        }
        for lane in [Lane::Fast, Lane::Semantic] {
            let lane_inner = self.inner.clone();
            if let Ok(handle) = std::thread::Builder::new()
                .name(format!("seeky-index-{}", lane.as_str()))
                .spawn(move || lane_loop(&lane_inner, lane))
            {
                threads.push(handle);
            }
        }
        let disk_inner = self.inner.clone();
        let disk_events = self.inner.disk_rx.lock().ok().and_then(|mut rx| rx.take());
        if let Some(disk_events) = disk_events
            && let Ok(handle) = std::thread::Builder::new()
                .name("seeky-index-disk".to_string())
                .spawn(move || disk_loop(&disk_inner, &disk_events))
        {
            threads.push(handle);
        }
        if let Ok(mut slot) = self.inner.threads.lock() {
            *slot = threads;
        }
    }

    /// Start the ingest and lane threads.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        store: Store,
        governor: Arc<Governor>,
        executor: Arc<dyn LaneExecutor>,
        events: Arc<EventBus>,
        control: Control,
        clock: Arc<dyn Clock>,
        config: SchedulerConfig,
        code_indexing: Arc<AtomicBool>,
        metrics: Arc<IndexMetrics>,
        memory: Arc<dyn crate::indexing::MemoryGauge>,
        reconcile: Arc<super::ReconcileCoordinator>,
    ) -> Scheduler {
        let scheduler = Self::new_unstarted(
            store,
            governor,
            executor,
            events,
            control,
            clock,
            config,
            code_indexing,
            metrics,
            memory,
            reconcile,
        );
        scheduler.start_threads(|| {});
        scheduler
    }

    /// Set what the engine does when there is room on the disk again, besides the walk
    /// of every folder. It must return at once. The first call wins.
    pub(crate) fn on_room_again(&self, hook: impl Fn() + Send + Sync + 'static) {
        let _ = self.inner.room_again.set(Box::new(hook));
    }

    /// Set what the engine does when an upgrade that waited gave the store the
    /// version of each page (SPEC-0006-R80). The first call wins.
    pub(crate) fn on_page_versions_ready(&self, hook: impl Fn() + Send + Sync + 'static) {
        let _ = self.inner.page_versions_ready.set(Box::new(hook));
    }

    /// The disk had no room for a new generation: do again what a start does when it
    /// has (SPEC-0007-R33).
    pub(crate) fn wait_for_room(&self, refused: &seeky_store::StoreError) {
        // A full disk was told by the store.
        if let seeky_store::StoreError::InsufficientDisk { needed, available } = *refused {
            self.inner.room.low(needed, available);
        }
    }

    /// Subscribe to typed indexer events (SPEC-0007-R35).
    pub(crate) fn subscribe(&self) -> Receiver<IndexerEvent> {
        self.inner.events.subscribe()
    }

    /// Wake every lane after rows were enqueued (SPEC-0009-R14).
    pub(crate) fn wake(&self) {
        self.inner.control.wake();
    }

    /// How often each lane woke up from an idle wait since the start.
    pub(crate) fn lane_wakes(&self) -> [super::LaneWakes; 3] {
        std::array::from_fn(|index| self.inner.wakes[index].read())
    }

    /// Re-enqueue the files that have something left to recognize or to compare
    /// (SPEC-0009-R14, R20).
    ///
    /// This uses SPEC-0007's existing enqueue path with the `OcrBackfill`
    /// trigger (SPEC-0007-R46), so OCR backfill runs behind pending text work,
    /// and creates **semantic** jobs only: the files' text layers are
    /// untouched, so nothing is re-extracted and no fast job is written (R14).
    /// A file already pending in the generation is not a candidate, so a
    /// repeated transition rewrites no row (SPEC-0009-R31).
    pub(crate) fn reenqueue_ocr_candidates(
        &self,
        preprocessing: Option<u32>,
        supports_path: impl Fn(&str) -> bool,
    ) -> Result<usize, IndexerError> {
        if !self.pages_sound() {
            // Asked again when the page check passed (SPEC-0007-R64).
            return Ok(0);
        }
        let snapshot = self.inner.store.read()?;
        let Some(generation) = snapshot
            .text()
            .filter(|text| text.space_key.is_some())
            .map(|text| text.generation)
        else {
            // No semantic generation: the OCR step has no job to ride, so the
            // candidates stay recorded and are picked up when one exists.
            return Ok(0);
        };
        let candidates: Vec<(String, String)> = snapshot
            .ocr_reocr_candidates(preprocessing, generation)?
            .into_iter()
            .filter(|(_, rel_path)| supports_path(rel_path))
            .collect();
        if candidates.is_empty() {
            return Ok(0);
        }
        let now = self.inner.clock.now_ms();
        let band = seeky_core::band_for_change(JobTrigger::OcrBackfill, now, None, None);
        let jobs: Vec<seeky_core::NewJob> = candidates
            .iter()
            .map(|(root_id, rel_path)| {
                super::reconcile::semantic_job_for(
                    root_id,
                    &RelPath(rel_path.clone()),
                    JobTrigger::OcrBackfill,
                    band,
                    generation,
                    now,
                )
            })
            .collect();
        let count = jobs.len();
        let enqueued = self
            .inner
            .store
            .writer()
            .submit(WriteCommand::EnqueueJobs(jobs));
        match enqueued.and_then(seeky_store::Pending::wait) {
            Ok(_) => {}
            // Asked again when there is room (SPEC-0007-R33).
            Err(refused) if refused.is_out_of_room() => return Ok(0),
            Err(error) => return Err(error.into()),
        }
        self.inner.control.wake();
        Ok(count)
    }

    /// Re-arm the semantic jobs that failed only because no model was loaded
    /// (`model_unavailable`), once a model is loaded. They re-enter through the
    /// existing enqueue path with `JobTrigger::CapabilityReady`, which resets
    /// their attempts. Returns the number of jobs re-armed.
    pub(crate) fn reenqueue_model_failures(&self) -> Result<usize, IndexerError> {
        if !self.pages_sound() {
            // Asked again when the page check passed (SPEC-0007-R64).
            return Ok(0);
        }
        let failed = self.inner.store.read()?.semantic_jobs_failed_for_model()?;
        if failed.is_empty() {
            return Ok(0);
        }
        let now = self.inner.clock.now_ms();
        let band = band_for_change(JobTrigger::CapabilityReady, now, None, None);
        let jobs: Vec<NewJob> = failed
            .into_iter()
            .map(|(root_id, rel_path, generation)| {
                super::reconcile::semantic_job_for(
                    &root_id,
                    &RelPath(rel_path),
                    JobTrigger::CapabilityReady,
                    band,
                    generation,
                    now,
                )
            })
            .collect();
        let count = jobs.len();
        self.inner
            .store
            .writer()
            .submit(WriteCommand::EnqueueJobs(jobs))?
            .wait()?;
        self.inner.control.wake();
        Ok(count)
    }

    /// Mark one interactive query in flight until the guard drops
    /// (SPEC-0007-R6). The lanes yield at their next batch boundary; the query
    /// itself never waits for indexing (R18).
    pub(crate) fn query_guard(&self) -> super::QueryGuard {
        self.inner.control.query_guard()
    }

    /// Whether a search is under way.
    pub(crate) fn query_active(&self) -> bool {
        self.inner.control.query_active()
    }

    /// Publish the source-code setting (SPEC-0008-R6, ADR-0024).
    ///
    /// The ingest loop and the bulk walk read this on the next change, so
    /// turning the setting on or off does not wait for a process restart.
    pub(crate) fn set_code_indexing(&self, enabled: bool) {
        self.inner.code_indexing.store(enabled, Ordering::Release);
    }

    /// The source-code setting the scheduler is enforcing.
    #[must_use]
    pub(crate) fn code_indexing(&self) -> bool {
        self.inner.code_indexing.load(Ordering::Acquire)
    }

    /// Wait until every change handed over so far is applied, for tests.
    pub(crate) fn wait_for_intake(&self, timeout: Duration) -> bool {
        let (reached, wait) = std::sync::mpsc::channel();
        self.inner.intake.send(Intake::Barrier(reached)).is_ok()
            && wait.recv_timeout(timeout).is_ok()
    }

    /// The exclusions in force (SPEC-0007-R69).
    pub(crate) fn exclusions(&self) -> Arc<crate::exclusions::ExclusionSet> {
        self.inner.control.exclusions.current()
    }

    /// The exclusions, to change them.
    pub(crate) fn live_exclusions(&self) -> &crate::exclusions::LiveExclusions {
        &self.inner.control.exclusions
    }

    /// Publish the standalone image OCR setting (SPEC-0008-R33, ADR-0078).
    pub(crate) fn set_image_ocr(&self, enabled: bool) {
        self.inner.image_ocr.store(enabled, Ordering::Release);
        self.inner.reconcile.set_image_ocr(enabled);
    }

    /// The standalone image OCR setting the scheduler is enforcing.
    #[must_use]
    pub(crate) fn image_ocr(&self) -> bool {
        self.inner.image_ocr.load(Ordering::Acquire)
    }

    /// Submit one change; the watcher's only call (SPEC-0007 §4.2).
    ///
    /// It performs the pure ingress classification and hands the event to the
    /// ingest thread, so a full queue is the only thing it blocks on (R20).
    /// While the store's pages are unchecked it drops the change: the reconcile
    /// that follows the check finds it (R64).
    pub fn submit(&self, change: FileChangeEvent) {
        if !self.pages_sound() {
            return;
        }
        self.inner.control.wake();
        let _ = self.inner.intake.send(Intake::Change(change));
    }

    /// Submit one cross-root move paired by the watcher (SPEC-0007-R52).
    pub(crate) fn submit_move(&self, change: CrossRootMove) {
        if !self.pages_sound() {
            return;
        }
        self.inner.control.wake();
        let _ = self.inner.intake.send(Intake::Move(change));
    }

    /// Submit a batch of changes.
    pub fn submit_batch(&self, changes: &[FileChangeEvent]) {
        for change in changes {
            self.submit(change.clone());
        }
    }

    /// Whether the engine may start a write of its own (SPEC-0007-R64).
    pub(crate) fn pages_sound(&self) -> bool {
        self.inner.control.pages_sound()
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.inner.control.is_stopping()
    }

    /// Hold the lanes and every write the engine starts by itself until the
    /// store's pages are checked (SPEC-0007-R64). Called before the threads start.
    pub(crate) fn hold_for_page_check(&self) {
        self.inner.control.set_pages(Pages::Unchecked);
        self.inner.reconcile.hold_for_page_check();
        for lane in ALL_LANES {
            self.inner
                .governor
                .add_lane_pause_and_emit(lane, seeky_core::PauseReason::Verifying);
        }
    }

    /// The pages are sound: the lanes start, and every root is reconciled.
    pub(crate) fn page_check_passed(&self) {
        self.inner.control.set_pages(Pages::Sound);
        for lane in ALL_LANES {
            self.inner
                .governor
                .clear_lane_pause_and_emit(lane, seeky_core::PauseReason::Verifying);
        }
        self.wake();
        self.inner.reconcile.page_check_passed();
    }

    /// The pages are damaged: nothing is indexed in this run, and a caller that
    /// waits for its files gets an answer.
    pub(crate) fn stop_for_damage(&self) {
        self.inner.control.set_pages(Pages::Damaged);
        for lane in ALL_LANES {
            self.inner
                .governor
                .add_lane_pause_and_emit(lane, seeky_core::PauseReason::WritesPaused);
            self.inner
                .governor
                .clear_lane_pause_and_emit(lane, seeky_core::PauseReason::Verifying);
        }
        self.inner.reconcile.drop_owed_run();
        self.cancel(&ReindexScope::All);
    }

    /// Run the embedding-cache sweep to completion now, with the configured
    /// grace period (tests; production sweeps on idle ticks, SPEC-0007-R51).
    pub(crate) fn sweep_cache_now(&self) {
        let _ = run_cache_sweep(&self.inner, u32::MAX);
    }

    /// Run one idle tick for the semantic lane now (tests, and the seam the
    /// idle releases are proved through): OCR's idle session release
    /// (SPEC-0009-R26) and the reranker's idle eviction (SPEC-0007-R59).
    pub(crate) fn idle_tick_now(&self) -> bool {
        self.inner.executor.on_idle(Lane::Semantic)
    }

    /// How many reconcile runs finished (tests).
    pub(crate) fn reconcile_runs(&self) -> u64 {
        self.inner.reconcile.finished_runs()
    }

    /// Start a startup or watcher-resume reconcile (SPEC-0007-R27).
    pub(crate) fn start_reconcile(&self, scope: super::ReconcileScope) {
        self.inner.reconcile.spawn(scope);
    }

    /// Run one reconcile synchronously (tests and the `MissingOnly` seam).
    pub(crate) fn reconcile_blocking(
        &self,
        scope: &super::ReconcileScope,
    ) -> seeky_core::ReconcileReport {
        self.inner.reconcile.run_blocking(scope)
    }

    /// Wait for the running or next reconcile to finish.
    pub(crate) fn wait_for_reconcile(
        &self,
        timeout: Duration,
    ) -> Option<seeky_core::ReconcileReport> {
        self.inner.reconcile.wait_for_idle(timeout)
    }

    /// Cancel the active reconcile at its next batch boundary (SPEC-0007-R30).
    pub(crate) fn cancel_reconcile(&self) {
        self.inner.reconcile.cancel();
    }

    /// Resume a run deferred by a paused governor (SPEC-0007 §5.6).
    pub(crate) fn resume_reconcile(&self) {
        self.inner.reconcile.resume_deferred();
    }

    /// Interrupt a run after N committed batches, for the R30 test.
    pub(crate) fn set_reconcile_cancel_after(&self, batches: Option<u64>) {
        self.inner.reconcile.set_cancel_after_batches(batches);
    }

    /// Pause the walk after N scanned entries, for the search-isolation test.
    pub(crate) fn set_reconcile_pause_after_scanned(&self, after: Option<u64>) {
        self.inner.reconcile.set_pause_after_scanned(after);
    }

    /// Wait until the walk reached its pause point.
    pub(crate) fn wait_for_reconcile_pause(&self, timeout: Duration) -> bool {
        self.inner.reconcile.wait_until_paused(timeout)
    }

    /// Whether the walk is paused at its test point.
    pub(crate) fn reconcile_is_paused(&self) -> bool {
        self.inner.reconcile.is_paused()
    }

    /// Release the paused walk.
    pub(crate) fn release_reconcile_pause(&self) {
        self.inner.reconcile.release_pause();
    }

    /// Cancel a scope cooperatively (SPEC-0007-R12).
    ///
    /// The scope's remaining keys are published to the lane control, so a
    /// semantic batch stops at its next window and its job keeps `pending`
    /// state (R12), while unrelated jobs keep running.
    pub fn cancel(&self, scope: &ReindexScope) {
        let control = &self.inner.control;
        if *scope == ReindexScope::All {
            // First, so that a scope that starts now sees it or is found here.
            control.note_cancel();
        }
        control.scopes.tell(|tracker| {
            if scope_covers(scope, &tracker.scope) {
                control.hold_back(tracker.cancel());
            }
        });
        // Another scope can wait for the same jobs.
        control.scopes.tell(|tracker| {
            tracker.unless_ended(|state| state.keys.iter().for_each(|key| control.uncancel(key)));
        });
        // Only now: a job that another scope waits for runs on.
        control.stop_held_back();
        control.wake();
    }

    /// Enqueue a scope and return its completion handle (SPEC-0007 §4.5).
    ///
    /// # Errors
    ///
    /// `InvalidScope` when the scope names no known root, `Io` when none of its
    /// folders can be read (their entries stay), and typed store errors;
    /// `Corrupt { Database }` once the page check found damage (R64).
    pub fn reindex(&self, scope: ReindexScope) -> Result<super::JobHandle, IndexerError> {
        self.reindex_since(scope, self.cancels())
    }

    /// How often everything was cancelled so far.
    pub(crate) fn cancels(&self) -> u64 {
        self.inner.control.cancels()
    }

    /// [`Self::reindex`] for a caller that had to wait before it could ask for its
    /// scope: a cancel since `cancels` was read is for that scope too
    /// (SPEC-0007-R41).
    pub(crate) fn reindex_since(
        &self,
        scope: ReindexScope,
        cancels: u64,
    ) -> Result<super::JobHandle, IndexerError> {
        let control = &self.inner.control;
        let (tracker, receiver) = ScopeTracker::new(scope.clone());
        // Before the walk, so that a cancel, and a lane that finishes a job at
        // once, find the scope.
        control.scopes.add(tracker.clone());
        let started = self.start_scope(&scope, &tracker, cancels);
        if started.is_ok() {
            tracker.finish_walk();
        } else {
            // Nobody gets a handle. What the walk has queued is done anyway.
            let _ = tracker.cancel();
        }
        control.scopes.tell(|_| ());
        control.wake();
        started.map(|()| super::JobHandle::new(scope, receiver))
    }

    fn start_scope(
        &self,
        scope: &ReindexScope,
        tracker: &Arc<ScopeTracker>,
        cancels: u64,
    ) -> Result<(), IndexerError> {
        let control = &self.inner.control;
        // Looked at after the registration, so damage, a cancel, or an exit
        // meanwhile either cancels this scope or is seen here.
        if control.pages() == Pages::Damaged {
            return Err(seeky_store::StoreError::Corrupt {
                component: seeky_core::StoreComponent::Database,
            }
            .into());
        }
        if control.cancels() != cancels || control.is_stopping() {
            let _ = tracker.cancel();
        }
        // A new scope revives the jobs it selects (SPEC-0007-R12).
        if !tracker.unless_ended(|_| control.uncancel_scope(scope)) {
            return Ok(());
        }
        control.wake();
        // One discovery pass at a time: a v1 `index_path` racing the startup
        // walk waits instead of walking the same root twice (SPEC-0007-R27).
        let _walk_guard = self.inner.reconcile.lock_run();
        self.enqueue_scope(scope, tracker)
    }

    fn enqueue_scope(
        &self,
        scope: &ReindexScope,
        tracker: &Arc<ScopeTracker>,
    ) -> Result<(), IndexerError> {
        let known_root = |id: &str| {
            self.inner
                .store
                .read()?
                .get_root(id)?
                .ok_or(IndexerError::InvalidScope)
        };
        match scope {
            ReindexScope::All => {
                let roots = self.inner.store.read()?.list_roots()?;
                if roots.is_empty() {
                    return Err(IndexerError::InvalidScope);
                }
                self.reindex_roots(&roots, tracker)
            }
            ReindexScope::Root(id) => {
                let root = known_root(id)?;
                self.refuse_blocked(&root)?;
                self.reindex_roots(&[root], tracker)
            }
            ReindexScope::Path { root, rel_path } => {
                let root = known_root(root)?;
                self.refuse_blocked(&root)?;
                tracker.scanned(1);
                accept_path(
                    &self.inner,
                    &root,
                    rel_path,
                    JobTrigger::UserReindex,
                    self.inner.clock.now_ms(),
                    Some(tracker),
                )
            }
            // The reconcile owns this scope (SPEC-0007 §5.6).
            ReindexScope::MissingOnly => Ok(()),
        }
    }

    /// Walk each root. One that is out of reach does not stop the others: it
    /// keeps its entries and shows as a failed scan, as in a reconcile
    /// (SPEC-0007-R73). Only when no root could be read is that an error.
    fn reindex_roots(
        &self,
        roots: &[seeky_core::Root],
        tracker: &Arc<ScopeTracker>,
    ) -> Result<(), IndexerError> {
        let mut walked = false;
        let mut out_of_reach = None;
        for root in roots {
            if self.inner.control.exclusions.root(&root.id).blocked() {
                continue;
            }
            match walk_root(&self.inner, tracker, root) {
                Ok(()) => {
                    walked = true;
                    if !tracker.is_cancelled() {
                        self.inner.reconcile.mark_walked(&root.id);
                    }
                }
                Err(error @ IndexerError::Io(_)) => {
                    tracker.folders_failed(1);
                    out_of_reach = Some(error);
                }
                Err(_) if self.inner.store.read()?.get_root(&root.id)?.is_none() => {
                    // The user removed this folder meanwhile. The others go on.
                    tracker.drop_keys(|key| key.root_id == root.id);
                }
                Err(error) => return Err(error),
            }
        }
        let failed = out_of_reach
            .is_some()
            .then_some(seeky_core::JobErrorKind::Io);
        self.inner.reconcile.note_reindex(failed);
        match out_of_reach {
            Some(error) if !walked => Err(error),
            _ => Ok(()),
        }
    }

    /// A folder whose exclusions cannot be read is not indexed (SPEC-0007-R70).
    fn refuse_blocked(&self, root: &seeky_core::Root) -> Result<(), IndexerError> {
        if self.inner.control.exclusions.root(&root.id).blocked() {
            return Err(IndexerError::ExclusionsUnreadable);
        }
        Ok(())
    }

    /// One-time startup backfill (ADR-0087, SPEC-0006-R58, Decision D1):
    /// scans only indexed text-class files whose stored passages contain
    /// `U+FFFD` or whose `lossy_replacements > 0`, flags and enqueues them in
    /// the fast lane, wakes the scheduler, and sets
    /// `store_meta['encoding_backfill_v1'] = '1'` so subsequent startups
    /// perform zero backfill work.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn reenqueue_encoding_candidates(&self) -> Result<usize, IndexerError> {
        let candidates = {
            let snapshot = self.inner.store.read()?;
            if !snapshot.encoding_backfill_needed()? {
                return Ok(0);
            }
            let text_exts: Vec<&str> = seeky_core::SUPPORTED_EXTENSIONS
                .iter()
                .filter(|entry| is_text_encoding_format(entry.format))
                .map(|entry| entry.extension)
                .collect();
            snapshot.encoding_backfill_candidates(&text_exts, usize::MAX)?
        };

        let enqueued = candidates.len();
        if !candidates.is_empty() {
            let now_ms = self.inner.clock.now_ms();
            for chunk in candidates.chunks(500) {
                let mut file_ids = Vec::with_capacity(chunk.len());
                let mut jobs = Vec::with_capacity(chunk.len());
                for (file_id, root_id, rel_path) in chunk {
                    file_ids.push(*file_id);
                    jobs.push(NewJob {
                        root_id: root_id.clone(),
                        rel_path: seeky_core::RelPath(rel_path.clone()),
                        lane: Lane::Fast,
                        generation: GenerationId(0),
                        priority: seeky_core::BAND_RECONCILE,
                        trigger: JobTrigger::Reconcile,
                        enqueued_at_ms: now_ms,
                    });
                }
                self.inner
                    .store
                    .writer()
                    .submit(WriteCommand::PrepareEncodingBackfill { file_ids, jobs })?
                    .wait()?;
            }
            self.inner.control.wake();
        }
        self.inner
            .store
            .writer()
            .submit(WriteCommand::MarkEncodingBackfillDone)?
            .wait()?;
        tracing::info!(
            target: "seeky::startup",
            step = "encoding_backfill",
            enqueued,
        );
        Ok(enqueued)
    }

    /// One-time startup backfill (ADR-0090, SPEC-0008-R35): re-enqueues, at
    /// the reconcile band, every document- or code-class file whose fast job
    /// was skipped as `Empty` with no passage, so a short document the old
    /// floor dropped is indexed without a full re-index. Images are never
    /// selected. A skipped file keeps a partial (`HardSkip`) coverage row, which
    /// already bypasses the unchanged-signature replay guard, so the re-armed
    /// job re-extracts it; a file that is still textless re-skips as `Empty`.
    /// Sets `store_meta['short_document_backfill_v1'] = '1'` so later startups
    /// do no backfill work.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn reenqueue_short_document_candidates(&self) -> Result<usize, IndexerError> {
        let candidates = {
            let snapshot = self.inner.store.read()?;
            if !snapshot.short_document_backfill_needed()? {
                return Ok(0);
            }
            let exts: Vec<&str> = seeky_core::SUPPORTED_EXTENSIONS
                .iter()
                .filter(|entry| entry.class != seeky_core::FileClass::Image)
                .map(|entry| entry.extension)
                .collect();
            snapshot.short_document_backfill_candidates(&exts)?
        };

        let enqueued = candidates.len();
        if !candidates.is_empty() {
            let now_ms = self.inner.clock.now_ms();
            for chunk in candidates.chunks(500) {
                let jobs = chunk
                    .iter()
                    .map(|(_, root_id, rel_path)| NewJob {
                        root_id: root_id.clone(),
                        rel_path: seeky_core::RelPath(rel_path.clone()),
                        lane: Lane::Fast,
                        generation: GenerationId(0),
                        priority: seeky_core::BAND_RECONCILE,
                        trigger: JobTrigger::Reconcile,
                        enqueued_at_ms: now_ms,
                    })
                    .collect();
                self.inner
                    .store
                    .writer()
                    .submit(WriteCommand::EnqueueJobs(jobs))?
                    .wait()?;
            }
            self.inner.control.wake();
        }
        self.inner
            .store
            .writer()
            .submit(WriteCommand::MarkShortDocumentBackfillDone)?
            .wait()?;
        tracing::info!(
            target: "seeky::startup",
            step = "short_document_backfill",
            enqueued,
        );
        Ok(enqueued)
    }

    /// The writer leaves a repair undone while the pages are unchecked, and the
    /// end of their check starts the repairs again (SPEC-0007-R64).
    fn may_repair(&self) -> bool {
        !self.is_stopping() && !self.inner.store.page_check_pending()
    }

    /// One-time repair of an older index (SPEC-0006-R71): each file gets the
    /// identity of the text that the index holds, from the stored passages. It
    /// writes one batch at a time, so a commit of the indexer waits only
    /// briefly, and what an exit leaves undone follows the next open.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn repair_file_identities(&self) -> Result<(), IndexerError> {
        while self.may_repair() && self.inner.store.read()?.file_identity_repair_needed()? {
            self.inner
                .store
                .writer()
                .submit(WriteCommand::RepairFileIdentities {
                    max_files: seeky_store::FILE_IDENTITY_BATCH,
                })?
                .wait()?;
        }
        Ok(())
    }

    /// Remove the vectors that an older version made of data files
    /// (SPEC-0006-R81). One transaction at a time, so that waiting writes go
    /// between them; what an exit leaves undone follows the next open.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub(crate) fn remove_data_vectors(&self) -> Result<(), IndexerError> {
        while self.may_repair()
            && self
                .inner
                .store
                .remove_data_vectors(seeky_store::DATA_VECTOR_BATCH)?
        {}
        Ok(())
    }

    /// Take files that a rule leaves out of the index, while `wanted` holds.
    /// Returns how many left.
    pub(crate) fn remove_files(
        &self,
        root: &seeky_core::Root,
        rel_paths: &[String],
        wanted: impl Fn() -> bool,
    ) -> Result<usize, IndexerError> {
        let inner = &self.inner;
        remove_files(&inner.store, &inner.control, root, rel_paths, &[], wanted)
    }

    /// Queue jobs that no caller waits for.
    pub(crate) fn queue_jobs(&self, jobs: Vec<NewJob>) -> seeky_store::Result<()> {
        queue_jobs(&self.inner.store, &self.inner.control, jobs, None)
    }

    /// Nobody waits for the jobs of a removed root, and no lane goes on with one.
    pub(crate) fn on_root_removed(&self, root_id: &str) {
        self.inner.forget_jobs(|key| key.root_id == root_id);
    }

    /// A cheap status snapshot (SPEC-0007-R14).
    ///
    /// It reads the committed job rows and counters only: no user file, no
    /// extractor, and no index backend.
    pub fn status(&self) -> IndexStatus {
        let StoredStatus {
            backlog,
            queued_since,
            coverage,
        } = self.inner.stored_status().unwrap_or_default();
        let reconcile = self.inner.reconcile.state();
        IndexStatus {
            governor: self.inner.governor.status(),
            lanes: self.lanes_from(&backlog, &reconcile),
            coverage,
            cache: self.inner.metrics.counters(),
            reconcile,
            queued_since_ms: queued_since,
        }
    }

    /// The lanes of [`Self::status`] without the coverage, for callers that only
    /// need backlog and activity.
    pub(crate) fn lanes(&self) -> [LaneStatus; 3] {
        let backlog = self
            .inner
            .store
            .read()
            .and_then(|snapshot| snapshot.job_backlog())
            .unwrap_or_default();
        self.lanes_from(&backlog, &self.inner.reconcile.state())
    }

    fn lanes_from(
        &self,
        backlog: &[seeky_core::JobBacklog; 3],
        reconcile: &seeky_core::ReconcileState,
    ) -> [LaneStatus; 3] {
        let mut in_flight = [0_u64; 3];
        if let Ok(ids) = self.inner.in_flight.lock() {
            for (lane, _) in ids.values() {
                in_flight[lane_slot(*lane)] += 1;
            }
        }
        let now_ms = self.inner.clock.now_ms();
        let (throughput, steady) = self
            .inner
            .rates
            .lock()
            .map(|meters| {
                (
                    [0, 1, 2].map(|index| meters[index].per_second(now_ms)),
                    [0, 1, 2].map(|index| meters[index].steady_per_second(now_ms)),
                )
            })
            .unwrap_or(([0.0; 3], [None; 3]));
        let ready = |index: usize| {
            backlog[index]
                .pending
                .saturating_sub(backlog[index].in_backoff)
        };
        let mut lanes = [
            LaneStatus::idle(Lane::Fast),
            LaneStatus::idle(Lane::Semantic),
            LaneStatus::idle(Lane::Visual),
        ];
        for (index, lane) in Lane::ALL.into_iter().enumerate() {
            // One copy of the slot, and no model is asked (SPEC-0007-R76).
            let work = self.inner.control.activity(lane);
            // The fast lane runs no model.
            let processor = if lane == Lane::Fast {
                (in_flight[index] > 0).then_some(Processor::Cpu)
            } else {
                work.and_then(|work| work.processor)
            };
            lanes[index] = LaneStatus {
                lane,
                pending: backlog[index].pending,
                in_flight: in_flight[index],
                failed: backlog[index].failed,
                throughput_per_s: throughput[index],
                eta_s: None,
                paused: None,
                activity: work.map(|work| work.activity),
                processor,
            };
            lanes[index] = self.inner.governor.lane_status(lane, lanes[index]);
            if lane == Lane::Semantic && in_flight[index] == 0 && self.inner.room.build_waits() {
                lanes[index]
                    .paused
                    .get_or_insert(seeky_core::PauseReason::DiskFull);
            }
            // A paused lane drains nothing, whatever it did a moment ago.
            if lanes[index].paused.is_some() {
                lanes[index].throughput_per_s = 0.0;
            }
            // The estimate is the jobs ready now over a steady measured rate,
            // and only while the backlog is final (SPEC-0007-R44).
            if eta_offered(lane, lanes[index].paused.is_some(), reconcile, ready(0)) {
                lanes[index].eta_s = eta_seconds(ready(index), steady[index]);
            }
        }
        lanes
    }

    /// Quiesce the lanes for a speed test and wait up to `timeout` for the
    /// in-flight windows to yield (SPEC-0012-R60). The returned guard releases
    /// the lanes on drop; `true` means the wait expired with work still in
    /// flight, and the test runs anyway.
    pub(crate) fn begin_benchmark(
        &self,
        timeout: Duration,
    ) -> (super::BenchmarkQuiesceGuard, bool) {
        let guard = self.inner.control.begin_benchmark_quiesce();
        let deadline = Instant::now() + timeout;
        loop {
            let heard = self.inner.control.heard();
            if self
                .inner
                .in_flight
                .lock()
                .map(|ids| ids.is_empty())
                .unwrap_or(true)
            {
                return (guard, false);
            }
            if Instant::now() >= deadline {
                return (guard, true);
            }
            self.inner
                .control
                .wait_past(heard, Duration::from_millis(5));
        }
    }

    /// Stop the lanes within `budget` (SPEC-0007-R38, §5.7).
    pub fn shutdown(&self, budget: Duration) -> ShutdownReport {
        self.inner.control.stop();
        // Nobody finishes a scope any more, so whoever waits for one goes on.
        self.cancel(&ReindexScope::All);
        // A full queue wakes the ingest thread too, which then sees the stop.
        let _ = self.inner.intake.try_send(Intake::Stop);
        let _ = self.inner.disk.send(None);
        self.inner.reconcile.cancel();
        self.inner.reconcile.drop_owed_run();
        let abandoned = u64::try_from(
            self.inner
                .in_flight
                .lock()
                .map(|ids| ids.len())
                .unwrap_or(0),
        )
        .unwrap_or(0);
        let deadline = Instant::now() + budget;
        let mut completed = true;
        let threads = self
            .inner
            .threads
            .lock()
            .map(|mut threads| std::mem::take(&mut *threads))
            .unwrap_or_default();
        for thread in threads {
            while !thread.is_finished() {
                if Instant::now() >= deadline {
                    completed = false;
                    break;
                }
                self.inner
                    .control
                    .wait_past(self.inner.control.heard(), Duration::from_millis(5));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        let _ = self.inner.reconcile.wait_for_idle(left);
        ShutdownReport {
            completed,
            abandoned,
        }
    }
}
/// Whether cancelling `requested` also cancels `scope`.
fn scope_covers(requested: &ReindexScope, scope: &ReindexScope) -> bool {
    match requested {
        ReindexScope::All => true,
        ReindexScope::Root(root) => match scope {
            ReindexScope::All => false,
            ReindexScope::Root(other) => other == root,
            ReindexScope::Path {
                root: path_root, ..
            } => path_root == root,
            ReindexScope::MissingOnly => false,
        },
        ReindexScope::Path { root, rel_path } => {
            matches!(scope, ReindexScope::Path { root: other_root, rel_path: other } if other_root == root && other == rel_path)
        }
        ReindexScope::MissingOnly => matches!(scope, ReindexScope::MissingOnly),
    }
}

fn ingest_loop(inner: &Arc<Inner>, receiver: &Receiver<Intake>) {
    while let Ok(message) = receiver.recv() {
        inner.governor.place_this_thread();
        match message {
            Intake::Stop => break,
            // A walk of every folder follows when there is room (R33).
            Intake::Change(_) | Intake::Move(_) if inner.reconcile.no_room() => {}
            Intake::Change(change) => {
                if inner.control.is_stopping() {
                    break;
                }
                if let Err(error) = ingest_change(inner, change) {
                    tracing::warn!(error = ?error, "watcher change ingest failed");
                    inner.events.emit(IndexerEvent::Progress {
                        lane: Lane::Fast,
                        done: 0,
                        total: 0,
                    });
                }
                inner.control.wake();
            }
            Intake::Barrier(reached) => {
                let _ = reached.send(());
            }
            Intake::Move(change) => {
                if inner.control.is_stopping() {
                    break;
                }
                if let Err(error) = move_path(inner, &change) {
                    tracing::warn!(error = ?error, "watcher move ingest failed");
                }
                inner.control.wake();
            }
        }
    }
}

/// Apply the ingress gate and the signature guard, then enqueue (§5.2).
fn ingest_change(inner: &Arc<Inner>, change: FileChangeEvent) -> Result<(), IndexerError> {
    if !change.rel_path.is_safe_root_relative() {
        return Err(IndexerError::InvalidRelPath);
    }
    if let ChangeKind::Renamed { from } = &change.kind
        && !from.is_safe_root_relative()
    {
        return Err(IndexerError::InvalidRelPath);
    }
    let Some(root) = inner.store.read()?.get_root(&change.root_id)? else {
        return Ok(());
    };
    match change.kind {
        ChangeKind::Removed => {
            remove_path(inner, &root, &change.rel_path)?;
            Ok(())
        }
        ChangeKind::Renamed { from } => {
            rename_path(inner, &root, &from, &change.rel_path, change.observed_at_ms)
        }
        ChangeKind::Created | ChangeKind::Modified => accept_path(
            inner,
            &root,
            &change.rel_path,
            JobTrigger::Watcher,
            change.observed_at_ms,
            None,
        ),
    }
}

/// R52: a watched rename inside one root. An unchanged file with the same
/// extension keeps its row (`FileId`, passages, vectors, OCR rows) and costs
/// no extraction and no embedding; anything else is a removal plus a create.
fn rename_path(
    inner: &Arc<Inner>,
    root: &seeky_core::Root,
    from: &RelPath,
    to: &RelPath,
    observed_at_ms: i64,
) -> Result<(), IndexerError> {
    let root_path = std::path::Path::new(&root.path);
    let to_path = absolute_path(&root.path, to.as_str());
    let Ok(metadata) = crate::indexer::local_metadata(root_path, &to_path) else {
        // The new file is gone again, or nothing can be read about it now.
        remove_path(inner, root, from)?;
        return accept_path(inner, root, to, JobTrigger::Watcher, observed_at_ms, None);
    };
    if inner.control.exclusions.root(&root.id).blocked() {
        // Nothing new is taken in; the old path is gone all the same.
        return remove_path(inner, root, from);
    }
    if metadata.is_dir() {
        return rename_folder(inner, root, from, to, observed_at_ms);
    }
    if !path_accepted(inner, root, to) {
        // R40/R42: renamed to an extension the index does not take.
        remove_path(inner, root, from)?;
        return Ok(());
    }
    let observed = FileSignature::from_metadata(&metadata);
    let from_path = absolute_path(&root.path, from.as_str());
    let (file, waiting) = {
        let snapshot = inner.store.read()?;
        let unchanged = snapshot.document_signature(&from_path)? == Some(observed);
        let file = snapshot
            .file_id_by_rel_path(&root.id, from.as_str())?
            .filter(|_| unchanged && same_extension(from, to));
        let waiting = waiting_jobs(
            inner,
            &snapshot,
            (&root.id, from),
            (root, to),
            observed_at_ms,
            Some(observed),
        )?;
        (file, waiting)
    };
    let Some(id) = file else {
        remove_path(inner, root, from)?;
        return accept_path(inner, root, to, JobTrigger::Watcher, observed_at_ms, None);
    };
    inner
        .store
        .writer()
        .submit(WriteCommand::RenameFile {
            id,
            rel_path: to.as_str().to_string(),
            path: to_path.to_string_lossy().to_string(),
        })?
        .wait()?;
    // The old path's waiting jobs end as vanished; its row has already moved.
    remove_path(inner, root, from)?;
    arm_again(inner, waiting)
}

/// R52: a file moved between two indexed roots. An unchanged file with the
/// same extension keeps its row and moves to the new root; anything else, a
/// destination the new root does not accept included, is a removal from the
/// old root plus a create in the new one.
fn move_path(inner: &Arc<Inner>, change: &CrossRootMove) -> Result<(), IndexerError> {
    if !change.from.is_safe_root_relative() || !change.to.is_safe_root_relative() {
        return Err(IndexerError::InvalidRelPath);
    }
    let (from_root, to_root) = {
        let snapshot = inner.store.read()?;
        (
            snapshot.get_root(&change.from_root)?,
            snapshot.get_root(&change.to_root)?,
        )
    };
    let (from, to, at) = (&change.from, &change.to, change.observed_at_ms);
    let (Some(from_root), Some(to_root)) = (from_root, to_root) else {
        return Ok(());
    };
    let to_path = absolute_path(&to_root.path, to.as_str());
    let metadata = crate::indexer::local_metadata(std::path::Path::new(&to_root.path), &to_path)
        .ok()
        .filter(std::fs::Metadata::is_file);
    let observed = metadata.as_ref().map(FileSignature::from_metadata);
    let (file, waiting) = match observed {
        Some(observed) if path_accepted(inner, &to_root, to) && same_extension(from, to) => {
            let snapshot = inner.store.read()?;
            let from_path = absolute_path(&from_root.path, from.as_str());
            let unchanged = snapshot.document_signature(&from_path)? == Some(observed);
            let file = snapshot
                .file_id_by_rel_path(&from_root.id, from.as_str())?
                .filter(|_| unchanged);
            let old = (from_root.id.as_str(), from);
            let waiting = waiting_jobs(inner, &snapshot, old, (&to_root, to), at, Some(observed))?;
            (file, waiting)
        }
        _ => (None, Vec::new()),
    };
    let Some(id) = file else {
        remove_path(inner, &from_root, from)?;
        return accept_path(inner, &to_root, to, JobTrigger::Watcher, at, None);
    };
    inner
        .store
        .writer()
        .submit(WriteCommand::MoveFile {
            id,
            root_id: to_root.id.clone(),
            rel_path: to.as_str().to_string(),
            path: to_path.to_string_lossy().to_string(),
        })?
        .wait()?;
    // The old root's waiting jobs for the path end as vanished; the row has
    // moved.
    remove_path(inner, &from_root, from)?;
    arm_again(inner, waiting)
}

/// R52: a watched folder rename inside one root. Every file row under the
/// folder moves with it; files whose signature changed get a modify job, and
/// jobs that still waited are armed at the new path.
fn rename_folder(
    inner: &Arc<Inner>,
    root: &seeky_core::Root,
    from: &RelPath,
    to: &RelPath,
    observed_at_ms: i64,
) -> Result<(), IndexerError> {
    let (moved, mut waiting) = {
        let snapshot = inner.store.read()?;
        let mut waiting = std::collections::HashMap::new();
        for old in snapshot.pending_job_paths_under(&root.id, from.as_str())? {
            if let Some(new) = rebase_rel_path(&old, from.as_str(), to.as_str()) {
                let jobs = waiting_jobs(
                    inner,
                    &snapshot,
                    (&root.id, &RelPath(old.clone())),
                    (root, &RelPath(new)),
                    observed_at_ms,
                    None,
                )?;
                waiting.insert(old, jobs);
            }
        }
        (
            snapshot.file_rel_paths_under(&root.id, from.as_str())?,
            waiting,
        )
    };
    inner
        .store
        .writer()
        .submit(WriteCommand::RenamePrefix {
            root_id: root.id.clone(),
            from: from.as_str().to_string(),
            to: to.as_str().to_string(),
        })?
        .wait()?;
    remove_path(inner, root, from)?;
    let exclusions = inner.control.exclusions.root(&root.id);
    if exclusions.excludes(to.as_str(), true) {
        return remove_path(inner, root, to);
    }
    let mut settled = std::collections::HashSet::with_capacity(moved.len());
    for old in moved {
        let Some(new) = rebase_rel_path(&old, from.as_str(), to.as_str()) else {
            continue;
        };
        settled.insert(new.clone());
        let new = RelPath(new);
        if exclusions.excludes(new.as_str(), false) {
            // A rule names the new place, and the row has already moved there.
            remove_path(inner, root, &new)?;
        } else {
            arm_again(inner, waiting.remove(&old).unwrap_or_default())?;
            // A changed file is read again, whatever still waited.
            accept_path(inner, root, &new, JobTrigger::Watcher, observed_at_ms, None)?;
        }
    }
    // Files that no row brought along: new ones, and rows that were at the
    // destination before.
    let to_path = absolute_path(&root.path, to.as_str());
    let root_path = std::path::Path::new(&root.path);
    for file in crate::indexer::scan_root(root_path, &to_path, &exclusions) {
        let rel = rel_path_of(root_path, &file);
        if !settled.contains(rel.as_str()) {
            accept_path(inner, root, &rel, JobTrigger::Watcher, observed_at_ms, None)?;
        }
    }
    Ok(())
}

/// `old` moved from under `from` to under `to`, on a path-segment boundary.
fn rebase_rel_path(old: &str, from: &str, to: &str) -> Option<String> {
    if old == from {
        return Some(to.to_string());
    }
    let rest = old.strip_prefix(from)?.strip_prefix('/')?;
    Some(format!("{to}/{rest}"))
}

/// Whether the ingress gate takes this path (SPEC-0007-R40, R69, R70).
fn path_accepted(inner: &Arc<Inner>, root: &seeky_core::Root, rel_path: &RelPath) -> bool {
    let exclusions = inner.control.exclusions.root(&root.id);
    if exclusions.blocked() || exclusions.excludes(rel_path.as_str(), false) {
        return false;
    }
    match super::ingress::class_of_rel_path(rel_path.as_str()) {
        None => false,
        Some(super::ingress::FileClass::Code) => inner.code_indexing.load(Ordering::Acquire),
        Some(super::ingress::FileClass::Image) => inner.image_ocr.load(Ordering::Acquire),
        Some(super::ingress::FileClass::Document) => true,
    }
}

/// Whether a rename kept the normalized extension, so the stored extraction
/// still matches the format (SPEC-0007-R52).
fn same_extension(from: &RelPath, to: &RelPath) -> bool {
    let ext = |path: &RelPath| {
        std::path::Path::new(path.as_str())
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
    };
    ext(from) == ext(to)
}

/// The jobs of a renamed file that still waited under its old path, made for
/// the new one. Read them before the rename: it takes the ended jobs away.
fn waiting_jobs(
    inner: &Arc<Inner>,
    snapshot: &seeky_store::ReadSnapshot,
    (from_root, from): (&str, &RelPath),
    (to_root, to): (&seeky_core::Root, &RelPath),
    observed_at_ms: i64,
    observed: Option<FileSignature>,
) -> Result<Vec<NewJob>, IndexerError> {
    if !path_accepted(inner, to_root, to) {
        return Ok(Vec::new());
    }
    let band = band_of(JobTrigger::Watcher, observed_at_ms, observed);
    let jobs = new_jobs(inner, snapshot, &to_root.id, to, JobTrigger::Watcher, band)?;
    Ok(super::reconcile::jobs_to_arm_again(
        snapshot,
        (from_root, from.as_str()),
        jobs,
    )?)
}

/// Enqueue the jobs that a rename took from their old path.
fn arm_again(inner: &Arc<Inner>, jobs: Vec<NewJob>) -> Result<(), IndexerError> {
    if !jobs.is_empty() {
        queue_jobs(&inner.store, &inner.control, jobs, None)?;
    }
    Ok(())
}

/// The band of a change to a file with this signature, if it can be read now.
fn band_of(trigger: JobTrigger, observed_at_ms: i64, file: Option<FileSignature>) -> i32 {
    band_for_change(
        trigger,
        observed_at_ms,
        file.map(|signature| signature.modified_ns / 1_000_000),
        file.map(|signature| signature.size),
    )
}

/// One accepted change: stat, compare the committed signature, enqueue.
fn accept_path(
    inner: &Arc<Inner>,
    root: &seeky_core::Root,
    rel_path: &RelPath,
    trigger: JobTrigger,
    observed_at_ms: i64,
    tracker: Option<&ScopeTracker>,
) -> Result<(), IndexerError> {
    if !path_accepted(inner, root, rel_path) {
        // No job, no file row, no filename entry.
        return Ok(());
    }
    let path = absolute_path(&root.path, rel_path.as_str());
    let observed = match crate::indexer::local_metadata(Path::new(&root.path), &path) {
        Ok(metadata) if metadata.is_file() => Some(FileSignature::from_metadata(&metadata)),
        // A folder has taken its name.
        Ok(_) => return remove_path(inner, root, rel_path),
        Err(error) if crate::indexer::is_gone(&error) => {
            return remove_path(inner, root, rel_path);
        }
        // The lane tries again, or says why it cannot read the file (R10, R36).
        Err(_) => None,
    };
    let jobs = {
        let snapshot = inner.store.read()?;
        // A done row re-arms when the committed signature differs (§5.2).
        if observed.is_some() && snapshot.document_signature(&path)? == observed {
            return Ok(());
        }
        let band = band_of(trigger, observed_at_ms, observed);
        new_jobs(inner, &snapshot, &root.id, rel_path, trigger, band)?
    };
    if !jobs.is_empty() {
        queue_jobs(&inner.store, &inner.control, jobs, tracker)?;
    }
    Ok(())
}

/// The jobs one accepted path needs: the fast lane and, when the active text
/// generation has a space recipe, that generation's semantic lane.
fn new_jobs(
    inner: &Arc<Inner>,
    snapshot: &seeky_store::ReadSnapshot,
    root_id: &str,
    rel_path: &RelPath,
    trigger: JobTrigger,
    band: i32,
) -> Result<Vec<NewJob>, IndexerError> {
    Ok(super::reconcile::jobs_for(
        root_id,
        rel_path,
        trigger,
        band,
        super::reconcile::active_text(snapshot),
        inner.clock.now_ms(),
    ))
}

/// R42: drop every index entry of one path, bypassing the ingress gate. While
/// the added folder is out of reach its files stay (R73): Linux reports every
/// folder of an unmounted disk as removed.
fn remove_path(
    inner: &Arc<Inner>,
    root: &seeky_core::Root,
    rel_path: &RelPath,
) -> Result<(), IndexerError> {
    if check_in_reach(Path::new(&root.path)).is_err() {
        tracing::debug!("a change of a folder out of reach is not applied");
        return Ok(());
    }
    let path = absolute_path(&root.path, rel_path.as_str());
    // Only for the tracker's removed count; the writer re-reads the rows inside
    // the transaction so a lane that commits concurrently cannot resurrect one.
    let files = inner.store.read()?.file_ids_under_path(&root.id, &path)?;
    inner
        .store
        .writer()
        .submit(WriteCommand::RemovePath {
            root_id: root.id.clone(),
            rel_path: rel_path.as_str().to_string(),
        })?
        .wait()?;
    inner
        .control
        .scopes
        .tell(|tracker| tracker.removed(files.len()));
    // The path was a file or a folder.
    let below = format!("{}/", rel_path.as_str().trim_end_matches('/'));
    inner.forget_jobs(|key| {
        key.root_id == root.id && (key.rel_path == *rel_path || key.rel_path.0.starts_with(&below))
    });
    Ok(())
}

pub(super) fn absolute_path(root: impl AsRef<Path>, rel_path: &str) -> PathBuf {
    let mut path = root.as_ref().to_path_buf();
    for component in rel_path.split('/') {
        if !component.is_empty() {
            path.push(component);
        }
    }
    path
}

fn rel_path_of(root: &Path, path: &Path) -> RelPath {
    crate::indexer::relative_rel_path(root, path)
}

/// Walk one root as the reconcile does and enqueue only the differences; what
/// left the folder leaves the index (SPEC-0007-R41, §5.6).
///
/// # Errors
///
/// `Io` when the root is out of reach, and typed store errors.
fn walk_root(
    inner: &Arc<Inner>,
    tracker: &Arc<ScopeTracker>,
    root: &seeky_core::Root,
) -> Result<(), IndexerError> {
    let exclusions = inner.control.exclusions.root(&root.id);
    let walk = inner
        .reconcile
        .walk(root, &exclusions, &tracker.cancelled)?;
    tracker.scanned(walk.files.len());
    tracker.folders_failed(walk.unreadable.len());
    let goes_on = || !tracker.is_cancelled() && !inner.control.is_stopping();
    let stored = inner.store.read()?.reconcile_files(&root.id)?;
    let missing: Vec<String> = walk
        .missing(&stored)
        .into_iter()
        .map(|file| file.rel_path.clone())
        .collect();
    drop(stored);
    tracker.removed(remove_files(
        &inner.store,
        &inner.control,
        root,
        &missing,
        &walk.files,
        goes_on,
    )?);
    let mut unread =
        super::reconcile::unread_jobs(&inner.store.read()?, &root.id, inner.clock.now_ms())?;
    for files in walk.files.chunks(128) {
        if !goes_on() {
            return Ok(());
        }
        queue_changed(inner, tracker, root, files, &mut unread)?;
    }
    Ok(())
}

/// Queue those of the files in a folder's listing that are not in the index as
/// they are now, and the `unread` jobs of the others (SPEC-0007-R75).
fn queue_changed(
    inner: &Arc<Inner>,
    tracker: &Arc<ScopeTracker>,
    root: &seeky_core::Root,
    files: &[super::reconcile::ObservedFile],
    unread: &mut super::reconcile::JobsByPath,
) -> Result<(), IndexerError> {
    // The size and time in a folder's listing can be old for a file that is
    // open or has a second name, and the user asked for a full look.
    let observed = files
        .iter()
        .map(|file| {
            let path = Path::new(&file.path);
            let metadata = std::fs::metadata(path).ok();
            (
                path,
                RelPath(file.rel_path.clone()),
                metadata.as_ref().map(FileSignature::from_metadata),
            )
        })
        .collect::<Vec<_>>();
    let pending_jobs = {
        let snapshot = inner.store.read()?;
        let mut pending_jobs = Vec::with_capacity(observed.len() * 2);
        for (path, rel_path, observed) in observed {
            // The lane finds out why nothing can be read about a file (R36).
            if observed.is_some() && snapshot.document_signature(path)? == observed {
                match unread.remove(rel_path.as_str()) {
                    Some(jobs) => pending_jobs.extend(jobs),
                    None => tracker.unchanged(),
                }
                continue;
            }
            let trigger = JobTrigger::BulkScan;
            let band = band_of(trigger, inner.clock.now_ms(), observed);
            let jobs = new_jobs(inner, &snapshot, &root.id, &rel_path, trigger, band)?;
            pending_jobs.extend(jobs);
        }
        pending_jobs
    };
    if !pending_jobs.is_empty() {
        queue_jobs(&inner.store, &inner.control, pending_jobs, Some(tracker))?;
        inner.control.wake();
    }
    Ok(())
}

struct InFlightCommit {
    pending: seeky_store::Pending<seeky_core::ChangeSeq>,
    job: seeky_core::IndexJob,
    outcome: JobOutcome,
    ocr: Option<seeky_core::OcrJobSummary>,
    companions: Vec<(seeky_core::IndexJob, JobOutcome)>,
    partial: bool,
}

/// Whether `outcome` took `job` out of the pending queue.
///
/// A transient failure with attempts left is only deferred to a later retry
/// (the condition `run_job` defers on), so it is still pending.
fn left_queue(inner: &Inner, job: &seeky_core::IndexJob, outcome: JobOutcome) -> bool {
    !matches!(
        outcome,
        JobOutcome::Failed { reason, .. }
            if reason.is_transient() && job.attempts + 1 < inner.config.max_attempts
    )
}

/// The lane is done with these jobs for now. What is told about them is how they
/// ended: a job that waits for its next try has not (SPEC-0007 §5.2).
fn finalize_settled_jobs(
    inner: &Arc<Inner>,
    lane: Lane,
    job: &seeky_core::IndexJob,
    outcome: JobOutcome,
    ocr: Option<seeky_core::OcrJobSummary>,
    companions: &[(seeky_core::IndexJob, JobOutcome)],
) {
    if lane == Lane::Semantic
        && (matches!(outcome, JobOutcome::Done { .. })
            || companions
                .iter()
                .any(|(_, o)| matches!(o, JobOutcome::Done { .. })))
    {
        let _ = crate::generations::try_promote(&inner.store);
    }
    if let Ok(mut ids) = inner.in_flight.lock() {
        ids.remove(&job.id);
        for (comp, _) in companions {
            ids.remove(&comp.id);
        }
    }
    let companions = companions
        .iter()
        .map(|(job, outcome)| (job, *outcome, None));
    let (again, settled): (Vec<_>, Vec<_>) = std::iter::once((job, outcome, ocr))
        .chain(companions)
        .filter(|(job, outcome, _)| left_queue(inner, job, *outcome))
        .partition(|(job, _, _)| renewed(inner, job));
    for (job, _, _) in again {
        give_back(inner, job);
    }
    // Throughput is in wall-clock time, so the figure divides into `pending`
    // (SPEC-0007-R43).
    if !settled.is_empty()
        && let Ok(mut meters) = inner.rates.lock()
    {
        meters[lane_slot(lane)].settle(
            inner.clock.now_ms(),
            u32::try_from(settled.len()).unwrap_or(u32::MAX),
        );
    }
    for (job, outcome, ocr) in settled {
        inner
            .events
            .emit(IndexerEvent::JobFinished { lane, outcome, ocr });
        inner.job_ended(job, outcome);
    }
}

/// Whether the job of this run waits again under another number, because its
/// file was committed again (SPEC-0009-R40). The run then ends nothing.
fn renewed(inner: &Inner, job: &seeky_core::IndexJob) -> bool {
    job.lane == Lane::Semantic
        && inner.store.read().is_ok_and(|snapshot| {
            matches!(
                snapshot
                    .job_row(&job.root_id, job.rel_path.as_str(), job.lane, job.generation)
                    .ok()
                    .flatten(),
                Some(row) if row.id != job.id && row.state == seeky_core::JobState::Pending
            )
        })
}

fn job_still_pending(snapshot: &seeky_store::ReadSnapshot, job: &seeky_core::IndexJob) -> bool {
    matches!(
        snapshot
            .job_row(
                &job.root_id,
                job.rel_path.as_str(),
                job.lane,
                job.generation,
            )
            .ok()
            .flatten(),
        Some(row) if row.id == job.id && row.state == seeky_core::JobState::Pending
    )
}

/// Write how a job ended, or when it is tried again. `None`: the store did not take
/// it, so the job is as it was.
fn write_outcome(
    inner: &Inner,
    job: &seeky_core::IndexJob,
    outcome: JobOutcome,
) -> Option<JobOutcome> {
    let (outcome, command) = match outcome {
        JobOutcome::Failed { reason, .. } if !left_queue(inner, job, outcome) => {
            let attempts = job.attempts + 1;
            let command = WriteCommand::DeferJob {
                id: job.id,
                attempts,
                not_before_ms: inner.clock.now_ms() + backoff_ms(inner.config, job, attempts),
                reason,
            };
            (JobOutcome::Failed { reason, attempts }, command)
        }
        _ => (
            outcome,
            WriteCommand::FinishJob {
                id: job.id,
                outcome,
            },
        ),
    };
    written(inner, command).then_some(outcome)
}

fn written(inner: &Inner, command: WriteCommand) -> bool {
    let written = inner.store.writer().submit(command);
    written.and_then(seeky_store::Pending::wait).is_ok()
}

/// The lane gives a job back that is not over. When the job left the queue with
/// its file meanwhile, there is nothing to hold back any more.
fn give_back(inner: &Arc<Inner>, job: &seeky_core::IndexJob) {
    if let Ok(mut ids) = inner.in_flight.lock() {
        ids.remove(&job.id);
    }
    let key = JobKey::of(job);
    if inner.control.is_cancelled(&key)
        && inner
            .store
            .read()
            .is_ok_and(|snapshot| !job_still_pending(&snapshot, job))
    {
        inner.control.uncancel(&key);
    }
}

/// Wait a moment after the lane gave a job back that is ready to run again: what
/// interrupted it may not be over.
fn pause_interrupted(inner: &Inner, lane: Lane) {
    let pause = INTERRUPTED_PAUSE_MS.min(inner.config.longest_sleep_ms[lane_slot(lane)]);
    inner
        .control
        .wait_past(inner.control.heard(), Duration::from_millis(pause));
}

fn flush_commit(inner: &Arc<Inner>, lane: Lane, slot: &mut Option<InFlightCommit>) {
    let Some(commit) = slot.take() else {
        return;
    };
    match tracing::debug_span!("index.commit.wait").in_scope(|| commit.pending.wait()) {
        Ok(_) => {
            if commit.partial {
                give_back(inner, &commit.job);
                for (comp, _) in &commit.companions {
                    give_back(inner, comp);
                }
                return;
            }
            // A superseded CommitEmbeddings batch leaves its jobs pending in
            // SQLite so the lane re-embeds the replaced passages. Never emit
            // JobFinished or resolve ScopeTracker for jobs that are still
            // pending.
            let snapshot = inner.store.read().ok();
            let head_pending = snapshot
                .as_ref()
                .is_some_and(|snap| job_still_pending(snap, &commit.job));
            let mut settled_companions = Vec::with_capacity(commit.companions.len());
            for (comp, comp_outcome) in &commit.companions {
                let comp_pending = snapshot
                    .as_ref()
                    .is_some_and(|snap| job_still_pending(snap, comp));
                if !comp_pending {
                    settled_companions.push((comp.clone(), *comp_outcome));
                }
            }
            if head_pending {
                if let Ok(mut ids) = inner.in_flight.lock() {
                    ids.remove(&commit.job.id);
                    for (comp, _) in &commit.companions {
                        ids.remove(&comp.id);
                    }
                }
                if !settled_companions.is_empty() {
                    let (first_comp, first_outcome) = settled_companions.remove(0);
                    finalize_settled_jobs(
                        inner,
                        lane,
                        &first_comp,
                        first_outcome,
                        None,
                        &settled_companions,
                    );
                }
                return;
            }
            if let Ok(mut ids) = inner.in_flight.lock() {
                for (comp, _) in &commit.companions {
                    ids.remove(&comp.id);
                }
            }
            finalize_settled_jobs(
                inner,
                lane,
                &commit.job,
                commit.outcome,
                commit.ocr,
                &settled_companions,
            );
        }
        Err(error) => {
            tracing::warn!(error = %error, "overlapped semantic commit failed");
            if matches!(error, seeky_store::StoreError::StaleJob) {
                if let Ok(mut ids) = inner.in_flight.lock() {
                    ids.remove(&commit.job.id);
                    for (comp, _) in &commit.companions {
                        ids.remove(&comp.id);
                    }
                }
                let stale_outcome = JobOutcome::Skipped {
                    reason: seeky_core::JobErrorKind::Vanished,
                };
                let jobs = std::iter::once(&commit.job);
                for job in jobs.chain(commit.companions.iter().map(|(job, _)| job)) {
                    if renewed(inner, job) {
                        give_back(inner, job);
                    } else {
                        inner.job_ended(job, stale_outcome);
                    }
                }
                return;
            }
            let reason = super::store_error_kind(&error);
            let companions = commit.companions.iter().map(|(job, _)| (job, None));
            let mut given_back = false;
            for (job, ocr) in std::iter::once((&commit.job, commit.ocr)).chain(companions) {
                let failed = JobOutcome::Failed {
                    reason,
                    attempts: job.attempts,
                };
                let written = (!error.is_out_of_room())
                    .then(|| write_outcome(inner, job, failed))
                    .flatten();
                if let Some(outcome) = written {
                    finalize_settled_jobs(inner, lane, job, outcome, ocr, &[]);
                } else {
                    give_back(inner, job);
                    given_back = true;
                }
            }
            if given_back {
                pause_interrupted(inner, lane);
            }
        }
    }
}

fn lane_loop(inner: &Arc<Inner>, lane: Lane) {
    let span = tracing::info_span!("index.lane", lane = lane.as_str());
    let _entered = span.enter();
    let mut in_flight_commit: Option<InFlightCommit> = None;
    let mut fast_prefetch: (u64, std::collections::VecDeque<seeky_core::IndexJob>) =
        (u64::MAX, std::collections::VecDeque::new());
    let mut unannounced: Option<Unannounced> = None;
    loop {
        // Before everything that a wake-up can be about (ADR-0102).
        let heard = inner.control.heard();
        inner.governor.place_this_thread();
        if inner.control.is_stopping() {
            flush_commit(inner, lane, &mut in_flight_commit);
            break;
        }
        // Dynamic host-RAM memory ceiling + host available-RAM guard (ADR-0071,
        // SPEC-0007-R31/R50/R55). Search holds no governor token, so it never waits.
        if lane != Lane::Fast {
            let snap = inner.memory.snapshot();
            if let Some((seeky_core::PauseReason::MemoryPressure, entered)) =
                inner.governor.observe_memory_snapshot(snap)
            {
                let ceiling_mb = inner.governor.effective_memory_ceiling_bytes() / (1024 * 1024);
                let rss_mb = snap.process_used_bytes / (1024 * 1024);
                let host_avail_mb = snap.host_available_bytes / (1024 * 1024);
                if entered {
                    tracing::info!(
                        target: "seeky_engine::diagnostics",
                        event = "memory_pressure.entered",
                        rss_mb,
                        ceiling_mb,
                        host_avail_mb,
                        "memory pressure pause entered"
                    );
                } else {
                    tracing::info!(
                        target: "seeky_engine::diagnostics",
                        event = "memory_pressure.resumed",
                        reason = "recovered",
                        rss_mb,
                        host_avail_mb,
                        batch_scale = inner.governor.indexing_batch_scale(),
                        "memory pressure pause cleared"
                    );
                }
            }
        }
        // Power is read at most once a second across all lanes: AC
        // loss ends full speed and the battery policy pauses the semantic
        // lane (SPEC-0007-R5, §5.8, WP-8.5).
        inner.governor.poll_power();
        let index = lane_slot(lane);
        let held = hold(inner, lane);
        if held == Some(Hold::Pause) {
            flush_commit(inner, lane, &mut in_flight_commit);
            fast_prefetch.1.clear();
            let mut resumed_now = false;
            if lane == Lane::Semantic
                && inner
                    .governor
                    .lane_has_pause(lane, seeky_core::PauseReason::MemoryPressure)
            {
                loop {
                    let snap = inner.memory.snapshot();
                    match inner
                        .governor
                        .memory_pressure_step(snap, inner.control.query_active())
                    {
                        super::governor::MemoryPressureAction::Relieve(stage) => {
                            let before_rss_mb = snap.process_used_bytes / (1024 * 1024);
                            inner.executor.on_memory_pressure_stage(lane, stage);
                            let after = inner.memory.snapshot();
                            let after_rss_mb = after.process_used_bytes / (1024 * 1024);
                            let freed_mb = before_rss_mb.saturating_sub(after_rss_mb);
                            let host_avail_mb = after.host_available_bytes / (1024 * 1024);
                            tracing::info!(
                                target: "seeky_engine::diagnostics",
                                event = "memory_pressure.relief",
                                stage = stage.as_str(),
                                before_rss_mb,
                                after_rss_mb,
                                freed_mb,
                                host_avail_mb,
                                "memory pressure relief stage executed"
                            );
                        }
                        super::governor::MemoryPressureAction::ResumeRecovered => {
                            let rss_mb = snap.process_used_bytes / (1024 * 1024);
                            let host_avail_mb = snap.host_available_bytes / (1024 * 1024);
                            tracing::info!(
                                target: "seeky_engine::diagnostics",
                                event = "memory_pressure.resumed",
                                reason = "recovered",
                                rss_mb,
                                host_avail_mb,
                                batch_scale = inner.governor.indexing_batch_scale(),
                                "memory pressure recovered after relief"
                            );
                            resumed_now = true;
                            break;
                        }
                        super::governor::MemoryPressureAction::ResumeCrawl => {
                            let rss_mb = snap.process_used_bytes / (1024 * 1024);
                            let host_avail_mb = snap.host_available_bytes / (1024 * 1024);
                            tracing::info!(
                                target: "seeky_engine::diagnostics",
                                event = "memory_pressure.resumed",
                                reason = "crawl_cooldown",
                                rss_mb,
                                host_avail_mb,
                                batch_scale = inner.governor.indexing_batch_scale(),
                                "memory pressure cooldown expired; granting crawl micro-window"
                            );
                            resumed_now = true;
                            break;
                        }
                        super::governor::MemoryPressureAction::WaitCooldown
                        | super::governor::MemoryPressureAction::NotPaused => {
                            break;
                        }
                    }
                }
            }
            if resumed_now {
                continue;
            }
            inner.executor.on_idle(lane);
            unannounced = rest(inner, lane, heard, Rest::Held);
            continue;
        }
        // A speed test holds the lanes without presenting as the user's pause
        // (SPEC-0012-R60): no new job is claimed until the guard drops.
        if held == Some(Hold::SpeedTest) {
            flush_commit(inner, lane, &mut in_flight_commit);
            fast_prefetch.1.clear();
            unannounced = rest(inner, lane, heard, Rest::Held);
            continue;
        }
        if lane == Lane::Fast {
            diagnostics_tick(inner);
        }
        if lane != Lane::Fast && inner.control.query_active() {
            flush_commit(inner, lane, &mut in_flight_commit);
        }
        let claiming = tracing::debug_span!("index.claim").entered();
        let claimed = if lane == Lane::Fast {
            claim_fast(inner, &mut fast_prefetch)
        } else {
            claim(inner, lane)
        };
        drop(claiming);
        let job = match claimed {
            Ok(job) => job,
            Err(error) => {
                tracing::debug!(error = ?error, "the job queue could not be read");
                flush_commit(inner, lane, &mut in_flight_commit);
                unannounced = rest(inner, lane, heard, Rest::Unread);
                continue;
            }
        };
        let Some(job) = job else {
            if in_flight_commit.is_some() {
                // What it leaves pending was hidden from the look above, and its
                // commit may have been announced before that look.
                flush_commit(inner, lane, &mut in_flight_commit);
                continue;
            }
            if lane == Lane::Semantic && build_tick(inner) {
                continue;
            }
            mark_drained(inner, lane);
            inner.executor.on_idle(lane);
            if lane == Lane::Semantic {
                cache_sweep_tick(inner);
                merge_tick(inner);
                vacuum_tick(inner);
                stamp_tick(inner);
            }
            unannounced = rest(inner, lane, heard, Rest::Drained);
            continue;
        };
        // A pause can begin after the look above, and a job can be queued after
        // it. A job that the claim saw was queued before this second look, so
        // this one sees that pause. A claim is only the id: nothing to store.
        if hold(inner, lane).is_some() {
            if let Ok(mut ids) = inner.in_flight.lock() {
                ids.remove(&job.id);
            }
            continue;
        }
        if let Some(sleep) = unannounced.take() {
            report_missed_wake(inner, lane, &job, sleep);
        }
        clear_drained(inner, lane);
        if let Ok(mut meters) = inner.rates.lock() {
            meters[index].start(inner.clock.now_ms());
        }
        run_job(inner, lane, &job, &mut in_flight_commit);
        if lane == Lane::Semantic && inner.governor.is_crawl_mode() {
            flush_commit(inner, lane, &mut in_flight_commit);
            inner
                .governor
                .note_indexing_window_completed_snapshot(inner.memory.snapshot());
        }
    }
}

/// What keeps a lane from taking a job.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Hold {
    /// The user's pause, a pause of this lane, or a full disk.
    Pause,
    /// A speed test (SPEC-0012-R60).
    SpeedTest,
}

/// Asked before and after each claim, so it copies nothing: `paused_by_user` is
/// the paused mode without a clone of the governor status.
fn hold(inner: &Inner, lane: Lane) -> Option<Hold> {
    // Before the pauses: a full disk pauses the lanes a moment after its refusal,
    // and only then the store takes writes again (R33).
    let refused = inner.store.writes_paused();
    if inner.governor.paused_by_user()
        || inner.governor.lane_pauses()[lane_slot(lane)].is_some()
        || refused
    {
        Some(Hold::Pause)
    } else if inner.control.benchmark_quiesced() {
        Some(Hold::SpeedTest)
    } else {
        None
    }
}

/// How soon a job that was interrupted is tried again.
const INTERRUPTED_PAUSE_MS: u64 = 50;
/// How often a lane that is paused for memory looks at the memory, and how often
/// the power source is read while it matters.
const WATCH_MS: i64 = 1_000;
/// The pause between two parts of one cache sweep.
const SWEEP_PAUSE_MS: i64 = 50;

/// Why a lane has nothing to do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rest {
    /// It may not work now: a pause, or a speed test.
    Held,
    /// It found no work.
    Drained,
    /// The queue could not be read.
    Unread,
}

/// The end of a sleep that nothing announced.
#[derive(Clone, Copy, Debug)]
struct Unannounced {
    heard: super::Heard,
    since_ms: i64,
}

/// Let a lane without work sleep until a wake-up, its next deadline, or the
/// longest sleep (SPEC-0007-R72). `heard` is from before the lane looked for
/// work.
fn rest(inner: &Inner, lane: Lane, heard: super::Heard, why: Rest) -> Option<Unannounced> {
    let _span = tracing::debug_span!("index.rest").entered();
    // What goes on now is a wake-up that `heard` does not know.
    look_for_room(inner);
    let longest_ms = inner.config.longest_sleep_ms[lane_slot(lane)];
    let deadline_ms = next_deadline(inner, lane, why, heard.since_ms())
        .and_then(|in_ms| u64::try_from(in_ms).ok())
        .filter(|in_ms| *in_ms < longest_ms);
    let since_ms = inner.clock.now_ms();
    let started = Instant::now();
    let planned = Duration::from_millis(deadline_ms.unwrap_or(longest_ms));
    let cause = inner.control.wait_past(heard, planned);
    let wakes = &inner.wakes[lane_slot(lane)];
    let counter = match (cause, deadline_ms) {
        (super::WakeCause::Announced, _) => &wakes.announced,
        (super::WakeCause::Timed, Some(_)) => &wakes.deadline,
        (super::WakeCause::Timed, None) => &wakes.safety,
    };
    counter.fetch_add(1, Ordering::Relaxed);
    // After a standby everything is late, and nobody could have announced it.
    let slept_ms = i64::try_from(started.elapsed().as_millis())
        .unwrap_or(i64::MAX)
        .max(inner.clock.now_ms().saturating_sub(since_ms));
    let overslept =
        slept_ms.saturating_sub(i64::try_from(planned.as_millis()).unwrap_or(i64::MAX)) >= WATCH_MS;
    // A queue that could not be read may hold work that was announced before.
    (cause == super::WakeCause::Timed && !overslept && why != Rest::Unread)
        .then_some(Unannounced { heard, since_ms })
}

/// Go on with what waited for room on the disk when there is some (SPEC-0007-R33).
/// Nobody took note of what the full disk refused, so do what a start does.
fn look_for_room(inner: &Inner) {
    if !inner.control.pages_sound() {
        // It waits for the page check as well (R64).
        return;
    }
    let over = inner.room.look();
    if over == Over::All {
        inner.reconcile.spawn(super::ReconcileScope::All);
    }
    if over != Over::Nothing
        && let Some(hook) = inner.room_again.get()
    {
        hook();
    }
}

/// Report a job that a lane found only because its sleep ended. A retry is
/// announced by its deadline, so it is reported when it is late.
fn report_missed_wake(inner: &Inner, lane: Lane, job: &seeky_core::IndexJob, sleep: Unannounced) {
    let now_ms = inner.clock.now_ms();
    let in_time = job
        .not_before_ms
        .is_some_and(|due_ms| now_ms.saturating_sub(due_ms) < WATCH_MS);
    if in_time || inner.control.signal().moved(sleep.heard) {
        return;
    }
    inner.wakes[lane_slot(lane)]
        .missed
        .fetch_add(1, Ordering::Relaxed);
    let ready_ms = job.not_before_ms.unwrap_or(job.enqueued_at_ms);
    tracing::warn!(
        target: "seeky_engine::diagnostics",
        event = "lane.missed_wake",
        lane = lane.as_str(),
        delay_ms = now_ms.saturating_sub(sleep.since_ms.max(ready_ms)),
        "work was found that nobody had announced"
    );
}

/// Milliseconds until the next timed task of an idle lane (SPEC-0007-R72).
///
/// Every task that an idle lane does by itself has a line here, except the
/// once-a-minute diagnostics, which may wait for the longest sleep.
fn next_deadline(inner: &Inner, lane: Lane, why: Rest, since_look_ms: i64) -> Option<i64> {
    let retry = (why == Rest::Drained)
        .then(|| {
            let snapshot = inner.store.read().ok()?;
            snapshot.next_retry_in_ms(lane, since_look_ms).ok()?
        })
        .flatten();
    let unread = (why == Rest::Unread).then_some(WATCH_MS);
    // Both lanes watch, because the other one can be in a long job. The source is
    // still read once a second at most.
    let power = watches_power(inner).then_some(WATCH_MS);
    // Only the semantic lane looks at the memory without a pause, so it also
    // does it during a long job of the fast lane.
    let memory = (inner
        .governor
        .lane_has_pause(lane, seeky_core::PauseReason::MemoryPressure)
        || lane == Lane::Semantic && !lane_drained(inner, Lane::Fast) && !inner.room.is_full())
    .then_some(WATCH_MS);
    let housekeeping = if lane == Lane::Semantic && why == Rest::Drained {
        housekeeping_in_ms(inner)
    } else {
        [None; 4]
    };
    let releases = inner.executor.idle_releases_in_ms(lane);
    super::earliest(
        [retry, unread, power, memory]
            .into_iter()
            .chain(housekeeping)
            .chain(releases.into_iter().map(Some)),
        since_look_ms,
    )
}

/// Whether an unplugged or plugged cable would change something before a lane
/// starts its next job, which reads the power source by itself.
fn watches_power(inner: &Inner) -> bool {
    let indexing = !lane_drained(inner, Lane::Semantic)
        && !held_by_the_disk(inner)
        && inner.governor.status().mode != seeky_core::GovernorMode::Paused;
    indexing || inner.governor.power_matters()
}

/// Whether the vector lane has nothing to do until there is room on the disk.
fn held_by_the_disk(inner: &Inner) -> bool {
    let works = || {
        let in_flight = inner.in_flight.lock();
        in_flight.is_ok_and(|ids| ids.values().any(|(lane, _)| *lane == Lane::Semantic))
    };
    inner.room.is_full() || inner.room.build_waits() && !works()
}

/// Whether `lane` found no work the last time it looked.
fn lane_drained(inner: &Inner, lane: Lane) -> bool {
    inner
        .drained
        .lock()
        .is_ok_and(|drained| drained[lane_slot(lane)])
}

/// Milliseconds until each of the idle ticks: cache sweep, vacuum, clean
/// stamp, full-text merge. The first run of each needs no deadline: it is due at
/// once, or it waits for something that announces its end.
fn housekeeping_in_ms(inner: &Inner) -> [Option<i64>; 4] {
    let now_ms = inner.clock.now_ms();
    let config = &inner.config;
    let after = |last_ms: Option<i64>, interval_ms: i64| {
        last_ms.map(|last_ms| last_ms.saturating_add(interval_ms).saturating_sub(now_ms))
    };
    let sweep = inner.cache_sweep.lock().ok().and_then(|state| {
        let pause_ms = if state.unfinished {
            SWEEP_PAUSE_MS
        } else {
            config.cache_sweep_interval_ms
        };
        after(state.last_ms, pause_ms)
    });
    let vacuum = inner
        .vacuum
        .lock()
        .ok()
        .and_then(|state| after(state.last_ms, vacuum_interval_ms(&state, config)));
    let stamp = inner
        .stamp
        .lock()
        .ok()
        .and_then(|state| after(state.last_ms, config.stamp_interval_ms));
    let merge = inner
        .store
        .lexical_merge_due()
        .then(|| {
            inner
                .merge
                .lock()
                .ok()
                .and_then(|state| after(state.last_ms, config.merge_pause_ms))
        })
        .flatten();
    [sweep, vacuum, stamp, merge]
}

/// Whether the idle cache sweep is due (SPEC-0007-R51, ADR-0065 decision 3):
/// on the first idle tick, after a reconcile finished, when the last tick left
/// work, and otherwise once per `interval_ms`.
fn cache_sweep_due(
    state: &CacheSweepState,
    now_ms: i64,
    reconciles: u64,
    interval_ms: i64,
) -> bool {
    state.unfinished
        || state.reconciles_seen != reconciles
        || state
            .last_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= interval_ms)
}

/// Whether the bounded idle `incremental_vacuum` may run (SPEC-0007-R54).
fn idle_vacuum_allowed(stopping: bool, query_active: bool, walking: bool) -> bool {
    !stopping && !query_active && !walking
}

/// Reclaim embedding-cache rows orphaned longer than the grace period while
/// the semantic lane is idle and no walk runs (SPEC-0007-R51).
fn cache_sweep_tick(inner: &Arc<Inner>) {
    let now_ms = inner.clock.now_ms();
    let reconciles = inner.reconcile.finished_runs();
    {
        let Ok(mut state) = inner.cache_sweep.lock() else {
            return;
        };
        if !cache_sweep_due(
            &state,
            now_ms,
            reconciles,
            inner.config.cache_sweep_interval_ms,
        ) || inner.reconcile.walking()
        {
            return;
        }
        state.last_ms = Some(now_ms);
        state.reconciles_seen = reconciles;
        state.unfinished = false;
    }
    let left = run_cache_sweep(inner, inner.config.cache_sweep_batches_per_tick);
    if left && let Ok(mut state) = inner.cache_sweep.lock() {
        state.unfinished = true;
    }
}

/// Whether a bounded idle vacuum batch is due (SPEC-0007-R54).
///
/// While the previous batch made progress and left free pages (`retry`), the
/// next batch waits `retry_interval_ms` (`vacuum_interval_ms`, 30 s) so
/// removing a root reclaims its pages over a few idle ticks without spinning
/// in between. Otherwise it checks on the regular
/// `idle_interval_ms` (`cache_sweep_interval_ms`, 1 h) cadence.
fn vacuum_due(
    state: &VacuumState,
    now_ms: i64,
    retry_interval_ms: i64,
    idle_interval_ms: i64,
) -> bool {
    let interval_ms = if state.retry {
        retry_interval_ms
    } else {
        idle_interval_ms.max(retry_interval_ms)
    };
    state
        .last_ms
        .is_none_or(|last| now_ms.saturating_sub(last) >= interval_ms)
}

/// The interval of [`vacuum_due`] that is in force.
fn vacuum_interval_ms(state: &VacuumState, config: &SchedulerConfig) -> i64 {
    if state.retry {
        config.vacuum_interval_ms
    } else {
        config
            .cache_sweep_interval_ms
            .max(config.vacuum_interval_ms)
    }
}

/// Re-arm the fast idle-vacuum cadence only when freelist pages remain and the
/// batch actually reclaimed at least one page. If pages are pinned or
/// unreclaimable (`remaining >= before`), stop retrying until the next regular
/// idle interval.
fn vacuum_should_retry(before: u64, remaining: u64) -> bool {
    remaining > 0 && remaining < before
}

/// Release one bounded batch of freelist pages while the semantic lane is idle
/// and no walk or query runs, and keep the tick armed at `vacuum_interval_ms`
/// while pages remain and vacuum makes progress (SPEC-0007-R54).
fn vacuum_tick(inner: &Arc<Inner>) {
    if !idle_vacuum_allowed(
        inner.control.is_stopping(),
        inner.control.query_active(),
        inner.reconcile.walking(),
    ) {
        return;
    }
    let now_ms = inner.clock.now_ms();
    {
        let Ok(state) = inner.vacuum.lock() else {
            return;
        };
        if !vacuum_due(
            &state,
            now_ms,
            inner.config.vacuum_interval_ms,
            inner.config.cache_sweep_interval_ms,
        ) {
            return;
        }
    }
    let before = inner
        .store
        .read()
        .and_then(|snapshot| snapshot.freelist_pages())
        .unwrap_or(0);
    if before == 0 {
        if let Ok(mut state) = inner.vacuum.lock() {
            state.last_ms = Some(now_ms);
            state.retry = false;
        }
        return;
    }
    let submitted = inner
        .store
        .writer()
        .submit(seeky_store::WriteCommand::IncrementalVacuum {
            pages: inner.config.vacuum_pages_per_tick,
        })
        .and_then(seeky_store::Pending::wait);
    if let Err(error) = submitted {
        tracing::debug!(error = ?error, "idle vacuum batch failed");
        if let Ok(mut state) = inner.vacuum.lock() {
            state.last_ms = Some(now_ms);
            state.retry = false;
        }
        return;
    }
    // Re-arm at `vacuum_interval_ms` while the freelist stays non-empty and
    // each batch shrinks it; zero progress (pinned pages) falls back to the
    // regular idle interval instead of spinning.
    let remaining = inner
        .store
        .read()
        .and_then(|snapshot| snapshot.freelist_pages())
        .unwrap_or(0);
    if let Ok(mut state) = inner.vacuum.lock() {
        state.last_ms = Some(now_ms);
        state.retry = vacuum_should_retry(before, remaining);
    }
}

/// Whether nothing the user waits for runs or is about to: no stop, no search,
/// no walk, and both lanes drained. The clean-shutdown stamp (ADR-0095) and the
/// full-text merge (ADR-0098) need this.
fn all_idle(inner: &Inner) -> bool {
    let Ok((fast_drained, semantic_drained)) = inner.drained.lock().map(|drained| {
        (
            drained[lane_slot(Lane::Fast)],
            drained[lane_slot(Lane::Semantic)],
        )
    }) else {
        return false;
    };
    stamp_allowed(
        inner.control.is_stopping(),
        inner.control.query_active(),
        inner.reconcile.walking(),
        fast_drained,
        semantic_drained,
    )
}

/// Merge deleted rows out of the full-text index in small steps while nothing
/// else runs (SPEC-0007-R65). A command that the user causes waits for one step
/// at most.
fn merge_tick(inner: &Arc<Inner>) {
    if !inner.store.lexical_merge_due() || !all_idle(inner) {
        return;
    }
    let now_ms = inner.clock.now_ms();
    {
        let Ok(mut state) = inner.merge.lock() else {
            return;
        };
        if state
            .last_ms
            .is_some_and(|last| now_ms.saturating_sub(last) < inner.config.merge_pause_ms)
        {
            return;
        }
        state.last_ms = Some(now_ms);
    }
    let started = Instant::now();
    loop {
        let step = inner
            .store
            .writer()
            .submit(WriteCommand::MergeLexical {
                pages: inner.config.merge_pages_per_step,
            })
            .and_then(seeky_store::Pending::wait);
        match step {
            Ok(_) => {}
            // An exit; the next session goes on with the merge.
            Err(seeky_store::Error::WriterClosed) => return,
            Err(error) => {
                tracing::warn!(error = %error, "the full-text index could not be merged");
                return;
            }
        }
        if !inner.store.lexical_merge_due()
            || started.elapsed() >= Duration::from_millis(inner.config.merge_tick_ms)
            || !all_idle(inner)
        {
            return;
        }
    }
}

/// Whether the idle clean-shutdown stamp may run (ADR-0095): both indexer
/// lanes are drained and no query or reconcile walk is active.
fn stamp_allowed(
    stopping: bool,
    query_active: bool,
    walking: bool,
    fast_drained: bool,
    semantic_drained: bool,
) -> bool {
    !stopping && !query_active && !walking && fast_drained && semantic_drained
}

/// Whether the stamp interval elapsed (the first idle tick is due).
fn stamp_due(state: &StampState, now_ms: i64, interval_ms: i64) -> bool {
    state
        .last_ms
        .is_none_or(|last| now_ms.saturating_sub(last) >= interval_ms.max(0))
}

/// Ask the writer to checkpoint and refresh the clean-shutdown stamp while the
/// store is quiescent (ADR-0095). The writer decides whether the WAL is empty
/// enough to stamp; this thread never waits on a reader.
fn stamp_tick(inner: &Arc<Inner>) {
    if !all_idle(inner) {
        return;
    }
    let now_ms = inner.clock.now_ms();
    {
        let Ok(mut state) = inner.stamp.lock() else {
            return;
        };
        if !stamp_due(&state, now_ms, inner.config.stamp_interval_ms) {
            return;
        }
        state.last_ms = Some(now_ms);
    }
    inner.store.request_clean_stamp();
    tracing::debug!(
        target: "seeky::startup",
        step = "store.clean_stamp_requested",
        "idle clean-shutdown stamp queued"
    );
}

/// Submit at most `max_batches` bounded sweep batches, yielding to a query or
/// a stop between them. Returns true when work is left.
fn run_cache_sweep(inner: &Arc<Inner>, max_batches: u32) -> bool {
    // Orphan records carry wall-clock seconds, so the cut-off does too.
    let older_than_secs = super::now_ms().div_euclid(1_000) - inner.config.cache_orphan_grace_secs;
    let mut batches = 0;
    loop {
        let pending = inner
            .store
            .read()
            .and_then(|snapshot| snapshot.cache_sweep_pending(older_than_secs));
        match pending {
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) => {
                tracing::debug!(error = ?error, "cache sweep check failed");
                return false;
            }
        }
        if batches >= max_batches || inner.control.is_stopping() || inner.control.query_active() {
            return true;
        }
        let submitted = inner
            .store
            .writer()
            .submit(seeky_store::WriteCommand::SweepCacheOrphans {
                older_than_secs,
                limit: inner.config.cache_sweep_batch,
            })
            .and_then(seeky_store::Pending::wait);
        if let Err(error) = submitted {
            tracing::debug!(error = ?error, "cache sweep batch failed");
            return false;
        }
        batches += 1;
    }
}

/// Whether a lane's backlog is final enough for a time-remaining figure
/// (SPEC-0007-R44).
///
/// Not while the lane is paused, and not while a walk or journal replay may
/// still be adding jobs. The semantic lane also waits for the fast lane: a
/// semantic job is not ready while its fast sibling is, so its measured speed
/// and its backlog both change as the fast lane drains.
fn eta_offered(
    lane: Lane,
    paused: bool,
    reconcile: &seeky_core::ReconcileState,
    fast_ready: u64,
) -> bool {
    !paused
        && matches!(reconcile, seeky_core::ReconcileState::Idle)
        && !(lane == Lane::Semantic && fast_ready > 0)
}

fn lane_slot(lane: Lane) -> usize {
    match lane {
        Lane::Fast => 0,
        Lane::Semantic => 1,
        Lane::Visual => 2,
    }
}

/// How long a job waits before it is looked at again while the exclusions of its
/// folder cannot be read. Saving a readable list ends the wait at once.
const HOLD_MS: i64 = 60 * 60 * 1000;

/// How long an OCR job waits for a store that cannot yet say from which version
/// of a file a page was read (SPEC-0006-R80).
const PAGE_VERSIONS_HOLD_MS: i64 = 30 * 1000;

/// Act on what the store says about the disk (SPEC-0007-R33), and log what it says
/// about its generations (SPEC-0017-R8). `None` ends the thread.
fn disk_loop(inner: &Inner, receiver: &Receiver<Option<seeky_core::StorageEvent>>) {
    // The disk may have been full before this scheduler listened.
    inner.room.refused();
    while let Ok(Some(event)) = receiver.recv() {
        match event {
            seeky_core::StorageEvent::DiskFull => inner.room.refused(),
            seeky_core::StorageEvent::LowDisk { available } => inner.room.low(0, available),
            event => {
                crate::diagnostics::storage_event(&event);
                if event == seeky_core::StorageEvent::PageVersionsReady
                    && let Some(hook) = inner.page_versions_ready.get()
                {
                    hook();
                }
            }
        }
    }
}

/// Claim the next fast-lane job using a queue-epoch-validated prefetch buffer
/// so steady bulk scans read SQLite once per 64 files instead of once per file.
fn claim_fast(
    inner: &Arc<Inner>,
    prefetch: &mut (u64, std::collections::VecDeque<seeky_core::IndexJob>),
) -> seeky_store::Result<Option<seeky_core::IndexJob>> {
    let seq = inner.store.job_queue_seq();
    let now = inner.clock.now_ms();
    if prefetch.0 == seq {
        while let Some(job) = prefetch.1.pop_front() {
            if inner.control.is_cancelled(&JobKey::of(&job)) {
                continue;
            }
            if job.not_before_ms.is_some_and(|nb| nb > now) {
                continue;
            }
            if let Ok(mut ids) = inner.in_flight.lock() {
                if ids.contains_key(&job.id) {
                    continue;
                }
                ids.insert(job.id, (Lane::Fast, JobKey::of(&job)));
            }
            return Ok(Some(job));
        }
    } else {
        prefetch.1.clear();
    }

    let seq_before = inner.store.job_queue_seq();
    let snapshot = inner.store.read()?;
    let in_flight_len = inner.in_flight.lock().map_or(0, |ids| ids.len());
    let window = inner
        .config
        .ready_window
        .max(1)
        .saturating_add(inner.control.cancelled_len())
        .saturating_add(in_flight_len);
    // The window is the top `window` by aged priority (SPEC-0007-R48).
    let mut candidates =
        snapshot.ready_jobs_aged(Lane::Fast, None, now, inner.config.aging_ms, window)?;
    drop(snapshot);
    let mut seen = std::collections::HashSet::with_capacity(candidates.len());
    candidates.retain(|job| seen.insert(job.id));
    let Ok(in_flight) = inner.in_flight.lock() else {
        return Ok(None);
    };
    candidates.retain(|job| !in_flight.contains_key(&job.id));
    drop(in_flight);
    candidates.retain(|job| !inner.control.is_cancelled(&JobKey::of(job)));
    let aging_ms = inner.config.aging_ms;
    let mut indexed: Vec<(usize, seeky_core::IndexJob)> =
        candidates.into_iter().enumerate().collect();
    indexed.sort_by_key(|(index, job)| (job.sort_key(now, aging_ms), *index));
    let mut iter = indexed.into_iter().map(|(_, job)| job);
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    prefetch.0 = seq_before;
    prefetch.1.extend(iter);
    if let Ok(mut ids) = inner.in_flight.lock() {
        ids.insert(first.id, (Lane::Fast, JobKey::of(&first)));
    }
    Ok(Some(first))
}

/// The next ready job, active generation first, aging applied (R11, R21).
///
/// Each window the store returns is the top `window` of its generation by
/// aged priority (R48), so a full window of a lower stored priority never
/// hides a row that aging promoted.
fn claim(inner: &Arc<Inner>, lane: Lane) -> seeky_store::Result<Option<seeky_core::IndexJob>> {
    let snapshot = inner.store.read()?;
    let in_flight_len = inner.in_flight.lock().map_or(0, |ids| ids.len());
    let window = inner
        .config
        .ready_window
        .max(1)
        .saturating_add(inner.control.cancelled_len())
        .saturating_add(in_flight_len);
    let now = inner.clock.now_ms();
    let aging_ms = inner.config.aging_ms;
    let active = snapshot.text().map(|text| text.generation.0);
    let mut candidates = if lane == Lane::Semantic {
        snapshot.ready_semantic_jobs_aged(None, now, aging_ms, window)?
    } else {
        snapshot.ready_jobs_aged(lane, None, now, aging_ms, window)?
    };
    if lane == Lane::Semantic {
        // The active generation's backlog strictly first; a building
        // generation's fills idle capacity (SPEC-0007-R21).
        // Fast-lane settlement is filtered directly in SQL by `ready_semantic_jobs`
        // (SPEC-0007 §5.3), avoiding per-candidate `job_row` N+1 lookups.
        let building: Vec<i64> = if inner.room.build_waits() {
            Vec::new()
        } else {
            let building = snapshot.building_generations().unwrap_or_default();
            building.into_iter().map(|building| building.0).collect()
        };
        if let Some(active) = active {
            candidates.extend(snapshot.ready_semantic_jobs_aged(
                Some(GenerationId(active)),
                now,
                aging_ms,
                window,
            )?);
        }
        for generation in building {
            candidates.extend(snapshot.ready_semantic_jobs_aged(
                Some(GenerationId(generation)),
                now,
                aging_ms,
                window,
            )?);
        }
    }
    // A row can be returned by more than one generation query only if the
    // generations collide, which the store forbids; dedupe keeps the choice
    // deterministic anyway.
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|job| seen.insert(job.id));
    let Ok(in_flight) = inner.in_flight.lock() else {
        return Ok(None);
    };
    candidates.retain(|job| !in_flight.contains_key(&job.id));
    drop(in_flight);
    // A cancelled scope's remaining rows are not claimed until a new scope
    // revives them (SPEC-0007-R12).
    candidates.retain(|job| !inner.control.is_cancelled(&JobKey::of(job)));
    let generation_rank = |job: &seeky_core::IndexJob| -> i32 {
        if lane != Lane::Semantic {
            return 0;
        }
        match active {
            // The generation that answers queries.
            Some(active) if job.generation.0 == active => 0,
            // A bind-on-claim row; it binds to the active generation.
            _ if job.generation.0 == 0 => 1,
            // A background rebuild: it never delays the active backlog.
            _ => 2,
        }
    };
    let Some(cursor) = candidates
        .iter()
        .enumerate()
        .min_by_key(|(index, job)| (generation_rank(job), job.sort_key(now, aging_ms), *index))
        .map(|(_, job)| job.clone())
    else {
        return Ok(None);
    };
    if let Ok(mut ids) = inner.in_flight.lock() {
        ids.insert(cursor.id, (lane, JobKey::of(&cursor)));
    }
    Ok(Some(cursor))
}

/// Run one job, record its outcome, and notify the scopes it belongs to.
fn run_job(
    inner: &Arc<Inner>,
    lane: Lane,
    job: &seeky_core::IndexJob,
    in_flight_commit: &mut Option<InFlightCommit>,
) {
    let exclusions = || inner.control.exclusions.root(&job.root_id);
    if exclusions().blocked() {
        hold_job(inner, lane, job, in_flight_commit, HOLD_MS);
        return;
    }
    // A switch turned off gates its class here, before and after the work: the
    // removal of the entries runs behind the lanes (SPEC-0008 R6, R33). So do
    // the exclusions, which leave no job behind either (SPEC-0007-R69).
    let class_off = || inner.control.class_is_off(job.rel_path.as_str());
    let excluded = || exclusions().excludes(job.rel_path.as_str(), false);
    let left_out = excluded();
    let gated = left_out || class_off();
    if !gated && inner.executor.must_wait(job) {
        hold_job(inner, lane, job, in_flight_commit, PAGE_VERSIONS_HOLD_MS);
        return;
    }
    let skip_ids: std::collections::HashSet<seeky_core::JobId> = inner
        .in_flight
        .lock()
        .map(|ids| ids.keys().copied().collect())
        .unwrap_or_default();
    let batch = if gated {
        super::BatchExecution::single(super::JobExecution::uncommitted(JobOutcome::Skipped {
            reason: seeky_core::JobErrorKind::Unsupported,
        }))
    } else {
        inner.executor.execute_batch(job, &skip_ids)
    };
    let execution = batch.head;
    let leaves = left_out || (!gated && (class_off() || excluded()));
    let remove = || {
        let removal = WriteCommand::RemovePath {
            root_id: job.root_id.clone(),
            rel_path: job.rel_path.as_str().to_string(),
        };
        written(inner, removal)
    };
    if let Some(pending) = batch.pending_commit {
        // Keep all companion ids in `in_flight` while their commit is in flight
        // so the next `claim()` and `collect_companions()` skip them.
        if !batch.companions.is_empty()
            && let Ok(mut ids) = inner.in_flight.lock()
        {
            for (comp, _) in &batch.companions {
                ids.insert(comp.id, (lane, JobKey::of(comp)));
            }
        }
        // Complete the previous overlapped commit before storing this one
        // (1-deep backpressure).
        flush_commit(inner, lane, in_flight_commit);
        *in_flight_commit = Some(InFlightCommit {
            pending,
            job: job.clone(),
            outcome: execution.outcome,
            ocr: execution.ocr,
            companions: batch.companions,
            partial: execution.partial,
        });
        if leaves {
            flush_commit(inner, lane, in_flight_commit);
            remove();
        }
        return;
    }
    flush_commit(inner, lane, in_flight_commit);
    // Nothing is recorded for a cancelled job. It may be gone, and its number may
    // belong to a file of another folder by now.
    let cancelled = !execution.completion_committed && inner.control.is_cancelled(&JobKey::of(job));
    let ended = if leaves {
        // Its job goes with its entries.
        remove().then_some(execution.outcome)
    } else if execution.completion_committed {
        // The data transaction carried the completion (§4.6, R37).
        Some(execution.outcome)
    } else if execution.interrupted {
        None
    } else if execution.partial || cancelled {
        give_back(inner, job);
        return;
    } else {
        write_outcome(inner, job, execution.outcome)
    };
    if let Some(outcome) = ended {
        finalize_settled_jobs(inner, lane, job, outcome, execution.ocr, &[]);
    } else {
        give_back(inner, job);
        pause_interrupted(inner, lane);
    }
}

/// Put a job off without counting an attempt, because it cannot run now: its
/// folder's exclusions cannot be read (SPEC-0007-R70), or the store is not
/// ready for OCR (SPEC-0006-R80). It waits in the store, so it neither ends nor
/// hides other jobs.
fn hold_job(
    inner: &Arc<Inner>,
    lane: Lane,
    job: &seeky_core::IndexJob,
    in_flight_commit: &mut Option<InFlightCommit>,
    wait_ms: i64,
) {
    flush_commit(inner, lane, in_flight_commit);
    if let Ok(pending) = inner.store.writer().submit(WriteCommand::DeferJob {
        id: job.id,
        attempts: job.attempts,
        not_before_ms: inner.clock.now_ms() + wait_ms,
        reason: seeky_core::JobErrorKind::Busy,
    }) {
        let _ = pending.wait();
    }
    if let Ok(mut ids) = inner.in_flight.lock() {
        ids.remove(&job.id);
    }
}

/// `min(base * 4^(n-1), cap)` with a deterministic ±20 % jitter per job.
fn backoff_ms(config: SchedulerConfig, job: &seeky_core::IndexJob, attempts: u32) -> i64 {
    let exponent = i64::from(attempts.saturating_sub(1)).min(20);
    let base = config
        .backoff_base_ms
        .saturating_mul(4_i64.saturating_pow(exponent as u32));
    let capped = base.min(config.backoff_cap_ms);
    // A fixed seed keeps the backoff deterministic under the fake clock.
    let seed = job
        .id
        .0
        .wrapping_mul(31)
        .wrapping_add(i64::from(attempts) * 17);
    let percent = seed.rem_euclid(41) - 20;
    (capped + capped * percent / 100).max(0)
}

fn mark_drained(inner: &Arc<Inner>, lane: Lane) {
    // Before the look at the queue, which then holds all that they wait for.
    let walked = inner.control.scopes.walked();
    let backlog = inner
        .store
        .read()
        .ok()
        .and_then(|snapshot| snapshot.job_backlog().ok());
    let waits = |lane| {
        backlog.as_ref().is_some_and(|backlog| {
            let slot = &backlog[lane_slot(lane)];
            slot.pending > 0 || slot.in_backoff > 0
        })
    };
    let idle = !waits(lane)
        && inner
            .in_flight
            .lock()
            .map(|ids| {
                !ids.values()
                    .any(|(in_flight_lane, _)| *in_flight_lane == lane)
            })
            .unwrap_or(false);
    if !idle {
        return;
    }
    // A job can leave the queue without a lane: its generation ends, or it is
    // asked for too late.
    for scope in walked {
        scope.drop_keys(|key| key.lane == lane);
    }
    if lane == Lane::Semantic {
        warn_if_stranded(inner);
    }
    let Ok(mut drained) = inner.drained.lock() else {
        return;
    };
    let index = lane_slot(lane);
    if drained[index] {
        return;
    }
    drained[index] = true;
    // The last commit of the fast lane can queue work that the semantic lane, at
    // rest until then, has not claimed yet. Its backlog is not drained.
    let semantic_waits = lane == Lane::Fast && waits(Lane::Semantic);
    if semantic_waits {
        drained[lane_slot(Lane::Semantic)] = false;
    }
    let mut both = drained[0] && drained[1];
    drop(drained);
    if both || semantic_waits {
        // The stamp and the merge of the semantic lane wait for both. A lane that
        // did the waiting work since the look has to say again that it is idle.
        inner.control.wake();
    }
    // Files whose fast jobs were queued before the first semantic generation
    // existed (e.g. a folder added while first-run download was in progress)
    // commit without a semantic job. Backfill the active generation once the
    // fast lane drains so none are stranded.
    if lane == Lane::Fast
        && let Ok(queued) = crate::generations::backfill_active(&inner.store)
        && queued > 0
    {
        if let Ok(mut drained) = inner.drained.lock() {
            drained[lane_slot(Lane::Semantic)] = false;
        }
        both = false;
        inner.control.wake();
    }
    // Nothing pending and nothing in flight: the lane drains zero per second
    // (SPEC-0007 §4.4), not whatever it did while busy.
    if let Ok(mut meters) = inner.rates.lock() {
        meters[index].stop();
    }
    inner.events.emit(IndexerEvent::BacklogDrained { lane });
    if both {
        inner.governor.on_backlogs_drained();
    }
}

/// Go on with the build of a new generation while neither lane has work
/// (SPEC-0007-R21). Returns whether it queued some.
///
/// It looks at the files only after a write, so an idle lane that wakes up for
/// something else reads nothing.
fn build_tick(inner: &Arc<Inner>) -> bool {
    if !lane_drained(inner, Lane::Fast) {
        // The end of its work wakes this lane.
        return false;
    }
    let written = inner.store.commit_seq().0;
    if inner.build_looked_at.swap(written, Ordering::SeqCst) == written {
        return false;
    }
    match crate::generations::finish_build(&inner.store) {
        Ok(queued) => queued > 0,
        Err(error) => {
            tracing::warn!(error = %error, "the build of the new vectors did not go on");
            false
        }
    }
}

/// SPEC-0017-R12: with the semantic lane idle (and so not paused), warn when
/// the active generation still has files with no vector and no queued job.
/// Throttled to one store read per minute; repeats only when the count
/// changes.
fn warn_if_stranded(inner: &Arc<Inner>) {
    let now = inner.clock.now_ms();
    let due = inner
        .stall
        .lock()
        .map(|mut monitor| monitor.due(now))
        .unwrap_or(false);
    if !due {
        return;
    }
    let (generation, files) = match crate::generations::unqueued_backlog(&inner.store) {
        Ok(Some(found)) => found,
        Ok(None) => (GenerationId(0), 0),
        Err(_) => return,
    };
    let report = inner
        .stall
        .lock()
        .ok()
        .and_then(|mut monitor| monitor.observe(files));
    if let Some(files) = report {
        tracing::warn!(
            event = "index.stall",
            generation = generation.0,
            files,
            "files without vectors and no queued semantic job"
        );
    }
}

/// The once-a-minute diagnostics of the lane loop (SPEC-0017 R10, R13).
#[derive(Debug, Default)]
struct LaneDiagnostics {
    summary: crate::diagnostics::SummaryMonitor,
    unscanned: crate::diagnostics::UnscannedMonitor,
}

/// Runs on the fast lane's loop while indexing is not paused; one mutex
/// read per iteration, and the store reads at most once a minute.
fn diagnostics_tick(inner: &Arc<Inner>) {
    let now_ms = inner.clock.now_ms();
    let Ok(mut diagnostics) = inner.diagnostics.lock() else {
        return;
    };
    if !diagnostics.summary.due(now_ms) {
        return;
    }
    // R10: what the lanes did over the last interval.
    let stored = inner
        .store
        .read()
        .and_then(|snapshot| Ok((snapshot.job_counts()?, snapshot.coverage()?)));
    if let Ok((counts, coverage)) = stored {
        let mut in_flight = [0_u64; 3];
        if let Ok(ids) = inner.in_flight.lock() {
            for (lane, _) in ids.values() {
                in_flight[lane_slot(*lane)] += 1;
            }
        }
        let coverage = coverage
            .iter()
            .filter(|coverage| coverage.active && coverage.channel == seeky_core::ChannelId::text())
            .try_fold((0, 0), |(embedded, total), coverage| {
                (!coverage.counting).then_some((
                    embedded + coverage.passages_embedded,
                    total + coverage.passages_total,
                ))
            });
        let governor = inner.governor.status();
        let input = crate::diagnostics::SummaryInput {
            now_ms,
            counts: &counts,
            in_flight,
            coverage,
            mode: governor.mode.as_str(),
            power: format!("{:?}", governor.power),
            rss_bytes: inner.memory.used_bytes(),
            cores: inner.governor.core_samples(),
        };
        if let Some(summary) = diagnostics.summary.observe(&input) {
            crate::diagnostics::index_summary(&summary);
        }
    }
    // R13: a root added but never walked.
    let roots: Vec<String> = inner
        .store
        .read()
        .and_then(|snapshot| snapshot.list_roots())
        .map(|roots| roots.into_iter().map(|root| root.id).collect())
        .unwrap_or_default();
    let walking = inner.reconcile.walking();
    let reconcile = &inner.reconcile;
    for root in diagnostics
        .unscanned
        .observe(now_ms, &roots, |id| reconcile.walked(id), walking)
    {
        crate::diagnostics::root_unscanned(&root);
    }
}

fn clear_drained(inner: &Arc<Inner>, lane: Lane) {
    let Ok(mut drained) = inner.drained.lock() else {
        return;
    };
    let was_drained = std::mem::replace(&mut drained[lane_slot(lane)], false);
    drop(drained);
    if was_drained {
        // The other lane, if it is idle, watches the power source and the memory
        // during this work.
        inner.control.wake();
    }
}

/// Formats decoded through `seeky-extract`'s text-encoding pipeline (ADR-0087).
/// PDFs, Office archives, EPUBs, and standalone images are excluded.
fn is_text_encoding_format(format: seeky_core::DocumentFormat) -> bool {
    matches!(
        format,
        seeky_core::DocumentFormat::PlainText
            | seeky_core::DocumentFormat::Log
            | seeky_core::DocumentFormat::Csv
            | seeky_core::DocumentFormat::Json
            | seeky_core::DocumentFormat::Jsonl
            | seeky_core::DocumentFormat::Xml
            | seeky_core::DocumentFormat::Yaml
            | seeky_core::DocumentFormat::Toml
            | seeky_core::DocumentFormat::Rst
            | seeky_core::DocumentFormat::Markdown
            | seeky_core::DocumentFormat::Html
            | seeky_core::DocumentFormat::Eml
            | seeky_core::DocumentFormat::Mbox
            | seeky_core::DocumentFormat::Rtf
            | seeky_core::DocumentFormat::CodeText
    )
}

#[cfg(test)]
mod tests {
    //! Scheduler-level tests for the job outcomes and shutdown contract
    //! (SPEC-0007-R10, R33, R38). The executor is scripted, so no model, no
    //! user file, and no sleep participates: every wait is a condition on the
    //! durable rows or the status snapshot.

    use super::*;
    use crate::indexing::{
        FakeClock, IndexMetrics, JobExecution, LaneExecutor, ReconcileConfig, ReconcileCoordinator,
        SystemPower, UnknownMemory, now_ms,
    };
    use seeky_core::{
        GovernorCeilings, IndexJob, JobErrorKind, JobOutcome, JobState, NewJob, RelPath,
    };
    use seeky_store::{FileRecord, StoreConfig, VolumeDiskSpace};
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};

    #[test]
    fn idle_vacuum_is_bounded_and_runs_only_when_idle() {
        // SPEC-0007-R54: no stop, query, or walk may be in flight.
        assert!(idle_vacuum_allowed(false, false, false));
        assert!(!idle_vacuum_allowed(true, false, false));
        assert!(!idle_vacuum_allowed(false, true, false));
        assert!(!idle_vacuum_allowed(false, false, true));
    }

    #[test]
    fn stamp_tick_waits_for_drained_lanes_and_no_query() {
        // ADR-0095: a stop, a query, a walk, or either lane still working
        // blocks the clean-shutdown checkpoint.
        assert!(stamp_allowed(false, false, false, true, true));
        assert!(!stamp_allowed(true, false, false, true, true));
        assert!(!stamp_allowed(false, true, false, true, true));
        assert!(!stamp_allowed(false, false, true, true, true));
        assert!(!stamp_allowed(false, false, false, false, true));
        assert!(!stamp_allowed(false, false, false, true, false));
    }

    #[test]
    fn stamp_due_is_first_tick_then_one_per_interval() {
        let state = StampState::default();
        assert!(stamp_due(&state, 1_000, 300_000), "the first idle tick");
        let stamped = StampState {
            last_ms: Some(1_000),
        };
        assert!(!stamp_due(&stamped, 300_999, 300_000));
        assert!(stamp_due(&stamped, 301_000, 300_000));
        assert!(stamp_due(&stamped, 301_000, 0), "a test interval of zero");
    }

    #[test]
    fn vacuum_due_respects_interval_while_retrying_and_stops_on_zero_progress() {
        // SPEC-0007-R54: retrying still obeys vacuum_interval_ms instead of
        // spinning, and zero progress clears retry.
        let retry_interval_ms = 30_000;
        let idle_interval_ms = 3_600_000;

        let initial = VacuumState::default();
        assert!(vacuum_due(
            &initial,
            1_000,
            retry_interval_ms,
            idle_interval_ms
        ));

        let retrying = VacuumState {
            last_ms: Some(1_000),
            retry: true,
        };
        assert!(!vacuum_due(
            &retrying,
            1_050,
            retry_interval_ms,
            idle_interval_ms
        ));
        assert!(!vacuum_due(
            &retrying,
            30_999,
            retry_interval_ms,
            idle_interval_ms
        ));
        assert!(vacuum_due(
            &retrying,
            31_000,
            retry_interval_ms,
            idle_interval_ms
        ));

        let idle = VacuumState {
            last_ms: Some(1_000),
            retry: false,
        };
        assert!(!vacuum_due(
            &idle,
            31_000,
            retry_interval_ms,
            idle_interval_ms
        ));
        assert!(vacuum_due(
            &idle,
            3_601_000,
            retry_interval_ms,
            idle_interval_ms
        ));

        assert!(vacuum_should_retry(500, 200));
        assert!(!vacuum_should_retry(500, 0));
        assert!(!vacuum_should_retry(500, 500));
        assert!(!vacuum_should_retry(500, 600));
    }
    use std::time::{Duration, Instant};

    mod changes;
    mod full_disk;
    mod idle;
    mod scopes;
    mod walks;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Result<Self, std::io::Error> {
            let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "seeky-scheduler-{name}-{}-{sequence}",
                std::process::id()
            ));
            if path.exists() {
                std::fs::remove_dir_all(&path)?;
            }
            std::fs::create_dir_all(&path)?;
            Ok(Self(path))
        }

        fn join(&self, relative: &str) -> PathBuf {
            self.0.join(relative)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A one-shot park point, so an in-flight job is deterministic.
    #[derive(Default)]
    struct Gate {
        released: Mutex<bool>,
        cv: Condvar,
    }

    impl Gate {
        fn new() -> Arc<Self> {
            Arc::new(Self::default())
        }

        fn park(&self) {
            let mut released = self.released.lock().expect("gate lock");
            while !*released {
                released = self.cv.wait(released).expect("gate wait");
            }
        }

        fn release(&self) {
            *self.released.lock().expect("gate lock") = true;
            self.cv.notify_all();
        }
    }

    #[derive(Clone, Copy)]
    enum Reply {
        Done,
        Fail(JobErrorKind),
        Skip(JobErrorKind),
        /// The lane stops at a boundary, and the job stays in the queue.
        Stop,
    }

    type Meanwhile = Box<dyn Fn(&IndexJob) + Send>;

    struct ScriptedExecutor {
        replies: Mutex<VecDeque<Reply>>,
        default: Reply,
        calls: AtomicUsize,
        /// Every job it ran, in order.
        ran: Mutex<Vec<IndexJob>>,
        completed: AtomicUsize,
        gate: Option<Arc<Gate>>,
        /// Advances the scheduler's fake clock by this much on every call, so
        /// jobs settle at deterministic instants.
        step: Mutex<Option<(Arc<FakeClock>, i64)>>,
        /// Parks the call with this 1-based number, after the clock step.
        park_at: Mutex<Option<(usize, Arc<Gate>)>>,
        /// What else happens while a job runs, after the clock step.
        meanwhile: Mutex<Option<Meanwhile>>,
        /// Pressure-hook calls, for the memory-relief liveness test.
        pressure_calls: AtomicUsize,
        /// On a pressure hook, lower this gauge to the given value.
        pressure_gauge: Mutex<Option<(Arc<AtomicU64>, u64)>>,
        /// Idle ticks of the semantic lane.
        idle_ticks: AtomicUsize,
        /// The same of the fast lane.
        fast_idle_ticks: AtomicUsize,
        /// The clock time of an idle release, for the deadline of the lane.
        release_at: Mutex<Option<(Arc<FakeClock>, i64)>>,
        /// The next job commits only a part of its file with this, and goes on later.
        part: Mutex<Option<seeky_store::Pending<seeky_core::ChangeSeq>>>,
    }

    impl ScriptedExecutor {
        fn new(replies: Vec<Reply>, default: Reply, gate: Option<Arc<Gate>>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                default,
                calls: AtomicUsize::new(0),
                ran: Mutex::new(Vec::new()),
                completed: AtomicUsize::new(0),
                gate,
                step: Mutex::new(None),
                park_at: Mutex::new(None),
                meanwhile: Mutex::new(None),
                pressure_calls: AtomicUsize::new(0),
                pressure_gauge: Mutex::new(None),
                idle_ticks: AtomicUsize::new(0),
                fast_idle_ticks: AtomicUsize::new(0),
                release_at: Mutex::new(None),
                part: Mutex::new(None),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl LaneExecutor for ScriptedExecutor {
        fn execute(&self, job: &IndexJob) -> JobExecution {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            self.ran.lock().expect("ran").push(job.clone());
            if let Some(gate) = &self.gate {
                gate.park();
            }
            let step = self.step.lock().ok().and_then(|step| step.clone());
            if let Some((clock, step_ms)) = step {
                clock.advance(step_ms);
            }
            let park = self.park_at.lock().ok().and_then(|park| park.clone());
            if let Some((at, gate)) = park
                && at == call
            {
                gate.park();
            }
            if let Some(meanwhile) = self.meanwhile.lock().expect("meanwhile").as_ref() {
                meanwhile(job);
            }
            let reply = self
                .replies
                .lock()
                .ok()
                .and_then(|mut replies| replies.pop_front())
                .unwrap_or(self.default);
            let outcome = match reply {
                Reply::Done => JobOutcome::Done {
                    passages: 0,
                    embedded: 0,
                    cached: 0,
                },
                Reply::Fail(reason) => JobOutcome::Failed {
                    reason,
                    attempts: job.attempts,
                },
                Reply::Skip(reason) => JobOutcome::Skipped { reason },
                Reply::Stop => return JobExecution::interrupted(),
            };
            self.completed.fetch_add(1, Ordering::SeqCst);
            JobExecution::uncommitted(outcome)
        }

        fn execute_batch(
            &self,
            job: &IndexJob,
            _skip_ids: &std::collections::HashSet<JobId>,
        ) -> crate::indexing::BatchExecution {
            let mut batch = crate::indexing::BatchExecution::single(self.execute(job));
            batch.pending_commit = self.part.lock().expect("part").take();
            batch.head.partial = batch.pending_commit.is_some();
            batch
        }

        fn on_idle(&self, lane: Lane) -> bool {
            let ticks = match lane {
                Lane::Fast => &self.fast_idle_ticks,
                Lane::Semantic => &self.idle_ticks,
                Lane::Visual => return false,
            };
            ticks.fetch_add(1, Ordering::SeqCst);
            false
        }

        fn idle_releases_in_ms(&self, lane: Lane) -> Vec<i64> {
            self.release_at
                .lock()
                .expect("release")
                .iter()
                .filter(|_| lane == Lane::Semantic)
                .map(|(clock, at_ms)| at_ms - clock.now_ms())
                .collect()
        }

        fn on_memory_pressure(&self, _lane: seeky_core::Lane) {
            self.pressure_calls.fetch_add(1, Ordering::SeqCst);
            if let Ok(gauge) = self.pressure_gauge.lock()
                && let Some((gauge, value)) = gauge.as_ref()
            {
                gauge.store(*value, Ordering::SeqCst);
            }
        }
    }

    struct FakeMemory(Arc<AtomicU64>);

    impl crate::indexing::MemoryGauge for FakeMemory {
        fn used_bytes(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    struct Harness {
        scheduler: Scheduler,
        store: Store,
        executor: Arc<ScriptedExecutor>,
        clock: Arc<FakeClock>,
        root: String,
        _dir: TestDir,
    }

    impl Harness {
        fn new(
            name: &str,
            config: SchedulerConfig,
            replies: Vec<Reply>,
            default: Reply,
            gate: Option<Arc<Gate>>,
            commit_file: bool,
        ) -> Result<Self, Box<dyn std::error::Error>> {
            let dir = TestDir::new(name)?;
            let data = dir.join("data");
            let store = Store::open(
                StoreConfig::new(data.clone()),
                Arc::new(VolumeDiskSpace::new(data)),
            )?;
            Self::over(dir, store, config, replies, default, gate, commit_file)
        }

        fn over(
            dir: TestDir,
            store: Store,
            config: SchedulerConfig,
            replies: Vec<Reply>,
            default: Reply,
            gate: Option<Arc<Gate>>,
            commit_file: bool,
        ) -> Result<Self, Box<dyn std::error::Error>> {
            let corpus = dir.join("corpus");
            std::fs::create_dir_all(&corpus)?;
            store
                .writer()
                .submit(WriteCommand::AddRoot {
                    path: corpus.to_string_lossy().to_string(),
                })?
                .wait()?;
            let root = store
                .read()?
                .list_roots()?
                .first()
                .map(|root| root.id.clone())
                .ok_or("root")?;
            if commit_file {
                store
                    .writer()
                    .submit(WriteCommand::CommitFile {
                        file: FileRecord {
                            root_id: root.clone(),
                            path: corpus.join("committed.txt"),
                            title: "committed".into(),
                            ext: "txt".into(),
                            size: 8,
                            modified: 1,
                            modified_ns: 1,
                            file_key: None,
                            language: Some("en".into()),
                            doc_context: None,
                            lossy_replacements: 0,
                            extract_recipe: None,
                            content: "committed".into(),
                        },
                        passages: Vec::new(),
                        jobs_done: Vec::new(),
                    })?
                    .wait()?;
            }
            let events = Arc::new(EventBus::default());
            let control = Control::new();
            let clock = Arc::new(FakeClock::new(now_ms()));
            let governor = Governor::new(
                GovernorCeilings::default(),
                Arc::new(SystemPower),
                events.clone(),
                control.clone(),
                clock.clone(),
                false,
            );
            let code_indexing = Arc::new(AtomicBool::new(false));
            let reconcile = ReconcileCoordinator::new(
                store.clone(),
                governor.clone(),
                events.clone(),
                clock.clone(),
                ReconcileConfig::default(),
                Arc::clone(&code_indexing),
            );
            let executor = Arc::new(ScriptedExecutor::new(replies, default, gate));
            let scheduler = Scheduler::start(
                store.clone(),
                governor,
                executor.clone(),
                events,
                control,
                clock.clone(),
                config,
                code_indexing,
                Arc::new(IndexMetrics::default()),
                Arc::new(UnknownMemory),
                reconcile,
            );
            store
                .writer()
                .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                    root_id: root.clone(),
                    rel_path: RelPath("job.txt".into()),
                    lane: Lane::Fast,
                    trigger: JobTrigger::Watcher,
                    priority: seeky_core::BAND_WATCHER,
                    generation: GenerationId(0),
                    enqueued_at_ms: clock.now_ms(),
                }]))?
                .wait()?;
            Ok(Self {
                scheduler,
                store,
                executor,
                clock,
                root,
                _dir: dir,
            })
        }

        fn counts(&self) -> Result<[seeky_core::JobCounts; 3], Box<dyn std::error::Error>> {
            Ok(self.store.read()?.job_counts()?)
        }

        fn row(&self) -> Result<IndexJob, Box<dyn std::error::Error>> {
            self.store
                .read()?
                .job_row(&self.root, "job.txt", Lane::Fast, GenerationId(0))?
                .ok_or_else(|| "job row".into())
        }

        fn finish(self) {
            let _ = self.scheduler.shutdown(Duration::from_millis(500));
            let _ = self.store.clone().shutdown();
        }
    }

    /// The deadline is for a hang: a loaded machine can be very slow.
    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::yield_now();
        }
        condition()
    }

    struct AlwaysAc;

    impl crate::indexing::PowerStatus for AlwaysAc {
        fn current(&self) -> seeky_core::PowerSource {
            seeky_core::PowerSource::Ac
        }
    }

    type Hook = Box<dyn FnOnce() + Send>;

    /// A clock that runs a hook once, at the first read by one thread. Only the
    /// scheduler gets it, so a lane's first read comes after it has looked for a
    /// pause and before it runs the job that it claims.
    struct HookedClock {
        time: FakeClock,
        thread: String,
        hook: Mutex<Option<Hook>>,
    }

    impl Clock for HookedClock {
        fn now_ms(&self) -> i64 {
            if std::thread::current().name() == Some(self.thread.as_str()) {
                let hook = self.hook.lock().expect("hook").take();
                if let Some(hook) = hook {
                    hook();
                }
            }
            self.time.now_ms()
        }
    }

    /// The user pauses while the lane of a job is on its way to claim it. With
    /// `queued_after`, the job enters the queue only after the pause.
    fn pause_during_a_claim(
        lane: Lane,
        queued_after: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new(&format!("pause-during-claim-{}", lane.as_str()))?;
        let data = dir.join("data");
        let store = Store::open(
            StoreConfig::new(data.clone()),
            Arc::new(VolumeDiskSpace::new(data)),
        )?;
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus)?;
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: corpus.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let job = NewJob {
            root_id: store.read()?.list_roots()?[0].id.clone(),
            rel_path: RelPath("job.txt".into()),
            lane,
            trigger: JobTrigger::Watcher,
            priority: seeky_core::BAND_WATCHER,
            generation: GenerationId((lane == Lane::Semantic).into()),
            enqueued_at_ms: 1_000,
        };
        let executor = Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None));
        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let time: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(AlwaysAc),
            events.clone(),
            control.clone(),
            time.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            time,
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let clock = Arc::new(HookedClock {
            time: FakeClock::new(1_000),
            thread: format!("seeky-index-{}", lane.as_str()),
            hook: Mutex::new(None),
        });
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor.clone(),
            executor.clone(),
            events,
            control,
            clock.clone(),
            SchedulerConfig {
                longest_sleep_ms: [5; 3],
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        let enqueue = {
            let store = store.clone();
            move || {
                store
                    .writer()
                    .submit(WriteCommand::EnqueueJobs(vec![job]))
                    .expect("submit")
                    .wait()
                    .expect("enqueue");
            }
        };
        let pause = {
            let governor = governor.clone();
            move || {
                governor
                    .set_mode(seeky_core::GovernorMode::Paused)
                    .expect("pause");
            }
        };
        let hook: Hook = if queued_after {
            Box::new(move || {
                pause();
                enqueue();
            })
        } else {
            enqueue();
            Box::new(pause)
        };
        *clock.hook.lock().expect("hook") = Some(hook);
        scheduler.start_threads(|| {});

        // The lane rests only after it has dealt with what it claimed.
        let slot = lane_slot(lane);
        assert!(wait_until(|| {
            let wakes = scheduler.lane_wakes()[slot];
            wakes.announced + wakes.deadline + wakes.safety > 0
        }));
        assert_eq!(executor.calls(), 0, "no job runs in a pause");
        assert_eq!(scheduler.status().lanes[slot].pending, 1);

        // The claim was given back, so the job runs after the pause.
        governor.set_mode(seeky_core::GovernorMode::Default)?;
        assert!(wait_until(|| executor.calls() == 1));
        assert!(wait_until(|| scheduler.status().lanes[slot].pending == 0));
        scheduler.shutdown(Duration::from_secs(2));
        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn a_job_queued_after_a_pause_waits_even_when_the_lane_was_looking()
    -> Result<(), Box<dyn std::error::Error>> {
        pause_during_a_claim(Lane::Fast, true)
    }

    // The semantic lane reads the queue before it reads the clock, so its job
    // is there before the pause.
    #[test]
    fn a_job_claimed_as_a_pause_begins_waits_for_the_resume()
    -> Result<(), Box<dyn std::error::Error>> {
        pause_during_a_claim(Lane::Semantic, false)
    }

    // SPEC-0007-R14, SPEC-0006-R65: the engine passes `counting` on, never a
    // part, and shows the counts of the commit that completes them although a
    // counting step does not advance the commit sequence.
    #[test]
    fn status_reports_counting_until_the_rows_are_complete()
    -> Result<(), Box<dyn std::error::Error>> {
        const FILES: u64 = 30;
        const HOUR: Duration = Duration::from_secs(3_600);
        let dir = TestDir::new("status-counting")?;
        let data = dir.join("data");
        // One file is counted before each command and none in between.
        let hooks = seeky_store::TestHooks {
            counting: seeky_store::CountingPace {
                files: 1,
                time: HOUR,
                pause: HOUR,
                at_least_every: Duration::ZERO,
                retry: HOUR,
            },
            ..seeky_store::TestHooks::default()
        };
        let store = Store::open_with(
            StoreConfig::new(data.clone()),
            Arc::new(VolumeDiskSpace::new(data)),
            hooks,
        )?;
        let harness = Harness::over(
            dir,
            store,
            retry_config(1),
            Vec::new(),
            Reply::Done,
            None,
            false,
        )?;
        let writer = harness.store.writer();
        for index in 0..FILES {
            let file = FileRecord {
                root_id: harness.root.clone(),
                path: harness._dir.join("corpus").join(format!("{index}.txt")),
                title: "file".into(),
                ext: "txt".into(),
                size: 4,
                modified: 1,
                modified_ns: 1,
                file_key: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: "text".into(),
                language: None,
            };
            let passage = seeky_store::PassageRecord {
                ordinal: 0,
                text: "text".into(),
                page: None,
                start: 0,
                end: 4,
                token_len: None,
                locator: None,
                heading_path: None,
            };
            writer
                .submit(WriteCommand::CommitFile {
                    file,
                    passages: vec![passage],
                    jobs_done: Vec::new(),
                })?
                .wait()?;
        }
        let defaults = seeky_store::BackendDefaults::default();
        let recipe = |tokenizer_revision: &str| seeky_core::GenerationRecipe {
            format: seeky_core::GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: Some(seeky_core::SpaceRecipe {
                space_id: "test-space".into(),
                model_id: "test-model".into(),
                revision: "rev-1".into(),
                dimension: 4,
                tokenizer_revision: tokenizer_revision.into(),
                input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
                parity_group: "cpu".into(),
                image_preprocessing: None,
            }),
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.into()),
            lexical: Some(defaults.lexical.clone()),
            filename: Some(defaults.filename.clone()),
            vectors: vec![seeky_core::VectorChoice {
                modality: seeky_core::Modality::Text,
                backend: defaults.vector.clone(),
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            }],
        };
        harness.store.ensure_text_generation(recipe("tok-1"))?;
        writer
            .submit(WriteCommand::BeginGeneration(recipe("tok-2")))?
            .wait()?;

        let status = harness.scheduler.status();
        let [active, building] = status.coverage.as_slice() else {
            return Err(format!("two generations: {:?}", status.coverage).into());
        };
        assert!(active.active);
        assert!(building.counting);
        assert_eq!((building.files_total, building.passages_total), (0, 0));

        for _ in 0..=2 * FILES {
            let setting = ("k".to_string(), "v".to_string());
            writer
                .submit(WriteCommand::Settings(vec![setting]))?
                .wait()?;
        }
        for coverage in harness.scheduler.status().coverage {
            assert!(!coverage.counting);
            assert_eq!(coverage.files_total, FILES);
            assert_eq!(coverage.passages_total, FILES);
        }
        harness.finish();
        Ok(())
    }

    fn retry_config(max_attempts: u32) -> SchedulerConfig {
        SchedulerConfig {
            max_attempts,
            backoff_base_ms: 0,
            backoff_cap_ms: 0,
            longest_sleep_ms: [1; 3],
            ..SchedulerConfig::default()
        }
    }

    // SPEC-0007-R51, ADR-0065 decision 3: the idle sweep runs on the first
    // tick, after a reconcile, while work is left, and otherwise hourly.
    #[test]
    fn cache_sweep_runs_first_after_reconcile_and_hourly() {
        let hour = 3_600_000;
        let fresh = CacheSweepState::default();
        assert!(cache_sweep_due(&fresh, 0, 0, hour), "first idle tick");
        let swept = CacheSweepState {
            last_ms: Some(10_000),
            reconciles_seen: 2,
            unfinished: false,
        };
        assert!(!cache_sweep_due(&swept, 10_000 + hour - 1, 2, hour));
        assert!(cache_sweep_due(&swept, 10_000 + hour, 2, hour), "hourly");
        assert!(
            cache_sweep_due(&swept, 10_001, 3, hour),
            "after a reconcile"
        );
        let unfinished = CacheSweepState {
            unfinished: true,
            ..swept
        };
        assert!(cache_sweep_due(&unfinished, 10_001, 2, hour), "work left");
    }

    // SPEC-0008 R6, R33: a job queued before its class was switched off settles
    // as skipped without reaching an extractor, because the removal of the
    // class's entries runs behind the lanes.
    #[test]
    fn jobs_of_a_disabled_class_never_reach_the_executor() -> Result<(), Box<dyn std::error::Error>>
    {
        let harness = Harness::new(
            "disabled-class",
            retry_config(1),
            Vec::new(),
            Reply::Done,
            None,
            false,
        )?;
        assert!(wait_until(|| harness.executor.calls() == 1), "the document");
        harness
            .store
            .writer()
            .submit(WriteCommand::EnqueueJobs(
                ["main.rs", "photo.png"]
                    .map(|name| NewJob {
                        root_id: harness.root.clone(),
                        rel_path: RelPath(name.into()),
                        lane: Lane::Fast,
                        trigger: JobTrigger::BulkScan,
                        priority: seeky_core::BAND_BULK,
                        generation: GenerationId(0),
                        enqueued_at_ms: harness.clock.now_ms(),
                    })
                    .to_vec(),
            ))?
            .wait()?;
        assert!(
            wait_until(|| harness.counts().is_ok_and(|counts| counts[0].skipped == 2)),
            "both settle as skipped: {:?}",
            harness.counts()
        );
        assert_eq!(harness.executor.calls(), 1, "neither was executed");
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R10: a transient failure backs off (the delay grows with the
    // attempt count) and the retry succeeds.
    #[test]
    fn transient_failure_backs_off_then_succeeds() -> Result<(), Box<dyn std::error::Error>> {
        let harness = Harness::new(
            "transient",
            retry_config(5),
            vec![Reply::Fail(JobErrorKind::Busy)],
            Reply::Done,
            None,
            false,
        )?;
        assert!(
            wait_until(|| harness.counts().is_ok_and(|counts| counts[0].done == 1)),
            "the retry succeeds: {:?}",
            harness.counts()
        );
        assert_eq!(harness.executor.calls(), 2, "one failure, one success");
        let row = harness.row()?;
        assert_eq!(row.state, JobState::Done);
        assert_eq!(row.attempts, 1, "the failed attempt is recorded");
        // The backoff schedule the scheduler uses grows with the attempt count
        // and is deterministic for one job id (the fake seed).
        let config = SchedulerConfig::default();
        let first = backoff_ms(config, &row, 1);
        let second = backoff_ms(config, &row, 2);
        let third = backoff_ms(config, &row, 3);
        assert!(first > 0, "a retry waits at least once");
        assert!(first < second && second < third, "{first} {second} {third}");
        assert_eq!(first, backoff_ms(config, &row, 1), "a fixed seed");
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R10: a permanent failure is recorded once with its typed reason.
    #[test]
    fn permanent_failure_is_recorded_once_with_typed_reason()
    -> Result<(), Box<dyn std::error::Error>> {
        let harness = Harness::new(
            "permanent",
            retry_config(5),
            vec![Reply::Skip(JobErrorKind::Encrypted)],
            Reply::Fail(JobErrorKind::Busy),
            None,
            false,
        )?;
        assert!(
            wait_until(|| harness.counts().is_ok_and(|counts| counts[0].skipped == 1)),
            "the skip is recorded: {:?}",
            harness.counts()
        );
        let row = harness.row()?;
        assert_eq!(row.state, JobState::Skipped);
        assert_eq!(row.last_error, Some(JobErrorKind::Encrypted));
        // The terminal row is never retried, so the executor ran once.
        assert_eq!(harness.executor.calls(), 1);
        assert!(
            harness
                .store
                .read()?
                .ready_jobs(Lane::Fast, None, 10)?
                .is_empty()
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R10: attempts are bounded and exhaustion is terminal.
    #[test]
    fn attempts_are_bounded_and_exhaustion_is_terminal() -> Result<(), Box<dyn std::error::Error>> {
        let harness = Harness::new(
            "exhaustion",
            retry_config(3),
            Vec::new(),
            Reply::Fail(JobErrorKind::Busy),
            None,
            false,
        )?;
        assert!(
            wait_until(|| harness.counts().is_ok_and(|counts| counts[0].failed == 1)),
            "the job ends failed: {:?}",
            harness.counts()
        );
        assert_eq!(
            harness.executor.calls(),
            3,
            "the configured bound is the number of attempts"
        );
        let row = harness.row()?;
        assert_eq!(row.state, JobState::Failed);
        assert_eq!(row.last_error, Some(JobErrorKind::Busy));
        // A failed row is terminal: further passes claim nothing.
        assert!(
            harness
                .store
                .read()?
                .ready_jobs(Lane::Fast, None, 10)?
                .is_empty()
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0012-R60: the quiesce guard stops new claims without becoming the
    // user's pause, waits for the in-flight window, and releases on drop.
    #[test]
    fn benchmark_providers_quiesces_and_restores_scheduler_without_persisting_user_pause()
    -> Result<(), Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let harness = Harness::new(
            "benchmark-quiesce",
            SchedulerConfig::default(),
            vec![Reply::Done],
            Reply::Done,
            Some(gate.clone()),
            false,
        )?;
        assert!(
            wait_until(|| harness.scheduler.status().lanes[0].in_flight == 1),
            "the lane is inside its window"
        );
        let (guard, contended) = harness.scheduler.begin_benchmark(Duration::from_millis(0));
        assert!(contended, "an in-flight window makes the wait expire");
        assert_eq!(
            harness.scheduler.status().lanes[0].paused,
            None,
            "the guard is not the user's pause"
        );
        assert_ne!(
            harness.scheduler.status().governor.mode,
            seeky_core::GovernorMode::Paused,
            "the governor is not switched to paused"
        );

        gate.release();
        assert!(
            wait_until(|| harness.executor.completed.load(Ordering::SeqCst) == 1),
            "the in-flight job finishes"
        );
        // A job enqueued while the guard is held waits for its release.
        harness
            .store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: harness.root.clone(),
                rel_path: RelPath("job2.txt".into()),
                lane: Lane::Fast,
                trigger: JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                generation: GenerationId(0),
                enqueued_at_ms: harness.clock.now_ms(),
            }]))?
            .wait()?;
        assert_eq!(
            harness.executor.calls(),
            1,
            "no new job is claimed while the guard is held"
        );

        drop(guard);
        assert!(
            wait_until(|| harness.executor.completed.load(Ordering::SeqCst) == 2),
            "dropping the guard wakes the lanes"
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0012-R60: a wait that expires runs the test anyway and records the
    // contention instead of waiting forever.
    #[test]
    fn speed_test_runs_contended_after_the_wait_bound() -> Result<(), Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let harness = Harness::new(
            "benchmark-contended",
            SchedulerConfig::default(),
            vec![Reply::Done],
            Reply::Done,
            Some(gate.clone()),
            false,
        )?;
        assert!(
            wait_until(|| harness.scheduler.status().lanes[0].in_flight == 1),
            "the lane is inside its window"
        );
        let (guard, contended) = harness.scheduler.begin_benchmark(Duration::from_millis(10));
        assert!(contended, "the bounded wait reports the contention");
        gate.release();
        drop(guard);
        assert!(
            wait_until(|| harness.executor.completed.load(Ordering::SeqCst) == 1),
            "the lane finishes once the guard is released"
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R38: an abandoned in-flight job stays pending and a committed
    // file survives the shutdown.
    #[test]
    fn shutdown_never_loses_a_committed_file() -> Result<(), Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let harness = Harness::new(
            "shutdown-committed",
            SchedulerConfig::default(),
            vec![Reply::Done],
            Reply::Done,
            Some(gate.clone()),
            true,
        )?;
        assert!(
            wait_until(|| harness.scheduler.status().lanes[0].in_flight == 1),
            "the lane is inside its batch"
        );
        let report = harness.scheduler.shutdown(Duration::from_millis(50));
        assert!(!report.completed, "the parked batch misses the budget");
        assert_eq!(report.abandoned, 1);
        // The committed file is untouched and the abandoned job is pending.
        let snapshot = harness.store.read()?;
        assert_eq!(snapshot.counts()?.documents, 1, "the commit is durable");
        assert_eq!(
            snapshot.job_counts()?[0].pending,
            1,
            "the abandoned job replays"
        );
        drop(snapshot);
        gate.release();
        assert!(
            wait_until(|| harness.executor.completed.load(Ordering::SeqCst) == 1),
            "the abandoned lane returns"
        );
        assert!(
            wait_until(|| harness.scheduler.status().lanes[0].in_flight == 0),
            "the lane records the outcome"
        );
        let _ = harness.store.clone().shutdown();
        Ok(())
    }

    #[test]
    fn an_idle_lane_reports_its_wake_ups() -> Result<(), Box<dyn std::error::Error>> {
        let harness = Harness::new(
            "lane-wakes",
            SchedulerConfig {
                longest_sleep_ms: [1; 3],
                ..SchedulerConfig::default()
            },
            Vec::new(),
            Reply::Done,
            None,
            false,
        )?;
        assert!(
            wait_until(|| {
                let wakes = harness.scheduler.lane_wakes();
                wakes[0].safety + wakes[0].deadline > 0 && wakes[1].safety + wakes[1].deadline > 0
            }),
            "both lanes count the end of a timed wait"
        );
        assert!(
            wait_until(|| {
                harness.scheduler.wake();
                let wakes = harness.scheduler.lane_wakes();
                wakes[0].announced > 0 && wakes[1].announced > 0
            }),
            "both lanes count a wake-up"
        );
        assert_eq!(
            harness.scheduler.lane_wakes()[2],
            crate::indexing::LaneWakes::default(),
            "no thread runs the visual lane"
        );
        harness.finish();
        Ok(())
    }

    fn removed(harness: &Harness) -> FileChangeEvent {
        FileChangeEvent {
            root_id: harness.root.clone(),
            rel_path: RelPath("committed.txt".into()),
            kind: ChangeKind::Removed,
            file_key: None,
            observed_at_ms: 1,
        }
    }

    /// A scheduler whose intake is full: the ingest thread waits at the commit
    /// of a change until the sender is dropped.
    fn full_intake(
        name: &str,
    ) -> Result<(Harness, std::sync::mpsc::Sender<()>), Box<dyn std::error::Error>> {
        let (parked_sender, parked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let armed = Arc::new(AtomicBool::new(false));
        let (hook, released) = (Arc::clone(&armed), Mutex::new(released));
        let dir = TestDir::new(name)?;
        let data = dir.join("data");
        let store = Store::open_with(
            StoreConfig::new(data.clone()),
            Arc::new(VolumeDiskSpace::new(data)),
            seeky_store::TestHooks {
                before_commit: Some(Arc::new(move || {
                    if hook.swap(false, Ordering::SeqCst) {
                        let _ = parked_sender.send(());
                        let _ = released.lock().map(|released| released.recv());
                    }
                })),
                ..Default::default()
            },
        )?;
        let harness = Harness::over(
            dir,
            store,
            SchedulerConfig::default(),
            Vec::new(),
            Reply::Done,
            None,
            true,
        )?;
        assert!(wait_until(
            || harness.scheduler.status().lanes[0].in_flight == 0
        ));
        armed.store(true, Ordering::SeqCst);
        harness.scheduler.submit(removed(&harness));
        parked.recv()?;
        for _ in 0..INTAKE_CAPACITY {
            harness.scheduler.submit(removed(&harness));
        }
        Ok((harness, release))
    }

    // SPEC-0007-R20: a change that finds the intake full waits with its sender,
    // and is not lost.
    #[test]
    fn a_full_intake_holds_the_watcher_back() -> Result<(), Box<dyn std::error::Error>> {
        let (harness, release) = full_intake("intake-holds")?;
        std::fs::write(harness._dir.join("corpus").join("late.txt"), "late")?;
        let late = FileChangeEvent {
            rel_path: RelPath("late.txt".into()),
            kind: ChangeKind::Created,
            ..removed(&harness)
        };
        let (sent, taken) = std::sync::mpsc::channel();
        let scheduler = Scheduler {
            inner: Arc::clone(&harness.scheduler.inner),
        };
        let sender = std::thread::spawn(move || {
            scheduler.submit(late);
            let _ = sent.send(());
        });
        let early = taken.recv_timeout(Duration::from_millis(100));
        assert!(early.is_err(), "the sender waits for room");
        drop(release);
        taken.recv_timeout(Duration::from_secs(60))?;
        assert!(sender.join().is_ok());
        assert!(harness.scheduler.wait_for_intake(Duration::from_secs(60)));
        // A lane may have taken its job already.
        assert!(wait_until(|| {
            let ran = harness.executor.ran.lock().expect("ran");
            ran.iter().any(|job| job.rel_path.as_str() == "late.txt")
        }));
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R67: the exit does not wait for room in a queue that the ingest
    // thread no longer empties.
    #[test]
    fn shutdown_does_not_block_on_a_full_intake() -> Result<(), Box<dyn std::error::Error>> {
        let (harness, release) = full_intake("full-intake")?;
        let (done, ended) = std::sync::mpsc::channel();
        let scheduler = Scheduler {
            inner: Arc::clone(&harness.scheduler.inner),
        };
        std::thread::spawn(move || {
            let _ = done.send(scheduler.shutdown(Duration::from_millis(50)).completed);
        });

        let completed = ended.recv_timeout(Duration::from_secs(60));
        drop(release);
        assert!(!completed?, "the ingest thread was left behind");
        let _ = harness.store.clone().shutdown();
        Ok(())
    }

    /// Blocks on the event bus until a `JobFinished` whose outcome satisfies
    /// `wanted` arrives; the event is emitted after the job's throughput is
    /// recorded, so it is a deterministic sync point.
    fn wait_for_finished(
        events: &Receiver<IndexerEvent>,
        wanted: impl Fn(&JobOutcome) -> bool,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match events.recv_timeout(left) {
                Ok(IndexerEvent::JobFinished { outcome, .. }) if wanted(&outcome) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// A busy fast lane: one job settled, one transient failure deferred to a
    /// retry an hour away. The scheduler clock is frozen, so the one settled
    /// job reads over the one-second floor, and the deferred row keeps the
    /// lane from counting as drained.
    fn lane_with_one_settled_and_one_deferred(
        name: &str,
    ) -> Result<Harness, Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let config = SchedulerConfig {
            max_attempts: 5,
            backoff_base_ms: 3_600_000,
            backoff_cap_ms: 3_600_000,
            longest_sleep_ms: [1; 3],
            ..SchedulerConfig::default()
        };
        let harness = Harness::new(
            name,
            config,
            vec![Reply::Done, Reply::Fail(JobErrorKind::Busy)],
            Reply::Done,
            Some(gate.clone()),
            false,
        )?;
        harness
            .store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: harness.root.clone(),
                rel_path: RelPath("deferred.txt".into()),
                lane: Lane::Fast,
                trigger: JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                generation: GenerationId(0),
                enqueued_at_ms: now_ms(),
            }]))?
            .wait()?;
        gate.release();
        let deferred = || {
            harness
                .counts()
                .is_ok_and(|counts| counts[0].in_backoff == 1)
        };
        assert!(wait_until(deferred), "the second job fails and is deferred");
        // The lane is done with it when it looks for the next one.
        let looked = || harness.scheduler.lane_wakes()[0].announced;
        let before = looked();
        let looks_again = || {
            harness.scheduler.wake();
            looked() > before
        };
        assert!(wait_until(looks_again), "the lane goes on");
        Ok(harness)
    }

    // SPEC-0007-R43: the lane rate is jobs that left the queue per wall-clock
    // second; a deferred retry is still queued and does not count.
    #[test]
    fn lane_throughput_counts_jobs_that_left_the_queue_not_deferred_retries()
    -> Result<(), Box<dyn std::error::Error>> {
        let harness = lane_with_one_settled_and_one_deferred("throughput-count")?;
        assert_eq!(
            harness.counts()?[0].in_backoff,
            1,
            "the failed job waits for its retry"
        );
        let lane = harness.scheduler.status().lanes[0];
        assert_eq!(
            lane.throughput_per_s, 1.0,
            "one job settled; the deferred retry is not throughput"
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R43: a paused lane drains nothing, so it reports zero.
    #[test]
    fn paused_lane_reports_zero_throughput() -> Result<(), Box<dyn std::error::Error>> {
        let harness = lane_with_one_settled_and_one_deferred("throughput-paused")?;
        assert_eq!(harness.scheduler.status().lanes[0].throughput_per_s, 1.0);
        harness
            .scheduler
            .inner
            .governor
            .set_lane_pause_and_emit(Lane::Fast, Some(seeky_core::PauseReason::UserPaused));
        let lane = harness.scheduler.status().lanes[0];
        assert_eq!(lane.paused, Some(seeky_core::PauseReason::UserPaused));
        assert_eq!(lane.throughput_per_s, 0.0, "paused means not draining");
        harness.finish();
        Ok(())
    }

    // SPEC-0007 §4.4 (`0 when idle`): once the backlog drains the lane reads
    // zero, not the speed it had while busy. The clock is frozen, so only the
    // lane going idle can bring the rate back to zero.
    #[test]
    fn drained_lane_reports_zero_throughput() -> Result<(), Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let harness = Harness::new(
            "throughput-drained",
            retry_config(5),
            Vec::new(),
            Reply::Done,
            Some(gate.clone()),
            false,
        )?;
        let events = harness.scheduler.subscribe();
        gate.release();
        assert!(
            wait_for_finished(&events, |outcome| matches!(
                outcome,
                JobOutcome::Done { .. }
            )),
            "the job finishes"
        );
        assert!(
            wait_until(|| {
                let lane = harness.scheduler.status().lanes[0];
                lane.pending == 0 && lane.in_flight == 0 && lane.throughput_per_s == 0.0
            }),
            "an idle lane reports zero throughput: {:?}",
            harness.scheduler.status().lanes[0]
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R76: the fast lane runs no model, so it is the CPU while a job
    // is in flight, and nothing without one.
    #[test]
    fn the_fast_lane_runs_on_the_cpu_while_it_works() -> Result<(), Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let harness = Harness::new(
            "fast-processor",
            retry_config(5),
            Vec::new(),
            Reply::Done,
            Some(gate.clone()),
            false,
        )?;
        assert!(wait_until(|| harness.executor.calls() == 1));
        let lanes = harness.scheduler.status().lanes;
        assert_eq!(lanes[0].in_flight, 1);
        assert_eq!(lanes[0].processor, Some(seeky_core::Processor::Cpu));
        assert_eq!(lanes[1].processor, None);
        assert_eq!(lanes[2].processor, None);

        gate.release();
        assert!(wait_until(
            || harness.scheduler.status().lanes[0].in_flight == 0
        ));
        assert_eq!(harness.scheduler.status().lanes[0].processor, None);
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R44: with a steady measured rate the lane reports the jobs
    // still ready over that rate, rounded up, and withdraws it when it pauses
    // or drains. The executor advances the fake clock one second per job and
    // parks on the tenth, so nine jobs settle at +1 s … +9 s.
    #[test]
    fn steady_lane_reports_jobs_ready_over_its_measured_rate()
    -> Result<(), Box<dyn std::error::Error>> {
        let gate = Gate::new();
        let park = Gate::new();
        let harness = Harness::new(
            "eta-steady",
            retry_config(5),
            Vec::new(),
            Reply::Done,
            Some(gate.clone()),
            false,
        )?;
        let queued: Vec<NewJob> = (1..30)
            .map(|index| NewJob {
                root_id: harness.root.clone(),
                rel_path: RelPath(format!("job-{index}.txt")),
                lane: Lane::Fast,
                trigger: JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                generation: GenerationId(0),
                enqueued_at_ms: now_ms(),
            })
            .collect();
        harness
            .store
            .writer()
            .submit(WriteCommand::EnqueueJobs(queued))?
            .wait()?;
        let started_ms = harness.clock.now_ms();
        if let Ok(mut step) = harness.executor.step.lock() {
            *step = Some((harness.clock.clone(), 1_000));
        }
        if let Ok(mut park_at) = harness.executor.park_at.lock() {
            *park_at = Some((10, park.clone()));
        }
        gate.release();
        assert!(
            wait_until(|| harness.clock.now_ms() == started_ms + 10_000),
            "nine jobs settled and the tenth is parked"
        );

        // 9 jobs over the 10 s the lane has been busy: 0.9/s. Of 30 queued,
        // 21 remain (the parked one is still pending): ceil(21 / 0.9) = 24 s.
        let lane = harness.scheduler.status().lanes[0];
        assert_eq!(lane.pending, 21);
        assert!(
            (lane.throughput_per_s - 0.9).abs() < 0.001,
            "{}",
            lane.throughput_per_s
        );
        assert_eq!(lane.eta_s, Some(24));
        assert_eq!(
            harness.scheduler.status().lanes[1].eta_s,
            None,
            "the semantic lane has no backlog"
        );

        // A paused lane drains nothing and promises nothing.
        harness
            .scheduler
            .inner
            .governor
            .set_lane_pause_and_emit(Lane::Fast, Some(seeky_core::PauseReason::UserPaused));
        let paused = harness.scheduler.status().lanes[0];
        assert_eq!(paused.eta_s, None);
        assert_eq!(paused.throughput_per_s, 0.0);
        harness
            .scheduler
            .inner
            .governor
            .set_lane_pause_and_emit(Lane::Fast, None);

        // Once the queue drains there is nothing left to estimate.
        park.release();
        assert!(
            wait_until(|| harness.counts().is_ok_and(|counts| counts[0].done == 30)),
            "the lane drains: {:?}",
            harness.counts()
        );
        assert!(
            wait_until(|| {
                let lane = harness.scheduler.status().lanes[0];
                lane.pending == 0 && lane.eta_s.is_none() && lane.throughput_per_s == 0.0
            }),
            "a drained lane reports no estimate: {:?}",
            harness.scheduler.status().lanes[0]
        );
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R44: one settled job in no time is not evidence for an estimate.
    #[test]
    fn thin_evidence_offers_no_estimate() -> Result<(), Box<dyn std::error::Error>> {
        let harness = lane_with_one_settled_and_one_deferred("eta-thin")?;
        let lane = harness.scheduler.status().lanes[0];
        assert_eq!(lane.throughput_per_s, 1.0);
        assert_eq!(lane.eta_s, None, "{lane:?}");
        harness.finish();
        Ok(())
    }

    // SPEC-0007-R44: the backlog must be final before it is promised.
    #[test]
    fn estimate_is_offered_only_while_the_backlog_is_final() {
        use seeky_core::ReconcileState;
        let idle = ReconcileState::Idle;
        assert!(eta_offered(Lane::Fast, false, &idle, 100));
        assert!(eta_offered(Lane::Semantic, false, &idle, 0));
        assert!(
            !eta_offered(Lane::Fast, true, &idle, 100),
            "a paused lane promises nothing"
        );
        for walking in [
            ReconcileState::Walking { scanned: 10 },
            ReconcileState::JournalReplay { since: 1 },
            ReconcileState::Failed {
                reason: JobErrorKind::Busy,
            },
        ] {
            assert!(
                !eta_offered(Lane::Fast, false, &walking, 100),
                "jobs may still be added: {walking:?}"
            );
        }
        assert!(
            !eta_offered(Lane::Semantic, false, &idle, 1),
            "semantic waits on the fast lane while it has ready jobs"
        );
    }

    #[test]
    fn unstarted_scheduler_waits_for_start_threads_before_claiming()
    -> Result<(), Box<dyn std::error::Error>> {
        // Regression: `Engine::open` must bind `engine_state` before any lane
        // thread can claim a pending semantic job.
        let dir = TestDir::new("unstarted")?;
        let store = Store::open(
            seeky_store::StoreConfig::new(dir.0.clone()),
            Arc::new(seeky_store::VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("root");
        std::fs::create_dir_all(&root_path)?;
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().to_string(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id,
                rel_path: RelPath("note.txt".into()),
                lane: Lane::Fast,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(0),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;

        let executor = Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None));
        let control = Control::new();
        let events = Arc::new(EventBus::default());
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            seeky_core::GovernorCeilings::default(),
            Arc::new(crate::indexing::SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = crate::indexing::ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            crate::indexing::ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            executor.clone(),
            events,
            control,
            clock,
            SchedulerConfig {
                longest_sleep_ms: [5; 3],
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(crate::indexing::UnknownMemory),
            reconcile,
        );

        // Before `start_threads`, no lane thread exists to claim the job.
        assert_eq!(executor.calls(), 0);
        assert_eq!(scheduler.status().lanes[0].pending, 1);

        scheduler.start_threads(|| {});
        // Calling a second time is a harmless no-op.
        scheduler.start_threads(|| {});
        assert!(wait_until(|| executor.calls() == 1));
        assert!(wait_until(|| scheduler.status().lanes[0].pending == 0));

        scheduler.shutdown(Duration::from_secs(2));
        store.shutdown()?;
        Ok(())
    }

    // SPEC-0007-R55, ADR-0071: even when the memory gauge stays permanently
    // above the ceiling after all 3 relief stages, the scheduler automatically
    // resumes in crawl mode on the injected clock and settles the job without
    // any user action or restart.
    #[test]
    fn memory_pressure_resumes_automatically_in_crawl_mode_when_floor_stays_high()
    -> seeky_store::Result<()> {
        let dir = TestDir::new("memory-pressure-crawl-resume").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.0.clone()),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("root");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id,
                rel_path: RelPath("stuck.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(1),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;

        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        // Permanently pinned 256 MB above ceiling (relief does NOT lower it).
        let gauge = Arc::new(AtomicU64::new(ceiling + 256 * 1024 * 1024));
        let executor = Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None));
        let control = Control::new();
        let events = Arc::new(EventBus::default());
        let fake_clock = Arc::new(FakeClock::new(1_000));
        let clock: Arc<dyn Clock> = fake_clock.clone();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            code_indexing.clone(),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor.clone(),
            executor.clone(),
            events,
            control,
            clock,
            SchedulerConfig {
                longest_sleep_ms: [5; 3],
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(FakeMemory(Arc::clone(&gauge))),
            reconcile,
        );
        scheduler.start_threads(|| {});

        // Wait until Stage 1 relief has fired and the lane is parked in cooldown.
        assert!(wait_until(|| executor
            .pressure_calls
            .load(Ordering::SeqCst)
            >= 1));
        assert_eq!(executor.calls(), 0, "parked during initial cooldown");

        // Advance injected clock past the 5 s cooldown -> crawl mode resumes
        // automatically without any user action.
        fake_clock.advance(crate::indexing::governor::INITIAL_PRESSURE_COOLDOWN_MS);
        assert!(wait_until(|| scheduler.status().lanes[1].pending == 0));
        assert_eq!(executor.calls(), 1);

        scheduler.shutdown(Duration::from_secs(2));
        store.shutdown()?;
        Ok(())
    }

    // SPEC-0007-R55, ADR-0071: a multi-job semantic backlog drains to 100%
    // under a permanent ceiling violation without user intervention while the
    // fast lane remains completely unblocked.
    #[test]
    fn crawl_mode_drains_backlog_under_permanent_ceiling_violation_without_user_action()
    -> seeky_store::Result<()> {
        let dir = TestDir::new("memory-pressure-crawl-drain").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.0.clone()),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("root");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        let jobs = vec![
            NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("fast-1.txt".into()),
                lane: Lane::Fast,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(0),
                enqueued_at_ms: 1_000,
            },
            NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("sem-1.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(1),
                enqueued_at_ms: 1_000,
            },
            NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("sem-2.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(1),
                enqueued_at_ms: 1_000,
            },
            NewJob {
                root_id,
                rel_path: RelPath("sem-3.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(1),
                enqueued_at_ms: 1_000,
            },
        ];
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(jobs))?
            .wait()?;

        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        let gauge = Arc::new(AtomicU64::new(ceiling + 512 * 1024 * 1024));
        let executor = Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None));
        let control = Control::new();
        let events = Arc::new(EventBus::default());
        let fake_clock = Arc::new(FakeClock::new(1_000));
        let clock: Arc<dyn Clock> = fake_clock.clone();
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            code_indexing.clone(),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor.clone(),
            executor.clone(),
            events,
            control,
            clock,
            SchedulerConfig {
                longest_sleep_ms: [5; 3],
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(FakeMemory(Arc::clone(&gauge))),
            reconcile,
        );
        scheduler.start_threads(|| {});

        // Fast lane drains immediately even while semantic lane is under pressure.
        assert!(wait_until(|| scheduler.status().lanes[0].pending == 0));

        // Advancing the injected clock once the lane re-parks drains all 3
        // semantic jobs automatically.
        for expected in 2..=4 {
            assert!(wait_until(|| {
                governor.lane_has_pause(Lane::Semantic, seeky_core::PauseReason::MemoryPressure)
            }));
            fake_clock.advance(crate::indexing::governor::MAX_PRESSURE_COOLDOWN_MS);
            assert!(
                wait_until(|| executor.calls() >= expected),
                "semantic job {expected} must settle via crawl mode without user action"
            );
        }
        assert!(wait_until(|| scheduler.status().lanes[1].pending == 0));
        assert_eq!(executor.calls(), 4);

        scheduler.shutdown(Duration::from_secs(2));
        store.shutdown()?;
        Ok(())
    }

    // SPEC-0017, ADR-0071: memory_pressure.* diagnostic events carry only
    // counts, MB, stage, and reason — never user paths or document content.
    #[test]
    fn memory_pressure_events_emit_redacted_diagnostics() {
        let stage = crate::indexing::PressureReliefStage::IndexingAndStore;
        assert_eq!(stage.as_str(), "stage1_indexing_store");
        assert_eq!(
            crate::indexing::PressureReliefStage::RerankerAndTrim.as_str(),
            "stage2_reranker_trim"
        );
        assert_eq!(
            crate::indexing::PressureReliefStage::IdleEmbedderAndTrim.as_str(),
            "stage3_idle_embedder_trim"
        );
    }

    // SPEC-0007-R50: a pressure pause calls the relief hook; the gauge falls
    // and the semantic lane resumes without a restart.
    #[test]
    fn memory_pressure_releases_the_indexing_session_and_resumes() -> seeky_store::Result<()> {
        let dir = TestDir::new("memory-pressure-resume").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.0.clone()),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("root");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id,
                rel_path: RelPath("doc.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(1),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;

        let ceiling = GovernorCeilings::default().effective_memory_ceiling();
        let gauge = Arc::new(AtomicU64::new(ceiling + 1));
        let executor = Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None));
        *executor.pressure_gauge.lock().expect("gauge") = Some((Arc::clone(&gauge), ceiling / 2));
        let control = Control::new();
        let events = Arc::new(EventBus::default());
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            executor.clone(),
            events,
            control,
            clock,
            SchedulerConfig {
                longest_sleep_ms: [5; 3],
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(FakeMemory(Arc::clone(&gauge))),
            reconcile,
        );

        scheduler.start_threads(|| {});
        assert!(wait_until(|| executor.calls() == 1));
        assert!(executor.pressure_calls.load(Ordering::SeqCst) >= 1);

        scheduler.shutdown(Duration::from_secs(2));
        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn in_flight_partial_commit_does_not_finalize_job_early() -> seeky_store::Result<()> {
        let dir = TestDir::new("partial-commit").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("scanned.pdf".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(0),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;
        let job = store
            .read()?
            .job_row(&root_id, "scanned.pdf", Lane::Semantic, GenerationId(0))?
            .expect("job enqueued");

        let events = Arc::new(EventBus::default());
        let event_rx = events.subscribe();
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        let (tracker, _summary_rx) = ScopeTracker::new(ReindexScope::All);
        let control = &scheduler.inner.control;
        assert!(tracker.add(control, [JobKey::of(&job)]));
        tracker.finish_walk();
        control.scopes.add(tracker.clone());

        let pending = store.writer().submit(WriteCommand::CommitEmbeddings {
            generation: GenerationId(1),
            entries: Vec::new(),
            jobs_done: Vec::new(),
        })?;
        let batch = crate::indexing::BatchExecution {
            head: JobExecution::progress_with(JobOutcome::Done {
                passages: 1,
                embedded: 1,
                cached: 0,
            }),
            companions: Vec::new(),
            pending_commit: Some(pending),
        };
        scheduler
            .inner
            .in_flight
            .lock()
            .unwrap()
            .insert(job.id, (Lane::Semantic, JobKey::of(&job)));
        let mut slot: Option<InFlightCommit> = None;
        if let Some(pending) = batch.pending_commit {
            slot = Some(InFlightCommit {
                pending,
                job: job.clone(),
                outcome: batch.head.outcome,
                ocr: batch.head.ocr,
                companions: batch.companions,
                partial: batch.head.partial,
            });
        }
        flush_commit(&scheduler.inner, Lane::Semantic, &mut slot);

        let finished: Vec<_> = event_rx
            .try_iter()
            .filter(|e| matches!(e, IndexerEvent::JobFinished { .. }))
            .collect();
        assert!(
            finished.is_empty(),
            "partial overlapped commit must not emit JobFinished"
        );
        assert!(
            tracker.unless_ended(|_| ()),
            "partial overlapped commit must not resolve ScopeTracker"
        );
        assert!(
            !scheduler
                .inner
                .in_flight
                .lock()
                .unwrap()
                .contains_key(&job.id),
            "flushed partial commit must release in_flight id"
        );

        store.shutdown()?;
        Ok(())
    }

    // SPEC-0006-R83: what a commit wrote can be read before its submission
    // resolves. The job is still the lane's then, and counts as such.
    #[test]
    fn a_job_is_in_flight_until_its_commit_resolves() -> seeky_store::Result<()> {
        let dir = TestDir::new("visible-commit").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("note.txt".into()),
                lane: Lane::Fast,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(0),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;
        let job = store
            .read()?
            .job_row(&root_id, "note.txt", Lane::Fast, GenerationId(0))?
            .expect("job enqueued");
        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        scheduler
            .inner
            .in_flight
            .lock()
            .unwrap()
            .insert(job.id, (Lane::Fast, JobKey::of(&job)));
        let held = || {
            scheduler
                .inner
                .in_flight
                .lock()
                .unwrap()
                .contains_key(&job.id)
        };

        // The writer stays where the commit can be read and is not resolved.
        let (visible, reached) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Mutex::new(released);
        store.on_commit(move |step| {
            if step == seeky_store::CommitStep::Visible {
                let _ = visible.send(());
                let _ = released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(30));
            }
        });
        let outcome = JobOutcome::Done {
            passages: 1,
            embedded: 0,
            cached: 0,
        };
        let pending = store.writer().submit(WriteCommand::FinishJob {
            id: job.id,
            outcome,
        })?;
        let mut slot = Some(InFlightCommit {
            pending,
            job: job.clone(),
            outcome,
            ocr: None,
            companions: Vec::new(),
            partial: false,
        });
        std::thread::scope(|scope| {
            scope.spawn(|| flush_commit(&scheduler.inner, Lane::Fast, &mut slot));
            reached.recv_timeout(Duration::from_secs(30)).unwrap();
            let row =
                store
                    .read()
                    .unwrap()
                    .job_row(&root_id, "note.txt", Lane::Fast, GenerationId(0));
            assert!(
                row.unwrap()
                    .is_none_or(|row| row.state != seeky_core::JobState::Pending),
                "the commit can be read"
            );
            assert!(held(), "not resolved, so the job is still in flight");
            drop(release);
        });
        assert!(!held());

        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn superseded_embedding_commit_does_not_finalize_settled_jobs() -> seeky_store::Result<()> {
        let dir = TestDir::new("superseded-commit").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("doc.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(1),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;
        let job = store
            .read()?
            .job_row(&root_id, "doc.txt", Lane::Semantic, GenerationId(1))?
            .expect("job enqueued");

        let events = Arc::new(EventBus::default());
        let event_rx = events.subscribe();
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );

        let pending = store.writer().submit(WriteCommand::CommitEmbeddings {
            generation: GenerationId(1),
            entries: vec![seeky_store::EmbeddedUnit {
                unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(999_999)),
                parity_group: "test-parity".into(),
                input: "hello".into(),
                values: vec![1.0, 0.0],
            }],
            jobs_done: vec![job.id],
        })?;
        scheduler
            .inner
            .in_flight
            .lock()
            .unwrap()
            .insert(job.id, (Lane::Semantic, JobKey::of(&job)));
        let mut slot = Some(InFlightCommit {
            pending,
            job: job.clone(),
            outcome: JobOutcome::Done {
                passages: 1,
                embedded: 1,
                cached: 0,
            },
            ocr: None,
            companions: Vec::new(),
            partial: false,
        });
        flush_commit(&scheduler.inner, Lane::Semantic, &mut slot);

        let finished: Vec<_> = event_rx
            .try_iter()
            .filter(|e| matches!(e, IndexerEvent::JobFinished { .. }))
            .collect();
        assert!(
            finished.is_empty(),
            "superseded commit left the job pending and must not emit JobFinished"
        );
        let row = store
            .read()?
            .job_row(&root_id, "doc.txt", Lane::Semantic, GenerationId(1))?
            .expect("job row");
        assert_eq!(row.state, JobState::Pending);

        store.shutdown()?;
        Ok(())
    }

    // SPEC-0009-R40: the commit of a changed file gives its semantic job a new
    // number. The old run, whose commit is taken or refused, ends nothing.
    #[test]
    fn an_old_run_of_a_renumbered_job_ends_nothing() -> seeky_store::Result<()> {
        let dir = TestDir::new("renumbered-job").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        let submit = |command| store.writer().submit(command)?.wait();
        submit(WriteCommand::AddRoot {
            path: root_path.to_string_lossy().into_owned(),
        })?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        let path = root_path.join("doc.txt");
        std::fs::write(&path, "hello").unwrap();
        let mut file = crate::indexer::file_row(&path, &std::fs::metadata(&path).unwrap());
        file.content = "hello".into();
        let commit_file = || {
            submit(WriteCommand::CommitFile {
                file: crate::indexing::lanes::file_record_of(&root_id, &file),
                passages: Vec::new(),
                jobs_done: Vec::new(),
            })
        };
        commit_file()?;
        submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root_id.clone(),
            rel_path: RelPath("doc.txt".into()),
            lane: Lane::Semantic,
            trigger: JobTrigger::Watcher,
            priority: 1,
            generation: GenerationId(0),
            enqueued_at_ms: 1_000,
        }]))?;
        let row = || {
            store
                .read()?
                .job_row(&root_id, "doc.txt", Lane::Semantic, GenerationId(0))
        };
        let old = row()?.expect("job enqueued");
        commit_file()?;
        let new = row()?.expect("job row");
        assert_ne!(new.id, old.id);

        let events = Arc::new(EventBus::default());
        let event_rx = events.subscribe();
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        let (tracker, _summary_rx) = ScopeTracker::new(ReindexScope::All);
        assert!(tracker.add(&scheduler.inner.control, [JobKey::of(&old)]));
        tracker.finish_walk();
        scheduler.inner.control.scopes.add(tracker.clone());

        let done = JobOutcome::Done {
            passages: 0,
            embedded: 0,
            cached: 0,
        };
        let finish = WriteCommand::FinishJob {
            id: old.id,
            outcome: done,
        };
        let refused = WriteCommand::CommitEmbeddings {
            generation: GenerationId(1),
            entries: Vec::new(),
            jobs_done: vec![old.id],
        };
        for command in [finish, refused] {
            let mut slot = Some(InFlightCommit {
                pending: store.writer().submit(command)?,
                job: old.clone(),
                outcome: done,
                ocr: None,
                companions: Vec::new(),
                partial: false,
            });
            flush_commit(&scheduler.inner, Lane::Semantic, &mut slot);

            assert!(
                !event_rx
                    .try_iter()
                    .any(|e| matches!(e, IndexerEvent::JobFinished { .. })),
                "the job of the new number has not run"
            );
            assert!(tracker.unless_ended(|_| ()));
        }
        assert_eq!(row()?.expect("job row").state, JobState::Pending);

        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn flush_commit_error_defers_job_and_settles_tracker() -> seeky_store::Result<()> {
        let dir = TestDir::new("flush-commit-err").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("fail.txt".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(99),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;
        let file_path = root_path.join("fail.txt");
        std::fs::write(&file_path, "hello").unwrap();
        let meta = std::fs::metadata(&file_path).unwrap();
        let mut row = crate::indexer::file_row(&file_path, &meta);
        row.content = "hello".into();
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: FileRecord {
                    root_id: root_id.clone(),
                    path: "fail.txt".into(),
                    title: row.title,
                    ext: row.ext,
                    size: row.size,
                    modified: row.modified,
                    modified_ns: row.modified_ns,
                    file_key: row.file_key,
                    doc_context: None,
                    lossy_replacements: 0,
                    extract_recipe: None,
                    content: row.content,
                    language: None,
                },
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: "hello".into(),
                    page: None,
                    start: 0,
                    end: 5,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                jobs_done: Vec::new(),
            })?
            .wait()?;
        let file_id = store
            .read()?
            .file_id_by_rel_path(&root_id, "fail.txt")?
            .expect("file committed");
        let passages = store.read()?.passages_for_file(file_id)?;
        let job = store
            .read()?
            .job_row(&root_id, "fail.txt", Lane::Semantic, GenerationId(99))?
            .expect("job enqueued");

        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        let (tracker, _summary_rx) = ScopeTracker::new(ReindexScope::All);
        let control = &scheduler.inner.control;
        assert!(tracker.add(control, [JobKey::of(&job)]));
        tracker.finish_walk();
        control.scopes.add(tracker.clone());

        let pending = store.writer().submit(WriteCommand::CommitEmbeddings {
            generation: GenerationId(99),
            entries: vec![seeky_store::EmbeddedUnit {
                unit: seeky_core::UnitRef::Passage(seeky_core::PassageId(passages[0].id)),
                parity_group: "missing-parity".into(),
                input: "hello".into(),
                values: vec![1.0, 0.0],
            }],
            jobs_done: vec![job.id],
        })?;
        scheduler
            .inner
            .in_flight
            .lock()
            .unwrap()
            .insert(job.id, (Lane::Semantic, JobKey::of(&job)));
        let mut slot = Some(InFlightCommit {
            pending,
            job: job.clone(),
            outcome: JobOutcome::Done {
                passages: 1,
                embedded: 1,
                cached: 0,
            },
            ocr: None,
            companions: Vec::new(),
            partial: false,
        });
        flush_commit(&scheduler.inner, Lane::Semantic, &mut slot);

        assert!(
            !tracker.unless_ended(|_| ()),
            "flush_commit error must settle ScopeTracker so callers never hang"
        );
        let row = store
            .read()?
            .job_row(&root_id, "fail.txt", Lane::Semantic, GenerationId(99))?
            .expect("job row");
        assert_ne!(
            row.state,
            JobState::Pending,
            "non-transient flush_commit error must finish or defer the job instead of leaving it immediately pending"
        );

        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn non_transient_job_failure_finishes_without_busy_loop() -> seeky_store::Result<()> {
        let dir = TestDir::new("non-transient-fail").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath("corrupt.pdf".into()),
                lane: Lane::Fast,
                trigger: JobTrigger::BulkScan,
                priority: 10,
                generation: GenerationId(0),
                enqueued_at_ms: 1_000,
            }]))?
            .wait()?;

        let executor = Arc::new(ScriptedExecutor::new(
            vec![Reply::Fail(JobErrorKind::Corrupt)],
            Reply::Fail(JobErrorKind::Corrupt),
            None,
        ));
        let control = Control::new();
        let events = Arc::new(EventBus::default());
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            executor.clone(),
            events,
            control,
            clock,
            SchedulerConfig {
                longest_sleep_ms: [5; 3],
                max_attempts: 4,
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        scheduler.start_threads(|| {});
        let settled = wait_until(|| {
            store
                .read()
                .ok()
                .and_then(|s| {
                    s.job_row(&root_id, "corrupt.pdf", Lane::Fast, GenerationId(0))
                        .ok()
                })
                .flatten()
                .is_some_and(|row| row.state == JobState::Failed)
        });
        scheduler.shutdown(Duration::from_secs(2));

        assert!(
            settled,
            "non-transient JobOutcome::Failed must transition to Failed on first attempt without spinning (calls={})",
            executor.calls()
        );
        assert_eq!(
            executor.calls(),
            1,
            "non-transient failure must run exactly once"
        );

        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn cancelled_head_of_line_jobs_do_not_starve_remaining_queue() -> seeky_store::Result<()> {
        let dir = TestDir::new("cancelled-hol").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();

        // Enqueue 70 high-priority cancelled jobs (> default ready_window=64)
        // followed by 1 lower-priority live job on both Fast and Semantic lanes.
        let mut jobs = Vec::with_capacity(142);
        let control = Control::new();
        for i in 0..70 {
            let rel = RelPath(format!("cancelled-{i:03}.txt"));
            for lane in [Lane::Fast, Lane::Semantic] {
                let job = NewJob {
                    root_id: root_id.clone(),
                    rel_path: rel.clone(),
                    lane,
                    trigger: JobTrigger::BulkScan,
                    priority: 1,
                    generation: GenerationId(0),
                    enqueued_at_ms: 1_000 + i,
                };
                control.cancel_keys([JobKey::of_new(&job)]);
                jobs.push(job);
            }
        }
        let live_fast = NewJob {
            root_id: root_id.clone(),
            rel_path: RelPath("live.txt".into()),
            lane: Lane::Fast,
            trigger: JobTrigger::BulkScan,
            priority: 100,
            generation: GenerationId(0),
            enqueued_at_ms: 2_000,
        };
        jobs.push(live_fast);
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(jobs))?
            .wait()?;

        let events = Arc::new(EventBus::default());
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(2_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig {
                ready_window: 64,
                ..SchedulerConfig::default()
            },
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );

        let mut prefetch = (u64::MAX, VecDeque::new());
        let claimed = claim_fast(&scheduler.inner, &mut prefetch).expect("claim");
        assert_eq!(
            claimed.as_ref().map(|j| j.rel_path.as_str()),
            Some("live.txt"),
            "70 cancelled head-of-line jobs must not starve the 71st live job"
        );

        store.shutdown()?;
        Ok(())
    }

    // SPEC-0007-R54: the idle vacuum is bounded, but it re-arms itself while
    // the freelist stays non-empty. Removing a root must reclaim its pages over
    // a few idle ticks at the configured interval, not wait for the next hourly
    // cache sweep.
    #[test]
    fn remove_root_rearms_idle_vacuum_until_freelist_empty() -> seeky_store::Result<()> {
        let dir = TestDir::new("remove-root-vacuum").unwrap();
        // The writer frees pages itself right after a removal; without that the
        // idle ticks have all of them to do, whoever is faster.
        let store = Store::open_with(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
            seeky_store::TestHooks {
                vacuum_after_delete_pages: Some(0),
                ..seeky_store::TestHooks::default()
            },
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        // The removal gives back 4,096 pages itself, at any time after its commit.
        // This tree has more, so the idle ticks always find some.
        for index in 0..150_u64 {
            let name = format!("file-{index}.txt");
            let words = (0..4_000).map(|word| {
                let number = (index * 4_000 + word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                format!("{number:016x} ")
            });
            let text: String = words.collect();
            store
                .writer()
                .submit(WriteCommand::CommitFile {
                    file: FileRecord {
                        root_id: root_id.clone(),
                        path: root_path.join(&name),
                        title: name.clone(),
                        ext: "txt".into(),
                        size: 4_096,
                        modified: 1,
                        modified_ns: 1,
                        file_key: None,
                        language: Some("en".into()),
                        doc_context: None,
                        lossy_replacements: 0,
                        extract_recipe: None,
                        content: String::new(),
                    },
                    passages: vec![seeky_store::PassageRecord {
                        ordinal: 0,
                        page: None,
                        start: 0,
                        end: 4_000 * 17,
                        text,
                        token_len: None,
                        locator: None,
                        heading_path: None,
                    }],
                    jobs_done: Vec::new(),
                })?
                .wait()?;
        }

        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let clock = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let config = SchedulerConfig {
            longest_sleep_ms: [1; 3],
            // So that one tick is not enough.
            vacuum_pages_per_tick: 256,
            ..SchedulerConfig::default()
        };
        let interval_ms = config.vacuum_interval_ms;
        let pages_per_tick = config.vacuum_pages_per_tick;
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock.clone(),
            config,
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );

        store
            .writer()
            .submit(WriteCommand::RemoveRoot { id: root_id })?
            .wait()?;
        let freed = store.read()?.freelist_pages()?;
        assert!(
            freed > u64::from(pages_per_tick),
            "removing the tree leaves {freed} pages"
        );

        // Idle ticks at the configured interval: the pages go, and no tick
        // waits for the hourly cache sweep to come round.
        let mut ticks = 0_u64;
        while store.read()?.freelist_pages()? > 0 && ticks < 16 {
            clock.advance(interval_ms);
            vacuum_tick(&scheduler.inner);
            ticks += 1;
        }
        let left = store.read()?.freelist_pages()?;
        assert_eq!(left, 0, "the re-armed idle vacuum empties the freelist");
        let needed = freed.div_ceil(u64::from(pages_per_tick));
        assert!(
            ticks <= needed + 1,
            "{ticks} idle ticks for {freed} pages at {pages_per_tick} per tick"
        );
        store.shutdown()?;
        Ok(())
    }

    // SPEC-0007-R65: the merge that a removal leaves runs in steps, only while
    // nothing else does, and comes to an end.
    #[test]
    fn idle_merge_runs_only_when_idle_and_stops_when_nothing_is_due() -> seeky_store::Result<()> {
        let dir = TestDir::new("idle-merge").unwrap();
        let steps = Arc::new(AtomicU64::new(0));
        let store = Store::open_with(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
            seeky_store::TestHooks {
                lexical_merge_steps: Some(steps.clone()),
                ..seeky_store::TestHooks::default()
            },
        )?;
        let root_path = dir.join("corpus");
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();
        let write = |name: &str, passages: usize| -> seeky_store::Result<()> {
            store
                .writer()
                .submit(WriteCommand::CommitFile {
                    file: FileRecord {
                        root_id: root_id.clone(),
                        path: root_path.join(name),
                        title: name.into(),
                        ext: "txt".into(),
                        size: 1,
                        modified: 1,
                        modified_ns: 1,
                        file_key: None,
                        language: None,
                        doc_context: None,
                        lossy_replacements: 0,
                        extract_recipe: None,
                        content: String::new(),
                    },
                    passages: (0..passages)
                        .map(|ordinal| seeky_store::PassageRecord {
                            ordinal: ordinal as i64,
                            text: format!("{name} w{} w{}", ordinal * 31, ordinal * 57),
                            page: None,
                            start: 0,
                            end: 1,
                            token_len: None,
                            locator: None,
                            heading_path: None,
                        })
                        .collect(),
                    jobs_done: Vec::new(),
                })?
                .wait()?;
            Ok(())
        };

        let control = Control::new();
        let clock = Arc::new(FakeClock::new(1_000));
        let config = SchedulerConfig {
            // One step per tick, small enough that the merge needs several.
            merge_pages_per_step: 1,
            merge_tick_ms: 0,
            ..SchedulerConfig::default()
        };
        let pause_ms = config.merge_pause_ms;
        let events = Arc::new(EventBus::default());
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control.clone(),
            clock.clone(),
            config,
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        let ran = || steps.load(Ordering::SeqCst);
        let set_drained = |fast: bool, semantic: bool| {
            let mut drained = scheduler.inner.drained.lock().unwrap();
            drained[lane_slot(Lane::Fast)] = fast;
            drained[lane_slot(Lane::Semantic)] = semantic;
        };
        let finish = || {
            let before = ran();
            while store.lexical_merge_due() {
                clock.advance(pause_ms);
                merge_tick(&scheduler.inner);
                if store.lexical_merge_due() {
                    // SPEC-0007-R72: an idle lane sleeps until the next step.
                    let merge = housekeeping_in_ms(&scheduler.inner)[3];
                    assert_eq!(merge, Some(pause_ms));
                }
                assert!(ran() < before + 1_000, "the steps must come to an end");
            }
            ran() - before
        };

        // What is not idle: a lane with work, a search.
        write("kept.txt", 2_000)?;
        write("removed.txt", 2_000)?;
        assert!(store.lexical_merge_due(), "looked for once after an open");
        for (fast, semantic) in [(false, true), (true, false)] {
            set_drained(fast, semantic);
            merge_tick(&scheduler.inner);
        }
        set_drained(true, true);
        let search = control.query_guard();
        merge_tick(&scheduler.inner);
        assert_eq!(ran(), 0);
        drop(search);
        finish();

        // Nothing is due: no step, however often the lane is idle.
        let before = ran();
        clock.advance(pause_ms);
        merge_tick(&scheduler.inner);
        assert_eq!(ran(), before);

        // A removal makes it due. One step per tick, with a pause between two.
        let removed = store
            .read()?
            .file_ids_under_path(&root_id, &root_path.join("removed.txt"))?[0];
        store
            .writer()
            .submit(WriteCommand::DeleteFile(removed))?
            .wait()?;
        clock.advance(pause_ms);
        merge_tick(&scheduler.inner);
        merge_tick(&scheduler.inner);
        assert_eq!(ran(), before + 1);
        assert!(finish() > 1, "the removal leaves more than one step");
        store.shutdown()?;
        Ok(())
    }

    #[test]
    fn remove_root_unblocks_pending_job_handle_wait() -> seeky_store::Result<()> {
        let dir = TestDir::new("remove-root-unblock").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        std::fs::write(root_path.join("a.txt"), "hello world").unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();

        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        // Pause governor so the queued jobs stay pending and never finish via lanes.
        governor.set_mode(seeky_core::GovernorMode::Paused).unwrap();
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );

        let handle = scheduler
            .reindex(ReindexScope::Root(root_id.clone()))
            .unwrap();
        // Remove the root while jobs for that root are still pending.
        store
            .writer()
            .submit(WriteCommand::RemoveRoot {
                id: root_id.clone(),
            })?
            .wait()?;
        scheduler.on_root_removed(&root_id);

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(handle.wait());
        });
        let result = rx.recv_timeout(Duration::from_secs(1));
        assert!(
            result.is_ok(),
            "remove_root must settle ScopeTracker keys so JobHandle::wait() never hangs: {result:?}"
        );

        store.shutdown()?;
        Ok(())
    }

    // SPEC-0007-R11: the user saves a file every ten seconds, which is as fast as
    // the lane works, while a first scan waits. The saved files go first until the
    // scan has waited three minutes; then it takes its turn. It never delays a
    // document that the user opens.
    #[test]
    fn bulk_jobs_run_between_user_work() -> Result<(), Box<dyn std::error::Error>> {
        const SAVES: usize = 18;
        let gate = Gate::new();
        let config = SchedulerConfig {
            aging_ms: 60_000,
            ..retry_config(1)
        };
        let gated = Some(gate.clone());
        let harness = Harness::new("between", config, Vec::new(), Reply::Done, gated, false)?;
        let queue = {
            let (store, clock) = (harness.store.clone(), harness.clock.clone());
            let root = harness.root.clone();
            move |name: String, trigger, priority| {
                let job = NewJob {
                    root_id: root.clone(),
                    rel_path: RelPath(name),
                    lane: Lane::Fast,
                    trigger,
                    priority,
                    generation: GenerationId(0),
                    enqueued_at_ms: clock.now_ms(),
                };
                let queued = store.writer().submit(WriteCommand::EnqueueJobs(vec![job]));
                queued.and_then(seeky_store::Pending::wait).expect("queued");
            }
        };
        // The scan begins while the lane has its first file.
        assert!(wait_until(|| harness.executor.calls() == 1));
        for n in 1..=8 {
            let band = seeky_core::BAND_BULK;
            queue(format!("scan-{n}"), JobTrigger::BulkScan, band);
        }
        *harness.executor.step.lock().expect("step") = Some((harness.clock.clone(), 10_000));
        let calls = AtomicUsize::new(0);
        *harness.executor.meanwhile.lock().expect("meanwhile") = Some(Box::new(move |job| {
            let call = calls.fetch_add(1, Ordering::SeqCst) + 1;
            if call <= SAVES {
                let band = seeky_core::BAND_RECENT;
                queue(format!("save-{call}"), JobTrigger::Watcher, band);
            }
            if job.rel_path.as_str() == "scan-7" {
                // The scan has waited long enough for the band of this one, but
                // a scan never gets there.
                let band = seeky_core::BAND_USER_OPEN;
                queue("opened".into(), JobTrigger::UserOpened, band);
            }
        }));
        gate.release();
        let pending = || harness.scheduler.status().lanes[0].pending;
        assert!(wait_until(|| pending() == 0));

        let mut expected = vec!["job.txt".to_string()];
        expected.extend((1..SAVES).map(|n| format!("save-{n}")));
        expected.extend((1..=6).map(|n| format!("scan-{n}")));
        // The last save has waited one minute.
        expected.extend(["save-18", "scan-7", "opened", "scan-8"].map(String::from));
        let ran = harness.executor.ran.lock().expect("ran").clone();
        let ran: Vec<&str> = ran.iter().map(|job| job.rel_path.as_str()).collect();
        assert_eq!(ran, expected);
        harness.finish();
        Ok(())
    }

    /// The recipe of a text generation whose vectors are in this space.
    fn space_recipe(space_id: &str) -> seeky_core::GenerationRecipe {
        let defaults = seeky_store::BackendDefaults::default();
        seeky_core::GenerationRecipe {
            format: seeky_core::GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: Some(seeky_core::SpaceRecipe {
                space_id: space_id.into(),
                model_id: "test-model".into(),
                revision: "rev-1".into(),
                dimension: 4,
                tokenizer_revision: "tok-1".into(),
                input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
                parity_group: "cpu".into(),
                image_preprocessing: None,
            }),
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.into()),
            lexical: Some(defaults.lexical),
            filename: Some(defaults.filename),
            vectors: vec![seeky_core::VectorChoice {
                modality: seeky_core::Modality::Text,
                backend: defaults.vector,
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            }],
        }
    }

    // SPEC-0007-R21: a build ends without a restart. The lane takes a file that
    // has no job, tries once a file that cannot get a vector, and needs no job to
    // see that the last file without one has left.
    #[test]
    fn a_build_goes_on_until_no_file_lacks_a_vector() -> Result<(), Box<dyn std::error::Error>> {
        let harness = Harness::new(
            "build-goes-on",
            retry_config(1),
            Vec::new(),
            Reply::Fail(JobErrorKind::Inference),
            None,
            false,
        )?;
        let write = |command| harness.store.writer().submit(command)?.wait();
        // The fast lane has no work left, and has looked for files without a vector.
        // Otherwise it can queue this one for the first generation, at any time.
        let drained = || lane_drained(&harness.scheduler.inner, Lane::Fast);
        assert!(wait_until(drained));
        let idle = || harness.executor.fast_idle_ticks.load(Ordering::SeqCst);
        let before = idle();
        assert!(wait_until(|| idle() > before));
        harness.store.ensure_text_generation(space_recipe("one"))?;
        write(WriteCommand::CommitFile {
            file: FileRecord {
                root_id: harness.root.clone(),
                path: harness._dir.join("corpus").join("late.txt"),
                title: "late".into(),
                ext: "txt".into(),
                size: 4,
                modified: 1,
                modified_ns: 1,
                file_key: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: "text".into(),
                language: None,
            },
            passages: vec![seeky_store::PassageRecord {
                ordinal: 0,
                text: "text".into(),
                page: None,
                start: 0,
                end: 4,
                token_len: None,
                locator: None,
                heading_path: None,
            }],
            jobs_done: Vec::new(),
        })?;
        // Nobody queues the file for the new generation.
        write(WriteCommand::BeginGeneration(space_recipe("two")))?;
        let building = harness.store.read()?.building_generations()?;
        let [generation] = building.as_slice() else {
            return Err(format!("one build: {building:?}").into());
        };
        harness.scheduler.wake();
        let state = || {
            let snapshot = harness.store.read().ok()?;
            let row = snapshot.job_row(&harness.root, "late.txt", Lane::Semantic, *generation);
            Some(row.ok()??.state)
        };
        assert!(
            wait_until(|| state() == Some(JobState::Failed)),
            "the build takes the file: {:?}",
            state()
        );

        let ran = || {
            let ran = harness.executor.ran.lock().expect("ran");
            ran.iter()
                .filter(|job| job.generation == *generation)
                .count()
        };
        for pass in 0..3 {
            write(WriteCommand::Settings(vec![(
                "k".to_string(),
                pass.to_string(),
            )]))?;
            let ticks = harness.executor.idle_ticks.load(Ordering::SeqCst);
            harness.scheduler.wake();
            assert!(wait_until(|| {
                harness.executor.idle_ticks.load(Ordering::SeqCst) > ticks + 1
            }));
        }
        assert_eq!(ran(), 1, "the file did not change");
        assert_eq!(harness.store.read()?.building_generations()?, building);

        write(WriteCommand::RemovePath {
            root_id: harness.root.clone(),
            rel_path: "late.txt".into(),
        })?;
        harness.scheduler.wake();
        let served = || Some(harness.store.read().ok()?.text()?.generation);
        assert!(
            wait_until(|| served() == Some(*generation)),
            "the build ends: {:?}",
            served()
        );
        harness.finish();
        Ok(())
    }

    #[test]
    fn fast_lane_drain_backfills_files_committed_without_semantic_job()
    -> Result<(), seeky_core::StoreError> {
        let dir = TestDir::new("fast-drain-backfill").unwrap();
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.0.clone())),
        )?;
        let root_path = dir.join("corpus");
        std::fs::create_dir_all(&root_path).unwrap();
        let file_path = root_path.join("late.txt");
        std::fs::write(&file_path, "semantic backfill after fast drain").unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let root_id = store.read()?.list_roots()?[0].id.clone();

        // Simulate a file committed by the fast lane before any semantic
        // generation existed (e.g. folder added while first-run download ran).
        let meta = std::fs::metadata(&file_path).unwrap();
        let mut row = crate::indexer::file_row(&file_path, &meta);
        row.content = "semantic backfill after fast drain".into();
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: FileRecord {
                    root_id: root_id.clone(),
                    path: "late.txt".into(),
                    title: row.title,
                    ext: row.ext,
                    size: row.size,
                    modified: row.modified,
                    modified_ns: row.modified_ns,
                    file_key: row.file_key,
                    doc_context: None,
                    lossy_replacements: 0,
                    extract_recipe: None,
                    content: row.content,
                    language: None,
                },
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: "semantic backfill after fast drain".into(),
                    page: None,
                    start: 0,
                    end: 34,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                jobs_done: Vec::new(),
            })?
            .wait()?;

        // Now a semantic generation activates while the fast lane is draining.
        let defaults = seeky_store::BackendDefaults::default();
        let recipe = seeky_core::GenerationRecipe {
            format: seeky_core::GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: Some(seeky_core::SpaceRecipe {
                space_id: "test-space".into(),
                model_id: "test-model".into(),
                revision: "rev-1".into(),
                dimension: 4,
                tokenizer_revision: "tok-1".into(),
                input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
                parity_group: "cpu".into(),
                image_preprocessing: None,
            }),
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.into()),
            lexical: Some(defaults.lexical),
            filename: Some(defaults.filename),
            vectors: vec![seeky_core::VectorChoice {
                modality: seeky_core::Modality::Text,
                backend: defaults.vector,
                encoding: "f32le".into(),
                metric: seeky_core::Metric::Dot,
            }],
        };
        let generation = store.ensure_text_generation(recipe)?;
        assert!(
            store
                .read()?
                .job_row(&root_id, "late.txt", Lane::Semantic, generation)?
                .is_none(),
            "precondition: no semantic job exists before fast lane drains"
        );

        let events = Arc::new(EventBus::default());
        let control = Control::new();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(1_000));
        let governor = Governor::new(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            events.clone(),
            control.clone(),
            clock.clone(),
            false,
        );
        let code_indexing = Arc::new(AtomicBool::new(false));
        let reconcile = ReconcileCoordinator::new(
            store.clone(),
            governor.clone(),
            events.clone(),
            clock.clone(),
            ReconcileConfig::default(),
            Arc::clone(&code_indexing),
        );
        let scheduler = Scheduler::new_unstarted(
            store.clone(),
            governor,
            Arc::new(ScriptedExecutor::new(Vec::new(), Reply::Done, None)),
            events,
            control,
            clock,
            SchedulerConfig::default(),
            code_indexing,
            Arc::new(IndexMetrics::default()),
            Arc::new(UnknownMemory),
            reconcile,
        );
        // Mark Fast as previously active so `maybe_emit_drained` transitions it
        // to drained and runs the active-generation backfill.
        scheduler.inner.drained.lock().unwrap()[lane_slot(Lane::Fast)] = false;
        mark_drained(&scheduler.inner, Lane::Fast);

        assert!(
            store
                .read()?
                .job_row(&root_id, "late.txt", Lane::Semantic, generation)?
                .is_some(),
            "fast-lane drain must enqueue a semantic backfill job for the committed file"
        );
        assert!(
            !scheduler.inner.drained.lock().unwrap()[lane_slot(Lane::Semantic)],
            "semantic lane must be marked non-drained after backfill queues work"
        );

        // SPEC-0007-R4: full speed waits for that job too, when the semantic lane
        // was at rest and has not claimed it yet.
        let governor = &scheduler.inner.governor;
        governor
            .set_mode(seeky_core::GovernorMode::FullSpeed)
            .unwrap();
        *scheduler.inner.drained.lock().unwrap() = [false, true, true];
        mark_drained(&scheduler.inner, Lane::Fast);
        assert_eq!(governor.status().mode, seeky_core::GovernorMode::FullSpeed);

        store.shutdown()?;
        Ok(())
    }
}
