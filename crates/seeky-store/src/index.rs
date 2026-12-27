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
use crate::error::sqlite_to_store_error;
use crate::evidence::{self, Phrases, SearchEvidence};
use crate::flat_vector::{FLAT_INT8_MMAP, FlatInt8MmapIndex};
use crate::high_df::CommonTerms;
use crate::names;
use crate::reader::{InstanceRef, ReaderPool};
use crate::{LexicalAnalyzer, Result, StoreError};
use rusqlite::Connection;
use seeky_core::{
    BackendDescriptor, BooleanExpr, CancelToken, ChannelId, Concept, FileSet, FilenameIndex,
    FilenameQuery, FilenameScoring, IndexError, IndexKind, LexicalAnswer, LexicalIndex,
    LexicalQuery, MAX_CONCEPTS, Metric, Modality, NameAnswer, NameHit, PassageId, QueryVector,
    Scored, UnitFilter, UnitRef, VectorIndex, VectorSpace,
};
use std::cell::RefCell;
use std::cmp::{Ordering as Rank, Reverse};
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use unicode_normalization::char::decompose_canonical;

/// Maximum `FileSet` cardinality pushed down inline as `IN (?, ?, ...)`.
/// Larger sets filter in Rust via `FileSet::contains` so queries never exceed
/// `SQLITE_MAX_VARIABLE_NUMBER` or spend time parsing huge SQL statements.
pub(crate) const MAX_INLINE_FILE_BINDS: usize = 500;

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

/// Virtual machine steps of SQLite between two looks at the token of a search
/// (SPEC-0006-R78).
const STEPS_BETWEEN_LOOKS: std::ffi::c_int = 100;

/// The read snapshot's connection, shared with the adapters it opens.
///
/// `rusqlite::Connection` is `Send` but not `Sync`, so they reach it through a
/// mutex; one snapshot serves one search, and the lock is never held across
/// user-file I/O.
#[derive(Clone)]
pub(crate) struct SharedConnection(Arc<Lease>);

struct Lease {
    connection: Mutex<Option<Connection>>,
    /// Where the connection goes back to.
    pool: Option<Arc<ReaderPool>>,
    /// The token of the search that reads, when it has one.
    token: OnceLock<CancelToken>,
    /// How often the handler looked at the token, for tests to wait on.
    #[cfg(test)]
    looks: Arc<AtomicUsize>,
}

/// The read transaction ends with its last owner. The connection goes back
/// without the token, and one that keeps it is closed (SPEC-0006-R78).
impl Drop for Lease {
    fn drop(&mut self) {
        let Some(pool) = &self.pool else {
            return;
        };
        if let Ok(slot) = self.connection.get_mut()
            && let Some(mut connection) = slot.take()
            && (self.token.get().is_none()
                || connection.progress_handler(0, None::<fn() -> bool>).is_ok())
        {
            let _ = connection.execute_batch("ROLLBACK");
            pool.open_snapshots.fetch_sub(1, Ordering::Relaxed);
            pool.release(connection);
        }
    }
}

impl SharedConnection {
    /// A connection that closes with its last owner.
    #[cfg(test)]
    pub(crate) fn new(connection: Connection) -> Self {
        Self::with_pool(connection, None)
    }

    /// The connection of a snapshot, which its pool gets back.
    pub(crate) fn pooled(connection: Connection, pool: Arc<ReaderPool>) -> Self {
        pool.open_snapshots.fetch_add(1, Ordering::Relaxed);
        Self::with_pool(connection, Some(pool))
    }

    fn with_pool(connection: Connection, pool: Option<Arc<ReaderPool>>) -> Self {
        Self(Arc::new(Lease {
            connection: Mutex::new(Some(connection)),
            pool,
            token: OnceLock::new(),
            #[cfg(test)]
            looks: Arc::default(),
        }))
    }

    /// Make the reads of this connection stop when `token` is cancelled
    /// (SPEC-0006-R78). The first token stays.
    pub(crate) fn watch(&self, token: &CancelToken) -> Result<()> {
        let mut guard = self
            .0
            .connection
            .lock()
            .map_err(|_| StoreError::WriterClosed)?;
        let connection = guard.as_mut().ok_or(StoreError::WriterClosed)?;
        if self.0.token.get().is_none() {
            let seen = token.clone();
            #[cfg(test)]
            let looks = Arc::clone(&self.0.looks);
            connection
                .progress_handler(
                    STEPS_BETWEEN_LOOKS,
                    Some(move || {
                        #[cfg(test)]
                        looks.fetch_add(1, Ordering::SeqCst);
                        seen.is_cancelled()
                    }),
                )
                .map_err(sqlite_to_store_error)?;
            // Only this function sets it, and the lock is still held.
            let _ = self.0.token.set(token.clone());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn looks(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.0.looks)
    }

    /// Whether the search that reads was cancelled.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.token.get().is_some_and(CancelToken::is_cancelled)
    }

