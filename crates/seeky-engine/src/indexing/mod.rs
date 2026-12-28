//! The indexing pipeline's control plane: the durable scheduler, the resource
//! governor, the single-instance lock, the status snapshot, and the typed
//! error surface (SPEC-0007 §4.2-§4.5, R1-R14, R31-R42).
//!
//! `seeky-engine` owns the decisions; `seeky-store` owns the job rows and the
//! two data commits; `seeky-core` owns the types. This module holds no SQL and
//! no `rusqlite` type (SPEC-0001 §4.4, SPEC-0007 §6.3).

mod batching;
mod control;
mod core_share;
mod energy;
#[cfg(any(test, feature = "bench-ocr"))]
#[doc(hidden)]
pub mod fake_embedder;
#[cfg(any(test, feature = "bench-ocr"))]
#[doc(hidden)]
pub mod fake_ocr;
#[cfg(test)]
pub(crate) mod fake_volume;
mod governor;
mod ingress;
mod lanes;
mod lock;
#[cfg(feature = "bench-ocr")]
#[doc(hidden)]
pub mod mode_benchmark;
mod ocr;
#[cfg(feature = "bench-ocr")]
#[doc(hidden)]
pub mod ocr_benchmark;
mod ocr_lane;
mod ocr_store;
mod rate;
mod reconcile;
pub(crate) mod removal;
mod room;
pub(crate) mod scheduler;

pub use batching::{Window, plan_window};
pub use control::IndexControl;
pub(crate) use core_share::CoreSamples;
#[cfg(test)]
pub(crate) use core_share::CoreShare;
pub use energy::{
    EnergyDecision, POWER_POLL_INTERVAL_MS, PowerPoll, SystemPower, classify_windows_power,
    decide_energy,
};
pub use governor::{Governor, HostCpu, MemoryGauge, MemorySnapshot, PowerStatus, UnknownMemory};
pub use ingress::{FileClass, class_of_ext, class_of_rel_path};
pub use lanes::{EmbedderSource, FileLaneExecutor, embedding_input};
pub(crate) use lanes::{LANE_POLL, page_time};
pub use lock::{InstanceLock, InstanceLockError};
pub use ocr::OcrAvailabilitySignal;
pub use ocr::{
    MAX_OCR_CONCURRENCY, NoMemoryPressure, OcrActiveIdentity, OcrAvailability, OcrEngineSlot,
    OcrFileProvenance, OcrFinished, OcrInterrupt, OcrJobSummary, OcrMemorySignal, OcrOutcome,
    OcrPageProvenance, OcrPageSource, OcrPass, OcrPassHooks, OcrPassRequest, OcrPassage,
    OcrProvenance, OcrProvenanceStore, OcrReadError, OcrRunConfig, OcrWrite, OcrWriteError,
    RasterPages, RawOcrFileRow, RawOcrPageRow, decode_provenance, ocr_doc_context, outcome_label,
    page_hashes, write_error_kind,
};
pub use ocr_lane::{
    CeilingPressure, DocumentRasterizers, ImagePageRasterizer, ImagePages, OcrEngineFactory,
    OcrLane, OcrRasterizers, OcrStep, PdfiumPages,
};
pub use ocr_store::StoreOcrProvenance;
pub(crate) use reconcile::ReconcileCoordinator;
pub use reconcile::{JournalMode, ReconcileConfig, ReconcileScope};
pub(crate) use scheduler::{BENCHMARK_QUIESCE_WAIT, CrossRootMove};
pub use scheduler::{Scheduler, SchedulerConfig, ShutdownReport};
/// What an [`OcrJobSummary`] says about its file.
pub use seeky_core::{OcrFailure, OcrFileOutcome};

use seeky_core::{
    IndexerEvent, JobErrorKind, JobOutcome, Lane, LaneActivity, Processor, ReindexScope, RelPath,
    RootId,
};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
/// The pipeline's only error type (SPEC-0007 §4.5, R36).
///
/// Typed, exhaustive, and free of user text. It lives in `seeky-engine`, not in
/// `seeky-core`, because its `#[from]` conversions would violate the
/// core-dependency limit of SPEC-0001 §4.4.
#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    /// Another process holds this data directory's instance lock.
    #[error("indexing is already running for this data directory")]
    InstanceBusy,
    /// The build does not support the requested governor mode.
    #[error("governor mode is not supported in this build")]
    ModeRejected,
    /// The reindex scope names nothing this build can index.
    #[error("reindex scope is empty or unknown")]
    InvalidScope,
    /// A producer supplied a path that could escape its root.
    #[error("root-relative path is invalid")]
    InvalidRelPath,
    /// The saved exclusions of the folder cannot be read (SPEC-0007-R70).
    #[error("the saved exclusions cannot be read")]
    ExclusionsUnreadable,
    /// A store failure.
    #[error("store error: {0}")]
    Store(#[from] seeky_store::StoreError),
    /// An inference failure.
    #[error("inference error: {0}")]
    Inference(#[from] seeky_infer::Error),
    /// An extraction failure.
    #[error("extraction error: {0}")]
    Extraction(#[from] seeky_core::ExtractError),
    /// An I/O failure, reduced to its kind (never its path).
    #[error("io error: {0:?}")]
    Io(std::io::ErrorKind),
}

impl From<std::io::Error> for IndexerError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.kind())
    }
}

impl From<InstanceLockError> for IndexerError {
    fn from(error: InstanceLockError) -> Self {
        match error {
            InstanceLockError::Held => Self::InstanceBusy,
            InstanceLockError::Io(kind) => Self::Io(kind),
        }
    }
}

/// Wall-clock milliseconds with no ambient dependency, so tests fake it.
pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

/// The process clock.
#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }
}

/// A settable clock for hardware-free tests.
#[derive(Debug, Default)]
pub struct FakeClock {
    now_ms: std::sync::atomic::AtomicI64,
}

impl FakeClock {
    /// A clock at `now_ms`.
    #[must_use]
    pub fn new(now_ms: i64) -> Self {
        Self {
            now_ms: std::sync::atomic::AtomicI64::new(now_ms),
        }
    }

    /// Move the clock forward.
    pub fn advance(&self, delta_ms: i64) {
        self.now_ms
            .fetch_add(delta_ms, std::sync::atomic::Ordering::SeqCst);
    }

