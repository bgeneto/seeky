//! The rebuild of a damaged index (ADR-0122, SPEC-0006-R82). The folders and
//! the settings are read from the damaged file and written to a new database;
//! everything else is made again from the files.
//!
//! `seeky.db.new.tmp` is the new database while it is written. The rename to
//! `seeky.db.new` commits it: from then on the finish, run by the rebuild or by
//! a later open, puts it in the place of `seeky.db`.
//!
//! Nothing here runs unless an open or a rebuild calls it. The paths are data of
//! the person, so none of them goes to a log or into an error.

use crate::error::sqlite_to_store_error;
use crate::root_removal::NOT_REMOVED;
use crate::schema::{remove_dir_if_present, remove_file_if_present};
use crate::{
    FailPoint, Result, StoreConfig, StoreError, TestHooks, checks, db, page_check, schema,
};
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, params};
use seeky_core::StoreComponent;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

const DATABASE: &str = "seeky.db";
const NEW: &str = "seeky.db.new";
const TEMPORARY: &str = "seeky.db.new.tmp";

/// How long another program may hold the files before the rebuild gives up.
const PATIENCE: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_millis(100);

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
    /// The schema is older than v11.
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
    /// cannot be read keeps the folder blocked (SPEC-0007-R70). Text that is
    /// not UTF-8 is held as a blob of its bytes, which cannot be read either.
    pub exclusions: Value,
}

/// A step of a rebuild that is done. A test can stop after any of them.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RebuildStep {
    /// The new database is written, synced, and read back.
    Written,
    /// The marker holds the identity of the database that is replaced.
    Identified,
    /// The new database is `seeky.db.new`: the commit.
    Committed,
    /// The clean-shutdown stamp is gone.
    StampRemoved,
    /// `index/` is gone.
    IndexRemoved,
    /// The old log is gone.
    LogRemoved,
    /// The old index of the log is gone.
    LogIndexRemoved,
    /// The new database is `seeky.db`.
    Renamed,
    /// The marker is gone.
    MarkerRemoved,
}

impl RebuildStep {
    /// All steps, in their order.
    pub const ALL: [Self; 9] = [
        Self::Written,
        Self::Identified,
        Self::Committed,
        Self::StampRemoved,
        Self::IndexRemoved,
        Self::LogRemoved,
        Self::LogIndexRemoved,
        Self::Renamed,
        Self::MarkerRemoved,
    ];
}

/// What a rebuild did, as counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rebuilt {
    /// Folders that were kept.
    pub folders: usize,
    /// Settings that were kept.
    pub settings: usize,
    /// Bytes of the damaged database; 0 when an earlier try had removed it.
    pub size: u64,
}

impl Rebuilt {
    fn new(kept: &Salvage, size: u64) -> Self {
        let (folders, settings) = match kept {
            Salvage::Kept { folders, settings } => (folders.len(), settings.len()),
            Salvage::Lost(_) => (0, 0),
        };
        Self {
            folders,
            settings,
            size,
        }
    }
}

/// Why a rebuild did not finish.
#[derive(Debug, thiserror::Error)]
pub enum RebuildError {
    /// No open has reported this index as damaged.
    #[error("the index has no damage marker")]
    NoMarker,
    /// The new database does not fit on the disk.
    #[error("the disk is full")]
    DiskFull,
    /// Another program has files of the index open.
    #[error("another program is using the index")]
    InUse,
    /// The caller expects the folders, and they cannot be read.
    #[error("the folders cannot be read")]
    FoldersUnreadable,
    /// Anything else.
    #[error(transparent)]
    Other(StoreError),
}

impl From<StoreError> for RebuildError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::DiskFull => Self::DiskFull,
            other => Self::Other(other),
        }
    }
}

