//! The single store-writer actor (SPEC-0006 section 5.1, R7-R10, R15, R17).
//!
//! One OS thread owns the only write connection and every index writer. It
//! groups submitted commands into transactions bounded by
//! `store.writer.max_batch_units` and `store.writer.max_batch_ms`, applies each
//! command inside its own savepoint so a validation failure fails alone,
//! commits SQLite (with outbox rows) before touching any external instance,
//! and resolves every submission with the `ChangeSeq` at which it became
//! durable.

use crate::db::{self, EmbeddedUnit, FileRecord, PassageRecord, UnitKind};
use crate::error::sqlite_to_store_error;
use crate::generations;
use crate::high_df::Refresh;
use crate::lexical_merge::LexicalDeletes;
use crate::names::NameChanges;
use crate::root_removal;
use crate::status_rows::{self, Totals};
use crate::{
    CountingPace, FailPoint, Result, StorageEvent, StoreError, StoreInner, StoreMessage, jobs, ocr,
};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    ChangeSeq, ChannelId, Coverage, EntityKind, FileId, GenerationConflict, GenerationId,
    GenerationRecipe, GenerationState, IndexError, IndexKind, JobErrorKind, JobId, JobOutcome,
    Modality, NewJob, RootId, StoreComponent,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

/// Unicode NFC for stored display text (SPEC-0006-R45).
fn nfc(text: &str) -> String {
    text.nfc().collect()
}

/// One submitted write command (SPEC-0006 §4.5 as amended by SPEC-0007 §4.6).
#[derive(Clone, Debug)]
pub enum WriteCommand {
    /// The fast-lane commit: the file row with its passages for every live text
    /// chunking, its lexical and filename entries, and the job completions, in
    /// one transaction (SPEC-0007-R16). Replaces `UpsertFile`.
    CommitFile {
        /// The file row.
        file: FileRecord,
        /// The file's passages under the active chunking.
        passages: Vec<PassageRecord>,
        /// Jobs whose data this transaction completes.
        jobs_done: Vec<JobId>,
    },
    /// The fast-lane commit with the source coverage row (ADR-0058). The
    /// legacy `CommitFile` keeps its shape for callers that do not track
    /// coverage; this variant writes both rows in one transaction.
    CommitFileWithCoverage {
        /// The file row.
        file: FileRecord,
        /// The file's passages under the active chunking.
        passages: Vec<PassageRecord>,
        /// How much of the source this commit covers.
        coverage: Coverage,
        /// A job that must still be pending even though this commit leaves it unfinished.
        pending_job: Option<JobId>,
        /// Jobs whose data this transaction completes.
        jobs_done: Vec<JobId>,
    },
    /// Append one extraction range to an existing partial file (ADR-0058). The
    /// writer merges the stored content and passages with this range and then
    /// runs the normal atomic file commit, so lexical entries, hashes, and the
    /// coverage row stay consistent.
    CommitFileSegment {
        /// The file row.
        file: FileRecord,
        /// The range's passages, with offsets relative to the range text.
        passages: Vec<PassageRecord>,
        /// Coverage of this range; merged with the stored coverage.
        coverage: Coverage,
        /// A job that must still be pending even though this commit leaves it unfinished.
        pending_job: Option<JobId>,
        /// Jobs whose data this transaction completes.
        jobs_done: Vec<JobId>,
    },
    /// The semantic-lane commit: cache entries, vector entries, and the job
    /// completions, in one transaction (SPEC-0007-R22). Replaces `PutVectors`
    /// and `PutCache`.
    CommitEmbeddings {
        /// Target generation.
        generation: GenerationId,
        /// One unit per retrieval unit.
        entries: Vec<EmbeddedUnit>,
        /// Jobs whose data this transaction completes.
        jobs_done: Vec<JobId>,
    },
    /// Cache-only write for passages embedded ahead of their own job
    /// (SPEC-0007-R19 v0.6 cross-file windows): one `embedding_cache` row per
    /// `(input, vector)` in every text vector space of `generation`. It writes
    /// no vector entry and completes no job, so a file's coverage still comes
    /// only from its own `CommitEmbeddings` (R17, R22).
    CacheEmbeddings {
        /// Generation whose text spaces key the rows.
        generation: GenerationId,
        /// The exact embedding input and the vector the embedder returned.
        entries: Vec<(String, Vec<f32>)>,
    },
    /// Write one file's OCR result: the `source = 'ocr'` passages and the
    /// per-page and per-file provenance, in one transaction (SPEC-0009-R19,
    /// R20). Replaces the changed pages' prior OCR text and touches no other
    /// file, generation, channel, or instance row (R21).
    CommitOcr(crate::OcrCommit),
    /// Replace the dates of one recognized document and number its passages
    /// when it has no first one, if it is still as it was read
    /// (SPEC-0006-R56).
    RepairOcrDocContext(Box<crate::OcrDocContextRepair>),
    /// Every recognized document had its turn of that repair.
    MarkOcrDocContextRepaired,
    /// Mark candidate files for encoding repair (`lossy_replacements = 1` when
    /// currently `0`) and enqueue their fast-lane re-extraction jobs in one
    /// transaction (ADR-0087, SPEC-0006-R58).
    PrepareEncodingBackfill {
        /// Files to flag for re-extraction even when on-disk metadata is unchanged.
        file_ids: Vec<FileId>,
        /// Fast-lane jobs to enqueue.
        jobs: Vec<NewJob>,
    },
    /// Mark the one-time startup encoding backfill (`encoding_backfill_v1`) as
    /// completed in `store_meta` (ADR-0087, SPEC-0006-R58).
    MarkEncodingBackfillDone,
    /// Mark the one-time startup short-document backfill
    /// (`short_document_backfill_v1`) as completed in `store_meta`
    /// (ADR-0090, SPEC-0008-R35).
    MarkShortDocumentBackfillDone,
    /// One batch of the one-time repair of an older index: give at most
    /// `max_files` files their identity, and set the mark when none is left
    /// (SPEC-0006-R71). `file_identity_repair_needed` says whether more is left.
    RepairFileIdentities {
        /// Files that one transaction repairs at most.
        max_files: usize,
    },
    /// Delete one file and every derived unit.
    DeleteFile(FileId),
    /// Finish every job and delete every file row for one root-relative path in
    /// one transaction. A concurrent `CommitFile`/`CommitEmbeddings` for one of
    /// those jobs then sees a terminal job and refuses (`StaleJob`), so a
    /// removal can never be undone by an in-flight lane commit (SPEC-0007-R42).
    RemovePath {
        /// Owning root.
        root_id: RootId,
        /// Root-relative path with `/` separators.
        rel_path: String,
    },
    /// [`WriteCommand::RemovePath`] for several paths of one root in one
    /// transaction.
    RemovePaths {
        /// Owning root.
        root_id: RootId,
        /// Root-relative paths with `/` separators.
        rel_paths: Vec<String>,
    },
    /// Rename one file, keeping its identity.
    RenameFile {
        /// File to rename.
        id: FileId,
        /// New root-relative path with `/` separators.
        rel_path: String,
        /// New absolute path.
        path: String,
    },
    /// Move one file row to another root, keeping its `FileId`, passages,
    /// vectors, and OCR rows (SPEC-0007-R52 cross-root moves). A row already
    /// at the destination is deleted first; per-root coverage is computed on
    /// read from `files.root_id`, so both roots' counts follow at once.
    MoveFile {
        /// File to move.
        id: FileId,
        /// Destination root.
        root_id: RootId,
        /// New root-relative path with `/` separators.
        rel_path: String,
        /// New absolute path.
        path: String,
    },
    /// Move every file row under one folder to a new folder of the same root,
    /// keeping each `FileId` (SPEC-0007-R52). Rows already under the
    /// destination are deleted first. Matching is on path-segment boundaries,
    /// so renaming `foo` never touches `foo2`.
    RenamePrefix {
        /// Owning root.
        root_id: RootId,
        /// Root-relative folder before the rename, `/`-separated.
        from: String,
        /// Root-relative folder after the rename, `/`-separated.
        to: String,
    },
    /// Enqueue durable jobs, coalescing onto the `(root, path, lane,
    /// generation)` key (SPEC-0007-R9).
    EnqueueJobs(Vec<NewJob>),
    /// Record one job's terminal outcome (SPEC-0007-R10).
    FinishJob {
        /// Job to finish.
        id: JobId,
        /// What happened.
        outcome: JobOutcome,
    },
    /// Park a job for a transient failure with its attempt count and backoff
    /// instant persisted (SPEC-0007-R10).
    DeferJob {
        /// Job to defer.
        id: JobId,
        /// Attempts made so far.
        attempts: u32,
        /// Earliest instant the job is ready again.
        not_before_ms: i64,
        /// The transient failure class.
        reason: JobErrorKind,
    },
    /// End the wait of every job that was put off for `reason`, because the
    /// reason is gone (SPEC-0007-R70).
    ReleaseDeferredJobs {
        /// The reason that no longer holds.
        reason: JobErrorKind,
    },
    /// Delete every job row of one root (root-scoped, SPEC-0007 §4.6).
    PruneJobs {
        /// Root whose jobs are dropped.
        root_id: RootId,
    },
    /// Start a building generation for its recipe's channel.
    BeginGeneration(GenerationRecipe),
    /// Promote a building generation.
    Promote(GenerationId),
    /// Abandon a building generation.
    Abandon(GenerationId),
    /// Collect retired and abandoned generations.
    CollectGarbage,
    /// Write settings pairs.
    Settings(Vec<(String, String)>),
    /// Register a root (absolute path).
    AddRoot {
        /// Absolute path of the folder.
        path: String,
    },
    /// Record the canonical recipe table a root was swept against (ADR-0091,
    /// SPEC-0006-R59).
    RecordRootExtractRecipes {
        /// Root identifier.
        root_id: String,
        /// Canonical JSON `{name: [with_text, without_text]}` table
        /// (SPEC-0008-R38).
        recipes: String,
    },
    /// Unregister a root.
    RemoveRoot {
        /// Root identifier.
        id: String,
    },
    /// Enable or disable watching a root.
    SetRootWatching {
        /// Root identifier.
        id: String,
        /// Whether to watch.
        enabled: bool,
    },
    /// Replace the excluded subfolders of a root (ADR-0101, SPEC-0006-R70).
    SetRootExclusions {
        /// Root identifier.
        id: String,
        /// Paths below the root, with `/`; empty for none.
        subfolders: Vec<String>,
    },
    /// Replay outbox rows to every external instance (SPEC-0006-R17).
    ReplayOutbox,
    /// One bounded embedding-cache sweep batch (SPEC-0007-R51, ADR-0065):
    /// advance the one-time backfill, or settle at most `limit` orphan
    /// records orphaned at or before `older_than_secs` (Unix seconds),
    /// deleting each cache row nothing references.
    SweepCacheOrphans {
        /// Grace cut-off in Unix seconds: `now - grace`.
        older_than_secs: i64,
        /// Most orphan records (or backfilled cache rows) per batch.
        limit: u32,
    },
    /// Return up to `pages` freelist pages to the filesystem (SPEC-0007-R54).
    /// Issued by idle maintenance after a cache-orphan sweep or generation GC;
    /// `auto_vacuum = INCREMENTAL` is set when a v11 database is created.
    IncrementalVacuum {
        /// Maximum pages to release in this bounded step.
        pages: u32,
    },
    /// Note that a folder is to be removed, and hide it (ADR-0099,
    /// SPEC-0006-R69). An exit turns a `RemoveRoot` that it stops into this.
    RecordRootRemoval {
        /// Root to remove after the next open.
        id: RootId,
    },
    /// Delete files of folders whose removal an exit stopped: at least one file
    /// and about `max_passages` passages (SPEC-0006-R69). The last step deletes
    /// the root and its record. Does nothing when there is none.
    FinishRootRemovals {
        /// Passages after which the step ends.
        max_passages: usize,
    },
    /// Merge about `pages` pages of each live full-text index, so that deleted
    /// rows leave it (ADR-0098, SPEC-0006-R67). Changes no search result and
    /// does not advance `commit_seq`.
    MergeLexical {
        /// Index pages to merge in this bounded step.
        pages: u32,
    },
    /// Build the missing or stale high-DF sets on the writer connection
    /// (ADR-0095). Derived data only: changes no index row and does not
    /// advance `commit_seq`.
    WarmHighDf {
        /// A set of any other number of passages is stale, and not only one
        /// that is 20% away (SPEC-0002-R70).
        exact: bool,
    },
    /// Checkpoint and refresh the clean-shutdown stamp after an idle tick
    /// (ADR-0095). Writes only the `.clean-shutdown` sidecar; changes no
    /// database row and does not advance `commit_seq`.
    StampClean,
    /// Release unused SQLite page-cache memory on the writer connection via
    /// `PRAGMA shrink_memory` (ADR-0071, SPEC-0007-R50). Changes no data and
    /// does not advance `commit_seq`.
    ShrinkMemory,
    /// Rebuild every in-SQLite contentless FTS5 instance from the compressed
    /// passages (SPEC-0006-R23/R42). Used by recovery and tests.
    RebuildLexical,
    /// Rebuild every invalid external vector instance from SQLite and mark it
    /// ready again (SPEC-0006-R19). The engine calls this after a checksum or
    /// presence failure.
    RebuildInvalidExternal,
    /// Mark one live index instance invalid, so only its retriever is
    /// unavailable until it is rebuilt (SPEC-0006-R19).
    InvalidateInstance(i64),
    /// Replace the FTS5 table of one in-SQLite lexical instance with one built
    /// from the compressed passages, and mark the instance ready
    /// (SPEC-0006-R61).
    RebuildLexicalInstance(i64),
    /// Remove index rows whose unit no longer exists, after a deferred page
    /// check (SPEC-0006-R61).
    PruneDeadRows,
    /// Remove at most `max_entries` vector entries of data files, which an
    /// older version made (SPEC-0006-R81). [`crate::Store::data_vectors_left`]
    /// says whether some are left. While not every file has its status row, it
    /// makes rows instead.
    RemoveDataVectors {
        /// Entries after which the step ends.
        max_entries: usize,
    },
    /// Run the schema steps that waited for the page check (SPEC-0006-R63,
    /// R80), each in a transaction of its own. Changes no row of a file and
    /// does not advance `commit_seq`.
    UpgradeSchema,
}

impl WriteCommand {
    /// How many units this command contributes to a batch bound.
    fn units(&self) -> usize {
        match self {
            Self::CommitFile { passages, .. }
            | Self::CommitFileWithCoverage { passages, .. }
            | Self::CommitFileSegment { passages, .. } => 1 + passages.len(),
            Self::CommitEmbeddings { entries, .. } => 1 + entries.len(),
            Self::CacheEmbeddings { entries, .. } => 1 + entries.len(),
            Self::EnqueueJobs(jobs) => 1 + jobs.len(),
            Self::Settings(pairs) => 1 + pairs.len(),
            Self::RemovePaths { rel_paths, .. } => 1 + rel_paths.len(),
            // So that two of these never share a transaction.
            Self::RemoveDataVectors { max_entries } => *max_entries,
            _ => 1,
        }
    }
}

/// A submission that resolves once its command is durable.
pub struct Pending<T> {
    receiver: Receiver<std::result::Result<T, StoreError>>,
}

impl<T> Pending<T> {
    /// Wait for the writer to resolve this submission.
    ///
    /// # Errors
    ///
    /// Returns the command's typed failure, or `WriterClosed` when the writer
    /// thread is gone.
    pub fn wait(self) -> Result<T> {
        match self.receiver.recv() {
            Ok(result) => result,
            Err(_) => Err(StoreError::WriterClosed),
        }
    }

    /// Wait for at most `timeout`. `None` means that the submission is not
    /// resolved yet; the writer still runs it.
    pub(crate) fn wait_timeout(self, timeout: Duration) -> Option<Result<T>> {
        match self.receiver.recv_timeout(timeout) {
            Ok(result) => Some(result),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Err(StoreError::WriterClosed)),
        }
    }
}

/// The pause of a full disk (SPEC-0006-R15).
///
/// One number: odd while writes are paused, and larger after every
/// [`Self::resume`]. So a refusal can tell whether writes were resumed since its
/// transaction began: it then says nothing about the disk as it is now.
#[derive(Debug, Default)]
pub(crate) struct WritePause(AtomicU64);

