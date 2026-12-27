//! Indexing job model, scheduler vocabulary, governor types, status snapshot,
//! and typed events (SPEC-0007 §4.1, §4.3, §4.4).
//!
//! These are the types the engine's scheduler, the governor, and the store's job
//! rows share. They are plain data by design: the scheduler logic lives in
//! `seeky-engine` (SPEC-0001 §4.2), and the persistent column mapping lives in
//! `seeky-store` (SPEC-0006 §4.2, SPEC-0007 §4.6).
//!
//! Privacy: nothing here carries document text, a file name, or a path except
//! [`RelPath`], which is persisted in job rows and never emitted to
//! observability output (SPEC-0007-R39).

use crate::RootId;
use crate::extraction::PartialReason;
use crate::infer::{GovernorHint, ProviderKind};
use crate::storage::{ChannelId, GenerationId};
use serde::{Deserialize, Serialize};

/// Durable job row identifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub i64);

/// Root-relative path with `/` separators (SPEC-0002 §9.5.5).
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RelPath(pub String);

impl RelPath {
    /// The path as stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the stored form is a safe root-relative path.
    ///
    /// The stored form uses `/` separators. An empty value, an empty
    /// component, `.`, `..`, a leading separator, a backslash, or a Windows
    /// drive/UNC prefix could escape the root once joined, so it is rejected
    /// (SPEC-0002 §9.5.5; H1 finding F-2).
    #[must_use]
    pub fn is_safe_root_relative(&self) -> bool {
        let value = self.0.as_str();
        if value.is_empty() || value.starts_with('/') || value.contains('\\') {
            return false;
        }
        value.split('/').all(|component| {
            !component.is_empty()
                && component != "."
                && component != ".."
                && !component.contains(':')
        })
    }
}

impl From<String> for RelPath {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for RelPath {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// One indexing lane (SPEC-0007 §4.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    /// Extraction, chunking, and the lexical commit; no model.
    Fast,
    /// Embedding of one file's passages into one generation.
    Semantic,
    /// Visual units of the image channel; a hook until SPEC-0016.
    Visual,
}

impl Lane {
    /// Every lane in ascending priority of the spec's model.
    pub const ALL: [Self; 3] = [Self::Fast, Self::Semantic, Self::Visual];

    /// Store and log representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Semantic => "semantic",
            Self::Visual => "visual",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fast" => Some(Self::Fast),
            "semantic" => Some(Self::Semantic),
            "visual" => Some(Self::Visual),
            _ => None,
        }
    }

    /// Whether a job in this lane is keyed by a generation (SPEC-0007-R9).
    #[must_use]
    pub fn is_per_generation(self) -> bool {
        matches!(self, Self::Semantic | Self::Visual)
    }
}

/// Terminal or pending state of a job.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting for a lane.
    Pending,
    /// The data for this version of the path is committed for the lane.
    Done,
    /// A permanent property of the file; never retried.
    Skipped,
    /// A transient class that exhausted its attempts; never retried.
    Failed,
}

impl JobState {
    /// Store and log representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "done" => Some(Self::Done),
            "skipped" => Some(Self::Skipped),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// Whether this state is terminal.
    #[must_use]
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending)
    }
}

/// What submitted a job (SPEC-0007 §4.1, §5.2 priority bands).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobTrigger {
    /// The user opened the document before it was indexed.
    UserOpened,
    /// The user asked for a reindex of one path.
    UserReindex,
    /// The filesystem watcher observed a change.
    Watcher,
    /// The startup reconcile found a difference.
    Reconcile,
    /// The bulk initial scan or a whole-root reindex.
    BulkScan,
    /// A generation build needs this path in its generation.
    GenerationBuild,
    /// A capability the file needed became ready — the OCR pack finishing its
    /// install is the first user — so its candidates are re-enqueued without a
    /// re-extraction (SPEC-0009-R14, SPEC-0007 v0.5 A-3). From SPEC-0007
    /// v0.13 the OCR re-enqueue uses [`Self::OcrBackfill`]; this trigger
    /// keeps model-failure retries.
    CapabilityReady,
    /// OCR backfill after the OCR capability became ready (SPEC-0007-R46).
    /// Band [`BAND_OCR_BACKFILL`], aging floor [`BAND_BULK`]: it runs behind
    /// every pending text job and is the weakest trigger when rows coalesce.
    OcrBackfill,
    /// Re-extraction of an unchanged file whose stored extraction recipe is
    /// older than the build's (SPEC-0007-R62, ADR-0091). Band
    /// [`BAND_OCR_BACKFILL`], aging floor [`BAND_BULK`], and as weak as
    /// [`Self::OcrBackfill`] when rows coalesce.
    ExtractorUpgrade,
}

impl JobTrigger {
    /// Every trigger, in declaration order. The store generates its aged
    /// ready-window query from this list and [`Self::aging_floor`]
    /// (SPEC-0007-R48), so a new trigger must be added here.
    pub const ALL: [Self; 9] = [
        Self::UserOpened,
        Self::UserReindex,
        Self::Watcher,
        Self::Reconcile,
        Self::BulkScan,
        Self::GenerationBuild,
        Self::CapabilityReady,
        Self::OcrBackfill,
        Self::ExtractorUpgrade,
    ];

    /// Store representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserOpened => "UserOpened",
            Self::UserReindex => "UserReindex",
            Self::Watcher => "Watcher",
            Self::Reconcile => "Reconcile",
            Self::BulkScan => "BulkScan",
            Self::GenerationBuild => "GenerationBuild",
            Self::CapabilityReady => "CapabilityReady",
            Self::OcrBackfill => "OcrBackfill",
            Self::ExtractorUpgrade => "ExtractorUpgrade",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "UserOpened" => Some(Self::UserOpened),
            "UserReindex" => Some(Self::UserReindex),
            "Watcher" => Some(Self::Watcher),
            "Reconcile" => Some(Self::Reconcile),
            "BulkScan" => Some(Self::BulkScan),
            "GenerationBuild" => Some(Self::GenerationBuild),
            "CapabilityReady" => Some(Self::CapabilityReady),
            "OcrBackfill" => Some(Self::OcrBackfill),
            "ExtractorUpgrade" => Some(Self::ExtractorUpgrade),
            _ => None,
        }
    }

    /// Band floor that aging never lifts this trigger below (SPEC-0007 §5.2).
    #[must_use]
    pub fn aging_floor(self) -> i32 {
        match self {
            // A bulk job ages down to band 1 and can never outrank a live user
            // change, which stays in band 0.
            Self::BulkScan | Self::GenerationBuild => BAND_RECENT,
            // OCR backfill ages among its own rows and never past bulk text
            // (SPEC-0007-R46).
            // Recipe upgrades too: they never age past text work
            // (SPEC-0007-R62).
            Self::OcrBackfill | Self::ExtractorUpgrade => BAND_BULK,
            Self::UserOpened
            | Self::UserReindex
            | Self::Watcher
            | Self::Reconcile
            | Self::CapabilityReady => BAND_USER_OPEN,
        }
    }
}

