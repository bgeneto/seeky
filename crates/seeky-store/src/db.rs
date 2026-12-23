//! As-built SQLite queries over schema v2.
//!
//! These are the FTS5 lexical, filename, and exact-f32 functions the PoC
//! exposed, re-pointed at `files`/`passages` behind generation instances.
//! Since WP-2.5 the index adapters of [`crate::index`] own them and the search
//! crate reaches them only through the SPEC-0006 section 4.4 traits.
//!
//! Every function takes the instance it belongs to: one lexical instance is one
//! `lexical_fts_<id>` table, so two generations never share analyzer state.

use crate::error::sqlite_to_store_error;
use crate::index::{MAX_INLINE_FILE_BINDS, push_file_predicate};
use crate::{Result, StoreError};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    Coverage, DocumentDigest, EntityKind, FileId, FileSet, IndexError, IndexKind, JobErrorKind,
    Locator, Modality, PartialReason, PartialReasonCount, PassageDigest, PassageId, ResolvedFilter,
    Root, SkippedReasonCount, StoreComponent, VectorSpace,
};
use unicode_normalization::UnicodeNormalization;

/// One chunk as the indexing pipeline prepared it.
#[derive(Clone, Debug)]
pub struct ChunkInput {
    /// Passage text.
    pub text: String,
    /// Page number when the extractor reports one.
    pub page: Option<i64>,
    /// Start character offset in the document view.
    pub start: i64,
    /// End character offset in the document view.
    pub end: i64,
    /// Embedding of the passage, in the active generation's space.
    pub embedding: Option<Vec<f32>>,
}

/// One hydrated passage plus its file metadata.
pub use seeky_core::ChunkContext;

/// One file record submitted by the indexing pipeline.
#[derive(Clone, Debug)]
pub struct FileRecord {
    /// Owning root.
    pub root_id: String,
    /// Absolute indexed path in OS form.
    pub path: std::path::PathBuf,
    /// Display title.
    pub title: String,
    /// Lowercase extension without a dot.
    pub ext: String,
    /// Size in bytes.
    pub size: i64,
    /// Modified time in whole seconds.
    pub modified: i64,
    /// Modified time in UTC nanoseconds.
    pub modified_ns: i64,
    /// OS file identity, when the platform exposes one (SPEC-0007-R28).
    pub file_key: Option<String>,
    /// BCP-47 language tag the extractor or identifier produced, when known
    /// (SPEC-0008-R14, SPEC-0007-R16).
    pub language: Option<String>,
    /// Hidden deterministic document context (bilingual normalized dates,
    /// ADR-0077, SPEC-0006-R56). Indexed into contentless FTS5 on passage 0
    /// and never surfaced in snippets.
    pub doc_context: Option<String>,
    /// Count of replacement characters (`U+FFFD`) emitted during text decoding
    /// (SPEC-0008-R7, ADR-0087, SPEC-0006-R58).
    pub lossy_replacements: u32,
    /// Document text (the `file_contents` view).
    /// The extraction recipe that produced `content` (ADR-0091,
    /// SPEC-0006-R59). `None` writes NULL, read as recipe version 1.
    pub extract_recipe: Option<seeky_core::ExtractRecipe>,
    pub content: String,
}

/// One passage submitted with a file.
///
/// A passage carries no vector: the fast-lane commit never embeds, and a
/// generation's vectors arrive through
/// [`crate::WriteCommand::CommitEmbeddings`] (SPEC-0007 §4.6, F8).
#[derive(Clone, Debug)]
pub struct PassageRecord {
    /// Zero-based ordinal inside the file.
    pub ordinal: i64,
    /// Passage text.
    pub text: String,
    /// Page number when known.
    pub page: Option<i64>,
    /// Start character offset.
    pub start: i64,
    /// End character offset.
    pub end: i64,
    /// Versioned token estimate, when the caller computed one (SPEC-0007-R16).
    pub token_len: Option<u32>,
    /// Passage locator inside its document, when extraction supplied one
    /// (SPEC-0006 §4.2, SPEC-0011-R21).
    pub locator: Option<Locator>,
    /// In-document heading path the embedding input carries (SPEC-0008-R18).
    pub heading_path: Option<String>,
}

/// Retrieval-unit kind of a vector entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnitKind {
    /// A passage of the text channel.
    Passage,
    /// A visual unit of an image-modality channel.
    Visual,
}

impl UnitKind {
    /// Store representation.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Passage => "passage",
            Self::Visual => "visual",
        }
    }
}

/// One vector to cache and to map into one generation's instance.
///
/// Folds the pre-v0.3 `VectorRecord` and `CacheRecord` into one value so the
/// cache entry and the vector entry are written by the same transaction
/// (SPEC-0007 §4.6, Q2, Q3b).
#[derive(Clone, Debug)]
pub struct EmbeddedUnit {
    /// Retrieval unit the vector belongs to.
    pub unit: seeky_core::UnitRef,
    /// Parity group the vector was produced under; shared variants reuse it.
    pub parity_group: String,
    /// The cache preimage (the embedding input exactly as embedded). Never
    /// logged, never persisted: only its hash is.
    pub input: String,
    /// Vector values.
    pub values: Vec<f32>,
}

/// One cache lookup request: the unit and its cache preimage (SPEC-0007 §4.6).
#[derive(Clone, Debug)]
pub struct EmbedRequest {
    /// Retrieval unit the lookup is for.
    pub unit: seeky_core::UnitRef,
    /// Cache preimage.
    pub input: String,
}

/// One cache lookup result (SPEC-0007 §4.6).
#[derive(Clone, Debug)]
pub enum CacheLookup {
    /// The vector is cached for this space and preimage.
    Hit(std::sync::Arc<[f32]>),
    /// The passage must be embedded.
    Miss,
}

/// FTS5 table name of one lexical instance.
pub(crate) fn lexical_table_name(instance_id: i64) -> String {
    format!("lexical_fts_{instance_id}")
}

pub(crate) fn now_secs() -> i64 {
    seeky_core::now_secs()
}

fn root_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Root> {
    Ok(Root {
        id: row.get(0)?,
        path: row.get(1)?,
        documents: row.get(2)?,
        watch_enabled: row.get::<_, i64>(3)? != 0,
    })
}

const ROOT_SELECT: &str = "SELECT r.id, r.path,
            (SELECT COUNT(*) FROM files f WHERE f.root_id = r.id),
            r.watch_enabled
     FROM roots r";

