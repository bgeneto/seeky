//! Seeky storage: the versioned SQLite schema and its forward migrations, the
//! single store-writer actor, the WAL reader pool and read snapshots, the
//! as-built lexical/filename/vector queries, generation and embedding-cache
//! rows, typed errors, and privacy-safe spans (SPEC-0006 R1-R19).
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and
//! 4.4). This crate depends on neither `seeky-infer` nor `seeky-extract`
//! (SPEC-0006-R10): the writer accepts prepared data only.

#![deny(unsafe_code)]

mod analyzer;
mod cache_orphans;
mod checks;
mod codec;
mod db;
mod derived_sets;
mod error;
mod evidence;
mod exit;
mod file_texts;
#[cfg(feature = "filename-challenger")]
mod filename_challenger;
mod flat_vector;
mod fold;
mod generations;
mod high_df;
mod history;
mod index;
pub mod jobs;
mod lexical_merge;
mod mmap;
mod names;
mod ocr;
mod page_check;
mod reader;
mod rebuild;
mod report;
mod root_removal;
mod saved_list;
mod schema;
mod status_rows;
#[cfg(feature = "lexical-challenger")]
mod tantivy_index;
#[cfg(feature = "vector-challenger-usearch")]
mod usearch_challenger;
#[cfg(feature = "vector-challenger")]
mod vector_challenger;
mod writer;

use rusqlite::Connection;
use seeky_core::function_words;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, RwLock};

pub use analyzer::{
    AnalyzerError, AnalyzerLanguage, AnalyzerPolicy, AnalyzerRouting, DEFAULT_ANALYZER_CONFIG,
    LexicalAnalyzer,
};
pub use checks::{CheckReport, report_open_failure};
pub use db::{
    CacheLookup, ChunkInput, EmbedRequest, EmbeddedUnit, FilePassage, FileRecord, FileView,
    NoTextRecord, PassageRecord, PassageView, StaleSelector, UnitKind,
};
pub use derived_sets::{DATA_VECTOR_BATCH, DerivedSet};
pub use exit::StoreShutdown;
pub use file_texts::FileText;

/// Fold a filename or filename query term with the store's shared R45 fold
/// (NFC, Unicode lowercase, Latin diacritics stripped, non-Latin scripts
/// unchanged).
#[must_use]
pub fn fold_filename_text(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    fold::fold_into(text, &mut folded);
    folded
}
#[cfg(feature = "filename-challenger")]
pub use filename_challenger::{
    DEFAULT_MAX_DISTANCE, FilenameDocument, FstFilenameBuilder, FstFilenameIndex,
    Fts5FilenameBuilder, Fts5FilenameIndex, TrigramFilenameBuilder, TrigramFilenameIndex,
    filename_query_terms, fold,
};
pub use flat_vector::{
    FLAT_INT8_MMAP, FORMAT_VERSION, FlatInt8MmapVectorWriter, build_component,
    cached_snapshot_directories,
};
pub use history::{
    HISTORY_ENABLED_KEY, RecordedHistory, SEARCH_HISTORY_MAX_AGE, SEARCH_HISTORY_MAX_ENTRIES,
    StoredHistoryRow, canonical_history_filter, clear_history, clear_history_test_hooks,
    decode_history_filter, delete_history, delete_history_secure_delete_sample,
    empty_history_filter_json, fail_next_history_open_for_test, fail_next_history_write_for_test,
    history_columns, history_enabled, history_now_ms, history_secure_delete_probe, history_setting,
    insert_raw_history_row_for_test, list_history, record_history, set_history_clock_for_test,
    set_history_enabled, set_history_setting_for_test,
};
pub use index::{
    BackendOpenCounts, ExactF32VectorIndex, IndexBackends, SqlFilenameIndex, SqliteLexicalIndex,
};
pub use ocr::{
    OcrCommit, OcrDocContextRepair, OcrFileRow, OcrPageRecord, OcrPageRow, OcrPassageRecord,
};
pub use reader::{
    FileIntegrity, GenerationSnapshot, GenerationSpace, Hydrated, InstanceRef, ReadSnapshot,
    Retriever,
};
pub use rebuild::{
    KeptFolder, LossReason, RebuildError, RebuildStep, Rebuilt, Salvage, read_kept,
    rebuild_damaged_store,
};
pub use report::{ComponentStatus, GenerationStatus, InstanceStorage, StorageReport};
pub use saved_list::SavedList;
pub use seeky_core::{
    BackendChoice, ChangeSeq, ChannelId, ChunkContext, EntityKind, FileId, FileSet,
    GenerationConflict, GenerationId, GenerationRecipe, GenerationState, IndexError, IndexKind,
    Metric, Modality, PassageId, SpaceRecipe, StorageEvent, StoreComponent, StoreError,
    UnavailableReason, VectorChoice,
};
#[cfg(feature = "lexical-challenger")]
pub use tantivy_index::{TantivyLexicalBuilder, TantivyLexicalIndex};
#[cfg(feature = "vector-challenger-usearch")]
pub use usearch_challenger::{
    DEFAULT_CONNECTIVITY, DEFAULT_EXPANSION_ADD, DEFAULT_EXPANSION_SEARCH, USEARCH_HNSW,
    USEARCH_VERSION, UsearchConfig, UsearchScalar, UsearchVectorIndex, UsearchVectorWriter,
    usearch_space,
};
#[cfg(feature = "vector-challenger")]
pub use vector_challenger::{
    BINARY_HAMMING, FLAT_F32, FLAT_INT8, FlatConfig, FlatVectorIndex, FlatVectorWriter, Precision,
    Rescore, VECTOR_CHALLENGER_VERSION, VectorRow, component_space, matryoshka_space,
    matryoshka_truncate,
};
pub use writer::{Pending, WriteCommand, WriterHandle, document_simhash};

/// Most recent schema version this build writes (SPEC-0006 section 4.2).
pub const LATEST_SCHEMA_VERSION: u32 = schema::LATEST_SCHEMA;

/// The ready-semantic window's partition query (SPEC-0007-R48), for
/// `EXPLAIN QUERY PLAN` in tests and benchmarks.
#[doc(hidden)]
#[must_use]
pub fn ready_semantic_window_sql_for_test() -> &'static str {
    jobs::ready_semantic_sql()
}

/// The aged ready-semantic window (SPEC-0007-R48) on a caller's connection,
/// so a microbenchmark can time it without a store snapshot.
///
/// # Errors
///
/// Typed store errors only.
#[doc(hidden)]
pub fn ready_semantic_window_for_test(
    conn: &rusqlite::Connection,
    generation: seeky_core::GenerationId,
    now_ms: i64,
    aging_ms: i64,
    limit: usize,
) -> Result<Vec<seeky_core::IndexJob>> {
    jobs::ready_semantic(
        conn,
        Some(generation),
        now_ms,
        jobs::Aging { now_ms, aging_ms },
        limit,
    )
}

/// Input-recipe version of the as-built embedding input (heading path + text).
pub const TEXT_INPUT_RECIPE_VERSION: u32 = schema::TEXT_INPUT_RECIPE_VERSION;

/// Chunking key of the as-built chunker; SPEC-0008 replaces it and a new key
/// creates a new lexical generation (SPEC-0006-R13, Q7).
pub const TEXT_CHUNKING_KEY: &str = schema::POC_CHUNKING_KEY;

/// Canonical key of an embedding space (SPEC-0006 §4.1).
///
/// The engine compares this key of the model it loaded with the active
/// generation's `space_key`, so a model that is not the one the generation's
/// recipe names never contributes a dense query vector (SPEC-0013-R20).
///
/// # Errors
///
/// A typed failure when the recipe cannot be canonicalized.
pub fn space_key(space: &SpaceRecipe) -> Result<String> {
    generations::space_key(space)
}

/// Typed store failure.
pub type Error = seeky_core::StoreError;

/// Store result alias.
pub type Result<T> = std::result::Result<T, seeky_core::StoreError>;

/// Free space of the volume holding the data directory.
///
/// Tests inject fixed values (SPEC-0006 section 5.6). The production query is
/// WP-3.7's (R39, plan section 16); until then the volume reports "unknown",
/// which disables the pre-flight estimate instead of refusing every build.
pub trait DiskSpace: Send + Sync {
    /// Free bytes on the volume.
    ///
    /// # Errors
    ///
    /// The underlying I/O failure.
    fn free_bytes(&self) -> std::io::Result<u64>;
}

/// The volume of the data directory.
#[derive(Clone, Debug)]
pub struct VolumeDiskSpace {
    path: PathBuf,
}

impl VolumeDiskSpace {
    /// Volume containing `path`.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Path the probe would use.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl DiskSpace for VolumeDiskSpace {
    fn free_bytes(&self) -> std::io::Result<u64> {
        // `fs4` is already a workspace dependency (the provisioner probes with
        // it), so no new crate enters the product and no unsafe block is needed
        // (SPEC-0006 §5.6, R39). A volume that cannot be queried reports its
        // error; the caller then treats free space as unknown instead of
        // refusing every build.
        fs4::available_space(&self.path)
    }
}

/// As-built backend selection; the bake-offs (WP-2.7-WP-2.9) replace it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BackendDefaults {
    /// Lexical backend choice.
    pub lexical: BackendChoice,
    /// Filename backend choice.
    pub filename: BackendChoice,
    /// Vector backend choice.
    pub vector: BackendChoice,
}

impl Default for BackendDefaults {
    fn default() -> Self {
        Self {
            lexical: BackendChoice {
                backend: "fts5".to_string(),
                backend_version: 1,
                config: "{\"tokenizer\":\"unicode61 remove_diacritics 2\"}".to_string(),
            },
            filename: BackendChoice {
                backend: "sql-filename".to_string(),
                backend_version: 1,
                config: "{}".to_string(),
            },
            vector: BackendChoice {
                backend: crate::flat_vector::FLAT_INT8_MMAP.to_string(),
                backend_version: 1,
                config: "{\"probe_floor\":64,\"probe_multiplier\":4}".to_string(),
            },
        }
    }
}

