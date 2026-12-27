//! Schema v11 DDL, `PRAGMA user_version` handling, and the initial store rows
//! (SPEC-0006 sections 4.2 and 5.5, ADR-0066).
//!
//! The newest schema is created for an empty database. Because Seeky has not
//! been released publicly, a non-empty pre-release database below v11 is
//! quarantined and recreated instead of migrated; a newer or unrecognized
//! database is refused without writing to it. The v11+ forward-migration
//! harness is kept for the first released schema change.

use crate::error::sqlite_to_store_error;
use crate::{Result, StoreError, now_secs, status_rows};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{ChannelId, GenerationId, GenerationRecipe, GenerationState};
use std::path::Path;

/// `user_version` at which the compact storage format exists (ADR-0066).
pub(crate) const COMPACT_STORAGE_SCHEMA: u32 = 11;

/// `user_version` at which `files.doc_context` exists (ADR-0077, SPEC-0006-R56).
pub(crate) const DOC_CONTEXT_SCHEMA: u32 = 12;

/// `user_version` at which `files.lossy_replacements` exists (ADR-0087, SPEC-0006-R58).
pub(crate) const LOSSY_REPLACEMENTS_SCHEMA: u32 = 13;

/// `user_version` at which the extraction recipe stamps exist
/// (`files.extract_format`, `files.extract_version`, `roots.extract_recipes`;
/// ADR-0091, SPEC-0006-R59).
pub(crate) const EXTRACT_RECIPE_SCHEMA: u32 = 14;

/// `user_version` at which the status rows exist (`file_semantic`,
/// `root_semantic`, `generations.counted_through`; ADR-0097, SPEC-0006-R63).
pub(crate) const STATUS_ROWS_SCHEMA: u32 = 15;

/// `user_version` at which a recognized page says from which version of its
/// file it was read (`ocr_pages.source_size`, `source_modified_ns`; ADR-0117,
/// SPEC-0006-R80).
pub(crate) const PAGE_VERSIONS_SCHEMA: u32 = 16;

/// Newest schema version this build writes.
pub(crate) const LATEST_SCHEMA: u32 = PAGE_VERSIONS_SCHEMA;

/// Logical version of the PoC schema (the file itself carries `user_version` 0).
pub(crate) const POC_SCHEMA: u32 = 1;

/// Default chunking key (ADR-0069): the as-built 1,200/200 character window
/// stays deployed until the chunking bake-off and the smoke gate authorize the
/// structure-aware switch.
pub(crate) const POC_CHUNKING_KEY: &str = "poc-v1";

/// Default chunker recipe (canonical JSON of the as-built character window).
/// The structure-aware recipes are benchmark profiles selected through
/// `SEEKY_CHUNK_PROFILE`; only the deployed recipe is recorded here.
pub(crate) const POC_CHUNKING_RECIPE: &str =
    r#"{"chunk_chars":1200,"chunker":"seeky-extract/chunk_text","overlap_chars":200,"version":1}"#;

/// Input-recipe version of the as-built embedding input (heading path + text).
pub(crate) const TEXT_INPUT_RECIPE_VERSION: u32 = 1;

/// What an opened database contains.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SchemaState {
    /// No user tables and `user_version` 0.
    Empty,
    /// A supported but older schema, with its logical version.
    Older(u32),
    /// The newest schema.
    Current,
    /// Newer than this binary.
    TooNew(u32),
    /// Non-empty and matching no known fingerprint.
    Unknown,
}

/// Full schema v11 DDL (SPEC-0006 §4.2, ADR-0066), except the per-instance
/// FTS5 tables which are created per lexical instance.
pub(crate) const SCHEMA_V11: &str = r#"
CREATE TABLE store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE roots (
  id TEXT PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL,
  watch_enabled INTEGER NOT NULL DEFAULT 1,
  exclusions TEXT,
  extract_recipes TEXT
);

CREATE TABLE files (
  id INTEGER PRIMARY KEY,
  doc_id TEXT NOT NULL UNIQUE,
  root_id TEXT NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  rel_path TEXT NOT NULL,
  path TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL,
  ext TEXT NOT NULL,
  file_class TEXT,
  size INTEGER NOT NULL,
  modified INTEGER NOT NULL,
  modified_ns INTEGER NOT NULL DEFAULT 0,
  file_key TEXT,
  content_hash BLOB,
  simhash INTEGER,
  language TEXT,
  doc_context TEXT,
  lossy_replacements INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'indexed',
  indexed_at INTEGER NOT NULL,
  extract_format TEXT,
  extract_version INTEGER,
  UNIQUE (root_id, rel_path)
);
CREATE INDEX idx_files_root ON files(root_id);
CREATE INDEX idx_files_extract_recipe ON files(root_id, extract_format, extract_version);
CREATE INDEX idx_files_ext ON files(ext);
CREATE INDEX idx_files_modified ON files(modified_ns);
CREATE INDEX idx_files_size ON files(size);
CREATE INDEX idx_files_indexed_at ON files(indexed_at);
CREATE INDEX idx_files_language ON files(language)
  WHERE language IS NOT NULL AND language != '';

CREATE TABLE chunkings (
  id INTEGER PRIMARY KEY,
  chunking_key TEXT NOT NULL UNIQUE,
  recipe TEXT NOT NULL
);

CREATE TABLE passages (
  id INTEGER PRIMARY KEY,
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  chunking_id INTEGER NOT NULL REFERENCES chunkings(id),
  ordinal INTEGER NOT NULL,
  text_zstd BLOB NOT NULL,
  start_offset INTEGER NOT NULL,
  end_offset INTEGER NOT NULL,
  page INTEGER,
  locator TEXT,
  heading_path TEXT,
  token_len INTEGER,
  text_hash BLOB,
  source TEXT NOT NULL DEFAULT 'extracted',
  UNIQUE (file_id, chunking_id, ordinal)
);
CREATE INDEX idx_passages_chunking ON passages(chunking_id, file_id);
CREATE INDEX idx_passages_text_hash ON passages(text_hash, file_id);
CREATE INDEX idx_passages_ordinal_zero ON passages(file_id) WHERE ordinal = 0;

CREATE TABLE visual_units (
  id INTEGER PRIMARY KEY,
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,
  kind TEXT NOT NULL,
  locator TEXT NOT NULL,
  width INTEGER,
  height INTEGER,
  content_hash BLOB NOT NULL,
  UNIQUE (file_id, ordinal)
);