pub(crate) fn root_path(conn: &Connection, id: &str) -> Result<String> {
    conn.query_row("SELECT path FROM roots WHERE id = ?1", params![id], |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .map_err(sqlite_to_store_error)?
    .ok_or(StoreError::NotFound(EntityKind::Root))
}

pub(crate) fn get_root(conn: &Connection, id: &str) -> Result<Option<Root>> {
    conn.query_row(
        &format!("{ROOT_SELECT} WHERE r.id = ?1"),
        params![id],
        root_from_row,
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn get_root_by_path(conn: &Connection, path: &str) -> Result<Option<Root>> {
    conn.query_row(
        &format!("{ROOT_SELECT} WHERE r.path = ?1"),
        params![path],
        root_from_row,
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn list_roots(conn: &Connection) -> Result<Vec<Root>> {
    let mut statement = conn
        .prepare(&format!("{ROOT_SELECT} ORDER BY r.path"))
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], root_from_row)
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

pub(crate) fn insert_root(conn: &Connection, path: &str) -> Result<Root> {
    let id = crate::hash_key(path.as_bytes());
    conn.execute(
        "INSERT INTO roots(id, path, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(path) DO NOTHING",
        params![id, path, now_secs()],
    )
    .map_err(sqlite_to_store_error)?;
    get_root_by_path(conn, path)?.ok_or(StoreError::NotFound(EntityKind::Root))
}

pub(crate) fn set_root_watching(conn: &Connection, id: &str, enabled: bool) -> Result<()> {
    let changed = conn
        .execute(
            "UPDATE roots SET watch_enabled = ?1 WHERE id = ?2",
            params![enabled as i64, id],
        )
        .map_err(sqlite_to_store_error)?;
    if changed == 0 {
        return Err(StoreError::NotFound(EntityKind::Root));
    }
    Ok(())
}

const PASSAGE_ID_HIGH: &str = "passage_id_high";

fn passage_id_high(conn: &Connection) -> Result<i64> {
    let value: Option<String> = conn
        .prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .map_err(sqlite_to_store_error)?
        .query_row(params![PASSAGE_ID_HIGH], |row| row.get(0))
        .optional()
        .map_err(sqlite_to_store_error)?;
    match value {
        None => Ok(0),
        Some(text) => text.parse().map_err(|_| StoreError::Corrupt {
            component: seeky_core::StoreComponent::Database,
        }),
    }
}

fn set_passage_id_high(conn: &Connection, high: i64) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![PASSAGE_ID_HIGH, high.to_string()])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Reserve `count` new passage ids and return the first.
///
/// Passage ids are never reused. `passages.id` is a plain rowid, which SQLite
/// hands out again once the highest rows are deleted; a vector entry, a
/// lexical row, or an embedding batch still in flight for the deleted row
/// would then describe the new passage with another text's vector or terms.
/// The high-water mark in `store_meta` only grows, and it never falls below
/// the largest id in the table, so ids from a store written before the mark
/// existed are respected too.
pub(crate) fn allocate_passage_ids(conn: &Connection, count: usize) -> Result<i64> {
    let largest: i64 = conn
        .prepare_cached("SELECT COALESCE(MAX(id), 0) FROM passages")
        .map_err(sqlite_to_store_error)?
        .query_row([], |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    let first = passage_id_high(conn)?.max(largest).saturating_add(1);
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    if count > 0 {
        set_passage_id_high(conn, first.saturating_add(count - 1))?;
    }
    Ok(first)
}

/// Remove index rows whose unit no longer exists, at open.
///
/// Builds before this repair deleted passages without their index rows (a
/// root removal cascaded past them; an OCR re-run replaced passages and kept
/// their vectors), and passage ids are reused once the highest rows are gone,
/// so a leftover row could attach a dead passage's vector or terms to a new
/// passage. In-SQLite vector entries without their passage or visual unit are
/// deleted, and an in-SQLite lexical table whose row count differs from
/// `passages` is rebuilt from its content table. Returns the vector entries
/// pruned and the lexical tables rebuilt. External instances are left to their
/// own verification.
pub(crate) fn prune_dead_index_rows(conn: &Connection) -> Result<(usize, usize)> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let repaired = (|| -> Result<(usize, usize)> {
        let pruned = prune_dead_vectors(conn)?;
        let mismatched = mismatched_lexical(conn)?;
        for (instance, chunking_id) in &mismatched {
            crate::schema::rebuild_lexical_instance(conn, *instance, *chunking_id, &|| false)?;
        }
        Ok((pruned, mismatched.len()))
    })();
    match repaired {
        Ok(counts) => {
            conn.execute_batch("COMMIT")
                .map_err(sqlite_to_store_error)?;
            Ok(counts)
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// The vector half of [`prune_dead_index_rows`]: raise the passage id
/// high-water mark and delete the entries without a unit. Returns how many.
pub(crate) fn prune_dead_vectors(conn: &Connection) -> Result<usize> {
    // Before anything is pruned, the high-water mark covers every passage
    // id any row still names, so none of them is handed out again.
    let named: i64 = conn
        .query_row(
            "SELECT MAX(
               (SELECT COALESCE(MAX(id), 0) FROM passages),
               (SELECT COALESCE(MAX(unit_id), 0) FROM vector_entries
                WHERE unit_kind = 'passage'))",
            [],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    if named > passage_id_high(conn)? {
        set_passage_id_high(conn, named)?;
    }
    let mut pruned = 0;
    for (unit_kind, unit_table) in [("passage", "passages"), ("visual", "visual_units")] {
        pruned += conn
            .execute(
                &format!(
                    "DELETE FROM vector_entries
                     WHERE unit_kind = ?1
                       AND instance_id IN (
                         SELECT id FROM index_instances
                         WHERE kind = 'vector' AND location = 'sqlite')
                       AND NOT EXISTS (
                         SELECT 1 FROM {unit_table} u WHERE u.id = vector_entries.unit_id)"
                ),
                params![unit_kind],
            )
            .map_err(sqlite_to_store_error)?;
    }
    if pruned > 0 {
        crate::status_rows::Totals::forget(conn)?;
        conn.execute(
            "UPDATE index_instances
             SET units = (SELECT COUNT(*) FROM vector_entries ve
                          WHERE ve.instance_id = index_instances.id)
             WHERE kind = 'vector' AND location = 'sqlite'",
            [],
        )
        .map_err(sqlite_to_store_error)?;
    }
    Ok(pruned)
}

/// The in-SQLite lexical instances whose row count differs from their passages,
/// with the chunking that owns those.
pub(crate) fn mismatched_lexical(conn: &Connection) -> Result<Vec<(i64, Option<i64>)>> {
    let lexical: Vec<(i64, Option<i64>)> = {
        let mut statement = conn
            .prepare(
                "SELECT i.id, g.chunking_id FROM index_instances i
                 LEFT JOIN generation_components gc ON gc.instance_id = i.id
                 LEFT JOIN generations g ON g.id = gc.generation_id
                 WHERE i.kind = 'lexical' AND i.location = 'sqlite'",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut mismatched = Vec::new();
    for (instance, chunking_id) in lexical {
        let table = lexical_table_name(instance);
        let docsize = format!("{table}_docsize");
        let present: Option<String> = conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![docsize],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        if present.is_none() {
            continue;
        }
        let passages: i64 = if let Some(chunking_id) = chunking_id {
            conn.query_row(
                "SELECT COUNT(*) FROM passages WHERE chunking_id = ?1",
                params![chunking_id],
                |row| row.get(0),
            )
        } else {
            conn.query_row("SELECT COUNT(*) FROM passages", [], |row| row.get(0))
        }
        .map_err(sqlite_to_store_error)?;
        let rows: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM \"{docsize}\""), [], |row| {
                row.get(0)
            })
            .map_err(sqlite_to_store_error)?;
        if rows != passages {
            mismatched.push((instance, chunking_id));
        }
    }
    Ok(mismatched)
}

pub(crate) fn remove_root(conn: &Connection, id: &str) -> Result<()> {
    let changed = conn
        .execute("DELETE FROM roots WHERE id = ?1", params![id])
        .map_err(sqlite_to_store_error)?;
    if changed == 0 {
        return Err(StoreError::NotFound(EntityKind::Root));
    }
    Ok(())
}

pub(crate) fn counts(conn: &Connection) -> Result<seeky_core::Counts> {
    let one = |sql: &str| -> Result<i64> {
        conn.query_row(sql, [], |row| row.get(0))
            .map_err(sqlite_to_store_error)
    };
    Ok(seeky_core::Counts {
        documents: one("SELECT COUNT(*) FROM files")?,
        chunks: one("SELECT COUNT(*) FROM passages")?,
        roots: one("SELECT COUNT(*) FROM roots")?,
        embeddings: one("SELECT COUNT(*) FROM vector_entries")?,
    })
}

pub(crate) fn document_signature(
    conn: &Connection,
    path: &std::path::Path,
) -> Result<Option<seeky_core::FileSignature>> {
    let path = path.to_string_lossy();
    let mut statement = conn
        .prepare_cached("SELECT size, modified_ns FROM files WHERE path = ?1")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_row(params![path.as_ref()], |row| {
            Ok(seeky_core::FileSignature {
                size: row.get(0)?,
                modified_ns: row.get(1)?,
            })
        })
        .optional()
        .map_err(sqlite_to_store_error)
}

/// Committed file signatures of one root, for the startup reconcile
/// (SPEC-0007 §5.6, R27-R28).
///
/// The read carries the persisted OS identity so the walk can recognize a
/// rename without re-extracting the file; it never touches a user file.
pub(crate) fn reconcile_files(
    conn: &Connection,
    root_id: &str,
) -> Result<Vec<seeky_core::ReconcileFile>> {
    let mut statement = conn
        .prepare(
            "SELECT id, path, rel_path, size, modified_ns, file_key
             FROM files WHERE root_id = ?1 ORDER BY path",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![root_id], |row| {
            Ok(seeky_core::ReconcileFile {
                file_id: FileId(row.get(0)?),
                path: row.get(1)?,
                rel_path: row.get(2)?,
                size: row.get(3)?,
                modified_ns: row.get(4)?,
                file_key: row.get(5)?,
            })
        })
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

pub(crate) fn known_rel_paths(conn: &Connection, root_id: &str) -> Result<Vec<String>> {
    let mut statement = conn
        .prepare(
            "SELECT rel_path FROM files WHERE root_id = ?1
             UNION
             SELECT rel_path FROM jobs WHERE root_id = ?1 AND state = 'pending'
             ORDER BY rel_path",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![root_id], |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

pub(crate) fn document_path(conn: &Connection, doc_id: &str) -> Result<Option<std::path::PathBuf>> {
    conn.query_row(
        "SELECT path FROM files WHERE doc_id = ?1",
        params![doc_id],
        |row| row.get::<_, String>(0).map(std::path::PathBuf::from),
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

/// Lightweight path + extension lookup for preview metadata without
/// decompressing passages (SPEC-0002-R64).
pub(crate) fn document_file_meta(
    conn: &Connection,
    doc_id: &str,
) -> Result<Option<(std::path::PathBuf, String)>> {
    conn.query_row(
        "SELECT path, ext FROM files WHERE doc_id = ?1",
        params![doc_id],
        |row| {
            Ok((
                std::path::PathBuf::from(row.get::<_, String>(0)?),
                row.get(1)?,
            ))
        },
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn last_indexed_at(conn: &Connection) -> Result<Option<i64>> {
    conn.query_row("SELECT MAX(indexed_at) FROM files", [], |row| row.get(0))
        .optional()
        .map(std::option::Option::flatten)
        .map_err(sqlite_to_store_error)
}

pub(crate) fn get_document(
    conn: &Connection,
    doc_id: &str,
) -> Result<Option<seeky_core::DocumentView>> {
    let record = conn
        .query_row(
            "SELECT f.doc_id, f.title, f.path, f.ext, f.size, f.modified, f.id
             FROM files f
             WHERE f.doc_id = ?1",
            params![doc_id],
            |row| {
                Ok((
                    seeky_core::DocumentView {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        path: row.get(2)?,
                        ext: row.get(3)?,
                        size: row.get(4)?,
                        modified: row.get(5)?,
                        content: String::new(),
                        coverage: None,
                    },
                    row.get::<_, i64>(6)?,
                ))
            },
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some((mut document, file_id)) = record else {
        return Ok(None);
    };
    document.content = reconstruct_document_content(conn, file_id)?;
    document.coverage = file_coverage(conn, file_id)?;
    Ok(Some(document))
}

/// Reconstruct a document preview from its ordered passages (SPEC-0006-R42).
///
/// Extracted passages carry character offsets into the normalized document, so
/// overlapping passages are stitched by skipping the repeated prefix. OCR
/// passages and capped files reset or omit their offsets; those fall back to a
/// newline join, which never duplicates or drops characters.
fn reconstruct_document_content(conn: &Connection, file_id: i64) -> Result<String> {
    let chunking: Option<i64> = conn
        .query_row(
            "SELECT chunking_id FROM generations
             WHERE channel_id = 'text' AND state = 'active' AND chunking_id IS NOT NULL
             ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?
        .flatten();
    let rows: Vec<(Vec<u8>, i64, i64, String)> = if let Some(chunking) = chunking {
        let mut statement = conn
            .prepare(
                "SELECT text_zstd, start_offset, end_offset, source FROM passages
                 WHERE file_id = ?1 AND chunking_id = ?2 ORDER BY ordinal",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![file_id, chunking], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    } else {
        let mut statement = conn
            .prepare(
                "SELECT text_zstd, start_offset, end_offset, source FROM passages
                 WHERE file_id = ?1 ORDER BY ordinal",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![file_id], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut passages = Vec::with_capacity(rows.len());
    for (compressed, start, end, source) in rows {
        passages.push((
            crate::codec::decompress_passage(&compressed)?,
            start,
            end,
            source == "extracted",
        ));
    }
    Ok(stitch_document(&passages))
}

/// Project a bounded text context window around a winning passage without
/// decompressing the entire document (SPEC-0002-R63, ADR-0084).
pub(crate) fn preview_text_context(
    conn: &Connection,
    doc_id: &str,
    chunk_id: Option<i64>,
    snippet_start_utf8: Option<usize>,
    snippet_end_utf8: Option<usize>,
    max_bytes: usize,
) -> Result<Option<seeky_core::TextContextWindow>> {
    let file_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM files WHERE doc_id = ?1",
            params![doc_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(file_id) = file_id else {
        return Ok(None);
    };

    let budget = max_bytes.clamp(
        seeky_core::MIN_PREVIEW_CONTEXT_BYTES,
        seeky_core::MAX_PREVIEW_CONTEXT_BYTES,
    );

    if let (Some(cid), Some(start_utf8), Some(end_utf8)) =
        (chunk_id, snippet_start_utf8, snippet_end_utf8)
        && start_utf8 <= end_utf8
    {
        let target: Option<(i64, i64, i64)> = conn
            .query_row(
                "SELECT file_id, chunking_id, ordinal FROM passages WHERE id = ?1",
                params![cid],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;

        if let Some((row_file_id, chunking_id, target_ordinal)) = target
            && row_file_id == file_id
        {
            let low = target_ordinal.saturating_sub(1);
            let high = target_ordinal.saturating_add(1);
            let mut statement = conn
                .prepare(
                    "SELECT ordinal, text_zstd, start_offset, end_offset, source
                     FROM passages
                     WHERE file_id = ?1 AND chunking_id = ?2 AND ordinal BETWEEN ?3 AND ?4
                     ORDER BY ordinal",
                )
                .map_err(sqlite_to_store_error)?;
            let rows = statement
                .query_map(params![file_id, chunking_id, low, high], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Vec<u8>>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)?;

            let mut passages = Vec::with_capacity(rows.len());
            for (ordinal, compressed, start, end, source) in rows {
                passages.push((
                    ordinal,
                    crate::codec::decompress_passage(&compressed)?,
                    start,
                    end,
                    source == "extracted",
                ));
            }

            if let Some((_, winning_text, _, _, _)) =
                passages.iter().find(|(ord, ..)| *ord == target_ordinal)
                && end_utf8 <= winning_text.len()
                && winning_text.is_char_boundary(start_utf8)
                && winning_text.is_char_boundary(end_utf8)
            {
                let has_earlier: bool = conn
                    .query_row(
                        "SELECT EXISTS(
                            SELECT 1 FROM passages
                            WHERE file_id = ?1 AND chunking_id = ?2 AND ordinal < ?3
                        )",
                        params![file_id, chunking_id, low],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(sqlite_to_store_error)?
                    != 0;
                let has_later: bool = conn
                    .query_row(
                        "SELECT EXISTS(
                            SELECT 1 FROM passages
                            WHERE file_id = ?1 AND chunking_id = ?2 AND ordinal > ?3
                        )",
                        params![file_id, chunking_id, high],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(sqlite_to_store_error)?
                    != 0;

                if let Some((stitched, win_start, _win_end)) =
                    stitch_window(&passages, target_ordinal)
                {
                    let abs_start = win_start + start_utf8;
                    let abs_end = win_start + end_utf8;
                    let before_full = &stitched[..abs_start];
                    let snippet = stitched[abs_start..abs_end].to_string();
                    let after_full = &stitched[abs_end..];
                    let (before, after, trimmed_left, trimmed_right) =
                        trim_context_window(before_full, after_full, snippet.len(), budget);
                    return Ok(Some(seeky_core::TextContextWindow {
                        before,
                        snippet,
                        after,
                        leading_truncated: has_earlier || trimmed_left,
                        trailing_truncated: has_later || trimmed_right,
                        aligned: true,
                    }));
                }
            }
        }
    }

    // Fallback: opening 1-2 passages (no full-document decompression).
    let chunking: Option<i64> = conn
        .query_row(
            "SELECT chunking_id FROM generations
             WHERE channel_id = 'text' AND state = 'active' AND chunking_id IS NOT NULL
             ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?
        .flatten();
    let rows: Vec<(Vec<u8>, i64, i64, String)> = if let Some(chunking) = chunking {
        let mut statement = conn
            .prepare(
                "SELECT text_zstd, start_offset, end_offset, source FROM passages
                 WHERE file_id = ?1 AND chunking_id = ?2 ORDER BY ordinal LIMIT 3",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![file_id, chunking], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    } else {
        let mut statement = conn
            .prepare(
                "SELECT text_zstd, start_offset, end_offset, source FROM passages
                 WHERE file_id = ?1 ORDER BY ordinal LIMIT 3",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![file_id], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let has_more = rows.len() > 2;
    let mut passages = Vec::with_capacity(rows.len().min(2));
    for (compressed, start, end, source) in rows.into_iter().take(2) {
        passages.push((
            crate::codec::decompress_passage(&compressed)?,
            start,
            end,
            source == "extracted",
        ));
    }
    let stitched = stitch_document(&passages);
    let (after, trimmed_right) = trim_right_utf8(&stitched, budget);
    Ok(Some(seeky_core::TextContextWindow {
        before: String::new(),
        snippet: String::new(),
        after,
        leading_truncated: false,
        trailing_truncated: has_more || trimmed_right,
        aligned: false,
    }))
}

fn stitch_window(
    passages: &[(i64, String, i64, i64, bool)],
    target_ordinal: i64,
) -> Option<(String, usize, usize)> {
    let mut content = String::new();
    let mut cursor = 0_usize;
    let mut win_span = None;
    for (ordinal, text, start, end, extracted) in passages {
        let is_target = *ordinal == target_ordinal;
        if text.is_empty() {
            if is_target {
                let pos = content.len();
                win_span = Some((pos, pos));
            }
            continue;
        }
        let start = usize::try_from((*start).max(0)).unwrap_or(0);
        let end = usize::try_from((*end).max(0)).unwrap_or(start);
        if *extracted && start <= cursor && end >= cursor {
            let skip = cursor.saturating_sub(start).min(text.chars().count());
            let overlap_bytes = text.char_indices().nth(skip).map_or(text.len(), |(i, _)| i);
            if is_target {
                let overlap_prefix = &text[..overlap_bytes];
                if skip > 0 && content.ends_with(overlap_prefix) {
                    content.truncate(content.len() - overlap_prefix.len());
                } else if skip > 0 && !content.is_empty() && !content.ends_with('\n') {
                    content.push('\n');
                }
                let win_start = content.len();
                content.push_str(text);
                win_span = Some((win_start, content.len()));
            } else {
                content.push_str(&text[overlap_bytes..]);
            }
            cursor = cursor
                .max(end)
                .max(start.saturating_add(text.chars().count()));
        } else if *extracted && start >= cursor {
            if !content.is_empty() {
                content.push('\n');
            }
            let win_start = content.len();
            content.push_str(text);
            if is_target {
                win_span = Some((win_start, content.len()));
            }
            cursor = start.saturating_add(text.chars().count()).max(end);
        } else {
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            let win_start = content.len();
            content.push_str(text);
            if is_target {
                win_span = Some((win_start, content.len()));
            }
            cursor = cursor
                .max(start.saturating_add(text.chars().count()))
                .max(end);
        }
    }
    win_span.map(|(s, e)| (content, s, e))
}

fn trim_context_window(
    before_full: &str,
    after_full: &str,
    snippet_bytes: usize,
    budget: usize,
) -> (String, String, bool, bool) {
    let remaining = budget.saturating_sub(snippet_bytes);
    let half = remaining / 2;
    let (before_budget, after_budget) = if before_full.len() <= half {
        (
            before_full.len(),
            remaining.saturating_sub(before_full.len()),
        )
    } else if after_full.len() <= remaining.saturating_sub(half) {
        (remaining.saturating_sub(after_full.len()), after_full.len())
    } else {
        (half, remaining.saturating_sub(half))
    };
    let (before, trimmed_left) = trim_left_utf8(before_full, before_budget);
    let (after, trimmed_right) = trim_right_utf8(after_full, after_budget);
    (before, after, trimmed_left, trimmed_right)
}

fn trim_left_utf8(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    (text[start..].to_string(), start > 0)
}

fn trim_right_utf8(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), end < text.len())
}

/// Stitch ordered passages into the document preview.
///
/// `(text, start, end, extracted)` rows are in document order. Overlapping
/// extracted spans contribute only their new suffix; a gap or a non-extracted
/// (OCR/capped) row starts a new line. Pure so a property test can compare it
/// with the source string.
fn stitch_document(passages: &[(String, i64, i64, bool)]) -> String {
    let mut content = String::new();
    let mut cursor = 0_usize;
    for (text, start, end, extracted) in passages {
        if text.is_empty() {
            continue;
        }
        let start = usize::try_from((*start).max(0)).unwrap_or(0);
        let end = usize::try_from((*end).max(0)).unwrap_or(start);
        if *extracted && start <= cursor && end >= cursor {
            // Overlap: append only the part after the last stitched position.
            let skip = cursor.saturating_sub(start).min(text.chars().count());
            for character in text.chars().skip(skip) {
                content.push(character);
            }
            cursor = cursor
                .max(end)
                .max(start.saturating_add(text.chars().count()));
        } else if *extracted && start >= cursor {
            if !content.is_empty() {
                content.push('\n');
            }
            content.push_str(text);
            cursor = start.saturating_add(text.chars().count()).max(end);
        } else {
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(text);
            cursor = cursor
                .max(start.saturating_add(text.chars().count()))
                .max(end);
        }
    }
    content
}

/// One file's persisted extraction coverage (ADR-0058 decision 9).
///
/// An absent row means "complete" for a legacy file; the projection omits it.
/// An image-only file that OCR completed carries a stale `hard_skip` row from
/// before the OCR commit wrote coverage; the OCR outcome is the authority for
/// those files, so the read applies it without rewriting the stored row.
pub(crate) fn file_coverage(conn: &Connection, file_id: i64) -> Result<Option<Coverage>> {
    let coverage = conn
        .query_row(
            "SELECT complete, chars_indexed, chars_total, pages_indexed,
                    pages_total, reason, next_char, next_page, extracted_chars
             FROM file_coverage WHERE file_id = ?1",
            params![file_id],
            |row| {
                let complete: i64 = row.get(0)?;
                let chars_indexed: i64 = row.get(1)?;
                let chars_total: Option<i64> = row.get(2)?;
                let pages_indexed: i64 = row.get(3)?;
                let pages_total: Option<i64> = row.get(4)?;
                let reason: Option<String> = row.get(5)?;
                let next_char: Option<i64> = row.get(6)?;
                let next_page: Option<i64> = row.get(7)?;
                Ok(Coverage {
                    complete: complete != 0,
                    chars_indexed: u64::try_from(chars_indexed).unwrap_or(0),
                    chars_total: chars_total.and_then(|value| u64::try_from(value).ok()),
                    pages_indexed: u32::try_from(pages_indexed).unwrap_or(0),
                    pages_total: pages_total.and_then(|value| u32::try_from(value).ok()),
                    reason: reason.as_deref().and_then(PartialReason::parse),
                    next_char: next_char.and_then(|value| u64::try_from(value).ok()),
                    next_page: next_page.and_then(|value| u32::try_from(value).ok()),
                })
            },
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    match coverage {
        Some(mut coverage) if !coverage.complete => {
            apply_ocr_coverage(conn, file_id, &mut coverage)?;
            Ok(Some(coverage))
        }
        other => Ok(other),
    }
}

/// Write one file's extraction coverage row, replacing any previous value.
pub(crate) fn write_file_coverage(
    conn: &Connection,
    file_id: i64,
    coverage: &Coverage,
) -> Result<()> {
    conn.execute(
        "INSERT INTO file_coverage(
           file_id, complete, chars_indexed, chars_total, pages_indexed,
           pages_total, reason, next_char, next_page, extracted_chars, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(file_id) DO UPDATE SET
           complete = excluded.complete,
           chars_indexed = excluded.chars_indexed,
           chars_total = excluded.chars_total,
           pages_indexed = excluded.pages_indexed,
           pages_total = excluded.pages_total,
           reason = excluded.reason,
           next_char = excluded.next_char,
           next_page = excluded.next_page,
           extracted_chars = excluded.extracted_chars,
           updated_at = excluded.updated_at",
        params![
            file_id,
            coverage.complete,
            i64::try_from(coverage.chars_indexed).unwrap_or(i64::MAX),
            coverage
                .chars_total
                .and_then(|value| i64::try_from(value).ok()),
            i64::from(coverage.pages_indexed),
            coverage.pages_total.map(i64::from),
            coverage.reason.map(PartialReason::label),
            coverage
                .next_char
                .and_then(|value| i64::try_from(value).ok()),
            coverage.next_page.map(i64::from),
            i64::try_from(coverage.chars_indexed).unwrap_or(i64::MAX),
            crate::now_secs(),
        ],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Apply an OCR pass to one file's extraction coverage.
///
/// OCR is the extraction path for an image-only file, so a completed OCR pass
/// makes its coverage complete and a deferred pass carries the page-budget
/// reason. The persisted row is authoritative for every other state.
fn apply_ocr_coverage(conn: &Connection, file_id: i64, coverage: &mut Coverage) -> Result<()> {
    let Some((outcome, pages_total, pages_ocred)) = conn
        .query_row(
            "SELECT outcome, pages_total, pages_ocred FROM ocr_files WHERE file_id = ?1",
            params![file_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()
        .map_err(sqlite_to_store_error)?
    else {
        return Ok(());
    };
    let characters: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(characters), 0) FROM ocr_pages WHERE file_id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    let characters = u64::try_from(characters).unwrap_or(0);
    let pages_total = u32::try_from(pages_total).unwrap_or(0);
    let pages_ocred = u32::try_from(pages_ocred).unwrap_or(0);
    match outcome.as_str() {
        "ocred" => {
            coverage.complete = true;
            coverage.reason = None;
            coverage.chars_indexed = coverage.chars_indexed.max(characters);
            coverage.chars_total = Some(coverage.chars_indexed);
            coverage.pages_indexed = pages_total;
            coverage.pages_total = Some(pages_total);
            coverage.next_char = None;
            coverage.next_page = None;
        }
        "partial_ocred" => {
            coverage.complete = false;
            coverage.reason = Some(PartialReason::OcrPageBudget);
            coverage.chars_indexed = coverage.chars_indexed.max(characters);
            coverage.pages_indexed = pages_ocred;
            coverage.pages_total = Some(pages_total);
            coverage.next_char = None;
            coverage.next_page = Some(pages_ocred.saturating_add(1));
        }
        _ => {}
    }
    Ok(())
}

/// Lexical BM25 candidates of one instance, optionally filtered before `limit`.
pub(crate) fn bm25_filtered(
    conn: &Connection,
    instance_id: i64,
    query: &str,
    limit: usize,
    files: Option<&FileSet>,
    high_df: Option<&std::collections::HashSet<String>>,
) -> Result<Vec<(i64, f64)>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    if files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    let pruned = high_df.map(|terms| crate::bm25::prune_high_df_or_query(query, terms));
    let query = pruned.as_ref().map_or(query, |pruned| pruned.text.as_ref());
    if let Some(pruned) = &pruned
        && pruned.pruned_terms > 0
    {
        tracing::debug!(
            target: "seeky::store",
            pruned_terms = pruned.pruned_terms,
            "high-DF terms pruned from a lexical query"
        );
    }
    let table = lexical_table_name(instance_id);
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);
    let mut sql = format!(
        "SELECT p.id, bm25({table}), p.file_id
         FROM {table}
         JOIN passages p ON p.id = {table}.rowid
         WHERE {table} MATCH ?"
    );
    let mut values = vec![rusqlite::types::Value::Text(query.to_string())];
    if !push_file_predicate(inline_files, "p.file_id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    sql.push_str(&format!(" ORDER BY bm25({table}), p.id"));
    if post_filter.is_none() {
        sql.push_str(" LIMIT ?");
        values.push(rusqlite::types::Value::Integer(limit as i64));
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(sqlite_to_store_error)?;
    let mut hits = Vec::with_capacity(limit.min(256));
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        if let Some(allowed) = post_filter {
            let file_id: i64 = row.get(2).map_err(sqlite_to_store_error)?;
            if !allowed.contains(FileId(file_id)) {
                continue;
            }
        }
        hits.push((
            row.get(0).map_err(sqlite_to_store_error)?,
            row.get(1).map_err(sqlite_to_store_error)?,
        ));
        if hits.len() == limit {
            break;
        }
    }
    Ok(hits)
}

/// Resolve the exact set of documents satisfying a strict Boolean/phrase
/// predicate at document scope (ADR-0055, SPEC-0010-R61).
pub(crate) fn boolean_matching_files(
    conn: &Connection,
    instance_id: i64,
    expr: &seeky_core::BooleanExpr,
    scope: Option<&FileSet>,
) -> Result<FileSet> {
    if scope.is_some_and(FileSet::is_empty) {
        return Ok(FileSet::default());
    }
    let table = lexical_table_name(instance_id);
    eval_boolean_expr(conn, &table, expr, scope)
}

fn eval_boolean_expr(
    conn: &Connection,
    table: &str,
    expr: &seeky_core::BooleanExpr,
    scope: Option<&FileSet>,
) -> Result<FileSet> {
    use seeky_core::BooleanExpr;
    if scope.is_some_and(FileSet::is_empty) {
        return Ok(FileSet::default());
    }
    match expr {
        BooleanExpr::Term { term } => {
            if term.is_empty() {
                return Ok(FileSet::default());
            }
            let match_expr = format!("\"{}\"", term.replace('"', "\"\""));
            fts_match_files(conn, table, &match_expr, scope)
        }
        BooleanExpr::Phrase { terms } => {
            if terms.is_empty() {
                return Ok(FileSet::default());
            }
            let joined = terms
                .iter()
                .map(|term| term.replace('"', "\"\""))
                .collect::<Vec<_>>()
                .join(" ");
            let match_expr = format!("\"{joined}\"");
            fts_match_files(conn, table, &match_expr, scope)
        }
        BooleanExpr::And { children } => {
            if children.is_empty() {
                return all_indexed_files(conn, scope);
            }
            let mut positives = Vec::new();
            let mut negatives = Vec::new();
            for child in children {
                match child {
                    BooleanExpr::Not { inner } => negatives.push(inner.as_ref()),
                    other => positives.push(other),
                }
            }
            let mut current: Option<FileSet> = None;
            for child in positives {
                let child_scope = current.as_ref().or(scope);
                let matched = eval_boolean_expr(conn, table, child, child_scope)?;
                if matched.is_empty() {
                    return Ok(FileSet::default());
                }
                current = Some(matched);
            }
            let mut acc = match current {
                Some(set) => set,
                None => all_indexed_files(conn, scope)?,
            };
            for inner in negatives {
                if acc.is_empty() {
                    break;
                }
                let excluded = eval_boolean_expr(conn, table, inner, Some(&acc))?;
                acc = acc.difference(&excluded);
            }
            Ok(acc)
        }
        BooleanExpr::Or { children } => {
            let mut acc = FileSet::default();
            for child in children {
                let matched = eval_boolean_expr(conn, table, child, scope)?;
                acc = acc.union(&matched);
            }
            Ok(acc)
        }
        BooleanExpr::Not { inner } => {
            let universe = all_indexed_files(conn, scope)?;
            if universe.is_empty() {
                return Ok(universe);
            }
            let excluded = eval_boolean_expr(conn, table, inner, Some(&universe))?;
            Ok(universe.difference(&excluded))
        }
    }
}

fn all_indexed_files(conn: &Connection, scope: Option<&FileSet>) -> Result<FileSet> {
    if let Some(files) = scope {
        return Ok(files.clone());
    }
    let mut statement = conn
        .prepare("SELECT id FROM files ORDER BY id")
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], |row| Ok(seeky_core::FileId(row.get(0)?)))
        .map_err(sqlite_to_store_error)?;
    let ids = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(FileSet::new(ids))
}

fn fts_match_files(
    conn: &Connection,
    table: &str,
    match_expr: &str,
    scope: Option<&FileSet>,
) -> Result<FileSet> {
    const MAX_INLINE_BINDS: usize = 500;
    if scope.is_some_and(FileSet::is_empty) {
        return Ok(FileSet::default());
    }
    let mut sql = format!(
        "SELECT DISTINCT p.file_id
         FROM {table}
         JOIN passages p ON p.id = {table}.rowid
         WHERE {table} MATCH ?"
    );
    let mut values = vec![rusqlite::types::Value::Text(match_expr.to_string())];
    let inline_scope = scope.filter(|files| files.len() <= MAX_INLINE_BINDS);
    if !push_file_predicate(inline_scope, "p.file_id", &mut sql, &mut values) {
        return Ok(FileSet::default());
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(values.iter()), |row| {
            Ok(seeky_core::FileId(row.get(0)?))
        })
        .map_err(sqlite_to_store_error)?;
    let ids = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let found = FileSet::new(ids);
    match (scope, inline_scope) {
        (Some(files), None) => Ok(found.intersect(files)),
        _ => Ok(found),
    }
}

/// Lexical candidates scored with explicit BM25 `k1`/`b` (SPEC-0010-R34).
///
/// Returns `None` when the expression is not the decomposable term form, so the
/// caller keeps FTS5's built-in `bm25()`. All reads are ordinary SELECTs over
/// FTS5's auxiliary data (`%_docsize` and `highlight()`), so a `query_only`
/// reader never writes and the stored table, its build key, and its generation
/// recipe are untouched.
pub(crate) fn bm25_filtered_with(
    conn: &Connection,
    instance_id: i64,
    query: &str,
    parameters: seeky_core::Bm25Parameters,
    limit: usize,
    files: Option<&FileSet>,
    high_df: Option<&std::collections::HashSet<String>>,
) -> Result<Option<Vec<(i64, f64)>>> {
    if limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Some(Vec::new()));
    }
    let pruned = high_df.map(|terms| crate::bm25::prune_high_df_or_query(query, terms));
    let query = pruned.as_ref().map_or(query, |pruned| pruned.text.as_ref());
    if let Some(pruned) = &pruned
        && pruned.pruned_terms > 0
    {
        tracing::debug!(
            target: "seeky::store",
            pruned_terms = pruned.pruned_terms,
            "high-DF terms pruned from a lexical query"
        );
    }
    let Some(terms) = crate::bm25::terms(query) else {
        return Ok(None);
    };
    let table = lexical_table_name(instance_id);
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);

    // Candidate rows: the same MATCH and file pushdown the built-in path uses.
    let mut candidate_sql = format!(
        "SELECT p.id, p.file_id FROM {table}
         JOIN passages p ON p.id = {table}.rowid
         WHERE {table} MATCH ?"
    );
    let mut candidate_values = vec![rusqlite::types::Value::Text(query.to_string())];
    if !push_file_predicate(
        inline_files,
        "p.file_id",
        &mut candidate_sql,
        &mut candidate_values,
    ) {
        return Ok(Some(Vec::new()));
    }
    candidate_sql.push_str(" ORDER BY p.id");
    let candidates: Vec<i64> = {
        let mut statement = conn
            .prepare(&candidate_sql)
            .map_err(sqlite_to_store_error)?;
        let mut rows = statement
            .query(rusqlite::params_from_iter(candidate_values.iter()))
            .map_err(sqlite_to_store_error)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
            if let Some(allowed) = post_filter {
                let file_id: i64 = row.get(1).map_err(sqlite_to_store_error)?;
                if !allowed.contains(FileId(file_id)) {
                    continue;
                }
            }
            ids.push(row.get(0).map_err(sqlite_to_store_error)?);
        }
        ids
    };
    if candidates.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let candidate_set: std::collections::HashSet<i64> = candidates.iter().copied().collect();

    // Corpus statistics from the FTS5 shadow table: document count and total
    // tokens. `sz` is a big-endian base-128 varint, so SQL's TOTAL() cannot
    // decode it; the stream is O(N) and only runs on the opt-in path.
    let mut lengths = std::collections::HashMap::<i64, u64>::new();
    let mut documents = 0_u64;
    let mut total_tokens = 0_u64;
    {
        let mut statement = conn
            .prepare(&format!("SELECT id, sz FROM {table}_docsize"))
            .map_err(sqlite_to_store_error)?;
        let mut rows = statement.query([]).map_err(sqlite_to_store_error)?;
        while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
            let id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
            let value: Vec<u8> = row.get(1).map_err(sqlite_to_store_error)?;
            let length = crate::bm25::doc_length(&value);
            documents = documents.saturating_add(1);
            total_tokens = total_tokens.saturating_add(length);
            if candidate_set.contains(&id) {
                lengths.insert(id, length);
            }
        }
    }
    let average = if documents == 0 {
        1.0
    } else {
        total_tokens as f64 / documents as f64
    };

    // The contentless FTS5 table stores no text, so term frequencies come from
    // the compressed passages. Fetch each candidate once and count in Rust;
    // this replaces one FTS5 `highlight()` scan per term.
    let mut texts = std::collections::HashMap::<i64, String>::new();
    for chunk in candidates.chunks(MAX_INLINE_FILE_BINDS) {
        let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let mut statement = conn
            .prepare(&format!(
                "SELECT id, text_zstd FROM passages WHERE id IN ({placeholders})"
            ))
            .map_err(sqlite_to_store_error)?;
        let parameters: Vec<&dyn rusqlite::ToSql> =
            chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
        let rows = statement
            .query_map(parameters.as_slice(), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(sqlite_to_store_error)?;
        for row in rows {
            let (id, compressed) = row.map_err(sqlite_to_store_error)?;
            texts.insert(id, crate::codec::decompress_passage(&compressed)?);
        }
    }

    let mut scored: Vec<(i64, f64)> = candidates.iter().map(|id| (*id, 0.0_f64)).collect();
    for term in &terms {
        let expression = term.expression();
        let documents_with_term: u64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE {table} MATCH ?"),
                [&expression],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| u64::try_from(count).unwrap_or(0))
            .map_err(sqlite_to_store_error)?;
        let df = documents_with_term.min(documents.max(1));
        for (id, value) in &mut scored {
            let Some(text) = texts.get(id) else {
                continue;
            };
            let frequency = crate::bm25::term_frequency(text, term);
            if frequency == 0 {
                continue;
            }
            let length = lengths.get(id).copied().unwrap_or(0);
            *value += crate::bm25::score(frequency, df, documents, length, average, parameters);
        }
    }

    // The trait ranks higher-is-better; FTS5's convention (and the caller) is
    // lower-is-better, so store the negated score and sort ascending.
    let mut hits: Vec<(i64, f64)> = scored.into_iter().map(|(id, value)| (id, -value)).collect();
    hits.sort_by(|left, right| {
        left.1
            .total_cmp(&right.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    hits.truncate(limit);
    Ok(Some(hits))
}

/// The filename scan: every file with its ordinal-0 passage. The file
/// predicate is appended; matching and ordering happen in Rust.
const FILENAME_SCAN_SQL: &str = "SELECT f.id, f.title, f.path, f.modified, p.id
     FROM passages p
     JOIN files f ON f.id = p.file_id
     WHERE p.ordinal = 0";

/// Filename/path candidates as files, optionally filtered before `limit`.
///
/// The as-built order is the PoC's: whole `modified` seconds descending, then
/// title, then the ordinal-0 passage id. Files written in the same second keep
/// the title/id order, so the candidate set and RRF ranks do not shift
/// (SPEC-0006-R23, the WP-1.8 smoke gate).
///
/// A term matches when it is a substring of the folded title or the folded
/// path. Folding happens here in Rust, never in SQL: SQLite's built-in
/// `lower()` folds ASCII only, so `PRESTAÇÃO` never matched `prestação`. Both
/// sides go through the FTS5-equivalent fold (NFC, Unicode lowercase, Latin
/// diacritics removed), which also makes an NFD path and its NFC spelling the
/// same bytes (SPEC-0006-R45).
pub(crate) fn filename_files(
    conn: &Connection,
    query: &str,
    limit: usize,
    files: Option<&FileSet>,
) -> Result<Vec<i64>> {
    let terms = folded_filename_terms(query);
    if terms.is_empty() || limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    let cap = limit.clamp(1, 200);
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);
    // No ORDER BY: SQLite would sort every row before the first match. Rows
    // are filtered here first, and only the matches are put in the as-built
    // order below.
    let mut sql = String::from(FILENAME_SCAN_SQL);
    let mut values = Vec::new();
    if !push_file_predicate(inline_files, "f.id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(sqlite_to_store_error)?;
    // (modified, title, passage id, file id) of every matching file.
    let mut matches: Vec<(i64, String, i64, i64)> = Vec::new();
    let mut title = String::new();
    let mut path = String::new();
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        if let Some(allowed) = post_filter
            && !allowed.contains(FileId(id))
        {
            continue;
        }
        let raw_title = text_column(row, 1)?;
        title.clear();
        path.clear();
        crate::bm25::fold_into(raw_title, &mut title);
        crate::bm25::fold_into(text_column(row, 2)?, &mut path);
        if !terms
            .iter()
            .any(|term| title.contains(term.as_str()) || path.contains(term.as_str()))
        {
            continue;
        }
        let modified: i64 = row.get(3).map_err(sqlite_to_store_error)?;
        let passage: i64 = row.get(4).map_err(sqlite_to_store_error)?;
        matches.push((modified, raw_title.to_owned(), passage, id));
    }
    // `modified DESC, title, p.id`: SQLite's BINARY collation compares bytes,
    // as `str` ordering does.
    let order = |left: &(i64, String, i64, i64), right: &(i64, String, i64, i64)| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    };
    if matches.len() > cap {
        matches.select_nth_unstable_by(cap - 1, order);
        matches.truncate(cap);
    }
    matches.sort_unstable_by(order);
    let hits = matches.into_iter().map(|(_, _, _, id)| id).collect();
    Ok(hits)
}

/// The filename scan for `FilenameScoring::Scored` (SPEC-0006-R57): reads only
/// `title`, root-relative `rel_path`, `ext`, and `modified` — never `files.path`
/// — so root and user home components never match.
const FILENAME_SCORED_SCAN_SQL: &str = "SELECT f.id, f.title, f.rel_path, f.ext, f.modified, p.id
     FROM passages p
     JOIN files f ON f.id = p.file_id
     WHERE p.ordinal = 0";

/// Maximum unique query terms tracked in the bitmask scorer.
const MAX_SCORED_FILENAME_TERMS: usize = 64;
/// Weight of directory-segment IDF coverage relative to title IDF coverage.
const SCORED_DIR_WEIGHT: f64 = 0.5;
/// Bonus when the folded query stem equals the folded title stem.
const SCORED_STEM_BONUS: f64 = 0.25;
/// Bonus when the query's trailing extension matches the file's extension.
const SCORED_EXT_BONUS: f64 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScoredTermMatch {
    /// Numeric term, two-character term, or mixed alphanumeric token: equal token only.
    Exact,
    /// Alphabetic term of three or more characters: equal or prefix token.
    Prefix,
}

#[derive(Debug)]
struct ScoredQueryTerm {
    text: String,
    kind: ScoredTermMatch,
}

#[derive(Debug)]
struct ParsedScoredQuery {
    terms: Vec<ScoredQueryTerm>,
    /// Bitmask of query terms grouped by their first UTF-8 byte for O(1) token rejection.
    by_first_byte: [u64; 256],
    /// Folded basename of the query stem (for exact-stem bonus comparison).
    folded_stem_basename: String,
    /// Lowercase ASCII trailing extension (without leading dot), when present.
    ext: Option<String>,
}

/// Split a trailing `.ext` from `trimmed` when `ext` looks like a file extension
/// (1..=8 ASCII alphanumerics with at least one ASCII letter, preceded by a
/// non-separator, non-whitespace stem character).
fn split_trailing_extension(trimmed: &str) -> (&str, Option<String>) {
    let Some((stem, ext)) = trimmed.rsplit_once('.') else {
        return (trimmed, None);
    };
    if stem.is_empty()
        || ext.is_empty()
        || ext.len() > 8
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
        || !ext.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return (trimmed, None);
    }
    let Some(before_dot) = stem.chars().next_back() else {
        return (trimmed, None);
    };
    if before_dot.is_whitespace() || before_dot == '/' || before_dot == '\\' || before_dot == '.' {
        return (trimmed, None);
    }
    (stem, Some(ext.to_ascii_lowercase()))
}

fn collect_scored_terms(folded: &str) -> Vec<ScoredQueryTerm> {
    let mut terms: Vec<ScoredQueryTerm> = Vec::new();
    for token in folded.split(|character: char| !character.is_alphanumeric()) {
        // One-character tokens are dropped, except a single decimal digit: it
        // tells numbered siblings apart (`helper 2` vs `helper 12`) and, as a
        // numeric term, matches only an equal whole token (SPEC-0006-R57,
        // ADR-0086).
        let single_digit = token.len() == 1 && token.as_bytes()[0].is_ascii_digit();
        if token.is_empty() || (token.chars().count() < 2 && !single_digit) {
            continue;
        }
        if terms.iter().any(|seen| seen.text == token) {
            continue;
        }
        let kind = if token.chars().count() >= 3 && token.chars().all(char::is_alphabetic) {
            ScoredTermMatch::Prefix
        } else {
            ScoredTermMatch::Exact
        };
        terms.push(ScoredQueryTerm {
            text: token.to_owned(),
            kind,
        });
        if terms.len() == MAX_SCORED_FILENAME_TERMS {
            break;
        }
    }
    terms
}

fn parse_scored_query(query: &str) -> Option<ParsedScoredQuery> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (stem_raw, mut ext) = split_trailing_extension(trimmed);
    let mut folded_stem = String::with_capacity(stem_raw.len());
    crate::bm25::fold_into(stem_raw, &mut folded_stem);
    let mut terms = collect_scored_terms(&folded_stem);
    if terms.is_empty() && ext.is_some() {
        // Query had only a single-char stem before `.ext` (e.g. "a.pdf"):
        // fall back to folding the full query so the extension token can match.
        folded_stem.clear();
        crate::bm25::fold_into(trimmed, &mut folded_stem);
        terms = collect_scored_terms(&folded_stem);
        ext = None;
    }
    if terms.is_empty() {
        return None;
    }
    let mut by_first_byte = [0_u64; 256];
    for (index, term) in terms.iter().enumerate() {
        if let Some(&first) = term.text.as_bytes().first() {
            by_first_byte[usize::from(first)] |= 1_u64 << index;
        }
    }
    let folded_stem_basename = folded_stem
        .rsplit_once(['/', '\\'])
        .map_or(folded_stem.as_str(), |(_, base)| base)
        .trim()
        .to_owned();
    Some(ParsedScoredQuery {
        terms,
        by_first_byte,
        folded_stem_basename,
        ext,
    })
}

/// Bitmask of query terms matched by tokens of already-folded `text`.
fn match_folded_tokens(folded: &str, query: &ParsedScoredQuery) -> u64 {
    let mut mask = 0_u64;
    let all_bits = if query.terms.len() == 64 {
        u64::MAX
    } else {
        (1_u64 << query.terms.len()) - 1
    };
    for token in folded.split(|character: char| !character.is_alphanumeric()) {
        let Some(&first) = token.as_bytes().first() else {
            continue;
        };
        let mut candidates = query.by_first_byte[usize::from(first)] & !mask;
        while candidates != 0 {
            let index = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            let term = &query.terms[index];
            let matched = match term.kind {
                ScoredTermMatch::Exact => token == term.text,
                ScoredTermMatch::Prefix => {
                    token.len() >= term.text.len() && token.starts_with(term.text.as_str())
                }
            };
            if matched {
                mask |= 1_u64 << index;
                if mask == all_bits {
                    return mask;
                }
            }
        }
    }
    mask
}

/// Bitmask of query terms that exactly equal a file's lowercase extension.
///
/// `files.title` stores the stem without the extension, so matching `files.ext`
/// at exact token boundary lets queries such as `"Acordo em pdf"` or
/// `"report xlsx"` score matching extensions via the filename's own token
/// (SPEC-0006-R57).
fn match_extension_tokens(file_ext: &str, query: &ParsedScoredQuery) -> u64 {
    if file_ext.is_empty() {
        return 0;
    }
    let mut mask = 0_u64;
    for (index, term) in query.terms.iter().enumerate() {
        if term.text.eq_ignore_ascii_case(file_ext) {
            mask |= 1_u64 << index;
        }
    }
    mask
}

/// Pure normalized `(0, 1]` score for one matched filename candidate
/// (SPEC-0006-R57).
fn compute_scored_filename_score(
    title_mask: u64,
    dir_mask: u64,
    exact_stem: bool,
    ext_match: bool,
    idf: &[f64],
    total_idf: f64,
    has_query_ext: bool,
) -> f32 {
    debug_assert!(total_idf > 0.0);
    let mut title_mass = 0.0_f64;
    let mut bits = title_mask;
    while bits != 0 {
        let index = bits.trailing_zeros() as usize;
        title_mass += idf[index];
        bits &= bits - 1;
    }
    let mut dir_mass = 0.0_f64;
    let mut bits = dir_mask;
    while bits != 0 {
        let index = bits.trailing_zeros() as usize;
        dir_mass += idf[index];
        bits &= bits - 1;
    }
    let mut raw = (title_mass / total_idf) + SCORED_DIR_WEIGHT * (dir_mass / total_idf);
    if exact_stem {
        raw += SCORED_STEM_BONUS;
    }
    if ext_match {
        raw += SCORED_EXT_BONUS;
    }
    let max_raw = 1.0
        + SCORED_DIR_WEIGHT
        + SCORED_STEM_BONUS
        + if has_query_ext { SCORED_EXT_BONUS } else { 0.0 };
    let normalized = (raw / max_raw).clamp(f64::from(f32::MIN_POSITIVE), 1.0);
    normalized as f32
}

#[cfg(test)]
struct ScoredCandidate {
    file_id: i64,
    passage_id: i64,
    modified: i64,
    title: String,
    title_mask: u64,
    dir_mask: u64,
    exact_stem: bool,
    ext_match: bool,
    score: f32,
}

/// Whether two already-folded stems have the exact same alphanumeric token
/// sequence (ignoring punctuation such as `—`, `()`, `_`, or `-`).
fn stem_tokens_equal(left: &str, right: &str) -> bool {
    let mut a = left
        .split(|character: char| !character.is_alphanumeric())
        .filter(|piece| !piece.is_empty());
    let mut b = right
        .split(|character: char| !character.is_alphanumeric())
        .filter(|piece| !piece.is_empty());
    let mut matched_any = false;
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) if x == y => matched_any = true,
            (None, None) => return matched_any,
            _ => return false,
        }
    }
}

fn strip_folded_extension<'a>(folded_title: &'a str, ext: &str) -> &'a str {
    if ext.is_empty() {
        return folded_title;
    }
    let needed = ext.len() + 1;
    if folded_title.len() > needed
        && folded_title.as_bytes()[folded_title.len() - needed] == b'.'
        && folded_title[folded_title.len() - ext.len()..].eq_ignore_ascii_case(ext)
    {
        &folded_title[..folded_title.len() - needed]
    } else {
        folded_title
    }
}

/// 64-bit Bloom bit for a folded token's first two UTF-8 bytes.
///
/// Every query term has at least two characters (hence at least two UTF-8
/// bytes), and both exact and prefix matches share the first two bytes, so a
/// candidate whose title bloom has zero overlap with the query bloom can be
/// rejected in two instructions with zero false negatives.
#[inline]
fn prefix2_bloom_bit(token: &str) -> u64 {
    let bytes = token.as_bytes();
    if bytes.len() < 2 {
        return 0;
    }
    let hash = (u32::from(bytes[0]).wrapping_mul(31) ^ u32::from(bytes[1]).wrapping_mul(17)) & 63;
    1_u64 << hash
}

fn title_token_bloom(folded_title: &str) -> u64 {
    let mut bloom = 0_u64;
    for token in folded_title.split(|character: char| !character.is_alphanumeric()) {
        if token.len() >= 2 {
            bloom |= prefix2_bloom_bit(token);
        }
    }
    bloom
}

#[derive(Clone, Copy)]
struct FoldedFileEntry {
    file_id: i64,
    passage_id: i64,
    modified: i64,
    token_bloom: u64,
    folded_title_start: u32,
    folded_title_len: u32,
    raw_title_start: u32,
    raw_title_len: u32,
    dir_id: u32,
    ext_id: u16,
}

impl FoldedFileEntry {
    #[inline]
    fn folded_title<'a>(&self, arena: &'a str) -> &'a str {
        let start = self.folded_title_start as usize;
        let end = start + self.folded_title_len as usize;
        &arena[start..end]
    }

    #[inline]
    fn raw_title<'a>(&self, arena: &'a str) -> &'a str {
        let start = self.raw_title_start as usize;
        let end = start + self.raw_title_len as usize;
        &arena[start..end]
    }
}

/// Snapshot-pinned in-memory folded filename table for `FilenameScoring::Scored`
/// (ADR-0083 Decision 5 fallback for the 30 ms S1 budget at 100k files).
///
/// Built lazily from one pass over `FILENAME_SCORED_SCAN_SQL` on the reader's
/// own SQLite transaction, keyed by `commit_seq` so every snapshot observes
/// only its committed state (SPEC-0006-R21), and cleared on memory pressure
/// and shutdown.
pub(crate) struct FoldedFilenameTable {
    commit_seq: u64,
    entries: Vec<FoldedFileEntry>,
    folded_titles: String,
    raw_titles: String,
    /// Interned folded `rel_path` directory segments (`dirs[0] == ""`).
    dirs: Vec<String>,
    /// Interned lowercase ASCII file extensions (`exts[0] == ""`).
    exts: Vec<String>,
}

impl FoldedFilenameTable {
    /// Load every file's folded title, interned directory, and extension from
    /// one pass over the reader's pinned SQLite transaction.
    pub(crate) fn load(conn: &Connection, commit_seq: u64) -> Result<Self> {
        let mut statement = conn
            .prepare(FILENAME_SCORED_SCAN_SQL)
            .map_err(sqlite_to_store_error)?;
        let mut rows = statement.query([]).map_err(sqlite_to_store_error)?;

        let mut entries: Vec<FoldedFileEntry> = Vec::new();
        let mut folded_titles = String::new();
        let mut raw_titles = String::new();
        let mut dirs: Vec<String> = vec![String::new()];
        let mut dir_index: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();
        let mut exts: Vec<String> = vec![String::new()];
        let mut ext_index: std::collections::HashMap<String, u16> =
            std::collections::HashMap::new();
        let mut dir_buf = String::new();

        while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
            let file_id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
            let raw_title = text_column(row, 1)?;
            let rel_path = text_column(row, 2)?;
            let raw_ext = text_column(row, 3)?.trim().trim_start_matches('.');
            let modified: i64 = row.get(4).map_err(sqlite_to_store_error)?;
            let passage_id: i64 = row.get(5).map_err(sqlite_to_store_error)?;

            let folded_start = folded_titles.len();
            crate::bm25::fold_into(raw_title, &mut folded_titles);
            let folded_len = folded_titles.len() - folded_start;
            let token_bloom = title_token_bloom(&folded_titles[folded_start..]);

            let raw_start = raw_titles.len();
            raw_titles.push_str(raw_title);
            let raw_len = raw_titles.len() - raw_start;

            let dir_part = rel_path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
            let dir_id = if dir_part.is_empty() {
                0
            } else {
                dir_buf.clear();
                crate::bm25::fold_into(dir_part, &mut dir_buf);
                if let Some(&existing) = dir_index.get(dir_buf.as_str()) {
                    existing
                } else if let Ok(next_id) = u32::try_from(dirs.len()) {
                    let owned = dir_buf.clone();
                    dir_index.insert(owned.clone(), next_id);
                    dirs.push(owned);
                    next_id
                } else {
                    0
                }
            };

            let fallback_ext = if raw_ext.is_empty() {
                let basename = rel_path
                    .rsplit_once(['/', '\\'])
                    .map_or(rel_path, |(_, base)| base);
                split_trailing_extension(basename).1
            } else {
                None
            };
            let file_ext = fallback_ext.as_deref().unwrap_or(raw_ext);
            let ext_id = if file_ext.is_empty() {
                0
            } else {
                let lower = file_ext.to_ascii_lowercase();
                if let Some(&existing) = ext_index.get(lower.as_str()) {
                    existing
                } else if let Ok(next_id) = u16::try_from(exts.len()) {
                    ext_index.insert(lower.clone(), next_id);
                    exts.push(lower);
                    next_id
                } else {
                    0
                }
            };

            let Ok(folded_title_start) = u32::try_from(folded_start) else {
                break;
            };
            let Ok(folded_title_len) = u32::try_from(folded_len) else {
                continue;
            };
            let Ok(raw_title_start) = u32::try_from(raw_start) else {
                break;
            };
            let Ok(raw_title_len) = u32::try_from(raw_len) else {
                continue;
            };

            entries.push(FoldedFileEntry {
                file_id,
                passage_id,
                modified,
                token_bloom,
                folded_title_start,
                folded_title_len,
                raw_title_start,
                raw_title_len,
                dir_id,
                ext_id,
            });
        }

        Ok(Self {
            commit_seq,
            entries,
            folded_titles,
            raw_titles,
            dirs,
            exts,
        })
    }

    /// Run `FilenameScoring::Scored` entirely in memory against this snapshot.
    pub(crate) fn search(
        &self,
        query: &str,
        limit: usize,
        files: Option<&FileSet>,
    ) -> Vec<(i64, f32)> {
        if limit == 0 || files.is_some_and(FileSet::is_empty) || self.entries.is_empty() {
            return Vec::new();
        }
        let Some(parsed) = parse_scored_query(query) else {
            return Vec::new();
        };
        let cap = limit.clamp(1, 200);
        let all_bits = if parsed.terms.len() == 64 {
            u64::MAX
        } else {
            (1_u64 << parsed.terms.len()) - 1
        };
        let query_bloom = parsed
            .terms
            .iter()
            .fold(0_u64, |acc, term| acc | prefix2_bloom_bit(&term.text));

        // Match each unique interned directory string once per query.
        let mut dir_masks: Vec<u64> = Vec::with_capacity(self.dirs.len());
        dir_masks.push(0);
        for dir in self.dirs.iter().skip(1) {
            dir_masks.push(match_folded_tokens(dir, &parsed));
        }

        // Match each unique interned extension once per query so queries naming
        // an extension word without a dot (e.g. "report pdf") score it.
        let mut ext_term_masks: Vec<u64> = Vec::with_capacity(self.exts.len());
        ext_term_masks.push(0);
        for ext in self.exts.iter().skip(1) {
            ext_term_masks.push(match_extension_tokens(ext, &parsed));
        }

        // Resolve the query extension to an interned id once per query.
        let matching_ext_id: Option<u16> = parsed.ext.as_deref().and_then(|qext| {
            self.exts
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, ext)| ext.as_str() == qext)
                .and_then(|(index, _)| u16::try_from(index).ok())
        });

        struct IndexedCandidate {
            entry_idx: usize,
            title_mask: u64,
            dir_mask: u64,
            exact_stem: bool,
            ext_match: bool,
            score: f32,
        }

        let mut total_docs = 0_u64;
        let mut df = [0_u64; MAX_SCORED_FILENAME_TERMS];
        let mut candidates: Vec<IndexedCandidate> = Vec::new();

        for (entry_idx, entry) in self.entries.iter().enumerate() {
            if let Some(allowed) = files
                && !allowed.contains(FileId(entry.file_id))
            {
                continue;
            }
            total_docs = total_docs.saturating_add(1);
            let dir_mask = dir_masks[entry.dir_id as usize];
            let raw_title_mask = if (entry.token_bloom & query_bloom) == 0 {
                0
            } else {
                match_folded_tokens(entry.folded_title(&self.folded_titles), &parsed)
            };
            let title_mask = raw_title_mask | ext_term_masks[usize::from(entry.ext_id)];
            let matched_any = title_mask | dir_mask;
            if matched_any == 0 {
                continue;
            }
            let mut bits = matched_any;
            while bits != 0 {
                let index = bits.trailing_zeros() as usize;
                df[index] = df[index].saturating_add(1);
                bits &= bits - 1;
            }
            let ext_match = matching_ext_id.is_some_and(|id| id == entry.ext_id);
            let exact_stem = if title_mask == all_bits && !parsed.folded_stem_basename.is_empty() {
                let title_trimmed = entry.folded_title(&self.folded_titles).trim();
                let file_ext = self.exts[usize::from(entry.ext_id)].as_str();
                let title_stem = match parsed.ext.as_deref() {
                    Some(qext) => strip_folded_extension(title_trimmed, qext),
                    None => strip_folded_extension(title_trimmed, file_ext),
                };
                stem_tokens_equal(title_stem, &parsed.folded_stem_basename)
            } else {
                false
            };
            candidates.push(IndexedCandidate {
                entry_idx,
                title_mask,
                dir_mask,
                exact_stem,
                ext_match,
                score: 0.0,
            });
        }

        if candidates.is_empty() {
            return Vec::new();
        }

        let doc_count = total_docs as f64;
        let term_count = parsed.terms.len();
        let mut idf = [0.0_f64; MAX_SCORED_FILENAME_TERMS];
        let mut total_idf = 0.0_f64;
        for index in 0..term_count {
            let value = ((doc_count + 1.0) / (df[index] as f64 + 1.0)).ln() + 1.0;
            idf[index] = value;
            total_idf += value;
        }

        let has_query_ext = parsed.ext.is_some();
        for candidate in &mut candidates {
            candidate.score = compute_scored_filename_score(
                candidate.title_mask,
                candidate.dir_mask,
                candidate.exact_stem,
                candidate.ext_match,
                &idf[..term_count],
                total_idf,
                has_query_ext,
            );
        }

        let order = |left: &IndexedCandidate, right: &IndexedCandidate| {
            let left_entry = &self.entries[left.entry_idx];
            let right_entry = &self.entries[right.entry_idx];
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| right_entry.modified.cmp(&left_entry.modified))
                .then_with(|| {
                    left_entry
                        .raw_title(&self.raw_titles)
                        .cmp(right_entry.raw_title(&self.raw_titles))
                })
                .then_with(|| left_entry.passage_id.cmp(&right_entry.passage_id))
        };
        if candidates.len() > cap {
            candidates.select_nth_unstable_by(cap - 1, order);
            candidates.truncate(cap);
        }
        candidates.sort_unstable_by(order);

        let mut hits = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            let file_id = self.entries[candidate.entry_idx].file_id;
            if hits
                .iter()
                .any(|(seen_id, _): &(i64, f32)| *seen_id == file_id)
            {
                continue;
            }
            hits.push((file_id, candidate.score));
        }
        hits
    }
}

/// Per-store cache holding the latest [`FoldedFilenameTable`], keyed by
/// SQLite `commit_seq` so older snapshots never observe newer writes.
#[derive(Clone, Default)]
pub(crate) struct FoldedFilenameCache {
    inner: std::sync::Arc<std::sync::RwLock<Option<std::sync::Arc<FoldedFilenameTable>>>>,
}

impl FoldedFilenameCache {
    pub(crate) fn get_or_load(
        &self,
        commit_seq: u64,
        load: impl FnOnce() -> Result<FoldedFilenameTable>,
    ) -> Result<std::sync::Arc<FoldedFilenameTable>> {
        if let Ok(guard) = self.inner.read()
            && let Some(table) = guard.as_ref()
            && table.commit_seq == commit_seq
        {
            return Ok(std::sync::Arc::clone(table));
        }
        let built = std::sync::Arc::new(load()?);
        if let Ok(mut guard) = self.inner.write()
            && guard
                .as_ref()
                .is_none_or(|existing| existing.commit_seq < commit_seq)
        {
            *guard = Some(std::sync::Arc::clone(&built));
        }
        Ok(built)
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn is_populated(&self) -> bool {
        self.inner.read().is_ok_and(|guard| guard.is_some())
    }
}

/// Scored filename/path retrieval (`FilenameScoring::Scored`, SPEC-0006-R57).
///
/// Reads `(id, title, rel_path, ext, modified, ordinal-0 passage)` in one pass
/// with the existing `FileSet` pushdown and no SQL prefilter, folds with
/// `bm25::fold_into`, matches at token boundaries, computes IDF from the same
/// pass, ranks title above `rel_path` directory segments with stem and
/// extension bonuses, and breaks score ties by `modified DESC, title, p.id`.
#[cfg(test)]
pub(crate) fn filename_files_scored(
    conn: &Connection,
    query: &str,
    limit: usize,
    files: Option<&FileSet>,
) -> Result<Vec<(i64, f32)>> {
    if limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    let Some(parsed) = parse_scored_query(query) else {
        return Ok(Vec::new());
    };
    let cap = limit.clamp(1, 200);
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);

    let mut sql = String::from(FILENAME_SCORED_SCAN_SQL);
    let mut values = Vec::new();
    if !push_file_predicate(inline_files, "f.id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(sqlite_to_store_error)?;

    let all_bits = if parsed.terms.len() == 64 {
        u64::MAX
    } else {
        (1_u64 << parsed.terms.len()) - 1
    };

    let mut total_docs = 0_u64;
    let mut df = [0_u64; MAX_SCORED_FILENAME_TERMS];
    let mut candidates: Vec<ScoredCandidate> = Vec::new();
    let mut title_buf = String::new();
    let mut dir_buf = String::new();

    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        if let Some(allowed) = post_filter
            && !allowed.contains(FileId(id))
        {
            continue;
        }
        total_docs = total_docs.saturating_add(1);
        let raw_title = text_column(row, 1)?;
        let rel_path = text_column(row, 2)?;

        title_buf.clear();
        crate::bm25::fold_into(raw_title, &mut title_buf);
        let raw_ext = text_column(row, 3)?.trim().trim_start_matches('.');
        let fallback_ext = if raw_ext.is_empty() {
            let basename = rel_path
                .rsplit_once(['/', '\\'])
                .map_or(rel_path, |(_, base)| base);
            split_trailing_extension(basename).1
        } else {
            None
        };
        let file_ext = fallback_ext.as_deref().unwrap_or(raw_ext);
        let title_mask =
            match_folded_tokens(&title_buf, &parsed) | match_extension_tokens(file_ext, &parsed);

        let dir_part = rel_path.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
        let dir_mask = if dir_part.is_empty() {
            0
        } else {
            dir_buf.clear();
            crate::bm25::fold_into(dir_part, &mut dir_buf);
            match_folded_tokens(&dir_buf, &parsed)
        };

        let matched_any = title_mask | dir_mask;
        if matched_any == 0 {
            continue;
        }
        let mut bits = matched_any;
        while bits != 0 {
            let index = bits.trailing_zeros() as usize;
            df[index] = df[index].saturating_add(1);
            bits &= bits - 1;
        }

        let ext_match = parsed
            .ext
            .as_deref()
            .is_some_and(|qext| !file_ext.is_empty() && file_ext.eq_ignore_ascii_case(qext));

        let exact_stem = if title_mask == all_bits && !parsed.folded_stem_basename.is_empty() {
            let title_trimmed = title_buf.trim();
            let title_stem = match parsed.ext.as_deref() {
                Some(qext) => strip_folded_extension(title_trimmed, qext),
                None => strip_folded_extension(title_trimmed, file_ext),
            };
            stem_tokens_equal(title_stem, &parsed.folded_stem_basename)
        } else {
            false
        };

        let modified: i64 = row.get(4).map_err(sqlite_to_store_error)?;
        let passage_id: i64 = row.get(5).map_err(sqlite_to_store_error)?;
        candidates.push(ScoredCandidate {
            file_id: id,
            passage_id,
            modified,
            title: raw_title.to_owned(),
            title_mask,
            dir_mask,
            exact_stem,
            ext_match,
            score: 0.0,
        });
    }

    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let doc_count = total_docs as f64;
    let term_count = parsed.terms.len();
    let mut idf = [0.0_f64; MAX_SCORED_FILENAME_TERMS];
    let mut total_idf = 0.0_f64;
    for index in 0..term_count {
        let value = ((doc_count + 1.0) / (df[index] as f64 + 1.0)).ln() + 1.0;
        idf[index] = value;
        total_idf += value;
    }

    let has_query_ext = parsed.ext.is_some();
    for candidate in &mut candidates {
        candidate.score = compute_scored_filename_score(
            candidate.title_mask,
            candidate.dir_mask,
            candidate.exact_stem,
            candidate.ext_match,
            &idf[..term_count],
            total_idf,
            has_query_ext,
        );
    }

    let order = |left: &ScoredCandidate, right: &ScoredCandidate| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| right.modified.cmp(&left.modified))
            .then_with(|| left.title.cmp(&right.title))
            .then_with(|| left.passage_id.cmp(&right.passage_id))
    };
    if candidates.len() > cap {
        candidates.select_nth_unstable_by(cap - 1, order);
        candidates.truncate(cap);
    }
    candidates.sort_unstable_by(order);

    let mut hits = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if hits
            .iter()
            .any(|(seen_id, _): &(i64, f32)| *seen_id == candidate.file_id)
        {
            continue;
        }
        hits.push((candidate.file_id, candidate.score));
    }
    Ok(hits)
}

