//! The rebuild of a damaged index (ADR-0123, SPEC-0006-R82), on synthetic stores
//! that are damaged the way a disk or a kill leaves them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, damage_table, raw};
use rusqlite::config::DbConfig;
use rusqlite::types::Value;
use seeky_store::{
    FailPoint, KeptFolder, LATEST_SCHEMA_VERSION, LossReason, RebuildError, RebuildStep, Rebuilt,
    Salvage, Store, StoreError, TestHooks, WriteCommand, blake3_hex, read_kept,
    rebuild_damaged_store, report_open_failure,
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

/// Every file and folder below `root`, with its content. The content of a log
/// index is a cache, so only its presence counts.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
            let mut name = entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let content = if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
                name.push('/');
                Vec::new()
            } else if name.ends_with("-shm") {
                Vec::new()
            } else {
                std::fs::read(entry.path()).unwrap()
            };
            found.insert(name, content);
        }
    }
    found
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

    raw(&dir).pragma_update(None, "user_version", 10)?;
    assert_eq!(lost(&dir.data_dir()), LossReason::Schema);

    // A newer Seeky can read its index: not lost, and never replaced.
    raw(&dir).pragma_update(None, "user_version", LATEST_SCHEMA_VERSION + 1)?;
    std::fs::write(dir.data_dir().join(".database-damaged"), b"")?;
    let before = tree(&dir.data_dir());
    let read = read_kept(&dir.data_dir());
    assert!(
        matches!(read, Err(StoreError::SchemaTooNew { .. })),
        "{read:?}"
    );
    let rebuilt = rebuild_damaged_store(&common::config(&dir), true, &TestHooks::default());
    assert!(
        matches!(
            rebuilt,
            Err(RebuildError::Other(StoreError::SchemaTooNew { .. }))
        ),
        "{rebuilt:?}"
    );
    assert!(before == tree(&dir.data_dir()));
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
        let before = tree(&dir.data_dir());
        kept(&dir.data_dir());
        let after = tree(&dir.data_dir());
        let names = |found: &BTreeMap<String, Vec<u8>>| found.keys().cloned().collect::<Vec<_>>();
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

// SPEC-0006-R82: `integrity_check` passes such a row, and no `String` holds it.
#[test]
fn text_that_is_not_utf8_keeps_nothing() -> TestResult {
    for sql in [
        "UPDATE settings SET value = CAST(x'63ff' AS TEXT) WHERE key = 'alpha'",
        "UPDATE settings SET key = CAST(x'63ff' AS TEXT) WHERE key = 'alpha'",
        "UPDATE roots SET path = CAST(x'63ff' AS TEXT) WHERE watch_enabled",
    ] {
        let (dir, _) = damaged()?;
        raw(&dir).execute(sql, [])?;
        assert_eq!(lost(&dir.data_dir()), LossReason::Damaged, "{sql}");
        let error = rebuild(&dir, false, None).expect_err("promised folders");
        assert!(
            matches!(error, RebuildError::FoldersUnreadable),
            "{sql}: {error:?}"
        );
        assert_eq!(rebuild(&dir, true, None)?.folders, 0, "{sql}");
        assert_eq!(folders_after_open(&dir)?, Vec::<String>::new(), "{sql}");
    }
    Ok(())
}