    /// `Err(Cancelled)` when the search that reads was cancelled.
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(StoreError::Cancelled);
        }
        Ok(())
    }

    /// Run one read on the snapshot's connection. When the search was
    /// cancelled, the read ends as `Cancelled`, whatever it gave: what a
    /// stopped read made is not kept, and the error of a stopped statement
    /// does not say that something is broken (SPEC-0006-R78).
    pub(crate) fn with<T>(&self, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let guard = self
            .0
            .connection
            .lock()
            .map_err(|_| StoreError::WriterClosed)?;
        let connection = guard.as_ref().ok_or(StoreError::WriterClosed)?;
        self.check()?;
        let made = run(connection);
        self.check()?;
        made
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
pub(crate) fn index_error(backend: &'static str, kind: IndexKind, error: StoreError) -> IndexError {
    match error {
        StoreError::Index(error) => error,
        StoreError::Cancelled => IndexError::Cancelled,
        StoreError::Corrupt { .. } => IndexError::Corrupt { kind },
        StoreError::DiskFull => IndexError::DiskFull,
        StoreError::Io(kind) => IndexError::Io(kind),
        StoreError::Sqlite(code) => IndexError::Backend { backend, code },
        StoreError::NotFound(_) | StoreError::WriterClosed | StoreError::StaleJob => {
            IndexError::Unavailable { kind }
        }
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
    high_df: crate::high_df::HighDfCache,
    /// The table of names, for the exact set (SPEC-0010-R75), and the commit
    /// that the connection reads.
    names: names::NameTableCache,
    commit_seq: u64,
}

impl SqliteLexicalIndex {
    fn new(
        connection: SharedConnection,
        instance: &InstanceRef,
        analyzer: LexicalAnalyzer,
        high_df: crate::high_df::HighDfCache,
        commit_seq: u64,
        names: names::NameTableCache,
    ) -> Self {
        Self {
            connection,
            descriptor: descriptor_for(instance, analyzer.backend_name()),
            instance_id: instance.instance_id,
            analyzer,
            high_df,
            names,
            commit_seq,
        }
    }

    /// The cached high-DF terms for this instance, when pruning is available.
    ///
    /// The trigram variant never prunes: its vocabulary holds trigrams, not the
    /// folded word tokens the pipeline queries, so a shared set would be a
    /// different decision with different evidence.
    fn high_df_terms(&self) -> Option<std::sync::Arc<crate::high_df::HighDfTerms>> {
        if self.analyzer.is_trigram() {
            return None;
        }
        self.high_df.terms_for(self.instance_id)
    }

    /// The best `limit` passages for the words of `query` (SPEC-0006-R73), and
    /// what the pass read of them (R76). `by_start` gets, for each concept,
    /// whether its start was searched.
    fn ranked(
        &self,
        connection: &Connection,
        query: &LexicalQuery,
        files: Option<&FileSet>,
        limit: usize,
        by_start: &mut [bool],
    ) -> Result<(Vec<(i64, f64)>, SearchEvidence)> {
        let table = db::lexical_table_name(self.instance_id);
        let kept_for = |found, concept_of: &[u8], left_unread| {
            SearchEvidence::new(
                self.descriptor.backend,
                self.instance_id,
                found,
                concept_of,
                query.concepts.len(),
                left_unread,
            )
        };
        let concepts = &query.concepts[..query.concepts.len().min(MAX_CONCEPTS)];
        // The trigram variant matches parts of words as it is: it has no start
        // of a word, and its vocabulary holds no words to call common.
        if !self.analyzer.is_trigram() {
            decide_starts(connection, &table, concepts, by_start)?;
        }
        let high_df = self.high_df_terms().filter(|_| !query.every_word);
        let none = CommonTerms::default();
        let kept = high_df.as_ref().map_or(&none, |terms| &terms.common).apply(
            concepts,
            &query.function_words,
            by_start,
        );

        // Common words only: the newest passages are read (SPEC-0010-R95).
        let newest_only = kept.only_common && !query.exact;
        let shortest = self.analyzer.min_term_chars();
        let mut expression = Expression::default();
        for ((number, concept), stays) in (0_u8..).zip(concepts).zip(kept.concepts) {
            if !stays {
                continue;
            }
            let start = by_start.get(usize::from(number)) == Some(&true);
            expression.concept(number, concept, start, shortest);
        }
        // The function words are whole words, numbered after the concepts while
        // there is room.
        let numbers = (0..MAX_CONCEPTS as u8).skip(concepts.len());
        let words = query.function_words.iter().zip(kept.function_words);
        for (number, (word, stays)) in numbers.zip(words) {
            if stays {
                expression.phrase(number, word, false, shortest);
            }
        }
        if expression.concept_of.is_empty() {
            let found = evidence::unmatched(connection, &table)?;
            return Ok((Vec::new(), kept_for(found, &[], false)));
        }
        let phrases = Phrases {
            expression: &expression.text,
            concept_of: &expression.concept_of,
        };
        let (found, left_unread) = if newest_only {
            let newest = evidence::newest(
                connection,
                &table,
                phrases.expression,
                files,
                self.high_df.common_words_passages(),
            )?;
            let found = evidence::read_newest(connection, &table, &phrases, &newest)?;
            (found, newest.more)
        } else {
            (evidence::read(connection, &table, &phrases)?, false)
        };
        let scores = found.scores(query.bm25, || self.connection.is_cancelled());
        self.connection.check()?;
        // Those with more codes of the query first (SPEC-0010-R88); within one
        // number of codes by score, then by ID.
        let mut rows = Vec::new();
        for scores in found.by_codes(scores, code_mask(concepts)) {
            let room = limit - rows.len();
            rows.extend(evidence::best(connection, scores, files, room)?);
            if rows.len() == limit {
                break;
            }
        }
        Ok((rows, kept_for(found, &expression.concept_of, left_unread)))
    }
}

/// The MATCH expression of a search, an `OR` of one phrase per form, and the
/// concept of each phrase.
#[derive(Default)]
struct Expression {
    text: String,
    concept_of: Vec<u8>,
}

impl Expression {
    /// Add a phrase for each form of `concept`. With `start`, the word itself
    /// is searched by its start, and no other form is; a code has a start at
    /// the end of each form (SPEC-0010-R79, R82). The word as typed is one more
    /// spelling of the word itself when FTS5 does not fold it like the forms.
    fn concept(&mut self, number: u8, concept: &Concept, start: bool, shortest: usize) {
        if let Some(typed) = typed_spelling(&concept.word) {
            self.phrase(number, typed, start, shortest);
        }
        for (at, form) in concept.forms.iter().enumerate() {
            let start = start && (at == 0 || concept.kind.is_code());
            self.phrase(number, form, start, shortest);
        }
    }

    /// Add `form` as a phrase of the concept `number`. A form without a token,
    /// or shorter than the tokenizer can match, gives no phrase.
    fn phrase(&mut self, number: u8, form: &str, start: bool, shortest: usize) {
        if !form.chars().any(char::is_alphanumeric) || form.chars().count() < shortest {
            return;
        }
        if !self.text.is_empty() {
            self.text.push_str(" OR ");
        }
        self.text.push_str(&quoted(form));
        if start {
            self.text.push('*');
        }
        self.concept_of.push(number);
    }
}

/// `word` as typed, when it has a letter that FTS5 keeps and the forms of
/// the analyzer write otherwise: `ß`, `ø`, `ł`, and capitals that are younger
/// than the tables of FTS5. The fold changes such a letter, and it is no ASCII
/// letter with a diacritic, which FTS5 removes itself (SPEC-0006-R45).
fn typed_spelling(word: &str) -> Option<&str> {
    let kept = |letter: char| {
        if letter.is_ascii() || !letter.is_alphanumeric() {
            return false;
        }
        let mut base = None;
        decompose_canonical(letter, |part| {
            base.get_or_insert(part);
        });
        !base.is_some_and(|base| base.is_ascii())
            && seeky_core::fold(letter.encode_utf8(&mut [0; 4])) != letter.to_string()
    };
    word.chars().any(kept).then_some(word)
}

/// The most words of one quote whose spellings are mixed freely: each of them
/// doubles the number of phrases.
const MIXED_WORDS: usize = 6;

/// The `MATCH` expression of the words of a strict query, one behind the other,
/// each in either spelling (SPEC-0006-R45, SPEC-0010-R61). With more than
/// [`MIXED_WORDS`] words of two spellings, all of them are asked as typed, or
/// all written out.
pub(crate) fn exact_phrase(words: &[String]) -> String {
    let spellings: Vec<(Option<&str>, String)> = words
        .iter()
        .map(|word| (typed_spelling(word), seeky_core::fold(word)))
        .collect();
    let twofold = spellings
        .iter()
        .filter(|(typed, _)| typed.is_some())
        .count();
    // One bit of `choice` says for one word whether it is written out.
    let bits = if twofold <= MIXED_WORDS { twofold } else { 1 };
    let phrase = |choice: usize| {
        let mut bit = 0;
        let words: Vec<&str> = spellings
            .iter()
            .map(|(typed, folded)| {
                let Some(typed) = typed else {
                    return folded.as_str();
                };
                let written_out = (choice >> bit) & 1 == 1;
                bit = (bit + 1).min(bits - 1);
                if written_out { folded } else { typed }
            })
            .collect();
        quoted(&words.join(" "))
    };
    (0..1_usize << bits)
        .map(phrase)
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// `text` as one FTS5 phrase. FTS5 reads an expression up to its first NUL.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\"").replace('\0', " "))
}

/// Whether the start of each word is searched (SPEC-0010-R82). A word that
/// needs it asks the whole instance, whatever the filter, with a query that
/// reads one row at most for each form (SPEC-0006-R74).
fn decide_starts(
    connection: &Connection,
    table: &str,
    concepts: &[Concept],
    by_start: &mut [bool],
) -> Result<()> {
    let sql = format!("SELECT 1 FROM {table} WHERE {table} MATCH ?1 LIMIT 1");
    let failure = RefCell::new(None);
    let has = |form: &str| {
        connection
            .prepare_cached(&sql)
            .and_then(|mut statement| statement.exists([quoted(form)]))
            .unwrap_or_else(|error| {
                failure.borrow_mut().replace(error);
                true
            })
    };
    for (start, concept) in by_start.iter_mut().zip(concepts) {
        // The index has the word itself when it has either spelling.
        let typed = typed_spelling(&concept.word);
        let word = concept.forms.first();
        *start = concept.by_its_start(|form| {
            has(form)
                || typed.is_some_and(|typed| word.is_some_and(|word| word == form) && has(typed))
        });
    }
    failure
        .into_inner()
        .map_or(Ok(()), |error| Err(sqlite_to_store_error(error)))
}

/// The concepts that are codes, one bit for each.
fn code_mask(concepts: &[Concept]) -> u64 {
    concepts
        .iter()
        .enumerate()
        .filter(|(_, concept)| concept.kind.is_code())
        .fold(0, |mask, (number, _)| mask | (1 << number))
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
    ) -> std::result::Result<LexicalAnswer, IndexError> {
        query.bm25.validate()?;
        let mut by_start = vec![false; query.concepts.len()];
        let files = files_of(filter);
        if limit == 0 || files.is_some_and(FileSet::is_empty) {
            return Ok(LexicalAnswer {
                passages: Vec::new(),
                by_start,
                evidence: None,
            });
        }
        let (rows, evidence) = self
            .connection
            .with(|connection| self.ranked(connection, query, files, limit, &mut by_start))
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Lexical, error))?;
        Ok(LexicalAnswer {
            passages: hits(rows),
            by_start,
            evidence: Some(Arc::new(evidence)),
        })
    }

    fn matching_files(
        &self,
        expr: &BooleanExpr,
        filter: UnitFilter<'_>,
    ) -> std::result::Result<Option<FileSet>, IndexError> {
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(Some(FileSet::default()));
        }
        let matched = self
            .names
            .table(&self.connection, self.commit_seq)
            .and_then(|names| {
                self.connection.with(|connection| {
                    db::boolean_matching_files(connection, self.instance_id, &names, expr, files)
                })
            })
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Lexical, error))?;
        Ok(Some(matched))
    }
}

