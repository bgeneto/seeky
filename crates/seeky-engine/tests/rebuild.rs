//! The rebuild of a damaged index through the engine (ADR-0123, SPEC-0006-R82,
//! SPEC-0007-R13), on an index that the engine has made and a test has damaged.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config, wait_until};
use seeky_core::StoreComponent;
use seeky_engine::indexing::InstanceLock;
use seeky_engine::{Engine, GovernorMode, RebuildFailure, SearchRequest};
use seeky_store::{
    Store, StoreConfig, StoreError, VolumeDiskSpace, WriteCommand, report_open_failure,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

const PATIENCE: Duration = Duration::from_secs(30);
const FOLDER: &str = "private-folder-name";

fn data_dir(dir: &TestDir) -> PathBuf {
    config(dir).data_dir
}

fn open(dir: &TestDir) -> Outcome<Engine> {
    Ok(Engine::open_lexical_for_test(
        config(dir),
        Arc::new(NoopEvents),
    )?)
}

/// The names of the files that a search finds, once each.
fn found(engine: &Engine) -> Vec<String> {
    let response = engine
        .search(&SearchRequest {
            query: "budget".into(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        })
        .unwrap();
    let mut names: Vec<String> = response
        .hits
        .iter()
        .map(|hit| {
            let name = Path::new(&hit.path).file_name().unwrap();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn settle(engine: &Engine) {
    let _ = engine.index_control().wait_for_reconcile(PATIENCE);
    assert!(engine.wait_for_changes_for_test(PATIENCE));
    let idle = || {
        let lanes = engine.index_control().status().lanes;
        lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    };
    assert!(wait_until(idle), "the index settles");
}

/// A closed index of one folder with these files, all of them indexed.
fn indexed(name: &str, files: &[&str]) -> Outcome<(TestDir, PathBuf)> {
    let dir = TestDir::new(name)?;
    let folder = dir.join(FOLDER);
    for file in files {
        let path = folder.join(file);
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, format!("The annual budget report called {file}."))?;
    }
    let engine = open(&dir)?;
    engine.index_path(&folder)?;
    let root = engine.list_roots()?.remove(0);
    settle(&engine);
    assert_eq!(found(&engine).len(), files.len());
    engine.shutdown()?;
    Ok((dir, PathBuf::from(root.path)))
}

/// Change the stored index while no engine runs.
fn change(dir: &TestDir, command: impl FnOnce(String) -> WriteCommand) -> TestResult {
    let store = Store::open(
        StoreConfig::new(data_dir(dir)),
        Arc::new(VolumeDiskSpace::new(data_dir(dir))),
    )?;
    let id = store.read()?.list_roots()?.remove(0).id;
    store.writer().submit(command(id))?.wait()?;
    store.shutdown()?;
    Ok(())
}

fn set(dir: &TestDir, key: &str, value: &str) -> TestResult {
    let pair = (key.to_owned(), value.to_owned());
    change(dir, |_| WriteCommand::Settings(vec![pair]))
}

/// Overwrite the pages that hold `row`, as a bad sector would. A row of a table
/// has its columns side by side; the indexes of the table have only one of them.
fn damage_row(dir: &TestDir, row: &str) -> TestResult {
    let path = data_dir(dir).join("seeky.db");
    let mut bytes = std::fs::read(&path)?;
    let size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    let mut damaged = 0;
    for page in bytes.chunks_mut(size).skip(1) {
        if page.windows(row.len()).any(|at| at == row.as_bytes()) {
            page.fill(0xFF);
            damaged += 1;
        }
    }
    assert!(damaged > 0, "a page holds the row");
    std::fs::write(&path, &bytes)?;
    Ok(())
}

/// Damage the table of the files, which a rebuild does not read, leave the
/// marker as the page check of a running application does, and let the open of
/// the next start fail on it.
fn damage(dir: &TestDir, folder: &Path, file: &str) -> TestResult {
    damage_row(
        dir,
        &format!("{file}{}", folder.join(file).to_string_lossy()),
    )?;
    let found = StoreError::Corrupt {
        component: StoreComponent::Database,
    };
    report_open_failure(&data_dir(dir), found);
    assert!(open(dir).is_err(), "the open meets the damage");
    assert!(data_dir(dir).join(".database-damaged").is_file());
    Ok(())
}

/// Every file of the data folder with its content, but the lock file, which a
/// holder keeps to itself on Windows.
fn files(dir: &TestDir) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![data_dir(dir)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                folders.push(path.clone());
                found.insert(path, Vec::new());
            } else if entry.file_name() != "index.lock" {
                let content = std::fs::read(&path).unwrap();
                found.insert(path, content);
            }
        }
    }
    found
}

fn rebuild(dir: &TestDir, without_folders: bool) -> Result<(), RebuildFailure> {
    Engine::rebuild_damaged_index(&config(dir), without_folders)
}

// SPEC-0007-R13, SPEC-0006-R82: a lock taken by hand stands for the other process.
#[test]
fn a_rebuild_is_refused_while_another_process_holds_the_index() -> TestResult {
    let (dir, folder) = indexed("rebuild-locked", &["a.txt"])?;
    damage(&dir, &folder, "a.txt")?;
    let other = InstanceLock::acquire(&data_dir(&dir)).expect("lock");
    let before = files(&dir);

    assert_eq!(
        Engine::damaged_index(&config(&dir)),
        Err(RebuildFailure::IndexInUse)
    );
    assert_eq!(rebuild(&dir, true), Err(RebuildFailure::IndexInUse));
    assert!(before == files(&dir));

    drop(other);
    assert_eq!(Engine::damaged_index(&config(&dir)), Ok(Some(vec![folder])));
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_rebuild_is_refused_when_promised_folders_cannot_be_read() -> TestResult {
    let (dir, folder) = indexed("rebuild-lost", &["a.txt"])?;
    let store = Store::open(
        StoreConfig::new(data_dir(&dir)),
        Arc::new(VolumeDiskSpace::new(data_dir(&dir))),
    )?;
    let root = store.read()?.list_roots()?.remove(0);
    store.shutdown()?;
    damage_row(&dir, &format!("{}{}", root.id, folder.to_string_lossy()))?;
    assert!(open(&dir).is_err(), "the open meets the damage");

    assert_eq!(Engine::damaged_index(&config(&dir)), Ok(None));
    let before = files(&dir);
    assert_eq!(rebuild(&dir, false), Err(RebuildFailure::FoldersUnreadable));
    assert!(before == files(&dir));

    assert_eq!(rebuild(&dir, true), Ok(()));
    let engine = open(&dir)?;
    assert!(engine.list_roots()?.is_empty());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_rebuilt_index_finds_the_files_again() -> TestResult {
    let (dir, folder) = indexed("rebuild-finds", &["a.txt", "sub/b.txt"])?;
    damage(&dir, &folder, "a.txt")?;
    assert_eq!(Engine::damaged_index(&config(&dir)), Ok(Some(vec![folder])));
    assert_eq!(rebuild(&dir, false), Ok(()));

    let engine = open(&dir)?;
    assert!(wait_until(|| found(&engine) == ["a.txt", "b.txt"]));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R82, SPEC-0007-R70
#[test]
fn excluded_files_stay_out_after_a_rebuild() -> TestResult {
    let (dir, folder) = indexed("rebuild-excluded", &["keep.txt", "Archive/old.txt", "n.md"])?;
    change(&dir, |id| WriteCommand::SetRootExclusions {
        id,
        subfolders: vec!["Archive".into()],
    })?;
    set(&dir, "index.exclude_patterns", r#"["*.md"]"#)?;
    damage(&dir, &folder, "keep.txt")?;
    assert_eq!(rebuild(&dir, false), Ok(()));

    let engine = open(&dir)?;
    settle(&engine);
    assert_eq!(found(&engine), ["keep.txt"]);
    let root = engine.list_roots()?.remove(0);
    assert_eq!(engine.known_paths_for_test(&root.id)?, ["keep.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R82, SPEC-0007-R1
#[test]
fn a_paused_index_stays_paused_after_a_rebuild() -> TestResult {
    let (dir, folder) = indexed("rebuild-paused", &["a.txt"])?;
    set(&dir, "index.paused", "1")?;
    damage(&dir, &folder, "a.txt")?;
    assert_eq!(rebuild(&dir, false), Ok(()));

    let engine = open(&dir)?;
    assert_eq!(engine.index_control().mode().mode, GovernorMode::Paused);
    assert_eq!(found(&engine), Vec::<String>::new());
    engine.index_control().set_mode(GovernorMode::Default)?;
    assert!(wait_until(|| found(&engine) == ["a.txt"]));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R82, SPEC-0007-R70: a list that names no subfolder cannot be read,
// and blocks its folder.
#[test]
fn an_unreadable_exclusion_list_stays_blocked_after_a_rebuild() -> TestResult {
    let (dir, folder) = indexed("rebuild-blocked", &["a.txt"])?;
    change(&dir, |id| WriteCommand::SetRootExclusions {
        id,
        subfolders: vec!["..".into()],
    })?;
    damage(&dir, &folder, "a.txt")?;
    assert_eq!(rebuild(&dir, false), Ok(()));

    let engine = open(&dir)?;
    settle(&engine);
    assert!(engine.exclusions()?.folders[0].unreadable);
    assert_eq!(found(&engine), Vec::<String>::new());
    engine.shutdown()?;
    Ok(())
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// SPEC-0006-R82, SPEC-0017-R4
#[test]
fn the_rebuild_logs_counts_and_no_names() -> TestResult {
    let (dir, folder) = indexed("rebuild-log", &["secret-file.txt"])?;
    damage(&dir, &folder, "secret-file.txt")?;
    let _all = common::keep_log_statements_on();
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        let other = InstanceLock::acquire(&data_dir(&dir)).expect("lock");
        assert_eq!(rebuild(&dir, false), Err(RebuildFailure::IndexInUse));
        drop(other);
        assert_eq!(rebuild(&dir, false), Ok(()));
        // No marker is left, so there is nothing to rebuild.
        assert_eq!(rebuild(&dir, false), Err(RebuildFailure::RebuildFailed));
    });

    let log = String::from_utf8(log.0.lock().unwrap().clone())?;
    let events: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("event=\"index.rebuild\""))
        .collect();
    assert_eq!(events.len(), 3, "{log}");
    let has = |event: &str, fields: &[&str]| {
        for field in fields {
            assert!(event.contains(field), "{field}: {event}");
        }
    };
    has(events[0], &["outcome=\"index-in-use\"", "elapsed_ms="]);
    assert!(!events[0].contains("folders="), "{}", events[0]);
    has(
        events[1],
        &[
            "outcome=\"rebuilt\"",
            "folders=1",
            "settings=",
            "size_bytes=",
            "elapsed_ms=",
        ],
    );
    has(events[2], &["outcome=\"rebuild-failed\"", "cause="]);
    let data = dir.0.file_name().unwrap().to_string_lossy();
    for name in [FOLDER, "secret-file", data.as_ref()] {
        assert!(!log.contains(name), "{name}: {log}");
    }
    Ok(())
}

/// Hold the database as a program does that lets others read and write it, but
/// not delete it.
#[cfg(windows)]
fn hold_database(dir: &TestDir) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ_AND_WRITE: u32 = 3;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_AND_WRITE)
        .open(data_dir(dir).join("seeky.db"))
}

// SPEC-0006-R82
#[cfg(windows)]
#[test]
fn a_file_held_by_another_program_stops_the_rebuild_before_the_commit() -> TestResult {
    let (dir, folder) = indexed("rebuild-held", &["a.txt"])?;
    damage(&dir, &folder, "a.txt")?;
    let holder = hold_database(&dir)?;
    let before = files(&dir);

    assert_eq!(rebuild(&dir, false), Err(RebuildFailure::IndexInUse));
    assert!(before == files(&dir));

    drop(holder);
    assert_eq!(rebuild(&dir, false), Ok(()));
    Ok(())
}

// SPEC-0006-R82, SPEC-0007-R13
#[cfg(windows)]
#[test]
fn a_file_held_for_a_moment_does_not_stop_the_rebuild() -> TestResult {
    let (dir, folder) = indexed("rebuild-held-briefly", &["a.txt"])?;
    damage(&dir, &folder, "a.txt")?;
    let holder = hold_database(&dir)?;
    let written = data_dir(&dir).join("seeky.db.new.tmp");

    std::thread::scope(|scope| {
        scope.spawn(|| {
            assert!(wait_until(|| written.exists()), "the rebuild has begun");
            // It cannot end while the file is held, so it runs now.
            assert!(matches!(
                InstanceLock::acquire(&data_dir(&dir)),
                Err(seeky_engine::indexing::InstanceLockError::Held)
            ));
            // How long the other program holds the file, not a wait for the
            // rebuild: the new database is written well within it.
            std::thread::sleep(Duration::from_millis(500));
            drop(holder);
        });
        assert_eq!(rebuild(&dir, false), Ok(()));
    });
    Ok(())
}