/// Band 0: user-opened document or a user reindex of one path.
pub const BAND_USER_OPEN: i32 = 0;
/// Band 1: a watcher change to a recent or small file.
pub const BAND_RECENT: i32 = 1;
/// Band 2: other watcher-observed changes.
pub const BAND_WATCHER: i32 = 2;
/// Band 3: startup or reconcile differences.
pub const BAND_RECONCILE: i32 = 3;
/// Band 4: the bulk initial scan and a full reindex.
pub const BAND_BULK: i32 = 4;
/// Band 5: OCR backfill after the OCR capability became ready (SPEC-0007-R46).
pub const BAND_OCR_BACKFILL: i32 = 5;

/// A file is "small" for band 1 below this size.
pub const SMALL_FILE_BYTES: i64 = 1024 * 1024;

/// A file is "recent" for band 1 within this window of the observation.
pub const RECENT_FILE_MS: i64 = 5 * 60 * 1000;

/// Band of a change accepted at [`JobTrigger`] time (SPEC-0007 §5.2).
///
/// `modified_at_ms` and `size` are the observed file's metadata when the submitter
/// has it; a watcher change without metadata stays in band [`BAND_WATCHER`].
#[must_use]
pub fn band_for_change(
    trigger: JobTrigger,
    observed_at_ms: i64,
    modified_at_ms: Option<i64>,
    size: Option<i64>,
) -> i32 {
    match trigger {
        JobTrigger::UserOpened | JobTrigger::UserReindex => BAND_USER_OPEN,
        JobTrigger::Watcher => {
            let recent = modified_at_ms
                .is_some_and(|modified| observed_at_ms.saturating_sub(modified) <= RECENT_FILE_MS);
            let small = size.is_some_and(|size| size < SMALL_FILE_BYTES);
            if recent || small {
                BAND_RECENT
            } else {
                BAND_WATCHER
            }
        }
        // A capability transition re-arms files the user already had indexed,
        // not a new bulk discovery, so it ranks with a reconcile.
        JobTrigger::Reconcile | JobTrigger::CapabilityReady => BAND_RECONCILE,
        JobTrigger::BulkScan | JobTrigger::GenerationBuild => BAND_BULK,
        JobTrigger::OcrBackfill | JobTrigger::ExtractorUpgrade => BAND_OCR_BACKFILL,
    }
}

/// Effective priority of a job that has waited since `enqueued_at_ms`.
///
/// One band is subtracted per `aging_ms` waited (SPEC-0007-R11), floored at the
/// trigger's [`JobTrigger::aging_floor`].
#[must_use]
pub fn aged_priority(
    priority: i32,
    trigger: JobTrigger,
    enqueued_at_ms: i64,
    now_ms: i64,
    aging_ms: i64,
) -> i32 {
    if aging_ms <= 0 {
        return priority;
    }
    let waited = now_ms.saturating_sub(enqueued_at_ms).max(0);
    let steps = i32::try_from(waited / aging_ms).unwrap_or(i32::MAX);
    priority.saturating_sub(steps).max(trigger.aging_floor())
}

/// Typed, privacy-safe failure classes (SPEC-0007 §4.1).
///
/// No variant carries free text, a path, or a message (SPEC-0007-R36, R39).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobErrorKind {
    /// The file is encrypted and cannot be read.
    Encrypted,
    /// The extension or container is not supported.
    Unsupported,
    /// The content is binary rather than text.
    Binary,
    /// The file exceeds the size cap.
    TooLarge,
    /// Extraction produced no usable text.
    Empty,
    /// A scanned document without the OCR pack.
    ImageOnly,
    /// The file is malformed.
    Corrupt,
    /// Extraction exceeded its deadline.
    Timeout,
    /// The extraction memory cap was hit.
    MemoryLimit,
    /// The extractor panicked.
    Panic,
    /// The operating system denied access.
    PermissionDenied,
    /// The file disappeared during processing.
    Vanished,
    /// An I/O failure occurred.
    Io,
    /// The store or a volume is busy.
    Busy,
    /// No model is provisioned for this generation.
    ModelUnavailable,
    /// A store failure occurred.
    Store,
    /// An inference failure occurred.
    Inference,
}

impl JobErrorKind {
    /// Every variant, for exhaustive-match tests (SPEC-0007-R36).
    pub const ALL: [Self; 17] = [
        Self::Encrypted,
        Self::Unsupported,
        Self::Binary,
        Self::TooLarge,
        Self::Empty,
        Self::ImageOnly,
        Self::Corrupt,
        Self::Timeout,
        Self::MemoryLimit,
        Self::Panic,
        Self::PermissionDenied,
        Self::Vanished,
        Self::Io,
        Self::Busy,
        Self::ModelUnavailable,
        Self::Store,
        Self::Inference,
    ];

    /// Store representation.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted",
            Self::Unsupported => "unsupported",
            Self::Binary => "binary",
            Self::TooLarge => "too_large",
            Self::Empty => "empty",
            Self::ImageOnly => "image_only",
            Self::Corrupt => "corrupt",
            Self::Timeout => "timeout",
            Self::MemoryLimit => "memory_limit",
            Self::Panic => "panic",
            Self::PermissionDenied => "permission_denied",
            Self::Vanished => "vanished",
            Self::Io => "io",
            Self::Busy => "busy",
            Self::ModelUnavailable => "model_unavailable",
            Self::Store => "store",
            Self::Inference => "inference",
        }
    }

    /// Parse the store representation.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    /// Whether retrying the same file version can succeed (SPEC-0007 §5.2).
    #[must_use]
    pub fn is_transient(self) -> bool {
        matches!(
            self,
            Self::Busy | Self::ModelUnavailable | Self::Io | Self::Store | Self::Inference
        )
    }

    /// Whether a job that ended like this found out nothing about its file: the
    /// file, its disk, or the database was out of reach (SPEC-0007-R75).
    #[must_use]
    pub fn leaves_file_unread(self) -> bool {
        matches!(
            self,
            Self::PermissionDenied | Self::Vanished | Self::Io | Self::Busy | Self::Store
        )
    }
}

