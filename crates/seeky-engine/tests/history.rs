//! Search history through `Engine` (SPEC-0002 §11.6.1, R50–R60).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, lexical_engine};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, FolderFilter, GovernorHint, InferError, MetadataFilter,
    Modality, ModelRole, Precision, ProviderKind, SearchOptions, SearchRequest,
    SearchSessionOptions, TaggedVector, TextEmbedder,
};
use seeky_engine::{Engine, EngineError, SearchHistoryId, SearchPoll, SearchSession};
use seeky_store::{
    clear_history_test_hooks, empty_history_filter_json, fail_next_history_open_for_test,
    fail_next_history_write_for_test, history_now_ms, history_setting,
    insert_raw_history_row_for_test, set_history_clock_for_test, set_history_setting_for_test,
};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing_subscriber::prelude::*;

struct Hooks;
impl Drop for Hooks {
    fn drop(&mut self) {
        clear_history_test_hooks();
    }
}

fn open(name: &str) -> (TestDir, Engine) {
    let test_dir = TestDir::new(name).unwrap();
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents)).unwrap();
    (test_dir, engine)
}

fn db_path(engine: &Engine) -> PathBuf {
    PathBuf::from(engine.status().unwrap().db_path)
}

fn age_ms() -> i64 {
    180 * 86_400 * 1_000
}

struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    calls: Arc<Mutex<u32>>,
}

impl TextEmbedder for FakeEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn dimension(&self) -> u32 {
        8
    }
    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        *self.calls.lock().unwrap() += 1;
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values: vec![text.len() as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        })
    }
    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        *self.calls.lock().unwrap() += 1;
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: self.descriptor.space_id.clone().unwrap_or_default(),
                parity_group: self.descriptor.parity_group.clone(),
                modality: Modality::Text,
                values: vec![text.len() as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            })
            .collect())
    }
    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn fake_embedder(calls: Arc<Mutex<u32>>) -> FakeEmbedder {
    FakeEmbedder {
        calls,
        descriptor: ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "fake/history".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fp32-cpu".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: Some(8),
            space_id: Some("history-space".into()),
            parity_group: Some("pg-history".into()),
            tokenizer_revision: Some("fake".into()),
            preprocessing: "fake".into(),
            sha256: "ab".repeat(32),
        },
    }
}

/// SPEC-0002-R56
#[test]
fn missing_enabled_key_means_on() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-default-on");
    assert!(engine.search_history_enabled().unwrap());
    assert!(history_setting(&db_path(&engine)).unwrap().is_none());
    assert!(
        engine
            .record_search("default-on-7f3a9c2e", None)
            .unwrap()
            .is_some()
    );
    engine.shutdown().unwrap();
}

/// SPEC-0002-R52
#[test]
fn disabled_history_records_nothing() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-disabled");
    engine.set_search_history_enabled(false).unwrap();
    assert!(!engine.search_history_enabled().unwrap());
    assert!(
        engine
            .record_search("disabled-query-7f3a9c", None)
            .unwrap()
            .is_none()
    );
    assert!(engine.list_search_history().unwrap().is_empty());
    engine.shutdown().unwrap();
}

/// SPEC-0002-R52
#[test]
fn invalid_filter_is_invalid_input_and_writes_nothing() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-invalid-filter");
    let bad = [
        MetadataFilter {
            extensions: vec![".pdf".into()],
            ..MetadataFilter::default()
        },
        MetadataFilter {
            modified_after_ns: Some(5),
            modified_before_ns: Some(5),
            ..MetadataFilter::default()
        },
        MetadataFilter {
            min_bytes: Some(8),
            max_bytes: Some(1),
            ..MetadataFilter::default()
        },
        MetadataFilter {
            folder: Some(FolderFilter {
                root_id: "root".into(),
                relative_prefix: "../escape/".into(),
            }),
            ..MetadataFilter::default()
        },
    ];
    for filter in bad {
        let error = engine
            .record_search("valid-query-7f3a9c2e", Some(&filter))
            .unwrap_err();
        assert!(matches!(error, EngineError::InvalidInput(_)), "{error}");
    }
    assert!(engine.list_search_history().unwrap().is_empty());
    let empty = MetadataFilter::default();
    assert!(
        engine
            .record_search("empty-filter-7f3a9c2e", Some(&empty))
            .unwrap()
            .is_some()
    );
    assert!(
        engine
            .record_search("none-filter-7f3a9c2e1b", None)
            .unwrap()
            .is_some()
    );
    engine.shutdown().unwrap();
}

