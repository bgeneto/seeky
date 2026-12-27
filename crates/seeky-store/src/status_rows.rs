//! The status rows: how much of each file is embedded in each live generation
//! (ADR-0097, SPEC-0006-R64, R65).
//!
//! `file_semantic` holds one row per file, `root_semantic` the sum of the rows
//! of each root, and `store_meta` the totals of the whole store. The writer
//! changes them in the transaction that changes the files, so a status read
//! never scans passages or vectors. [`recounted`] is the one place that says
//! what a row must hold; everything else decides when to ask it.
//!
//! The rows serve status only. What is left to embed, and whether a generation
//! may be promoted, is read from the passages and vectors.
//!
//! A command that writes to `passages`, `vector_entries`, `jobs`,
//! `file_coverage`, or `ocr_files` names the files in [`Changes`]. The property
//! test at the end of this file compares the rows with a full count.

use crate::error::sqlite_to_store_error;
use crate::root_removal::NOT_REMOVED;
use crate::{Result, db};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    ChannelCoverage, ChannelId, Counts, GenerationId, JobErrorKind, PartialReason,
    PartialReasonCount, RootCoverage, SkippedReasonCount,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Version of the rules that make a row. Raise it when a row would come out
/// different for the same stored data, also when the list of source-code or of
/// data extensions changes: every store then counts its files again.
pub(crate) const RULES_VERSION: &str = "3";

/// `store_meta` key of the version that made the stored rows.
pub(crate) const RULES_VERSION_KEY: &str = "status_rows_version";

/// Files read at a time while counting.
const COUNT_PAGE: i64 = 64;

/// Run `work` in a transaction of its own.
pub(crate) fn transaction<T>(conn: &Connection, work: impl FnOnce() -> Result<T>) -> Result<T> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let result = work().and_then(|value| {
        conn.execute_batch("COMMIT")
            .map(|()| value)
            .map_err(sqlite_to_store_error)
    });
    if result.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    result
}

/// Drop every row and total, and mark every file as not counted yet.
pub(crate) fn start(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM file_semantic;
         DELETE FROM root_semantic;
         UPDATE generations SET counted_through = 0;",
    )
    .map_err(sqlite_to_store_error)?;
    Totals::forget(conn)?;
    set_meta(conn, RULES_VERSION_KEY, RULES_VERSION)
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value
         WHERE value IS NOT excluded.value",
    )
    .and_then(|mut statement| statement.execute([key, value]))
    .map(|_| ())
    .map_err(sqlite_to_store_error)
}

/// Run the schema steps that may wait for the page check (SPEC-0006-R63, R80),
/// and give the store the rules of this build. After the step to v15 or a change
/// of the rules its files are not counted yet.
pub(crate) fn prepare(conn: &Connection) -> Result<()> {
    let version = crate::schema::read_user_version(conn)?;
    if version < crate::schema::STATUS_ROWS_SCHEMA {
        crate::schema::migrate_v14_to_v15(conn)?;
        migrated(version, crate::schema::STATUS_ROWS_SCHEMA);
    } else if !kept(conn)? {
        transaction(conn, || start(conn))?;
    }
    if version < crate::schema::PAGE_VERSIONS_SCHEMA {
        crate::schema::migrate_v15_to_v16(conn)?;
        migrated(
            version.max(crate::schema::STATUS_ROWS_SCHEMA),
            crate::schema::PAGE_VERSIONS_SCHEMA,
        );
    }
    Ok(())
}

fn migrated(from_version: u32, to_version: u32) {
    tracing::info!(
        target: "seeky::startup",
        step = "store.schema_migrated",
        from_version,
        to_version,
        "store migrated in place"
    );
}

/// What the open does: the upgrade, and then one counting step, or the whole
/// count when the caller sets no limit (SPEC-0006-R65).
pub(crate) fn prepare_and_count(conn: &Connection, first_step: Option<Budget>) -> Result<()> {
    if let Some(budget) = first_step {
        prepare(conn)?;
        // The totals take a scan each, so they are left to the writer.
        transaction(conn, || count_files(conn, budget)).map(|_| ())
    } else {
        while step(conn, Budget::UNLIMITED)? {}
        Ok(())
    }
}