    /// Set the clock.
    pub fn set(&self, now_ms: i64) {
        self.now_ms
            .store(now_ms, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// One observed file change, the scheduler's only ingress (SPEC-0007 §4.2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileChangeEvent {
    /// Owning root.
    pub root_id: RootId,
    /// Root-relative path with `/` separators.
    pub rel_path: RelPath,
    /// What happened.
    pub kind: ChangeKind,
    /// When the change was observed.
    pub observed_at_ms: i64,
    /// The operating system's stable file identity, when it exposes one.
    pub file_key: Option<FileKey>,
}

/// What happened to one path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChangeKind {
    /// The path is new.
    Created,
    /// The path's content changed.
    Modified,
    /// The path is gone.
    Removed,
    /// The path moved; the old path is gone.
    Renamed {
        /// The path before the move.
        from: RelPath,
    },
}

/// The operating system's stable file identity (volume and file index, or
/// device and inode), when it exposes one.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct FileKey(pub [u8; 16]);

impl FileKey {
    /// The identity of one metadata snapshot, when the platform exposes one.
    ///
    /// Unix exposes `(device, inode)` through the standard library; Windows
    /// does not expose the volume/file index without an unaudited FFI call, so
    /// it reports no identity and reconcile takes the cache-backed
    /// delete-plus-create path (SPEC-0007-R28).
    #[must_use]
    pub fn of_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mut bytes = [0_u8; 16];
            bytes[..8].copy_from_slice(&metadata.dev().to_le_bytes());
            bytes[8..].copy_from_slice(&metadata.ino().to_le_bytes());
            Some(Self(bytes))
        }
        #[cfg(not(unix))]
        {
            let _ = metadata;
            None
        }
    }

    /// The persisted representation (`files.file_key`).
    #[must_use]
    pub fn to_hex(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut value = String::with_capacity(32);
        for byte in self.0 {
            value.push(char::from(HEX[usize::from(byte >> 4)]));
            value.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        value
    }

    /// Parse the persisted representation.
    #[must_use]
    pub fn from_hex(value: &str) -> Option<Self> {
        if value.len() != 32 {
            return None;
        }
        let mut bytes = [0_u8; 16];
        for (index, slot) in bytes.iter_mut().enumerate() {
            let high = hex_digit(value.as_bytes()[index * 2])?;
            let low = hex_digit(value.as_bytes()[index * 2 + 1])?;
            *slot = (high << 4) | low;
        }
        Some(Self(bytes))
    }
}

fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// The persisted job identity, shared by the scheduler and the lane control so
/// a cancelled scope can be checked between batch windows (SPEC-0007-R12).
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct JobKey {
    /// Owning root.
    pub root_id: String,
    /// Root-relative path.
    pub rel_path: RelPath,
    /// Lane.
    pub lane: Lane,
    /// Generation; `0` for lanes that need none.
    pub generation: i64,
}

impl JobKey {
    /// The key of one durable row or one claimed job.
    #[must_use]
    pub fn new(root_id: &str, rel_path: &RelPath, lane: Lane, generation: i64) -> Self {
        Self {
            root_id: root_id.to_string(),
            rel_path: rel_path.clone(),
            lane,
            generation,
        }
    }

    /// The key of one claimed job.
    #[must_use]
    pub fn of(job: &seeky_core::IndexJob) -> Self {
        Self::new(&job.root_id, &job.rel_path, job.lane, job.generation.0)
    }

    /// The key a not-yet-enqueued row will have.
    #[must_use]
    pub fn of_new(job: &seeky_core::NewJob) -> Self {
        Self::new(&job.root_id, &job.rel_path, job.lane, job.generation.0)
    }
}

/// One lane's execution result (SPEC-0007 §4.6, §5.7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobExecution {
    /// What the lane produced.
    pub outcome: JobOutcome,
    /// Whether the executor's data transaction already carried the completion
    /// (`jobs_done`). When it did, the scheduler records nothing.
    pub completion_committed: bool,
    /// Whether the lane stopped at a batch boundary because a query preempted
    /// it or its scope was cancelled. The job stays pending and is replayed
    /// (SPEC-0007-R12, R18).
    pub interrupted: bool,
    /// Whether a partial batch committed but the job is not complete yet: the
    /// scheduler records nothing and the job stays pending (SPEC-0007-R17).
    pub partial: bool,
    /// The OCR detail, when this execution ran an OCR step (SPEC-0009-R28).
    ///
    /// `None` for every job that ran no OCR step, so no payload changes shape
    /// for a job that has nothing to say about OCR.
    pub ocr: Option<seeky_core::OcrJobSummary>,
}

impl JobExecution {
    /// A completed job whose data commit carried its completion.
    #[must_use]
    pub fn committed(outcome: JobOutcome) -> Self {
        Self {
            outcome,
            completion_committed: true,
            interrupted: false,
            partial: false,
            ocr: None,
        }
    }

    /// A result the scheduler must record itself (skip, failure, replay).
    #[must_use]
    pub fn uncommitted(outcome: JobOutcome) -> Self {
        Self {
            outcome,
            completion_committed: false,
            interrupted: false,
            partial: false,
            ocr: None,
        }
    }

    /// The lane stopped between windows; the job keeps its state and pending
    /// rows replay it later (SPEC-0007-R12).
    #[must_use]
    pub fn interrupted() -> Self {
        Self {
            outcome: JobOutcome::Skipped {
                reason: JobErrorKind::Busy,
            },
            completion_committed: false,
            interrupted: true,
            partial: false,
            ocr: None,
        }
    }

    /// One window of a longer file committed; the job is still pending
    /// (SPEC-0007-R17).
    #[must_use]
    pub fn progress() -> Self {
        Self::progress_with(JobOutcome::Done {
            passages: 0,
            embedded: 0,
            cached: 0,
        })
    }

    /// A partial pass with its real counts; the job stays pending.
    #[must_use]
    pub fn progress_with(outcome: JobOutcome) -> Self {
        Self {
            outcome,
            completion_committed: false,
            interrupted: false,
            partial: true,
            ocr: None,
        }
    }

    /// Attach the OCR detail this execution produced (SPEC-0009-R28).
    #[must_use]
    pub fn with_ocr(mut self, ocr: Option<seeky_core::OcrJobSummary>) -> Self {
        self.ocr = ocr;
        self
    }
}

/// Result of executing one head job plus any companion jobs bundled into the
/// same store transaction, and an optional in-flight writer handle for 1-deep
/// commit overlap.
pub struct BatchExecution {
    /// Execution result of the head job.
    pub head: JobExecution,
    /// Whole companion jobs committed in the same transaction as `head`.
    pub companions: Vec<(seeky_core::IndexJob, JobOutcome)>,
    /// Unwaited writer handle when the commit was submitted asynchronously for
    /// 1-deep overlap with the next GPU/CPU batch.
    pub pending_commit: Option<seeky_store::Pending<seeky_core::ChangeSeq>>,
}

impl BatchExecution {
    /// Wrap a single-job synchronous execution.
    #[must_use]
    pub fn single(head: JobExecution) -> Self {
        Self {
            head,
            companions: Vec::new(),
            pending_commit: None,
        }
    }
}

