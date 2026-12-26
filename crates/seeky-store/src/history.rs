//! Local search history in the metadata database (SPEC-0002 §11, R50–R59).
//!
//! The table is independent of index generations. Retention runs on open and
//! on every successful record. Every history deletion overwrites `query` and
//! `filters_json`, uses `secure_delete` only for that transaction, and
//! checkpoints the WAL. Index writes are not part of that transaction.

use crate::db::{get_setting, set_setting};
use crate::error::sqlite_to_store_error;
use crate::{Result, StoreError, StoreInner, StoreMessage, WriterHandle};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{FolderFilter, MetadataFilter};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Fixed age limit (ADR-0045 decision 5). Not a setting.
pub const SEARCH_HISTORY_MAX_AGE: Duration = Duration::from_secs(180 * 24 * 60 * 60);

/// Fixed entry cap (ADR-0045 decision 5). Not a setting.
pub const SEARCH_HISTORY_MAX_ENTRIES: u64 = 1_000;

/// `settings` key. Absent means enabled (SPEC-0002-R56).
pub const HISTORY_ENABLED_KEY: &str = "search.history.enabled";

const EMPTY_FILTER_JSON: &str = concat!(
    r#"{"extensions":[],"modified_after_ns":null,"modified_before_ns":null,"#,
    r#""folder":null,"min_bytes":null,"max_bytes":null}"#,
);

thread_local! {
    static CLOCK_MS: Cell<Option<i64>> = const { Cell::new(None) };
    static FAIL_OPEN: Cell<bool> = const { Cell::new(false) };
    static FAIL_WRITE: Cell<bool> = const { Cell::new(false) };
}

/// Inject the clock `retain_on_open` and [`history_now_ms`] read.
///
/// The value is thread-local so parallel tests do not share a clock. `None`
/// restores the system UTC clock.
#[doc(hidden)]
pub fn set_history_clock_for_test(now_ms: Option<i64>) {
    CLOCK_MS.with(|cell| cell.set(now_ms));
}

/// Fail the next open-path retention with [`StoreError::Io`] and do not panic.
#[doc(hidden)]
pub fn fail_next_history_open_for_test() {
    FAIL_OPEN.with(|cell| cell.set(true));
}

/// Fail the next `set_history_enabled` transaction after its writes, so the
/// transaction rolls back.
#[doc(hidden)]
pub fn fail_next_history_write_for_test() {
    FAIL_WRITE.with(|cell| cell.set(true));
}

/// Clear the thread-local clock and fail points.
#[doc(hidden)]
pub fn clear_history_test_hooks() {
    CLOCK_MS.with(|cell| cell.set(None));
    FAIL_OPEN.with(|cell| cell.set(false));
    FAIL_WRITE.with(|cell| cell.set(false));
}

/// UTC Unix milliseconds. Tests on this thread may inject the value.
#[must_use]
pub fn history_now_ms() -> i64 {
    if let Some(injected) = CLOCK_MS.with(std::cell::Cell::get) {
        return injected;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn max_age_ms() -> i64 {
    i64::try_from(SEARCH_HISTORY_MAX_AGE.as_millis()).unwrap_or(i64::MAX)
}

/// Canonical metadata-filter JSON (SPEC-0002 §11.4.4).
///
/// The error is the field name only. An empty filter is valid.
///
/// # Errors
///
/// A static field name when an extension, bound, or folder prefix is invalid.
pub fn canonical_history_filter(
    filter: &MetadataFilter,
) -> std::result::Result<String, &'static str> {
    let extensions = normalize_extensions(&filter.extensions)?;
    if let (Some(after), Some(before)) = (filter.modified_after_ns, filter.modified_before_ns)
        && after >= before
    {
        return Err("modified_before_ns");
    }
    if filter
        .min_bytes
        .is_some_and(|value| i64::try_from(value).is_err())
    {
        return Err("min_bytes");
    }
    if filter
        .max_bytes
        .is_some_and(|value| i64::try_from(value).is_err())
    {
        return Err("max_bytes");
    }
    if let (Some(minimum), Some(maximum)) = (filter.min_bytes, filter.max_bytes)
        && minimum > maximum
    {
        return Err("max_bytes");
    }
    if let Some(folder) = &filter.folder {
        validate_prefix(&folder.relative_prefix)?;
    }
    Ok(encode_filter(&extensions, filter))
}

/// Decode canonical history JSON. Anything else is malformed.
#[must_use]
pub fn decode_history_filter(json: &str) -> Option<MetadataFilter> {
    let parsed = parse_filter(json)?;
    let encoded = canonical_history_filter(&parsed).ok()?;
    (encoded == json).then_some(parsed)
}

/// Empty-filter canonical JSON.
#[must_use]
pub fn empty_history_filter_json() -> &'static str {
    EMPTY_FILTER_JSON
}

fn normalize_extensions(raw: &[String]) -> std::result::Result<Vec<String>, &'static str> {
    let mut extensions = Vec::with_capacity(raw.len());
    for token in raw {
        let lowered = token.to_ascii_lowercase();
        let valid = !lowered.is_empty()
            && lowered.len() <= 24
            && lowered.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'+' | b'_' | b'-')
            });
        if !valid {
            return Err("extensions");
        }
        extensions.push(lowered);
    }
    extensions.sort();
    extensions.dedup();
    Ok(extensions)
}

fn validate_prefix(prefix: &str) -> std::result::Result<(), &'static str> {
    if prefix.is_empty()
        || !prefix.ends_with('/')
        || prefix.starts_with('/')
        || prefix.contains('\\')
        || prefix.contains('\0')
    {
        return Err("folder");
    }
    let mut segments = prefix.split('/').peekable();
    while let Some(segment) = segments.next() {
        if segment.is_empty() {
            if segments.peek().is_none() {
                continue;
            }
            return Err("folder");
        }
        if segment == "." || segment == ".." {
            return Err("folder");
        }
    }
    Ok(())
}

fn encode_filter(extensions: &[String], filter: &MetadataFilter) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("{\"extensions\":[");
    for (index, extension) in extensions.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_json_string(&mut out, extension);
    }
    out.push_str("],\"modified_after_ns\":");
    push_i64(&mut out, filter.modified_after_ns);
    out.push_str(",\"modified_before_ns\":");
    push_i64(&mut out, filter.modified_before_ns);
    out.push_str(",\"folder\":");
    match &filter.folder {
        None => out.push_str("null"),
        Some(folder) => {
            out.push_str("{\"root_id\":");
            push_json_string(&mut out, &folder.root_id);
            out.push_str(",\"relative_prefix\":");
            push_json_string(&mut out, &folder.relative_prefix);
            out.push('}');
        }
    }
    out.push_str(",\"min_bytes\":");
    push_u64(&mut out, filter.min_bytes);
    out.push_str(",\"max_bytes\":");
    push_u64(&mut out, filter.max_bytes);
    out.push('}');
    out
}

fn push_i64(out: &mut String, value: Option<i64>) {
    match value {
        None => out.push_str("null"),
        Some(value) => {
            use std::fmt::Write as _;
            let _ = write!(out, "{value}");
        }
    }
}

fn push_u64(out: &mut String, value: Option<u64>) {
    match value {
        None => out.push_str("null"),
        Some(value) => {
            use std::fmt::Write as _;
            let _ = write!(out, "{value}");
        }
    }
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

fn parse_filter(json: &str) -> Option<MetadataFilter> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let object = value.as_object()?;
    if object.len() != 6 {
        return None;
    }
    let extensions = object.get("extensions")?.as_array()?;
    let mut parsed_extensions = Vec::with_capacity(extensions.len());
    for extension in extensions {
        parsed_extensions.push(extension.as_str()?.to_string());
    }
    let folder = match object.get("folder")? {
        serde_json::Value::Null => None,
        serde_json::Value::Object(folder) => {
            if folder.len() != 2 {
                return None;
            }
            Some(FolderFilter {
                root_id: folder.get("root_id")?.as_str()?.to_string(),
                relative_prefix: folder.get("relative_prefix")?.as_str()?.to_string(),
            })
        }
        _ => return None,
    };
    Some(MetadataFilter {
        extensions: parsed_extensions,
        modified_after_ns: parse_i64(object.get("modified_after_ns")?)?,
        modified_before_ns: parse_i64(object.get("modified_before_ns")?)?,
        folder,
        min_bytes: parse_u64(object.get("min_bytes")?)?,
        max_bytes: parse_u64(object.get("max_bytes")?)?,
    })
}