/// The rows of the scorer as hits: by score, then by ID, also where two scores
/// round to one `f32` (SPEC-0006-R21).
fn hits(rows: Vec<(i64, f64)>) -> Vec<Scored<PassageId>> {
    let mut hits: Vec<Scored<PassageId>> = rows
        .into_iter()
        .map(|(id, score)| Scored {
            unit: PassageId(id),
            score: score as f32,
        })
        .collect();
    hits.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.unit.cmp(&right.unit))
    });
    hits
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
    commit_seq: u64,
    folded_cache: names::NameTableCache,
}

impl SqlFilenameIndex {
    fn new(
        connection: SharedConnection,
        instance: &InstanceRef,
        commit_seq: u64,
        folded_cache: names::NameTableCache,
    ) -> Self {
        Self {
            connection,
            descriptor: descriptor_for(instance, "sql-filename"),
            commit_seq,
            folded_cache,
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
    ) -> std::result::Result<NameAnswer, IndexError> {
        if limit == 0 {
            return Ok(NameAnswer::default());
        }
        let files = files_of(filter);
        if files.is_some_and(FileSet::is_empty) {
            return Ok(NameAnswer::default());
        }
        match query.scoring {
            FilenameScoring::Substring => {
                let rows = self
                    .connection
                    .with(|connection| names::filename_files(connection, &query.text, limit, files))
                    .map_err(|error| {
                        index_error(self.descriptor.backend, IndexKind::Filename, error)
                    })?;
                // The first row of a file has its first passage.
                let mut hits: Vec<NameHit> = Vec::with_capacity(rows.len());
                for (file, passage) in rows {
                    if hits.iter().any(|hit| hit.file == file) {
                        continue;
                    }
                    hits.push(NameHit {
                        file,
                        unit: UnitRef::Passage(passage),
                        score: 1.0 / (hits.len() as f32 + 1.0),
                    });
                }
                hits.truncate(limit);
                Ok(hits.into())
            }
            FilenameScoring::Scored => {
                // SPEC-0006-R57 / ADR-0083 Decision 5: snapshot-pinned
                // in-memory folded name table keyed by `commit_seq`, keeping
                // the 100k-file filename channel well under the 30 ms S1 budget.
                let table = self
                    .folded_cache
                    .table(&self.connection, self.commit_seq)
                    .map_err(|error| {
                        index_error(self.descriptor.backend, IndexKind::Filename, error)
                    })?;
                let mut answer = table.search(query, limit, files);
                answer.files.truncate(limit);
                // The scan of the table is not a statement of SQLite.
                self.connection.check().map_err(|error| {
                    index_error(self.descriptor.backend, IndexKind::Filename, error)
                })?;
                Ok(answer)
            }
        }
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

    fn has_vectors(&self, units: &[UnitRef]) -> std::result::Result<Option<Vec<bool>>, IndexError> {
        let ids: Vec<i64> = units
            .iter()
            .filter_map(|unit| unit.passage())
            .map(|passage| passage.0)
            .collect();
        let found = self
            .connection
            .with(|connection| {
                db::passages_with_vector(connection, &self.space, self.instance_id, &ids)
            })
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Vector, error))?;
        Ok(Some(
            units
                .iter()
                .map(|unit| unit.passage().is_some_and(|id| found.contains(&id.0)))
                .collect(),
        ))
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
        let query_norm = match self.space.metric {
            Metric::Dot => 1.0,
            Metric::Cosine => dot_f32(query.values, query.values).sqrt(),
        };
        let dimension = usize::try_from(self.space.dimension).unwrap_or(0);
        let mut hits = BinaryHeap::new();
        self.connection
            .with(|connection| {
                // The scan streams the vectors in bounded chunks; each chunk is
                // scored in place and dropped, so the peak is one chunk plus the
                // hits, not one `Vec<f32>` per stored vector (WP-2.9).
                db::scan_embeddings(
                    connection,
                    &self.space,
                    self.instance_id,
                    self.space.modality,
                    files,
                    |units, values| {
                        for (index, unit_id) in units.iter().enumerate() {
                            let start = index.saturating_mul(dimension);
                            let Some(vector) = values.get(start..start.saturating_add(dimension))
                            else {
                                return Err(IndexError::Corrupt {
                                    kind: IndexKind::Vector,
                                }
                                .into());
                            };
                            let dot = dot_f32(vector, query.values);
                            let score = match self.space.metric {
                                Metric::Dot => dot,
                                Metric::Cosine => {
                                    let norm = dot_f32(vector, vector).sqrt();
                                    if query_norm == 0.0 || norm == 0.0 {
                                        0.0
                                    } else {
                                        dot / (norm * query_norm)
                                    }
                                }
                            };
                            if !score.is_finite() {
                                return Err(IndexError::NonFiniteVector.into());
                            }
                            let hit = Scored {
                                unit: match self.space.modality {
                                    Modality::Text => UnitRef::Passage(PassageId(*unit_id)),
                                    Modality::Image => {
                                        UnitRef::Visual(seeky_core::VisualUnitId(*unit_id))
                                    }
                                },
                                score,
                            };
                            keep_vector_hit(&mut hits, VectorHit(hit), limit);
                        }
                        Ok(())
                    },
                )
            })
            .map_err(|error| index_error(self.descriptor.backend, IndexKind::Vector, error))?;
        Ok(hits
            .into_sorted_vec()
            .into_iter()
            .map(|Reverse(hit)| hit.0)
            .collect())
    }
}

