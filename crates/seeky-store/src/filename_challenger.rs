//! Filename/path index challengers for the WP-2.8 bake-off, behind the
//! off-by-default `filename-challenger` feature.
//!
//! The as-built filename channel is a substring match of folded query terms
//! against the folded `files.title` and `files.path` (NFC, Unicode lowercase,
//! diacritics removed, in Rust; SPEC-0006-R45), ordered by the as-built key
//! (`modified` whole seconds descending, then title, then id; SPEC-0006-R23,
//! decision log D-0006). It is fast, transactional with the metadata commit,
//! and ranks by recency, not by how well a file matches. This module holds the
//! three challengers the WP-2.8 brief names, all behind the SPEC-0006
//! section 4.4 [`FilenameIndex`] trait:
//!
//! - [`Fts5FilenameIndex`]: an FTS5 field index over `title` and `rel_path`
//!   with the deployed `unicode61 remove_diacritics 2` tokenizer, ranked by
//!   BM25.
//! - [`FstFilenameIndex`]: an `fst` term dictionary with prefix enumeration
//!   and an `fst` Levenshtein automaton for bounded fuzzy matching.
//! - [`TrigramFilenameIndex`]: our own in-memory trigram table with substring
//!   verification and a nucleo-class subsequence pass for short or fuzzy
//!   terms.
//!
//! Every challenger folds case and diacritics, splits a query into the same
//! terms the as-built matcher uses (alphanumeric runs of at least two
//! characters, deduplicated in first-seen order), and ends its ranking with
//! the as-built key, so a tie keeps the whole-second order the smoke gate pins.
//! None of them is registered in [`crate::IndexBackends`]: no default path can
//! select one before an accepted ADR names it (ADR-0020, ADR-0029).
//!
//! [`FileChange`] carries no `modified` field, so the trait's `apply` records
//! only what it has (id, title, path) and preserves a recency already known
//! for that id; [`FilenameDocument`] is the richer input the bake-off driver
//! and any adopting writer use. That gap is reported, not worked around by
//! changing an accepted trait.

use fst::{IntoStreamer, Streamer};
use rusqlite::Connection;
use seeky_core::{
    BackendDescriptor, ChangeSeq, FileChange, FileId, FileSet, FilenameIndex, FilenameIndexWriter,
    FilenameQuery, IndexError, IndexKind, Scored, UnitFilter,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Backend name of the FTS5 field challenger.
pub const FTS5_FILENAME: &str = "fts5-filename";
/// Backend name of the `fst` term-dictionary challenger.
pub const FST_FILENAME: &str = "fst-filename";
/// Backend name of the in-memory trigram challenger.
pub const TRIGRAM_FILENAME: &str = "trigram-filename";

/// Records the highest applied change, as the external components do.
const APPLIED_FILE: &str = "applied_through";
/// Sidecar of the file metadata the in-memory challengers keep.
const ROWS_FILE: &str = "rows.bin";
/// FST term dictionary.
const TERMS_FILE: &str = "terms.fst";
/// Posting lists of the FST dictionary, in key order.
const POSTINGS_FILE: &str = "postings.bin";
/// Trigram posting lists plus the folded texts they index.
const TRIGRAM_FILE: &str = "trigram.bin";
/// SQLite database of the FTS5 field challenger.
const FTS5_FILE: &str = "filename.db";
/// Candidates fetched beyond `limit` so equal BM25 scores can be ordered by
/// the as-built key instead of by whatever row the scan happened to reach first.
const OVERFETCH: usize = 64;
/// Levenshtein distance the `fst` candidate edits by default.
pub const DEFAULT_MAX_DISTANCE: u8 = 1;

/// One file as a filename index holds it.
///
/// `modified` is the file's whole-second modification time — the unit the PoC
/// order uses, so two files written in the same second keep their title order
/// even when their nanosecond timestamps differ (decision log D-0006).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilenameDocument {
    /// Internal file identifier.
    pub file: FileId,
    /// Display title (usually the file stem).
    pub title: String,
    /// Root-relative path with `/` separators.
    pub rel_path: String,
    /// Modification time in whole UTC seconds.
    pub modified: i64,
}

impl FilenameDocument {
    /// The text this index matches on: title, then the relative path.
    #[must_use]
    pub fn folded(&self) -> String {
        format!("{} {}", fold(&self.title), fold(&self.rel_path))
    }
}

/// The PoC order of two candidates whose scores are equal.
///
/// `modified` seconds descending, then title ascending, then id ascending
/// (SPEC-0006-R23). Every challenger ends its comparator with this, so an
/// equal-scoring result keeps the order the WP-1.8 smoke gate pins.
fn poc_order(left: (i64, &str, i64), right: (i64, &str, i64)) -> Ordering {
    right
        .0
        .cmp(&left.0)
        .then_with(|| left.1.cmp(right.1))
        .then_with(|| left.2.cmp(&right.2))
}

