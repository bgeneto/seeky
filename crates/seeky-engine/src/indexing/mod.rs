//! The indexing pipeline's control plane: the durable scheduler, the resource
//! governor, the single-instance lock, the status snapshot, and the typed
//! error surface (SPEC-0007 §4.2-§4.5, R1-R14, R31-R42).
//!
//! `seeky-engine` owns the decisions; `seeky-store` owns the job rows and the
//! two data commits; `seeky-core` owns the types. This module holds no SQL and
//! no `rusqlite` type (SPEC-0001 §4.4, SPEC-0007 §6.3).

mod control;
mod governor;
mod ingress;
mod lanes;
mod lock;
mod reconcile;
mod scheduler;

pub use control::IndexControl;
pub use governor::{
    CpuOnlyProvider, CpuShare, Governor, MemoryGauge, PowerStatus, ProviderSelector, SystemPower,
    UnknownMemory,
};
pub use ingress::{FileClass, class_of_ext, class_of_rel_path};
pub use lanes::{EmbedderSource, FileLaneExecutor};
pub use lock::{InstanceLock, InstanceLockError};
pub(crate) use reconcile::ReconcileCoordinator;
pub use reconcile::{JournalMode, ReconcileConfig, ReconcileScope};
pub use scheduler::{Scheduler, SchedulerConfig, ShutdownReport};

use seeky_core::{IndexerEvent, JobErrorKind, JobOutcome, Lane, ReindexScope, RelPath, RootId};
use std::sync::{Arc, Mutex};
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
    /// A store failure.
    #[error("store error: {0}")]
    Store(#[from] seeky_store::StoreError),
    /// An inference failure.
    #[error("inference error: {0}")]
    Inference(#[from] seeky_infer::Error),
    /// An extraction failure.
    #[error("extraction error: {0}")]
    Extraction(#[from] seeky_extract::Error),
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

/// One lane's execution result (SPEC-0007 §4.6, §5.7).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobExecution {
    /// What the lane produced.
    pub outcome: JobOutcome,
    /// Whether the executor's data transaction already carried the completion
    /// (`jobs_done`). When it did, the scheduler records nothing.
    pub completion_committed: bool,
}

impl JobExecution {
    /// A completed job whose data commit carried its completion.
    #[must_use]
    pub fn committed(outcome: JobOutcome) -> Self {
        Self {
            outcome,
            completion_committed: true,
        }
    }

    /// A result the scheduler must record itself (skip, failure, replay).
    #[must_use]
    pub fn uncommitted(outcome: JobOutcome) -> Self {
        Self {
            outcome,
            completion_committed: false,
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

/// Whether a lane should keep going: the user's pause, shutdown, or a scope
/// cancellation (SPEC-0007-R12, R34).
#[derive(Clone, Default)]
pub(crate) struct Control {
    pub(crate) shutdown: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) notify: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

impl Control {
    pub(crate) fn new() -> Self {
        Self {
            shutdown: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            notify: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
        }
    }

    pub(crate) fn wake(&self) {
        if let Ok(mut pending) = self.notify.0.lock() {
            *pending = true;
            self.notify.1.notify_all();
        }
    }

    pub(crate) fn stop(&self) {
        self.shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.wake();
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.shutdown.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Wait for work or the poll interval; never a test synchronization point.
    pub(crate) fn wait_for_work(&self, poll: Duration) {
        let Ok(mut pending) = self.notify.0.lock() else {
            return;
        };
        if !*pending {
            let waited = match self.notify.1.wait_timeout(pending, poll) {
                Ok(waited) => waited,
                Err(poisoned) => poisoned.into_inner(),
            };
            pending = waited.0;
        }
        *pending = false;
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
        seeky_store::StoreError::DiskFull | seeky_store::StoreError::WritesPaused => {
            JobErrorKind::Store
        }
        seeky_store::StoreError::Io(_) => JobErrorKind::Io,
        seeky_store::StoreError::NotFound(_) => JobErrorKind::Vanished,
        _ => JobErrorKind::Store,
    }
}
