//! What a rebuild of a damaged index keeps (ADR-0122, SPEC-0006-R82): read from
//! synthetic stores, damaged the way a disk or a kill leaves them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, damage_table, raw};
use rusqlite::config::DbConfig;
use rusqlite::types::Value;
use seeky_store::{
    KeptFolder, LATEST_SCHEMA_VERSION, LossReason, Salvage, Store, StoreError, WriteCommand,
    blake3_hex, read_kept,
};
use std::collections::BTreeMap;
use std::path::Path;

fn submit(store: &Store, command: WriteCommand) -> TestResult {
    store.writer().submit(command)?.wait()?;
    Ok(())
}

/// A closed store with the given folders under the test directory; their ids.
fn store_with(names: &[&str]) -> Result<(TestDir, Vec<String>), Box<dyn std::error::Error>> {
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let mut ids = Vec::new();
    for name in names {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder)?;
        ids.push(common::add_root(&store, &folder)?);
    }
    submit(
        &store,
        WriteCommand::Settings(vec![
            ("alpha".into(), "1".into()),
            ("beta".into(), "[\"x\"]".into()),
        ]),
    )?;
    store.shutdown()?;
    Ok((dir, ids))
}

fn kept(data_dir: &Path) -> (Vec<KeptFolder>, Vec<(String, String)>) {
    match read_kept(data_dir).expect("readable") {
        Salvage::Kept { folders, settings } => (folders, settings),
        Salvage::Lost(reason) => panic!("nothing kept: {reason:?}"),
    }
}

fn lost(data_dir: &Path) -> LossReason {
    match read_kept(data_dir).expect("readable") {
        Salvage::Lost(reason) => reason,
        Salvage::Kept { folders, .. } => panic!("kept {} folders", folders.len()),
    }
}

fn ids(folders: &[KeptFolder]) -> Vec<String> {
    let mut ids: Vec<String> = folders.iter().map(|folder| folder.id.clone()).collect();
    ids.sort();
    ids
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// Every file of the data folder, outside its sub-folders, with its content.
/// The content of the log index is a cache, so only its presence counts.
fn files(data_dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(data_dir)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let content = if name.ends_with("-shm") {
                Vec::new()
            } else {
                std::fs::read(entry.path()).unwrap()
            };
            (name, content)
        })
        .collect()
}

/// A writer that ends as a killed process does: it leaves its log behind.
fn unclosed_writer(dir: &TestDir) -> Result<rusqlite::Connection, Box<dyn std::error::Error>> {
    let connection = raw(dir);
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    connection.execute_batch("PRAGMA wal_autocheckpoint=0;")?;
    Ok(connection)
}

fn insert_folder(connection: &rusqlite::Connection, path: &str) -> TestResult {
    connection.execute(
        "INSERT INTO roots(id, path, created_at) VALUES (?1, ?2, 7)",
        [blake3_hex(path.as_bytes()).as_str(), path],
    )?;
    Ok(())
}

// SPEC-0006-R82
#[test]
fn folders_and_settings_are_read_from_a_damaged_database() -> TestResult {
    let (dir, roots) = store_with(&["a", "b", "c"])?;
    let store = common::open(&dir)?;
    submit(
        &store,
        WriteCommand::SetRootWatching {
            id: roots[1].clone(),
            enabled: false,
        },
    )?;
    submit(
        &store,
        WriteCommand::SetRootExclusions {
            id: roots[1].clone(),
            subfolders: vec!["private".into()],
        },
    )?;
    store.shutdown()?;
    // A list that no build can read, as text and as something else.
    raw(&dir).execute(
        "UPDATE roots SET exclusions = 'not a list' WHERE id = ?1",
        [&roots[2]],
    )?;
    raw(&dir).execute(
        "UPDATE roots SET exclusions = x'00ff', created_at = 12 WHERE id = ?1",
        [&roots[0]],
    )?;
    damage_table(&dir, "embedding_cache")?;
    assert!(common::open(&dir).is_err(), "the index does not open");

    let (folders, settings) = kept(&dir.data_dir());
    assert_eq!(ids(&folders), sorted(roots.clone()));
    let folder = |id: &String| folders.iter().find(|folder| &folder.id == id).unwrap();
    assert!(folder(&roots[0]).path.ends_with('a'));
    assert_eq!(folder(&roots[0]).created_at, 12);
    assert!(folder(&roots[0]).watch_enabled);
    assert!(!folder(&roots[1]).watch_enabled);
    assert_eq!(folder(&roots[0]).exclusions, Value::Blob(vec![0x00, 0xFF]));
    assert_eq!(
        folder(&roots[1]).exclusions,
        Value::Text("[\"private\"]".into())
    );
    assert_eq!(
        folder(&roots[2]).exclusions,
        Value::Text("not a list".into())
    );
    for setting in [("alpha", "1"), ("beta", "[\"x\"]")] {
        assert!(settings.contains(&(setting.0.into(), setting.1.into())));
    }
    let rows: i64 = raw(&dir).query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))?;
    assert_eq!(settings.len(), usize::try_from(rows)?, "every row");
    Ok(())
}

