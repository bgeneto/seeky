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
use crate::names::{CopyMember, NameTable};
use crate::root_removal::NOT_REMOVED;
use crate::{Result, StoreError};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    COPIES_NAMED, CopyGroup, Coverage, DocumentDigest, EntityKind, FileId, FileSet, IndexError,
    IndexKind, JobErrorKind, Locator, Modality, PartialReason, PassageDigest, PassageId,
    ResolvedFilter, Root, StoreComponent, UnitRef, VectorSpace, path_quality_cmp,
};
use std::collections::{HashMap, HashSet};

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

/// The path of a root that files may be written for.
pub(crate) fn root_path(conn: &Connection, id: &str) -> Result<String> {
    find_root_path(conn, id)?.ok_or(StoreError::NotFound(EntityKind::Root))
}

pub(crate) fn find_root_path(conn: &Connection, id: &str) -> Result<Option<String>> {
    conn.prepare_cached(&format!(
        "SELECT r.path FROM roots r WHERE r.id = ?1 AND {NOT_REMOVED}"
    ))
    .and_then(|mut statement| {
        statement
            .query_row(params![id], |row| row.get(0))
            .optional()
    })
    .map_err(sqlite_to_store_error)
}

pub(crate) fn get_root(conn: &Connection, id: &str) -> Result<Option<Root>> {
    conn.query_row(
        &format!("{ROOT_SELECT} WHERE r.id = ?1 AND {NOT_REMOVED}"),
        params![id],
        root_from_row,
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn get_root_by_path(conn: &Connection, path: &str) -> Result<Option<Root>> {
    conn.query_row(
        &format!("{ROOT_SELECT} WHERE r.path = ?1 AND {NOT_REMOVED}"),
        params![path],
        root_from_row,
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn list_roots(conn: &Connection) -> Result<Vec<Root>> {
    let mut statement = conn
        .prepare(&format!(
            "{ROOT_SELECT} WHERE {NOT_REMOVED} ORDER BY r.path"
        ))
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], root_from_row)
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Register `path`; returns its id, also when it was registered before.
pub(crate) fn insert_root(conn: &Connection, path: &str) -> Result<String> {
    let id = crate::hash_key(path.as_bytes());
    conn.execute(
        "INSERT INTO roots(id, path, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(path) DO NOTHING",
        params![id, path, now_secs()],
    )
    .map_err(sqlite_to_store_error)?;
    conn.query_row(
        "SELECT id FROM roots WHERE path = ?1",
        params![path],
        |row| row.get(0),
    )
    .map_err(sqlite_to_store_error)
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

pub(crate) fn file_rel_paths(conn: &Connection, root_id: &str) -> Result<Vec<String>> {
    conn.prepare("SELECT rel_path FROM files WHERE root_id = ?1 ORDER BY rel_path")
        .and_then(|mut statement| {
            statement
                .query_map([root_id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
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
    common: Option<&crate::high_df::CommonTerms>,
) -> Result<Vec<(i64, f64)>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    if files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    let pruned = common.map(|terms| crate::bm25::prune_high_df_or_query(query, terms));
    let query = pruned.as_ref().map_or(query, |pruned| pruned.text.as_ref());
    if let Some(pruned) = &pruned
        && matches!(pruned.text, std::borrow::Cow::Owned(_))
    {
        tracing::debug!(
            target: "seeky::store",
            pruned_terms = pruned.pruned_terms,
            whole_word_terms = pruned.whole_word_terms,
            "common terms rewritten in a lexical query"
        );
    }
    let table = lexical_table_name(instance_id);
    if files.is_none() {
        return best_rows_first(conn, &table, query, limit);
    }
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

/// The best `limit` rows of an unfiltered query.
///
/// FTS5 sorts its own rows first, so `passages` is read for the best ones and
/// not for every match. The order is the one of the joined query: the score,
/// then the passage id.
fn best_rows_first(
    conn: &Connection,
    table: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<(i64, f64)>> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT p.id, best.score
             FROM (SELECT rowid AS id, bm25({table}) AS score
                   FROM {table} WHERE {table} MATCH ?1
                   ORDER BY score, rowid LIMIT ?2) AS best
             JOIN passages p ON p.id = best.id
             ORDER BY best.score, p.id"
        ))
        .map_err(sqlite_to_store_error)?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = statement
        .query_map(params![query, limit], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Resolve the exact set of documents satisfying a strict Boolean/phrase
/// predicate at document scope (ADR-0055, SPEC-0010-R61). A file has a word or
/// a phrase when its text or a name of it has it (R75).
pub(crate) fn boolean_matching_files(
    conn: &Connection,
    instance_id: i64,
    names: &NameTable,
    expr: &seeky_core::BooleanExpr,
    scope: Option<&FileSet>,
) -> Result<FileSet> {
    let mut search = ExactSearch {
        conn,
        table: lexical_table_name(instance_id),
        names,
        named: std::collections::HashMap::new(),
    };
    search.eval(expr, scope)
}

/// One evaluation of a predicate.
struct ExactSearch<'a> {
    conn: &'a Connection,
    /// The full-text table.
    table: String,
    names: &'a NameTable,
    /// The files that have a word or a phrase in a name, so that one which
    /// stands twice in the query is looked up once.
    named: std::collections::HashMap<&'a [String], FileSet>,
}

impl<'a> ExactSearch<'a> {
    /// The files with the words in their text or in a name.
    fn with_words(&mut self, words: &'a [String], scope: Option<&FileSet>) -> Result<FileSet> {
        if words.iter().all(String::is_empty) {
            return Ok(FileSet::default());
        }
        let joined = words
            .iter()
            .map(|word| word.replace('"', "\"\""))
            .collect::<Vec<_>>()
            .join(" ");
        let match_expr = format!("\"{joined}\"");
        let in_text = fts_match_files(self.conn, &self.table, &match_expr, scope)?;
        let names = self.names;
        let named = self
            .named
            .entry(words)
            .or_insert_with(|| names.files_with(words));
        Ok(match scope {
            Some(scope) => in_text.union(&named.intersect(scope)),
            None => in_text.union(named),
        })
    }

    fn eval(
        &mut self,
        expr: &'a seeky_core::BooleanExpr,
        scope: Option<&FileSet>,
    ) -> Result<FileSet> {
        use seeky_core::BooleanExpr;
        let conn = self.conn;
        if scope.is_some_and(FileSet::is_empty) {
            return Ok(FileSet::default());
        }
        match expr {
            BooleanExpr::Term { term } => self.with_words(std::slice::from_ref(term), scope),
            BooleanExpr::Phrase { terms } => self.with_words(terms, scope),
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
                    let matched = self.eval(child, child_scope)?;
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
                    let excluded = self.eval(inner, Some(&acc))?;
                    acc = acc.difference(&excluded);
                }
                Ok(acc)
            }
            BooleanExpr::Or { children } => {
                let mut acc = FileSet::default();
                for child in children {
                    let matched = self.eval(child, scope)?;
                    acc = acc.union(&matched);
                }
                Ok(acc)
            }
            BooleanExpr::Not { inner } => {
                let universe = all_indexed_files(conn, scope)?;
                if universe.is_empty() {
                    return Ok(universe);
                }
                let excluded = self.eval(inner, Some(&universe))?;
                Ok(universe.difference(&excluded))
            }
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
    common: Option<&crate::high_df::CommonTerms>,
) -> Result<Option<Vec<(i64, f64)>>> {
    if limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Some(Vec::new()));
    }
    let pruned = common.map(|terms| crate::bm25::prune_high_df_or_query(query, terms));
    let query = pruned.as_ref().map_or(query, |pruned| pruned.text.as_ref());
    if let Some(pruned) = &pruned
        && matches!(pruned.text, std::borrow::Cow::Owned(_))
    {
        tracing::debug!(
            target: "seeky::store",
            pruned_terms = pruned.pruned_terms,
            whole_word_terms = pruned.whole_word_terms,
            "common terms rewritten in a lexical query"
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

/// Why the coverage of a file is partial, over the aliases `fc`
/// (`file_coverage`) and `o` (`ocr_files`).
macro_rules! partial_reason_sql {
    () => {
        "CASE
                  WHEN o.outcome = 'ocred' THEN NULL
                  WHEN COALESCE(fc.complete, 1) = 0 THEN COALESCE(fc.reason, 'hard_skip')
                  WHEN o.outcome = 'partial_ocred' THEN 'ocr_page_budget'
                END"
    };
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
                {partial_reason},
                p.locator,
                CASE WHEN p.ordinal = 0 THEN f.doc_context ELSE NULL END
         FROM passages p
         JOIN files f ON f.id = p.file_id
         LEFT JOIN file_coverage fc ON fc.file_id = f.id
         LEFT JOIN ocr_files o ON o.file_id = f.id
         WHERE p.id IN ({placeholders})",
        partial_reason = partial_reason_sql!()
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

/// What indexing recorded about one file, as far as it says why the file has
/// no text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NoTextRecord {
    /// The last error of the lexical job.
    pub job: Option<JobErrorKind>,
    /// The stored label of the outcome of recognition.
    pub recognition: Option<String>,
    /// Whether recognition ended for some pages only.
    pub pages_left: bool,
}

/// What indexing recorded about the files of `doc_ids`, by document ID: the
/// last error of the lexical job and the outcome of recognition
/// (SPEC-0002 section 10.5.10).
pub(crate) fn no_text_records(
    conn: &Connection,
    doc_ids: &[&str],
) -> Result<HashMap<String, NoTextRecord>> {
    let mut result = HashMap::with_capacity(doc_ids.len());
    for window in doc_ids.chunks(MAX_INLINE_FILE_BINDS) {
        let sql = format!(
            "SELECT f.doc_id, j.last_error_kind, o.outcome,
                    o.outcome = 'partial_ocred'
                    AND (SELECT COUNT(*) FROM ocr_pages p WHERE p.file_id = f.id)
                        < o.pages_total
             FROM files f
             LEFT JOIN jobs j
               ON j.root_id = f.root_id AND j.rel_path = f.rel_path
              AND j.lane = 'fast' AND j.generation_id = 0
             LEFT JOIN ocr_files o ON o.file_id = f.id
             WHERE f.doc_id IN ({placeholders})",
            placeholders = vec!["?"; window.len()].join(",")
        );
        let mut statement = conn.prepare_cached(&sql).map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(window), |row| {
                let job = row
                    .get::<_, Option<String>>(1)?
                    .as_deref()
                    .and_then(JobErrorKind::parse);
                let record = NoTextRecord {
                    job,
                    recognition: row.get(2)?,
                    pages_left: row.get::<_, Option<bool>>(3)?.unwrap_or(false),
                };
                Ok((row.get::<_, String>(0)?, record))
            })
            .map_err(sqlite_to_store_error)?;
        for row in rows {
            let (doc_id, record) = row.map_err(sqlite_to_store_error)?;
            result.insert(doc_id, record);
        }
    }
    Ok(result)
}

/// The context of files as units of their own ([`UnitRef::File`]), in the
/// order of `ids`: record and coverage, with no text (SPEC-0006-R72).
pub(crate) fn file_unit_contexts(conn: &Connection, ids: &[i64]) -> Result<Vec<ChunkContext>> {
    let mut result = Vec::with_capacity(ids.len());
    for window in ids.chunks(MAX_INLINE_FILE_BINDS) {
        let sql = format!(
            "SELECT f.id, f.doc_id, f.title, f.path, f.ext, f.size, f.modified_ns,
                    {partial_reason}
             FROM files f
             LEFT JOIN file_coverage fc ON fc.file_id = f.id
             LEFT JOIN ocr_files o ON o.file_id = f.id
             WHERE f.id IN ({placeholders})",
            partial_reason = partial_reason_sql!(),
            placeholders = vec!["?"; window.len()].join(",")
        );
        let mut statement = conn.prepare_cached(&sql).map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(window), |row| {
                let partial_reason = row
                    .get::<_, Option<String>>(7)?
                    .as_deref()
                    .and_then(PartialReason::parse);
                Ok(ChunkContext {
                    unit: UnitRef::File(FileId(row.get(0)?)),
                    doc_id: row.get(1)?,
                    title: row.get(2)?,
                    path: row.get(3)?,
                    ext: row.get(4)?,
                    text: String::new(),
                    page: None,
                    start: 0,
                    end: 0,
                    size: row.get(5)?,
                    modified_ns: row.get(6)?,
                    modality: Modality::Text,
                    partial: partial_reason.is_some(),
                    partial_reason,
                    locator: None,
                    doc_context: None,
                })
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?;
        result.extend(rows);
    }
    order_by_input(&mut result, ids, |context| context.unit.id());
    Ok(result)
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
            unit: UnitRef::Passage(PassageId(row.chunk_id)),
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
    order_by_input(&mut result, ids, |context| context.unit.id());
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

/// Domain of an identity that is made from stored passages (SPEC-0006-R71).
const PASSAGE_IDENTITY_DOMAIN: &str = "seeky.identity.passages.v1";

/// A stored `content_hash` as an identity. Older versions wrote the hash of the
/// empty text for a file without text, which is no identity (SPEC-0006-R71).
pub(crate) fn stored_identity<H: AsRef<[u8]>>(hash: Option<H>) -> Option<H> {
    hash.filter(|hash| hash.as_ref() != blake3::hash(b"").as_bytes())
}

/// The identity of a file whose text was not read whole in one pass: the hashes
/// of its passages in their order, and its size, because such a text only
/// approximates the file (SPEC-0006-R71). `None` without a passage, or when a
/// passage has no hash.
fn passage_identity(conn: &Connection, chunking_id: i64, file_id: i64) -> Result<Option<[u8; 32]>> {
    let mut statement = conn
        .prepare_cached(
            "SELECT p.text_hash, f.size FROM passages p JOIN files f ON f.id = p.file_id
             WHERE p.file_id = ?1 AND p.chunking_id = ?2 ORDER BY p.ordinal",
        )
        .map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(params![file_id, chunking_id])
        .map_err(sqlite_to_store_error)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(PASSAGE_IDENTITY_DOMAIN.as_bytes());
    let mut size = None;
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let text_hash: Option<Vec<u8>> = row.get(0).map_err(sqlite_to_store_error)?;
        let Some(text_hash) = text_hash else {
            return Ok(None);
        };
        hasher.update(&text_hash);
        size = Some(row.get::<_, i64>(1).map_err(sqlite_to_store_error)?);
    }
    Ok(size.map(|size| {
        hasher.update(&size.to_le_bytes());
        *hasher.finalize().as_bytes()
    }))
}

/// Replace the identity of a file by the one that its stored passages give, or
/// by none. Such a text has no SimHash. A row that is right is not written.
pub(crate) fn write_passage_identity(
    conn: &Connection,
    chunking_id: i64,
    file_id: i64,
) -> Result<()> {
    let identity = passage_identity(conn, chunking_id, file_id)?;
    conn.prepare_cached(
        "UPDATE files SET content_hash = ?2, simhash = NULL
         WHERE id = ?1 AND (content_hash IS NOT ?2 OR simhash IS NOT NULL)",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![
        file_id,
        identity.as_ref().map(<[u8; 32]>::as_slice)
    ])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// The version of the rules of the set `file_identities` (SPEC-0002-R70).
pub(crate) fn file_identity_rules() -> String {
    let rules = format!("file_identities revision=1 domain={PASSAGE_IDENTITY_DOMAIN}");
    seeky_core::sha256_hex_bytes(rules.as_bytes())
}

/// `store_meta` key marking that every file of an older index has the identity
/// of SPEC-0006-R71.
pub const FILE_IDENTITY_META_KEY: &str = "file_identity_v1";

/// `store_meta` key of the last file that an unfinished repair has done.
const FILE_IDENTITY_CURSOR_META_KEY: &str = "file_identity_v1_after";

fn meta_value(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .map_err(sqlite_to_store_error)?
        .query_row(params![key], |row| row.get(0))
        .optional()
        .map_err(sqlite_to_store_error)
}

/// Whether the one-time repair of the identities is not yet done.
pub(crate) fn file_identity_repair_needed(conn: &Connection) -> Result<bool> {
    Ok(meta_value(conn, FILE_IDENTITY_META_KEY)?.as_deref() != Some("1"))
}

/// One batch of the one-time repair of an older index (SPEC-0006-R71): the next
/// `max_files` files whose identity older versions may have written wrongly get
/// the one of their stored passages. When fewer are left, the mark is set.
///
/// A file needs it when it has the hash of the empty text, recognized text, an
/// incomplete coverage, or more than one reading gives. A document that was read
/// in parts because time ran out cannot be told from the stored data: it keeps
/// its old value until it is read again.
pub(crate) fn repair_file_identities(
    conn: &Connection,
    chunking_id: i64,
    one_reading: crate::OneReading,
    max_files: usize,
) -> Result<()> {
    if !file_identity_repair_needed(conn)? {
        return Ok(());
    }
    let after: i64 = meta_value(conn, FILE_IDENTITY_CURSOR_META_KEY)?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let max_files = max_files.max(1);
    let files = conn
        .prepare_cached(
            "SELECT f.id FROM files f
             LEFT JOIN file_coverage c ON c.file_id = f.id
             WHERE f.id > ?1
               AND (f.content_hash = ?2
                 OR c.complete = 0
                 OR c.chars_indexed > ?3
                 OR MAX(c.pages_indexed, COALESCE(c.pages_total, 0)) > ?4
                 OR (EXISTS(SELECT 1 FROM ocr_files o WHERE o.file_id = f.id)
                     AND EXISTS(SELECT 1 FROM passages p
                                WHERE p.file_id = f.id AND p.source = 'ocr')))
             ORDER BY f.id LIMIT ?5",
        )
        .map_err(sqlite_to_store_error)?
        .query_map(
            params![
                after,
                blake3::hash(b"").as_bytes().as_slice(),
                i64::try_from(one_reading.max_chars).unwrap_or(i64::MAX),
                i64::from(one_reading.max_pages),
                i64::try_from(max_files).unwrap_or(i64::MAX),
            ],
            |row| row.get::<_, i64>(0),
        )
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    for file_id in &files {
        write_passage_identity(conn, chunking_id, *file_id)?;
    }
    let (key, value) = match files.last() {
        Some(last) if files.len() == max_files => (FILE_IDENTITY_CURSOR_META_KEY, last.to_string()),
        _ => {
            conn.execute(
                "DELETE FROM store_meta WHERE key = ?1",
                params![FILE_IDENTITY_CURSOR_META_KEY],
            )
            .map_err(sqlite_to_store_error)?;
            (FILE_IDENTITY_META_KEY, "1".to_string())
        }
    };
    conn.execute(
        "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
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
                content_hash: stored_identity::<Vec<u8>>(row.get(1)?)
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

/// Where a passage stands in its file, and what it holds.
struct PassagePlace {
    file: FileId,
    chunking: i64,
    ordinal: i64,
    text_hash: Option<Vec<u8>>,
}

fn passage_places(
    conn: &Connection,
    units: &[UnitRef],
) -> Result<HashMap<PassageId, PassagePlace>> {
    let ids: Vec<i64> = units
        .iter()
        .filter_map(|unit| unit.passage())
        .map(|passage| passage.0)
        .collect();
    let mut places = HashMap::with_capacity(ids.len());
    for window in ids.chunks(MAX_INLINE_FILE_BINDS) {
        let sql = format!(
            "SELECT id, file_id, chunking_id, ordinal, text_hash FROM passages
             WHERE id IN ({})",
            vec!["?"; window.len()].join(",")
        );
        let mut statement = conn.prepare_cached(&sql).map_err(sqlite_to_store_error)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(window), |row| {
                Ok((
                    PassageId(row.get(0)?),
                    PassagePlace {
                        file: FileId(row.get(1)?),
                        chunking: row.get(2)?,
                        ordinal: row.get(3)?,
                        text_hash: row.get(4)?,
                    },
                ))
            })
            .map_err(sqlite_to_store_error)?;
        for row in rows {
            let (id, place) = row.map_err(sqlite_to_store_error)?;
            places.insert(id, place);
        }
    }
    Ok(places)
}

/// The passage of `file` with the ordinal and the content hash of `like`.
fn equal_passage(
    conn: &Connection,
    file: FileId,
    like: &PassagePlace,
) -> Result<Option<PassageId>> {
    // A passage without a hash is equal to none.
    let Some(hash) = &like.text_hash else {
        return Ok(None);
    };
    conn.prepare_cached(
        "SELECT id FROM passages
         WHERE file_id = ?1 AND chunking_id = ?2 AND ordinal = ?3 AND text_hash = ?4",
    )
    .map_err(sqlite_to_store_error)?
    .query_row(params![file.0, like.chunking, like.ordinal, hash], |row| {
        row.get(0).map(PassageId)
    })
    .optional()
    .map_err(sqlite_to_store_error)
}

/// Order the members that are equal in the score of the name and in date by
/// their path, then by their document ID. The table does not hold either.
fn order_equal_members(conn: &Connection, members: &mut [CopyMember]) -> Result<()> {
    let mut statement = conn
        .prepare_cached("SELECT rel_path, doc_id FROM files WHERE id = ?1")
        .map_err(sqlite_to_store_error)?;
    for equal in members.chunk_by_mut(|left, right| {
        left.score.total_cmp(&right.score).is_eq() && left.modified == right.modified
    }) {
        if equal.len() < 2 {
            continue;
        }
        let mut keyed = Vec::with_capacity(equal.len());
        for member in equal.iter() {
            let key: (String, String) = statement
                .query_row(params![member.file.0], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(sqlite_to_store_error)?;
            keyed.push((key, *member));
        }
        keyed.sort_by(|((left_path, left_doc), _), ((right_path, right_doc), _)| {
            path_quality_cmp(left_path, right_path).then_with(|| left_doc.cmp(right_doc))
        });
        for (slot, (_, member)) in equal.iter_mut().zip(keyed) {
            *slot = member;
        }
    }
    Ok(())
}

/// The copies among the files of `units` (SPEC-0010-R76). `units` are the best
/// placed first, and `query` is the text that the names are scored against.
pub(crate) fn copy_groups(
    conn: &Connection,
    table: &NameTable,
    query: &str,
    units: &[UnitRef],
    allowed: Option<&FileSet>,
) -> Result<Vec<CopyGroup>> {
    if !table.has_copies() {
        return Ok(Vec::new());
    }
    let places = passage_places(conn, units)?;
    let placed: Vec<(UnitRef, &PassagePlace)> = units
        .iter()
        .filter_map(|&unit| Some((unit, places.get(&unit.passage()?)?)))
        .collect();
    let mut seen = HashSet::new();
    let files: Vec<FileId> = placed
        .iter()
        .map(|(_, place)| place.file)
        .filter(|&file| seen.insert(file))
        .collect();
    let found = table.copies_of(query, &files, allowed);
    let group_of: HashMap<FileId, usize> = found
        .iter()
        .enumerate()
        .flat_map(|(at, copies)| copies.asked.iter().map(move |&file| (file, at)))
        .collect();
    let mut asked: Vec<Vec<(UnitRef, &PassagePlace)>> = vec![Vec::new(); found.len()];
    for &(unit, place) in &placed {
        if let Some(&at) = group_of.get(&place.file) {
            asked[at].push((unit, place));
        }
    }

    let mut groups = Vec::with_capacity(found.len());
    for (mut copies, asked) in found.into_iter().zip(asked) {
        // A list that was filtered after its cut may hold units of files that
        // the request does not return: those are not the ones to follow.
        let may = |file: FileId| copies.members.iter().any(|member| member.file == file);
        let Some(&(_, best)) = asked
            .iter()
            .find(|(_, place)| may(place.file))
            .or_else(|| asked.first())
        else {
            continue;
        };
        order_equal_members(conn, &mut copies.members)?;
        // The first member that has the passage of the best placed unit; at
        // the latest the file of that unit, when the request may return it.
        let mut shown = None;
        for member in &copies.members {
            if member.file == best.file || equal_passage(conn, member.file, best)?.is_some() {
                shown = Some(member.file);
                break;
            }
        }
        let Some(shown) = shown else {
            continue;
        };
        let mut stand_ins = Vec::with_capacity(asked.len());
        for (unit, place) in asked {
            let stand_in = if place.file == shown {
                Some(unit)
            } else {
                equal_passage(conn, shown, place)?.map(UnitRef::Passage)
            };
            stand_ins.push((unit, stand_in));
        }
        let others = copies
            .members
            .iter()
            .map(|member| member.file)
            .filter(|&file| file != shown);
        groups.push(CopyGroup {
            units: stand_ins,
            joined: copies.asked.iter().filter(|&&file| file != shown).count(),
            others: others.clone().count(),
            named: others.take(COPIES_NAMED).collect(),
        });
    }
    Ok(groups)
}

/// Distinct-document frequencies of recorded passage hashes (R32). Files with
/// one identity are one document (R76).
pub(crate) fn passage_document_frequencies(
    conn: &Connection,
    hashes: &[[u8; 32]],
) -> Result<Vec<([u8; 32], u32)>> {
    if hashes.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = hashes.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    // The hash of the empty text is no identity (SPEC-0006-R71).
    let sql = format!(
        "SELECT p.text_hash, COUNT(DISTINCT COALESCE(NULLIF(f.content_hash, ?), f.id))
         FROM passages p JOIN files f ON f.id = p.file_id
         WHERE p.text_hash IN ({placeholders}) GROUP BY p.text_hash"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let empty = *blake3::hash(b"").as_bytes();
    let parameters: Vec<&dyn rusqlite::ToSql> = std::iter::once(&empty)
        .chain(hashes)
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
    /// The identity of the stored text (SPEC-0006-R71); `None` for a file
    /// without one.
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
                content_hash: stored_identity(row.get(8)?),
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

/// The current extraction recipe of one format, or of the extensions of a
/// format that have versions of their own, as the engine asks the store for
/// stale rows (ADR-0091, SPEC-0006-R59).
#[derive(Clone, Copy, Debug)]
pub struct StaleSelector<'a> {
    /// `DocumentFormat::label()` of the format.
    pub label: &'a str,
    /// The Appendix A extensions that `current` holds for; legacy rows with no
    /// stamp are found by them.
    pub extensions: &'a [&'a str],
    /// The format's other extensions, which have other versions: stamped rows
    /// with one of them belong to another selector.
    pub other_extensions: &'a [&'a str],
    /// The build's current recipe versions.
    pub current: seeky_core::RecipeVersions,
}

/// Whether the row of `files` in the outer query has a passage, the meaning of
/// "a file with text" (SPEC-0008-R38). It asks whether one exists and counts
/// nothing.
const HAS_PASSAGE: &str = "EXISTS (SELECT 1 FROM passages WHERE passages.file_id = files.id)";

/// [`HAS_PASSAGE`] for one file; `false` for a file that is not there.
pub(crate) fn file_has_passage(conn: &Connection, file_id: i64) -> Result<bool> {
    conn.prepare_cached(&format!("SELECT {HAS_PASSAGE} FROM files WHERE id = ?1"))
        .and_then(|mut statement| {
            statement
                .query_row(params![file_id], |row| row.get(0))
                .optional()
        })
        .map(|found| found.unwrap_or(false))
        .map_err(sqlite_to_store_error)
}

/// `(root_id, rel_path)` of up to `limit` files of `root_id` whose stamp is
/// older than the current recipe that holds for them: the first version for a
/// file with a passage, the second for a file without
/// ([`seeky_core::RecipeVersions::is_stale`]). A legacy NULL row is version 1
/// and belongs to the format of its extension. A row stamped by a newer build
/// is never stale (ADR-0091 decision 4).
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
        let with_text = i64::from(selector.current.with_text);
        let without_text = i64::from(selector.current.without_text);
        // The upper bound of the version keeps the index range; the passage is
        // only looked up between the two versions.
        let others = if selector.other_extensions.is_empty() {
            String::new()
        } else {
            format!(
                " AND ext NOT IN ({})",
                placeholders(6, selector.other_extensions.len())
            )
        };
        let sql = format!(
            "SELECT root_id, rel_path FROM files
              WHERE root_id = ?1 AND extract_format = ?2 AND extract_version < ?3
                AND (extract_version < ?4 OR NOT {HAS_PASSAGE}){others}
              ORDER BY id LIMIT ?5"
        );
        let mut values: Vec<&dyn rusqlite::ToSql> = vec![
            &root_id,
            &selector.label,
            &without_text,
            &with_text,
            &remaining,
        ];
        values.extend(
            selector
                .other_extensions
                .iter()
                .map(|ext| ext as &dyn rusqlite::ToSql),
        );
        rows.extend(rel_paths(conn, &sql, &values)?);
        if without_text <= 1 || selector.extensions.is_empty() || rows.len() >= limit {
            continue;
        }
        let remaining = i64::try_from(limit - rows.len()).unwrap_or(i64::MAX);
        let listed = placeholders(4, selector.extensions.len());
        let sql = format!(
            "SELECT root_id, rel_path FROM files
              WHERE root_id = ?1 AND extract_format IS NULL AND ext IN ({listed})
                AND (?3 > 1 OR NOT {HAS_PASSAGE})
              ORDER BY id LIMIT ?2"
        );
        let mut values: Vec<&dyn rusqlite::ToSql> = vec![&root_id, &remaining, &with_text];
        values.extend(
            selector
                .extensions
                .iter()
                .map(|ext| ext as &dyn rusqlite::ToSql),
        );
        rows.extend(rel_paths(conn, &sql, &values)?);
    }
    Ok(rows)
}

/// `count` numbered SQL parameters, the first one `?first`.
fn placeholders(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|number| format!("?{number}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `(root_id, rel_path)` rows of one stale query.
fn rel_paths(
    conn: &Connection,
    sql: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<Vec<(String, String)>> {
    conn.prepare_cached(sql)
        .and_then(|mut statement| {
            statement
                .query_map(values, |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(sqlite_to_store_error)
}

/// The excluded subfolders of every root (ADR-0101, SPEC-0006-R70).
pub(crate) fn root_exclusions(conn: &Connection) -> Result<Vec<(String, crate::SavedList)>> {
    conn.prepare("SELECT id, exclusions FROM roots ORDER BY id")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    let text = match row.get_ref(1)? {
                        rusqlite::types::ValueRef::Null => None,
                        // Anything that is not text reads as damaged.
                        value => Some(value.as_str().unwrap_or_default()),
                    };
                    Ok((row.get(0)?, crate::SavedList::from_saved(text)))
                })?
                .collect()
        })
        .map_err(sqlite_to_store_error)
}

/// Replace the excluded subfolders of `root_id`; NULL when there are none.
pub(crate) fn set_root_exclusions(
    conn: &Connection,
    root_id: &str,
    subfolders: &[String],
) -> Result<()> {
    let saved = (!subfolders.is_empty()).then(|| crate::SavedList::to_saved(subfolders));
    let changed = conn
        .execute(
            "UPDATE roots SET exclusions = ?2 WHERE id = ?1",
            params![root_id, saved],
        )
        .map_err(sqlite_to_store_error)?;
    if changed == 0 {
        return Err(StoreError::NotFound(EntityKind::Root));
    }
    Ok(())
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

/// The passages of file `?2` that have a text vector in generation `?1`.
///
/// `CROSS JOIN` keeps the file's passages first. Without statistics SQLite
/// starts from the instance instead, and reads every vector of the index.
pub(crate) const INDEXED_PASSAGES_SQL: &str = "SELECT ve.unit_id
       FROM passages p
       CROSS JOIN generation_components gc
       JOIN index_instances i ON i.id = gc.instance_id
       JOIN vector_entries ve ON ve.instance_id = gc.instance_id
                             AND ve.unit_kind = 'passage' AND ve.unit_id = p.id
      WHERE p.file_id = ?2
        AND gc.generation_id = ?1
        AND i.kind = 'vector'
        AND i.modality = 'text'";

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

    // The semantic lane asks this for each file that it takes from the queue. Its
    // cost must follow the file: from the vectors, it takes a second at 4 million.
    #[test]
    fn indexed_passages_are_found_from_the_file() {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::schema::create_latest_schema(&mut connection, &crate::BackendDefaults::default())
            .unwrap();
        let plan: Vec<String> = connection
            .prepare(&format!(
                "EXPLAIN QUERY PLAN {}",
                super::INDEXED_PASSAGES_SQL
            ))
            .unwrap()
            .query_map([1, 1], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            plan[0].starts_with("SEARCH p USING COVERING INDEX"),
            "{plan:?}"
        );
        assert!(plan[0].contains("(file_id=?)"), "{plan:?}");
        let vectors = "SEARCH ve USING PRIMARY KEY (instance_id=? AND unit_kind=? AND unit_id=?)";
        assert!(plan.iter().any(|step| step == vectors), "{plan:?}");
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
                .map(|context| context.unit.id())
                .collect::<Vec<_>>(),
            ids
        );
        let single = chunk_contexts(&connection, &[5]).expect("hydration");
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].unit.id(), 5);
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

    // SPEC-0010-R63: reading `passages` for the best rows only changes neither
    // the hits, nor their scores, nor the order of equal scores.
    #[test]
    fn best_rows_first_returns_the_same_hits_as_the_join() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE passages(id INTEGER PRIMARY KEY, file_id INTEGER);
             CREATE VIRTUAL TABLE lexical_fts_1 USING fts5(
               text, content='', contentless_delete=1,
               tokenize='unicode61 remove_diacritics 2'
             );",
        )
        .unwrap();
        // Many equal scores: the text repeats every 7 rows.
        for id in 1..=200_i64 {
            let text = match id % 7 {
                0 => "laser de poço",
                1 | 2 => "laser laser intenso",
                3 => "poço quântico com laser e um texto mais longo",
                _ => "outro assunto",
            };
            conn.execute(
                "INSERT INTO passages VALUES (?1, ?2)",
                rusqlite::params![id, id / 3],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO lexical_fts_1(rowid, text) VALUES (?1, ?2)",
                rusqlite::params![id, text],
            )
            .unwrap();
        }
        let every_file = super::FileSet::new((0..=70).map(super::FileId).collect());
        for query in ["\"laser\"*", "\"laser\"* OR \"poco\"*", "\"nada\"*"] {
            for limit in [1, 5, 40, 1_000] {
                let best = super::bm25_filtered(&conn, 1, query, limit, None, None).unwrap();
                let joined =
                    super::bm25_filtered(&conn, 1, query, limit, Some(&every_file), None).unwrap();
                assert_eq!(best, joined, "{query} limit {limit}");
            }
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
