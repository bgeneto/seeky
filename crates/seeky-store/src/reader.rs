//! Reader pool, read snapshots, and the published generation snapshots
//! (SPEC-0006 section 5.2, R7, R9, R11, R19, R28).
//!
//! Readers are `query_only` connections. A [`ReadSnapshot`] starts one deferred
//! read transaction and clones the published `GenerationSnapshot` of every
//! channel; the published pointer is replaced under a short-lived `RwLock` and
//! never held across I/O. Hydration is authoritative: an index hit whose unit
//! is absent from the snapshot's transaction is dropped and counted.

use crate::db::{self, FileView, NoTextRecord, PassageView};
use crate::error::sqlite_to_store_error;
use crate::index::{BackendOpenCounts, GenerationIndexes, SharedConnection};
use crate::names;
use crate::{PublishedSnapshots, Result, StoreError};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use seeky_core::{
    CancelToken, ChangeSeq, ChannelId, ChunkContext, CopyGroup, Coverage, FileId, FileSet,
    FilenameIndex, FilenameQuery, GenerationId, GenerationRecipe, Hydration, IndexKind,
    LexicalIndex, MetadataFilter, Metric, Modality, PassageId, ResolvedFilter, Root,
    StoreComponent, UnavailableReason, UnitPlace, UnitRef, VectorIndex,
};
use std::collections::HashMap;

/// A pool of read-only connections.
pub(crate) struct ReaderPool {
    path: std::path::PathBuf,
    idle: std::sync::Mutex<Vec<Connection>>,
    max_idle: usize,
    /// Read snapshots that are open now (SPEC-0002-R31).
    pub(crate) open_snapshots: std::sync::atomic::AtomicUsize,
}

impl ReaderPool {
    pub(crate) fn new(path: std::path::PathBuf, max_idle: usize) -> Self {
        Self {
            path,
            idle: std::sync::Mutex::new(Vec::new()),
            max_idle,
            open_snapshots: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Take one connection: an idle one, or a fresh read-only one.
    pub(crate) fn acquire(&self) -> Result<Connection> {
        if let Ok(mut idle) = self.idle.lock()
            && let Some(connection) = idle.pop()
        {
            return Ok(connection);
        }
        open_reader(&self.path)
    }

    /// Return a connection to the pool, ignoring poison.
    pub(crate) fn release(&self, connection: Connection) {
        if let Ok(mut idle) = self.idle.lock()
            && idle.len() < self.max_idle.max(1)
        {
            idle.push(connection);
        }
    }

    /// Close all idle pooled connections so SQLite can checkpoint the WAL on
    /// clean shutdown.
    pub(crate) fn close_idle(&self) {
        if let Ok(mut idle) = self.idle.lock() {
            idle.clear();
        }
    }

    #[cfg(test)]
    pub(crate) fn idle_count(&self) -> usize {
        self.idle.lock().map_or(0, |idle| idle.len())
    }
}

/// Bytes of the index file one reader memory-maps at a time (R3).
///
/// Schema v11 keeps a 384-d `f16le` cache and compressed passages, so the
/// whole database of a large corpus fits in a 1 GiB file-backed mapping:
/// deeper cache rescoring, preview hydration, and FTS shadow lookups then avoid
/// VFS `pread` stalls. Mapped pages are file-backed and reclaimable, so the
/// window bounds what the process can hold; a database larger than the window
/// keeps using the VFS beyond it, and SQLite falls back on its own when it
/// cannot map at all.
const READER_MMAP_BYTES: i64 = 1024 * 1024 * 1024;

/// Open one `query_only` reader (SPEC-0006-R7).
pub(crate) fn open_reader(path: &std::path::Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_to_store_error)?;
    connection
        .execute_batch(
            "PRAGMA query_only=ON;
             PRAGMA busy_timeout=5000;
             PRAGMA temp_store=MEMORY;
             PRAGMA cache_size=-16000;",
        )
        .map_err(sqlite_to_store_error)?;
    // Best effort: a read-only build without mmap support returns 0 and keeps
    // serving through the VFS, so a scan is slower, never unavailable.
    let _ = connection.query_row(
        &format!("PRAGMA mmap_size={READER_MMAP_BYTES}"),
        [],
        |row| row.get::<_, i64>(0),
    );
    // The lexical search runs a function inside FTS5 (SPEC-0006-R73).
    crate::evidence::register(&connection)?;
    Ok(connection)
}

/// One ready or unavailable instance in a generation snapshot.
#[derive(Clone, Debug)]
pub struct InstanceRef {
    /// Instance row identifier.
    pub instance_id: i64,
    /// Lexical, filename, or vector.
    pub kind: IndexKind,
    /// Vector modality.
    pub modality: Option<Modality>,
    /// Content-addressed build key.
    pub build_key: String,
    /// Recorded backend name.
    pub backend: String,
    /// Recorded backend version.
    pub backend_version: u32,
    /// Recorded element encoding of a vector instance.
    pub encoding: Option<String>,
    /// Embedding space of a vector instance.
    pub space_key: Option<String>,
    /// Parity group of a vector instance.
    pub parity_group: Option<String>,
    /// Recorded dimension of a vector instance.
    pub dimension: Option<u32>,
    /// Recorded metric of a vector instance.
    pub metric: Option<Metric>,
    /// Highest change applied to this instance.
    pub applied_through: ChangeSeq,
    /// Unit count recorded at the last write.
    pub units: u64,
    /// Whether the instance lives outside SQLite.
    pub external: bool,
    /// Recorded location: `sqlite` or `components/<build-key>`.
    pub location: String,
    /// Analyzer of a lexical instance, from its generation recipe
    /// (SPEC-0006 section 4.4, "analyzer inside").
    pub analyzer: Option<crate::LexicalAnalyzer>,
}

/// A component of a generation: ready, unavailable, or absent.
#[derive(Clone, Debug)]
pub enum Retriever {
    /// The component can serve.
    Ready(InstanceRef),
    /// The component exists but must be rebuilt.
    Unavailable(UnavailableReason),
    /// The channel does not have this component.
    Absent,
}

impl Retriever {
    /// True when this component can serve.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    /// The instance when ready.
    #[must_use]
    pub fn instance(&self) -> Option<&InstanceRef> {
        match self {
            Self::Ready(instance) => Some(instance),
            Self::Unavailable(_) | Self::Absent => None,
        }
    }
}

/// The embedding space and liveness of one generation row
/// (SPEC-0007-R21): what the semantic lane needs before it fills a generation
/// that is not the active one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GenerationSpace {
    /// The generation's embedding space, when it has one.
    pub space_key: Option<String>,
    /// `true` for `active` and `building`; a promoted or abandoned row is not
    /// a fill target.
    pub live: bool,
}

/// One file's fast-lane integrity fields (SPEC-0007-R16): the content hash,
/// the near-duplicate SimHash, and the language tag the pipeline recorded.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileIntegrity {
    /// `blake3` of the committed document content.
    pub content_hash: Vec<u8>,
    /// 64-bit SimHash of the document's word tokens; `0` for an empty document.
    pub simhash: i64,
    /// BCP-47 language tag, when the extractor identified one.
    pub language: Option<String>,
}

