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
use crate::index::{MAX_INLINE_FILE_BINDS, push_file_predicate};
use crate::{Result, StoreError};
use rusqlite::types::ToSqlOutput;
use rusqlite::{Connection, OptionalExtension, ffi, params};
use seeky_core::{Bm25Parameters, FileId, FileSet, MAX_CONCEPTS};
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
    evidence: Evidence,
}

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

    /// In how many passages of the instance the concept is. All matches are
    /// read, so this is exact, whatever filter the search carries.
    #[cfg(test)]
    pub(crate) fn passages_with(&self, concept: u8) -> u64 {
        self.with.get(usize::from(concept)).copied().unwrap_or(0)
    }

    /// BM25 of every passage that has one of the concepts of each mask of
    /// `needs` (all passages when there is no mask), larger is better.
    pub(crate) fn scores(&self, parameters: Bm25Parameters, needs: &[u64]) -> Vec<(i64, f64)> {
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
        for passage in &self.rows {
            let end = passage.end as usize;
            let counts = self.counts.get(start..end).unwrap_or_default();
            start = end;
            let length = f64::from(passage.length);
            let mut found = 0_u64;
            let mut score = 0.0;
            for count in counts {
                found |= 1 << count.concept;
                let times = f64::from(count.times);
                score += rarity[usize::from(count.concept)]
                    * ((times * (k1 + 1.0))
                        / (times + k1 * (1.0 - b + b * length / self.average_length)));
            }
            if needs.iter().all(|mask| found & mask != 0) {
                scores.push((passage.id, score));
            }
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
    // SAFETY: as above.
    let id = unsafe { row_id(fts) };
    state
        .evidence
        .push(id, length, &tally)
        .ok_or(ffi::SQLITE_TOOBIG)
}

/// Read every passage that the expression matches. The connection needs
/// [`register`] first.
pub(crate) fn read(conn: &Connection, table: &str, phrases: &Phrases<'_>) -> Result<Evidence> {
    let mut state = State {
        concept_of: phrases.concept_of,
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
        let mut statement = conn
            .prepare(&format!(
                "SELECT {function}({table}, ?2) FROM {table} WHERE {table} MATCH ?1"
            ))
            .map_err(sqlite_to_store_error)?;
        let mut rows = statement
            .query(params![phrases.expression, pointer])
            .map_err(sqlite_to_store_error)?;
        while rows.next().map_err(sqlite_to_store_error)?.is_some() {}
    }
    Ok(state.evidence)
}

/// By score, then by ID.
fn best_first(left: &(i64, f64), right: &(i64, f64)) -> Ordering {
    right
        .1
        .total_cmp(&left.1)
        .then_with(|| left.0.cmp(&right.0))
}

/// The IDs of the passages of `files`, ascending.
fn passages_of(conn: &Connection, files: &FileSet) -> Result<Vec<i64>> {
    let mut sql = String::from("SELECT id FROM passages WHERE 1");
    let mut values = Vec::new();
    if !push_file_predicate(Some(files), "file_id", &mut sql, &mut values) {
        return Ok(Vec::new());
    }
    sql.push_str(" ORDER BY id");
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(values), |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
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
        let allowed = passages_of(conn, few)?;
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
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::Instant;

    const TABLE: &str = "lexical_fts_1";

    /// The lexical table of an instance, and what `best` needs of `passages`.
    fn database() -> Connection {
        let conn = Connection::open_in_memory().expect("database");
        conn.execute_batch(
            "CREATE TABLE passages(
               id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL, UNIQUE (file_id, id)
             );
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
            found.scores(Bm25Parameters::FTS5_DEFAULT, &[]),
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

    /// The score of every passage, counted over the tokens of the texts.
    fn reference(corpus: &Corpus, needs: &[u64]) -> (Vec<(i64, f64)>, [u64; 6]) {
        let places = |tokens: &[&str], concept: u8| {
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
            places.len() as f64
        };
        let rows: Vec<(i64, f64, [f64; 6])> = corpus
            .iter()
            .map(|(id, tokens)| {
                let times = [0, 1, 2, 3, 4, 5].map(|concept| places(tokens, concept));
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
            let mut found = 0_u64;
            for (concept, &times) in times.iter().enumerate() {
                if times == 0.0 {
                    continue;
                }
                found |= 1 << concept;
                let n = with[concept] as f64;
                let idf = ((passages - n + 0.5) / (n + 0.5)).ln();
                score += if idf <= 0.0 { 1e-6 } else { idf }
                    * ((times * 2.2) / (times + 1.2 * (0.25 + 0.75 * length / average)));
            }
            if found != 0 && needs.iter().all(|mask| found & mask != 0) {
                scores.push((id, score));
            }
        }
        (scores, with)
    }

    fn assert_equals_reference(conn: &Connection, corpus: &Corpus) {
        let expression = FORMS
            .iter()
            .map(|(words, start_of_word, _)| {
                let star = if *start_of_word { " *" } else { "" };
                format!("\"{}\"{star}", words.join(" "))
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        let concept_of: Vec<u8> = FORMS.iter().map(|form| form.2).collect();
        let found = evidence(conn, &expression, &concept_of).expect("evidence");
        for needs in [&[][..], &[0b10], &[0b1_0100], &[0b10, 0b1_0100]] {
            let (expected, with) = reference(corpus, needs);
            assert!(!expected.is_empty(), "the corpus has these words");
            let got = found.scores(Bm25Parameters::FTS5_DEFAULT, needs);
            assert_scores(&got, &expected, "forms of one concept");
            for (concept, with) in (0..).zip(with) {
                assert_eq!(found.passages_with(concept), with, "concept {concept}");
            }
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
        let scores = |k1, b| found.scores(Bm25Parameters { k1, b }, &[]);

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
            found.scores(Bm25Parameters::FTS5_DEFAULT, &[])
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
                        for (_, score) in found.scores(Bm25Parameters::FTS5_DEFAULT, &[]) {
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
            let scores = found.scores(Bm25Parameters::FTS5_DEFAULT, &[]);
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