/// One step of the background count: the upgrades if they are due, some files, and
/// at the end the totals. Returns whether there is more to do.
pub(crate) fn step(conn: &Connection, budget: Budget) -> Result<bool> {
    prepare(conn)?;
    transaction(conn, || {
        if !count_files(conn, budget)? {
            return Ok(true);
        }
        if Totals::stored(conn)?.is_none() {
            Totals::count(conn)?.store(conn)?;
        }
        Ok(false)
    })
}

/// Whether this store has the rows of this build's rules. A store that was not
/// upgraded yet has none.
pub(crate) fn kept(conn: &Connection) -> Result<bool> {
    let version: Option<String> = conn
        .prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .and_then(|mut statement| {
            statement
                .query_row([RULES_VERSION_KEY], |row| row.get(0))
                .optional()
        })
        .map_err(sqlite_to_store_error)?;
    Ok(version.as_deref() == Some(RULES_VERSION))
}

/// What one command changed, applied by [`apply`] at its end.
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes {
    /// Files whose passages or vectors changed.
    recount: BTreeSet<i64>,
    /// Files whose name, extraction coverage, or OCR result changed.
    refresh: BTreeSet<i64>,
    /// Jobs that changed their state.
    jobs: BTreeSet<i64>,
    /// First vectors of passages, per `(file, chunking, instance)`.
    embedded: BTreeMap<(i64, i64, i64), i64>,
}

impl Changes {
    pub(crate) fn recount(&mut self, file: i64) {
        self.recount.insert(file);
    }

    pub(crate) fn refresh(&mut self, file: i64) {
        self.refresh.insert(file);
    }

    pub(crate) fn job(&mut self, job: seeky_core::JobId) {
        self.jobs.insert(job.0);
    }

    /// One passage got its first vector in `instance`.
    pub(crate) fn embedded(&mut self, file: i64, chunking: i64, instance: i64) {
        *self.embedded.entry((file, chunking, instance)).or_insert(0) += 1;
    }

    fn is_empty(&self) -> bool {
        self.recount.is_empty()
            && self.refresh.is_empty()
            && self.jobs.is_empty()
            && self.embedded.is_empty()
    }

    /// Passages of `file` embedded for `generation` by this command, or `None`
    /// when only a count can tell: two instances may hold the same passage.
    fn newly_embedded(&self, file: i64, generation: &Generation) -> Option<i64> {
        let mut added = 0;
        let key = |instance| (file, generation.chunking, instance);
        for ((_, _, instance), count) in self.embedded.range(key(i64::MIN)..=key(i64::MAX)) {
            if generation.instances.contains(instance) {
                if generation.instances.len() > 1 {
                    return None;
                }
                added += count;
            }
        }
        Some(added)
    }
}

/// One `active` or `building` generation that owns text passages.
struct Generation {
    id: i64,
    chunking: i64,
    /// Its text vector instances.
    instances: Vec<i64>,
    /// The last file counted; `None` once every file is.
    counted_through: Option<i64>,
}

fn live_generations(conn: &Connection) -> Result<Vec<Generation>> {
    let rows: Vec<(i64, i64, Option<i64>)> = conn
        .prepare_cached(
            "SELECT id, chunking_id, counted_through FROM generations
             WHERE state IN ('active', 'building') AND chunking_id IS NOT NULL",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect()
        })
        .map_err(sqlite_to_store_error)?;
    rows.into_iter()
        .map(|(id, chunking, counted_through)| {
            Ok(Generation {
                id,
                chunking,
                instances: db::vector_instances(conn, id)?,
                counted_through,
            })
        })
        .collect()
}

/// What the row of a file depends on besides its counts.
struct FileFacts {
    root_id: String,
    rel_path: String,
    code: bool,
    /// Gets no vector (SPEC-0008-R39).
    data: bool,
    /// Has a passage in any chunking.
    has_passages: bool,
    coverage: Option<(bool, Option<String>)>,
    ocr_outcome: Option<String>,
    /// Why the fast lane skipped it.
    skipped: Option<String>,
}