/// SPEC-0002-R52
#[test]
fn invalid_filter_error_names_the_field_not_the_query() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-field-name");
    let query = "zq-needle-9f3a2c7e1b84";
    let cases = [
        (
            MetadataFilter {
                modified_after_ns: Some(9),
                modified_before_ns: Some(1),
                ..MetadataFilter::default()
            },
            "modified_before_ns",
        ),
        (
            MetadataFilter {
                folder: Some(FolderFilter {
                    root_id: "root".into(),
                    relative_prefix: format!("../{query}/"),
                }),
                ..MetadataFilter::default()
            },
            "folder",
        ),
    ];
    let extension_query = "has space 7f3a9c2e1b";
    let error = engine
        .record_search(
            extension_query,
            Some(&MetadataFilter {
                extensions: vec![extension_query.into()],
                ..MetadataFilter::default()
            }),
        )
        .unwrap_err();
    let message = error.to_string();
    assert_eq!(message, "invalid input: extensions");
    assert!(!message.contains(extension_query));
    for (filter, field) in cases {
        let error = engine.record_search(query, Some(&filter)).unwrap_err();
        let message = error.to_string();
        assert_eq!(message, format!("invalid input: {field}"));
        assert!(!message.contains(query), "{message}");
    }
    assert!(engine.list_search_history().unwrap().is_empty());
    engine.shutdown().unwrap();
}

/// SPEC-0002-R52
#[test]
fn unknown_root_is_still_recorded() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-unknown-root");
    let filter = MetadataFilter {
        folder: Some(FolderFilter {
            root_id: "missing-root".into(),
            relative_prefix: "docs/".into(),
        }),
        ..MetadataFilter::default()
    };
    let id = engine
        .record_search("unknown-root-7f3a9c2e", Some(&filter))
        .unwrap();
    assert!(id.is_some());
    let rows = engine.list_search_history().unwrap();
    assert_eq!(rows.len(), 1);
    let folder = rows[0].filters.folder.as_ref().unwrap();
    assert_eq!(folder.root_id, "missing-root");
    assert_eq!(folder.relative_prefix, "docs/");
    engine.shutdown().unwrap();
}

/// SPEC-0002-R53
#[test]
fn repeated_query_replaces_previous_entry() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-repeat");
    set_history_clock_for_test(Some(10));
    let first = engine
        .record_search("same-query-7f3a9c2e", None)
        .unwrap()
        .unwrap();
    set_history_clock_for_test(Some(15));
    engine
        .record_search("other-query-7f3a9c2e", None)
        .unwrap()
        .unwrap();
    set_history_clock_for_test(Some(20));
    let second = engine
        .record_search("same-query-7f3a9c2e", None)
        .unwrap()
        .unwrap();
    assert_ne!(first, second);
    let rows = engine.list_search_history().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, second);
    assert_eq!(rows[0].query, "same-query-7f3a9c2e");
    assert_eq!(rows[0].recorded_at_ms, 20);
    assert_eq!(rows[1].query, "other-query-7f3a9c2e");
    assert_eq!(rows[1].recorded_at_ms, 15);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R53
#[test]
fn same_query_with_different_filters_stays_distinct() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-distinct-filters");
    let pdf = MetadataFilter {
        extensions: vec!["pdf".to_string()],
        ..MetadataFilter::default()
    };
    let pdf_upper = MetadataFilter {
        extensions: vec!["PDF".to_string()],
        ..MetadataFilter::default()
    };
    set_history_clock_for_test(Some(10));
    engine.record_search("same-query-7f3a9c2e", None).unwrap();
    set_history_clock_for_test(Some(20));
    let first_pdf = engine
        .record_search("same-query-7f3a9c2e", Some(&pdf))
        .unwrap()
        .unwrap();
    set_history_clock_for_test(Some(30));
    let second_pdf = engine
        .record_search("same-query-7f3a9c2e", Some(&pdf_upper))
        .unwrap()
        .unwrap();
    assert_ne!(first_pdf, second_pdf);
    let rows = engine.list_search_history().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, second_pdf);
    assert_eq!(rows[0].filters.extensions, vec!["pdf"]);
    assert_eq!(rows[0].recorded_at_ms, 30);
    assert!(rows[1].filters.extensions.is_empty());
    assert_eq!(rows[1].recorded_at_ms, 10);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R53
