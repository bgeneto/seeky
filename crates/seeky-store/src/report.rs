//! `storage_report()` and `generation_status()` (SPEC-0006-R14, section 4.5).
//!
//! The report never reads a user file: it sums the store's own files and the
//! SQLite-resident components and reports unit counts per generation.

use crate::error::sqlite_to_store_error;
use crate::generations;
use crate::{Result, StoreError};
use rusqlite::{Connection, OptionalExtension};
use seeky_core::{ChannelId, GenerationId, IndexKind, Modality};
use serde::Serialize;
use std::path::Path;

/// Bytes of one index instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct InstanceStorage {
    /// Instance row identifier.
    pub instance_id: i64,
    /// Lexical, filename, or vector.
    pub kind: IndexKind,
    /// Whether the bytes live outside SQLite.
    pub external: bool,
    /// Bytes on disk (0 for SQLite-resident instances).
    pub bytes: u64,
}

/// Unit counts of one generation component.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ComponentStatus {
    /// Instance row identifier.
    pub instance_id: i64,
    /// Lexical, filename, or vector.
    pub kind: IndexKind,
    /// Vector modality.
    pub modality: Option<Modality>,
    /// Content-addressed build key (no path).
    pub build_key: String,
    /// Active or building.
    pub state: String,
    /// Units recorded at the last write.
    pub units: u64,
    /// Highest change applied to this component.
    pub applied_through: u64,
}

/// One channel's generation view; contains no path or content.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct GenerationStatus {
    /// Channel.
    pub channel: ChannelId,
    /// Active generation.
    pub active: Option<GenerationId>,
    /// Building generation.
    pub building: Option<GenerationId>,
    /// Recipe key of the active generation (a hash; no recipe element, path,
    /// or content is disclosed).
    pub active_recipe_key: Option<String>,
    /// Recipe key of the building generation.
    pub building_recipe_key: Option<String>,
    /// Components of the active and building generations.
    pub components: Vec<ComponentStatus>,
}

/// Bytes per store component and unit counts per generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StorageReport {
    /// `seeky.db` size.
    pub database_bytes: u64,
    /// `seeky.db-wal` size when present.
    pub wal_bytes: u64,
    /// Bytes held by the embedding cache; part of `database_bytes` as built,
    /// reported separately and never counted twice.
    pub cache_bytes: u64,
    /// One entry per index instance.
    pub index_instances: Vec<InstanceStorage>,
    /// Generation and unit counts.
    pub generations: Vec<GenerationStatus>,
}

impl StorageReport {
    /// Actual on-disk bytes of the store.
    ///
    /// The embedding cache lives inside `seeky.db` as built, so `cache_bytes` is
    /// a breakdown of `database_bytes` and never added again; only the external
    /// index instances hold bytes of their own (SPEC-0006-R14).
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.database_bytes
            .saturating_add(self.wal_bytes)
            .saturating_add(
                self.index_instances
                    .iter()
                    .map(|instance| instance.bytes)
                    .fold(0u64, u64::saturating_add),
            )
    }
}

fn file_bytes(path: &Path) -> u64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

fn directory_bytes(path: &Path) -> u64 {
    let mut total: u64 = 0;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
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

/// Build the storage report from an open read connection.
pub(crate) fn storage_report(conn: &Connection, data_dir: &Path) -> Result<StorageReport> {
    let database_bytes = file_bytes(&data_dir.join("seeky.db"));
    let wal_bytes = file_bytes(&data_dir.join("seeky.db-wal"));
    let cache_bytes: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(LENGTH(vector)), 0) FROM embedding_cache",
            [],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    let mut index_instances = Vec::new();
    {
        let mut statement = conn
            .prepare("SELECT id, kind, location FROM index_instances ORDER BY id")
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
        for (instance_id, kind, location) in rows {
            let kind = match kind.as_str() {
                "lexical" => IndexKind::Lexical,
                "filename" => IndexKind::Filename,
                "vector" => IndexKind::Vector,
                _ => {
                    return Err(StoreError::Corrupt {
                        component: seeky_core::StoreComponent::Index,
                    });
                }
            };
            let external = location != "sqlite";
            let bytes = if external {
                match generations::safe_index_path(&data_dir.join("index"), &location) {
                    Ok(path) => directory_bytes(&path),
                    Err(_) => 0,
                }
            } else {
                0
            };
            index_instances.push(InstanceStorage {
                instance_id,
                kind,
                external,
                bytes,
            });
        }
    }
    let generations = generation_status_of(conn)?;
    Ok(StorageReport {
        database_bytes,
        wal_bytes,
        cache_bytes: u64::try_from(cache_bytes).unwrap_or(0),
        index_instances,
        generations,
    })
}