/// The facts of one file; `None` when it is gone.
fn file_facts(conn: &Connection, file: i64) -> Result<Option<FileFacts>> {
    conn.prepare_cached(
        "SELECT f.root_id, f.rel_path, f.ext,
                EXISTS (SELECT 1 FROM passages p WHERE p.file_id = f.id),
                fc.complete, fc.reason, o.outcome,
                CASE WHEN j.state = 'skipped' THEN j.last_error_kind END
         FROM files f
         LEFT JOIN file_coverage fc ON fc.file_id = f.id
         LEFT JOIN ocr_files o ON o.file_id = f.id
         LEFT JOIN jobs j ON j.root_id = f.root_id AND j.rel_path = f.rel_path
                         AND j.lane = 'fast' AND j.generation_id = 0
         WHERE f.id = ?1",
    )
    .and_then(|mut statement| {
        statement
            .query_row([file], |row| {
                let complete: Option<bool> = row.get(4)?;
                let reason: Option<String> = row.get(5)?;
                let extension = row.get_ref(2)?.as_str()?;
                Ok(FileFacts {
                    root_id: row.get(0)?,
                    rel_path: row.get(1)?,
                    code: db::is_code_extension(extension),
                    data: seeky_core::is_data_extension(extension),
                    has_passages: row.get(3)?,
                    coverage: complete.map(|complete| (complete, reason)),
                    ocr_outcome: row.get(6)?,
                    skipped: row.get(7)?,
                })
            })
            .optional()
    })
    .map_err(sqlite_to_store_error)
}

/// One row of `file_semantic`, without its key.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Row {
    passages: i64,
    embedded: i64,
    complete: bool,
    partial_reason: Option<String>,
    skip_reason: Option<String>,
}

impl Row {
    /// The passages that have a vector or still owe one. A finished source file
    /// owes none for what the lane left out (ADR-0075), and a data file owes
    /// none at all (ADR-0116), so a folder of them reaches 100 %
    /// (SPEC-0013-R19).
    fn owed(&self) -> i64 {
        if self.complete {
            self.embedded
        } else {
            self.passages
        }
    }
}

/// The row that the stored data gives for a file with these counts.
fn row_of(
    conn: &Connection,
    generation: &Generation,
    file: &FileFacts,
    (passages, embedded): (i64, i64),
) -> Result<Row> {
    let outcome = file.ocr_outcome.as_deref();
    let partial_ocr = outcome == Some("partial_ocred");
    // ADR-0058 decision 9: one reason per file. Extraction coverage wins over
    // an OCR page budget, and a finished OCR pass over both.
    let partial_reason = match &file.coverage {
        _ if outcome == Some("ocred") || (passages == 0 && !partial_ocr) => None,
        Some((false, reason)) => Some(reason.clone().unwrap_or_else(|| "hard_skip".into())),
        _ if partial_ocr => Some("ocr_page_budget".into()),
        _ => None,
    };
    // SPEC-0008-R26, R29: a file whose OCR gave text is not a skipped one.
    let skip_reason = if file.has_passages || partial_ocr || outcome == Some("ocred") {
        None
    } else {
        file.skipped.clone()
    };
    // A data file waits for no vector, so for no model either
    // (SPEC-0006-R81).
    let complete = passages > 0
        && (file.data
            || !generation.instances.is_empty()
                && (embedded >= passages
                    || (file.code && semantic_job_done(conn, generation, file, embedded > 0)?)));
    Ok(Row {
        passages,
        embedded,
        complete,
        partial_reason,
        skip_reason,
    })
}

/// ADR-0075, SPEC-0008-R31: a source file is complete once its semantic job is
/// done, although some of its passages get no vector on purpose. A job without a
/// generation counts for this one only if it left a vector here.
fn semantic_job_done(
    conn: &Connection,
    generation: &Generation,
    file: &FileFacts,
    has_vectors: bool,
) -> Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (
           SELECT 1 FROM jobs
           WHERE root_id = ?1 AND rel_path = ?2 AND lane = 'semantic' AND state = 'done'
             AND (generation_id = ?3 OR (generation_id = 0 AND ?4)))",
    )
    .and_then(|mut statement| {
        statement.query_row(
            params![file.root_id, file.rel_path, generation.id, has_vectors],
            |row| row.get(0),
        )
    })
    .map_err(sqlite_to_store_error)
}