/// Store configuration (SPEC-0006 section 4.5).
#[derive(Clone, Debug)]
pub struct StoreConfig {
    /// Data directory; the store never writes outside it (R1).
    pub data_dir: PathBuf,
    /// Pooled read-only connections.
    pub reader_pool_size: usize,
    /// Writer transaction unit bound.
    pub max_batch_units: usize,
    /// Writer transaction time bound.
    pub max_batch_ms: u64,
    /// Bounded writer queue capacity (backpressure).
    pub writer_queue: usize,
    /// Free-space floor for pre-flight checks.
    pub min_free_bytes: u64,
    /// As-built backend defaults.
    pub backends: BackendDefaults,
    /// Open without the checks that read the whole index; the caller runs
    /// [`Store::run_deferred_checks`] afterwards (ADR-0096).
    pub defer_checks: bool,
    /// What one reading of a document gives at most, which the repair of the
    /// identities of an older index asks (SPEC-0006-R71).
    pub one_reading: OneReading,
}

/// What one reading of a document gives at most; a document beyond it was read
/// in parts. Whoever extracts passes its limits: the store has none of its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OneReading {
    /// Characters of text.
    pub max_chars: u64,
    /// Pages.
    pub max_pages: u32,
}

impl Default for OneReading {
    fn default() -> Self {
        Self {
            max_chars: u64::MAX,
            max_pages: u32::MAX,
        }
    }
}

/// Files that one transaction of the repair of the identities does at most, so
/// that a commit of the indexer waits only briefly.
pub const FILE_IDENTITY_BATCH: usize = 256;

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::new(),
            reader_pool_size: 4,
            max_batch_units: 512,
            max_batch_ms: 500,
            writer_queue: 1024,
            min_free_bytes: 1024 * 1024 * 1024,
            backends: BackendDefaults::default(),
            defer_checks: false,
            one_reading: OneReading::default(),
        }
    }
}

impl StoreConfig {
    /// Configuration for one data directory with the documented defaults.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            ..Self::default()
        }
    }
}

/// Test-only fail points; selected by an environment variable in child
/// processes (SPEC-0006-R16, R3, R15, R37).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailPoint {
    /// Abort inside the open write transaction.
    BeforeCommit,
    /// Abort right after the SQLite commit, before external apply.
    AfterSqliteCommit,
    /// Fail the next commit as if the volume were full.
    SqliteFull,
    /// Fail inside the migration step.
    MigrationStep,
    /// Abort after one collected generation directory was removed and before
    /// its rows were: the crash-recovery half of SPEC-0006-R37.
    DuringGarbageCollection,
    /// Stop a rebuild, or the open that finishes one, after this step, as a
    /// kill would (SPEC-0006-R82).
    Rebuild(RebuildStep),
    /// Fail the lookup of the damage marker.
    MarkerLookup,
}

/// One outbox entry handed to an external index applier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutboxEntry {
    /// Commit sequence of the change.
    pub seq: ChangeSeq,
    /// Retrieval-unit kind.
    pub unit_kind: UnitKind,
    /// Retrieval-unit identifier.
    pub unit_id: i64,
    /// True for upsert, false for delete.
    pub upsert: bool,
}

/// Applies outbox rows to an index instance stored outside SQLite
/// (SPEC-0006-R17).
///
/// This is a store-owned seam, not the SPEC-0006 section 4.4 writer traits
/// (WP-2.5); it exists so replay and crash recovery are testable with a fake
/// external backend while every as-built backend stays inside SQLite.
pub trait ExternalIndexApplier: Send + Sync {
    /// Apply entries idempotently.
    ///
    /// # Errors
    ///
    /// A typed index failure; the outbox keeps the work.
    fn apply(
        &self,
        instance_id: i64,
        entries: &[OutboxEntry],
    ) -> std::result::Result<(), IndexError>;

    /// Rebuild one invalid instance from SQLite (SPEC-0006-R19). A backend
    /// without an external copy leaves the default no-op.
    ///
    /// # Errors
    ///
    /// A typed index failure; the instance stays invalid.
    fn rebuild(&self, _instance_id: i64) -> std::result::Result<(), IndexError> {
        Ok(())
    }

    /// Drop any per-instance state held for instances that no longer exist.
    ///
    /// Garbage collection deletes collected instances (SPEC-0006-R37); a
    /// backend that keeps a writer or mapping per instance releases it here
    /// instead of holding the retired component until the store closes. A
    /// backend without per-instance state keeps the default no-op.
    fn retain_live(&self, _live: &[i64]) {}

    /// Every live component passed its checksums or was rebuilt, so the backend
    /// may rewrite its files (SPEC-0006-R61). A backend that never rewrites
    /// keeps the default no-op.
    fn components_verified(&self) {}

    /// End a running [`Self::rebuild`] with an error; its instance stays
    /// invalid. A backend whose rebuild is short keeps the default no-op.
    fn cancel_rebuild(&self) {}
}

/// Injected seams for tests and child processes.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct TestHooks {
    /// Runs inside the write transaction before commit (parks readers' writer).
    pub before_commit: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Test-only failure injected by the process environment.
    pub fail_point: Option<FailPoint>,
    /// Fake external backend for outbox replay.
    pub external: Option<Arc<dyn ExternalIndexApplier>>,
    /// Counts the index adapters a snapshot opens (SPEC-0006-R28).
    pub backend_counts: Option<Arc<index::BackendOpenCounts>>,
    /// High-DF pruning ratio override (ADR-0070). `None` keeps the shipped
    /// `0.50`; `1.0` disables pruning. Test and benchmark seam only.
    pub high_df_ratio: Option<f64>,
    /// Minimum corpus size for high-DF pruning (ADR-0070). `None` keeps the
    /// shipped 1,000 passages. Test seam only.
    pub high_df_min_passages: Option<u64>,
    /// Passages that a search for common words only reads (SPEC-0010-R95).
    /// `None` keeps the shipped 20,000. Test seam only.
    pub common_words_passages: Option<usize>,
    /// Counts the `PRAGMA incremental_vacuum` statements the writer issues, so
    /// a test can prove the bounded vacuum is not redundant (SPEC-0007-R54).
    /// Test seam only.
    pub vacuum_statements: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Pages that the writer frees right after a removal (SPEC-0007-R54).
    /// `None` keeps the shipped 4,096; `0` leaves them all to the idle tick.
    /// Test seam only.
    pub vacuum_after_delete_pages: Option<u32>,
    /// Counts `fts5vocab` high-DF scans the writer performs. A startup test
    /// asserts that a valid persisted memo needs zero scans.
    /// Test seam only.
    pub high_df_scans: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Counts full `PRAGMA quick_check(1)` runs at open. A startup test
    /// asserts that a valid idle clean-shutdown stamp skips the scan.
    /// Test seam only.
    pub quick_checks: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Runs before each command of a batch, inside the transaction.
    pub before_command: Option<Arc<dyn Fn() + Send + Sync>>,
    /// SQL that the writer runs inside the transaction before the commit.
    pub before_commit_sql: Option<Arc<dyn Fn() -> Option<String> + Send + Sync>>,
    /// Time from the stop to the return of [`Store::shutdown_within`]; `None`
    /// keeps the shipped 5 s (SPEC-0006-R68).
    pub stop_limit: Option<std::time::Duration>,
    /// Counts the `MergeLexical` steps that ran (SPEC-0006-R67). Test seam only.
    pub lexical_merge_steps: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// How fast the store counts the files that have no status row yet.
    pub counting: CountingPace,
}

/// How the store counts the files of an upgraded index or a new generation
/// (SPEC-0006-R65). Test seam; the default is what ships.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct CountingPace {
    /// Most files of one step.
    pub files: usize,
    /// A step ends after this time.
    pub time: std::time::Duration,
    /// Least time that the writer waits for commands between two steps.
    pub pause: std::time::Duration,
    /// A step runs after this time even when commands are waiting.
    pub at_least_every: std::time::Duration,
    /// Time until a failed step is tried again.
    pub retry: std::time::Duration,
}

impl Default for CountingPace {
    fn default() -> Self {
        Self {
            files: usize::MAX,
            time: std::time::Duration::from_millis(20),
            pause: std::time::Duration::from_millis(5),
            at_least_every: std::time::Duration::from_millis(250),
            retry: std::time::Duration::from_secs(30),
        }
    }
}

impl CountingPace {
    pub(crate) fn budget(self) -> status_rows::Budget {
        status_rows::Budget {
            files: self.files,
            time: self.time,
        }
    }
}

/// The published generation snapshot of every channel.
#[derive(Clone, Debug, Default)]
pub(crate) struct PublishedSnapshots {
    channels: Vec<(ChannelId, Arc<GenerationSnapshot>)>,
    commit_seq: ChangeSeq,
}

impl PublishedSnapshots {
    pub(crate) fn channel(&self, id: &ChannelId) -> Option<&GenerationSnapshot> {
        self.channels
            .iter()
            .find(|(channel, _)| channel == id)
            .map(|(_, snapshot)| snapshot.as_ref())
    }

    /// The generation of every channel, in channel order.
    pub(crate) fn generations(&self) -> Vec<seeky_core::GenerationId> {
        self.channels
            .iter()
            .map(|(_, snapshot)| snapshot.generation)
            .collect()
    }
}

/// How many open read snapshots pin each generation (SPEC-0006-R37).
///
/// A retired generation is collected only once no snapshot names it, so a
/// search that started before a promotion finishes on the generation it began
/// with. The counter is updated under the published-snapshot lock, which is the
/// same lock a promotion takes to swap the pointer, so a pin can never miss the
/// generation it just cloned.
#[derive(Default)]
pub(crate) struct GenerationReaders {
    counts: Mutex<std::collections::HashMap<seeky_core::GenerationId, usize>>,
}

