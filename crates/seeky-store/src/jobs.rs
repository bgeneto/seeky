//! Durable job rows: the enqueue coalescing rule, terminal outcomes, backoff,
//! ready-job reads, and counts (SPEC-0007 §4.6, §5.2, R9, R10, R21).
//!
//! One row per `(root_id, rel_path, lane, generation_id)`, with
//! `generation_id = 0` for every lane that is not per-generation. Enqueuing is
//! the only ingress, and it coalesces onto the existing row instead of adding
//! another one, which is what makes reconcile, the watcher, and replay
//! idempotent.
//!
//! `updated_seq` is the commit sequence a write will be part of; the expression
//! `commit_seq + 1` is evaluated inside the same writer transaction that writes
//! it, so a job row never records a sequence that has not committed.

use crate::error::sqlite_to_store_error;
use crate::{Result, StoreError};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    GenerationId, IndexJob, JobBacklog, JobCounts, JobErrorKind, JobId, JobOutcome, JobState,
    JobTrigger, Lane, NewJob, RelPath, RootId, StoreComponent, band_for_change,
};

fn next_seq_sql() -> &'static str {
    "COALESCE((SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = 'commit_seq'), 0) + 1"
}

/// Enqueue jobs, coalescing each onto its `(root, rel_path, lane, generation)`
/// row (SPEC-0007-R9).
///
/// A `pending` row is updated in place: the trigger escalates, the priority is
/// recomputed as the lower band, `attempts` returns to 0, the backoff clears, and
/// the original `enqueued_at` is kept so a re-submission does not reset aging. A
/// terminal row (`done`, `skipped`, `failed`) is re-armed in place with a fresh
/// `enqueued_at`.
///
/// `OcrBackfill` is the weakest trigger (SPEC-0007-R46): enqueued onto a
/// pending row it changes nothing at all, so an OCR re-enqueue never escalates
/// a row or clears another failure's backoff. `ExtractorUpgrade` is as weak
/// (SPEC-0007-R62): a recipe sweep never disturbs pending work.
///
/// Whether a `done` row should be re-armed at all is the caller's decision: the
/// observed signature must differ from the committed one (SPEC-0007 §5.2).
///
/// Returns the jobs that had ended and wait again.
pub(crate) fn enqueue(conn: &Connection, jobs: &[NewJob]) -> Result<Vec<JobId>> {
    let seq = next_seq_sql();
    let mut rearmed = Vec::new();
    // A folder that an exit found being removed takes no work (SPEC-0006-R69).
    let removed = crate::root_removal::recorded(conn)?;
    // Whoever asks may not know yet that a generation ended.
    let unused = unused_generations(conn)?;
    for job in jobs {
        if removed.contains(&job.root_id) || unused.contains(&job.generation.0) {
            continue;
        }
        let lane = job.lane.as_str();
        let generation = job.generation.0;
        let existing: Option<(i64, String, String, i64)> = conn
            .query_row(
                "SELECT id, state, trigger, priority FROM jobs
                 WHERE root_id = ?1 AND rel_path = ?2 AND lane = ?3 AND generation_id = ?4",
                params![job.root_id, job.rel_path.0, lane, generation],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        match existing {
            Some((_, state, _, _))
                if state == JobState::Pending.as_str()
                    && matches!(
                        job.trigger,
                        JobTrigger::OcrBackfill | JobTrigger::ExtractorUpgrade
                    ) => {}
            Some((id, state, trigger, priority)) if state == JobState::Pending.as_str() => {
                // Escalate the trigger and keep the strongest band.
                let existing_trigger = JobTrigger::parse(&trigger).unwrap_or(job.trigger);
                let escalated = if band_for_change(job.trigger, 0, None, None)
                    < band_for_change(existing_trigger, 0, None, None)
                {
                    job.trigger
                } else {
                    existing_trigger
                };
                let priority = priority.min(i64::from(job.priority));
                conn.execute(
                    &format!(
                        "UPDATE jobs SET trigger = ?1, priority = ?2, attempts = 0,
                           not_before = NULL, last_error_kind = NULL, updated_seq = {seq}
                         WHERE id = ?3"
                    ),
                    params![escalated.as_str(), priority, id],
                )
                .map_err(sqlite_to_store_error)?;
            }
            Some((id, _, _, _)) => {
                // A terminal row is re-armed in place: never a second row for one
                // key (the UNIQUE index forbids it).
                conn.execute(
                    &format!(
                        "UPDATE jobs SET state = ?1, trigger = ?2, priority = ?3, attempts = 0,
                           not_before = NULL, last_error_kind = NULL, enqueued_at = ?4,
                           updated_seq = {seq}
                         WHERE id = ?5"
                    ),
                    params![
                        JobState::Pending.as_str(),
                        job.trigger.as_str(),
                        job.priority,
                        job.enqueued_at_ms,
                        id
                    ],
                )
                .map_err(sqlite_to_store_error)?;
                rearmed.push(JobId(id));
            }
            None => {
                conn.execute(
                    &format!(
                        "INSERT INTO jobs(
                           root_id, rel_path, lane, generation_id, state, trigger, priority,
                           attempts, not_before, last_error_kind, enqueued_at, updated_seq
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, NULL, ?8, {seq})"
                    ),
                    params![
                        job.root_id,
                        job.rel_path.0,
                        lane,
                        generation,
                        JobState::Pending.as_str(),
                        job.trigger.as_str(),
                        job.priority,
                        job.enqueued_at_ms
                    ],
                )
                .map_err(sqlite_to_store_error)?;
            }
        }
    }
    Ok(rearmed)
}