/// One job's terminal outcome (SPEC-0007 §4.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOutcome {
    /// The lane committed the data for this version.
    Done {
        /// Passages the file now has in the committed chunking.
        passages: u32,
        /// Passages embedded by this run.
        embedded: u32,
        /// Passages served from the cache.
        cached: u32,
    },
    /// A permanent property of the file stopped the job.
    Skipped {
        /// Why the file cannot be indexed.
        reason: JobErrorKind,
    },
    /// A transient class exhausted its attempts.
    Failed {
        /// Why the attempts ended.
        reason: JobErrorKind,
        /// Number of attempts made.
        attempts: u32,
    },
}

impl JobOutcome {
    /// The job state this outcome records.
    #[must_use]
    pub fn state(self) -> JobState {
        match self {
            Self::Done { .. } => JobState::Done,
            Self::Skipped { .. } => JobState::Skipped,
            Self::Failed { .. } => JobState::Failed,
        }
    }

    /// The typed reason, when the outcome carries one.
    #[must_use]
    pub fn reason(self) -> Option<JobErrorKind> {
        match self {
            Self::Done { .. } => None,
            Self::Skipped { reason } | Self::Failed { reason, .. } => Some(reason),
        }
    }
}

/// One durable job row (SPEC-0007 §4.1).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexJob {
    /// Row identifier.
    pub id: JobId,
    /// Owning root.
    pub root_id: RootId,
    /// Root-relative path.
    pub rel_path: RelPath,
    /// Lane this job feeds.
    pub lane: Lane,
    /// Current state.
    pub state: JobState,
    /// What submitted the job.
    pub trigger: JobTrigger,
    /// Effective priority at enqueue time; lower runs first.
    pub priority: i32,
    /// Semantic lane: the generation to fill; `GenerationId(0)` is "none".
    pub generation: GenerationId,
    /// Attempts made so far.
    pub attempts: u32,
    /// Earliest instant this job is ready again after a backoff.
    pub not_before_ms: Option<i64>,
    /// Last typed failure class.
    pub last_error: Option<JobErrorKind>,
    /// Enqueue instant, which drives aging.
    pub enqueued_at_ms: i64,
}

impl IndexJob {
    /// True when no backoff is pending at `now_ms`.
    #[must_use]
    pub fn is_ready_at(&self, now_ms: i64) -> bool {
        self.state == JobState::Pending
            && self
                .not_before_ms
                .is_none_or(|not_before| not_before <= now_ms)
    }

    /// Effective priority at `now_ms` (SPEC-0007-R11).
    #[must_use]
    pub fn effective_priority(&self, now_ms: i64, aging_ms: i64) -> i32 {
        aged_priority(
            self.priority,
            self.trigger,
            self.enqueued_at_ms,
            now_ms,
            aging_ms,
        )
    }

    /// Deterministic order key: priority, then age, then id (SPEC-0007 §5.2).
    #[must_use]
    pub fn sort_key(&self, now_ms: i64, aging_ms: i64) -> (i32, i64, i64) {
        (
            self.effective_priority(now_ms, aging_ms),
            self.enqueued_at_ms,
            self.id.0,
        )
    }
}

/// A job to enqueue (SPEC-0007 §4.6).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewJob {
    /// Owning root.
    pub root_id: RootId,
    /// Root-relative path.
    pub rel_path: RelPath,
    /// Lane this job feeds.
    pub lane: Lane,
    /// What submitted the job.
    pub trigger: JobTrigger,
    /// Priority band.
    pub priority: i32,
    /// Semantic lane: the generation to fill, or `GenerationId(0)`.
    pub generation: GenerationId,
    /// Enqueue instant.
    pub enqueued_at_ms: i64,
}

/// Counts of one lane's job rows (SPEC-0007-R14).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct JobCounts {
    /// Jobs waiting for the lane.
    pub pending: u64,
    /// Jobs in backoff.
    pub in_backoff: u64,
    /// Jobs whose data is committed.
    pub done: u64,
    /// Permanent skips.
    pub skipped: u64,
    /// Exhausted retries.
    pub failed: u64,
}

/// What one lane still has to do or could not do: the part of [`JobCounts`]
/// that a status read needs, without counting finished jobs.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct JobBacklog {
    /// Jobs waiting for the lane, also those in backoff.
    pub pending: u64,
    /// Jobs in backoff.
    pub in_backoff: u64,
    /// Exhausted retries.
    pub failed: u64,
}

/// A cooperative reindex scope (SPEC-0007 §4.2).
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum ReindexScope {
    /// Everything the engine indexes.
    All,
    /// Every file under one root.
    Root(RootId),
    /// One file.
    Path {
        /// Owning root.
        root: RootId,
        /// Root-relative path.
        rel_path: RelPath,
    },
    /// Only the paths the reconcile finds missing.
    MissingOnly,
}

/// Governor mode (SPEC-0007-R1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GovernorMode {
    /// Background priority under the CPU-share cap; no discrete GPU.
    Default,
    /// User-requested full speed until the backlog drains or AC is lost.
    FullSpeed,
    /// The user paused indexing; committed files stay searchable.
    Paused,
}

impl GovernorMode {
    /// Every mode (SPEC-0007-R1's "exactly one of").
    pub const ALL: [Self; 3] = [Self::Default, Self::FullSpeed, Self::Paused];

    /// Stable label for events and settings, never parsed by a UI.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::FullSpeed => "full_speed",
            Self::Paused => "paused",
        }
    }
}

/// Why the governor changed mode (SPEC-0007-R8).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeChangeReason {
    /// The user asked for the change.
    User,
    /// Both backlogs drained, so full speed ended.
    BacklogDrained,
    /// AC power was lost during full speed.
    PowerLost,
    /// The session started; full speed is never restored.
    Restart,
}

impl ModeChangeReason {
    /// Every reason (SPEC-0007-R8's exhaustive set).
    pub const ALL: [Self; 4] = [
        Self::User,
        Self::BacklogDrained,
        Self::PowerLost,
        Self::Restart,
    ];

    /// Stable label for events, never parsed by a UI.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::BacklogDrained => "backlog_drained",
            Self::PowerLost => "power_lost",
            Self::Restart => "restart",
        }
    }
}

/// Power source the governor acts on (SPEC-0007 §5.8).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerSource {
    /// Mains power.
    Ac,
    /// Battery.
    Battery,
    /// No power API on this platform; behaves as AC and never pauses.
    Unknown,
}

impl PowerSource {
    /// Whether the machine is on battery.
    #[must_use]
    pub fn is_battery(self) -> bool {
        matches!(self, Self::Battery)
    }
}

/// What the governor does on battery while in `default` (SPEC-0007 §5.8).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryBehavior {
    /// Pass `allow_discrete_gpu = false` and let the provider layer choose.
    PreferEfficient,
    /// Pause only the semantic lane.
    PauseSemantic,
}