/// The published state of one channel's active generation.
#[derive(Clone, Debug)]
pub struct GenerationSnapshot {
    /// Active generation.
    pub generation: GenerationId,
    /// Owning channel.
    pub channel: ChannelId,
    /// Lexical component (text channel only).
    pub lexical: Retriever,
    /// Filename component (text channel only).
    pub filename: Retriever,
    /// One vector component per modality.
    pub vectors: Vec<(Modality, Retriever)>,
    /// Embedding space of the generation, if it has one.
    pub space_key: Option<String>,
    /// Recipe key of the generation.
    pub recipe_key: String,
}

impl GenerationSnapshot {
    /// The text-modality vector component.
    #[must_use]
    pub fn vector(&self, modality: Modality) -> Option<&Retriever> {
        self.vectors
            .iter()
            .find(|(candidate, _)| *candidate == modality)
            .map(|(_, retriever)| retriever)
    }
}

/// Read one committed state and the generation snapshots pinned with it.
pub struct ReadSnapshot {
    connection: SharedConnection,
    /// The lease that pins the generation set for this snapshot's life; the
    /// snapshot itself owns only the connection, so the pin outlives it when a
    /// caller holds the lease (SPEC-0002-R31, SPEC-0006-R37).
    lease: std::sync::Arc<crate::GenerationLease>,
    indexes: GenerationIndexes,
    /// The table of names, and the commit that this transaction reads.
    names: names::NameTableCache,
    names_commit: u64,
    #[cfg(debug_assertions)]
    opened: std::time::Instant,
}

