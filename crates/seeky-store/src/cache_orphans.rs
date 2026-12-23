//! Embedding-cache orphans: the bounded sweep that reclaims cache rows no
//! vector entry references once their grace period has passed, and the
//! reference check it shares with `RemoveRoot` (SPEC-0007-R51, ADR-0065).
//!
//! An orphan row is advisory: it says a key *was* released at `orphaned_at`.
//! The sweep re-checks the truth (`vector_entries`) inside the writer before
//! it deletes anything, so a key referenced again is never pruned.
//!
//! Every write that can stop referencing a cache key records one: a vector
//! delete or replace, a root removal, a cache-only write that the unit's own
//! commit may never follow, and an overwritten vector entry. Without the record
//! an unreferenced row is invisible to the sweep and leaks for good.

use crate::Result;
use crate::db;
use crate::error::sqlite_to_store_error;
use rusqlite::{Connection, OptionalExtension, params};

/// Whether any vector entry of an instance in `space_key` carries `embed_key`.
/// A seek per vector instance of the space through
/// `idx_vector_entries_embed_key`.
pub(crate) fn is_referenced(conn: &Connection, space_key: &str, embed_key: &[u8]) -> Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (
           SELECT 1 FROM vector_entries
           WHERE embed_key = ?2
             AND instance_id IN (
               SELECT id FROM index_instances WHERE kind = 'vector' AND space_key = ?1))",
    )
    .map_err(sqlite_to_store_error)?
    .query_row(params![space_key, embed_key], |row| row.get::<_, bool>(0))
    .map_err(sqlite_to_store_error)
}

/// Delete the cache row of `(space_key, embed_key)` when nothing references
/// it. Returns whether a row was deleted.
pub(crate) fn prune_if_unreferenced(
    conn: &Connection,
    space_key: &str,
    embed_key: &[u8],
) -> Result<bool> {
    if is_referenced(conn, space_key, embed_key)? {
        return Ok(false);
    }
    let deleted = conn
        .prepare_cached("DELETE FROM embedding_cache WHERE space_key = ?1 AND embed_key = ?2")
        .map_err(sqlite_to_store_error)?
        .execute(params![space_key, embed_key])
        .map_err(sqlite_to_store_error)?;
    Ok(deleted > 0)
}

/// Drop the orphan record of `(space_key, embed_key)`, if any.
pub(crate) fn forget(conn: &Connection, space_key: &str, embed_key: &[u8]) -> Result<()> {
    conn.prepare_cached(
        "DELETE FROM embedding_cache_orphans WHERE space_key = ?1 AND embed_key = ?2",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![space_key, embed_key])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Record that `(space_key, embed_key)` may stop being referenced.
///
/// Advisory only: the sweep re-checks `vector_entries` before it deletes a cache
/// row, so recording a key that is still referenced costs one later reference
/// check and never a wrong delete.
pub(crate) fn record(conn: &Connection, space_key: &str, embed_key: &[u8]) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO embedding_cache_orphans(space_key, embed_key, orphaned_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(space_key, embed_key) DO UPDATE SET orphaned_at = excluded.orphaned_at",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![space_key, embed_key, db::now_secs()])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Record a release reported by one instance, in that instance's space.
///
/// An instance without a space (none today) has no cache rows to release.
///
/// This runs once per removed unit, so it reads the space first: `INSERT …
/// SELECT` would open a statement journal, and SQLite walks the savepoint's
/// whole journal to close one. That cost grows with the file being removed.
pub(crate) fn record_for_instance(
    conn: &Connection,
    instance_id: i64,
    embed_key: &[u8],
) -> Result<()> {
    let space_key: Option<String> = conn
        .prepare_cached("SELECT space_key FROM index_instances WHERE id = ?1")
        .map_err(sqlite_to_store_error)?
        .query_row(params![instance_id], |row| row.get(0))
        .optional()
        .map_err(sqlite_to_store_error)?
        .flatten();
    match space_key {
        Some(space_key) => record(conn, &space_key, embed_key),
        None => Ok(()),
    }
}

/// What one sweep batch did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SweepOutcome {
    /// Cache rows deleted.
    pub(crate) pruned: u64,
    /// Orphan records settled (deleted cache row or still referenced).
    pub(crate) settled: u64,
}

/// One bounded sweep batch (ADR-0065 decisions 2, 3, 5).
///
/// Settles at most `limit` orphan records whose `orphaned_at` is at or before
/// `older_than_secs`.
pub(crate) fn sweep(conn: &Connection, older_than_secs: i64, limit: u32) -> Result<SweepOutcome> {
    let limit = i64::from(limit.max(1));
    let mut outcome = SweepOutcome::default();
    let due: Vec<(String, Vec<u8>)> = {
        let mut statement = conn
            .prepare_cached(
                "SELECT space_key, embed_key FROM embedding_cache_orphans
                 WHERE orphaned_at <= ?1 ORDER BY orphaned_at LIMIT ?2",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![older_than_secs, limit], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for (space_key, embed_key) in &due {
        if prune_if_unreferenced(conn, space_key, embed_key)? {
            outcome.pruned += 1;
        }
        forget(conn, space_key, embed_key)?;
        outcome.settled += 1;
    }
    Ok(outcome)
}

/// Whether a sweep batch at `older_than_secs` would do any work: an orphan
/// record is due.
pub(crate) fn pending(conn: &Connection, older_than_secs: i64) -> Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM embedding_cache_orphans WHERE orphaned_at <= ?1)",
    )
    .map_err(sqlite_to_store_error)?
    .query_row(params![older_than_secs], |row| row.get::<_, bool>(0))
    .map_err(sqlite_to_store_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_records_keep_the_grace_period_and_never_duplicate() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE index_instances(
                   id INTEGER PRIMARY KEY, space_key TEXT, kind TEXT);
                 INSERT INTO index_instances(id, space_key, kind)
                 VALUES (1, 'space', 'vector');
                 CREATE TABLE embedding_cache_orphans(
                   space_key TEXT NOT NULL, embed_key BLOB NOT NULL,
                   orphaned_at INTEGER NOT NULL,
                   PRIMARY KEY (space_key, embed_key)) WITHOUT ROWID;",
            )
            .unwrap();
        let now = db::now_secs();
        record(&connection, "space", b"key").unwrap();
        assert!(pending(&connection, now).unwrap(), "due within the second");
        assert!(
            !pending(&connection, now - 1).unwrap(),
            "the grace period has not passed"
        );
        record_for_instance(&connection, 1, b"other").unwrap();
        let recorded: i64 = connection
            .query_row("SELECT COUNT(*) FROM embedding_cache_orphans", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(recorded, 2);
        record(&connection, "space", b"key").unwrap();
        let repeated: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM embedding_cache_orphans WHERE embed_key = ?1",
                params![b"key".as_slice()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(repeated, 1, "a second release refreshes the record");
    }
}