/// Governor ceilings (SPEC-0007 §4.3, §4.7).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct GovernorCeilings {
    /// Indexing CPU share over a measurement window, in percent.
    pub cpu_share_percent: u8,
    /// Process memory ceiling; `0` derives it from the R3 budget.
    pub memory_ceiling_bytes: u64,
    /// Hysteresis for resuming after memory pressure, in percent.
    pub memory_recovery_percent: u8,
    /// Battery policy, meaningful in `default` only.
    pub battery_behavior: BatteryBehavior,
}

impl Default for GovernorCeilings {
    fn default() -> Self {
        Self {
            cpu_share_percent: 50,
            memory_ceiling_bytes: 0,
            memory_recovery_percent: 90,
            battery_behavior: BatteryBehavior::PreferEfficient,
        }
    }
}

impl GovernorCeilings {
    /// The R3 budget and dynamic-ceiling floor (1.75 GB decimal, ADR-0064 /
    /// ADR-0071).
    pub const R3_BUDGET_BYTES: u64 = 1_750_000_000;
    /// Upper cap for the dynamic host-RAM process ceiling (16 GB decimal,
    /// ADR-0071).
    pub const MAX_DYNAMIC_MEMORY_CEILING_BYTES: u64 = 16_000_000_000;
    /// Minimum host available-RAM reserve below which protective pressure
    /// activates (512 MiB, ADR-0071).
    pub const MIN_HOST_AVAILABLE_RESERVE_BYTES: u64 = 512 * 1024 * 1024;
    /// Maximum host available-RAM reserve (2 GiB, ADR-0071).
    pub const MAX_HOST_AVAILABLE_RESERVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

    /// The ceiling in force when host total physical RAM is unknown (`0`).
    #[must_use]
    pub fn effective_memory_ceiling(self) -> u64 {
        self.effective_memory_ceiling_for(0)
    }

    /// The ceiling in force for a host with `host_total_bytes` of installed
    /// physical RAM (ADR-0071, SPEC-0007-R31).
    ///
    /// An explicit non-zero `memory_ceiling_bytes` always wins (for tests and
    /// benchmarks). Otherwise `1.75 GB` is the floor and the ceiling scales to
    /// `25%` of host RAM capped at `16 GB`.
    #[must_use]
    pub fn effective_memory_ceiling_for(self, host_total_bytes: u64) -> u64 {
        if self.memory_ceiling_bytes != 0 {
            return self.memory_ceiling_bytes;
        }
        if host_total_bytes == 0 {
            return Self::R3_BUDGET_BYTES;
        }
        (host_total_bytes / 4).clamp(
            Self::R3_BUDGET_BYTES,
            Self::MAX_DYNAMIC_MEMORY_CEILING_BYTES,
        )
    }

    /// Host available-RAM reserve below which protective memory pressure
    /// activates regardless of process RSS (ADR-0071, SPEC-0007-R31).
    #[must_use]
    pub fn host_available_reserve_bytes(host_total_bytes: u64) -> u64 {
        if host_total_bytes == 0 {
            return Self::MIN_HOST_AVAILABLE_RESERVE_BYTES;
        }
        (host_total_bytes / 10).clamp(
            Self::MIN_HOST_AVAILABLE_RESERVE_BYTES,
            Self::MAX_HOST_AVAILABLE_RESERVE_BYTES,
        )
    }
}

/// The provider chosen for indexing, described without a `ProviderId` type.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderIdentity {
    /// Execution provider kind.
    pub kind: ProviderKind,
    /// Opaque device identity, for example `"0"`.
    pub device: Option<String>,
    /// Opaque execution-provider identity, for example `"openvino"`.
    pub ep: Option<String>,
}

impl Default for ProviderIdentity {
    fn default() -> Self {
        Self {
            kind: ProviderKind::Cpu,
            device: None,
            ep: None,
        }
    }
}

impl ProviderIdentity {
    /// The CPU identity.
    #[must_use]
    pub fn cpu() -> Self {
        Self::default()
    }

    /// Whether this identity is a discrete GPU.
    #[must_use]
    pub fn is_discrete_gpu(&self) -> bool {
        matches!(self.kind, ProviderKind::WebGpu)
    }
}

/// Governor state as of the last transition (SPEC-0007 §4.3).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct GovernorStatus {
    /// Current mode.
    pub mode: GovernorMode,
    /// Why the mode last changed.
    pub reason: ModeChangeReason,
    /// Power source observed.
    pub power: PowerSource,
    /// Provider chosen for indexing.
    pub indexing_provider: ProviderIdentity,
    /// Configured ceilings.
    pub ceilings: GovernorCeilings,
    /// Whether indexing may select a discrete GPU.
    pub allow_discrete_gpu: bool,
}

impl Default for GovernorStatus {
    fn default() -> Self {
        Self {
            mode: GovernorMode::Default,
            reason: ModeChangeReason::Restart,
            power: PowerSource::Unknown,
            indexing_provider: ProviderIdentity::cpu(),
            ceilings: GovernorCeilings::default(),
            allow_discrete_gpu: false,
        }
    }
}

impl GovernorStatus {
    /// The constraint set the lanes and `seeky-infer` receive (SPEC-0007 §4.3).
    ///
    /// `full_speed` lifts the batch bounds and allows a discrete GPU; `paused`
    /// keeps the `default` bounds because no lane runs.
    #[must_use]
    pub fn hint(&self) -> GovernorHint {
        match self.mode {
            GovernorMode::FullSpeed => GovernorHint {
                indexing_threads: GovernorHint::default()
                    .indexing_threads
                    .saturating_mul(2)
                    .max(1),
                indexing_max_batch_size: GovernorHint::default().indexing_max_batch_size * 4,
                indexing_max_batch_tokens: GovernorHint::default().indexing_max_batch_tokens * 2,
                allow_discrete_gpu: true,
            },
            GovernorMode::Default | GovernorMode::Paused => GovernorHint {
                allow_discrete_gpu: self.allow_discrete_gpu,
                ..GovernorHint::default()
            },
        }
    }
}

/// Why a lane is not starting work (SPEC-0007 §4.4).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    /// The user paused indexing.
    UserPaused,
    /// The battery policy pauses the semantic lane.
    BatteryPolicy,
    /// The memory ceiling is exceeded.
    MemoryPressure,
    /// The volume is full.
    DiskFull,
    /// The writer reports paused writes.
    WritesPaused,
    /// No model is provisioned for the generation.
    ModelUnavailable,
    /// The provider layer reports no usable session.
    ProviderUnavailable,
    /// The generation is not ready to be filled.
    GenerationNotReady,
    /// The store's pages are being checked after an unclean stop
    /// (SPEC-0007-R64).
    Verifying,
}