impl ReadSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        connection: Connection,
        pool: std::sync::Arc<ReaderPool>,
        lease: std::sync::Arc<crate::GenerationLease>,
        index_dir: &std::path::Path,
        counts: Option<std::sync::Arc<BackendOpenCounts>>,
        high_df: &crate::high_df::HighDfCache,
        commit_seq: u64,
        folded_filenames: &names::NameTableCache,
    ) -> Self {
        let connection = SharedConnection::pooled(connection, pool);
        let indexes = GenerationIndexes::open(
            &connection,
            index_dir,
            lease.channel(&ChannelId::text()),
            counts,
            high_df,
            commit_seq,
            folded_filenames,
        );
        Self {
            connection,
            lease,
            indexes,
            names: folded_filenames.clone(),
            names_commit: commit_seq,
            #[cfg(debug_assertions)]
            opened: std::time::Instant::now(),
        }
    }

    /// Stop the reads of this snapshot when `token` is cancelled
    /// (SPEC-0006-R78). A statement that runs ends within 100 steps of SQLite
    /// and the scan of the vectors before its next block; every read that was
    /// stopped or comes later returns `Cancelled`. The connection loses the
    /// token when the snapshot is dropped. The first token stays.
    ///
    /// # Errors
    ///
    /// A typed store failure.
    pub fn cancel_with(&self, token: &CancelToken) -> Result<()> {
        self.connection.watch(token)
    }

    /// Run one query on this snapshot's transaction.
    pub(crate) fn with<T>(&self, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.connection.with(run)
    }

    /// Distinct document language tags of the corpus (`files.language`), sorted.
    ///
    /// This is the corpus input a generation-level analyzer route consumes
    /// (SPEC-0008-R15/R16): it carries language tags only, never a file name or
    /// path, and an unset language row is not a tag, so it is excluded. An empty
    /// result means "no language evidence", which routes to the neutral analyzer.
    ///
    /// # Errors
    ///
    /// A typed store failure.
    pub fn document_languages(&self) -> Result<Vec<String>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT DISTINCT language FROM files
                     WHERE language IS NOT NULL AND language != ''
                     ORDER BY language",
                )
                .map_err(sqlite_to_store_error)?;
            statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)
        })
    }

    /// The distinct file extensions the index holds, lowercase, dotless, sorted
    /// (WP-4.2). They come from the table of names, which follows each commit by
    /// its difference (SPEC-0006-R77).
    ///
    /// This is the analyzer's extension registry (SPEC-0010 §5.2, R16): a
    /// filename-like rule recognizes an extension token only when the corpus
    /// holds that extension, because the pipeline may never carry a hardcoded
    /// extension list (P8). An empty index yields an empty set, never an error.
    ///
    /// # Errors
    ///
    /// A typed store failure.
    pub fn file_extensions(&self) -> Result<Vec<String>> {
        Ok(self.name_table()?.extensions())
    }

    /// The lexical backend of the text channel's active generation (R20).
    ///
    /// # Errors
    ///
    /// `Unavailable` when the instance exists but cannot serve.
    pub fn lexical(&self) -> Result<Option<&dyn LexicalIndex>> {
        self.indexes.lexical()
    }

    /// The filename backend of the text channel's active generation (R20).
    ///
    /// # Errors
    ///
    /// `Unavailable` when the instance exists but cannot serve.
    pub fn filename(&self) -> Result<Option<&dyn FilenameIndex>> {
        self.indexes.filename()
    }

    /// The vector backend of one modality (R20, R24).
    ///
    /// # Errors
    ///
    /// `Unavailable` when the instance exists but cannot serve.
    pub fn vector(&self, modality: Modality) -> Result<Option<&dyn VectorIndex>> {
        self.indexes.vector(modality)
    }

    /// The published snapshot of one channel.
    #[must_use]
    pub fn channel(&self, id: &ChannelId) -> Option<&GenerationSnapshot> {
        self.lease.channel(id)
    }

    /// The text channel's active generation.
    #[must_use]
    pub fn text(&self) -> Option<&GenerationSnapshot> {
        self.channel(&ChannelId::text())
    }

    /// Whether the text channel's dense retriever can serve a query.
    #[must_use]
    pub fn dense_available(&self) -> bool {
        self.indexes.vector_available(Modality::Text)
    }

    /// Pinned commit sequence of the published snapshots.
    #[must_use]
    pub fn commit_seq(&self) -> ChangeSeq {
        self.lease.commit_seq()
    }

    /// Files matching every predicate, sorted and deduplicated.
    ///
    /// The caller validates first (SPEC-0002 section 9.4.3); the store repeats
    /// the check defensively.
    ///
    /// # Errors
    ///
    /// `NotFound(Root)` when the filter's root is unknown, `Corrupt` when the
    /// filter does not validate.
    pub fn filter_files(&self, filter: &MetadataFilter) -> Result<FileSet> {
        let folder_root = match &filter.folder {
            Some(folder) => {
                Some(self.with(|connection| db::root_path(connection, &folder.root_id))?)
            }
            None => None,
        };
        let resolved = filter
            .resolve(folder_root.as_deref())
            .map_err(|_| StoreError::Corrupt {
                component: StoreComponent::Database,
            })?;
        self.filter_file_set(&resolved)
    }

    /// Files matching a resolved filter, sorted and deduplicated (SPEC-0006
    /// section 4.4: the store builds the push-down set).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn filter_file_set(&self, filter: &ResolvedFilter) -> Result<FileSet> {
        let ids = self.with(|connection| db::file_ids_matching(connection, filter))?;
        let files = FileSet::new(ids.into_iter().map(FileId).collect());
        if filter.folder_chains.is_empty() {
            return Ok(files);
        }
        let below = self.name_table()?.files_below(&filter.folder_chains);
        Ok(files.intersect(&below))
    }

    /// The folded names of a chain of folders, each directly inside the one
    /// before, when a file of the index lies below such a folder
    /// (SPEC-0010-R74).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn find_folder(&self, names: &[&str]) -> Result<Option<Vec<String>>> {
        let chain: Vec<String> = names
            .iter()
            .map(|name| crate::fold::fold_token(name))
            .collect();
        Ok(self.name_table()?.has_folder(&chain).then_some(chain))
    }

    pub(crate) fn name_table(&self) -> Result<std::sync::Arc<names::NameTable>> {
        self.names.table(&self.connection, self.names_commit)
    }

    /// Hydrate passages in input order, dropping units absent from this state.
    ///
    /// # Errors
    ///
    /// Typed store errors only; malformed rows report `Corrupt`.
    pub fn hydrate_passages(&self, ids: &[PassageId]) -> Result<Hydrated<PassageView>> {
        let span = tracing::info_span!("store.hydrate", units = ids.len());
        let _entered = span.enter();
        let raw: Vec<i64> = ids.iter().map(|id| id.0).collect();
        let units = self.with(|connection| db::hydrate_passages(connection, &raw))?;
        Ok(Hydrated {
            dropped: ids.len().saturating_sub(units.len()),
            units,
        })
    }

    /// Hydrate files in input order, dropping units absent from this state.
    ///
    /// # Errors
    ///
    /// Typed store errors only; malformed rows report `Corrupt`.
    pub fn hydrate_files(&self, ids: &[FileId]) -> Result<Hydrated<FileView>> {
        let raw: Vec<i64> = ids.iter().map(|id| id.0).collect();
        let units = self.with(|connection| db::hydrate_files(connection, &raw))?;
        Ok(Hydrated {
            dropped: ids.len().saturating_sub(units.len()),
            units,
        })
    }

    /// Registered roots.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn list_roots(&self) -> Result<Vec<Root>> {
        self.with(db::list_roots)
    }

    /// One registered root.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn get_root(&self, id: &str) -> Result<Option<Root>> {
        self.with(|connection| db::get_root(connection, id))
    }

    /// Canonical root path for a file job, without counting the root's files.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn root_path(&self, id: &str) -> Result<Option<std::path::PathBuf>> {
        self.with(
            |connection| Ok(db::find_root_path(connection, id)?.map(std::path::PathBuf::from)),
        )
    }

    /// Whether an exit stopped the removal of a root, which
    /// [`crate::WriteCommand::FinishRootRemovals`] has to finish
    /// (SPEC-0006-R69).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn root_removal_pending(&self) -> Result<bool> {
        self.with(|connection| Ok(!crate::root_removal::recorded(connection)?.is_empty()))
    }

    /// One registered root by its canonical path.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn get_root_by_path(&self, path: &str) -> Result<Option<Root>> {
        self.with(|connection| db::get_root_by_path(connection, path))
    }

    /// Absolute paths of the files of one root.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_paths_under_root(&self, root_id: &str) -> Result<Vec<String>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare("SELECT path FROM files WHERE root_id = ?1 ORDER BY path")
                .map_err(sqlite_to_store_error)?;
            let rows = statement
                .query_map(params![root_id], |row| row.get::<_, String>(0))
                .map_err(sqlite_to_store_error)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)
        })
    }

    /// Most recent indexing time over all files.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn last_indexed_at(&self) -> Result<Option<i64>> {
        self.with(db::last_indexed_at)
    }

    /// Look up one file's identifier by its `(root_id, rel_path)` unique key in
    /// `O(log N)` using `UNIQUE (root_id, rel_path)`.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_id_by_rel_path(&self, root_id: &str, rel_path: &str) -> Result<Option<FileId>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached("SELECT id FROM files WHERE root_id = ?1 AND rel_path = ?2")
                .map_err(sqlite_to_store_error)?;
            statement
                .query_row(params![root_id, rel_path], |row| {
                    Ok(FileId(row.get::<_, i64>(0)?))
                })
                .optional()
                .map_err(sqlite_to_store_error)
        })
    }

    /// Whether a `SweepCacheOrphans` batch at `older_than_secs` would do any
    /// work: the one-time backfill is unfinished or an orphan record is due
    /// (SPEC-0007-R51).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn cache_sweep_pending(&self, older_than_secs: i64) -> Result<bool> {
        self.with(|connection| crate::cache_orphans::pending(connection, older_than_secs))
    }

    /// Free pages on the database's freelist (SPEC-0007-R54).
    ///
    /// The scheduler re-arms its bounded `incremental_vacuum` while this is
    /// above zero, so a removed root's pages are reclaimed over a few idle
    /// ticks instead of waiting for the next hourly sweep.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn freelist_pages(&self) -> Result<u64> {
        self.with(|connection| {
            let pages: i64 = connection
                .query_row("PRAGMA freelist_count", [], |row| row.get(0))
                .map_err(sqlite_to_store_error)?;
            Ok(u64::try_from(pages).unwrap_or(0))
        })
    }

    /// Files of one root that are the path or live under it.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_ids_under_path(
        &self,
        root_id: &str,
        path: &std::path::Path,
    ) -> Result<Vec<FileId>> {
        let path = path.to_string_lossy().to_string();
        let trimmed = path.trim_end_matches(['\\', '/']);
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        // In SQLite's binary collation, the byte immediately after the path
        // separator ('/' = 0x2F -> '0' = 0x30; '\\' = 0x5C -> ']' = 0x5D)
        // forms an exact exclusive upper bound so `files(path)` serves an
        // O(log N) range scan instead of `substr(...)`.
        let sep = std::path::MAIN_SEPARATOR;
        let next_sep = char::from((sep as u8).saturating_add(1));
        let prefix = format!("{trimmed}{sep}");
        let prefix_end = format!("{trimmed}{next_sep}");
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT id FROM files WHERE root_id = ?1 AND path = ?2
                     UNION ALL
                     SELECT id FROM files WHERE root_id = ?1 AND path >= ?3 AND path < ?4
                     ORDER BY id",
                )
                .map_err(sqlite_to_store_error)?;
            let rows = statement
                .query_map(params![root_id, path, prefix, prefix_end], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(sqlite_to_store_error)?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(FileId(row.map_err(sqlite_to_store_error)?));
            }
            Ok(ids)
        })
    }

    /// Store counters.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn counts(&self) -> Result<seeky_core::Counts> {
        self.with(crate::status_rows::counts)
    }

    /// Indexed signature of one path.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn document_signature(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<seeky_core::FileSignature>> {
        self.with(|connection| db::document_signature(connection, path))
    }

    /// Size and time in the row of `file`, which an OCR pass compares when it
    /// commits (SPEC-0009-R40).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_signature(&self, file: FileId) -> Result<Option<seeky_core::FileSignature>> {
        self.with(|connection| db::file_signature(connection, file.0))
    }

    /// Committed file signatures of one root, for the startup reconcile
    /// (SPEC-0007 §5.6, R27-R28).
    ///
    /// Additive read: it does not change any command or schema shape and it
    /// never opens a user file.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn reconcile_files(&self, root_id: &str) -> Result<Vec<seeky_core::ReconcileFile>> {
        self.with(|connection| db::reconcile_files(connection, root_id))
    }

    /// The root-relative path of every indexed file of one root, in order.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_rel_paths(&self, root_id: &str) -> Result<Vec<String>> {
        self.with(|connection| db::file_rel_paths(connection, root_id))
    }

    /// Every root-relative path the index knows under one root: committed
    /// files, and files whose first job still waits.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn known_rel_paths(&self, root_id: &str) -> Result<Vec<String>> {
        self.with(|connection| db::known_rel_paths(connection, root_id))
    }

    /// One document view by public ID.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn document(&self, doc_id: &str) -> Result<Option<seeky_core::DocumentView>> {
        self.with(|connection| db::get_document(connection, doc_id))
    }

    /// Bounded text context around one winning passage (SPEC-0002-R63).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn preview_text_context(
        &self,
        doc_id: &str,
        chunk_id: Option<i64>,
        snippet_start_utf8: Option<usize>,
        snippet_end_utf8: Option<usize>,
        max_bytes: usize,
    ) -> Result<Option<seeky_core::TextContextWindow>> {
        self.with(|connection| {
            db::preview_text_context(
                connection,
                doc_id,
                chunk_id,
                snippet_start_utf8,
                snippet_end_utf8,
                max_bytes,
            )
        })
    }

    /// Absolute path of one public document ID.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn document_path(&self, doc_id: &str) -> Result<Option<std::path::PathBuf>> {
        self.with(|connection| db::document_path(connection, doc_id))
    }

    /// Lightweight `(path, ext)` lookup for one public document ID without
    /// decompressing passages (SPEC-0002-R64).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn document_file_meta(&self, doc_id: &str) -> Result<Option<(std::path::PathBuf, String)>> {
        self.with(|connection| db::document_file_meta(connection, doc_id))
    }

    /// One setting value.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        self.with(|connection| db::get_setting(connection, key))
    }

    /// First metadata field required by a predicate but absent from the index.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn missing_filter_metadata(
        &self,
        filter: &seeky_core::ResolvedFilter,
    ) -> Result<Option<&'static str>> {
        self.with(|connection| db::missing_filter_metadata(connection, filter))
    }

    /// Attempt a write on this snapshot's reader connection.
    ///
    /// The connection is `query_only`, so a well-formed write still fails;
    /// used by `reader_connections_reject_writes` (SPEC-0006-R7).
    #[doc(hidden)]
    pub fn attempt_write_for_test(&self) -> Result<()> {
        self.with(|connection| {
            connection
                .execute("INSERT INTO settings(key, value) VALUES ('probe', '1')", [])
                .map(|_| ())
                .map_err(sqlite_to_store_error)
        })
    }

    /// Two-level page counts used by the storage report.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn page_count(&self) -> Result<u64> {
        self.with(|connection| {
            let pages: i64 = connection
                .query_row("PRAGMA page_count", [], |row| row.get(0))
                .map_err(sqlite_to_store_error)?;
            Ok(u64::try_from(pages).unwrap_or(0))
        })
    }

    /// Ready jobs of one lane by stored priority, then age (SPEC-0007 §4.6,
    /// R21), with no aging applied; the scheduler uses
    /// [`Self::ready_jobs_aged`].
    ///
    /// `generation` selects one generation's semantic backlog; `None` returns
    /// the rows that carry no generation (the "bind on claim" semantic rows).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ready_jobs(
        &self,
        lane: seeky_core::Lane,
        generation: Option<GenerationId>,
        limit: usize,
    ) -> Result<Vec<seeky_core::IndexJob>> {
        let now = crate::schema::now_ms();
        self.ready_jobs_aged(lane, generation, now, 0, limit)
    }

    /// Ready jobs of one lane, the top `limit` by aged priority over every
    /// ready job of the lane, in [`seeky_core::IndexJob::sort_key`] order at
    /// `now_ms` with `aging_ms` per band (SPEC-0007-R48). `aging_ms <= 0`
    /// orders by stored priority. Backoff is gated on the store's clock.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ready_jobs_aged(
        &self,
        lane: seeky_core::Lane,
        generation: Option<GenerationId>,
        now_ms: i64,
        aging_ms: i64,
        limit: usize,
    ) -> Result<Vec<seeky_core::IndexJob>> {
        let ready_at = crate::schema::now_ms();
        let aging = crate::jobs::Aging { now_ms, aging_ms };
        self.with(|connection| {
            crate::jobs::ready(connection, lane, generation, ready_at, aging, limit)
        })
    }

    /// Ready semantic jobs whose fast-lane sibling is not pending (SPEC-0007
    /// §5.3), by stored priority with no aging; the scheduler uses
    /// [`Self::ready_semantic_jobs_aged`].
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ready_semantic_jobs(
        &self,
        generation: Option<GenerationId>,
        limit: usize,
    ) -> Result<Vec<seeky_core::IndexJob>> {
        let now = crate::schema::now_ms();
        self.ready_semantic_jobs_aged(generation, now, 0, limit)
    }

    /// Ready semantic jobs whose fast-lane sibling is not pending (SPEC-0007
    /// §5.3), the top `limit` by aged priority (R48), as
    /// [`Self::ready_jobs_aged`].
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ready_semantic_jobs_aged(
        &self,
        generation: Option<GenerationId>,
        now_ms: i64,
        aging_ms: i64,
        limit: usize,
    ) -> Result<Vec<seeky_core::IndexJob>> {
        let ready_at = crate::schema::now_ms();
        let aging = crate::jobs::Aging { now_ms, aging_ms };
        self.with(|connection| {
            crate::jobs::ready_semantic(connection, generation, ready_at, aging, limit)
        })
    }

    /// Ready semantic companion jobs joined with their committed `FileId`,
    /// filtered by priority bound and fast-lane settlement in a single SQL query.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ready_semantic_companions(
        &self,
        generation: Option<GenerationId>,
        max_priority: i32,
        limit: usize,
    ) -> Result<Vec<(seeky_core::IndexJob, FileId)>> {
        let now = crate::schema::now_ms();
        self.with(|connection| {
            crate::jobs::ready_semantic_companions(connection, generation, max_priority, now, limit)
        })
    }

    /// Per-lane job counts (SPEC-0007-R14).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn job_counts(&self) -> Result<[seeky_core::JobCounts; 3]> {
        self.with(crate::jobs::counts)
    }

    /// [`Self::job_counts`] without the finished jobs: what a status read needs,
    /// at a cost that follows the backlog (SPEC-0007-R14).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn job_backlog(&self) -> Result<[seeky_core::JobBacklog; 3]> {
        self.with(crate::jobs::backlog)
    }

    /// Milliseconds until the next job of `lane` that waits for a retry is ready;
    /// zero or less for one that became ready in the last `since_ms`.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn next_retry_in_ms(&self, lane: seeky_core::Lane, since_ms: i64) -> Result<Option<i64>> {
        self.with(|connection| crate::jobs::next_retry_in_ms(connection, lane, since_ms))
    }

    /// The oldest pending enqueue instant, when any job waits.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn queued_since_ms(&self) -> Result<Option<i64>> {
        self.with(crate::jobs::queued_since)
    }

    /// Cache lookups keyed by the active space and the exact embedding input
    /// (SPEC-0007 §4.6, R22).
    ///
    /// The engine never computes or inspects cache keys: `blake3(preimage)` and
    /// the `(space_key, embed_key)` scoping stay inside the store
    /// (SPEC-0006 §4.3, R32).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn lookup_embeddings(
        &self,
        space_key: &str,
        requests: &[crate::db::EmbedRequest],
    ) -> Result<Vec<crate::db::CacheLookup>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT encoding, dimension, vector FROM embedding_cache
                     WHERE space_key = ?1 AND embed_key = ?2",
                )
                .map_err(sqlite_to_store_error)?;
            let mut results = Vec::with_capacity(requests.len());
            for request in requests {
                let key = blake3::hash(request.input.as_bytes());
                let embed_key: &[u8] = key.as_bytes();
                let row: Option<(String, i64, Vec<u8>)> = statement
                    .query_row(params![space_key, embed_key], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .optional()
                    .map_err(sqlite_to_store_error)?;
                // A row that is not a finite, non-empty vector in its recorded
                // encoding is not a hit: reusing it would write a corrupt vector
                // into the index, and failing the job instead would leave the
                // file unindexed. A miss re-embeds the passage (R22, R36).
                let decoded = row.and_then(|(encoding, dimension, bytes)| {
                    crate::codec::decode_cached_vector(
                        &encoding,
                        &bytes,
                        u32::try_from(dimension).ok()?,
                    )
                    .ok()
                    .filter(|values| !values.is_empty())
                });
                results.push(match decoded {
                    Some(values) => crate::db::CacheLookup::Hit(values.into()),
                    None => crate::db::CacheLookup::Miss,
                });
            }
            Ok(results)
        })
    }

    /// Root-relative paths of the files at `rel_path` or below it on a
    /// path-segment boundary (SPEC-0007-R52 folder renames).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_rel_paths_under(&self, root_id: &str, rel_path: &str) -> Result<Vec<String>> {
        let descendants = format!("{rel_path}/");
        let descendants_end = format!("{rel_path}0");
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT rel_path FROM files WHERE root_id = ?1 AND rel_path = ?2
                     UNION ALL
                     SELECT rel_path FROM files
                     WHERE root_id = ?1 AND rel_path >= ?3 AND rel_path < ?4",
                )
                .map_err(sqlite_to_store_error)?;
            statement
                .query_map(
                    params![root_id, rel_path, descendants, descendants_end],
                    |row| row.get(0),
                )
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)
        })
    }

    /// Root-relative paths with a pending job at `rel_path` or below it, so a
    /// rename can re-arm them at the destination (SPEC-0007-R52).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn pending_job_paths_under(&self, root_id: &str, rel_path: &str) -> Result<Vec<String>> {
        self.with(|connection| crate::jobs::pending_paths_under(connection, root_id, rel_path))
    }

    /// The job rows of one path, for the live-removal path (SPEC-0007-R42).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn job_ids_for_path(
        &self,
        root_id: &str,
        rel_path: &str,
    ) -> Result<Vec<seeky_core::JobId>> {
        self.with(|connection| crate::jobs::ids_for_path(connection, root_id, rel_path))
    }

    /// One job row by its persisted key (SPEC-0007-R21, §5.3).
    ///
    /// The semantic lane's claim reads the path's fast row: while it is
    /// `pending` the fast commit has not landed, so the semantic job waits
    /// instead of embedding a version the index does not hold yet.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn job_row(
        &self,
        root_id: &str,
        rel_path: &str,
        lane: seeky_core::Lane,
        generation: GenerationId,
    ) -> Result<Option<seeky_core::IndexJob>> {
        self.with(|connection| {
            crate::jobs::job_for_key(connection, root_id, rel_path, lane, generation)
        })
    }

    /// The embedding space and liveness of one generation (SPEC-0007-R21).
    ///
    /// The semantic lane fills the active generation and, behind it, a
    /// `building` generation; both need their own `space_key`, which is a
    /// property of the generation row, not of the active snapshot.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn generation_space(&self, generation: GenerationId) -> Result<Option<GenerationSpace>> {
        self.with(|connection| {
            connection
                .query_row(
                    "SELECT space_key, state FROM generations WHERE id = ?1",
                    params![generation.0],
                    |row| {
                        let state: String = row.get(1)?;
                        Ok(GenerationSpace {
                            space_key: row.get(0)?,
                            live: state == "active" || state == "building",
                        })
                    },
                )
                .optional()
                .map_err(sqlite_to_store_error)
        })
    }

    /// The recipe that the text channel is to serve (SPEC-0006 §4.3): the one of
    /// its build, or else the active one.
    ///
    /// Analyzer routing (SPEC-0008-R16) rewrites only the recipe's `lexical`
    /// member, so every other component — embedding space, chunking, filename,
    /// and vectors — is preserved and the rebuild stays lexical-only.
    ///
    /// # Errors
    ///
    /// `Corrupt` when the recorded recipe is unreadable; never a fallback that
    /// could silently change the analyzer.
    pub fn text_generation_recipe(&self) -> Result<Option<GenerationRecipe>> {
        let recipe: Option<String> = self.with(|connection| {
            connection
                .query_row(
                    "SELECT recipe FROM generations
                     WHERE channel_id = 'text' AND state IN ('active', 'building')
                     ORDER BY state = 'building' DESC",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sqlite_to_store_error)
        })?;
        recipe
            .map(|recipe| {
                serde_json::from_str(&recipe).map_err(|_| StoreError::Corrupt {
                    component: StoreComponent::Database,
                })
            })
            .transpose()
    }

    /// One file's fast-lane integrity fields by absolute path (SPEC-0007-R16).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_integrity(&self, path: &str) -> Result<Option<FileIntegrity>> {
        self.with(|connection| {
            connection
                .query_row(
                    "SELECT content_hash, simhash, language FROM files WHERE path = ?1",
                    params![path],
                    |row| {
                        Ok(FileIntegrity {
                            content_hash: db::stored_identity(row.get(0)?).unwrap_or_default(),
                            simhash: row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                            language: row.get(2)?,
                        })
                    },
                )
                .optional()
                .map_err(sqlite_to_store_error)
        })
    }

    /// One file's passages in ordinal order, for the semantic lane
    /// (SPEC-0007 §5.4).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn passages_for_file(&self, file: FileId) -> Result<Vec<crate::db::FilePassage>> {
        self.with(|connection| crate::db::passages_for_file(connection, file.0))
    }

    /// Hidden deterministic document context of `file` (`files.doc_context`, ADR-0077).
    pub fn file_doc_context(&self, file: FileId) -> Result<Option<String>> {
        self.with(|connection| crate::db::file_doc_context(connection, file.0))
    }

    /// `(root_id, rel_path)` of up to `limit` files of `root_id` whose
    /// extraction recipe is older than the build's (ADR-0091,
    /// SPEC-0006-R59).
    pub fn stale_extractions(
        &self,
        root_id: &str,
        selectors: &[crate::StaleSelector<'_>],
        limit: usize,
    ) -> Result<Vec<(String, String)>> {
        self.with(|connection| crate::db::stale_extractions(connection, root_id, selectors, limit))
    }

    /// The excluded subfolders of every root, by root id (ADR-0101,
    /// SPEC-0006-R70).
    ///
    /// # Errors
    ///
    /// Typed store errors only; a damaged list is [`SavedList::Unreadable`].
    ///
    /// [`SavedList::Unreadable`]: crate::SavedList::Unreadable
    pub fn root_exclusions(&self) -> Result<Vec<(String, crate::SavedList)>> {
        self.with(crate::db::root_exclusions)
    }

    /// The recipe table `root_id` was last swept against (ADR-0091).
    pub fn root_extract_recipes(&self, root_id: &str) -> Result<Option<String>> {
        self.with(|connection| crate::db::root_extract_recipes(connection, root_id))
    }

    /// Whether `file` has a passage, that is text in the index
    /// (SPEC-0008-R38). `false` for a file that is not there.
    pub fn file_has_passage(&self, file: FileId) -> Result<bool> {
        self.with(|connection| crate::db::file_has_passage(connection, file.0))
    }

    /// The stored extraction recipe stamp of `file` (ADR-0091,
    /// SPEC-0006-R59); `None` for a legacy row, read as recipe version 1.
    pub fn file_extract_recipe(&self, file: FileId) -> Result<Option<seeky_core::ExtractRecipe>> {
        self.with(|connection| crate::db::file_extract_recipe(connection, file.0))
    }

    /// Persisted `lossy_replacements` count of `file` (ADR-0087, SPEC-0006-R58).
    pub fn file_lossy_replacements(&self, file: FileId) -> Result<Option<u32>> {
        self.with(|connection| crate::db::file_lossy_replacements(connection, file.0))
    }

    /// Whether the one-time startup encoding backfill (`encoding_backfill_v1`)
    /// is still pending (ADR-0087, SPEC-0006-R58).
    pub fn encoding_backfill_needed(&self) -> Result<bool> {
        self.with(crate::db::encoding_backfill_needed)
    }

    /// Indexed text-class `(file_id, root_id, rel_path)` candidates whose stored
    /// passages contain `U+FFFD` or whose `lossy_replacements > 0` (ADR-0087,
    /// SPEC-0006-R58).
    pub fn encoding_backfill_candidates(
        &self,
        text_exts: &[&str],
        limit: usize,
    ) -> Result<Vec<(FileId, String, String)>> {
        self.with(|connection| {
            crate::db::encoding_backfill_candidates(connection, text_exts, limit)
        })
    }

    /// Whether the one-time startup short-document backfill
    /// (`short_document_backfill_v1`) is still pending (ADR-0090,
    /// SPEC-0008-R35).
    pub fn short_document_backfill_needed(&self) -> Result<bool> {
        self.with(crate::db::short_document_backfill_needed)
    }

    /// `(file_id, root_id, rel_path)` of the files whose fast job was skipped as
    /// `Empty` with no passage, restricted to `exts` (ADR-0090, SPEC-0008-R35).
    pub fn short_document_backfill_candidates(
        &self,
        exts: &[&str],
    ) -> Result<Vec<(FileId, String, String)>> {
        self.with(|connection| crate::db::short_document_backfill_candidates(connection, exts))
    }

    /// Whether an older index still waits for the identities of its files
    /// (SPEC-0006-R71).
    pub fn file_identity_repair_needed(&self) -> Result<bool> {
        self.with(crate::db::file_identity_repair_needed)
    }

    /// Whether the one-shot repair of the dates of recognized documents is
    /// pending (SPEC-0006-R56).
    pub fn ocr_doc_context_backfill_needed(&self) -> Result<bool> {
        self.with(crate::ocr::doc_context_backfill_needed)
    }

    /// Whether the file has passages that are not recognized text.
    pub fn has_own_text(&self, file: seeky_core::FileId) -> Result<bool> {
        self.with(|conn| crate::ocr::has_own_text(conn, file.0))
    }

    /// The files that a recognition has a record of.
    pub(crate) fn ocr_recognized_files(&self) -> Result<Vec<i64>> {
        self.with(crate::ocr::recognized_files)
    }

    /// One recognized document as the repair of dates reads it.
    pub(crate) fn ocr_stored_dates(&self, file_id: i64) -> Result<Option<crate::ocr::StoredDates>> {
        self.with(|conn| crate::ocr::stored_dates(conn, file_id))
    }

    /// Passage ids for `file` that already have a vector entry in `generation`.
    ///
    /// Used by the semantic lane to avoid re-reading `embedding_cache` and
    /// re-committing already-indexed vectors across resumed multi-pass files.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn indexed_passage_ids_for_file(
        &self,
        generation: GenerationId,
        file: FileId,
    ) -> Result<std::collections::HashSet<i64>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached(crate::db::INDEXED_PASSAGES_SQL)
                .map_err(sqlite_to_store_error)?;
            let ids = statement
                .query_map(rusqlite::params![generation.0, file.0], |row| row.get(0))
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<std::collections::HashSet<i64>>>()
                .map_err(sqlite_to_store_error)?;
            Ok(ids)
        })
    }

    /// One file's persisted extraction coverage (ADR-0058).
    ///
    /// An absent row means "complete" for a legacy file, so the caller never
    /// treats a pre-ADR file as partial.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_coverage(&self, file: FileId) -> Result<Option<Coverage>> {
        self.with(|connection| crate::db::file_coverage(connection, file.0))
    }

    /// One file's stored OCR provenance: the file row, and one row per page
    /// with the OCR text the store holds for that page (SPEC-0009-R19).
    ///
    /// A row this build cannot decode is absent, not an error: the caller
    /// treats a malformed record as a re-OCR candidate.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ocr_provenance(
        &self,
        file: FileId,
    ) -> Result<(Option<crate::OcrFileRow>, Vec<crate::OcrPageRow>)> {
        self.with(|connection| crate::ocr::read(connection, file.0))
    }

    /// What indexing recorded about the files of `doc_ids`, in one query. A
    /// document that no file has is left out.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn no_text_records(&self, doc_ids: &[&str]) -> Result<HashMap<String, NoTextRecord>> {
        self.with(|connection| db::no_text_records(connection, doc_ids))
    }

    /// Whether the file was recognized before. Also answers below schema 16.
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn has_ocr_record(&self, file: FileId) -> Result<bool> {
        self.with(|connection| crate::ocr::has_record(connection, file.0))
    }

    /// Files whose OCR text can differ from what the active engine would
    /// produce, as `(root_id, rel_path)` pairs sorted (SPEC-0009-R14, R20).
    ///
    /// `active` is the installed engine's identity: id, revision, preprocessing
    /// version. An absent engine passes `None`, and then only the files whose
    /// extraction recorded no text layer at all qualify.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn ocr_reocr_candidates(
        &self,
        active: Option<(&str, &str, u32)>,
        generation: GenerationId,
    ) -> Result<Vec<(String, String)>> {
        self.with(|connection| crate::ocr::reocr_candidates(connection, active, generation))
    }

    /// The `(root_id, rel_path, generation)` of every failed semantic job
    /// whose last error is `model_unavailable`: work that failed only because
    /// no model was loaded, and that a loaded model can now redo.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn semantic_jobs_failed_for_model(&self) -> Result<Vec<(String, String, GenerationId)>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached(
                    "SELECT root_id, rel_path, generation_id FROM jobs
                     WHERE lane = 'semantic' AND state = 'failed'
                       AND last_error_kind = 'model_unavailable'
                     ORDER BY id",
                )
                .map_err(crate::error::sqlite_to_store_error)?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        GenerationId(row.get::<_, i64>(2)?),
                    ))
                })
                .map_err(crate::error::sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(crate::error::sqlite_to_store_error)
        })
    }

    /// The ended jobs of one root that found out nothing about their file
    /// (SPEC-0007-R75).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn unread_jobs(&self, root_id: &str) -> Result<Vec<seeky_core::IndexJob>> {
        self.with(|connection| crate::jobs::unread(connection, root_id))
    }

    /// The generations in `building` state, by id: the background rebuilds
    /// the semantic lane fills behind the active backlog (SPEC-0007-R21).
    ///
    /// One indexed read; unlike [`Self::coverage`] it counts nothing, so the
    /// scheduler can call it on every claim.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn building_generations(&self) -> Result<Vec<GenerationId>> {
        self.with(|connection| {
            let mut statement = connection
                .prepare_cached("SELECT id FROM generations WHERE state = 'building' ORDER BY id")
                .map_err(crate::error::sqlite_to_store_error)?;
            statement
                .query_map([], |row| row.get::<_, i64>(0).map(GenerationId))
                .map_err(crate::error::sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(crate::error::sqlite_to_store_error)
        })
    }

    /// Coverage of every live generation, active first (SPEC-0007-R14, R17).
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn coverage(&self) -> Result<Vec<seeky_core::ChannelCoverage>> {
        self.with(crate::status_rows::coverage)
    }

    /// Files whose passages still lack a vector in one generation, for a
    /// resumed build (SPEC-0006-R38).
    ///
    /// The list is `(root_id, rel_path)` pairs, sorted; no path, content, or
    /// count of embedded units leaves the store. Resuming enqueues only these,
    /// so a build that was interrupted after committing some files never
    /// re-embeds or re-visits the ones already inside the generation.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn rebuild_targets(&self, generation: GenerationId) -> Result<Vec<(String, String)>> {
        self.with(|connection| {
            crate::db::rebuild_targets(connection, generation, crate::db::Targets::All)
        })
    }

    /// Rebuild targets without a pending semantic job for this generation.
    ///
    /// # Errors
    ///
    /// A typed SQLite read failure.
    pub fn backfill_targets(&self, generation: GenerationId) -> Result<Vec<(String, String)>> {
        self.with(|connection| {
            crate::db::rebuild_targets(connection, generation, crate::db::Targets::Unqueued)
        })
    }

    /// Backfill targets that no ended job of this generation saw as they are
    /// now: the files that are new or that changed after the generation's build
    /// began, never one that was tried and cannot get a vector (SPEC-0007-R21).
    ///
    /// # Errors
    ///
    /// A typed SQLite read failure.
    pub fn untried_targets(&self, generation: GenerationId) -> Result<Vec<(String, String)>> {
        self.with(|connection| {
            crate::db::rebuild_targets(connection, generation, crate::db::Targets::Untried)
        })
    }
}