/// Give the semantic jobs of a file whose content was committed again a new
/// number, greater than every other, and set them waiting, whatever their state
/// (SPEC-0009-R40). An old run then finds no job of its own, and one that ended
/// before the commit runs again. Returns whether the file had one.
///
/// A job that was waiting keeps its age; one that had ended waits from `now_ms`.
pub(crate) fn renew_semantic(
    conn: &Connection,
    root_id: &str,
    rel_path: &str,
    now_ms: i64,
) -> Result<bool> {
    let ids = conn
        .prepare_cached(
            "SELECT id FROM jobs
             WHERE root_id = ?1 AND rel_path = ?2 AND lane = 'semantic'
               AND (generation_id = 0 OR generation_id IN
                    (SELECT id FROM generations WHERE state IN ('active', 'building')))
             ORDER BY id",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![root_id, rel_path], |row| row.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(sqlite_to_store_error)?;
    let seq = next_seq_sql();
    for id in &ids {
        conn.execute(
            &format!(
                "UPDATE jobs SET id = (SELECT MAX(id) FROM jobs) + 1,
                   enqueued_at = CASE state WHEN 'pending' THEN enqueued_at ELSE ?2 END,
                   state = 'pending', attempts = 0, not_before = NULL,
                   last_error_kind = NULL, updated_seq = {seq}
                 WHERE id = ?1"
            ),
            params![id, now_ms],
        )
        .map_err(sqlite_to_store_error)?;
    }
    Ok(!ids.is_empty())
}

/// Record one job's terminal outcome (SPEC-0007-R10).
pub(crate) fn finish(conn: &Connection, id: JobId, outcome: &JobOutcome) -> Result<()> {
    let seq = next_seq_sql();
    let (state, attempts, reason) = match *outcome {
        JobOutcome::Done { .. } => (JobState::Done, None, None),
        JobOutcome::Skipped { reason } => (JobState::Skipped, None, Some(reason)),
        JobOutcome::Failed { reason, attempts } => {
            (JobState::Failed, Some(i64::from(attempts)), Some(reason))
        }
    };
    conn.execute(
        &format!(
            "UPDATE jobs SET state = ?1, attempts = COALESCE(?2, attempts),
               not_before = NULL, last_error_kind = ?3, updated_seq = {seq}
             WHERE id = ?4"
        ),
        params![
            state.as_str(),
            attempts,
            reason.map(JobErrorKind::as_str),
            id.0
        ],
    )
    .map_err(sqlite_to_store_error)?;
    if state == JobState::Failed {
        settle_unused(conn)?;
    }
    Ok(())
}

/// Park a job for a transient failure: still `pending`, with its attempt count
/// and its `not_before` instant persisting across a restart (SPEC-0007-R10).
pub(crate) fn defer(
    conn: &Connection,
    id: JobId,
    attempts: u32,
    not_before_ms: i64,
    reason: JobErrorKind,
) -> Result<()> {
    let seq = next_seq_sql();
    conn.execute(
        &format!(
            "UPDATE jobs SET state = ?1, attempts = ?2, not_before = ?3, last_error_kind = ?4,
               updated_seq = {seq}
             WHERE id = ?5"
        ),
        params![
            JobState::Pending.as_str(),
            i64::from(attempts),
            not_before_ms,
            reason.as_str(),
            id.0
        ],
    )
    .map_err(sqlite_to_store_error)?;
    settle_unused(conn)
}

/// Make every waiting job with `reason` ready now; attempts stay as they are.
pub(crate) fn release_deferred(conn: &Connection, reason: JobErrorKind) -> Result<()> {
    let seq = next_seq_sql();
    conn.execute(
        &format!(
            "UPDATE jobs SET not_before = NULL, updated_seq = {seq}
             WHERE state = ?1 AND not_before IS NOT NULL AND last_error_kind = ?2"
        ),
        params![JobState::Pending.as_str(), reason.as_str()],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Take the ended jobs of a renamed or moved file to its new root and path
/// (SPEC-0007-R52): they record what its reading gave. The ended jobs the new
/// path had tell of another file, and an incoming job also takes the place of
/// a waiting one. Jobs of the old path that still wait stay: the caller arms
/// them again.
pub(crate) fn take_ended_along(
    conn: &Connection,
    from: (&str, &str),
    to: (&str, &str),
) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let pending = JobState::Pending.as_str();
    conn.prepare_cached("DELETE FROM jobs WHERE root_id = ?1 AND rel_path = ?2 AND state <> ?3")
        .and_then(|mut statement| statement.execute(params![to.0, to.1, pending]))
        .map_err(sqlite_to_store_error)?;
    let seq = next_seq_sql();
    conn.prepare_cached(&format!(
        "UPDATE OR REPLACE jobs SET root_id = ?1, rel_path = ?2, updated_seq = {seq}
         WHERE root_id = ?3 AND rel_path = ?4 AND state <> ?5"
    ))
    .and_then(|mut statement| statement.execute(params![to.0, to.1, from.0, from.1, pending]))
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// End the jobs whose generation was given up or replaced: nobody runs them, so
/// they are neither waiting nor failed work (SPEC-0007-R14).
///
/// A lane can still hold such a job, so this follows the end of a job as well as
/// the end of a generation. `updated_seq` stays: nothing happened to the files.
pub(crate) fn settle_unused(conn: &Connection) -> Result<()> {
    let mut statement = conn
        .prepare_cached(
            "UPDATE jobs SET state = 'skipped', not_before = NULL,
               last_error_kind = 'model_unavailable'
             WHERE lane IN ('semantic', 'visual') AND state IN ('pending', 'failed')
               AND generation_id IN (SELECT id FROM generations
                                     WHERE state NOT IN ('active', 'building'))",
        )
        .map_err(sqlite_to_store_error)?;
    statement.execute([]).map_err(sqlite_to_store_error)?;
    Ok(())
}

/// The generations whose jobs nobody runs.
fn unused_generations(conn: &Connection) -> Result<Vec<i64>> {
    conn.prepare_cached("SELECT id FROM generations WHERE state NOT IN ('active', 'building')")
        .and_then(|mut statement| statement.query_map([], |row| row.get(0))?.collect())
        .map_err(sqlite_to_store_error)
}

/// The ended jobs of one root that found out nothing about their file: the file,
/// its disk, or the database was out of reach (SPEC-0007-R75).
pub(crate) fn unread(conn: &Connection, root_id: &str) -> Result<Vec<IndexJob>> {
    static SQL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let sql = SQL.get_or_init(|| {
        let reasons: Vec<String> = JobErrorKind::ALL
            .iter()
            .filter(|reason| reason.leaves_file_unread())
            .map(|reason| format!("'{}'", reason.as_str()))
            .collect();
        // Most rows of a root are `done`; this index leaves them out.
        format!(
            "SELECT {JOB_COLUMNS}
             FROM jobs j INDEXED BY idx_jobs_ready
             WHERE j.lane IN ('fast', 'semantic', 'visual') AND j.state IN ('skipped', 'failed')
               AND j.root_id = ?1 AND j.last_error_kind IN ({})",
            reasons.join(", ")
        )
    });
    conn.prepare_cached(sql)
        .and_then(|mut statement| {
            statement
                .query_map(params![root_id], job_from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(sqlite_to_store_error)
}

/// Delete every job row of one root (SPEC-0007 §4.6 `PruneJobs`).
///
/// The path-scoped mechanism is [`finish`] with `Skipped { Vanished }`; this one
/// is root-scoped and used when a root is removed.
pub(crate) fn prune(conn: &Connection, root_id: &str) -> Result<usize> {
    conn.execute("DELETE FROM jobs WHERE root_id = ?1", params![root_id])
        .map_err(sqlite_to_store_error)
}

fn job_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<IndexJob> {
    let lane_str = row.get_ref(3)?.as_str()?;
    let state_str = row.get_ref(4)?.as_str()?;
    let trigger_str = row.get_ref(5)?.as_str()?;
    let lane = Lane::parse(lane_str).ok_or(rusqlite::Error::InvalidColumnType(
        3,
        "lane".into(),
        rusqlite::types::Type::Text,
    ))?;
    let state = JobState::parse(state_str).ok_or(rusqlite::Error::InvalidColumnType(
        4,
        "state".into(),
        rusqlite::types::Type::Text,
    ))?;
    let trigger = JobTrigger::parse(trigger_str).ok_or(rusqlite::Error::InvalidColumnType(
        5,
        "trigger".into(),
        rusqlite::types::Type::Text,
    ))?;
    let last_error = match row.get_ref(10)? {
        rusqlite::types::ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .ok()
            .and_then(JobErrorKind::parse),
        _ => None,
    };
    Ok(IndexJob {
        id: JobId(row.get(0)?),
        root_id: row.get::<_, RootId>(1)?,
        rel_path: RelPath(row.get(2)?),
        lane,
        state,
        trigger,
        priority: row.get::<_, i64>(6)? as i32,
        generation: GenerationId(row.get(7)?),
        attempts: row.get::<_, i64>(8)?.clamp(0, i64::from(u32::MAX)) as u32,
        not_before_ms: row.get(9)?,
        last_error,
        enqueued_at_ms: row.get(11)?,
    })
}

const JOB_SELECT: &str = "SELECT id, root_id, rel_path, lane, state, trigger, priority,
        generation_id, attempts, not_before, last_error_kind, enqueued_at
     FROM jobs";

/// The columns [`job_from_row`] decodes, over alias `j`.
const JOB_COLUMNS: &str = "j.id, j.root_id, j.rel_path, j.lane, j.state, j.trigger, j.priority,
        j.generation_id, j.attempts, j.not_before, j.last_error_kind, j.enqueued_at";

/// Every pending row of one lane and generation, as an `idx_jobs_ready_trigger`
/// prefix.
const PENDING_PREFIX: &str =
    "j.lane = :lane AND j.state = 'pending' AND j.generation_id = :generation";

/// The first `(priority, trigger)` pair of the pending rows (one index seek).
const FIRST_PAIR_SQL: &str = "SELECT j.priority, j.trigger
     FROM jobs j INDEXED BY idx_jobs_ready_trigger
     WHERE j.lane = :lane AND j.state = 'pending' AND j.generation_id = :generation
     ORDER BY j.priority, j.trigger LIMIT 1";

/// The next trigger at the same priority after `:trigger` (one index seek).
/// A row-value `(priority, trigger) >` comparison is not used: SQLite plans
/// it as a seek but filters most of the range, which costs milliseconds at
/// 100,000 rows.
const NEXT_TRIGGER_SQL: &str = "SELECT j.priority, j.trigger
     FROM jobs j INDEXED BY idx_jobs_ready_trigger
     WHERE j.lane = :lane AND j.state = 'pending' AND j.generation_id = :generation
       AND j.priority = :priority AND j.trigger > :trigger
     ORDER BY j.trigger LIMIT 1";

/// The first pair of the next priority after `:priority` (one index seek).
const NEXT_PRIORITY_SQL: &str = "SELECT j.priority, j.trigger
     FROM jobs j INDEXED BY idx_jobs_ready_trigger
     WHERE j.lane = :lane AND j.state = 'pending' AND j.generation_id = :generation
       AND j.priority > :priority
     ORDER BY j.priority, j.trigger LIMIT 1";

/// The ready-row filter of one window: backoff, and for the semantic lane the
/// fast-lane gate of SPEC-0007 §5.3.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadyFilter {
    /// Backoff only.
    Lane,
    /// Backoff, and no pending fast-lane sibling.
    SemanticGated,
}

fn partition_sql(filter: ReadyFilter) -> &'static str {
    static LANE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static GATED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let (cell, gate) = match filter {
        ReadyFilter::Lane => (&LANE, ""),
        ReadyFilter::SemanticGated => (
            &GATED,
            "AND NOT EXISTS (
                 SELECT 1 FROM jobs f
                 WHERE f.root_id = j.root_id AND f.rel_path = j.rel_path
                   AND f.lane = 'fast' AND f.generation_id = 0 AND f.state = 'pending')",
        ),
    };
    cell.get_or_init(|| {
        format!(
            "SELECT {JOB_COLUMNS}
             FROM jobs j INDEXED BY idx_jobs_ready_trigger
             WHERE {PENDING_PREFIX} AND j.priority = :priority AND j.trigger = :trigger
               AND (j.not_before IS NULL OR j.not_before <= :ready_at)
               {gate}
             ORDER BY j.enqueued_at, j.id
             LIMIT :limit"
        )
    })
}

/// The partition query of the semantic window, for `EXPLAIN QUERY PLAN` in
/// tests and benchmarks.
pub(crate) fn ready_semantic_sql() -> &'static str {
    partition_sql(ReadyFilter::SemanticGated)
}

/// How a ready window is ordered: aging is measured at `now_ms` with one band
/// per `aging_ms` waited; `aging_ms <= 0` orders by stored priority.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Aging {
    pub(crate) now_ms: i64,
    pub(crate) aging_ms: i64,
}

/// The top `limit` ready rows of one lane and generation by aged priority,
/// then `enqueued_at`, then `id`: [`IndexJob::sort_key`] order (SPEC-0007-R48,
/// §5.2).
///
/// A computed `ORDER BY` would sort the whole backlog on each claim, so the
/// window is read by partition (plan D10, D23). Within one stored priority and
/// one trigger the aging floor is fixed, so the aged priority only falls with
/// age, and the partition's oldest `limit` rows, one seek of
/// `idx_jobs_ready_trigger` in `enqueued_at, id` order, contain its share of
/// the global top `limit`. The partitions that exist are found by a loose
/// index scan, one seek per `(priority, trigger)` pair present, and the
/// candidates are merged with [`seeky_core::aged_priority`] itself, so the
/// store and the scheduler share one aging rule. A row with an unknown trigger
/// fails to decode, as before.
fn aged_window(
    conn: &Connection,
    lane: &str,
    generation: i64,
    filter: ReadyFilter,
    ready_at_ms: i64,
    aging: Aging,
    limit: usize,
) -> Result<Vec<IndexJob>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let limit_sql = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut first = conn
        .prepare_cached(FIRST_PAIR_SQL)
        .map_err(sqlite_to_store_error)?;
    let mut next_trigger = conn
        .prepare_cached(NEXT_TRIGGER_SQL)
        .map_err(sqlite_to_store_error)?;
    let mut next_priority = conn
        .prepare_cached(NEXT_PRIORITY_SQL)
        .map_err(sqlite_to_store_error)?;
    let mut partition = conn
        .prepare_cached(partition_sql(filter))
        .map_err(sqlite_to_store_error)?;
    let mut candidates: Vec<IndexJob> = Vec::new();
    let mut pair: Option<(i64, String)> = first
        .query_row(
            rusqlite::named_params! { ":lane": lane, ":generation": generation },
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    while let Some((priority, trigger)) = pair {
        let rows = partition
            .query_map(
                rusqlite::named_params! {
                    ":lane": lane,
                    ":generation": generation,
                    ":priority": priority,
                    ":trigger": trigger,
                    ":ready_at": ready_at_ms,
                    ":limit": limit_sql,
                },
                job_from_row,
            )
            .map_err(sqlite_to_store_error)?;
        for row in rows {
            candidates.push(row.map_err(sqlite_to_store_error)?);
        }
        pair = next_trigger
            .query_row(
                rusqlite::named_params! {
                    ":lane": lane,
                    ":generation": generation,
                    ":priority": priority,
                    ":trigger": trigger,
                },
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        if pair.is_none() {
            pair = next_priority
                .query_row(
                    rusqlite::named_params! {
                        ":lane": lane,
                        ":generation": generation,
                        ":priority": priority,
                    },
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(sqlite_to_store_error)?;
        }
    }
    candidates.sort_by_cached_key(|job| job.sort_key(aging.now_ms, aging.aging_ms));
    candidates.truncate(limit);
    Ok(candidates)
}

/// Ready jobs of one lane, top `limit` by aged priority (SPEC-0007 §4.6, R21,
/// R48), in [`IndexJob::sort_key`] order.
///
/// `ready_at_ms` gates backoff (`not_before`). `generation` selects one
/// generation's semantic backlog; `None` returns the rows that carry no
/// generation (the "bind on claim" semantic rows).
pub(crate) fn ready(
    conn: &Connection,
    lane: Lane,
    generation: Option<GenerationId>,
    ready_at_ms: i64,
    aging: Aging,
    limit: usize,
) -> Result<Vec<IndexJob>> {
    let generation = generation.map(|generation| generation.0).unwrap_or(0);
    aged_window(
        conn,
        lane.as_str(),
        generation,
        ReadyFilter::Lane,
        ready_at_ms,
        aging,
        limit,
    )
}

/// Ready semantic jobs whose fast-lane sibling is not pending (SPEC-0007 §5.3),
/// top `limit` by aged priority (R48).
///
/// Filters out semantic rows still gated by a pending fast job inside SQL using
/// `UNIQUE(root_id, rel_path, lane, generation_id)`, avoiding per-candidate
/// `job_row` N+1 probes in the scheduler.
pub(crate) fn ready_semantic(
    conn: &Connection,
    generation: Option<GenerationId>,
    ready_at_ms: i64,
    aging: Aging,
    limit: usize,
) -> Result<Vec<IndexJob>> {
    let generation = generation.map(|generation| generation.0).unwrap_or(0);
    aged_window(
        conn,
        Lane::Semantic.as_str(),
        generation,
        ReadyFilter::SemanticGated,
        ready_at_ms,
        aging,
        limit,
    )
}

/// Ready semantic companion jobs joined directly with their committed `files.id`,
/// gated on fast-lane settlement and priority bound inside a single indexed SQL query.
pub(crate) fn ready_semantic_companions(
    conn: &Connection,
    generation: Option<GenerationId>,
    max_priority: i32,
    now_ms: i64,
    limit: usize,
) -> Result<Vec<(IndexJob, seeky_core::FileId)>> {
    let generation = generation.map(|generation| generation.0).unwrap_or(0);
    let mut statement = conn
        .prepare_cached(
            "SELECT j.id, j.root_id, j.rel_path, j.lane, j.state, j.trigger, j.priority,
                    j.generation_id, j.attempts, j.not_before, j.last_error_kind, j.enqueued_at,
                    fi.id
             FROM jobs j
             JOIN files fi ON fi.root_id = j.root_id AND fi.rel_path = j.rel_path
             WHERE j.lane = 'semantic' AND j.state = 'pending' AND j.generation_id = ?1
               AND j.priority <= ?2
               AND (j.not_before IS NULL OR j.not_before <= ?3)
               AND NOT EXISTS (
                   SELECT 1 FROM jobs f
                   WHERE f.root_id = j.root_id AND f.rel_path = j.rel_path
                     AND f.lane = 'fast' AND f.generation_id = 0 AND f.state = 'pending'
               )
             ORDER BY j.priority, j.enqueued_at, j.id
             LIMIT ?4",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(
            params![
                generation,
                i64::from(max_priority),
                now_ms,
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            |row| {
                let job = job_from_row(row)?;
                let file_id = seeky_core::FileId(row.get(12)?);
                Ok((job, file_id))
            },
        )
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(rows)
}

/// Jobs per lane and state. An index holds every column that this and the next
/// three read, so they touch no job row (SPEC-0006-R64).
pub(crate) const COUNTS_SQL: &str = "SELECT lane, state, COUNT(*) FROM jobs GROUP BY lane, state";
/// The same without the finished jobs, which are most of a settled index.
pub(crate) const BACKLOG_SQL: &str = "SELECT lane, state, COUNT(*) FROM jobs
     WHERE lane IN ('fast', 'semantic', 'visual') AND state IN ('pending', 'failed')
     GROUP BY lane, state";
/// Pending jobs per lane that wait for a retry later than `?1`.
pub(crate) const BACKOFF_SQL: &str = "SELECT lane, COUNT(*) FROM jobs
     WHERE state = 'pending' AND not_before IS NOT NULL AND not_before > ?1 GROUP BY lane";
/// The next moment after `?2` at which a job of lane `?1` may be tried again.
/// The index hint keeps it one seek (`idx_jobs_backoff`).
pub(crate) const NEXT_RETRY_SQL: &str = "SELECT MIN(not_before) FROM jobs
     WHERE lane = ?1 AND state = 'pending' AND not_before IS NOT NULL AND not_before > ?2";
/// The oldest pending enqueue instant.
pub(crate) const QUEUED_SINCE_SQL: &str = "SELECT MIN(enqueued_at) FROM jobs
     WHERE lane IN ('fast', 'semantic', 'visual') AND state = 'pending'";

/// Milliseconds until the next job of `lane` that waits for a retry is ready, on
/// the clock that gates it (SPEC-0007-R72). It is negative for a job that became
/// ready in the last `since_ms`.
pub(crate) fn next_retry_in_ms(
    conn: &Connection,
    lane: Lane,
    since_ms: i64,
) -> Result<Option<i64>> {
    let now_ms = crate::schema::now_ms();
    conn.prepare_cached(NEXT_RETRY_SQL)
        .and_then(|mut statement| {
            statement.query_row(
                params![lane.as_str(), now_ms.saturating_sub(since_ms)],
                |row| row.get::<_, Option<i64>>(0),
            )
        })
        .map(|at_ms| at_ms.map(|at_ms| at_ms.saturating_sub(now_ms)))
        .map_err(sqlite_to_store_error)
}

/// Every job of each lane, by state (SPEC-0007-R14).
pub(crate) fn counts(conn: &Connection) -> Result<[JobCounts; 3]> {
    counted(conn, COUNTS_SQL)
}

/// What each lane still has to do or could not do (SPEC-0007-R14).
pub(crate) fn backlog(conn: &Connection) -> Result<[JobBacklog; 3]> {
    Ok(counted(conn, BACKLOG_SQL)?.map(|counts| JobBacklog {
        pending: counts.pending,
        in_backoff: counts.in_backoff,
        failed: counts.failed,
    }))
}

fn counted(conn: &Connection, sql: &str) -> Result<[JobCounts; 3]> {
    const CORRUPT: StoreError = StoreError::Corrupt {
        component: StoreComponent::Database,
    };
    let mut result = [JobCounts::default(); 3];
    let states: Vec<(String, String, i64)> = conn
        .prepare_cached(sql)
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect()
        })
        .map_err(sqlite_to_store_error)?;
    for (lane, state, count) in states {
        let slot = &mut result[lane_index(Lane::parse(&lane).ok_or(CORRUPT)?)];
        let count = u64::try_from(count).unwrap_or(0);
        match JobState::parse(&state).ok_or(CORRUPT)? {
            JobState::Pending => slot.pending = count,
            JobState::Done => slot.done = count,
            JobState::Skipped => slot.skipped = count,
            JobState::Failed => slot.failed = count,
        }
    }
    let waiting: Vec<(String, i64)> = conn
        .prepare_cached(BACKOFF_SQL)
        .and_then(|mut statement| {
            statement
                .query_map([crate::schema::now_ms()], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect()
        })
        .map_err(sqlite_to_store_error)?;
    for (lane, count) in waiting {
        let slot = &mut result[lane_index(Lane::parse(&lane).ok_or(CORRUPT)?)];
        slot.in_backoff = u64::try_from(count).unwrap_or(0);
    }
    Ok(result)
}

/// Index of one lane in the fixed status order.
pub(crate) fn lane_index(lane: Lane) -> usize {
    match lane {
        Lane::Fast => 0,
        Lane::Semantic => 1,
        Lane::Visual => 2,
    }
}

/// The oldest pending enqueue instant, when any job waits (SPEC-0007-R14).
pub(crate) fn queued_since(conn: &Connection) -> Result<Option<i64>> {
    conn.prepare_cached(QUEUED_SINCE_SQL)
        .and_then(|mut statement| statement.query_row([], |row| row.get(0)))
        .map_err(sqlite_to_store_error)
}

/// Every row of one key, for tests and status checks.
#[doc(hidden)]
pub fn job_for_key(
    conn: &Connection,
    root_id: &str,
    rel_path: &str,
    lane: Lane,
    generation: GenerationId,
) -> Result<Option<IndexJob>> {
    // Cached: the scheduler checks one row per claim candidate.
    conn.prepare_cached(&format!(
        "{JOB_SELECT}
         WHERE root_id = ?1 AND rel_path = ?2 AND lane = ?3 AND generation_id = ?4"
    ))
    .map_err(sqlite_to_store_error)?
    .query_row(
        params![root_id, rel_path, lane.as_str(), generation.0],
        job_from_row,
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

/// The job rows of one path (SPEC-0007-R42's per-job removal).
/// Distinct root-relative paths with a pending job, at `rel_path` or under it
/// on a path-segment boundary (SPEC-0007-R52: a rename re-arms them at the
/// destination).
pub(crate) fn pending_paths_under(
    conn: &Connection,
    root_id: &str,
    rel_path: &str,
) -> Result<Vec<String>> {
    // In SQLite's binary collation the character after '/' is '0', so
    // `[rel/, rel0)` is exactly the paths below `rel` (`foo2` is outside).
    let descendants = format!("{rel_path}/");
    let descendants_end = format!("{rel_path}0");
    let mut statement = conn
        .prepare_cached(
            "SELECT DISTINCT rel_path FROM jobs
             WHERE root_id = ?1 AND state = 'pending'
               AND (rel_path = ?2 OR (rel_path >= ?3 AND rel_path < ?4))
             ORDER BY rel_path",
        )
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map(
            params![root_id, rel_path, descendants, descendants_end],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

pub(crate) fn ids_for_path(conn: &Connection, root_id: &str, rel_path: &str) -> Result<Vec<JobId>> {
    let mut statement = conn
        .prepare("SELECT id FROM jobs WHERE root_id = ?1 AND rel_path = ?2 ORDER BY id")
        .map_err(sqlite_to_store_error)?;
    let ids = statement
        .query_map(params![root_id, rel_path], |row| row.get(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(ids.into_iter().map(JobId).collect())
}