/// `(passages, embedded passages)` of one file, counted.
fn count_file(conn: &Connection, generation: &Generation, file: i64) -> Result<(i64, i64)> {
    let (sql, key) = match generation.instances.as_slice() {
        [instance] => (
            "SELECT COUNT(*), COUNT(ve.unit_id)
             FROM passages p
             LEFT JOIN vector_entries ve
               ON ve.instance_id = ?3 AND ve.unit_kind = 'passage' AND ve.unit_id = p.id
             WHERE p.file_id = ?1 AND p.chunking_id = ?2",
            *instance,
        ),
        _ => (
            "SELECT COUNT(*), COALESCE(SUM(EXISTS (
                      SELECT 1 FROM generation_components gc
                      JOIN index_instances i
                        ON i.id = gc.instance_id AND i.kind = 'vector' AND i.modality = 'text'
                      JOIN vector_entries ve
                        ON ve.instance_id = gc.instance_id AND ve.unit_kind = 'passage'
                       AND ve.unit_id = p.id
                      WHERE gc.generation_id = ?3)), 0)
             FROM passages p
             WHERE p.file_id = ?1 AND p.chunking_id = ?2",
            generation.id,
        ),
    };
    conn.prepare_cached(sql)
        .and_then(|mut statement| {
            statement.query_row(params![file, generation.chunking, key], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
        })
        .map_err(sqlite_to_store_error)
}

/// The row of one file, from the passages and vectors.
fn recounted(
    conn: &Connection,
    generation: &Generation,
    file: i64,
    facts: &FileFacts,
) -> Result<Row> {
    row_of(conn, generation, facts, count_file(conn, generation, file)?)
}

/// Differences for `root_semantic`, by `(generation, root)`: files, passages
/// that take a vector, embedded, complete.
#[derive(Default)]
struct Sums(BTreeMap<(i64, String), [i64; 4]>);

impl Sums {
    fn add(&mut self, generation: i64, root: &str, row: &Row, sign: i64) {
        let sums = self.0.entry((generation, root.to_owned())).or_default();
        let values = [
            i64::from(row.passages > 0),
            row.owed(),
            row.embedded,
            i64::from(row.complete),
        ];
        for (sum, value) in sums.iter_mut().zip(values) {
            *sum += sign * value;
        }
    }

    fn write(self, conn: &Connection) -> Result<()> {
        for ((generation, root), sums) in self.0 {
            if sums == [0; 4] {
                continue;
            }
            conn.prepare_cached(
                "INSERT INTO root_semantic(
                   generation_id, root_id, files, passages, embedded, complete)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(generation_id, root_id) DO UPDATE SET
                   files = files + excluded.files,
                   passages = passages + excluded.passages,
                   embedded = embedded + excluded.embedded,
                   complete = complete + excluded.complete",
            )
            .and_then(|mut statement| {
                statement.execute(params![
                    generation, root, sums[0], sums[1], sums[2], sums[3]
                ])
            })
            .map_err(sqlite_to_store_error)?;
        }
        Ok(())
    }
}

fn stored_row(conn: &Connection, generation: i64, root: &str, file: i64) -> Result<Option<Row>> {
    conn.prepare_cached(
        "SELECT passages, embedded, complete, partial_reason, skip_reason FROM file_semantic
         WHERE generation_id = ?1 AND root_id = ?2 AND file_id = ?3",
    )
    .and_then(|mut statement| {
        statement
            .query_row(params![generation, root, file], |row| {
                Ok(Row {
                    passages: row.get(0)?,
                    embedded: row.get(1)?,
                    complete: row.get(2)?,
                    partial_reason: row.get(3)?,
                    skip_reason: row.get(4)?,
                })
            })
            .optional()
    })
    .map_err(sqlite_to_store_error)
}

/// Replace the row `old` by `new`, and add the difference to the sum. Only this
/// function writes rows, so the sum is that of the rows whatever they hold.
fn replace_row(
    conn: &Connection,
    sums: &mut Sums,
    generation: i64,
    root: &str,
    file: i64,
    old: Option<&Row>,
    new: Option<&Row>,
) -> Result<()> {
    // A file without a passage and without a reason has no row.
    let new = new.filter(|row| {
        row.passages > 0 || row.partial_reason.is_some() || row.skip_reason.is_some()
    });
    if old == new {
        return Ok(());
    }
    let written = if let Some(row) = new {
        conn.prepare_cached(
            "INSERT OR REPLACE INTO file_semantic(
               generation_id, root_id, file_id, passages, embedded, complete,
               partial_reason, skip_reason)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .and_then(|mut statement| {
            statement.execute(params![
                generation,
                root,
                file,
                row.passages,
                row.embedded,
                row.complete,
                row.partial_reason,
                row.skip_reason
            ])
        })
    } else {
        conn.prepare_cached(
            "DELETE FROM file_semantic
             WHERE generation_id = ?1 AND root_id = ?2 AND file_id = ?3",
        )
        .and_then(|mut statement| statement.execute(params![generation, root, file]))
    };
    written.map_err(sqlite_to_store_error)?;
    if let Some(row) = old {
        sums.add(generation, root, row, -1);
    }
    if let Some(row) = new {
        sums.add(generation, root, row, 1);
    }
    Ok(())
}