impl Drop for ReadSnapshot {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        {
            let elapsed = self.opened.elapsed();
            if elapsed > std::time::Duration::from_millis(500) {
                tracing::warn!(
                    elapsed_ms = elapsed.as_millis(),
                    "long-lived store read snapshot"
                );
            }
        }
        // The generation pin belongs to the lease, which may outlive this
        // snapshot; it is released when the last lease owner drops
        // (SPEC-0002-R31).
    }
}

/// Hydration output; `dropped` feeds search telemetry (SPEC-0006-R11).
#[derive(Clone, Debug)]
pub struct Hydrated<T> {
    /// Hydrated units in input order.
    pub units: Vec<T>,
    /// Units the index returned but this committed state does not contain.
    pub dropped: usize,
}

impl Hydration for ReadSnapshot {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>> {
        let raw: Vec<i64> = ids.iter().map(|id| id.0).collect();
        self.with(|connection| db::chunk_contexts(connection, &raw))
    }

    fn hydrate_files(&self, files: &[FileId]) -> Result<Vec<ChunkContext>> {
        let raw: Vec<i64> = files.iter().map(|id| id.0).collect();
        self.with(|connection| db::file_unit_contexts(connection, &raw))
    }

    fn matching_files(&self, filter: &ResolvedFilter) -> Result<FileSet> {
        self.filter_file_set(filter)
    }