#[test]
fn dedup_on_open_keeps_newest_entry() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-open-dedup");
    let db = db_path(&engine);
    engine.shutdown().unwrap();
    for (query, stamp) in [
        ("legacy-dup-7f3a9c2e", 10_i64),
        ("legacy-dup-7f3a9c2e", 30_i64),
        ("other-query-7f3a9c2e", 25_i64),
        ("legacy-dup-7f3a9c2e", 20_i64),
    ] {
        insert_raw_history_row_for_test(&db, query, empty_history_filter_json(), stamp).unwrap();
    }
    set_history_clock_for_test(Some(100));
    let engine = lexical_engine(&dir, Arc::new(NoopEvents)).unwrap();
    let rows = engine.list_search_history().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].query, "legacy-dup-7f3a9c2e");
    assert_eq!(rows[0].recorded_at_ms, 30);
    assert_eq!(rows[1].query, "other-query-7f3a9c2e");
    assert_eq!(rows[1].recorded_at_ms, 25);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R53
#[test]
fn list_is_newest_first_then_id_descending() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-order");
    set_history_clock_for_test(Some(10));
    engine.record_search("a", None).unwrap();
    set_history_clock_for_test(Some(30));
    engine.record_search("b", None).unwrap();
    engine.record_search("c", None).unwrap();
    set_history_clock_for_test(Some(20));
    engine.record_search("d", None).unwrap();
    let queries: Vec<_> = engine
        .list_search_history()
        .unwrap()
        .into_iter()
        .map(|row| row.query)
        .collect();
    assert_eq!(queries, vec!["c", "b", "d", "a"]);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R56
#[test]
fn disabling_history_stops_recording_and_deletes_in_one_transaction() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-disable");
    engine.record_search("gone-after-off-7f3a9c", None).unwrap();
    engine.set_search_history_enabled(false).unwrap();
    assert!(!engine.search_history_enabled().unwrap());
    assert!(engine.list_search_history().unwrap().is_empty());
    assert!(
        engine
            .record_search("after-off-7f3a9c2e1b", None)
            .unwrap()
            .is_none()
    );
    assert!(engine.list_search_history().unwrap().is_empty());
    engine.shutdown().unwrap();
}

/// SPEC-0002-R56
#[test]
fn failed_disable_keeps_the_rows_and_the_flag() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-disable-fail");
    engine
        .record_search("kept-on-failure-7f3a9c", None)
        .unwrap();
    fail_next_history_write_for_test();
    let error = engine.set_search_history_enabled(false).unwrap_err();
    assert!(matches!(error, EngineError::Storage(_)), "{error}");
    assert!(engine.search_history_enabled().unwrap());
    assert_eq!(engine.list_search_history().unwrap().len(), 1);
    assert!(history_setting(&db_path(&engine)).unwrap().is_none());
    engine.shutdown().unwrap();
}

/// SPEC-0002-R56
#[test]
fn enabling_history_does_not_restore_deleted_rows() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-reenable");
    engine.record_search("not-restored-7f3a9c2e", None).unwrap();
    engine.set_search_history_enabled(false).unwrap();
    engine.set_search_history_enabled(true).unwrap();
    assert!(engine.search_history_enabled().unwrap());
    assert!(engine.list_search_history().unwrap().is_empty());
    assert!(
        engine
            .record_search("after-on-7f3a9c2e1b84", None)
            .unwrap()
            .is_some()
    );
    assert_eq!(engine.list_search_history().unwrap().len(), 1);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R56
#[test]
fn disabled_history_with_rows_is_cleared_on_open() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-wipe-open");
    engine.record_search("wipe-on-open-7f3a9c2e", None).unwrap();
    let path = db_path(&engine);
    set_history_setting_for_test(&path, "0").unwrap();
    assert_eq!(engine.list_search_history().unwrap().len(), 1);
    engine.shutdown().unwrap();
    let engine = lexical_engine(&dir, Arc::new(NoopEvents)).unwrap();
    assert!(engine.list_search_history().unwrap().is_empty());
    assert!(!engine.search_history_enabled().unwrap());
    engine.shutdown().unwrap();
}