fn dot_f32(left: &[f32], right: &[f32]) -> f32 {
    let (left, left_tail) = left.as_chunks::<8>();
    let (right, right_tail) = right.as_chunks::<8>();
    let mut lanes = [0.0; 8];
    for (left, right) in left.iter().zip(right) {
        for i in 0..8 {
            lanes[i] += left[i] * right[i];
        }
    }
    let mut sum = lanes.into_iter().sum::<f32>();
    for (left, right) in left_tail.iter().zip(right_tail) {
        sum += left * right;
    }
    sum
}

#[derive(Clone, Copy, Debug)]
struct VectorHit(Scored<UnitRef>);

impl Ord for VectorHit {
    fn cmp(&self, other: &Self) -> Rank {
        self.0
            .score
            .total_cmp(&other.0.score)
            .then_with(|| other.0.unit.cmp(&self.0.unit))
    }
}

impl PartialOrd for VectorHit {
    fn partial_cmp(&self, other: &Self) -> Option<Rank> {
        Some(self.cmp(other))
    }
}

impl PartialEq for VectorHit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for VectorHit {}

fn keep_vector_hit(heap: &mut BinaryHeap<Reverse<VectorHit>>, hit: VectorHit, limit: usize) {
    if heap.len() < limit {
        heap.push(Reverse(hit));
    } else if let Some(mut worst) = heap.peek_mut()
        && hit > worst.0
    {
        *worst = Reverse(hit);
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
        high_df: &crate::high_df::HighDfCache,
        commit_seq: u64,
        names: &names::NameTableCache,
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
            connection,
            instance,
            analyzer,
            high_df.clone(),
            commit_seq,
            names.clone(),
        )))
    }

    pub(crate) fn filename(
        &self,
        connection: SharedConnection,
        instance: &InstanceRef,
        commit_seq: u64,
        folded_cache: &names::NameTableCache,
    ) -> Opened<SqlFilenameIndex> {
        if instance.external || instance.backend != "sql-filename" {
            return Opened::Unavailable;
        }
        Opened::Ready(Box::new(SqlFilenameIndex::new(
            connection,
            instance,
            commit_seq,
            folded_cache.clone(),
        )))
    }

    pub(crate) fn vector(
        &self,
        connection: SharedConnection,
        instance: &InstanceRef,
        index_dir: &std::path::Path,
    ) -> Opened<VectorBackend> {
        if instance.backend == FLAT_INT8_MMAP {
            if !instance.external {
                return Opened::Unavailable;
            }
            let directory = index_dir.join(&instance.location);
            let descriptor = BackendDescriptor {
                kind: IndexKind::Vector,
                backend: FLAT_INT8_MMAP,
                backend_version: instance.backend_version,
                build_key: instance.build_key.clone(),
                supports_pushdown: true,
            };
            return match FlatInt8MmapIndex::open(
                &directory,
                space_of(instance),
                instance.instance_id,
                descriptor,
                connection,
            ) {
                Ok(index) => Opened::Ready(Box::new(VectorBackend::Flat(index))),
                Err(_) => Opened::Unavailable,
            };
        }
        if instance.external || instance.backend != "exact-f32" {
            return Opened::Unavailable;
        }
        Opened::Ready(Box::new(VectorBackend::Exact(ExactF32VectorIndex::new(
            connection, instance,
        ))))
    }
}

/// One opened vector backend.
pub(crate) enum VectorBackend {
    /// The exact f32 diagnostic/control backend.
    Exact(ExactF32VectorIndex),
    /// The production external int8 backend.
    Flat(FlatInt8MmapIndex),
}

impl VectorIndex for VectorBackend {
    fn descriptor(&self) -> &BackendDescriptor {
        match self {
            Self::Exact(index) => index.descriptor(),
            Self::Flat(index) => index.descriptor(),
        }
    }

    fn space(&self) -> &VectorSpace {
        match self {
            Self::Exact(index) => index.space(),
            Self::Flat(index) => index.space(),
        }
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        match self {
            Self::Exact(index) => index.search(query, filter, limit),
            Self::Flat(index) => index.search(query, filter, limit),
        }
    }