/// Bring the rows of the files that a command changed up to date, in its
/// transaction.
pub(crate) fn apply(conn: &Connection, changes: &Changes) -> Result<()> {
    if changes.is_empty() || !kept(conn)? {
        return Ok(());
    }
    let mut files: BTreeSet<i64> = changes.recount.union(&changes.refresh).copied().collect();
    files.extend(changes.embedded.keys().map(|(file, _, _)| *file));
    for job in &changes.jobs {
        files.extend(file_of_job(conn, *job)?);
    }
    if files.is_empty() {
        return Ok(());
    }
    let generations = live_generations(conn)?;
    let mut sums = Sums::default();
    for file in files {
        let Some(facts) = file_facts(conn, file)? else {
            continue;
        };
        for generation in &generations {
            let old = stored_row(conn, generation.id, &facts.root_id, file)?;
            let known = old
                .as_ref()
                .filter(|_| !changes.recount.contains(&file))
                .zip(changes.newly_embedded(file, generation));
            let new = match known {
                Some((row, added)) => {
                    let counts = (row.passages, row.embedded + added);
                    row_of(conn, generation, &facts, counts)?
                }
                None => recounted(conn, generation, file, &facts)?,
            };
            replace_row(
                conn,
                &mut sums,
                generation.id,
                &facts.root_id,
                file,
                old.as_ref(),
                Some(&new),
            )?;
        }
    }
    sums.write(conn)
}

/// The file whose row a job can change. A semantic job matters to source code
/// only: any other file is complete by its vectors.
fn file_of_job(conn: &Connection, job: i64) -> Result<Option<i64>> {
    let file: Option<(i64, bool)> = conn
        .prepare_cached(
            "SELECT f.id, j.lane, f.ext FROM jobs j
             JOIN files f ON f.root_id = j.root_id AND f.rel_path = j.rel_path
             WHERE j.id = ?1",
        )
        .and_then(|mut statement| {
            statement
                .query_row([job], |row| {
                    let matters = match row.get_ref(1)?.as_str()? {
                        "fast" => true,
                        "semantic" => db::is_code_extension(row.get_ref(2)?.as_str()?),
                        _ => false,
                    };
                    Ok((row.get(0)?, matters))
                })
                .optional()
        })
        .map_err(sqlite_to_store_error)?;
    Ok(file.filter(|(_, matters)| *matters).map(|(file, _)| file))
}

/// Remove the rows of one file, before the file goes or moves to another root:
/// a later file may get its id.
pub(crate) fn forget_file(conn: &Connection, file: i64) -> Result<()> {
    if !kept(conn)? {
        return Ok(());
    }
    let root: Option<String> = conn
        .prepare_cached("SELECT root_id FROM files WHERE id = ?1")
        .and_then(|mut statement| statement.query_row([file], |row| row.get(0)).optional())
        .map_err(sqlite_to_store_error)?;
    let Some(root) = root else {
        return Ok(());
    };
    let generations: Vec<i64> = conn
        .prepare_cached("SELECT id FROM generations WHERE state IN ('active', 'building')")
        .and_then(|mut statement| statement.query_map([], |row| row.get(0))?.collect())
        .map_err(sqlite_to_store_error)?;
    let mut sums = Sums::default();
    for generation in generations {
        let old = stored_row(conn, generation, &root, file)?;
        replace_row(conn, &mut sums, generation, &root, file, old.as_ref(), None)?;
    }
    sums.write(conn)
}

/// Remove what is left of a removed root: sums of zero, and rows of
/// generations that nobody reads any more.
pub(crate) fn forget_root(conn: &Connection, root: &str) -> Result<()> {
    if !kept(conn)? {
        return Ok(());
    }
    for table in ["file_semantic", "root_semantic"] {
        conn.execute(
            &format!(
                "DELETE FROM {table}
                 WHERE generation_id IN (SELECT id FROM generations) AND root_id = ?1"
            ),
            [root],
        )
        .map_err(sqlite_to_store_error)?;
    }
    Ok(())
}