/// A text column as `&str`; a NULL or non-text value reads as empty.
fn text_column<'row>(row: &'row rusqlite::Row<'_>, index: usize) -> Result<&'row str> {
    let value = row.get_ref(index).map_err(sqlite_to_store_error)?;
    Ok(match value {
        rusqlite::types::ValueRef::Text(bytes) => std::str::from_utf8(bytes).unwrap_or(""),
        _ => "",
    })
}

/// The filename terms of a query, folded like the names they match.
fn folded_filename_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for term in filename_terms(query) {
        let mut folded = String::with_capacity(term.len());
        crate::bm25::fold_into(&term, &mut folded);
        if folded.chars().count() >= 2 && !terms.contains(&folded) {
            terms.push(folded);
        }
    }
    terms
}

/// The lowercase, deduplicated, at-least-two-character terms of a query.
///
/// The query is NFC-normalized before lowercasing so an NFD name and its NFC
/// form produce the same bytes (SPEC-0006-R45).
pub(crate) fn filename_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let normalized: String = query.nfc().collect();
    for token in normalized.split(|character: char| !character.is_alphanumeric()) {
        let term = token.trim().to_lowercase();
        if term.chars().count() >= 2 && !terms.contains(&term) {
            terms.push(term);
        }
    }
    terms
}

