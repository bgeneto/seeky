//! Reader pool, read snapshots, and the published generation snapshots
//! (SPEC-0006 section 5.2, R7, R9, R11, R19, R28).
//!
//! Readers are `query_only` connections. A [`ReadSnapshot`] starts one deferred
//! read transaction and clones the published `GenerationSnapshot` of every
//! channel; the published pointer is replaced under a short-lived `RwLock` and
//! never held across I/O. Hydration is authoritative: an index hit whose unit
//! is absent from the snapshot's transaction is dropped and counted.

use crate::db::{self, ChunkContext, FileView, PassageView, SearchStore};
use crate::error::sqlite_to_store_error;
use crate::{PublishedSnapshots, Result, StoreError};
use rusqlite::{Connection, OpenFlags, params};
use seeky_core::{
    ChangeSeq, ChannelId, FileId, GenerationId, IndexError, IndexKind, MetadataFilter, Metric,
    Modality, PassageId, Root, StoreComponent, UnavailableReason,
};

/// A pool of read-only connections.
pub(crate) struct ReaderPool {
    path: std::path::PathBuf,
    idle: std::sync::Mutex<Vec<Connection>>,
    max_idle: usize,
}

impl ReaderPool {
    pub(crate) fn new(path: std::path::PathBuf, max_idle: usize) -> Self {
        Self {
            path,
            idle: std::sync::Mutex::new(Vec::new()),
            max_idle,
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
}

/// Open one `query_only` reader (SPEC-0006-R7).
pub(crate) fn open_reader(path: &std::path::Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_to_store_error)?;
    connection
        .execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")
        .map_err(sqlite_to_store_error)?;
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
    connection: Option<Connection>,
    pool: std::sync::Arc<ReaderPool>,
    generations: std::sync::Arc<PublishedSnapshots>,
}

impl ReadSnapshot {
    pub(crate) fn new(
        connection: Connection,
        pool: std::sync::Arc<ReaderPool>,
        generations: std::sync::Arc<PublishedSnapshots>,
    ) -> Self {
        Self {
            connection: Some(connection),
            pool,
            generations,
        }
    }

    fn connection(&self) -> Result<&Connection> {
        self.connection.as_ref().ok_or(StoreError::WriterClosed)
    }

    /// The published snapshot of one channel.
    #[must_use]
    pub fn channel(&self, id: &ChannelId) -> Option<&GenerationSnapshot> {
        self.generations.channel(id)
    }

    /// The text channel's active generation.
    #[must_use]
    pub fn text(&self) -> Option<&GenerationSnapshot> {
        self.channel(&ChannelId::text())
    }

    /// Whether the text channel's dense retriever can serve a query.
    #[must_use]
    pub fn dense_available(&self) -> bool {
        self.text()
            .and_then(|generation| generation.vector(Modality::Text))
            .is_some_and(Retriever::is_ready)
    }

    /// Pinned commit sequence of the published snapshots.
    #[must_use]
    pub fn commit_seq(&self) -> ChangeSeq {
        self.generations.commit_seq
    }