/// Remove the rows of a collected generation.
pub(crate) fn forget_generation(conn: &Connection, generation: i64) -> Result<()> {
    if !kept(conn)? {
        return Ok(());
    }
    for table in ["file_semantic", "root_semantic"] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE generation_id = ?1"),
            [generation],
        )
        .map_err(sqlite_to_store_error)?;
    }
    Ok(())
}

/// Up to `limit` `(generation, file)` pairs of live generations whose row says
/// that a data file has vectors: what an older version left (SPEC-0006-R81).
/// Read from the rows, so it never walks the vectors.
pub(crate) fn data_files_with_vectors(conn: &Connection, limit: usize) -> Result<Vec<(i64, i64)>> {
    let extensions = vec!["?"; seeky_core::DATA_EXTENSIONS.len()].join(",");
    conn.prepare_cached(&format!(
        "SELECT s.generation_id, s.file_id
         FROM generations g
         CROSS JOIN file_semantic s ON s.generation_id = g.id
         JOIN files f ON f.id = s.file_id AND f.root_id = s.root_id
         WHERE g.state IN ('active', 'building') AND s.embedded > 0
           AND lower(f.ext) IN ({extensions})
         LIMIT {limit}"
    ))
    .and_then(|mut statement| {
        statement
            .query_map(
                rusqlite::params_from_iter(seeky_core::DATA_EXTENSIONS),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .collect()
    })
    .map_err(sqlite_to_store_error)
}

/// Whether vectors of data files are left, or may be: the rows name them only
/// when every file has its row. `false` for a store without the rows of this
/// build; the next open makes them.
pub(crate) fn data_vectors_left(conn: &Connection) -> Result<bool> {
    if !kept(conn)? {
        return Ok(false);
    }
    let uncounted = live_generations(conn)?
        .iter()
        .any(|generation| generation.counted_through.is_some());
    Ok(uncounted || !data_files_with_vectors(conn, 1)?.is_empty())
}

/// How long one counting step may take.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget {
    pub(crate) files: usize,
    pub(crate) time: Duration,
}

impl Budget {
    pub(crate) const UNLIMITED: Self = Self {
        files: usize::MAX,
        time: Duration::MAX,
    };
}

/// Count the files that have no row yet, in the caller's transaction, until the
/// budget is spent. Returns whether every live generation is counted.
///
/// A step counts at least one file, however long that takes.
pub(crate) fn count_files(conn: &Connection, budget: Budget) -> Result<bool> {
    let started = Instant::now();
    let mut counted = 0_usize;
    for generation in live_generations(conn)? {
        let Some(mut through) = generation.counted_through else {
            continue;
        };
        let mut sums = Sums::default();
        let mut finished = false;
        while !finished && (counted == 0 || within(budget, started, counted)) {
            let files: Vec<i64> = conn
                .prepare_cached("SELECT id FROM files WHERE id > ?1 ORDER BY id LIMIT ?2")
                .and_then(|mut statement| {
                    statement
                        .query_map([through, COUNT_PAGE], |row| row.get(0))?
                        .collect()
                })
                .map_err(sqlite_to_store_error)?;
            finished = files.is_empty();
            for file in files {
                if let Some(facts) = file_facts(conn, file)? {
                    let root = &facts.root_id;
                    let old = stored_row(conn, generation.id, root, file)?;
                    let new = recounted(conn, &generation, file, &facts)?;
                    let (old, new) = (old.as_ref(), Some(&new));
                    replace_row(conn, &mut sums, generation.id, root, file, old, new)?;
                }
                through = file;
                counted += 1;
                if !within(budget, started, counted) {
                    break;
                }
            }
        }
        sums.write(conn)?;
        conn.execute(
            "UPDATE generations SET counted_through = ?2 WHERE id = ?1",
            params![generation.id, (!finished).then_some(through)],
        )
        .map_err(sqlite_to_store_error)?;
        if !finished {
            return Ok(false);
        }
    }
    Ok(true)
}

fn within(budget: Budget, started: Instant, counted: usize) -> bool {
    counted < budget.files && started.elapsed() < budget.time
}