/// File IDs whose file satisfies every SQL-expressible predicate.
pub(crate) fn file_ids_matching(conn: &Connection, filter: &ResolvedFilter) -> Result<Vec<i64>> {
    let mut sql = String::from("SELECT f.id FROM files f WHERE 1 = 1");
    let mut values = Vec::new();
    push_filter_predicates(filter, &mut sql, &mut values);
    sql.push_str(" ORDER BY f.id");
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(values.iter()), |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// The ordinal-0 passage of each file, in input order.
pub(crate) fn ordinal_zero_passages(conn: &Connection, files: &[i64]) -> Result<Vec<Option<i64>>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = files.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT file_id, MIN(id) FROM passages
         WHERE ordinal = 0 AND file_id IN ({placeholders})
         GROUP BY file_id"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let parameters: Vec<&dyn rusqlite::ToSql> =
        files.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
    let rows = statement
        .query_map(parameters.as_slice(), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<std::collections::HashMap<i64, i64>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(files.iter().map(|file| rows.get(file).copied()).collect())
}

/// First metadata field required by an active predicate but absent from the
/// index. Fails closed (SPEC-0002-R23).
pub(crate) fn missing_filter_metadata(
    conn: &Connection,
    filter: &ResolvedFilter,
) -> Result<Option<&'static str>> {
    let exists = |sql: &str| -> Result<bool> {
        Ok(conn
            .query_row(sql, [], |_row| Ok(()))
            .optional()
            .map_err(sqlite_to_store_error)?
            .is_some())
    };
    if !filter.extensions.is_empty() && exists("SELECT 1 FROM files WHERE ext = '' LIMIT 1")? {
        return Ok(Some("extension"));
    }
    if (filter.modified_after_ns.is_some() || filter.modified_before_ns.is_some())
        && exists("SELECT 1 FROM files WHERE modified_ns <= 0 LIMIT 1")?
    {
        return Ok(Some("modified"));
    }
    if (filter.min_bytes.is_some() || filter.max_bytes.is_some())
        && exists("SELECT 1 FROM files WHERE size < 0 LIMIT 1")?
    {
        return Ok(Some("size"));
    }
    Ok(None)
}

pub(crate) fn push_filter_predicates(
    filter: &ResolvedFilter,
    sql: &mut String,
    values: &mut Vec<rusqlite::types::Value>,
) {
    if !filter.extensions.is_empty() {
        sql.push_str(" AND f.ext IN (");
        for (index, extension) in filter.extensions.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            sql.push('?');
            values.push(rusqlite::types::Value::Text(extension.clone()));
        }
        sql.push(')');
    }
    if let Some(after) = filter.modified_after_ns {
        sql.push_str(" AND f.modified_ns >= ?");
        values.push(rusqlite::types::Value::Integer(after));
    }
    if let Some(before) = filter.modified_before_ns {
        sql.push_str(" AND f.modified_ns < ?");
        values.push(rusqlite::types::Value::Integer(before));
    }
    if let Some(prefix) = &filter.folder_absolute_prefix {
        sql.push_str(" AND substr(replace(f.path, '\\', '/'), 1, ?) = ?");
        values.push(rusqlite::types::Value::Integer(
            prefix.chars().count() as i64
        ));
        values.push(rusqlite::types::Value::Text(prefix.clone()));
    }
    if let Some(minimum) = filter.min_bytes {
        sql.push_str(" AND f.size >= ?");
        values.push(rusqlite::types::Value::Integer(minimum as i64));
    }
    if let Some(maximum) = filter.max_bytes {
        sql.push_str(" AND f.size <= ?");
        values.push(rusqlite::types::Value::Integer(maximum as i64));
    }
}

/// Parse a stored locator JSON value; a malformed one is a typed corruption.
fn parse_locator(value: &str) -> Result<Locator> {
    serde_json::from_str(value).map_err(|_| StoreError::Corrupt {
        component: StoreComponent::Index,
    })
}

/// One joined passage row while hydrating.
struct PassageRow {
    chunk_id: i64,
    doc_id: String,
    title: String,
    path: String,
    ext: String,
    text_zstd: Vec<u8>,
    page: Option<i64>,
    start: i64,
    end: i64,
    size: i64,
    modified_ns: i64,
    partial: bool,
    partial_reason: Option<PartialReason>,
    locator: Option<String>,
    doc_context: Option<String>,
}

/// Fixed `IN`-list sizes of the hydration query.
///
/// One prepared statement per bucket is compiled and cached on the connection,
/// instead of compiling a fresh `WHERE p.id IN (?, ?, ...)` for every call: the
/// statement text no longer varies with the number of passages hydrated.
const HYDRATE_BUCKETS: [usize; 3] = [16, 64, 256];

/// The hydration `SELECT` of each bucket, built once per process.
fn hydration_statements() -> &'static [String; HYDRATE_BUCKETS.len()] {
    static STATEMENTS: std::sync::OnceLock<[String; HYDRATE_BUCKETS.len()]> =
        std::sync::OnceLock::new();
    STATEMENTS.get_or_init(|| HYDRATE_BUCKETS.map(hydration_select))
}

/// The hydration `SELECT` with exactly `bucket` placeholders.
///
/// The OCR state is a `LEFT JOIN` on the `ocr_files` primary key — at most one
/// row per file — instead of two correlated `EXISTS` subqueries evaluated per
/// passage row. The per-file reason precedence is unchanged: a fully OCRed file
/// reports no partial reason, an incomplete extraction reports its coverage
/// reason, and a page-budget OCR pass reports `ocr_page_budget`.
fn hydration_select(bucket: usize) -> String {
    let placeholders = vec!["?"; bucket].join(",");
    format!(
        "SELECT p.id, f.doc_id, f.title, f.path, f.ext, p.text_zstd, p.page,
                p.start_offset, p.end_offset, f.size, f.modified_ns,
                CASE
                  WHEN o.outcome = 'ocred' THEN NULL
                  WHEN COALESCE(fc.complete, 1) = 0 THEN COALESCE(fc.reason, 'hard_skip')
                  WHEN o.outcome = 'partial_ocred' THEN 'ocr_page_budget'
                END,
                p.locator,
                CASE WHEN p.ordinal = 0 THEN f.doc_context ELSE NULL END
         FROM passages p
         JOIN files f ON f.id = p.file_id
         LEFT JOIN file_coverage fc ON fc.file_id = f.id
         LEFT JOIN ocr_files o ON o.file_id = f.id
         WHERE p.id IN ({placeholders})"
    )
}

/// The smallest bucket that holds `len` ids; a larger request is chunked.
fn hydrate_bucket(len: usize) -> usize {
    HYDRATE_BUCKETS
        .iter()
        .copied()
        .find(|bucket| *bucket >= len)
        .unwrap_or(HYDRATE_BUCKETS[HYDRATE_BUCKETS.len() - 1])
}

/// One joined passage row of the hydration query.
fn passage_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PassageRow> {
    let partial_reason = row
        .get::<_, Option<String>>(11)?
        .as_deref()
        .and_then(PartialReason::parse);
    Ok(PassageRow {
        chunk_id: row.get(0)?,
        doc_id: row.get(1)?,
        title: row.get(2)?,
        path: row.get(3)?,
        ext: row.get(4)?,
        text_zstd: row.get(5)?,
        page: row.get(6)?,
        start: row.get(7)?,
        end: row.get(8)?,
        size: row.get(9)?,
        modified_ns: row.get(10)?,
        partial: partial_reason.is_some(),
        partial_reason,
        locator: row.get(12)?,
        doc_context: row.get(13)?,
    })
}

