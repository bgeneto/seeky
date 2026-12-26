//! OCR provenance rows and the one transaction that writes them
//! (SPEC-0009 §4.3, R19-R21; schema step 5 in `schema.rs`).
//!
//! The transcribed text itself is not stored here: it is `passages` rows with
//! `source = 'ocr'` in the text channel, so an OCR result is searchable like
//! any other passage and a result can say where its text came from. These rows
//! hold only identity, counts, and hashes — never text and never pixel bytes.
//!
//! A write replaces the changed pages' prior OCR passages and their provenance
//! in **one** transaction, so a search never sees two generations of the same
//! page (SPEC-0009-R20), and it touches no `files`, `generations`, `channels`,
//! or `index_instances` row (R21).

use crate::db::{self, UnitKind};
use crate::error::sqlite_to_store_error;
use crate::lexical_merge::LexicalDeletes;
use crate::writer::{LiveInstance, delete_unit_vectors};
use crate::{Result, now_secs};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{Coverage, GenerationId, PartialReason};
use std::collections::{BTreeMap, BTreeSet};

/// One page's provenance to write (SPEC-0009 §4.3).
#[derive(Clone, Debug, PartialEq)]
pub struct OcrPageRecord {
    /// One-based page number; an image file is page 1.
    pub page: u32,
    /// Mean confidence, when the engine scored the page.
    pub mean_confidence: Option<f32>,
    /// SHA-256 of the page raster the engine saw.
    pub raster_sha256: [u8; 32],
    /// SHA-256 of the transcribed text.
    pub text_sha256: [u8; 32],
    /// Characters transcribed.
    pub characters: u32,
}

/// One OCR passage to write: verbatim transcribed page text.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrPassageRecord {
    /// One-based page number the text came from.
    pub page: u32,
    /// Verbatim text (SPEC-0009-R10).
    pub text: String,
}

/// One file's OCR result to commit.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrCommit {
    /// The file the rows belong to.
    pub file_id: i64,
    /// Engine id from `OcrEngine::identity()`.
    pub engine_id: String,
    /// Engine revision from `OcrEngine::identity()`.
    pub engine_revision: String,
    /// `ocr.preprocessing_version`.
    pub preprocessing_version: u32,
    /// The typed outcome's 1:1 label: `text_only`, `ocred`, `partial_ocred`,
    /// `image_only`, `unavailable`, or `failed`.
    pub outcome: String,
    /// Candidate pages for this file, not the PDF page count.
    pub pages_total: u32,
    /// Pages transcribed.
    pub pages_ocred: u32,
    /// Page rows written or replaced.
    pub pages: Vec<OcrPageRecord>,
    /// `source = 'ocr'` passages, in page order.
    pub passages: Vec<OcrPassageRecord>,
    /// Pages whose previously committed OCR passages this commit replaces.
    pub replaced_pages: Vec<u32>,
    /// Deterministic bilingual date context extracted from OCR text (ADR-0081,
    /// SPEC-0006-R56). `None` when no primary dates were found.
    pub doc_context: Option<String>,
}

/// A stored file-level row, exactly as the table returns it.
///
/// The columns are unvalidated on purpose: SPEC-0009-R19 requires a malformed
/// or unknown record to be treated as absent by the caller, so decoding belongs
/// to the layer that owns the typed outcome.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrFileRow {
    /// Engine id column.
    pub engine_id: String,
    /// Engine revision column.
    pub engine_revision: String,
    /// Preprocessing version column.
    pub preprocessing_version: i64,
    /// Outcome label column.
    pub outcome: String,
    /// Candidate pages column.
    pub pages_total: i64,
    /// Pages transcribed column.
    pub pages_ocred: i64,
}

/// One stored page row plus the OCR passage text the store holds for it.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrPageRow {
    /// Page column.
    pub page: i64,
    /// Mean confidence column.
    pub mean_confidence: Option<f32>,
    /// Raster hash column.
    pub raster_sha256: Vec<u8>,
    /// Text hash column.
    pub text_sha256: Vec<u8>,
    /// Characters column.
    pub characters: i64,
    /// The page's stored OCR text, joined from `passages`, when it has one.
    pub stored_text: Option<String>,
}