/// Per-channel generation status with unit counts and no paths.
pub(crate) fn generation_status_of(conn: &Connection) -> Result<Vec<GenerationStatus>> {
    let channels = generations::channel_generations(conn)?;
    let mut result = Vec::with_capacity(channels.len());
    for channel in channels {
        let mut components = Vec::new();
        for generation in [channel.active, channel.building].into_iter().flatten() {
            let rows: Vec<ComponentStatus> = {
                let mut statement = conn
                    .prepare(
                        "SELECT i.id, i.kind, i.modality, i.build_key, i.state, i.units,
                                i.applied_through
                         FROM index_instances i
                         JOIN generation_components gc ON gc.instance_id = i.id
                         WHERE gc.generation_id = ?1
                         ORDER BY i.id",
                    )
                    .map_err(sqlite_to_store_error)?;
                statement
                    .query_map(rusqlite::params![generation.0], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, i64>(5)?,
                            row.get::<_, i64>(6)?,
                        ))
                    })
                    .map_err(sqlite_to_store_error)?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sqlite_to_store_error)?
                    .into_iter()
                    .map(|(id, kind, modality, build_key, state, units, applied)| {
                        let kind = match kind.as_str() {
                            "lexical" => IndexKind::Lexical,
                            "filename" => IndexKind::Filename,
                            _ => IndexKind::Vector,
                        };
                        ComponentStatus {
                            instance_id: id,
                            kind,
                            modality: match modality.as_deref() {
                                Some("text") => Some(Modality::Text),
                                Some("image") => Some(Modality::Image),
                                _ => None,
                            },
                            build_key,
                            state,
                            units: u64::try_from(units).unwrap_or(0),
                            applied_through: u64::try_from(applied).unwrap_or(0),
                        }
                    })
                    .collect()
            };
            components.extend(rows);
        }
        result.push(GenerationStatus {
            channel: channel.channel,
            active: channel.active,
            building: channel.building,
            active_recipe_key: recipe_key_of(conn, channel.active)?,
            building_recipe_key: recipe_key_of(conn, channel.building)?,
            components,
        });
    }
    Ok(result)
}

/// The recorded recipe key of one generation; `None` when there is none.
fn recipe_key_of(conn: &Connection, generation: Option<GenerationId>) -> Result<Option<String>> {
    let Some(generation) = generation else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT recipe_key FROM generations WHERE id = ?1",
        rusqlite::params![generation.0],
        |row| row.get(0),
    )
    .optional()
    .map_err(sqlite_to_store_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_report_total_bytes_does_not_double_count_embedding_cache() {
        // SPEC-0006-R14: `cache_bytes` is a slice of `database_bytes`, so the
        // total is the database, its WAL, and the external components only.
        let report = StorageReport {
            database_bytes: 81_920,
            wal_bytes: 4_096,
            cache_bytes: 24_576,
            index_instances: vec![
                InstanceStorage {
                    instance_id: 1,
                    kind: IndexKind::Lexical,
                    external: false,
                    bytes: 0,
                },
                InstanceStorage {
                    instance_id: 2,
                    kind: IndexKind::Vector,
                    external: true,
                    bytes: 16_384,
                },
            ],
            generations: Vec::new(),
        };
        assert_eq!(
            report.total_bytes(),
            81_920 + 4_096 + 16_384,
            "the cache slice is counted once, inside the database"
        );
    }

    #[test]
    fn storage_report_categories_sum_to_the_total() {
        // SPEC-0006-R52: the reported categories add up to the total, and the
        // cache slice is a part of the database rather than a fourth category.
        let report = StorageReport {
            database_bytes: 65_536,
            wal_bytes: 8_192,
            cache_bytes: 32_768,
            index_instances: vec![
                InstanceStorage {
                    instance_id: 1,
                    kind: IndexKind::Lexical,
                    external: false,
                    bytes: 0,
                },
                InstanceStorage {
                    instance_id: 2,
                    kind: IndexKind::Vector,
                    external: true,
                    bytes: 40_960,
                },
                InstanceStorage {
                    instance_id: 3,
                    kind: IndexKind::Vector,
                    external: true,
                    bytes: 1_024,
                },
            ],
            generations: Vec::new(),
        };
        let components: u64 = report
            .index_instances
            .iter()
            .map(|instance| instance.bytes)
            .sum();
        assert_eq!(
            report.total_bytes(),
            report.database_bytes + report.wal_bytes + components,
            "every reported category is counted, and only once"
        );
        assert!(
            report.cache_bytes <= report.database_bytes,
            "the cache slice is inside the database figure"
        );
        assert_ne!(
            report.total_bytes(),
            report.database_bytes + report.wal_bytes + components + report.cache_bytes,
            "the cache is not a category of its own"
        );
    }
}