impl WritePause {
    pub(crate) fn is_on(&self) -> bool {
        self.0.load(Ordering::SeqCst) % 2 == 1
    }

    /// What a transaction that begins now gives to [`Self::refused`]; `None`
    /// while writes are paused.
    fn begin(&self) -> Option<u64> {
        let now = self.0.load(Ordering::SeqCst);
        now.is_multiple_of(2).then_some(now)
    }

    /// The disk refused a transaction. Returns whether that paused the writes.
    fn refused(&self, begun: u64) -> bool {
        let paused = begun + 1;
        self.0
            .compare_exchange(begun, paused, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub(crate) fn resume(&self) {
        // The next even number.
        let next = |now: u64| (now | 1) + 1;
        self.0.update(Ordering::SeqCst, Ordering::SeqCst, next);
    }
}

/// Cheap cloneable handle that submits work to the writer actor.
#[derive(Clone)]
pub struct WriterHandle {
    pub(crate) sender: SyncSender<StoreMessage>,
    pub(crate) pause: Arc<WritePause>,
}

impl WriterHandle {
    /// Submit a command; blocks only when the bounded queue is full.
    ///
    /// # Errors
    ///
    /// `WritesPaused` after a full-disk failure until
    /// [`crate::Store::resume_writes`], `WriterClosed` when the thread is gone.
    pub fn submit(&self, command: WriteCommand) -> Result<Pending<ChangeSeq>> {
        if self.pause.is_on() {
            return Err(StoreError::WritesPaused);
        }
        let (reply, receiver) = std::sync::mpsc::channel();
        self.sender
            .send(StoreMessage::Command(Box::new(command), reply))
            .map_err(|_| StoreError::WriterClosed)?;
        Ok(Pending { receiver })
    }

    /// Submit a command that may be left out: `None` when the queue is full.
    ///
    /// # Errors
    ///
    /// As [`WriterHandle::submit`].
    pub(crate) fn try_submit(&self, command: WriteCommand) -> Result<Option<Pending<ChangeSeq>>> {
        if self.pause.is_on() {
            return Err(StoreError::WritesPaused);
        }
        let (reply, receiver) = std::sync::mpsc::channel();
        match self
            .sender
            .try_send(StoreMessage::Command(Box::new(command), reply))
        {
            Ok(()) => Ok(Some(Pending { receiver })),
            Err(TrySendError::Full(_)) => Ok(None),
            Err(TrySendError::Disconnected(_)) => Err(StoreError::WriterClosed),
        }
    }
}

/// One command in flight with its reply channel.
pub(crate) struct InFlight {
    command: WriteCommand,
    reply: Sender<std::result::Result<ChangeSeq, StoreError>>,
}

/// Per-command or per-batch exact deltas for `files`, `passages`, and per-instance `vector_entries` counts.
#[derive(Clone, Debug, Default)]
struct UnitDelta {
    files: i64,
    passages: i64,
    vectors: BTreeMap<i64, i64>,
    /// The deltas do not say everything; count again.
    recount: bool,
    queue_changed: bool,
    /// Files whose status row may have changed; applied with the command.
    status: status_rows::Changes,
    /// What the table of names has to read again (SPEC-0006-R77).
    names: NameChanges,
    /// Deleted full-text rows of the whole transaction, not only of this unit.
    lexical: LexicalDeletes,
}

impl UnitDelta {
    fn applied_to(&self, totals: Totals) -> Totals {
        Totals {
            files: totals.files + self.files,
            passages: totals.passages + self.passages,
            vectors: totals.vectors + self.vectors.values().sum::<i64>(),
        }
    }

    fn fold(&mut self, other: Self) {
        self.files += other.files;
        self.passages += other.passages;
        for (instance_id, delta) in other.vectors {
            *self.vectors.entry(instance_id).or_insert(0) += delta;
        }
        self.recount |= other.recount;
        self.queue_changed |= other.queue_changed;
        self.names.add(other.names);
        self.lexical = other.lexical;
    }
}

/// Writer-thread state.
pub(crate) struct WriterState {
    conn: Connection,
    commit_seq: u64,
    /// When the current transaction began (R15).
    begun: u64,
    /// One-shot full-volume fault injected by a test hook.
    fail_sqlite_full: bool,
    /// Exact totals, so that no commit scans a table. `None` while the store
    /// has none and no commit needed them.
    totals: Option<Totals>,
    /// Cached exact `COUNT(*) FROM vector_entries WHERE instance_id = ?` per
    /// instance id so `CommitEmbeddings` never rescans `vector_entries` on
    /// every commit.
    vector_counts: BTreeMap<i64, i64>,
    counting: Counting,
}

/// When the writer counts files that have no status row yet (SPEC-0006-R65).
struct Counting {
    pace: CountingPace,
    /// `None` once every file is counted.
    next: Option<NextStep>,
}

struct NextStep {
    /// From here on, a step runs when no command waits.
    when_idle: Instant,
    /// From here on, a step runs before the next command.
    at_latest: Instant,
}

/// How long the count waits while the pages are unchecked or writes paused.
const COUNTING_BLOCKED: Duration = Duration::from_secs(1);

impl Counting {
    fn new(pace: CountingPace) -> Self {
        let mut counting = Self { pace, next: None };
        counting.schedule(pace.pause);
        counting
    }

    fn schedule(&mut self, pause: Duration) {
        let now = Instant::now();
        self.next = Some(NextStep {
            when_idle: now + pause.max(self.pace.pause),
            at_latest: now + self.pace.at_least_every,
        });
    }

    fn overdue(&self) -> bool {
        self.next
            .as_ref()
            .is_some_and(|next| next.at_latest <= Instant::now())
    }
}

/// The next message, with counting steps while none waits. `None` when every
/// sender is gone.
fn next_message(
    inner: &StoreInner,
    receiver: &Receiver<StoreMessage>,
    state: &mut WriterState,
) -> Option<StoreMessage> {
    // At most one step, so that a command never waits for more than one.
    if state.counting.overdue() && !inner.exit.stopping() {
        count_step(inner, state);
    }
    loop {
        let Some(next) = &state.counting.next else {
            return receiver.recv().ok();
        };
        let wait = next.when_idle.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(wait) {
            Ok(message) => return Some(message),
            Err(RecvTimeoutError::Timeout) => count_step(inner, state),
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

fn count_step(inner: &StoreInner, state: &mut WriterState) {
    if inner.checks.pages_pending() || inner.pause.is_on() {
        state.counting.schedule(COUNTING_BLOCKED);
        return;
    }
    let started = Instant::now();
    let step = status_rows::step(&state.conn, state.counting.pace.budget());
    // Also when the step failed: the upgrade is the first thing it does.
    announce_page_versions(inner, &state.conn);
    match step {
        // Half of the time is left to whoever else wants the disk.
        Ok(true) => state.counting.schedule(started.elapsed()),
        Ok(false) => {
            state.counting.next = None;
            state.totals = Totals::stored(&state.conn).ok().flatten().or(state.totals);
        }
        // Trying again cannot help; the next open looks at every page.
        Err(error) if crate::checks::mark_if_damage(&inner.data_dir, &error) => {
            state.counting.next = None;
            tracing::error!(error = %error, "the count found a damaged database");
        }
        Err(error) => {
            tracing::warn!(
                target: "seeky::store",
                error = %error,
                "the files could not be counted; trying again later"
            );
            let again = Instant::now() + state.counting.pace.retry;
            state.counting.next = Some(NextStep {
                when_idle: again,
                at_latest: again,
            });
        }
    }
}

/// Tell the subscribers once that an upgrade after the open gave the store the
/// version of each page (SPEC-0006-R80).
fn announce_page_versions(inner: &StoreInner, conn: &Connection) {
    if !inner.page_versions.load(Ordering::SeqCst)
        && crate::schema::read_user_version(conn)
            .is_ok_and(|version| version >= crate::schema::PAGE_VERSIONS_SCHEMA)
    {
        inner.page_versions.store(true, Ordering::SeqCst);
        inner.emit(&StorageEvent::PageVersionsReady);
    }
}

/// Run the writer loop. Returns whether the store was shut down, and `false`
/// when every handle was dropped instead.
pub(crate) fn run_writer(
    inner: &Arc<StoreInner>,
    receiver: &Receiver<StoreMessage>,
    mut state: WriterState,
) -> bool {
    let mut deferred = VecDeque::new();
    let mut shutdown = false;
    // What a stopped batch left undone.
    let mut left = Vec::new();
    loop {
        if inner.exit.stopping() {
            finish_for_exit(inner, receiver, &mut state, left, deferred);
            shutdown = true;
            break;
        }
        let message = if let Some(message) = deferred.pop_front() {
            message
        } else if shutdown {
            match receiver.try_recv() {
                Ok(message) => message,
                Err(_) => break,
            }
        } else if let Some(message) = next_message(inner, receiver, &mut state) {
            message
        } else {
            break;
        };
        match message {
            StoreMessage::Shutdown => {
                shutdown = true;
                break;
            }
            StoreMessage::History { request, reply } => {
                run_history(inner, &state.conn, request, &reply);
            }
            StoreMessage::Command(command, reply) => {
                let first = InFlight {
                    command: *command,
                    reply,
                };
                let (batch, last) = next_batch(
                    receiver,
                    first,
                    inner.config.max_batch_units,
                    inner.config.max_batch_ms,
                    &system_clock,
                    &mut deferred,
                );
                shutdown |= last;
                inner.exit.allow_stop(true);
                left = process_batch(inner, &mut state, batch);
                inner.exit.allow_stop(false);
            }
        }
    }
    if shutdown || inner.history_deleted.load(Ordering::SeqCst) {
        checkpoint_on_shutdown(inner, &state.conn);
    }
    shutdown
}

/// Apply what an exit keeps of the stopped batch and of the queue, in the order
/// of submission, and refuse the rest (SPEC-0006-R68).
fn finish_for_exit(
    inner: &Arc<StoreInner>,
    receiver: &Receiver<StoreMessage>,
    state: &mut WriterState,
    left: Vec<InFlight>,
    deferred: VecDeque<StoreMessage>,
) {
    let mut batch = Vec::new();
    let keep = |flight: InFlight, batch: &mut Vec<InFlight>| {
        if let Some(command) = crate::exit::kept(flight.command) {
            batch.push(InFlight {
                command,
                reply: flight.reply,
            });
        } else {
            let _ = flight.reply.send(Err(StoreError::WriterClosed));
        }
    };
    for flight in left {
        keep(flight, &mut batch);
    }
    for message in deferred.into_iter().chain(receiver.try_iter()) {
        match message {
            StoreMessage::Command(command, reply) => keep(
                InFlight {
                    command: *command,
                    reply,
                },
                &mut batch,
            ),
            StoreMessage::History { request, reply } => {
                process_batch(inner, state, std::mem::take(&mut batch));
                run_history(inner, &state.conn, request, &reply);
            }
            StoreMessage::Shutdown => break,
        }
    }
    process_batch(inner, state, batch);
}

fn run_history(
    inner: &StoreInner,
    conn: &Connection,
    request: crate::history::HistoryRequest,
    reply: &Sender<Result<crate::history::HistoryEffect>>,
) {
    let result = crate::history::execute(conn, request, &|| inner.exit.stopping());
    if result.as_ref().is_ok_and(|effect| effect.deleted > 0) {
        inner.history_deleted.store(true, Ordering::SeqCst);
    }
    let _ = reply.send(result);
}

/// Truncate the WAL (PERF-6).
///
/// SQLite removes the WAL when the last connection closes, but only when it
/// can take the checkpoint at that moment; any connection that outlives the
/// writer (a reader still in a caller's hands, another process) leaves a
/// non-empty WAL behind, and the clean-shutdown stamp is then refused and the
/// next launch pays a full `quick_check`. Readers without an open transaction
/// do not block a `TRUNCATE` checkpoint, so the stamp is written reliably even
/// right after heavy indexing.
fn checkpoint_on_shutdown(inner: &StoreInner, conn: &Connection) {
    crate::history::checkpoint_truncate(conn, &|| inner.exit.stopping());
}

fn now_ms() -> i64 {
    i64::try_from(system_clock()).unwrap_or(i64::MAX)
}

fn system_clock() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Take the commands already queued until a unit or time bound is reached.
///
/// A lone submission must become durable immediately: a synchronous producer
/// (the indexing pipeline) waits for the reply before submitting the next
/// file, so blocking for the whole `max_batch_ms` window would add that delay
/// to every file. The window bounds the accumulation of a burst that is
/// already queued; it never waits for work that has not been submitted. The
/// clock is a parameter so the bound is tested without sleeping
/// (SPEC-0006-R8).
/// Generation transitions that must commit and publish in isolation so a
/// pipelined `CollectGarbage` can never drop a generation still held by
/// `inner.published` before `Promote` swaps it.
fn is_generation_barrier(cmd: &WriteCommand) -> bool {
    matches!(cmd, WriteCommand::Promote(_) | WriteCommand::CollectGarbage)
}

pub(crate) fn next_batch(
    receiver: &Receiver<StoreMessage>,
    first: InFlight,
    max_units: usize,
    max_ms: u64,
    clock: &dyn Fn() -> u64,
    deferred: &mut VecDeque<StoreMessage>,
) -> (Vec<InFlight>, bool) {
    if is_generation_barrier(&first.command) {
        return (vec![first], false);
    }
    let mut units = first.command.units();
    let mut batch = vec![first];
    let started = clock();
    let max_units = max_units.max(1);
    loop {
        if units >= max_units {
            break;
        }
        let elapsed = clock().saturating_sub(started);
        if elapsed >= max_ms {
            break;
        }
        match receiver.try_recv() {
            Ok(StoreMessage::Command(command, reply)) => {
                if is_generation_barrier(&command) {
                    deferred.push_back(StoreMessage::Command(command, reply));
                    break;
                }
                units = units.saturating_add(command.units());
                batch.push(InFlight {
                    command: *command,
                    reply,
                });
            }
            Ok(StoreMessage::Shutdown) => return (batch, true),
            Ok(message) => {
                // A history transaction is not part of an index batch.
                deferred.push_back(message);
                break;
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
    (batch, false)
}

/// Apply one batch, commit, resolve every submission, then apply externally.
///
/// Returns the commands that an exit left undone, in their order: all that had
/// not failed, because the transaction is rolled back. Only [`run_writer`]
/// allows that.
fn process_batch(
    inner: &Arc<StoreInner>,
    state: &mut WriterState,
    batch: Vec<InFlight>,
) -> Vec<InFlight> {
    if batch.is_empty() {
        return Vec::new();
    }
    // `PRAGMA incremental_vacuum` and `PRAGMA shrink_memory` run outside a
    // write transaction (SPEC-0007-R54, ADR-0071), and a merge step or a schema
    // step is one of its own (SPEC-0006-R67, R80). None changes data or advances
    // `commit_seq`.
    let (maintenance, batch): (Vec<_>, Vec<_>) = batch.into_iter().partition(|flight| {
        matches!(
            flight.command,
            WriteCommand::IncrementalVacuum { .. }
                | WriteCommand::MergeLexical { .. }
                | WriteCommand::ShrinkMemory
                | WriteCommand::WarmHighDf { .. }
                | WriteCommand::StampClean
                | WriteCommand::UpgradeSchema
        )
    });
    for flight in maintenance {
        if inner.exit.stopped() {
            let _ = flight.reply.send(Err(StoreError::WriterClosed));
            continue;
        }
        let outcome = match &flight.command {
            WriteCommand::IncrementalVacuum { pages } => {
                incremental_vacuum(&state.conn, *pages, inner)
            }
            WriteCommand::MergeLexical { pages } => {
                crate::lexical_merge::run_step(inner, &state.conn, *pages)
            }
            // The memo reads the lexical index and writes a row, so it waits for
            // the page check, which asks for it again (SPEC-0006-R61).
            WriteCommand::WarmHighDf { .. } if inner.checks.pages_pending() => Ok(()),
            WriteCommand::WarmHighDf { exact } => {
                let started = std::time::Instant::now();
                let refresh = if *exact {
                    Refresh::Changed
                } else {
                    Refresh::Grown
                };
                let result = inner.high_df.refresh_active(&state.conn, refresh);
                tracing::debug!(
                    target: "seeky::startup",
                    step = "store.high_df_warm",
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    ok = result.is_ok(),
                    "asynchronous high-DF warm finished"
                );
                result
            }
            // An upgrade never runs on unchecked pages (ADR-0117).
            WriteCommand::UpgradeSchema if inner.checks.pages_pending() => Ok(()),
            WriteCommand::UpgradeSchema => {
                let result = status_rows::prepare(&state.conn);
                announce_page_versions(inner, &state.conn);
                result
            }
            WriteCommand::StampClean if !inner.checks.settled() => {
                tracing::debug!(
                    target: "seeky::startup",
                    step = "store.clean_stamp",
                    stamped = false,
                    "clean stamp skipped: a store check is pending or failed"
                );
                Ok(())
            }
            WriteCommand::StampClean => {
                let db_path = inner.data_dir.join("seeky.db");
                if crate::clean_shutdown_verified(&inner.data_dir, &db_path) {
                    tracing::debug!(
                        target: "seeky::startup",
                        step = "store.clean_stamp",
                        stamped = false,
                        "clean stamp already valid"
                    );
                    Ok(())
                } else {
                    let busy = !crate::history::checkpoint_truncate_once(&state.conn);
                    if busy || crate::has_non_empty_wal(&db_path) {
                        crate::remove_clean_shutdown_stamp(&inner.data_dir);
                        tracing::debug!(
                            target: "seeky::startup",
                            step = "store.clean_stamp",
                            stamped = false,
                            busy,
                            "clean stamp skipped: the wal is not empty"
                        );
                    } else {
                        crate::write_clean_shutdown_stamp(&inner.data_dir, &db_path);
                        tracing::debug!(
                            target: "seeky::startup",
                            step = "store.clean_stamp",
                            stamped = true,
                            "clean stamp refreshed after an idle checkpoint"
                        );
                    }
                    Ok(())
                }
            }
            WriteCommand::ShrinkMemory => state
                .conn
                .execute_batch("PRAGMA shrink_memory;")
                .map_err(sqlite_to_store_error),
            _ => Ok(()),
        };
        let outcome = if outcome.is_err() && inner.exit.stopped() {
            Err(StoreError::WriterClosed)
        } else {
            outcome.map(|()| ChangeSeq(state.commit_seq))
        };
        let _ = flight.reply.send(outcome);
    }
    if batch.is_empty() || inner.exit.stopped() {
        return batch;
    }
    let span = tracing::info_span!(
        "store.write_batch",
        commands = batch.len(),
        commit_seq = state.commit_seq
    );
    let _entered = span.enter();
    let Some(begun) = inner.pause.begin() else {
        for flight in batch {
            let _ = flight.reply.send(Err(StoreError::WritesPaused));
        }
        return Vec::new();
    };
    state.begun = begun;

    if let Err(error) = state.conn.execute_batch("BEGIN IMMEDIATE") {
        let failure = sqlite_to_store_error(error);
        for flight in batch {
            let _ = flight.reply.send(Err(failure.clone()));
        }
        return Vec::new();
    }

    let mut touched: BTreeSet<i64> = BTreeSet::new();
    let mut touched_vectors: BTreeSet<i64> = BTreeSet::new();
    let mut outbox: Vec<(i64, UnitKind, i64, &'static str)> = Vec::new();
    let mut events: Vec<StorageEvent> = Vec::new();
    let mut batch_delta = UnitDelta::default();
    let mut resolved: Vec<(InFlight, Result<()>)> = Vec::with_capacity(batch.len());
    let lifecycle_changed = batch.iter().any(|flight| {
        matches!(
            &flight.command,
            WriteCommand::BeginGeneration(_)
                | WriteCommand::Promote(_)
                | WriteCommand::Abandon(_)
                | WriteCommand::CollectGarbage
        )
    });
    let lexical_rebuilt = batch.iter().any(|flight| {
        matches!(
            &flight.command,
            WriteCommand::RebuildLexical | WriteCommand::RebuildLexicalInstance(_)
        )
    });
    let garbage_collected = batch
        .iter()
        .any(|flight| matches!(&flight.command, WriteCommand::CollectGarbage));
    // A root removal or a collection frees pages wholesale; reclaim them as soon
    // as the transaction commits, only when the command actually succeeded
    // (SPEC-0007-R54).
    let mut vacuum_due = false;

    let mut batch = batch.into_iter();
    while let Some(flight) = batch.next() {
        if let Some(hook) = inner.hooks.before_command.as_ref() {
            hook();
        }
        // FTS5 writes what it holds when a savepoint begins, so this can fail
        // or be stopped like any write.
        let savepoint = state.conn.execute_batch("SAVEPOINT cmd");
        if inner.exit.stopped() {
            return undo_stopped_batch(
                inner,
                state,
                resolved,
                std::iter::once(flight).chain(batch),
            );
        }
        if let Err(error) = savepoint {
            if state.conn.is_autocommit() {
                // The transaction is gone; the next savepoint would begin and
                // commit one of its own.
                resolved.push((flight, Ok(())));
                resolved.extend(batch.map(|flight| (flight, Ok(()))));
                fail_batch(inner, state, resolved, &sqlite_to_store_error(error));
                return Vec::new();
            }
            resolved.push((
                flight,
                Err(StoreError::Corrupt {
                    component: StoreComponent::Database,
                }),
            ));
            continue;
        }
        // Accumulate side effects per command so a savepoint rollback never
        // leaks outbox entries, instance updates, or lifecycle events.
        let mut cmd_touched: BTreeSet<i64> = BTreeSet::new();
        let mut cmd_touched_vectors: BTreeSet<i64> = BTreeSet::new();
        let mut cmd_outbox: Vec<(i64, UnitKind, i64, &'static str)> = Vec::new();
        let mut cmd_events: Vec<StorageEvent> = Vec::new();
        // A failed command drops its copy, as its savepoint drops its rows.
        let mut cmd_delta = UnitDelta {
            lexical: batch_delta.lexical.clone(),
            ..UnitDelta::default()
        };
        let outcome = apply_one(
            &state.conn,
            inner,
            &flight.command,
            &mut cmd_touched,
            &mut cmd_touched_vectors,
            &mut cmd_outbox,
            &mut cmd_events,
            &mut cmd_delta,
        )
        .and_then(|()| status_rows::apply(&state.conn, &cmd_delta.status))
        // This fails when the transaction is gone, whatever the command said.
        .and_then(|()| {
            state
                .conn
                .execute_batch("RELEASE cmd")
                .map_err(sqlite_to_store_error)
        });
        match outcome {
            Ok(()) => {
                if matches!(
                    &flight.command,
                    WriteCommand::RemoveRoot { .. }
                        | WriteCommand::FinishRootRemovals { .. }
                        | WriteCommand::CollectGarbage
                ) {
                    vacuum_due = true;
                }
                touched.extend(cmd_touched);
                touched_vectors.extend(cmd_touched_vectors);
                outbox.extend(cmd_outbox);
                events.extend(cmd_events);
                batch_delta.fold(cmd_delta);
                resolved.push((flight, Ok(())));
            }
            Err(_) if inner.exit.stopped() => {
                let rest = std::iter::once(flight).chain(batch);
                return undo_stopped_batch(inner, state, resolved, rest);
            }
            Err(error) => {
                let _ = state.conn.execute_batch("ROLLBACK TO cmd; RELEASE cmd;");
                if state.conn.is_autocommit() {
                    // SQLite gave up the whole transaction, as it may after an
                    // I/O error: the commands before this one are gone, and one
                    // after it would commit without the totals.
                    resolved.push((flight, Ok(())));
                    resolved.extend(batch.map(|flight| (flight, Ok(()))));
                    fail_batch(inner, state, resolved, &error);
                    return Vec::new();
                }
                // Low-disk advisory events intentionally accompany an
                // `InsufficientDisk` refusal; lifecycle state transitions and
                // outbox/touched rows of a rolled-back savepoint are dropped.
                events.extend(
                    cmd_events
                        .into_iter()
                        .filter(|event| matches!(event, StorageEvent::LowDisk { .. })),
                );
                resolved.push((flight, Err(error)));
            }
        }
    }

    match commit_batch(
        inner,
        state,
        &touched,
        &touched_vectors,
        &outbox,
        &mut batch_delta,
    ) {
        Ok(new_seq) => {
            if inner.hooks.fail_point == Some(FailPoint::AfterSqliteCommit) {
                std::process::abort();
            }
            if lifecycle_changed && state.counting.next.is_none() {
                // A new generation has files to count.
                state.counting.schedule(Duration::ZERO);
            }
            if !inner.exit.stopping() {
                // ADR-0070 / SPEC-0006-R44: refresh the high-DF sets on the writer
                // connection before the new snapshots are published. A failed
                // refresh keeps the previous set (pruning stays conservative) and
                // never fails the commit.
                if let Err(error) = inner.high_df.refresh_touched(&state.conn, &touched_vectors) {
                    tracing::debug!(
                        target: "seeky::store",
                        error = %error,
                        "high-DF cache refresh after commit failed"
                    );
                }
                if lexical_rebuilt {
                    if let Err(error) = inner.high_df.refresh_active(&state.conn, Refresh::Forced) {
                        tracing::debug!(
                            target: "seeky::store",
                            error = %error,
                            "high-DF cache forced refresh after lexical rebuild failed"
                        );
                    }
                } else if lifecycle_changed
                    && let Err(error) = inner.high_df.refresh_active(&state.conn, Refresh::Grown)
                {
                    tracing::debug!(
                        target: "seeky::store",
                        error = %error,
                        "high-DF cache refresh after promotion failed"
                    );
                }
                if garbage_collected && let Err(error) = inner.high_df.retain_live(&state.conn) {
                    tracing::debug!(
                        target: "seeky::store",
                        error = %error,
                        "high-DF cache eviction after collection failed"
                    );
                }
            }
            // No read waits while the files of an index are written, unless
            // that may build one anew under the files that a search has open
            // (SPEC-0006-R83).
            let (has_rows, may_rebuild) = match inner.external.as_deref() {
                Some(applier) => {
                    generations::queued_instances(&state.conn).map_or((true, true), |queued| {
                        let held = queued.iter().all(|&instance| applier.holds_open(instance));
                        (!queued.is_empty(), !held)
                    })
                }
                None => (false, false),
            };
            if !may_rebuild {
                publish_commit(inner, state);
                inner.announce_commit(crate::CommitStep::Visible);
                inner.exit.allow_stop(true);
            }
            if !inner.exit.stopping() {
                apply_external(inner, state);
            }
            // Publish before resolving: after a submission resolves, every new
            // read snapshot must observe the write (SPEC-0006-R8).
            if may_rebuild || has_rows {
                publish_commit(inner, state);
            }
            if may_rebuild {
                inner.announce_commit(crate::CommitStep::Visible);
            }
            inner.exit.allow_stop(false);
            // A lifecycle event is only true once its transaction committed.
            for event in events {
                inner.emit(&event);
            }
            for (flight, outcome) in resolved {
                let _ = flight.reply.send(outcome.map(|()| new_seq));
            }
            if vacuum_due && !inner.exit.stopping() {
                inner.exit.allow_stop(true);
                // Outside the committed transaction: the pages a removal or a
                // collection released go now instead of waiting for the next
                // idle tick (SPEC-0007-R54). Bounded, so a large removal never
                // blocks the writer thread.
                if let Err(error) = {
                    let pages = inner
                        .hooks
                        .vacuum_after_delete_pages
                        .unwrap_or(VACUUM_AFTER_DELETE_PAGES);
                    incremental_vacuum(&state.conn, pages, inner)
                } {
                    tracing::debug!(
                        target: "seeky::store",
                        error = %error,
                        "post-removal vacuum failed"
                    );
                }
            }
        }
        Err(_) if inner.exit.stopped() => {
            return undo_stopped_batch(inner, state, resolved, std::iter::empty());
        }
        Err(error) => {
            let _ = state.conn.execute_batch("ROLLBACK");
            fail_batch(inner, state, resolved, &error);
        }
    }
    Vec::new()
}

/// Roll back a batch that an exit stopped. Commands that had failed get their
/// error; the others are left to do.
fn undo_stopped_batch(
    inner: &StoreInner,
    state: &WriterState,
    resolved: Vec<(InFlight, Result<()>)>,
    rest: impl Iterator<Item = InFlight>,
) -> Vec<InFlight> {
    inner.exit.allow_stop(false);
    // SQLite may have rolled back already.
    let _ = state.conn.execute_batch("ROLLBACK");
    let mut left = Vec::new();
    for (flight, outcome) in resolved {
        match outcome {
            Ok(()) => left.push(flight),
            Err(error) => {
                let _ = flight.reply.send(Err(error));
            }
        }
    }
    left.extend(rest);
    left
}

/// Answer every command of a batch that left nothing behind.
fn fail_batch(
    inner: &Arc<StoreInner>,
    state: &mut WriterState,
    batch: Vec<(InFlight, Result<()>)>,
    error: &StoreError,
) {
    if matches!(error, StoreError::DiskFull) && inner.pause.refused(state.begun) {
        inner.emit(&StorageEvent::DiskFull);
    }
    for (flight, _) in batch {
        let _ = flight.reply.send(Err(error.clone()));
    }
}

#[allow(clippy::too_many_arguments)]
fn commit_batch(
    inner: &Arc<StoreInner>,
    state: &mut WriterState,
    touched: &BTreeSet<i64>,
    touched_vectors: &BTreeSet<i64>,
    outbox: &[(i64, UnitKind, i64, &'static str)],
    delta: &mut UnitDelta,
) -> Result<ChangeSeq> {
    let new_seq = ChangeSeq(state.commit_seq.saturating_add(1));
    if state.fail_sqlite_full {
        state.fail_sqlite_full = false;
        return Err(StoreError::DiskFull);
    }
    if inner.hooks.fail_point == Some(FailPoint::BeforeCommit) {
        std::process::abort();
    }
    if let Some(hook) = inner.hooks.before_commit.as_ref() {
        // Parks the writer inside its transaction (SPEC-0006-R9 test).
        hook();
    }
    if let Some(sql) = inner.hooks.before_commit_sql.as_ref().and_then(|sql| sql()) {
        state
            .conn
            .execute_batch(&sql)
            .map_err(sqlite_to_store_error)?;
    }
    let units_changed = !touched.is_empty() || !touched_vectors.is_empty();
    let totals = match state.totals {
        Some(totals) if !delta.recount => Some(delta.applied_to(totals)),
        None if !delta.recount && !units_changed => None,
        _ => Some(Totals::count(&state.conn)?),
    };
    if let Some(totals) = totals {
        totals.store(&state.conn)?;
    }
    let mut vector_counts = BTreeMap::new();
    if units_changed && let Some(totals) = totals {
        for &instance_id in touched_vectors {
            let count = if !delta.recount
                && let Some(&cached) = state.vector_counts.get(&instance_id)
            {
                (cached + delta.vectors.get(&instance_id).copied().unwrap_or(0)).max(0)
            } else {
                let mut stmt = state
                    .conn
                    .prepare_cached("SELECT COUNT(*) FROM vector_entries WHERE instance_id = ?1")
                    .map_err(sqlite_to_store_error)?;
                stmt.query_row(params![instance_id], |row| row.get::<_, i64>(0))
                    .map_err(sqlite_to_store_error)?
            };
            vector_counts.insert(instance_id, count);
        }
        db::apply_units(
            &state.conn,
            touched,
            touched_vectors,
            totals.files,
            totals.passages,
            &vector_counts,
        )?;
    }
    let previous_seq = state.commit_seq;
    crate::schema::write_commit_seq(&state.conn, new_seq.0)?;
    for (instance_id, unit_kind, unit_id, op) in outbox {
        state
            .conn
            .execute(
                "INSERT OR REPLACE INTO index_outbox(seq, instance_id, unit_kind, unit_id, op)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    i64::try_from(new_seq.0).unwrap_or(i64::MAX),
                    instance_id,
                    unit_kind.as_str(),
                    unit_id,
                    op
                ],
            )
            .map_err(sqlite_to_store_error)?;
    }
    // In-SQLite instances are durable with this commit; external ones advance
    // only after their own apply (SPEC-0006-R17).
    {
        let mut update_applied = state
            .conn
            .prepare_cached(
                "UPDATE index_instances SET applied_through = ?1 WHERE location = 'sqlite'",
            )
            .map_err(sqlite_to_store_error)?;
        update_applied
            .execute(params![i64::try_from(new_seq.0).unwrap_or(i64::MAX)])
            .map_err(sqlite_to_store_error)?;
        drop(update_applied);
        // A new external component created in this transaction has no outbox
        // work yet; record it as caught up so an empty first generation can be
        // promoted at once (SPEC-0006 §5.3). An instance with queued work stays
        // at the previous sequence until its own apply succeeds.
        state
            .conn
            .execute(
                "UPDATE index_instances SET applied_through = ?1
                 WHERE location != 'sqlite' AND applied_through = ?2
                   AND NOT EXISTS (
                     SELECT 1 FROM index_outbox o WHERE o.instance_id = index_instances.id)",
                params![
                    i64::try_from(new_seq.0).unwrap_or(i64::MAX),
                    i64::try_from(previous_seq).unwrap_or(i64::MAX)
                ],
            )
            .map_err(sqlite_to_store_error)?;
    }
    delta.lexical.before_commit(&state.conn)?;
    if inner.exit.stopped() {
        return Err(StoreError::WriterClosed);
    }
    inner.announce_commit(crate::CommitStep::Committing);
    // Before a reader can see the commit. When it fails, the files are read
    // once more than needed.
    inner.folded_filenames.note(new_seq.0, &delta.names);
    if let Err(error) = state.conn.execute_batch("COMMIT") {
        return Err(sqlite_to_store_error(error));
    }
    if delta.lexical.any() {
        inner.lexical_merge_due.store(true, Ordering::SeqCst);
    }
    state.commit_seq = new_seq.0;
    state.totals = totals;
    if delta.recount {
        state.vector_counts.clear();
    }
    for (instance_id, count) in vector_counts {
        state.vector_counts.insert(instance_id, count);
    }
    if delta.queue_changed {
        inner.job_queue_seq.fetch_add(1, Ordering::Release);
    }
    inner.commit_seq.store(new_seq.0, Ordering::SeqCst);
    Ok(new_seq)
}

/// Tell new readers of the last commit. What is committed has to be told, also
/// at an exit.
fn publish_commit(inner: &StoreInner, state: &WriterState) {
    inner.exit.allow_stop(false);
    crate::publish(inner, &state.conn, state.commit_seq);
}

fn apply_external(inner: &Arc<StoreInner>, state: &mut WriterState) {
    let Some(applier) = inner.external.as_ref() else {
        return;
    };
    // The outbox keeps the work until the pages are checked (SPEC-0006-R61).
    if inner.checks.pages_pending() {
        return;
    }
    let begun = inner.pause.begin();
    if let Err(error) =
        generations::apply_outbox(&state.conn, &inner.index_dir, applier.as_ref(), &|| {
            inner.exit.stopping()
        })
        && matches!(error, StoreError::DiskFull)
        && begun.is_some_and(|begun| inner.pause.refused(begun))
    {
        inner.emit(&seeky_core::StorageEvent::DiskFull);
    }
    // Otherwise the outbox keeps the work; the next open replays it (R17).
}

/// Apply one command inside its savepoint.
#[allow(clippy::too_many_arguments)]
fn apply_one(
    conn: &Connection,
    inner: &StoreInner,
    command: &WriteCommand,
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    events: &mut Vec<StorageEvent>,
    delta: &mut UnitDelta,
) -> Result<()> {
    match command {
        WriteCommand::CommitFile {
            file,
            passages,
            jobs_done,
        } => commit_file(
            conn,
            file,
            passages,
            None,
            TextOf::Document,
            jobs_done,
            touched,
            touched_vectors,
            outbox,
            delta,
        ),
        WriteCommand::CommitFileWithCoverage {
            file,
            passages,
            coverage,
            pending_job,
            jobs_done,
        } => {
            require_pending_jobs(conn, pending_job.as_slice())?;
            commit_file(
                conn,
                file,
                passages,
                Some(coverage),
                TextOf::Document,
                jobs_done,
                touched,
                touched_vectors,
                outbox,
                delta,
            )
        }
        WriteCommand::CommitFileSegment {
            file,
            passages,
            coverage,
            pending_job,
            jobs_done,
        } => {
            require_pending_jobs(conn, pending_job.as_slice())?;
            commit_file_segment(
                conn,
                file,
                passages,
                coverage,
                jobs_done,
                touched,
                touched_vectors,
                outbox,
                delta,
            )
        }
        WriteCommand::CommitOcr(commit) => {
            let live = live_instances(conn)?;
            let lexical: Vec<i64> = live
                .iter()
                .filter(|instance| {
                    instance.kind == IndexKind::Lexical && instance.location == "sqlite"
                })
                .map(|instance| instance.id)
                .collect();
            delta.status.recount(commit.file_id);
            // The first passage and the identity may change.
            delta.names.files.insert(commit.file_id);
            delta.passages += crate::ocr::commit(
                conn,
                commit,
                &lexical,
                &live,
                touched_vectors,
                outbox,
                &mut delta.vectors,
                &mut delta.lexical,
            )?;
            Ok(())
        }
        WriteCommand::RepairOcrDocContext(repair) => {
            let live = live_instances(conn)?;
            let lexical: Vec<i64> = live
                .iter()
                .filter(|instance| {
                    instance.kind == IndexKind::Lexical && instance.location == "sqlite"
                })
                .map(|instance| instance.id)
                .collect();
            delta.status.recount(repair.file_id());
            delta.names.files.insert(repair.file_id());
            let job = crate::ocr::repair_doc_context(
                conn,
                repair,
                &lexical,
                &live,
                touched_vectors,
                outbox,
                &mut delta.vectors,
                &mut delta.lexical,
            )?;
            match job {
                Some(job) => enqueue_jobs(conn, &[job], delta),
                None => Ok(()),
            }
        }
        // Like the memo, it waits for the page check (SPEC-0007-R64).
        WriteCommand::RepairFileIdentities { .. } if inner.checks.pages_pending() => Ok(()),
        WriteCommand::RepairFileIdentities { max_files } => db::repair_file_identities(
            conn,
            active_text_chunking(conn)?,
            inner.config.one_reading,
            *max_files,
            &mut delta.names.files,
        ),
        WriteCommand::MarkOcrDocContextRepaired => crate::ocr::mark_doc_context_repaired(conn),
        WriteCommand::PrepareEncodingBackfill { file_ids, jobs } => {
            db::mark_files_need_encoding_repair(conn, file_ids)?;
            enqueue_jobs(conn, jobs, delta)
        }
        WriteCommand::MarkEncodingBackfillDone => db::mark_encoding_backfill_done(conn),
        WriteCommand::MarkShortDocumentBackfillDone => db::mark_short_document_backfill_done(conn),
        WriteCommand::RecordRootExtractRecipes { root_id, recipes } => {
            db::record_root_extract_recipes(conn, root_id, recipes)
        }
        WriteCommand::DeleteFile(id) => {
            delete_file(conn, id.0, touched, touched_vectors, outbox, delta)
        }
        WriteCommand::RemovePath { root_id, rel_path } => {
            delta.queue_changed = true;
            remove_path(
                conn,
                root_id,
                rel_path,
                touched,
                touched_vectors,
                outbox,
                delta,
            )
        }
        WriteCommand::RemovePaths { root_id, rel_paths } => {
            delta.queue_changed = true;
            for rel_path in rel_paths {
                remove_path(
                    conn,
                    root_id,
                    rel_path,
                    touched,
                    touched_vectors,
                    outbox,
                    delta,
                )?;
            }
            Ok(())
        }
        WriteCommand::RenameFile { id, rel_path, path } => rename_file(
            conn,
            *id,
            None,
            rel_path,
            path,
            touched,
            touched_vectors,
            outbox,
            delta,
        ),
        WriteCommand::MoveFile {
            id,
            root_id,
            rel_path,
            path,
        } => {
            // The folder may be on its way out (SPEC-0006-R69).
            db::root_path(conn, root_id)?;
            rename_file(
                conn,
                *id,
                Some(root_id),
                rel_path,
                path,
                touched,
                touched_vectors,
                outbox,
                delta,
            )
        }
        WriteCommand::RenamePrefix { root_id, from, to } => rename_prefix(
            conn,
            root_id,
            from,
            to,
            touched,
            touched_vectors,
            outbox,
            delta,
        ),
        WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done,
        } => {
            // R39: a build pauses (its jobs defer) while the volume is below
            // the floor; search is never paused, so the active generation keeps
            // answering.
            if let Some(free) = building_generation_low_disk(conn, inner, *generation)? {
                events.push(StorageEvent::LowDisk { available: free });
                return Err(StoreError::InsufficientDisk {
                    needed: inner.config.min_free_bytes,
                    available: free,
                });
            }
            let superseded = commit_embeddings(
                conn,
                *generation,
                entries,
                jobs_done,
                touched_vectors,
                outbox,
                delta,
            )?;
            if superseded {
                // The jobs stayed pending; wake the lane to pick them up again.
                delta.queue_changed = true;
            }
            Ok(())
        }
        WriteCommand::CacheEmbeddings {
            generation,
            entries,
        } => cache_embeddings(conn, *generation, entries),
        WriteCommand::EnqueueJobs(jobs) => enqueue_jobs(conn, jobs, delta),
        WriteCommand::FinishJob { id, outcome } => {
            delta.queue_changed = true;
            delta.status.job(*id);
            jobs::finish(conn, *id, outcome)
        }
        WriteCommand::DeferJob {
            id,
            attempts,
            not_before_ms,
            reason,
        } => {
            delta.queue_changed = true;
            delta.status.job(*id);
            jobs::defer(conn, *id, *attempts, *not_before_ms, *reason)
        }
        WriteCommand::ReleaseDeferredJobs { reason } => {
            delta.queue_changed = true;
            jobs::release_deferred(conn, *reason)
        }
        WriteCommand::PruneJobs { root_id } => {
            delta.queue_changed = true;
            for file in file_ids_of_root(conn, root_id)? {
                delta.status.refresh(file);
            }
            jobs::prune(conn, root_id).map(|_| ())
        }
        WriteCommand::BeginGeneration(recipe) => {
            let lifecycle = generations::begin_generation(
                conn,
                &inner.index_dir,
                inner.disk.as_ref(),
                inner.config.min_free_bytes,
                recipe,
            )?;
            events.extend(lifecycle);
            // A small index is counted at once and never says "counting".
            if status_rows::kept(conn)? {
                status_rows::count_files(conn, inner.hooks.counting.budget())?;
            }
            Ok(())
        }
        WriteCommand::Promote(id) => {
            let lifecycle = generations::promote(conn, &inner.index_dir, *id)?;
            events.extend(lifecycle);
            Ok(())
        }
        WriteCommand::Abandon(id) => {
            let lifecycle = generations::abandon(conn, *id)?;
            events.extend(lifecycle);
            Ok(())
        }
        WriteCommand::CollectGarbage => {
            let lifecycle = generations::collect_garbage(
                conn,
                &inner.index_dir,
                &|generation| inner.snapshot_referenced(generation),
                inner.hooks.fail_point == Some(FailPoint::DuringGarbageCollection),
            )?;
            // A collected instance's writer and mappings are released too, so a
            // retired component is not kept open until the store closes
            // (SPEC-0006-R37).
            if let Some(applier) = inner.external.as_ref() {
                let mut live = Vec::new();
                let mut statement = conn
                    .prepare("SELECT id FROM index_instances")
                    .map_err(sqlite_to_store_error)?;
                let rows = statement
                    .query_map([], |row| row.get::<_, i64>(0))
                    .map_err(sqlite_to_store_error)?;
                for row in rows {
                    live.push(row.map_err(sqlite_to_store_error)?);
                }
                applier.retain_live(&live);
            }
            delta.recount = !lifecycle.is_empty();
            events.extend(lifecycle);
            Ok(())
        }
        WriteCommand::ReplayOutbox => match inner.external.as_ref() {
            Some(applier) => {
                generations::apply_outbox(conn, &inner.index_dir, applier.as_ref(), &|| {
                    inner.exit.stopping()
                })?;
                Ok(())
            }
            None => Ok(()),
        },
        WriteCommand::Settings(pairs) => {
            for (key, value) in pairs {
                db::set_setting(conn, key, value)?;
            }
            Ok(())
        }
        WriteCommand::AddRoot { path } => {
            delta.names.roots = true;
            let root = db::insert_root(conn, path)?;
            if root_removal::forget(conn, &root)? {
                // As if the removal had ended and the folder were new.
                db::set_root_watching(conn, &root, true)?;
                db::set_root_exclusions(conn, &root, &[])?;
                let jobs = root_removal::unfinished_files(conn, &root, now_ms())?;
                enqueue_jobs(conn, &jobs, delta)?;
                for file in file_ids_of_root(conn, &root)? {
                    delta.status.refresh(file);
                }
            }
            Ok(())
        }
        WriteCommand::RemoveRoot { id } => {
            delta.queue_changed = true;
            let files = file_ids_of_root(conn, id)?;
            delete_files_of_root(conn, &files, touched, touched_vectors, outbox, delta)?;
            delta.names.roots = true;
            delete_empty_root(conn, id)
        }
        WriteCommand::RecordRootRemoval { id } => {
            delta.queue_changed = true;
            delta.names.roots = true;
            root_removal::record(conn, id)
        }
        WriteCommand::FinishRootRemovals { max_passages } => {
            let Some(root) = root_removal::recorded(conn)?.into_iter().next() else {
                return Ok(());
            };
            delta.queue_changed = true;
            let files = root_removal::next_files(conn, &root, *max_passages)?;
            delete_files_of_root(conn, &files, touched, touched_vectors, outbox, delta)?;
            if !root_removal::next_files(conn, &root, 1)?.is_empty() {
                return Ok(());
            }
            delta.names.roots = true;
            match delete_empty_root(conn, &root) {
                // An older version may have removed it already.
                Err(StoreError::NotFound(_)) => root_removal::forget(conn, &root).map(|_| ()),
                outcome => outcome,
            }
        }
        WriteCommand::SetRootWatching { id, enabled } => db::set_root_watching(conn, id, *enabled),
        WriteCommand::SetRootExclusions { id, subfolders } => {
            db::set_root_exclusions(conn, id, subfolders)
        }
        WriteCommand::SweepCacheOrphans {
            older_than_secs,
            limit,
        } => {
            let outcome = crate::cache_orphans::sweep(conn, *older_than_secs, *limit)?;
            tracing::debug!(
                pruned = outcome.pruned,
                settled = outcome.settled,
                "embedding cache sweep"
            );
            Ok(())
        }
        WriteCommand::IncrementalVacuum { pages } => incremental_vacuum(conn, *pages, inner),
        // Handled in the maintenance partition, outside any write transaction.
        WriteCommand::WarmHighDf { .. }
        | WriteCommand::StampClean
        | WriteCommand::MergeLexical { .. }
        | WriteCommand::UpgradeSchema => Ok(()),
        WriteCommand::ShrinkMemory => conn
            .execute_batch("PRAGMA shrink_memory;")
            .map_err(sqlite_to_store_error),
        WriteCommand::RebuildLexical => crate::schema::rebuild_all_lexical(conn),
        WriteCommand::InvalidateInstance(instance) => {
            events.extend(generations::invalidate_instance(conn, *instance)?);
            Ok(())
        }
        WriteCommand::RebuildLexicalInstance(instance) => {
            crate::schema::recreate_lexical_instance(conn, *instance, &|| inner.checks.cancelled())
        }
        // It reads the rows and the vectors, so it waits for the page check
        // (SPEC-0007-R64).
        WriteCommand::RemoveDataVectors { .. } if inner.checks.pages_pending() => Ok(()),
        WriteCommand::RemoveDataVectors { max_entries } => {
            if status_rows::kept(conn)?
                && status_rows::count_files(conn, inner.hooks.counting.budget())?
            {
                remove_data_vectors(conn, *max_entries, touched_vectors, outbox, delta)?;
            }
            Ok(())
        }
        WriteCommand::PruneDeadRows => {
            let pruned = db::prune_dead_vectors(conn)?;
            delta.recount = pruned > 0;
            // Rebuilding here would hold the lanes back, so a lexical table with
            // the wrong rows joins the damaged instances.
            let mismatched = db::mismatched_lexical(conn)?;
            for (instance, _) in &mismatched {
                events.extend(generations::invalidate_instance(conn, *instance)?);
            }
            if pruned > 0 || !mismatched.is_empty() {
                tracing::warn!(
                    pruned_vectors = pruned,
                    invalid_lexical = mismatched.len(),
                    "found index rows without a passage after the page check"
                );
            }
            Ok(())
        }
        WriteCommand::RebuildInvalidExternal => {
            let Some(applier) = inner.external.as_ref() else {
                return Ok(());
            };
            let invalid: Vec<i64> = {
                let mut statement = conn
                    .prepare(
                        "SELECT id FROM index_instances
                         WHERE kind = 'vector' AND location != 'sqlite' AND state = 'invalid'",
                    )
                    .map_err(sqlite_to_store_error)?;
                statement
                    .query_map([], |row| row.get(0))
                    .map_err(sqlite_to_store_error)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_to_store_error)?
            };
            for instance in invalid {
                applier.rebuild(instance)?;
                conn.execute(
                    "UPDATE index_instances SET state = 'ready' WHERE id = ?1",
                    params![instance],
                )
                .map_err(sqlite_to_store_error)?;
                generations::refresh_generation_file(conn, &inner.index_dir, instance)?;
            }
            Ok(())
        }
    }
}

fn enqueue_jobs(conn: &Connection, jobs: &[NewJob], delta: &mut UnitDelta) -> Result<()> {
    delta.queue_changed = true;
    for id in jobs::enqueue(conn, jobs)? {
        delta.status.job(id);
    }
    Ok(())
}

/// Delete files of a root that goes, and what only they used.
///
/// The cascade from `roots` drops files and passages but not their lexical rows
/// or vectors, so each file is deleted the way a vanished file is, before the
/// root row goes. The live and vector instance lookups are hoisted, and
/// `embedding_cache` rows that only these files used go at once.
fn delete_files_of_root(
    conn: &Connection,
    files: &[i64],
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    let live = live_instances(conn)?;
    let vector_instances = all_vector_instances(conn)?;
    let mut removed_embed_keys: Vec<(i64, Vec<u8>)> = Vec::new();
    for file in files {
        delete_file_with(
            conn,
            *file,
            &live,
            &vector_instances,
            touched,
            touched_vectors,
            outbox,
            delta,
            Some(&mut removed_embed_keys),
        )?;
    }
    prune_removed_embedding_cache(conn, &removed_embed_keys)
}

/// Delete a root whose files are gone, with its record if an exit left one.
fn delete_empty_root(conn: &Connection, root: &str) -> Result<()> {
    db::remove_root(conn, root)?;
    status_rows::forget_root(conn, root)?;
    root_removal::forget(conn, root).map(|_| ())
}

fn file_ids_of_root(conn: &Connection, root_id: &str) -> Result<Vec<i64>> {
    conn.prepare_cached("SELECT id FROM files WHERE root_id = ?1")
        .and_then(|mut statement| {
            statement
                .query_map(params![root_id], |row| row.get(0))?
                .collect()
        })
        .map_err(sqlite_to_store_error)
}

/// Most freelist pages one `incremental_vacuum` command releases.
const MAX_VACUUM_PAGES: u32 = 100_000;
/// Pages an idle vacuum batch tries to release after a root removal or a
/// collection, so a deleted tree's pages go within minutes instead of waiting
/// for the next hourly idle tick (SPEC-0007-R54).
const VACUUM_AFTER_DELETE_PAGES: u32 = 4_096;

/// Release up to `pages` freelist pages with `auto_vacuum = INCREMENTAL`.
///
/// One statement asks for the whole budget: a build that honours the page count
/// finishes there, and this bundled SQLite advances exactly one page per
/// statement. The remaining bounded one-page steps are therefore issued only
/// when that first statement released exactly one page, so a build that
/// honoured the request never sees the redundant loop and a zero budget never
/// touches the file. The loop is bounded by `pages` (never by database size)
/// and each step shrinks the file, which is what R54 asks for without a
/// blocking full `VACUUM`.
fn incremental_vacuum(conn: &Connection, pages: u32, inner: &StoreInner) -> Result<()> {
    if pages == 0 {
        return Ok(());
    }
    let before = freelist_pages(conn)?;
    if before <= 0 {
        return Ok(());
    }
    let budget = pages
        .min(MAX_VACUUM_PAGES)
        .min(u32::try_from(before).unwrap_or(u32::MAX));
    vacuum_statement(conn, budget, inner)?;
    let after = freelist_pages(conn)?;
    let released = before.saturating_sub(after);
    if released != 1 || budget == 1 {
        // The request was honoured in that single statement (or the build
        // refused, or it already released everything): nothing left to add.
        return Ok(());
    }
    // Probe one extra step before looping: if only 1 page was reclaimable
    // (rather than a build that advances 1 page per statement), the probe
    // makes no progress and we stop immediately instead of issuing up to
    // `budget - 1` redundant no-op statements.
    vacuum_statement(conn, 1, inner)?;
    let after_probe = freelist_pages(conn)?;
    if after_probe >= after {
        return Ok(());
    }
    for _ in 2..budget {
        // One page takes too few steps for the exit to stop it.
        if inner.exit.stopped() {
            break;
        }
        vacuum_statement(conn, 1, inner)?;
    }
    Ok(())
}

/// One `PRAGMA incremental_vacuum` statement, counted when a test asks.
fn vacuum_statement(conn: &Connection, pages: u32, inner: &StoreInner) -> Result<()> {
    conn.execute_batch(&format!("PRAGMA incremental_vacuum({pages});"))
        .map_err(sqlite_to_store_error)?;
    if let Some(counted) = &inner.hooks.vacuum_statements {
        counted.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

/// Free pages on the writer connection's freelist.
fn freelist_pages(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .map_err(sqlite_to_store_error)
}

/// File rows of one root at `rel_path` or below it on a segment boundary.
fn files_under_rel_path(
    conn: &Connection,
    root_id: &str,
    rel_path: &str,
) -> Result<Vec<(i64, String)>> {
    // In SQLite's binary collation the character after '/' is '0', so
    // `[rel/, rel0)` is exactly the paths below `rel` (`foo2` is outside).
    let descendants = format!("{rel_path}/");
    let descendants_end = format!("{rel_path}0");
    let mut statement = conn
        .prepare_cached(
            "SELECT id, rel_path FROM files WHERE root_id = ?1 AND rel_path = ?2
             UNION ALL
             SELECT id, rel_path FROM files
             WHERE root_id = ?1 AND rel_path >= ?3 AND rel_path < ?4",
        )
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map(
            params![root_id, rel_path, descendants, descendants_end],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// `RenamePrefix` (SPEC-0007-R52): clear the destination, then move every
/// row under `from` to the same place under `to`.
#[allow(clippy::too_many_arguments)]
fn rename_prefix(
    conn: &Connection,
    root_id: &str,
    from: &str,
    to: &str,
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    if from.is_empty() || to.is_empty() || from == to {
        return Ok(());
    }
    let root_path = db::root_path(conn, root_id)?;
    let moving = files_under_rel_path(conn, root_id, from)?;
    if moving.is_empty() {
        // A rename told twice: the rows are at the destination already.
        return Ok(());
    }
    let moving_ids: BTreeSet<i64> = moving.iter().map(|(id, _)| *id).collect();
    for (id, _) in files_under_rel_path(conn, root_id, to)? {
        if !moving_ids.contains(&id) {
            delete_file(conn, id, touched, touched_vectors, outbox, delta)?;
        }
    }
    for (id, old) in moving {
        let rest = if old == from {
            ""
        } else {
            match old
                .strip_prefix(from)
                .and_then(|rest| rest.strip_prefix('/'))
            {
                Some(rest) => rest,
                None => continue,
            }
        };
        let rel_path = if rest.is_empty() {
            to.to_string()
        } else {
            format!("{to}/{rest}")
        };
        let mut path = std::path::PathBuf::from(&root_path);
        path.extend(
            rel_path
                .split('/')
                .filter(|component| !component.is_empty()),
        );
        rename_file(
            conn,
            FileId(id),
            None,
            &rel_path,
            &path.to_string_lossy(),
            touched,
            touched_vectors,
            outbox,
            delta,
        )?;
    }
    Ok(())
}

/// Point one file row at a new path, keeping its `FileId`, passages, vectors,
/// OCR rows, and ended jobs (SPEC-0007-R23, R28, R52). A row already at the
/// destination (a rename over an indexed file) is deleted first, releasing its
/// cache keys as orphans; `doc_id` follows the path hash so a new file at the
/// old path never collides on `files.doc_id`. `root_id`, when given, moves the
/// row to another root (SPEC-0007-R52 cross-root move).
#[allow(clippy::too_many_arguments)]
fn rename_file(
    conn: &Connection,
    id: FileId,
    root_id: Option<&str>,
    rel_path: &str,
    path: &str,
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    let doc_id = crate::hash_key(path.as_bytes());
    let colliding: Vec<i64> = {
        let mut statement = conn
            .prepare_cached("SELECT id FROM files WHERE (path = ?1 OR doc_id = ?2) AND id != ?3")
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![path, doc_id, id.0], |row| row.get(0))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for other in colliding {
        delete_file(conn, other, touched, touched_vectors, outbox, delta)?;
    }
    let file_path = std::path::Path::new(path);
    let title = nfc(file_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Untitled"));
    let ext = file_path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if root_id.is_some() {
        // The row is kept under the root's id.
        status_rows::forget_file(conn, id.0)?;
    }
    let old: Option<(String, String)> = conn
        .prepare_cached("SELECT root_id, rel_path FROM files WHERE id = ?1")
        .and_then(|mut statement| {
            statement
                .query_row([id.0], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
        })
        .map_err(sqlite_to_store_error)?;
    let Some((old_root, old_rel_path)) = old else {
        return Err(StoreError::NotFound(EntityKind::File));
    };
    jobs::take_ended_along(
        conn,
        (&old_root, &old_rel_path),
        (root_id.unwrap_or(&old_root), rel_path),
    )?;
    conn.execute(
        "UPDATE files SET root_id = COALESCE(?1, root_id), rel_path = ?2, path = ?3,
                    doc_id = ?4, title = ?5, ext = ?6
             WHERE id = ?7",
        params![root_id, rel_path, path, doc_id, title, ext, id.0],
    )
    .map_err(sqlite_to_store_error)?;
    touched.insert(id.0);
    delta.status.refresh(id.0);
    delta.names.files.insert(id.0);
    Ok(())
}

/// Free bytes when `generation` is a `building` one and the volume is below
/// `store.disk.min_free_bytes` (SPEC-0006-R39); `None` when the build may
/// continue or the probe is unavailable.
fn building_generation_low_disk(
    conn: &Connection,
    inner: &StoreInner,
    generation: GenerationId,
) -> Result<Option<u64>> {
    let state: Option<String> = conn
        .query_row(
            "SELECT state FROM generations WHERE id = ?1",
            params![generation.0],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    if state.as_deref() != Some(GenerationState::Building.as_str()) {
        return Ok(None);
    }
    let Ok(free) = inner.disk.free_bytes() else {
        return Ok(None);
    };
    Ok((free < inner.config.min_free_bytes).then_some(free))
}

pub(crate) fn active_text_chunking(conn: &Connection) -> Result<i64> {
    let id: Option<i64> = conn
        .query_row(
            "SELECT chunking_id FROM generations
             WHERE channel_id = 'text' AND state = 'active' AND chunking_id IS NOT NULL
             ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    id.ok_or(StoreError::GenerationConflict(
        GenerationConflict::NoActive(ChannelId::text()),
    ))
}

/// Live (active or building) instances: what a file commit has to maintain.
pub(crate) struct LiveInstance {
    pub(crate) id: i64,
    pub(crate) kind: IndexKind,
    pub(crate) backend: String,
    pub(crate) location: String,
    pub(crate) invalid: bool,
}

pub(crate) fn live_instances(conn: &Connection) -> Result<Vec<LiveInstance>> {
    let rows = {
        let mut statement = conn
            .prepare_cached(
                "SELECT DISTINCT i.id, i.kind, i.backend, i.location, i.state
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 JOIN generations g ON g.id = gc.generation_id
                 WHERE g.state IN ('active', 'building')
                 ORDER BY i.id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut live = Vec::with_capacity(rows.len());
    for (id, kind, backend, location, state) in rows {
        let kind = match kind.as_str() {
            "lexical" => IndexKind::Lexical,
            "filename" => IndexKind::Filename,
            "vector" => IndexKind::Vector,
            _ => {
                return Err(StoreError::Corrupt {
                    component: StoreComponent::Index,
                });
            }
        };
        live.push(LiveInstance {
            id,
            kind,
            backend,
            location,
            invalid: state == "invalid",
        });
    }
    Ok(live)
}

/// Refuse a data commit unless every job it completes is still pending.
///
/// A removal finishes the path's jobs in the same transaction that deletes the
/// rows; a lane that read the file before the removal must not resurrect it by
/// committing afterwards (SPEC-0007-R42, H1 soak).
fn require_pending_jobs(conn: &Connection, jobs_done: &[JobId]) -> Result<()> {
    for id in jobs_done {
        let state: Option<String> = conn
            .query_row(
                "SELECT state FROM jobs WHERE id = ?1",
                params![id.0],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        if state.as_deref() != Some("pending") {
            return Err(StoreError::StaleJob);
        }
    }
    Ok(())
}

/// The stamp's format label, NULL when the commit carries no recipe
/// (ADR-0091, SPEC-0006-R59).
fn recipe_format(file: &FileRecord) -> Option<&'static str> {
    file.extract_recipe.map(|recipe| recipe.format.label())
}

/// The stamp's recipe version, NULL when the commit carries no recipe.
fn recipe_version(file: &FileRecord) -> Option<i64> {
    file.extract_recipe.map(|recipe| i64::from(recipe.version))
}

/// What the text of a commit is of its document (SPEC-0006-R71).
#[derive(Clone, Copy, Eq, PartialEq)]
enum TextOf {
    /// The document, as far as the coverage says.
    Document,
    /// One range of it: the commit reads in parts.
    OneRange,
}

/// Append one extraction range to an existing partial file (ADR-0058).
///
/// The range's passages carry offsets relative to its own text. This function
/// fetches the stored content and passages, shifts the new offsets by the
/// stored character count, and runs the normal atomic `commit_file` on the
/// merged document. The embedding cache makes the re-inserted passages cheap
/// to re-embed: their text hashes did not change.
#[allow(clippy::too_many_arguments)]
fn commit_file_segment(
    conn: &Connection,
    file: &FileRecord,
    passages: &[PassageRecord],
    coverage: &Coverage,
    jobs_done: &[JobId],
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    let path = file.path.to_string_lossy().to_string();
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![path],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(file_id) = existing else {
        return commit_file(
            conn,
            file,
            passages,
            Some(coverage),
            TextOf::OneRange,
            jobs_done,
            touched,
            touched_vectors,
            outbox,
            delta,
        );
    };

    // SPEC-0007-R53: the incremental cursor comes from `file_coverage`, never
    // from a stored copy of the document.
    let old_chars: u64 = conn
        .query_row(
            "SELECT MAX(extracted_chars, chars_indexed) FROM file_coverage WHERE file_id = ?1",
            params![file_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?
        .flatten()
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or(0);
    let chunking_id = active_text_chunking(conn)?;
    let mut merged: Vec<PassageRecord> = {
        let mut statement = conn
            .prepare_cached(
                "SELECT ordinal, text_zstd, page, start_offset, end_offset, token_len,
                        heading_path, locator
                 FROM passages WHERE file_id = ?1 AND chunking_id = ?2 ORDER BY ordinal",
            )
            .map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map(params![file_id, chunking_id], |row| {
                let locator: Option<String> = row.get(7)?;
                let locator = locator
                    .map(|value| {
                        serde_json::from_str::<seeky_core::Locator>(&value).map_err(|_| {
                            rusqlite::Error::FromSqlConversionFailure(
                                7,
                                rusqlite::types::Type::Text,
                                Box::new(std::io::Error::new(
                                    std::io::ErrorKind::InvalidData,
                                    "locator",
                                )),
                            )
                        })
                    })
                    .transpose()?;
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    locator,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?;
        let mut merged = Vec::with_capacity(rows.len());
        for (ordinal, compressed, page, start, end, token_len, heading_path, locator) in rows {
            merged.push(PassageRecord {
                ordinal,
                text: crate::codec::decompress_passage(&compressed)?,
                page,
                start,
                end,
                token_len: token_len.and_then(|value| u32::try_from(value).ok()),
                locator,
                heading_path,
            });
        }
        merged
    };
    let base = if old_chars == 0 {
        0
    } else {
        old_chars.saturating_add(1)
    };
    for passage in passages {
        let mut passage = passage.clone();
        passage.ordinal = i64::try_from(merged.len()).unwrap_or(i64::MAX);
        passage.start = passage
            .start
            .saturating_add(i64::try_from(base).unwrap_or(i64::MAX));
        passage.end = passage
            .end
            .saturating_add(i64::try_from(base).unwrap_or(i64::MAX));
        merged.push(passage);
    }
    // The full document is no longer stored; the preview is reconstructed from
    // these passages.
    let old_coverage = conn
        .query_row(
            "SELECT chars_indexed, chars_total, pages_indexed, pages_total
             FROM file_coverage WHERE file_id = ?1",
            params![file_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let mut merged_coverage = coverage.clone();
    merged_coverage.chars_indexed = old_chars.saturating_add(coverage.chars_indexed);
    if let Some((chars, chars_total, pages, pages_total)) = old_coverage {
        merged_coverage.chars_indexed = merged_coverage
            .chars_indexed
            .max(u64::try_from(chars).unwrap_or(0));
        merged_coverage.chars_total = merged_coverage
            .chars_total
            .or_else(|| chars_total.and_then(|value| u64::try_from(value).ok()));
        merged_coverage.pages_indexed = merged_coverage
            .pages_indexed
            .max(u32::try_from(pages).unwrap_or(0));
        merged_coverage.pages_total = merged_coverage
            .pages_total
            .or_else(|| pages_total.and_then(|value| u32::try_from(value).ok()));
    }
    commit_file(
        conn,
        file,
        &merged,
        Some(&merged_coverage),
        TextOf::OneRange,
        jobs_done,
        touched,
        touched_vectors,
        outbox,
        delta,
    )
}

#[allow(clippy::too_many_arguments)]
fn commit_file(
    conn: &Connection,
    file: &FileRecord,
    passages: &[PassageRecord],
    coverage: Option<&Coverage>,
    text_of: TextOf,
    jobs_done: &[JobId],
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    let path = file.path.to_string_lossy().to_string();
    require_pending_jobs(conn, jobs_done)?;
    let root_path = db::root_path(conn, &file.root_id)?;
    let doc_id = crate::hash_key(path.as_bytes());
    let rel_path = crate::schema::root_relative(&root_path, &path);
    // SPEC-0006-R45: the display title is NFC; the path keeps the exact OS
    // bytes so opening an NFD-named file still works.
    let title = nfc(&file.title);
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![path],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    if let Some(id) = existing {
        delta.queue_changed |=
            jobs::renew_semantic(conn, &file.root_id, &rel_path, crate::schema::now_ms())?;
        // SPEC-0009-R20: a metadata-only fast-lane update for an image-only
        // document that already carries OCR provenance must preserve its
        // `files.id`, `ocr_files`, `ocr_pages`, and `source = 'ocr'` passages
        // so the semantic lane can compare `raster_sha256` per page and reuse
        // unchanged pages without re-running OCR.
        let preserve_ocr = passages.is_empty()
            && file.content.is_empty()
            && conn
                .query_row(
                    "SELECT 1 FROM ocr_files WHERE file_id = ?1",
                    params![id],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .map_err(sqlite_to_store_error)?
                .is_some();
        if preserve_ocr {
            // Decided by the stamps and not by the file: a file that was also
            // touched or changed gets the new stamp too (SPEC-0009-R33).
            let replaces_stale_stamp = conn
                .query_row(
                    "SELECT COALESCE(extract_version, 1) < ?2 FROM files WHERE id = ?1",
                    params![id, recipe_version(file)],
                    |row| row.get::<_, Option<bool>>(0),
                )
                .map_err(sqlite_to_store_error)?;
            if replaces_stale_stamp == Some(true) {
                ocr::forget_failures(conn, id)?;
            }
            conn.execute(
                "UPDATE files
                    SET title = ?2, ext = ?3, size = ?4, modified = ?5,
                        modified_ns = ?6, file_key = ?7, language = ?8, indexed_at = ?9,
                        extract_format = ?10, extract_version = ?11
                  WHERE id = ?1",
                params![
                    id,
                    title,
                    file.ext,
                    file.size,
                    file.modified,
                    file.modified_ns,
                    file.file_key,
                    file.language,
                    db::now_secs(),
                    recipe_format(file),
                    recipe_version(file),
                ],
            )
            .map_err(sqlite_to_store_error)?;
            // The text stays, so this changes only when the size does.
            db::write_passage_identity(conn, active_text_chunking(conn)?, id)?;
            for job_id in jobs_done {
                jobs::finish(
                    conn,
                    *job_id,
                    &JobOutcome::Done {
                        passages: 0,
                        embedded: 0,
                        cached: 0,
                    },
                )?;
            }
            delta.status.refresh(id);
            delta.names.files.insert(id);
            return Ok(());
        }
        delete_file(conn, id, touched, touched_vectors, outbox, delta)?;
    }

    let chunking_id = active_text_chunking(conn)?;
    let live = live_instances(conn)?;
    let lexical: Vec<i64> = live
        .iter()
        .filter(|instance| instance.kind == IndexKind::Lexical && instance.location == "sqlite")
        .map(|instance| instance.id)
        .collect();

    // SPEC-0006-R71: only a text that was read whole has the hash of its text.
    // It is decided here, so that no caller can forget it.
    let whole = text_of == TextOf::Document && coverage.is_none_or(|coverage| coverage.complete);
    let hashed_text = (whole && !passages.is_empty()).then_some(file.content.as_str());

    conn.execute(
        "INSERT INTO files(
           doc_id, root_id, rel_path, path, title, ext, file_class, size, modified,
           modified_ns, file_key, content_hash, simhash, language, doc_context,
           lossy_replacements, status, indexed_at, extract_format, extract_version
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 'indexed', ?16,
                   ?17, ?18)",
        params![
            doc_id,
            file.root_id,
            rel_path,
            path,
            title,
            file.ext,
            file.size,
            file.modified,
            file.modified_ns,
            file.file_key,
            hashed_text.map(|text| blake3::hash(text.as_bytes()).as_bytes().to_vec()),
            hashed_text.map(|text| document_simhash(text) as i64),
            file.language,
            file.doc_context,
            i64::from(file.lossy_replacements),
            db::now_secs(),
            recipe_format(file),
            recipe_version(file)
        ],
    )
    .map_err(sqlite_to_store_error)?;
    let file_id = conn.last_insert_rowid();
    touched.insert(file_id);

    // ADR-0058: the coverage row travels with the file in the same transaction.
    // A complete pass replaces a partial one; an absent `coverage` clears any
    // stale row from a legacy caller.
    match coverage {
        Some(coverage) => db::write_file_coverage(conn, file_id, coverage)?,
        None => {
            conn.execute(
                "DELETE FROM file_coverage WHERE file_id = ?1",
                params![file_id],
            )
            .map_err(sqlite_to_store_error)?;
        }
    }

    // Fresh ids, never one a deleted passage had (see `allocate_passage_ids`).
    let first_id = db::allocate_passage_ids(conn, passages.len())?;
    let lexical_insert_sql: Vec<(i64, String)> = lexical
        .iter()
        .map(|instance| {
            let table = db::lexical_table_name(*instance);
            (
                *instance,
                format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)"),
            )
        })
        .collect();
    for (passage_id, passage) in (first_id..).zip(passages.iter()) {
        // The passage hash is the content key later generations reuse
        // (SPEC-0007 §5.5); the text itself is never in the cache key.
        let text_hash = blake3::hash(passage.text.as_bytes());
        let locator_json = passage
            .locator
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| StoreError::Corrupt {
                component: seeky_core::StoreComponent::Index,
            })?;
        let page = passage.page.or(match passage.locator {
            Some(seeky_core::Locator::Page { page }) => Some(page),
            _ => None,
        });
        let text_zstd = crate::codec::compress_passage(&passage.text)?;
        {
            let mut insert_passage = conn
                .prepare_cached(
                    "INSERT INTO passages(
                       file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset, page,
                       locator, heading_path, token_len, text_hash, source, id
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'extracted', ?12)",
                )
                .map_err(sqlite_to_store_error)?;
            insert_passage
                .execute(params![
                    file_id,
                    chunking_id,
                    passage.ordinal,
                    text_zstd,
                    passage.start,
                    passage.end,
                    page,
                    locator_json,
                    passage.heading_path,
                    passage.token_len,
                    text_hash.as_bytes().as_slice(),
                    passage_id
                ])
                .map_err(sqlite_to_store_error)?;
        }
        let fts_text = match file
            .doc_context
            .as_deref()
            .filter(|ctx| passage.ordinal == 0 && !ctx.is_empty())
        {
            Some(ctx) => std::borrow::Cow::Owned(format!("{}\n{ctx}", passage.text)),
            None => std::borrow::Cow::Borrowed(passage.text.as_str()),
        };
        for (instance, sql) in &lexical_insert_sql {
            delta.lexical.before_insert(conn, *instance)?;
            let mut insert_fts = conn.prepare_cached(sql).map_err(sqlite_to_store_error)?;
            insert_fts
                .execute(params![passage_id, fts_text.as_ref()])
                .map_err(sqlite_to_store_error)?;
            touched_vectors.insert(*instance);
        }
    }
    if !whole && !passages.is_empty() {
        db::write_passage_identity(conn, chunking_id, file_id)?;
    }
    delta.files += 1;
    delta.passages += i64::try_from(passages.len()).unwrap_or(0);
    delta.status.recount(file_id);
    delta.names.files.insert(file_id);
    for id in jobs_done {
        jobs::finish(
            conn,
            *id,
            &JobOutcome::Done {
                passages: u32::try_from(passages.len()).unwrap_or(u32::MAX),
                embedded: 0,
                cached: 0,
            },
        )?;
    }
    Ok(())
}

/// A deterministic 64-bit SimHash of a document's word tokens.
///
/// The value is a near-duplicate key: documents that differ in a few tokens
/// keep a small Hamming distance. It never leaves the store as content and is
/// not part of the embedding input (SPEC-0007-R16, §5.5). Index time records it
/// through this function; SPEC-0010 R29 compares two recorded values with a
/// Hamming threshold, so the algorithm is part of the stored contract and must
/// not change without a generation bump.
///
/// Tokens are maximal runs of alphanumeric characters, case-folded before
/// hashing. An empty document hashes to `0`, which the caller records as "no
/// near-duplicate key" (SPEC-0010 R30).
#[must_use]
pub fn document_simhash(text: &str) -> u64 {
    let mut weights = [0_i64; 64];
    let mut tokens = 0_u32;
    for token in text.split(|character: char| !character.is_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        let hash = blake3::hash(token.to_lowercase().as_bytes());
        let mut value = 0_u64;
        for byte in &hash.as_bytes()[..8] {
            value = (value << 8) | u64::from(*byte);
        }
        for (bit, weight) in weights.iter_mut().enumerate() {
            *weight += if (value >> bit) & 1 == 1 { 1 } else { -1 };
        }
        tokens += 1;
    }
    if tokens == 0 {
        return 0;
    }
    let mut value = 0_u64;
    for (bit, weight) in weights.iter().enumerate() {
        if *weight >= 0 {
            value |= 1_u64 << bit;
        }
    }
    value
}

fn validate_vector(values: &[f32], dimension: Option<u32>) -> Result<()> {
    if values.iter().any(|value| !value.is_finite()) {
        return Err(IndexError::NonFiniteVector.into());
    }
    if let Some(expected) = dimension
        && values.len() != usize::try_from(expected).unwrap_or(usize::MAX)
    {
        return Err(IndexError::DimensionMismatch {
            expected,
            got: u32::try_from(values.len()).unwrap_or(u32::MAX),
        }
        .into());
    }
    Ok(())
}

fn write_cache(
    conn: &Connection,
    space_key: &str,
    embed_key: &[u8; 32],
    values: &[f32],
) -> Result<()> {
    // SPEC-0006-R41: the cache stores one `f16le` vector in a `rowid` table;
    // the unique key is the only index, so a 384-d vector never spills to an
    // overflow page.
    let encoded = crate::codec::encode_f16(values)?;
    let mut statement = conn
        .prepare_cached(
            "INSERT OR IGNORE INTO embedding_cache(
               space_key, embed_key, encoding, dimension, vector, created_at
             ) VALUES (?1, ?2, 'f16le', ?3, ?4, ?5)",
        )
        .map_err(sqlite_to_store_error)?;
    statement
        .execute(params![
            space_key,
            embed_key.as_slice(),
            i64::try_from(values.len()).unwrap_or(i64::MAX),
            encoded,
            db::now_secs()
        ])
        .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// All recorded vector instance ids (typically 0..=2), used so passage vector
/// deletes hit `vector_entries` PRIMARY KEY `(instance_id, unit_kind, unit_id)`
/// in O(log P) instead of scanning the entire table per passage.
fn all_vector_instances(conn: &Connection) -> Result<Vec<i64>> {
    let mut statement = conn
        .prepare_cached("SELECT id FROM index_instances WHERE kind = 'vector' ORDER BY id")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| row.get(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Remove unshared `embedding_cache` rows that were referenced only by the
/// vector entries deleted during `RemoveRoot`, and the matching orphan
/// records (ADR-0065 decision 4). Each key is one indexed reference check.
fn prune_removed_embedding_cache(
    conn: &Connection,
    removed_embed_keys: &[(i64, Vec<u8>)],
) -> Result<()> {
    if removed_embed_keys.is_empty() {
        return Ok(());
    }
    let mut instance_spaces: std::collections::HashMap<i64, String> =
        std::collections::HashMap::new();
    {
        let mut statement = conn
            .prepare_cached(
                "SELECT id, space_key FROM index_instances
                 WHERE kind = 'vector' AND space_key IS NOT NULL",
            )
            .map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sqlite_to_store_error)?;
        for row in rows {
            let (id, space_key) = row.map_err(sqlite_to_store_error)?;
            instance_spaces.insert(id, space_key);
        }
    }
    let mut seen: std::collections::HashSet<(&str, &[u8])> = std::collections::HashSet::new();
    for (instance_id, embed_key) in removed_embed_keys {
        let Some(space_key) = instance_spaces.get(instance_id) else {
            continue;
        };
        if !seen.insert((space_key.as_str(), embed_key.as_slice())) {
            continue;
        }
        crate::cache_orphans::prune_if_unreferenced(conn, space_key, embed_key)?;
        crate::cache_orphans::forget(conn, space_key, embed_key)?;
    }
    Ok(())
}

/// Delete the vectors of data files, at most `max_entries` of them, the way
/// every removed vector goes: outbox, counts, cache keys, status rows.
fn remove_data_vectors(
    conn: &Connection,
    max_entries: usize,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    let live = live_instances(conn)?;
    let vector_instances = all_vector_instances(conn)?;
    // A passage has at most one entry in each instance.
    let mut room = (max_entries / vector_instances.len().max(1)).max(1);
    for (generation, file) in status_rows::data_files_with_vectors(conn, room)? {
        if room == 0 {
            break;
        }
        let passages: Vec<i64> = conn
            .prepare_cached(&format!("{} LIMIT ?3", db::INDEXED_PASSAGES_SQL))
            .and_then(|mut statement| {
                statement
                    .query_map(
                        params![generation, file, i64::try_from(room).unwrap_or(i64::MAX)],
                        |row| row.get(0),
                    )?
                    .collect()
            })
            .map_err(sqlite_to_store_error)?;
        for &passage in &passages {
            delete_unit_vectors_tracked(
                conn,
                UnitKind::Passage,
                passage,
                &live,
                &vector_instances,
                touched_vectors,
                outbox,
                &mut delta.vectors,
                None,
            )?;
        }
        room = room.saturating_sub(passages.len());
        // Also when the row named vectors that are gone: it is then corrected,
        // and the file is not asked again.
        delta.status.recount(file);
    }
    Ok(())
}

/// Delete one unit's vector entries from every vector instance.
///
/// A vector entry has no foreign key to its unit, so whoever deletes a passage
/// or visual unit deletes its vectors too. Passage ids are reused once the
/// highest rows are gone, so a leftover entry would attach a dead passage's
/// vector to a new one. External live instances get an outbox delete.
pub(crate) fn delete_unit_vectors(
    conn: &Connection,
    unit_kind: UnitKind,
    unit_id: i64,
    live: &[LiveInstance],
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    vector_deltas: &mut BTreeMap<i64, i64>,
) -> Result<()> {
    let vector_instances = all_vector_instances(conn)?;
    delete_unit_vectors_tracked(
        conn,
        unit_kind,
        unit_id,
        live,
        &vector_instances,
        touched_vectors,
        outbox,
        vector_deltas,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn delete_unit_vectors_tracked(
    conn: &Connection,
    unit_kind: UnitKind,
    unit_id: i64,
    live: &[LiveInstance],
    vector_instances: &[i64],
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    vector_deltas: &mut BTreeMap<i64, i64>,
    mut removed_embed_keys: Option<&mut Vec<(i64, Vec<u8>)>>,
) -> Result<()> {
    if vector_instances.is_empty() {
        return Ok(());
    }
    let mut statement = conn
        .prepare_cached(
            "DELETE FROM vector_entries
             WHERE instance_id = ?1 AND unit_kind = ?2 AND unit_id = ?3
             RETURNING embed_key",
        )
        .map_err(sqlite_to_store_error)?;
    let kind_str = unit_kind.as_str();
    for &instance_id in vector_instances {
        let removed: Option<Vec<u8>> = statement
            .query_row(params![instance_id, kind_str, unit_id], |row| row.get(0))
            .optional()
            .map_err(sqlite_to_store_error)?;
        let Some(embed_key) = removed else {
            continue;
        };
        if let Some(keys) = removed_embed_keys.as_deref_mut() {
            // `RemoveRoot` prunes these itself, at once (ADR-0065 decision 4).
            keys.push((instance_id, embed_key));
        } else {
            // SPEC-0007-R51: every other release is swept after the grace.
            record_cache_orphan(conn, instance_id, &embed_key)?;
        }
        touched_vectors.insert(instance_id);
        *vector_deltas.entry(instance_id).or_insert(0) -= 1;
        if live
            .iter()
            .any(|instance| instance.id == instance_id && instance.location != "sqlite")
        {
            outbox.push((instance_id, unit_kind, unit_id, "delete"));
        }
    }
    Ok(())
}

/// Record that a vector entry of `instance_id` released `embed_key`, so the
/// sweep can reclaim the cache row after the grace period unless something
/// references it again (SPEC-0007-R51, ADR-0065).
fn record_cache_orphan(conn: &Connection, instance_id: i64, embed_key: &[u8]) -> Result<()> {
    crate::cache_orphans::record_for_instance(conn, instance_id, embed_key)
}

/// Finish every job and delete every file row at `rel_path` or below it.
fn remove_path(
    conn: &Connection,
    root_id: &str,
    rel_path: &str,
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    // Stored relative paths use "/" between components. In SQLite's
    // binary collation the next character after "/" is "0", so a
    // prefix range can use the (root_id, rel_path) indexes.
    let descendants = format!("{rel_path}/");
    let descendants_end = format!("{rel_path}0");
    let jobs: Vec<i64> = {
        let mut statement = conn
            .prepare_cached(
                "SELECT id FROM jobs WHERE root_id = ?1 AND rel_path = ?2
                 UNION ALL
                 SELECT id FROM jobs WHERE root_id = ?1 AND rel_path >= ?3 AND rel_path < ?4",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(
                params![root_id, rel_path, descendants, descendants_end],
                |row| row.get(0),
            )
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for id in jobs {
        jobs::finish(
            conn,
            JobId(id),
            &JobOutcome::Skipped {
                reason: JobErrorKind::Vanished,
            },
        )?;
    }
    let files: Vec<i64> = {
        let mut statement = conn
            .prepare_cached(
                "SELECT id FROM files WHERE root_id = ?1 AND rel_path = ?2
                 UNION ALL
                 SELECT id FROM files WHERE root_id = ?1 AND rel_path >= ?3 AND rel_path < ?4",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(
                params![root_id, rel_path, descendants, descendants_end],
                |row| row.get(0),
            )
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for id in files {
        delete_file(conn, id, touched, touched_vectors, outbox, delta)?;
    }
    Ok(())
}

fn delete_file(
    conn: &Connection,
    file_id: i64,
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<()> {
    let live = live_instances(conn)?;
    let vector_instances = all_vector_instances(conn)?;
    delete_file_with(
        conn,
        file_id,
        &live,
        &vector_instances,
        touched,
        touched_vectors,
        outbox,
        delta,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn delete_file_with(
    conn: &Connection,
    file_id: i64,
    live: &[LiveInstance],
    vector_instances: &[i64],
    touched: &mut BTreeSet<i64>,
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
    mut removed_embed_keys: Option<&mut Vec<(i64, Vec<u8>)>>,
) -> Result<()> {
    let lexical_delete_sql: Vec<(i64, String)> = live
        .iter()
        .filter(|instance| instance.kind == IndexKind::Lexical && instance.location == "sqlite")
        .map(|instance| {
            let table = db::lexical_table_name(instance.id);
            (instance.id, format!("DELETE FROM {table} WHERE rowid = ?1"))
        })
        .collect();
    let passages: Vec<i64> = {
        let mut statement = conn
            .prepare_cached("SELECT id FROM passages WHERE file_id = ?1")
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![file_id], |row| row.get(0))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    crate::ocr::delete(conn, file_id)?;
    for passage_id in &passages {
        for (instance, sql) in &lexical_delete_sql {
            delta.lexical.before_delete(conn, *instance)?;
            let mut stmt = conn.prepare_cached(sql).map_err(sqlite_to_store_error)?;
            stmt.execute(params![passage_id])
                .map_err(sqlite_to_store_error)?;
            touched_vectors.insert(*instance);
        }
        delete_unit_vectors_tracked(
            conn,
            UnitKind::Passage,
            *passage_id,
            live,
            vector_instances,
            touched_vectors,
            outbox,
            &mut delta.vectors,
            removed_embed_keys.as_deref_mut(),
        )?;
    }
    // Visual units go with the file row by cascade; their vectors do not.
    let visual: Vec<i64> = {
        let mut statement = conn
            .prepare_cached("SELECT id FROM visual_units WHERE file_id = ?1")
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![file_id], |row| row.get(0))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for unit_id in visual {
        delete_unit_vectors_tracked(
            conn,
            UnitKind::Visual,
            unit_id,
            live,
            vector_instances,
            touched_vectors,
            outbox,
            &mut delta.vectors,
            removed_embed_keys.as_deref_mut(),
        )?;
    }
    status_rows::forget_file(conn, file_id)?;
    let deleted = {
        let mut stmt = conn
            .prepare_cached("DELETE FROM files WHERE id = ?1")
            .map_err(sqlite_to_store_error)?;
        stmt.execute(params![file_id])
            .map_err(sqlite_to_store_error)?
    };
    delta.files -= i64::try_from(deleted).unwrap_or(0);
    delta.passages -= i64::try_from(passages.len()).unwrap_or(0);
    touched.insert(file_id);
    delta.names.files.insert(file_id);
    Ok(())
}

struct VectorInstanceRow {
    id: i64,
    space_key: Option<String>,
    parity_group: Option<String>,
    dimension: Option<i64>,
    modality: Option<String>,
    location: String,
}

/// Cache rows only, for every text vector space of `generation`
/// (SPEC-0007-R19 v0.6). Same keying and validation as [`commit_embeddings`].
fn cache_embeddings(
    conn: &Connection,
    generation: GenerationId,
    entries: &[(String, Vec<f32>)],
) -> Result<()> {
    let spaces: Vec<(String, Option<i64>)> = {
        let mut statement = conn
            .prepare(
                "SELECT i.space_key, i.dimension, i.modality
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1 AND i.kind = 'vector'",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![generation.0], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
            .into_iter()
            .filter(|(_, _, modality)| {
                modality.as_deref().and_then(modality_from_str) == Some(Modality::Text)
            })
            .filter_map(|(space, dimension, _)| space.map(|space| (space, dimension)))
            .collect()
    };
    for (input, values) in entries {
        let embed_key = *blake3::hash(input.as_bytes()).as_bytes();
        for (space_key, dimension) in &spaces {
            validate_vector(
                values,
                dimension.and_then(|value| u32::try_from(value).ok()),
            )?;
            write_cache(conn, space_key, &embed_key, values)?;
            // The row is referenced only once the unit's own commit lands. If
            // that batch is superseded or its generation is abandoned, nothing
            // else ever names this key, so record it now and let the sweep
            // re-check after the grace period (SPEC-0007-R51).
            crate::cache_orphans::record(conn, space_key, &embed_key)?;
        }
    }
    Ok(())
}

/// The semantic-lane commit (SPEC-0007-R22): cache rows and vector entries for
/// one generation, plus the job completions, in the caller's transaction.
///
/// Returns whether the batch was superseded: some unit it embedded no longer
/// exists because the file was re-indexed while the batch was in flight. Its
/// jobs then stay pending, so the lane embeds the file's current passages
/// instead of marking it done with nothing embedded.
fn commit_embeddings(
    conn: &Connection,
    generation: GenerationId,
    entries: &[EmbeddedUnit],
    jobs_done: &[JobId],
    touched_vectors: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    delta: &mut UnitDelta,
) -> Result<bool> {
    let pending_jobs: Vec<JobId> = if jobs_done.is_empty() {
        Vec::new()
    } else {
        let mut alive = Vec::with_capacity(jobs_done.len());
        for id in jobs_done {
            let state: Option<String> = conn
                .query_row(
                    "SELECT state FROM jobs WHERE id = ?1",
                    params![id.0],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sqlite_to_store_error)?;
            if state.as_deref() == Some("pending") {
                alive.push(*id);
            }
        }
        if alive.is_empty() {
            return Err(StoreError::StaleJob);
        }
        alive
    };
    let components: Vec<VectorInstanceRow> = {
        let mut statement = conn
            .prepare(
                "SELECT i.id, i.space_key, i.parity_group, i.dimension, i.modality, i.location
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1 AND i.kind = 'vector'",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![generation.0], |row| {
                Ok(VectorInstanceRow {
                    id: row.get(0)?,
                    space_key: row.get(1)?,
                    parity_group: row.get(2)?,
                    dimension: row.get(3)?,
                    modality: row.get(4)?,
                    location: row.get(5)?,
                })
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut superseded = false;
    for entry in entries {
        // A batch embedded from rows the fast lane has since replaced (the
        // file changed while it was in flight) names units that are gone; a
        // vector for them would be a leak, and a reused id would inherit it.
        // The entry is skipped and the batch is superseded (see above).
        let (kind, owner_sql) = match entry.unit {
            seeky_core::UnitRef::Passage(_) => (
                UnitKind::Passage,
                "SELECT file_id, chunking_id FROM passages WHERE id = ?1",
            ),
            seeky_core::UnitRef::Visual(_) => (
                UnitKind::Visual,
                "SELECT file_id, NULL FROM visual_units WHERE id = ?1",
            ),
            // A file without a passage has nothing to embed.
            seeky_core::UnitRef::File(_) => {
                return Err(StoreError::NotFound(EntityKind::Passage));
            }
        };
        let owner: Option<(i64, Option<i64>)> = conn
            .prepare_cached(owner_sql)
            .map_err(sqlite_to_store_error)?
            .query_row(params![entry.unit.id()], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .map_err(sqlite_to_store_error)?;
        let Some((file_id, chunking_id)) = owner else {
            superseded = true;
            continue;
        };
        // R27: vectors are partitioned by modality; a passage vector goes to
        // every text instance of the generation and a visual vector to every
        // image instance.
        let modality = entry.unit.modality();
        let mut matched = 0usize;
        for instance in components.iter().filter(|candidate| {
            candidate.modality.as_deref().and_then(modality_from_str) == Some(modality)
        }) {
            matched += 1;
            let space_key = instance.space_key.clone().ok_or(StoreError::Corrupt {
                component: StoreComponent::Index,
            })?;
            // R32: a vector produced outside the instance's parity group never
            // enters it. An empty group means the producer did not declare one
            // (the as-built lane writes the generation's recorded space); a
            // declared group that differs is a real foreign vector.
            if !entry.parity_group.is_empty()
                && instance.parity_group.as_deref() != Some(entry.parity_group.as_str())
            {
                return Err(IndexError::SpaceMismatch.into());
            }
            let dimension = instance
                .dimension
                .and_then(|value| u32::try_from(value).ok());
            validate_vector(&entry.values, dimension)?;
            // The cache key is the preimage exactly as embedded; the file name
            // and path are never part of it, which is what makes a rename free
            // (SPEC-0007 §5.5, R24).
            let embed_key = *blake3::hash(entry.input.as_bytes()).as_bytes();
            write_cache(conn, &space_key, &embed_key, &entry.values)?;
            let unit_kind_str = kind.as_str();
            let inserted = conn
                .prepare_cached(
                    "INSERT OR IGNORE INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
                     VALUES (?1, ?2, ?3, ?4)",
                )
                .map_err(sqlite_to_store_error)?
                .execute(params![
                    instance.id,
                    unit_kind_str,
                    entry.unit.id(),
                    embed_key.as_slice()
                ])
                .map_err(sqlite_to_store_error)?;
            if inserted > 0 {
                *delta.vectors.entry(instance.id).or_insert(0) += 1;
                if let Some(chunking_id) = chunking_id {
                    delta.status.embedded(file_id, chunking_id, instance.id);
                }
            } else {
                // The row already existed, so its previous key stops being
                // referenced by this unit. The same input keeps the same key,
                // and a changed text leaves an unreferenced cache row that only
                // this record makes visible to the sweep (SPEC-0007-R51).
                let previous: Option<Vec<u8>> = conn
                    .prepare_cached(
                        "SELECT embed_key FROM vector_entries
                         WHERE instance_id = ?1 AND unit_kind = ?2 AND unit_id = ?3",
                    )
                    .map_err(sqlite_to_store_error)?
                    .query_row(
                        params![instance.id, unit_kind_str, entry.unit.id()],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(sqlite_to_store_error)?;
                if let Some(previous) = previous
                    && previous.as_slice() != embed_key.as_slice()
                {
                    record_cache_orphan(conn, instance.id, &previous)?;
                }
                conn.prepare_cached(
                    "UPDATE vector_entries SET embed_key = ?4
                     WHERE instance_id = ?1 AND unit_kind = ?2 AND unit_id = ?3",
                )
                .map_err(sqlite_to_store_error)?
                .execute(params![
                    instance.id,
                    unit_kind_str,
                    entry.unit.id(),
                    embed_key.as_slice()
                ])
                .map_err(sqlite_to_store_error)?;
            }
            touched_vectors.insert(instance.id);
            if instance.location != "sqlite" {
                outbox.push((instance.id, kind, entry.unit.id(), "upsert"));
            }
        }
        if matched == 0 {
            return Err(StoreError::NotFound(EntityKind::Instance));
        }
    }
    if superseded {
        return Ok(true);
    }
    for id in &pending_jobs {
        delta.status.job(*id);
        jobs::finish(
            conn,
            *id,
            &JobOutcome::Done {
                passages: u32::try_from(entries.len()).unwrap_or(u32::MAX),
                embedded: u32::try_from(entries.len()).unwrap_or(u32::MAX),
                cached: 0,
            },
        )?;
    }
    Ok(false)
}

fn modality_from_str(value: &str) -> Option<Modality> {
    match value {
        "text" => Some(Modality::Text),
        "image" => Some(Modality::Image),
        _ => None,
    }
}

/// Statements that the writer keeps prepared. The default of 16 is less than one
/// file commit uses, so most of them were compiled again for every file.
const STATEMENT_CACHE: usize = 128;

/// Create the writer's initial state from an opened connection.
pub(crate) fn writer_state(
    conn: Connection,
    commit_seq: u64,
    fail_sqlite_full: bool,
    pace: CountingPace,
) -> WriterState {
    // A failed read only means that the first commit counts.
    let totals = Totals::stored(&conn).ok().flatten();
    conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
    WriterState {
        conn,
        commit_seq,
        begun: 0,
        fail_sqlite_full,
        totals,
        vector_counts: BTreeMap::new(),
        counting: Counting::new(pace),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::FileId;
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::channel;

    fn reply() -> Sender<Result<ChangeSeq>> {
        let (sender, receiver) = channel();
        drop(receiver);
        sender
    }

    fn file_with(passages: usize) -> WriteCommand {
        let records = (0..passages)
            .map(|ordinal| PassageRecord {
                ordinal: ordinal as i64,
                text: format!("passage {ordinal}"),
                page: None,
                start: 0,
                end: 1,
                token_len: None,
                locator: None,
                heading_path: None,
            })
            .collect();
        WriteCommand::CommitFile {
            file: FileRecord {
                root_id: "root".into(),
                path: PathBuf::from("file.txt"),
                title: "file".into(),
                ext: "txt".into(),
                size: 1,
                modified: 0,
                modified_ns: 0,
                file_key: None,
                language: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: String::new(),
            },
            passages: records,
            jobs_done: Vec::new(),
        }
    }

    /// The fastest of five rounds of vector removals, in time per removal,
    /// inside a savepoint that already journaled `pages` pages.
    fn removal_time_in_a_savepoint(conn: &Connection, pages: i64) -> std::time::Duration {
        const UNITS: i64 = 200;
        let mut fastest = std::time::Duration::MAX;
        for _ in 0..5 {
            conn.execute_batch("BEGIN IMMEDIATE; SAVEPOINT cmd")
                .unwrap();
            conn.execute(
                "UPDATE filler SET body = randomblob(8000) WHERE id <= ?1",
                [pages],
            )
            .unwrap();
            let mut touched = BTreeSet::new();
            let mut outbox = Vec::new();
            let mut deltas = BTreeMap::new();
            let started = std::time::Instant::now();
            for unit in 1..=UNITS {
                delete_unit_vectors(
                    conn,
                    UnitKind::Passage,
                    unit,
                    &[],
                    &mut touched,
                    &mut outbox,
                    &mut deltas,
                )
                .unwrap();
            }
            fastest = fastest.min(started.elapsed() / u32::try_from(UNITS).unwrap());
            let left: i64 = conn
                .query_row("SELECT COUNT(*) FROM vector_entries", [], |row| row.get(0))
                .unwrap();
            let released: i64 = conn
                .query_row("SELECT COUNT(*) FROM embedding_cache_orphans", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!((left, released), (0, UNITS));
            conn.execute_batch("ROLLBACK").unwrap();
        }
        fastest
    }

    #[test]
    fn removing_a_vector_costs_the_same_in_a_long_savepoint() {
        // Removing one file with 32,880 passages took 20 to 30 seconds, and the
        // app could not exit meanwhile: for each passage, SQLite walked the
        // whole journal of the savepoint.
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::open_write_connection(&dir.path().join("seeky.db")).unwrap();
        crate::apply_pragmas(&conn).unwrap();
        conn.execute_batch(crate::schema::SCHEMA_V11).unwrap();
        conn.execute_batch(
            "INSERT INTO index_instances(
               id, kind, backend, backend_version, build_key, space_key, location, state)
             VALUES (1, 'vector', 'test', 1, 'key', 'space', 'sqlite', 'ready');
             WITH RECURSIVE unit(id) AS (SELECT 1 UNION ALL SELECT id + 1 FROM unit WHERE id < 200)
             INSERT INTO vector_entries SELECT 1, 'passage', id, randomblob(32) FROM unit;
             CREATE TABLE filler(id INTEGER PRIMARY KEY, body BLOB);
             WITH RECURSIVE page(id) AS (SELECT 1 UNION ALL SELECT id + 1 FROM page WHERE id < 2000)
             INSERT INTO filler SELECT id, zeroblob(8000) FROM page;",
        )
        .unwrap();

        let short = removal_time_in_a_savepoint(&conn, 1);
        let long = removal_time_in_a_savepoint(&conn, 2_000);

        assert!(
            long < short * 5,
            "one removal took {long:?} in a long savepoint and {short:?} in a short one"
        );
    }

    #[test]
    fn writer_batches_respect_unit_and_time_bounds() {
        // SPEC-0006-R8: unit cap.
        let (sender, receiver) = channel();
        for _ in 0..3 {
            sender
                .send(StoreMessage::Command(Box::new(file_with(1)), reply()))
                .unwrap();
        }
        let first = match receiver.recv().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let clock = || 1_000u64;
        let mut deferred = VecDeque::new();
        let (batch, shutdown) = next_batch(&receiver, first, 4, 500, &clock, &mut deferred);
        assert!(!shutdown);
        assert_eq!(batch.len(), 2, "two 2-unit commands fill the 4-unit cap");

        // Time cap: the second clock read is already past the window.
        let (sender, receiver) = channel();
        for _ in 0..3 {
            sender
                .send(StoreMessage::Command(Box::new(file_with(1)), reply()))
                .unwrap();
        }
        let first = match receiver.recv().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let ticks = std::cell::Cell::new(0u64);
        let clock = || {
            let value = ticks.get();
            ticks.set(value + 1);
            if value == 0 { 1_000 } else { 1_600 }
        };
        let mut deferred = VecDeque::new();
        let (batch, shutdown) = next_batch(&receiver, first, 100, 500, &clock, &mut deferred);
        assert!(!shutdown);
        assert_eq!(batch.len(), 1, "the time bound ends the batch");

        // A single oversized command still passes the unit cap alone.
        let (sender, receiver) = channel();
        sender
            .send(StoreMessage::Command(Box::new(file_with(8)), reply()))
            .unwrap();
        let first = match receiver.recv().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let clock = || 0u64;
        let mut deferred = VecDeque::new();
        let (batch, _) = next_batch(&receiver, first, 2, 500, &clock, &mut deferred);
        assert_eq!(batch.len(), 1);
    }

    #[test]
    fn promote_and_collect_garbage_are_never_batched_in_one_transaction() {
        // Case 1: Promote followed immediately by CollectGarbage and another command.
        let (sender, receiver) = channel();
        sender
            .send(StoreMessage::Command(
                Box::new(WriteCommand::Promote(GenerationId(2))),
                reply(),
            ))
            .unwrap();
        sender
            .send(StoreMessage::Command(
                Box::new(WriteCommand::CollectGarbage),
                reply(),
            ))
            .unwrap();
        sender
            .send(StoreMessage::Command(Box::new(file_with(1)), reply()))
            .unwrap();

        let clock = || 1_000u64;
        let mut deferred = VecDeque::new();
        let first = match receiver.recv().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let (batch1, shutdown1) = next_batch(&receiver, first, 100, 500, &clock, &mut deferred);
        assert!(!shutdown1);
        assert_eq!(batch1.len(), 1, "Promote must commit in its own batch");
        assert!(matches!(batch1[0].command, WriteCommand::Promote(_)));

        let second = match deferred
            .pop_front()
            .unwrap_or_else(|| receiver.recv().unwrap())
        {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let (batch2, shutdown2) = next_batch(&receiver, second, 100, 500, &clock, &mut deferred);
        assert!(!shutdown2);
        assert_eq!(
            batch2.len(),
            1,
            "CollectGarbage must run in its own batch after Promote publishes"
        );
        assert!(matches!(batch2[0].command, WriteCommand::CollectGarbage));

        // Case 2: A normal command followed by Promote and CollectGarbage.
        let (sender, receiver) = channel();
        sender
            .send(StoreMessage::Command(Box::new(file_with(1)), reply()))
            .unwrap();
        sender
            .send(StoreMessage::Command(
                Box::new(WriteCommand::Promote(GenerationId(3))),
                reply(),
            ))
            .unwrap();
        sender
            .send(StoreMessage::Command(
                Box::new(WriteCommand::CollectGarbage),
                reply(),
            ))
            .unwrap();

        let mut deferred = VecDeque::new();
        let first = match receiver.recv().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let (batch1, _) = next_batch(&receiver, first, 100, 500, &clock, &mut deferred);
        assert_eq!(
            batch1.len(),
            1,
            "encountering a generation barrier ends the preceding batch"
        );
        assert!(matches!(batch1[0].command, WriteCommand::CommitFile { .. }));
        assert_eq!(
            deferred.len(),
            1,
            "the barrier command is held in deferred for the next batch"
        );

        let second = match deferred.pop_front().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let (batch2, _) = next_batch(&receiver, second, 100, 500, &clock, &mut deferred);
        assert_eq!(batch2.len(), 1);
        assert!(matches!(batch2[0].command, WriteCommand::Promote(_)));

        let third = match receiver.recv().unwrap() {
            StoreMessage::Command(command, reply) => InFlight {
                command: *command,
                reply,
            },
            _ => unreachable!(),
        };
        let (batch3, _) = next_batch(&receiver, third, 100, 500, &clock, &mut deferred);
        assert_eq!(batch3.len(), 1);
        assert!(matches!(batch3[0].command, WriteCommand::CollectGarbage));
    }

    #[test]
    fn unit_counts_follow_the_command_shape() {
        assert_eq!(file_with(3).units(), 4);
        assert_eq!(WriteCommand::DeleteFile(FileId(1)).units(), 1);
        assert_eq!(WriteCommand::CollectGarbage.units(), 1);
    }

    #[test]
    fn document_simhash_is_deterministic_and_stable_under_edits() {
        // SPEC-0010-R29: the index-time key is deterministic, and a document
        // that differs in a few tokens keeps a small Hamming distance.
        let base = "annual maintenance contract for the lisbon office floor three";
        let edited = "annual maintenance contract for the lisbon office floor four";
        let first = document_simhash(base);
        assert_eq!(first, document_simhash(base));
        let distance = (first ^ document_simhash(edited)).count_ones();
        assert!(distance <= 24, "one token moved {distance} bits");
        let other = document_simhash("quarterly marketing budget for the porto office");
        assert!(
            (first ^ other).count_ones() > distance,
            "an unrelated document is farther than a one-token edit"
        );
        assert_eq!(document_simhash(""), 0, "no tokens is the missing key");
    }

    // SPEC-0006-R83: when a commit becomes visible.

    const HELD: i64 = 900;
    const OTHER: i64 = 901;
    const WAIT: std::time::Duration = std::time::Duration::from_secs(30);

    /// An index outside SQLite whose apply lasts until the test ends it.
    struct HeldApply {
        /// The instances that it holds open.
        holds: Vec<i64>,
        entered: Mutex<Sender<()>>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        applied: AtomicBool,
    }

    impl crate::ExternalIndexApplier for HeldApply {
        fn apply(
            &self,
            _instance_id: i64,
            _entries: &[crate::OutboxEntry],
        ) -> std::result::Result<(), seeky_core::IndexError> {
            let _ = self.entered.lock().unwrap().send(());
            // Ends with a word of the test, or when it drops its end.
            let _ = self.release.lock().unwrap().recv();
            self.applied.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn holds_open(&self, instance_id: i64) -> bool {
            self.holds.contains(&instance_id)
        }
    }

    struct Held {
        dir: tempfile::TempDir,
        store: crate::Store,
        applier: Arc<HeldApply>,
        entered: std::sync::mpsc::Receiver<()>,
        release: Sender<()>,
    }

    impl Held {
        fn open(holds: &[i64]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let (entered_sender, entered) = channel();
            let (release, released) = channel();
            let applier = Arc::new(HeldApply {
                holds: holds.to_vec(),
                entered: Mutex::new(entered_sender),
                release: Mutex::new(released),
                applied: AtomicBool::new(false),
            });
            let store = crate::Store::open_with(
                crate::StoreConfig::new(dir.path()),
                Arc::new(crate::VolumeDiskSpace::new(dir.path())),
                crate::TestHooks {
                    external: Some(applier.clone()),
                    high_df_min_passages: Some(1),
                    ..crate::TestHooks::default()
                },
            )
            .unwrap();
            Self {
                dir,
                store,
                applier,
                entered,
                release,
            }
        }

        fn database(&self) -> Connection {
            crate::open_write_connection(&self.dir.path().join("seeky.db")).unwrap()
        }

        /// Leave a row for `instance`, which the apply of the next commit takes.
        fn queue(&self, instance: i64) {
            let database = self.database();
            database
                .execute(
                    "INSERT INTO index_instances(
                       id, kind, backend, backend_version, build_key, space_key, location, state)
                     VALUES (?1, 'vector', 'held', 1, ?1, 'space', 'held', 'ready')",
                    [instance],
                )
                .unwrap();
            database
                .execute(
                    "INSERT INTO index_outbox(seq, instance_id, unit_kind, unit_id, op)
                     VALUES (1, ?1, 'passage', 1, 'delete')",
                    [instance],
                )
                .unwrap();
        }

        fn add_folder(&self) -> Pending<ChangeSeq> {
            let path = self.dir.path().join("corpus");
            self.store
                .writer()
                .submit(WriteCommand::AddRoot {
                    path: path.to_string_lossy().into_owned(),
                })
                .unwrap()
        }

        /// The commit that new readers are told of.
        fn published(&self) -> Arc<crate::PublishedSnapshots> {
            self.store.inner.published.read().unwrap().clone()
        }

        /// How often a commit was said to be visible.
        fn told(&self) -> Arc<std::sync::atomic::AtomicUsize> {
            let told = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let count = Arc::clone(&told);
            self.store.on_commit(move |step| {
                if step == crate::CommitStep::Visible {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            });
            told
        }
    }

    #[test]
    fn a_read_does_not_wait_for_an_index_outside_sqlite() {
        let held = Held::open(&[HELD]);
        held.queue(HELD);
        let told = held.told();
        let added = held.add_folder();
        held.entered.recv_timeout(WAIT).unwrap();

        let snapshot = held.store.read().expect("a read during the apply");
        assert_eq!(snapshot.list_roots().unwrap().len(), 1);
        assert_eq!(told.load(Ordering::SeqCst), 1);
        drop(snapshot);
        let during = held.published();

        held.release.send(()).unwrap();
        let commit = added.wait().unwrap();
        let after = held.published();
        assert!(!Arc::ptr_eq(&during, &after), "published again");
        assert_eq!(after.commit_seq, commit);
        assert_eq!(told.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_submission_resolves_after_the_index_outside_sqlite() {
        let held = Held::open(&[HELD]);
        held.queue(HELD);
        let added = held.add_folder();
        held.entered.recv_timeout(WAIT).unwrap();

        assert!(matches!(
            added.receiver.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        held.release.send(()).unwrap();
        added.wait().unwrap();
        assert!(held.applier.applied.load(Ordering::SeqCst));
    }

    #[test]
    fn a_commit_is_published_after_an_apply_that_may_rebuild_the_index() {
        // Of the two instances with rows, the second is not held open.
        let held = Held::open(&[HELD]);
        held.queue(HELD);
        held.queue(OTHER);
        let told = held.told();
        let before = held.published();
        let added = held.add_folder();
        held.entered.recv_timeout(WAIT).unwrap();

        assert!(Arc::ptr_eq(&before, &held.published()));
        assert_eq!(told.load(Ordering::SeqCst), 0);

        drop(held.release);
        let commit = added.wait().unwrap();
        assert_eq!(
            held.store.inner.published.read().unwrap().commit_seq,
            commit
        );
        assert_eq!(told.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_word_sets_are_refreshed_before_a_commit_is_published() {
        let held = Held::open(&[HELD]);
        let defaults = crate::BackendDefaults::default();
        held.store
            .ensure_text_generation(seeky_core::GenerationRecipe {
                format: seeky_core::GenerationRecipe::FORMAT,
                channel: seeky_core::ChannelId::text(),
                space: None,
                chunking_key: Some(crate::TEXT_CHUNKING_KEY.to_string()),
                lexical: Some(defaults.lexical),
                filename: Some(defaults.filename),
                vectors: Vec::new(),
            })
            .unwrap();
        held.add_folder().wait().unwrap();
        let (root_id, lexical): (String, i64) = held
            .database()
            .query_row(
                "SELECT (SELECT id FROM roots),
                        (SELECT id FROM index_instances WHERE kind = 'lexical')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        held.queue(HELD);
        let sets = held.store.inner.high_df.clone();
        assert!(sets.terms_for(lexical).is_none());
        let seen = Arc::new(Mutex::new(None));
        let at_publication = Arc::clone(&seen);
        held.store.on_commit(move |step| {
            if step == crate::CommitStep::Visible {
                let set = sets.terms_for(lexical).is_some();
                at_publication.lock().unwrap().get_or_insert(set);
            }
        });

        let WriteCommand::CommitFile {
            mut file,
            passages,
            jobs_done,
        } = file_with(3)
        else {
            panic!("a file");
        };
        file.root_id = root_id;
        file.path = held.dir.path().join("corpus").join("file.txt");
        let committed = held
            .store
            .writer()
            .submit(WriteCommand::CommitFile {
                file,
                passages,
                jobs_done,
            })
            .unwrap();
        held.entered.recv_timeout(WAIT).unwrap();

        assert_eq!(*seen.lock().unwrap(), Some(true));
        held.release.send(()).unwrap();
        committed.wait().unwrap();
    }
}