/// One file's stored provenance rows (SPEC-0009-R19).
pub(crate) fn read(
    conn: &Connection,
    file_id: i64,
) -> Result<(Option<OcrFileRow>, Vec<OcrPageRow>)> {
    let file = conn
        .query_row(
            "SELECT engine_id, engine_revision, preprocessing_version, outcome,
                    pages_total, pages_ocred
             FROM ocr_files WHERE file_id = ?1",
            params![file_id],
            |row| {
                Ok(OcrFileRow {
                    engine_id: row.get(0)?,
                    engine_revision: row.get(1)?,
                    preprocessing_version: row.get(2)?,
                    outcome: row.get(3)?,
                    pages_total: row.get(4)?,
                    pages_ocred: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let mut statement = conn
        .prepare(
            "SELECT p.page, p.mean_confidence, p.raster_sha256, p.text_sha256,
                    p.characters,
                    (SELECT s.text_zstd FROM passages s
                      WHERE s.file_id = p.file_id AND s.source = 'ocr' AND s.page = p.page
                      ORDER BY s.ordinal LIMIT 1)
             FROM ocr_pages p
             WHERE p.file_id = ?1
             ORDER BY p.page",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![file_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<f32>>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Option<Vec<u8>>>(5)?,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut pages = Vec::with_capacity(rows.len());
    for (page, mean_confidence, raster_sha256, text_sha256, characters, stored) in rows {
        pages.push(OcrPageRow {
            page,
            mean_confidence,
            raster_sha256,
            text_sha256,
            characters,
            stored_text: stored
                .map(|compressed| crate::codec::decompress_passage(&compressed))
                .transpose()?,
        });
    }
    Ok((file, pages))
}

/// Files whose OCR text can differ from what the active engine would produce
/// (SPEC-0009-R14, R20).
///
/// Two states qualify, and nothing else:
///
/// - a file that never got an OCR result and whose extraction recorded
///   `image_only`, so its candidate pages were skipped for want of a pack or
///   an engine; and
/// - a file whose recorded outcome is `image_only` or `unavailable`, or whose
///   recorded identity differs from the active engine's — engine id, engine
///   revision, or preprocessing version (SPEC-0008-R23).
///
/// A file whose text layer is complete appears in neither set, so a capability
/// transition re-enqueues no text file and re-extracts nothing (R14). A file
/// that already has a pending semantic job in `generation` is left out, so a
/// repeated transition or a restart rewrites no pending row (R31).
pub(crate) fn reocr_candidates(
    conn: &Connection,
    active: Option<(&str, &str, u32)>,
    generation: GenerationId,
) -> Result<Vec<(String, String)>> {
    let (engine_id, revision, preprocessing) = active.unwrap_or(("", "", 0));
    let mut statement = conn
        .prepare(
            "SELECT f.root_id, f.rel_path
             FROM files f
             LEFT JOIN ocr_files o ON o.file_id = f.id
             LEFT JOIN jobs j
               ON j.root_id = f.root_id AND j.rel_path = f.rel_path
              AND j.lane = 'fast' AND j.generation_id = 0
             WHERE ((o.file_id IS NULL AND j.last_error_kind = 'image_only')
                OR (o.file_id IS NOT NULL
                    AND (o.outcome IN ('image_only', 'unavailable')
                      OR (o.outcome = 'partial_ocred'
                          AND (SELECT COUNT(*) FROM ocr_pages p WHERE p.file_id = f.id) < o.pages_total)
                      OR o.engine_id <> ?1
                      OR o.engine_revision <> ?2
                      OR o.preprocessing_version <> ?3)))
               AND NOT EXISTS (
                   SELECT 1 FROM jobs s
                   WHERE s.root_id = f.root_id AND s.rel_path = f.rel_path
                     AND s.lane = 'semantic' AND s.generation_id IN (?4, 0)
                     AND s.state = 'pending')
             ORDER BY f.root_id, f.rel_path",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(
            params![engine_id, revision, preprocessing, generation.0],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(rows)
}

/// What a file forgets when a reading replaces a stale recipe stamp
/// (SPEC-0009-R33, ADR-0107): a recognition that failed as a whole, and every
/// page that failed. A recognition that loses a page is unfinished, so
/// [`reocr_candidates`] finds the file when recognition comes later.
pub(crate) fn forget_failures(conn: &Connection, file_id: i64) -> Result<()> {
    let run = |sql: &str| {
        conn.execute(sql, params![file_id])
            .map_err(sqlite_to_store_error)
    };
    run(
        "DELETE FROM ocr_files WHERE file_id = ?1 AND outcome = 'failed'
           AND NOT EXISTS (SELECT 1 FROM ocr_pages WHERE file_id = ?1)",
    )?;
    // A page that failed has no text hash: the recognition lane writes zeros,
    // which no SHA-256 is.
    if run("DELETE FROM ocr_pages WHERE file_id = ?1 AND text_sha256 = zeroblob(32)")? > 0 {
        run("UPDATE ocr_files SET outcome = 'partial_ocred' WHERE file_id = ?1")?;
    }
    Ok(())
}

/// Write one file's OCR result in the caller's transaction.
///
/// `lexical` is every live in-SQLite lexical instance, so the new passages are
/// searchable immediately; `touched` records the instances whose external
/// copies the outbox must refresh (SPEC-0006-R17, SPEC-0007-R22). A replaced
/// passage's vectors go with it (`live`, `outbox`), so the new text never
/// inherits the old text's vector through a reused passage id.
/// Returns by how much the number of passages grew; `vector_deltas` gets the
/// vectors that went, per instance.
#[allow(clippy::too_many_arguments)]
pub(crate) fn commit(
    conn: &Connection,
    commit: &OcrCommit,
    lexical: &[i64],
    live: &[LiveInstance],
    touched: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    vector_deltas: &mut BTreeMap<i64, i64>,
    deletes: &mut LexicalDeletes,
) -> Result<i64> {
    // The file must exist: an OCR row for a vanished file would be a dangling
    // record, and the write arrives from a lane that read the file earlier.
    let existing_doc_context: Option<Option<String>> = conn
        .query_row(
            "SELECT doc_context FROM files WHERE id = ?1",
            params![commit.file_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(existing_doc_context) = existing_doc_context else {
        return Err(crate::StoreError::NotFound(seeky_core::EntityKind::File));
    };
    let effective_doc_context = merge_doc_context(
        existing_doc_context.as_deref(),
        commit.doc_context.as_deref(),
    );
    let doc_context_changed = effective_doc_context != existing_doc_context;
    if doc_context_changed {
        conn.execute(
            "UPDATE files SET doc_context = ?2 WHERE id = ?1",
            params![commit.file_id, effective_doc_context.as_deref()],
        )
        .map_err(sqlite_to_store_error)?;
    }
    let chunking_id = active_text_chunking(conn)?;
    let previous_first = first_passage(conn, commit.file_id)?;
    let mut removed = false;

    // 1. Remove the prior OCR text of the pages this commit replaces, in the
    //    rows and in every lexical copy, so the file never carries two
    //    versions of one page (SPEC-0009-R20).
    let mut replaced = commit.replaced_pages.clone();
    replaced.extend(commit.passages.iter().map(|passage| passage.page));
    replaced.sort_unstable();
    replaced.dedup();
    let mut added = i64::try_from(commit.passages.len()).unwrap_or(0);
    for page in &replaced {
        let previous: Vec<i64> = {
            let mut statement = conn
                .prepare(
                    "SELECT id FROM passages
                     WHERE file_id = ?1 AND source = 'ocr' AND page = ?2",
                )
                .map_err(sqlite_to_store_error)?;
            statement
                .query_map(params![commit.file_id, i64::from(*page)], |row| row.get(0))
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)?
        };
        for id in &previous {
            for instance in lexical {
                deletes.before_delete(conn, *instance)?;
                let table = db::lexical_table_name(*instance);
                conn.execute(
                    &format!("DELETE FROM {table} WHERE rowid = ?1"),
                    params![id],
                )
                .map_err(sqlite_to_store_error)?;
                touched.insert(*instance);
            }
            delete_unit_vectors(
                conn,
                UnitKind::Passage,
                *id,
                live,
                touched,
                outbox,
                vector_deltas,
            )?;
            conn.execute("DELETE FROM passages WHERE id = ?1", params![id])
                .map_err(sqlite_to_store_error)?;
            added -= 1;
            removed = true;
        }
    }

    // 2. The new passages, after the file's existing ordinals so nothing
    //    collides with `UNIQUE (file_id, chunking_id, ordinal)`; then every
    //    passage gets its place in the order of the pages (SPEC-0006-R72).
    let mut ordinal: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(ordinal), -1) FROM passages WHERE file_id = ?1",
            params![commit.file_id],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    // Fresh ids, never one a replaced passage had (see `allocate_passage_ids`).
    let first_id = db::allocate_passage_ids(conn, commit.passages.len())?;
    for (passage_id, passage) in (first_id..).zip(commit.passages.iter()) {
        ordinal += 1;
        let characters = i64::from(u32::try_from(passage.text.chars().count()).unwrap_or(u32::MAX));
        let text_zstd = crate::codec::compress_passage(&passage.text)?;
        conn.execute(
            "INSERT INTO passages(
               file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset, page,
               locator, heading_path, token_len, text_hash, source, id
             ) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, NULL, NULL, NULL, ?7, 'ocr', ?8)",
            params![
                commit.file_id,
                chunking_id,
                ordinal,
                text_zstd,
                characters,
                i64::from(passage.page),
                blake3::hash(passage.text.as_bytes()).as_bytes().as_slice(),
                passage_id
            ],
        )
        .map_err(sqlite_to_store_error)?;
    }
    let first = number_in_page_order(conn, commit.file_id, chunking_id)?;

    // The hidden document context belongs to the first passage.
    let context = effective_doc_context.as_deref().filter(|c| !c.is_empty());
    for (passage_id, passage) in (first_id..).zip(commit.passages.iter()) {
        let fts_text = match context.filter(|_| Some(passage_id) == first) {
            Some(ctx) => std::borrow::Cow::Owned(format!("{}\n{ctx}", passage.text)),
            None => std::borrow::Cow::Borrowed(passage.text.as_str()),
        };
        for instance in lexical {
            deletes.before_insert(conn, *instance)?;
            let table = db::lexical_table_name(*instance);
            conn.execute(
                &format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)"),
                params![passage_id, fts_text.as_ref()],
            )
            .map_err(sqlite_to_store_error)?;
            touched.insert(*instance);
        }
    }
    let is_new =
        |id: i64| id >= first_id && id < first_id.saturating_add(commit.passages.len() as i64);
    // The first passage is indexed and embedded in its own way, with the
    // context. One that was here before and takes or leaves that place, or
    // gets another context, is made again; the semantic lane embeds each
    // passage that has no vector.
    let stale = if first != previous_first {
        [previous_first, first]
    } else {
        [first.filter(|_| doc_context_changed), None]
    };
    for id in stale.into_iter().flatten().filter(|id| !is_new(*id)) {
        delete_unit_vectors(
            conn,
            UnitKind::Passage,
            id,
            live,
            touched,
            outbox,
            vector_deltas,
        )?;
        let context = context.filter(|_| Some(id) == first);
        rewrite_full_text(conn, id, context, lexical, touched, deletes)?;
    }
    // A commit that changes no passage leaves the identity of a native text.
    if removed || !commit.passages.is_empty() {
        db::write_passage_identity(conn, chunking_id, commit.file_id)?;
    }

    // 3. The provenance rows: the file row is replaced, each page row is
    //    replaced in place because `(file_id, page)` is its key.
    let updated_at = now_secs();
    conn.execute(
        "INSERT OR REPLACE INTO ocr_files(
           file_id, engine_id, engine_revision, preprocessing_version, outcome,
           pages_total, pages_ocred, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            commit.file_id,
            commit.engine_id,
            commit.engine_revision,
            i64::from(commit.preprocessing_version),
            commit.outcome,
            i64::from(commit.pages_total),
            i64::from(commit.pages_ocred),
            updated_at
        ],
    )
    .map_err(sqlite_to_store_error)?;
    for page in &commit.pages {
        conn.execute(
            "INSERT OR REPLACE INTO ocr_pages(
               file_id, page, engine_id, engine_revision, preprocessing_version,
               mean_confidence, raster_sha256, text_sha256, characters, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                commit.file_id,
                i64::from(page.page),
                commit.engine_id,
                commit.engine_revision,
                i64::from(commit.preprocessing_version),
                page.mean_confidence,
                page.raster_sha256.as_slice(),
                page.text_sha256.as_slice(),
                i64::from(page.characters),
                updated_at
            ],
        )
        .map_err(sqlite_to_store_error)?;
    }

    // 4. OCR is the extraction path for an image-only file, so its coverage
    //    follows the OCR outcome. Later reads also apply this rule to rows
    //    written before this commit learned to update `file_coverage`.
    let characters: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(characters), 0) FROM ocr_pages WHERE file_id = ?1",
            params![commit.file_id],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    let characters = u64::try_from(characters).unwrap_or(0);
    let coverage = match commit.outcome.as_str() {
        "ocred" => Some(Coverage {
            complete: true,
            chars_indexed: characters,
            chars_total: Some(characters),
            pages_indexed: commit.pages_total,
            pages_total: Some(commit.pages_total),
            reason: None,
            next_char: None,
            next_page: None,
        }),
        "partial_ocred" => {
            let pages_committed: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM ocr_pages WHERE file_id = ?1",
                    params![commit.file_id],
                    |row| row.get(0),
                )
                .map_err(sqlite_to_store_error)?;
            let pages_committed = u32::try_from(pages_committed).unwrap_or(commit.pages_ocred);
            Some(Coverage {
                complete: false,
                chars_indexed: characters,
                chars_total: None,
                pages_indexed: pages_committed,
                pages_total: Some(commit.pages_total),
                reason: Some(PartialReason::OcrPageBudget),
                next_char: None,
                next_page: Some(pages_committed.saturating_add(1)),
            })
        }
        _ => None,
    };
    if let Some(coverage) = coverage {
        db::write_file_coverage(conn, commit.file_id, &coverage)?;
    }
    Ok(added)
}

