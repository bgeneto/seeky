//! Schema v2 DDL, `PRAGMA user_version` handling, forward migrations, and the
//! initial store rows (SPEC-0006 sections 4.2 and 5.5).
//!
//! The newest schema is created for an empty database, an older known schema is
//! migrated one `IMMEDIATE` transaction per step, and a newer or unrecognized
//! database is refused without writing to it.

use crate::error::sqlite_to_store_error;
use crate::{Result, StoreError, now_secs};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{ChannelId, GenerationId, GenerationRecipe, GenerationState};

/// Newest schema version this build writes.
pub(crate) const LATEST_SCHEMA: u32 = 2;

/// Logical version of the PoC schema (the file itself carries `user_version` 0).
pub(crate) const POC_SCHEMA: u32 = 1;

/// Chunking key of the as-built chunker; the PoC database keeps it on
/// migration (SPEC-0006-R4).
pub(crate) const POC_CHUNKING_KEY: &str = "poc-v1";

/// As-built chunker recipe (canonical JSON). SPEC-0008 owns chunking.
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

/// Full schema v2 DDL (SPEC-0006 section 4.2), except the per-instance FTS5
/// tables which are created per lexical instance.
pub(crate) const SCHEMA_V2: &str = r#"
CREATE TABLE store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE roots (
  id TEXT PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL,
  watch_enabled INTEGER NOT NULL DEFAULT 1,
  exclusions TEXT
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
  status TEXT NOT NULL DEFAULT 'indexed',
  indexed_at INTEGER NOT NULL,
  UNIQUE (root_id, rel_path)
);
CREATE INDEX idx_files_root ON files(root_id);
CREATE INDEX idx_files_ext ON files(ext);
CREATE INDEX idx_files_modified ON files(modified_ns);
CREATE INDEX idx_files_size ON files(size);

CREATE TABLE file_contents (
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  text TEXT NOT NULL
);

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
  text TEXT NOT NULL,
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

CREATE TABLE embedding_cache (
  space_key TEXT NOT NULL,
  embed_key BLOB NOT NULL,
  encoding TEXT NOT NULL,
  dimension INTEGER NOT NULL,
  vector BLOB NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (space_key, embed_key)
) WITHOUT ROWID;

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
  kind TEXT NOT NULL,
  priority INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  not_before INTEGER,
  last_error_kind TEXT,
  UNIQUE (root_id, rel_path)
);

CREATE TABLE models (
  id TEXT NOT NULL,
  revision TEXT NOT NULL,
  manifest TEXT NOT NULL,
  state TEXT NOT NULL,
  verified_at INTEGER,
  PRIMARY KEY (id, revision)
) WITHOUT ROWID;

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#;