/// One lane's work for one job.
///
/// The executor commits its data with the lane's store command and reports
/// whether that transaction carried the completion. It never blocks a search:
/// it holds no store lock, no snapshot, and no inference session across the
/// whole job (SPEC-0007-R18).
pub trait LaneExecutor: Send + Sync {
    /// Process one job. Failures are typed and never panic.
    fn execute(&self, job: &seeky_core::IndexJob) -> JobExecution;

    /// Whether the job cannot run yet. It is put off without counting an attempt.
    fn must_wait(&self, _job: &seeky_core::IndexJob) -> bool {
        false
    }

    /// Process one head job and optionally bundle whole companion jobs into the
    /// same transaction, skipping any job id in `skip_ids` (already in flight).
    fn execute_batch(
        &self,
        job: &seeky_core::IndexJob,
        skip_ids: &std::collections::HashSet<seeky_core::JobId>,
    ) -> BatchExecution {
        let _ = skip_ids;
        BatchExecution::single(self.execute(job))
    }

    /// Called by a lane thread when it has no ready work, allowing idle-timeout
    /// resources such as OCR sessions to unload (SPEC-0009-R26) and the idle
    /// cross-encoder to be evicted (SPEC-0007-R59). Returns whether anything was
    /// released, so the scheduler's test seam can assert the tick.
    fn on_idle(&self, _lane: seeky_core::Lane) -> bool {
        false
    }

    /// Milliseconds until each thing that [`Self::on_idle`] releases is due, so
    /// that an idle lane can sleep until then (SPEC-0007-R72).
    fn idle_releases_in_ms(&self, _lane: seeky_core::Lane) -> Vec<i64> {
        Vec::new()
    }

    /// Called by a lane thread when `MemoryPressure` parks it, after the
    /// in-flight commit is flushed: release indexing-only inference sessions
    /// before waiting (ADR-0064, SPEC-0007-R50).
    fn on_memory_pressure(&self, _lane: seeky_core::Lane) {}

    /// Run one escalating memory-pressure relief stage (ADR-0071, SPEC-0007-R50).
    ///
    /// Defaults to calling [`Self::on_memory_pressure`] for Stage 1 so existing
    /// test doubles continue to work unchanged.
    fn on_memory_pressure_stage(&self, lane: seeky_core::Lane, stage: PressureReliefStage) {
        if stage == PressureReliefStage::IndexingAndStore {
            self.on_memory_pressure(lane);
        }
    }
}

/// Escalating stages of memory-pressure relief (ADR-0071, SPEC-0007-R50).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum PressureReliefStage {
    /// Stage 1: release indexing ORT session, OCR session, and store caches.
    IndexingAndStore,
    /// Stage 2: release idle cross-encoder reranker and trim OS memory.
    RerankerAndTrim,
    /// Stage 3: release idle embedder slot (when no query is active) and trim OS memory.
    IdleEmbedderAndTrim,
}

impl PressureReliefStage {
    /// Stable redacted label for `memory_pressure.relief` diagnostic events.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IndexingAndStore => "stage1_indexing_store",
            Self::RerankerAndTrim => "stage2_reranker_trim",
            Self::IdleEmbedderAndTrim => "stage3_idle_embedder_trim",
        }
    }

    /// Next escalation stage, or `None` once all stages have been attempted.
    #[must_use]
    pub const fn next(self) -> Option<Self> {
        match self {
            Self::IndexingAndStore => Some(Self::RerankerAndTrim),
            Self::RerankerAndTrim => Some(Self::IdleEmbedderAndTrim),
            Self::IdleEmbedderAndTrim => None,
        }
    }
}

/// A scope's completion handle; it mirrors the v1 `IndexSummary` shape
/// (SPEC-0007 §4.5).
pub struct JobHandle {
    scope: ReindexScope,
    receiver: std::sync::mpsc::Receiver<seeky_core::IndexSummary>,
}

impl JobHandle {
    pub(crate) fn new(
        scope: ReindexScope,
        receiver: std::sync::mpsc::Receiver<seeky_core::IndexSummary>,
    ) -> Self {
        Self { scope, receiver }
    }

    /// The scope this handle resolves for.
    #[must_use]
    pub fn scope(&self) -> &ReindexScope {
        &self.scope
    }

    /// Block until the scope's jobs are done or the scope was cancelled.
    ///
    /// # Errors
    ///
    /// Never fails today; the signature leaves room for a typed failure.
    pub fn wait(self) -> seeky_core::IndexSummary {
        self.receiver
            .recv()
            .unwrap_or_else(|_| seeky_core::IndexSummary::default())
    }
}

/// Bounded fan-out of [`IndexerEvent`] values (SPEC-0007-R35).
#[derive(Default)]
pub(crate) struct EventBus {
    subscribers: Mutex<Vec<std::sync::mpsc::Sender<IndexerEvent>>>,
}

impl EventBus {
    pub(crate) fn subscribe(&self) -> std::sync::mpsc::Receiver<IndexerEvent> {
        let (sender, receiver) = std::sync::mpsc::channel();
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.push(sender);
        }
        receiver
    }

    // Events are built at the call site and moved here; the clone is the fan-out.
    #[allow(clippy::needless_pass_by_value)]
    pub(crate) fn emit(&self, event: IndexerEvent) {
        let Ok(mut subscribers) = self.subscribers.lock() else {
            return;
        };
        subscribers.retain(|sender| sender.send(event.clone()).is_ok());
    }
}

/// The tokens of the running jobs. Each run has its own entry, so two runs of one
/// job do not disturb each other.
#[derive(Default)]
struct RunningJobs {
    next: u64,
    tokens: std::collections::HashMap<u64, (JobKey, seeky_core::CancelToken)>,
}

/// Takes the job's token out when its pass returns.
pub(crate) struct JobCancelGuard {
    running: Arc<Mutex<RunningJobs>>,
    entry: u64,
}

impl Drop for JobCancelGuard {
    fn drop(&mut self) {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tokens
            .remove(&self.entry);
    }
}

