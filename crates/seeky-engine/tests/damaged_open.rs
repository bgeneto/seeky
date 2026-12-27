//! An open that meets damage behind the store (SPEC-0006-R82): the store opens,
//! and only then does the engine read the bad page.

#![allow(clippy::unwrap_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult};
use seeky_core::StoreComponent;
use seeky_engine::{Engine, EngineConfig, EngineError, StandIns};
use seeky_store::{Store, StoreConfig, StoreError, TestHooks, VolumeDiskSpace, WriteCommand};
use std::sync::Arc;
use std::time::Duration;

fn config(dir: &TestDir) -> EngineConfig {
    EngineConfig {
        data_dir: dir.join("data"),
        resource_dir: None,
    }
}

/// A closed index with one folder and these settings. Returns what the row of
/// the folder begins with.
fn closed_index(
    dir: &TestDir,
    settings: &[(&str, &str)],
) -> Result<String, Box<dyn std::error::Error>> {
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let store = Store::open(
        StoreConfig::new(dir.join("data")),
        Arc::new(VolumeDiskSpace::new(dir.join("data"))),
    )?;
    let writer = store.writer();
    writer
        .submit(WriteCommand::AddRoot {
            path: corpus.to_string_lossy().into_owned(),
        })?
        .wait()?;
    let settings = settings
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    writer.submit(WriteCommand::Settings(settings))?.wait()?;
    let root = store.read()?.list_roots()?.remove(0);
    store.shutdown()?;
    Ok(format!("{}{}", root.id, root.path))
}

/// Overwrite the pages that hold `row`, as a bad sector would. A row of a table
/// has its columns side by side; the indexes of the table have only one of them.
fn damage_row(dir: &TestDir, row: &str) -> TestResult {
    let path = dir.join("data").join("seeky.db");
    let mut bytes = std::fs::read(&path)?;
    let size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    let mut damaged = 0;
    for page in bytes.chunks_mut(size).skip(1) {
        if page.windows(row.len()).any(|at| at == row.as_bytes()) {
            page.fill(0xFF);
            damaged += 1;
        }
    }
    assert_eq!(damaged, 1, "one page holds the row");
    std::fs::write(&path, &bytes)?;
    Ok(())
}

fn marker(dir: &TestDir) -> std::path::PathBuf {
    dir.join("data").join(".database-damaged")
}

fn assert_damage(outcome: Result<Engine, EngineError>) {
    let error = outcome.err().expect("the open fails");
    assert!(
        matches!(
            error,
            EngineError::Storage(StoreError::Corrupt {
                component: StoreComponent::Database
            })
        ),
        "{error:?}"
    );
}

fn open(dir: &TestDir) -> Result<Engine, EngineError> {
    Engine::open_lexical_for_test(config(dir), Arc::new(NoopEvents))
}

// SPEC-0006-R82: only the parser of the provider settings reads this row, and it
// falls back to a default for a value that is not there.
#[test]
fn damaged_settings_fail_the_open_and_leave_the_marker() -> TestResult {
    let dir = TestDir::new("damaged-settings")?;
    closed_index(&dir, &[("providers.policy", "cpu-only")])?;
    damage_row(&dir, "providers.policycpu-only")?;
    assert!(!marker(&dir).exists(), "nothing has read the page yet");

    assert_damage(open(&dir));
    assert!(marker(&dir).is_file());
    // The next open of the same process meets the damage, not a lock.
    assert_damage(open(&dir));
    Ok(())
}

// SPEC-0006-R82
#[test]
fn a_damaged_folder_list_fails_the_open_and_leaves_the_marker() -> TestResult {
    let dir = TestDir::new("damaged-roots")?;
    let row = closed_index(&dir, &[])?;
    damage_row(&dir, &row)?;
    assert!(!marker(&dir).exists(), "nothing has read the page yet");

    assert_damage(open(&dir));
    assert!(marker(&dir).is_file());
    Ok(())
}

/// Set the high bit of the first byte of a stored value, as a disk flips it:
/// the page stays sound, and the value is no text.
fn flip_a_bit(dir: &TestDir, key: &str, value: &str) -> TestResult {
    let path = dir.join("data").join("seeky.db");
    let mut bytes = std::fs::read(&path)?;
    let row = format!("{key}{value}");
    let found: Vec<usize> = bytes
        .windows(row.len())
        .enumerate()
        .filter_map(|(at, window)| (window == row.as_bytes()).then_some(at))
        .collect();
    assert_eq!(found.len(), 1, "the row is stored once");
    bytes[found[0] + key.len()] |= 0x80;
    std::fs::write(&path, &bytes)?;
    Ok(())
}

// SPEC-0006-R82: the page check passes such a value; only its reader meets it.
// The second key is read by the parser of the OCR settings alone.
#[test]
fn a_setting_that_is_not_utf8_fails_the_open_as_damage() -> TestResult {
    for (name, key, value) in [
        ("flipped-policy", "providers.policy", "cpu-only"),
        ("flipped-ocr", "ocr.page_dpi", "150"),
    ] {
        let dir = TestDir::new(name)?;
        closed_index(&dir, &[(key, value)])?;
        flip_a_bit(&dir, key, value)?;
        assert!(!marker(&dir).exists(), "nothing has read the value yet");

        assert_damage(open(&dir));
        assert!(marker(&dir).is_file(), "{key}");
        assert_damage(open(&dir));
    }
    Ok(())
}

/// The open fails and nothing of it stays: no thread holds the store, and its
/// files can be deleted.
fn assert_nothing_stays_open(dir: &TestDir) -> TestResult {
    // The store keeps its hooks as long as anything of it lives.
    let alive = Arc::new(());
    let held = Arc::clone(&alive);
    let hooks = TestHooks {
        // A slow disk: the writer is still busy when the open fails.
        before_command: Some(Arc::new(move || {
            let _ = &held;
            std::thread::sleep(Duration::from_millis(200));
        })),
        ..TestHooks::default()
    };
    let stand_ins = StandIns {
        volume: Some((Arc::new(VolumeDiskSpace::new(dir.join("data"))), hooks)),
        ..StandIns::default()
    };
    assert_damage(Engine::open_with_stand_ins_for_test(
        config(dir),
        Arc::new(NoopEvents),
        stand_ins,
    ));
    assert_eq!(Arc::strong_count(&alive), 1, "the store is closed");
    // Windows refuses this while a file of it is open.
    std::fs::remove_dir_all(dir.join("data"))?;
    open(dir)?.shutdown()?;
    Ok(())
}

// SPEC-0006-R82: once for a failure before the engine exists, and once for one
// after its lanes and watchers have started.
#[test]
fn a_failed_open_leaves_no_file_of_the_index_open() -> TestResult {
    let early = TestDir::new("failed-open-early")?;
    closed_index(&early, &[("providers.policy", "cpu-only")])?;
    damage_row(&early, "providers.policycpu-only")?;
    assert_nothing_stays_open(&early)?;

    let late = TestDir::new("failed-open-late")?;
    // Enough rows before it that the last one, which the open reads only when
    // everything runs, is on a page of its own.
    let filler = "x".repeat(3_000);
    closed_index(
        &late,
        &[
            ("test.filler.0", &filler),
            ("test.filler.1", &filler),
            ("test.filler.2", &filler),
            ("test.filler.3", &filler),
            ("index.exclusions_sweep_pending", "1"),
        ],
    )?;
    damage_row(&late, "index.exclusions_sweep_pending1")?;
    assert_nothing_stays_open(&late)
}