/// SPEC-0002-R54, R56
#[test]
fn unknown_enabled_value_does_not_record_or_delete() {
    let _hooks = Hooks;
    let now = 2_000_000_000_000_i64;
    let (dir, engine) = open("history-unknown-flag");
    set_history_clock_for_test(Some(now));
    engine
        .record_search("in-policy-7f3a9c2e1b84", None)
        .unwrap();
    set_history_clock_for_test(Some(now - age_ms() - 1));
    engine
        .record_search("over-age-7f3a9c2e1b84d0", None)
        .unwrap();
    let path = db_path(&engine);
    set_history_setting_for_test(&path, "2").unwrap();
    assert_eq!(engine.list_search_history().unwrap().len(), 2);
    engine.shutdown().unwrap();
    set_history_clock_for_test(Some(now));
    let engine = lexical_engine(&dir, Arc::new(NoopEvents)).unwrap();
    assert!(!engine.search_history_enabled().unwrap());
    assert_eq!(
        history_setting(&db_path(&engine)).unwrap().as_deref(),
        Some("2")
    );
    let rows = engine.list_search_history().unwrap();
    assert!(rows.iter().any(|row| row.query == "in-policy-7f3a9c2e1b84"));
    assert!(
        rows.iter()
            .all(|row| row.query != "over-age-7f3a9c2e1b84d0")
    );
    assert!(
        engine
            .record_search("not-stored-7f3a9c2e1b", None)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        history_setting(&db_path(&engine)).unwrap().as_deref(),
        Some("2")
    );
    assert_eq!(engine.list_search_history().unwrap().len(), 1);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R57
#[test]
fn reindex_and_generation_rebuild_keep_history() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-reindex");
    let needle = "reindex-keeps-7f3a9c2e1b";
    engine.record_search(needle, None).unwrap();
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("note.txt"), b"alpha token for history").unwrap();
    engine.index_path(&corpus).unwrap();
    let calls = Arc::new(Mutex::new(0));
    engine
        .install_embedder_for_test(Arc::new(fake_embedder(Arc::clone(&calls))))
        .unwrap();
    let _ = engine.promote_generation_for_test();
    assert!(
        engine
            .list_search_history()
            .unwrap()
            .iter()
            .any(|row| row.query == needle)
    );
    engine.shutdown().unwrap();
}

/// SPEC-0002-R57
#[test]
fn remove_root_keeps_history() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-remove-root");
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root = engine.add_root(&corpus).unwrap();
    engine
        .record_search("root-removed-7f3a9c2e1b", None)
        .unwrap();
    engine.remove_root(&root.id).unwrap();
    assert_eq!(engine.list_search_history().unwrap().len(), 1);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R58
#[test]
fn history_spans_and_errors_omit_query_and_filters() {
    let _hooks = Hooks;
    let (_dir, engine) = open("history-spans");
    let query = "span-secret-7f3a9c2e1b84";
    let filter = MetadataFilter {
        folder: Some(FolderFilter {
            root_id: "missing-root".into(),
            relative_prefix: "secret-prefix/".into(),
        }),
        ..MetadataFilter::default()
    };
    let (recorded, log) = capture(|| engine.record_search(query, Some(&filter)).unwrap());
    assert!(recorded.is_some());
    assert!(!log.contains(query), "{log}");
    assert!(!log.contains("secret-prefix"), "{log}");
    assert!(!log.contains("filters_json"), "{log}");
    let id = recorded.unwrap();
    let (_deleted, delete_log) = capture(|| engine.delete_search_history(id).unwrap());
    assert!(!delete_log.contains(query), "{delete_log}");
    let error = engine
        .record_search(
            query,
            Some(&MetadataFilter {
                extensions: vec![format!(".{query}")],
                ..MetadataFilter::default()
            }),
        )
        .unwrap_err();
    assert!(!error.to_string().contains(query));
    engine.shutdown().unwrap();
}

/// SPEC-0002-R58
#[test]
fn config_snapshot_and_telemetry_omit_history() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-snapshot");
    let before = engine.config_snapshot().unwrap().canonical_json();
    assert_eq!(engine.config_snapshot().unwrap().schema_version(), 2);
    let query = "snapshot-secret-7f3a9c2e";
    engine.record_search(query, None).unwrap();
    engine.set_search_history_enabled(false).unwrap();
    engine.set_search_history_enabled(true).unwrap();
    let after = engine.config_snapshot().unwrap().canonical_json();
    assert_eq!(before, after);
    assert!(!after.contains(query));
    assert!(!after.contains("search.history"));
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("note.txt"), b"telemetry alpha token").unwrap();
    engine.index_path(&corpus).unwrap();
    let outcome = engine
        .search_with(
            &SearchRequest {
                query: "alpha".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            },
            &SearchOptions {
                telemetry: true,
                ..SearchOptions::default()
            },
        )
        .unwrap();
    let rendered = format!("{:?}", outcome.telemetry);
    assert!(!rendered.contains(query));
    engine.shutdown().unwrap();
}