    fn places(&self, units: &[UnitRef]) -> Result<Vec<UnitPlace>> {
        self.with(|connection| db::unit_places(connection, units))
    }

    fn file_passages(&self, files: &FileSet, instance: i64) -> Result<Vec<(PassageId, FileId)>> {
        self.with(|connection| crate::evidence::file_passages(connection, files, instance))
    }

    fn numbered_file_passages(
        &self,
        files: &FileSet,
        instance: i64,
    ) -> Result<Vec<(PassageId, FileId, u32)>> {
        self.with(|connection| crate::evidence::numbered_file_passages(connection, files, instance))
    }
}

impl seeky_core::DedupeHydration for ReadSnapshot {
    fn passage_digests(&self, passages: &[PassageId]) -> Result<Vec<seeky_core::PassageDigest>> {
        let raw: Vec<i64> = passages.iter().map(|id| id.0).collect();
        self.with(|connection| db::passage_digests(connection, &raw))
    }

    fn document_digests(&self, documents: &[String]) -> Result<Vec<seeky_core::DocumentDigest>> {
        self.with(|connection| db::document_digests(connection, documents))
    }

    fn copy_groups(
        &self,
        names: &FilenameQuery,
        units: &[UnitRef],
        files: Option<&FileSet>,
    ) -> Result<Vec<CopyGroup>> {
        let table = self.name_table()?;
        self.with(|connection| db::copy_groups(connection, &table, names, units, files))
    }

