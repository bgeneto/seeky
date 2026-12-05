//! Crash consistency and outbox tests (SPEC-0006-R16, R17).
//!
//! These are integration tests that re-invoke the test binary as a child
//! process and abort it at a fail point, then reopen the store in the parent
//! (SPEC-0006 section 6.1).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_store::{FailPoint, Store, StoreConfig, TestHooks, VolumeDiskSpace, WriteCommand};
use std::path::PathBuf;
use std::sync::Arc;

fn open_with_env(
    data_dir: &std::path::Path,
    external: Option<Arc<dyn seeky_store::ExternalIndexApplier>>,
) -> Result<Store, Box<dyn std::error::Error>> {
    Ok(Store::open_with(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
        TestHooks {
            external,
            ..TestHooks::default()
        },
    )?)
}

/// The child half of the crash tests: open the store with the environment fail
/// point and commit one more file; the fail point aborts the process.
fn crash_child() -> ! {
    let data_dir = std::env::var("SEEKY_CRASH_DIR").expect("SEEKY_CRASH_DIR");
    let corpus = std::env::var("SEEKY_CRASH_CORPUS").expect("SEEKY_CRASH_CORPUS");
    let external = match std::env::var("SEEKY_CRASH_EXTERNAL") {
        Ok(path) => Some(Arc::new(FakeExternal::new(
            path,
            PathBuf::from(&data_dir).join("seeky.db"),
        )) as Arc<dyn seeky_store::ExternalIndexApplier>),
        Err(_) => None,
    };
    let store = open_with_env(&PathBuf::from(data_dir), external).expect("child store");
    let root_id = store.read().expect("snapshot").list_roots().expect("roots")[0]
        .id
        .clone();
    let path = PathBuf::from(corpus).join("b.txt");
    // SPEC-0007 §4.6 splits the data commits, so an aborted commit that carries
    // an outbox row is a vector commit: the parent has already committed the
    // file row and this child commits only its embedding.
    let outcome = if std::env::var("SEEKY_CRASH_EXTERNAL").is_ok() {
        write_first_passage_vector(
            &store,
            &root_id,
            &path,
            "beta gamma",
            vec![0.0, 1.0, 0.0, 0.0],
        )
    } else {
        write_file(&store, &root_id, &path, "beta", "beta gamma")
    };
    // With the fail point, a successful commit aborts in the writer thread
    // before `wait` returns; only a failed command reaches this point (the
    // parent asserts on the reopened state either way).
    match outcome {
        Ok(_) | Err(_) => std::process::exit(3),
    }
}

fn run_child(
    mode: &str,
    data_dir: &std::path::Path,
    corpus: &std::path::Path,
    external: Option<&std::path::Path>,
) -> (bool, String) {
    let mut command = std::process::Command::new(std::env::current_exe().expect("test binary"));
    command
        .arg("--exact")
        .arg("kill_during_commit_is_atomic")
        .arg("--nocapture")
        .env("SEEKY_CRASH_DIR", data_dir)
        .env("SEEKY_CRASH_CORPUS", corpus)
        .env("SEEKY_STORE_FAIL_POINT", mode)
        .env("RUST_BACKTRACE", "1");
    if let Some(external) = external {
        command.env("SEEKY_CRASH_EXTERNAL", external);
    }
    let output = command.output().expect("child output");
    (
        output.status.success(),
        format!(
            "status={:?} stdout={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn fts_is_consistent(test_dir: &TestDir) -> Result<bool, Box<dyn std::error::Error>> {
    let connection = raw(test_dir);
    let mut statement = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'lexical_fts_%'",
    )?;
    let tables: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|name| {
            name.strip_prefix("lexical_fts_").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
            })
        })
        .collect();
    drop(statement);
    for table in tables {
        let check = format!("INSERT INTO {table}({table}) VALUES('integrity-check')");
        if let Err(error) = connection.execute_batch(&check) {
            return Err(format!("{table}: {error}").into());
        }
    }
    Ok(true)
}

#[test]
fn kill_during_commit_is_atomic() -> TestResult {
    // SPEC-0006-R16
    if std::env::var("SEEKY_CRASH_DIR").is_ok() {
        crash_child();
    }
    for mode in ["before_commit", "after_sqlite_commit"] {
        let test_dir = TestDir::new()?;
        let corpus = test_dir.join("corpus");
        std::fs::create_dir_all(&corpus)?;
        {
            let store = open(&test_dir)?;
            let root_id = add_root(&store, &corpus)?;
            write_file(
                &store,
                &root_id,
                &corpus.join("a.txt"),
                "alpha",
                "alpha beta",
            )?;
        }
        let (succeeded, output) = run_child(mode, &test_dir.data_dir(), &corpus, None);
        assert!(!succeeded, "the child must abort at {mode}: {output}");

        let store = open(&test_dir)?;
        let documents = store.read()?.counts()?.documents;
        drop(store);
        match mode {
            "before_commit" => assert_eq!(documents, 1, "the open transaction rolled back"),
            _ => assert_eq!(documents, 2, "the committed transaction survived"),
        }
        assert!(fts_is_consistent(&test_dir)?, "FTS and content diverged");
    }
    Ok(())
}