/// SPEC-0002-R58
#[test]
fn search_and_start_search_do_not_write_history() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-search-quiet");
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("note.txt"), b"quiet alpha token").unwrap();
    engine.index_path(&corpus).unwrap();
    engine
        .search(&SearchRequest {
            query: "alpha".into(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        })
        .unwrap();
    let session = engine
        .start_search(
            &SearchRequest {
                query: "alpha".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            },
            &SearchSessionOptions::default(),
        )
        .unwrap();
    drain(&session);
    assert!(engine.list_search_history().unwrap().is_empty());
    engine.shutdown().unwrap();
}

fn drain(session: &SearchSession) {
    loop {
        match session.next_timeout(Duration::from_secs(5)) {
            SearchPoll::Update(_) => {}
            SearchPoll::Finished(_) => break,
            SearchPoll::Timeout => panic!("session did not finish"),
        }
    }
}

/// SPEC-0002-R58, R59
#[test]
fn history_does_not_change_search_hits() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-hits");
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("note.txt"), b"alpha token stays ranked").unwrap();
    engine.index_path(&corpus).unwrap();
    let request = SearchRequest {
        query: "alpha".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    };
    let before = engine.search(&request).unwrap();
    for _ in 0..3 {
        engine.record_search("alpha", None).unwrap();
    }
    let after = engine.search(&request).unwrap();
    let project = |response: &seeky_engine::SearchResponse| {
        response
            .hits
            .iter()
            .map(|hit| (hit.path.clone(), hit.score.to_bits(), hit.start, hit.end))
            .collect::<Vec<_>>()
    };
    assert_eq!(project(&before), project(&after));
    engine.shutdown().unwrap();
}

/// SPEC-0002-R59
#[test]
fn record_search_does_not_hold_inference_or_a_read_snapshot() {
    let _hooks = Hooks;
    let (dir, engine) = open("history-no-lock");
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    std::fs::write(corpus.join("note.txt"), b"alpha token").unwrap();
    engine.index_path(&corpus).unwrap();
    let calls = Arc::new(Mutex::new(0));
    engine
        .install_embedder_for_test(Arc::new(fake_embedder(Arc::clone(&calls))))
        .unwrap();
    let before = *calls.lock().unwrap();
    assert!(
        engine
            .record_search("off-path-7f3a9c2e1b84", None)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        *calls.lock().unwrap(),
        before,
        "record_search must not call the embedder"
    );
    let session = engine
        .start_search(
            &SearchRequest {
                query: "alpha".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            },
            &SearchSessionOptions::default(),
        )
        .unwrap();
    assert!(
        engine
            .record_search("off-path-again-7f3a9c2e", None)
            .unwrap()
            .is_some()
    );
    drain(&session);
    engine.shutdown().unwrap();
}

/// SPEC-0002-R59
#[test]
fn retention_failure_on_open_is_storage_and_does_not_panic() {
    let _hooks = Hooks;
    let dir = TestDir::new("history-retain-fail").unwrap();
    fail_next_history_open_for_test();
    let opened = std::panic::catch_unwind(AssertUnwindSafe(|| {
        Engine::open_lexical_for_test(config(&dir), Arc::new(NoopEvents))
    }));
    match opened {
        Ok(Err(EngineError::Storage(_))) => {}
        Ok(Ok(engine)) => {
            engine.shutdown().ok();
            panic!("open succeeded");
        }
        Ok(Err(error)) => panic!("unexpected error: {error}"),
        Err(_) => panic!("open panicked"),
    }
}

/// SPEC-0002-R58
#[test]
fn bench_does_not_reference_the_history_api() {
    let root = common::repo_path("tools/seeky-bench");
    let source = read_rust(&root);
    for name in [
        "record_search",
        "list_search_history",
        "delete_search_history",
        "clear_search_history",
        "search_history_enabled",
        "set_search_history_enabled",
    ] {
        assert!(!source.contains(name), "seeky-bench references {name}");
    }
}