impl GenerationReaders {
    pub(crate) fn pin(&self, snapshots: &PublishedSnapshots) -> Vec<seeky_core::GenerationId> {
        let generations = snapshots.generations();
        if let Ok(mut counts) = self.counts.lock() {
            for generation in &generations {
                *counts.entry(*generation).or_insert(0) += 1;
            }
        }
        generations
    }

    pub(crate) fn release(&self, generations: &[seeky_core::GenerationId]) {
        if let Ok(mut counts) = self.counts.lock() {
            for generation in generations {
                if let Some(count) = counts.get_mut(generation) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        counts.remove(generation);
                    }
                }
            }
        }
    }

    /// Whether an open snapshot still names this generation. A poisoned map
    /// reports `true`, which defers collection instead of losing a reader's data.
    pub(crate) fn referenced(&self, generation: seeky_core::GenerationId) -> bool {
        self.counts
            .lock()
            .map(|counts| counts.get(&generation).is_some_and(|count| *count > 0))
            .unwrap_or(true)
    }
}

/// A deterministic pin on one published generation set (SPEC-0002-R31,
/// SPEC-0006-R37).
///
/// The pin is separate from any SQLite read transaction. A reader that must
/// keep one generation alive across several short reads (a progressive search
/// session, a backfill, a report) takes a lease and opens each
/// [`ReadSnapshot`] from it with [`Store::read_leased`]; promotion of a new
/// generation does not change what the lease names, and garbage collection
/// cannot delete a leased generation until the lease drops. Dropping the lease
/// releases every generation it pinned, deterministically, from its `Drop`
/// implementation.
pub struct GenerationLease {
    generations: Arc<PublishedSnapshots>,
    pinned: Vec<seeky_core::GenerationId>,
    readers: Arc<GenerationReaders>,
}

impl GenerationLease {
    /// The snapshot of one channel that this lease pinned.
    #[must_use]
    pub fn channel(&self, id: &ChannelId) -> Option<&GenerationSnapshot> {
        self.generations.channel(id)
    }

    /// The text channel's pinned generation.
    #[must_use]
    pub fn text(&self) -> Option<&GenerationSnapshot> {
        self.channel(&ChannelId::text())
    }

    /// Commit sequence pinned by the lease.
    #[must_use]
    pub fn commit_seq(&self) -> ChangeSeq {
        self.generations.commit_seq
    }

    /// Every generation this lease keeps alive, in channel order.
    #[must_use]
    pub fn generations(&self) -> Vec<seeky_core::GenerationId> {
        self.generations.generations()
    }
}

impl Drop for GenerationLease {
    fn drop(&mut self) {
        self.readers.release(&self.pinned);
    }
}

/// Shared store state.
pub(crate) struct StoreInner {
    pub(crate) config: StoreConfig,
    pub(crate) data_dir: PathBuf,
    pub(crate) index_dir: PathBuf,
    pub(crate) disk: Arc<dyn DiskSpace>,
    pub(crate) readers: Arc<reader::ReaderPool>,
    pub(crate) published: RwLock<Arc<PublishedSnapshots>>,
    /// Open read snapshots per generation (SPEC-0006-R37).
    pub(crate) generation_readers: Arc<GenerationReaders>,
    pub(crate) commit_seq: AtomicU64,
    /// Whether the store is at schema 16 (SPEC-0006-R80).
    pub(crate) page_versions: AtomicBool,
    /// Monotonic counter incremented whenever the jobs queue changes outside a
    /// routine `CommitFile` / `CommitEmbeddings` completion (`EnqueueJobs`,
    /// `DeferJob`, `FinishJob`, `RemovePath`, `PruneJobs`, `RemoveRoot`). Lets
    /// the scheduler's fast lane safely prefetch ready jobs without polling
    /// SQLite on every file.
    pub(crate) job_queue_seq: AtomicU64,
    pub(crate) subscribers: Mutex<Vec<EventSubscriber>>,
    /// Told about every commit (SPEC-0007-R72).
    pub(crate) commit_listeners: RwLock<Vec<CommitListener>>,
    pub(crate) pause: Arc<writer::WritePause>,
    pub(crate) external: Option<Arc<dyn ExternalIndexApplier>>,
    pub(crate) backend_counts: Option<Arc<index::BackendOpenCounts>>,
    /// Corpus-adaptive high-DF term sets (ADR-0070, SPEC-0006-R44).
    pub(crate) high_df: high_df::HighDfCache,
    /// Snapshot-pinned folded filename table for `FilenameScoring::Scored`
    /// (ADR-0083 Decision 5).
    pub(crate) folded_filenames: names::NameTableCache,
    pub(crate) hooks: TestHooks,
    /// Checks this open still owes (ADR-0096).
    pub(crate) checks: checks::Checks,
    /// Set when a history deletion must truncate the WAL on writer exit.
    pub(crate) history_deleted: Arc<AtomicBool>,
    /// The full-text index may have deleted rows to merge away (ADR-0098).
    pub(crate) lexical_merge_due: AtomicBool,
    /// Ends the writer at an exit (ADR-0099).
    pub(crate) exit: Arc<exit::ExitSignal>,
}

/// Takes one event; `false` ends the subscription.
type EventSubscriber = Box<dyn Fn(&StorageEvent) -> bool + Send>;
type CommitListener = Box<dyn Fn(CommitStep) + Send + Sync>;

/// Where a commit is, for [`Store::on_commit`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommitStep {
    /// Just before the transaction commits: from here on a reader may see it.
    Committing,
    /// Committed and published: every new read snapshot sees it.
    Visible,
}

impl StoreInner {
    pub(crate) fn emit(&self, event: &StorageEvent) {
        let Ok(mut subscribers) = self.subscribers.lock() else {
            return;
        };
        subscribers.retain(|subscriber| subscriber(event));
    }

    pub(crate) fn announce_commit(&self, step: CommitStep) {
        if let Ok(listeners) = self.commit_listeners.read() {
            for listener in listeners.iter() {
                listener(step);
            }
        }
    }

    /// Whether a read snapshot still names this generation.
    pub(crate) fn snapshot_referenced(&self, generation: seeky_core::GenerationId) -> bool {
        self.generation_readers.referenced(generation)
    }
}

/// Message the writer thread receives.
pub(crate) enum StoreMessage {
    Command(
        Box<WriteCommand>,
        std::sync::mpsc::Sender<Result<ChangeSeq>>,
    ),
    /// One history transaction on the writer connection, never batched with an
    /// index command (SPEC-0002-R55, R59).
    History {
        request: history::HistoryRequest,
        reply: std::sync::mpsc::Sender<Result<history::HistoryEffect>>,
    },
    Shutdown,
}