/// Replace a damaged index with an empty one that has the same folders and
/// settings (SPEC-0006-R82).
///
/// The caller holds `index.lock`, has no store open, and has just seen an open
/// fail on damage. An interruption leaves the old index or, once committed, one
/// that the next open completes.
///
/// `accepts_empty_start` says that the person agreed to start without folders.
/// Folders that can be read are kept all the same.
///
/// # Errors
///
/// See [`RebuildError`]. Before the commit, the old index stays as it is.
pub fn rebuild_damaged_store(
    config: &StoreConfig,
    accepts_empty_start: bool,
    hooks: &TestHooks,
) -> std::result::Result<Rebuilt, RebuildError> {
    let data_dir = config.data_dir.as_path();
    let fail = hooks.fail_point;
    if !checks::damage_marker_exists(data_dir, fail)? {
        return Err(RebuildError::NoMarker);
    }
    let database = data_dir.join(DATABASE);
    let size = match std::fs::metadata(&database) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(file_error(error)),
    };
    let found = new_database(data_dir, fail)?;
    if found == NewDatabase::Committed {
        // Only the finish is left.
        let kept = salvage(&data_dir.join(NEW))?;
        wait_until_free(data_dir).map_err(file_error)?;
        finish_for_rebuild(data_dir, fail)?;
        return Ok(Rebuilt::new(&kept, size));
    }

    let kept = salvage(&database)?;
    let (folders, settings) = match &kept {
        Salvage::Kept { folders, settings } => (folders.as_slice(), settings.as_slice()),
        Salvage::Lost(_) if accepts_empty_start => (&[][..], &[][..]),
        Salvage::Lost(_) => return Err(RebuildError::FoldersUnreadable),
    };
    // A leftover must be gone before the marker gets an identity: with one, the
    // next open would take the leftover for the committed database.
    if found == NewDatabase::Leftover {
        remove_file_if_present(&data_dir.join(NEW))?;
    }
    // Until the commit, an error takes the new file away again.
    let discard = |error: RebuildError| {
        let _ = remove_temporary(data_dir);
        error
    };
    write_new(config, folders, settings, fail).map_err(|error| discard(error.into()))?;
    stop_after(fail, RebuildStep::Written)?;
    wait_until_free(data_dir).map_err(|error| discard(file_error(error)))?;
    record_identity(data_dir).map_err(|error| discard(file_error(error)))?;
    stop_after(fail, RebuildStep::Identified)?;
    // A file system that cannot sync a folder would refuse every finish. Ask
    // while nothing of the old index has changed.
    sync_folder(data_dir, fail).map_err(|error| discard(error.into()))?;
    std::fs::rename(data_dir.join(TEMPORARY), data_dir.join(NEW))
        .map_err(|error| discard(file_error(error)))?;
    stop_after(fail, RebuildStep::Committed)?;
    finish_for_rebuild(data_dir, fail)?;
    Ok(Rebuilt::new(&kept, size))
}

/// What an open does before anything else: finish a committed rebuild and
/// delete what a stopped one left. A sound start looks up two names here.
///
/// # Errors
///
/// `Corrupt { Database }` when the finish fails. A file that cannot be looked
/// up or read is an error, and then nothing is deleted.
pub(crate) fn settle(data_dir: &Path, fail: Option<FailPoint>) -> Result<()> {
    let temporary = exists(&data_dir.join(TEMPORARY))?;
    match new_database(data_dir, fail)? {
        NewDatabase::Absent => {}
        NewDatabase::Leftover => {
            if let Err(error) = remove_file_if_present(&data_dir.join(NEW)) {
                tracing::warn!(error = %error, "a leftover of a rebuild could not be deleted");
            }
        }
        NewDatabase::Committed => {
            finish(data_dir, fail).map_err(|error| {
                tracing::warn!(error = %error, "the rebuild could not be finished");
                StoreError::Corrupt {
                    component: StoreComponent::Database,
                }
            })?;
            tracing::info!("finished an interrupted rebuild");
        }
    }
    if temporary && let Err(error) = remove_temporary(data_dir) {
        tracing::warn!(error = %error, "a leftover of a rebuild could not be deleted");
    }
    Ok(())
}

/// What `seeky.db.new` is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NewDatabase {
    Absent,
    /// The database of a committed rebuild.
    Committed,
    /// A file that must not be used.
    Leftover,
}

/// The one place that decides whether `seeky.db.new` counts: the open, the
/// reading, and the rebuild ask it.
///
/// It counts with the marker, and only while `seeky.db` is absent or still the
/// file that the rebuild meant to replace. A database that was made later is
/// never overwritten. The disk may have failed since the commit, so while there
/// is an old database, the new one has to be readable.
fn new_database(data_dir: &Path, fail: Option<FailPoint>) -> Result<NewDatabase> {
    if !exists(&data_dir.join(NEW))? {
        return Ok(NewDatabase::Absent);
    }
    if !checks::damage_marker_exists(data_dir, fail)? {
        return Ok(NewDatabase::Leftover);
    }
    let database = data_dir.join(DATABASE);
    if !exists(&database)? {
        return Ok(NewDatabase::Committed);
    }
    let recorded = std::fs::read(checks::damage_marker_path(data_dir)).map_err(io_error)?;
    let current = identity(&database).map_err(io_error)?;
    if recorded != current.as_bytes() {
        return Ok(NewDatabase::Leftover);
    }
    Ok(match salvage(&data_dir.join(NEW))? {
        Salvage::Kept { .. } => NewDatabase::Committed,
        Salvage::Lost(reason) => {
            tracing::warn!(reason = ?reason, "the new database of a rebuild cannot be used");
            NewDatabase::Leftover
        }
    })
}