/// Tables that identify a PoC database (`chunks_fts` shadow tables ignored).
const POC_TABLES: &[&str] = &["roots", "documents", "chunks", "embeddings", "settings"];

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
fn read_user_version(conn: &Connection) -> Result<u32> {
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

/// Create the newest schema in one transaction.
pub(crate) fn create_latest_schema(
    conn: &mut Connection,
    defaults: &crate::BackendDefaults,
) -> Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(sqlite_to_store_error)?;
    let applied = (|| -> Result<()> {
        conn.execute_batch(SCHEMA_V2)
            .map_err(sqlite_to_store_error)?;
        set_user_version(conn, LATEST_SCHEMA)?;
        bootstrap(conn, defaults)?;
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

fn set_user_version(conn: &Connection, version: u32) -> Result<()> {
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .map_err(sqlite_to_store_error)
}

/// One forward migration step.
pub(crate) struct MigrationStep {
    /// Version the step starts from.
    pub(crate) from: u32,
    /// Version the step produces.
    pub(crate) to: u32,
    /// Applies the step inside the caller's transaction.
    pub(crate) apply: fn(&Connection) -> Result<()>,
}

pub(crate) const MIGRATIONS: &[MigrationStep] = &[MigrationStep {
    from: POC_SCHEMA,
    to: 2,
    apply: migrate_poc_to_v2,
}];

/// Migrate to the newest version, one transaction per step.
///
/// `fail_inside_step` is a test/child-process fail point: the step is rolled
/// back and reported as [`StoreError::MigrationFailed`].
pub(crate) fn migrate(
    conn: &mut Connection,
    mut version: u32,
    fail_inside_step: bool,
) -> Result<()> {
    let span = tracing::info_span!("store.migrate", from = version);
    let _entered = span.enter();
    while version < LATEST_SCHEMA {
        let step = MIGRATIONS
            .iter()
            .find(|step| step.from == version)
            .ok_or(StoreError::UnrecognizedSchema)?;
        let from = step.from;
        let to = step.to;
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(sqlite_to_store_error)?;
        let applied = (|| -> Result<()> {
            (step.apply)(conn)?;
            if fail_inside_step {
                return Err(StoreError::MigrationFailed { from, to });
            }
            set_user_version(conn, to)?;
            Ok(())
        })();
        match applied {
            Ok(()) => conn
                .execute_batch("COMMIT")
                .map_err(sqlite_to_store_error)?,
            Err(_) => {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(StoreError::MigrationFailed { from, to });
            }
        }
        version = to;
    }
    Ok(())
}

fn migrate_poc_to_v2(conn: &Connection) -> Result<()> {
    // 1. Free the table names the v2 DDL needs, keeping the PoC data.
    prepare_poc_rename(conn)?;

    // 2. The v2 tables.
    conn.execute_batch(SCHEMA_V2)
        .map_err(sqlite_to_store_error)?;

    // 3. Copy every PoC row (SPEC-0006-R4) and drop the PoC-only tables.
    copy_poc_rows(conn)?;

    // 4. The always-present text channel and its active lexical-only
    //    generation; the lexical instance is rebuilt from `passages`.
    bootstrap(conn, &crate::BackendDefaults::default())?;
    Ok(())
}

/// Copy PoC rows into the v2 tables.
fn copy_poc_rows(conn: &Connection) -> Result<()> {
    // Roots keep their identity and watch state.
    conn.execute(
        "INSERT INTO roots(id, path, created_at, watch_enabled)
         SELECT id, path, created_at, watch_enabled FROM poc_roots_legacy",
        [],
    )
    .map_err(sqlite_to_store_error)?;

    // Files keep the PoC DocId and gain a root-relative path.
    let rows = {
        let mut statement = conn
            .prepare(
                "SELECT d.id, d.root_id, d.path, d.title, d.ext, d.size, d.modified,
                        d.modified_ns, d.content, d.indexed_at, r.path
                 FROM documents d JOIN poc_roots_legacy r ON r.id = d.root_id
                 ORDER BY d.id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };

    for (
        doc_id,
        root_id,
        path,
        title,
        ext,
        size,
        modified,
        modified_ns,
        content,
        indexed_at,
        root,
    ) in rows
    {
        let rel_path = root_relative(&root, &path);
        conn.execute(
            "INSERT INTO files(
               doc_id, root_id, rel_path, path, title, ext, file_class, size, modified,
               modified_ns, status, indexed_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, 'indexed', ?10)",
            params![
                doc_id,
                root_id,
                rel_path,
                path,
                title,
                ext,
                size,
                modified,
                modified_ns,
                indexed_at
            ],
        )
        .map_err(sqlite_to_store_error)?;
        let file_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO file_contents(file_id, text) VALUES (?1, ?2)",
            params![file_id, content],
        )
        .map_err(sqlite_to_store_error)?;
    }

    // Passages keep the PoC chunk IDs under the `poc-v1` chunking.
    conn.execute(
        "INSERT OR IGNORE INTO chunkings(id, chunking_key, recipe) VALUES (1, ?1, ?2)",
        params![POC_CHUNKING_KEY, POC_CHUNKING_RECIPE],
    )
    .map_err(sqlite_to_store_error)?;
    conn.execute(
        "INSERT INTO passages(
           id, file_id, chunking_id, ordinal, text, start_offset, end_offset, page,
           locator, heading_path, token_len, text_hash, source
         )
         SELECT c.id, f.id, 1, c.ord, c.text, c.start_offset, c.end_offset, c.page,
                NULL, NULL, NULL, NULL, 'extracted'
         FROM chunks c JOIN files f ON f.doc_id = c.doc_id",
        [],
    )
    .map_err(sqlite_to_store_error)?;

    // Settings survive; PoC embedding vectors do not (SPEC-0006-R5).
    conn.execute(
        "INSERT INTO settings(key, value) SELECT key, value FROM poc_settings_legacy",
        [],
    )
    .map_err(sqlite_to_store_error)?;
    conn.execute_batch(
        "DROP TABLE chunks_fts;
         DROP TABLE embeddings;
         DROP TABLE chunks;
         DROP TABLE documents;
         DROP TABLE poc_roots_legacy;
         DROP TABLE poc_settings_legacy;",
    )
    .map_err(sqlite_to_store_error)?;
    Ok(())
}

/// Root-relative path with `/` separators (SPEC-0002 section 9.5.5).
pub(crate) fn root_relative(root: &str, path: &str) -> String {
    let normalized_path = path.replace('\\', "/");
    let normalized_root = root.replace('\\', "/");
    let trimmed_root = normalized_root.trim_end_matches('/');
    if let Some(relative) = normalized_path.strip_prefix(trimmed_root) {
        relative.trim_start_matches('/').to_string()
    } else {
        normalized_path
    }
}

/// The PoC `settings` and `roots` tables must be renamed before the v2 DDL
/// creates tables with those names.
pub(crate) fn prepare_poc_rename(conn: &Connection) -> Result<()> {
    for (from, to) in [
        ("settings", "poc_settings_legacy"),
        ("roots", "poc_roots_legacy"),
    ] {
        let exists: Option<String> = conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![from],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        if exists.is_some() {
            conn.execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
                .map_err(sqlite_to_store_error)?;
        }
    }
    Ok(())
}

/// Create the FTS5 table of every in-SQLite lexical instance that lacks one;
/// an existing table with content behind it is left alone.
///
/// The tokenizer comes from the instance's analyzer: the lexical member of the
/// generation recipe that owns it (SPEC-0006 section 4.4, "analyzer inside").
/// The as-built analyzer renders the same clause this function has always
/// written, so a default store keeps its tables and `build_key` unchanged
/// (R23). External lexical instances own their files and get no table.
pub(crate) fn create_lexical_tables(conn: &Connection) -> Result<()> {
    let mut statement = conn
        .prepare(
            "SELECT i.id, i.backend, g.recipe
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
            ))
        })
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)?;
    drop(statement);
    for (id, backend, recipe) in rows {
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
               text, content='passages', content_rowid='id',
               tokenize='{clause}'
             );"
        ))
        .map_err(sqlite_to_store_error)?;
        if exists.is_none() {
            conn.execute_batch(&format!("INSERT INTO {table}({table}) VALUES('rebuild');"))
                .map_err(sqlite_to_store_error)?;
        }
    }
    Ok(())
}

/// The analyzer of one stored lexical instance.
///
/// A lexical instance always belongs to the generation that created it, so a
/// missing or unreadable recipe is corruption, not a fallback: guessing the
/// tokenizer would silently re-index a corpus differently from its build key.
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
/// and the as-built instances (SPEC-0006-R4, R25, R26).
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

    // Every in-SQLite lexical instance owns one FTS5 table.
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