fn parse_i64(value: &serde_json::Value) -> Option<Option<i64>> {
    match value {
        serde_json::Value::Null => Some(None),
        serde_json::Value::Number(number) => Some(Some(number.as_i64()?)),
        _ => None,
    }
}

fn parse_u64(value: &serde_json::Value) -> Option<Option<u64>> {
    match value {
        serde_json::Value::Null => Some(None),
        serde_json::Value::Number(number) => Some(Some(number.as_u64()?)),
        _ => None,
    }
}

/// One well-formed history row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredHistoryRow {
    /// `AUTOINCREMENT` id. Never reused.
    pub id: i64,
    /// Query text, byte for byte.
    pub query: String,
    /// Canonical filter JSON.
    pub filters_json: String,
    /// UTC Unix milliseconds.
    pub recorded_at_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Gate {
    On,
    Off,
    Unknown,
}

fn gate_of(value: Option<&str>) -> Gate {
    match value {
        None | Some("1") => Gate::On,
        Some("0") => Gate::Off,
        Some(_) => Gate::Unknown,
    }
}

#[derive(Clone, Copy, Debug)]
enum Checkpoint {
    None,
    Truncate,
}

/// `store_meta` row from the deletion of a history entry until
/// [`rebuild_storage`] ran (SPEC-0002-R55).
const REBUILD_DUE_KEY: &str = "history_rebuild_due";

pub(crate) enum HistoryRequest {
    Record {
        query: String,
        filters_json: String,
        now_ms: i64,
    },
    Delete {
        id: i64,
    },
    Clear,
    SetEnabled {
        enabled: bool,
        fail: bool,
    },
    Retain {
        now_ms: i64,
    },
    ProbeSecureDelete,
}

pub(crate) struct HistoryEffect {
    pub id: Option<i64>,
    pub deleted: u64,
    pub remaining: u64,
    pub enabled: bool,
    pub wrote: bool,
    pub secure_delete_during: i64,
    pub secure_delete_after: i64,
    checkpoint: Checkpoint,
}

impl HistoryEffect {
    fn empty(enabled: bool) -> Self {
        Self {
            id: None,
            deleted: 0,
            remaining: 0,
            enabled,
            wrote: false,
            secure_delete_during: 0,
            secure_delete_after: 0,
            checkpoint: Checkpoint::None,
        }
    }
}

struct SecureDelete<'a> {
    conn: &'a Connection,
    during: i64,
}

impl<'a> SecureDelete<'a> {
    fn enable(conn: &'a Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA secure_delete = ON")
            .map_err(sqlite_to_store_error)?;
        let during = match read_secure_delete(conn) {
            Ok(value) => value,
            Err(error) => {
                let _ = conn.execute_batch("PRAGMA secure_delete = OFF");
                return Err(error);
            }
        };
        Ok(Self { conn, during })
    }
}

impl Drop for SecureDelete<'_> {
    fn drop(&mut self) {
        let _ = self.conn.execute_batch("PRAGMA secure_delete = OFF");
    }
}

fn read_secure_delete(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA secure_delete", [], |row| row.get(0))
        .map_err(sqlite_to_store_error)
}

/// Run one history transaction on the writer connection.
///
/// `stop` ends the wait of the checkpoint for a reader.
pub(crate) fn execute(
    conn: &Connection,
    request: HistoryRequest,
    stop: &dyn Fn() -> bool,
) -> Result<HistoryEffect> {
    if matches!(request, HistoryRequest::ProbeSecureDelete) {
        let value = read_secure_delete(conn)?;
        let mut effect = HistoryEffect::empty(false);
        effect.secure_delete_during = value;
        effect.secure_delete_after = value;
        return Ok(effect);
    }
    // Secure delete must remain on through COMMIT: a page freed at commit is
    // zeroed only while the connection setting is on.
    let guard = SecureDelete::enable(conn)?;
    let during = guard.during;
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let outcome = apply_in_transaction(conn, request, during);
    match outcome {
        Ok(mut effect) => {
            if !effect.wrote {
                let _ = conn.execute_batch("ROLLBACK");
                drop(guard);
                effect.secure_delete_after = read_secure_delete(conn).unwrap_or(0);
                return Ok(effect);
            }
            if let Err(error) = conn.execute_batch("COMMIT").map_err(sqlite_to_store_error) {
                let _ = conn.execute_batch("ROLLBACK");
                drop(guard);
                return Err(error);
            }
            drop(guard);
            effect.secure_delete_after = read_secure_delete(conn).unwrap_or(0);
            if matches!(effect.checkpoint, Checkpoint::Truncate) {
                checkpoint_truncate(conn, stop);
            }
            Ok(effect)
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            drop(guard);
            Err(error)
        }
    }
}

fn apply_in_transaction(
    conn: &Connection,
    request: HistoryRequest,
    during: i64,
) -> Result<HistoryEffect> {
    let mut effect = dispatch(conn, request)?;
    if effect.deleted > 0 {
        conn.execute(
            "INSERT OR REPLACE INTO store_meta(key, value) VALUES (?1, '1')",
            [REBUILD_DUE_KEY],
        )
        .map_err(sqlite_to_store_error)?;
    }
    effect.secure_delete_during = during;
    Ok(effect)
}

fn dispatch(conn: &Connection, request: HistoryRequest) -> Result<HistoryEffect> {
    match request {
        HistoryRequest::Record {
            query,
            filters_json,
            now_ms,
        } => dispatch_record(conn, &query, &filters_json, now_ms),
        HistoryRequest::Delete { id } => dispatch_delete(conn, id),
        HistoryRequest::Clear => dispatch_clear(conn),
        HistoryRequest::SetEnabled { enabled, fail } => dispatch_set_enabled(conn, enabled, fail),
        HistoryRequest::Retain { now_ms } => dispatch_retain(conn, now_ms),
        HistoryRequest::ProbeSecureDelete => Ok(HistoryEffect::empty(false)),
    }
}

fn dispatch_record(
    conn: &Connection,
    query: &str,
    filters_json: &str,
    now_ms: i64,
) -> Result<HistoryEffect> {
    let gate = read_gate(conn)?;
    if gate != Gate::On {
        let mut effect = HistoryEffect::empty(false);
        effect.remaining = count_rows(conn)?;
        return Ok(effect);
    }
    conn.execute(
        "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, ?2, ?3)",
        params![query, filters_json, now_ms],
    )
    .map_err(sqlite_to_store_error)?;
    let id = conn.last_insert_rowid();
    let mut deleted =
        overwrite_and_delete(conn, &duplicate_ids_for(conn, query, filters_json, id)?)?;
    deleted += overwrite_and_delete(conn, &aged_ids(conn, now_ms)?)?;
    deleted += overwrite_and_delete(conn, &cap_ids(conn, Some(id))?)?;
    let remaining = count_rows(conn)?;
    Ok(HistoryEffect {
        id: Some(id),
        deleted,
        remaining,
        enabled: true,
        wrote: true,
        secure_delete_during: 0,
        secure_delete_after: 0,
        checkpoint: if deleted > 0 {
            Checkpoint::Truncate
        } else {
            Checkpoint::None
        },
    })
}

fn dispatch_delete(conn: &Connection, id: i64) -> Result<HistoryEffect> {
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM search_history WHERE id = ?1",
            params![id],
            |_| Ok(true),
        )
        .optional()
        .map_err(sqlite_to_store_error)?
        .unwrap_or(false);
    if !exists {
        let mut effect = HistoryEffect::empty(read_gate(conn)? == Gate::On);
        effect.remaining = count_rows(conn)?;
        return Ok(effect);
    }
    let deleted = overwrite_and_delete(conn, &[id])?;
    Ok(HistoryEffect {
        id: None,
        deleted,
        remaining: count_rows(conn)?,
        enabled: read_gate(conn)? == Gate::On,
        wrote: true,
        secure_delete_during: 0,
        secure_delete_after: 0,
        checkpoint: Checkpoint::Truncate,
    })
}