    fn passage_document_frequencies(&self, hashes: &[[u8; 32]]) -> Result<Vec<([u8; 32], u32)>> {
        self.with(|connection| db::passage_document_frequencies(connection, hashes))
    }
}

/// Load the active generation of every channel.
pub(crate) fn build_snapshots(connection: &Connection) -> Result<PublishedSnapshots> {
    let generations =
        crate::schema::generations_in_states(connection, &[seeky_core::GenerationState::Active])?;
    let mut channels = Vec::with_capacity(generations.len());
    for generation in generations {
        let snapshot = build_generation_snapshot(connection, &generation)?;
        channels.push((snapshot.channel.clone(), std::sync::Arc::new(snapshot)));
    }
    Ok(PublishedSnapshots {
        channels,
        commit_seq: ChangeSeq(0),
    })
}

/// One joined instance row while assembling a snapshot.
struct InstanceRow {
    id: i64,
    kind: String,
    modality: Option<String>,
    backend: String,
    backend_version: i64,
    build_key: String,
    space_key: Option<String>,
    parity_group: Option<String>,
    dimension: Option<i64>,
    encoding: Option<String>,
    metric: Option<String>,
    location: String,
    applied_through: i64,
    units: i64,
    state: String,
}

/// The lexical analyzer of one generation, from its recipe JSON.
///
/// The generation always carries the recipe it was created from, so a missing
/// or unreadable lexical member is corruption: falling back to the default
/// tokenizer would serve a table built with a different one (SPEC-0006-R23).
fn generation_analyzer(
    generation: &crate::schema::GenerationRow,
) -> Result<crate::LexicalAnalyzer> {
    let recipe: seeky_core::GenerationRecipe =
        serde_json::from_str(&generation.recipe).map_err(|_| StoreError::Corrupt {
            component: StoreComponent::Index,
        })?;
    match recipe.lexical {
        None => Ok(crate::LexicalAnalyzer::DEFAULT),
        Some(choice) => {
            crate::LexicalAnalyzer::parse(&choice.config).map_err(|_| StoreError::Corrupt {
                component: StoreComponent::Index,
            })
        }
    }
}