/// Hydrate passages, preserving the caller's order.
pub(crate) fn chunk_contexts(conn: &Connection, ids: &[i64]) -> Result<Vec<ChunkContext>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let bucket = hydrate_bucket(ids.len());
    let statements = hydration_statements();
    let index = HYDRATE_BUCKETS
        .iter()
        .position(|size| *size == bucket)
        .unwrap_or(0);
    let mut statement = conn
        .prepare_cached(&statements[index])
        .map_err(sqlite_to_store_error)?;
    let mut rows: Vec<PassageRow> = Vec::with_capacity(ids.len());
    // A short window pads its `IN` list with `-1`, which never matches a rowid,
    // so the statement arity stays fixed across calls.
    let mut padded: Vec<i64> = Vec::with_capacity(bucket);
    for window in ids.chunks(bucket) {
        padded.clear();
        padded.extend_from_slice(window);
        padded.resize(bucket, -1);
        let parameters: Vec<&dyn rusqlite::ToSql> =
            padded.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
        let found = statement
            .query_map(parameters.as_slice(), passage_row)
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?;
        rows.extend(found);
    }
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        result.push(ChunkContext {
            chunk_id: row.chunk_id,
            doc_id: row.doc_id,
            title: row.title,
            path: row.path,
            ext: row.ext,
            text: crate::codec::decompress_passage(&row.text_zstd)?,
            page: row.page,
            start: row.start,
            end: row.end,
            size: row.size,
            modified_ns: row.modified_ns,
            modality: Modality::Text,
            partial: row.partial,
            partial_reason: row.partial_reason,
            locator: row.locator.as_deref().map(parse_locator).transpose()?,
            doc_context: row.doc_context,
        });
    }
    order_by_input(&mut result, ids, |context| context.chunk_id);
    Ok(result)
}

/// Bytes of decoded vectors one scan step holds before it is scored.
///
/// A step is a whole number of rows, so the buffer is a contiguous row-major
/// matrix slice; its size is bounded by this constant, never by the number of
/// stored vectors (R3).
const SCAN_CHUNK_BYTES: usize = 256 * 1024;

/// Row capacity of one scan step for `dimension` (at least one row).
pub(crate) fn scan_chunk_rows(dimension: u32) -> usize {
    let row_bytes = usize::try_from(dimension)
        .unwrap_or(0)
        .saturating_mul(4)
        .max(1);
    (SCAN_CHUNK_BYTES / row_bytes).clamp(1, 4096)
}

/// Append one stored vector to `values`, checking its encoding and length.
///
/// The vector is decoded in place, so a scan reuses one buffer instead of
/// allocating a `Vec<f32>` per row.
fn decode_into(
    space: &VectorSpace,
    encoding: &str,
    bytes: &[u8],
    values: &mut Vec<f32>,
) -> Result<()> {
    let decoded =
        crate::codec::decode_cached_vector(encoding, bytes, space.dimension).map_err(|_| {
            StoreError::Index(IndexError::Corrupt {
                kind: IndexKind::Vector,
            })
        })?;
    values.extend(decoded);
    Ok(())
}

/// Stream one instance's stored vectors in bounded chunks, in unit order.
///
/// `visit` receives one step at a time: the unit ids in the order the query
/// returns them and their vectors laid out row-major in one contiguous buffer.
/// Nothing else is retained, so a scan of a million vectors holds one step and
/// the caller's hits rather than the whole corpus (R3); the materialising read
/// this replaces held every `(unit, Vec<f32>)` pair at once.
///
/// The writer keeps unit and vector membership consistent. Only a file filter
/// needs the unit table; the `unit_kind` predicate separates the modalities.
///
/// `visit` runs while the cursor is open, so it must not re-enter `conn`.
pub(crate) fn scan_embeddings(
    conn: &Connection,
    space: &VectorSpace,
    instance_id: i64,
    modality: Modality,
    files: Option<&FileSet>,
    mut visit: impl FnMut(&[i64], &[f32]) -> Result<()>,
) -> Result<()> {
    if files.is_some_and(FileSet::is_empty) {
        return Ok(());
    }
    let (unit_table, unit_kind) = match modality {
        Modality::Text => ("passages", "passage"),
        Modality::Image => ("visual_units", "visual"),
    };
    let inline_files = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    let post_filter = files.filter(|set| set.len() > MAX_INLINE_FILE_BINDS);
    let unit_join = files.map_or_else(String::new, |_| {
        format!("JOIN {unit_table} u ON u.id = ve.unit_id")
    });
    let file_col = if post_filter.is_some() {
        ", u.file_id"
    } else {
        ""
    };
    let mut sql = format!(
        "SELECT ve.unit_id, c.encoding, c.vector{file_col}
         FROM vector_entries ve
         JOIN embedding_cache c
           ON c.space_key = ?1 AND c.embed_key = ve.embed_key
         {unit_join}
         WHERE ve.instance_id = ?2 AND ve.unit_kind = '{unit_kind}'"
    );
    let mut values = vec![
        rusqlite::types::Value::Text(space.space_key.clone()),
        rusqlite::types::Value::Integer(instance_id),
    ];
    if !push_file_predicate(inline_files, "u.file_id", &mut sql, &mut values) {
        return Ok(());
    }
    let dimension = usize::try_from(space.dimension).unwrap_or(0);
    let chunk_rows = scan_chunk_rows(space.dimension);
    let mut ids: Vec<i64> = Vec::with_capacity(chunk_rows);
    let mut vectors: Vec<f32> = Vec::with_capacity(chunk_rows.saturating_mul(dimension));
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(sqlite_to_store_error)?;
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        if let Some(allowed) = post_filter {
            let file_id: i64 = row.get(3).map_err(sqlite_to_store_error)?;
            if !allowed.contains(FileId(file_id)) {
                continue;
            }
        }
        let unit_id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        let encoding: String = row.get(1).map_err(sqlite_to_store_error)?;
        let rusqlite::types::ValueRef::Blob(bytes) =
            row.get_ref(2).map_err(sqlite_to_store_error)?
        else {
            return Err(StoreError::Corrupt {
                component: StoreComponent::Index,
            });
        };
        decode_into(space, &encoding, bytes, &mut vectors)?;
        ids.push(unit_id);
        if ids.len() == chunk_rows {
            visit(&ids, &vectors)?;
            ids.clear();
            vectors.clear();
        }
    }
    if !ids.is_empty() {
        visit(&ids, &vectors)?;
    }
    Ok(())
}

/// Recorded passage digests for the dedupe stage (SPEC-0010 R31).
///
/// Returns one entry per requested passage that the snapshot contains, in
/// input order; a row's `text_hash` is `None` when the index records none.
pub(crate) fn passage_digests(conn: &Connection, ids: &[i64]) -> Result<Vec<PassageDigest>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!("SELECT id, text_hash FROM passages WHERE id IN ({placeholders})");
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let parameters: Vec<&dyn rusqlite::ToSql> =
        ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
    let rows = statement
        .query_map(parameters.as_slice(), |row| {
            Ok(PassageDigest {
                passage: PassageId(row.get(0)?),
                text_hash: row
                    .get::<_, Option<Vec<u8>>>(1)?
                    .map(|bytes| digest(&bytes))
                    .transpose()?,
            })
        })
        .map_err(sqlite_to_store_error)?;
    let mut digests = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    order_by_input(&mut digests, ids, |digest| digest.passage.0);
    Ok(digests)
}

/// Recorded document identities for near-duplicate collapse (SPEC-0010
/// R28–R30), in input order.
pub(crate) fn document_digests(conn: &Connection, docs: &[String]) -> Result<Vec<DocumentDigest>> {
    if docs.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = docs.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT doc_id, content_hash, simhash, ext, size, modified_ns, rel_path
         FROM files WHERE doc_id IN ({placeholders})"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let parameters: Vec<&dyn rusqlite::ToSql> =
        docs.iter().map(|doc| doc as &dyn rusqlite::ToSql).collect();
    let rows = statement
        .query_map(parameters.as_slice(), |row| {
            Ok(DocumentDigest {
                doc_id: row.get(0)?,
                content_hash: row
                    .get::<_, Option<Vec<u8>>>(1)?
                    .map(|bytes| digest(&bytes))
                    .transpose()?,
                simhash: row.get::<_, Option<i64>>(2)?.map(|value| value as u64),
                ext: row.get(3)?,
                size: row.get(4)?,
                modified_ns: row.get(5)?,
                rel_path: row.get(6)?,
                // The store records no version-group or duplicate-cluster
                // labels; an evaluation corpus supplies them to the harness
                // (SPEC-0010 §7 Q2).
                version_group: None,
                duplicate_cluster: None,
            })
        })
        .map_err(sqlite_to_store_error)?;
    let mut digests = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let ids: Vec<String> = docs.to_vec();
    order_by_input(&mut digests, &ids, |digest| digest.doc_id.clone());
    Ok(digests)
}

/// Distinct-document frequencies of recorded passage hashes (R32).
pub(crate) fn passage_document_frequencies(
    conn: &Connection,
    hashes: &[[u8; 32]],
) -> Result<Vec<([u8; 32], u32)>> {
    if hashes.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = hashes.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT text_hash, COUNT(DISTINCT file_id) FROM passages
         WHERE text_hash IN ({placeholders}) GROUP BY text_hash"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let parameters: Vec<&dyn rusqlite::ToSql> = hashes
        .iter()
        .map(|hash| hash as &dyn rusqlite::ToSql)
        .collect();
    let rows = statement
        .query_map(parameters.as_slice(), |row| {
            let bytes: Vec<u8> = row.get(0)?;
            let hash = digest(&bytes)?;
            let frequency: i64 = row.get(1)?;
            Ok((hash, u32::try_from(frequency).unwrap_or(u32::MAX)))
        })
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Convert a recorded digest blob to its fixed-width form.
///
/// A hash of another width is corruption, never a silent truncation: guessing
/// would collapse two documents on a partial key (SPEC-0010 R30).
fn digest(bytes: &[u8]) -> std::result::Result<[u8; 32], rusqlite::Error> {
    let digest: [u8; 32] = bytes.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, "digest".to_owned(), rusqlite::types::Type::Blob)
    })?;
    Ok(digest)
}

/// Restore the caller's order, dropping nothing: the query returns rows in the
/// database's order.
fn order_by_input<T, K: Eq + std::hash::Hash>(
    items: &mut [T],
    requested: &[K],
    key: impl Fn(&T) -> K,
) {
    let mut rank = std::collections::HashMap::with_capacity(requested.len());
    for (index, wanted) in requested.iter().enumerate() {
        rank.entry(wanted).or_insert(index);
    }
    items.sort_by_key(|item| rank.get(&key(item)).copied().unwrap_or(usize::MAX));
}

pub(crate) fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Public view of one file row (used by hydration tests and the shell).
#[derive(Clone, Debug)]
pub struct FileView {
    /// Internal file identifier.
    pub id: FileId,
    /// Public opaque document identifier.
    pub doc_id: String,
    /// Root-relative path with `/` separators.
    pub rel_path: String,
    /// Absolute indexed path.
    pub path: String,
    /// Display title.
    pub title: String,
    /// Lowercase extension.
    pub ext: String,
    /// Size in bytes.
    pub size: i64,
    /// Modified time in UTC nanoseconds.
    pub modified_ns: i64,
    /// Recorded `blake3` content hash (SPEC-0007 R16); `None` for an index
    /// built before WP-3.2 (SPEC-0010 R30).
    pub content_hash: Option<Vec<u8>>,
    /// Recorded 64-bit SimHash (SPEC-0007 R16); `None` when none is recorded.
    pub simhash: Option<i64>,
}

/// Public view of one passage row.
#[derive(Clone, Debug)]
pub struct PassageView {
    /// Passage identifier.
    pub id: PassageId,
    /// Owning file.
    pub file_id: FileId,
    /// Zero-based ordinal inside the file.
    pub ordinal: i64,
    /// Passage text.
    pub text: String,
    /// Page number when known.
    pub page: Option<i64>,
    /// Recorded `blake3` passage text hash (SPEC-0007 R16); `None` when the
    /// index records none (SPEC-0010 R30).
    pub text_hash: Option<Vec<u8>>,
}

pub(crate) fn hydrate_passages(conn: &Connection, ids: &[i64]) -> Result<Vec<PassageView>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT id, file_id, ordinal, text_zstd, page, text_hash
         FROM passages WHERE id IN ({placeholders})"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let parameters: Vec<&dyn rusqlite::ToSql> =
        ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
    let rows = statement
        .query_map(parameters.as_slice(), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<Vec<u8>>>(5)?,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut result = Vec::with_capacity(rows.len());
    for (id, file_id, ordinal, compressed, page, text_hash) in rows {
        result.push(PassageView {
            id: PassageId(id),
            file_id: FileId(file_id),
            ordinal,
            text: crate::codec::decompress_passage(&compressed)?,
            page,
            text_hash,
        });
    }
    result.sort_by_key(|view| {
        ids.iter()
            .position(|id| *id == view.id.0)
            .unwrap_or(usize::MAX)
    });
    Ok(result)
}

pub(crate) fn hydrate_files(conn: &Connection, ids: &[i64]) -> Result<Vec<FileView>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT id, doc_id, rel_path, path, title, ext, size, modified_ns, content_hash, simhash
         FROM files WHERE id IN ({placeholders})"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let parameters: Vec<&dyn rusqlite::ToSql> =
        ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
    let rows = statement
        .query_map(parameters.as_slice(), |row| {
            Ok(FileView {
                id: FileId(row.get(0)?),
                doc_id: row.get(1)?,
                rel_path: row.get(2)?,
                path: row.get(3)?,
                title: row.get(4)?,
                ext: row.get(5)?,
                size: row.get(6)?,
                modified_ns: row.get(7)?,
                content_hash: row.get(8)?,
                simhash: row.get(9)?,
            })
        })
        .map_err(sqlite_to_store_error)?;
    let mut result = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    result.sort_by_key(|view| {
        ids.iter()
            .position(|id| *id == view.id.0)
            .unwrap_or(usize::MAX)
    });
    Ok(result)
}

/// Refresh the recorded unit counts of the instances a batch touched.
pub(crate) fn apply_units(
    conn: &Connection,
    touched_files: &std::collections::BTreeSet<i64>,
    touched_vectors: &std::collections::BTreeSet<i64>,
    files: i64,
    passages: i64,
    vector_counts: &std::collections::BTreeMap<i64, i64>,
) -> Result<()> {
    if touched_files.is_empty() && touched_vectors.is_empty() {
        return Ok(());
    }
    let mut update_filename = conn
        .prepare_cached("UPDATE index_instances SET units = ?1 WHERE kind = 'filename'")
        .map_err(sqlite_to_store_error)?;
    update_filename
        .execute(params![files])
        .map_err(sqlite_to_store_error)?;
    if !touched_vectors.is_empty() {
        let mut update_instance = conn
            .prepare_cached(
                "UPDATE index_instances SET units = CASE kind
                   WHEN 'lexical' THEN ?1
                   WHEN 'vector' THEN ?3
                   ELSE units END
                 WHERE id = ?2",
            )
            .map_err(sqlite_to_store_error)?;
        for instance in touched_vectors {
            let count = vector_counts.get(instance).copied().unwrap_or(0);
            update_instance
                .execute(params![passages, instance, count])
                .map_err(sqlite_to_store_error)?;
        }
    }
    Ok(())
}

/// One passage of a file as the semantic lane needs it: the identifier, the
/// cache preimage inputs, and nothing a log may print (SPEC-0007 section 5.4).
#[derive(Clone, Debug)]
pub struct FilePassage {
    /// Passage identifier.
    pub id: i64,
    /// Passage text.
    pub text: String,
    /// In-document heading path, when the chunker recorded one.
    pub heading_path: Option<String>,
    /// Versioned token estimate, when the fast lane computed one
    /// (SPEC-0007-R16).
    pub token_len: Option<u32>,
}

/// Hidden deterministic document context (`files.doc_context`, ADR-0077).
pub(crate) fn file_doc_context(conn: &Connection, file_id: i64) -> Result<Option<String>> {
    conn.query_row(
        "SELECT doc_context FROM files WHERE id = ?1",
        params![file_id],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
    .map_err(sqlite_to_store_error)
    .map(Option::flatten)
}

/// `store_meta` key marking that the one-time startup encoding backfill has
/// enqueued its candidates (ADR-0087, SPEC-0006-R58).
pub const ENCODING_BACKFILL_META_KEY: &str = "encoding_backfill_v1";

/// One format's current extraction recipe, as the engine asks the store for
/// stale rows (ADR-0091, SPEC-0006-R59). The store never interprets versions
/// beyond the `<` comparison.
#[derive(Clone, Copy, Debug)]
pub struct StaleSelector<'a> {
    /// `DocumentFormat::label()` of the format.
    pub label: &'a str,
    /// The format's Appendix A extensions, for legacy rows with no stamp.
    pub extensions: &'a [&'a str],
    /// The build's current recipe version of the format.
    pub current: u32,
}