/// What a lane's in-flight job is doing now (SPEC-0007-R49).
///
/// Path-free and text-free: counts only. `Embedding` counts the passages of the
/// current window; `Ocr` counts the pages of the current file. A lane that has
/// nothing to report omits the field.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum LaneActivity {
    /// Extracting or chunking the current file.
    Extracting,
    /// Embedding the current window of a file's passages.
    Embedding {
        /// Passages finished in this file.
        done: u32,
        /// Candidate passages in this file.
        total: u32,
    },
    /// Transcribing one page of the current file.
    Ocr {
        /// Page being transcribed.
        page: u32,
        /// Candidate pages in this file.
        total_pages: u32,
    },
}

/// The class of the processor that runs a lane's work (SPEC-0007-R76).
///
/// A class only: it names no provider, model, or device.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Processor {
    /// The central processor.
    Cpu,
    /// A graphics processor.
    Gpu,
}

/// One lane's status (SPEC-0007 §4.4).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneStatus {
    /// Which lane.
    pub lane: Lane,
    /// Jobs waiting.
    pub pending: u64,
    /// Jobs a worker is processing now.
    pub in_flight: u64,
    /// Jobs that ended `failed`.
    pub failed: u64,
    /// Jobs that left the queue per wall-clock second over a recent window,
    /// in the same unit as `pending`; `0` when the lane is idle or paused.
    pub throughput_per_s: f32,
    /// Seconds until the jobs ready now drain at the measured rate, rounded
    /// up. `None` unless the rate is steady and the backlog is final
    /// (SPEC-0007-R44): never a guess.
    pub eta_s: Option<u32>,
    /// Why the lane is not starting work, if it is not.
    pub paused: Option<PauseReason>,
    /// What the in-flight job is doing, when the engine reports it (R49).
    /// Older payloads omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<LaneActivity>,
    /// Where that work runs, when the engine knows it (R76). Older payloads
    /// omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processor: Option<Processor>,
}

impl LaneStatus {
    /// Idle status of one lane.
    #[must_use]
    pub fn idle(lane: Lane) -> Self {
        Self {
            lane,
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0.0,
            eta_s: None,
            paused: None,
            activity: None,
            processor: None,
        }
    }
}

/// Files whose extraction or OCR coverage stopped for one typed reason
/// (ADR-0058 decision 9). A file counts once, under its strongest reason.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartialReasonCount {
    /// Why the pass stopped.
    pub reason: PartialReason,
    /// Files with that reason.
    pub files: u64,
}

/// Files that produced no indexable content, grouped by the fast lane's typed
/// job result (SPEC-0008-R26, R29). A file counts once, under its own reason.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkippedReasonCount {
    /// Typed job result that stopped the file.
    pub reason: JobErrorKind,
    /// Files with that reason.
    pub files: u64,
}

/// Coverage of one channel in one generation (SPEC-0007 §4.4, R17).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelCoverage {
    /// Embedding channel.
    pub channel: ChannelId,
    /// Generation the coverage belongs to; coverage is always per generation.
    pub generation: GenerationId,
    /// Whether this generation answers queries.
    pub active: bool,
    /// The store has not counted every file yet. Every count is zero then, and
    /// says nothing (SPEC-0006-R65).
    #[serde(default)]
    pub counting: bool,
    /// Files with at least one passage.
    pub files_total: u64,
    /// Files whose every passage has a committed vector.
    pub files_complete: u64,
    /// Files with some but not all vectors.
    pub files_partial: u64,
    /// Files with an incomplete extraction or OCR coverage row (ADR-0058).
    pub files_truncated: u64,
    /// Per-reason breakdown of `files_truncated` (ADR-0058 decision 9).
    #[serde(default)]
    pub truncated_reasons: Vec<PartialReasonCount>,
    /// Files with no indexable content, grouped by the fast lane's typed job
    /// result (SPEC-0008-R26, R29). These files have a filename entry only.
    #[serde(default)]
    pub files_skipped: u64,
    /// Per-reason breakdown of `files_skipped`.
    #[serde(default)]
    pub skipped_reasons: Vec<SkippedReasonCount>,
    /// Passages in the generation's chunking that have a vector or still owe
    /// one: not those that a finished source file leaves out on purpose.
    pub passages_total: u64,
    /// Passages with a committed vector.
    pub passages_embedded: u64,
}

/// Embedding-cache counters (SPEC-0007-R26).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CacheCounters {
    /// Lookups served from the cache.
    pub hits: u64,
    /// Lookups that needed inference.
    pub misses: u64,
    /// Passages skipped by reuse on rename or copy.
    pub passages_reused: u64,
}

/// Startup reconcile state (SPEC-0007 §4.4).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconcileState {
    /// Nothing to do.
    Idle,
    /// Walking the roots.
    Walking {
        /// Directories and files seen so far.
        scanned: u64,
    },
    /// Replaying a gated change journal.
    JournalReplay {
        /// Position the replay started from.
        since: i64,
    },
    /// The walk aborted for a root; entries are preserved.
    Failed {
        /// Why the walk failed.
        reason: JobErrorKind,
    },
}

/// Cheap status snapshot (SPEC-0007-R14).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndexStatus {
    /// Governor state.
    pub governor: GovernorStatus,
    /// One entry per lane, in [`Lane::ALL`] order.
    pub lanes: [LaneStatus; 3],
    /// Coverage per live generation, active first.
    pub coverage: Vec<ChannelCoverage>,
    /// Cache counters of this run.
    pub cache: CacheCounters,
    /// Reconcile state.
    pub reconcile: ReconcileState,
    /// Oldest pending enqueue instant, when any job waits.
    pub queued_since_ms: Option<i64>,
}

impl Default for IndexStatus {
    fn default() -> Self {
        Self {
            governor: GovernorStatus::default(),
            lanes: [
                LaneStatus::idle(Lane::Fast),
                LaneStatus::idle(Lane::Semantic),
                LaneStatus::idle(Lane::Visual),
            ],
            coverage: Vec::new(),
            cache: CacheCounters::default(),
            reconcile: ReconcileState::Idle,
            queued_since_ms: None,
        }
    }
}

impl IndexStatus {
    /// One lane's status.
    #[must_use]
    pub fn lane(&self, lane: Lane) -> &LaneStatus {
        // `lanes` is built in `Lane::ALL` order.
        &self.lanes[match lane {
            Lane::Fast => 0,
            Lane::Semantic => 1,
            Lane::Visual => 2,
        }]
    }
}

