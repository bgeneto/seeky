//! The as-built index backends behind the SPEC-0006 section 4.4 traits
//! (R20-R24).
//!
//! One adapter per component kind wraps the SQLite queries of [`crate::db`] and
//! presents them as [`LexicalIndex`], [`FilenameIndex`], or [`VectorIndex`]. The
//! adapters share the read snapshot's connection, so their hits belong to the
//! snapshot's transaction (R21), and they take every identity from the instance
//! row: a vector instance reads its dimension, encoding, metric, modality, and
//! space key from its recorded [`VectorSpace`], never from a constant (R24).
//!
//! The writer side of the traits is declared in `seeky-core`; the in-SQLite
//! writer keeps applying changes inside the store-writer's own transaction
//! (section 4.4, R17), so no adapter implements it yet.

use crate::db;
use crate::reader::InstanceRef;
use crate::{LexicalAnalyzer, Result, StoreError};
use rusqlite::Connection;
use seeky_core::{
    BackendDescriptor, ChannelId, FileId, FileSet, FilenameIndex, FilenameQuery, IndexError,
    IndexKind, LexicalIndex, LexicalQuery, Metric, Modality, PassageId, QueryVector, Scored,
    UnitFilter, UnitRef, VectorIndex, VectorSpace,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Write a base-SQL predicate that keeps only files of `files`.
///
/// Returns `false` when the set is empty: the caller then returns no hit
/// without touching the database.
pub(crate) fn push_file_predicate(
    files: Option<&FileSet>,
    column: &str,
    sql: &mut String,
    values: &mut Vec<rusqlite::types::Value>,
) -> bool {
    let Some(files) = files else {
        return true;
    };
    if files.is_empty() {
        return false;
    }
    sql.push_str(" AND ");
    sql.push_str(column);
    sql.push_str(" IN (");
    for (index, file) in files.ids().iter().enumerate() {
        if index > 0 {
            sql.push(',');
        }
        sql.push('?');
        values.push(rusqlite::types::Value::Integer(file.0));
    }
    sql.push(')');
    true
}

/// The read snapshot's connection, shared with the adapters it opens.
///
/// `rusqlite::Connection` is `Send` but not `Sync`, so the adapters reach it
/// through a mutex; one snapshot serves one search, and the lock is never held
/// across user-file I/O.
#[derive(Clone)]
pub(crate) struct SharedConnection(Arc<Mutex<Option<Connection>>>);

impl SharedConnection {
    pub(crate) fn new(connection: Connection) -> Self {
        Self(Arc::new(Mutex::new(Some(connection))))
    }

    /// Take the connection back when the snapshot is dropped.
    pub(crate) fn take(&self) -> Option<Connection> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }

    /// Run one query on the snapshot's connection.
    pub(crate) fn with<T>(&self, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let guard = self.0.lock().map_err(|_| StoreError::WriterClosed)?;
        let connection = guard.as_ref().ok_or(StoreError::WriterClosed)?;
        run(connection)
    }
}

/// A backend slot of one generation: ready, unavailable, or absent.
#[derive(Clone, Debug)]
pub(crate) enum Opened<T> {
    /// The instance can serve.
    Ready(Box<T>),
    /// The instance exists but cannot serve.
    Unavailable,
    /// The channel does not have this component.
    Absent,
}

impl<T> Opened<T> {
    fn get(&self, kind: IndexKind) -> Result<Option<&T>> {
        match self {
            Self::Ready(index) => Ok(Some(index)),
            Self::Unavailable => Err(IndexError::Unavailable { kind }.into()),
            Self::Absent => Ok(None),
        }
    }
}

/// Reduce a store failure to the index error of section 4.6.
fn index_error(backend: &'static str, kind: IndexKind, error: StoreError) -> IndexError {
    match error {
        StoreError::Index(error) => error,
        StoreError::Corrupt { .. } => IndexError::Corrupt { kind },
        StoreError::DiskFull => IndexError::DiskFull,
        StoreError::Io(kind) => IndexError::Io(kind),
        StoreError::Sqlite(code) => IndexError::Backend { backend, code },
        StoreError::NotFound(_) | StoreError::WriterClosed => IndexError::Unavailable { kind },
        StoreError::SchemaTooNew { .. }
        | StoreError::UnrecognizedSchema
        | StoreError::MigrationFailed { .. }
        | StoreError::InsufficientDisk { .. }
        | StoreError::WritesPaused
        | StoreError::GenerationConflict(_) => IndexError::Unavailable { kind },
    }
}