/// The store. `Clone + Send + Sync`; cheap to clone.
#[derive(Clone)]
pub struct Store {
    /// Drops before the writer sender so the registry does not keep the writer
    /// thread alive (the thread holds `StoreInner`, never this guard).
    #[allow(dead_code)]
    registry_guard: Arc<history::RegistryGuard>,
    inner: Arc<StoreInner>,
    writer: WriterHandle,
    writer_thread: Arc<Mutex<Option<exit::WriterThread>>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Store")
            .field("commit_seq", &self.inner.commit_seq.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Open (or create) the store at `config.data_dir`.
    ///
    /// # Errors
    ///
    /// - `SchemaTooNew` / `UnrecognizedSchema` without writing to the database;
    /// - `MigrationFailed` when a forward step fails and rolls back;
    /// - `Corrupt { Database }` when the database is damaged, also by a page
    ///   that cannot be read. A marker then makes the next open check all pages
    ///   (SPEC-0006-R18). Also when a committed rebuild cannot be finished
    ///   (R82);
    /// - typed I/O and SQLite failures.
    pub fn open(config: StoreConfig, disk: Arc<dyn DiskSpace>) -> Result<Self> {
        Self::open_with(config, disk, TestHooks::default())
    }

    /// Open with injected test seams (fail points, external applier).
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_with(
        config: StoreConfig,
        disk: Arc<dyn DiskSpace>,
        hooks: TestHooks,
    ) -> Result<Self> {
        let data_dir = config.data_dir.clone();
        // One exit for all steps of the open, so that none reports damage its
        // own way.
        Self::open_steps(config, disk, hooks)
            .map_err(|error| checks::report_open_failure(&data_dir, error))
    }

    fn open_steps(
        config: StoreConfig,
        disk: Arc<dyn DiskSpace>,
        mut hooks: TestHooks,
    ) -> Result<Self> {
        let span = tracing::info_span!("store.open");
        let _entered = span.enter();
        let started = std::time::Instant::now();
        hooks = hooks_with_environment(hooks);
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
        // SPEC-0006 section 5.5 step 0, before anything else: a committed
        // rebuild is finished and the leftovers of one go.
        rebuild::settle(&config.data_dir, hooks.fail_point)?;
        // Looked up here, so that a lookup that fails has deleted nothing.
        let marked = checks::damage_marker_exists(&config.data_dir, hooks.fail_point)?;
        let index_dir = config.data_dir.join("index");
        std::fs::create_dir_all(index_dir.join("components"))
            .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
        let quarantine = config.data_dir.join("quarantine");
        if quarantine.exists() {
            let _ = std::fs::remove_dir_all(&quarantine);
        }
        std::fs::create_dir_all(config.data_dir.join("cache"))
            .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;

        let db_path = config.data_dir.join("seeky.db");
        if hooks.external.is_none() {
            hooks.external = Some(crate::flat_vector::applier(
                index_dir.clone(),
                db_path.clone(),
                !config.defer_checks,
            ));
        }
        let existed = db_path.is_file();
        // Check the clean-shutdown stamp BEFORE opening SQLite so we read the
        // unmodified file length, mtime, SQLite header, and WAL state.
        let clean_shutdown = existed && clean_shutdown_verified(&config.data_dir, &db_path);
        let step = std::time::Instant::now();
        let mut connection = open_write_connection(&db_path)?;
        tracing::info!(
            target: "seeky::startup",
            step = "store.open_write_connection",
            existed,
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        // The index of a newer Seeky is reported as newer, damaged or not, so
        // its version is read before any page check (SPEC-0006-R6, R18).
        let too_new = |found| seeky_core::StoreError::SchemaTooNew {
            found,
            supported: schema::LATEST_SCHEMA,
        };
        let found = schema::read_user_version(&connection)?;
        if found > schema::LATEST_SCHEMA {
            return Err(too_new(found));
        }
        // H1 finding F-3: an existing database is structurally checked before
        // the schema is trusted. When the previous run shut down cleanly, left
        // no non-empty WAL, and the file's size/mtime/header change counter
        // still match the recorded stamp, skip the full B-tree scan so cold
        // start stays within the R5 budget. Any crash, external edit,
        // truncation, or uncheckpointed WAL still runs full `PRAGMA quick_check(1)`.
        //
        // ADR-0096: a caller may defer the check. The open still runs it when
        // the last one found damage, before a migration, and when the file does
        // not match its own header. The steps from v14 on can wait
        // for the check, so they do not hold the open back (ADR-0097, ADR-0117).
        let owes_check = existed && (!clean_shutdown || marked);
        let pages_deferred = owes_check
            && config.defer_checks
            && !marked
            && read_db_stamp(&db_path).is_some()
            && schema::inspect_schema(&connection).is_ok_and(|state| {
                matches!(
                    state,
                    schema::SchemaState::Current
                        | schema::SchemaState::Older(
                            schema::EXTRACT_RECIPE_SCHEMA | schema::STATUS_ROWS_SCHEMA
                        )
                )
            });
        let lexical_deferred = owes_check && config.defer_checks;
        if existed {
            let step = std::time::Instant::now();
            if owes_check && !pages_deferred {
                if let Some(quick_checks) = &hooks.quick_checks {
                    quick_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                if lexical_deferred {
                    quick_check(&page_check::open(&db_path)?)?;
                } else {
                    quick_check(&connection)?;
                }
                checks::remove_damage_marker(&config.data_dir);
            }
            tracing::info!(
                target: "seeky::startup",
                step = "store.quick_check",
                skipped = !owes_check,
                deferred = pages_deferred,
                elapsed_ms = step.elapsed().as_millis() as u64,
            );
        }
        // Invalidate the stamp now that the database is open; a crash before
        // `Store::shutdown()` will leave no stamp and force `quick_check(1)` on
        // the next launch.
        remove_clean_shutdown_stamp(&config.data_dir);
        let step = std::time::Instant::now();
        let mut schema_state = schema::inspect_schema(&connection)?;
        match schema_state {
            schema::SchemaState::Current => apply_pragmas(&connection)?,
            schema::SchemaState::Empty => {
                // `page_size` and `auto_vacuum` are fixed before the first
                // table exists and before WAL mode creates the header.
                schema::create_latest_schema(&mut connection, &config.backends)?;
                apply_pragmas(&connection)?;
                schema_state = schema::SchemaState::Current;
            }
            schema::SchemaState::Older(version) if version >= schema::COMPACT_STORAGE_SCHEMA => {
                // ADR-0077 / SPEC-0006-R56 and ADR-0087 / SPEC-0006-R58:
                // forward-migrate v11+ stores in place without quarantining or
                // dropping user index rows.
                if version < schema::DOC_CONTEXT_SCHEMA {
                    schema::migrate_v11_to_v12(&mut connection)?;
                }
                if version < schema::LOSSY_REPLACEMENTS_SCHEMA {
                    schema::migrate_v12_to_v13(&mut connection)?;
                }
                // ADR-0091 / SPEC-0006-R59: extraction recipe stamps.
                if version < schema::EXTRACT_RECIPE_SCHEMA {
                    schema::migrate_v13_to_v14(&mut connection)?;
                }
                // The later steps follow below, or on the writer thread.
                apply_pragmas(&connection)?;
                schema_state = schema::SchemaState::Current;
                if version < schema::EXTRACT_RECIPE_SCHEMA {
                    tracing::info!(
                        target: "seeky::startup",
                        step = "store.schema_migrated",
                        from_version = version,
                        to_version = schema::EXTRACT_RECIPE_SCHEMA,
                        "store migrated in place"
                    );
                }
            }
            schema::SchemaState::Older(version) => {
                // ADR-0066 decision 1 as amended by the storage plan's D4: no
                // public release exists below v11 and the index is rebuildable,
                // so a pre-v11 store is deleted and recreated instead of being
                // kept aside. The connection must be closed before Windows will
                // delete the database file.
                drop(connection);
                schema::reset_incompatible_store(&config.data_dir)?;
                // The reset removed every derived directory; restore the empty
                // layout the store owns (SPEC-0006-R1, §4.1).
                std::fs::create_dir_all(index_dir.join("components"))
                    .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
                std::fs::create_dir_all(config.data_dir.join("cache"))
                    .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
                connection = open_write_connection(&db_path)?;
                schema::create_latest_schema(&mut connection, &config.backends)?;
                apply_pragmas(&connection)?;
                schema_state = schema::SchemaState::Current;
                tracing::warn!(
                    target: "seeky::startup",
                    step = "store.pre_release_schema_recreated",
                    from_version = version,
                    "pre-release store deleted and recreated at v11"
                );
            }
            schema::SchemaState::TooNew(found) => return Err(too_new(found)),
            schema::SchemaState::Unknown => {
                return Err(seeky_core::StoreError::UnrecognizedSchema);
            }
        }
        tracing::info!(
            target: "seeky::startup",
            step = "store.schema_and_pragmas",
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        // Retention finishes before the writer, readers, and watchers exist
        // (SPEC-0002-R54, R59). A failure aborts open.
        let step = std::time::Instant::now();
        let history_deleted_on_open = history::retain_on_open(&connection)?;
        tracing::info!(
            target: "seeky::startup",
            step = "store.history_retain",
            elapsed_ms = step.elapsed().as_millis() as u64,
        );

        let commit_seq = schema::read_commit_seq(&connection)?;
        let step = std::time::Instant::now();
        let _ = generations::verify_instances(
            &connection,
            &index_dir,
            commit_seq,
            !config.defer_checks,
        )?;
        tracing::info!(
            target: "seeky::startup",
            step = "store.verify_instances",
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        generations::sweep_external_components(&index_dir);
        // A kill can leave a long outbox, and the replay writes: it waits for a
        // deferred page check, as the two steps below do.
        if let Some(applier) = hooks.external.as_ref()
            && !pages_deferred
        {
            generations::apply_outbox(&connection, &index_dir, applier.as_ref(), &|| false)?;
        }
        // Recovery finishes any interrupted collection; a bad stored location
        // is reported by the explicit `CollectGarbage` command instead of
        // making the store unopenable (SPEC-0006 section 5.5). A fresh process
        // holds no snapshot, so every retired or abandoned generation qualifies
        // here.
        let step = std::time::Instant::now();
        if !pages_deferred && connection.execute_batch("BEGIN IMMEDIATE").is_ok() {
            if generations::collect_garbage(&connection, &index_dir, &|_| false, false).is_ok() {
                let _ = connection.execute_batch("COMMIT");
            } else {
                let _ = connection.execute_batch("ROLLBACK");
            }
        }
        tracing::info!(
            target: "seeky::startup",
            step = "store.collect_garbage",
            deferred = pages_deferred,
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        // Index rows an older build leaked when it deleted passages; counts
        // only, never content, go to the log.
        let step = std::time::Instant::now();
        let skip_prune = pages_deferred
            || (clean_shutdown && matches!(schema_state, schema::SchemaState::Current));
        let (pruned, rebuilt) = if skip_prune {
            (0, 0)
        } else {
            db::prune_dead_index_rows(&connection)?
        };
        tracing::info!(
            target: "seeky::startup",
            step = "store.prune_dead_index_rows",
            skipped = skip_prune,
            pruned,
            rebuilt,
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        if pruned > 0 || rebuilt > 0 {
            tracing::warn!(
                pruned_vectors = pruned,
                rebuilt_lexical = rebuilt,
                "store.open repaired index rows without a passage"
            );
        }
        // SPEC-0006-R63, R65: the status rows, once nothing else changes the
        // files here. They serve status only, so a full disk does not keep the
        // store closed; the writer tries again.
        let step = std::time::Instant::now();
        let rows = if pages_deferred {
            Ok(())
        } else {
            let first_step = config.defer_checks.then(|| hooks.counting.budget());
            status_rows::prepare_and_count(&connection, first_step)
        };
        tracing::info!(
            target: "seeky::startup",
            step = "store.status_rows",
            deferred = pages_deferred,
            elapsed_ms = step.elapsed().as_millis() as u64,
        );
        if let Err(error) = rows {
            checks::mark_if_damage(&config.data_dir, &error);
            if matches!(error, seeky_core::StoreError::Corrupt { .. }) {
                return Err(error);
            }
            tracing::warn!(
                target: "seeky::startup",
                error = %error,
                "the status rows could not be prepared; trying again later"
            );
        }
        let step = std::time::Instant::now();
        for generation in schema::generations_in_states(
            &connection,
            &[GenerationState::Active, GenerationState::Building],
        )? {
            let _ = generations::write_generation_file(&connection, &index_dir, generation.id);
        }
        // ADR-0095: publish the validated persisted memo of each active
        // lexical instance. A missing or stale memo costs one asynchronous
        // warm, never a vocabulary walk on this thread; the open stays
        // independent of the FTS term count.
        let high_df = high_df::HighDfCache::new(
            hooks.high_df_ratio.unwrap_or(high_df::HIGH_DF_RATIO),
            hooks
                .high_df_min_passages
                .unwrap_or(high_df::MIN_PASSAGES_FOR_PRUNING),
        )
        .with_scan_counter(hooks.high_df_scans.clone())
        .with_common_words_passages(
            hooks
                .common_words_passages
                .unwrap_or(high_df::COMMON_WORDS_PASSAGES),
        );
        let high_df_started = std::time::Instant::now();
        let loaded_memos = match high_df.load_persisted(&connection) {
            Ok(loaded) => loaded,
            Err(error) => {
                tracing::debug!(
                    target: "seeky::store",
                    error = %error,
                    "high-DF memo could not be read at open"
                );
                0
            }
        };
        // Hidden under the default `warn,seeky=info` filter; enable with
        // `SEEKY_LOG=seeky=debug` when investigating a slow open.
        tracing::debug!(
            target: "seeky::startup",
            step = "store.high_df_load",
            loaded_memos,
            elapsed_ms = high_df_started.elapsed().as_millis() as u64,
            "high-DF memos published at open"
        );
        let mut published = reader::build_snapshots(&connection)?;
        published.commit_seq = ChangeSeq(commit_seq);
        tracing::info!(
            target: "seeky::startup",
            step = "store.snapshots_and_total",
            snapshots_ms = step.elapsed().as_millis() as u64,
            total_ms = started.elapsed().as_millis() as u64,
        );

        let page_versions = schema::read_user_version(&connection)? >= schema::PAGE_VERSIONS_SCHEMA;
        let pause = Arc::new(writer::WritePause::default());
        let fail_sqlite_full = hooks.fail_point == Some(FailPoint::SqliteFull);
        let backend_counts = hooks.backend_counts.clone();
        let (sender, receiver) = std::sync::mpsc::sync_channel(config.writer_queue.max(1));
        let inner = Arc::new(StoreInner {
            readers: Arc::new(reader::ReaderPool::new(
                db_path.clone(),
                config.reader_pool_size.max(1),
            )),
            data_dir: config.data_dir.clone(),
            index_dir,
            disk,
            config,
            published: RwLock::new(Arc::new(published)),
            generation_readers: Arc::new(GenerationReaders::default()),
            commit_seq: AtomicU64::new(commit_seq),
            page_versions: AtomicBool::new(page_versions),
            job_queue_seq: AtomicU64::new(0),
            subscribers: Mutex::new(Vec::new()),
            commit_listeners: RwLock::default(),
            pause: pause.clone(),
            external: hooks.external.clone(),
            backend_counts,
            high_df,
            folded_filenames: names::NameTableCache::default(),
            hooks,
            checks: checks::Checks::new(pages_deferred, lexical_deferred),
            history_deleted: Arc::new(AtomicBool::new(history_deleted_on_open)),
            lexical_merge_due: AtomicBool::new(true),
            exit: Arc::new(exit::ExitSignal::default()),
        });
        inner
            .exit
            .watch(&mut connection)
            .map_err(error::sqlite_to_store_error)?;
        let writer = WriterHandle { sender, pause };
        let registry_guard = history::install(&inner, &writer, &db_path);
        let state = writer::writer_state(
            connection,
            commit_seq,
            fail_sqlite_full,
            inner.hooks.counting,
        );
        let thread_inner = inner.clone();
        let (running, done) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::Builder::new()
            .name("seeky-store-writer".to_string())
            .spawn(move || {
                let _running = running;
                if writer::run_writer(&thread_inner, &receiver, state) {
                    exit::finish_files(&thread_inner);
                }
            })
            .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
        Ok(Self {
            registry_guard,
            inner,
            writer,
            writer_thread: Arc::new(Mutex::new(Some(exit::WriterThread { handle, done }))),
        })
    }

    /// Build the missing or stale high-DF sets on the writer connection.
    ///
    /// The engine calls this after opening the store (ADR-0095). The call
    /// returns immediately; a search that arrives before the warm finishes
    /// runs unpruned (exact, only a slower `OR` walk for high-DF terms).
    /// Derived data only: a failure keeps the previous set and never fails an
    /// open or a commit.
    ///
    /// Does nothing while the page check is owed; the check asks again when it
    /// passes (SPEC-0006-R61).
    pub fn warm_high_df(&self) {
        let _ = self
            .writer
            .submit(WriteCommand::WarmHighDf { exact: false });
    }

    /// Checkpoint the database and refresh the clean-shutdown stamp (ADR-0095).
    ///
    /// The engine's idle scheduler calls this only when both indexer lanes are
    /// drained and no query or reconcile walk is active. The command returns
    /// through the writer; a busy checkpoint or a non-empty WAL leaves no
    /// stamp, so the next open still runs `quick_check`. The call returns
    /// immediately and never blocks the scheduler on a reader.
    pub fn request_clean_stamp(&self) {
        let _ = self.writer.submit(WriteCommand::StampClean);
    }

    /// Simulate an unclean termination without writing the stamp (tests).
    ///
    /// Drops the writer sender and joins the writer thread, exactly as a
    /// process kill leaves the database, but deterministically inside a test.
    #[doc(hidden)]
    pub fn simulate_crash_for_test(self) -> Result<()> {
        let Self {
            registry_guard,
            inner,
            writer,
            writer_thread,
        } = self;
        drop(registry_guard);
        inner.readers.close_idle();
        drop(writer);
        let thread = writer_thread
            .lock()
            .map_err(|_| seeky_core::StoreError::WriterClosed)?
            .take();
        if let Some(thread) = thread {
            thread
                .handle
                .join()
                .map_err(|_| seeky_core::StoreError::WriterClosed)?;
        }
        inner.readers.close_idle();
        Ok(())
    }

    /// A cheap clone of the writer handle.
    #[must_use]
    pub fn writer(&self) -> WriterHandle {
        self.writer.clone()
    }

    /// Pin the published generations without opening a SQLite transaction.
    ///
    /// A lease keeps a generation alive for as long as it lives, across any
    /// number of [`Store::read_leased`] snapshots and across a concurrent
    /// promotion. Dropping it releases the pin deterministically
    /// (SPEC-0002-R31, SPEC-0006-R37).
    ///
    /// # Errors
    ///
    /// `Corrupt { Database }` when the published-pointer lock is poisoned.
    pub fn lease(&self) -> Result<Arc<GenerationLease>> {
        let published =
            self.inner
                .published
                .read()
                .map_err(|_| seeky_core::StoreError::Corrupt {
                    component: seeky_core::StoreComponent::Database,
                })?;
        // Pin under the same lock a promotion takes to swap the pointer, so a
        // generation is never collected between the clone and the pin (R37).
        let pinned = self.inner.generation_readers.pin(&published);
        Ok(Arc::new(GenerationLease {
            generations: Arc::clone(&published),
            pinned,
            readers: Arc::clone(&self.inner.generation_readers),
        }))
    }

    /// Open one read snapshot of the generations a lease pinned (R11).
    ///
    /// The SQLite transaction is the last committed state when the snapshot
    /// opens; the generation set is the one the lease named. Hydration stays
    /// authoritative, so a unit the pinned index returns but the newer
    /// committed state no longer contains is dropped and counted (R11).
    ///
    /// # Errors
    ///
    /// A typed connection or transaction failure.
    pub fn read_leased(&self, lease: &Arc<GenerationLease>) -> Result<ReadSnapshot> {
        let connection = self.inner.readers.acquire()?;
        if let Err(error) = connection.execute_batch("BEGIN DEFERRED") {
            self.inner.readers.release(connection);
            return Err(error::sqlite_to_store_error(error));
        }
        let commit_seq = match crate::schema::read_commit_seq(&connection) {
            Ok(seq) => seq,
            Err(error) => {
                let _ = connection.execute_batch("ROLLBACK");
                self.inner.readers.release(connection);
                return Err(error);
            }
        };
        Ok(ReadSnapshot::new(
            connection,
            self.inner.readers.clone(),
            Arc::clone(lease),
            &self.inner.index_dir,
            self.inner.backend_counts.clone(),
            &self.inner.high_df,
            commit_seq,
            &self.inner.folded_filenames,
        ))
    }

    /// Read snapshots that are open now, so that a test can see that a search
    /// holds none (SPEC-0002-R31; not a public contract).
    #[doc(hidden)]
    #[must_use]
    pub fn open_snapshots(&self) -> usize {
        self.inner.readers.open_snapshots.load(Ordering::Relaxed)
    }

    /// Monotonic counter bumped whenever job-queue membership or ordering
    /// changes (`EnqueueJobs`, `DeferJob`, `FinishJob`, removals, root pruning).
    #[must_use]
    pub fn job_queue_seq(&self) -> u64 {
        self.inner.job_queue_seq.load(Ordering::Acquire)
    }

    /// Unit count the high-DF set of one lexical instance was built at, when a
    /// set exists (ADR-0070 test/diagnostic seam; not a public contract).
    #[doc(hidden)]
    #[must_use]
    pub fn high_df_cached_units(&self, instance_id: i64) -> Option<u64> {
        self.inner.high_df.cached_units(instance_id)
    }

    /// Open one read snapshot of the last committed state (R11).
    ///
    /// The lease and the SQLite transaction are taken together: the generation
    /// set the snapshot names is the one committed at its first read, never a
    /// newer generation paired with an older index or the reverse.
    ///
    /// # Errors
    ///
    /// A typed connection or transaction failure.
    pub fn read(&self) -> Result<ReadSnapshot> {
        let span = tracing::info_span!("store.read");
        let _entered = span.enter();
        // A writer publishes after it commits, so a commit that lands between
        // the lease and the transaction's first read makes the two disagree.
        // Back off gently instead of busy-spinning, and bound the wait so a
        // broken publisher can never livelock readers forever.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut attempts = 0_u32;
        loop {
            let lease = self.lease()?;
            let connection = self.inner.readers.acquire()?;
            if let Err(error) = connection.execute_batch("BEGIN DEFERRED") {
                self.inner.readers.release(connection);
                return Err(error::sqlite_to_store_error(error));
            }
            match crate::schema::read_commit_seq(&connection) {
                Ok(committed) if committed == lease.commit_seq().0 => {
                    return Ok(ReadSnapshot::new(
                        connection,
                        self.inner.readers.clone(),
                        lease,
                        &self.inner.index_dir,
                        self.inner.backend_counts.clone(),
                        &self.inner.high_df,
                        committed,
                        &self.inner.folded_filenames,
                    ));
                }
                Ok(_) => {
                    let _ = connection.execute_batch("ROLLBACK");
                    self.inner.readers.release(connection);
                    attempts = attempts.saturating_add(1);
                    if std::time::Instant::now() >= deadline {
                        return Err(StoreError::Corrupt {
                            component: StoreComponent::Database,
                        });
                    }
                    if attempts <= 4 {
                        std::thread::yield_now();
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                }
                Err(error) => {
                    let _ = connection.execute_batch("ROLLBACK");
                    self.inner.readers.release(connection);
                    return Err(error);
                }
            }
        }
    }

    /// Per-channel generation status with unit counts and no paths.
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn generation_status(&self) -> Result<Vec<GenerationStatus>> {
        let connection = self.inner.readers.acquire()?;
        let result = report::generation_status_of(&connection);
        self.inner.readers.release(connection);
        result
    }

    /// Semantic coverage of the active text generation, per root
    /// (SPEC-0013-R19).
    ///
    /// Exact counts that the writer keeps per root (SPEC-0006-R64): passages in
    /// the generation's chunking and passages that carry a vector for it, with
    /// `1.0` for a root that has nothing to embed and `0.0` with no generation
    /// when no model has been installed yet, or `counting` while the files are
    /// counted. It scans no passage, opens no index backend, and returns no root
    /// path, so a status poll stays cheap.
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn root_coverage(&self) -> Result<Vec<seeky_core::RootCoverage>> {
        let connection = self.inner.readers.acquire()?;
        // One transaction, so that the counts belong to one commit.
        let result = connection
            .unchecked_transaction()
            .map_err(error::sqlite_to_store_error)
            .and_then(|snapshot| status_rows::root_coverage(&snapshot, &ChannelId::text()));
        self.inner.readers.release(connection);
        result
    }

    /// The last committed writer sequence, without a SQLite read.
    #[must_use]
    pub fn commit_seq(&self) -> ChangeSeq {
        ChangeSeq(self.inner.commit_seq.load(Ordering::Acquire))
    }

    /// Whether the store can say from which version of a file a page was read
    /// (schema 16, SPEC-0006-R80). While it cannot, the upgrade waits for the
    /// page check or for a failed step to be tried again, and
    /// [`StorageEvent::PageVersionsReady`] says when it is done: subscribe
    /// first, then ask.
    #[must_use]
    pub fn page_versions_known(&self) -> bool {
        self.inner.page_versions.load(Ordering::SeqCst)
    }

    /// Bytes per component and unit counts per generation (R14).
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn storage_report(&self) -> Result<StorageReport> {
        let connection = self.inner.readers.acquire()?;
        let result = report::storage_report(&connection, &self.inner.data_dir);
        self.inner.readers.release(connection);
        result
    }

    /// End the write pause of a full disk (R15). A commit that began before this
    /// call and is refused after it does not pause the writes again.
    ///
    /// # Errors
    ///
    /// Never fails today; the signature is the spec's.
    pub fn resume_writes(&self) -> Result<()> {
        self.inner.pause.resume();
        Ok(())
    }

    /// Whether a full disk paused the writes, until [`Self::resume_writes`] (R15).
    #[must_use]
    pub fn writes_paused(&self) -> bool {
        self.inner.pause.is_on()
    }

    /// Free bytes on the volume of the data directory.
    ///
    /// # Errors
    ///
    /// The I/O failure of the probe.
    pub fn free_bytes(&self) -> std::io::Result<u64> {
        self.inner.disk.free_bytes()
    }

    /// The least free bytes with which a generation is built (R39).
    #[must_use]
    pub fn min_free_bytes(&self) -> u64 {
        self.inner.config.min_free_bytes
    }

    /// Typed store events (full disk, low disk, invalid instance, state change).
    #[must_use]
    pub fn subscribe(&self) -> Receiver<StorageEvent> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.subscribe_with(move |event| sender.send(event.clone()).is_ok());
        receiver
    }

    /// Hand every typed store event to `subscriber`, on the writer thread, until
    /// it returns `false`.
    pub fn subscribe_with(&self, subscriber: impl Fn(&StorageEvent) -> bool + Send + 'static) {
        if let Ok(mut subscribers) = self.inner.subscribers.lock() {
            subscribers.push(Box::new(subscriber));
        }
    }

    /// Call `listener` at both steps of every index commit, on the writer thread:
    /// it must return at once. History writes are not index commits.
    pub fn on_commit(&self, listener: impl Fn(CommitStep) + Send + Sync + 'static) {
        if let Ok(mut listeners) = self.inner.commit_listeners.write() {
            listeners.push(Box::new(listener));
        }
    }

    /// Take a text build into use, and return whether it serves now: `false` when it
    /// is not complete. The indexing does the same on its own and can be first.
    fn promote_text(&self, building: GenerationId) -> Result<bool> {
        match self.writer.submit(WriteCommand::Promote(building))?.wait() {
            Ok(_) => Ok(true),
            Err(StoreError::GenerationConflict(
                GenerationConflict::BelowCoverage(_) | GenerationConflict::NotCaughtUp(_),
            )) => Ok(false),
            Err(error) => {
                let status = self.generation_status()?;
                let mut text = status.iter().filter(|s| s.channel == ChannelId::text());
                if text.any(|status| status.active == Some(building)) {
                    Ok(true)
                } else {
                    Err(error)
                }
            }
        }
    }

    /// Ensure the text channel serves `recipe`, starting a background build when
    /// the recipe differs from the active generation (SPEC-0006 §5.3, R38, R40).
    ///
    /// - The active generation already recording this recipe is returned and
    ///   nothing is started; a `building` one of another recipe is abandoned
    ///   (R38). A provider or precision change inside one parity group leaves
    ///   `space_key` unchanged, so it lands here (R40).
    /// - A `building` generation recording this recipe is a resumed build: it is
    ///   promoted if it already passes R35, and otherwise the active generation
    ///   keeps serving while the build continues (the caller drives it).
    /// - Any other recipe starts a new generation, abandoning an existing
    ///   `building` one (R38) and refusing a build that cannot fit the volume
    ///   (R39); a first model after a lexical-only start is promoted at once
    ///   because every component it shares already covers the active one.
    ///
    /// # Errors
    ///
    /// Typed writer or generation conflicts; a refused promotion that is not
    /// `BelowCoverage`/`NotCaughtUp` is returned, not hidden.
    pub fn ensure_text_generation(&self, recipe: GenerationRecipe) -> Result<GenerationId> {
        let requested = generations::recipe_key(&recipe)?;
        let status = self.generation_status()?;
        let text = status
            .iter()
            .find(|status| status.channel == ChannelId::text());
        let active = text.and_then(|status| status.active);
        let building = text.and_then(|status| status.building);
        let active_recipe = text.and_then(|status| status.active_recipe_key.as_deref());
        let building_recipe = text.and_then(|status| status.building_recipe_key.as_deref());

        if let Some(active) = active
            && active_recipe == Some(requested.as_str())
        {
            let other = building.filter(|_| building_recipe != Some(requested.as_str()));
            let Some(building) = other else {
                return Ok(active);
            };
            match self.writer.submit(WriteCommand::Abandon(building))?.wait() {
                Ok(_) => {
                    self.writer.submit(WriteCommand::CollectGarbage)?.wait()?;
                    return Ok(active);
                }
                // The build ended meanwhile, so another generation serves now.
                Err(StoreError::GenerationConflict(GenerationConflict::NotBuilding(_))) => {
                    return self.ensure_text_generation(recipe);
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(building) = building
            && building_recipe == Some(requested.as_str())
        {
            // Resume: a build that already covers the active generation can be
            // switched now; one that does not keeps the active generation in
            // place until the manager reports the last unit.
            if self.promote_text(building)? {
                return Ok(building);
            }
            return active.ok_or(StoreError::GenerationConflict(
                GenerationConflict::NoActive(ChannelId::text()),
            ));
        }
        self.writer
            .submit(WriteCommand::BeginGeneration(recipe))?
            .wait()?;
        let status = self.generation_status()?;
        let building = status
            .iter()
            .find(|status| status.channel == ChannelId::text())
            .and_then(|status| status.building);
        if let Some(building) = building {
            // A build that is not complete yet stays in the background; the
            // active generation keeps answering every query meanwhile.
            if self.promote_text(building)? {
                return Ok(building);
            }
        }
        if let Some(active) = active {
            return Ok(active);
        }
        self.read()?
            .text()
            .map(|generation| generation.generation)
            .ok_or(StoreError::GenerationConflict(
                GenerationConflict::NoActive(ChannelId::text()),
            ))
    }

    /// Ensure the text channel serves `routing`'s analyzer (SPEC-0008-R16).
    ///
    /// The recipe of the build, or else of the active generation, is read back
    /// and only its `lexical` member is replaced, so the call changes nothing
    /// else: the embedding space, chunking, filename, and vector components stay
    /// the same and the rebuild is lexical-only, with every vector reused from the
    /// embedding cache. Routing to [`AnalyzerRouting::DEFAULT`] on an
    /// already-neutral generation starts no build at all, so the as-built store is
    /// byte-identical, and the build of a new model that has the analyzer goes on.
    ///
    /// # Errors
    ///
    /// Typed store errors; `NotFound(Generation)` when the text channel has no
    /// active generation, which bootstrap never produces.
    pub fn ensure_text_analyzer(&self, routing: AnalyzerRouting) -> Result<GenerationId> {
        let mut recipe = self
            .read()?
            .text_generation_recipe()?
            .ok_or(StoreError::NotFound(EntityKind::Generation))?;
        recipe.lexical = Some(routing.backend_choice());
        self.ensure_text_generation(recipe)
    }

    /// Replay outbox rows above each external instance's `applied_through`
    /// (SPEC-0006-R17).
    ///
    /// # Errors
    ///
    /// Typed failures of the external applier.
    pub fn replay_outbox(&self) -> Result<()> {
        if self.inner.external.is_none() {
            return Ok(());
        }
        self.writer
            .submit(WriteCommand::ReplayOutbox)?
            .wait()
            .map(|_| ())
    }

    /// Rebuild every invalid external vector instance from SQLite
    /// (SPEC-0006-R19). Idempotent; a no-op without an external backend.
    ///
    /// # Errors
    ///
    /// The typed rebuild failure of the external applier.
    pub fn rebuild_invalid_instances(&self) -> Result<()> {
        if self.inner.external.is_none() {
            return Ok(());
        }
        self.writer
            .submit(WriteCommand::RebuildInvalidExternal)?
            .wait()
            .map(|_| ())
    }

    /// Rewrite `GENERATION.json` for every live generation.
    ///
    /// Public for recovery tests and WP-3.7 tooling; it writes only inside
    /// `index/` and contains no path or content (SPEC-0006-R1, R13).
    #[doc(hidden)]
    pub fn refresh_manifests(&self) -> Result<()> {
        let connection = self.inner.readers.acquire()?;
        let result = (|| {
            for generation in schema::generations_in_states(
                &connection,
                &[GenerationState::Active, GenerationState::Building],
            )? {
                generations::write_generation_file(
                    &connection,
                    &self.inner.index_dir,
                    generation.id,
                )?;
            }
            Ok(())
        })();
        self.inner.readers.release(connection);
        result
    }

    /// Move a corrupt database aside and create an empty store (R18).
    ///
    /// # Errors
    ///
    /// A typed I/O failure while moving or creating.
    pub fn quarantine_and_recreate(config: &StoreConfig) -> Result<()> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
        let quarantine = config.data_dir.join("quarantine");
        std::fs::create_dir_all(&quarantine)
            .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
        let stamp = seeky_core::now_secs();
        let database = config.data_dir.join("seeky.db");
        for suffix in ["", "-wal", "-shm"] {
            let source = config.data_dir.join(format!("seeky.db{suffix}"));
            if source.exists() {
                let target = quarantine.join(format!("{stamp}-seeky.db{suffix}"));
                std::fs::rename(&source, &target)
                    .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
            }
        }
        let index_dir = config.data_dir.join("index");
        crate::flat_vector::invalidate_snapshot_cache_under(&index_dir);
        if index_dir.exists() {
            std::fs::remove_dir_all(&index_dir)
                .map_err(|error| seeky_core::StoreError::Io(error.kind()))?;
        }
        remove_clean_shutdown_stamp(&config.data_dir);
        checks::remove_damage_marker(&config.data_dir);
        let mut connection = open_write_connection(&database)?;
        schema::create_latest_schema(&mut connection, &config.backends)?;
        apply_pragmas(&connection)?;
        Ok(())
    }

    /// Apply every queued command and end the writer, however long that takes.
    ///
    /// # Errors
    ///
    /// A typed join or channel failure.
    pub fn shutdown(self) -> Result<()> {
        self.close(None).map(|_| ())
    }

    /// End the writer: wait for `grace`, then stop it (ADR-0099,
    /// SPEC-0006-R68). Returns no later than 5 s after the stop.
    ///
    /// # Errors
    ///
    /// A typed join or channel failure.
    pub fn shutdown_within(self, grace: std::time::Duration) -> Result<StoreShutdown> {
        self.close(Some(grace))
    }

    fn close(&self, grace: Option<std::time::Duration>) -> Result<StoreShutdown> {
        self.cancel_deferred_checks();
        // Close idle readers before stopping the writer so SQLite can cleanly
        // checkpoint and remove the WAL when the last connection closes.
        self.inner.readers.close_idle();
        let writer_thread = || {
            self.writer_thread
                .lock()
                .map_err(|_| seeky_core::StoreError::WriterClosed)
        };
        let Some(thread) = writer_thread()?.take() else {
            // Another clone of this store closed it.
            return Ok(StoreShutdown::Drained);
        };
        if let Some(grace) = grace {
            if !self.end_writer(&thread, grace) {
                *writer_thread()? = Some(thread);
                remove_clean_shutdown_stamp(&self.inner.data_dir);
                return Ok(StoreShutdown::StillRunning);
            }
        } else {
            let _ = self.writer.sender.send(StoreMessage::Shutdown);
        }
        thread
            .handle
            .join()
            .map_err(|_| seeky_core::StoreError::WriterClosed)?;
        self.inner.folded_filenames.clear();
        crate::flat_vector::invalidate_snapshot_cache_under(&self.inner.data_dir.join("index"));
        // The stamp says "checked", not only "closed" (ADR-0096).
        if self.inner.checks.settled() {
            write_clean_shutdown_stamp(&self.inner.data_dir, &self.inner.data_dir.join("seeky.db"));
        } else {
            remove_clean_shutdown_stamp(&self.inner.data_dir);
        }
        Ok(if self.inner.exit.stopping() {
            StoreShutdown::Stopped
        } else {
            StoreShutdown::Drained
        })
    }

    /// Whether the writer thread ended in time.
    fn end_writer(&self, thread: &exit::WriterThread, grace: std::time::Duration) -> bool {
        const QUEUE_RETRY: std::time::Duration = std::time::Duration::from_millis(5);
        let stop_at = std::time::Instant::now() + grace;
        let give_up_at = stop_at + self.inner.hooks.stop_limit.unwrap_or(exit::STOP_LIMIT);
        let mut asked = false;
        loop {
            // A full queue must not hold up the exit.
            asked = asked
                || !matches!(
                    self.writer.sender.try_send(StoreMessage::Shutdown),
                    Err(std::sync::mpsc::TrySendError::Full(_))
                );
            let now = std::time::Instant::now();
            let next = if now < stop_at {
                stop_at
            } else {
                self.inner.exit.stop();
                give_up_at
            };
            if now >= give_up_at {
                return false;
            }
            let wait = if asked { next - now } else { QUEUE_RETRY };
            if thread.done.recv_timeout(wait)
                == Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            {
                return true;
            }
        }
    }

    /// Release idle reader connections (unmapping their SQLite mmap views and
    /// freeing their 16 MB page caches) and run `PRAGMA shrink_memory` on the
    /// single writer connection under memory pressure (ADR-0071, SPEC-0007-R50).
    ///
    /// Leaves `READER_MMAP_BYTES` (1 GiB, ADR-0066) untouched for subsequent
    /// search queries and never blocks concurrent readers.
    pub fn relieve_memory_pressure(&self) {
        self.inner.folded_filenames.clear();
        self.inner.readers.close_idle();
        if let Ok(pending) = self.writer().submit(WriteCommand::ShrinkMemory) {
            let _ = pending.wait();
        }
    }
}

fn hooks_with_environment(mut hooks: TestHooks) -> TestHooks {
    if let Some(value) = seeky_core::measurement_variable("SEEKY_HIGH_DF_RATIO")
        && let Ok(ratio) = value.parse::<f64>()
    {
        hooks.high_df_ratio = Some(ratio);
    }
    if let Some(value) = seeky_core::measurement_variable("SEEKY_HIGH_DF_MIN_PASSAGES")
        && let Ok(passages) = value.parse::<u64>()
    {
        hooks.high_df_min_passages = Some(passages);
    }
    let Some(value) = seeky_core::development_variable("SEEKY_STORE_FAIL_POINT") else {
        return hooks;
    };
    hooks.fail_point = match value.to_str() {
        Some("before_commit") => Some(FailPoint::BeforeCommit),
        Some("after_sqlite_commit") => Some(FailPoint::AfterSqliteCommit),
        Some("sqlite_full") => Some(FailPoint::SqliteFull),
        Some("migration_step") => Some(FailPoint::MigrationStep),
        Some("during_gc") => Some(FailPoint::DuringGarbageCollection),
        _ => hooks.fail_point,
    };
    hooks
}

/// Open the only write connection and validate the database header before any
/// pragma that could write (R6, R18).
fn open_write_connection(path: &Path) -> Result<Connection> {
    let connection = Connection::open(path).map_err(error::sqlite_to_store_error)?;
    connection
        .execute_batch("PRAGMA busy_timeout=5000;")
        .map_err(error::sqlite_to_store_error)?;
    // Header read: a corrupt or not-a-database file fails here, untouched.
    connection
        .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
        .map_err(error::sqlite_to_store_error)?;
    Ok(connection)
}

/// SQLite's fast structural check of an existing database.
///
/// `quick_check(1)` stops after the first error. Any non-`ok` result, and any
/// SQLite failure raised while checking, is a corrupt database (§5.2; H1
/// finding F-3); the caller may then quarantine and recreate it.
fn quick_check(connection: &Connection) -> Result<()> {
    let result: String = connection
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(error::sqlite_to_store_error)?;
    if result == "ok" {
        Ok(())
    } else {
        Err(seeky_core::StoreError::Corrupt {
            component: seeky_core::StoreComponent::Database,
        })
    }
}

/// Sidecar stamp written by [`Store::shutdown`] and consumed by [`Store::open`]
/// so a verified clean shutdown can skip the full B-tree `PRAGMA quick_check(1)`
/// scan on cold start (SPEC-0006 R5).
const CLEAN_SHUTDOWN_FILE: &str = ".clean-shutdown";

/// SQLite 3 database header magic (first 16 bytes of page 1).
const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CleanShutdownStamp {
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    change_counter: u32,
    schema_version: u32,
}

impl CleanShutdownStamp {
    fn encode(self) -> String {
        format!(
            "v2 {} {} {} {} {}\n",
            self.len, self.mtime_secs, self.mtime_nanos, self.change_counter, self.schema_version
        )
    }

    fn decode(text: &str) -> Option<Self> {
        let mut parts = text.split_whitespace();
        if parts.next()? != "v2" {
            return None;
        }
        let len = parts.next()?.parse().ok()?;
        let mtime_secs = parts.next()?.parse().ok()?;
        let mtime_nanos = parts.next()?.parse().ok()?;
        let change_counter = parts.next()?.parse().ok()?;
        let schema_version = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            len,
            mtime_secs,
            mtime_nanos,
            change_counter,
            schema_version,
        })
    }
}

fn clean_shutdown_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CLEAN_SHUTDOWN_FILE)
}

pub(crate) fn has_non_empty_wal(db_path: &Path) -> bool {
    let mut wal = db_path.as_os_str().to_os_string();
    wal.push("-wal");
    std::fs::metadata(PathBuf::from(wal)).is_ok_and(|meta| meta.len() > 0)
}

/// Read the unmodified SQLite 100-byte header and file metadata, verifying the
/// magic bytes, page size, and declared page count against the file length.
fn read_db_stamp(db_path: &Path) -> Option<CleanShutdownStamp> {
    use std::io::Read;
    let mut file = std::fs::File::open(db_path).ok()?;
    let metadata = file.metadata().ok()?;
    let len = metadata.len();
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let mut header = [0u8; 100];
    file.read_exact(&mut header).ok()?;
    if &header[0..16] != SQLITE_HEADER_MAGIC {
        return None;
    }
    let raw_page_size = u16::from_be_bytes([header[16], header[17]]);
    let page_size: u64 = if raw_page_size == 1 {
        65_536
    } else {
        u64::from(raw_page_size)
    };
    if !(512..=65_536).contains(&page_size) || !page_size.is_power_of_two() {
        return None;
    }
    let change_counter = u32::from_be_bytes([header[24], header[25], header[26], header[27]]);
    let schema_version = u32::from_be_bytes([header[60], header[61], header[62], header[63]]);
    let page_count = u32::from_be_bytes([header[28], header[29], header[30], header[31]]);
    if page_count > 0 {
        let expected_min = page_size.checked_mul(u64::from(page_count))?;
        if len < expected_min || !len.is_multiple_of(page_size) {
            return None;
        }
    }
    Some(CleanShutdownStamp {
        len,
        mtime_secs: modified.as_secs(),
        mtime_nanos: modified.subsec_nanos(),
        change_counter,
        schema_version,
    })
}

pub(crate) fn clean_shutdown_verified(data_dir: &Path, db_path: &Path) -> bool {
    if has_non_empty_wal(db_path) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(clean_shutdown_path(data_dir)) else {
        return false;
    };
    let Some(saved) = CleanShutdownStamp::decode(&text) else {
        return false;
    };
    let Some(current) = read_db_stamp(db_path) else {
        return false;
    };
    // A clean stop at v14 or v15 counts (SPEC-0006-R60): the later steps need
    // no page check then.
    saved == current
        && (schema::EXTRACT_RECIPE_SCHEMA..=schema::LATEST_SCHEMA).contains(&current.schema_version)
}

pub(crate) fn write_clean_shutdown_stamp(data_dir: &Path, db_path: &Path) {
    if has_non_empty_wal(db_path) {
        remove_clean_shutdown_stamp(data_dir);
        return;
    }
    let Some(stamp) = read_db_stamp(db_path) else {
        remove_clean_shutdown_stamp(data_dir);
        return;
    };
    let _ = std::fs::write(clean_shutdown_path(data_dir), stamp.encode());
}

pub(crate) fn remove_clean_shutdown_stamp(data_dir: &Path) {
    let _ = std::fs::remove_file(clean_shutdown_path(data_dir));
}

/// Journal and durability pragmas, applied only to a database this build may
/// write to.
fn apply_pragmas(connection: &Connection) -> Result<()> {
    connection
        .execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA wal_autocheckpoint=1000;
             PRAGMA journal_size_limit=67108864;
             PRAGMA foreign_keys=ON;
             PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-32000;",
        )
        .map_err(error::sqlite_to_store_error)?;
    Ok(())
}

pub(crate) fn hash_key(bytes: &[u8]) -> String {
    generations::hash_key(bytes)
}

/// Lowercase hex blake3 of `bytes`; the hash the store records for keys and
/// file checksums. Exposed for tests that build a synthetic manifest.
#[doc(hidden)]
#[must_use]
pub fn blake3_hex(bytes: &[u8]) -> String {
    generations::hash_key(bytes)
}

pub(crate) fn lexical_table_name(instance_id: i64) -> String {
    db::lexical_table_name(instance_id)
}

pub(crate) fn lexical_build_key(chunking_key: &str, choice: &BackendChoice) -> Result<String> {
    generations::lexical_build_key(chunking_key, choice)
}

pub(crate) fn filename_build_key(choice: &BackendChoice) -> Result<String> {
    generations::filename_build_key(choice)
}

pub(crate) fn now_secs() -> i64 {
    seeky_core::now_secs()
}

/// Rebuild and publish the generation snapshots after a commit.
///
/// The pointer is replaced once, so every reader sees either the whole old
/// generation set or the whole new one (SPEC-0006-R35). Collection is gated by
/// the per-generation reader pins, not by this pointer (R37).
pub(crate) fn publish(inner: &StoreInner, connection: &Connection, commit_seq: u64) {
    let Ok(mut snapshots) = reader::build_snapshots(connection) else {
        return;
    };
    snapshots.commit_seq = ChangeSeq(commit_seq);
    if let Ok(mut slot) = inner.published.write() {
        *slot = Arc::new(snapshots);
    }
}

#[cfg(test)]
mod memory_relief_tests {
    use super::*;

    // ADR-0071, SPEC-0007-R50
    #[test]
    fn store_relieve_memory_pressure_closes_idle_readers_and_shrinks_writer() {
        let dir = std::env::temp_dir().join(format!(
            "seeky-store-relief-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let store = Store::open(
            StoreConfig::new(dir.join("seeky.db")),
            Arc::new(VolumeDiskSpace::new(&dir)),
        )
        .expect("open store");
        // Acquire and drop a reader so one connection sits idle in ReaderPool.
        let before_seq = {
            let snap = store.read().expect("read snapshot");
            snap.commit_seq()
        };
        assert!(
            store.inner.readers.idle_count() >= 1,
            "reader pool should hold an idle connection before relief"
        );

        store.relieve_memory_pressure();

        assert_eq!(
            store.inner.readers.idle_count(),
            0,
            "relief must close idle readers to unmap SQLite reader views"
        );
        // Subsequent reads keep working and commit_seq did not advance.
        let after_seq = store.read().expect("read after relief").commit_seq();
        assert_eq!(before_seq, after_seq);
        let _ = store.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folded_filename_cache_respects_snapshot_isolation_and_memory_relief() {
        // SPEC-0006-R21 / ADR-0083 Decision 5: a snapshot pinned before a write
        // never observes the newer file, a newer snapshot does, and
        // `relieve_memory_pressure` drops the cached folded filename table.
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(
            StoreConfig::new(dir.path().join("data")),
            Arc::new(VolumeDiskSpace::new(dir.path())),
        )
        .expect("open store");
        let defaults = BackendDefaults::default();
        store
            .ensure_text_generation(GenerationRecipe {
                format: GenerationRecipe::FORMAT,
                channel: seeky_core::ChannelId::text(),
                space: None,
                chunking_key: Some(TEXT_CHUNKING_KEY.to_string()),
                lexical: Some(BackendChoice {
                    backend: "fts5".to_string(),
                    backend_version: 1,
                    config: DEFAULT_ANALYZER_CONFIG.to_string(),
                }),
                filename: Some(defaults.filename),
                vectors: Vec::new(),
            })
            .expect("generation");
        let root_path = dir.path().join("corpus");
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().to_string(),
            })
            .expect("add root")
            .wait()
            .expect("wait root");
        let root_id = store
            .read()
            .expect("read")
            .get_root_by_path(&root_path.to_string_lossy())
            .expect("get root")
            .expect("root")
            .id;

        let commit = |rel: &str, title: &str| {
            let file = FileRecord {
                root_id: root_id.clone(),
                path: root_path.join(rel),
                title: title.to_string(),
                ext: "pdf".to_string(),
                size: 4,
                modified: 1_700_000_000,
                modified_ns: 1_700_000_000_000_000_000,
                file_key: None,
                language: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: String::new(),
            };
            let passage = PassageRecord {
                ordinal: 0,
                text: "body".to_string(),
                page: None,
                start: 0,
                end: 4,
                token_len: None,
                locator: None,
                heading_path: None,
            };
            store
                .writer()
                .submit(WriteCommand::CommitFile {
                    file,
                    passages: vec![passage],
                    jobs_done: Vec::new(),
                })
                .expect("submit")
                .wait()
                .expect("wait");
        };

        commit("first.pdf", "alpha report");
        let old_snap = store.read().expect("old snap");
        let old_hits = old_snap
            .filename()
            .expect("filename")
            .expect("ready")
            .search(
                &seeky_core::FilenameQuery::scored("report"),
                seeky_core::UnitFilter::All,
                10,
            )
            .expect("old search")
            .files;
        assert_eq!(old_hits.len(), 1);
        assert!(store.inner.folded_filenames.is_populated());

        commit("second.pdf", "beta report");
        let new_snap = store.read().expect("new snap");
        let new_hits = new_snap
            .filename()
            .expect("filename")
            .expect("ready")
            .search(
                &seeky_core::FilenameQuery::scored("report"),
                seeky_core::UnitFilter::All,
                10,
            )
            .expect("new search")
            .files;
        assert_eq!(new_hits.len(), 2);

        // Old snapshot still sees only its committed state (1 file), even after
        // the cache holds the newer commit_seq.
        let old_hits_again = old_snap
            .filename()
            .expect("filename")
            .expect("ready")
            .search(
                &seeky_core::FilenameQuery::scored("report"),
                seeky_core::UnitFilter::All,
                10,
            )
            .expect("old search again")
            .files;
        assert_eq!(old_hits_again.len(), 1);

        drop(old_snap);
        drop(new_snap);
        store.relieve_memory_pressure();
        assert!(
            !store.inner.folded_filenames.is_populated(),
            "memory relief must drop the cached folded filename table"
        );
        let _ = store.shutdown();
    }
}