/// Activity reported to the v2 subscriber (SPEC-0007-R35).
///
/// Every variant carries identifiers, counts, durations, or typed reasons; none
/// carries a path, a file name, or content (SPEC-0007-R39).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexerEvent {
    /// The governor changed mode.
    ModeChanged {
        /// New state.
        status: GovernorStatus,
        /// Why it changed.
        reason: ModeChangeReason,
    },
    /// One lane's progress over its current scope.
    Progress {
        /// Which lane.
        lane: Lane,
        /// Files finished.
        done: u64,
        /// Files in the scope, when known.
        total: u64,
    },
    /// One job reached a terminal outcome.
    JobFinished {
        /// Which lane.
        lane: Lane,
        /// The outcome.
        outcome: JobOutcome,
        /// The OCR detail, when this job ran an OCR step (SPEC-0009-R28).
        ///
        /// `None` for every job that ran no OCR step, the fast lane and the
        /// visual lane included, and `JobOutcome` itself is unchanged: OCR has
        /// no event stream of its own, and no payload carries text, a name, or
        /// a path (SPEC-0007 v0.5 A-3).
        ocr: Option<crate::ocr::OcrJobSummary>,
    },
    /// A lane stopped starting work.
    LanePaused {
        /// Which lane.
        lane: Lane,
        /// Why.
        reason: PauseReason,
    },
    /// A lane resumed.
    LaneResumed {
        /// Which lane.
        lane: Lane,
    },
    /// A lane's backlog drained.
    BacklogDrained {
        /// Which lane.
        lane: Lane,
    },
    /// A reconcile walk finished.
    ReconcileFinished {
        /// Files and directories seen.
        scanned: u64,
        /// Jobs enqueued.
        enqueued: u64,
        /// Walk duration.
        duration_ms: u64,
    },
}