/// Lowercase and fold the diacritics of `text`.
///
/// The as-built matcher lowercases inside SQLite, which folds ASCII only, so
/// `relatorio` does not match `Relatório`. Folding both sides is the
/// challengers' answer; the languages covered are the launch ones (pt, en)
/// plus the common Latin accents of the evaluation corpus, and non-Latin
/// scripts are lowercased but otherwise untouched (P5: no silent language
/// regression, so a script this function does not know is a no-op rather than
/// a wrong match).
#[must_use]
pub fn fold(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' | 'Å' => {
                'a'
            }
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            'ý' | 'ÿ' | 'Ý' => 'y',
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// The folded terms of one query, in first-seen order.
///
/// Same split rule as [`crate::db::filename_terms`]: non-alphanumeric runs
/// separate terms, a term needs at least two characters, and duplicates are
/// dropped. Folding happens before the length test so an accented two-letter
/// term is not lost.
#[must_use]
pub fn filename_query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for token in fold(query).split(|character: char| !character.is_alphanumeric()) {
        let term = token.trim();
        if term.chars().count() >= 2 && !terms.iter().any(|seen| seen == term) {
            terms.push(term.to_string());
        }
    }
    terms
}

/// Rank candidates by score, with the as-built key as the tie-break.
///
/// `documents` is indexed by the candidate's document index; `filter` is
/// applied before the cap, which is what makes the in-memory challengers
/// declare push-down (SPEC-0006-R22).
fn rank(
    scored: Vec<(usize, f32)>,
    documents: &[FilenameDocument],
    filter: Option<&FileSet>,
    limit: usize,
) -> Vec<Scored<FileId>> {
    let mut candidates: Vec<(usize, f32)> = scored
        .into_iter()
        .filter(|(index, score)| {
            score.is_finite()
                && documents.get(*index).is_some_and(|document| {
                    filter.is_none_or(|files| files.contains(document.file))
                })
        })
        .collect();
    candidates.sort_by(|left, right| {
        right.1.total_cmp(&left.1).then_with(|| {
            match (documents.get(left.0), documents.get(right.0)) {
                (Some(a), Some(b)) => poc_order(
                    (a.modified, a.title.as_str(), a.file.0),
                    (b.modified, b.title.as_str(), b.file.0),
                ),
                _ => Ordering::Equal,
            }
        })
    });
    candidates.truncate(limit);
    candidates
        .into_iter()
        .filter_map(|(index, score)| {
            documents.get(index).map(|document| Scored {
                unit: document.file,
                score,
            })
        })
        .collect()
}

fn files_of(filter: UnitFilter<'_>) -> Option<&FileSet> {
    match filter {
        UnitFilter::All => None,
        UnitFilter::Files(files) => Some(files),
    }
}

fn descriptor_for(backend: &'static str, build_key: impl Into<String>) -> BackendDescriptor {
    BackendDescriptor {
        kind: IndexKind::Filename,
        backend,
        backend_version: 1,
        build_key: build_key.into(),
        // The allowed-file set is applied before the candidate cap in every
        // challenger (SPEC-0006-R22).
        supports_pushdown: true,
    }
}

fn read_applied(dir: &Path) -> ChangeSeq {
    std::fs::read_to_string(dir.join(APPLIED_FILE))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .map_or(ChangeSeq(0), ChangeSeq)
}

fn write_applied(dir: &Path, through: ChangeSeq) -> Result<(), IndexError> {
    let temporary = dir.join(format!("{APPLIED_FILE}.tmp"));
    std::fs::write(&temporary, through.0.to_string())
        .map_err(|error| IndexError::Io(error.kind()))?;
    std::fs::rename(&temporary, dir.join(APPLIED_FILE))
        .map_err(|error| IndexError::Io(error.kind()))
}

/// Bytes of every regular file under `dir`.
#[must_use]
pub fn directory_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        match entry.metadata() {
            Ok(metadata) if metadata.is_dir() => total += directory_bytes(&entry.path()),
            Ok(metadata) => total += metadata.len(),
            Err(_) => {}
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Sidecar encoding shared by the in-memory challengers
// ---------------------------------------------------------------------------

fn write_rows(dir: &Path, documents: &[FilenameDocument]) -> Result<(), IndexError> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, documents.len());
    for document in documents {
        bytes.extend_from_slice(&document.file.0.to_le_bytes());
        bytes.extend_from_slice(&document.modified.to_le_bytes());
        push_str(&mut bytes, &document.title)?;
        push_str(&mut bytes, &document.rel_path)?;
    }
    std::fs::write(dir.join(ROWS_FILE), bytes).map_err(|error| IndexError::Io(error.kind()))
}

fn read_rows(dir: &Path) -> Result<Vec<FilenameDocument>, IndexError> {
    let corrupt = || IndexError::Corrupt {
        kind: IndexKind::Filename,
    };
    let bytes = std::fs::read(dir.join(ROWS_FILE)).map_err(|error| IndexError::Io(error.kind()))?;
    let mut cursor = Cursor::new(&bytes);
    let count = cursor.u32().ok_or_else(corrupt)?;
    let mut documents = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let file = cursor.i64().ok_or_else(corrupt)?;
        let modified = cursor.i64().ok_or_else(corrupt)?;
        let title = cursor.text().ok_or_else(corrupt)?;
        let rel_path = cursor.text().ok_or_else(corrupt)?;
        documents.push(FilenameDocument {
            file: FileId(file),
            title,
            rel_path,
            modified,
        });
    }
    Ok(documents)
}

fn push_u32(bytes: &mut Vec<u8>, value: usize) {
    bytes.extend_from_slice(&u32::try_from(value).unwrap_or(u32::MAX).to_le_bytes());
}