fn build_generation_snapshot(
    connection: &Connection,
    generation: &crate::schema::GenerationRow,
) -> Result<GenerationSnapshot> {
    let analyzer = generation_analyzer(generation)?;
    let mut snapshot = GenerationSnapshot {
        generation: generation.id,
        channel: generation.channel.clone(),
        lexical: Retriever::Absent,
        filename: Retriever::Absent,
        vectors: Vec::new(),
        space_key: generation.space_key.clone(),
        recipe_key: generation.recipe_key.clone(),
    };
    let rows: Vec<InstanceRow> = {
        let mut statement = connection
            .prepare(
                "SELECT i.id, i.kind, i.modality, i.backend, i.backend_version, i.build_key,
                        i.space_key, i.parity_group, i.dimension, i.encoding, i.metric,
                        i.location, i.applied_through, i.units, i.state
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1
                 ORDER BY i.id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![generation.id.0], |row| {
                Ok(InstanceRow {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    modality: row.get(2)?,
                    backend: row.get(3)?,
                    backend_version: row.get(4)?,
                    build_key: row.get(5)?,
                    space_key: row.get(6)?,
                    parity_group: row.get(7)?,
                    dimension: row.get(8)?,
                    encoding: row.get(9)?,
                    metric: row.get(10)?,
                    location: row.get(11)?,
                    applied_through: row.get(12)?,
                    units: row.get(13)?,
                    state: row.get(14)?,
                })
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for row in rows {
        let kind = match row.kind.as_str() {
            "lexical" => IndexKind::Lexical,
            "filename" => IndexKind::Filename,
            "vector" => IndexKind::Vector,
            _ => {
                return Err(StoreError::Corrupt {
                    component: StoreComponent::Index,
                });
            }
        };
        let retriever = if row.state == "invalid" {
            Retriever::Unavailable(UnavailableReason::Corrupt)
        } else if row.state == "building" {
            Retriever::Unavailable(UnavailableReason::Rebuilding)
        } else {
            Retriever::Ready(InstanceRef {
                instance_id: row.id,
                kind,
                modality: row.modality.as_deref().and_then(modality_from_str),
                build_key: row.build_key,
                backend: row.backend,
                backend_version: u32::try_from(row.backend_version).unwrap_or(0),
                encoding: row.encoding,
                space_key: row.space_key,
                parity_group: row.parity_group,
                dimension: row.dimension.and_then(|value| u32::try_from(value).ok()),
                metric: match row.metric.as_deref() {
                    Some("dot") => Some(Metric::Dot),
                    Some("cosine") => Some(Metric::Cosine),
                    _ => None,
                },
                applied_through: ChangeSeq(u64::try_from(row.applied_through).unwrap_or(0)),
                units: u64::try_from(row.units).unwrap_or(0),
                external: row.location != "sqlite",
                location: row.location,
                analyzer: if kind == IndexKind::Lexical {
                    Some(analyzer)
                } else {
                    None
                },
            })
        };
        match kind {
            IndexKind::Lexical => {
                if generation.channel != ChannelId::text() {
                    // R26: only the text channel owns lexical components.
                    return Err(StoreError::Corrupt {
                        component: StoreComponent::Index,
                    });
                }
                snapshot.lexical = retriever;
            }
            IndexKind::Filename => {
                if generation.channel != ChannelId::text() {
                    return Err(StoreError::Corrupt {
                        component: StoreComponent::Index,
                    });
                }
                snapshot.filename = retriever;
            }
            IndexKind::Vector => {
                // R27: a vector instance always records its modality.
                let modality = row.modality.as_deref().and_then(modality_from_str).ok_or(
                    StoreError::Corrupt {
                        component: StoreComponent::Index,
                    },
                )?;
                snapshot.vectors.push((modality, retriever));
            }
        }
    }
    snapshot.vectors.sort_by_key(|(modality, _)| *modality);
    Ok(snapshot)
}

fn modality_from_str(value: &str) -> Option<Modality> {
    match value {
        "text" => Some(Modality::Text),
        "image" => Some(Modality::Image),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{Store, StoreConfig, VolumeDiskSpace};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    fn number(snapshot: &ReadSnapshot, sql: &str) -> Result<i64> {
        snapshot.with(|connection| {
            connection
                .query_row(sql, [], |row| row.get(0))
                .map_err(sqlite_to_store_error)
        })
    }

    // SPEC-0006-R78
    #[test]
    fn a_connection_that_was_stopped_serves_the_next_search() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(
            StoreConfig::new(directory.path()),
            Arc::new(VolumeDiskSpace::new(directory.path())),
        )
        .unwrap();
        let snapshot = store.read().unwrap();
        // A mark that only this connection has.
        snapshot
            .with(|connection| {
                connection
                    .execute_batch("PRAGMA cache_size = -1234")
                    .map_err(sqlite_to_store_error)
            })
            .unwrap();
        let token = CancelToken::new();
        snapshot.cancel_with(&token).unwrap();
        let looks = snapshot.connection.looks();
        let stopped = std::thread::scope(|scope| {
            scope.spawn(|| {
                let waiting = std::time::Instant::now();
                while looks.load(Ordering::SeqCst) < 10 && waiting.elapsed().as_secs() < 30 {
                    std::thread::yield_now();
                }
                token.cancel();
            });
            number(
                &snapshot,
                "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT 100000000)
                 SELECT count(*) FROM n",
            )
        });
        assert!(matches!(stopped, Err(StoreError::Cancelled)), "{stopped:?}");
        drop(snapshot);

        let next = store.read().unwrap();
        assert_eq!(number(&next, "PRAGMA cache_size").unwrap(), -1234);
        // Many more steps than a connection with the old token would take.
        let counted = number(
            &next,
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n LIMIT 100000)
             SELECT count(*) FROM n",
        );
        assert_eq!(counted.unwrap(), 100_000);
        drop(next);
        store.shutdown().unwrap();
    }
}
