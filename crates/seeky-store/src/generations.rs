//! Generation recipes, keys, lifecycle, `GENERATION.json`, outbox replay, and
//! recovery checks (SPEC-0006 sections 4.1, 4.3, 5.3, 5.5).
//!
//! WP-2.4 owns the skeleton: recipe canonicalization and keys, begin/promote/
//! abandon, the on-disk generation file with checksums, outbox replay, and the
//! conservative collection of retired and abandoned generations. The full
//! coverage, catch-up, and retention rules are WP-3.7 (SPEC-0006-R31-R40).

use crate::error::sqlite_to_store_error;
use crate::writer::live_instances;
use crate::{ExternalIndexApplier, OutboxEntry, Result, StoreError, UnitKind};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    ChannelId, GenerationConflict, GenerationId, GenerationRecipe, IndexKind, Modality,
    StorageEvent, StoreComponent, UnavailableReason,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Lowercase hex blake3 of one key input.
pub(crate) fn hash_key(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn canonical<T: Serialize>(value: &T) -> Result<String> {
    crate::schema::canonical_json(value)
}

/// `recipe_key` of a generation recipe.
pub(crate) fn recipe_key(recipe: &GenerationRecipe) -> Result<String> {
    Ok(hash_key(canonical(recipe)?.as_bytes()))
}

/// `space_key` of an embedding space.
pub(crate) fn space_key(space: &seeky_core::SpaceRecipe) -> Result<String> {
    Ok(hash_key(canonical(space)?.as_bytes()))
}

/// `build_key` of the lexical component.
pub(crate) fn lexical_build_key(
    chunking_key: &str,
    choice: &seeky_core::BackendChoice,
) -> Result<String> {
    let value = serde_json::json!({
        "kind": "lexical",
        "chunking_key": chunking_key,
        "backend": choice,
    });
    Ok(hash_key(canonical(&value)?.as_bytes()))
}

/// `build_key` of the filename component.
pub(crate) fn filename_build_key(choice: &seeky_core::BackendChoice) -> Result<String> {
    let value = serde_json::json!({
        "kind": "filename",
        "backend": choice,
    });
    Ok(hash_key(canonical(&value)?.as_bytes()))
}

/// `build_key` of one vector component.
pub(crate) fn vector_build_key(
    space_key: &str,
    chunking_key: Option<&str>,
    choice: &seeky_core::VectorChoice,
) -> Result<String> {
    let value = serde_json::json!({
        "kind": "vector",
        "space_key": space_key,
        "chunking_key": chunking_key,
        "choice": choice,
    });
    Ok(hash_key(canonical(&value)?.as_bytes()))
}

/// One component of `GENERATION.json` (SPEC-0006 section 4.1).
///
/// The struct is a wire format: fields are written and only the validation
/// fields are read back, so `dead_code` is expected for the rest.
#[allow(dead_code)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ComponentFile {
    kind: String,
    modality: Option<String>,
    backend: String,
    backend_version: u32,
    build_key: String,
    location: String,
    applied_through: u64,
    files: Vec<GenerationArtifact>,
}

/// One checksummed file of an external component.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct GenerationArtifact {
    name: String,
    bytes: u64,
    blake3: String,
}

/// The generation directory manifest.
#[allow(dead_code)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct GenerationFile {
    format: u32,
    generation_id: i64,
    channel: String,
    recipe_key: String,
    space_key: Option<String>,
    components: Vec<ComponentFile>,
}

/// Directory of one generation inside `index/`.
pub(crate) fn generation_dir(index_dir: &Path, generation: GenerationId) -> PathBuf {
    index_dir.join(format!("gen-{}", generation.0))
}