// SPEC-0006-R82: the columns that are read exist since schema v11.
#[test]
fn folders_are_read_from_a_damaged_index_of_an_older_schema() -> TestResult {
    let (dir, roots) = store_with(&["a", "b"])?;
    raw(&dir).execute_batch(
        "ALTER TABLE roots DROP COLUMN extract_recipes; PRAGMA user_version = 11;",
    )?;
    damage_table(&dir, "embedding_cache")?;
    assert_eq!(ids(&kept(&dir.data_dir()).0), sorted(roots));

    for version in [10, LATEST_SCHEMA_VERSION + 1] {
        raw(&dir).pragma_update(None, "user_version", version)?;
        assert_eq!(lost(&dir.data_dir()), LossReason::Schema, "v{version}");
    }
    Ok(())
}

// SPEC-0006-R82: the folder that was added last may be in the log alone.
#[test]
fn a_folder_that_is_only_in_the_wal_is_read() -> TestResult {
    let (dir, roots) = store_with(&["a"])?;
    insert_folder(&unclosed_writer(&dir)?, "added-last")?;
    let alone = TestDir::new()?;
    std::fs::create_dir_all(alone.data_dir())?;
    std::fs::copy(
        dir.data_dir().join("seeky.db"),
        alone.data_dir().join("seeky.db"),
    )?;
    assert_eq!(
        ids(&kept(&alone.data_dir()).0),
        roots,
        "not in the database"
    );

    let (folders, _) = kept(&dir.data_dir());
    assert_eq!(folders.len(), 2);
    assert!(folders.iter().any(|folder| folder.path == "added-last"));
    Ok(())
}

// SPEC-0006-R82: after a clean stop, after a kill, with a log whose index is
// gone, and with a log that holds no committed change, which a connection that
// may write deletes on close.
#[test]
fn reading_changes_neither_the_database_nor_its_wal() -> TestResult {
    let check = |dir: &TestDir, state: &str| {
        let before = files(&dir.data_dir());
        kept(&dir.data_dir());
        let after = files(&dir.data_dir());
        let names = |files: &BTreeMap<String, Vec<u8>>| files.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&before), names(&after), "{state}");
        assert!(before == after, "{state}: content");
    };

    let (dir, _) = store_with(&["a"])?;
    assert!(!dir.data_dir().join("seeky.db-wal").exists());
    check(&dir, "clean stop");

    insert_folder(&unclosed_writer(&dir)?, "added-last")?;
    check(&dir, "killed");

    std::fs::remove_file(dir.data_dir().join("seeky.db-shm"))?;
    check(&dir, "no log index");

    let (dir, _) = store_with(&["a"])?;
    std::fs::write(dir.data_dir().join("seeky.db-wal"), [7_u8; 4_096])?;
    check(&dir, "no committed change");
    Ok(())
}

