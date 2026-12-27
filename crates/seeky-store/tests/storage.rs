//! Storage layout, errors, disk, corruption, and privacy tests
//! (SPEC-0006-R1, R12-R15, R18).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::{
    GenerationId, GenerationState, IndexKind, PassageId, StorageEvent, StoreComponent,
};
use seeky_store::{FailPoint, StorageReport, Store, StoreError, TestHooks, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(read_dir) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path.clone());
                entries.push((path, Vec::new()));
            } else {
                entries.push((path.clone(), std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    entries.sort();
    entries
}

#[test]
fn store_writes_only_under_data_dir() -> TestResult {
    // SPEC-0006-R1
    let test_dir = TestDir::new()?;
    let outside = test_dir.join("outside");
    std::fs::create_dir_all(&outside)?;
    std::fs::write(outside.join("keep.txt"), b"do not touch")?;
    std::fs::write(test_dir.join("sibling.txt"), b"do not touch either")?;
    let before_outside = tree(&outside);
    let before_sibling = std::fs::read(test_dir.join("sibling.txt"))?;

    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    write_file(&store, &root_id, &corpus.join("a.txt"), "a", "alpha beta")?;
    drop(store);

    assert_eq!(tree(&outside), before_outside);
    assert_eq!(std::fs::read(test_dir.join("sibling.txt"))?, before_sibling);
    assert!(test_dir.data_dir().join("seeky.db").exists());
    assert!(test_dir.data_dir().join("index").is_dir());
    assert!(test_dir.data_dir().join("index/components").is_dir());
    assert!(!test_dir.data_dir().join("quarantine").exists());
    Ok(())
}

#[test]
fn db_records_relative_locations_only() -> TestResult {
    // SPEC-0006-R1, section 4.1: no absolute store location, no user path.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    drop(store);
    let connection = raw(&test_dir);
    let locations: Vec<String> = {
        let mut statement = connection
            .prepare("SELECT location FROM index_instances")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert!(!locations.is_empty());
    for location in &locations {
        assert!(
            location == "sqlite"
                || (location.starts_with("components/") && !location.contains("..")),
            "unexpected location: {location}"
        );
    }
    // The generation manifest holds no absolute path either.
    let manifest = std::fs::read_to_string(
        test_dir
            .data_dir()
            .join("index")
            .join("gen-1")
            .join("GENERATION.json"),
    )?;
    assert!(!manifest.contains("components/C:"), "{manifest}");
    let data_dir = test_dir.data_dir().to_string_lossy().to_string();
    assert!(!manifest.contains(&data_dir), "{manifest}");
    Ok(())
}

#[test]
fn gc_refuses_paths_outside_index_dir() -> TestResult {
    // SPEC-0006-R1, R37
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    drop(store);
    let data_dir = test_dir.data_dir();
    let escape = data_dir.join("escape");
    std::fs::create_dir_all(&escape)?;
    std::fs::write(escape.join("keep.txt"), b"outside index")?;
    {
        let connection = raw(&test_dir);
        connection
            .execute(
                "INSERT INTO generations(
                   id, channel_id, state, recipe, recipe_key, space_key, chunking_id, retained, created_at
                 ) VALUES (9, 'text', 'retired', '{}', 'rk', NULL, 1, 0, 0)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO index_instances(
                   id, kind, backend, backend_version, build_key, location, state
                 ) VALUES (99, 'vector', 'fake', 1, 'bk', '../escape', 'ready')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO generation_components(generation_id, instance_id) VALUES (9, 99)",
                [],
            )
            .unwrap();
    }
    let store = open(&test_dir)?;
    let error = store
        .writer()
        .submit(WriteCommand::CollectGarbage)?
        .wait()
        .expect_err("GC must refuse a path outside index/");
    assert!(
        matches!(
            error,
            StoreError::Corrupt {
                component: StoreComponent::Index
            }
        ),
        "unexpected error: {error:?}"
    );
    assert!(escape.join("keep.txt").exists());
    Ok(())
}

#[test]
fn storage_report_sums_components() -> TestResult {
    // SPEC-0006-R14
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    let report: StorageReport = store.storage_report()?;
    let total = report.total_bytes();
    // The cache lives inside `seeky.db`, so its bytes are a breakdown of
    // `database_bytes` and never added to the total again.
    let parts = report.database_bytes
        + report.wal_bytes
        + report
            .index_instances
            .iter()
            .map(|instance| instance.bytes)
            .sum::<u64>();
    assert_eq!(total, parts);
    assert!(report.database_bytes > 0);
    assert!(report.cache_bytes > 0, "the passage embedding is cached");
    assert!(
        report
            .index_instances
            .iter()
            .any(|instance| instance.kind == IndexKind::Vector)
    );
    let text = report
        .generations
        .iter()
        .find(|status| status.channel.0 == "text")
        .expect("text channel");
    assert!(text.active.is_some());
    assert!(
        text.components
            .iter()
            .any(|component| component.kind == IndexKind::Vector && component.units == 1)
    );
    Ok(())
}

#[test]
fn malformed_rows_yield_typed_errors() -> TestResult {
    // SPEC-0006-R12: no panic, a typed component.
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    write_file(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta",
    )?;
    let passage = {
        let connection = raw(&test_dir);
        connection
            .execute("UPDATE files SET size = 'SENTINEL-NOT-A-NUMBER'", [])
            .unwrap();
        connection
            .execute("UPDATE passages SET ordinal = 'SENTINEL-ORDINAL'", [])
            .unwrap();
        1_i64
    };
    let snapshot = store.read()?;
    let document = snapshot.document("doc-a");
    assert!(
        document.is_err() || document.as_ref().is_ok_and(Option::is_none),
        "a malformed row must be a typed error: {document:?}"
    );
    let hydrated = snapshot.hydrate_passages(&[PassageId(passage)]);
    assert!(matches!(hydrated, Err(StoreError::Corrupt { .. })));
    Ok(())
}

#[test]
fn corrupt_index_bytes_never_panic() -> TestResult {
    // SPEC-0006-R12: deterministic loop over corrupt vector encodings (no
    // proptest dependency; documented in the PR).
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    write_file_with_vector(
        &store,
        &root_id,
        &corpus.join("a.txt"),
        "alpha",
        "alpha beta",
        vec![1.0, 0.0, 0.0, 0.0],
    )?;
    let patterns: Vec<Vec<u8>> = vec![
        Vec::new(),
        vec![0u8; 3],
        vec![0u8; 17],
        vec![0xffu8; 16],
        [
            f32::NAN.to_le_bytes(),
            0.0f32.to_le_bytes(),
            0.0f32.to_le_bytes(),
            0.0f32.to_le_bytes(),
        ]
        .concat(),
        [
            f32::INFINITY.to_le_bytes(),
            0.0f32.to_le_bytes(),
            0.0f32.to_le_bytes(),
            0.0f32.to_le_bytes(),
        ]
        .concat(),
    ];
    for pattern in patterns {
        {
            let connection = raw(&test_dir);
            let bytes: Vec<u8> = pattern.clone();
            connection
                .execute("UPDATE embedding_cache SET vector = ?1", [bytes])
                .unwrap();
        }
        let snapshot = store.read()?;
        let result = vector_hits(&snapshot, &[0.0_f32; 4], 10);
        assert!(result.is_err(), "corrupt bytes must be typed: {pattern:?}");
    }
    Ok(())
}

#[test]
fn store_errors_contain_no_sentinels() -> TestResult {
    // SPEC-0006-R13
    const SENTINEL: &str = "SENTINEL-7f3a-contract-text";
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    store.ensure_text_generation(semantic_recipe(4))?;
    let corpus = test_dir.join("corpus").join(SENTINEL);
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    let path = corpus.join(format!("{SENTINEL}.txt"));
    write_file(&store, &root_id, &path, SENTINEL, SENTINEL)?;
    let mismatch = store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation: GenerationId(2),
            entries: vec![vector(1, vec![1.0, 2.0])],
            jobs_done: Vec::new(),
        })?
        .wait()
        .expect_err("dimension mismatch");
    let errors = vec![
        mismatch,
        StoreError::NotFound(seeky_core::EntityKind::File),
        StoreError::Corrupt {
            component: StoreComponent::Index,
        },
        StoreError::DiskFull,
    ];
    for error in errors {
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains(SENTINEL), "leaked sentinel: {rendered}");
        assert!(!rendered.contains(&test_dir.path().to_string_lossy().to_string()));
    }
    Ok(())
}