// SPEC-0006-R82, SPEC-0007-R70: the bytes stay, and the folder stays blocked.
#[test]
fn an_exclusion_list_that_is_not_utf8_stays_unreadable() -> TestResult {
    let (dir, roots) = damaged()?;
    raw(&dir).execute(
        "UPDATE roots SET exclusions = CAST(x'5bff5d' AS TEXT) WHERE id = ?1",
        [&roots[1]],
    )?;
    rebuild(&dir, false, None)?;

    let store = common::open(&dir)?;
    let lists = store.read()?.root_exclusions()?;
    store.shutdown()?;
    assert!(lists.contains(&(roots[1].clone(), seeky_store::SavedList::Unreadable)));
    let (folders, _) = kept(&dir.data_dir());
    let blocked = folders.iter().find(|folder| folder.id == roots[1]).unwrap();
    assert_eq!(blocked.exclusions, Value::Blob(vec![0x5B, 0xFF, 0x5D]));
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
// that holds the folders. A marker that does not name `seeky.db` leaves the new
// file a leftover.
#[test]
fn a_committed_new_database_is_the_one_that_is_read() -> TestResult {
    let (dir, _) = damaged()?;
    stopped(&dir, RebuildStep::Committed);
    // Tell the two files apart.
    let other = rusqlite::Connection::open(dir.data_dir().join("seeky.db.new"))?;
    insert_folder(&other, "in the new file")?;
    drop(other);
    let before = tree(&dir.data_dir());
    assert_eq!(kept(&dir.data_dir()).0.len(), 3);
    assert!(before == tree(&dir.data_dir()));

    std::fs::write(marker(&dir), b"")?;
    assert_eq!(kept(&dir.data_dir()).0.len(), 2);
    Ok(())
}

// SPEC-0006-R82: "cannot be read now" must not reach the person as "your
// folders are lost".
#[test]
fn an_index_that_cannot_be_reached_is_an_error_and_not_a_loss() -> TestResult {
    let dir = TestDir::new()?;
    let database = dir.data_dir().join("seeky.db");
    // A database that no one can open, also not root. Linux opens a folder for
    // reading and fails only at the first read, which is damage.
    #[cfg(unix)]
    {
        std::fs::create_dir_all(dir.data_dir())?;
        std::os::unix::fs::symlink(&database, &database)?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(&database)?;
    let result = read_kept(&dir.data_dir());
    assert!(result.is_err(), "no access: {result:?}");

    // A path that cannot even be looked up.
    let result = read_kept(Path::new("no\0where"));
    assert!(matches!(result, Err(StoreError::Io(_))), "{result:?}");
    Ok(())
}

/// Text of the search history; it must not reach the new database.
const SEARCHED: &str = "sentinel-history-query";

fn marker(dir: &TestDir) -> std::path::PathBuf {
    dir.data_dir().join(".database-damaged")
}

/// A store with two folders, one of them not watched and with an exclusion, a
/// file, some history, a vector folder, and a damaged page, after an open has
/// refused it.
fn damaged() -> Result<(TestDir, Vec<String>), Box<dyn std::error::Error>> {
    let (dir, roots) = store_with(&["a", "b"])?;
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
    let file = dir.join("a").join("doc.txt");
    common::write_file(&store, &roots[0], &file, "doc.txt", "alpha\nbeta")?;
    store.shutdown()?;
    raw(&dir).execute(
        "INSERT INTO search_history(query, filters_json, recorded_at_ms) VALUES (?1, '{}', 1)",
        [SEARCHED],
    )?;
    let segments = dir.data_dir().join("index").join("components").join("old");
    std::fs::create_dir_all(&segments)?;
    std::fs::write(segments.join("segment"), b"vectors")?;
    damage_table(&dir, "embedding_cache")?;
    assert!(common::open(&dir).is_err(), "the index does not open");
    Ok((dir, roots))
}

/// Add a folder that only the log holds, as a kill leaves it.
fn add_to_the_log(dir: &TestDir) -> TestResult {
    insert_folder(&unclosed_writer(dir)?, "added-last")
}

fn hooks(fail_point: Option<FailPoint>) -> TestHooks {
    TestHooks {
        fail_point,
        ..TestHooks::default()
    }
}

fn rebuild(
    dir: &TestDir,
    accepts_empty_start: bool,
    fail_point: Option<FailPoint>,
) -> Result<Rebuilt, RebuildError> {
    rebuild_damaged_store(
        &common::config(dir),
        accepts_empty_start,
        &hooks(fail_point),
    )
}

/// A rebuild that ends after `step`, as a killed process would.
fn stopped(dir: &TestDir, step: RebuildStep) {
    let result = rebuild(dir, false, Some(FailPoint::Rebuild(step)));
    assert!(result.is_err(), "{step:?}: {result:?}");
}

fn open_with(dir: &TestDir, fail_point: FailPoint) -> Result<Store, StoreError> {
    Store::open_with(common::config(dir), common::disk(), hooks(Some(fail_point)))
}

fn refused_as_damaged(result: Result<Store, StoreError>) {
    match result {
        Err(StoreError::Corrupt {
            component: seeky_core::StoreComponent::Database,
        }) => {}
        other => panic!("expected damage, got {:?}", other.map(|_| "a store")),
    }
}

/// Open the store, close it, and return the ids of its folders.
fn folders_after_open(dir: &TestDir) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let store = common::open(dir)?;
    let listed = store
        .read()?
        .list_roots()?
        .into_iter()
        .map(|root| root.id)
        .collect();
    store.shutdown()?;
    Ok(sorted(listed))
}

// SPEC-0006-R82
#[test]
fn a_rebuild_keeps_folders_exclusions_and_settings() -> TestResult {
    let (dir, roots) = damaged()?;
    let before = kept(&dir.data_dir());
    let size = std::fs::metadata(dir.data_dir().join("seeky.db"))?.len();

    let done = rebuild(&dir, false, None)?;
    assert_eq!(
        done,
        Rebuilt {
            folders: 2,
            settings: 2,
            size
        }
    );

    let store = common::open(&dir)?;
    let snapshot = store.read()?;
    let listed = snapshot.list_roots()?;
    assert_eq!(listed.len(), 2);
    let second = listed.iter().find(|root| root.id == roots[1]).unwrap();
    assert!(!second.watch_enabled);
    assert!(snapshot.root_exclusions()?.contains(&(
        roots[1].clone(),
        seeky_store::SavedList::Entries(vec!["private".into()])
    )));
    assert_eq!(snapshot.get_setting("alpha")?.as_deref(), Some("1"));
    assert_eq!(snapshot.counts()?.documents, 0, "indexed again later");
    drop(snapshot);
    store.shutdown()?;
    // Also the dates.
    assert_eq!(kept(&dir.data_dir()), before);
    Ok(())
}

// SPEC-0006-R82, SPEC-0002-R57
#[test]
fn a_rebuild_copies_no_history() -> TestResult {
    let holds = |content: &[u8]| {
        content
            .windows(SEARCHED.len())
            .any(|part| part == SEARCHED.as_bytes())
    };
    let (dir, _) = damaged()?;
    assert!(tree(&dir.data_dir()).values().any(|content| holds(content)));
    rebuild(&dir, false, None)?;
    assert!(!tree(&dir.data_dir()).values().any(|content| holds(content)));
    let rows: i64 =
        raw(&dir).query_row("SELECT COUNT(*) FROM search_history", [], |row| row.get(0))?;
    assert_eq!(rows, 0);
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_rebuild_leaves_no_file_of_the_old_index() -> TestResult {
    let (dir, _) = damaged()?;
    add_to_the_log(&dir)?;
    std::fs::write(dir.data_dir().join(".clean-shutdown"), b"stale")?;
    rebuild(&dir, false, None)?;
    let left: Vec<String> = tree(&dir.data_dir()).into_keys().collect();
    assert_eq!(left, ["cache/", "seeky.db"]);
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_rebuild_changes_nothing_outside_the_data_folder() -> TestResult {
    let (dir, _) = damaged()?;
    std::fs::write(dir.join("a").join("doc.txt"), b"the file of the person")?;
    std::fs::write(dir.join("beside.txt"), b"beside")?;
    let outside = || {
        let mut found = tree(dir.path());
        found.retain(|name, _| !name.starts_with("data/"));
        found
    };
    let before = outside();
    rebuild(&dir, false, None)?;
    assert!(before == outside());
    Ok(())
}

// SPEC-0006-R82: one file, so that a rename commits all of it.
#[test]
fn the_new_database_is_one_complete_file_before_the_commit() -> TestResult {
    let (dir, _) = damaged()?;
    let expected = kept(&dir.data_dir());
    let before = tree(&dir.data_dir());
    stopped(&dir, RebuildStep::Written);

    let mut after = tree(&dir.data_dir());
    let new = after.remove("seeky.db.new.tmp").expect("the new database");
    assert!(before == after, "nothing else is added or changed");
    assert_eq!(new[18..20], [1, 1], "written without a log");

    let alone = TestDir::new()?;
    std::fs::create_dir_all(alone.data_dir())?;
    std::fs::write(alone.data_dir().join("seeky.db"), new)?;
    assert_eq!(kept(&alone.data_dir()), expected);
    common::open(&alone)?.shutdown()?;
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_full_disk_before_the_commit_changes_nothing() -> TestResult {
    let (dir, _) = damaged()?;
    add_to_the_log(&dir)?;
    let before = tree(&dir.data_dir());
    let error = rebuild(&dir, false, Some(FailPoint::SqliteFull)).expect_err("full");
    assert!(matches!(error, RebuildError::DiskFull), "{error:?}");
    assert!(before == tree(&dir.data_dir()));
    Ok(())
}

// SPEC-0006-R82: stopped anywhere, there is the old index with its marker or
// the new one.
#[test]
fn a_stop_after_any_step_leaves_the_old_index_or_the_new_one() -> TestResult {
    let fixture = || -> Result<_, Box<dyn std::error::Error>> {
        let (dir, _) = damaged()?;
        add_to_the_log(&dir)?;
        let expected = kept(&dir.data_dir());
        assert_eq!(expected.0.len(), 3);
        Ok((dir, expected))
    };
    for step in RebuildStep::ALL {
        let (dir, expected) = fixture()?;
        let old = tree(&dir.data_dir());
        stopped(&dir, step);
        assert_eq!(kept(&dir.data_dir()), expected, "{step:?}");
        if matches!(step, RebuildStep::Written | RebuildStep::Identified) {
            let now = tree(&dir.data_dir());
            for name in ["seeky.db", "seeky.db-wal", "index/components/old/segment"] {
                assert!(old[name] == now[name], "{step:?}: {name}");
            }
            refused_as_damaged(common::open(&dir));
            assert_eq!(kept(&dir.data_dir()), expected, "{step:?}");
        } else {
            assert_eq!(folders_after_open(&dir)?.len(), 3, "{step:?}");
            assert_eq!(kept(&dir.data_dir()), expected, "{step:?}");
            let left = tree(&dir.data_dir());
            assert!(!left.contains_key("index/components/old/segment"));
            assert!(!left.contains_key(".database-damaged"), "{step:?}");
        }
    }

    // The open that completes the rebuild is stopped too.
    let finish_steps = &RebuildStep::ALL[3..];
    assert_eq!(finish_steps[0], RebuildStep::StampRemoved);
    for &step in finish_steps {
        let (dir, expected) = fixture()?;
        stopped(&dir, RebuildStep::Committed);
        refused_as_damaged(open_with(&dir, FailPoint::Rebuild(step)));
        assert_eq!(folders_after_open(&dir)?.len(), 3, "{step:?}");
        assert_eq!(kept(&dir.data_dir()), expected, "{step:?}");
    }
    Ok(())
}

// SPEC-0006-R82: SQLite applies an old log to a new database of the same name.
#[test]
fn the_old_wal_never_meets_the_new_database() -> TestResult {
    for &step in &RebuildStep::ALL[2..] {
        let (dir, _) = damaged()?;
        add_to_the_log(&dir)?;
        let wal = dir.data_dir().join("seeky.db-wal");
        assert!(std::fs::metadata(&wal)?.len() > 0, "there is an old log");
        stopped(&dir, step);
        assert!(
            dir.data_dir().join("seeky.db.new").exists() || !wal.exists(),
            "{step:?}: the new database has the name, beside the old log"
        );
        assert_eq!(folders_after_open(&dir)?.len(), 3, "{step:?}");
        let report: String = raw(&dir).query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        assert_eq!(report, "ok", "{step:?}");
    }
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_new_database_without_the_marker_is_deleted_and_not_used() -> TestResult {
    let (dir, roots) = store_with(&["a"])?;
    let (other, _) = store_with(&["b"])?;
    let new = dir.data_dir().join("seeky.db.new");
    std::fs::copy(other.data_dir().join("seeky.db"), &new)?;
    assert_eq!(folders_after_open(&dir)?, roots);
    assert!(!new.exists());

    // Also when there is no other database.
    std::fs::copy(other.data_dir().join("seeky.db"), &new)?;
    std::fs::remove_file(dir.data_dir().join("seeky.db"))?;
    assert_eq!(folders_after_open(&dir)?, Vec::<String>::new());
    assert!(!new.exists());
    Ok(())
}

// SPEC-0006-R82: a healthy index is never replaced.
#[test]
fn an_index_without_the_marker_is_not_rebuilt() -> TestResult {
    let (dir, _) = store_with(&["a"])?;
    let before = tree(&dir.data_dir());
    for accepts_empty_start in [false, true] {
        let error = rebuild(&dir, accepts_empty_start, None).expect_err("no marker");
        assert!(matches!(error, RebuildError::NoMarker), "{error:?}");
    }
    assert!(before == tree(&dir.data_dir()));
    Ok(())
}

// SPEC-0006-R18, R82: nothing can be read from such a file, and a rebuild still
// gives a store that opens.
#[test]
fn a_file_that_is_not_a_database_is_rebuilt_empty() -> TestResult {
    let (dir, _) = store_with(&["a"])?;
    std::fs::write(dir.data_dir().join("seeky.db"), [7_u8; 2_048])?;
    refused_as_damaged(common::open(&dir));

    let error = rebuild(&dir, false, None).expect_err("promised folders");
    assert!(
        matches!(error, RebuildError::FoldersUnreadable),
        "{error:?}"
    );
    let done = rebuild(&dir, true, None)?;
    assert_eq!(
        done,
        Rebuilt {
            folders: 0,
            settings: 0,
            size: 2_048
        }
    );
    assert_eq!(folders_after_open(&dir)?, Vec::<String>::new());
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_finish_that_fails_is_reported_as_damage_and_can_be_repeated() -> TestResult {
    let (dir, roots) = damaged()?;
    let expected = kept(&dir.data_dir());
    stopped(&dir, RebuildStep::Committed);
    // A folder where a file is expected cannot be deleted as a file.
    let blocked = dir.data_dir().join("seeky.db-shm");
    std::fs::create_dir(&blocked)?;

    refused_as_damaged(common::open(&dir));
    assert!(dir.data_dir().join("seeky.db.new").is_file());
    assert_eq!(kept(&dir.data_dir()), expected);
    let error = rebuild(&dir, false, None).expect_err("still blocked");
    assert!(matches!(error, RebuildError::Other(_)), "{error:?}");
    assert!(dir.data_dir().join("seeky.db.new").is_file());

    std::fs::remove_dir(&blocked)?;
    let done = rebuild(&dir, false, None)?;
    assert_eq!((done.folders, done.settings), (2, 2));
    assert_eq!(folders_after_open(&dir)?, sorted(roots));
    Ok(())
}

// SPEC-0006-R82, decision D2 of the plan.
#[test]
fn a_committed_file_never_replaces_a_database_made_after_it() -> TestResult {
    let committed = || -> Result<TestDir, Box<dyn std::error::Error>> {
        let (dir, _) = damaged()?;
        stopped(&dir, RebuildStep::Committed);
        Ok(dir)
    };
    let database = |dir: &TestDir| dir.data_dir().join("seeky.db");
    let new = |dir: &TestDir| dir.data_dir().join("seeky.db.new");

    // The person deletes the index, and an older Seeky makes a new one.
    let dir = committed()?;
    let (later, roots) = store_with(&["c"])?;
    std::fs::copy(database(&later), database(&dir))?;
    assert_eq!(folders_after_open(&dir)?, roots);
    assert!(!new(&dir).exists());

    // A marker that does not name the database.
    type Change = fn(&Path, &Path) -> TestResult;
    let emptied: Change = |marker, _| Ok(std::fs::write(marker, b"")?);
    let cut_off: Change = |marker, _| {
        let held = std::fs::read(marker)?;
        Ok(std::fs::write(marker, &held[..held.len() - 1])?)
    };
    let another_time: Change = |_, database| {
        let file = std::fs::OpenOptions::new().write(true).open(database)?;
        let modified = file.metadata()?.modified()?;
        Ok(file.set_modified(modified + std::time::Duration::from_secs(1))?)
    };
    for (name, change) in [
        ("emptied", emptied),
        ("cut off", cut_off),
        ("another time", another_time),
    ] {
        let dir = committed()?;
        change(&marker(&dir), &database(&dir))?;
        let old = std::fs::read(database(&dir))?;
        refused_as_damaged(common::open(&dir));
        assert!(!new(&dir).exists(), "{name}");
        assert!(std::fs::read(database(&dir))? == old, "{name}");
    }

    // Without any database, the committed one is all there is.
    let dir = committed()?;
    std::fs::remove_file(database(&dir))?;
    assert_eq!(folders_after_open(&dir)?.len(), 2);

    // A leftover must not begin to count when the next rebuild names the
    // database in the marker.
    let (dir, _) = damaged()?;
    std::fs::copy(database(&later), new(&dir))?;
    let old = std::fs::read(database(&dir))?;
    stopped(&dir, RebuildStep::Identified);
    refused_as_damaged(common::open(&dir));
    assert!(std::fs::read(database(&dir))? == old);
    assert!(!new(&dir).exists());
    Ok(())
}

// SPEC-0006-R82: the disk may fail between the commit and the finish.
#[test]
fn a_committed_file_that_went_bad_is_not_used_while_the_old_one_exists() -> TestResult {
    let database = |dir: &TestDir| dir.data_dir().join("seeky.db");
    let new = |dir: &TestDir| dir.data_dir().join("seeky.db.new");
    let gone_bad = || -> Result<_, Box<dyn std::error::Error>> {
        let (dir, roots) = damaged()?;
        stopped(&dir, RebuildStep::Committed);
        std::fs::write(new(&dir), [7_u8; 2_048])?;
        Ok((dir, roots))
    };

    let (dir, _) = gone_bad()?;
    let old = std::fs::read(database(&dir))?;
    assert_eq!(kept(&dir.data_dir()).0.len(), 2, "read from the old one");
    refused_as_damaged(common::open(&dir));
    assert!(!new(&dir).exists());
    assert!(std::fs::read(database(&dir))? == old);

    let (dir, roots) = gone_bad()?;
    assert_eq!(rebuild(&dir, false, None)?.folders, 2);
    assert_eq!(folders_after_open(&dir)?, sorted(roots));

    // With nothing better, the finish goes on: a message, and no empty index.
    let (dir, _) = gone_bad()?;
    std::fs::remove_file(database(&dir))?;
    refused_as_damaged(common::open(&dir));
    assert!(database(&dir).is_file() && !new(&dir).exists());

    // A lock is no damage.
    let (dir, _) = damaged()?;
    stopped(&dir, RebuildStep::Committed);
    let holder = rusqlite::Connection::open(new(&dir))?;
    holder.execute_batch("BEGIN EXCLUSIVE")?;
    let before = std::fs::read(database(&dir))?;
    let locked = common::open(&dir).map(|_| ());
    assert!(
        matches!(locked, Err(StoreError::Sqlite(rusqlite::ffi::SQLITE_BUSY))),
        "{locked:?}"
    );
    drop(holder);
    assert!(new(&dir).is_file());
    assert!(std::fs::read(database(&dir))? == before);
    assert_eq!(folders_after_open(&dir)?.len(), 2);
    Ok(())
}

// SPEC-0006-R82: a file system that cannot sync a folder would refuse the
// finish for ever, so the refusal comes before the commit.
#[test]
fn a_folder_that_cannot_be_synced_stops_the_rebuild_before_the_commit() -> TestResult {
    let (dir, _) = damaged()?;
    add_to_the_log(&dir)?;
    let expected = kept(&dir.data_dir());
    let all_but_the_marker = || {
        let mut found = tree(&dir.data_dir());
        found.remove(".database-damaged");
        found
    };
    let before = all_but_the_marker();
    let error = rebuild(&dir, false, Some(FailPoint::FolderSync)).expect_err("refused");
    assert!(matches!(error, RebuildError::Other(_)), "{error:?}");
    assert!(before == all_but_the_marker());
    refused_as_damaged(common::open(&dir));
    assert_eq!(kept(&dir.data_dir()), expected);
    Ok(())
}

// SPEC-0006-R82: the identity of the replaced database is in the marker.
#[test]
fn a_later_damage_report_keeps_what_the_marker_holds() -> TestResult {
    let (dir, _) = damaged()?;
    stopped(&dir, RebuildStep::Identified);
    let held = std::fs::read(marker(&dir))?;
    assert!(held.starts_with(b"replaces "));

    refused_as_damaged(common::open(&dir));
    assert_eq!(std::fs::read(marker(&dir))?, held);
    report_open_failure(
        &dir.data_dir(),
        StoreError::Corrupt {
            component: seeky_core::StoreComponent::Database,
        },
    );
    assert_eq!(std::fs::read(marker(&dir))?, held);
    Ok(())
}

// SPEC-0006-R82
#[test]
fn readable_folders_are_kept_although_an_empty_start_was_accepted() -> TestResult {
    let (dir, roots) = damaged()?;
    assert_eq!(rebuild(&dir, true, None)?.folders, 2);
    assert_eq!(folders_after_open(&dir)?, sorted(roots));

    // Folders that were promised and cannot be read stop the rebuild.
    let (dir, _) = damaged()?;
    damage_table(&dir, "roots")?;
    let before = tree(&dir.data_dir());
    let error = rebuild(&dir, false, None).expect_err("promised folders");
    assert!(
        matches!(error, RebuildError::FoldersUnreadable),
        "{error:?}"
    );
    assert!(before == tree(&dir.data_dir()));

    let done = rebuild(&dir, true, None)?;
    assert_eq!((done.folders, done.settings), (0, 0));
    assert_eq!(folders_after_open(&dir)?, Vec::<String>::new());
    Ok(())
}

// SPEC-0006-R82: "cannot be looked up" is not "there is no marker".
#[test]
fn a_marker_that_cannot_be_looked_up_deletes_nothing() -> TestResult {
    let denied = |error: StoreError| {
        assert!(
            matches!(error, StoreError::Io(std::io::ErrorKind::PermissionDenied)),
            "{error:?}"
        );
    };
    let (dir, _) = damaged()?;
    stopped(&dir, RebuildStep::Committed);
    std::fs::write(dir.data_dir().join("seeky.db.new.tmp"), b"left over")?;
    let quarantine = dir.data_dir().join("quarantine");
    std::fs::create_dir(&quarantine)?;
    let before = tree(&dir.data_dir());
    denied(
        open_with(&dir, FailPoint::MarkerLookup)
            .map(|_| ())
            .expect_err("unknown"),
    );
    let error = rebuild(&dir, true, Some(FailPoint::MarkerLookup)).expect_err("unknown");
    assert!(matches!(error, RebuildError::Other(_)), "{error:?}");
    assert!(before == tree(&dir.data_dir()));

    // A start with nothing of a rebuild.
    let (healthy, _) = store_with(&["a"])?;
    std::fs::create_dir(healthy.data_dir().join("quarantine"))?;
    let before = tree(&healthy.data_dir());
    denied(
        open_with(&healthy, FailPoint::MarkerLookup)
            .map(|_| ())
            .expect_err("unknown"),
    );
    assert!(before == tree(&healthy.data_dir()));

    // A link to itself is a lookup that the system fails.
    #[cfg(unix)]
    {
        std::fs::remove_file(marker(&dir))?;
        std::os::unix::fs::symlink(marker(&dir), marker(&dir))?;
        assert!(common::open(&dir).is_err());
        for name in ["seeky.db", "seeky.db.new", "seeky.db.new.tmp"] {
            assert!(dir.data_dir().join(name).is_file(), "{name}");
        }
        assert!(quarantine.is_dir());
    }
    Ok(())
}

// SPEC-0006-R82: a journal that stays would be applied to a later file.
#[test]
fn a_leftover_temporary_database_goes_with_its_side_files() -> TestResult {
    let (dir, roots) = store_with(&["a"])?;
    let names = ["", "-journal", "-wal", "-shm"]
        .map(|suffix| dir.data_dir().join(format!("seeky.db.new.tmp{suffix}")));
    for name in &names {
        std::fs::write(name, b"half written")?;
    }
    assert_eq!(folders_after_open(&dir)?, roots);
    for name in &names {
        assert!(!name.exists(), "{}", name.display());
    }
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_quarantine_folder_of_an_older_version_is_deleted() -> TestResult {
    let (dir, _) = store_with(&["a"])?;
    let quarantine = dir.data_dir().join("quarantine");
    std::fs::create_dir(&quarantine)?;
    std::fs::write(quarantine.join("1-seeky.db"), b"old")?;
    common::open(&dir)?.shutdown()?;
    assert!(!quarantine.exists());
    Ok(())
}

// SPEC-0006-R82: Windows. A program that holds a file of the old index stops
// the rebuild before anything is changed.
#[cfg(windows)]
#[test]
fn a_held_file_is_reported_as_in_use_and_changes_nothing() -> TestResult {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ_AND_WRITE: u32 = 3;
    for held in ["seeky.db", "index/components/old/segment"] {
        let (dir, _) = damaged()?;
        let before = tree(&dir.data_dir());
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_AND_WRITE)
            .open(dir.data_dir().join(held))?;
        let error = rebuild(&dir, false, None).expect_err("held");
        assert!(matches!(error, RebuildError::InUse), "{held}: {error:?}");
        drop(holder);
        assert!(before == tree(&dir.data_dir()), "{held}");
    }
    Ok(())
}