/// Validate a stored relative location and resolve it inside `index/`.
///
/// Only `sqlite`, `gen-<digits>`, and `components/<64 hex>` are accepted; the
/// resolved path must stay under `index/` (SPEC-0006-R1, R37).
pub(crate) fn safe_index_path(index_dir: &Path, relative: &str) -> Result<PathBuf> {
    let inside = || StoreError::Corrupt {
        component: StoreComponent::Index,
    };
    if relative == "sqlite" {
        return Err(inside());
    }
    let mut parts = relative.split('/');
    let first = parts.next().ok_or_else(inside)?;
    let valid = match (first, parts.next(), parts.next()) {
        ("components", Some(key), None) => {
            key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
        }
        (name, None, _) => {
            let digits = name.strip_prefix("gen-").unwrap_or("");
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => false,
    };
    if !valid {
        return Err(inside());
    }
    let path = index_dir.join(relative);
    if !path.starts_with(index_dir) {
        return Err(inside());
    }
    Ok(path)
}

/// Write or refresh `GENERATION.json` for one generation.
pub(crate) fn write_generation_file(
    conn: &Connection,
    index_dir: &Path,
    generation: GenerationId,
) -> Result<()> {
    let (channel, recipe_key, space_key): (String, String, Option<String>) = conn
        .query_row(
            "SELECT channel_id, recipe_key, space_key FROM generations WHERE id = ?1",
            params![generation.0],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(sqlite_to_store_error)?
        .ok_or(StoreError::NotFound(seeky_core::EntityKind::Generation))?;
    let components = load_component_files(conn, generation)?;
    let file = GenerationFile {
        format: 1,
        generation_id: generation.0,
        channel,
        recipe_key,
        space_key,
        components,
    };
    let directory = generation_dir(index_dir, generation);
    std::fs::create_dir_all(&directory).map_err(|error| StoreError::Io(error.kind()))?;
    let temporary = directory.join("GENERATION.json.tmp");
    let final_path = directory.join("GENERATION.json");
    let json = serde_json::to_vec_pretty(&file).map_err(|_| StoreError::Corrupt {
        component: StoreComponent::Index,
    })?;
    std::fs::write(&temporary, json).map_err(|error| StoreError::Io(error.kind()))?;
    if let Ok(handle) = std::fs::File::open(&temporary) {
        let _ = handle.sync_all();
    }
    std::fs::rename(&temporary, &final_path).map_err(|error| StoreError::Io(error.kind()))?;
    Ok(())
}

fn load_component_files(conn: &Connection, generation: GenerationId) -> Result<Vec<ComponentFile>> {
    let rows = {
        let mut statement = conn
            .prepare(
                "SELECT i.kind, i.modality, i.backend, i.backend_version, i.build_key,
                        i.location, i.applied_through
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1
                 ORDER BY i.id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![generation.0], |row| {
                Ok(ComponentFile {
                    kind: row.get(0)?,
                    modality: row.get(1)?,
                    backend: row.get(2)?,
                    backend_version: u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                    build_key: row.get(4)?,
                    location: row.get(5)?,
                    applied_through: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
                    files: Vec::new(),
                })
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    Ok(rows)
}

/// Begin a building generation for one recipe (SPEC-0006 section 5.3).
///
/// Reuses every instance whose build key already exists (shared component) and
/// abandons an existing building generation of the same channel.
pub(crate) fn begin_generation(
    conn: &Connection,
    index_dir: &Path,
    recipe: &GenerationRecipe,
) -> Result<()> {
    if recipe.format != GenerationRecipe::FORMAT {
        return Err(StoreError::Corrupt {
            component: StoreComponent::Index,
        });
    }
    let channel = recipe.channel.clone();
    let is_text = channel == ChannelId::text();
    if is_text {
        // R26: the text channel's generations always own the lexical and
        // filename components, and an embedding generation also owns the
        // text-vector component. A lexical-only text generation (a temporary
        // state of SPEC-0006 section 5.3) has no embedding space and so no
        // vector instance to require.
        for (present, component) in [
            (recipe.lexical.is_some(), IndexKind::Lexical),
            (recipe.filename.is_some(), IndexKind::Filename),
        ] {
            if !present {
                return Err(StoreError::GenerationConflict(
                    GenerationConflict::ComponentRequired {
                        channel: channel.clone(),
                        component,
                    },
                ));
            }
        }
        if recipe.space.is_some()
            && !recipe
                .vectors
                .iter()
                .any(|choice| choice.modality == Modality::Text)
        {
            return Err(StoreError::GenerationConflict(
                GenerationConflict::ComponentRequired {
                    channel: channel.clone(),
                    component: IndexKind::Vector,
                },
            ));
        }
    } else {
        let offending = if recipe.lexical.is_some() {
            Some(IndexKind::Lexical)
        } else if recipe.filename.is_some() {
            Some(IndexKind::Filename)
        } else if recipe.chunking_key.is_some() {
            Some(IndexKind::Lexical)
        } else {
            None
        };
        if let Some(component) = offending {
            return Err(StoreError::GenerationConflict(
                GenerationConflict::ComponentNotAllowed { channel, component },
            ));
        }
    }
    let modalities = if recipe
        .vectors
        .iter()
        .any(|choice| choice.modality == Modality::Image)
    {
        "[\"text\",\"image\"]"
    } else {
        "[\"text\"]"
    };
    conn.execute(
        "INSERT INTO channels(id, modalities, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET modalities = excluded.modalities",
        params![channel.0, modalities, crate::db::now_secs()],
    )
    .map_err(sqlite_to_store_error)?;

    let building: Option<i64> = conn
        .query_row(
            "SELECT id FROM generations WHERE channel_id = ?1 AND state = 'building'",
            params![channel.0],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    if let Some(id) = building {
        conn.execute(
            "UPDATE generations SET state = 'abandoned' WHERE id = ?1",
            params![id],
        )
        .map_err(sqlite_to_store_error)?;
    }

    let recipe_json = canonical(recipe)?;
    let recipe_key = recipe_key(recipe)?;
    let space = recipe.space.as_ref().map(space_key).transpose()?;
    let chunking_id: Option<i64> = match recipe.chunking_key.as_deref() {
        Some(key) => conn
            .query_row(
                "SELECT id FROM chunkings WHERE chunking_key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?,
        None => None,
    };
    conn.execute(
        "INSERT INTO generations(
           channel_id, state, recipe, recipe_key, space_key, chunking_id, retained, created_at
         ) VALUES (?1, 'building', ?2, ?3, ?4, ?5, 0, ?6)",
        params![
            channel.0,
            recipe_json,
            recipe_key,
            space,
            chunking_id,
            crate::db::now_secs()
        ],
    )
    .map_err(sqlite_to_store_error)?;
    let generation = conn.last_insert_rowid();

    let mut components = Vec::new();
    if let (Some(chunking_key), Some(choice)) =
        (recipe.chunking_key.as_deref(), recipe.lexical.as_ref())
    {
        let key = lexical_build_key(chunking_key, choice)?;
        let id = reuse_or_create(conn, "lexical", None, &key, choice, space.as_deref(), None)?;
        components.push(id);
    }
    if let Some(choice) = recipe.filename.as_ref() {
        let key = filename_build_key(choice)?;
        let id = reuse_or_create(conn, "filename", None, &key, choice, space.as_deref(), None)?;
        components.push(id);
    }
    for choice in &recipe.vectors {
        let space = space.as_deref().ok_or(StoreError::Corrupt {
            component: StoreComponent::Index,
        })?;
        let dimension = recipe.space.as_ref().map(|space| space.dimension);
        let parity = recipe
            .space
            .as_ref()
            .map(|space| space.parity_group.clone());
        let key = vector_build_key(space, recipe.chunking_key.as_deref(), choice)?;
        let vector = (
            dimension.unwrap_or(0),
            choice.encoding.as_str(),
            choice.metric,
            parity,
        );
        let id = reuse_or_create(
            conn,
            "vector",
            Some(choice.modality),
            &key,
            &choice.backend,
            Some(space),
            Some(&vector),
        )?;
        components.push(id);
    }
    for instance in components {
        conn.execute(
            "INSERT OR IGNORE INTO generation_components(generation_id, instance_id)
             VALUES (?1, ?2)",
            params![generation, instance],
        )
        .map_err(sqlite_to_store_error)?;
    }
    // A new lexical instance owns a new FTS5 table; existing ones are reused.
    crate::schema::create_lexical_tables(conn)?;
    write_generation_file(conn, index_dir, GenerationId(generation))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn reuse_or_create(
    conn: &Connection,
    kind: &str,
    modality: Option<Modality>,
    build_key: &str,
    backend: &seeky_core::BackendChoice,
    space_key: Option<&str>,
    vector: Option<&(u32, &str, seeky_core::Metric, Option<String>)>,
) -> Result<i64> {
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM index_instances WHERE build_key = ?1",
            params![build_key],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let location = "sqlite";
    conn.execute(
        "INSERT INTO index_instances(
           kind, modality, backend, backend_version, build_key, space_key, parity_group,
           dimension, encoding, metric, location, state, applied_through, units
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'building', 0, 0)",
        params![
            kind,
            modality.map(modality_str),
            backend.backend,
            i64::from(backend.backend_version),
            build_key,
            space_key,
            vector.as_ref().and_then(|(_, _, _, parity)| parity.clone()),
            vector
                .as_ref()
                .map(|(dimension, _, _, _)| i64::from(*dimension)),
            vector.as_ref().map(|(_, encoding, _, _)| *encoding),
            vector.as_ref().map(|(_, _, metric, _)| metric_str(*metric)),
            location
        ],
    )
    .map_err(sqlite_to_store_error)?;
    Ok(conn.last_insert_rowid())
}

fn modality_str(modality: Modality) -> &'static str {
    match modality {
        Modality::Text => "text",
        Modality::Image => "image",
    }
}

fn metric_str(metric: seeky_core::Metric) -> &'static str {
    match metric {
        seeky_core::Metric::Dot => "dot",
        seeky_core::Metric::Cosine => "cosine",
    }
}

/// Promote a building generation in one transaction (SPEC-0006 section 5.3).
///
/// The WP-2.4 skeleton enforces identity, component presence, coverage of the
/// active generation's components, and the parity-group rule for vectors. The
/// full catch-up and integrity rule is R35 (WP-3.7).
pub(crate) fn promote(conn: &Connection, generation: GenerationId) -> Result<()> {
    let state: Option<String> = conn
        .query_row(
            "SELECT state FROM generations WHERE id = ?1",
            params![generation.0],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    match state.as_deref() {
        Some("building") => {}
        Some(_) => {
            return Err(StoreError::GenerationConflict(
                GenerationConflict::NotBuilding(generation),
            ));
        }
        None => return Err(StoreError::NotFound(seeky_core::EntityKind::Generation)),
    }
    let channel: String = conn
        .query_row(
            "SELECT channel_id FROM generations WHERE id = ?1",
            params![generation.0],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    let components: Vec<(i64, String, Option<String>)> = {
        let mut statement = conn
            .prepare(
                "SELECT i.id, i.kind, i.parity_group
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![generation.0], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for (_, kind, parity) in &components {
        if kind == "vector" && parity.is_none() {
            return Err(seeky_core::IndexError::SpaceMismatch.into());
        }
    }

    let active: Option<i64> = conn
        .query_row(
            "SELECT id FROM generations WHERE channel_id = ?1 AND state = 'active'",
            params![channel],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;

    if let Some(active) = active {
        // Coverage: every active component must be present here with at least
        // as many units (deletions never count as coverage).
        let active_components: Vec<(String, Option<String>, i64)> = {
            let mut statement = conn
                .prepare(
                    "SELECT i.kind, i.space_key, i.units
                     FROM index_instances i
                     JOIN generation_components gc ON gc.instance_id = i.id
                     WHERE gc.generation_id = ?1",
                )
                .map_err(sqlite_to_store_error)?;
            statement
                .query_map(params![active], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)?
        };
        for (kind, space, units) in active_components {
            if kind == "vector" {
                // A first model after a lexical-only start grows in place
                // (ADR-0018, SPEC-0006 section 5.3).
                continue;
            }
            let candidate: Option<i64> = conn
                .query_row(
                    "SELECT i.units FROM index_instances i
                     JOIN generation_components gc ON gc.instance_id = i.id
                     WHERE gc.generation_id = ?1 AND i.kind = ?2
                       AND (?3 IS NULL OR i.space_key = ?3)",
                    params![generation.0, kind, space],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sqlite_to_store_error)?;
            let candidate = candidate.ok_or(StoreError::GenerationConflict(
                GenerationConflict::BelowCoverage(generation),
            ))?;
            if candidate < units {
                return Err(StoreError::GenerationConflict(
                    GenerationConflict::BelowCoverage(generation),
                ));
            }
        }
        conn.execute(
            "UPDATE generations SET state = 'retired', retired_at = ?1 WHERE id = ?2",
            params![crate::db::now_secs(), active],
        )
        .map_err(sqlite_to_store_error)?;
    }
    conn.execute(
        "UPDATE generations SET state = 'active', promoted_at = ?1 WHERE id = ?2",
        params![crate::db::now_secs(), generation.0],
    )
    .map_err(sqlite_to_store_error)?;
    for (instance, _, _) in components {
        conn.execute(
            "UPDATE index_instances SET state = 'ready' WHERE id = ?1 AND state = 'building'",
            params![instance],
        )
        .map_err(sqlite_to_store_error)?;
    }
    Ok(())
}

/// Abandon a building generation (SPEC-0006-R38 skeleton).
pub(crate) fn abandon(conn: &Connection, generation: GenerationId) -> Result<()> {
    let changed = conn
        .execute(
            "UPDATE generations SET state = 'abandoned'
             WHERE id = ?1 AND state = 'building'",
            params![generation.0],
        )
        .map_err(sqlite_to_store_error)?;
    if changed == 0 {
        return Err(StoreError::GenerationConflict(
            GenerationConflict::NotBuilding(generation),
        ));
    }
    Ok(())
}

/// Conservative garbage collection: retired and abandoned generations and the
/// component directories no live or retained generation references.
///
/// Every path is validated to stay inside `index/` before anything is deleted
/// (SPEC-0006-R1, R37).
pub(crate) fn collect_garbage(conn: &Connection, index_dir: &Path) -> Result<()> {
    let span = tracing::info_span!("store.gc");
    let _entered = span.enter();
    let retired: Vec<i64> = {
        let mut statement = conn
            .prepare("SELECT id FROM generations WHERE state IN ('retired', 'abandoned')")
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    // Collect and validate every path before deleting anything (R1, R37).
    let mut validated = Vec::with_capacity(retired.len());
    for id in &retired {
        let instances: Vec<(i64, String)> = {
            let mut statement = conn
                .prepare(
                    "SELECT i.id, i.location FROM index_instances i
                     JOIN generation_components gc ON gc.instance_id = i.id
                     WHERE gc.generation_id = ?1",
                )
                .map_err(sqlite_to_store_error)?;
            statement
                .query_map(params![id], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)?
        };
        let mut component_paths = Vec::with_capacity(instances.len());
        for (instance, location) in &instances {
            if location != "sqlite" {
                component_paths.push(safe_index_path(index_dir, location)?);
            }
            let _ = instance;
        }
        validated.push((
            *id,
            generation_dir(index_dir, GenerationId(*id)),
            instances,
            component_paths,
        ));
    }
    let mut referenced: Vec<String> = Vec::new();
    let mut live_instances: std::collections::HashSet<i64> = std::collections::HashSet::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT DISTINCT i.build_key, i.id FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 JOIN generations g ON g.id = gc.generation_id
                 WHERE g.state IN ('active', 'building') OR g.retained = 1",
            )
            .map_err(sqlite_to_store_error)?;
        for row in statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_to_store_error)?
        {
            let (build_key, instance) = row.map_err(sqlite_to_store_error)?;
            referenced.push(build_key);
            live_instances.insert(instance);
        }
    }
    for (id, directory, instances, component_paths) in &validated {
        if directory.exists() {
            std::fs::remove_dir_all(directory).map_err(|error| StoreError::Io(error.kind()))?;
        }
        for (instance, _location) in instances {
            // An instance shared with a live or retained generation stays
            // (SPEC-0006 section 4.1, R37).
            if live_instances.contains(instance) {
                continue;
            }
            for path in component_paths {
                if path.exists() {
                    std::fs::remove_dir_all(path).map_err(|error| StoreError::Io(error.kind()))?;
                }
            }
            let table = crate::db::lexical_table_name(*instance);
            conn.execute_batch(&format!("DROP TABLE IF EXISTS {table}"))
                .map_err(sqlite_to_store_error)?;
            conn.execute(
                "DELETE FROM vector_entries WHERE instance_id = ?1",
                params![instance],
            )
            .map_err(sqlite_to_store_error)?;
            conn.execute(
                "DELETE FROM index_outbox WHERE instance_id = ?1",
                params![instance],
            )
            .map_err(sqlite_to_store_error)?;
            conn.execute(
                "DELETE FROM generation_components WHERE generation_id = ?1 AND instance_id = ?2",
                params![id, instance],
            )
            .map_err(sqlite_to_store_error)?;
            conn.execute(
                "DELETE FROM index_instances WHERE id = ?1",
                params![instance],
            )
            .map_err(sqlite_to_store_error)?;
        }
        conn.execute(
            "UPDATE generations SET state = 'collected' WHERE id = ?1",
            params![id],
        )
        .map_err(sqlite_to_store_error)?;
    }
    // Unreferenced component directories (crash between apply and row write).
    let components_dir = index_dir.join("components");
    if let Ok(entries) = std::fs::read_dir(&components_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if referenced.iter().any(|key| key == name) {
                continue;
            }
            let relative = format!("components/{name}");
            let path = safe_index_path(index_dir, &relative)?;
            if path.exists() {
                std::fs::remove_dir_all(&path).map_err(|error| StoreError::Io(error.kind()))?;
            }
        }
    }
    // Generation directories with no row at all.
    if let Ok(entries) = std::fs::read_dir(index_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.starts_with("gen-") {
                continue;
            }
            let relative = name.to_string();
            let path = safe_index_path(index_dir, &relative)?;
            let id: Option<i64> = conn
                .query_row(
                    "SELECT id FROM generations WHERE id = ?1",
                    params![name.trim_start_matches("gen-").parse::<i64>().unwrap_or(-1)],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sqlite_to_store_error)?;
            if id.is_none() && path.exists() {
                std::fs::remove_dir_all(&path).map_err(|error| StoreError::Io(error.kind()))?;
            }
        }
    }
    Ok(())
}

/// Mark every instance that fails its presence, checksum, or sequence check
/// `invalid` and report it (SPEC-0006-R19).
pub(crate) fn verify_instances(
    conn: &Connection,
    index_dir: &Path,
    commit_seq: u64,
) -> Result<Vec<StorageEvent>> {
    let live = live_instances(conn)?;
    let mut events = Vec::new();
    for instance in &live {
        if instance_reason(conn, index_dir, commit_seq, instance)?.is_none() {
            continue;
        }
        conn.execute(
            "UPDATE index_instances SET state = 'invalid' WHERE id = ?1",
            params![instance.id],
        )
        .map_err(sqlite_to_store_error)?;
        let generation: Option<i64> = conn
            .query_row(
                "SELECT g.id FROM generations g
                 JOIN generation_components gc ON gc.generation_id = g.id
                 WHERE gc.instance_id = ?1
                 ORDER BY g.id DESC LIMIT 1",
                params![instance.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        if let Some(generation) = generation {
            events.push(StorageEvent::InstanceInvalid {
                generation: GenerationId(generation),
                kind: instance.kind,
            });
        }
    }
    Ok(events)
}

fn instance_reason(
    conn: &Connection,
    index_dir: &Path,
    commit_seq: u64,
    instance: &crate::writer::LiveInstance,
) -> Result<Option<UnavailableReason>> {
    if instance.invalid {
        return Ok(Some(UnavailableReason::Corrupt));
    }
    let applied: i64 = conn
        .query_row(
            "SELECT applied_through FROM index_instances WHERE id = ?1",
            params![instance.id],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    if u64::try_from(applied).unwrap_or(0) > commit_seq {
        return Ok(Some(UnavailableReason::AheadOfDatabase));
    }
    if instance.location == "sqlite" {
        if instance.kind == IndexKind::Lexical {
            let table = crate::db::lexical_table_name(instance.id);
            let exists: Option<String> = conn
                .query_row(
                    "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    params![table],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sqlite_to_store_error)?;
            if exists.is_none() {
                return Ok(Some(UnavailableReason::Missing));
            }
        }
        return Ok(None);
    }
    // External instance: directory, manifest, and file checksums.
    let Ok(path) = safe_index_path(index_dir, &instance.location) else {
        return Ok(Some(UnavailableReason::Corrupt));
    };
    if !path.is_dir() {
        return Ok(Some(UnavailableReason::Missing));
    }
    let Some(manifest) = generation_manifest(index_dir, conn, instance.id)? else {
        return Ok(Some(UnavailableReason::Missing));
    };
    let component = {
        let build_key = instance_build_key(conn, instance.id)?;
        manifest
            .components
            .iter()
            .find(|component| component.build_key == build_key)
            .cloned()
    };
    let Some(component) = component else {
        return Ok(Some(UnavailableReason::Missing));
    };
    for artifact in &component.files {
        let file = path.join(&artifact.name);
        let Ok(bytes) = std::fs::read(&file) else {
            return Ok(Some(UnavailableReason::Missing));
        };
        if bytes.len() as u64 != artifact.bytes || hash_key(&bytes) != artifact.blake3 {
            return Ok(Some(UnavailableReason::ChecksumMismatch));
        }
    }
    Ok(None)
}

fn instance_build_key(conn: &Connection, instance_id: i64) -> Result<String> {
    conn.query_row(
        "SELECT build_key FROM index_instances WHERE id = ?1",
        params![instance_id],
        |row| row.get(0),
    )
    .map_err(sqlite_to_store_error)
}

fn generation_manifest(
    index_dir: &Path,
    conn: &Connection,
    instance_id: i64,
) -> Result<Option<GenerationFile>> {
    let generation: Option<i64> = conn
        .query_row(
            "SELECT generation_id FROM generation_components WHERE instance_id = ?1
             ORDER BY generation_id DESC LIMIT 1",
            params![instance_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    let Some(generation) = generation else {
        return Ok(None);
    };
    let path = generation_dir(index_dir, GenerationId(generation)).join("GENERATION.json");
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(None);
    };
    let manifest = serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt {
        component: StoreComponent::Index,
    })?;
    Ok(Some(manifest))
}

/// Replay outbox rows above every external instance's `applied_through` and
/// prune what every live external instance has applied (SPEC-0006-R17).
pub(crate) fn apply_outbox(
    conn: &Connection,
    _commit_seq: u64,
    applier: &dyn ExternalIndexApplier,
) -> Result<()> {
    let instances: Vec<(i64, i64)> = {
        let mut statement = conn
            .prepare(
                "SELECT id, applied_through FROM index_instances
                 WHERE location != 'sqlite' AND state != 'invalid'",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    for (instance, applied) in &instances {
        let entries: Vec<OutboxEntry> = {
            let mut statement = conn
                .prepare(
                    "SELECT seq, unit_kind, unit_id, op FROM index_outbox
                     WHERE instance_id = ?1 AND seq > ?2 ORDER BY seq, unit_kind, unit_id",
                )
                .map_err(sqlite_to_store_error)?;
            statement
                .query_map(params![instance, applied], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(sqlite_to_store_error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(sqlite_to_store_error)?
                .into_iter()
                .map(|(seq, unit_kind, unit_id, op)| {
                    Ok(OutboxEntry {
                        seq: seeky_core::ChangeSeq(u64::try_from(seq).unwrap_or(0)),
                        unit_kind: match unit_kind.as_str() {
                            "visual" => UnitKind::Visual,
                            _ => UnitKind::Passage,
                        },
                        unit_id,
                        upsert: op != "delete",
                    })
                })
                .collect::<Result<Vec<_>>>()?
        };
        if entries.is_empty() {
            continue;
        }
        applier.apply(*instance, &entries)?;
        let through = entries.iter().map(|entry| entry.seq.0).max().unwrap_or(0);
        conn.execute(
            "UPDATE index_instances SET applied_through = ?1 WHERE id = ?2",
            params![i64::try_from(through).unwrap_or(i64::MAX), instance],
        )
        .map_err(sqlite_to_store_error)?;
    }
    // Prune rows every live external instance has applied.
    let minimum: Option<i64> = {
        let mut statement = conn
            .prepare("SELECT MIN(applied_through) FROM index_instances WHERE location != 'sqlite'")
            .map_err(sqlite_to_store_error)?;
        statement
            .query_row([], |row| row.get::<_, Option<i64>>(0))
            .map_err(sqlite_to_store_error)?
    };
    if let Some(minimum) = minimum {
        conn.execute("DELETE FROM index_outbox WHERE seq <= ?1", params![minimum])
            .map_err(sqlite_to_store_error)?;
    }
    Ok(())
}

/// State of one channel's generations for `generation_status`.
pub(crate) struct ChannelGenerations {
    pub(crate) channel: ChannelId,
    pub(crate) active: Option<GenerationId>,
    pub(crate) building: Option<GenerationId>,
}

pub(crate) fn channel_generations(conn: &Connection) -> Result<Vec<ChannelGenerations>> {
    let channels: Vec<String> = {
        let mut statement = conn
            .prepare("SELECT id FROM channels ORDER BY id")
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    let mut result = Vec::with_capacity(channels.len());
    for channel in channels {
        let active: Option<i64> = conn
            .query_row(
                "SELECT id FROM generations WHERE channel_id = ?1 AND state = 'active'",
                params![channel],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        let building: Option<i64> = conn
            .query_row(
                "SELECT id FROM generations WHERE channel_id = ?1 AND state = 'building'",
                params![channel],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite_to_store_error)?;
        result.push(ChannelGenerations {
            channel: ChannelId(channel),
            active: active.map(GenerationId),
            building: building.map(GenerationId),
        });
    }
    Ok(result)
}
