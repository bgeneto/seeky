//! Generation recipes, keys, lifecycle, `GENERATION.json`, promotion, garbage
//! collection, outbox replay, and recovery checks (SPEC-0006 sections 4.1, 4.3,
//! 5.3, 5.5; R31-R40).
//!
//! The lifecycle is blue/green: `BeginGeneration` creates a `building` set of
//! instances, the writer keeps them in step with every committed change
//! (R34), promotion switches the channel in one SQLite transaction only after
//! catch-up, integrity, and coverage checks pass (R35), and garbage collection
//! removes a retired generation once no read snapshot references it (R37).

use crate::error::sqlite_to_store_error;
use crate::writer::{LiveInstance, live_instances};
use crate::{DiskSpace, ExternalIndexApplier, OutboxEntry, Result, StoreError, UnitKind};
use rusqlite::{Connection, OptionalExtension, params};
use seeky_core::{
    ChannelId, GenerationConflict, GenerationId, GenerationRecipe, GenerationState, IndexKind,
    Modality, StorageEvent, StoreComponent, UnavailableReason,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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
    let components = load_component_files(conn, generation, index_dir)?;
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

fn load_component_files(
    conn: &Connection,
    generation: GenerationId,
    index_dir: &Path,
) -> Result<Vec<ComponentFile>> {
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
    let mut rows = rows;
    for component in &mut rows {
        if component.location == "sqlite" {
            continue;
        }
        let directory = index_dir.join(&component.location);
        if let Ok(artifacts) = crate::flat_vector::manifest_artifacts(&directory) {
            component.files = artifacts
                .into_iter()
                .map(|(name, bytes, blake3)| GenerationArtifact {
                    name,
                    bytes,
                    blake3,
                })
                .collect();
        }
    }
    Ok(rows)
}

/// Bytes of element storage for one vector of `encoding` (SPEC-0006 §5.6).
fn vector_bytes_per_unit(encoding: &str, dimension: u32) -> u64 {
    let dimension = u64::from(dimension);
    let bytes = match encoding {
        "int8" => dimension,
        "binary" => dimension.div_ceil(8),
        // `f32le` as built; an unknown encoding is priced as f32.
        _ => dimension.saturating_mul(4),
    };
    bytes.saturating_add(64)
}

/// Bytes the embedding cache holds for one unit of `dimension` (SPEC-0006-R41).
///
/// Every vector is also cached as one `f16le` row inside `seeky.db`, so the
/// cache is part of a build's footprint; the 64 bytes cover the rowid table's
/// per-row overhead and key.
fn cache_bytes_per_unit(dimension: u32) -> u64 {
    u64::from(dimension).saturating_mul(2).saturating_add(64)
}

/// Estimated bytes one build needs before it starts (SPEC-0006-R39, §5.6).
///
/// `units × bytes_per_unit(encoding, dimension)` per new vector instance plus
/// the `embedding_cache` row each unit also writes, plus 10 % slack. The
/// as-built lexical and filename components live inside `seeky.db`, so their
/// growth is part of the database file the build shares with the active
/// generation and cannot be attributed to the candidate; the vector and cache
/// estimate dominates on any semantic build. The formula is provisional and is
/// checked against the WP-3.7 report's measured numbers.
pub(crate) fn estimate_build_bytes(conn: &Connection, recipe: &GenerationRecipe) -> Result<u64> {
    let units: i64 = if recipe.channel == ChannelId::text() {
        match recipe.chunking_key.as_deref() {
            Some(key) => conn
                .query_row(
                    "SELECT COUNT(*) FROM passages WHERE chunking_id =
                       (SELECT id FROM chunkings WHERE chunking_key = ?1)",
                    params![key],
                    |row| row.get(0),
                )
                .map_err(sqlite_to_store_error)?,
            None => conn
                .query_row("SELECT COUNT(*) FROM passages", [], |row| row.get(0))
                .map_err(sqlite_to_store_error)?,
        }
    } else {
        conn.query_row("SELECT COUNT(*) FROM visual_units", [], |row| row.get(0))
            .map_err(sqlite_to_store_error)?
    };
    let units = u64::try_from(units).unwrap_or(0);
    let dimension = recipe.space.as_ref().map_or(0, |space| space.dimension);
    let mut bytes = 0_u64;
    for choice in &recipe.vectors {
        bytes = bytes.saturating_add(
            vector_bytes_per_unit(&choice.encoding, dimension).saturating_mul(units),
        );
    }
    if !recipe.vectors.is_empty() {
        // One `embedding_cache` row per unit, whatever the vector encoding.
        bytes = bytes.saturating_add(cache_bytes_per_unit(dimension).saturating_mul(units));
    }
    Ok(bytes.saturating_add(bytes / 10))
}

/// Refuse a build whose estimate does not fit the free space (SPEC-0006-R39).
///
/// An unknown free space (`Io`) disables the check instead of refusing every
/// build, so a platform without a usable probe keeps working.
fn check_disk_space(
    conn: &Connection,
    disk: &dyn DiskSpace,
    min_free_bytes: u64,
    recipe: &GenerationRecipe,
) -> Result<u64> {
    let needed = estimate_build_bytes(conn, recipe)?;
    let Ok(available) = disk.free_bytes() else {
        return Ok(needed);
    };
    if available.saturating_sub(needed) < min_free_bytes {
        return Err(StoreError::InsufficientDisk { needed, available });
    }
    Ok(needed)
}

/// Begin a building generation for one recipe (SPEC-0006 §5.3, R34, R38).
///
/// The candidate is a *new* generation row with fresh `building` instances for
/// every component whose build key it does not share; the active generation
/// keeps serving. A second request for the same channel abandons the current
/// `building` generation, and a request that does not fit the free space is
/// refused before anything is written (R39).
pub(crate) fn begin_generation(
    conn: &Connection,
    index_dir: &Path,
    disk: &dyn DiskSpace,
    min_free_bytes: u64,
    recipe: &GenerationRecipe,
) -> Result<Vec<StorageEvent>> {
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
    // R39: a build that cannot fit is refused before any row or file exists,
    // so the active generation keeps serving untouched.
    check_disk_space(conn, disk, min_free_bytes, recipe)?;
    let mut events = Vec::new();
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
        crate::jobs::settle_unused(conn)?;
        events.push(StorageEvent::GenerationStateChanged {
            channel: channel.clone(),
            generation: GenerationId(id),
            state: GenerationState::Abandoned,
        });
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
        if choice.backend.backend == crate::flat_vector::FLAT_INT8_MMAP {
            let vector_space = seeky_core::VectorSpace {
                space_key: space.to_string(),
                parity_group: recipe
                    .space
                    .as_ref()
                    .map(|space| space.parity_group.clone())
                    .unwrap_or_default(),
                modality: choice.modality,
                dimension: recipe.space.as_ref().map_or(0, |space| space.dimension),
                encoding: choice.encoding.clone(),
                metric: choice.metric,
            };
            let directory = index_dir.join(format!("components/{key}"));
            let probe = crate::flat_vector::ProbeConfig::parse(&choice.backend.config);
            let mut writer = crate::flat_vector::FlatInt8MmapWriter::open_with_probe(
                &directory,
                &vector_space,
                probe,
            )?;
            writer.commit(seeky_core::ChangeSeq(crate::schema::read_commit_seq(conn)?))?;
        }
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
    events.push(StorageEvent::GenerationStateChanged {
        channel,
        generation: GenerationId(generation),
        state: GenerationState::Building,
    });
    Ok(events)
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
    let location = if backend.backend == crate::flat_vector::FLAT_INT8_MMAP {
        format!("components/{build_key}")
    } else {
        "sqlite".to_string()
    };
    // A new instance is born empty and is therefore caught up with every change
    // committed so far: the writer applies each later change to it, and the
    // build supplies its historical units. Recording the sequence in force
    // keeps the R35 catch-up rule about *stale* instances, not new ones.
    let commit_seq = crate::schema::read_commit_seq(conn)?;
    conn.execute(
        "INSERT INTO index_instances(
           kind, modality, backend, backend_version, build_key, space_key, parity_group,
           dimension, encoding, metric, location, state, applied_through, units
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'building', ?12, 0)",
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
            location,
            i64::try_from(commit_seq).unwrap_or(i64::MAX)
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

/// One component row of a generation while promoting or collecting.
struct ComponentRow {
    id: i64,
    kind: String,
    modality: Option<String>,
    parity_group: Option<String>,
    location: String,
    applied_through: i64,
    units: i64,
}

fn components_of(conn: &Connection, generation: GenerationId) -> Result<Vec<ComponentRow>> {
    let rows = {
        let mut statement = conn
            .prepare(
                "SELECT i.id, i.kind, i.modality, i.parity_group, i.location,
                        i.applied_through, i.units
                 FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1
                 ORDER BY i.id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map(params![generation.0], |row| {
                Ok(ComponentRow {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    modality: row.get(2)?,
                    parity_group: row.get(3)?,
                    location: row.get(4)?,
                    applied_through: row.get(5)?,
                    units: row.get(6)?,
                })
            })
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    Ok(rows)
}

fn kind_of(kind: &str) -> Result<IndexKind> {
    match kind {
        "lexical" => Ok(IndexKind::Lexical),
        "filename" => Ok(IndexKind::Filename),
        "vector" => Ok(IndexKind::Vector),
        _ => Err(StoreError::Corrupt {
            component: StoreComponent::Index,
        }),
    }
}

/// What the promotion gate compares of one component (SPEC-0006-R35): its
/// units, and of a vector component without the passages of data files. A new
/// model makes none for them, while an older version left some in the active
/// generation.
fn comparable_units(conn: &Connection, component: &ComponentRow) -> Result<i64> {
    let units = component_units(conn, component)?;
    if component.kind != "vector" {
        return Ok(units);
    }
    Ok(units - data_file_vectors(conn, component.id)?)
}

/// The vector entries of one instance that are passages of data files.
fn data_file_vectors(conn: &Connection, instance: i64) -> Result<i64> {
    let extensions = vec!["?"; seeky_core::DATA_EXTENSIONS.len()].join(",");
    let mut parameters: Vec<&dyn rusqlite::ToSql> = vec![&instance];
    parameters.extend(
        seeky_core::DATA_EXTENSIONS
            .iter()
            .map(|extension| extension as &dyn rusqlite::ToSql),
    );
    conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM files f
             CROSS JOIN passages p ON p.file_id = f.id
             JOIN vector_entries ve ON ve.instance_id = ? AND ve.unit_kind = 'passage'
                                   AND ve.unit_id = p.id
             WHERE lower(f.ext) IN ({extensions})"
        ),
        parameters.as_slice(),
        |row| row.get(0),
    )
    .map_err(sqlite_to_store_error)
}

/// Real unit count of one component as SQLite holds it (SPEC-0006-R35).
///
/// The recorded `units` column is a summary refreshed by the writer; promotion
/// counts what the instance actually holds so an empty or partial rebuild can
/// never replace a complete generation. An external instance reports its
/// recorded count, which its own `applied_through` and checksum checks gate.
fn component_units(conn: &Connection, component: &ComponentRow) -> Result<i64> {
    if component.location != "sqlite" {
        return Ok(component.units);
    }
    match component.kind.as_str() {
        "lexical" => {
            let table = crate::db::lexical_table_name(component.id);
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .map_err(|_| StoreError::Corrupt {
                component: StoreComponent::Index,
            })
        }
        "vector" => conn
            .query_row(
                "SELECT COUNT(*) FROM vector_entries WHERE instance_id = ?1",
                params![component.id],
                |row| row.get(0),
            )
            .map_err(sqlite_to_store_error),
        // The filename index reads the `files` table; the count is the corpus.
        _ => conn
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
            .map_err(sqlite_to_store_error),
    }
}

/// Promote a building generation in one transaction (SPEC-0006 §5.3, R35).
///
/// The candidate becomes active only when it is caught up to the committed
/// sequence, every external component passes its presence and checksum checks,
/// and each component covers at least as many units as the active generation's
/// component of the same kind and modality (counted over the same
/// `commit_seq`, so a deletion never counts as coverage). A vector component
/// without a parity group is never promoted (R32). The switch is one UPDATE pair
/// inside the caller's transaction; the caller publishes the new snapshot after
/// the commit, so a reader sees either the old or the new generation for every
/// component and never a mix.
pub(crate) fn promote(
    conn: &Connection,
    index_dir: &Path,
    generation: GenerationId,
) -> Result<Vec<StorageEvent>> {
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
    let commit_seq = crate::schema::read_commit_seq(conn)?;
    let components = components_of(conn, generation)?;
    for component in &components {
        if u64::try_from(component.applied_through).unwrap_or(0) < commit_seq {
            return Err(StoreError::GenerationConflict(
                GenerationConflict::NotCaughtUp(generation),
            ));
        }
        if component.kind == "vector" && component.parity_group.is_none() {
            return Err(seeky_core::IndexError::SpaceMismatch.into());
        }
        // Integrity: an external instance must still be present and match its
        // checksums before it can become the served one.
        if component.location != "sqlite" {
            let live = LiveInstance {
                id: component.id,
                kind: kind_of(&component.kind)?,
                backend: conn
                    .query_row(
                        "SELECT backend FROM index_instances WHERE id = ?1",
                        params![component.id],
                        |row| row.get(0),
                    )
                    .map_err(sqlite_to_store_error)?,
                location: component.location.clone(),
                invalid: false,
            };
            if instance_reason(conn, index_dir, commit_seq, &live, true)?.is_some() {
                return Err(StoreError::Corrupt {
                    component: StoreComponent::Index,
                });
            }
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
        // Coverage: for every active component there must be a candidate
        // component of the same kind and modality with at least as many units.
        // A lexical-only active generation has no vector component, so the
        // first model starts at 0 ≥ 0 and semantic coverage grows in place
        // (ADR-0018, §5.3).
        for expected in components_of(conn, GenerationId(active))? {
            let candidate = components
                .iter()
                .find(|row| row.kind == expected.kind && row.modality == expected.modality);
            let Some(candidate) = candidate else {
                return Err(StoreError::GenerationConflict(
                    GenerationConflict::BelowCoverage(generation),
                ));
            };
            if comparable_units(conn, candidate)? < comparable_units(conn, &expected)? {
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
        crate::jobs::settle_unused(conn)?;
    }
    conn.execute(
        "UPDATE generations SET state = 'active', promoted_at = ?1 WHERE id = ?2",
        params![crate::db::now_secs(), generation.0],
    )
    .map_err(sqlite_to_store_error)?;
    for component in &components {
        conn.execute(
            "UPDATE index_instances SET state = 'ready' WHERE id = ?1 AND state = 'building'",
            params![component.id],
        )
        .map_err(sqlite_to_store_error)?;
    }
    let mut events = Vec::new();
    if let Some(active) = active {
        events.push(StorageEvent::GenerationStateChanged {
            channel: ChannelId(channel.clone()),
            generation: GenerationId(active),
            state: GenerationState::Retired,
        });
    }
    events.push(StorageEvent::GenerationStateChanged {
        channel: ChannelId(channel),
        generation,
        state: GenerationState::Active,
    });
    Ok(events)
}

/// Abandon a building generation (SPEC-0006-R38).
pub(crate) fn abandon(conn: &Connection, generation: GenerationId) -> Result<Vec<StorageEvent>> {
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
    crate::jobs::settle_unused(conn)?;
    let channel: String = conn
        .query_row(
            "SELECT channel_id FROM generations WHERE id = ?1",
            params![generation.0],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    Ok(vec![StorageEvent::GenerationStateChanged {
        channel: ChannelId(channel),
        generation,
        state: GenerationState::Abandoned,
    }])
}

fn directory_bytes(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            total = total.saturating_add(directory_bytes(&entry.path()));
        } else {
            total = total.saturating_add(metadata.len());
        }
    }
    total
}

/// Garbage collection of superseded generations (SPEC-0006 §5.3, R37).
///
/// A `retired` or `abandoned` generation is collected only when no read
/// snapshot still references it (`blocked` answers that) and it is not
/// `retained`. Component directories are shared by build key, so an instance
/// lives while any live, retained, or still-referenced generation owns it.
/// Cache rows of a space no surviving generation uses are deleted, because
/// keeping a retired space is only useful for a rollback the spec does not
/// offer (Q6). Every step is idempotent, so a collection interrupted by a crash
/// resumes on the next open; every path is validated to stay inside `index/`
/// before anything is deleted (R1).
pub(crate) fn collect_garbage(
    conn: &Connection,
    index_dir: &Path,
    blocked: &dyn Fn(GenerationId) -> bool,
    abort_after_directory: bool,
) -> Result<Vec<StorageEvent>> {
    let span = tracing::info_span!("store.gc");
    let _entered = span.enter();
    let retired: Vec<i64> = {
        let mut statement = conn
            .prepare(
                "SELECT id FROM generations
                 WHERE state IN ('retired', 'abandoned') AND retained = 0
                 ORDER BY id",
            )
            .map_err(sqlite_to_store_error)?;
        statement
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(sqlite_to_store_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite_to_store_error)?
    };
    // A generation a reader still holds stays, and so does every component it
    // owns; deleting underneath a pinned snapshot would break that reader.
    let collectible: Vec<i64> = retired
        .into_iter()
        .filter(|id| !blocked(GenerationId(*id)))
        .collect();
    // Collect and validate every path before deleting anything (R1, R37).
    let mut validated = Vec::with_capacity(collectible.len());
    for id in &collectible {
        let raw_instances: Vec<(i64, String)> = {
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
        let mut instances = Vec::with_capacity(raw_instances.len());
        for (instance_id, location) in raw_instances {
            let external_path = if location == "sqlite" {
                None
            } else {
                Some(safe_index_path(index_dir, &location)?)
            };
            instances.push((instance_id, external_path));
        }
        validated.push((*id, generation_dir(index_dir, GenerationId(*id)), instances));
    }

    let mut freed = 0u64;
    let mut events = Vec::with_capacity(collectible.len());
    let mut candidate_instances: std::collections::BTreeMap<i64, Option<PathBuf>> =
        std::collections::BTreeMap::new();

    // Phase 1: retire every collectible generation's directory, component
    // links, and state first so no generation_components row blocks deleting
    // an instance shared only among collectible generations or already
    // collected generations (SPEC-0006-R37).
    for (id, directory, instances) in &validated {
        if directory.exists() {
            crate::flat_vector::invalidate_snapshot_cache(directory);
            freed = freed.saturating_add(directory_bytes(directory));
            std::fs::remove_dir_all(directory).map_err(|error| StoreError::Io(error.kind()))?;
            // Fault injection for the crash test: the directory is gone and the
            // rows are not yet collected, which is exactly the state a resume
            // has to finish (R37).
            if abort_after_directory {
                std::process::abort();
            }
        }
        conn.execute(
            "DELETE FROM generation_components WHERE generation_id = ?1",
            params![id],
        )
        .map_err(sqlite_to_store_error)?;
        conn.execute(
            "UPDATE generations SET state = 'collected' WHERE id = ?1",
            params![id],
        )
        .map_err(sqlite_to_store_error)?;
        crate::status_rows::forget_generation(conn, *id)?;
        for (instance_id, path) in instances {
            candidate_instances
                .entry(*instance_id)
                .or_insert_with(|| path.clone());
        }
        let channel: String = conn
            .query_row(
                "SELECT channel_id FROM generations WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(sqlite_to_store_error)?;
        events.push(StorageEvent::GenerationStateChanged {
            channel: ChannelId(channel),
            generation: GenerationId(*id),
            state: GenerationState::Collected,
        });
    }
    // Also prune any stale generation_components rows left behind by an older
    // build on already-collected generations so future instance deletion never
    // fails a foreign-key constraint.
    conn.execute(
        "DELETE FROM generation_components
         WHERE generation_id IN (SELECT id FROM generations WHERE state = 'collected')",
        [],
    )
    .map_err(sqlite_to_store_error)?;

    // Phase 2: every surviving non-collected generation (active, building,
    // retained, or pinned by a live reader lease) keeps all of its instances
    // and component directories intact.
    let mut referenced: HashSet<String> = HashSet::new();
    let mut live_instances: HashSet<i64> = HashSet::new();
    {
        let mut statement = conn
            .prepare(
                "SELECT DISTINCT i.build_key, i.id FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 JOIN generations g ON g.id = gc.generation_id
                 WHERE g.state != 'collected'",
            )
            .map_err(sqlite_to_store_error)?;
        for row in statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_to_store_error)?
        {
            let (build_key, instance) = row.map_err(sqlite_to_store_error)?;
            referenced.insert(build_key);
            live_instances.insert(instance);
        }
    }

    for (instance, external_path) in &candidate_instances {
        if live_instances.contains(instance) {
            continue;
        }
        if let Some(path) = external_path
            && path.exists()
        {
            // Release the mappings a reader cached for this component before
            // it is unlinked; an open mapping delays reclamation on Windows
            // and fails the unlink outright where delete sharing is refused.
            crate::flat_vector::invalidate_snapshot_cache(path);
            freed = freed.saturating_add(directory_bytes(path));
            std::fs::remove_dir_all(path).map_err(|error| StoreError::Io(error.kind()))?;
        }
        let table = crate::db::lexical_table_name(*instance);
        conn.execute_batch(&format!("DROP TABLE IF EXISTS {table}"))
            .map_err(sqlite_to_store_error)?;
        let removed = conn
            .execute(
                "DELETE FROM vector_entries WHERE instance_id = ?1",
                params![instance],
            )
            .map_err(sqlite_to_store_error)?;
        if removed > 0 {
            crate::status_rows::Totals::forget(conn)?;
        }
        conn.execute(
            "DELETE FROM index_outbox WHERE instance_id = ?1",
            params![instance],
        )
        .map_err(sqlite_to_store_error)?;
        conn.execute(
            "DELETE FROM index_instances WHERE id = ?1",
            params![instance],
        )
        .map_err(sqlite_to_store_error)?;
    }
    // Phase 3: always sweep crash-orphan directories and unreferenced spaces
    // even when no retired generation was collected in this pass.
    // Unreferenced component directories (crash between apply and row write).
    let components_dir = index_dir.join("components");
    if let Ok(entries) = std::fs::read_dir(&components_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if referenced.contains(name) {
                continue;
            }
            let relative = format!("components/{name}");
            let path = safe_index_path(index_dir, &relative)?;
            if path.exists() {
                crate::flat_vector::invalidate_snapshot_cache(&path);
                freed = freed.saturating_add(directory_bytes(&path));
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
                crate::flat_vector::invalidate_snapshot_cache(&path);
                freed = freed.saturating_add(directory_bytes(&path));
                std::fs::remove_dir_all(&path).map_err(|error| StoreError::Io(error.kind()))?;
            }
        }
    }
    // Embedding-cache rows of a space no surviving generation references.
    sweep_stale_spaces(conn, "embedding_cache")?;
    // Their orphan records go with them (SPEC-0007-R51).
    sweep_stale_spaces(conn, "embedding_cache_orphans")?;
    tracing::debug!(
        generations = events.len(),
        bytes = freed,
        "collected superseded generations"
    );
    Ok(events)
}

/// The first space of `table` after `?1`: one seek on its `space_key` index.
fn next_space_sql(table: &str) -> String {
    format!("SELECT space_key FROM {table} WHERE space_key > ?1 ORDER BY space_key LIMIT 1")
}

/// Delete the rows of `table` whose space no surviving generation references
/// (SPEC-0006-R62).
///
/// The cache holds one row per embedded passage and a handful of spaces, so
/// this seeks from space to space and never visits the rows of a live one.
fn sweep_stale_spaces(conn: &Connection, table: &str) -> Result<()> {
    let mut next = conn
        .prepare(&next_space_sql(table))
        .map_err(sqlite_to_store_error)?;
    let mut space = String::new();
    while let Some(found) = next
        .query_row(params![space], |row| row.get::<_, String>(0))
        .optional()
        .map_err(sqlite_to_store_error)?
    {
        space = found;
        let live: bool = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM generations
                 WHERE state != 'collected' AND space_key = ?1)",
                params![space],
                |row| row.get(0),
            )
            .map_err(sqlite_to_store_error)?;
        if !live {
            conn.execute(
                &format!("DELETE FROM {table} WHERE space_key = ?1"),
                params![space],
            )
            .map_err(sqlite_to_store_error)?;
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
    checksums: bool,
) -> Result<Vec<StorageEvent>> {
    let live = live_instances(conn)?;
    let mut events = Vec::new();
    for instance in &live {
        if instance_reason(conn, index_dir, commit_seq, instance, checksums)?.is_none() {
            continue;
        }
        events.extend(invalidate_instance(conn, instance.id)?);
    }
    Ok(events)
}

/// Mark one instance `invalid`; the event names the newest generation that uses
/// it. An instance that no live generation uses is left alone.
pub(crate) fn invalidate_instance(conn: &Connection, id: i64) -> Result<Option<StorageEvent>> {
    let Some(instance) = live_instances(conn)?
        .into_iter()
        .find(|instance| instance.id == id)
    else {
        return Ok(None);
    };
    conn.execute(
        "UPDATE index_instances SET state = 'invalid' WHERE id = ?1",
        params![id],
    )
    .map_err(sqlite_to_store_error)?;
    let generation: Option<i64> = conn
        .query_row(
            "SELECT g.id FROM generations g
             JOIN generation_components gc ON gc.generation_id = g.id
             WHERE gc.instance_id = ?1
             ORDER BY g.id DESC LIMIT 1",
            params![id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    Ok(generation.map(|generation| StorageEvent::InstanceInvalid {
        generation: GenerationId(generation),
        kind: instance.kind,
    }))
}

fn instance_reason(
    conn: &Connection,
    index_dir: &Path,
    commit_seq: u64,
    instance: &crate::writer::LiveInstance,
    checksums: bool,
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
    if instance.kind == IndexKind::Vector && instance.backend == crate::flat_vector::FLAT_INT8_MMAP
    {
        let Some(component_applied) = crate::flat_vector::applied_through(&path) else {
            return Ok(Some(UnavailableReason::Missing));
        };
        if component_applied > commit_seq {
            return Ok(Some(UnavailableReason::AheadOfDatabase));
        }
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
    // This backend's own manifest is replaced atomically with the files it
    // names; `GENERATION.json` follows it, so a kill between the two leaves an
    // old list there (ADR-0096).
    if instance.kind == IndexKind::Vector && instance.backend == crate::flat_vector::FLAT_INT8_MMAP
    {
        use crate::flat_vector::SegmentCheck;
        let check = if checksums {
            crate::flat_vector::verify_segments(&path, &|| false)
        } else {
            crate::flat_vector::segments_present(&path)
        };
        return Ok(match check {
            SegmentCheck::Sound | SegmentCheck::Cancelled => None,
            SegmentCheck::Missing => Some(UnavailableReason::Missing),
            SegmentCheck::Damaged => Some(UnavailableReason::ChecksumMismatch),
        });
    }
    for artifact in &component.files {
        let file = path.join(&artifact.name);
        if !crate::flat_vector::artifact_matches(&file, artifact.bytes, &artifact.blake3) {
            return Ok(Some(if file.is_file() {
                UnavailableReason::ChecksumMismatch
            } else {
                UnavailableReason::Missing
            }));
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

/// Sweep unreferenced payloads from every external component at startup.
pub(crate) fn sweep_external_components(index_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(index_dir.join("components")) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            crate::flat_vector::sweep_component_orphans(&entry.path());
        }
    }
}

/// Rewrite `GENERATION.json` of the newest generation that uses `instance`.
pub(crate) fn refresh_generation_file(
    conn: &Connection,
    index_dir: &Path,
    instance: i64,
) -> Result<()> {
    let generation: Option<i64> = conn
        .query_row(
            "SELECT generation_id FROM generation_components
             WHERE instance_id = ?1 ORDER BY generation_id DESC LIMIT 1",
            params![instance],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_to_store_error)?;
    if let Some(generation) = generation {
        write_generation_file(conn, index_dir, GenerationId(generation))?;
    }
    Ok(())
}

/// Entries that one call of the applier gets.
const OUTBOX_CHUNK: usize = 8_192;

/// The external instances that [`apply_outbox`] has rows for.
pub(crate) fn queued_instances(conn: &Connection) -> Result<Vec<i64>> {
    let mut statement = conn
        .prepare_cached(
            "SELECT id FROM index_instances i
             WHERE location != 'sqlite' AND state != 'invalid'
               AND EXISTS (
                 SELECT 1 FROM index_outbox o
                 WHERE o.instance_id = i.id AND o.seq > i.applied_through)",
        )
        .map_err(sqlite_to_store_error)?;
    statement
        .query_map([], |row| row.get(0))
        .map_err(sqlite_to_store_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_to_store_error)
}

/// Replay outbox rows above every external instance's `applied_through` and
/// prune what every live external instance has applied (SPEC-0006-R17). Once
/// `stop` holds, the rows that are left stay for the next call.
pub(crate) fn apply_outbox(
    conn: &Connection,
    index_dir: &Path,
    applier: &dyn ExternalIndexApplier,
    stop: &dyn Fn() -> bool,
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
    let commit_seq = crate::schema::read_commit_seq(conn)?;
    let mut changed_instances = Vec::new();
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
        // Bound the vectors decoded into heap at once; a crash can leave a
        // million outbox rows, and the applier's fetched-vector map would
        // otherwise be the whole corpus.
        for (index, chunk) in entries.chunks(OUTBOX_CHUNK).enumerate() {
            if stop() {
                break;
            }
            applier
                .apply(*instance, chunk)
                .map_err(|error| match error {
                    seeky_core::IndexError::DiskFull => StoreError::DiskFull,
                    other => StoreError::Index(other),
                })?;
            let last = chunk.last().map_or(0, |entry| entry.seq.0);
            let through = match entries.get((index + 1) * OUTBOX_CHUNK) {
                // One commit can fill several chunks: it counts as applied with
                // the last of them, or a stop in between would skip its other
                // rows.
                Some(next) if next.seq.0 == last => last.saturating_sub(1),
                Some(_) => last,
                // The commits after it had nothing for this instance. Left
                // behind them, it could not be promoted until its next row.
                None => last.max(commit_seq),
            };
            conn.execute(
                "UPDATE index_instances SET applied_through = ?1 WHERE id = ?2",
                params![i64::try_from(through).unwrap_or(i64::MAX), instance],
            )
            .map_err(sqlite_to_store_error)?;
        }
        changed_instances.push(*instance);
    }
    for instance in changed_instances {
        refresh_generation_file(conn, index_dir, instance)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::StatementStatus;

    /// A store schema with `rows` cached vectors in each named space.
    fn cache_with(spaces: &[&str], rows: usize) -> Connection {
        let mut conn = Connection::open_in_memory().expect("memory database");
        crate::schema::create_latest_schema(&mut conn, &crate::BackendDefaults::default())
            .expect("schema");
        for space in spaces {
            for row in 0..rows {
                let key = row.to_le_bytes().to_vec();
                conn.execute(
                    "INSERT INTO embedding_cache
                       (space_key, embed_key, encoding, dimension, vector, created_at)
                     VALUES (?1, ?2, 'i8', 1, x'00', 0)",
                    params![space, key],
                )
                .expect("cache row");
                conn.execute(
                    "INSERT INTO embedding_cache_orphans(space_key, embed_key, orphaned_at)
                     VALUES (?1, ?2, 0)",
                    params![space, key],
                )
                .expect("orphan row");
            }
        }
        conn
    }

    fn spaces_of(conn: &Connection, table: &str) -> Vec<String> {
        conn.prepare(&format!(
            "SELECT DISTINCT space_key FROM {table} ORDER BY 1"
        ))
        .expect("statement")
        .query_map([], |row| row.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("spaces")
    }

    #[derive(Default)]
    struct Applied(std::sync::Mutex<std::collections::BTreeSet<i64>>);

    impl ExternalIndexApplier for Applied {
        fn apply(
            &self,
            _instance_id: i64,
            entries: &[OutboxEntry],
        ) -> std::result::Result<(), seeky_core::IndexError> {
            let mut units = self.0.lock().expect("lock");
            units.extend(entries.iter().map(|entry| entry.unit_id));
            Ok(())
        }
    }

    // SPEC-0006-R17: a stop between the steps of one commit leaves all its rows
    // for the next call; the commit before it is done with.
    #[test]
    fn commit_with_a_long_outbox_is_never_half_applied() {
        let conn = cache_with(&[], 0);
        let dir = tempfile::tempdir().expect("directory");
        conn.execute(
            "INSERT INTO index_instances(id, kind, backend, backend_version, build_key, location, state)
             VALUES (900, 'vector', 'flat', 1, 'test', 'components/test', 'ready')",
            [],
        )
        .expect("instance");
        let units = 2 * OUTBOX_CHUNK as i64;
        conn.execute(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?1)
             INSERT INTO index_outbox(seq, instance_id, unit_kind, unit_id, op)
             SELECT CASE WHEN x < 10 THEN 1 ELSE 2 END, 900, 'passage', x, 'delete' FROM n",
            [units],
        )
        .expect("outbox");
        // The third commit has no row for the instance.
        crate::schema::write_commit_seq(&conn, 3).expect("sequence");
        let applied = Applied::default();
        let state = || -> (i64, i64) {
            conn.query_row(
                "SELECT applied_through, (SELECT COUNT(*) FROM index_outbox)
                 FROM index_instances WHERE id = 900",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("state")
        };

        let steps = std::cell::Cell::new(0);
        apply_outbox(&conn, dir.path(), &applied, &|| {
            steps.set(steps.get() + 1);
            steps.get() > 1
        })
        .expect("first call");
        assert_eq!(applied.0.lock().expect("lock").len(), OUTBOX_CHUNK);
        assert_eq!(state(), (1, units - 9), "the second commit is still owed");

        apply_outbox(&conn, dir.path(), &applied, &|| false).expect("second call");
        assert_eq!(applied.0.lock().expect("lock").len(), units as usize);
        assert_eq!(state(), (3, 0), "caught up with the last commit");
    }

    // SPEC-0006-R62: the sweep runs at every open, so its reads must not grow
    // with the number of cached vectors.
    #[test]
    fn open_does_not_scan_the_embedding_cache() {
        let work = |rows: usize| {
            let conn = cache_with(&["a", "b"], rows);
            ["embedding_cache", "embedding_cache_orphans"].map(|table| {
                let mut next = conn.prepare(&next_space_sql(table)).expect("statement");
                let mut space = String::new();
                while let Some(found) = next
                    .query_row(params![space], |row| row.get::<_, String>(0))
                    .optional()
                    .expect("next space")
                {
                    space = found;
                }
                assert_eq!(space, "b");
                assert_eq!(next.get_status(StatementStatus::FullscanStep), 0, "{table}");
                next.get_status(StatementStatus::VmStep)
            })
        };
        assert_eq!(work(5), work(2_000));
    }

    // SPEC-0006-R62, SPEC-0007-R51: only a space that no surviving generation
    // names goes, whatever its place in the order, with its orphan records.
    #[test]
    fn stale_space_is_still_swept() {
        let conn = cache_with(&["a-stale", "b-live", "c-stale", "d-building"], 3);
        for (space, state) in [
            ("a-stale", "collected"),
            ("b-live", "retired"),
            ("d-building", "building"),
        ] {
            conn.execute(
                "INSERT INTO generations(channel_id, state, recipe, recipe_key, space_key, created_at)
                 SELECT channel_id, ?2, recipe, ?1, ?1, 0 FROM generations LIMIT 1",
                params![space, state],
            )
            .expect("generation");
        }
        for table in ["embedding_cache", "embedding_cache_orphans"] {
            sweep_stale_spaces(&conn, table).expect("sweep");
            assert_eq!(spaces_of(&conn, table), ["b-live", "d-building"], "{table}");
        }
    }
}