// SPEC-0006-R82: a plain read of the ids is answered by an index, and a row
// that is gone from the table is no error.
#[test]
fn a_damaged_folder_table_is_refused_although_its_index_answers() -> TestResult {
    let count = |dir: &TestDir, sql: &str| -> i64 {
        raw(dir).query_row(sql, [], |row| row.get(0)).unwrap()
    };

    let (dir, _) = store_with(&["a", "b", "c"])?;
    damage_table(&dir, "roots")?;
    assert_eq!(count(&dir, "SELECT COUNT(id) FROM roots"), 3);
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged);

    // One cell less on the only page of the table: its last row is gone.
    let (dir, _) = store_with(&["a", "b", "c"])?;
    let page = count(
        &dir,
        "SELECT rootpage FROM sqlite_master WHERE name = 'roots'",
    );
    let size = count(&dir, "PRAGMA page_size");
    let path = dir.data_dir().join("seeky.db");
    let mut bytes = std::fs::read(&path)?;
    let cells = usize::try_from((page - 1) * size)? + 4;
    assert_eq!(bytes[cells], 3, "the low byte of the number of cells");
    bytes[cells] = 2;
    std::fs::write(&path, bytes)?;
    assert_eq!(count(&dir, "SELECT COUNT(*) FROM roots NOT INDEXED"), 2);
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged);
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_folder_whose_id_does_not_match_its_path_is_refused() -> TestResult {
    let (dir, roots) = store_with(&["a", "b"])?;
    raw(&dir).execute(
        "UPDATE roots SET path = path || 'x' WHERE id = ?1",
        [&roots[1]],
    )?;
    assert_eq!(lost(&dir.data_dir()), LossReason::FolderId);
    Ok(())
}

// SPEC-0006-R82: folders without the settings would index what the person told
// Seeky to leave out.
#[test]
fn an_unreadable_settings_table_keeps_nothing() -> TestResult {
    let (dir, _) = store_with(&["a"])?;
    damage_table(&dir, "settings")?;
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged);

    let (dir, _) = store_with(&["a"])?;
    raw(&dir).execute_batch("DROP TABLE settings;")?;
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged, "no table");

    let (dir, _) = store_with(&["a"])?;
    raw(&dir).execute("UPDATE settings SET value = x'00' WHERE key = 'alpha'", [])?;
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged, "not a text");
    Ok(())
}

// SPEC-0006-R82: without it a removed folder would come back.
#[test]
fn a_damaged_store_meta_keeps_nothing() -> TestResult {
    let (dir, _) = store_with(&["a"])?;
    damage_table(&dir, "store_meta")?;
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged);

    // And with the first page gone, not even the version is known.
    let (dir, _) = store_with(&["a"])?;
    std::fs::write(dir.data_dir().join("seeky.db"), [7_u8; 8_192])?;
    assert_eq!(lost(&dir.data_dir()), LossReason::Damaged);
    Ok(())
}

// SPEC-0006-R82, R69
#[test]
fn a_recorded_removal_does_not_come_back() -> TestResult {
    let (dir, roots) = store_with(&["a", "b"])?;
    let store = common::open(&dir)?;
    submit(
        &store,
        WriteCommand::RecordRootRemoval {
            id: roots[0].clone(),
        },
    )?;
    store.shutdown()?;
    assert_eq!(ids(&kept(&dir.data_dir()).0), [roots[1].clone()]);
    Ok(())
}

// SPEC-0006-R82: after the commit of a rebuild, the new database is the one
// that holds the folders. Without the marker it is a leftover.
#[test]
fn a_committed_new_database_is_the_one_that_is_read() -> TestResult {
    let (old, _) = store_with(&["a"])?;
    let (new, roots) = store_with(&["b"])?;
    std::fs::copy(
        new.data_dir().join("seeky.db"),
        old.data_dir().join("seeky.db.new"),
    )?;
    assert!(kept(&old.data_dir()).0[0].path.ends_with('a'));
    std::fs::write(old.data_dir().join(".database-damaged"), b"")?;
    let before = files(&old.data_dir());
    assert_eq!(ids(&kept(&old.data_dir()).0), roots);
    assert!(before == files(&old.data_dir()));
    Ok(())
}

// SPEC-0006-R82: "cannot be read now" must not reach the person as "your
// folders are lost".
#[test]
fn an_index_that_cannot_be_reached_is_an_error_and_not_a_loss() -> TestResult {
    let dir = TestDir::new()?;
    std::fs::create_dir_all(dir.data_dir().join("seeky.db"))?;
    let result = read_kept(&dir.data_dir());
    assert!(result.is_err(), "no access: {result:?}");

    // A path that cannot even be looked up.
    let result = read_kept(Path::new("no\0where"));
    assert!(matches!(result, Err(StoreError::Io(_))), "{result:?}");
    Ok(())
}
