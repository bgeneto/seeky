//! What a rebuild of a damaged index keeps (ADR-0122, SPEC-0006-R82): the
//! folders and the settings, read from the damaged file. Everything else in it
//! is made again from the files.
//!
//! The paths are data of the person, so none of them goes to a log.

use crate::error::sqlite_to_store_error;
use crate::root_removal::NOT_REMOVED;
use crate::{Result, StoreError, checks, page_check, schema};
use rusqlite::Connection;
use rusqlite::types::Value;
use std::path::{Path, PathBuf};

/// The tables that are read. Each is checked first: a plain read can answer
/// from an index, or miss a row, without an error.
const TABLES: [&str; 3] = ["roots", "settings", "store_meta"];

/// What a damaged index still holds for a rebuild.
#[derive(Clone, Debug, PartialEq)]
pub enum Salvage {
    /// All folders and settings.
    Kept {
        /// The folders that are not being removed, by path.
        folders: Vec<KeptFolder>,
        /// Every row of `settings`, as key and value.
        settings: Vec<(String, String)>,
    },
    /// Nothing, never a part: the folders without their exclusions would index
    /// what the person had excluded.
    Lost(LossReason),
}

/// Why nothing can be kept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LossReason {
    /// The schema is older than v11 or newer than this build.
    Schema,
    /// The database, or one of the tables that are read, is damaged.
    Damaged,
    /// A folder ID is not the hash of its path.
    FolderId,
}

/// One folder as the damaged index has it.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptFolder {
    /// The root ID.
    pub id: String,
    /// The folder.
    pub path: String,
    /// When it was added, in seconds since 1970.
    pub created_at: i64,
    /// Whether changes in it are watched.
    pub watch_enabled: bool,
    /// The excluded subfolders as they are stored, readable or not: a list that
    /// cannot be read keeps the folder blocked (SPEC-0007-R70).
    pub exclusions: Value,
}

/// Read what a rebuild keeps from the data folder of a damaged index, while no
/// store is open on it. The database and its log stay as they are.
///
/// After the commit of a rebuild this reads the new database.
///
/// # Errors
///
/// When the answer is not known: a file cannot be looked up or reached, or
/// another process holds the database. Damage is not an error here but
/// [`Salvage::Lost`].
pub fn read_kept(data_dir: &Path) -> Result<Salvage> {
    let database = database_to_read(data_dir)?;
    let side_files = SideFiles::look_up(&database)?;
    let salvage = read(&database);
    side_files.remove_new();
    let salvage = match salvage {
        Err(error) if checks::is_damage(&error) => Salvage::Lost(LossReason::Damaged),
        other => other?,
    };
    match &salvage {
        Salvage::Kept { folders, settings } => tracing::info!(
            folders = folders.len(),
            settings = settings.len(),
            "read what a rebuild keeps"
        ),
        Salvage::Lost(reason) => {
            tracing::warn!(reason = ?reason, "nothing can be kept from the damaged index");
        }
    }
    Ok(salvage)
}

/// `seeky.db.new` once a rebuild is committed, which the marker shows;
/// otherwise the database itself.
fn database_to_read(data_dir: &Path) -> Result<PathBuf> {
    let new = data_dir.join("seeky.db.new");
    let committed = exists(&checks::damage_marker_path(data_dir))? && exists(&new)?;
    Ok(if committed {
        new
    } else {
        data_dir.join("seeky.db")
    })
}

/// An access error is never "not there".
fn exists(path: &Path) -> Result<bool> {
    path.try_exists()
        .map_err(|error| StoreError::Io(error.kind()))
}

/// Reading a database in WAL mode makes its log and the index of the log when
/// they are not there, and a read-only connection leaves them behind.
struct SideFiles {
    wal: PathBuf,
    shm: PathBuf,
    had_wal: bool,
    had_shm: bool,
}

impl SideFiles {
    fn look_up(database: &Path) -> Result<Self> {
        let beside = |suffix: &str| {
            let mut name = database.as_os_str().to_os_string();
            name.push(suffix);
            PathBuf::from(name)
        };
        let (wal, shm) = (beside("-wal"), beside("-shm"));
        Ok(Self {
            had_wal: exists(&wal)?,
            had_shm: exists(&shm)?,
            wal,
            shm,
        })
    }

    /// Remove what the read made. A file that stays is harmless, so a failure
    /// is left alone.
    fn remove_new(&self) {
        if !self.had_wal {
            // A log with content is not ours: somebody writes, and uses both.
            if std::fs::metadata(&self.wal).is_ok_and(|wal| wal.len() > 0) {
                return;
            }
            let _ = std::fs::remove_file(&self.wal);
        }
        if !self.had_shm {
            let _ = std::fs::remove_file(&self.shm);
        }
    }
}

fn read(database: &Path) -> Result<Salvage> {
    let connection = page_check::open(database)?;
    // One view of the file for the checks and the rows.
    connection
        .execute_batch("BEGIN")
        .map_err(sqlite_to_store_error)?;
    let version = schema::read_user_version(&connection)?;
    // The columns that are read exist since v11, the oldest schema that is
    // still migrated.
    if !(schema::COMPACT_STORAGE_SCHEMA..=schema::LATEST_SCHEMA).contains(&version) {
        return Ok(Salvage::Lost(LossReason::Schema));
    }
    for table in TABLES {
        if !table_is_sound(&connection, table)? {
            return Ok(Salvage::Lost(LossReason::Damaged));
        }
    }
    let folders = folders(&connection)?;
    if folders
        .iter()
        .any(|folder| folder.id != crate::hash_key(folder.path.as_bytes()))
    {
        return Ok(Salvage::Lost(LossReason::FolderId));
    }
    Ok(Salvage::Kept {
        folders,
        settings: settings(&connection)?,
    })
}

fn table_is_sound(connection: &Connection, table: &str) -> Result<bool> {
    // The check of a table that is not there fails as a wrong statement would,
    // which does not read as damage.
    let present: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get(0),
        )
        .map_err(sqlite_to_store_error)?;
    if !present {
        return Ok(false);
    }
    let report: String = connection
        .query_row(&format!("PRAGMA integrity_check('{table}')"), [], |row| {
            row.get(0)
        })
        .map_err(sqlite_to_store_error)?;
    Ok(report == "ok")
}

fn folders(connection: &Connection) -> Result<Vec<KeptFolder>> {
    connection
        .prepare(&format!(
            "SELECT r.id, r.path, r.created_at, r.watch_enabled, r.exclusions
             FROM roots r WHERE {NOT_REMOVED} ORDER BY r.path"
        ))
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok(KeptFolder {
                        id: row.get(0)?,
                        path: row.get(1)?,
                        created_at: row.get(2)?,
                        watch_enabled: row.get(3)?,
                        exclusions: row.get(4)?,
                    })
                })?
                .collect()
        })
        .map_err(sqlite_to_store_error)
}

fn settings(connection: &Connection) -> Result<Vec<(String, String)>> {
    connection
        .prepare("SELECT key, value FROM settings ORDER BY key")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .map_err(sqlite_to_store_error)
}
