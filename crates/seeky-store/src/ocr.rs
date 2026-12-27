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
use crate::writer::{LiveInstance, WriteCommand, delete_unit_vectors};
use crate::{Result, now_secs};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    Coverage, FileSignature, GenerationId, JobTrigger, Lane, NewJob, PartialReason, RelPath,
    band_for_change,
};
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
    /// Size and time of the file as it was before the pass opened it. Every
    /// page in `pages` was read from this version (SPEC-0009-R40).
    pub version: FileSignature,
    /// Page rows written or replaced.
    pub pages: Vec<OcrPageRecord>,
    /// Stored pages that are still as recorded in this version: their text
    /// stays, and they take `version`.
    pub confirmed_pages: Vec<u32>,
    /// Size and time in the row of the file when the pass started. When the row
    /// says something else now, or is gone, nothing is written. `None` checks
    /// nothing.
    pub expected_row: Option<FileSignature>,
    /// `source = 'ocr'` passages, in page order.
    pub passages: Vec<OcrPassageRecord>,
    /// Pages whose stored passages and page row go before `pages` are written.
    /// A page that the file no longer has is named only here.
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
    /// The engine that read the page.
    pub engine_id: String,
    /// Its revision.
    pub engine_revision: String,
    /// The preprocessing version of that reading.
    pub preprocessing_version: i64,
    /// The version of the file the page was read from; `None` when not known.
    pub source: Option<FileSignature>,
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
                      ORDER BY s.ordinal LIMIT 1),
                    p.engine_id, p.engine_revision, p.preprocessing_version,
                    p.source_size, p.source_modified_ns
             FROM ocr_pages p
             WHERE p.file_id = ?1
             ORDER BY p.page",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![file_id], |row| {
            let source: (Option<i64>, Option<i64>) = (row.get(9)?, row.get(10)?);
            let page = OcrPageRow {
                page: row.get(0)?,
                mean_confidence: row.get(1)?,
                raster_sha256: row.get(2)?,
                text_sha256: row.get(3)?,
                characters: row.get(4)?,
                stored_text: None,
                engine_id: row.get(6)?,
                engine_revision: row.get(7)?,
                preprocessing_version: row.get(8)?,
                source: match source {
                    (Some(size), Some(modified_ns)) => Some(FileSignature { size, modified_ns }),
                    _ => None,
                },
            };
            Ok((page, row.get::<_, Option<Vec<u8>>>(5)?))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut pages = Vec::with_capacity(rows.len());
    for (mut page, stored) in rows {
        // A passage that cannot be read hides only its own text.
        page.stored_text = stored.and_then(|compressed| {
            crate::codec::decompress_passage(&compressed)
                .inspect_err(|error| tracing::warn!(error = %error, "a page text was not read"))
                .ok()
        });
        pages.push(page);
    }
    Ok((file, pages))
}

/// Whether the file has a record of an earlier recognition.
pub(crate) fn has_record(conn: &Connection, file_id: i64) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ocr_files WHERE file_id = ?1)",
        params![file_id],
        |row| row.get(0),
    )
    .map_err(sqlite_to_store_error)
}