fn push_str(bytes: &mut Vec<u8>, value: &str) -> Result<(), IndexError> {
    push_u32(bytes, value.len());
    bytes.extend_from_slice(value.as_bytes());
    Ok(())
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let slice = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.take(8)
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .map(i64::from_le_bytes)
    }

    fn text(&mut self) -> Option<String> {
        let length = self.u32()? as usize;
        self.take(length)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .map(str::to_string)
    }
}

/// The candidate list of one query, in document order before ranking.
fn scored_documents(
    map: BTreeMap<usize, f32>,
    documents: &[FilenameDocument],
) -> Vec<(usize, f32)> {
    let mut scored: Vec<(usize, f32)> = map.into_iter().collect();
    scored.retain(|(index, _)| *index < documents.len());
    scored
}

// ---------------------------------------------------------------------------
// FTS5 field challenger
// ---------------------------------------------------------------------------

/// A read handle on an FTS5 field index over titles and relative paths.
///
/// The index lives in its own SQLite file inside the component directory (an
/// external component under SPEC-0006-R17), so it can be measured, dropped,
/// and rebuilt without touching the source-of-truth database.
pub struct Fts5FilenameIndex {
    connection: Mutex<Connection>,
    descriptor: BackendDescriptor,
    directory: PathBuf,
}

/// The write handle of one FTS5 field index.
pub struct Fts5FilenameBuilder {
    connection: Connection,
    directory: PathBuf,
    applied: ChangeSeq,
}

/// Create the tables of one FTS5 field index.
///
/// `filename_docs` is the external content table of `filename_fts`, so one row
/// carries the metadata the PoC tie-break needs and FTS5 sees the same text
/// without a second copy.
fn create_schema(connection: &Connection) -> Result<(), IndexError> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS filename_docs(
               rowid INTEGER PRIMARY KEY,
               file_id INTEGER NOT NULL UNIQUE,
               title TEXT NOT NULL,
               rel_path TEXT NOT NULL,
               modified INTEGER NOT NULL
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS filename_fts USING fts5(
               title, rel_path,
               content='filename_docs', content_rowid='rowid',
               tokenize='unicode61 remove_diacritics 2'
             );",
        )
        .map_err(|error| IndexError::Backend {
            backend: FTS5_FILENAME,
            code: error.sqlite_error_code().map_or(1, |code| code as i32),
        })
}

fn fts5_expression(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    Some(
        terms
            .iter()
            .map(|term| format!("\"{term}\"*"))
            .collect::<Vec<_>>()
            .join(" OR "),
    )
}

impl Fts5FilenameBuilder {
    /// Create or open the component directory and make it writable.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the directory or the database cannot be opened.
    pub fn open(dir: &Path) -> Result<Self, IndexError> {
        std::fs::create_dir_all(dir).map_err(|error| IndexError::Io(error.kind()))?;
        let connection =
            Connection::open(dir.join(FTS5_FILE)).map_err(|error| IndexError::Backend {
                backend: FTS5_FILENAME,
                code: error.sqlite_error_code().map_or(1, |code| code as i32),
            })?;
        create_schema(&connection)?;
        let applied = read_applied(dir);
        Ok(Self {
            connection,
            directory: dir.to_path_buf(),
            applied,
        })
    }

    /// Byte size of the component, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }
}