fn dispatch_clear(conn: &Connection) -> Result<HistoryEffect> {
    let ids = all_ids(conn)?;
    if ids.is_empty() {
        let mut effect = HistoryEffect::empty(read_gate(conn)? == Gate::On);
        effect.remaining = 0;
        return Ok(effect);
    }
    let deleted = overwrite_and_delete(conn, &ids)?;
    Ok(HistoryEffect {
        id: None,
        deleted,
        remaining: 0,
        enabled: read_gate(conn)? == Gate::On,
        wrote: true,
        secure_delete_during: 0,
        secure_delete_after: 0,
        checkpoint: Checkpoint::Truncate,
    })
}

fn dispatch_set_enabled(conn: &Connection, enabled: bool, fail: bool) -> Result<HistoryEffect> {
    set_setting(conn, HISTORY_ENABLED_KEY, if enabled { "1" } else { "0" })?;
    let deleted = if enabled {
        0
    } else {
        let ids = all_ids(conn)?;
        overwrite_and_delete(conn, &ids)?
    };
    if fail {
        return Err(StoreError::Io(std::io::ErrorKind::Other));
    }
    Ok(HistoryEffect {
        id: None,
        deleted,
        remaining: count_rows(conn)?,
        enabled,
        wrote: true,
        secure_delete_during: 0,
        secure_delete_after: 0,
        checkpoint: if deleted > 0 {
            Checkpoint::Truncate
        } else {
            Checkpoint::None
        },
    })
}

fn dispatch_retain(conn: &Connection, now_ms: i64) -> Result<HistoryEffect> {
    let gate = read_gate(conn)?;
    let mut deleted = 0u64;
    match gate {
        Gate::Off => {
            deleted = overwrite_and_delete(conn, &all_ids(conn)?)?;
        }
        Gate::On | Gate::Unknown => {
            deleted += overwrite_and_delete(conn, &malformed_ids(conn)?)?;
            deleted += overwrite_and_delete(conn, &all_duplicate_ids(conn)?)?;
            deleted += overwrite_and_delete(conn, &aged_ids(conn, now_ms)?)?;
            deleted += overwrite_and_delete(conn, &cap_ids(conn, None)?)?;
        }
    }
    Ok(HistoryEffect {
        id: None,
        deleted,
        remaining: count_rows(conn)?,
        enabled: gate == Gate::On,
        wrote: deleted > 0,
        secure_delete_during: 0,
        secure_delete_after: 0,
        checkpoint: if deleted > 0 {
            Checkpoint::Truncate
        } else {
            Checkpoint::None
        },
    })
}

fn read_gate(conn: &Connection) -> Result<Gate> {
    Ok(gate_of(get_setting(conn, HISTORY_ENABLED_KEY)?.as_deref()))
}

fn count_rows(conn: &Connection) -> Result<u64> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM search_history", [], |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    Ok(u64::try_from(count).unwrap_or(0))
}

fn all_ids(conn: &Connection) -> Result<Vec<i64>> {
    collect_ids(conn, "SELECT id FROM search_history ORDER BY id ASC", [])
}

fn duplicate_ids_for(
    conn: &Connection,
    query: &str,
    filters_json: &str,
    keep_id: i64,
) -> Result<Vec<i64>> {
    collect_ids(
        conn,
        "SELECT id FROM search_history
         WHERE query = ?1 AND filters_json = ?2 AND id != ?3
         ORDER BY id ASC",
        params![query, filters_json, keep_id],
    )
}

fn all_duplicate_ids(conn: &Connection) -> Result<Vec<i64>> {
    let mut statement = conn
        .prepare(
            "SELECT id, query, filters_json
             FROM search_history
             ORDER BY recorded_at_ms DESC, id DESC",
        )
        .map_err(sqlite_to_store_error)?;
    let mut seen = std::collections::HashSet::new();
    let mut duplicates = Vec::new();
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sqlite_to_store_error)?;
    for row in rows {
        let (id, query, filters_json) = row.map_err(sqlite_to_store_error)?;
        if !seen.insert((query, filters_json)) {
            duplicates.push(id);
        }
    }
    duplicates.sort_unstable();
    Ok(duplicates)
}

fn aged_ids(conn: &Connection, now_ms: i64) -> Result<Vec<i64>> {
    let cutoff = now_ms.saturating_sub(max_age_ms());
    collect_ids(
        conn,
        "SELECT id FROM search_history
         WHERE typeof(recorded_at_ms) = 'integer' AND recorded_at_ms < ?1
         ORDER BY id ASC",
        params![cutoff],
    )
}

fn cap_ids(conn: &Connection, keep: Option<i64>) -> Result<Vec<i64>> {
    let count = count_rows(conn)?;
    if count <= SEARCH_HISTORY_MAX_ENTRIES {
        return Ok(Vec::new());
    }
    let extra = i64::try_from(count - SEARCH_HISTORY_MAX_ENTRIES).unwrap_or(i64::MAX);
    let keep = keep.unwrap_or(0);
    collect_ids(
        conn,
        "SELECT id FROM search_history
         WHERE id != ?1
         ORDER BY recorded_at_ms ASC, id ASC
         LIMIT ?2",
        params![keep, extra],
    )
}