fn descriptor_for(instance: &InstanceRef, backend: &'static str) -> BackendDescriptor {
    BackendDescriptor {
        kind: instance.kind,
        backend,
        backend_version: instance.backend_version,
        build_key: instance.build_key.clone(),
        // Every as-built backend is in SQLite, so its query applies the
        // allowed-file set before the candidate cap (R22).
        supports_pushdown: true,
    }
}

/// The recorded embedding space of one vector instance (R24).
///
/// The values come from the instance row the published snapshot carries, so
/// opening a snapshot costs no query.
fn space_of(instance: &InstanceRef) -> VectorSpace {
    VectorSpace {
        space_key: instance.space_key.clone().unwrap_or_default(),
        parity_group: instance.parity_group.clone().unwrap_or_default(),
        modality: instance.modality.unwrap_or(Modality::Text),
        dimension: instance.dimension.unwrap_or(0),
        encoding: instance
            .encoding
            .clone()
            .unwrap_or_else(|| "f32le".to_string()),
        metric: instance.metric.unwrap_or(Metric::Dot),
    }
}

fn files_of(filter: UnitFilter<'_>) -> Option<&FileSet> {
    match filter {
        UnitFilter::All => None,
        UnitFilter::Files(files) => Some(files),
    }
}

/// The FTS5 lexical backend (SPEC-0006-R23).
///
/// One adapter serves every in-SQLite analyzer variant; the instance's
/// [`LexicalAnalyzer`] decides the backend name it reports and the query
/// translation it needs.
pub struct SqliteLexicalIndex {
    connection: SharedConnection,
    descriptor: BackendDescriptor,
    instance_id: i64,
    analyzer: LexicalAnalyzer,
}

impl SqliteLexicalIndex {
    fn new(
        connection: SharedConnection,
        instance: &InstanceRef,
        analyzer: LexicalAnalyzer,
    ) -> Self {
        Self {
            connection,
            descriptor: descriptor_for(instance, analyzer.backend_name()),
            instance_id: instance.instance_id,
            analyzer,
        }
    }

    /// The FTS5 `MATCH` expression this analyzer accepts.
    ///
    /// The as-built `unicode61` path passes the caller's expression through
    /// untouched (SPEC-0006-R23). The trigram tokenizer rejects a prefix `*`
    /// and cannot match fewer than three characters, so the variant rewrites
    /// the same terms into phrase alternatives; `None` means no term survives.
    fn match_expression(&self, text: &str) -> Option<String> {
        if !self.analyzer.is_trigram() {
            return Some(text.to_string());
        }
        let terms = crate::analyzer::query_terms(text, self.analyzer.min_term_chars());
        if terms.is_empty() {
            return None;
        }
        Some(
            terms
                .iter()
                .map(|term| format!("\"{term}\""))
                .collect::<Vec<_>>()
                .join(" OR "),
        )
    }
}

impl LexicalIndex for SqliteLexicalIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<PassageId>>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let Some(expression) = self.match_expression(&query.text) else {
            return Ok(Vec::new());
        };
        let rows = self
            .connection
            .with(|connection| {
                db::bm25_filtered(connection, self.instance_id, &expression, limit, files)
            })
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Lexical, error))?;
        let mut hits: Vec<Scored<PassageId>> = rows
            .into_iter()
            .map(|(id, score)| Scored {
                unit: PassageId(id),
                // `bm25()` is smaller when better; the trait wants higher.
                score: -(score as f32),
            })
            .collect();
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

/// The SQL filename/path backend (SPEC-0006-R23).
///
/// The as-built order is the PoC's: whole `modified` seconds descending, then
/// title, then ordinal-0 passage id. The trait scores are the ranking positions
/// this order defines; fusion uses ranks, never the raw filename scores
/// (SPEC-0002 section 9.4, ADR-0023).
pub struct SqlFilenameIndex {
    connection: SharedConnection,
    descriptor: BackendDescriptor,
}

impl SqlFilenameIndex {
    fn new(connection: SharedConnection, instance: &InstanceRef) -> Self {
        Self {
            connection,
            descriptor: descriptor_for(instance, "sql-filename"),
        }
    }
}