impl FilenameIndexWriter for Fts5FilenameBuilder {
    fn apply(&mut self, changes: &[FileChange<'_>]) -> Result<(), IndexError> {
        for change in changes {
            match change {
                FileChange::Upsert {
                    id,
                    title,
                    rel_path,
                } => {
                    // `modified` is not part of `FileChange`; keep a recency
                    // already known for this id so a rename does not reset it.
                    self.connection
                        .execute(
                            "INSERT INTO filename_docs(file_id, title, rel_path, modified)
                             VALUES (?1, ?2, ?3, 0)
                             ON CONFLICT(file_id) DO UPDATE SET
                               title = excluded.title, rel_path = excluded.rel_path",
                            rusqlite::params![id.0, title, rel_path],
                        )
                        .map_err(|error| IndexError::Backend {
                            backend: FTS5_FILENAME,
                            code: error.sqlite_error_code().map_or(1, |code| code as i32),
                        })?;
                }
                FileChange::Delete { id } => {
                    self.connection
                        .execute(
                            "DELETE FROM filename_docs WHERE file_id = ?1",
                            rusqlite::params![id.0],
                        )
                        .map_err(|error| IndexError::Backend {
                            backend: FTS5_FILENAME,
                            code: error.sqlite_error_code().map_or(1, |code| code as i32),
                        })?;
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError> {
        // One rebuild is cheaper than a trigger per row and keeps the content
        // table and the FTS5 shadow tables in step (the external-component
        // shape of SPEC-0006-R17).
        self.connection
            .execute(
                "INSERT INTO filename_fts(filename_fts) VALUES('rebuild')",
                [],
            )
            .map_err(|error| IndexError::Backend {
                backend: FTS5_FILENAME,
                code: error.sqlite_error_code().map_or(1, |code| code as i32),
            })?;
        write_applied(&self.directory, through)?;
        self.applied = through;
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.applied
    }
}

impl Fts5FilenameBuilder {
    /// Upsert documents that carry their recency, the bake-off input.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when a row cannot be written.
    pub fn apply_documents(&mut self, documents: &[FilenameDocument]) -> Result<(), IndexError> {
        for document in documents {
            self.connection
                .execute(
                    "INSERT INTO filename_docs(file_id, title, rel_path, modified)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(file_id) DO UPDATE SET
                       title = excluded.title,
                       rel_path = excluded.rel_path,
                       modified = excluded.modified",
                    rusqlite::params![
                        document.file.0,
                        document.title,
                        document.rel_path,
                        document.modified
                    ],
                )
                .map_err(|error| IndexError::Backend {
                    backend: FTS5_FILENAME,
                    code: error.sqlite_error_code().map_or(1, |code| code as i32),
                })?;
        }
        Ok(())
    }
}

impl Fts5FilenameIndex {
    /// Open an existing component directory read-only.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the database cannot be opened.
    pub fn open(dir: &Path, build_key: impl Into<String>) -> Result<Self, IndexError> {
        let connection = Connection::open_with_flags(
            dir.join(FTS5_FILE),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|error| IndexError::Backend {
            backend: FTS5_FILENAME,
            code: error.sqlite_error_code().map_or(1, |code| code as i32),
        })?;
        Ok(Self {
            connection: Mutex::new(connection),
            descriptor: descriptor_for(FTS5_FILENAME, build_key),
            directory: dir.to_path_buf(),
        })
    }

    /// Byte size of the component, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }
}

impl FilenameIndex for Fts5FilenameIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<FileId>>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let Some(expression) = fts5_expression(&filename_query_terms(&query.text)) else {
            return Ok(Vec::new());
        };
        let mut sql = String::from(
            "SELECT d.file_id, d.title, d.modified, bm25(filename_fts)
             FROM filename_fts JOIN filename_docs d ON d.rowid = filename_fts.rowid
             WHERE filename_fts MATCH ?1",
        );
        let mut values: Vec<rusqlite::types::Value> =
            vec![rusqlite::types::Value::Text(expression)];
        if let Some(files) = files {
            sql.push_str(" AND d.file_id IN (");
            for (index, file) in files.ids().iter().enumerate() {
                if index > 0 {
                    sql.push(',');
                }
                sql.push('?');
                values.push(rusqlite::types::Value::Integer(file.0));
            }
            sql.push(')');
        }
        // Deterministic fetch order; the PoC tie-break is applied below.
        sql.push_str(" ORDER BY 4, d.file_id LIMIT ?");
        values.push(rusqlite::types::Value::Integer(
            limit.saturating_add(OVERFETCH) as i64,
        ));

        let guard = self
            .connection
            .lock()
            .map_err(|_| IndexError::Unavailable {
                kind: IndexKind::Filename,
            })?;
        let mut statement = guard.prepare(&sql).map_err(|error| IndexError::Backend {
            backend: FTS5_FILENAME,
            code: error.sqlite_error_code().map_or(1, |code| code as i32),
        })?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, f64>(3)?,
                ))
            })
            .map_err(|error| IndexError::Backend {
                backend: FTS5_FILENAME,
                code: error.sqlite_error_code().map_or(1, |code| code as i32),
            })?;
        let mut hits: Vec<(i64, String, i64, f32)> = Vec::new();
        for row in rows {
            let (file, title, modified, score) = row.map_err(|error| IndexError::Backend {
                backend: FTS5_FILENAME,
                code: error.sqlite_error_code().map_or(1, |code| code as i32),
            })?;
            // `bm25()` is smaller when better; the trait wants higher.
            hits.push((file, title, modified, -(score as f32)));
        }
        hits.sort_by(|left, right| {
            right.3.total_cmp(&left.3).then_with(|| {
                poc_order(
                    (left.2, left.1.as_str(), left.0),
                    (right.2, right.1.as_str(), right.0),
                )
            })
        });
        hits.truncate(limit);
        Ok(hits
            .into_iter()
            .map(|(file, _, _, score)| Scored {
                unit: FileId(file),
                score,
            })
            .collect())
    }
}

// ---------------------------------------------------------------------------
// fst term-dictionary challenger
// ---------------------------------------------------------------------------

/// A read handle on an `fst` term dictionary with prefix and Levenshtein
/// matching.
pub struct FstFilenameIndex {
    terms: fst::Map<Vec<u8>>,
    postings: Vec<Vec<u32>>,
    documents: Vec<FilenameDocument>,
    descriptor: BackendDescriptor,
    max_distance: u8,
    directory: PathBuf,
}

/// The write handle of one `fst` term dictionary.
pub struct FstFilenameBuilder {
    documents: BTreeMap<i64, FilenameDocument>,
    directory: PathBuf,
    applied: ChangeSeq,
    max_distance: u8,
}

impl FstFilenameBuilder {
    /// Create or open the component directory.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the directory cannot be created or an existing
    /// sidecar is unreadable.
    pub fn open(dir: &Path, max_distance: u8) -> Result<Self, IndexError> {
        std::fs::create_dir_all(dir).map_err(|error| IndexError::Io(error.kind()))?;
        let mut documents = BTreeMap::new();
        if dir.join(ROWS_FILE).is_file() {
            for document in read_rows(dir)? {
                documents.insert(document.file.0, document);
            }
        }
        Ok(Self {
            documents,
            directory: dir.to_path_buf(),
            applied: read_applied(dir),
            max_distance,
        })
    }

    /// The edit distance this dictionary matches within.
    #[must_use]
    pub fn max_distance(&self) -> u8 {
        self.max_distance
    }