/// Delete a file's OCR provenance rows, used when the file itself goes.
pub(crate) fn delete(conn: &Connection, file_id: i64) -> Result<()> {
    conn.execute("DELETE FROM ocr_pages WHERE file_id = ?1", params![file_id])
        .map_err(sqlite_to_store_error)?;
    conn.execute("DELETE FROM ocr_files WHERE file_id = ?1", params![file_id])
        .map_err(sqlite_to_store_error)?;
    Ok(())
}

fn active_text_chunking(conn: &Connection) -> Result<i64> {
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
    id.ok_or(crate::StoreError::GenerationConflict(
        crate::GenerationConflict::NoActive(seeky_core::ChannelId::text()),
    ))
}

/// Meta key marking that the one-shot existing-DB OCR `doc_context` backfill
/// has completed (ADR-0081, SPEC-0006-R56).
pub const OCR_DOC_CONTEXT_BACKFILL_META_KEY: &str = "ocr_doc_context_backfilled_v1";

/// Whether the one-shot OCR `doc_context` backfill still needs to run.
pub(crate) fn doc_context_backfill_needed(conn: &Connection) -> Result<bool> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![OCR_DOC_CONTEXT_BACKFILL_META_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    Ok(value.as_deref() != Some("1"))
}

/// One OCR file pending `files.doc_context` backfill: `(file_id, root_id, rel_path, ocr_texts)`.
pub type OcrDocContextBackfillItem = (seeky_core::FileId, String, String, Vec<String>);