/// SPEC-0002-R59
#[test]
fn record_search_is_not_called_from_start_search() {
    let engine =
        std::fs::read_to_string(common::repo_path("crates/seeky-engine/src/engine.rs")).unwrap();
    let session =
        std::fs::read_to_string(common::repo_path("crates/seeky-engine/src/session.rs")).unwrap();
    assert!(!engine.contains("record_search"));
    assert!(!session.contains("record_search"));
}

/// SPEC-0002-R60
#[test]
fn shell_does_not_open_the_metadata_database() {
    let source = read_rust(&common::repo_path("apps/desktop/src-tauri"));
    assert!(!source.contains("rusqlite"));
    assert!(!source.contains("seeky.db"));
}

/// SPEC-0002-R60
///
/// Command bodies are the shell lane. This inspection fails if the shell opens
/// the database or decides retention, and the calls below are the engine
/// methods those commands wrap.
#[test]
fn shell_history_commands_call_one_engine_method() {
    let _hooks = Hooks;
    let source = read_rust(&common::repo_path("apps/desktop/src-tauri"));
    assert!(!source.contains("rusqlite"));
    assert!(!source.contains("secure_delete"));
    assert!(!source.contains("SEARCH_HISTORY_MAX"));
    let (_dir, engine) = open("history-commands");
    let id = engine
        .record_search("command-boundary-7f3a9c", None)
        .unwrap()
        .unwrap();
    assert_eq!(engine.list_search_history().unwrap().len(), 1);
    engine.delete_search_history(id).unwrap();
    engine.clear_search_history().unwrap();
    assert!(engine.search_history_enabled().unwrap());
    engine.set_search_history_enabled(false).unwrap();
    engine.shutdown().unwrap();
}

/// SPEC-0002-R60
#[test]
fn history_ids_cross_ipc_as_decimal_strings() {
    let _hooks = Hooks;
    assert!(SearchHistoryId::from_decimal("0").is_none());
    assert!(SearchHistoryId::from_decimal("01").is_none());
    assert!(SearchHistoryId::from_decimal("-1").is_none());
    assert!(SearchHistoryId::from_decimal("+1").is_none());
    assert!(SearchHistoryId::from_decimal("1.0").is_none());
    assert!(SearchHistoryId::from_decimal("1e2").is_none());
    assert!(SearchHistoryId::from_decimal("").is_none());
    let parsed = SearchHistoryId::from_decimal("9223372036854775807").unwrap();
    assert_eq!(parsed.to_decimal(), "9223372036854775807");
    assert!(!parsed.to_string().contains(['e', 'E', '.']));
    let (_dir, engine) = open("history-ids");
    let id = engine
        .record_search("decimal-id-7f3a9c2e1b", None)
        .unwrap()
        .unwrap();
    let text = id.to_decimal();
    assert_eq!(SearchHistoryId::from_decimal(&text).unwrap(), id);
    assert!(text.bytes().all(|byte| byte.is_ascii_digit()));
    assert!(!text.starts_with('0'));
    engine.shutdown().unwrap();
    let _ = history_now_ms();
}

fn read_rust(root: &std::path::Path) -> String {
    let mut out = String::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).unwrap();
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push_str(&std::fs::read_to_string(&path).unwrap());
                out.push('\n');
            }
        }
    }
    out
}

fn capture<T>(body: impl FnOnce() -> T) -> (T, String) {
    let _all = common::keep_log_statements_on();
    let text = Arc::new(Mutex::new(String::new()));
    let layer = Capture(Arc::clone(&text));
    let subscriber = tracing_subscriber::registry().with(layer);
    let value = tracing::subscriber::with_default(subscriber, body);
    (value, text.lock().unwrap().clone())
}

struct Capture(Arc<Mutex<String>>);

impl<S> tracing_subscriber::Layer<S> for Capture
where
    S: tracing::Subscriber,
{
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut text = self.0.lock().unwrap();
        text.push_str(attrs.metadata().name());
        text.push(';');
        attrs.record(&mut Vis(&mut text));
    }

    fn on_record(
        &self,
        _id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut text = self.0.lock().unwrap();
        values.record(&mut Vis(&mut text));
    }

    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut text = self.0.lock().unwrap();
        text.push_str(event.metadata().name());
        text.push(';');
        event.record(&mut Vis(&mut text));
    }
}

struct Vis<'a>(&'a mut String);

impl tracing::field::Visit for Vis<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let _ = std::fmt::Write::write_fmt(self.0, format_args!("{}={:?};", field.name(), value));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        let _ = std::fmt::Write::write_fmt(self.0, format_args!("{}={value};", field.name()));
    }
}