/// Files whose OCR text can differ from what the active engine would produce
/// from the file as it is now (SPEC-0009-R14, R20, R40, R41).
///
/// Only a file that gets the pass is one of them: its reading found pictures
/// only, or it has recognized pages and its reading found no content, there is
/// none, or, without text of its own, the reading said nothing about the file
/// (it was renamed). Of those:
///
/// - one without an OCR result;
/// - one whose outcome is `image_only` or `unavailable`, or has pages left;
/// - one read by another engine, as a whole or in one page;
/// - one with a page of another version of the file, compared by size and
///   whole second; and
/// - one with a page of a version that is not known, which failed or was read
///   before the last reading of the file was over.
///
/// A file that already has a pending semantic job in `generation` is left out,
/// so a repeated transition or a restart rewrites no pending row (R31). Before
/// schema 16 no page has a version, and no file is found (SPEC-0006-R80).
pub(crate) fn reocr_candidates(
    conn: &Connection,
    active: Option<(&str, &str, u32)>,
    generation: GenerationId,
) -> Result<Vec<(String, String)>> {
    if crate::schema::read_user_version(conn)? < crate::schema::PAGE_VERSIONS_SCHEMA {
        return Ok(Vec::new());
    }
    let (engine_id, revision, preprocessing) = active.unwrap_or(("", "", 0));
    let mut statement = conn
        .prepare(
            "SELECT f.root_id, f.rel_path
             FROM files f
             LEFT JOIN ocr_files o ON o.file_id = f.id
             LEFT JOIN jobs j
               ON j.root_id = f.root_id AND j.rel_path = f.rel_path
              AND j.lane = 'fast' AND j.generation_id = 0
             WHERE (j.last_error_kind = 'image_only'
                    OR (o.file_id IS NOT NULL
                        AND (j.id IS NULL OR j.last_error_kind = 'empty'
                             OR ((j.last_error_kind = 'vanished'
                                  OR (j.state = 'done' AND j.last_error_kind IS NULL))
                                 AND NOT EXISTS (
                                     SELECT 1 FROM passages t
                                     WHERE t.file_id = f.id AND t.source <> 'ocr')))))
               AND (o.file_id IS NULL
                    OR o.outcome IN ('image_only', 'unavailable')
                    OR (o.outcome = 'partial_ocred'
                        AND (SELECT COUNT(*) FROM ocr_pages p WHERE p.file_id = f.id) < o.pages_total)
                    OR o.engine_id <> ?1
                    OR o.engine_revision <> ?2
                    OR o.preprocessing_version <> ?3
                    OR EXISTS (
                        SELECT 1 FROM ocr_pages p
                        WHERE p.file_id = f.id
                          AND (p.engine_id <> ?1
                            OR p.engine_revision <> ?2
                            OR p.preprocessing_version <> ?3
                            OR p.source_size <> f.size
                            OR (f.modified_ns > 0
                                AND p.source_modified_ns / 1000000000
                                    <> f.modified_ns / 1000000000)
                            OR ((p.source_size IS NULL OR p.source_modified_ns IS NULL)
                                AND (p.text_sha256 = zeroblob(32)
                                     OR p.updated_at <= f.indexed_at)))))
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
/// vectors that went, per instance. A result of a file that changed since the
/// pass started is refused with `StaleJob` (SPEC-0009-R40).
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
    require_same_file(conn, commit)?;
    let Some(existing_doc_context) = existing_doc_context else {
        return Err(crate::StoreError::NotFound(seeky_core::EntityKind::File));
    };
    let effective_doc_context = dates_to_store(
        has_own_text(conn, commit.file_id)?,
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

    // 1. Remove the prior OCR text of the pages this commit replaces or
    //    records, in the rows and in every lexical copy, so the file never
    //    carries two versions of one page (SPEC-0009-R20).
    let mut replaced = commit.replaced_pages.clone();
    replaced.extend(commit.passages.iter().map(|passage| passage.page));
    replaced.extend(commit.pages.iter().map(|page| page.page));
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
    for page in &commit.replaced_pages {
        conn.execute(
            "DELETE FROM ocr_pages WHERE file_id = ?1 AND page = ?2",
            params![commit.file_id, i64::from(*page)],
        )
        .map_err(sqlite_to_store_error)?;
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
    renew_first_passages(
        conn,
        [previous_first, first].map(|id| id.filter(|id| !is_new(*id))),
        first != previous_first,
        doc_context_changed,
        first.zip(context),
        lexical,
        live,
        touched,
        outbox,
        vector_deltas,
        deletes,
    )?;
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
    for page in &commit.confirmed_pages {
        conn.execute(
            "UPDATE ocr_pages SET source_size = ?3, source_modified_ns = ?4
             WHERE file_id = ?1 AND page = ?2",
            params![
                commit.file_id,
                i64::from(*page),
                commit.version.size,
                commit.version.modified_ns
            ],
        )
        .map_err(sqlite_to_store_error)?;
    }
    for page in &commit.pages {
        conn.execute(
            "INSERT OR REPLACE INTO ocr_pages(
               file_id, page, engine_id, engine_revision, preprocessing_version,
               mean_confidence, raster_sha256, text_sha256, characters, updated_at,
               source_size, source_modified_ns
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
                updated_at,
                commit.version.size,
                commit.version.modified_ns
            ],
        )
        .map_err(sqlite_to_store_error)?;
    }

    // 4. OCR is the extraction path for an image-only file, so its coverage
    //    follows the OCR outcome. Later reads also apply this rule to rows
    //    written before this commit learned to update `file_coverage`.
    let coverage = match commit.outcome.as_str() {
        "ocred" => {
            let characters = all_characters(conn, commit.file_id)?;
            Some(Coverage {
                complete: true,
                chars_indexed: characters,
                chars_total: Some(characters),
                pages_indexed: commit.pages_total,
                pages_total: Some(commit.pages_total),
                reason: None,
                next_char: None,
                next_page: None,
            })
        }
        "partial_ocred" => {
            let (pages_committed, characters) = pages_of_this_reading(conn, commit)?;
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

/// Refuse a result that was read from a file which the index has since replaced
/// or dropped. A row that has reached, meanwhile, the version that the pass read
/// from the disk is no replacement: the file did not change, and the result is of
/// it. It is refused all the same when that version has a text of its own, which
/// the result would repeat.
fn require_same_file(conn: &Connection, commit: &OcrCommit) -> Result<()> {
    let Some(expected) = commit.expected_row else {
        return Ok(());
    };
    let row = db::file_signature(conn, commit.file_id)?;
    if row == Some(expected)
        || (row == Some(commit.version) && !has_own_text(conn, commit.file_id)?)
    {
        Ok(())
    } else {
        Err(crate::StoreError::StaleJob)
    }
}

/// Whether the file has passages that are not recognized text.
pub(crate) fn has_own_text(conn: &Connection, file_id: i64) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM passages WHERE file_id = ?1 AND source <> 'ocr')",
        params![file_id],
        |row| row.get(0),
    )
    .map_err(sqlite_to_store_error)
}

fn all_characters(conn: &Connection, file_id: i64) -> Result<u64> {
    let characters: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(characters), 0) FROM ocr_pages WHERE file_id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    Ok(u64::try_from(characters).unwrap_or(0))
}

/// The pages of this commit's engine and version of the file, and their
/// characters.
fn pages_of_this_reading(conn: &Connection, commit: &OcrCommit) -> Result<(u32, u64)> {
    let (pages, characters): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(characters), 0) FROM ocr_pages
             WHERE file_id = ?1 AND engine_id = ?2 AND engine_revision = ?3
               AND preprocessing_version = ?4 AND source_size = ?5
               AND source_modified_ns = ?6",
            params![
                commit.file_id,
                commit.engine_id,
                commit.engine_revision,
                i64::from(commit.preprocessing_version),
                commit.version.size,
                commit.version.modified_ns
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(sqlite_to_store_error)?;
    Ok((
        u32::try_from(pages).unwrap_or(u32::MAX),
        u64::try_from(characters).unwrap_or(0),
    ))
}

/// A scan has the dates of the pages that it has now; the dates of a file with
/// text of its own are added to (SPEC-0006-R56).
fn dates_to_store(own_text: bool, stored: Option<&str>, of_pages: Option<&str>) -> Option<String> {
    merge_doc_context(stored.filter(|_| own_text), of_pages)
}

/// The first passage is indexed and embedded in its own way, with the context
/// of its file. One of `[previous, now]` that was here before and takes or
/// leaves that place, or gets another context, loses its vector and gets its
/// row in the full text again; the semantic lane embeds each passage that has
/// no vector. `context` is that of the passage that is first now. Returns
/// whether a passage was made again.
#[allow(clippy::too_many_arguments)]
fn renew_first_passages(
    conn: &Connection,
    [previous, now]: [Option<i64>; 2],
    moved: bool,
    context_changed: bool,
    context: Option<(i64, &str)>,
    lexical: &[i64],
    live: &[LiveInstance],
    touched: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    vector_deltas: &mut BTreeMap<i64, i64>,
    deletes: &mut LexicalDeletes,
) -> Result<bool> {
    let stale = if moved {
        [previous, now]
    } else {
        [now.filter(|_| context_changed), None]
    };
    for id in stale.into_iter().flatten() {
        delete_unit_vectors(
            conn,
            UnitKind::Passage,
            id,
            live,
            touched,
            outbox,
            vector_deltas,
        )?;
        let context = context
            .filter(|(first, _)| *first == id)
            .map(|(_, context)| context);
        rewrite_full_text(conn, id, context, lexical, touched, deletes)?;
    }
    Ok(stale.iter().any(Option::is_some))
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

/// Meta key marking that the dates of the recognized documents of an existing
/// database are made (SPEC-0006-R56). The key of the first backfill of
/// ADR-0081, `ocr_doc_context_backfilled_v1`, is not asked for any more: this
/// one does its work again over every recognized document.
pub const OCR_DOC_CONTEXT_BACKFILL_META_KEY: &str = "ocr_doc_context_backfilled_v2";

/// Whether the one-shot repair of the dates still needs to run.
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

/// The files that a recognition has a record of.
pub(crate) fn recognized_files(conn: &Connection) -> Result<Vec<i64>> {
    conn.prepare("SELECT file_id FROM ocr_files ORDER BY file_id")
        .and_then(|mut statement| statement.query_map([], |row| row.get(0))?.collect())
        .map_err(sqlite_to_store_error)
}

/// What the repair of dates read of a file. It writes only while this holds:
/// the id of a passage is never used again, so the same ids are the same texts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DatesRead {
    doc_context: Option<String>,
    passages: Vec<i64>,
}

fn dates_read(conn: &Connection, file_id: i64) -> Result<Option<DatesRead>> {
    let doc_context: Option<Option<String>> = conn
        .query_row(
            "SELECT doc_context FROM files WHERE id = ?1",
            params![file_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(doc_context) = doc_context else {
        return Ok(None);
    };
    let passages = conn
        .prepare_cached("SELECT id FROM passages WHERE file_id = ?1 ORDER BY ordinal")
        .and_then(|mut statement| {
            statement
                .query_map(params![file_id], |row| row.get(0))?
                .collect()
        })
        .map_err(sqlite_to_store_error)?;
    Ok(Some(DatesRead {
        doc_context,
        passages,
    }))
}

/// One recognized document as the repair of dates reads it.
pub(crate) struct StoredDates {
    read: DatesRead,
    own_text: bool,
    has_first: bool,
    /// The recognized text, in the order of the pages.
    recognized: Vec<OcrPassageRecord>,
}

/// `None` for a file without recognized text.
pub(crate) fn stored_dates(conn: &Connection, file_id: i64) -> Result<Option<StoredDates>> {
    let rows = conn
        .prepare_cached(
            "SELECT page, text_zstd FROM passages WHERE file_id = ?1 AND source = 'ocr'
             ORDER BY page, ordinal",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![file_id], |row| {
                    Ok((row.get::<_, u32>(0)?, row.get::<_, Vec<u8>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(sqlite_to_store_error)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let recognized = rows
        .into_iter()
        .map(|(page, text)| {
            Ok(OcrPassageRecord {
                page,
                text: crate::codec::decompress_passage(&text)?,
            })
        })
        .collect::<Result<_>>();
    // Such a file has had its turn: a later start cannot read it either.
    let recognized = match recognized {
        Ok(recognized) => recognized,
        Err(error) => {
            tracing::warn!(error = %error, "the dates of a document were not repaired");
            return Ok(None);
        }
    };
    let Some(read) = dates_read(conn, file_id)? else {
        return Ok(None);
    };
    Ok(Some(StoredDates {
        read,
        own_text: has_own_text(conn, file_id)?,
        has_first: first_passage(conn, file_id)?.is_some(),
        recognized,
    }))
}

/// New dates for one file, made from what was read of it.
#[derive(Clone, Debug)]
pub struct OcrDocContextRepair {
    file_id: i64,
    read: DatesRead,
    of_pages: Option<String>,
}

impl OcrDocContextRepair {
    pub(crate) fn file_id(&self) -> i64 {
        self.file_id
    }
}

/// Store the dates of one recognized document and number its passages when it
/// has no first one, unless a commit came in between. Returns the job that
/// embeds a first passage again.
#[allow(clippy::too_many_arguments)]
pub(crate) fn repair_doc_context(
    conn: &Connection,
    repair: &OcrDocContextRepair,
    lexical: &[i64],
    live: &[LiveInstance],
    touched: &mut BTreeSet<i64>,
    outbox: &mut Vec<(i64, UnitKind, i64, &'static str)>,
    vector_deltas: &mut BTreeMap<i64, i64>,
    deletes: &mut LexicalDeletes,
) -> Result<Option<NewJob>> {
    let file_id = repair.file_id;
    if dates_read(conn, file_id)?.as_ref() != Some(&repair.read) {
        return Ok(None);
    }
    let stored = repair.read.doc_context.as_deref();
    let dates = dates_to_store(
        has_own_text(conn, file_id)?,
        stored,
        repair.of_pages.as_deref(),
    );
    let changed = dates.as_deref() != stored;
    if changed {
        conn.execute(
            "UPDATE files SET doc_context = ?2 WHERE id = ?1",
            params![file_id, dates.as_deref()],
        )
        .map_err(sqlite_to_store_error)?;
    }
    let previous_first = first_passage(conn, file_id)?;
    let first = match previous_first {
        Some(id) => Some(id),
        None => {
            let chunking_id = active_text_chunking(conn)?;
            let first = number_in_page_order(conn, file_id, chunking_id)?;
            // The identity follows the order of the passages (SPEC-0006-R71).
            db::write_passage_identity(conn, chunking_id, file_id)?;
            first
        }
    };
    let renewed = renew_first_passages(
        conn,
        [previous_first, first],
        first != previous_first,
        changed,
        first.zip(dates.as_deref()),
        lexical,
        live,
        touched,
        outbox,
        vector_deltas,
        deletes,
    )?;
    if renewed {
        embed_again(conn, file_id)
    } else {
        Ok(None)
    }
}

/// The job that embeds what a file lacks in the live text generation, when
/// there is one that embeds.
fn embed_again(conn: &Connection, file_id: i64) -> Result<Option<NewJob>> {
    let now_ms = crate::schema::now_ms();
    conn.query_row(
        "SELECT f.root_id, f.rel_path, g.id FROM files f, generations g
         WHERE f.id = ?1 AND g.channel_id = 'text' AND g.state = 'active'
           AND g.space_key IS NOT NULL",
        params![file_id],
        |row| {
            Ok(NewJob {
                root_id: row.get(0)?,
                rel_path: RelPath(row.get(1)?),
                lane: Lane::Semantic,
                trigger: JobTrigger::OcrBackfill,
                priority: band_for_change(JobTrigger::OcrBackfill, now_ms, None, None),
                generation: GenerationId(row.get(2)?),
                enqueued_at_ms: now_ms,
            })
        },
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

pub(crate) fn mark_doc_context_repaired(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO store_meta(key, value) VALUES (?1, '1')",
        params![OCR_DOC_CONTEXT_BACKFILL_META_KEY],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

impl crate::Store {
    /// Make the dates of every recognized document once more from its stored
    /// text, as a commit makes them (SPEC-0006-R56). No file is opened, one
    /// file is read and written at a time, and `dates` gives the dates of the
    /// passages of one. The work is marked done only when every file had its
    /// turn, so after an exit (`stop`) or an error the next start goes on.
    /// Returns how many files were written.
    pub fn repair_ocr_doc_context(
        &self,
        stop: impl Fn() -> bool,
        mut dates: impl FnMut(&[OcrPassageRecord]) -> Option<String>,
    ) -> Result<usize> {
        let files = {
            let snapshot = self.read()?;
            if !snapshot.ocr_doc_context_backfill_needed()? {
                return Ok(0);
            }
            snapshot.ocr_recognized_files()?
        };
        let mut written = 0;
        let mut failed = None;
        for file_id in files {
            if stop() {
                return Ok(written);
            }
            match self.repair_doc_context_of(file_id, &mut dates) {
                Ok(wrote) => written += usize::from(wrote),
                Err(error) => failed = Some(error),
            }
        }
        if let Some(error) = failed {
            return Err(error);
        }
        self.writer()
            .submit(WriteCommand::MarkOcrDocContextRepaired)?
            .wait()?;
        Ok(written)
    }

    fn repair_doc_context_of(
        &self,
        file_id: i64,
        dates: &mut impl FnMut(&[OcrPassageRecord]) -> Option<String>,
    ) -> Result<bool> {
        let Some(stored) = self.read()?.ocr_stored_dates(file_id)? else {
            return Ok(false);
        };
        let of_pages = dates(&stored.recognized);
        let kept = stored.read.doc_context.as_deref();
        let wanted = dates_to_store(stored.own_text, kept, of_pages.as_deref());
        if stored.has_first && wanted.as_deref() == kept {
            return Ok(false);
        }
        let repair = OcrDocContextRepair {
            file_id,
            read: stored.read,
            of_pages,
        };
        self.writer()
            .submit(WriteCommand::RepairOcrDocContext(Box::new(repair)))?
            .wait()?;
        Ok(true)
    }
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

/// Write one passage's entry in every live FTS5 table again, with `doc_context`
/// after its text when it has one. A passage that is gone, or whose text cannot
/// be read, is left alone, so that the rest of the file can still be written.
fn rewrite_full_text(
    conn: &Connection,
    passage_id: i64,
    doc_context: Option<&str>,
    lexical: &[i64],
    touched: &mut BTreeSet<i64>,
    deletes: &mut LexicalDeletes,
) -> Result<()> {
    let text_zstd: Option<Vec<u8>> = conn
        .query_row(
            "SELECT text_zstd FROM passages WHERE id = ?1",
            params![passage_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(text_zstd) = text_zstd else {
        return Ok(());
    };
    let Ok(mut text) = crate::codec::decompress_passage(&text_zstd) else {
        return Ok(());
    };
    if let Some(doc_context) = doc_context {
        text.push('\n');
        text.push_str(doc_context);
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