    fn instance(&self, kind: IndexKind) -> Result<Option<InstanceRef>> {
        let Some(generation) = self.text() else {
            return Ok(None);
        };
        let retriever = match kind {
            IndexKind::Lexical => &generation.lexical,
            IndexKind::Filename => &generation.filename,
            IndexKind::Vector => match generation.vector(Modality::Text) {
                Some(retriever) => retriever,
                None => return Ok(None),
            },
        };
        match retriever {
            Retriever::Ready(instance) => Ok(Some(instance.clone())),
            Retriever::Unavailable(_) => Err(IndexError::Unavailable { kind }.into()),
            Retriever::Absent => Ok(None),
        }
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
        let connection = self.connection()?;
        let folder_root = match &filter.folder {
            Some(folder) => Some(db::root_path(connection, &folder.root_id)?),
            None => None,
        };
        let resolved = filter
            .resolve(folder_root.as_deref())
            .map_err(|_| StoreError::Corrupt {
                component: StoreComponent::Database,
            })?;
        if resolved.is_empty() {
            return Ok(FileSet::default());
        }
        let mut ids = Vec::new();
        {
            let mut sql = String::from("SELECT f.id FROM files f WHERE 1 = 1");
            let mut values = Vec::new();
            db::push_filter_predicates(&resolved, &mut sql, &mut values);
            sql.push_str(" ORDER BY f.id");
            let mut statement = connection.prepare(&sql).map_err(sqlite_to_store_error)?;
            let rows = statement
                .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(sqlite_to_store_error)?;
            for row in rows {
                ids.push(FileId(row.map_err(sqlite_to_store_error)?));
            }
        }
        ids.sort();
        ids.dedup();
        Ok(FileSet { ids })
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
        let units = db::hydrate_passages(self.connection()?, &raw)?;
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
        let units = db::hydrate_files(self.connection()?, &raw)?;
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
        db::list_roots(self.connection()?)
    }

    /// One registered root.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn get_root(&self, id: &str) -> Result<Option<Root>> {
        db::get_root(self.connection()?, id)
    }

    /// One registered root by its canonical path.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn get_root_by_path(&self, path: &str) -> Result<Option<Root>> {
        db::get_root_by_path(self.connection()?, path)
    }

    /// Absolute paths of the files of one root.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn file_paths_under_root(&self, root_id: &str) -> Result<Vec<String>> {
        let mut statement = self
            .connection()?
            .prepare("SELECT path FROM files WHERE root_id = ?1 ORDER BY path")
            .map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map(params![root_id], |row| row.get::<_, String>(0))
            .map_err(sqlite_to_store_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)
    }

    /// Most recent indexing time over all files.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn last_indexed_at(&self) -> Result<Option<i64>> {
        db::last_indexed_at(self.connection()?)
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
        let mut prefix = path.trim_end_matches(['\\', '/']).to_string();
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        prefix.push(std::path::MAIN_SEPARATOR);
        let mut statement = self
            .connection()?
            .prepare(
                "SELECT id FROM files
                 WHERE root_id = ?1 AND (path = ?2 OR substr(path, 1, length(?3)) = ?3)
                 ORDER BY id",
            )
            .map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map(params![root_id, path, prefix], |row| row.get::<_, i64>(0))
            .map_err(sqlite_to_store_error)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(FileId(row.map_err(sqlite_to_store_error)?));
        }
        Ok(ids)
    }

    /// Store counters.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn counts(&self) -> Result<seeky_core::Counts> {
        db::counts(self.connection()?)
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
        db::document_signature(self.connection()?, path)
    }

    /// One document view by public ID.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn document(&self, doc_id: &str) -> Result<Option<seeky_core::DocumentView>> {
        db::get_document(self.connection()?, doc_id)
    }

    /// Absolute path of one public document ID.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn document_path(&self, doc_id: &str) -> Result<Option<std::path::PathBuf>> {
        db::document_path(self.connection()?, doc_id)
    }

    /// One setting value.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        db::get_setting(self.connection()?, key)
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
        db::missing_filter_metadata(self.connection()?, filter)
    }

    /// Attempt a write on this snapshot's reader connection.
    ///
    /// The connection is `query_only`, so a well-formed write still fails;
    /// used by `reader_connections_reject_writes` (SPEC-0006-R7).
    #[doc(hidden)]
    pub fn attempt_write_for_test(&self) -> Result<()> {
        self.connection()?
            .execute("INSERT INTO settings(key, value) VALUES ('probe', '1')", [])
            .map(|_| ())
            .map_err(sqlite_to_store_error)
    }

    /// Two-level page counts used by the storage report.
    ///
    /// # Errors
    ///
    /// Typed store errors only.
    pub fn page_count(&self) -> Result<u64> {
        let pages: i64 = self
            .connection()?
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .map_err(sqlite_to_store_error)?;
        Ok(u64::try_from(pages).unwrap_or(0))
    }
}

