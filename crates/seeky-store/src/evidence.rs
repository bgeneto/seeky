//! What each matched passage has of each word of a query, read in one pass
//! (ADR-0109, SPEC-0006-R73).
//!
//! FTS5's `bm25()` scores each phrase by itself, so two forms of one word count
//! twice. The places of the forms are only known inside FTS5. A function that
//! runs there counts one place once for one concept (a word of the person), and
//! the score is computed from these counts with the formula of `bm25()`.
//!
//! This module holds audited `unsafe` (SPEC-0001 §5.3): `rusqlite` has no safe
//! wrapper for a function of FTS5. The state of a query goes into the function
//! as a bound pointer, so there is no global state and none on the connection.

use crate::error::sqlite_to_store_error;
use crate::index::{MAX_INLINE_FILE_BINDS, index_error, push_file_predicate};
use crate::{Result, StoreError};
use rusqlite::types::{ToSqlOutput, Value};
use rusqlite::{Connection, OptionalExtension, ffi};
use seeky_core::{
    Bm25Parameters, FileId, FileSet, Hydration, IndexError, IndexKind, MAX_CONCEPTS, PassageId,
    StoreComponent, TextCounts, TextEvidence, WordPassage,
};
use std::cmp::Ordering;
use std::ffi::{CStr, c_int, c_void};

/// The name of the function in SQL.
const FUNCTION: &CStr = c"seeky_evidence";
/// The type name under which the state of a query is bound.
const STATE_TYPE: &CStr = c"seeky_evidence_state";

/// A MATCH expression, and for each phrase of it, in its order, the concept that
/// it belongs to (below [`MAX_CONCEPTS`], one bit each in a `u64`).
pub(crate) struct Phrases<'a> {
    pub(crate) expression: &'a str,
    pub(crate) concept_of: &'a [u8],
}

/// Every passage that the expression matches, with how often it has each concept.
pub(crate) struct Evidence {
    rows: Vec<Passage>,
    /// The counts of all rows, one after the other.
    counts: Vec<Count>,
    /// All passages of the instance, matched or not.
    instance_passages: i64,
    average_length: f64,
    with: [u64; MAX_CONCEPTS],
}

struct Passage {
    id: i64,
    /// In tokens.
    length: u32,
    /// Where its counts end; they start where those of the row before end.
    end: u32,
}

struct Count {
    concept: u8,
    times: u16,
}

/// What the function reads and writes while one statement runs.
struct State<'a> {
    concept_of: &'a [u8],
    /// The IDs of the passages that are read, ascending; all without it.
    only: Option<&'a [i64]>,
    evidence: Evidence,
}

/// Passages that are scored between two looks at the token of the search.
const ROWS_BETWEEN_LOOKS: usize = 4_096;

/// The places of the concepts in one passage. FTS5 gives them in the order of the
/// text, so a place that counted already is always the last one of its concept.
struct Tally {
    found: u64,
    times: [u16; MAX_CONCEPTS],
    last: [(c_int, c_int); MAX_CONCEPTS],
}

impl Tally {
    fn new() -> Self {
        Self {
            found: 0,
            times: [0; MAX_CONCEPTS],
            last: [(0, 0); MAX_CONCEPTS],
        }
    }

    /// Count a place, or `None` for a concept that is out of range.
    fn add(&mut self, concept: u8, place: (c_int, c_int)) -> Option<()> {
        let index = usize::from(concept);
        let times = self.times.get_mut(index)?;
        let last = self.last.get_mut(index)?;
        let bit = 1_u64.checked_shl(u32::from(concept))?;
        if self.found & bit == 0 || *last != place {
            *times = times.saturating_add(1);
            *last = place;
            self.found |= bit;
        }
        Some(())
    }
}

impl Evidence {
    fn empty() -> Self {
        Self {
            rows: Vec::new(),
            counts: Vec::new(),
            instance_passages: 0,
            average_length: 0.0,
            with: [0; MAX_CONCEPTS],
        }
    }

    fn push(&mut self, id: i64, length: c_int, tally: &Tally) -> Option<()> {
        let mut rest = tally.found;
        while rest != 0 {
            let concept = rest.trailing_zeros();
            rest &= rest - 1;
            let index = usize::try_from(concept).ok()?;
            let with = self.with.get_mut(index)?;
            *with = with.saturating_add(1);
            self.counts.push(Count {
                concept: u8::try_from(concept).ok()?,
                times: *tally.times.get(index)?,
            });
        }
        self.rows.push(Passage {
            id,
            length: u32::try_from(length).ok()?,
            end: u32::try_from(self.counts.len()).ok()?,
        });
        Some(())
    }

    /// The length and the counts of one matched passage. The rows are in
    /// ascending order of the ID.
    fn row(&self, id: i64) -> Option<(u32, &[Count])> {
        let at = self.rows.binary_search_by_key(&id, |row| row.id).ok()?;
        let start = at
            .checked_sub(1)
            .map_or(0, |before| self.rows[before].end as usize);
        let row = &self.rows[at];
        Some((row.length, self.counts.get(start..row.end as usize)?))
    }

    /// In how many passages of the instance the concept is. All matches are
    /// read, so this is exact, whatever filter the search carries.
    #[cfg(test)]
    pub(crate) fn passages_with(&self, concept: u8) -> u64 {
        self.with.get(usize::from(concept)).copied().unwrap_or(0)
    }

    /// `scores` in groups by how many of the concepts of `codes` the passage
    /// has, the most first (SPEC-0010-R88). One group without codes.
    pub(crate) fn by_codes(&self, scores: Vec<(i64, f64)>, codes: u64) -> Vec<Vec<(i64, f64)>> {
        if codes == 0 {
            return vec![scores];
        }
        let mut groups = vec![Vec::new(); codes.count_ones() as usize + 1];
        for (id, score) in scores {
            let has = self.row(id).map_or(0, |(_, counts)| {
                counts
                    .iter()
                    .filter(|count| codes & (1 << count.concept) != 0)
                    .count()
            });
            let last = groups.len() - 1;
            groups[last - has.min(last)].push((id, score));
        }
        groups
    }

    /// BM25 of every matched passage, larger is better. When `stopped` says
    /// so, the passages that are left are not scored.
    pub(crate) fn scores(
        &self,
        parameters: Bm25Parameters,
        stopped: impl Fn() -> bool,
    ) -> Vec<(i64, f64)> {
        let Bm25Parameters { k1, b } = parameters;
        let passages = self.instance_passages as f64;
        // The formula of FTS5's `bm25()`, in its order of operations.
        let rarity = self.with.map(|with| {
            let with = with as f64;
            let idf = ((passages - with + 0.5) / (with + 0.5)).ln();
            if idf <= 0.0 { 1e-6 } else { idf }
        });
        let mut scores = Vec::with_capacity(self.rows.len());
        let mut start = 0;
        for (at, passage) in self.rows.iter().enumerate() {
            if at % ROWS_BETWEEN_LOOKS == 0 && stopped() {
                break;
            }
            let end = passage.end as usize;
            let counts = self.counts.get(start..end).unwrap_or_default();
            start = end;
            let length = f64::from(passage.length);
            let mut score = 0.0;
            for count in counts {
                let times = f64::from(count.times);
                score += rarity[usize::from(count.concept)]
                    * ((times * (k1 + 1.0))
                        / (times + k1 * (1.0 - b + b * length / self.average_length)));
            }
            scores.push((passage.id, score));
        }
        scores
    }
}

/// Add the function to the FTS5 of this connection. [`read`] needs it. A second
/// call replaces the first one.
pub(crate) fn register(conn: &Connection) -> Result<()> {
    let mut api: *mut ffi::fts5_api = std::ptr::null_mut();
    // SQLite writes the address of the FTS5 interface of this connection to `api`.
    let out = ToSqlOutput::Pointer((
        (&raw mut api).cast_const().cast::<c_void>(),
        c"fts5_api_ptr",
        None,
    ));
    conn.query_row("SELECT fts5(?1)", [out], |_| Ok(()))
        .map_err(sqlite_to_store_error)?;
    create_function(api)
}