/// How many files, passages, and vector entries the store holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Totals {
    pub(crate) files: i64,
    pub(crate) passages: i64,
    pub(crate) vectors: i64,
}

const TOTAL_KEYS: [&str; 3] = ["total_files", "total_passages", "total_vectors"];

impl Totals {
    /// Count everything: one scan of an index of each table.
    pub(crate) fn count(conn: &Connection) -> Result<Self> {
        let count = |table: &str| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .map_err(sqlite_to_store_error)
        };
        Ok(Self {
            files: count("files")?,
            passages: count("passages")?,
            vectors: count("vector_entries")?,
        })
    }

    /// The stored totals; `None` before they are counted.
    pub(crate) fn stored(conn: &Connection) -> Result<Option<Self>> {
        if !kept(conn)? {
            return Ok(None);
        }
        let mut statement = conn
            .prepare_cached("SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = ?1")
            .map_err(sqlite_to_store_error)?;
        let mut values = [0; 3];
        for (value, key) in values.iter_mut().zip(TOTAL_KEYS) {
            let stored: Option<i64> = statement
                .query_row([key], |row| row.get(0))
                .optional()
                .map_err(sqlite_to_store_error)?;
            let Some(stored) = stored else {
                return Ok(None);
            };
            *value = stored;
        }
        let [files, passages, vectors] = values;
        Ok(Some(Self {
            files,
            passages,
            vectors,
        }))
    }

    pub(crate) fn store(self, conn: &Connection) -> Result<()> {
        if !kept(conn)? {
            return Ok(());
        }
        let values = [self.files, self.passages, self.vectors];
        for (key, value) in TOTAL_KEYS.into_iter().zip(values) {
            set_meta(conn, key, &value.to_string())?;
        }
        Ok(())
    }

    /// Drop the stored totals, so that they are counted again. For a change that
    /// removes rows without telling the writer how many.
    pub(crate) fn forget(conn: &Connection) -> Result<()> {
        conn.execute(
            "DELETE FROM store_meta WHERE key IN (?1, ?2, ?3)",
            TOTAL_KEYS,
        )
        .map(|_| ())
        .map_err(sqlite_to_store_error)
    }
}