CREATE TABLE channels (
  id TEXT PRIMARY KEY,
  modalities TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE generations (
  id INTEGER PRIMARY KEY,
  channel_id TEXT NOT NULL REFERENCES channels(id),
  state TEXT NOT NULL,
  recipe TEXT NOT NULL,
  recipe_key TEXT NOT NULL,
  space_key TEXT,
  chunking_id INTEGER REFERENCES chunkings(id),
  retained INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  promoted_at INTEGER,
  retired_at INTEGER
);
CREATE UNIQUE INDEX one_active_per_channel ON generations(channel_id) WHERE state = 'active';
CREATE UNIQUE INDEX one_building_per_channel ON generations(channel_id) WHERE state = 'building';

CREATE TABLE index_instances (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  modality TEXT,
  backend TEXT NOT NULL,
  backend_version INTEGER NOT NULL,
  build_key TEXT NOT NULL UNIQUE,
  space_key TEXT,
  parity_group TEXT,
  dimension INTEGER,
  encoding TEXT,
  metric TEXT,
  location TEXT NOT NULL,
  state TEXT NOT NULL,
  applied_through INTEGER NOT NULL DEFAULT 0,
  units INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE generation_components (
  generation_id INTEGER NOT NULL REFERENCES generations(id),
  instance_id INTEGER NOT NULL REFERENCES index_instances(id),
  PRIMARY KEY (generation_id, instance_id)
) WITHOUT ROWID;

CREATE TABLE vector_entries (
  instance_id INTEGER NOT NULL REFERENCES index_instances(id),
  unit_kind TEXT NOT NULL,
  unit_id INTEGER NOT NULL,
  embed_key BLOB NOT NULL,
  PRIMARY KEY (instance_id, unit_kind, unit_id)
) WITHOUT ROWID;
CREATE INDEX idx_vector_entries_embed_key ON vector_entries(instance_id, embed_key);

CREATE TABLE embedding_cache (
  id INTEGER PRIMARY KEY,
  space_key TEXT NOT NULL,
  embed_key BLOB NOT NULL,
  encoding TEXT NOT NULL,
  dimension INTEGER NOT NULL,
  vector BLOB NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE (space_key, embed_key)
);

CREATE TABLE embedding_cache_orphans (
  space_key TEXT NOT NULL,
  embed_key BLOB NOT NULL,
  orphaned_at INTEGER NOT NULL,
  PRIMARY KEY (space_key, embed_key)
) WITHOUT ROWID;
CREATE INDEX idx_embedding_cache_orphans_age
  ON embedding_cache_orphans(orphaned_at);

CREATE TABLE index_outbox (
  seq INTEGER NOT NULL,
  instance_id INTEGER NOT NULL,
  unit_kind TEXT NOT NULL,
  unit_id INTEGER NOT NULL,
  op TEXT NOT NULL,
  PRIMARY KEY (instance_id, seq, unit_kind, unit_id)
) WITHOUT ROWID;

CREATE TABLE jobs (
  id INTEGER PRIMARY KEY,
  root_id TEXT NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  rel_path TEXT NOT NULL,
  lane TEXT NOT NULL,
  generation_id INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL,
  trigger TEXT NOT NULL,
  priority INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  not_before INTEGER,
  last_error_kind TEXT,
  enqueued_at INTEGER NOT NULL,
  updated_seq INTEGER NOT NULL DEFAULT 0,
  UNIQUE (root_id, rel_path, lane, generation_id)
);
CREATE INDEX idx_jobs_ready ON jobs(lane, state, generation_id, priority, enqueued_at, id);
CREATE INDEX idx_jobs_ready_trigger
  ON jobs(lane, state, generation_id, priority, trigger, enqueued_at, id);

CREATE TABLE models (
  id TEXT NOT NULL,
  revision TEXT NOT NULL,
  manifest TEXT NOT NULL,
  state TEXT NOT NULL,
  verified_at INTEGER,
  PRIMARY KEY (id, revision)
) WITHOUT ROWID;

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE search_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  query TEXT NOT NULL,
  filters_json TEXT NOT NULL,
  recorded_at_ms INTEGER NOT NULL
);
CREATE INDEX idx_search_history_recorded_at
  ON search_history(recorded_at_ms, id);

CREATE TABLE ocr_files (
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  engine_id TEXT NOT NULL,
  engine_revision TEXT NOT NULL,
  preprocessing_version INTEGER NOT NULL,
  outcome TEXT NOT NULL,
  pages_total INTEGER NOT NULL,
  pages_ocred INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE ocr_pages (
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  page INTEGER NOT NULL,
  engine_id TEXT NOT NULL,
  engine_revision TEXT NOT NULL,
  preprocessing_version INTEGER NOT NULL,
  mean_confidence REAL,
  raster_sha256 BLOB NOT NULL,
  text_sha256 BLOB NOT NULL,
  characters INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  source_size INTEGER,
  source_modified_ns INTEGER,
  PRIMARY KEY (file_id, page)
) WITHOUT ROWID;

CREATE TABLE file_coverage (
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  complete INTEGER NOT NULL,
  chars_indexed INTEGER NOT NULL DEFAULT 0,
  chars_total INTEGER,
  pages_indexed INTEGER NOT NULL DEFAULT 0,
  pages_total INTEGER,
  reason TEXT,
  next_char INTEGER,
  next_page INTEGER,
  extracted_chars INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);
"#;

/// Schema step 15 (SPEC-0006 §4.2), except the column of `generations`.
const STATUS_ROWS_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS file_semantic (
  generation_id INTEGER NOT NULL,
  root_id TEXT NOT NULL,
  file_id INTEGER NOT NULL,
  passages INTEGER NOT NULL,
  embedded INTEGER NOT NULL,
  complete INTEGER NOT NULL,
  partial_reason TEXT,
  skip_reason TEXT,
  PRIMARY KEY (generation_id, root_id, file_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_file_semantic_reasons
  ON file_semantic(generation_id, partial_reason, skip_reason)
  WHERE partial_reason IS NOT NULL OR skip_reason IS NOT NULL;

CREATE TABLE IF NOT EXISTS root_semantic (
  generation_id INTEGER NOT NULL,
  root_id TEXT NOT NULL,
  files INTEGER NOT NULL,
  passages INTEGER NOT NULL,
  embedded INTEGER NOT NULL,
  complete INTEGER NOT NULL,
  PRIMARY KEY (generation_id, root_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_jobs_backoff
  ON jobs(lane, not_before) WHERE state = 'pending' AND not_before IS NOT NULL;
"#;

/// Tables that identify a PoC database (`chunks_fts` shadow tables ignored).
const POC_TABLES: &[&str] = &["roots", "documents", "chunks", "embeddings", "settings"];

/// Wall-clock milliseconds, the unit of job enqueue and backoff instants.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn user_tables(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .map_err(sqlite_to_store_error)?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    Ok(names)
}

/// Read a `PRAGMA user_version`-style header value, tolerating a new database.
pub(crate) fn read_user_version(conn: &Connection) -> Result<u32> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    Ok(u32::try_from(version).unwrap_or(0))
}

/// Detect the schema of an opened database without writing to it.
pub(crate) fn inspect_schema(conn: &Connection) -> Result<SchemaState> {
    let version = read_user_version(conn)?;
    if version > LATEST_SCHEMA {
        return Ok(SchemaState::TooNew(version));
    }
    let tables = user_tables(conn)?;
    if version == LATEST_SCHEMA {
        if tables.iter().any(|name| name == "generations") {
            return Ok(SchemaState::Current);
        }
        return Ok(SchemaState::Unknown);
    }
    if version != 0 {
        return Ok(SchemaState::Older(version));
    }
    if tables.is_empty() {
        return Ok(SchemaState::Empty);
    }
    let looks_poc = POC_TABLES
        .iter()
        .all(|required| tables.iter().any(|name| name == required));
    if looks_poc {
        Ok(SchemaState::Older(POC_SCHEMA))
    } else {
        Ok(SchemaState::Unknown)
    }
}

/// Forward-migrate a v11 store to v12 in place, adding `files.doc_context`
/// idempotently (ADR-0077, SPEC-0006-R56).
pub(crate) fn migrate_v11_to_v12(conn: &mut Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let applied = (|| -> Result<()> {
        let mut statement = conn
            .prepare("PRAGMA table_info(files)")
            .map_err(sqlite_to_store_error)?;
        let has_column = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
            .iter()
            .any(|name| name == "doc_context");
        drop(statement);
        if !has_column {
            conn.execute_batch("ALTER TABLE files ADD COLUMN doc_context TEXT;")
                .map_err(sqlite_to_store_error)?;
        }
        set_user_version(conn, DOC_CONTEXT_SCHEMA)?;
        Ok(())
    })();
    match applied {
        Ok(()) => conn.execute_batch("COMMIT").map_err(sqlite_to_store_error),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// Forward-migrate a v12 store to v13 in place, adding `files.lossy_replacements`
/// idempotently (ADR-0087, SPEC-0006-R58).
pub(crate) fn migrate_v12_to_v13(conn: &mut Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let applied = (|| -> Result<()> {
        let mut statement = conn
            .prepare("PRAGMA table_info(files)")
            .map_err(sqlite_to_store_error)?;
        let has_column = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
            .iter()
            .any(|name| name == "lossy_replacements");
        drop(statement);
        if !has_column {
            conn.execute_batch(
                "ALTER TABLE files ADD COLUMN lossy_replacements INTEGER NOT NULL DEFAULT 0;",
            )
            .map_err(sqlite_to_store_error)?;
        }
        set_user_version(conn, LOSSY_REPLACEMENTS_SCHEMA)?;
        Ok(())
    })();
    match applied {
        Ok(()) => conn.execute_batch("COMMIT").map_err(sqlite_to_store_error),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// Column names of `table`.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Forward-migrate a v13 store to v14 in place, adding the extraction recipe
/// stamps idempotently (ADR-0091, SPEC-0006-R59). Legacy rows keep NULL
/// stamps, which mean recipe version 1. A failed step leaves the store at v13
/// (SPEC-0006-R3).
pub(crate) fn migrate_v13_to_v14(conn: &mut Connection) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let applied = (|| -> Result<()> {
        let files = table_columns(conn, "files")?;
        if !files.iter().any(|name| name == "extract_format") {
            conn.execute_batch("ALTER TABLE files ADD COLUMN extract_format TEXT;")
                .map_err(sqlite_to_store_error)?;
        }
        if !files.iter().any(|name| name == "extract_version") {
            conn.execute_batch("ALTER TABLE files ADD COLUMN extract_version INTEGER;")
                .map_err(sqlite_to_store_error)?;
        }
        if !table_columns(conn, "roots")?
            .iter()
            .any(|name| name == "extract_recipes")
        {
            conn.execute_batch("ALTER TABLE roots ADD COLUMN extract_recipes TEXT;")
                .map_err(sqlite_to_store_error)?;
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_files_extract_recipe
               ON files(root_id, extract_format, extract_version);",
        )
        .map_err(sqlite_to_store_error)?;
        set_user_version(conn, EXTRACT_RECIPE_SCHEMA)?;
        Ok(())
    })();
    match applied {
        Ok(()) => conn.execute_batch("COMMIT").map_err(sqlite_to_store_error),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// Forward-migrate a v14 store to v15 in place (ADR-0097, SPEC-0006-R63). The
/// status rows start empty and are counted later. A failed step leaves the
/// store at v14.
pub(crate) fn migrate_v14_to_v15(conn: &Connection) -> Result<()> {
    status_rows::transaction(conn, || {
        add_status_rows(conn)?;
        status_rows::start(conn)
    })
}

/// Forward-migrate a v15 store to v16 in place, adding the two columns
/// idempotently (ADR-0117, SPEC-0006-R80). No row is read or changed: NULL
/// means that the version of the page is not known. A failed step leaves the
/// store at v15.
pub(crate) fn migrate_v15_to_v16(conn: &Connection) -> Result<()> {
    status_rows::transaction(conn, || {
        let columns = table_columns(conn, "ocr_pages")?;
        for column in ["source_size", "source_modified_ns"] {
            if !columns.iter().any(|name| name == column) {
                conn.execute_batch(&format!(
                    "ALTER TABLE ocr_pages ADD COLUMN {column} INTEGER;"
                ))
                .map_err(sqlite_to_store_error)?;
            }
        }
        set_user_version(conn, PAGE_VERSIONS_SCHEMA)
    })
}

/// Schema step 15 in the caller's transaction.
fn add_status_rows(conn: &Connection) -> Result<()> {
    conn.execute_batch(STATUS_ROWS_DDL)
        .map_err(sqlite_to_store_error)?;
    let has_cursor = table_columns(conn, "generations")?
        .iter()
        .any(|name| name == "counted_through");
    if !has_cursor {
        conn.execute_batch("ALTER TABLE generations ADD COLUMN counted_through INTEGER DEFAULT 0;")
            .map_err(sqlite_to_store_error)?;
    }
    set_user_version(conn, STATUS_ROWS_SCHEMA)
}

/// Create the newest schema in one transaction.
pub(crate) fn create_latest_schema(
    conn: &mut Connection,
    defaults: &crate::BackendDefaults,
) -> Result<()> {
    // These two values are fixed in the database header before the first table
    // exists; setting `auto_vacuum` afterwards would require a full rebuild.
    conn.execute_batch("PRAGMA page_size = 8192; PRAGMA auto_vacuum = INCREMENTAL;")
        .map_err(sqlite_to_store_error)?;
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let applied = (|| -> Result<()> {
        conn.execute_batch(SCHEMA_V11)
            .map_err(sqlite_to_store_error)?;
        add_status_rows(conn)?;
        bootstrap(conn, defaults)?;
        // Nothing to count: an empty store never says that it is counting.
        status_rows::start(conn)?;
        status_rows::count_files(conn, status_rows::Budget::UNLIMITED)?;
        status_rows::Totals::count(conn)?.store(conn)?;
        set_user_version(conn, PAGE_VERSIONS_SCHEMA)
    })();
    match applied {
        Ok(()) => conn.execute_batch("COMMIT").map_err(sqlite_to_store_error),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

fn set_user_version(conn: &Connection, version: u32) -> Result<()> {
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .map_err(sqlite_to_store_error)
}

/// Delete an incompatible store so it can be recreated at the newest schema.
///
/// ADR-0066 decision 1 as amended by the storage plan's D4: Seeky has no public
/// release below v11, and the SQLite index is fully rebuildable from the user's
/// files, so a pre-v11 store is recreated in place instead of being copied
/// aside. Everything derived from it goes with it: the database with its WAL and
/// SHM, the external index directory, the shutdown stamp, and any `quarantine/`
/// copies an older build left behind, so no retired bytes are kept.
///
/// The caller must not have an open connection on the files.
pub(crate) fn reset_incompatible_store(data_dir: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        remove_file_if_present(&data_dir.join(format!("seeky.db{suffix}")))?;
    }
    for name in ["index", "quarantine", "cache"] {
        remove_dir_if_present(&data_dir.join(name))?;
    }
    for name in ["index.metadata.json", "index.lock", CLEAN_SHUTDOWN_NAME] {
        remove_file_if_present(&data_dir.join(name))?;
    }
    Ok(())
}

/// The shutdown stamp's file name (written by `Store::shutdown`).
const CLEAN_SHUTDOWN_NAME: &str = ".clean-shutdown";

pub(crate) fn remove_file_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(StoreError::Io(error.kind())),
    }
}

pub(crate) fn remove_dir_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(StoreError::Io(error.kind())),
    }
}

/// Root-relative path with `/` separators (SPEC-0002 section 9.5.5).
pub(crate) fn root_relative(root: &str, path: &str) -> String {
    fn strip_verbatim_disk(text: &str) -> &str {
        if let Some(rest) = text.strip_prefix("//?/") {
            let bytes = rest.as_bytes();
            if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return rest;
            }
        }
        text
    }
    let normalized_path = path.replace('\\', "/");
    let normalized_root = root.replace('\\', "/");
    let clean_path = strip_verbatim_disk(&normalized_path);
    let clean_root = strip_verbatim_disk(&normalized_root).trim_end_matches('/');
    if let Some(relative) = clean_path.strip_prefix(clean_root)
        && (relative.is_empty() || relative.starts_with('/'))
    {
        relative.trim_start_matches('/').to_string()
    } else {
        normalized_path
    }
}

/// Create the FTS5 table of every in-SQLite lexical instance that lacks one
/// and rebuild it from the compressed passages; an existing table is left
/// alone (SPEC-0006-R23).
///
/// The tokenizer comes from the instance's analyzer: the lexical member of the
/// generation recipe that owns it (SPEC-0006 section 4.4, "analyzer inside").
/// The table is contentless with delete support; its text is never stored a
/// second time and a rebuild streams `passages.text_zstd` from Rust.
pub(crate) fn create_lexical_tables(conn: &Connection) -> Result<()> {
    create_lexical_tables_unless(conn, &|| false)
}

/// Replace the FTS5 table of one lexical instance with a new one built from
/// `passages.text_zstd`, and mark the instance ready (SPEC-0006-R61).
///
/// The old table is dropped instead of emptied: deleting row by row would read
/// the inverted index, which may be the damaged part. `cancelled` ends a long
/// rebuild with an error, so the caller's rollback leaves the instance as it was.
pub(crate) fn recreate_lexical_instance(
    conn: &Connection,
    instance_id: i64,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let table = crate::lexical_table_name(instance_id);
    conn.execute_batch(&format!("DROP TABLE IF EXISTS {table};"))
        .map_err(sqlite_to_store_error)?;
    create_lexical_tables_unless(conn, cancelled)?;
    conn.execute(
        "UPDATE index_instances SET state = 'ready' WHERE id = ?1",
        params![instance_id],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

fn create_lexical_tables_unless(conn: &Connection, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let mut statement = conn
        .prepare(
            "SELECT i.id, i.backend, g.recipe, g.chunking_id
             FROM index_instances i
             LEFT JOIN generation_components gc ON gc.instance_id = i.id
             LEFT JOIN generations g ON g.id = gc.generation_id
             WHERE i.kind = 'lexical' AND i.location = 'sqlite'",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    drop(statement);
    for (id, backend, recipe, chunking_id) in rows {
        let analyzer = analyzer_of(backend.as_str(), recipe.as_deref())?;
        if analyzer.is_external() {
            continue;
        }
        let clause = analyzer.fts5_clause().ok_or(StoreError::Corrupt {
            component: seeky_core::StoreComponent::Index,
        })?;
        let table = crate::lexical_table_name(id);
        let exists: Option<String> = conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        conn.execute_batch(&format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS {table} USING fts5(
               text, content='', contentless_delete=1,
               tokenize='{clause}'
             );"
        ))
        .map_err(sqlite_to_store_error)?;
        if exists.is_none() {
            rebuild_lexical_instance(conn, id, chunking_id, cancelled)?;
        }
    }
    Ok(())
}

/// Rebuild every in-SQLite lexical instance from `passages.text_zstd`.
pub(crate) fn rebuild_all_lexical(conn: &Connection) -> Result<()> {
    let rows: Vec<(i64, Option<i64>)> = {
        let mut statement = conn
            .prepare(
                "SELECT i.id, g.chunking_id FROM index_instances i
                 LEFT JOIN generation_components gc ON gc.instance_id = i.id
                 LEFT JOIN generations g ON g.id = gc.generation_id
                 WHERE i.kind = 'lexical' AND i.location = 'sqlite'",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for (instance, chunking_id) in rows {
        rebuild_lexical_instance(conn, instance, chunking_id, &|| false)?;
    }
    Ok(())
}

/// Rebuild one contentless FTS5 instance from `passages.text_zstd`.
pub(crate) fn rebuild_lexical_instance(
    conn: &Connection,
    instance_id: i64,
    chunking_id: Option<i64>,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let table = crate::lexical_table_name(instance_id);
    conn.execute_batch(&format!("DELETE FROM {table};"))
        .map_err(sqlite_to_store_error)?;
    let mut statement = conn
        .prepare(
            "SELECT p.id, p.ordinal, p.text_zstd, f.doc_context
             FROM passages p
             JOIN files f ON f.id = p.file_id
             WHERE (?1 IS NULL OR p.chunking_id = ?1) ORDER BY p.id",
        )
        .map_err(sqlite_to_store_error)?;
    let rows = statement
        .query_map(params![chunking_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(sqlite_to_store_error)?;
    let mut insert = conn
        .prepare_cached(&format!("INSERT INTO {table}(rowid, text) VALUES (?1, ?2)"))
        .map_err(sqlite_to_store_error)?;
    for row in rows {
        if cancelled() {
            return Err(StoreError::WriterClosed);
        }
        let (id, ordinal, compressed, doc_context) = row.map_err(sqlite_to_store_error)?;
        let text = crate::codec::decompress_passage(&compressed)?;
        let indexed = match doc_context
            .as_deref()
            .filter(|ctx| ordinal == 0 && !ctx.is_empty())
        {
            Some(ctx) => format!("{text}\n{ctx}"),
            None => text,
        };
        insert
            .execute(params![id, indexed])
            .map_err(sqlite_to_store_error)?;
    }
    Ok(())
}

/// The analyzer of one stored lexical instance.
fn analyzer_of(backend: &str, recipe: Option<&str>) -> Result<crate::LexicalAnalyzer> {
    let recipe = recipe.ok_or(StoreError::Corrupt {
        component: seeky_core::StoreComponent::Index,
    })?;
    let recipe: seeky_core::GenerationRecipe =
        serde_json::from_str(recipe).map_err(|_| StoreError::Corrupt {
            component: seeky_core::StoreComponent::Index,
        })?;
    let choice = recipe.lexical.ok_or(StoreError::Corrupt {
        component: seeky_core::StoreComponent::Index,
    })?;
    let analyzer =
        crate::LexicalAnalyzer::parse(&choice.config).map_err(|_| StoreError::Corrupt {
            component: seeky_core::StoreComponent::Index,
        })?;
    if !analyzer.matches_backend(backend) || choice.backend != analyzer.backend_name() {
        return Err(StoreError::Corrupt {
            component: seeky_core::StoreComponent::Index,
        });
    }
    Ok(analyzer)
}

/// Insert the always-present text channel, its first lexical-only generation,
/// and the as-built instances (SPEC-0006-R25, R26).
pub(crate) fn bootstrap(conn: &Connection, defaults: &crate::BackendDefaults) -> Result<()> {
    let recipe = GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::text(),
        space: None,
        chunking_key: Some(POC_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical.clone()),
        filename: Some(defaults.filename.clone()),
        vectors: Vec::new(),
    };
    let recipe_json = canonical_json(&recipe)?;
    let recipe_key = crate::hash_key(recipe_json.as_bytes());
    let created = now_secs();

    conn.execute(
        "INSERT OR IGNORE INTO chunkings(id, chunking_key, recipe) VALUES (1, ?1, ?2)",
        params![POC_CHUNKING_KEY, POC_CHUNKING_RECIPE],
    )
    .map_err(sqlite_to_store_error)?;
    conn.execute(
        "INSERT INTO channels(id, modalities, created_at) VALUES (?1, ?2, ?3)",
        params!["text", "[\"text\"]", created],
    )
    .map_err(sqlite_to_store_error)?;
    conn.execute(
        "INSERT INTO generations(
           id, channel_id, state, recipe, recipe_key, space_key, chunking_id, retained,
           created_at, promoted_at
         ) VALUES (1, ?1, ?2, ?3, ?4, NULL, 1, 0, ?5, ?5)",
        params![
            ChannelId::text().0,
            GenerationState::Active.as_str(),
            recipe_json,
            recipe_key,
            created
        ],
    )
    .map_err(sqlite_to_store_error)?;

    let lexical_key = crate::lexical_build_key(POC_CHUNKING_KEY, &defaults.lexical)?;
    let lexical_units: i64 = conn
        .query_row("SELECT COUNT(*) FROM passages", [], |row| row.get(0))
        .map_err(sqlite_to_store_error)?;
    conn.execute(
        "INSERT INTO index_instances(
           kind, modality, backend, backend_version, build_key, location, state,
           applied_through, units
         ) VALUES ('lexical', NULL, ?1, ?2, ?3, 'sqlite', 'ready', 0, ?4)",
        params![
            defaults.lexical.backend,
            i64::from(defaults.lexical.backend_version),
            lexical_key,
            lexical_units
        ],
    )
    .map_err(sqlite_to_store_error)?;
    let lexical_instance = conn.last_insert_rowid();

    let filename_key = crate::filename_build_key(&defaults.filename)?;
    conn.execute(
        "INSERT INTO index_instances(
           kind, modality, backend, backend_version, build_key, location, state,
           applied_through, units
         ) VALUES ('filename', NULL, ?1, ?2, ?3, 'sqlite', 'ready', 0, 0)",
        params![
            defaults.filename.backend,
            i64::from(defaults.filename.backend_version),
            filename_key
        ],
    )
    .map_err(sqlite_to_store_error)?;
    let filename_instance = conn.last_insert_rowid();

    for instance in [lexical_instance, filename_instance] {
        conn.execute(
            "INSERT INTO generation_components(generation_id, instance_id) VALUES (1, ?1)",
            params![instance],
        )
        .map_err(sqlite_to_store_error)?;
    }
    conn.execute(
        "INSERT INTO store_meta(key, value) VALUES ('commit_seq', '0')
         ON CONFLICT(key) DO NOTHING",
        [],
    )
    .map_err(sqlite_to_store_error)?;
    conn.execute(
        "INSERT INTO store_meta(key, value) VALUES ('schema_created_by', ?1)
         ON CONFLICT(key) DO NOTHING",
        params![env!("CARGO_PKG_VERSION")],
    )
    .map_err(sqlite_to_store_error)?;

    create_lexical_tables(conn)?;
    Ok(())
}

/// Canonical JSON: sorted object keys, compact separators.
pub(crate) fn canonical_json<T: serde::Serialize>(value: &T) -> Result<String> {
    let value = serde_json::to_value(value).map_err(|_| StoreError::Corrupt {
        component: seeky_core::StoreComponent::Database,
    })?;
    serde_json::to_string(&value).map_err(|_| StoreError::Corrupt {
        component: seeky_core::StoreComponent::Database,
    })
}

/// One generation row as needed by the writer and snapshots.
#[derive(Clone, Debug)]
pub(crate) struct GenerationRow {
    pub(crate) id: GenerationId,
    pub(crate) channel: ChannelId,
    pub(crate) recipe_key: String,
    pub(crate) space_key: Option<String>,
    /// Canonical recipe JSON (the analyzer of a lexical member lives here).
    pub(crate) recipe: String,
}

/// Read every generation in a state, newest first.
pub(crate) fn generations_in_states(
    conn: &Connection,
    states: &[GenerationState],
) -> Result<Vec<GenerationRow>> {
    if states.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = states.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT id, channel_id, recipe_key, space_key, recipe
         FROM generations WHERE state IN ({placeholders}) ORDER BY id"
    );
    let mut statement = conn.prepare(&sql).map_err(sqlite_to_store_error)?;
    let values = states
        .iter()
        .map(|state| rusqlite::types::Value::Text(state.as_str().to_string()))
        .collect::<Vec<_>>();
    let rows = statement
        .query_map(rusqlite::params_from_iter(values.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    let mut result = Vec::with_capacity(rows.len());
    for (id, channel, recipe_key, space_key, recipe) in rows {
        result.push(GenerationRow {
            id: GenerationId(id),
            channel: ChannelId(channel),
            recipe_key,
            space_key,
            recipe,
        });
    }
    Ok(result)
}

/// Read the commit sequence.
pub(crate) fn read_commit_seq(conn: &Connection) -> Result<u64> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM store_meta WHERE key = 'commit_seq'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    Ok(value
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0))
}

/// Write the commit sequence.
pub(crate) fn write_commit_seq(conn: &Connection, seq: u64) -> Result<()> {
    conn.execute(
        "INSERT INTO store_meta(key, value) VALUES ('commit_seq', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![seq.to_string()],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_relative_preserves_forward_slashes() {
        assert_eq!(
            root_relative("C:\\corpus", "C:\\corpus\\a\\b.txt"),
            "a/b.txt"
        );
        assert_eq!(root_relative("/corpus", "/corpus/a/b.txt"), "a/b.txt");
        assert_eq!(root_relative("/other", "/corpus/a.txt"), "/corpus/a.txt");
    }

    #[test]
    fn latest_schema_is_v16() {
        assert_eq!(LATEST_SCHEMA, 16);
        assert_eq!(PAGE_VERSIONS_SCHEMA, LATEST_SCHEMA);
    }

    fn open_store(data_dir: &std::path::Path) -> crate::Result<crate::Store> {
        crate::Store::open(
            crate::StoreConfig::new(data_dir),
            std::sync::Arc::new(PlentyDisk) as std::sync::Arc<dyn crate::DiskSpace>,
        )
    }

    fn has_index(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
            == 1
    }

    /// Turn a fresh database into the v15 layout: pages without a version.
    fn downgrade_to_v15(conn: &Connection) {
        conn.execute_batch(
            "ALTER TABLE ocr_pages DROP COLUMN source_size;
             ALTER TABLE ocr_pages DROP COLUMN source_modified_ns;",
        )
        .unwrap();
        set_user_version(conn, STATUS_ROWS_SCHEMA).unwrap();
    }

    /// Turn a fresh database into the v14 layout: no status rows.
    fn downgrade_to_v14(conn: &Connection) {
        downgrade_to_v15(conn);
        conn.execute_batch(
            "DROP TABLE file_semantic;
             DROP TABLE root_semantic;
             DROP INDEX idx_jobs_backoff;
             ALTER TABLE generations DROP COLUMN counted_through;
             DELETE FROM store_meta WHERE key LIKE 'total_%';",
        )
        .unwrap();
        set_user_version(conn, EXTRACT_RECIPE_SCHEMA).unwrap();
    }

    /// Turn a fresh database into the v13 layout: no recipe columns, no
    /// recipe index, `user_version = 13`, one root and one file row.
    fn downgrade_to_v13(conn: &Connection) {
        downgrade_to_v14(conn);
        conn.execute_batch(
            "DROP INDEX idx_files_extract_recipe;
             ALTER TABLE files DROP COLUMN extract_format;
             ALTER TABLE files DROP COLUMN extract_version;
             ALTER TABLE roots DROP COLUMN extract_recipes;",
        )
        .unwrap();
        set_user_version(conn, LOSSY_REPLACEMENTS_SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO roots(id, path, created_at) VALUES ('r1', '/tmp/r1', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files(doc_id, root_id, rel_path, path, title, ext, size, modified, indexed_at)
             VALUES ('d1', 'r1', 'memo.docx', '/tmp/r1/memo.docx', 'memo', 'docx', 42, 1, 1)",
            [],
        )
        .unwrap();
    }

    fn assert_migrated_with_legacy_row(data_dir: &std::path::Path) {
        let conn = Connection::open(data_dir.join("seeky.db")).unwrap();
        assert_eq!(read_user_version(&conn).unwrap(), LATEST_SCHEMA);
        let (format, version): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT extract_format, extract_version FROM files WHERE doc_id = 'd1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (format, version),
            (None, None),
            "legacy rows keep NULL stamps"
        );
        let recipes: Option<String> = conn
            .query_row(
                "SELECT extract_recipes FROM roots WHERE id = 'r1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recipes, None, "an existing root was never swept");
        assert!(has_index(&conn, "idx_files_extract_recipe"));
    }

    // SPEC-0006-R59
    #[test]
    fn schema_v13_migrates_to_v14_and_is_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        {
            let mut conn = Connection::open(data_dir.join("seeky.db")).unwrap();
            create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
            downgrade_to_v13(&conn);
            migrate_v13_to_v14(&mut conn).unwrap();
            migrate_v13_to_v14(&mut conn).unwrap();
            // The columns exist; the open path must still accept a v13 header.
            set_user_version(&conn, LOSSY_REPLACEMENTS_SCHEMA).unwrap();
        }
        drop(open_store(&data_dir).unwrap());
        assert_migrated_with_legacy_row(&data_dir);
        // A second open runs no migration and changes nothing.
        drop(open_store(&data_dir).unwrap());
        assert_migrated_with_legacy_row(&data_dir);
    }

    // SPEC-0006-R59: the schema 0.7.3 shipped (v11) runs v12, v13 and v14.
    #[test]
    fn schema_v11_store_migrates_through_v12_and_v13_to_v14() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        {
            let mut conn = Connection::open(data_dir.join("seeky.db")).unwrap();
            create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
            downgrade_to_v13(&conn);
            conn.execute_batch(
                "ALTER TABLE files DROP COLUMN lossy_replacements;
                 ALTER TABLE files DROP COLUMN doc_context;",
            )
            .unwrap();
            set_user_version(&conn, COMPACT_STORAGE_SCHEMA).unwrap();
        }
        drop(open_store(&data_dir).unwrap());
        assert_migrated_with_legacy_row(&data_dir);
        let conn = Connection::open(data_dir.join("seeky.db")).unwrap();
        let columns = table_columns(&conn, "files").unwrap();
        for column in [
            "doc_context",
            "lossy_replacements",
            "extract_format",
            "extract_version",
        ] {
            assert!(columns.iter().any(|name| name == column), "{column}");
        }
    }

    // SPEC-0006-R59, SPEC-0006-R3: a failed v14 step rolls back to v13.
    #[test]
    fn failed_v14_step_leaves_the_v13_store_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let mut conn = Connection::open(data_dir.join("seeky.db")).unwrap();
        create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
        downgrade_to_v13(&conn);
        // A table that owns the index's name makes the last DDL statement fail.
        conn.execute_batch("CREATE TABLE idx_files_extract_recipe (x INTEGER);")
            .unwrap();
        assert!(migrate_v13_to_v14(&mut conn).is_err());
        assert_eq!(read_user_version(&conn).unwrap(), LOSSY_REPLACEMENTS_SCHEMA);
        let files = table_columns(&conn, "files").unwrap();
        assert!(!files.iter().any(|name| name == "extract_format"));
        assert!(!files.iter().any(|name| name == "extract_version"));
        assert!(
            !table_columns(&conn, "roots")
                .unwrap()
                .iter()
                .any(|name| name == "extract_recipes")
        );
        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, 1);
    }

    fn has_table(conn: &Connection, name: &str) -> bool {
        user_tables(conn).unwrap().iter().any(|table| table == name)
    }

    fn has_cursor(conn: &Connection) -> bool {
        table_columns(conn, "generations")
            .unwrap()
            .iter()
            .any(|name| name == "counted_through")
    }

    // SPEC-0006-R63: the step can run again, also over rows that nobody kept
    // up to date, and leaves the same empty tables.
    #[test]
    fn schema_v14_migrates_to_v15_and_is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
        downgrade_to_v14(&conn);
        migrate_v14_to_v15(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO file_semantic VALUES (1, 'r', 1, 5, 5, 1, NULL, NULL);
             INSERT INTO root_semantic VALUES (1, 'r', 1, 5, 5, 1);
             INSERT INTO store_meta VALUES ('total_files', '7');
             UPDATE generations SET counted_through = NULL;",
        )
        .unwrap();
        set_user_version(&conn, EXTRACT_RECIPE_SCHEMA).unwrap();
        migrate_v14_to_v15(&conn).unwrap();

        assert_eq!(read_user_version(&conn).unwrap(), STATUS_ROWS_SCHEMA);
        for index in ["idx_file_semantic_reasons", "idx_jobs_backoff"] {
            assert!(has_index(&conn, index), "{index}");
        }
        let left: (i64, i64, i64, Option<i64>) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM file_semantic),
                        (SELECT COUNT(*) FROM root_semantic),
                        (SELECT COUNT(*) FROM store_meta WHERE key LIKE 'total_%'),
                        counted_through
                 FROM generations",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(left, (0, 0, 0, Some(0)));
    }

    // SPEC-0006-R63, R3: a failed v15 step rolls back to v14.
    #[test]
    fn failed_v15_step_leaves_the_v14_store_unchanged() {
        let mut conn = Connection::open_in_memory().unwrap();
        create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
        downgrade_to_v14(&conn);
        // A table that owns the index's name makes a late DDL statement fail.
        conn.execute_batch("CREATE TABLE idx_jobs_backoff (x INTEGER);")
            .unwrap();
        assert!(migrate_v14_to_v15(&conn).is_err());
        assert!(conn.is_autocommit(), "no transaction is left open");
        assert_eq!(read_user_version(&conn).unwrap(), EXTRACT_RECIPE_SCHEMA);
        assert!(!has_table(&conn, "file_semantic"));
        assert!(!has_table(&conn, "root_semantic"));
        assert!(!has_cursor(&conn));
    }

    /// One file with one recognized page.
    fn insert_a_recognized_page(conn: &Connection) {
        conn.execute_batch(
            "INSERT OR IGNORE INTO roots(id, path, created_at) VALUES ('r1', '/tmp/r1', 1);
             INSERT INTO files(id, doc_id, root_id, rel_path, path, title, ext, size, modified,
                               indexed_at)
             VALUES (7, 'd7', 'r1', 'scan.pdf', '/tmp/r1/scan.pdf', 'scan', 'pdf', 42, 1, 1);
             INSERT INTO ocr_pages(file_id, page, engine_id, engine_revision,
                                   preprocessing_version, mean_confidence, raster_sha256,
                                   text_sha256, characters, updated_at)
             VALUES (7, 1, 'engine', 'rev', 1, 0.5, x'01', x'02', 12, 34);",
        )
        .unwrap();
    }

    fn page_row(conn: &Connection) -> Vec<rusqlite::types::Value> {
        conn.query_row(
            "SELECT file_id, page, engine_id, engine_revision, preprocessing_version,
                    mean_confidence, raster_sha256, text_sha256, characters, updated_at
             FROM ocr_pages",
            [],
            |row| (0..10).map(|at| row.get(at)).collect(),
        )
        .unwrap()
    }

    // SPEC-0006-R80: from every older layout the open adds the two columns, and
    // reads and changes no row.
    #[test]
    fn schema_16_adds_the_version_of_a_page_and_is_idempotent() {
        type Downgrade = fn(&Connection);
        let older: [(u32, Downgrade); 3] = [
            (COMPACT_STORAGE_SCHEMA, |conn| {
                downgrade_to_v13(conn);
                conn.execute_batch(
                    "ALTER TABLE files DROP COLUMN lossy_replacements;
                     ALTER TABLE files DROP COLUMN doc_context;",
                )
                .unwrap();
                set_user_version(conn, COMPACT_STORAGE_SCHEMA).unwrap();
            }),
            (EXTRACT_RECIPE_SCHEMA, downgrade_to_v14),
            (STATUS_ROWS_SCHEMA, downgrade_to_v15),
        ];
        for (from, downgrade) in older {
            let directory = tempfile::tempdir().unwrap();
            let data_dir = directory.path().join("data");
            std::fs::create_dir_all(&data_dir).unwrap();
            let database = data_dir.join("seeky.db");
            let before = {
                let mut conn = Connection::open(&database).unwrap();
                create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
                downgrade(&conn);
                insert_a_recognized_page(&conn);
                page_row(&conn)
            };
            for _ in 0..2 {
                drop(open_store(&data_dir).unwrap());
                let conn = Connection::open(&database).unwrap();
                assert_eq!(read_user_version(&conn).unwrap(), 16, "from {from}");
                assert_eq!(page_row(&conn), before, "from {from}");
                let version: (Option<i64>, Option<i64>) = conn
                    .query_row(
                        "SELECT source_size, source_modified_ns FROM ocr_pages",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap();
                assert_eq!(version, (None, None), "not known for an older page");
            }
            // The step can run again, also over a half-added pair of columns.
            let conn = Connection::open(&database).unwrap();
            conn.execute_batch("ALTER TABLE ocr_pages DROP COLUMN source_modified_ns;")
                .unwrap();
            set_user_version(&conn, STATUS_ROWS_SCHEMA).unwrap();
            migrate_v15_to_v16(&conn).unwrap();
            migrate_v15_to_v16(&conn).unwrap();
            assert_eq!(read_user_version(&conn).unwrap(), 16);
            assert_eq!(page_row(&conn), before);
        }
    }

    // SPEC-0006-R80, R3: a failed v16 step leaves the store at v15.
    #[test]
    fn failed_v16_step_leaves_the_v15_store_unchanged() {
        let mut conn = Connection::open_in_memory().unwrap();
        create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
        downgrade_to_v15(&conn);
        // A view cannot get a column.
        conn.execute_batch(
            "ALTER TABLE ocr_pages RENAME TO ocr_pages_kept;
             CREATE VIEW ocr_pages AS SELECT * FROM ocr_pages_kept;",
        )
        .unwrap();
        assert!(migrate_v15_to_v16(&conn).is_err());
        assert!(conn.is_autocommit(), "no transaction is left open");
        assert_eq!(read_user_version(&conn).unwrap(), STATUS_ROWS_SCHEMA);
    }

    // SPEC-0006-R59
    #[test]
    fn fresh_store_has_the_extract_recipe_columns() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        drop(open_store(&data_dir).unwrap());
        let conn = Connection::open(data_dir.join("seeky.db")).unwrap();
        assert_eq!(read_user_version(&conn).unwrap(), LATEST_SCHEMA);
        let files = table_columns(&conn, "files").unwrap();
        assert!(files.iter().any(|name| name == "extract_format"));
        assert!(files.iter().any(|name| name == "extract_version"));
        assert!(
            table_columns(&conn, "roots")
                .unwrap()
                .iter()
                .any(|name| name == "extract_recipes")
        );
        assert!(has_index(&conn, "idx_files_extract_recipe"));
    }

    // SPEC-0006-R56
    #[test]
    fn schema_v11_upgrades_to_v12_idempotently_with_doc_context() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        {
            // Build a realistic v11 database (all bootstrap rows & FTS5 table present,
            // `files.doc_context` absent, `user_version = 11`).
            let mut conn = Connection::open(data_dir.join("seeky.db")).unwrap();
            create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
            conn.execute_batch("ALTER TABLE files DROP COLUMN doc_context;")
                .unwrap();
            set_user_version(&conn, COMPACT_STORAGE_SCHEMA).unwrap();
            conn.execute(
                "INSERT INTO roots(id, path, created_at) VALUES ('r1', '/tmp/r1', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO files(doc_id, root_id, rel_path, path, title, ext, size, modified, indexed_at)
                 VALUES ('d1', 'r1', 'bill.txt', '/tmp/r1/bill.txt', 'bill', 'txt', 10, 1, 1)",
                [],
            )
            .unwrap();
            // Idempotence check on direct migration helper too.
            migrate_v11_to_v12(&mut conn).unwrap();
            migrate_v11_to_v12(&mut conn).unwrap();
            // Reset user_version back to 11 (column already exists) to verify Store::open_with idempotence.
            set_user_version(&conn, COMPACT_STORAGE_SCHEMA).unwrap();
        }

        let store = crate::Store::open(
            crate::StoreConfig::new(&data_dir),
            std::sync::Arc::new(PlentyDisk) as std::sync::Arc<dyn crate::DiskSpace>,
        )
        .unwrap();
        drop(store);

        let conn = Connection::open(data_dir.join("seeky.db")).unwrap();
        assert_eq!(read_user_version(&conn).unwrap(), LATEST_SCHEMA);
        let kept: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM files WHERE doc_id = 'd1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            kept, 1,
            "existing v11 file rows must survive v11 -> v12 -> v13 upgrade"
        );
    }

    // SPEC-0006-R58
    #[test]
    fn schema_v12_migrates_cleanly_to_v13_and_is_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        {
            // Build a realistic v12 database (`files.lossy_replacements` absent, `user_version = 12`).
            let mut conn = Connection::open(data_dir.join("seeky.db")).unwrap();
            create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();
            conn.execute_batch("ALTER TABLE files DROP COLUMN lossy_replacements;")
                .unwrap();
            set_user_version(&conn, DOC_CONTEXT_SCHEMA).unwrap();
            conn.execute(
                "INSERT INTO roots(id, path, created_at) VALUES ('r1', '/tmp/r1', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO files(doc_id, root_id, rel_path, path, title, ext, size, modified, indexed_at)
                 VALUES ('d1', 'r1', 'tese.tex', '/tmp/r1/tese.tex', 'tese', 'tex', 42, 1, 1)",
                [],
            )
            .unwrap();
            // Direct helper idempotence.
            migrate_v12_to_v13(&mut conn).unwrap();
            migrate_v12_to_v13(&mut conn).unwrap();
            // Reset user_version back to 12 (column already exists) to verify Store::open idempotence.
            set_user_version(&conn, DOC_CONTEXT_SCHEMA).unwrap();
        }

        let store = crate::Store::open(
            crate::StoreConfig::new(&data_dir),
            std::sync::Arc::new(PlentyDisk) as std::sync::Arc<dyn crate::DiskSpace>,
        )
        .unwrap();
        drop(store);

        let conn = Connection::open(data_dir.join("seeky.db")).unwrap();
        assert_eq!(read_user_version(&conn).unwrap(), LATEST_SCHEMA);
        let lossy: i64 = conn
            .query_row(
                "SELECT lossy_replacements FROM files WHERE doc_id = 'd1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            lossy, 0,
            "existing v12 file rows default lossy_replacements to 0"
        );
    }

    /// A probe with unbounded free space, so no disk gate interferes.
    struct PlentyDisk;

    impl crate::DiskSpace for PlentyDisk {
        fn free_bytes(&self) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
    }

    #[test]
    fn pre_v11_store_recreates_cleanly_without_quarantine_or_stale_index_dir() {
        // SPEC-0006-R25, ADR-0066 decision 1 as amended by plan D4: a pre-v11
        // store is recreated in place. Nothing is copied aside, and everything
        // derived from the old store - the external index, the shutdown stamp,
        // and `quarantine/` backups - goes with it.
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().join("data");
        std::fs::create_dir_all(data_dir.join("index/components/stale")).unwrap();
        std::fs::create_dir_all(data_dir.join("quarantine")).unwrap();
        std::fs::write(data_dir.join("quarantine/1-seeky.db"), b"retired copy").unwrap();
        std::fs::write(data_dir.join("index/components/stale/v0.rows"), b"stale").unwrap();
        std::fs::write(data_dir.join(".clean-shutdown"), b"legacy stamp").unwrap();
        {
            let connection = Connection::open(data_dir.join("seeky.db")).unwrap();
            connection
                .execute_batch(
                    "PRAGMA journal_mode = DELETE;
                     CREATE TABLE legacy_notes(value TEXT);
                     INSERT INTO legacy_notes(value) VALUES ('pre-v11 row');
                     PRAGMA user_version = 9;",
                )
                .unwrap();
        }

        let store = crate::Store::open(
            crate::StoreConfig::new(&data_dir),
            std::sync::Arc::new(PlentyDisk) as std::sync::Arc<dyn crate::DiskSpace>,
        )
        .unwrap();
        assert!(
            !store.generation_status().unwrap().is_empty(),
            "the recreated store serves the text channel"
        );
        // Drop without `shutdown`, so the only clean-shutdown stamp that could
        // exist is the one the reset failed to delete.
        drop(store);

        let connection = Connection::open(data_dir.join("seeky.db")).unwrap();
        assert_eq!(read_user_version(&connection).unwrap(), LATEST_SCHEMA);
        let legacy: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'legacy_notes'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy, 0, "the pre-v11 rows are gone, not migrated");
        assert!(
            !data_dir.join("index/components/stale").exists(),
            "stale index payloads are removed with the old store"
        );
        let retired = std::fs::read_dir(data_dir.join("quarantine"))
            .map(std::iter::Iterator::count)
            .unwrap_or(0);
        assert_eq!(retired, 0, "no retired copy is kept");
        assert!(
            !data_dir.join(".clean-shutdown").exists(),
            "the old shutdown stamp does not outlive the store"
        );
    }
}