    fn has_vectors(&self, units: &[UnitRef]) -> std::result::Result<Option<Vec<bool>>, IndexError> {
        match self {
            Self::Exact(index) => index.has_vectors(units),
            Self::Flat(index) => index.has_vectors(units),
        }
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
    index_dir: std::path::PathBuf,
    counts: Option<Arc<BackendOpenCounts>>,
    lexical: Opened<SqliteLexicalIndex>,
    filename: Opened<SqlFilenameIndex>,
    vectors: Vec<(Modality, crate::Retriever, OnceLock<Opened<VectorBackend>>)>,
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
        index_dir: &std::path::Path,
        generation: Option<&crate::GenerationSnapshot>,
        counts: Option<Arc<BackendOpenCounts>>,
        high_df: &crate::high_df::HighDfCache,
        commit_seq: u64,
        folded_cache: &names::NameTableCache,
    ) -> Self {
        let backends = IndexBackends::as_built();
        let Some(generation) = generation else {
            return Self {
                connection: connection.clone(),
                index_dir: index_dir.to_path_buf(),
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
                backends.lexical(
                    connection.clone(),
                    instance,
                    high_df,
                    commit_seq,
                    folded_cache,
                )
            }
            (crate::Retriever::Unavailable(_), true) => Opened::Unavailable,
            _ => Opened::Absent,
        };
        let filename = match (&generation.filename, is_text) {
            (crate::Retriever::Ready(instance), true) => {
                if let Some(counts) = &counts {
                    counts.record_filename();
                }
                backends.filename(connection.clone(), instance, commit_seq, folded_cache)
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
            index_dir: index_dir.to_path_buf(),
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
                crate::Retriever::Ready(instance) => IndexBackends::as_built().vector(
                    self.connection.clone(),
                    instance,
                    &self.index_dir,
                ),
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
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

    use super::*;
    use rusqlite::params;
    use seeky_core::{ConceptKind, WordStart};

    /// A statement that never ends by itself.
    const ENDLESS: &str = "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n)
                           SELECT count(*) FROM n";

    /// The terms of the start of a word that has many of them.
    const TERMS: usize = 100_000;

    // SPEC-0006-R78
    #[test]
    fn a_cancelled_search_leaves_sqlite_within_the_budget() {
        const RUNS: usize = 41;
        let mut left_after = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let shared = SharedConnection::new(Connection::open_in_memory().unwrap());
            let token = CancelToken::new();
            shared.watch(&token).unwrap();
            let (end, ended) = std::sync::mpsc::channel();
            let search = shared.clone();
            std::thread::spawn(move || {
                let made = search.with(|connection| {
                    connection
                        .query_row(ENDLESS, [], |row| row.get::<_, i64>(0))
                        .map_err(sqlite_to_store_error)
                });
                end.send(made).unwrap();
            });
            let waiting = std::time::Instant::now();
            while shared.0.looks.load(Ordering::SeqCst) < 10 {
                assert!(
                    waiting.elapsed().as_secs() < 30,
                    "nothing looks at the token"
                );
                std::thread::yield_now();
            }
            let start = std::time::Instant::now();
            token.cancel();
            let looks = shared.0.looks.load(Ordering::SeqCst);
            let made = ended
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("the statement ends");
            left_after.push(start.elapsed());
            assert!(matches!(made, Err(StoreError::Cancelled)), "{made:?}");
            assert!(
                shared.0.looks.load(Ordering::SeqCst) <= looks + 1,
                "the next look ends the statement"
            );
        }
        // S4 is 5 ms at p95. The median does not fail on a busy machine.
        left_after.sort_unstable();
        println!(
            "a_cancelled_search: p50 {:?}, p95 {:?}",
            left_after[RUNS / 2],
            left_after[RUNS * 95 / 100]
        );
        assert!(left_after[RUNS / 2] < std::time::Duration::from_millis(5));

        // The merge of the terms of a start of a word is one step of SQLite: it
        // ends by itself, and the statement stops after it.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE VIRTUAL TABLE words USING fts5(text)")
            .unwrap();
        let insert = connection.transaction().unwrap();
        for term in 0..TERMS {
            insert
                .execute("INSERT INTO words VALUES (?1)", [format!("a{term}")])
                .unwrap();
        }
        insert.commit().unwrap();
        let shared = SharedConnection::new(connection);
        let token = CancelToken::new();
        shared.watch(&token).unwrap();
        let mut start = std::time::Instant::now();
        let mut interrupted = false;
        let made = shared.with(|connection| {
            token.cancel();
            start = std::time::Instant::now();
            let count = connection.query_row(
                "SELECT count(*) FROM words WHERE words MATCH 'a*'",
                [],
                |row| row.get::<_, i64>(0),
            );
            interrupted = count.as_ref().is_err_and(|error| {
                error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
            });
            count.map_err(sqlite_to_store_error)
        });
        println!(
            "a_cancelled_search: a* of {TERMS} terms left after {:?}",
            start.elapsed()
        );
        assert!(interrupted, "the statement was stopped");
        assert!(matches!(made, Err(StoreError::Cancelled)), "{made:?}");
    }

    // SPEC-0006-R78: nothing that a stopped read made is kept.
    #[test]
    fn a_stopped_read_gives_nothing() {
        let shared = SharedConnection::new(Connection::open_in_memory().unwrap());
        let token = CancelToken::new();
        shared.watch(&token).unwrap();
        let made = shared.with(|_| {
            token.cancel();
            Ok(7)
        });
        assert!(matches!(made, Err(StoreError::Cancelled)), "{made:?}");
        let later = shared.with(|_| -> Result<()> { panic!("a cancelled search reads no more") });
        assert!(matches!(later, Err(StoreError::Cancelled)), "{later:?}");
    }

    // SPEC-0006-R78, SPEC-0010-R95: the walk for the newest passages stops.
    #[test]
    fn a_cancelled_walk_for_the_newest_passages_stops() {
        let filter = FileSet::new(vec![seeky_core::FileId(1)]);
        for files in [None, Some(&filter)] {
            let connection = Connection::open_in_memory().unwrap();
            connection
                .execute_batch(
                    "CREATE VIRTUAL TABLE words USING fts5(text);
                     CREATE TABLE passages(id INTEGER PRIMARY KEY, file_id INTEGER);
                     WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 1000)
                     INSERT INTO words SELECT 'budget' FROM n;
                     INSERT INTO passages SELECT rowid, 1 FROM words;",
                )
                .unwrap();
            let search = SharedConnection::new(connection);
            let token = CancelToken::new();
            search.watch(&token).unwrap();
            let mut interrupted = false;
            let made = search.with(|connection| {
                token.cancel();
                let newest = evidence::newest(connection, "words", "budget", files, 10_000);
                interrupted = newest.is_err();
                newest.map(|_| ())
            });
            assert!(
                interrupted,
                "the walk was stopped, filter {}",
                files.is_some()
            );
            assert!(matches!(made, Err(StoreError::Cancelled)), "{made:?}");
        }
    }

    /// What the token costs a full-text statement.
    #[test]
    #[ignore = "release microbenchmark; run with --release --ignored"]
    fn cancel_token_microbenchmark() {
        const PASSAGES: usize = 50_000;
        const RUNS: usize = 200;
        let database = || {
            let mut connection = Connection::open_in_memory().unwrap();
            evidence::register(&connection).unwrap();
            connection
                .execute_batch("CREATE VIRTUAL TABLE words USING fts5(text)")
                .unwrap();
            let insert = connection.transaction().unwrap();
            for passage in 0..PASSAGES {
                let text: Vec<String> = (0..100)
                    .map(|word| format!("w{}", (passage * 31 + word * 7) % 997))
                    .collect();
                insert
                    .execute("INSERT INTO words VALUES (?1)", [text.join(" ")])
                    .unwrap();
            }
            insert.commit().unwrap();
            SharedConnection::new(connection)
        };
        let without = database();
        let with = database();
        with.watch(&CancelToken::new()).unwrap();
        let time = |shared: &SharedConnection| {
            let start = std::time::Instant::now();
            shared
                .with(|connection| {
                    let phrases = Phrases {
                        expression: "\"w1\" OR \"w2\" OR \"w3\"",
                        concept_of: &[0, 1, 2],
                    };
                    let found = evidence::read(connection, "words", &phrases)?;
                    Ok(std::hint::black_box(
                        found.scores(seeky_core::Bm25Parameters::FTS5_DEFAULT, || {
                            shared.is_cancelled()
                        }),
                    ))
                })
                .unwrap();
            start.elapsed().as_secs_f64() * 1e3
        };
        let (mut plain, mut watched) = (Vec::new(), Vec::new());
        for _ in 0..RUNS {
            plain.push(time(&without));
            watched.push(time(&with));
        }
        for (name, mut times) in [("no token", plain), ("token", watched)] {
            times.sort_by(f64::total_cmp);
            println!(
                "cancel_token_microbenchmark: {name}: min {:.3} ms, p50 {:.3} ms, p95 {:.3} ms",
                times[0],
                times[RUNS / 2],
                times[RUNS * 95 / 100]
            );
        }
    }

    // SPEC-0010-R79, R82: a form is a whole word. Only the word itself, or a
    // code, is searched by its start.
    #[test]
    fn no_form_is_a_prefix_match() {
        let concept = |forms: [&str; 2], kind| Concept {
            word: forms[0].into(),
            forms: forms.map(String::from).to_vec(),
            kind,
            start: WordStart::WhenAlone,
        };
        let mut expression = Expression::default();
        let word = concept(["venda", "vendas"], ConceptKind::Word);
        expression.concept(0, &word, false, 1);
        let alone = concept(["garant", "garants"], ConceptKind::Word);
        expression.concept(1, &alone, true, 1);
        let code = concept(["xt 65", "xt65"], ConceptKind::Code);
        expression.concept(2, &code, true, 1);
        assert_eq!(
            expression.text,
            r#""venda" OR "vendas" OR "garant"* OR "garants" OR "xt 65"* OR "xt65"*"#
        );
        assert_eq!(expression.concept_of, [0, 0, 1, 1, 2, 2]);
    }

    /// A table of the tokenizer of the full text with one row for each text,
    /// numbered from 1.
    fn full_text(texts: impl Iterator<Item = String>) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE VIRTUAL TABLE t USING fts5(text, tokenize = 'unicode61 remove_diacritics 2');
                 BEGIN;",
            )
            .unwrap();
        let mut insert = connection
            .prepare("INSERT INTO t (rowid, text) VALUES (?1, ?2)")
            .unwrap();
        for (row, text) in (1_i64..).zip(texts) {
            insert.execute(params![row, text]).unwrap();
        }
        drop(insert);
        connection.execute_batch("COMMIT;").unwrap();
        connection
    }

    /// The concept of one typed word, with the forms as the analyzer folds them.
    fn folded(word: &str, others: &[&str], start: WordStart) -> Concept {
        Concept {
            word: word.to_owned(),
            forms: std::iter::once(word)
                .chain(others.iter().copied())
                .map(seeky_core::fold)
                .collect(),
            kind: ConceptKind::Word,
            start,
        }
    }

    /// The rows that the expression of `concept` finds, whether its start was
    /// searched, and the expression.
    fn rows_of(connection: &Connection, concept: &Concept) -> (Vec<i64>, bool, String) {
        let mut by_start = [false];
        let asked = std::slice::from_ref(concept);
        decide_starts(connection, "t", asked, &mut by_start).unwrap();
        let mut expression = Expression::default();
        expression.concept(0, concept, by_start[0], 1);
        let rows = connection
            .prepare("SELECT rowid FROM t WHERE t MATCH ?1 ORDER BY rowid")
            .unwrap()
            .query_map([&expression.text], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<i64>>>()
            .unwrap();
        (rows, by_start[0], expression.text)
    }

    // SPEC-0006-R45, SPEC-0010-R79, R82: FTS5 keeps letters that the analyzer
    // writes out, so the word as typed is asked too.
    #[test]
    fn a_letter_that_the_analyzer_writes_out_is_found_in_the_text() {
        let texts = [
            "die lange Stra\u{df}e",
            "Reise nach \u{141}\u{f3}d\u{17a}",
            "\u{c6}r\u{f8} liegt im Meer",
            "eine Stra\u{df}enbahn",
            "zwei Strassen",
            "a\u{e7}\u{e3}o e rea\u{e7}\u{e3}o",
        ];
        let connection = full_text(texts.iter().map(|text| (*text).to_owned()));
        let found = |word: &str, others: &[&str], start| {
            let (rows, by_start, _) = rows_of(&connection, &folded(word, others, start));
            (rows, by_start)
        };

        let never = WordStart::Never;
        assert_eq!(found("stra\u{df}e", &[], never), (vec![1], false));
        assert_eq!(found("\u{141}\u{f3}d\u{17a}", &[], never), (vec![2], false));
        assert_eq!(found("\u{c6}r\u{f8}", &[], never), (vec![3], false));
        // The word as typed is searched by its start like the word itself.
        assert_eq!(
            found("\u{141}\u{f3}", &[], WordStart::Typing),
            (vec![2], true)
        );

        // The index has the word when either spelling is there: with another
        // form of it, the start is not searched.
        assert_eq!(
            found("Stra\u{df}e", &["Stra\u{df}en"], WordStart::WhenAlone),
            (vec![1, 5], false)
        );
        // In neither spelling: the start is searched, in both.
        assert_eq!(
            found("Stra\u{df}", &["Stra\u{df}s"], WordStart::WhenAlone),
            (vec![1, 4, 5], true)
        );

        // A diacritic on a plain letter is folded by FTS5 too: one phrase.
        let (rows, _, expression) = rows_of(&connection, &folded("a\u{e7}\u{e3}o", &[], never));
        assert_eq!((rows, expression.as_str()), (vec![6], r#""acao""#));
    }

    // SPEC-0006-R45: every letter that a person types is found in a text that
    // has it, by the folded forms or by the word as typed.
    #[test]
    fn every_letter_of_unicode_is_found_as_it_is_typed() {
        let letters: Vec<char> = (char::MIN..=char::MAX)
            .filter(|c| c.is_alphabetic())
            .filter(|&c| !unicode_normalization::char::is_combining_mark(c))
            .collect();
        let word = |letter: char| format!("zz{letter}zz");
        let connection = full_text(letters.iter().map(|&letter| word(letter)));
        let mut find = connection
            .prepare("SELECT 1 FROM t WHERE t MATCH ?1 AND rowid = ?2")
            .unwrap();
        let lost: Vec<String> = (1_i64..)
            .zip(&letters)
            .filter(|&(row, &letter)| {
                let mut expression = Expression::default();
                expression.concept(0, &folded(&word(letter), &[], WordStart::Never), false, 1);
                !find.exists(params![expression.text, row]).unwrap()
            })
            .map(|(_, &letter)| format!("U+{:04X}", u32::from(letter)))
            .collect();
        assert!(lost.is_empty(), "{lost:?}");
    }

    #[test]
    #[ignore = "PERF-3 exact scoring microbenchmark; run with --release --ignored"]
    fn exact_vector_scoring_microbenchmark() {
        use std::hint::black_box;
        use std::time::Instant;
        const DIMENSION: usize = 768;
        const LIMIT: usize = 100;
        let mut state = 1u32;
        let vectors: Vec<_> = (0..100_000 * DIMENSION)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) as f32 / 16_777_216.0 - 0.5
            })
            .collect();
        let query = black_box(&vectors[..DIMENSION]);
        for count in [10_000, 50_000, 100_000] {
            let (input, _) = black_box(&vectors[..count * DIMENSION]).as_chunks::<DIMENSION>();
            let mut baseline = Vec::new();
            let mut candidate = Vec::new();
            for _ in 0..10 {
                let start = Instant::now();
                let mut hits: Vec<_> = input
                    .iter()
                    .enumerate()
                    .map(|(id, row)| {
                        VectorHit(Scored {
                            score: row.iter().zip(query).map(|(a, b)| a * b).sum(),
                            unit: UnitRef::Passage(PassageId(id as i64)),
                        })
                    })
                    .collect();
                hits.sort_unstable_by(|a, b| b.cmp(a));
                hits.truncate(LIMIT);
                black_box(hits);
                baseline.push(start.elapsed());
                let start = Instant::now();
                let mut heap = BinaryHeap::new();
                for (id, row) in input.iter().enumerate() {
                    keep_vector_hit(
                        &mut heap,
                        VectorHit(Scored {
                            score: dot_f32(row, query),
                            unit: UnitRef::Passage(PassageId(id as i64)),
                        }),
                        LIMIT,
                    );
                }
                black_box(heap.into_sorted_vec());
                candidate.push(start.elapsed());
            }
            for (implementation, times) in [("before", &mut baseline), ("after", &mut candidate)] {
                times.sort_unstable();
                println!(
                    "exact_scoring_{implementation} vectors={count} dimensions={DIMENSION} top={LIMIT} p50_ms={:.3} p95_ms={:.3}",
                    times[5].as_secs_f64() * 1_000.0,
                    times[9].as_secs_f64() * 1_000.0
                );
            }
        }
    }

    proptest::proptest! {
        // SPEC-0006-R24: regrouping f32 sums preserves normalized-vector scores.
        #[test]
        fn unrolled_dot_preserves_normalized_scores(
            pairs in proptest::collection::vec((-1.0f32..1.0, -1.0f32..1.0), 0..1025)
        ) {
            let scale = (pairs.len().max(1) as f32).sqrt();
            let (left, right): (Vec<_>, Vec<_>) = pairs.into_iter()
                .map(|(left, right)| (left / scale, right / scale)).unzip();
            let reference: f32 = left.iter().zip(&right).map(|(a, b)| a * b).sum();
            proptest::prop_assert!((dot_f32(&left, &right) - reference).abs() < 1e-5);
        }

        // SPEC-0006-R23: lowest UnitRef wins equal scores independently of input order.
        #[test]
        fn bounded_top_k_matches_full_sort(
            scores in proptest::collection::vec((-5i8..5, 0i64..1000), 0..300),
            limit in 1usize..50,
        ) {
            let mut full = Vec::new();
            let mut heap = BinaryHeap::new();
            for (score, id) in scores {
                let hit = VectorHit(Scored { unit: UnitRef::Passage(PassageId(id)), score: f32::from(score) });
                full.push(hit);
                keep_vector_hit(&mut heap, hit, limit);
                proptest::prop_assert!(heap.len() <= limit);
            }
            full.sort_unstable_by(|a, b| b.cmp(a));
            full.truncate(limit);
            let actual: Vec<_> = heap.into_sorted_vec().into_iter().map(|Reverse(hit)| hit).collect();
            proptest::prop_assert_eq!(actual, full);
        }
    }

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
                   id, file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset
                 ) VALUES (1, 1, 1, 0, ?1, 0, 5)",
                params![crate::codec::compress_passage("alpha").unwrap()],
            )
            .unwrap();
        SharedConnection::new(connection)
    }

    fn db<T>(shared: &SharedConnection, run: impl FnOnce(&Connection) -> T) -> T {
        let guard = shared.0.connection.lock().unwrap();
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
            location: "sqlite".into(),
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
    fn has_vectors_answers_for_many_units_at_once() {
        // SPEC-0010-R86: a unit with a vector of the instance, a passage
        // without one, and a unit that can have none.
        let shared = memory();
        let instance_id = db(&shared, |connection| insert_instance(connection, 4));
        let index = ExactF32VectorIndex::new(shared.clone(), &instance_ref(instance_id, 4));
        let units = [
            UnitRef::Passage(PassageId(2)),
            UnitRef::Passage(PassageId(1)),
            UnitRef::File(seeky_core::FileId(1)),
        ];
        assert_eq!(
            index.has_vectors(&units).expect("read"),
            Some(vec![false, true, false])
        );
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

    #[test]
    fn malformed_stored_vector_is_rejected() {
        // WP-2.9: streaming decodes the same bytes the materialised read did,
        // so a bad cache row is still a typed error, never a panic or a hit.
        let shared = memory();
        let instance_id = db(&shared, |connection| insert_instance(connection, 4));
        let index = ExactF32VectorIndex::new(shared.clone(), &instance_ref(instance_id, 4));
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
        let corrupt = db(&shared, |connection| {
            connection
                .execute("UPDATE embedding_cache SET vector = 42", [])
                .map_err(|_| ())
        });
        corrupt.expect("an integer is storable in a BLOB column");
        assert!(matches!(
            index
                .search(&query, UnitFilter::All, 5)
                .expect_err("reject"),
            IndexError::Corrupt {
                kind: IndexKind::Vector
            }
        ));
        db(&shared, |connection| {
            connection
                .execute("UPDATE embedding_cache SET vector = x'0000'", [])
                .unwrap();
        });
        assert!(matches!(
            index
                .search(&query, UnitFilter::All, 5)
                .expect_err("reject"),
            IndexError::Corrupt {
                kind: IndexKind::Vector
            }
        ));
        db(&shared, |connection| {
            connection
                .execute(
                    "UPDATE embedding_cache SET vector = x'0000C07F000000000000000000000000'",
                    [],
                )
                .unwrap();
        });
        assert!(matches!(
            index
                .search(&query, UnitFilter::All, 5)
                .expect_err("reject"),
            IndexError::Corrupt {
                kind: IndexKind::Vector
            }
        ));
        db(&shared, |connection| {
            connection
                .execute(
                    "UPDATE embedding_cache SET vector = x'0000803F000000000000000000000000'",
                    [],
                )
                .unwrap();
        });
        assert_eq!(
            index
                .search(&query, UnitFilter::All, 5)
                .expect("search")
                .len(),
            1
        );
    }

    /// One ready text vector instance with no rows, so a test seeds its own.
    fn insert_empty_instance(connection: &Connection, dimension: u32, metric: &str) -> i64 {
        connection
            .execute(
                "INSERT INTO index_instances(
                   kind, modality, backend, backend_version, build_key, space_key,
                   parity_group, dimension, encoding, metric, location, state,
                   applied_through, units
                 ) VALUES ('vector', 'text', 'exact-f32', 1, ?1, ?2, 'pg', ?3, 'f32le',
                           ?4, 'sqlite', 'ready', 0, 0)",
                params![
                    format!("build-scan-{dimension}-{metric}"),
                    format!("space-{dimension}"),
                    i64::from(dimension),
                    metric
                ],
            )
            .unwrap();
        connection.last_insert_rowid()
    }

    /// A deterministic vector: a xorshift stream in [-0.5, 0.5], with every
    /// 97th row a copy of the row before it so exact score ties occur and the
    /// unit-id tie-break is exercised.
    fn fixture_vector(dimension: usize, row: usize) -> Vec<f32> {
        let source = if row > 0 && row.is_multiple_of(97) {
            row - 1
        } else {
            row
        };
        let mut state = 0x9e37_79b9_7f4a_7c15_u64 ^ (source as u64 + 1);
        (0..dimension)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 11) as f32 / (1_u64 << 53) as f32 - 0.5
            })
            .collect()
    }

    /// Two files, `rows` passages split between them, and one cache row and
    /// vector entry per passage, for an instance of `dimension`.
    fn seed_scan_fixture(shared: &SharedConnection, instance_id: i64, dimension: u32, rows: usize) {
        db(shared, |connection| {
            connection
                .execute(
                    "INSERT INTO files(
                       id, doc_id, root_id, rel_path, path, title, ext, size, modified,
                       modified_ns, status, indexed_at
                     ) VALUES (2, 'doc-2', 'root-1', 'g.txt', '/g.txt', 'g', 'txt', 1, 0, 0,
                               'indexed', 0)",
                    [],
                )
                .unwrap();
            // The fixture owns the passage table: `memory()` seeds one passage
            // for the single-unit tests, and this scan seeds its own ids.
            connection.execute("DELETE FROM passages", []).unwrap();
            connection.execute_batch("BEGIN").unwrap();
            {
                let mut passage = connection
                    .prepare(
                        "INSERT INTO passages(
                           id, file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset
                         ) VALUES (?1, ?2, 1, ?3, ?4, 0, 3)",
                    )
                    .unwrap();
                let mut cache = connection
                    .prepare(
                        "INSERT INTO embedding_cache(
                           space_key, embed_key, encoding, dimension, vector, created_at
                         ) VALUES (?1, ?2, 'f32le', ?3, ?4, 0)",
                    )
                    .unwrap();
                let mut entry = connection
                    .prepare(
                        "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
                         VALUES (?1, 'passage', ?2, ?3)",
                    )
                    .unwrap();
                for row in 0..rows {
                    let unit_id = row as i64 + 1;
                    let mut embed_key = [0_u8; 32];
                    embed_key[..8].copy_from_slice(&(row as u64).to_le_bytes());
                    let mut bytes = Vec::with_capacity(dimension as usize * 4);
                    for value in fixture_vector(dimension as usize, row) {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                    let file = i64::try_from(row % 2).unwrap() + 1;
                    passage
                        .execute(params![
                            unit_id,
                            file,
                            unit_id,
                            crate::codec::compress_passage("row").unwrap()
                        ])
                        .unwrap();
                    cache
                        .execute(params![
                            format!("space-{dimension}"),
                            embed_key.as_slice(),
                            i64::from(dimension),
                            bytes
                        ])
                        .unwrap();
                    entry
                        .execute(params![instance_id, unit_id, embed_key.as_slice()])
                        .unwrap();
                }
            }
            connection.execute_batch("COMMIT").unwrap();
        });
    }

    /// The pre-change scan, kept here as the parity reference: every row
    /// materialised as its own `Vec<f32>`, then the same dot products, the same
    /// total order, and the same truncation.
    ///
    /// It is the adapter's `search` body as it stood before WP-2.9's
    /// access-shape fix, verbatim except that it takes the adapter's fields
    /// instead of `self`.
    fn materialised_scan(
        connection: &Connection,
        instance_id: i64,
        space: &VectorSpace,
        query: &QueryVector<'_>,
        files: Option<&FileSet>,
        limit: usize,
    ) -> std::result::Result<Vec<Scored<UnitRef>>, IndexError> {
        let (unit_table, alias, unit_kind, file_column) = match space.modality {
            Modality::Text => ("passages", "p", "passage", "p.file_id"),
            Modality::Image => ("visual_units", "v", "visual", "v.file_id"),
        };
        let mut sql = format!(
            "SELECT ve.unit_id, c.vector
             FROM vector_entries ve
             JOIN embedding_cache c
               ON c.space_key = ?1 AND c.embed_key = ve.embed_key
             JOIN {unit_table} {alias} ON {alias}.id = ve.unit_id
             WHERE ve.instance_id = ?2 AND ve.unit_kind = '{unit_kind}'"
        );
        let mut values = vec![
            rusqlite::types::Value::Text(space.space_key.clone()),
            rusqlite::types::Value::Integer(instance_id),
        ];
        if !push_file_predicate(files, file_column, &mut sql, &mut values) {
            return Ok(Vec::new());
        }
        sql.push_str(" ORDER BY ve.unit_id");
        let mut statement = connection.prepare(&sql).unwrap();
        let rows = statement
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let expected = usize::try_from(space.dimension).unwrap_or(0);
        let mut decoded: Vec<(i64, Vec<f32>)> = Vec::with_capacity(rows.len());
        for (unit_id, bytes) in rows {
            let mut vector = Vec::with_capacity(expected);
            for chunk in bytes.as_chunks::<4>().0 {
                vector.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            decoded.push((unit_id, vector));
        }
        let query_norm = match space.metric {
            Metric::Dot => 1.0,
            Metric::Cosine => query
                .values
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt(),
        };
        let mut hits = Vec::with_capacity(decoded.len());
        for (unit_id, vector) in decoded {
            let dot: f32 = vector
                .iter()
                .zip(query.values.iter())
                .map(|(a, b)| a * b)
                .sum();
            let score = match space.metric {
                Metric::Dot => dot,
                Metric::Cosine => {
                    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
                    if query_norm == 0.0 || norm == 0.0 {
                        0.0
                    } else {
                        dot / (norm * query_norm)
                    }
                }
            };
            hits.push(Scored {
                unit: match space.modality {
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

    #[test]
    fn streamed_scan_matches_the_materialised_reference() {
        // WP-2.9: the access shape changed; no score, no order, no tie, and no
        // truncation may move. More than two scan steps, both metrics.
        let shared = memory();
        let dimension = 8;
        let rows = crate::db::scan_chunk_rows(dimension) * 2 + 1;
        for (metric, recorded) in [(Metric::Dot, "dot"), (Metric::Cosine, "cosine")] {
            let instance_id = db(&shared, |connection| {
                insert_empty_instance(connection, dimension, recorded)
            });
            seed_scan_fixture(&shared, instance_id, dimension, rows);
            let mut instance = instance_ref(instance_id, dimension);
            instance.metric = Some(metric);
            let index = ExactF32VectorIndex::new(shared.clone(), &instance);
            let query_values: Vec<f32> = fixture_vector(dimension as usize, 3)
                .iter()
                .map(|value| value * 1.5)
                .collect();
            let query = QueryVector {
                space_key: index.space().space_key.as_str(),
                values: &query_values,
            };
            let other_file = FileSet::new(vec![seeky_core::FileId(2)]);
            let no_files = FileSet::new(Vec::new());
            for (filter, limit) in [
                (UnitFilter::All, 100),
                (UnitFilter::All, rows),
                (UnitFilter::All, 7),
                (UnitFilter::Files(&other_file), 50),
                (UnitFilter::Files(&other_file), 3),
                (UnitFilter::Files(&no_files), 10),
            ] {
                let streamed = index.search(&query, filter, limit).expect("scan");
                let files = files_of(filter);
                let materialised = db(&shared, |connection| {
                    materialised_scan(connection, instance_id, index.space(), &query, files, limit)
                })
                .expect("reference");
                assert_eq!(streamed.len(), materialised.len(), "{recorded} {limit}");
                for (left, right) in streamed.iter().zip(&materialised) {
                    assert_eq!(left.unit, right.unit, "{recorded} {limit}");
                    assert_eq!(
                        left.score.to_bits(),
                        right.score.to_bits(),
                        "{recorded} {limit}: {:?} vs {:?}",
                        left.score,
                        right.score
                    );
                }
            }
            db(&shared, |connection| {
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
                connection.execute("DELETE FROM passages", []).unwrap();
                connection
                    .execute("DELETE FROM files WHERE id = 2", [])
                    .unwrap();
            });
        }
    }
}