/// A database as the marker names it. A marker that is empty or cut off names
/// none.
fn identity(database: &Path) -> io::Result<String> {
    let metadata = std::fs::metadata(database)?;
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok(format!(
        "replaces {} {}.{:09}\n",
        metadata.len(),
        modified.as_secs(),
        modified.subsec_nanos()
    ))
}

fn record_identity(data_dir: &Path) -> io::Result<()> {
    let identity = identity(&data_dir.join(DATABASE))?;
    let mut marker = std::fs::File::create(checks::damage_marker_path(data_dir))?;
    marker.write_all(identity.as_bytes())?;
    marker.sync_all()
}

/// Write the complete new database, without a log, and read it back.
fn write_new(
    config: &StoreConfig,
    folders: &[KeptFolder],
    settings: &[(String, String)],
    fail: Option<FailPoint>,
) -> Result<()> {
    let path = config.data_dir.join(TEMPORARY);
    // A journal that an earlier try left would be applied to the new file.
    remove_temporary(&config.data_dir)?;
    let mut connection = Connection::open(&path).map_err(sqlite_to_store_error)?;
    if fail == Some(FailPoint::SqliteFull) {
        connection
            .execute_batch("PRAGMA page_size = 8192; PRAGMA max_page_count = 4;")
            .map_err(sqlite_to_store_error)?;
    }
    schema::create_latest_schema(&mut connection, &config.backends)?;
    let transaction = connection.transaction().map_err(sqlite_to_store_error)?;
    for folder in folders {
        transaction
            .execute(
                "INSERT INTO roots(id, path, created_at, watch_enabled, exclusions)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    folder.id,
                    folder.path,
                    folder.created_at,
                    folder.watch_enabled,
                    folder.exclusions
                ],
            )
            .map_err(sqlite_to_store_error)?;
    }
    for (key, value) in settings {
        db::set_setting(&transaction, key, value)?;
    }
    transaction.commit().map_err(sqlite_to_store_error)?;
    connection
        .close()
        .map_err(|(_, error)| sqlite_to_store_error(error))?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.sync_all())
        .map_err(io_error)?;
    match read(&path)? {
        Salvage::Kept {
            folders: written,
            settings: saved,
        } if written == folders && saved == settings => Ok(()),
        _ => Err(StoreError::Corrupt {
            component: StoreComponent::Database,
        }),
    }
}

/// Put the committed `seeky.db.new` in the place of the old index. Every step
/// can be done again.
fn finish(data_dir: &Path, fail: Option<FailPoint>) -> Result<()> {
    // The commit must be on disk before anything of the old index goes.
    sync_folder(data_dir, fail)?;
    let index = data_dir.join("index");
    // A mapped file cannot be deleted on Windows.
    crate::flat_vector::invalidate_snapshot_cache_under(&index);
    remove_file_if_present(&data_dir.join(crate::CLEAN_SHUTDOWN_FILE))?;
    stop_after(fail, RebuildStep::StampRemoved)?;
    // Before the rename: a new generation would find old vectors in it.
    remove_dir_if_present(&index)?;
    stop_after(fail, RebuildStep::IndexRemoved)?;
    // Before the rename: SQLite would apply the old log to the new database.
    remove_file_if_present(&data_dir.join("seeky.db-wal"))?;
    stop_after(fail, RebuildStep::LogRemoved)?;
    remove_file_if_present(&data_dir.join("seeky.db-shm"))?;
    stop_after(fail, RebuildStep::LogIndexRemoved)?;
    sync_folder(data_dir, fail)?;
    std::fs::rename(data_dir.join(NEW), data_dir.join(DATABASE)).map_err(io_error)?;
    stop_after(fail, RebuildStep::Renamed)?;
    sync_folder(data_dir, fail)?;
    checks::remove_damage_marker(data_dir);
    stop_after(fail, RebuildStep::MarkerRemoved)
}

fn finish_for_rebuild(
    data_dir: &Path,
    fail: Option<FailPoint>,
) -> std::result::Result<(), RebuildError> {
    finish(data_dir, fail).map_err(|error| match probe(data_dir) {
        Err(cause) if is_held(&cause) => RebuildError::InUse,
        _ => error.into(),
    })
}

fn stop_after(fail: Option<FailPoint>, step: RebuildStep) -> Result<()> {
    if fail == Some(FailPoint::Rebuild(step)) {
        return Err(StoreError::Io(io::ErrorKind::Interrupted));
    }
    Ok(())
}