    /// Byte size of the component, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }

    /// Number of indexed files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    /// Whether the dictionary holds no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }
}

impl FilenameIndexWriter for FstFilenameBuilder {
    fn apply(&mut self, changes: &[FileChange<'_>]) -> Result<(), IndexError> {
        for change in changes {
            match change {
                FileChange::Upsert {
                    id,
                    title,
                    rel_path,
                } => {
                    let modified = self
                        .documents
                        .get(&id.0)
                        .map_or(0, |document| document.modified);
                    self.documents.insert(
                        id.0,
                        FilenameDocument {
                            file: *id,
                            title: (*title).to_string(),
                            rel_path: (*rel_path).to_string(),
                            modified,
                        },
                    );
                }
                FileChange::Delete { id } => {
                    self.documents.remove(&id.0);
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError> {
        let documents: Vec<FilenameDocument> = self.documents.values().cloned().collect();
        let (terms, postings) = term_dictionary(&documents);
        let mut builder = fst::MapBuilder::memory();
        for (key, value) in &terms {
            builder
                .insert(key.as_bytes(), *value)
                .map_err(|_| IndexError::Backend {
                    backend: FST_FILENAME,
                    code: 2,
                })?;
        }
        let bytes = builder.into_inner().map_err(|_| IndexError::Backend {
            backend: FST_FILENAME,
            code: 3,
        })?;
        std::fs::write(self.directory.join(TERMS_FILE), bytes)
            .map_err(|error| IndexError::Io(error.kind()))?;
        std::fs::write(
            self.directory.join(POSTINGS_FILE),
            encode_postings(&postings),
        )
        .map_err(|error| IndexError::Io(error.kind()))?;
        write_rows(&self.directory, &documents)?;
        write_applied(&self.directory, through)?;
        self.applied = through;
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.applied
    }
}

impl FstFilenameBuilder {
    /// Upsert documents that carry their recency, the bake-off input.
    ///
    /// # Errors
    ///
    /// Never in this implementation; the signature matches the other builders
    /// so a driver can treat them alike.
    pub fn apply_documents(&mut self, documents: &[FilenameDocument]) -> Result<(), IndexError> {
        for document in documents {
            self.documents.insert(document.file.0, document.clone());
        }
        Ok(())
    }
}

impl FstFilenameIndex {
    /// Open an existing component directory.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when a sidecar is missing, unreadable, or corrupt.
    pub fn open(
        dir: &Path,
        build_key: impl Into<String>,
        max_distance: u8,
    ) -> Result<Self, IndexError> {
        let corrupt = || IndexError::Corrupt {
            kind: IndexKind::Filename,
        };
        let terms = fst::Map::new(
            std::fs::read(dir.join(TERMS_FILE)).map_err(|error| IndexError::Io(error.kind()))?,
        )
        .map_err(|_| corrupt())?;
        let postings = decode_postings(
            &std::fs::read(dir.join(POSTINGS_FILE))
                .map_err(|error| IndexError::Io(error.kind()))?,
        )?;
        Ok(Self {
            terms,
            postings,
            documents: read_rows(dir)?,
            descriptor: descriptor_for(FST_FILENAME, build_key),
            max_distance,
            directory: dir.to_path_buf(),
        })
    }

    /// The edit distance this instance matches within.
    #[must_use]
    pub fn max_distance(&self) -> u8 {
        self.max_distance
    }

    /// Byte size of the component, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }

    /// Every term that starts with `prefix`, with its document indices.
    fn prefix_postings(&self, prefix: &str) -> Vec<(String, u64)> {
        let mut found = Vec::new();
        let mut stream = self.terms.range().ge(prefix.as_bytes()).into_stream();
        while let Some((key, value)) = stream.next() {
            let Ok(term) = std::str::from_utf8(key) else {
                break;
            };
            if !term.starts_with(prefix) {
                break;
            }
            found.push((term.to_string(), value));
        }
        found
    }

    /// Every term within the instance's edit distance of `term`.
    fn fuzzy_postings(&self, term: &str) -> Vec<(u64, u8)> {
        if self.max_distance == 0 || term.chars().count() < 3 {
            return Vec::new();
        }
        let Ok(automaton) = fst::automaton::Levenshtein::new(term, u32::from(self.max_distance))
        else {
            // The automaton refuses long terms at distance 1; that is a
            // bounded cost, not an error.
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut stream = self.terms.search(automaton).into_stream();
        while let Some((key, value)) = stream.next() {
            let distance = levenshtein(term, &String::from_utf8_lossy(key), self.max_distance);
            if distance <= self.max_distance {
                found.push((value, distance));
            }
        }
        found
    }

    fn postings_of(&self, value: u64) -> &[u32] {
        usize::try_from(value)
            .ok()
            .and_then(|index| self.postings.get(index))
            .map_or(&[], Vec::as_slice)
    }

    /// Record the best weight a term earned for the documents of one term.
    fn raise(&self, best: &mut BTreeMap<usize, f32>, value: u64, weight: f32) {
        for index in self.postings_of(value) {
            let entry = best.entry(*index as usize).or_insert(0.0);
            *entry = entry.max(weight);
        }
    }
}

impl FilenameIndex for FstFilenameIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<FileId>>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let terms = filename_query_terms(&query.text);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut scores: BTreeMap<usize, f32> = BTreeMap::new();
        for term in &terms {
            // Exact, then prefix, then bounded fuzzy: each term earns the
            // weight of its best match *and* is summed across the query's
            // terms, so a file that matches every term outranks a longer file
            // that matches all but one.
            let mut best: BTreeMap<usize, f32> = BTreeMap::new();
            for (matched, value) in self.prefix_postings(term) {
                let weight = if matched == *term { 3.0 } else { 2.0 };
                self.raise(&mut best, value, weight);
            }
            for (value, distance) in self.fuzzy_postings(term) {
                let length = term.chars().count().max(1) as f32;
                let weight = 1.0 - f32::from(distance) / length;
                self.raise(&mut best, value, weight);
            }
            for (index, weight) in best {
                *scores.entry(index).or_insert(0.0) += weight;
            }
        }
        let scale = terms.len() as f32;
        for score in scores.values_mut() {
            *score /= scale;
        }
        Ok(rank(
            scored_documents(scores, &self.documents),
            &self.documents,
            files,
            limit,
        ))
    }
}

/// The token dictionary of `documents`: term to document indices.
fn term_dictionary(documents: &[FilenameDocument]) -> (Vec<(String, u64)>, Vec<Vec<u32>>) {
    let mut map: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (index, document) in documents.iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            break;
        };
        for term in tokens(&document.folded()) {
            let entry = map.entry(term).or_default();
            if entry.last() != Some(&index) {
                entry.push(index);
            }
        }
    }
    let mut terms = Vec::with_capacity(map.len());
    let mut postings = Vec::with_capacity(map.len());
    for (position, (term, list)) in map.into_iter().enumerate() {
        terms.push((term, u64::try_from(position).unwrap_or(u64::MAX)));
        postings.push(list);
    }
    (terms, postings)
}

/// The alphanumeric tokens of an already folded text.
fn tokens(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for token in text.split(|character: char| !character.is_alphanumeric()) {
        if !token.is_empty() && !found.iter().any(|seen| seen == token) {
            found.push(token.to_string());
        }
    }
    found
}

fn encode_postings(postings: &[Vec<u32>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, postings.len());
    for list in postings {
        push_u32(&mut bytes, list.len());
        for index in list {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
    }
    bytes
}

fn decode_postings(bytes: &[u8]) -> Result<Vec<Vec<u32>>, IndexError> {
    let corrupt = || IndexError::Corrupt {
        kind: IndexKind::Filename,
    };
    let mut cursor = Cursor::new(bytes);
    let count = cursor.u32().ok_or_else(corrupt)?;
    let mut postings = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let length = cursor.u32().ok_or_else(corrupt)?;
        let raw = cursor.take(length as usize * 4).ok_or_else(corrupt)?;
        postings.push(decode_ids(raw));
    }
    Ok(postings)
}

/// Little-endian `u32` list of a sidecar.
fn decode_ids(raw: &[u8]) -> Vec<u32> {
    let (chunks, _) = raw.as_chunks::<4>();
    chunks
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

/// Plain Levenshtein distance, bounded by `max`.
///
/// A pair whose lengths differ by more than the bound is reported as
/// `u8::MAX` without computing the matrix: the automaton already filtered the
/// candidates, so this is only the exact distance for scoring.
fn levenshtein(left: &str, right: &str, max: u8) -> u8 {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.len().abs_diff(right.len()) > usize::from(max) {
        return u8::MAX;
    }
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0_usize; right.len() + 1];
    for (row, left_char) in left.iter().enumerate() {
        current[0] = row + 1;
        for (column, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            current[column + 1] = (previous[column + 1] + 1)
                .min(current[column] + 1)
                .min(previous[column] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    u8::try_from(previous[right.len()]).unwrap_or(u8::MAX)
}

// ---------------------------------------------------------------------------
// Trigram / subsequence challenger
// ---------------------------------------------------------------------------

/// A read handle on the in-memory trigram table.
pub struct TrigramFilenameIndex {
    trigrams: BTreeMap<String, Vec<u32>>,
    texts: Vec<String>,
    documents: Vec<FilenameDocument>,
    descriptor: BackendDescriptor,
    directory: PathBuf,
}

/// The write handle of one trigram table.
pub struct TrigramFilenameBuilder {
    documents: BTreeMap<i64, FilenameDocument>,
    directory: PathBuf,
    applied: ChangeSeq,
}

impl TrigramFilenameBuilder {
    /// Create or open the component directory.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the directory cannot be created or an existing
    /// sidecar is unreadable.
    pub fn open(dir: &Path) -> Result<Self, IndexError> {
        std::fs::create_dir_all(dir).map_err(|error| IndexError::Io(error.kind()))?;
        let mut documents = BTreeMap::new();
        if dir.join(TRIGRAM_FILE).is_file() {
            let (_, _, rows) = read_trigram_file(dir)?;
            for document in rows {
                documents.insert(document.file.0, document);
            }
        }
        Ok(Self {
            documents,
            directory: dir.to_path_buf(),
            applied: read_applied(dir),
        })
    }

    /// Byte size of the component, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }

    /// Number of indexed files.
    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    /// Whether the table holds no file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }
}

impl FilenameIndexWriter for TrigramFilenameBuilder {
    fn apply(&mut self, changes: &[FileChange<'_>]) -> Result<(), IndexError> {
        for change in changes {
            match change {
                FileChange::Upsert {
                    id,
                    title,
                    rel_path,
                } => {
                    let modified = self
                        .documents
                        .get(&id.0)
                        .map_or(0, |document| document.modified);
                    self.documents.insert(
                        id.0,
                        FilenameDocument {
                            file: *id,
                            title: (*title).to_string(),
                            rel_path: (*rel_path).to_string(),
                            modified,
                        },
                    );
                }
                FileChange::Delete { id } => {
                    self.documents.remove(&id.0);
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError> {
        let documents: Vec<FilenameDocument> = self.documents.values().cloned().collect();
        let texts: Vec<String> = documents.iter().map(FilenameDocument::folded).collect();
        let trigrams = trigram_table(&texts);
        std::fs::write(
            self.directory.join(TRIGRAM_FILE),
            encode_trigrams(&trigrams, &texts, &documents)?,
        )
        .map_err(|error| IndexError::Io(error.kind()))?;
        write_applied(&self.directory, through)?;
        self.applied = through;
        Ok(())
    }

    fn applied_through(&self) -> ChangeSeq {
        self.applied
    }
}

impl TrigramFilenameBuilder {
    /// Upsert documents that carry their recency, the bake-off input.
    ///
    /// # Errors
    ///
    /// Never in this implementation; the signature matches the other builders.
    pub fn apply_documents(&mut self, documents: &[FilenameDocument]) -> Result<(), IndexError> {
        for document in documents {
            self.documents.insert(document.file.0, document.clone());
        }
        Ok(())
    }
}

impl TrigramFilenameIndex {
    /// Open an existing component directory.
    ///
    /// # Errors
    ///
    /// [`IndexError`] when the sidecar is missing or corrupt.
    pub fn open(dir: &Path, build_key: impl Into<String>) -> Result<Self, IndexError> {
        let (trigrams, texts, documents) = read_trigram_file(dir)?;
        Ok(Self {
            trigrams,
            texts,
            documents,
            descriptor: descriptor_for(TRIGRAM_FILENAME, build_key),
            directory: dir.to_path_buf(),
        })
    }

    /// Byte size of the component, for the disk column of a report.
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        directory_bytes(&self.directory)
    }

    /// Document indices whose text contains `term`.
    ///
    /// Terms of at least three characters intersect the trigram posting lists
    /// first and then verify the substring, so a short or repeated term never
    /// reports a document it does not appear in. Shorter terms fall back to a
    /// scan: the dictionary has no postings for them, and a two-character
    /// filename query is common enough that dropping it would be a behavior
    /// loss.
    fn substring_candidates(&self, term: &str) -> Vec<usize> {
        let characters: Vec<char> = term.chars().collect();
        if characters.len() < 3 {
            return self
                .texts
                .iter()
                .enumerate()
                .filter(|(_, text)| text.contains(term))
                .map(|(index, _)| index)
                .collect();
        }
        let mut candidates: Option<BTreeSet<u32>> = None;
        for window in characters.windows(3) {
            let gram: String = window.iter().collect();
            let Some(postings) = self.trigrams.get(&gram) else {
                return Vec::new();
            };
            let set: BTreeSet<u32> = postings.iter().copied().collect();
            candidates = Some(match candidates {
                None => set,
                Some(current) => current.intersection(&set).copied().collect(),
            });
            if candidates.as_ref().is_some_and(BTreeSet::is_empty) {
                return Vec::new();
            }
        }
        candidates
            .unwrap_or_default()
            .into_iter()
            .filter_map(|index| usize::try_from(index).ok())
            .filter(|index| {
                self.texts
                    .get(*index)
                    .is_some_and(|text| text.contains(term))
            })
            .collect()
    }

    /// Whether `term` appears in `text` as a subsequence (nucleo class).
    fn is_subsequence(term: &str, text: &str) -> bool {
        let mut characters = text.chars();
        term.chars()
            .all(|wanted| characters.any(|available| available == wanted))
    }
}

impl FilenameIndex for TrigramFilenameIndex {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<FileId>>, IndexError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Vec::new());
        }
        let terms = filename_query_terms(&query.text);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut scores: BTreeMap<usize, f32> = BTreeMap::new();
        for term in &terms {
            let substring = self.substring_candidates(term);
            if !substring.is_empty() {
                for index in substring {
                    *scores.entry(index).or_insert(0.0) += 3.0;
                }
                continue;
            }
            // The subsequence pass (nucleo class) is a typo fallback: it runs
            // only for a term the trigram table could not find at all, so a
            // query that matches normally never picks up a fuzzy neighbor and
            // the cost stays off the common path.
            for (index, text) in self.texts.iter().enumerate() {
                if Self::is_subsequence(term, text) {
                    *scores.entry(index).or_insert(0.0) += 1.0;
                }
            }
        }
        let scale = terms.len() as f32;
        for score in scores.values_mut() {
            *score /= scale;
        }
        Ok(rank(
            scored_documents(scores, &self.documents),
            &self.documents,
            files,
            limit,
        ))
    }
}

/// Every three-character gram of `texts` and the documents that contain it.
fn trigram_table(texts: &[String]) -> BTreeMap<String, Vec<u32>> {
    let mut table: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (index, text) in texts.iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            break;
        };
        let characters: Vec<char> = text.chars().collect();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for window in characters.windows(3) {
            let gram: String = window.iter().collect();
            if seen.insert(gram.clone()) {
                table.entry(gram).or_default().push(index);
            }
        }
    }
    table
}

fn encode_trigrams(
    trigrams: &BTreeMap<String, Vec<u32>>,
    texts: &[String],
    documents: &[FilenameDocument],
) -> Result<Vec<u8>, IndexError> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, trigrams.len());
    for (gram, list) in trigrams {
        bytes.extend_from_slice(&u32::try_from(gram.len()).unwrap_or(u32::MAX).to_le_bytes());
        bytes.extend_from_slice(gram.as_bytes());
        push_u32(&mut bytes, list.len());
        for index in list {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
    }
    push_u32(&mut bytes, texts.len());
    for text in texts {
        push_str(&mut bytes, text)?;
    }
    push_u32(&mut bytes, documents.len());
    for document in documents {
        bytes.extend_from_slice(&document.file.0.to_le_bytes());
        bytes.extend_from_slice(&document.modified.to_le_bytes());
        push_str(&mut bytes, &document.title)?;
        push_str(&mut bytes, &document.rel_path)?;
    }
    Ok(bytes)
}

type TrigramFile = (
    BTreeMap<String, Vec<u32>>,
    Vec<String>,
    Vec<FilenameDocument>,
);

fn read_trigram_file(dir: &Path) -> Result<TrigramFile, IndexError> {
    let corrupt = || IndexError::Corrupt {
        kind: IndexKind::Filename,
    };
    let bytes =
        std::fs::read(dir.join(TRIGRAM_FILE)).map_err(|error| IndexError::Io(error.kind()))?;
    let mut cursor = Cursor::new(&bytes);
    let gram_count = cursor.u32().ok_or_else(corrupt)?;
    let mut trigrams: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for _ in 0..gram_count {
        let length = cursor.u32().ok_or_else(corrupt)? as usize;
        let gram = cursor
            .take(length)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(corrupt)?
            .to_string();
        let count = cursor.u32().ok_or_else(corrupt)?;
        let raw = cursor.take(count as usize * 4).ok_or_else(corrupt)?;
        trigrams.insert(gram, decode_ids(raw));
    }
    let text_count = cursor.u32().ok_or_else(corrupt)?;
    let mut texts = Vec::with_capacity(text_count as usize);
    for _ in 0..text_count {
        texts.push(cursor.text().ok_or_else(corrupt)?);
    }
    let row_count = cursor.u32().ok_or_else(corrupt)?;
    let mut documents = Vec::with_capacity(row_count as usize);
    for _ in 0..row_count {
        let file = cursor.i64().ok_or_else(corrupt)?;
        let modified = cursor.i64().ok_or_else(corrupt)?;
        let title = cursor.text().ok_or_else(corrupt)?;
        let rel_path = cursor.text().ok_or_else(corrupt)?;
        documents.push(FilenameDocument {
            file: FileId(file),
            title,
            rel_path,
            modified,
        });
    }
    Ok((trigrams, texts, documents))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn folding_is_case_and_diacritic_insensitive_for_pt_and_en() {
        // P5: Portuguese and English first, other scripts untouched.
        assert_eq!(fold("Relatório"), fold("relatorio"));
        assert_eq!(fold("FORMAÇÃO Técnica"), "formacao tecnica");
        assert_eq!(fold("Ação"), "acao");
        assert_eq!(fold("ÑANDU"), "nandu");
        // A script this function does not know is a no-op, not a wrong match.
        assert_eq!(fold("契約書"), "契約書");
        assert_eq!(fold("ДОГОВОР"), "договор");
    }

    #[test]
    fn query_terms_follow_the_as_built_split_rule() {
        // Same rule as `db::filename_terms`: >= 2 chars, deduplicated.
        assert_eq!(
            filename_query_terms("Service Agreement - Client Alpha.epub"),
            vec!["service", "agreement", "client", "alpha", "epub"]
        );
        assert_eq!(filename_query_terms("a b cd cd"), vec!["cd"]);
        assert!(filename_query_terms("  - . ").is_empty());
        assert!(filename_query_terms("").is_empty());
        // Punctuation and quotes never reach a backend's expression.
        assert_eq!(
            filename_query_terms("\"term\"* OR 'other'"),
            vec!["term", "or", "other"]
        );
    }

    #[test]
    fn poc_order_prefers_newer_then_title_then_id() {
        let older = (1_700_000_000_i64, "alpha-beta", 2_i64);
        let newer_title = (1_700_000_001_i64, "zeta", 9_i64);
        let same_second_a = (1_700_000_000_i64, "alpha-alpha", 5_i64);
        assert_eq!(poc_order(older, newer_title), Ordering::Greater);
        assert_eq!(poc_order(same_second_a, older), Ordering::Less);
        assert_eq!(
            poc_order(older, (1_700_000_000, "alpha-beta", 3)),
            Ordering::Less
        );
    }

    #[test]
    fn levenshtein_is_bounded_and_symmetric() {
        assert_eq!(levenshtein("agreement", "agreement", 1), 0);
        assert_eq!(levenshtein("agreemnt", "agreement", 1), 1);
        assert_eq!(levenshtein("agreemnts", "agreement", 2), 2);
        // A length difference beyond the bound is not even computed.
        assert_eq!(levenshtein("a", "abcdefghij", 1), u8::MAX);
    }
}