#[allow(unsafe_code)]
fn create_function(api: *mut ffi::fts5_api) -> Result<()> {
    // SAFETY: `api` is null or the interface that SQLite wrote just now for an
    // open connection, which the caller still borrows.
    let create = unsafe { api.as_ref() }.and_then(|api| api.xCreateFunction);
    let Some(create) = create else {
        return Err(StoreError::Sqlite(ffi::SQLITE_ERROR));
    };
    // SAFETY: `api` is the live interface from above. SQLite copies the name,
    // there is no user data and so no destructor, and the callback has the
    // signature that FTS5 declares.
    let code = unsafe {
        create(
            api,
            FUNCTION.as_ptr(),
            std::ptr::null_mut(),
            Some(collect_row),
            None,
        )
    };
    if code == ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(StoreError::Sqlite(code))
    }
}

/// What FTS5 calls for each matched row. Nothing may unwind into SQLite.
#[allow(unsafe_code)]
unsafe extern "C" fn collect_row(
    api: *const ffi::Fts5ExtensionApi,
    fts: *mut ffi::Fts5Context,
    context: *mut ffi::sqlite3_context,
    arguments: c_int,
    values: *mut *mut ffi::sqlite3_value,
) {
    let outcome = std::panic::catch_unwind(|| {
        // SAFETY: these are the pointers that FTS5 gave to this very call.
        unsafe { read_row(api, fts, arguments, values) }
    });
    let code = match outcome {
        Ok(Ok(())) => return,
        Ok(Err(code)) => code,
        Err(_) => ffi::SQLITE_ERROR,
    };
    // SAFETY: `context` is the result context of this call.
    unsafe { ffi::sqlite3_result_error_code(context, code) };
}

/// Add the current row to the state of the query. The error is an SQLite code.
///
/// # Safety
///
/// The pointers are those that FTS5 gave to the running call of [`collect_row`].
#[allow(unsafe_code)]
unsafe fn read_row(
    api: *const ffi::Fts5ExtensionApi,
    fts: *mut ffi::Fts5Context,
    arguments: c_int,
    values: *mut *mut ffi::sqlite3_value,
) -> std::result::Result<(), c_int> {
    if arguments != 1 || values.is_null() {
        return Err(ffi::SQLITE_MISUSE);
    }
    // SAFETY: `values` is not null and holds `arguments` values, so one.
    let value = unsafe { *values };
    if value.is_null() {
        return Err(ffi::SQLITE_MISUSE);
    }
    // SAFETY: `value` is a live argument of this call. SQLite gives the pointer
    // back only when it was bound under `STATE_TYPE`, which only `read` does,
    // with a `State` that outlives its statement. `read` does not touch it while
    // the statement runs, and the calls of one statement run one at a time.
    let state = unsafe {
        ffi::sqlite3_value_pointer(value, STATE_TYPE.as_ptr())
            .cast::<State<'_>>()
            .as_mut()
    };
    let state = state.ok_or(ffi::SQLITE_MISUSE)?;
    // SAFETY: FTS5 passes its interface table, which lives during the call.
    let api = unsafe { api.as_ref() }.ok_or(ffi::SQLITE_MISUSE)?;
    let (
        Some(phrase_count),
        Some(row_count),
        Some(total_size),
        Some(instance_count),
        Some(instance),
        Some(column_size),
        Some(row_id),
    ) = (
        api.xPhraseCount,
        api.xRowCount,
        api.xColumnTotalSize,
        api.xInstCount,
        api.xInst,
        api.xColumnSize,
        api.xRowid,
    )
    else {
        return Err(ffi::SQLITE_ERROR);
    };
    let ok = |code: c_int| {
        if code == ffi::SQLITE_OK {
            Ok(())
        } else {
            Err(code)
        }
    };

    // SAFETY: `fts` is the context of this call, which all these functions take.
    let phrases = unsafe { phrase_count(fts) };
    if usize::try_from(phrases).ok() != Some(state.concept_of.len()) {
        return Err(ffi::SQLITE_RANGE);
    }
    if state.evidence.rows.is_empty() {
        let (mut passages, mut tokens) = (0, 0);
        // SAFETY: as above; each function writes to one live local.
        ok(unsafe { row_count(fts, &raw mut passages) })?;
        // SAFETY: as above. Column -1 means all columns.
        ok(unsafe { total_size(fts, -1, &raw mut tokens) })?;
        state.evidence.instance_passages = passages;
        state.evidence.average_length = tokens as f64 / passages as f64;
    }

    // SAFETY: `fts` is the context of this call.
    let id = unsafe { row_id(fts) };
    if state
        .only
        .is_some_and(|only| only.binary_search(&id).is_err())
    {
        return Ok(());
    }

    let mut places = 0;
    // SAFETY: as above; the function writes to one live local.
    ok(unsafe { instance_count(fts, &raw mut places) })?;
    let mut tally = Tally::new();
    for place in 0..places {
        let (mut phrase, mut column, mut offset) = (0, 0, 0);
        // SAFETY: `place` is below the count; three live locals are written.
        ok(unsafe {
            instance(
                fts,
                place,
                &raw mut phrase,
                &raw mut column,
                &raw mut offset,
            )
        })?;
        let concept = usize::try_from(phrase)
            .ok()
            .and_then(|phrase| state.concept_of.get(phrase));
        concept
            .and_then(|concept| tally.add(*concept, (column, offset)))
            .ok_or(ffi::SQLITE_RANGE)?;
    }
    let mut length = 0;
    // SAFETY: as above; the function writes to one live local.
    ok(unsafe { column_size(fts, -1, &raw mut length) })?;
    state
        .evidence
        .push(id, length, &tally)
        .ok_or(ffi::SQLITE_TOOBIG)
}

/// Read every passage that the expression matches. The connection needs
/// [`register`] first.
pub(crate) fn read(conn: &Connection, table: &str, phrases: &Phrases<'_>) -> Result<Evidence> {
    read_rows(conn, table, phrases, None, None)
}

/// Read the passages that [`newest`] chose. The statement walks no passage
/// older than the first of them.
pub(crate) fn read_newest(
    conn: &Connection,
    table: &str,
    phrases: &Phrases<'_>,
    newest: &Newest,
) -> Result<Evidence> {
    let (Some(&first), Some(&last)) = (newest.ids.first(), newest.ids.last()) else {
        return unmatched(conn, table);
    };
    // Without a filter, every match between the two is one of them.
    let only = newest.filtered.then_some(newest.ids.as_slice());
    read_rows(conn, table, phrases, Some([first, last]), only)
}

fn read_rows(
    conn: &Connection,
    table: &str,
    phrases: &Phrases<'_>,
    // The first and the last ID that are read; an ordinary search has no
    // bounds, which SQLite would test on every row.
    bounds: Option<[i64; 2]>,
    only: Option<&[i64]>,
) -> Result<Evidence> {
    let mut state = State {
        concept_of: phrases.concept_of,
        only,
        evidence: Evidence::empty(),
    };
    {
        // The statement ends with this block, before `state` is used again.
        let pointer = ToSqlOutput::Pointer((
            (&raw mut state).cast_const().cast::<c_void>(),
            STATE_TYPE,
            None,
        ));
        let function = FUNCTION.to_string_lossy();
        let within = bounds.map_or("", |_| "AND rowid BETWEEN ?3 AND ?4");
        let mut statement = conn
            .prepare(&format!(
                "SELECT {function}({table}, ?2) FROM {table}
                 WHERE {table} MATCH ?1 {within} ORDER BY rowid"
            ))
            .map_err(sqlite_to_store_error)?;
        let mut values: Vec<&dyn rusqlite::ToSql> = vec![&phrases.expression, &pointer];
        if let Some(bounds) = &bounds {
            values.extend(bounds.iter().map(|id| id as &dyn rusqlite::ToSql));
        }
        let mut rows = statement
            .query(values.as_slice())
            .map_err(sqlite_to_store_error)?;
        while rows.next().map_err(sqlite_to_store_error)?.is_some() {}
    }
    if state.evidence.rows.is_empty() {
        return unmatched(conn, table);
    }
    Ok(state.evidence)
}