/// Whether a lane should keep going: the user's pause, shutdown, a query that
/// outranks indexing, or a scope cancellation (SPEC-0007-R12, R18, R34).
#[derive(Clone)]
pub(crate) struct Control {
    pub(crate) shutdown: Arc<std::sync::atomic::AtomicBool>,
    signal: Arc<Signal>,
    /// Queries currently being served. Lanes yield between batch windows while
    /// it is non-zero; a query never takes this as a token and never waits on
    /// it (SPEC-0007-R6, R18, R32).
    queries: Arc<std::sync::atomic::AtomicUsize>,
    /// When the last query ended, for the pause after it (SPEC-0007-R6). Held
    /// only to read or write the time, so no query waits for a lane.
    last_query: Arc<Mutex<Option<std::time::Instant>>>,
    /// How often a lane began to wait to give way.
    #[cfg(test)]
    waits: Arc<std::sync::atomic::AtomicUsize>,
    /// The jobs that wait in the queue and that a cancel holds back
    /// (SPEC-0007-R12).
    cancelled: Arc<Mutex<std::collections::HashSet<JobKey>>>,
    /// How often everything was cancelled.
    cancels: Arc<std::sync::atomic::AtomicU64>,
    /// The jobs that run and can be cancelled. Whoever holds this lock may take
    /// the one of `cancelled`, never the other way round.
    running: Arc<Mutex<RunningJobs>>,
    /// What each lane's in-flight job is doing (SPEC-0007-R49) and where it
    /// runs (R76). In memory only: no path, file name, or text, and nothing
    /// persisted.
    activity: Arc<Mutex<[Option<LaneWork>; 3]>>,
    /// Speed-test quiesce depth (SPEC-0012-R60). Not the user's pause: never
    /// persisted, never reported in `LaneStatus`, and released by the guard.
    benchmark_quiesce: Arc<std::sync::atomic::AtomicUsize>,
    /// The file-class switches the scheduler enforces. Unset, every class is on
    /// (an executor used without a scheduler).
    class_switches: Arc<std::sync::OnceLock<ClassSwitches>>,
    /// What no lane, scan, or watched change takes in (SPEC-0007-R69).
    pub(crate) exclusions: crate::exclusions::LiveExclusions,
    /// The scopes that callers wait for (SPEC-0007-R41).
    pub(crate) scopes: Arc<scheduler::Scopes>,
    /// What is known about the store's pages (SPEC-0007-R64).
    pages: Arc<(Mutex<Pages>, std::sync::Condvar)>,
}

/// What the page check of this open says about the store (SPEC-0007-R64).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Pages {
    /// Checked, or nothing owes a check.
    #[default]
    Sound,
    /// The check has not passed yet.
    Unchecked,
    /// The check found damage; nothing is indexed in this run.
    Damaged,
}

/// The live file-class switches (SPEC-0008-R6, R33).
struct ClassSwitches {
    code: Arc<std::sync::atomic::AtomicBool>,
    image: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for Control {
    fn default() -> Self {
        Self::new()
    }
}

impl Control {
    pub(crate) fn new() -> Self {
        Self {
            shutdown: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            signal: Arc::default(),
            queries: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            last_query: Arc::default(),
            #[cfg(test)]
            waits: Arc::default(),
            cancelled: Arc::new(Mutex::new(std::collections::HashSet::new())),
            cancels: Arc::default(),
            running: Arc::default(),
            activity: Arc::new(Mutex::new([None; 3])),
            benchmark_quiesce: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            class_switches: Arc::new(std::sync::OnceLock::new()),
            exclusions: crate::exclusions::LiveExclusions::default(),
            scopes: Arc::default(),
            pages: Arc::default(),
        }
    }

