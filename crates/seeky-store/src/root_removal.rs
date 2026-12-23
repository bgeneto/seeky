//! Folder removals that an exit stopped (ADR-0099, SPEC-0006-R69).
//!
//! A row `root_removal:<root id>` in `store_meta` says that the user removed the
//! folder. The store then hides it and takes no work for it. Its files go in
//! steps after the next open, so that another exit loses one step at most.

use crate::error::sqlite_to_store_error;
use crate::{Result, StoreError, jobs};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{EntityKind, JobTrigger, Lane, NewJob, RelPath};

/// The `WHERE` condition of every query that lists or finds roots, over alias
/// `r`.
pub(crate) const NOT_REMOVED: &str =
    "NOT EXISTS (SELECT 1 FROM store_meta m WHERE m.key = 'root_removal:' || r.id)";

/// Every record is a key in this range.
const RECORDS: &str = "key > 'root_removal:' AND key < 'root_removal;'";
const PREFIX_LENGTH: usize = "root_removal:".len();

/// Hide the root and drop its queued jobs. Its files stay for now.
pub(crate) fn record(conn: &Connection, root: &str) -> Result<()> {
    let known = conn
        .query_row("SELECT 1 FROM roots WHERE id = ?1", [root], |_| Ok(()))
        .optional()
        .map_err(sqlite_to_store_error)?;
    if known.is_none() {
        return Err(StoreError::NotFound(EntityKind::Root));
    }
    conn.execute(
        "INSERT OR REPLACE INTO store_meta(key, value) VALUES ('root_removal:' || ?1, '1')",
        [root],
    )
    .map_err(sqlite_to_store_error)?;
    jobs::prune(conn, root).map(|_| ())
}

/// The roots that are still to be removed, in a stable order.
pub(crate) fn recorded(conn: &Connection) -> Result<Vec<String>> {
    conn.prepare_cached(&format!(
        "SELECT key FROM store_meta WHERE {RECORDS} ORDER BY key"
    ))
    .and_then(|mut statement| {
        statement
            .query_map([], |row| {
                let key: String = row.get(0)?;
                Ok(key[PREFIX_LENGTH..].to_owned())
            })?
            .collect()
    })
    .map_err(sqlite_to_store_error)
}

/// Delete the record; `false` when there was none.
pub(crate) fn forget(conn: &Connection, root: &str) -> Result<bool> {
    conn.execute(
        "DELETE FROM store_meta WHERE key = 'root_removal:' || ?1",
        [root],
    )
    .map(|rows| rows > 0)
    .map_err(sqlite_to_store_error)
}

/// The next files to delete: at least one, and no more once they have
/// `max_passages` passages.
pub(crate) fn next_files(conn: &Connection, root: &str, max_passages: usize) -> Result<Vec<i64>> {
    let mut statement = conn
        .prepare_cached(
            "SELECT f.id, (SELECT COUNT(*) FROM passages p WHERE p.file_id = f.id)
             FROM files f WHERE f.root_id = ?1 ORDER BY f.id LIMIT ?2",
        )
        .map_err(sqlite_to_store_error)?;
    // A file without passages costs something too.
    let most = i64::try_from(max_passages.max(1)).unwrap_or(i64::MAX);
    let mut rows = statement
        .query(params![root, most])
        .map_err(sqlite_to_store_error)?;
    let mut files = Vec::new();
    let mut passages = 0_i64;
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        files.push(row.get(0).map_err(sqlite_to_store_error)?);
        passages += 1 + row.get::<_, i64>(1).map_err(sqlite_to_store_error)?;
        if passages >= most {
            break;
        }
    }
    Ok(files)
}

/// What a root that is wanted again has to read once more: its queued jobs are
/// gone, and a file that was only partly read has nothing else that says so.
pub(crate) fn unfinished_files(conn: &Connection, root: &str, now_ms: i64) -> Result<Vec<NewJob>> {
    // The next walk compares every file with the current extraction recipes.
    conn.execute(
        "UPDATE roots SET extract_recipes = NULL WHERE id = ?1",
        [root],
    )
    .map_err(sqlite_to_store_error)?;
    conn.prepare(
        "SELECT f.rel_path FROM files f LEFT JOIN file_coverage c ON c.file_id = f.id
         WHERE f.root_id = ?1 AND (c.complete = 0 OR f.lossy_replacements <> 0)
         ORDER BY f.id",
    )
    .and_then(|mut statement| {
        statement
            .query_map([root], |row| {
                Ok(NewJob {
                    root_id: root.to_owned(),
                    rel_path: RelPath(row.get(0)?),
                    lane: Lane::Fast,
                    trigger: JobTrigger::Reconcile,
                    priority: seeky_core::band_for_change(
                        JobTrigger::Reconcile,
                        now_ms,
                        None,
                        None,
                    ),
                    generation: seeky_core::GenerationId(0),
                    enqueued_at_ms: now_ms,
                })
            })?
            .collect()
    })
    .map_err(sqlite_to_store_error)
}