impl Drop for ReadSnapshot {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            let _ = connection.execute_batch("ROLLBACK");
            self.pool.release(connection);
        }
    }
}

/// A sorted, deduplicated set of file IDs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileSet {
    ids: Vec<FileId>,
}

impl FileSet {
    /// Contained IDs.
    #[must_use]
    pub fn ids(&self) -> &[FileId] {
        &self.ids
    }

    /// Whether the set contains one file.
    #[must_use]
    pub fn contains(&self, id: FileId) -> bool {
        self.ids.binary_search(&id).is_ok()
    }

    /// Number of files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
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

impl SearchStore for ReadSnapshot {
    fn all_embeddings(&self) -> Result<Vec<(i64, Vec<f32>)>> {
        let connection = self.connection()?;
        let Some(instance) = self.instance(IndexKind::Vector)? else {
            return Ok(Vec::new());
        };
        if instance.external {
            return Err(IndexError::Unavailable {
                kind: IndexKind::Vector,
            }
            .into());
        }
        db::all_embeddings(connection, instance.instance_id)
    }

    fn bm25_filtered(
        &self,
        query: &str,
        limit: usize,
        filter: Option<&seeky_core::ResolvedFilter>,
    ) -> Result<Vec<(i64, f64)>> {
        let connection = self.connection()?;
        let Some(instance) = self.instance(IndexKind::Lexical)? else {
            return Ok(Vec::new());
        };
        if instance.external {
            return Err(IndexError::Unavailable {
                kind: IndexKind::Lexical,
            }
            .into());
        }
        db::bm25_filtered(connection, instance.instance_id, query, limit, filter)
    }

    fn filename_chunks_filtered(
        &self,
        query: &str,
        limit: usize,
        filter: Option<&seeky_core::ResolvedFilter>,
    ) -> Result<Vec<i64>> {
        let connection = self.connection()?;
        if self.instance(IndexKind::Filename)?.is_none() {
            return Ok(Vec::new());
        }
        db::filename_filtered(connection, query, limit, filter)
    }

    fn chunk_contexts(&self, ids: &[i64]) -> Result<Vec<ChunkContext>> {
        db::chunk_contexts(self.connection()?, ids)
    }

    fn chunk_ids_matching(&self, filter: &seeky_core::ResolvedFilter) -> Result<Vec<i64>> {
        db::chunk_ids_matching(self.connection()?, filter)
    }

    fn missing_filter_metadata(
        &self,
        filter: &seeky_core::ResolvedFilter,
    ) -> Result<Option<&'static str>> {
        db::missing_filter_metadata(self.connection()?, filter)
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
    build_key: String,
    space_key: Option<String>,
    parity_group: Option<String>,
    dimension: Option<i64>,
    metric: Option<String>,
    location: String,
    applied_through: i64,
    units: i64,
    state: String,
}

fn build_generation_snapshot(
    connection: &Connection,
    generation: &crate::schema::GenerationRow,
) -> Result<GenerationSnapshot> {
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
                "SELECT i.id, i.kind, i.modality, i.build_key, i.space_key, i.parity_group,
                        i.dimension, i.metric, i.location, i.applied_through, i.units, i.state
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
                    build_key: row.get(3)?,
                    space_key: row.get(4)?,
                    parity_group: row.get(5)?,
                    dimension: row.get(6)?,
                    metric: row.get(7)?,
                    location: row.get(8)?,
                    applied_through: row.get(9)?,
                    units: row.get(10)?,
                    state: row.get(11)?,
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
            })
        };
        match kind {
            IndexKind::Lexical => snapshot.lexical = retriever,
            IndexKind::Filename => snapshot.filename = retriever,
            IndexKind::Vector => {
                let modality = row.modality.as_deref().and_then(modality_from_str);
                if let Some(modality) = modality {
                    snapshot.vectors.push((modality, retriever));
                }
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