/// The evidence of a search that matched nothing. The function did not run, so
/// the passages and their tokens come from the record that FTS5 keeps of them,
/// the one that the function reads them from.
pub(crate) fn unmatched(conn: &Connection, table: &str) -> Result<Evidence> {
    let record: Vec<u8> = conn
        .query_row(
            &format!("SELECT block FROM {table}_data WHERE id = 1"),
            [],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    let mut evidence = Evidence::empty();
    // The record is empty until the first commit.
    if record.is_empty() {
        return Ok(evidence);
    }
    let mut rest = record.as_slice();
    let (Some(passages), Some(tokens)) = (varint(&mut rest), varint(&mut rest)) else {
        return Err(StoreError::Corrupt {
            component: StoreComponent::Database,
        });
    };
    evidence.instance_passages = passages;
    if passages > 0 {
        evidence.average_length = tokens as f64 / passages as f64;
    }
    Ok(evidence)
}

/// Take one SQLite varint from the front of `bytes`: seven bits a byte, the
/// high bit says that more follow, and a ninth byte gives all its eight.
fn varint(bytes: &mut &[u8]) -> Option<i64> {
    let mut value = 0_u64;
    for at in 0..9 {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        if at == 8 {
            value = (value << 8) | u64::from(byte);
        } else {
            value = (value << 7) | u64::from(byte & 0x7f);
            if byte & 0x80 != 0 {
                continue;
            }
        }
        return i64::try_from(value).ok();
    }
    None
}

/// By score, then by ID.
fn best_first(left: &(i64, f64), right: &(i64, f64)) -> Ordering {
    right
        .1
        .total_cmp(&left.1)
        .then_with(|| left.0.cmp(&right.0))
}

/// `columns` of the passages of `files`, read by `read`, in no order. With
/// `instance`, only those of the chunking that it indexes. More than
/// [`MAX_INLINE_FILE_BINDS`] files are not named to SQLite: the caller drops
/// the passages of the other files.
fn passages_of<T>(
    conn: &Connection,
    columns: &str,
    files: &FileSet,
    instance: Option<i64>,
    read: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut sql = format!("SELECT {columns} FROM passages WHERE 1");
    let mut values = Vec::new();
    if let Some(instance) = instance {
        sql.push_str(
            " AND chunking_id = COALESCE((
                SELECT g.chunking_id FROM generation_components c
                JOIN generations g ON g.id = c.generation_id
                WHERE c.instance_id = ? AND g.chunking_id IS NOT NULL
                LIMIT 1), chunking_id)",
        );
        values.push(Value::Integer(instance));
    }
    let named = Some(files).filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    if !push_file_predicate(named, "file_id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(values), read)
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// The passages of `files` in the chunking that `instance` indexes
/// (SPEC-0006-R76). See [`Hydration::file_passages`].
pub(crate) fn file_passages(
    conn: &Connection,
    files: &FileSet,
    instance: i64,
) -> Result<Vec<(PassageId, FileId)>> {
    passages_of(conn, "id, file_id", files, Some(instance), |row| {
        Ok((PassageId(row.get(0)?), FileId(row.get(1)?)))
    })
}

/// See [`Hydration::numbered_file_passages`].
pub(crate) fn numbered_file_passages(
    conn: &Connection,
    files: &FileSet,
    instance: i64,
) -> Result<Vec<(PassageId, FileId, u32)>> {
    passages_of(conn, "id, file_id, ordinal", files, Some(instance), |row| {
        Ok((PassageId(row.get(0)?), FileId(row.get(1)?), row.get(2)?))
    })
}

/// The passages that a search for common words only reads (SPEC-0010-R95).
pub(crate) struct Newest {
    /// Their IDs, ascending.
    ids: Vec<i64>,
    /// A filter chose among the matches.
    filtered: bool,
    /// More passages have one of the words and pass the filter.
    pub(crate) more: bool,
}

/// The `keep` passages with the highest IDs, those stored last, among the ones
/// that the expression matches and that belong to `files` (when given). The
/// walk goes from the highest ID down and stops at the first passage more.
pub(crate) fn newest(
    conn: &Connection,
    table: &str,
    expression: &str,
    files: Option<&FileSet>,
    keep: usize,
) -> Result<Newest> {
    // A few files have few passages: no more than `keep` need no walk.
    let few = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS);
    if let Some(ids) = few.map(|set| ids_of(conn, set)).transpose()?
        && ids.len() <= keep
    {
        return Ok(Newest {
            ids,
            filtered: true,
            more: false,
        });
    }
    // With a filter, each match brings its file with it.
    let sql = match files {
        None => {
            format!("SELECT rowid, 0 FROM {table} WHERE {table} MATCH ?1 ORDER BY rowid DESC")
        }
        Some(_) => format!(
            "SELECT {table}.rowid, p.file_id FROM {table}
             CROSS JOIN passages p ON p.id = {table}.rowid
             WHERE {table} MATCH ?1 ORDER BY {table}.rowid DESC"
        ),
    };
    let mut walk = conn.prepare_cached(&sql).map_err(sqlite_to_store_error)?;
    let mut rows = walk.query([expression]).map_err(sqlite_to_store_error)?;
    let mut ids = Vec::new();
    let mut more = false;
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let file = FileId(row.get(1).map_err(sqlite_to_store_error)?);
        if files.is_some_and(|set| !set.contains(file)) {
            continue;
        }
        if ids.len() == keep {
            more = true;
            break;
        }
        ids.push(row.get(0).map_err(sqlite_to_store_error)?);
    }
    ids.reverse();
    Ok(Newest {
        ids,
        filtered: files.is_some(),
        more,
    })
}

/// The IDs of the passages of a few files, ascending.
fn ids_of(conn: &Connection, files: &FileSet) -> Result<Vec<i64>> {
    let mut ids: Vec<i64> = passages_of(conn, "id, file_id", files, None, |row| row.get(0))?;
    ids.sort_unstable();
    Ok(ids)
}

/// What a search read of the words of a query (SPEC-0006-R76). It is memory
/// only, so it holds no read of the store while the search waits for its
/// reader or for a model (SPEC-0002-R31).
pub(crate) struct SearchEvidence {
    backend: &'static str,
    instance_id: i64,
    evidence: Evidence,
    /// For each concept of the query, the passages that have it; `None` when
    /// the search did not ask for it.
    with: Vec<Option<u64>>,
    /// More passages had a word than were read (SPEC-0010-R95).
    left_unread: bool,
}

impl SearchEvidence {
    /// `concepts` is the number of concepts of the query, and `concept_of`
    /// names those that the expression of the search asked for.
    pub(crate) fn new(
        backend: &'static str,
        instance_id: i64,
        evidence: Evidence,
        concept_of: &[u8],
        concepts: usize,
        left_unread: bool,
    ) -> Self {
        let with = (0..concepts)
            .map(|concept| {
                let asked = concept_of.iter().any(|&at| usize::from(at) == concept);
                evidence.with.get(concept).copied().filter(|_| asked)
            })
            .collect();
        Self {
            backend,
            instance_id,
            evidence,
            with,
            left_unread,
        }
    }
}

/// Add the counts of one passage to the places of each concept. A function word
/// has a number past the concepts, so it is not added.
fn add_counts(places: &mut [u32], counts: &[Count]) {
    for count in counts {
        if let Some(sum) = places.get_mut(usize::from(count.concept)) {
            *sum = sum.saturating_add(u32::from(count.times));
        }
    }
}

impl TextEvidence for SearchEvidence {
    fn left_unread(&self) -> bool {
        self.left_unread
    }

    fn counts(
        &self,
        passages: &[PassageId],
        files: &[FileId],
        reader: &dyn Hydration,
    ) -> std::result::Result<TextCounts, IndexError> {
        let width = self.with.len();

        let mut tokens = Vec::with_capacity(passages.len());
        let mut in_passages = vec![0; passages.len() * width];
        for (number, passage) in passages.iter().enumerate() {
            let row = self.evidence.row(passage.0);
            tokens.push(row.map(|(length, _)| length));
            if let Some((_, counts)) = row {
                add_counts(&mut in_passages[number * width..][..width], counts);
            }
        }

        // The sums of each file once, then in the order of the call.
        let set = FileSet::new(files.to_vec());
        let mut sizes = vec![0_u32; set.len()];
        let mut sums = vec![0; set.len() * width];
        if !set.is_empty() {
            let found = reader
                .file_passages(&set, self.instance_id)
                .map_err(|error| index_error(self.backend, IndexKind::Lexical, error))?;
            for (id, file) in found {
                let Ok(at) = set.ids().binary_search(&file) else {
                    continue;
                };
                sizes[at] = sizes[at].saturating_add(1);
                if let Some((_, counts)) = self.evidence.row(id.0) {
                    add_counts(&mut sums[at * width..][..width], counts);
                }
            }
        }
        let mut file_passages = Vec::with_capacity(files.len());
        let mut in_files = Vec::with_capacity(files.len() * width);
        for file in files {
            // The set holds every asked file.
            let at = set.ids().binary_search(file).unwrap_or_default();
            file_passages.push(sizes[at]);
            in_files.extend_from_slice(&sums[at * width..][..width]);
        }

        Ok(TextCounts {
            passages: u64::try_from(self.evidence.instance_passages).unwrap_or(0),
            average_tokens: self.evidence.average_length,
            with: self.with.clone(),
            tokens,
            in_passages,
            file_passages,
            in_files,
        })
    }