    pub(crate) fn pages(&self) -> Pages {
        *self.pages.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the engine may start a write of its own. A change that is dropped
    /// while it may not is found again by the reconcile that follows the check.
    pub(crate) fn pages_sound(&self) -> bool {
        self.pages() == Pages::Sound
    }

    pub(crate) fn set_pages(&self, pages: Pages) {
        *self.pages.0.lock().unwrap_or_else(PoisonError::into_inner) = pages;
        self.pages.1.notify_all();
    }

    /// Wait until the page check has a result, the deadline passes, or the
    /// engine stops.
    pub(crate) fn wait_for_page_check(&self, deadline: Option<std::time::Instant>) {
        let mut pages = self.pages.0.lock().unwrap_or_else(PoisonError::into_inner);
        while *pages == Pages::Unchecked && !self.is_stopping() {
            pages = match deadline {
                None => self
                    .pages
                    .1
                    .wait(pages)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return;
                    }
                    self.pages
                        .1
                        .wait_timeout(pages, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }

    /// Share the scheduler's live class switches with the lanes. The first call
    /// wins.
    pub(crate) fn share_class_switches(
        &self,
        code: Arc<std::sync::atomic::AtomicBool>,
        image: Arc<std::sync::atomic::AtomicBool>,
    ) {
        let _ = self.class_switches.set(ClassSwitches { code, image });
    }

    /// Whether the path belongs to a class whose switch is off. No lane runs
    /// such a job, neither as a head job nor as a companion; its entries are
    /// removed behind the lanes (SPEC-0008-R6, R33).
    pub(crate) fn class_is_off(&self, rel_path: &str) -> bool {
        let Some(switches) = self.class_switches.get() else {
            return false;
        };
        let on = match class_of_rel_path(rel_path) {
            Some(FileClass::Code) => &switches.code,
            Some(FileClass::Image) => &switches.image,
            Some(FileClass::Document) | None => return false,
        };
        !on.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Whether the exclusions keep the lanes from the path for now or for good
    /// (SPEC-0007-R69, R70).
    pub(crate) fn leaves_out(&self, root_id: &str, rel_path: &str) -> bool {
        let exclusions = self.exclusions.root(root_id);
        exclusions.blocked() || exclusions.excludes(rel_path, false)
    }

    /// Mark a query in flight; the returned guard marks it finished on drop.
    pub(crate) fn query_guard(&self) -> QueryGuard {
        self.queries
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        QueryGuard {
            control: self.clone(),
        }
    }

    /// Whether any interactive query is being served right now.
    pub(crate) fn query_active(&self) -> bool {
        self.queries.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Record what one lane's in-flight job is doing (SPEC-0007-R49, R76).
    ///
    /// Counts only; the snapshot reads this slot on the next poll. In memory, so
    /// nothing about a file survives a restart.
    pub(crate) fn set_activity(&self, lane: Lane, work: Option<LaneWork>) {
        if let Ok(mut slots) = self.activity.lock() {
            slots[lane_slot(lane)] = work;
        }
    }

    /// The activity one lane last reported, if any.
    pub(crate) fn activity(&self, lane: Lane) -> Option<LaneWork> {
        self.activity
            .lock()
            .ok()
            .and_then(|slots| slots[lane_slot(lane)])
    }

    /// A guard that clears the lane's activity on every exit path.
    pub(crate) fn activity_guard(&self, lane: Lane) -> ActivityGuard {
        ActivityGuard {
            control: self.clone(),
            lane,
        }
    }

    /// Stop the lanes claiming new work for a speed test (SPEC-0012-R60).
    ///
    /// Not the user's pause: this flag is in memory only, is never reported in
    /// `LaneStatus.paused`, and the returned guard clears it on every exit path.
    pub(crate) fn begin_benchmark_quiesce(&self) -> BenchmarkQuiesceGuard {
        self.benchmark_quiesce
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.wake();
        BenchmarkQuiesceGuard {
            control: self.clone(),
        }
    }

    /// Whether a speed test is holding the lanes (SPEC-0012-R60).
    pub(crate) fn benchmark_quiesced(&self) -> bool {
        self.benchmark_quiesce
            .load(std::sync::atomic::Ordering::SeqCst)
            > 0
    }

    /// Give way to interactive queries before the next unit of work: while one
    /// is being served the lane parks here, and after one it stays until none
    /// has run for [`QUERY_PAUSE`], because the next query of a person comes
    /// soon. The pause ends [`QUERY_PAUSE_LIMIT`] after the call at the latest,
    /// a park only with its query (SPEC-0007-R6). A stop, `over` (the lane's job
    /// is cancelled), and a speed test end the wait at once (SPEC-0012-R60).
    /// Search never calls this, so it never waits for indexing.
    pub(crate) fn yield_to_queries(&self, poll: Duration, over: &dyn Fn() -> bool) {
        self.give_way(poll, QUERY_PAUSE, QUERY_PAUSE_LIMIT, over);
    }

    fn give_way(&self, poll: Duration, pause: Duration, limit: Duration, over: &dyn Fn() -> bool) {
        let called = std::time::Instant::now();
        loop {
            let heard = self.heard();
            let wait = if self.query_active() {
                poll
            } else {
                // Read after the count: a query notes its end before it leaves.
                let since_query = self.last_query().map(|ended| ended.elapsed());
                pause_left(since_query, called.elapsed(), pause, limit)
            };
            if wait.is_zero() || self.is_stopping() || self.benchmark_quiesced() || over() {
                return;
            }
            #[cfg(test)]
            self.waits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.wait_past(heard, wait);
        }
    }

    fn last_query(&self) -> std::sync::MutexGuard<'_, Option<std::time::Instant>> {
        self.last_query
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note_cancel(&self) {
        self.cancels
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn cancels(&self) -> u64 {
        self.cancels.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Hold these jobs back, and stop a lane that has one.
    pub(crate) fn cancel_keys(&self, keys: impl IntoIterator<Item = JobKey>) {
        self.hold_back(keys);
        self.stop_held_back();
    }

    /// The first half of [`Self::cancel_keys`], for a caller that may give some
    /// of the jobs back before it stops the others.
    pub(crate) fn hold_back(&self, keys: impl IntoIterator<Item = JobKey>) {
        if let Ok(mut cancelled) = self.cancelled.lock() {
            cancelled.extend(keys);
        }
    }

    /// Cancel the tokens of the running jobs that are held back.
    pub(crate) fn stop_held_back(&self) {
        for (key, token) in self.running().tokens.values() {
            if self.is_cancelled(key) {
                token.cancel();
            }
        }
        // A lane that gives way to a query has to see the cancel.
        self.wake();
    }

    fn running(&self) -> std::sync::MutexGuard<'_, RunningJobs> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A re-armed job is no longer cancelled.
    pub(crate) fn uncancel(&self, key: &JobKey) {
        if let Ok(mut cancelled) = self.cancelled.lock() {
            cancelled.remove(key);
        }
    }

    /// These jobs left the queue with their files: nobody waits for them, and
    /// none is held back.
    pub(crate) fn forget_jobs(&self, gone: impl Fn(&JobKey) -> bool) {
        self.scopes.tell(|scope| scope.drop_keys(&gone));
        if let Ok(mut cancelled) = self.cancelled.lock() {
            cancelled.retain(|key| !gone(key));
        }
    }

    /// A new reindex scope revives the jobs it selects (SPEC-0007-R12): the
    /// cancelled rows stay pending and are servable again.
    pub(crate) fn uncancel_scope(&self, scope: &ReindexScope) {
        let Ok(mut cancelled) = self.cancelled.lock() else {
            return;
        };
        cancelled.retain(|key| match scope {
            ReindexScope::All => false,
            ReindexScope::Root(root) => &key.root_id != root,
            ReindexScope::Path { root, rel_path } => {
                &key.root_id != root || &key.rel_path != rel_path
            }
            ReindexScope::MissingOnly => true,
        });
    }

    /// Whether this job belongs to a cancelled scope.
    pub(crate) fn is_cancelled(&self, key: &JobKey) -> bool {
        self.cancelled
            .lock()
            .map(|cancelled| cancelled.contains(key))
            .unwrap_or(false)
    }

    /// Number of currently cancelled job keys, used by the scheduler to size
    /// its claim window past cancelled head-of-line rows.
    pub(crate) fn cancelled_len(&self) -> usize {
        self.cancelled
            .lock()
            .map(|cancelled| cancelled.len())
            .unwrap_or(0)
    }

    /// A [`seeky_core::CancelToken`] for one run of a job, with the guard that
    /// ends the run.
    ///
    /// The extraction, the inference, and the OCR pass look at the token
    /// (SPEC-0009-R25), and it must tell them of a stop and of a cancel.
    /// Whoever cancels records that first and then cancels the registered
    /// tokens; a job registers first and then looks at the record. So one of the
    /// two always sees the other.
    pub(crate) fn cancel_token(
        &self,
        job: &seeky_core::IndexJob,
    ) -> (seeky_core::CancelToken, JobCancelGuard) {
        let token = seeky_core::CancelToken::new();
        let key = JobKey::of(job);
        let entry = {
            let mut running = self.running();
            running.next += 1;
            let entry = running.next;
            running.tokens.insert(entry, (key.clone(), token.clone()));
            entry
        };
        if self.is_stopping() || self.is_cancelled(&key) {
            token.cancel();
        }
        let running = Arc::clone(&self.running);
        (token, JobCancelGuard { running, entry })
    }

    /// Tell every lane to look now: something changed that can start work.
    pub(crate) fn wake(&self) {
        self.signal.event();
    }

    pub(crate) fn stop(&self) {
        self.shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // After the flag, see `cancel_token`.
        for (_, token) in self.running().tokens.values() {
            token.cancel();
        }
        self.wake();
        // Taking the lock orders this after a waiter's last look at the flag.
        drop(self.pages.0.lock());
        self.pages.1.notify_all();
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.shutdown.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// What was announced so far. A thread reads this **before** it looks for
    /// work, so a wake-up during the look ends the wait that follows
    /// (SPEC-0007-R72).
    pub(crate) fn heard(&self) -> Heard {
        self.signal.read()
    }

    /// Wait until something happens that `heard` does not know, at most `limit`.
    /// Never a test synchronization point.
    pub(crate) fn wait_past(&self, heard: Heard, limit: Duration) -> WakeCause {
        self.signal.wait_past(heard, limit)
    }

    /// The signal itself, for the store's commits.
    pub(crate) fn signal(&self) -> Arc<Signal> {
        Arc::clone(&self.signal)
    }
}

/// How long no query may have run before a lane starts its next unit after one
/// (SPEC-0007-R6).
const QUERY_PAUSE: Duration = Duration::from_millis(300);
/// How long after a lane is ready for a unit it stops waiting for that pause, so
/// that queries without an end do not stop indexing (SPEC-0007-R6).
const QUERY_PAUSE_LIMIT: Duration = Duration::from_secs(3);

/// What is left of the pause after a query (SPEC-0007-R6): `since_query` is the
/// time since the last one ended, `None` without one, and `waited` the time
/// since the lane was ready.
fn pause_left(
    since_query: Option<Duration>,
    waited: Duration,
    pause: Duration,
    limit: Duration,
) -> Duration {
    since_query.map_or(Duration::ZERO, |since| {
        pause
            .saturating_sub(since)
            .min(limit.saturating_sub(waited))
    })
}

/// How soon after its last look a lane looks again because of a commit. The
/// commits of a busy lane then cost an idle one no more than this pace.
const COMMIT_PACE: Duration = Duration::from_millis(50);

/// Counters of what was announced to the lanes. They only grow, and nobody
/// resets them, so no lane can take a wake-up from another (ADR-0102).
#[derive(Debug, Default)]
pub(crate) struct Signal {
    state: Mutex<Announced>,
    changed: std::sync::Condvar,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Announced {
    /// [`Control::wake`]: look now.
    events: u64,
    /// Steps of store commits: look within [`COMMIT_PACE`].
    commits: u64,
}

/// What a thread knew when it began to look for work.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Heard {
    known: Announced,
    at: std::time::Instant,
}

impl Heard {
    /// Milliseconds since shortly before the look began. The margin covers the
    /// rounding of the clocks and the time between two readings of them; without
    /// it, a deadline that passes in that time would count as seen.
    pub(crate) fn since_ms(self) -> i64 {
        const MARGIN_MS: i64 = 5;
        i64::try_from(self.at.elapsed().as_millis())
            .unwrap_or(i64::MAX)
            .saturating_add(MARGIN_MS)
    }
}

impl Signal {
    fn lock(&self) -> std::sync::MutexGuard<'_, Announced> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> Heard {
        Heard {
            known: *self.lock(),
            at: std::time::Instant::now(),
        }
    }

    fn event(&self) {
        self.lock().events += 1;
        self.changed.notify_all();
    }

    /// Note a store commit: once before it becomes visible, and once after, so
    /// a job that a lane finds in between was never found unannounced.
    pub(crate) fn commit(&self, step: seeky_store::CommitStep) {
        self.lock().commits += 1;
        if step == seeky_store::CommitStep::Visible {
            self.changed.notify_all();
        }
    }

    /// Whether anything was announced since `heard`.
    pub(crate) fn moved(&self, heard: Heard) -> bool {
        *self.lock() != heard.known
    }

    fn wait_past(&self, heard: Heard, limit: Duration) -> WakeCause {
        let started = std::time::Instant::now();
        let mut state = self.lock();
        loop {
            if state.events != heard.known.events {
                return WakeCause::Announced;
            }
            let mut left = limit.saturating_sub(started.elapsed());
            if state.commits != heard.known.commits {
                let pace = COMMIT_PACE.saturating_sub(heard.at.elapsed());
                if pace.is_zero() || left.is_zero() {
                    return WakeCause::Announced;
                }
                left = left.min(pace);
            } else if left.is_zero() {
                return WakeCause::Timed;
            }
            state = self
                .changed
                .wait_timeout(state, left.max(Duration::from_millis(1)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Why an idle wait ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WakeCause {
    /// Something was announced.
    Announced,
    /// The time was up.
    Timed,
}

/// How often one lane woke up from an idle wait since the engine started, by
/// cause. A measurement for tests and `seeky-bench`; never stored or sent.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LaneWakes {
    /// Something announced work or a change.
    pub announced: u64,
    /// A timed task became due.
    pub deadline: u64,
    /// Nothing happened for the longest wait.
    pub safety: u64,
    /// Work that the longest wait found and that nobody announced: a defect
    /// (SPEC-0007-R72).
    pub missed: u64,
}

/// The live [`LaneWakes`] of one lane.
#[derive(Debug, Default)]
pub(crate) struct WakeCounter {
    pub(crate) announced: std::sync::atomic::AtomicU64,
    pub(crate) deadline: std::sync::atomic::AtomicU64,
    pub(crate) safety: std::sync::atomic::AtomicU64,
    pub(crate) missed: std::sync::atomic::AtomicU64,
}

impl WakeCounter {
    pub(crate) fn read(&self) -> LaneWakes {
        let read = |counter: &std::sync::atomic::AtomicU64| {
            counter.load(std::sync::atomic::Ordering::Relaxed)
        };
        LaneWakes {
            announced: read(&self.announced),
            deadline: read(&self.deadline),
            safety: read(&self.safety),
            missed: read(&self.missed),
        }
    }
}

/// The earliest of some deadlines, in milliseconds from now, for a lane that
/// began to look for work `since_look_ms` ago.
///
/// One that had passed before the look does not count: its task saw it and did
/// not take it, so something holds the task, and the end of that is a wake-up of
/// its own. One that passed during the look is due now (ADR-0102).
pub(crate) fn earliest(
    deadlines: impl IntoIterator<Item = Option<i64>>,
    since_look_ms: i64,
) -> Option<i64> {
    deadlines
        .into_iter()
        .flatten()
        .filter(|in_ms| *in_ms > -since_look_ms)
        .min()
        .map(|in_ms| in_ms.max(1))
}

/// What a lane's in-flight job is doing and where it runs. One value, so that the
/// two are set and leave together (SPEC-0007-R49, R76).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LaneWork {
    /// What the job is doing.
    pub activity: LaneActivity,
    /// The class of the processor that does it, when one is known.
    pub processor: Option<Processor>,
}

/// The in-memory activity slot of one lane (SPEC-0007-R49).
const fn lane_slot(lane: Lane) -> usize {
    match lane {
        Lane::Fast => 0,
        Lane::Semantic => 1,
        Lane::Visual => 2,
    }
}

/// Clears a lane's reported activity when the work that set it ends, however it
/// ends (SPEC-0007-R49).
pub(crate) struct ActivityGuard {
    control: Control,
    lane: Lane,
}

impl ActivityGuard {
    /// Replace the activity the lane reports while this guard is held.
    pub(crate) fn set(&self, work: Option<LaneWork>) {
        self.control.set_activity(self.lane, work);
    }
}

impl Drop for ActivityGuard {
    fn drop(&mut self) {
        self.control.set_activity(self.lane, None);
    }
}

/// Releases the speed-test quiesce on every exit path (SPEC-0012-R60).
pub(crate) struct BenchmarkQuiesceGuard {
    control: Control,
}

impl Drop for BenchmarkQuiesceGuard {
    fn drop(&mut self) {
        self.control
            .benchmark_quiesce
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        self.control.wake();
    }
}

/// One interactive search's lifetime (SPEC-0007-R6).
pub(crate) struct QueryGuard {
    control: Control,
}

impl Drop for QueryGuard {
    fn drop(&mut self) {
        // Before the count goes down, so that a lane that sees no query sees
        // when the last one ended (SPEC-0007-R6).
        *self.control.last_query() = Some(std::time::Instant::now());
        self.control
            .queries
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        // A lane parked in `yield_to_queries` looks again now.
        self.control.wake();
    }
}

/// Milliseconds since the Unix epoch, for tests that seed rows directly.
#[doc(hidden)]
#[must_use]
pub fn now_ms() -> i64 {
    SystemClock.now_ms()
}

/// Counters the lanes increment and the status snapshot reports
/// (SPEC-0007-R26).
#[derive(Debug, Default)]
pub(crate) struct IndexMetrics {
    pub(crate) hits: std::sync::atomic::AtomicU64,
    pub(crate) misses: std::sync::atomic::AtomicU64,
    pub(crate) reused: std::sync::atomic::AtomicU64,
    /// Passages whose vector the model has returned. `misses` rises when the
    /// cache is asked, before any of them is embedded. No status carries it.
    pub(crate) embedded: std::sync::atomic::AtomicU64,
}

impl IndexMetrics {
    pub(crate) fn counters(&self) -> seeky_core::CacheCounters {
        use std::sync::atomic::Ordering;
        seeky_core::CacheCounters {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            passages_reused: self.reused.load(Ordering::Relaxed),
        }
    }
}

/// The lane a job's executor is responsible for, for error mapping.
#[doc(hidden)]
#[must_use]
pub fn lane_label(lane: Lane) -> &'static str {
    lane.as_str()
}

/// A typed failure for a store error that has no more specific class.
#[doc(hidden)]
#[must_use]
pub fn store_error_kind(error: &seeky_store::StoreError) -> JobErrorKind {
    match error {
        seeky_store::StoreError::Io(_) => JobErrorKind::Io,
        seeky_store::StoreError::NotFound(_) => JobErrorKind::Vanished,
        _ => JobErrorKind::Store,
    }
}

#[cfg(test)]
mod cancel_tests {
    use super::*;
    use std::sync::Barrier;

    fn job(rel_path: &str) -> seeky_core::IndexJob {
        seeky_core::IndexJob {
            id: seeky_core::JobId(1),
            root_id: "root".to_string(),
            rel_path: RelPath(rel_path.into()),
            lane: Lane::Fast,
            state: seeky_core::JobState::Pending,
            trigger: seeky_core::JobTrigger::Watcher,
            priority: 0,
            generation: seeky_core::GenerationId(0),
            attempts: 0,
            not_before_ms: None,
            last_error: None,
            enqueued_at_ms: 0,
        }
    }

    // A thread that watches for a cancel would hold the control surface while
    // the job runs, and the end of the job would wait until it wakes up.
    #[test]
    fn a_job_does_not_wait_for_the_watch_on_its_cancellation() {
        let control = Control::new();
        let (_token, guard) = control.cancel_token(&job("a.txt"));
        assert_eq!(Arc::strong_count(&control.shutdown), 1, "a watcher runs");
        drop(guard);
    }

    // SPEC-0007-R12: every cancel is seen without a wait.
    #[test]
    fn a_cancellation_reaches_the_running_job_at_once() {
        let control = Control::new();
        let job_a = job("a.txt");
        let (first, first_guard) = control.cancel_token(&job_a);
        let (second, _second_guard) = control.cancel_token(&job_a);
        let (other, _other_guard) = control.cancel_token(&job("b.txt"));

        control.cancel_keys([JobKey::of(&job_a)]);
        assert!(first.is_cancelled() && second.is_cancelled());
        assert!(!other.is_cancelled());

        // The end of one run does not take the other one out, and a job that is
        // taken back and run again starts afresh.
        control.uncancel(&JobKey::of(&job_a));
        drop(first_guard);
        let (again, _again_guard) = control.cancel_token(&job_a);
        assert!(!again.is_cancelled());
        control.cancel_keys([JobKey::of(&job_a)]);
        assert!(again.is_cancelled());
    }

    // SPEC-0007-R12: a cancel before the job watches, after it, or at the same
    // moment.
    #[test]
    fn a_cancellation_during_the_start_of_a_job_is_not_lost() {
        let job_a = job("a.txt");
        let key = JobKey::of(&job_a);

        let control = Control::new();
        control.cancel_keys([key.clone()]);
        let (token, _guard) = control.cancel_token(&job_a);
        assert!(token.is_cancelled(), "cancelled before the start");

        let control = Control::new();
        let (token, _guard) = control.cancel_token(&job_a);
        control.cancel_keys([key.clone()]);
        assert!(token.is_cancelled(), "cancelled after the start");

        for round in 0..200 {
            let control = Control::new();
            let start = Barrier::new(2);
            std::thread::scope(|scope| {
                let watched = scope.spawn(|| {
                    start.wait();
                    control.cancel_token(&job_a)
                });
                start.wait();
                if round % 2 == 0 {
                    control.cancel_keys([key.clone()]);
                } else {
                    control.stop();
                }
                let (token, _guard) = watched.join().expect("the job starts");
                assert!(token.is_cancelled(), "round {round}");
            });
        }
    }

    // SPEC-0007-R34: a stop reaches every running job and every later one.
    #[test]
    fn a_stop_cancels_every_running_job() {
        let control = Control::new();
        let (first, _first_guard) = control.cancel_token(&job("a.txt"));
        let (second, _second_guard) = control.cancel_token(&job("b.txt"));
        control.stop();
        assert!(first.is_cancelled() && second.is_cancelled());
        let (late, _late_guard) = control.cancel_token(&job("c.txt"));
        assert!(late.is_cancelled());
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    use seeky_core::{LaneActivity, LaneStatus};

    fn work(activity: LaneActivity) -> LaneWork {
        LaneWork {
            activity,
            processor: None,
        }
    }

    fn activity_of(control: &Control) -> Option<LaneActivity> {
        control.activity(Lane::Semantic).map(|work| work.activity)
    }

    // SPEC-0007-R49: the snapshot carries the OCR page and embedding window as
    // counts only, and the guard clears the slot on every exit path.
    #[test]
    fn lane_status_reports_ocr_and_embedding_activity_without_paths() {
        let control = Control::new();
        control.set_activity(
            Lane::Semantic,
            Some(work(LaneActivity::Ocr {
                page: 3,
                total_pages: 120,
            })),
        );
        let status = LaneStatus {
            activity: activity_of(&control),
            ..LaneStatus::idle(Lane::Semantic)
        };
        let json = serde_json::to_string(&status).expect("serializes");
        assert!(
            json.contains("{\"stage\":\"ocr\",\"page\":3,\"total_pages\":120}"),
            "{json}"
        );
        assert!(!json.contains('/'), "no path separator: {json}");
        assert!(!json.contains("\\\\"), "no Windows path: {json}");

        control.set_activity(
            Lane::Semantic,
            Some(work(LaneActivity::Embedding { done: 4, total: 9 })),
        );
        let status = LaneStatus {
            activity: activity_of(&control),
            ..LaneStatus::idle(Lane::Semantic)
        };
        let json = serde_json::to_string(&status).expect("serializes");
        assert!(
            json.contains("{\"stage\":\"embedding\",\"done\":4,\"total\":9}"),
            "{json}"
        );

        let guard = control.activity_guard(Lane::Semantic);
        guard.set(Some(work(LaneActivity::Ocr {
            page: 1,
            total_pages: 2,
        })));
        assert_eq!(
            activity_of(&control),
            Some(LaneActivity::Ocr {
                page: 1,
                total_pages: 2
            })
        );
        drop(guard);
        assert_eq!(
            control.activity(Lane::Semantic),
            None,
            "the guard clears the slot however the work ends"
        );
    }

    // SPEC-0007-R49: an older payload without the optional field still loads,
    // and an idle lane omits it entirely.
    #[test]
    fn lane_status_without_activity_omits_the_field() {
        let json = serde_json::to_string(&LaneStatus::idle(Lane::Semantic)).expect("serializes");
        assert!(!json.contains("activity"), "{json}");
        let parsed: LaneStatus = serde_json::from_str(&json).expect("old payload loads");
        assert_eq!(parsed.activity, None);

        let with_null = json.replacen('}', ",\"activity\":null}", 1);
        let parsed: LaneStatus = serde_json::from_str(&with_null).expect("a null loads");
        assert_eq!(parsed.activity, None);
    }
}

#[cfg(test)]
mod query_pause_tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::Receiver;

    /// A pause and a limit that no test lives to see the end of.
    const HOUR: Duration = Duration::from_secs(3_600);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn left(since_query: Option<u64>, waited: u64) -> Duration {
        pause_left(
            since_query.map(ms),
            ms(waited),
            QUERY_PAUSE,
            QUERY_PAUSE_LIMIT,
        )
    }

    /// A lane on its own thread that gives way; it sends how long it did.
    fn lane(
        control: &Control,
        limit: Duration,
        over: impl Fn() -> bool + Send + 'static,
    ) -> Receiver<Duration> {
        let (returned, done) = std::sync::mpsc::channel();
        let control = control.clone();
        std::thread::spawn(move || {
            let called = std::time::Instant::now();
            control.give_way(LANE_POLL, HOUR, limit, &over);
            let _ = returned.send(called.elapsed());
        });
        done
    }

    fn until_it_waits(control: &Control, done: &Receiver<Duration>) {
        while control.waits.load(Ordering::SeqCst) == 0 {
            assert!(done.try_recv().is_err(), "returned without a wait");
            std::thread::yield_now();
        }
    }

    fn returns(done: &Receiver<Duration>) -> Duration {
        done.recv_timeout(Duration::from_secs(30))
            .expect("the lane returns")
    }

    // SPEC-0007-R6
    #[test]
    fn a_lane_waits_a_moment_after_a_search() {
        assert_eq!(left(None, 0), Duration::ZERO, "no search");
        assert_eq!(left(Some(0), 0), QUERY_PAUSE);
        assert_eq!(left(Some(100), 0), ms(200), "the rest of the pause");
        assert_eq!(left(Some(300), 0), Duration::ZERO);
        assert_eq!(left(Some(10_000), 0), Duration::ZERO);
        assert_eq!(left(Some(0), 1_000), QUERY_PAUSE, "a new search, anew");
    }

    // SPEC-0007-R6: the limit counts from the call, a search in it included.
    #[test]
    fn searches_without_a_break_do_not_stop_a_lane() {
        assert_eq!(left(Some(0), 2_900), ms(100), "never beyond the limit");
        assert_eq!(left(Some(0), 3_000), Duration::ZERO);
        assert_eq!(left(Some(0), 10_000), Duration::ZERO);

        // One search after the other: the lane starts when the limit is over.
        let control = Control::new();
        drop(control.query_guard());
        let done = lane(&control, ms(20), || false);
        let began = std::time::Instant::now();
        let waited = loop {
            if let Ok(waited) = done.try_recv() {
                break waited;
            }
            assert!(began.elapsed() < Duration::from_secs(30), "stopped");
            drop(control.query_guard());
            std::thread::yield_now();
        };
        assert!(waited >= ms(20), "{waited:?}");

        // A search that outlasts the limit still parks the lane, and no pause
        // follows it.
        let control = Control::new();
        let search = control.query_guard();
        let done = lane(&control, Duration::ZERO, || false);
        until_it_waits(&control, &done);
        assert!(done.try_recv().is_err(), "a search parks the lane");
        drop(search);
        returns(&done);
    }

    // SPEC-0007-R6: the pause after a search does not hold an exit.
    #[test]
    fn a_stop_ends_the_pause_after_a_search() {
        let control = Control::new();
        drop(control.query_guard());
        let done = lane(&control, HOUR, || false);
        until_it_waits(&control, &done);
        control.stop();
        returns(&done);
    }

    // SPEC-0007-R6, R12
    #[test]
    fn a_cancel_ends_the_pause_after_a_search() {
        let control = Control::new();
        let key = JobKey::new("root", &seeky_core::RelPath("a.txt".into()), Lane::Fast, 0);
        drop(control.query_guard());
        let (asked, cancelled) = (control.clone(), key.clone());
        let done = lane(&control, HOUR, move || asked.is_cancelled(&cancelled));
        until_it_waits(&control, &done);
        control.cancel_keys([key]);
        returns(&done);
    }

    // SPEC-0007-R6, SPEC-0012-R60
    #[test]
    fn a_speed_test_ends_the_pause_after_a_search() {
        let control = Control::new();
        drop(control.query_guard());
        let done = lane(&control, HOUR, || false);
        until_it_waits(&control, &done);
        let _quiesce = control.begin_benchmark_quiesce();
        returns(&done);
    }
}