fn collect_ids(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Vec<i64>> {
    let mut statement = conn.prepare(sql).map_err(sqlite_to_store_error)?;
    let ids = statement
        .query_map(params, |row| row.get(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<i64>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(ids)
}

fn malformed_ids(conn: &Connection) -> Result<Vec<i64>> {
    let mut statement = conn
        .prepare(
            "SELECT id, filters_json, typeof(recorded_at_ms), recorded_at_ms
             FROM search_history",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut ids = Vec::new();
    for (id, filters, type_name) in rows {
        if type_name != "integer" || decode_history_filter(&filters).is_none() {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn overwrite_and_delete(conn: &Connection, ids: &[i64]) -> Result<u64> {
    if ids.is_empty() {
        return Ok(0);
    }
    let mut update = conn
        .prepare(
            "UPDATE search_history
             SET query = hex(zeroblob(length(query))),
                 filters_json = hex(zeroblob(length(filters_json)))
             WHERE id = ?1",
        )
        .map_err(sqlite_to_store_error)?;
    let mut delete = conn
        .prepare("DELETE FROM search_history WHERE id = ?1")
        .map_err(sqlite_to_store_error)?;
    for id in ids {
        update.execute(params![id]).map_err(sqlite_to_store_error)?;
        delete.execute(params![id]).map_err(sqlite_to_store_error)?;
    }
    Ok(u64::try_from(ids.len()).unwrap_or(u64::MAX))
}

/// Longest time that a checkpoint waits for readers, and the time between two
/// tries.
const CHECKPOINT_WAIT: Duration = Duration::from_secs(25);
const CHECKPOINT_RETRY: Duration = Duration::from_millis(20);

/// Truncate the WAL, waiting for readers until `stop` (SPEC-0002-R55,
/// SPEC-0006-R68).
pub(crate) fn checkpoint_truncate(conn: &Connection, stop: &dyn Fn() -> bool) {
    let until = Instant::now() + CHECKPOINT_WAIT;
    while try_checkpoint(conn).is_ok_and(|done| !done) && !stop() && Instant::now() < until {
        std::thread::sleep(CHECKPOINT_RETRY);
    }
}

/// One `TRUNCATE` checkpoint attempt for the idle clean stamp (ADR-0095).
///
/// Returns `true` only when SQLite reported no busy reader/writer, so the
/// caller may write a stamp only for a file state that is truly quiescent.
pub(crate) fn checkpoint_truncate_once(conn: &Connection) -> bool {
    try_checkpoint(conn).unwrap_or(false)
}

/// `false` while a reader or another writer is in the way.
fn try_checkpoint(conn: &Connection) -> rusqlite::Result<bool> {
    // Fail fast instead of holding the writer thread for the 5 s busy timeout
    // when a search snapshot is active; the caller tries again.
    let previous: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .unwrap_or(5_000);
    let _ = conn.execute_batch("PRAGMA busy_timeout=0;");
    let busy = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    });
    let _ = conn.execute_batch(&format!("PRAGMA busy_timeout={previous};"));
    busy.map(|busy| busy == 0)
}

/// Rewrite only the history table after a deletion.
///
/// `secure_delete` zeroes the deleted row and every page freed by dropping the
/// old table. Rebuilding this small table therefore removes the byte image
/// without vacuuming the whole corpus database (the old shutdown path did).
pub(crate) fn rebuild_storage(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA secure_delete = ON;")
        .map_err(sqlite_to_store_error)?;
    let result = conn
        .execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE search_history_compact (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               query TEXT NOT NULL,
               filters_json TEXT NOT NULL,
               recorded_at_ms INTEGER NOT NULL
             );
             INSERT INTO search_history_compact(id, query, filters_json, recorded_at_ms)
               SELECT id, query, filters_json, recorded_at_ms FROM search_history;
             DROP TABLE search_history;
             ALTER TABLE search_history_compact RENAME TO search_history;
             CREATE INDEX idx_search_history_recorded_at
               ON search_history(recorded_at_ms, id);
             DELETE FROM store_meta WHERE key = 'history_rebuild_due';
             COMMIT;",
        )
        .map_err(sqlite_to_store_error);
    if result.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    let _ = conn.execute_batch("PRAGMA secure_delete = OFF;");
    result
}

/// Whether a deletion still has to be followed by [`rebuild_storage`].
fn rebuild_due(conn: &Connection) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM store_meta WHERE key = ?1)",
        [REBUILD_DUE_KEY],
        |row| row.get(0),
    )
    .map_err(sqlite_to_store_error)
}

/// Age, cap, malformed-row, and disabled-key retention before the writer starts.
/// Returns whether [`rebuild_storage`] is due, now or since an earlier exit.
pub(crate) fn retain_on_open(conn: &Connection) -> Result<bool> {
    if FAIL_OPEN.with(|cell| cell.replace(false)) {
        return Err(StoreError::Io(std::io::ErrorKind::Other));
    }
    let started = std::time::Instant::now();
    let span = tracing::info_span!(
        "history.retain",
        deleted = 0u64,
        remaining = 0u64,
        enabled = false,
        duration_ns = 0u64,
    );
    let _entered = span.enter();
    let effect = execute(
        conn,
        HistoryRequest::Retain {
            now_ms: history_now_ms(),
        },
        &|| false,
    )?;
    span.record("deleted", effect.deleted);
    span.record("remaining", effect.remaining);
    span.record("enabled", effect.enabled);
    span.record(
        "duration_ns",
        u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
    );
    rebuild_due(conn)
}

struct Handle {
    writer: WriterHandle,
    readers: Arc<crate::reader::ReaderPool>,
}

/// Removes the registry entry when the last [`crate::Store`] clone drops.
///
/// It must not live inside `StoreInner`: the writer thread holds that `Arc`
/// and would keep a sender clone alive, so the thread would never exit.
pub(crate) struct RegistryGuard {
    key: PathBuf,
    readers: Arc<crate::reader::ReaderPool>,
}

impl Drop for RegistryGuard {
    fn drop(&mut self) {
        let mut open = registry();
        // The entry can be that of a store that was opened after this one.
        if open
            .get(&self.key)
            .is_some_and(|handle| Arc::ptr_eq(&handle.readers, &self.readers))
        {
            open.remove(&self.key);
        }
    }
}

static REGISTRY: LazyLock<Mutex<HashMap<PathBuf, Handle>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn registry() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Handle>> {
    REGISTRY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn canonical_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Remember the open store so the engine can reach the single writer.
pub(crate) fn install(
    inner: &StoreInner,
    writer: &WriterHandle,
    db_path: &Path,
) -> Arc<RegistryGuard> {
    let key = canonical_key(db_path);
    let readers = Arc::clone(&inner.readers);
    registry().insert(
        key.clone(),
        Handle {
            writer: writer.clone(),
            readers: Arc::clone(&readers),
        },
    );
    Arc::new(RegistryGuard { key, readers })
}

fn lookup(db_path: &Path) -> Result<(WriterHandle, Arc<crate::reader::ReaderPool>)> {
    let map = registry();
    let handle = map
        .get(&canonical_key(db_path))
        .ok_or(StoreError::WriterClosed)?;
    Ok((handle.writer.clone(), Arc::clone(&handle.readers)))
}

fn submit(db_path: &Path, request: HistoryRequest) -> Result<HistoryEffect> {
    let (writer, _readers) = lookup(db_path)?;
    let (sender, receiver) = std::sync::mpsc::channel();
    writer
        .sender
        .send(StoreMessage::History {
            request,
            reply: sender,
        })
        .map_err(|_| StoreError::WriterClosed)?;
    receiver.recv().map_err(|_| StoreError::WriterClosed)?
}

fn with_reader<T>(db_path: &Path, body: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let (_writer, readers) = lookup(db_path)?;
    let connection = readers.acquire()?;
    let result = body(&connection);
    readers.release(connection);
    result
}

/// Insert one history row when history is enabled.
///
/// Whitespace queries write nothing. The enabled flag is checked again inside
/// the writer transaction.
///
/// # Errors
///
/// A typed store failure. A disabled or unknown flag is `Ok(None)`.
pub struct RecordedHistory {
    /// New id when a row was inserted.
    pub id: Option<i64>,
    /// Rows removed by retention in the same transaction.
    pub deleted: u64,
    /// Rows remaining after the transaction.
    pub remaining: u64,
}

pub fn record_history(
    db_path: &Path,
    query: &str,
    filters_json: &str,
    now_ms: i64,
) -> Result<RecordedHistory> {
    if query.trim().is_empty() {
        return Ok(RecordedHistory {
            id: None,
            deleted: 0,
            remaining: 0,
        });
    }
    let effect = submit(
        db_path,
        HistoryRequest::Record {
            query: query.to_string(),
            filters_json: filters_json.to_string(),
            now_ms,
        },
    )?;
    Ok(RecordedHistory {
        id: effect.id.filter(|_| effect.wrote),
        deleted: effect.deleted,
        remaining: effect.remaining,
    })
}

/// Well-formed rows, newest first. Malformed rows are skipped, not deleted.
///
/// # Errors
///
/// A typed store read failure.
pub fn list_history(db_path: &Path) -> Result<Vec<StoredHistoryRow>> {
    with_reader(db_path, list_on)
}

fn list_on(conn: &Connection) -> Result<Vec<StoredHistoryRow>> {
    let mut statement = conn
        .prepare(
            "SELECT id, query, filters_json, recorded_at_ms, typeof(recorded_at_ms)
             FROM search_history
             ORDER BY recorded_at_ms DESC, id DESC",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], |row| {
            let type_name: String = row.get(4)?;
            let recorded = if type_name == "integer" {
                Some(row.get::<_, i64>(3)?)
            } else {
                None
            };
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                recorded,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut listed = Vec::new();
    for (id, query, filters_json, recorded_at_ms) in rows {
        let Some(recorded_at_ms) = recorded_at_ms else {
            continue;
        };
        if decode_history_filter(&filters_json).is_none() {
            continue;
        }
        listed.push(StoredHistoryRow {
            id,
            query,
            filters_json,
            recorded_at_ms,
        });
    }
    Ok(listed)
}

/// Delete one row. An unknown id deletes nothing else.
///
/// # Errors
///
/// A typed store failure.
pub fn delete_history(db_path: &Path, id: i64) -> Result<u64> {
    Ok(submit(db_path, HistoryRequest::Delete { id })?.deleted)
}

/// `secure_delete` observed during a real delete, and the value after it.
#[doc(hidden)]
pub fn delete_history_secure_delete_sample(db_path: &Path, id: i64) -> Result<(i64, i64)> {
    let effect = submit(db_path, HistoryRequest::Delete { id })?;
    Ok((effect.secure_delete_during, effect.secure_delete_after))
}

/// Delete every history row. The enabled flag is unchanged.
///
/// # Errors
///
/// A typed store failure.
pub fn clear_history(db_path: &Path) -> Result<u64> {
    Ok(submit(db_path, HistoryRequest::Clear)?.deleted)
}

/// `true` only when the key is absent or `1`.
///
/// # Errors
///
/// A typed store read failure.
pub fn history_enabled(db_path: &Path) -> Result<bool> {
    Ok(matches!(history_gate(db_path)?, Gate::On))
}

/// The raw `search.history.enabled` value, if the row exists.
///
/// # Errors
///
/// A typed store read failure.
#[doc(hidden)]
pub fn history_setting(db_path: &Path) -> Result<Option<String>> {
    with_reader(db_path, |conn| get_setting(conn, HISTORY_ENABLED_KEY))
}

fn history_gate(db_path: &Path) -> Result<Gate> {
    Ok(gate_of(history_setting(db_path)?.as_deref()))
}

/// Store `1` or `0`. `false` also deletes every row in the same transaction.
///
/// # Errors
///
/// A typed store failure. A test fail point rolls the transaction back.
pub fn set_history_enabled(db_path: &Path, enabled: bool) -> Result<()> {
    let fail = FAIL_WRITE.with(|cell| cell.replace(false));
    submit(db_path, HistoryRequest::SetEnabled { enabled, fail })?;
    Ok(())
}

/// Insert a raw row into `search_history` bypassing deduplication and
/// retention, so tests can seed pre-ADR-0080 duplicate rows before reopen.
#[doc(hidden)]
pub fn insert_raw_history_row_for_test(
    db_path: &Path,
    query: &str,
    filters_json: &str,
    recorded_at_ms: i64,
) -> Result<()> {
    let conn = Connection::open(db_path).map_err(sqlite_to_store_error)?;
    conn.execute(
        "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, ?2, ?3)",
        params![query, filters_json, recorded_at_ms],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Write the settings key without deleting history rows.
#[doc(hidden)]
pub fn set_history_setting_for_test(db_path: &Path, value: &str) -> Result<()> {
    let (writer, _readers) = lookup(db_path)?;
    writer
        .submit(crate::WriteCommand::Settings(vec![(
            HISTORY_ENABLED_KEY.to_string(),
            value.to_string(),
        )]))?
        .wait()?;
    Ok(())
}

/// `PRAGMA secure_delete` on the writer connection, outside a history delete.
#[doc(hidden)]
pub fn history_secure_delete_probe(db_path: &Path) -> Result<i64> {
    Ok(submit(db_path, HistoryRequest::ProbeSecureDelete)?.secure_delete_during)
}

/// Column names of `search_history`, in order.
#[doc(hidden)]
pub fn history_columns(db_path: &Path) -> Result<Vec<String>> {
    with_reader(db_path, |conn| {
        let mut statement = conn
            .prepare("PRAGMA table_info(search_history)")
            .map_err(sqlite_to_store_error)?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?;
        Ok(names)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Store, StoreConfig, StoreError, VolumeDiskSpace};
    use rusqlite::params;
    use seeky_core::{FolderFilter, MetadataFilter};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    struct Hooks;
    impl Drop for Hooks {
        fn drop(&mut self) {
            clear_history_test_hooks();
        }
    }

    fn age_ms() -> i64 {
        i64::try_from(SEARCH_HISTORY_MAX_AGE.as_millis()).unwrap()
    }

    fn open_dir(dir: &Path) -> Store {
        let hooks = crate::TestHooks {
            // A disk that stalls for longer than the shipped 5 s must not turn
            // an exit that ends into one that does not.
            stop_limit: Some(Duration::from_secs(60)),
            ..crate::TestHooks::default()
        };
        Store::open_with(
            StoreConfig::new(dir),
            Arc::new(VolumeDiskSpace::new(dir)),
            hooks,
        )
        .unwrap()
    }

    fn fresh() -> (tempfile::TempDir, Store, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let store = open_dir(dir.path());
        let db = dir.path().join("seeky.db");
        (dir, store, db)
    }

    fn absent(dir: &Path, needle: &str) {
        assert!(needle.len() >= 16, "{needle}");
        for name in ["seeky.db", "seeky.db-wal", "seeky.db-shm"] {
            let path = dir.join(name);
            if let Ok(bytes) = std::fs::read(&path) {
                let found = bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes());
                assert!(!found, "{name} still contains {needle}");
            }
        }
    }

    // SPEC-0002-R51
    #[test]
    fn canonical_filter_json_is_stable_and_round_trips() {
        let _hooks = Hooks;
        let empty = MetadataFilter::default();
        let encoded = canonical_history_filter(&empty).unwrap();
        assert_eq!(encoded, empty_history_filter_json());
        assert_eq!(decode_history_filter(&encoded), Some(empty));
        let filter = MetadataFilter {
            extensions: vec!["PDF".into(), "txt".into(), "pdf".into()],
            modified_after_ns: Some(1_700_000_000_000_000_000),
            modified_before_ns: None,
            folder: Some(FolderFilter {
                root_id: "root-1".into(),
                relative_prefix: "docs/".into(),
            }),
            min_bytes: None,
            max_bytes: Some(u64::try_from(i64::MAX).unwrap()),
        };
        let encoded = canonical_history_filter(&filter).unwrap();
        assert_eq!(
            encoded,
            concat!(
                r#"{"extensions":["pdf","txt"],"modified_after_ns":1700000000000000000,"#,
                r#""modified_before_ns":null,"folder":{"root_id":"root-1","relative_prefix":"docs/"},"#,
                r#""min_bytes":null,"max_bytes":9223372036854775807}"#,
            )
        );
        assert!(!encoded.contains(' '));
        assert!(!encoded.ends_with('\n'));
        let decoded = decode_history_filter(&encoded).unwrap();
        assert_eq!(canonical_history_filter(&decoded).unwrap(), encoded);
        assert_eq!(
            decoded.extensions,
            vec!["pdf".to_string(), "txt".to_string()]
        );
    }

    // SPEC-0002-R50
    #[test]
    fn fresh_database_includes_search_history() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        assert_eq!(
            history_columns(&db).unwrap(),
            vec![
                "id".to_string(),
                "query".to_string(),
                "filters_json".to_string(),
                "recorded_at_ms".to_string()
            ]
        );
    }

    // SPEC-0002-R50
    #[test]
    fn history_table_has_no_generation_foreign_key() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'search_history'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!sql.to_ascii_lowercase().contains("references"));
        let fks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_foreign_key_list('search_history')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(fks, 0);
        drop(dir);
    }

    // SPEC-0002-R50
    #[test]
    fn history_migration_adds_only_search_history() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        // Schema v11 creates `search_history` with the rest of the schema; the
        // table and its index are present and reopening runs no DDL.
        let conn = rusqlite::Connection::open(&db).unwrap();
        let tables = names(&conn, "table");
        assert!(tables.contains("search_history"));
        assert!(tables.contains("ocr_files") && tables.contains("ocr_pages"));
        let indexes = names(&conn, "index");
        assert!(indexes.contains("idx_search_history_recorded_at"));
        let before_sql = schema_sql(&conn);
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version as u32, crate::LATEST_SCHEMA_VERSION);
        drop(conn);
        let store = open_dir(dir.path());
        store.shutdown().unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        for (name, sql) in before_sql {
            let now = schema_sql(&conn);
            assert_eq!(now.get(&name), Some(&sql), "{name}");
        }
    }

    // SPEC-0002-R50
    #[test]
    fn history_migration_leaves_existing_rows_unchanged() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO settings(key, value) VALUES ('migration-sentinel', 'kept-7f3a9c2e')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO roots(id, path, created_at, watch_enabled) VALUES ('root-keep', 'C:/kept', 7, 1)",
                [],
            )
            .unwrap();
        }
        let before_settings = dump_pairs(&db, "SELECT key, value FROM settings ORDER BY key");
        let before_roots = dump_pairs(&db, "SELECT id, path FROM roots ORDER BY id");
        let store = open_dir(dir.path());
        store.shutdown().unwrap();
        assert_eq!(
            dump_pairs(&db, "SELECT key, value FROM settings ORDER BY key"),
            before_settings
        );
        assert_eq!(
            dump_pairs(&db, "SELECT id, path FROM roots ORDER BY id"),
            before_roots
        );
    }

    // SPEC-0002-R50
    #[test]
    fn current_history_schema_open_runs_no_ddl() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        let before = schema_version(&db);
        let store = open_dir(dir.path());
        store.shutdown().unwrap();
        assert_eq!(schema_version(&db), before);
    }

    // SPEC-0002-R50
    #[test]
    fn newer_than_history_schema_is_refused_without_writes() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        let found = crate::LATEST_SCHEMA_VERSION + 1;
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(&format!("PRAGMA user_version = {found}"))
            .unwrap();
        let before = schema_version(&db);
        let error = Store::open(
            StoreConfig::new(dir.path()),
            Arc::new(VolumeDiskSpace::new(dir.path())),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            StoreError::SchemaTooNew {
                found: got,
                supported
            } if got == found && supported == crate::LATEST_SCHEMA_VERSION
        ));
        assert_eq!(schema_version(&db), before);
        let version: i64 = rusqlite::Connection::open(&db)
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version as u32, found);
    }

    fn schema_version(db: &Path) -> i64 {
        rusqlite::Connection::open(db)
            .unwrap()
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap()
    }

    fn names(conn: &rusqlite::Connection, kind: &str) -> BTreeSet<String> {
        let mut statement = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = ?1 AND name NOT LIKE 'sqlite_%'")
            .unwrap();
        statement
            .query_map(params![kind], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn schema_sql(conn: &rusqlite::Connection) -> std::collections::BTreeMap<String, String> {
        let mut statement = conn
            .prepare(
                "SELECT name, sql FROM sqlite_master
                 WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'
                   AND name != 'search_history'
                   AND name != 'idx_search_history_recorded_at'",
            )
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn dump_pairs(db: &Path, sql: &str) -> Vec<(String, String)> {
        let conn = rusqlite::Connection::open(db).unwrap();
        let mut statement = conn.prepare(sql).unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    // SPEC-0002-R51
    #[test]
    fn record_stores_exact_query_and_canonical_filters() {
        let _hooks = Hooks;
        let (dir, _store, db) = fresh();
        let filter = MetadataFilter {
            extensions: vec!["PDF".into(), "txt".into()],
            ..MetadataFilter::default()
        };
        let json = canonical_history_filter(&filter).unwrap();
        let recorded = record_history(&db, "  Keep CASE", &json, 50).unwrap();
        assert!(recorded.id.is_some());
        let rows = list_history(&db).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].query, "  Keep CASE");
        assert_eq!(rows[0].filters_json, json);
        assert_eq!(rows[0].recorded_at_ms, 50);
        assert_eq!(
            history_columns(&db).unwrap(),
            vec![
                "id".to_string(),
                "query".to_string(),
                "filters_json".to_string(),
                "recorded_at_ms".to_string()
            ]
        );
        drop(dir);
    }

    // SPEC-0002-R51
    #[test]
    fn record_preserves_unicode_and_internal_whitespace() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        let query = "  Café\tReunião  ";
        record_history(&db, query, empty_history_filter_json(), 1).unwrap();
        assert_eq!(list_history(&db).unwrap()[0].query, query);
    }

    // SPEC-0002-R51
    #[test]
    fn record_stores_utc_millis_from_the_injected_clock() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        set_history_clock_for_test(Some(1_700_000_000_123));
        let now = history_now_ms();
        record_history(
            &db,
            "clock-query-7f3a9c2e",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        assert_eq!(
            list_history(&db).unwrap()[0].recorded_at_ms,
            1_700_000_000_123
        );
    }

    // SPEC-0002-R51
    #[test]
    fn record_does_not_store_results_ids_snippets_or_paths() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        let path = "C:/secret/results/doc.txt";
        record_history(&db, "plain-query-7f3a9c2e", empty_history_filter_json(), 1).unwrap();
        let row = &list_history(&db).unwrap()[0];
        assert!(!row.query.contains(path));
        assert!(!row.filters_json.contains(path));
        assert!(!row.filters_json.contains("snippet"));
        assert_eq!(history_columns(&db).unwrap().len(), 4);
    }

    // SPEC-0002-R51
    #[test]
    fn history_stores_folder_prefix_not_an_absolute_path() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        let absolute = "C:/corpus/secret-folder";
        let filter = MetadataFilter {
            folder: Some(FolderFilter {
                root_id: "root-1".into(),
                relative_prefix: "docs/".into(),
            }),
            extensions: vec!["pdf".into()],
            ..MetadataFilter::default()
        };
        let json = canonical_history_filter(&filter).unwrap();
        record_history(&db, "folder-query-7f3a9c2e", &json, 1).unwrap();
        let stored = list_history(&db).unwrap()[0].filters_json.clone();
        assert_eq!(
            stored,
            r#"{"extensions":["pdf"],"modified_after_ns":null,"modified_before_ns":null,"folder":{"root_id":"root-1","relative_prefix":"docs/"},"min_bytes":null,"max_bytes":null}"#
        );
        assert!(!stored.contains(absolute));
        assert!(!stored.contains("secret-folder"));
    }

    // SPEC-0002-R51
    #[test]
    fn malformed_history_row_is_not_listed_and_is_removed_on_open() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        let now = history_now_ms();
        record_history(
            &db,
            "good-query-7f3a9c2e1b84",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        record_history(&db, "bad-json-query-7f3a9c2e1b", "not-json", now).unwrap();
        let listed = list_history(&db).unwrap();
        assert!(listed.iter().all(|row| row.query.starts_with("good")));
        let count_before = raw_count(&db);
        assert_eq!(list_history(&db).unwrap().len(), listed.len());
        assert_eq!(raw_count(&db), count_before, "list must not delete");
        store.shutdown().unwrap();
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, ?2, ?3)",
                params!["bad-time-query-7f3a9c2e1b", empty_history_filter_json(), "nope"],
            )
            .unwrap();
        }
        let store = open_dir(dir.path());
        let listed = list_history(&db).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].query, "good-query-7f3a9c2e1b84");
        store.shutdown().unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        let bad: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM search_history WHERE query LIKE 'bad-%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(bad, 0);
    }

    fn raw_count(db: &Path) -> i64 {
        rusqlite::Connection::open(db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM search_history", [], |row| row.get(0))
            .unwrap()
    }

    // SPEC-0002-R52
    #[test]
    fn whitespace_only_query_is_not_stored() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        for query in ["", " ", "\t", "\n", "\u{00A0}", "\u{3000}", " \t\n"] {
            let recorded = record_history(&db, query, empty_history_filter_json(), 1).unwrap();
            assert!(recorded.id.is_none());
        }
        assert!(list_history(&db).unwrap().is_empty());
    }

    // SPEC-0002-R54
    #[test]
    fn retention_limits_are_fixed_constants() {
        let _hooks = Hooks;
        assert_eq!(
            SEARCH_HISTORY_MAX_AGE,
            Duration::from_secs(180 * 24 * 60 * 60)
        );
        assert_eq!(SEARCH_HISTORY_MAX_AGE.as_secs(), 180 * 86_400);
        assert_eq!(SEARCH_HISTORY_MAX_ENTRIES, 1_000);
        let (_dir, _store, db) = fresh();
        record_history(&db, "limits-query-7f3a9c2e", empty_history_filter_json(), 1).unwrap();
        let setting = history_setting(&db).unwrap();
        assert!(setting.is_none());
    }

    // SPEC-0002-R54
    #[test]
    fn entry_at_exactly_180_days_is_kept() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let exact = now - age_ms();
        let (_dir, _store, db) = fresh();
        record_history(
            &db,
            "exact-query-7f3a9c2e1b",
            empty_history_filter_json(),
            exact,
        )
        .unwrap();
        record_history(
            &db,
            "now-query-7f3a9c2e1b84",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        let rows = list_history(&db).unwrap();
        assert!(rows.iter().any(|row| row.recorded_at_ms == exact));
    }

    // SPEC-0002-R54
    #[test]
    fn entry_older_than_180_days_is_deleted_on_record_and_on_open() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let exact = now - age_ms();
        let older = exact - 1;
        let (dir, store, db) = fresh();
        record_history(
            &db,
            "older-query-7f3a9c2e1b",
            empty_history_filter_json(),
            older,
        )
        .unwrap();
        record_history(
            &db,
            "exact-query-7f3a9c2e1b",
            empty_history_filter_json(),
            exact,
        )
        .unwrap();
        record_history(
            &db,
            "now-query-7f3a9c2e1b84",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        let rows = list_history(&db).unwrap();
        assert!(rows.iter().all(|row| row.recorded_at_ms != older));
        assert!(rows.iter().any(|row| row.recorded_at_ms == exact));
        store.shutdown().unwrap();
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, ?2, ?3)",
                params!["reopen-old-7f3a9c2e1b84", empty_history_filter_json(), older],
            )
            .unwrap();
        set_history_clock_for_test(Some(now));
        let store = open_dir(dir.path());
        let rows = list_history(&db).unwrap();
        assert!(
            rows.iter()
                .all(|row| row.query != "reopen-old-7f3a9c2e1b84")
        );
        assert!(rows.iter().any(|row| row.recorded_at_ms == exact));
        drop(store);
    }

    // SPEC-0002-R54
    #[test]
    fn one_thousand_first_entry_drops_the_oldest() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        seed(
            &db,
            SEARCH_HISTORY_MAX_ENTRIES,
            now,
            "cap-sentinel-7f3a9c2e1b",
        );
        set_history_clock_for_test(Some(now));
        let store = open_dir(dir.path());
        assert_eq!(
            list_history(&db).unwrap().len() as u64,
            SEARCH_HISTORY_MAX_ENTRIES
        );
        record_history(
            &db,
            "newest-query-7f3a9c2e1b",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        let rows = list_history(&db).unwrap();
        assert_eq!(rows.len() as u64, SEARCH_HISTORY_MAX_ENTRIES);
        assert!(
            rows.iter()
                .all(|row| row.query != "cap-sentinel-7f3a9c2e1b")
        );
        assert!(
            rows.iter()
                .any(|row| row.query == "newest-query-7f3a9c2e1b")
        );
        drop(store);
    }

    // SPEC-0002-R54
    #[test]
    fn inserting_record_keeps_the_new_row() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        seed(&db, SEARCH_HISTORY_MAX_ENTRIES, now, "seed-row");
        set_history_clock_for_test(Some(now));
        let _store = open_dir(dir.path());
        let day = 86_400 * 1_000;
        let recorded = record_history(
            &db,
            "kept-new-row-7f3a9c2e1b",
            empty_history_filter_json(),
            now - day,
        )
        .unwrap();
        let rows = list_history(&db).unwrap();
        assert_eq!(rows.len() as u64, SEARCH_HISTORY_MAX_ENTRIES);
        assert!(rows.iter().any(|row| Some(row.id) == recorded.id));
    }

    fn seed(db: &Path, count: u64, now: i64, oldest_query: &str) {
        let conn = rusqlite::Connection::open(db).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        for index in 0..count {
            let query = if index == 0 {
                oldest_query.to_string()
            } else {
                format!("seed-row-{index}")
            };
            tx.execute(
                "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, ?2, ?3)",
                params![query, empty_history_filter_json(), now],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }

    // SPEC-0002-R54
    #[test]
    fn retention_runs_on_open_without_a_caller_write() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let (dir, store, db) = fresh();
        record_history(
            &db,
            "stale-on-open-7f3a9c2e",
            empty_history_filter_json(),
            now - age_ms() - 5,
        )
        .unwrap();
        store.shutdown().unwrap();
        set_history_clock_for_test(Some(now));
        let store = open_dir(dir.path());
        assert!(list_history(&db).unwrap().is_empty());
        drop(store);
    }

    // SPEC-0002-R54
    #[test]
    fn retention_never_exceeds_the_caps() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            let tx = conn.unchecked_transaction().unwrap();
            for index in 0..SEARCH_HISTORY_MAX_ENTRIES + 5 {
                let stamp = if index < 3 {
                    now - age_ms() - 10
                } else {
                    now - i64::try_from(index).unwrap()
                };
                tx.execute(
                    "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, ?2, ?3)",
                    params![format!("row-{index}"), empty_history_filter_json(), stamp],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        set_history_clock_for_test(Some(now));
        let store = open_dir(dir.path());
        assert_within(&db, now);
        record_history(
            &db,
            "extra-row-7f3a9c2e1b84",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        assert_within(&db, now);
        store.shutdown().unwrap();
        let store = open_dir(dir.path());
        assert_within(&db, now);
        drop(store);
    }

    fn assert_within(db: &Path, now: i64) {
        let rows = list_history(db).unwrap();
        assert!(rows.len() as u64 <= SEARCH_HISTORY_MAX_ENTRIES);
        let cutoff = now - age_ms();
        assert!(rows.iter().all(|row| row.recorded_at_ms >= cutoff));
        let mut seen = std::collections::HashSet::new();
        assert!(
            rows.iter()
                .all(|row| seen.insert((row.query.as_str(), row.filters_json.as_str()))),
            "history must not contain duplicate (query, filters_json) pairs"
        );
    }

    // SPEC-0002-R53, R55
    #[test]
    fn dedup_replaced_row_is_absent_from_the_store_files() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let needle = "dedup-sentinel-7f3a9c2e1b";
        let (dir, store, db) = fresh();
        let first = record_history(&db, needle, empty_history_filter_json(), now - 100)
            .unwrap()
            .id
            .unwrap();
        let second = record_history(&db, needle, empty_history_filter_json(), now - 50).unwrap();
        assert_eq!(second.deleted, 1);
        assert_eq!(second.remaining, 1);
        let second_id = second.id.unwrap();
        assert_ne!(first, second_id);
        let third = record_history(&db, needle, empty_history_filter_json(), now).unwrap();
        assert_eq!(third.deleted, 1);
        assert_eq!(third.remaining, 1);
        let third_id = third.id.unwrap();
        assert_ne!(second_id, third_id);
        // Deleting the single surviving row must leave zero copies of the
        // sentinel anywhere in the database or WAL files (proving the earlier
        // replaced rows were securely overwritten and deleted via R55).
        delete_history(&db, third_id).unwrap();
        store.shutdown().unwrap();
        absent(dir.path(), needle);
    }

    // SPEC-0002-R54, R55
    #[test]
    fn age_evicted_query_is_absent_from_the_store_files() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let needle = "age-sentinel-7f3a9c2e1b";
        let (dir, store, db) = fresh();
        record_history(&db, needle, empty_history_filter_json(), now - age_ms() - 1).unwrap();
        record_history(
            &db,
            "keeper-query-7f3a9c2e",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        store.shutdown().unwrap();
        absent(dir.path(), needle);
    }

    // SPEC-0002-R54, R55
    #[test]
    fn cap_evicted_query_is_absent_from_the_store_files() {
        let _hooks = Hooks;
        let now = 2_000_000_000_000_i64;
        let needle = "cap-sentinel-7f3a9c2e1b";
        let (dir, store, db) = fresh();
        store.shutdown().unwrap();
        seed(&db, SEARCH_HISTORY_MAX_ENTRIES, now, needle);
        set_history_clock_for_test(Some(now));
        let store = open_dir(dir.path());
        record_history(
            &db,
            "cap-keeper-7f3a9c2e1b84",
            empty_history_filter_json(),
            now,
        )
        .unwrap();
        store.shutdown().unwrap();
        absent(dir.path(), needle);
    }

    // SPEC-0002-R55
    #[test]
    fn delete_one_removes_only_that_entry() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        let first = record_history(&db, "delete-me-7f3a9c2e1b", empty_history_filter_json(), 1)
            .unwrap()
            .id
            .unwrap();
        let second = record_history(&db, "keep-me-7f3a9c2e1b84", empty_history_filter_json(), 2)
            .unwrap()
            .id
            .unwrap();
        delete_history(&db, first).unwrap();
        let rows = list_history(&db).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, second);
    }

    // SPEC-0002-R55
    #[test]
    fn delete_unknown_id_is_idempotent() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        record_history(&db, "still-here-7f3a9c2e1b", empty_history_filter_json(), 1).unwrap();
        delete_history(&db, i64::MAX).unwrap();
        assert_eq!(list_history(&db).unwrap().len(), 1);
    }

    // SPEC-0002-R55
    #[test]
    fn clear_removes_every_entry() {
        let _hooks = Hooks;
        let (_dir, _store, db) = fresh();
        clear_history(&db).unwrap();
        record_history(&db, "clear-a-7f3a9c2e1b84", empty_history_filter_json(), 1).unwrap();
        record_history(&db, "clear-b-7f3a9c2e1b84", empty_history_filter_json(), 2).unwrap();
        clear_history(&db).unwrap();
        assert!(list_history(&db).unwrap().is_empty());
        assert!(history_enabled(&db).unwrap());
        clear_history(&db).unwrap();
    }

    // SPEC-0002-R55
    #[test]
    fn deleted_query_is_absent_from_the_store_files() {
        let _hooks = Hooks;
        let needle = "deleted-sentinel-7f3a9c";
        let (dir, store, db) = fresh();
        let id = record_history(&db, needle, empty_history_filter_json(), 1)
            .unwrap()
            .id
            .unwrap();
        let (during, after) = delete_history_secure_delete_sample(&db, id).unwrap();
        assert_eq!(during, 1);
        assert_eq!(after, 0);
        store.shutdown().unwrap();
        absent(dir.path(), needle);
    }

    // SPEC-0002-R55, SPEC-0006-R68: a kill and a reader both keep the exit from
    // removing the last traces; the next exit does it.
    #[test]
    fn history_rebuild_is_owed_until_it_is_done() {
        let _hooks = Hooks;
        let due = |db: &Path| rebuild_due(&Connection::open(db).unwrap()).unwrap();
        let needle = "owed-sentinel-7f3a9c2e";
        let (dir, store, db) = fresh();
        let record = || record_history(&db, needle, empty_history_filter_json(), 1).unwrap();
        delete_history(&db, record().id.unwrap()).unwrap();
        assert!(due(&db));
        store.simulate_crash_for_test().unwrap();
        let store = open_dir(dir.path());
        assert!(due(&db));
        store.shutdown().unwrap();
        assert!(!due(&db));
        absent(dir.path(), needle);

        let store = open_dir(dir.path());
        record();
        let reader = store.read().unwrap();
        let clearing = std::thread::spawn({
            let db = db.clone();
            move || clear_history(&db).map(|_| ())
        });
        // Once the rows are gone, the writer waits for the reader.
        let raw = Connection::open(&db).unwrap();
        while raw
            .query_row("SELECT COUNT(*) FROM search_history", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
            > 0
        {
            std::thread::yield_now();
        }
        drop(raw);
        let started = Instant::now();
        let outcome = store.shutdown_within(Duration::ZERO).unwrap();
        assert_eq!(outcome, crate::StoreShutdown::Stopped);
        assert!(started.elapsed() < CHECKPOINT_WAIT / 2);
        clearing.join().unwrap().unwrap();
        drop(reader);
        open_dir(dir.path()).shutdown().unwrap();
        assert!(!due(&db));
        absent(dir.path(), needle);
    }

    // A task that still ends can hold a store that was shut down. When it lets
    // go, the history of the store that was opened next goes on.
    #[test]
    fn a_store_that_ends_late_leaves_the_history_of_the_next_one() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        let held = store.clone();
        store.shutdown().unwrap();
        let next = open_dir(dir.path());
        drop(held);
        record_history(&db, "next-7f3a9c2e", empty_history_filter_json(), 1).unwrap();
        assert_eq!(list_history(&db).unwrap().len(), 1);
        next.shutdown().unwrap();
        assert!(matches!(list_history(&db), Err(StoreError::WriterClosed)));
    }

    // SPEC-0002-R55
    #[test]
    fn cleared_query_is_absent_from_the_store_files() {
        let _hooks = Hooks;
        let needle = "cleared-sentinel-7f3a9c";
        let (dir, store, db) = fresh();
        record_history(&db, needle, empty_history_filter_json(), 1).unwrap();
        clear_history(&db).unwrap();
        store.shutdown().unwrap();
        absent(dir.path(), needle);
    }

    // SPEC-0002-R55, R56
    #[test]
    fn open_path_wipe_query_is_absent_from_the_store_files() {
        let _hooks = Hooks;
        let needle = "wipe-sentinel-7f3a9c2e1";
        let (dir, store, db) = fresh();
        record_history(&db, needle, empty_history_filter_json(), 1).unwrap();
        set_history_setting_for_test(&db, "0").unwrap();
        assert_eq!(list_history(&db).unwrap().len(), 1);
        store.shutdown().unwrap();
        set_history_clock_for_test(Some(2_000_000_000_000));
        let store = open_dir(dir.path());
        assert!(list_history(&db).unwrap().is_empty());
        store.shutdown().unwrap();
        absent(dir.path(), needle);
    }

    // SPEC-0002-R55
    #[test]
    fn secure_delete_is_off_for_index_writes() {
        let _hooks = Hooks;
        let (_dir, store, db) = fresh();
        let id = record_history(&db, "secure-query-7f3a9c2e", empty_history_filter_json(), 1)
            .unwrap()
            .id
            .unwrap();
        let (during, after) = delete_history_secure_delete_sample(&db, id).unwrap();
        assert_eq!(during, 1, "history delete turns secure_delete on");
        assert_eq!(after, 0, "history delete turns secure_delete off");
        store
            .writer()
            .submit(crate::WriteCommand::Settings(vec![(
                "index-write".into(),
                "index-sentinel-7f3a".into(),
            )]))
            .unwrap()
            .wait()
            .unwrap();
        assert_eq!(history_secure_delete_probe(&db).unwrap(), 0);
    }

    // SPEC-0002-R57
    #[test]
    fn history_rows_survive_in_the_same_database_file() {
        let _hooks = Hooks;
        let (dir, store, db) = fresh();
        record_history(
            &db,
            "survives-7f3a9c2e1b84",
            empty_history_filter_json(),
            history_now_ms(),
        )
        .unwrap();
        store.shutdown().unwrap();
        let store = open_dir(dir.path());
        assert_eq!(list_history(&db).unwrap()[0].query, "survives-7f3a9c2e1b84");
        assert_eq!(db, dir.path().join("seeky.db"));
        drop(store);
    }

    // SPEC-0002-R57
    #[test]
    fn quarantine_does_not_copy_history_into_the_new_database() {
        let _hooks = Hooks;
        let needle = "quarantine-sentinel-7f3a";
        let (dir, store, db) = fresh();
        record_history(&db, needle, empty_history_filter_json(), 1).unwrap();
        let config = StoreConfig::new(dir.path());
        store.shutdown().unwrap();
        Store::quarantine_and_recreate(&config).unwrap();
        let quarantine = dir.path().join("quarantine");
        let mut found = false;
        for entry in std::fs::read_dir(&quarantine).unwrap() {
            let path = entry.unwrap().path();
            if let Ok(old) = std::fs::read(&path)
                && old
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            {
                found = true;
            }
        }
        assert!(found, "the quarantined file keeps its own history");
        let store = open_dir(dir.path());
        assert!(list_history(&db).unwrap().is_empty());
        store.shutdown().unwrap();
        let bytes = std::fs::read(&db).unwrap();
        assert!(
            !bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        );
    }
}