/// The side files go first, so that none of them is left beside a later file of
/// the same name.
fn remove_temporary(data_dir: &Path) -> Result<()> {
    for suffix in ["-journal", "-wal", "-shm", ""] {
        remove_file_if_present(&data_dir.join(format!("{TEMPORARY}{suffix}")))?;
    }
    Ok(())
}

/// On Linux and macOS a power cut can undo the order of renames and deletions
/// until the folder is synced.
fn sync_folder(data_dir: &Path, fail: Option<FailPoint>) -> Result<()> {
    if fail == Some(FailPoint::FolderSync) {
        return Err(StoreError::Io(io::ErrorKind::Unsupported));
    }
    if cfg!(unix) {
        std::fs::File::open(data_dir)
            .and_then(|folder| folder.sync_all())
            .map_err(io_error)?;
    }
    Ok(())
}

/// Windows does not delete or replace a file that another program holds. Look
/// before anything is deleted, and give a scanner or a backup time to let go.
fn wait_until_free(data_dir: &Path) -> io::Result<()> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match probe(data_dir) {
            Err(error) if is_held(&error) && Instant::now() < deadline => {
                std::thread::sleep(RETRY);
            }
            outcome => return outcome,
        }
    }
}

/// Ask for the right to delete each file that the rebuild deletes or replaces.
fn probe(data_dir: &Path) -> io::Result<()> {
    for name in [
        DATABASE,
        "seeky.db-wal",
        "seeky.db-shm",
        crate::CLEAN_SHUTDOWN_FILE,
        TEMPORARY,
        NEW,
    ] {
        probe_file(&data_dir.join(name))?;
    }
    probe_folder(&data_dir.join("index"))
}

fn probe_folder(folder: &Path) -> io::Result<()> {
    let entries = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            probe_folder(&entry.path())?;
        } else {
            probe_file(&entry.path())?;
        }
    }
    Ok(())
}

fn probe_file(path: &Path) -> io::Result<()> {
    match open_for_delete(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        outcome => outcome,
    }
}

#[cfg(windows)]
fn open_for_delete(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .open(path)
        .map(drop)
}

/// Elsewhere an open file can be deleted and replaced.
#[cfg(not(windows))]
fn open_for_delete(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// A sharing or lock violation of Windows, or a file that is still mapped.
fn is_held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33 | 1224))
}

#[allow(clippy::needless_pass_by_value)] // the shape that `map_err` passes
fn io_error(error: io::Error) -> StoreError {
    match error.kind() {
        io::ErrorKind::StorageFull => StoreError::DiskFull,
        kind => StoreError::Io(kind),
    }
}

fn file_error(error: io::Error) -> RebuildError {
    if is_held(&error) {
        RebuildError::InUse
    } else {
        io_error(error).into()
    }
}

/// Read what a rebuild keeps from the data folder of a damaged index, while no
/// store is open on it. The database and its log stay as they are.
///
/// After the commit of a rebuild this reads the new database.
///
/// # Errors
///
/// When the answer is not known: a file cannot be looked up or reached, a newer
/// Seeky wrote the index, or another process holds the database. Damage is not an error here but
/// [`Salvage::Lost`].
pub fn read_kept(data_dir: &Path) -> Result<Salvage> {
    let database = match new_database(data_dir, None)? {
        NewDatabase::Committed => NEW,
        NewDatabase::Absent | NewDatabase::Leftover => DATABASE,
    };
    let salvage = salvage(&data_dir.join(database))?;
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

/// [`read`], with damage as a loss and without side files that stay.
fn salvage(database: &Path) -> Result<Salvage> {
    let side_files = SideFiles::look_up(database)?;
    let salvage = read(database);
    side_files.remove_new();
    match salvage {
        Err(error) if checks::is_damage(&error) => Ok(Salvage::Lost(LossReason::Damaged)),
        other => other,
    }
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
    // The index of a newer Seeky is sound for that one: it is never replaced,
    // whatever the caller has accepted.
    if version > schema::LATEST_SCHEMA {
        return Err(StoreError::SchemaTooNew {
            found: version,
            supported: schema::LATEST_SCHEMA,
        });
    }
    // The columns that are read exist since v11, the oldest schema that is
    // still migrated.
    if version < schema::COMPACT_STORAGE_SCHEMA {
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
                        exclusions: match row.get_ref(4)? {
                            // No `String` holds these bytes. A blob keeps them.
                            ValueRef::Text(bytes) if std::str::from_utf8(bytes).is_err() => {
                                Value::Blob(bytes.to_vec())
                            }
                            value => value.try_into()?,
                        },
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