/// `(root_id, rel_path)` of up to `limit` files of `root_id` whose stamp is
/// older than the current recipe of their format: a stamped row whose version
/// is lower, or a legacy NULL row (version 1) of one of the format's
/// extensions when the current version is above 1. A row stamped by a newer
/// build is never stale (ADR-0091 decision 4).
pub(crate) fn stale_extractions(
    conn: &Connection,
    root_id: &str,
    selectors: &[StaleSelector<'_>],
    limit: usize,
) -> Result<Vec<(String, String)>> {
    let mut rows = Vec::new();
    for selector in selectors {
        if rows.len() >= limit {
            break;
        }
        let remaining = i64::try_from(limit - rows.len()).unwrap_or(i64::MAX);
        let current = i64::from(selector.current);
        let mut stamped = conn
            .prepare_cached(
                "SELECT root_id, rel_path FROM files
                  WHERE root_id = ?1 AND extract_format = ?2 AND extract_version < ?3
                  ORDER BY id LIMIT ?4",
            )
            .map_err(sqlite_to_store_error)?;
        let found = stamped
            .query_map(
                params![root_id, selector.label, current, remaining],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<(String, String)>>>()
            .map_err(sqlite_to_store_error)?;
        rows.extend(found);
        if selector.current <= 1 || selector.extensions.is_empty() || rows.len() >= limit {
            continue;
        }
        let remaining = i64::try_from(limit - rows.len()).unwrap_or(i64::MAX);
        let placeholders: String = (0..selector.extensions.len())
            .map(|i| format!("?{}", i + 3))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT root_id, rel_path FROM files
              WHERE root_id = ?1 AND extract_format IS NULL AND ext IN ({placeholders})
              ORDER BY id LIMIT ?2"
        );
        let mut legacy = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
        let mut values: Vec<&dyn rusqlite::ToSql> = vec![&root_id, &remaining];
        values.extend(
            selector
                .extensions
                .iter()
                .map(|ext| ext as &dyn rusqlite::ToSql),
        );
        let found = legacy
            .query_map(values.as_slice(), |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<(String, String)>>>()
            .map_err(sqlite_to_store_error)?;
        rows.extend(found);
    }
    Ok(rows)
}

/// The canonical recipe table `root_id` was last swept against; `None` when
/// it was never swept or the root is gone (ADR-0091, SPEC-0006-R59).
pub(crate) fn root_extract_recipes(conn: &Connection, root_id: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT extract_recipes FROM roots WHERE id = ?1",
        params![root_id],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
    .map_err(sqlite_to_store_error)
    .map(Option::flatten)
}

/// Record the recipe table `root_id` was swept against (ADR-0091).
pub(crate) fn record_root_extract_recipes(
    conn: &Connection,
    root_id: &str,
    recipes: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE roots SET extract_recipes = ?2 WHERE id = ?1",
        params![root_id, recipes],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// The stored extraction recipe stamp of `file_id` (ADR-0091, SPEC-0006-R59):
/// `None` for a missing file, a legacy row (NULL stamp, read as version 1), or
/// a format label this build does not know.
pub(crate) fn file_extract_recipe(
    conn: &Connection,
    file_id: i64,
) -> Result<Option<seeky_core::ExtractRecipe>> {
    let row: Option<(Option<String>, Option<i64>)> = conn
        .query_row(
            "SELECT extract_format, extract_version FROM files WHERE id = ?1",
            params![file_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    Ok(row.and_then(|(format, version)| {
        Some(seeky_core::ExtractRecipe {
            format: seeky_core::DocumentFormat::parse(&format?)?,
            version: u32::try_from(version?).ok()?,
        })
    }))
}

/// Persisted `lossy_replacements` count for `file_id` (ADR-0087, SPEC-0006-R58).
pub(crate) fn file_lossy_replacements(conn: &Connection, file_id: i64) -> Result<Option<u32>> {
    conn.query_row(
        "SELECT lossy_replacements FROM files WHERE id = ?1",
        params![file_id],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_err(sqlite_to_store_error)
    .map(|opt| opt.map(|v| u32::try_from(v.max(0)).unwrap_or(u32::MAX)))
}

/// Whether the one-time startup encoding backfill has not yet run (ADR-0087).
pub(crate) fn encoding_backfill_needed(conn: &Connection) -> Result<bool> {
    let val: Option<String> = conn
        .prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .map_err(sqlite_to_store_error)?
        .query_row(params![ENCODING_BACKFILL_META_KEY], |row| row.get(0))
        .optional()
        .map_err(sqlite_to_store_error)?;
    Ok(val.as_deref() != Some("1"))
}

/// Record that the one-time startup encoding backfill has completed (ADR-0087).
pub(crate) fn mark_encoding_backfill_done(conn: &Connection) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO store_meta(key, value) VALUES (?1, '1')
         ON CONFLICT(key) DO UPDATE SET value = '1'",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![ENCODING_BACKFILL_META_KEY])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Return up to `limit` indexed text-class `(file_id, root_id, rel_path)` files
/// whose persisted `lossy_replacements > 0` or whose stored passages contain
/// `U+FFFD`, filtering by `text_exts` in SQL before decompressing passages and
/// short-circuiting on the first `U+FFFD` per file (ADR-0087, SPEC-0006-R58).
pub(crate) fn encoding_backfill_candidates(
    conn: &Connection,
    text_exts: &[&str],
    limit: usize,
) -> Result<Vec<(FileId, String, String)>> {
    if text_exts.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let placeholders: String = (1..=text_exts.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT id, root_id, rel_path, lossy_replacements
           FROM files
          WHERE status = 'indexed'
            AND ext IN ({placeholders})
          ORDER BY id"
    );
    let mut file_stmt = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let params_vec: Vec<&dyn rusqlite::ToSql> = text_exts
        .iter()
        .map(|ext| ext as &dyn rusqlite::ToSql)
        .collect();
    let files: Vec<(i64, String, String, i64)> = file_stmt
        .query_map(params_vec.as_slice(), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    drop(file_stmt);

    let mut passage_stmt = conn
        .prepare_cached("SELECT text_zstd FROM passages WHERE file_id = ?1 ORDER BY ordinal")
        .map_err(sqlite_to_store_error)?;

    let mut candidates = Vec::new();
    for (file_id, root_id, rel_path, lossy) in files {
        if candidates.len() >= limit {
            break;
        }
        if lossy > 0 {
            candidates.push((FileId(file_id), root_id, rel_path));
            continue;
        }
        let mut rows = passage_stmt
            .query(params![file_id])
            .map_err(sqlite_to_store_error)?;
        let mut has_replacement = false;
        while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
            let compressed: Vec<u8> = row.get(0).map_err(sqlite_to_store_error)?;
            let text = crate::codec::decompress_passage(&compressed)?;
            if text.contains('\u{FFFD}') {
                has_replacement = true;
                break;
            }
        }
        if has_replacement {
            candidates.push((FileId(file_id), root_id, rel_path));
        }
    }
    Ok(candidates)
}

/// `store_meta` key marking that the one-time startup short-document backfill
/// has enqueued its candidates (ADR-0090, SPEC-0008-R35).
pub const SHORT_DOCUMENT_BACKFILL_META_KEY: &str = "short_document_backfill_v1";

/// Whether the one-time startup short-document backfill has not yet run
/// (ADR-0090).
pub(crate) fn short_document_backfill_needed(conn: &Connection) -> Result<bool> {
    let val: Option<String> = conn
        .prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .map_err(sqlite_to_store_error)?
        .query_row(params![SHORT_DOCUMENT_BACKFILL_META_KEY], |row| row.get(0))
        .optional()
        .map_err(sqlite_to_store_error)?;
    Ok(val.as_deref() != Some("1"))
}

/// Record that the one-time startup short-document backfill has run (ADR-0090).
pub(crate) fn mark_short_document_backfill_done(conn: &Connection) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO store_meta(key, value) VALUES (?1, '1')
         ON CONFLICT(key) DO UPDATE SET value = '1'",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![SHORT_DOCUMENT_BACKFILL_META_KEY])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// `(file_id, root_id, rel_path)` of every file whose generation-0 fast job is
/// `Skipped` with `Empty`, that has no passage, and whose extension is in
/// `exts` (ADR-0090, SPEC-0008-R35). The caller passes the document and code
/// extensions, so images are never selected.
pub(crate) fn short_document_backfill_candidates(
    conn: &Connection,
    exts: &[&str],
) -> Result<Vec<(FileId, String, String)>> {
    if exts.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders: String = (1..=exts.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT f.id, f.root_id, f.rel_path
           FROM jobs j
           JOIN files f ON f.root_id = j.root_id AND f.rel_path = j.rel_path
          WHERE j.lane = 'fast' AND j.generation_id = 0
            AND j.state = 'skipped' AND j.last_error_kind = 'empty'
            AND f.ext IN ({placeholders})
            AND NOT EXISTS(SELECT 1 FROM passages p WHERE p.file_id = f.id)
          ORDER BY f.id"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let params_vec: Vec<&dyn rusqlite::ToSql> =
        exts.iter().map(|ext| ext as &dyn rusqlite::ToSql).collect();
    statement
        .query_map(params_vec.as_slice(), |row| {
            Ok((FileId(row.get(0)?), row.get(1)?, row.get(2)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Mark candidate files with `lossy_replacements = 1` when currently `0` so the
/// fast lane's unchanged-signature replay guard re-extracts them (ADR-0087).
pub(crate) fn mark_files_need_encoding_repair(
    conn: &Connection,
    file_ids: &[FileId],
) -> Result<()> {
    let mut stmt = conn
        .prepare_cached(
            "UPDATE files SET lossy_replacements = 1 WHERE id = ?1 AND lossy_replacements = 0",
        )
        .map_err(sqlite_to_store_error)?;
    for file_id in file_ids {
        stmt.execute(params![file_id.0])
            .map_err(sqlite_to_store_error)?;
    }
    Ok(())
}

/// The passages of one file in ordinal order.
pub(crate) fn passages_for_file(conn: &Connection, file_id: i64) -> Result<Vec<FilePassage>> {
    let mut statement = conn
        .prepare_cached(
            "SELECT id, text_zstd, heading_path, token_len FROM passages
             WHERE file_id = ?1 ORDER BY ordinal",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![file_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(sqlite_to_store_error)?;
    let mut result = Vec::new();
    for row in rows {
        let (id, compressed, heading_path, token_len) = row.map_err(sqlite_to_store_error)?;
        result.push(FilePassage {
            id,
            text: crate::codec::decompress_passage(&compressed)?,
            heading_path,
            token_len: token_len.and_then(|value| u32::try_from(value).ok()),
        });
    }
    Ok(result)
}

/// Per-root coverage of the active semantic generation (SPEC-0013-R19).
///
/// The counts are exact and come from the committed store, never an estimate.
/// Every root appears, including one with no file: a root with nothing to embed
/// is complete (`1.0`). A text generation that declares no embedding space is
/// not a semantic generation, so before the first model the result names no
/// generation and reports `0.0` — a reading, not an error.
///
/// A single-root installation — the common case and the shape the R19 budget is
/// stated for — is answered by two scalar counts, so one poll stays in the low
/// milliseconds at a hundred thousand passages. Several roots need the per-file
/// split, which costs a proportional scan; it is exact either way.
pub(crate) fn root_coverage(
    conn: &Connection,
    channel: &seeky_core::ChannelId,
) -> Result<Vec<seeky_core::RootCoverage>> {
    let active: Option<(i64, Option<i64>)> = conn
        .query_row(
            "SELECT id, chunking_id FROM generations
             WHERE channel_id = ?1 AND state = 'active' AND space_key IS NOT NULL
             LIMIT 1",
            params![channel.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;

    let roots = root_ids(conn)?;
    let Some((generation, Some(chunking))) = active else {
        return Ok(roots
            .into_iter()
            .map(|root_id| seeky_core::RootCoverage::new(root_id, None, 0, 0))
            .collect());
    };
    let instances = vector_instances(conn, generation)?;

    let mut counts: std::collections::HashMap<String, (u64, u64)> =
        std::collections::HashMap::new();
    if let [root_id] = roots.as_slice() {
        counts.insert(
            root_id.clone(),
            (
                count_passages(conn, chunking)?,
                count_embedded(conn, generation, &instances)?,
            ),
        );
    } else {
        let file_roots = file_roots(conn)?;
        let mut add = |root_id: &str, total: bool, count: u64| {
            let entry = counts.entry(root_id.to_owned()).or_insert((0, 0));
            if total {
                entry.0 = entry.0.saturating_add(count);
            } else {
                entry.1 = entry.1.saturating_add(count);
            }
        };
        for (file, count) in passages_per_file(conn, chunking)? {
            if let Some(root_id) = file_roots.get(&file) {
                add(root_id, true, count);
            }
        }
        for (file, count) in embedded_per_file(conn, generation, chunking, &instances)? {
            if let Some(root_id) = file_roots.get(&file) {
                add(root_id, false, count);
            }
        }
    }

    Ok(roots
        .into_iter()
        .map(|root_id| {
            let (total, embedded) = counts.get(&root_id).copied().unwrap_or((0, 0));
            seeky_core::RootCoverage::new(root_id, Some(generation), total, embedded)
        })
        .collect())
}

fn root_ids(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn
        .prepare("SELECT id FROM roots ORDER BY id")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

fn file_roots(conn: &Connection) -> Result<std::collections::HashMap<i64, String>> {
    let mut statement = conn
        .prepare("SELECT id, root_id FROM files")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
        .map_err(sqlite_to_store_error)
}

/// The generation's text vector instances, in instance order.
pub(crate) fn vector_instances(conn: &Connection, generation: i64) -> Result<Vec<i64>> {
    let mut statement = conn
        .prepare_cached(
            "SELECT gc.instance_id FROM generation_components gc
             JOIN index_instances i ON i.id = gc.instance_id
             WHERE gc.generation_id = ?1 AND i.kind = 'vector' AND i.modality = ?2
             ORDER BY gc.instance_id",
        )
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map(
            // `Modality::Text`'s store representation (SPEC-0006 §4.2).
            params![generation, "text"],
            |row| row.get::<_, i64>(0),
        )
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

fn count_passages(conn: &Connection, chunking: i64) -> Result<u64> {
    conn.query_row(
        "SELECT COUNT(*) FROM passages WHERE chunking_id = ?1",
        params![chunking],
        |row| row.get::<_, i64>(0),
    )
    .map(|count| u64::try_from(count).unwrap_or(0))
    .map_err(sqlite_to_store_error)
}

/// Passages embedded for the generation, counted from its vector entries.
///
/// One instance holds at most one entry per passage, so its row count is exact.
/// A generation that names several instances (one flat and one approximate, for
/// example) is deduplicated by passage ID.
fn count_embedded(conn: &Connection, generation: i64, instances: &[i64]) -> Result<u64> {
    let count = match instances {
        [] => 0,
        [instance] => conn
            .query_row(
                "SELECT COUNT(*) FROM vector_entries
                 WHERE instance_id = ?1 AND unit_kind = 'passage'",
                params![instance],
                |row| row.get::<_, i64>(0),
            )
            .map_err(sqlite_to_store_error)?,
        _ => conn
            .query_row(
                "SELECT COUNT(DISTINCT ve.unit_id) FROM generation_components gc
                 JOIN vector_entries ve
                   ON ve.instance_id = gc.instance_id AND ve.unit_kind = 'passage'
                 WHERE gc.generation_id = ?1",
                params![generation],
                |row| row.get::<_, i64>(0),
            )
            .map_err(sqlite_to_store_error)?,
    };
    Ok(u64::try_from(count).unwrap_or(0))
}

/// Passages of the generation's chunking per file, from the covering index.
fn passages_per_file(conn: &Connection, chunking: i64) -> Result<Vec<(i64, u64)>> {
    let mut statement = conn
        .prepare("SELECT file_id, COUNT(*) FROM passages WHERE chunking_id = ?1 GROUP BY file_id")
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map(params![chunking], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Embedded passages per file, exact when a generation names several instances.
fn embedded_per_file(
    conn: &Connection,
    generation: i64,
    chunking: i64,
    instances: &[i64],
) -> Result<Vec<(i64, u64)>> {
    let (sql, key) = match instances {
        [] => return Ok(Vec::new()),
        [instance] => ("SELECT p.file_id, COUNT(*)
         FROM vector_entries ve
         JOIN passages p ON p.id = ve.unit_id AND p.chunking_id = ?2
         WHERE ve.instance_id = ?1 AND ve.unit_kind = 'passage'
         GROUP BY p.file_id", *instance),
        _ => ("SELECT p.file_id, COUNT(DISTINCT ve.unit_id)
         FROM generation_components gc
         JOIN index_instances i ON i.id = gc.instance_id AND i.kind = 'vector' AND i.modality = 'text'
         JOIN vector_entries ve
           ON ve.instance_id = gc.instance_id AND ve.unit_kind = 'passage'
         JOIN passages p ON p.id = ve.unit_id AND p.chunking_id = ?2
         WHERE gc.generation_id = ?1
         GROUP BY p.file_id", generation),
    };
    let mut statement = conn.prepare(sql).map_err(sqlite_to_store_error)?;
    statement
        .query_map(params![key, chunking], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Coverage of every live generation, active first (SPEC-0007-R14, R17).
///
/// Coverage counts only passages present in this committed state, so a deleted
/// file never counts.
pub(crate) fn coverage(conn: &Connection) -> Result<Vec<seeky_core::ChannelCoverage>> {
    let generations: Vec<(i64, String, String, Option<i64>)> = {
        let mut statement = conn
            .prepare(
                "SELECT id, channel_id, state, chunking_id FROM generations
                 WHERE state IN ('active', 'building')
                 ORDER BY (state = 'active') DESC, id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut coverage = Vec::with_capacity(generations.len());
    for (generation, channel, state, chunking) in generations {
        let mut entry = seeky_core::ChannelCoverage {
            channel: seeky_core::ChannelId(channel),
            generation: seeky_core::GenerationId(generation),
            active: state == "active",
            counting: false,
            files_total: 0,
            files_complete: 0,
            files_partial: 0,
            files_truncated: 0,
            truncated_reasons: Vec::new(),
            files_skipped: 0,
            skipped_reasons: Vec::new(),
            passages_total: 0,
            passages_embedded: 0,
        };
        if let Some(chunking) = chunking {
            let instances = vector_instances(conn, generation)?;
            let (files_total, passages_total, passages_embedded, files_complete): (
                i64,
                i64,
                i64,
                i64,
            ) = match instances.as_slice() {
                [] => conn
                    .query_row(
                        "SELECT COUNT(DISTINCT file_id), COUNT(*), 0, 0
                         FROM passages
                         WHERE chunking_id = ?1",
                        params![chunking],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(sqlite_to_store_error)?,
                [instance] => conn
                    .query_row(
                        "SELECT COUNT(*),
                                COALESCE(SUM(total), 0),
                                COALESCE(SUM(embedded), 0),
                                COALESCE(SUM(CASE WHEN embedded = total AND total > 0 THEN 1 ELSE 0 END), 0)
                         FROM (
                           SELECT COUNT(*) AS total,
                                  COUNT(ve.unit_id) AS embedded
                           FROM passages p
                           LEFT JOIN vector_entries ve
                             ON ve.instance_id = ?1
                            AND ve.unit_kind = 'passage'
                            AND ve.unit_id = p.id
                           WHERE p.chunking_id = ?2
                           GROUP BY p.file_id
                         )",
                        params![instance, chunking],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(sqlite_to_store_error)?,
                _ => conn
                    .query_row(
                        "SELECT COUNT(*),
                                COALESCE(SUM(total), 0),
                                COALESCE(SUM(embedded), 0),
                                COALESCE(SUM(CASE WHEN embedded = total AND total > 0 THEN 1 ELSE 0 END), 0)
                         FROM (
                           SELECT COUNT(DISTINCT p.id) AS total,
                                  COUNT(DISTINCT ve.unit_id) AS embedded
                           FROM passages p
                           LEFT JOIN vector_entries ve
                             ON ve.unit_kind = 'passage'
                            AND ve.unit_id = p.id
                            AND ve.instance_id IN (
                              SELECT gc.instance_id
                              FROM generation_components gc
                              JOIN index_instances i ON i.id = gc.instance_id
                              WHERE gc.generation_id = ?1
                                AND i.kind = 'vector'
                                AND i.modality = 'text')
                           WHERE p.chunking_id = ?2
                           GROUP BY p.file_id
                         )",
                        params![generation, chunking],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .map_err(sqlite_to_store_error)?,
            };
            entry.files_total = u64::try_from(files_total).unwrap_or(0);
            entry.passages_total = u64::try_from(passages_total).unwrap_or(0);
            entry.passages_embedded = u64::try_from(passages_embedded).unwrap_or(0);
            entry.files_complete = u64::try_from(files_complete).unwrap_or(0);
            // ADR-0075/SPEC-0008-R31: a code file whose semantic job is done is
            // complete even though its pure-body passages have no vector.
            if !instances.is_empty() {
                entry.files_complete = entry
                    .files_complete
                    .saturating_add(semantic_complete_code_files(conn, generation, chunking)?);
            }
            entry.files_partial = entry.files_total.saturating_sub(entry.files_complete);
            // ADR-0058 decision 9: one reason per incomplete file, so the
            // breakdown always sums to `files_truncated`. Extraction coverage
            // wins over an OCR page budget when both apply.
            entry.truncated_reasons = {
                let mut statement = conn
                    .prepare(
                        "SELECT reason, COUNT(*) FROM (
                           SELECT f.id AS file_id,
                             CASE
                               WHEN EXISTS(SELECT 1 FROM ocr_files o
                                           WHERE o.file_id = f.id
                                             AND o.outcome = 'ocred')
                                 THEN NULL
                               WHEN COALESCE(fc.complete, 1) = 0
                                 THEN COALESCE(fc.reason, 'hard_skip')
                               WHEN EXISTS(SELECT 1 FROM ocr_files o
                                           WHERE o.file_id = f.id
                                             AND o.outcome = 'partial_ocred')
                                 THEN 'ocr_page_budget'
                             END AS reason
                           FROM files f
                           LEFT JOIN file_coverage fc ON fc.file_id = f.id
                           WHERE EXISTS(SELECT 1 FROM passages p
                                        WHERE p.file_id = f.id
                                          AND p.chunking_id = ?1)
                              OR EXISTS(SELECT 1 FROM ocr_files o
                                        WHERE o.file_id = f.id
                                          AND o.outcome = 'partial_ocred')
                         ) AS partial_files
                         WHERE reason IS NOT NULL
                         GROUP BY reason
                         ORDER BY reason",
                    )
                    .map_err(sqlite_to_store_error)?;
                statement
                    .query_map(params![chunking], |row| {
                        let label: String = row.get(0)?;
                        let files: i64 = row.get(1)?;
                        Ok(PartialReasonCount {
                            reason: PartialReason::parse(&label).unwrap_or(PartialReason::HardSkip),
                            files: u64::try_from(files).unwrap_or(0),
                        })
                    })
                    .map_err(sqlite_to_store_error)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_to_store_error)?
            };
            entry.files_truncated = entry
                .truncated_reasons
                .iter()
                .map(|count| count.files)
                .sum();
            // SPEC-0008-R26/R29: every file the fast lane skipped with no
            // indexable content is counted once under its typed job result.
            // A completed or partial OCR pass supplies content, so it is not a
            // skip; those files belong to the partial-coverage breakdown.
            entry.skipped_reasons = {
                let mut statement = conn
                    .prepare(
                        "SELECT j.last_error_kind, COUNT(*)
                         FROM jobs j
                         JOIN files f
                           ON f.root_id = j.root_id AND f.rel_path = j.rel_path
                         WHERE j.lane = 'fast' AND j.generation_id = 0
                           AND j.state = 'skipped'
                           AND j.last_error_kind IS NOT NULL
                           AND NOT EXISTS(SELECT 1 FROM passages p
                                          WHERE p.file_id = f.id)
                           AND NOT EXISTS(SELECT 1 FROM ocr_files o
                                          WHERE o.file_id = f.id
                                            AND o.outcome IN ('ocred', 'partial_ocred'))
                         GROUP BY j.last_error_kind
                         ORDER BY j.last_error_kind",
                    )
                    .map_err(sqlite_to_store_error)?;
                let rows = statement
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                    })
                    .map_err(sqlite_to_store_error)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_to_store_error)?;
                rows.into_iter()
                    .filter_map(|(label, files)| {
                        JobErrorKind::parse(&label).map(|reason| SkippedReasonCount {
                            reason,
                            files: u64::try_from(files).unwrap_or(0),
                        })
                    })
                    .collect()
            };
            entry.files_skipped = entry.skipped_reasons.iter().map(|count| count.files).sum();
        }
        coverage.push(entry);
    }
    Ok(coverage)
}

/// Count `FileClass::Code` files that still lack a vector only because their
/// pure-body passages were intentionally skipped, and whose semantic job has
/// completed (ADR-0075, SPEC-0008-R31).
fn semantic_complete_code_files(conn: &Connection, generation: i64, chunking: i64) -> Result<u64> {
    let mut statement = conn
        .prepare_cached(
            "SELECT f.ext
             FROM passages p
             JOIN files f ON f.id = p.file_id
             WHERE p.chunking_id = ?2
               AND NOT EXISTS (
                   SELECT 1 FROM vector_entries ve
                   WHERE ve.instance_id IN (
                           SELECT gc.instance_id
                           FROM generation_components gc
                           JOIN index_instances i ON i.id = gc.instance_id
                           WHERE gc.generation_id = ?1
                             AND i.kind = 'vector' AND i.modality = 'text')
                     AND ve.unit_kind = 'passage' AND ve.unit_id = p.id)
               AND EXISTS (
                   SELECT 1 FROM jobs j
                   WHERE j.root_id = f.root_id AND j.rel_path = f.rel_path
                     AND j.lane = 'semantic' AND j.state = 'done'
                     AND (j.generation_id = ?1
                          OR (j.generation_id = 0
                              AND EXISTS (
                                  SELECT 1 FROM passages p2
                                  JOIN vector_entries ve2
                                    ON ve2.unit_kind = 'passage' AND ve2.unit_id = p2.id
                                  WHERE p2.file_id = f.id AND p2.chunking_id = ?2
                                    AND ve2.instance_id IN (
                                        SELECT gc.instance_id
                                        FROM generation_components gc
                                        JOIN index_instances i ON i.id = gc.instance_id
                                        WHERE gc.generation_id = ?1
                                          AND i.kind = 'vector'
                                          AND i.modality = 'text')))))
             GROUP BY p.file_id",
        )
        .map_err(sqlite_to_store_error)?;
    let extensions = statement
        .query_map(params![generation, chunking], |row| row.get::<_, String>(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(extensions
        .into_iter()
        .filter(|extension| is_code_extension(extension))
        .count() as u64)
}

/// Files whose passages still lack a vector in one generation (SPEC-0006-R38).
///
/// Returns `(root_id, rel_path)` pairs, sorted. A file counts when at least one
/// of its passages in the generation's chunking has no `vector_entries` row in
/// any text vector instance of that generation, so a resumed build enqueues
/// exactly the files that still need work.
///
/// A `FileClass::Code` file whose semantic job is `done` is not a target: its
/// pure-body passages were intentionally skipped by the distiller (ADR-0075,
/// SPEC-0008-R31) and must not be re-enqueued forever.
pub(crate) fn rebuild_targets(
    conn: &Connection,
    generation: seeky_core::GenerationId,
    exclude_pending: bool,
) -> Result<Vec<(String, String)>> {
    let mut statement = conn
        .prepare_cached(
            // One probe per passage on the `vector_entries` primary key
            // (instance_id, unit_kind, unit_id): the generation's text-vector
            // instance is resolved once in the `IN` list, and no join or
            // `DISTINCT` runs over every passage.
            "SELECT f.root_id, f.rel_path, f.ext,
                    EXISTS (SELECT 1 FROM jobs j
                            WHERE j.root_id = f.root_id AND j.rel_path = f.rel_path
                              AND j.lane = 'semantic' AND j.state = 'done'
                              AND (j.generation_id = ?1
                                   OR (j.generation_id = 0
                                       AND EXISTS (
                                           SELECT 1 FROM passages p2
                                           JOIN vector_entries ve2
                                             ON ve2.unit_kind = 'passage' AND ve2.unit_id = p2.id
                                           WHERE p2.file_id = f.id AND p2.chunking_id = g.chunking_id
                                             AND ve2.instance_id IN (
                                                 SELECT gc.instance_id
                                                 FROM generation_components gc
                                                 JOIN index_instances i ON i.id = gc.instance_id
                                                 WHERE gc.generation_id = ?1
                                                   AND i.kind = 'vector'
                                                   AND i.modality = 'text')))))
             FROM generations g CROSS JOIN files f
             WHERE g.id = ?1 AND g.chunking_id IS NOT NULL
               AND (?2 = 0 OR NOT EXISTS (
                   SELECT 1 FROM jobs j
                   WHERE j.root_id = f.root_id AND j.rel_path = f.rel_path
                     AND j.lane = 'semantic' AND j.generation_id = ?1 AND j.state = 'pending'))
               AND EXISTS (
                 SELECT 1 FROM passages pending
                 WHERE pending.file_id = f.id AND pending.chunking_id = g.chunking_id
                   AND NOT EXISTS (
                       SELECT 1 FROM vector_entries ve
                       WHERE ve.instance_id IN (
                               SELECT gc.instance_id
                               FROM generation_components gc
                               JOIN index_instances i ON i.id = gc.instance_id
                               WHERE gc.generation_id = ?1
                                 AND i.kind = 'vector' AND i.modality = 'text')
                         AND ve.unit_kind = 'passage' AND ve.unit_id = pending.id))
             ORDER BY f.root_id, f.rel_path",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![generation.0, exclude_pending], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? != 0,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, extension, semantic_done)| {
            !(*semantic_done && is_code_extension(extension))
        })
        .map(|(root_id, rel_path, _, _)| (root_id, rel_path))
        .collect())
}

/// Whether one persisted extension classifies as opt-in source code.
pub(crate) fn is_code_extension(extension: &str) -> bool {
    seeky_core::classify_extension(&extension.to_ascii_lowercase())
        .is_some_and(|(_, class)| class == seeky_core::FileClass::Code)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{
        HYDRATE_BUCKETS, chunk_contexts, hydrate_bucket, hydration_select, hydration_statements,
        stitch_document,
    };
    use proptest::prelude::*;
    use rusqlite::Connection;
    use seeky_core::PartialReason;

    /// The pre-optimization hydration query: two correlated `EXISTS`
    /// subqueries per passage row. It stays here as the reference the
    /// `LEFT JOIN` form must keep matching.
    fn correlated_reference(connection: &Connection, ids: &[i64]) -> Vec<(bool, Option<String>)> {
        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT
                CASE
                  WHEN EXISTS(SELECT 1 FROM ocr_files o
                              WHERE o.file_id = f.id AND o.outcome = 'ocred')
                    THEN NULL
                  WHEN COALESCE(fc.complete, 1) = 0 THEN COALESCE(fc.reason, 'hard_skip')
                  WHEN EXISTS(SELECT 1 FROM ocr_files o
                              WHERE o.file_id = f.id AND o.outcome = 'partial_ocred')
                    THEN 'ocr_page_budget'
                END
             FROM passages p
             JOIN files f ON f.id = p.file_id
             LEFT JOIN file_coverage fc ON fc.file_id = f.id
             WHERE p.id IN ({placeholders})"
        );
        let mut statement = connection.prepare(&sql).expect("reference statement");
        let parameters: Vec<&dyn rusqlite::ToSql> =
            ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
        let mut rows: Vec<(bool, Option<String>)> = statement
            .query_map(parameters.as_slice(), |row| {
                let reason: Option<String> = row.get(0)?;
                Ok((reason.is_some(), reason))
            })
            .expect("reference query")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("reference rows");
        rows.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        rows
    }

    #[test]
    fn instant_stage_queries_avoid_full_table_scans() {
        // SPEC-0007-R49/S2 hardening: the filename scan reaches ordinal-0
        // passages through the partial index instead of scanning every
        // passage. Checked against the SQL `filename_files` runs.
        let mut connection = Connection::open_in_memory().expect("in-memory sqlite");
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .expect("schema");
        let mut statement = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {}", super::FILENAME_SCAN_SQL))
            .expect("explain");
        let plan = statement
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan rows")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("plan")
            .join(" | ");
        // SQLite names tables by their alias (`SCAN p`), so check each step:
        // the passage scan must go through the partial index, and each file is
        // a primary-key lookup.
        for step in plan.split(" | ") {
            if step.starts_with("SCAN p") || step.starts_with("SCAN passages") {
                assert!(
                    step.contains("idx_passages_ordinal_zero"),
                    "filename scan must read passages through the ordinal-0 index, got: {plan}"
                );
            }
            assert!(
                !(step.starts_with("SCAN f") && !step.contains("INDEX")),
                "filename scan must not scan files without an index, got: {plan}"
            );
        }
        assert!(
            plan.contains("idx_passages_ordinal_zero"),
            "filename scan must use the ordinal-0 index, got: {plan}"
        );
    }

    /// An in-memory schema with a file per OCR/coverage case.
    ///
    /// File 1 has no `ocr_files` row and no coverage row (the `COALESCE`
    /// default); file 2 was fully OCRed; file 3 was extracted with a coverage
    /// reason; file 4 is partial with an OCR page budget; file 5 is fully OCRed
    /// *and* its extraction is incomplete, where OCR wins.
    fn hydration_fixture() -> Connection {
        let mut connection = Connection::open_in_memory().expect("in-memory sqlite");
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .expect("schema");
        connection
            .execute(
                "INSERT INTO roots(id, path, created_at, watch_enabled)
                 VALUES ('root-1', '/corpus', 0, 0)",
                [],
            )
            .expect("root");
        for file in 1..=5 {
            connection
                .execute(
                    "INSERT INTO files(
                       id, doc_id, root_id, rel_path, path, title, ext, size, modified,
                       modified_ns, status, indexed_at
                     ) VALUES (?1, ?2, 'root-1', ?3, ?4, ?5, 'pdf', 10, 0, 0, 'indexed', 0)",
                    rusqlite::params![
                        file,
                        format!("doc-{file}"),
                        format!("f{file}.pdf"),
                        format!("/corpus/f{file}.pdf"),
                        format!("f{file}")
                    ],
                )
                .expect("file");
            connection
                .execute(
                    "INSERT INTO passages(
                       id, file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset
                     ) VALUES (?1, ?1, 1, 0, ?2, 0, 5)",
                    rusqlite::params![
                        file,
                        crate::codec::compress_passage("alpha").expect("compress")
                    ],
                )
                .expect("passage");
        }
        let ocr = |file: i64, outcome: &str| {
            connection
                .execute(
                    "INSERT INTO ocr_files(
                       file_id, engine_id, engine_revision, preprocessing_version,
                       outcome, pages_total, pages_ocred, updated_at
                     ) VALUES (?1, 'fake-ocr', 'r1', 1, ?2, 3, 1, 0)",
                    rusqlite::params![file, outcome],
                )
                .expect("ocr row");
        };
        ocr(2, "ocred");
        ocr(4, "partial_ocred");
        ocr(5, "ocred");
        for (file, complete, reason) in [
            (3_i64, 0_i64, Some("page_budget")),
            (5, 0, Some("page_budget")),
        ] {
            connection
                .execute(
                    "INSERT INTO file_coverage(
                       file_id, complete, reason, updated_at
                     ) VALUES (?1, ?2, ?3, 0)",
                    rusqlite::params![file, complete, reason],
                )
                .expect("coverage");
        }
        connection
    }

    /// SPEC-0006-R55 (microbenchmark): the hydration statement count is bounded
    /// by the fixed bucket set and never grows with the row count.
    ///
    /// This is a count, not a timing: a row-count-dependent statement count is
    /// the defect R55 removes, so the invariant is asserted directly.
    #[test]
    fn chunk_contexts_batch_statement_count() {
        let statements = hydration_statements();
        assert_eq!(
            statements.len(),
            HYDRATE_BUCKETS.len(),
            "one cached statement per bucket, built once per process"
        );
        for (statement, bucket) in statements.iter().zip(HYDRATE_BUCKETS) {
            assert_eq!(
                statement.matches('?').count(),
                bucket,
                "a bucket statement has exactly its arity in placeholders"
            );
        }
        // Any id count needs exactly one of those statements, whatever it is.
        for ids in [
            0_usize, 1, 15, 16, 17, 63, 64, 65, 255, 256, 257, 5_000, 100_000,
        ] {
            let bucket = hydrate_bucket(ids);
            assert!(
                HYDRATE_BUCKETS.contains(&bucket),
                "{ids} ids must map onto a fixed bucket, got {bucket}"
            );
            assert_eq!(
                HYDRATE_BUCKETS
                    .iter()
                    .filter(|size| **size == bucket)
                    .count(),
                1,
                "exactly one statement serves {ids} ids"
            );
        }
        // The largest bucket is the ceiling: a bigger request pages through it.
        assert_eq!(
            hydrate_bucket(usize::MAX),
            HYDRATE_BUCKETS[HYDRATE_BUCKETS.len() - 1]
        );
    }

    /// SPEC-0002-R31 hydration: the `LEFT JOIN` form reports exactly the
    /// partial status of the correlated-`EXISTS` query, for files with no OCR
    /// row, a full OCR pass, a coverage reason, and a partial OCR pass.
    #[test]
    fn chunk_contexts_matches_ocr_partial_status_without_correlated_subqueries() {
        let connection = hydration_fixture();
        let ids = [1_i64, 2, 3, 4, 5];
        let contexts = chunk_contexts(&connection, &ids).expect("hydration");
        assert_eq!(
            contexts.len(),
            ids.len(),
            "every requested passage is hydrated"
        );
        let actual: Vec<(bool, Option<String>)> = contexts
            .iter()
            .map(|context| {
                (
                    context.partial,
                    context
                        .partial_reason
                        .map(|reason| reason.label().to_string()),
                )
            })
            .collect();
        assert_eq!(
            actual,
            vec![
                // no OCR row, no coverage row: complete.
                (false, None),
                // fully OCRed: complete.
                (false, None),
                // extraction coverage reason.
                (true, Some("page_budget".to_string())),
                // OCR page budget.
                (true, Some(PartialReason::OcrPageBudget.label().to_string())),
                // fully OCRed wins over the incomplete extraction.
                (false, None),
            ]
        );
        // The pre-optimization shape agrees once both lists are sorted.
        let mut reference = correlated_reference(&connection, &ids);
        let mut expected = actual;
        reference.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        expected.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        assert_eq!(reference, expected);

        // The statement itself no longer carries a correlated `EXISTS`.
        let sql = hydration_select(16);
        assert!(
            sql.contains("LEFT JOIN ocr_files"),
            "the OCR state is a join: {sql}"
        );
        assert!(
            !sql.contains("EXISTS(SELECT 1 FROM ocr_files"),
            "no correlated OCR subquery remains: {sql}"
        );
    }

    /// Hydration keeps the caller's order, hydrates a short request from a
    /// fixed-arity statement, and hydrates nothing from no ids.
    #[test]
    fn chunk_contexts_preserves_order_across_buckets() {
        let connection = hydration_fixture();
        let ids: Vec<i64> = vec![5, 2, 4, 1, 3];
        let contexts = chunk_contexts(&connection, &ids).expect("hydration");
        assert_eq!(
            contexts
                .iter()
                .map(|context| context.chunk_id)
                .collect::<Vec<_>>(),
            ids
        );
        let single = chunk_contexts(&connection, &[5]).expect("hydration");
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].chunk_id, 5);
        assert!(
            chunk_contexts(&connection, &[])
                .expect("hydration")
                .is_empty()
        );
    }

    #[test]
    fn document_preview_reconstructs_overlapping_passages_without_file_contents() {
        let rows = vec![
            ("abcdefghij".to_string(), 0, 10, true),
            ("fghijklmno".to_string(), 5, 15, true),
            ("klmnopqrst".to_string(), 10, 20, true),
        ];
        assert_eq!(stitch_document(&rows), "abcdefghijklmnopqrst");
    }

    proptest! {
        #[test]
        fn overlapping_windows_reconstruct_the_source(
            base in proptest::collection::vec(
                proptest::char::range('a', 'z'),
                20..200,
            ),
            width in 8usize..40,
            step in 1usize..40,
        ) {
            let step = step.min(width);
            let source: String = base.into_iter().collect();
            let characters: Vec<char> = source.chars().collect();
            let mut rows = Vec::new();
            let mut start = 0usize;
            while start < characters.len() {
                let end = (start + width).min(characters.len());
                rows.push((
                    characters[start..end].iter().collect::<String>(),
                    start as i64,
                    end as i64,
                    true,
                ));
                if end == characters.len() {
                    break;
                }
                start += step;
            }
            prop_assert_eq!(stitch_document(&rows), source);
        }
    }

    /// Microbenchmark (SPEC-0006-R45, S1): the Rust-folded filename scan against
    /// the as-built `instr(lower(...))` SQL over 100k synthetic files.
    ///
    /// ```text
    /// cargo test -p seeky-store --release --lib -- --ignored filename_fold_scan_latency --nocapture
    /// ```
    #[test]
    #[ignore = "microbenchmark; run explicitly with --ignored --release"]
    #[allow(clippy::print_stdout)]
    fn filename_fold_scan_latency() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE files (id INTEGER PRIMARY KEY, title TEXT NOT NULL,
                                     path TEXT NOT NULL, modified INTEGER NOT NULL);
                 CREATE TABLE passages (id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
                                        ordinal INTEGER NOT NULL);",
            )
            .unwrap();
        let words = [
            "Relatório",
            "PRESTAÇÃO",
            "contas",
            "Acordo",
            "Fornecimento",
            "manutenção",
            "predial",
            "cópia",
            "idêntica",
            "invoice",
            "budget",
            "annual",
            "Contrato",
            "notas",
            "reunião",
            "Edital",
            "licitação",
            "projeto",
            "final",
            "draft",
        ];
        let extensions = ["pdf", "docx", "txt", "xlsx", "md"];
        let files = 100_000_i64;
        {
            let transaction = connection.unchecked_transaction().unwrap();
            let mut file = transaction
                .prepare("INSERT INTO files VALUES (?1, ?2, ?3, ?4)")
                .unwrap();
            let mut passage = transaction
                .prepare("INSERT INTO passages VALUES (?1, ?1, 0)")
                .unwrap();
            for id in 0..files {
                let index = usize::try_from(id).unwrap();
                let title = format!(
                    "{} {} {} {}",
                    words[index % words.len()],
                    words[(index / 7) % words.len()],
                    words[(index / 49) % words.len()],
                    id
                );
                let path = format!(
                    "C:/Users/someone/Documents/{}/{}/{title}.{}",
                    words[(index / 3) % words.len()],
                    index % 97,
                    extensions[index % extensions.len()]
                );
                file.execute(rusqlite::params![id, title, path, id % 5_000])
                    .unwrap();
                passage.execute(rusqlite::params![id]).unwrap();
            }
            drop(file);
            drop(passage);
            transaction.commit().unwrap();
        }
        let queries = [
            "relatório anual",
            "prestação de contas",
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "invoice 4711",
            "zzqx nonexistent",
            "contrato final",
        ];
        let as_built = |query: &str| -> Vec<i64> {
            let terms = super::filename_terms(query);
            let mut sql = String::from(
                "SELECT f.id FROM passages p JOIN files f ON f.id = p.file_id
                 WHERE p.ordinal = 0 AND (",
            );
            let mut values = Vec::new();
            for (index, term) in terms.iter().enumerate() {
                if index > 0 {
                    sql.push_str(" OR ");
                }
                sql.push_str("instr(lower(f.title), ?) > 0 OR instr(lower(f.path), ?) > 0");
                values.push(term.clone());
                values.push(term.clone());
            }
            sql.push_str(") ORDER BY f.modified DESC, f.title, p.id LIMIT 40");
            let mut statement = connection.prepare(&sql).unwrap();
            statement
                .query_map(rusqlite::params_from_iter(values.iter()), |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<i64>>>()
                .unwrap()
        };
        let percentile = |samples: &mut Vec<f64>, q: f64| -> f64 {
            samples.sort_by(f64::total_cmp);
            let rank = ((samples.len() as f64 - 1.0) * q).round() as usize;
            samples[rank]
        };
        for (label, folded) in [("as-built instr(lower())", false), ("rust fold", true)] {
            let mut samples = Vec::new();
            for _ in 0..10 {
                for query in queries {
                    let started = std::time::Instant::now();
                    let hits = if folded {
                        super::filename_files(&connection, query, 40, None).unwrap()
                    } else {
                        as_built(query)
                    };
                    samples.push(started.elapsed().as_secs_f64() * 1_000.0);
                    std::hint::black_box(hits);
                }
            }
            let p50 = percentile(&mut samples, 0.50);
            let p95 = percentile(&mut samples, 0.95);
            println!("{label}: {files} files, p50 {p50:.2} ms, p95 {p95:.2} ms");
        }
    }

    fn seed_scored_db(rows: &[(i64, &str, &str, &str, &str, i64)]) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE files (
                     id INTEGER PRIMARY KEY,
                     title TEXT NOT NULL,
                     rel_path TEXT NOT NULL,
                     path TEXT NOT NULL,
                     ext TEXT NOT NULL,
                     modified INTEGER NOT NULL
                 );
                 CREATE TABLE passages (
                     id INTEGER PRIMARY KEY,
                     file_id INTEGER NOT NULL,
                     ordinal INTEGER NOT NULL
                 );",
            )
            .unwrap();
        for &(id, title, rel_path, path, ext, modified) in rows {
            connection
                .execute(
                    "INSERT INTO files (id, title, rel_path, path, ext, modified)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![id, title, rel_path, path, ext, modified],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO passages (id, file_id, ordinal) VALUES (?1, ?1, 0)",
                    rusqlite::params![id],
                )
                .unwrap();
        }
        connection
    }

    #[test]
    fn filename_scorer_ranks_higher_term_coverage_above_newer_partial_match() {
        // SPEC-0006-R57: higher IDF-weighted term coverage beats recency.
        let conn = seed_scored_db(&[
            (
                1,
                "relatorio manutencao predial",
                "contratos/relatorio manutencao predial.pdf",
                "C:/Users/alice/Documents/contratos/relatorio manutencao predial.pdf",
                "pdf",
                100,
            ),
            (
                2,
                "relatorio",
                "outros/relatorio.pdf",
                "C:/Users/alice/Documents/outros/relatorio.pdf",
                "pdf",
                900,
            ),
            (
                3,
                "notas diversas",
                "relatorio/manutencao/notas diversas.txt",
                "C:/Users/alice/Documents/relatorio/manutencao/notas diversas.txt",
                "txt",
                950,
            ),
        ]);
        let hits =
            super::filename_files_scored(&conn, "relatorio manutencao predial", 10, None).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(
            hits[0].0, 1,
            "full title match must outrank newer partial match"
        );
        for &(_, score) in &hits {
            assert!(score.is_finite() && score > 0.0 && score <= 1.0);
        }
        assert!(hits[0].1 > hits[1].1);
    }

    #[test]
    fn filename_scorer_numeric_terms_match_whole_tokens_only() {
        // SPEC-0006-R57: numeric term `31` must not match `131`, `231`, or `310`.
        let conn = seed_scored_db(&[
            (1, "copia 31", "copia 31.pdf", "/r/copia 31.pdf", "pdf", 100),
            (
                2,
                "copia 131",
                "copia 131.pdf",
                "/r/copia 131.pdf",
                "pdf",
                200,
            ),
            (
                3,
                "copia 231",
                "copia 231.pdf",
                "/r/copia 231.pdf",
                "pdf",
                300,
            ),
            (
                4,
                "copia 310",
                "copia 310.pdf",
                "/r/copia 310.pdf",
                "pdf",
                400,
            ),
        ]);
        let hits = super::filename_files_scored(&conn, "31", 10, None).unwrap();
        let ids: Vec<i64> = hits.into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn filename_scorer_keeps_single_digit_terms_as_whole_tokens() {
        // SPEC-0006-R57 (v0.16, ADR-0086): a one-character numeric query term
        // is kept and matches only an equal whole token, so `helper 2` ranks
        // above newer numbered siblings instead of tying with them.
        let conn = seed_scored_db(&[
            (
                1,
                "Extraction pipeline helper 2",
                "go/Extraction pipeline helper 2.go",
                "/r/go/1.go",
                "go",
                100,
            ),
            (
                2,
                "Extraction pipeline helper 7",
                "go/Extraction pipeline helper 7.go",
                "/r/go/2.go",
                "go",
                700,
            ),
            (
                3,
                "Extraction pipeline helper 12",
                "go/Extraction pipeline helper 12.go",
                "/r/go/3.go",
                "go",
                900,
            ),
            (
                4,
                "Extraction pipeline helper 20",
                "go/Extraction pipeline helper 20.go",
                "/r/go/4.go",
                "go",
                800,
            ),
        ]);
        let hits = super::filename_files_scored(
            &conn,
            "go package main func extraction_pipeline_helper_2_002Sum",
            10,
            None,
        )
        .unwrap();
        assert_eq!(hits.first().map(|(id, _)| *id), Some(1));
        assert!(hits[0].1 > hits[1].1, "the digit must break the tie");

        // The digit alone matches only the equal whole token: not `12`, not `20`.
        let digit_only = super::filename_files_scored(&conn, "2", 10, None).unwrap();
        let ids: Vec<i64> = digit_only.into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn filename_scorer_still_drops_single_letter_terms() {
        // SPEC-0006-R57 (v0.16, ADR-0086): one-character non-digit terms stay
        // dropped, so pt function words add no term and match nothing.
        let conn = seed_scored_db(&[
            (1, "a e o", "a e o.txt", "/r/1.txt", "txt", 100),
            (2, "relatorio", "relatorio.txt", "/r/2.txt", "txt", 200),
        ]);
        for query in ["a", "e", "o", "a e o"] {
            assert!(
                super::filename_files_scored(&conn, query, 10, None)
                    .unwrap()
                    .is_empty(),
                "{query:?} must add no term"
            );
        }
        let hits = super::filename_files_scored(&conn, "o relatorio", 10, None).unwrap();
        let ids: Vec<i64> = hits.into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, vec![2]);
    }

    #[test]
    fn filename_scorer_ignores_root_and_user_path_components() {
        // SPEC-0006-R57: absolute path components outside `rel_path` never match.
        let conn = seed_scored_db(&[(
            1,
            "quarterly budget",
            "finance/2026/quarterly budget.xlsx",
            "C:/Users/alice/Documents/SecretRoot/finance/2026/quarterly budget.xlsx",
            "xlsx",
            500,
        )]);
        for forbidden in ["users", "alice", "documents", "secretroot"] {
            let hits = super::filename_files_scored(&conn, forbidden, 10, None).unwrap();
            assert!(
                hits.is_empty(),
                "root/user component {forbidden:?} must not match"
            );
        }
        let dir_hits = super::filename_files_scored(&conn, "finance", 10, None).unwrap();
        assert_eq!(dir_hits.len(), 1);
        assert_eq!(dir_hits[0].0, 1);
    }

    #[test]
    fn filename_scorer_folds_latin_diacritics_and_handles_punctuation() {
        // SPEC-0006-R57: R45 fold, punctuation (`—`, `()`), stem & extension bonuses.
        let conn = seed_scored_db(&[
            (
                1,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
                "/r/contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
                "pdf",
                100,
            ),
            (
                2,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).docx",
                "/r/contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).docx",
                "docx",
                900,
            ),
            (
                3,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 131)",
                "contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 131).pdf",
                "/r/contratos/Acordo de Fornecimento — manutenção predial (cópia idêntica 131).pdf",
                "pdf",
                950,
            ),
        ]);
        for query in [
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "ACORDO DE FORNECIMENTO MANUTENCAO PREDIAL COPIA IDENTICA 31.PDF",
        ] {
            let hits = super::filename_files_scored(&conn, query, 10, None).unwrap();
            assert_eq!(hits.len(), 3, "query {query:?}");
            assert_eq!(
                hits[0].0, 1,
                "exact stem + .pdf must rank first for {query:?}"
            );
            assert_eq!(
                hits[1].0, 2,
                "exact stem + wrong ext ranks second for {query:?}"
            );
            assert_eq!(hits[2].0, 3, "131 missing 31 ranks third for {query:?}");
        }
    }

    #[test]
    fn filename_scorer_preserves_as_built_tiebreak_for_equal_scores() {
        // SPEC-0006-R57: equal scores break by `modified DESC, title ASC, p.id ASC`.
        let conn = seed_scored_db(&[
            (1, "report beta", "report beta.txt", "/r/1.txt", "txt", 100),
            (
                2,
                "report gamma",
                "report gamma.txt",
                "/r/2.txt",
                "txt",
                200,
            ),
            (
                3,
                "report alpha",
                "report alpha.txt",
                "/r/3.txt",
                "txt",
                200,
            ),
            (
                4,
                "report alpha",
                "report alpha.txt",
                "/r/4.txt",
                "txt",
                200,
            ),
        ]);
        let hits = super::filename_files_scored(&conn, "report", 10, None).unwrap();
        let ids: Vec<i64> = hits.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, vec![3, 4, 2, 1]);
        for pair in hits.windows(2) {
            assert_eq!(pair[0].1, pair[1].1);
        }
    }

    #[test]
    fn filename_scorer_keeps_non_latin_names_unfolded() {
        // SPEC-0006-R57 / P5: non-Latin scripts keep their characters unfolded
        // (no Latin diacritic stripping or corruption).
        let conn = seed_scored_db(&[
            (
                1,
                "契約書 2026",
                "docs/契約書 2026.pdf",
                "/r/1.pdf",
                "pdf",
                100,
            ),
            (
                2,
                "документ отчёт",
                "docs/документ отчёт.txt",
                "/r/2.txt",
                "txt",
                200,
            ),
            (
                3,
                "αριθμός αναφορά",
                "docs/αριθμός αναφορά.pdf",
                "/r/3.pdf",
                "pdf",
                300,
            ),
            (
                4,
                "تقرير سنوي",
                "docs/تقرير سنوي.pdf",
                "/r/4.pdf",
                "pdf",
                400,
            ),
        ]);
        assert_eq!(
            super::filename_files_scored(&conn, "契約書", 10, None).unwrap()[0].0,
            1
        );
        assert_eq!(
            super::filename_files_scored(&conn, "ДОКУМЕНТ", 10, None).unwrap()[0].0,
            2
        );
        // Greek tonos stays unfolded: `αριθμός` matches `αριθμός` and does not
        // spuriously fold to `αριθμος`.
        assert_eq!(
            super::filename_files_scored(&conn, "αριθμός", 10, None).unwrap()[0].0,
            3
        );
        assert!(
            super::filename_files_scored(&conn, "αριθμος", 10, None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            super::filename_files_scored(&conn, "تقرير", 10, None).unwrap()[0].0,
            4
        );
    }

    proptest! {
        #[test]
        fn filename_scorer_monotonic_in_matched_idf_mass(
            idfs in proptest::collection::vec(1.0_f64..20.0_f64, 2..=12),
            base_mask_raw in 1_u64..4096_u64,
            extra_bit in 0_usize..12_usize,
            dir_mask_raw in 0_u64..4096_u64,
            exact_stem in proptest::bool::ANY,
            ext_match in proptest::bool::ANY,
            has_query_ext in proptest::bool::ANY,
        ) {
            // SPEC-0006-R57: adding matched IDF mass never lowers the score,
            // and every emitted score is finite and in (0, 1].
            let k = idfs.len();
            let valid_bits = (1_u64 << k) - 1;
            let mask_a = (base_mask_raw & valid_bits).max(1);
            let add_bit = 1_u64 << (extra_bit % k);
            let mask_b = mask_a | add_bit;
            let dir_mask = dir_mask_raw & valid_bits;
            let total_idf: f64 = idfs.iter().sum();

            let score_a = super::compute_scored_filename_score(
                mask_a,
                dir_mask,
                exact_stem,
                ext_match && has_query_ext,
                &idfs,
                total_idf,
                has_query_ext,
            );
            let score_b = super::compute_scored_filename_score(
                mask_b,
                dir_mask,
                exact_stem,
                ext_match && has_query_ext,
                &idfs,
                total_idf,
                has_query_ext,
            );

            prop_assert!(score_a.is_finite() && score_a > 0.0 && score_a <= 1.0);
            prop_assert!(score_b.is_finite() && score_b > 0.0 && score_b <= 1.0);
            prop_assert!(score_b >= score_a);
            if mask_b != mask_a {
                prop_assert!(score_b > score_a);
            }
        }
    }

    #[test]
    fn filename_scorer_handles_hostile_and_empty_queries_without_panic() {
        // SPEC-0006-R57: empty, punctuation-only, single-char, combining-mark,
        // NUL-bearing, and oversized queries never panic and return finite scores.
        let conn = seed_scored_db(&[
            (
                1,
                "report 2026",
                "docs/report 2026.pdf",
                "/r/1.pdf",
                "pdf",
                100,
            ),
            (2, "a", "a.pdf", "/r/2.pdf", "pdf", 200),
        ]);
        let huge = (0..300)
            .map(|i| format!("term{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let hostile = [
            "",
            "   \t\n  ",
            "—()[]{}.,;:/\\|!@#$%^&*+=?",
            "a b c 1 2 3",
            ".pdf",
            "..",
            "...",
            "\0\0\0",
            "\u{0301}\u{0302}\u{0308}",
            "🔥📄🚀",
            "a.pdf",
            "report\0 2026.pdf",
            huge.as_str(),
        ];
        for query in hostile {
            let hits = super::filename_files_scored(&conn, query, 40, None).unwrap();
            for &(_, score) in &hits {
                assert!(score.is_finite() && score > 0.0 && score <= 1.0);
            }
        }
        assert!(
            super::filename_files_scored(&conn, "report", 0, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn folded_filename_table_matches_direct_sql_scan() {
        // ADR-0083 Decision 5: the in-memory folded filename table must return
        // identical file IDs, order, and scores as the direct SQLite scan.
        let conn = seed_scored_db(&[
            (
                1,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/2025/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
                "/Users/alice/Documents/contratos/2025/file1.pdf",
                "pdf",
                100,
            ),
            (
                2,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 31)",
                "contratos/2025/Acordo de Fornecimento — manutenção predial (cópia idêntica 31).docx",
                "/Users/alice/Documents/contratos/2025/file2.docx",
                "docx",
                900,
            ),
            (
                3,
                "Acordo de Fornecimento — manutenção predial (cópia idêntica 131)",
                "arquivo/Acordo de Fornecimento — manutenção predial (cópia idêntica 131).pdf",
                "/Users/alice/Documents/arquivo/file3.pdf",
                "pdf",
                950,
            ),
            (
                4,
                "契約書 2026",
                "legal/契約書 2026.pdf",
                "/Users/alice/Documents/legal/file4.pdf",
                "pdf",
                200,
            ),
            (
                5,
                "report alpha",
                "finance/report alpha.txt",
                "/Users/alice/Documents/finance/file5.txt",
                "txt",
                300,
            ),
            (
                6,
                "report beta",
                "finance/report beta.txt",
                "/Users/alice/Documents/finance/file6.txt",
                "txt",
                300,
            ),
        ]);
        let table = super::FoldedFilenameTable::load(&conn, 42).unwrap();
        let subset = seeky_core::FileSet::new(vec![
            seeky_core::FileId(1),
            seeky_core::FileId(3),
            seeky_core::FileId(5),
        ]);
        for query in [
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "ACORDO MANUTENCAO 31",
            "Acordo de Fornecimento em pdf",
            "contratos",
            "report",
            "契約書",
            "users alice",
            "report 3 alpha",
            "",
        ] {
            let direct = super::filename_files_scored(&conn, query, 40, None).unwrap();
            let cached = table.search(query, 40, None);
            assert_eq!(cached, direct, "unfiltered mismatch for {query:?}");

            let direct_sub = super::filename_files_scored(&conn, query, 40, Some(&subset)).unwrap();
            let cached_sub = table.search(query, 40, Some(&subset));
            assert_eq!(cached_sub, direct_sub, "filtered mismatch for {query:?}");
        }
    }

    type PassageSeed<'a> = (&'a str, i64, i64, &'a str, Option<&'a [u8]>);

    fn setup_preview_context_db(passages: &[PassageSeed<'_>]) -> (Connection, Vec<i64>) {
        let mut conn = Connection::open_in_memory().expect("in-memory sqlite");
        crate::schema::create_latest_schema(&mut conn, &crate::BackendDefaults::default())
            .expect("apply schema");
        conn.execute(
            "INSERT INTO roots (id, path, created_at, watch_enabled)
             VALUES ('r1', 'C:/docs', 1700000000, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files (id, doc_id, root_id, rel_path, path, title, ext, size, modified, indexed_at)
             VALUES (1, 'doc-1', 'r1', 'report.pdf', 'C:/docs/report.pdf', 'Report', 'pdf', 1024, 1700000000, 1700000000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO chunkings (id, chunking_key, recipe)
             VALUES (1, 'default', '{}')",
            [],
        )
        .unwrap();
        let chunking_id: i64 = conn
            .query_row(
                "SELECT chunking_id FROM generations
                 WHERE channel_id = 'text' AND state = 'active' AND chunking_id IS NOT NULL
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap_or(1);
        let mut ids = Vec::with_capacity(passages.len());
        for (ordinal, (text, start, end, source, raw_override)) in passages.iter().enumerate() {
            let compressed = match raw_override {
                Some(raw) => raw.to_vec(),
                None => crate::codec::compress_passage(text).expect("compress passage"),
            };
            conn.execute(
                "INSERT INTO passages (file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset, source)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![chunking_id, ordinal as i64, compressed, start, end, source],
            )
            .unwrap();
            ids.push(conn.last_insert_rowid());
        }
        (conn, ids)
    }

    // SPEC-0002-R63
    #[test]
    fn preview_text_context_aligns_passage_offsets_in_multi_chunk_documents() {
        // Chunk 0: "alpha beta gamma " (0..17)
        // Chunk 1: "gamma delta needle omega " (11..36, overlap "gamma ")
        // Chunk 2: "omega tail end" (30..44, overlap "omega ")
        let chunk0 = "alpha beta gamma ";
        let chunk1 = "gamma delta needle omega ";
        let chunk2 = "omega tail end";
        let (conn, ids) = setup_preview_context_db(&[
            (chunk0, 0, 17, "extracted", None),
            (chunk1, 11, 36, "extracted", None),
            (chunk2, 30, 44, "extracted", None),
        ]);
        let needle_start = chunk1.find("needle").unwrap();
        let needle_end = needle_start + "needle".len();
        let window = super::preview_text_context(
            &conn,
            "doc-1",
            Some(ids[1]),
            Some(needle_start),
            Some(needle_end),
            8_192,
        )
        .unwrap()
        .expect("context window");

        assert!(window.aligned);
        assert_eq!(window.snippet, "needle");
        assert_eq!(window.before, "alpha beta gamma delta ");
        assert_eq!(window.after, " omega tail end");
        assert!(!window.leading_truncated);
        assert!(!window.trailing_truncated);

        // Also test when the snippet itself sits inside the overlapped prefix of chunk 1.
        let overlap_start = chunk1.find("gamma").unwrap();
        let overlap_end = overlap_start + "gamma".len();
        let overlap_win = super::preview_text_context(
            &conn,
            "doc-1",
            Some(ids[1]),
            Some(overlap_start),
            Some(overlap_end),
            8_192,
        )
        .unwrap()
        .expect("overlap context");
        assert!(overlap_win.aligned);
        assert_eq!(overlap_win.snippet, "gamma");
        assert_eq!(overlap_win.before, "alpha beta ");
        assert_eq!(overlap_win.after, " delta needle omega tail end");
    }

    // SPEC-0002-R63
    #[test]
    fn preview_text_context_reads_only_neighbor_passages() {
        let corrupt = b"not-valid-zstd-payload";
        let (conn, ids) = setup_preview_context_db(&[
            ("p0", 0, 2, "extracted", Some(corrupt)),
            ("p1", 2, 4, "extracted", Some(corrupt)),
            ("p2", 4, 6, "extracted", Some(corrupt)),
            ("neighbor prev ", 6, 20, "extracted", None),
            ("winning target text", 20, 39, "extracted", None),
            (" neighbor next", 39, 53, "extracted", None),
            ("p6", 53, 55, "extracted", Some(corrupt)),
            ("p7", 55, 57, "extracted", Some(corrupt)),
        ]);
        // Full document reconstruction must fail on the corrupt distant passages.
        assert!(super::get_document(&conn, "doc-1").is_err());

        // Projecting around ordinal 4 reads only ordinals 3..=5 and succeeds.
        let start = "winning target text".find("target").unwrap();
        let end = start + "target".len();
        let window = super::preview_text_context(
            &conn,
            "doc-1",
            Some(ids[4]),
            Some(start),
            Some(end),
            8_192,
        )
        .unwrap()
        .expect("neighbor context");
        assert!(window.aligned);
        assert_eq!(window.snippet, "target");
        assert!(window.leading_truncated, "passages exist before ordinal 3");
        assert!(window.trailing_truncated, "passages exist after ordinal 5");
        assert_eq!(window.before, "neighbor prev winning ");
        assert_eq!(window.after, " text neighbor next");
    }

    // SPEC-0002-R63
    #[test]
    fn preview_text_context_handles_ocr_accents_and_astral_characters() {
        let prefix = "😀".repeat(80); // 320 UTF-8 bytes of 4-byte astral chars
        let ocr_prev = format!("{prefix} ação prévia");
        let ocr_win = "Relatório de manutenção 😀 crítico";
        let ocr_next = format!("continuação {}", "🎉".repeat(80));
        let (conn, ids) = setup_preview_context_db(&[
            (&ocr_prev, 0, 0, "ocr", None),
            (ocr_win, 0, 0, "ocr", None),
            (&ocr_next, 0, 0, "ocr", None),
        ]);
        let start = ocr_win.find("manutenção").unwrap();
        let end = start + "manutenção".len();
        let window =
            super::preview_text_context(&conn, "doc-1", Some(ids[1]), Some(start), Some(end), 256)
                .unwrap()
                .expect("bounded astral window");

        assert!(window.aligned);
        assert_eq!(window.snippet, "manutenção");
        assert!(window.leading_truncated);
        assert!(window.trailing_truncated);
        assert!(
            window.before.len() + window.snippet.len() + window.after.len() <= 256,
            "total bytes must stay within max_bytes"
        );
        assert!(window.before.ends_with("Relatório de "));
        assert!(window.after.starts_with(" 😀 crítico"));
    }

    // SPEC-0002-R63
    #[test]
    fn preview_text_context_falls_back_when_chunk_or_offsets_are_invalid() {
        let (conn, ids) = setup_preview_context_db(&[
            ("first passage opening", 0, 21, "extracted", None),
            (" second passage body", 21, 41, "extracted", None),
            (
                " third passage never read",
                41,
                66,
                "extracted",
                Some(b"corrupt"),
            ),
        ]);

        // Missing chunk_id -> opening 1-2 passages, aligned: false.
        let missing = super::preview_text_context(&conn, "doc-1", None, None, None, 8_192)
            .unwrap()
            .expect("fallback");
        assert!(!missing.aligned);
        assert_eq!(missing.before, "");
        assert_eq!(missing.snippet, "");
        assert_eq!(missing.after, "first passage opening second passage body");
        assert!(missing.trailing_truncated);

        // Stale/wrong chunk_id -> fallback.
        let stale =
            super::preview_text_context(&conn, "doc-1", Some(999_999), Some(0), Some(3), 8_192)
                .unwrap()
                .expect("stale fallback");
        assert!(!stale.aligned);
        assert_eq!(stale.snippet, "");

        // Out-of-range offsets -> fallback.
        let oob =
            super::preview_text_context(&conn, "doc-1", Some(ids[0]), Some(0), Some(999), 8_192)
                .unwrap()
                .expect("oob fallback");
        assert!(!oob.aligned);
        assert_eq!(oob.snippet, "");

        // Non-char-boundary offsets (inside 'ç' in a multi-byte passage) -> fallback.
        let (conn2, ids2) = setup_preview_context_db(&[("ação", 0, 4, "extracted", None)]);
        let mid_char =
            super::preview_text_context(&conn2, "doc-1", Some(ids2[0]), Some(2), Some(4), 8_192)
                .unwrap()
                .expect("boundary fallback");
        assert!(!mid_char.aligned);
        assert_eq!(mid_char.snippet, "");

        // Unknown doc_id -> None.
        assert!(
            super::preview_text_context(&conn, "missing-doc", None, None, None, 8_192)
                .unwrap()
                .is_none()
        );
    }
}