/// How many files have each reason, from the partial index that holds only the
/// rows with one.
fn reasons<T>(
    conn: &Connection,
    generation: i64,
    column: &str,
    parse: impl Fn(&str, u64) -> Option<T>,
) -> Result<Vec<T>> {
    let rows: Vec<(String, i64)> = conn
        .prepare_cached(&format!(
            "SELECT {column}, COUNT(*) FROM file_semantic
             WHERE generation_id = ?1 AND {column} IS NOT NULL
               AND (partial_reason IS NOT NULL OR skip_reason IS NOT NULL)
             GROUP BY {column} ORDER BY {column}"
        ))
        .and_then(|mut statement| {
            statement
                .query_map([generation], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(sqlite_to_store_error)?;
    Ok(rows
        .iter()
        .filter_map(|(label, files)| parse(label, unsigned(*files)))
        .collect())
}

/// Whether every file of `generation` has its row. Only for a store that has
/// the rows: one at v14 lacks the column.
fn all_counted(conn: &Connection, generation: i64) -> Result<bool> {
    conn.prepare_cached("SELECT counted_through IS NULL FROM generations WHERE id = ?1")
        .and_then(|mut statement| statement.query_row([generation], |row| row.get(0)))
        .map_err(sqlite_to_store_error)
}

fn unsigned(count: i64) -> u64 {
    u64::try_from(count).unwrap_or(0)
}

/// Coverage of every live generation, active first (SPEC-0007-R14, R17).
///
/// Coverage counts only passages present in this committed state, so a deleted
/// file never counts. A generation whose files are not all counted yet says so,
/// with zeros (SPEC-0006-R65).
pub(crate) fn coverage(conn: &Connection) -> Result<Vec<ChannelCoverage>> {
    let kept = kept(conn)?;
    let generations: Vec<(i64, String, String, bool)> = conn
        .prepare_cached(
            "SELECT id, channel_id, state, chunking_id IS NOT NULL FROM generations
             WHERE state IN ('active', 'building')
             ORDER BY (state = 'active') DESC, id",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .collect()
        })
        .map_err(sqlite_to_store_error)?;
    let mut coverage = Vec::with_capacity(generations.len());
    for (generation, channel, state, owns_passages) in generations {
        let mut entry = ChannelCoverage {
            channel: ChannelId(channel),
            generation: GenerationId(generation),
            active: state == "active",
            counting: owns_passages && !(kept && all_counted(conn, generation)?),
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
        if owns_passages && !entry.counting {
            let [files, passages, embedded, complete] = conn
                .prepare_cached(
                    "SELECT COALESCE(SUM(files), 0), COALESCE(SUM(passages), 0),
                            COALESCE(SUM(embedded), 0), COALESCE(SUM(complete), 0)
                     FROM root_semantic WHERE generation_id = ?1",
                )
                .and_then(|mut statement| {
                    statement.query_row([generation], |row| {
                        Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
                    })
                })
                .map_err(sqlite_to_store_error)?
                .map(unsigned);
            entry.files_total = files;
            entry.files_complete = complete;
            entry.files_partial = files.saturating_sub(complete);
            entry.passages_total = passages;
            entry.passages_embedded = embedded;
            entry.truncated_reasons =
                reasons(conn, generation, "partial_reason", |label, files| {
                    Some(PartialReasonCount {
                        reason: PartialReason::parse(label).unwrap_or(PartialReason::HardSkip),
                        files,
                    })
                })?;
            entry.files_truncated = entry.truncated_reasons.iter().map(|row| row.files).sum();
            entry.skipped_reasons = reasons(conn, generation, "skip_reason", |label, files| {
                JobErrorKind::parse(label).map(|reason| SkippedReasonCount { reason, files })
            })?;
            entry.files_skipped = entry.skipped_reasons.iter().map(|row| row.files).sum();
        }
        coverage.push(entry);
    }
    Ok(coverage)
}

/// Per-root coverage of the active semantic generation (SPEC-0013-R19).
///
/// Every root appears, including one with no file: a root with nothing to embed
/// is complete (`1.0`). A text generation that declares no embedding space is
/// not a semantic generation, so before the first model the result names no
/// generation and reports `0.0`: a reading, not an error.
pub(crate) fn root_coverage(conn: &Connection, channel: &ChannelId) -> Result<Vec<RootCoverage>> {
    let active: Option<i64> = conn
        .query_row(
            "SELECT id FROM generations
             WHERE channel_id = ?1 AND state = 'active' AND space_key IS NOT NULL
               AND chunking_id IS NOT NULL
             LIMIT 1",
            [channel.as_str()],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let counted = match active {
        Some(generation) => kept(conn)? && all_counted(conn, generation)?,
        // Nothing to look up, and a store at v14 has no table to look in.
        None => false,
    };
    if !counted {
        return conn
            .prepare_cached(&format!(
                "SELECT r.id FROM roots r WHERE {NOT_REMOVED} ORDER BY r.id"
            ))
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| {
                        let root: String = row.get(0)?;
                        Ok(match active {
                            Some(generation) => RootCoverage::counting(root, generation),
                            None => RootCoverage::new(root, None, 0, 0),
                        })
                    })?
                    .collect()
            })
            .map_err(sqlite_to_store_error);
    }
    conn.prepare_cached(&format!(
        "SELECT r.id, COALESCE(s.passages, 0), COALESCE(s.embedded, 0) FROM roots r
         LEFT JOIN root_semantic s ON s.generation_id = ?1 AND s.root_id = r.id
         WHERE {NOT_REMOVED} ORDER BY r.id"
    ))
    .and_then(|mut statement| {
        statement
            .query_map([active], |row| {
                Ok(RootCoverage::new(
                    row.get::<_, String>(0)?,
                    active,
                    unsigned(row.get(1)?),
                    unsigned(row.get(2)?),
                ))
            })?
            .collect()
    })
    .map_err(sqlite_to_store_error)
}

/// How much the store holds, from the totals; counted while there are none.
pub(crate) fn counts(conn: &Connection) -> Result<Counts> {
    let totals = match Totals::stored(conn)? {
        Some(totals) => totals,
        None => Totals::count(conn)?,
    };
    let roots = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM roots r WHERE {NOT_REMOVED}"),
            [],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    Ok(Counts {
        documents: totals.files,
        chunks: totals.passages,
        roots,
        embeddings: totals.vectors,
    })
}

#[cfg(test)]
mod tests;