    fn word_passages(
        &self,
        files: &[FileId],
        reader: &dyn Hydration,
    ) -> std::result::Result<Vec<WordPassage>, IndexError> {
        let set = FileSet::new(files.to_vec());
        if set.is_empty() {
            return Ok(Vec::new());
        }
        let found = reader
            .numbered_file_passages(&set, self.instance_id)
            .map_err(|error| index_error(self.backend, IndexKind::Lexical, error))?;
        Ok(found
            .into_iter()
            .filter(|&(_, file, _)| set.contains(file))
            .filter_map(|(passage, file, ordinal)| {
                let (_, row) = self.evidence.row(passage.0)?;
                let mut counts = vec![0; self.with.len()];
                add_counts(&mut counts, row);
                // A passage with function words only has no count.
                let has_one = counts.iter().any(|&count| count > 0);
                has_one.then_some(WordPassage {
                    passage,
                    file,
                    ordinal,
                    counts,
                })
            })
            .collect())
    }
}

/// The best `limit` of the scores that belong to `files` (when given) and exist
/// in `passages`: by score, then by ID.
///
/// Without `files`, a passage that is gone from `passages` is not replaced.
pub(crate) fn best(
    conn: &Connection,
    mut scores: Vec<(i64, f64)>,
    files: Option<&FileSet>,
    limit: usize,
) -> Result<Vec<(i64, f64)>> {
    if limit == 0 || files.is_some_and(FileSet::is_empty) {
        return Ok(Vec::new());
    }
    // A few files have few passages: read them once and drop the rest.
    if let Some(few) = files.filter(|set| set.len() <= MAX_INLINE_FILE_BINDS) {
        let allowed = ids_of(conn, few)?;
        scores.retain(|(id, _)| allowed.binary_search(id).is_ok());
    }
    let mut file_of = conn
        .prepare_cached("SELECT file_id FROM passages WHERE id = ?1")
        .map_err(sqlite_to_store_error)?;
    let mut found = Vec::with_capacity(limit.min(scores.len()));
    let mut rest = scores.as_mut_slice();
    let mut take = limit;
    // Put only the next best ones in order. A filter may need more of them, so
    // each turn takes twice as many.
    while !rest.is_empty() && found.len() < limit {
        let next = take.min(rest.len());
        if next < rest.len() {
            rest.select_nth_unstable_by(next - 1, best_first);
        }
        let (head, tail) = rest.split_at_mut(next);
        head.sort_unstable_by(best_first);
        for &(id, score) in head.iter() {
            let file: Option<i64> = file_of
                .query_row([id], |row| row.get(0))
                .optional()
                .map_err(sqlite_to_store_error)?;
            if file.is_some_and(|file| files.is_none_or(|set| set.contains(FileId(file)))) {
                found.push((id, score));
                if found.len() == limit {
                    break;
                }
            }
        }
        if files.is_none() {
            break;
        }
        rest = tail;
        take = take.saturating_mul(2);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::SharedConnection;
    use proptest::prelude::*;
    use rusqlite::params;
    use seeky_core::{ChunkContext, ResolvedFilter};
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::c_uint;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    const TABLE: &str = "lexical_fts_1";

    /// The lexical table of an instance, and what `best` needs of `passages`.
    fn database() -> Connection {
        let conn = Connection::open_in_memory().expect("database");
        conn.execute_batch(
            "CREATE TABLE passages(
               id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
               chunking_id INTEGER NOT NULL DEFAULT 1, UNIQUE (file_id, chunking_id, id)
             );
             CREATE TABLE generations(id INTEGER PRIMARY KEY, chunking_id INTEGER);
             CREATE TABLE generation_components(generation_id INTEGER, instance_id INTEGER);
             INSERT INTO generations VALUES (1, 1), (2, 2);
             INSERT INTO generation_components VALUES (1, 1), (2, 2);
             CREATE VIRTUAL TABLE lexical_fts_1 USING fts5(
               text, content='', contentless_delete=1,
               tokenize='unicode61 remove_diacritics 2'
             );",
        )
        .expect("schema");
        register(&conn).expect("function");
        conn
    }

    fn add(conn: &Connection, id: i64, file: i64, text: &str) {
        conn.prepare_cached("INSERT INTO passages(id, file_id) VALUES (?1, ?2)")
            .and_then(|mut statement| statement.execute(params![id, file]))
            .expect("passage");
        conn.prepare_cached("INSERT INTO lexical_fts_1(rowid, text) VALUES (?1, ?2)")
            .and_then(|mut statement| statement.execute(params![id, text]))
            .expect("text");
    }

    fn remove(conn: &Connection, id: i64) {
        conn.execute("DELETE FROM passages WHERE id = ?1", [id])
            .expect("passage");
        conn.execute("DELETE FROM lexical_fts_1 WHERE rowid = ?1", [id])
            .expect("text");
    }

    fn evidence(conn: &Connection, expression: &str, concept_of: &[u8]) -> Result<Evidence> {
        read(
            conn,
            TABLE,
            &Phrases {
                expression,
                concept_of,
            },
        )
    }

    fn counts(evidence: &Evidence) -> Vec<(i64, Vec<(u8, u16)>)> {
        let mut start = 0;
        evidence
            .rows
            .iter()
            .map(|passage| {
                let end = passage.end as usize;
                let counts = evidence.counts[start..end]
                    .iter()
                    .map(|count| (count.concept, count.times))
                    .collect();
                start = end;
                (passage.id, counts)
            })
            .collect()
    }

    fn matching(conn: &Connection, expression: &str) -> rusqlite::Result<Vec<i64>> {
        let mut statement = conn.prepare(
            "SELECT rowid FROM lexical_fts_1 WHERE lexical_fts_1 MATCH ?1 ORDER BY rowid",
        )?;
        statement
            .query_map([expression], |row| row.get(0))?
            .collect()
    }

    /// FTS5's own `bm25()`, the path that this module takes the place of.
    fn fts5(conn: &Connection, expression: &str, limit: usize) -> Vec<(i64, f64)> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        conn.prepare(
            "SELECT p.id, bm25(lexical_fts_1) AS score
             FROM lexical_fts_1 JOIN passages p ON p.id = lexical_fts_1.rowid
             WHERE lexical_fts_1 MATCH ?1 ORDER BY score, p.id LIMIT ?2",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![expression, limit], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect()
        })
        .expect("bm25")
    }

    /// Deterministic xorshift numbers from a fixed seed.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, end: usize) -> usize {
            (self.next() % end as u64) as usize
        }

        /// Small numbers are far more likely, as the ranks of words in a text.
        fn skewed(&mut self, end: usize) -> usize {
            let unit = (self.next() >> 11) as f64 / (1_u64 << 53) as f64;
            ((end as f64).powf(unit) as usize).saturating_sub(1)
        }
    }

    /// A written word and the tokens that the tokenizer makes of it.
    const WORDS: &[(&str, &[&str])] = &[
        ("de", &["de"]),
        ("contrato", &["contrato"]),
        ("Contratos", &["contratos"]),
        ("contrário", &["contrario"]),
        ("controle", &["controle"]),
        ("animal", &["animal"]),
        ("animais", &["animais"]),
        ("reunião", &["reuniao"]),
        ("anual", &["anual"]),
        ("projeto", &["projeto"]),
        ("projetos", &["projetos"]),
        ("XT-6578", &["xt", "6578"]),
        ("xt6578", &["xt6578"]),
        ("xt", &["xt"]),
        ("zebra,", &["zebra"]),
    ];

    /// The live passages and their tokens.
    type Corpus = BTreeMap<i64, Vec<&'static str>>;

    fn synthetic(conn: &Connection, passages: i64) -> Corpus {
        let mut random = Random(0x5EEC_4A11);
        let mut corpus = Corpus::new();
        for id in 1..=passages {
            let mut text = String::new();
            let mut tokens = Vec::new();
            for _ in 0..1 + random.below(30) {
                let (written, parts) = WORDS[random.skewed(WORDS.len() + 1)];
                text.push_str(written);
                text.push(' ');
                tokens.extend_from_slice(parts);
            }
            add(conn, id, id / 4, &text);
            corpus.insert(id, tokens);
        }
        corpus
    }

    fn assert_scores(got: &[(i64, f64)], expected: &[(i64, f64)], case: &str) {
        let ids = |scores: &[(i64, f64)]| scores.iter().map(|hit| hit.0).collect::<Vec<_>>();
        assert_eq!(ids(got), ids(expected), "{case}");
        for (got, expected) in got.iter().zip(expected) {
            assert!(
                (got.1 - expected.1).abs() <= 1e-9,
                "{case}: {got:?} is not {expected:?}"
            );
        }
    }

    fn assert_equals_fts5(conn: &Connection, expression: &str, phrases: u8) {
        let concept_of: Vec<u8> = (0..phrases).collect();
        let found = evidence(conn, expression, &concept_of).expect(expression);
        let got = best(
            conn,
            found.scores(Bm25Parameters::FTS5_DEFAULT, || false),
            None,
            usize::MAX,
        )
        .expect("best");
        // FTS5 gives negative numbers, smaller is better.
        let expected: Vec<(i64, f64)> = fts5(conn, expression, 100_000)
            .into_iter()
            .map(|(id, score)| (id, -score))
            .collect();
        assert_scores(&got, &expected, expression);
    }

    /// A phrase of the reference: its tokens, and whether the last one is only a
    /// start of a word.
    type Phrase = (&'static [&'static str], bool, u8);

    const FORMS: &[Phrase] = &[
        (&["contrato"], false, 0),
        (&["contr"], true, 0),
        (&["contratos"], false, 0),
        (&["animal"], false, 1),
        (&["animais"], false, 1),
        (&["xt", "6578"], false, 2),
        (&["xt6578"], false, 2),
        (&["xt"], false, 2),
        (&["de"], false, 3),
        (&["de", "proj"], true, 4),
        (&["nothing"], false, 5),
    ];

    /// The places of a concept in the tokens of one text.
    fn places(tokens: &[&str], concept: u8) -> usize {
        let mut places = BTreeSet::new();
        for &(phrase, start_of_word, of) in FORMS {
            if of != concept {
                continue;
            }
            for (place, window) in tokens.windows(phrase.len()).enumerate() {
                let (last, whole) = window.split_last().expect("a word");
                let (end, words) = phrase.split_last().expect("a word");
                if whole == words && (last == end || (start_of_word && last.starts_with(end))) {
                    places.insert(place);
                }
            }
        }
        places.len()
    }

    /// The score of every passage, counted over the tokens of the texts.
    fn reference(corpus: &Corpus) -> (Vec<(i64, f64)>, [u64; 6]) {
        let rows: Vec<(i64, f64, [f64; 6])> = corpus
            .iter()
            .map(|(id, tokens)| {
                let times = [0, 1, 2, 3, 4, 5].map(|concept| places(tokens, concept) as f64);
                (*id, tokens.len() as f64, times)
            })
            .collect();
        let passages = rows.len() as f64;
        let average = rows.iter().map(|row| row.1).sum::<f64>() / passages;
        let with =
            [0, 1, 2, 3, 4, 5].map(|at| rows.iter().filter(|row| row.2[at] > 0.0).count() as u64);
        let mut scores = Vec::new();
        for (id, length, times) in rows {
            let mut score = 0.0;
            for (concept, &times) in times.iter().enumerate() {
                if times == 0.0 {
                    continue;
                }
                let n = with[concept] as f64;
                let idf = ((passages - n + 0.5) / (n + 0.5)).ln();
                score += if idf <= 0.0 { 1e-6 } else { idf }
                    * ((times * 2.2) / (times + 1.2 * (0.25 + 0.75 * length / average)));
            }
            if times.iter().any(|&times| times > 0.0) {
                scores.push((id, score));
            }
        }
        (scores, with)
    }

    /// The expression of all [`FORMS`], and the concept of each phrase.
    fn all_forms() -> (String, Vec<u8>) {
        let expression = FORMS
            .iter()
            .map(|(words, start_of_word, _)| {
                let star = if *start_of_word { " *" } else { "" };
                format!("\"{}\"{star}", words.join(" "))
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        (expression, FORMS.iter().map(|form| form.2).collect())
    }

    fn assert_equals_reference(conn: &Connection, corpus: &Corpus) {
        let (expression, concept_of) = all_forms();
        let found = evidence(conn, &expression, &concept_of).expect("evidence");
        let (expected, with) = reference(corpus);
        assert!(!expected.is_empty(), "the corpus has these words");
        let got = found.scores(Bm25Parameters::FTS5_DEFAULT, || false);
        assert_scores(&got, &expected, "forms of one concept");
        for (concept, with) in (0..).zip(with) {
            assert_eq!(found.passages_with(concept), with, "concept {concept}");
        }
    }

    // SPEC-0006-R73
    #[test]
    fn fts_evidence_equals_the_reference() {
        let conn = database();
        let mut corpus = synthetic(&conn, 400);
        let each_phrase_its_own_concept: [(&str, u8); 7] = [
            (r#""contrato""#, 1),
            (r#""contrato" OR "animal" OR "Reunião""#, 3),
            (r#""contr" *"#, 1),
            (r#""contr" * OR "proj" * OR "de""#, 3),
            (r#""xt 6578""#, 1),
            (r#""xt 6578" OR "reuniao anual" OR "de contr" *"#, 3),
            (r#""de" OR "zebra" OR "nothing" OR "animais""#, 4),
        ];
        for round in 0..2 {
            for (expression, phrases) in each_phrase_its_own_concept {
                assert_equals_fts5(&conn, expression, phrases);
            }
            assert_equals_reference(&conn, &corpus);
            if round == 0 {
                for id in (1..=400).step_by(3) {
                    remove(&conn, id);
                    corpus.remove(&id);
                }
            }
        }
    }

    // SPEC-0006-R73, SPEC-0010-R78
    #[test]
    fn one_offset_counts_once_per_concept() {
        let conn = database();
        add(&conn, 1, 1, "contrato assinado");
        add(&conn, 2, 1, "contrato e contrato");
        add(&conn, 3, 1, "controle e contrato");
        add(&conn, 4, 1, "outra coisa");
        let expression = r#""contr" * OR "contrato""#;

        let one = evidence(&conn, expression, &[0, 0]).expect("one concept");
        assert_eq!(
            counts(&one),
            [
                (1, vec![(0, 1)]),
                (2, vec![(0, 2)]),
                // "controle" is a place of the first phrase only.
                (3, vec![(0, 2)]),
            ]
        );
        assert_eq!(one.passages_with(0), 3);

        let two = evidence(&conn, expression, &[1, 0]).expect("two concepts");
        assert_eq!(
            counts(&two),
            [
                (1, vec![(0, 1), (1, 1)]),
                (2, vec![(0, 2), (1, 2)]),
                (3, vec![(0, 1), (1, 2)]),
            ]
        );
    }

    fn error_of(conn: &Connection, call: &str, argument: &dyn rusqlite::ToSql) -> c_int {
        let sql = format!("SELECT {call} FROM {TABLE} WHERE {TABLE} MATCH 'alfa' AND ?1 IS ?1");
        match conn.query_row(&sql, [argument], |_| Ok(())) {
            Err(rusqlite::Error::SqliteFailure(failure, _)) => failure.extended_code,
            other => panic!("{call}: {other:?}"),
        }
    }

    // SPEC-0006-R73
    #[test]
    fn the_function_refuses_a_call_without_its_state() {
        let conn = database();
        add(&conn, 1, 1, "alfa beta");
        let mut other = 0_u64;
        let other_pointer = ToSqlOutput::Pointer((
            (&raw mut other).cast_const().cast::<c_void>(),
            c"another_state",
            None,
        ));
        let calls: [(&str, &dyn rusqlite::ToSql); 5] = [
            ("seeky_evidence(lexical_fts_1)", &1),
            ("seeky_evidence(lexical_fts_1, ?1, ?1)", &1),
            ("seeky_evidence(lexical_fts_1, ?1)", &1),
            ("seeky_evidence(lexical_fts_1, ?1)", &rusqlite::types::Null),
            ("seeky_evidence(lexical_fts_1, ?1)", &other_pointer),
        ];
        for (call, argument) in calls {
            assert_eq!(
                error_of(&conn, call, argument),
                ffi::SQLITE_MISUSE,
                "{call}"
            );
        }
        assert_eq!(other, 0);

        // A state that does not fit the expression is refused too.
        for concept_of in [&[][..], &[0, 1], &[64], &[255]] {
            assert!(
                matches!(
                    evidence(&conn, "alfa", concept_of),
                    Err(StoreError::Sqlite(ffi::SQLITE_RANGE))
                ),
                "{concept_of:?}"
            );
        }
        assert!(matches!(
            evidence(&conn, "\"alfa", &[0]),
            Err(StoreError::Sqlite(_))
        ));
        let found = evidence(&conn, "alfa", &[63]).expect("the last concept");
        assert_eq!(counts(&found), [(1, vec![(63, 1)])]);
    }

    #[test]
    fn registering_twice_is_harmless() {
        let conn = database();
        add(&conn, 1, 1, "alfa beta alfa");
        register(&conn).expect("a second time");
        let found = evidence(&conn, "alfa", &[0]).expect("evidence");
        assert_eq!(counts(&found), [(1, vec![(0, 2)])]);
    }

    #[test]
    fn parameters_change_the_score() {
        let conn = database();
        add(&conn, 1, 1, "alfa");
        add(&conn, 2, 1, "alfa alfa alfa beta gama delta zeta eta");
        for id in 3..=7 {
            add(&conn, id, 1, "nada");
        }
        let found = evidence(&conn, "alfa", &[0]).expect("evidence");
        // 7 passages, 2 with the word, 14 tokens in all.
        let idf = (5.5_f64 / 2.5).ln();
        let scores = |k1, b| found.scores(Bm25Parameters { k1, b }, || false);

        assert_scores(&scores(0.0, 0.75), &[(1, idf), (2, idf)], "k1 0");
        assert_scores(&scores(1.2, 0.0), &[(1, idf), (2, idf * 6.6 / 4.2)], "b 0");
        assert_scores(
            &scores(1.2, 0.75),
            &[
                (1, idf * 2.2 / (1.0 + 1.2 * 0.625)),
                (2, idf * 6.6 / (3.0 + 1.2 * 3.25)),
            ],
            "defaults",
        );
    }

    // SPEC-0006-R45, R73: FTS5 cuts the text and the query, so case, accents,
    // and the Unicode form make no difference to a score.
    #[test]
    fn custom_bm25_matches_uppercase_diacritics_and_nfd_text() {
        let conn = database();
        add(&conn, 1, 1, "Relatório anual");
        add(&conn, 2, 1, "RELATÓRIO ANUAL");
        add(&conn, 3, 1, "Relato\u{301}rio anual");
        add(&conn, 4, 1, "nada aqui");
        let scores = |form: &str| {
            let found = evidence(&conn, &format!("\"{form}\""), &[0]).expect("evidence");
            found.scores(Bm25Parameters::FTS5_DEFAULT, || false)
        };
        let expected = scores("relatorio");
        assert_eq!(expected.len(), 3);
        assert!(expected.iter().all(|(_, score)| *score == expected[0].1));
        for form in ["RELATÓRIO", "Relato\u{301}rio"] {
            assert_scores(&scores(form), &expected, form);
        }
    }

    // SPEC-0006-R73
    #[test]
    fn best_keeps_the_filter_and_the_order() {
        let conn = database();
        let mut random = Random(0xB0B);
        let mut file_of = BTreeMap::new();
        let mut scores = Vec::new();
        for id in 1..=3_000_i64 {
            let file = id % 700;
            add(&conn, id, file, "");
            file_of.insert(id, file);
            // The best passages are in files that the large set leaves out,
            // and many scores are equal.
            let score = if file % 7 == 0 { 100 + id % 5 } else { id % 13 };
            scores.push((id, score as f64));
        }
        // Passages that are gone from `passages`, with the best scores of all.
        scores.extend((5_000..5_004).map(|id| (id, 1_000.0)));
        for at in (1..scores.len()).rev() {
            scores.swap(at, random.below(at + 1));
        }

        let small = FileSet::new(vec![FileId(3), FileId(7), FileId(400)]);
        let large = FileSet::new((0..700).filter(|id| id % 7 != 0).map(FileId).collect());
        assert!(large.len() > MAX_INLINE_FILE_BINDS);
        let empty = FileSet::default();
        let sets = [None, Some(&small), Some(&large), Some(&empty)];
        for files in sets {
            for limit in [0, 1, 10, 200, 10_000] {
                let mut expected = scores.clone();
                expected.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                if files.is_none() {
                    expected.truncate(limit);
                }
                expected.retain(|(id, _)| {
                    file_of
                        .get(id)
                        .is_some_and(|file| files.is_none_or(|set| set.contains(FileId(*file))))
                });
                expected.truncate(limit);
                let got = best(&conn, scores.clone(), files, limit).expect("best");
                assert_eq!(got, expected, "{:?} {limit}", files.map(FileSet::len));
            }
        }
    }

    /// A valid MATCH expression and the number of its phrases.
    fn valid_expression() -> impl Strategy<Value = (String, usize)> {
        let word = prop::sample::select(vec![
            "alfa",
            "beta",
            "gama",
            "de",
            "xt 6578",
            "alfa beta",
            "reunião",
            "zzz",
        ]);
        let phrase = (word, any::<bool>()).prop_map(|(word, star)| {
            let star = if star { " *" } else { "" };
            format!("\"{word}\"{star}")
        });
        let near =
            (prop::collection::vec(phrase.clone(), 1..4), 0..6).prop_map(|(phrases, distance)| {
                let count = phrases.len();
                (format!("NEAR({}, {distance})", phrases.join(" ")), count)
            });
        let leaf = prop_oneof![
            4 => phrase.clone().prop_map(|phrase| (phrase, 1)),
            1 => phrase.clone().prop_map(|phrase| (format!("^ {phrase}"), 1)),
            1 => (phrase.clone(), phrase)
                .prop_map(|(left, right)| (format!("{left} + {right}"), 1)),
            1 => near,
        ];
        leaf.prop_recursive(3, 12, 2, |inner| {
            let column = prop::sample::select(vec!["text", "{text}", "- text", "- {text}"]);
            let operator = prop::sample::select(vec!["AND", "OR", "NOT"]);
            prop_oneof![
                3 => (inner.clone(), operator, inner.clone()).prop_map(|(left, operator, right)| {
                    (
                        format!("({}) {operator} ({})", left.0, right.0),
                        left.1 + right.1,
                    )
                }),
                1 => (column, inner).prop_map(|(column, inner)| {
                    (format!("{column} : ({})", inner.0), inner.1)
                }),
            ]
        })
    }

    /// Any text, pieces of the query syntax in any order, or a valid expression.
    fn any_expression() -> impl Strategy<Value = (String, Option<usize>)> {
        let syntax =
            "(alfa|beta|\"|\\*|\\(|\\)| |AND |OR |NOT |NEAR|:|text|,|\\^|\\+|-|\\{|\\}|5|é){0,24}";
        prop_oneof![
            1 => any::<String>().prop_map(|text| (text, None)),
            2 => syntax.prop_map(|text| (text, None)),
            3 => valid_expression().prop_map(|(text, phrases)| (text, Some(phrases))),
        ]
    }

    proptest! {
        // SPEC-0006-R73
        #[test]
        fn the_evidence_function_survives_any_match_expression(
            (expression, phrases) in any_expression(),
            concepts in prop::collection::vec(0_u8..64, 64),
            wrong in prop::collection::vec(any::<u8>(), 0..8),
        ) {
            let conn = database();
            add(&conn, 1, 1, "alfa beta gama alfa beta");
            add(&conn, 2, 1, "de reunião de xt-6578");
            add(&conn, 3, 2, "beta de alfa");
            add(&conn, 4, 2, "");
            let right = &concepts[..phrases.unwrap_or(1).min(concepts.len())];

            for concept_of in [right, &wrong] {
                match evidence(&conn, &expression, concept_of) {
                    Ok(found) => {
                        let counts = counts(&found);
                        let ids: Vec<i64> = counts.iter().map(|row| row.0).collect();
                        prop_assert_eq!(&ids, &matching(&conn, &expression).expect("it ran"));
                        for (concept, times) in counts.iter().flat_map(|row| &row.1) {
                            prop_assert!(concept_of.contains(concept) && *times >= 1);
                        }
                        for (_, score) in found.scores(Bm25Parameters::FTS5_DEFAULT, || false) {
                            prop_assert!(score.is_finite() && score >= 0.0);
                        }
                        if let Some(phrases) = phrases {
                            prop_assert!(ids.is_empty() || concept_of.len() == phrases);
                        }
                    }
                    Err(StoreError::Sqlite(code)) => {
                        // A valid expression with its own concepts must run.
                        let in_range = concept_of.iter().all(|&concept| concept < 64);
                        prop_assert!(
                            !in_range || phrases.is_none_or(|phrases| concept_of.len() != phrases),
                            "code {code}"
                        );
                    }
                    Err(other) => return Err(TestCaseError::fail(format!("{other:?}"))),
                }
            }
        }
    }

    /// A read of the store that is still open.
    struct Reader(SharedConnection);

    impl Hydration for Reader {
        fn file_passages(
            &self,
            files: &FileSet,
            instance: i64,
        ) -> std::result::Result<Vec<(PassageId, FileId)>, StoreError> {
            self.0.with(|conn| file_passages(conn, files, instance))
        }

        fn hydrate(&self, _: &[PassageId]) -> std::result::Result<Vec<ChunkContext>, StoreError> {
            Ok(Vec::new())
        }

        fn hydrate_files(
            &self,
            _: &[FileId],
        ) -> std::result::Result<Vec<ChunkContext>, StoreError> {
            Ok(Vec::new())
        }

        fn matching_files(&self, _: &ResolvedFilter) -> std::result::Result<FileSet, StoreError> {
            Ok(FileSet::default())
        }
    }

    /// A passage that the instance does not index: another chunking has it.
    fn other_chunking(conn: &Connection, id: i64, file: i64) {
        conn.execute(
            "INSERT INTO passages(id, file_id, chunking_id) VALUES (?1, ?2, 2)",
            params![id, file],
        )
        .expect("passage");
    }

    /// The evidence of a search of the instance 1 for `concepts` words.
    fn searched(
        shared: &SharedConnection,
        expression: &str,
        concept_of: &[u8],
        concepts: usize,
    ) -> SearchEvidence {
        let found = shared
            .with(|conn| evidence(conn, expression, concept_of))
            .expect("evidence");
        SearchEvidence::new("fts5", 1, found, concept_of, concepts, false)
    }

    fn passage_ids(ids: &[i64]) -> Vec<PassageId> {
        ids.iter().copied().map(PassageId).collect()
    }

    fn file_ids(ids: &[i64]) -> Vec<FileId> {
        ids.iter().copied().map(FileId).collect()
    }

    // SPEC-0006-R76
    #[test]
    fn evidence_of_the_whole_file_counts_every_passage() {
        let conn = database();
        // The words of file 1 lie in long passages, behind all of file 2.
        let long = " nada".repeat(80);
        add(&conn, 1, 1, "nada");
        add(&conn, 2, 1, &format!("beta{long}"));
        add(&conn, 3, 1, &format!("alfa alfa{long}"));
        for id in 4..=253 {
            add(&conn, id, 2, "alfa beta");
        }
        // File 3 has no passage; file 4 has one of another chunking only.
        other_chunking(&conn, 1000, 1);
        other_chunking(&conn, 1001, 4);
        let shared = SharedConnection::new(conn);
        let expression = r#""alfa" OR "beta""#;
        let found = searched(&shared, expression, &[0, 1], 3);

        let best: Vec<i64> = shared
            .with(|conn| {
                let scores = found
                    .evidence
                    .scores(Bm25Parameters::FTS5_DEFAULT, || false);
                best(conn, scores, None, 200)
            })
            .expect("best")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(!best.contains(&2) && !best.contains(&3));

        let counts = found
            .counts(
                &passage_ids(&[3, 4, 1, 9999]),
                &file_ids(&[9, 3, 1, 4, 2, 1]),
                &Reader(shared.clone()),
            )
            .expect("counts");
        assert_eq!(counts.passages, 253);
        assert!((counts.average_tokens - 664.0 / 253.0).abs() < 1e-12);
        // The third word was not asked for.
        assert_eq!(counts.with, [Some(251), Some(251), None]);
        assert_eq!(counts.tokens, [Some(82), Some(2), None, None]);
        assert_eq!(counts.in_passages, [2, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(counts.file_passages, [0, 0, 3, 0, 250, 3]);
        #[rustfmt::skip]
        assert_eq!(
            counts.in_files,
            [0, 0, 0,  0, 0, 0,  2, 1, 0,  0, 0, 0,  250, 250, 0,  2, 1, 0]
        );

        // More files than SQLite is given by name.
        let many: Vec<i64> = (1..=600).collect();
        let counts = found
            .counts(&[], &file_ids(&many), &Reader(shared.clone()))
            .expect("counts");
        assert_eq!(counts.file_passages[..5], [3, 250, 0, 0, 0]);
        assert_eq!(counts.file_passages.iter().sum::<u32>(), 253);
        assert_eq!(counts.in_files[..6], [2, 1, 0, 250, 250, 0]);
    }

    // SPEC-0006-R76: the files of all candidates take one statement, and the
    // words are not searched again.
    #[test]
    #[allow(unsafe_code)]
    fn the_evidence_of_the_candidates_needs_no_second_search() {
        unsafe extern "C" fn count(
            _: c_uint,
            statements: *mut c_void,
            _: *mut c_void,
            _: *mut c_void,
        ) -> c_int {
            // SAFETY: the context is the counter given to `sqlite3_trace_v2`,
            // which lives until the trace is off.
            if let Some(statements) = unsafe { statements.cast::<AtomicUsize>().as_ref() } {
                statements.fetch_add(1, Ordering::Relaxed);
            }
            0
        }
        let conn = database();
        for id in 1..=30 {
            add(&conn, id, id / 3, "alfa beta");
        }
        let shared = SharedConnection::new(conn);
        let found = searched(&shared, r#""alfa""#, &[0], 1);
        let statements = AtomicUsize::new(0);
        let trace = |mask| {
            shared
                .with(|conn| {
                    let context = (&raw const statements).cast_mut().cast::<c_void>();
                    // SAFETY: the handle is that of the open connection, and
                    // `statements` outlives the trace, which is turned off below.
                    let code =
                        unsafe { ffi::sqlite3_trace_v2(conn.handle(), mask, Some(count), context) };
                    assert_eq!(code, ffi::SQLITE_OK);
                    Ok(())
                })
                .expect("trace");
        };

        trace(ffi::SQLITE_TRACE_STMT as c_uint);
        let ids: Vec<i64> = (1..=30).collect();
        let counts = found
            .counts(
                &passage_ids(&ids),
                &file_ids(&[0, 1, 2, 3, 4, 5]),
                &Reader(shared.clone()),
            )
            .expect("counts");
        trace(0);

        assert_eq!(counts.file_passages, [2, 3, 3, 3, 3, 3]);
        assert_eq!(statements.load(Ordering::Relaxed), 1);
    }

    // SPEC-0006-R76
    #[test]
    fn a_search_that_matched_nothing_still_has_the_totals() {
        let conn = database();
        let empty = evidence(&conn, r#""alfa""#, &[0]).expect("evidence");
        assert_eq!((empty.instance_passages, empty.average_length), (0, 0.0));

        add(&conn, 1, 1, "alfa");
        add(&conn, 2, 1, &"beta ".repeat(300));
        add(&conn, 3, 1, "gama delta");
        let matched = evidence(&conn, r#""alfa""#, &[0]).expect("evidence");
        let none = evidence(&conn, r#""zulu""#, &[0]).expect("evidence");
        assert!(none.rows.is_empty());
        assert_eq!(none.instance_passages, matched.instance_passages);
        assert_eq!(none.average_length, matched.average_length);

        conn.execute(
            "UPDATE lexical_fts_1_data SET block = x'ff' WHERE id = 1",
            [],
        )
        .expect("damage");
        assert!(matches!(
            unmatched(&conn, TABLE),
            Err(StoreError::Corrupt { .. })
        ));
    }

    /// The tokens of each passage, as FTS5 cut them.
    fn tokens_of(conn: &Connection) -> BTreeMap<i64, Vec<String>> {
        conn.execute_batch(
            "CREATE VIRTUAL TABLE temp.vocabulary
             USING fts5vocab(main, lexical_fts_1, instance)",
        )
        .expect("vocabulary");
        let mut statement = conn
            .prepare("SELECT doc, term FROM temp.vocabulary ORDER BY doc, \"offset\"")
            .expect("tokens");
        let mut tokens: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("tokens");
        for row in rows {
            let (passage, term) = row.expect("token");
            tokens.entry(passage).or_default().push(term);
        }
        tokens
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        // SPEC-0006-R76
        #[test]
        fn the_counts_equal_a_count_over_the_tokens(
            texts in prop::collection::vec(
                (0_i64..5, prop::collection::vec(0..WORDS.len(), 1..12)),
                0..25,
            ),
        ) {
            let conn = database();
            for (id, (file, words)) in (1..).zip(&texts) {
                let text: Vec<&str> = words.iter().map(|&word| WORDS[word].0).collect();
                add(&conn, id, *file, &text.join(" "));
            }
            let tokens = tokens_of(&conn);
            let shared = SharedConnection::new(conn);
            let (expression, concept_of) = all_forms();
            // The concepts 0 to 5 are asked for, and a seventh is not.
            let found = searched(&shared, &expression, &concept_of, 7);
            let ids: Vec<i64> = (0..=texts.len() as i64).collect();
            let files: Vec<i64> = (0..6).collect();
            let counts = found
                .counts(&passage_ids(&ids), &file_ids(&files), &Reader(shared.clone()))
                .expect("counts");

            let of_passage = |id: i64| {
                let words: Vec<&str> = tokens.get(&id).into_iter().flatten().map(String::as_str).collect();
                [0, 1, 2, 3, 4, 5, 6].map(|concept| places(&words, concept) as u32)
            };
            let all: Vec<[u32; 7]> = (1..=texts.len() as i64).map(of_passage).collect();
            prop_assert_eq!(counts.passages, texts.len() as u64);
            let length: usize = tokens.values().map(Vec::len).sum();
            let average = length as f64 / (texts.len() as f64).max(1.0);
            prop_assert!((counts.average_tokens - average).abs() < 1e-12);
            let with = [0, 1, 2, 3, 4, 5].map(|at| Some(all.iter().filter(|row| row[at] > 0).count() as u64));
            prop_assert_eq!(&counts.with[..6], &with[..]);
            prop_assert_eq!(counts.with[6], None);
            for (number, &id) in ids.iter().enumerate() {
                let matched = of_passage(id).iter().any(|&places| places > 0);
                let length = matched.then(|| tokens[&id].len() as u32);
                prop_assert_eq!(counts.tokens[number], length);
                prop_assert_eq!(&counts.in_passages[number * 7..][..7], &of_passage(id)[..]);
            }
            for (number, &file) in files.iter().enumerate() {
                let mut size = 0;
                let mut sums = [0; 7];
                for (row, (of, _)) in all.iter().zip(&texts) {
                    if *of == file {
                        size += 1;
                        sums.iter_mut().zip(row).for_each(|(sum, places)| *sum += places);
                    }
                }
                prop_assert_eq!(counts.file_passages[number], size);
                prop_assert_eq!(&counts.in_files[number * 7..][..7], &sums[..]);
            }
        }
    }

    /// Run with:
    /// `cargo test --release -p seeky-store --lib evidence_counts_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn evidence_counts_microbenchmark() {
        const PASSAGES: i64 = 50_000;
        const VOCABULARY: usize = 5_000;
        let conn = database();
        let mut random = Random(0x000F_1E1D);
        conn.execute_batch("BEGIN").expect("begin");
        for id in 1..=PASSAGES {
            let mut text = String::new();
            for _ in 0..40 + random.below(160) {
                text.push_str(&format!("w{} ", random.skewed(VOCABULARY + 1)));
            }
            // One file of 5,000 passages, the others of about 18.
            let file = if id <= 5_000 { 0 } else { 1 + id % 2_500 };
            add(&conn, id, file, &text);
        }
        conn.execute_batch("COMMIT").expect("commit");
        let shared = SharedConnection::new(conn);
        let reader = Reader(shared.clone());

        let mut samples = Vec::with_capacity(100);
        let mut rows = 0;
        for round in 0..101 {
            let words: Vec<String> = (0..4)
                .map(|_| format!("\"w{}\"", random.skewed(VOCABULARY + 1)))
                .collect();
            let found = searched(&shared, &words.join(" OR "), &[0, 1, 2, 3], 4);
            let passages: Vec<i64> = (0..440)
                .map(|_| 1 + random.below(PASSAGES as usize) as i64)
                .collect();
            let mut files: Vec<i64> = (0..239).map(|_| 1 + random.below(2_500) as i64).collect();
            files.push(0);
            let (passages, files) = (passage_ids(&passages), file_ids(&files));
            let started = Instant::now();
            std::hint::black_box(found.counts(&passages, &files, &reader).expect("counts"));
            // The first one warms the page cache.
            if round > 0 {
                samples.push(started.elapsed().as_secs_f64() * 1e3);
                rows += found.evidence.rows.len();
            }
        }
        samples.sort_unstable_by(f64::total_cmp);
        println!(
            "evidence_counts_microbenchmark: 440 passages, 240 files, {} rows kept: p50 {:.2} ms, p95 {:.2} ms; {} bytes a row, {} a count",
            rows / samples.len(),
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100],
            size_of::<Passage>(),
            size_of::<Count>()
        );
    }

    /// Time of this module against FTS5's `bm25()` with the same expression.
    ///
    /// Run with:
    /// `cargo test --release -p seeky-store --lib evidence_microbenchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn evidence_microbenchmark() {
        const PASSAGES: i64 = 50_000;
        const VOCABULARY: usize = 5_000;
        let conn = database();
        let mut random = Random(0x000F_1E1D);
        conn.execute_batch("BEGIN").expect("begin");
        for id in 1..=PASSAGES {
            let mut text = String::new();
            for _ in 0..40 + random.below(160) {
                let form = if random.below(2) == 0 { "" } else { "s" };
                text.push_str(&format!("w{}{form} ", random.skewed(VOCABULARY + 1)));
            }
            add(&conn, id, id / 5, &text);
        }
        conn.execute_batch("COMMIT").expect("commit");

        let queries: Vec<(String, Vec<u8>)> = (0..200)
            .map(|_| {
                let mut phrases = Vec::new();
                let mut concept_of = Vec::new();
                for concept in 0..1 + random.below(6) as u8 {
                    let word = random.skewed(VOCABULARY + 1);
                    phrases.push(format!("\"w{word}\" OR \"w{word}s\""));
                    concept_of.extend([concept, concept]);
                }
                (phrases.join(" OR "), concept_of)
            })
            .collect();
        let new = |expression: &str, concept_of: &[u8]| {
            let found = evidence(&conn, expression, concept_of).expect("evidence");
            let scores = found.scores(Bm25Parameters::FTS5_DEFAULT, || false);
            best(&conn, scores, None, 200).expect("best")
        };
        let time = |run: &dyn Fn() -> Vec<(i64, f64)>| {
            let started = Instant::now();
            std::hint::black_box(run());
            started.elapsed().as_secs_f64() * 1e3
        };
        let mut evidence_ms = Vec::with_capacity(queries.len());
        let mut fts5_ms = Vec::with_capacity(queries.len());
        // The first round warms the page cache and is not counted.
        for round in 0..2 {
            for (expression, concept_of) in &queries {
                let ours = time(&|| new(expression, concept_of));
                let theirs = time(&|| fts5(&conn, expression, 200));
                if round == 1 {
                    evidence_ms.push(ours);
                    fts5_ms.push(theirs);
                }
            }
        }
        for (name, samples) in [
            ("read + scores + best", &mut evidence_ms),
            ("bm25()", &mut fts5_ms),
        ] {
            samples.sort_unstable_by(f64::total_cmp);
            println!(
                "evidence_microbenchmark: {name}: p50 {:.2} ms, p95 {:.2} ms",
                samples[samples.len() / 2],
                samples[samples.len() * 95 / 100]
            );
        }
    }
}