/// Receives [`IndexerEvent`] values (SPEC-0007 §4.5).
pub type IndexerEventReceiver = std::sync::mpsc::Receiver<IndexerEvent>;

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0002 §9.5.5, H1 finding F-2: only a safe root-relative form may be
    // joined to a root.
    #[test]
    fn rel_path_rejects_every_root_escape_form() {
        for safe in [
            "notes/renewal.txt",
            "data/2026/report 01.md",
            "relatório/çedilha.txt",
        ] {
            assert!(RelPath::from(safe).is_safe_root_relative(), "{safe}");
        }
        for unsafe_path in [
            "",
            "../outside.txt",
            "notes/../../outside.txt",
            "./notes.txt",
            "notes//empty.txt",
            "/absolute.txt",
            "C:/Users/me/notes.txt",
            r"..\outside.txt",
            r"\\server\share\doc.txt",
            "//server/share/doc.txt",
        ] {
            assert!(
                !RelPath::from(unsafe_path).is_safe_root_relative(),
                "{unsafe_path}"
            );
        }
    }

    // SPEC-0007-R8: the reason set is closed and typed.
    #[test]
    fn mode_change_reasons_are_exhaustive() {
        assert_eq!(ModeChangeReason::ALL.len(), 4);
        let mut labels: Vec<&str> = ModeChangeReason::ALL
            .iter()
            .map(|reason| reason.as_str())
            .collect();
        labels.sort_unstable();
        assert_eq!(labels, ["backlog_drained", "power_lost", "restart", "user"]);
    }

    // SPEC-0007-R1: exactly three modes.
    #[test]
    fn governor_has_exactly_three_modes() {
        let mut labels: Vec<&str> = GovernorMode::ALL.iter().map(|mode| mode.as_str()).collect();
        labels.sort_unstable();
        assert_eq!(labels, ["default", "full_speed", "paused"]);
    }

    // SPEC-0007-R36: every failure class is typed and round-trips through the
    // store representation without free text.
    #[test]
    fn job_error_kinds_round_trip_and_carry_no_text() {
        assert_eq!(JobErrorKind::ALL.len(), 17);
        for kind in JobErrorKind::ALL {
            assert_eq!(JobErrorKind::parse(kind.as_str()), Some(kind));
            assert!(
                !kind.as_str().contains(['/', '\\', ' ']),
                "a failure class is a token, not a message"
            );
        }
        assert!(JobErrorKind::Busy.is_transient());
        assert!(!JobErrorKind::Encrypted.is_transient());
    }

    // SPEC-0007-R11: bands.
    #[test]
    fn priority_orders_user_open_recent_and_small_before_bulk() {
        let now = 1_000_000;
        assert_eq!(
            band_for_change(JobTrigger::UserOpened, now, None, None),
            BAND_USER_OPEN
        );
        assert_eq!(
            band_for_change(JobTrigger::UserReindex, now, None, None),
            BAND_USER_OPEN
        );
        // A watcher change to a small file is band 1.
        assert_eq!(
            band_for_change(JobTrigger::Watcher, now, Some(0), Some(1024)),
            BAND_RECENT
        );
        // A watcher change to a recent, large file is band 1.
        assert_eq!(
            band_for_change(
                JobTrigger::Watcher,
                now,
                Some(now - 1_000),
                Some(10 * 1024 * 1024)
            ),
            BAND_RECENT
        );
        // An old, large watcher change is band 2.
        assert_eq!(
            band_for_change(
                JobTrigger::Watcher,
                now,
                Some(now - RECENT_FILE_MS - 1),
                Some(10 * 1024 * 1024)
            ),
            BAND_WATCHER
        );
        assert_eq!(
            band_for_change(JobTrigger::Reconcile, now, None, None),
            BAND_RECONCILE
        );
        assert_eq!(
            band_for_change(JobTrigger::BulkScan, now, None, None),
            BAND_BULK
        );
        let bands = [
            BAND_USER_OPEN,
            BAND_RECENT,
            BAND_WATCHER,
            BAND_RECONCILE,
            BAND_BULK,
        ];
        assert!(
            bands.windows(2).all(|pair| pair[0] < pair[1]),
            "bands ascend from user work to the bulk scan: {bands:?}"
        );
    }

    // SPEC-0007-R11: aging lifts a waiting job one band per window, floored.
    #[test]
    fn aging_lifts_waiting_jobs_above_equal_bands() {
        let aging = 60_000;
        let enqueued = 1_000_000;
        // Two minutes waited: two bands.
        assert_eq!(
            aged_priority(
                BAND_BULK,
                JobTrigger::BulkScan,
                enqueued,
                enqueued + 2 * aging,
                aging
            ),
            BAND_BULK - 2
        );
        // A user job ages to band 0 and stops there.
        assert_eq!(
            aged_priority(
                BAND_RECENT,
                JobTrigger::UserOpened,
                enqueued,
                enqueued + 10 * aging,
                aging
            ),
            BAND_USER_OPEN
        );
        // A bulk job ages down to band 1 and no further.
        assert_eq!(
            aged_priority(
                BAND_BULK,
                JobTrigger::BulkScan,
                enqueued,
                enqueued + 100 * aging,
                aging
            ),
            BAND_RECENT
        );
        // A bulk job can never outrank a live user change (band 0).
        assert!(
            aged_priority(
                BAND_BULK,
                JobTrigger::BulkScan,
                enqueued,
                enqueued + 100 * aging,
                aging
            ) > BAND_USER_OPEN
        );
        // No aging window means no lift.
        assert_eq!(
            aged_priority(
                BAND_WATCHER,
                JobTrigger::Watcher,
                enqueued,
                enqueued + aging,
                0
            ),
            BAND_WATCHER
        );
    }

    // SPEC-0007-R11: the tie-break is (priority, enqueue time, id).
    #[test]
    fn scheduler_pop_order_is_deterministic() {
        fn job(id: i64, priority: i32, enqueued_at_ms: i64) -> IndexJob {
            IndexJob {
                id: JobId(id),
                root_id: "root".into(),
                rel_path: RelPath::from("a.txt"),
                lane: Lane::Fast,
                state: JobState::Pending,
                trigger: JobTrigger::Watcher,
                priority,
                generation: GenerationId(0),
                attempts: 0,
                not_before_ms: None,
                last_error: None,
                enqueued_at_ms,
            }
        }
        let mut jobs = [
            job(3, BAND_WATCHER, 20),
            job(1, BAND_WATCHER, 10),
            job(2, BAND_RECENT, 30),
            job(4, BAND_WATCHER, 10),
        ];
        let key = |job: &IndexJob| job.sort_key(0, 0);
        jobs.sort_by_key(key);
        assert_eq!(
            jobs.iter().map(|job| job.id.0).collect::<Vec<_>>(),
            vec![2, 1, 4, 3]
        );
        // Sorting the same set in another input order yields the same pop order.
        let mut again = [job(4, BAND_WATCHER, 10), job(2, BAND_RECENT, 30)];
        again.sort_by_key(key);
        assert_eq!(
            again.iter().map(|job| job.id.0).collect::<Vec<_>>(),
            vec![2, 4]
        );
    }

    // SPEC-0007-R3/R4: full speed lifts the bounds; default keeps them.
    #[test]
    fn full_speed_hint_is_wider_than_default() {
        let default = GovernorStatus::default();
        let full = GovernorStatus {
            mode: GovernorMode::FullSpeed,
            allow_discrete_gpu: true,
            ..default.clone()
        };
        let paused = GovernorStatus {
            mode: GovernorMode::Paused,
            ..default.clone()
        };
        assert!(full.hint().indexing_max_batch_size > default.hint().indexing_max_batch_size);
        assert!(full.hint().indexing_threads >= default.hint().indexing_threads);
        assert!(full.hint().allow_discrete_gpu);
        assert_eq!(
            paused.hint().indexing_max_batch_size,
            default.hint().indexing_max_batch_size
        );
        assert!(!default.hint().allow_discrete_gpu);
    }

    // SPEC-0007-R14: the status indexes lanes without searching.
    #[test]
    fn lane_status_lookup_matches_lane_order() {
        let status = IndexStatus::default();
        for lane in Lane::ALL {
            assert_eq!(status.lane(lane).lane, lane);
        }
    }

    // SPEC-0007-R76: an older payload without the optional field still loads,
    // and a lane without it omits it entirely.
    #[test]
    fn lane_status_without_a_processor_omits_the_field() {
        let json = serde_json::to_string(&LaneStatus::idle(Lane::Semantic)).expect("serializes");
        assert!(!json.contains("processor"), "{json}");
        let parsed: LaneStatus = serde_json::from_str(&json).expect("old payload loads");
        assert_eq!(parsed.processor, None);

        let with_null = json.replacen('}', ",\"processor\":null}", 1);
        let parsed: LaneStatus = serde_json::from_str(&with_null).expect("a null loads");
        assert_eq!(parsed.processor, None);

        let working = LaneStatus {
            processor: Some(Processor::Gpu),
            ..LaneStatus::idle(Lane::Semantic)
        };
        let json = serde_json::to_string(&working).expect("serializes");
        assert!(json.contains("\"processor\":\"gpu\""), "{json}");
    }

    // SPEC-0007-R2: a discrete-GPU identity is the WebGPU provider.
    #[test]
    fn provider_identity_reports_discrete_gpu() {
        assert!(!ProviderIdentity::cpu().is_discrete_gpu());
        assert!(
            ProviderIdentity {
                kind: ProviderKind::WebGpu,
                device: Some("0".into()),
                ep: None,
            }
            .is_discrete_gpu()
        );
    }

    // SPEC-0007-R31: the memory ceiling defaults to the R3 budget.
    #[test]
    fn memory_ceiling_defaults_to_the_r3_budget() {
        assert_eq!(GovernorCeilings::R3_BUDGET_BYTES, 1_750_000_000);
        assert_eq!(
            GovernorCeilings::default().effective_memory_ceiling(),
            GovernorCeilings::R3_BUDGET_BYTES
        );
        assert_eq!(
            GovernorCeilings {
                memory_ceiling_bytes: 42,
                ..GovernorCeilings::default()
            }
            .effective_memory_ceiling(),
            42
        );
    }

    // SPEC-0007-R31, ADR-0071
    #[test]
    fn dynamic_memory_ceiling_scales_with_host_ram_and_respects_floor_and_cap() {
        let default = GovernorCeilings::default();
        // Unknown or < 7 GB stays at the 1.75 GB floor.
        assert_eq!(default.effective_memory_ceiling_for(0), 1_750_000_000);
        assert_eq!(
            default.effective_memory_ceiling_for(4_000_000_000),
            1_750_000_000
        );
        // 8 GB -> 2.0 GB, 16 GB -> 4.0 GB, 32 GB -> 8.0 GB, 64 GB -> 16.0 GB.
        assert_eq!(
            default.effective_memory_ceiling_for(8_000_000_000),
            2_000_000_000
        );
        assert_eq!(
            default.effective_memory_ceiling_for(16_000_000_000),
            4_000_000_000
        );
        assert_eq!(
            default.effective_memory_ceiling_for(32_000_000_000),
            8_000_000_000
        );
        assert_eq!(
            default.effective_memory_ceiling_for(64_000_000_000),
            16_000_000_000
        );
        // 128 GB caps at 16.0 GB.
        assert_eq!(
            default.effective_memory_ceiling_for(128_000_000_000),
            16_000_000_000
        );
        // Explicit override always wins regardless of host RAM.
        let explicit = GovernorCeilings {
            memory_ceiling_bytes: 999_000_000,
            ..GovernorCeilings::default()
        };
        assert_eq!(
            explicit.effective_memory_ceiling_for(64_000_000_000),
            999_000_000
        );
        // Host available reserve scales 10%, clamped to [512 MiB, 2 GiB].
        assert_eq!(
            GovernorCeilings::host_available_reserve_bytes(4 * 1024 * 1024 * 1024),
            512 * 1024 * 1024
        );
        assert_eq!(
            GovernorCeilings::host_available_reserve_bytes(16 * 1024 * 1024 * 1024),
            (16 * 1024 * 1024 * 1024) / 10
        );
        assert_eq!(
            GovernorCeilings::host_available_reserve_bytes(64 * 1024 * 1024 * 1024),
            2 * 1024 * 1024 * 1024
        );
    }

    // SPEC-0007-R9: only the per-generation lanes carry a generation.
    // SPEC-0007-R46: OCR backfill runs in its own band behind every text
    // band and, however long it waits, never ages past bulk text; it ties
    // only with a bulk job younger than one aging step.
    #[test]
    fn ocr_backfill_band_ranks_below_bulk_text_even_after_aging() {
        let aging = 60_000;
        let now = 10_000_000;
        assert_eq!(
            band_for_change(JobTrigger::OcrBackfill, now, None, None),
            BAND_OCR_BACKFILL
        );
        const { assert!(BAND_OCR_BACKFILL > BAND_BULK) };
        assert_eq!(JobTrigger::OcrBackfill.aging_floor(), BAND_BULK);
        for text in [
            JobTrigger::UserOpened,
            JobTrigger::UserReindex,
            JobTrigger::Watcher,
            JobTrigger::Reconcile,
            JobTrigger::BulkScan,
            JobTrigger::GenerationBuild,
            JobTrigger::CapabilityReady,
        ] {
            let band = band_for_change(text, now, None, None);
            assert!(
                band < BAND_OCR_BACKFILL,
                "{text:?} ranks before OCR backfill"
            );
        }
        for waited_steps in [0_i64, 1, 3, 100, 1_000_000] {
            let ocr = aged_priority(
                BAND_OCR_BACKFILL,
                JobTrigger::OcrBackfill,
                now - waited_steps * aging,
                now,
                aging,
            );
            assert!(ocr >= BAND_BULK, "OCR backfill never ages past bulk text");
            // A bulk text job that has waited one aging step outranks it.
            let bulk = aged_priority(BAND_BULK, JobTrigger::BulkScan, now - aging, now, aging);
            assert!(
                bulk < ocr,
                "waited {waited_steps}: bulk {bulk} vs OCR {ocr}"
            );
        }
        // A fresh bulk job ties an old OCR row at band 4 (SPEC-0007-R46 note).
        assert_eq!(
            aged_priority(BAND_BULK, JobTrigger::BulkScan, now, now, aging),
            aged_priority(
                BAND_OCR_BACKFILL,
                JobTrigger::OcrBackfill,
                now - 100 * aging,
                now,
                aging
            )
        );
    }

    // SPEC-0007-R46: the trigger is persisted by its string form.
    #[test]
    fn ocr_backfill_trigger_round_trips_through_its_string_form() {
        assert_eq!(JobTrigger::OcrBackfill.as_str(), "OcrBackfill");
        assert_eq!(
            JobTrigger::parse("OcrBackfill"),
            Some(JobTrigger::OcrBackfill)
        );
        assert_eq!(JobTrigger::parse("ocr_backfill"), None);
        let json = serde_json::to_string(&JobTrigger::OcrBackfill).expect("serialize");
        assert_eq!(
            serde_json::from_str::<JobTrigger>(&json).expect("deserialize"),
            JobTrigger::OcrBackfill
        );
    }

    // SPEC-0007-R62: the upgrade trigger is persisted by its string form,
    // starts in band 5 behind every text band, and never ages past bulk text.
    #[test]
    fn extractor_upgrade_trigger_round_trips_and_ranks_behind_text_work() {
        assert_eq!(JobTrigger::ExtractorUpgrade.as_str(), "ExtractorUpgrade");
        assert_eq!(
            JobTrigger::parse("ExtractorUpgrade"),
            Some(JobTrigger::ExtractorUpgrade)
        );
        let json = serde_json::to_string(&JobTrigger::ExtractorUpgrade).expect("serialize");
        assert_eq!(
            serde_json::from_str::<JobTrigger>(&json).expect("deserialize"),
            JobTrigger::ExtractorUpgrade
        );
        let now = 10_000_000;
        let aging = 60_000;
        assert_eq!(
            band_for_change(JobTrigger::ExtractorUpgrade, now, None, None),
            BAND_OCR_BACKFILL
        );
        assert_eq!(JobTrigger::ExtractorUpgrade.aging_floor(), BAND_BULK);
        for text in [
            JobTrigger::UserOpened,
            JobTrigger::UserReindex,
            JobTrigger::Watcher,
            JobTrigger::Reconcile,
            JobTrigger::BulkScan,
            JobTrigger::GenerationBuild,
            JobTrigger::CapabilityReady,
        ] {
            assert!(band_for_change(text, now, None, None) < BAND_OCR_BACKFILL);
        }
        for waited_steps in [0_i64, 1, 100, 1_000_000] {
            let upgrade = aged_priority(
                BAND_OCR_BACKFILL,
                JobTrigger::ExtractorUpgrade,
                now - waited_steps * aging,
                now,
                aging,
            );
            assert!(upgrade >= BAND_BULK, "never ages past bulk text");
        }
    }

    #[test]
    fn job_trigger_all_lists_every_trigger_once() {
        // The match fails to compile when a variant is added, as a reminder
        // to list it in `ALL`.
        let index = |trigger: JobTrigger| match trigger {
            JobTrigger::UserOpened => 0,
            JobTrigger::UserReindex => 1,
            JobTrigger::Watcher => 2,
            JobTrigger::Reconcile => 3,
            JobTrigger::BulkScan => 4,
            JobTrigger::GenerationBuild => 5,
            JobTrigger::CapabilityReady => 6,
            JobTrigger::OcrBackfill => 7,
            JobTrigger::ExtractorUpgrade => 8,
        };
        for (position, trigger) in JobTrigger::ALL.into_iter().enumerate() {
            assert_eq!(index(trigger), position);
        }
    }

    #[test]
    fn only_per_generation_lanes_carry_a_generation() {
        assert!(!Lane::Fast.is_per_generation());
        assert!(Lane::Semantic.is_per_generation());
        assert!(Lane::Visual.is_per_generation());
        for lane in Lane::ALL {
            assert_eq!(Lane::parse(lane.as_str()), Some(lane));
        }
        for trigger in JobTrigger::ALL {
            assert_eq!(JobTrigger::parse(trigger.as_str()), Some(trigger));
        }
        for state in [
            JobState::Pending,
            JobState::Done,
            JobState::Skipped,
            JobState::Failed,
        ] {
            assert_eq!(JobState::parse(state.as_str()), Some(state));
        }
        assert!(!JobState::Pending.is_terminal());
        assert!(JobState::Done.is_terminal());
    }
}