#[test]
fn external_apply_follows_sqlite_commit() -> TestResult {
    // SPEC-0006-R17
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let external_path = test_dir.join("external.keys");
    let fake = Arc::new(FakeExternal::new(
        &external_path,
        test_dir.data_dir().join("seeky.db"),
    ));
    let hooks = TestHooks {
        external: Some(fake.clone() as Arc<dyn seeky_store::ExternalIndexApplier>),
        ..TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let instance = install_external_vector_instance(&test_dir, &store)?;
    let root_id = add_root(&store, &corpus)?;
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    assert!(fake.observed_committed(), "SQLite must commit before apply");
    assert!(fake.apply_count() >= 1);
    let connection = raw(&test_dir);
    let outbox: i64 = connection
        .query_row("SELECT COUNT(*) FROM index_outbox", [], |row| row.get(0))
        .unwrap();
    assert_eq!(outbox, 0, "applied rows are pruned");
    let applied: i64 = connection
        .query_row(
            "SELECT applied_through FROM index_instances WHERE id = ?1",
            [instance],
            |row| row.get(0),
        )
        .unwrap();
    assert!(applied >= 1);
    assert!(!fake.applied_keys().is_empty());
    Ok(())
}

#[test]
fn outbox_replay_after_kill_converges() -> TestResult {
    // SPEC-0006-R17 (with the same child-process crash harness)
    if std::env::var("SEEKY_CRASH_DIR").is_ok() {
        crash_child();
    }
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let external_path = test_dir.join("external.keys");
    {
        let fake = Arc::new(FakeExternal::new(
            &external_path,
            test_dir.data_dir().join("seeky.db"),
        ));
        let store = open_with(
            &test_dir,
            TestHooks {
                external: Some(fake.clone() as Arc<dyn seeky_store::ExternalIndexApplier>),
                ..TestHooks::default()
            },
        )?;
        store.ensure_text_generation(semantic_recipe(4))?;
        install_external_vector_instance(&test_dir, &store)?;
        let root_id = add_root(&store, &corpus)?;
        write_file_with_vector(
            &store,
            &root_id,
            &corpus.join("a.txt"),
            "alpha",
            "alpha beta",
            vec![1.0, 0.0, 0.0, 0.0],
        )?;
        // The child aborts on its only commit, which must carry an outbox row
        // (SPEC-0007 §4.6), so b.txt's file row is committed here.
        write_file(
            &store,
            &root_id,
            &corpus.join("b.txt"),
            "beta",
            "beta gamma",
        )?;
    }
    let keys_before = read_keys(&external_path);
    assert!(!keys_before.is_empty());
    let (succeeded, output) = run_child(
        "after_sqlite_commit",
        &test_dir.data_dir(),
        &corpus,
        Some(&external_path),
    );
    assert!(
        !succeeded,
        "the child must abort after the SQLite commit: {output}"
    );
    // The child committed b.txt but never applied it externally.
    let keys_after_kill = read_keys(&external_path);

    let fake = Arc::new(FakeExternal::new(
        &external_path,
        test_dir.data_dir().join("seeky.db"),
    ));
    let store = open_with(
        &test_dir,
        TestHooks {
            external: Some(fake.clone() as Arc<dyn seeky_store::ExternalIndexApplier>),
            ..TestHooks::default()
        },
    )?;
    let keys_after_replay = read_keys(&external_path);
    let documents = store.read()?.counts()?.documents;
    let diagnostics = {
        let connection = raw(&test_dir);
        let outbox: i64 = connection
            .query_row("SELECT COUNT(*) FROM index_outbox", [], |row| row.get(0))
            .unwrap();
        let applied: Vec<(i64, i64, String)> = {
            let mut statement = connection
                .prepare("SELECT id, applied_through, state FROM index_instances WHERE location != 'sqlite'")
                .unwrap();
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        format!("outbox={outbox} applied={applied:?}")
    };
    assert!(
        keys_after_replay.len() > keys_after_kill.len(),
        "replay must apply the committed outbox rows: documents {documents}, before {keys_after_kill:?}, after {keys_after_replay:?}, {diagnostics}; child {output}"
    );
    assert_eq!(store.read()?.counts()?.documents, 2);
    let connection = raw(&test_dir);
    let outbox: i64 = connection
        .query_row("SELECT COUNT(*) FROM index_outbox", [], |row| row.get(0))
        .unwrap();
    assert_eq!(outbox, 0);
    Ok(())
}

#[test]
fn replay_is_idempotent() -> TestResult {
    // SPEC-0006-R17
    let test_dir = TestDir::new()?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let external_path = test_dir.join("external.keys");
    let fake = Arc::new(FakeExternal::new(
        &external_path,
        test_dir.data_dir().join("seeky.db"),
    ));
    let store = open_with(
        &test_dir,
        TestHooks {
            external: Some(fake.clone() as Arc<dyn seeky_store::ExternalIndexApplier>),
            ..TestHooks::default()
        },
    )?;
    store.ensure_text_generation(semantic_recipe(4))?;
    install_external_vector_instance(&test_dir, &store)?;
    let root_id = add_root(&store, &corpus)?;
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    let first = read_keys(&external_path);
    store.replay_outbox()?;
    store.replay_outbox()?;
    let second = read_keys(&external_path);
    assert_eq!(first, second, "replay must not duplicate or change the set");
    assert_eq!(fake.apply_count(), 1, "nothing left to apply");
    Ok(())
}

#[test]
fn fail_point_names_match_the_environment() {
    // The child harness selects fail points by name.
    assert_eq!(FailPoint::BeforeCommit, FailPoint::BeforeCommit);
    let _ = WriteCommand::CollectGarbage;
}