/// OCR-transcribed files with `files.doc_context IS NULL`, together with their
/// decompressed `source = 'ocr'` passage texts in ordinal order.
pub(crate) fn files_missing_doc_context(
    conn: &Connection,
) -> Result<Vec<OcrDocContextBackfillItem>> {
    let mut statement = conn
        .prepare(
            "SELECT f.id, f.root_id, f.rel_path, p.text_zstd
             FROM files f
             JOIN passages p ON p.file_id = f.id
             WHERE f.doc_context IS NULL AND p.source = 'ocr'
             ORDER BY f.id, p.ordinal",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut grouped: Vec<(seeky_core::FileId, String, String, Vec<String>)> = Vec::new();
    for (file_id, root_id, rel_path, compressed) in rows {
        let text = crate::codec::decompress_passage(&compressed)?;
        if let Some(last) = grouped.last_mut()
            && last.0.0 == file_id
        {
            last.3.push(text);
        } else {
            grouped.push((seeky_core::FileId(file_id), root_id, rel_path, vec![text]));
        }
    }
    Ok(grouped)
}

/// Apply one-shot OCR `doc_context` backfill updates, refresh ordinal-0 FTS5
/// entries, and record the idempotent completion marker in `meta` (ADR-0081).
pub(crate) fn backfill_doc_context(
    conn: &Connection,
    updates: &[(i64, String)],
    lexical: &[i64],
    touched: &mut BTreeSet<i64>,
    deletes: &mut LexicalDeletes,
) -> Result<()> {
    for (file_id, ctx) in updates {
        if ctx.is_empty() {
            continue;
        }
        let changed = conn
            .execute(
                "UPDATE files SET doc_context = ?2 WHERE id = ?1 AND doc_context IS NULL",
                params![file_id, ctx],
            )
            .map_err(sqlite_to_store_error)?;
        if changed > 0 {
            refresh_ordinal_zero_fts(conn, *file_id, ctx, lexical, touched, deletes)?;
        }
    }
    conn.execute(
        "INSERT OR REPLACE INTO store_meta(key, value) VALUES (?1, '1')",
        params![OCR_DOC_CONTEXT_BACKFILL_META_KEY],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Merge two optional semicolon-separated `files.doc_context` strings,
/// preserving order and deduplicating identical entries (ADR-0081).
pub(crate) fn merge_doc_context(existing: Option<&str>, incoming: Option<&str>) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for source in [existing, incoming].into_iter().flatten() {
        for segment in source.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if !parts.contains(&segment) {
                parts.push(segment);
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" ; "))
    }
}

/// The passage with the ordinal 0 of a file.
fn first_passage(conn: &Connection, file_id: i64) -> Result<Option<i64>> {
    conn.query_row(
        "SELECT id FROM passages WHERE file_id = ?1 AND ordinal = 0 LIMIT 1",
        params![file_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

/// Number the passages of a file from 0 in the order (page, old ordinal), so
/// that a page which is recognized again keeps its place and a file with
/// passages has a first one (SPEC-0006-R72). Returns that one.
fn number_in_page_order(conn: &Connection, file_id: i64, chunking_id: i64) -> Result<Option<i64>> {
    let passages = conn
        .prepare_cached(
            "SELECT id, ordinal FROM passages WHERE file_id = ?1 AND chunking_id = ?2
             ORDER BY page, ordinal",
        )
        .map_err(sqlite_to_store_error)?
        .query_map(params![file_id, chunking_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    if (0..)
        .zip(&passages)
        .any(|(place, (_, ordinal))| *ordinal != place)
    {
        // Out of the way first: no negative ordinal is taken.
        conn.execute(
            "UPDATE passages SET ordinal = -1 - ordinal WHERE file_id = ?1 AND chunking_id = ?2",
            params![file_id, chunking_id],
        )
        .map_err(sqlite_to_store_error)?;
        let mut place_passage = conn
            .prepare_cached("UPDATE passages SET ordinal = ?2 WHERE id = ?1")
            .map_err(sqlite_to_store_error)?;
        for (place, (id, _)) in (0_i64..).zip(&passages) {
            place_passage
                .execute(params![id, place])
                .map_err(sqlite_to_store_error)?;
        }
    }
    Ok(passages.first().map(|(id, _)| *id))
}

/// Re-index an existing `ordinal = 0` passage in every live FTS5 table with
/// `\n<doc_context>` appended, leaving `passages.text_zstd` verbatim.
pub(crate) fn refresh_ordinal_zero_fts(
    conn: &Connection,
    file_id: i64,
    doc_context: &str,
    lexical: &[i64],
    touched: &mut BTreeSet<i64>,
    deletes: &mut LexicalDeletes,
) -> Result<()> {
    match first_passage(conn, file_id)? {
        Some(id) => rewrite_full_text(conn, id, Some(doc_context), lexical, touched, deletes),
        None => Ok(()),
    }
}

/// Write one passage's entry in every live FTS5 table again, with `doc_context`
/// after its text when it has one. A passage that is gone is left alone.
fn rewrite_full_text(
    conn: &Connection,
    passage_id: i64,
    doc_context: Option<&str>,
    lexical: &[i64],
    touched: &mut BTreeSet<i64>,
    deletes: &mut LexicalDeletes,
) -> Result<()> {
    let row: Option<Vec<u8>> = conn
        .query_row(
            "SELECT text_zstd FROM passages WHERE id = ?1",
            params![passage_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(text_zstd) = row else {
        return Ok(());
    };
    let mut text = crate::codec::decompress_passage(&text_zstd)?;
    if let Some(ctx) = doc_context {
        text.push('\n');
        text.push_str(ctx);
    }
    for instance in lexical {
        let table = db::lexical_table_name(*instance);
        deletes.before_delete(conn, *instance)?;
        conn.execute(
            &format!("DELETE FROM {table} WHERE rowid = ?1"),
            params![passage_id],
        )
        .map_err(sqlite_to_store_error)?;
        deletes.before_insert(conn, *instance)?;
        conn.execute(
            &format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)"),
            params![passage_id, text],
        )
        .map_err(sqlite_to_store_error)?;
        touched.insert(*instance);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SPEC-0009-R33: only what failed is forgotten, and only a file that lost
    /// a page is unfinished.
    #[test]
    fn a_new_reading_forgets_only_what_failed() {
        const FAILED: [u8; 32] = [0; 32];
        const READ: [u8; 32] = [7; 32];
        /// The outcome before, the pages, the outcome after, and the pages left.
        type Case = (&'static str, &'static [[u8; 32]], Option<&'static str>, i64);
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ocr_files (file_id INTEGER PRIMARY KEY, outcome TEXT NOT NULL);
             CREATE TABLE ocr_pages (file_id INTEGER NOT NULL, text_sha256 BLOB NOT NULL);",
        )
        .unwrap();
        let cases: [Case; 5] = [
            ("unavailable", &[], Some("unavailable"), 0),
            ("failed", &[], None, 0),
            ("failed", &[FAILED], Some("partial_ocred"), 0),
            ("ocred", &[READ, FAILED], Some("partial_ocred"), 1),
            ("ocred", &[READ], Some("ocred"), 1),
        ];
        for (file, (before, pages, after, left)) in (1_i64..).zip(cases) {
            conn.execute(
                "INSERT INTO ocr_files VALUES (?1, ?2)",
                params![file, before],
            )
            .unwrap();
            for page in pages {
                conn.execute("INSERT INTO ocr_pages VALUES (?1, ?2)", params![file, page])
                    .unwrap();
            }
            forget_failures(&conn, file).unwrap();
            let outcome: Option<String> = conn
                .query_row(
                    "SELECT outcome FROM ocr_files WHERE file_id = ?1",
                    params![file],
                    |row| row.get(0),
                )
                .optional()
                .unwrap();
            let kept: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM ocr_pages WHERE file_id = ?1",
                    params![file],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                (outcome.as_deref(), kept),
                (after, left),
                "{before}, {pages:?}"
            );
        }
    }
}