impl FilenameIndex for SqlFilenameIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<FileId>>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let ids = self
            .connection
            .with(|connection| db::filename_files(connection, &query.text, limit, files))
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Filename, error))?;
        let mut hits: Vec<Scored<FileId>> = Vec::with_capacity(ids.len());
        for id in ids {
            let file = FileId(id);
            if hits.iter().any(|hit| hit.unit == file) {
                continue;
            }
            hits.push(Scored {
                unit: file,
                score: 1.0 / (hits.len() as f32 + 1.0),
            });
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

/// The exact f32 scan backend (SPEC-0006-R23, R24).
pub struct ExactF32VectorIndex {
    connection: SharedConnection,
    descriptor: BackendDescriptor,
    space: VectorSpace,
    instance_id: i64,
}

impl ExactF32VectorIndex {
    fn new(connection: SharedConnection, instance: &InstanceRef) -> Self {
        Self {
            connection,
            descriptor: descriptor_for(instance, "exact-f32"),
            space: space_of(instance),
            instance_id: instance.instance_id,
        }
    }

    /// Validate a query against the recorded space and length (R24).
    fn validate(&self, values: &[f32]) -> std::result::Result<(), IndexError> {
        let got = u32::try_from(values.len()).unwrap_or(u32::MAX);
        if got != self.space.dimension {
            return Err(IndexError::DimensionMismatch {
                expected: self.space.dimension,
                got,
            });
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err(IndexError::NonFiniteVector);
        }
        Ok(())
    }
}

impl VectorIndex for ExactF32VectorIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.space
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        if query.space_key != self.space.space_key {
            return Err(IndexError::SpaceMismatch);
        }
        self.validate(query.values)?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let rows = self
            .connection
            .with(|connection| {
                db::all_embeddings(connection, self.instance_id, self.space.modality, files)
            })
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Vector, error))?;
        let query_norm = match self.space.metric {
            Metric::Dot => 1.0,
            Metric::Cosine => query
                .values
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt(),
        };
        let mut hits = Vec::with_capacity(rows.len());
        for (unit_id, values) in rows {
            let dot: f32 = values
                .iter()
                .zip(query.values.iter())
                .map(|(a, b)| a * b)
                .sum();
            let score = match self.space.metric {
                Metric::Dot => dot,
                Metric::Cosine => {
                    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
                    if query_norm == 0.0 || norm == 0.0 {
                        0.0
                    } else {
                        dot / (norm * query_norm)
                    }
                }
            };
            if !score.is_finite() {
                return Err(IndexError::NonFiniteVector);
            }
            hits.push(Scored {
                unit: match self.space.modality {
                    Modality::Text => UnitRef::Passage(PassageId(unit_id)),
                    Modality::Image => UnitRef::Visual(seeky_core::VisualUnitId(unit_id)),
                },
                score,
            });
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

/// Backend name to constructor: the registry of SPEC-0006 section 4.4.
///
/// A component whose recorded backend is not an as-built one is reported as
/// unavailable instead of being opened with the wrong code.
#[derive(Clone, Copy, Debug, Default)]
pub struct IndexBackends;

impl IndexBackends {
    /// The as-built backends of schema v2.
    #[must_use]
    pub const fn as_built() -> Self {
        Self
    }

    pub(crate) fn lexical(
        &self,
        connection: SharedConnection,
        instance: &InstanceRef,
    ) -> Opened<SqliteLexicalIndex> {
        if instance.external {
            return Opened::Unavailable;
        }
        let Some(analyzer) = instance.analyzer else {
            return Opened::Unavailable;
        };
        if !analyzer.matches_backend(&instance.backend) || analyzer.is_external() {
            return Opened::Unavailable;
        }
        Opened::Ready(Box::new(SqliteLexicalIndex::new(
            connection, instance, analyzer,
        )))
    }

    pub(crate) fn filename(
        &self,
        connection: SharedConnection,
        instance: &InstanceRef,
    ) -> Opened<SqlFilenameIndex> {
        if instance.external || instance.backend != "sql-filename" {
            return Opened::Unavailable;
        }
        Opened::Ready(Box::new(SqlFilenameIndex::new(connection, instance)))
    }

    pub(crate) fn vector(
        &self,
        connection: SharedConnection,
        instance: &InstanceRef,
    ) -> Opened<ExactF32VectorIndex> {
        if instance.external || instance.backend != "exact-f32" {
            return Opened::Unavailable;
        }
        Opened::Ready(Box::new(ExactF32VectorIndex::new(connection, instance)))
    }
}

/// The adapter accessors a read snapshot exposes to the search pipeline.
///
/// Adapters are built from the pinned snapshot rows and perform no I/O, so
/// opening a snapshot stays cheap. Vector adapters open lazily, per modality,
/// so a text query never opens an image instance even when the text channel
/// owns one (SPEC-0006-R28); [`BackendOpenCounts`] lets tests prove it.
pub(crate) struct GenerationIndexes {
    connection: SharedConnection,
    counts: Option<Arc<BackendOpenCounts>>,
    lexical: Opened<SqliteLexicalIndex>,
    filename: Opened<SqlFilenameIndex>,
    vectors: Vec<(
        Modality,
        crate::Retriever,
        OnceLock<Opened<ExactF32VectorIndex>>,
    )>,
}

/// Test seam that counts which index adapters a snapshot actually opens.
///
/// Production never sets it; tests inject it through [`crate::TestHooks`] to
/// prove that serving a text query opens no image-modality instance
/// (SPEC-0006-R28).
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct BackendOpenCounts {
    lexical: AtomicUsize,
    filename: AtomicUsize,
    vectors: Mutex<Vec<Modality>>,
}

impl BackendOpenCounts {
    /// Number of lexical adapters opened.
    #[must_use]
    pub fn lexical_opens(&self) -> usize {
        self.lexical.load(Ordering::SeqCst)
    }

    /// Number of filename adapters opened.
    #[must_use]
    pub fn filename_opens(&self) -> usize {
        self.filename.load(Ordering::SeqCst)
    }

    /// Modalities of the vector adapters opened, in order.
    #[must_use]
    pub fn vector_opens(&self) -> Vec<Modality> {
        self.vectors
            .lock()
            .map(|modalities| modalities.clone())
            .unwrap_or_default()
    }

    fn record_lexical(&self) {
        self.lexical.fetch_add(1, Ordering::SeqCst);
    }

    fn record_filename(&self) {
        self.filename.fetch_add(1, Ordering::SeqCst);
    }

    fn record_vector(&self, modality: Modality) {
        if let Ok(mut modalities) = self.vectors.lock() {
            modalities.push(modality);
        }
    }
}

impl GenerationIndexes {
    /// Open the eagerly opened components of one published generation.
    ///
    /// Lexical and filename components exist only on the text channel (R26);
    /// vector adapters are constructed on first use (R28).
    pub(crate) fn open(
        connection: &SharedConnection,
        generation: Option<&crate::GenerationSnapshot>,
        counts: Option<Arc<BackendOpenCounts>>,
    ) -> Self {
        let backends = IndexBackends::as_built();
        let Some(generation) = generation else {
            return Self {
                connection: connection.clone(),
                counts,
                lexical: Opened::Absent,
                filename: Opened::Absent,
                vectors: Vec::new(),
            };
        };
        let is_text = generation.channel == ChannelId::text();
        let lexical = match (&generation.lexical, is_text) {
            (crate::Retriever::Ready(instance), true) => {
                if let Some(counts) = &counts {
                    counts.record_lexical();
                }
                backends.lexical(connection.clone(), instance)
            }
            (crate::Retriever::Unavailable(_), true) => Opened::Unavailable,
            _ => Opened::Absent,
        };
        let filename = match (&generation.filename, is_text) {
            (crate::Retriever::Ready(instance), true) => {
                if let Some(counts) = &counts {
                    counts.record_filename();
                }
                backends.filename(connection.clone(), instance)
            }
            (crate::Retriever::Unavailable(_), true) => Opened::Unavailable,
            _ => Opened::Absent,
        };
        let vectors = generation
            .vectors
            .iter()
            .map(|(modality, retriever)| (*modality, retriever.clone(), OnceLock::new()))
            .collect();
        Self {
            connection: connection.clone(),
            counts,
            lexical,
            filename,
            vectors,
        }
    }

    pub(crate) fn lexical(&self) -> Result<Option<&dyn LexicalIndex>> {
        Ok(self
            .lexical
            .get(IndexKind::Lexical)?
            .map(|index| index as &dyn LexicalIndex))
    }

    pub(crate) fn filename(&self) -> Result<Option<&dyn FilenameIndex>> {
        Ok(self
            .filename
            .get(IndexKind::Filename)?
            .map(|index| index as &dyn FilenameIndex))
    }

    pub(crate) fn vector(&self, modality: Modality) -> Result<Option<&dyn VectorIndex>> {
        let Some((_, retriever, slot)) = self
            .vectors
            .iter()
            .find(|(candidate, _, _)| *candidate == modality)
        else {
            return Ok(None);
        };
        let opened = slot.get_or_init(|| {
            if let Some(counts) = &self.counts {
                counts.record_vector(modality);
            }
            match retriever {
                crate::Retriever::Ready(instance) => {
                    IndexBackends::as_built().vector(self.connection.clone(), instance)
                }
                crate::Retriever::Unavailable(_) => Opened::Unavailable,
                crate::Retriever::Absent => Opened::Absent,
            }
        });
        Ok(opened
            .get(IndexKind::Vector)?
            .map(|index| index as &dyn VectorIndex))
    }

    /// Whether the modality's vector instance is ready, without opening it.
    pub(crate) fn vector_available(&self, modality: Modality) -> bool {
        self.vectors.iter().any(|(candidate, retriever, _)| {
            *candidate == modality && matches!(retriever, crate::Retriever::Ready(_))
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use rusqlite::params;

    /// An in-memory schema-v2 database with one file and one passage.
    fn memory() -> SharedConnection {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .unwrap();
        connection
            .execute(
                "INSERT INTO roots(id, path, created_at, watch_enabled)
                 VALUES ('root-1', '/corpus', 0, 0)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO files(
                   id, doc_id, root_id, rel_path, path, title, ext, size, modified,
                   modified_ns, status, indexed_at
                 ) VALUES (1, 'doc-1', 'root-1', 'f.txt', '/f.txt', 'f', 'txt', 1, 0, 0,
                           'indexed', 0)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO passages(
                   id, file_id, chunking_id, ordinal, text, start_offset, end_offset
                 ) VALUES (1, 1, 1, 0, 'alpha', 0, 5)",
                [],
            )
            .unwrap();
        SharedConnection::new(connection)
    }

    fn db<T>(shared: &SharedConnection, run: impl FnOnce(&Connection) -> T) -> T {
        let guard = shared.0.lock().unwrap();
        run(guard.as_ref().unwrap())
    }

    /// One ready text vector instance of `dimension` with a single unit vector.
    fn insert_instance(connection: &Connection, dimension: u32) -> i64 {
        let space_key = format!("space-{dimension}");
        connection
            .execute(
                "INSERT INTO index_instances(
                   kind, modality, backend, backend_version, build_key, space_key,
                   parity_group, dimension, encoding, metric, location, state,
                   applied_through, units
                 ) VALUES ('vector', 'text', 'exact-f32', 1, ?1, ?2, 'pg', ?3, 'f32le',
                           'dot', 'sqlite', 'ready', 0, 1)",
                params![
                    format!("build-{dimension}"),
                    space_key,
                    i64::from(dimension)
                ],
            )
            .unwrap();
        let instance_id = connection.last_insert_rowid();
        let embed_key = vec![(dimension % 251) as u8; 32];
        let mut bytes = Vec::with_capacity(dimension as usize * 4);
        for index in 0..dimension {
            let value = if index == 0 { 1.0_f32 } else { 0.0 };
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        connection
            .execute(
                "INSERT INTO embedding_cache(
                   space_key, embed_key, encoding, dimension, vector, created_at
                 ) VALUES (?1, ?2, 'f32le', ?3, ?4, 0)",
                params![
                    format!("space-{dimension}"),
                    embed_key,
                    i64::from(dimension),
                    bytes
                ],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
                 VALUES (?1, 'passage', 1, ?2)",
                params![instance_id, embed_key],
            )
            .unwrap();
        instance_id
    }

    fn instance_ref(instance_id: i64, dimension: u32) -> InstanceRef {
        InstanceRef {
            instance_id,
            kind: IndexKind::Vector,
            modality: Some(Modality::Text),
            build_key: format!("build-{dimension}"),
            backend: "exact-f32".into(),
            backend_version: 1,
            encoding: Some("f32le".into()),
            space_key: Some(format!("space-{dimension}")),
            parity_group: Some("pg".into()),
            dimension: Some(dimension),
            metric: Some(Metric::Dot),
            applied_through: seeky_core::ChangeSeq(0),
            units: 1,
            external: false,
            analyzer: None,
        }
    }

    fn drop_instance(shared: &SharedConnection, instance_id: i64, dimension: u32) {
        db(shared, |connection| {
            connection
                .execute(
                    "DELETE FROM vector_entries WHERE instance_id = ?1",
                    params![instance_id],
                )
                .unwrap();
            connection
                .execute(
                    "DELETE FROM index_instances WHERE id = ?1",
                    params![instance_id],
                )
                .unwrap();
            connection
                .execute(
                    "DELETE FROM embedding_cache WHERE space_key = ?1",
                    params![format!("space-{dimension}")],
                )
                .unwrap();
        });
    }

    #[test]
    fn vector_index_accepts_any_recorded_dimension() {
        // SPEC-0006-R24: the dimension is the instance's, in 1..=4096.
        let shared = memory();
        for dimension in 1..=4096_u32 {
            let instance_id = db(&shared, |connection| insert_instance(connection, dimension));
            let index =
                ExactF32VectorIndex::new(shared.clone(), &instance_ref(instance_id, dimension));
            assert_eq!(index.space().dimension, dimension);
            let values = vec![1.0_f32; dimension as usize];
            let query = QueryVector {
                space_key: index.space().space_key.as_str(),
                values: &values,
            };
            let hits = index.search(&query, UnitFilter::All, 1).expect("search");
            assert_eq!(hits.len(), 1, "dimension {dimension}");
            assert_eq!(hits[0].unit, UnitRef::Passage(PassageId(1)));
            assert!((hits[0].score - 1.0).abs() < 1e-6, "dimension {dimension}");
            drop_instance(&shared, instance_id, dimension);
        }
    }

    #[test]
    fn wrong_length_vector_is_rejected() {
        // SPEC-0006-R24: the instance returns DimensionMismatch.
        let shared = memory();
        let instance_id = db(&shared, |connection| insert_instance(connection, 4));
        let index = ExactF32VectorIndex::new(shared.clone(), &instance_ref(instance_id, 4));
        let values = [1.0_f32, 0.0, 0.0];
        let query = QueryVector {
            space_key: index.space().space_key.as_str(),
            values: &values,
        };
        let error = index
            .search(&query, UnitFilter::All, 5)
            .expect_err("reject");
        assert!(matches!(
            error,
            IndexError::DimensionMismatch {
                expected: 4,
                got: 3
            }
        ));
        // Nothing changed: a valid query still serves the stored unit.
        let values = [1.0_f32, 0.0, 0.0, 0.0];
        let query = QueryVector {
            space_key: index.space().space_key.as_str(),
            values: &values,
        };
        assert_eq!(
            index
                .search(&query, UnitFilter::All, 5)
                .expect("search")
                .len(),
            1
        );
    }

    #[test]
    fn non_finite_vector_is_rejected() {
        // SPEC-0006-R24: NaN or an infinity is NonFiniteVector.
        let shared = memory();
        let instance_id = db(&shared, |connection| insert_instance(connection, 4));
        let index = ExactF32VectorIndex::new(shared.clone(), &instance_ref(instance_id, 4));
        for values in [
            [1.0_f32, f32::NAN, 0.0, 0.0],
            [1.0_f32, 0.0, f32::INFINITY, 0.0],
        ] {
            let query = QueryVector {
                space_key: index.space().space_key.as_str(),
                values: &values,
            };
            let error = index
                .search(&query, UnitFilter::All, 5)
                .expect_err("reject");
            assert!(matches!(error, IndexError::NonFiniteVector));
        }
        assert_eq!(
            index
                .search(
                    &QueryVector {
                        space_key: index.space().space_key.as_str(),
                        values: &[1.0_f32, 0.0, 0.0, 0.0],
                    },
                    UnitFilter::All,
                    5
                )
                .expect("search")
                .len(),
            1
        );
    }

    #[test]
    fn foreign_space_key_is_rejected() {
        // SPEC-0006-R24/R33: the instance compares the recorded space key.
        let shared = memory();
        let instance_id = db(&shared, |connection| insert_instance(connection, 2));
        let index = ExactF32VectorIndex::new(shared.clone(), &instance_ref(instance_id, 2));
        let values = [1.0_f32, 0.0];
        let query = QueryVector {
            space_key: "another-space",
            values: &values,
        };
        assert!(matches!(
            index
                .search(&query, UnitFilter::All, 5)
                .expect_err("reject"),
            IndexError::SpaceMismatch
        ));
    }
}
