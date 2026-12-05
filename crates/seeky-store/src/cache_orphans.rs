//! Embedding-cache orphans: the bounded sweep that reclaims cache rows no
//! vector entry references once their grace period has passed, the one-time
//! backfill for stores upgraded from schema 9, and the reference check both
//! share with `RemoveRoot` (SPEC-0007-R51, ADR-0065).
//!
//! An orphan row is advisory: it says a key *was* released at `orphaned_at`.
//! The sweep re-checks the truth (`vector_entries`) inside the writer before
//! it deletes anything, so a key referenced again is never pruned.

use crate::Result;
use crate::db;
use crate::error::sqlite_to_store_error;
use rusqlite::{Connection, OptionalExtension, params};

/// `store_meta` key set to [`BACKFILL_DONE`] once the backfill has run.
pub(crate) const BACKFILL_KEY: &str = "cache_orphan_backfill";
/// Value of [`BACKFILL_KEY`] after the backfill.
pub(crate) const BACKFILL_DONE: &str = "done";
/// Resume point of an unfinished backfill: the last scanned cache row.
const BACKFILL_CURSOR_SPACE: &str = "cache_orphan_backfill_space";
const BACKFILL_CURSOR_KEY: &str = "cache_orphan_backfill_key";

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

/// What one sweep batch did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SweepOutcome {
    /// Cache rows deleted.
    pub(crate) pruned: u64,
    /// Orphan records settled (deleted cache row or still referenced).
    pub(crate) settled: u64,
    /// Cache rows the backfill scanned in this batch.
    pub(crate) backfilled: u64,
}

/// One bounded sweep batch (ADR-0065 decisions 2, 3, 5).
///
/// First advances the one-time backfill by at most `limit` cache rows; when
/// the backfill is done, settles at most `limit` orphan records whose
/// `orphaned_at` is at or before `older_than_secs`.
pub(crate) fn sweep(conn: &Connection, older_than_secs: i64, limit: u32) -> Result<SweepOutcome> {
    let limit = i64::from(limit.max(1));
    let mut outcome = SweepOutcome::default();
    if !backfill_done(conn)? {
        outcome.backfilled = backfill_batch(conn, limit)?;
        return Ok(outcome);
    }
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

/// Whether a sweep batch at `older_than_secs` would do any work: the backfill
/// is unfinished, or an orphan record is due.
pub(crate) fn pending(conn: &Connection, older_than_secs: i64) -> Result<bool> {
    if !backfill_done(conn)? {
        return Ok(true);
    }
    conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM embedding_cache_orphans WHERE orphaned_at <= ?1)",
    )
    .map_err(sqlite_to_store_error)?
    .query_row(params![older_than_secs], |row| row.get::<_, bool>(0))
    .map_err(sqlite_to_store_error)
}

/// Whether the one-time backfill has finished.
pub(crate) fn backfill_done(conn: &Connection) -> Result<bool> {
    Ok(meta(conn, BACKFILL_KEY)?.as_deref() == Some(BACKFILL_DONE))
}

/// Scan at most `limit` cache rows after the stored cursor; record each one
/// nothing references as an orphan at `now`, so it still gets the grace
/// period. Marks the backfill done after the last row.
fn backfill_batch(conn: &Connection, limit: i64) -> Result<u64> {
    let cursor_space = meta(conn, BACKFILL_CURSOR_SPACE)?;
    let cursor_key = meta(conn, BACKFILL_CURSOR_KEY)?.and_then(|hex| decode_hex(&hex));
    let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
    let rows: Vec<(String, Vec<u8>)> = match (cursor_space, cursor_key) {
        (Some(space), Some(key)) => conn
            .prepare_cached(
                "SELECT space_key, embed_key FROM embedding_cache
                 WHERE (space_key, embed_key) > (?1, ?2)
                 ORDER BY space_key, embed_key LIMIT ?3",
            )
            .map_err(sqlite_to_store_error)?
            .query_map(params![space, key, limit], read)
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?,
        _ => conn
            .prepare_cached(
                "SELECT space_key, embed_key FROM embedding_cache
                 ORDER BY space_key, embed_key LIMIT ?1",
            )
            .map_err(sqlite_to_store_error)?
            .query_map(params![limit], read)
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?,
    };
    let now = db::now_secs();
    for (space_key, embed_key) in &rows {
        if !is_referenced(conn, space_key, embed_key)? {
            conn.prepare_cached(
                "INSERT INTO embedding_cache_orphans(space_key, embed_key, orphaned_at)
                 VALUES (?1, ?2, ?3) ON CONFLICT(space_key, embed_key) DO NOTHING",
            )
            .map_err(sqlite_to_store_error)?
            .execute(params![space_key, embed_key, now])
            .map_err(sqlite_to_store_error)?;
        }
    }
    let scanned = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    match rows.last() {
        Some((space_key, embed_key)) if i64::try_from(rows.len()).unwrap_or(i64::MAX) >= limit => {
            set_meta(conn, BACKFILL_CURSOR_SPACE, space_key)?;
            set_meta(conn, BACKFILL_CURSOR_KEY, &encode_hex(embed_key))?;
        }
        _ => {
            set_meta(conn, BACKFILL_KEY, BACKFILL_DONE)?;
            delete_meta(conn, BACKFILL_CURSOR_SPACE)?;
            delete_meta(conn, BACKFILL_CURSOR_KEY)?;
        }
    }
    Ok(scanned)
}

fn meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.prepare_cached("SELECT value FROM store_meta WHERE key = ?1")
        .map_err(sqlite_to_store_error)?
        .query_row(params![key], |row| row.get(0))
        .optional()
        .map_err(sqlite_to_store_error)
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO store_meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .map_err(sqlite_to_store_error)?
    .execute(params![key, value])
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

fn delete_meta(conn: &Connection, key: &str) -> Result<()> {
    conn.prepare_cached("DELETE FROM store_meta WHERE key = ?1")
        .map_err(sqlite_to_store_error)?
        .execute(params![key])
        .map_err(sqlite_to_store_error)?;
    Ok(())
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut value = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        value.push(char::from(HEX[usize::from(byte >> 4)]));
        value.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    value
}

fn decode_hex(value: &str) -> Option<Vec<u8>> {
    if !value.len().is_multiple_of(2) {
        return None;
    }
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(value.get(index..index + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{decode_hex, encode_hex};

    #[test]
    fn backfill_cursor_hex_round_trips() {
        let bytes = [0_u8, 1, 0x7f, 0x80, 0xff];
        assert_eq!(decode_hex(&encode_hex(&bytes)).as_deref(), Some(&bytes[..]));
        assert_eq!(decode_hex("abc"), None);
        assert_eq!(decode_hex("zz"), None);
    }
}