#[test]
fn store_spans_contain_no_sentinels() -> TestResult {
    // SPEC-0006-R13: a capturing subscriber sees only IDs, kinds, counts.
    const SENTINEL: &str = "SENTINEL-91be-query-and-content";
    use std::io::Write;
    use std::sync::Mutex;
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Buffer {
        type Writer = Buffer;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    let buffer = Buffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(buffer.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::FULL)
        .with_ansi(false)
        .finish();
    let _ = tracing::subscriber::set_global_default(subscriber);

    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus").join(SENTINEL);
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    let path = corpus.join(format!("{SENTINEL}.txt"));
    write_file(&store, &root_id, &path, SENTINEL, SENTINEL)?;
    let snapshot = store.read()?;
    let ids: Vec<PassageId> = lexical_ids(&snapshot, &format!("\"{SENTINEL}\"*"), 10)?
        .into_iter()
        .map(PassageId)
        .collect();
    let hydrated = snapshot.hydrate_passages(&ids)?;
    assert_eq!(hydrated.units.len(), 1);
    let _ = store.storage_report()?;
    drop(snapshot);
    drop(store);

    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(
        captured.contains("store."),
        "expected store spans in the capture: {captured}"
    );
    assert!(
        !captured.contains(SENTINEL),
        "span leaked content: {captured}"
    );
    assert!(!captured.contains(&test_dir.path().to_string_lossy().to_string()));
    Ok(())
}

#[test]
fn disk_full_rolls_back_and_pauses_writer() -> TestResult {
    // SPEC-0006-R15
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
    let hooks = TestHooks {
        fail_point: Some(FailPoint::SqliteFull),
        ..TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    let events = store.subscribe();
    let root_id = store.read()?.list_roots()?[0].id.clone();
    let error = write_file(
        &store,
        &root_id,
        &corpus.join("b.txt"),
        "beta",
        "beta gamma",
    )
    .expect_err("the injected commit must fail");
    assert!(matches!(error, StoreError::DiskFull));
    let event = events
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("a DiskFull event");
    assert_eq!(event, StorageEvent::DiskFull);
    // The rolled-back file is absent.
    assert_eq!(store.read()?.counts()?.documents, 1);
    // Further writes are rejected until the resume.
    let paused = write_file(
        &store,
        &root_id,
        &corpus.join("c.txt"),
        "gamma",
        "gamma delta",
    )
    .expect_err("writes are paused");
    assert!(matches!(paused, StoreError::WritesPaused));
    store.resume_writes()?;
    write_file(
        &store,
        &root_id,
        &corpus.join("b.txt"),
        "beta",
        "beta gamma",
    )?;
    assert_eq!(store.read()?.counts()?.documents, 2);
    Ok(())
}

// SPEC-0006-R15: a commit that began before the writes were resumed says nothing
// about the disk as it is now.
#[test]
fn a_refusal_from_before_the_resume_pauses_nothing() -> TestResult {
    let test_dir = TestDir::new()?;
    let resumed: Arc<std::sync::OnceLock<Store>> = Arc::default();
    let resumes = Arc::clone(&resumed);
    let hooks = TestHooks {
        before_commit_sql: Some(Arc::new(move || {
            let store = resumes.get()?;
            store.resume_writes().ok()?;
            Some(
                "PRAGMA max_page_count = 1;
                 CREATE TABLE no_room AS SELECT zeroblob(10000000) AS bytes;"
                    .to_owned(),
            )
        })),
        ..TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    let events = store.subscribe();
    assert!(resumed.set(store.clone()).is_ok());
    let save = WriteCommand::Settings(vec![("theme".to_owned(), "dark".to_owned())]);
    let refused = store.writer().submit(save)?.wait();
    assert!(matches!(refused, Err(StoreError::DiskFull)), "{refused:?}");
    assert!(!store.writes_paused());
    assert_eq!(events.try_iter().count(), 0);
    // The hook holds the store as well.
    store.shutdown()?;
    Ok(())
}

// SPEC-0006 R35, R38: the indexing takes a complete build into use on a thread of its
// own. It can be first, and the model is installed all the same.
#[test]
fn a_build_that_another_thread_ended_serves_the_recipe() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let first: Arc<std::sync::OnceLock<Store>> = Arc::default();
    let other = Arc::clone(&first);
    store.on_commit(move |_| {
        let building = other.get().and_then(|store| {
            let builds = store.read().ok()?.building_generations().ok()?;
            Some((store, *builds.first()?))
        });
        if let Some((store, building)) = building {
            // The answer to the commit comes after this, so nobody asks sooner.
            let _ = store.writer().submit(WriteCommand::Promote(building));
        }
    });
    assert!(first.set(store.clone()).is_ok());
    let recipe = semantic_recipe(4);
    let generation = store.ensure_text_generation(recipe.clone())?;
    assert_eq!(store.ensure_text_generation(recipe)?, generation);
    assert_eq!(store.read()?.building_generations()?, []);
    store.shutdown()?;
    Ok(())
}

#[test]
fn search_works_while_writer_paused() -> TestResult {
    // SPEC-0006-R15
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
    let hooks = TestHooks {
        fail_point: Some(FailPoint::SqliteFull),
        ..TestHooks::default()
    };
    let store = open_with(&test_dir, hooks)?;
    let root_id = store.read()?.list_roots()?[0].id.clone();
    let _ = write_file(
        &store,
        &root_id,
        &corpus.join("b.txt"),
        "beta",
        "beta gamma",
    )
    .expect_err("paused after the full-disk fault");
    let snapshot = store.read()?;
    assert_eq!(snapshot.counts()?.documents, 1);
    assert_eq!(lexical_ids(&snapshot, "\"alpha\"*", 10)?.len(), 1);
    assert!(filename_passage_ids(&snapshot, "alpha", 10)?.len() == 1);
    Ok(())
}

#[test]
fn corrupt_db_is_reported_and_untouched() -> TestResult {
    // SPEC-0006-R18
    let test_dir = TestDir::new()?;
    std::fs::create_dir_all(test_dir.data_dir())?;
    let db_path = test_dir.data_dir().join("seeky.db");
    let garbage: Vec<u8> = (0..4096u32).map(|value| (value % 251) as u8).collect();
    std::fs::write(&db_path, &garbage)?;
    let error = Store::open(config(&test_dir), disk()).expect_err("must refuse");
    assert!(
        matches!(
            error,
            StoreError::Corrupt {
                component: StoreComponent::Database
            } | StoreError::Sqlite(_)
        ),
        "unexpected error: {error:?}"
    );
    assert_eq!(
        std::fs::read(&db_path)?,
        garbage,
        "the file must be untouched"
    );
    Ok(())
}

#[test]
fn quarantine_moves_inside_data_dir_only() -> TestResult {
    // SPEC-0006-R18
    let test_dir = TestDir::new()?;
    std::fs::create_dir_all(test_dir.data_dir())?;
    let db_path = test_dir.data_dir().join("seeky.db");
    std::fs::write(&db_path, vec![7u8; 2048])?;
    std::fs::write(test_dir.join("outside.txt"), b"outside")?;
    let before_outside = std::fs::read(test_dir.join("outside.txt"))?;
    Store::quarantine_and_recreate(&config(&test_dir))?;
    let quarantine = test_dir.data_dir().join("quarantine");
    let moved: Vec<PathBuf> = std::fs::read_dir(&quarantine)?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(moved.len(), 1);
    assert!(
        moved[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("seeky.db")
    );
    assert_eq!(std::fs::read(test_dir.join("outside.txt"))?, before_outside);
    // A fresh, openable store.
    let store = open(&test_dir)?;
    assert_eq!(store.read()?.counts()?.documents, 0);
    Ok(())
}

#[test]
fn generation_state_names_are_typed() {
    // Keeps the public enum in the test surface.
    assert_eq!(GenerationState::Active.as_str(), "active");
    assert_eq!(
        GenerationState::parse("retired"),
        Some(GenerationState::Retired)
    );
    let _ = GenerationId(1);
}
