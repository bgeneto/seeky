//! Startup reconcile end to end: differences, the unchanged skip, identity
//! renames, cancellation/resumption, the crash-interrupted open
//! (SPEC-0007 R27-R30, R37), and what a folder out of reach keeps, for the
//! reconcile and for a manual reindex, which walk a folder in the same way
//! (R27, R41, R73, R74).
//!
//! Hardware-free: lexical engines and synthetic corpora, with a fake embedder
//! for the cache-reuse case. No test sleeps as a synchronization mechanism.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{
    GatedExtraction, NoopEvents, TestDir, config, lexical_engine, wait_until, write_documents,
};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, IndexSummary, InferError, JobErrorKind,
    Modality, ModelRole, Precision, ProviderKind, ReconcileReport, ReconcileState, ReindexScope,
    RelPath, TaggedVector, TextEmbedder,
};
use seeky_engine::indexing::{
    ChangeKind, FileChangeEvent, IndexerError, JobHandle, ReconcileScope,
};
use seeky_engine::{Engine, EngineConfig, SearchRequest, TestWatchEvent};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

const RECONCILE_FIXTURE_TIMEOUT: Duration = Duration::from_secs(60);

fn wait_for_reconcile(engine: &Engine) -> ReconcileReport {
    engine
        .index_control()
        .wait_for_reconcile(RECONCILE_FIXTURE_TIMEOUT)
        .expect("a startup reconcile runs when a root exists")
}

fn wait_for_drain(engine: &Engine) -> bool {
    wait_until(|| {
        let status = engine.index_control().status();
        status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    })
}

fn write(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::write(path, text)?;
    Ok(())
}

fn set_modified(
    path: &Path,
    modified: std::time::SystemTime,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.set_times(std::fs::FileTimes::new().set_modified(modified))?;
    Ok(())
}

// SPEC-0007-R27: reconcile enqueues only the differences and applies them
// through the single writer.
#[test]
fn reconcile_enqueues_only_differences() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-differences")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 3)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    engine.shutdown()?;

    write(
        &corpus.join("document-00.txt"),
        "Document 0 now carries the updatedneedle token and enough text for lexical indexing.",
    )?;
    std::fs::remove_file(corpus.join("document-01.txt"))?;
    write(
        &corpus.join("document-03.txt"),
        "Document 3 is new and carries the freshneedle token for the reconcile test.",
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(report.created, 1, "one new file: {report:?}");
    assert_eq!(report.modified, 1, "one edited file: {report:?}");
    assert_eq!(report.removed, 1, "one deleted file: {report:?}");
    assert_eq!(report.unchanged, 1, "one untouched file: {report:?}");
    assert!(
        report.enqueued >= 2,
        "fast jobs for both differences: {report:?}"
    );
    assert!(!report.cancelled && report.failed.is_none(), "{report:?}");
    assert!(wait_for_drain(&engine), "the lane drains");

    let updated = engine.search(&SearchRequest {
        query: "updatedneedle".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        updated
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("document-00.txt")),
        "the edited file is searchable"
    );
    let fresh = engine.search(&SearchRequest {
        query: "freshneedle".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        fresh
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("document-03.txt")),
        "the new file is searchable"
    );
    let removed = engine.search(&SearchRequest {
        query: "document-01".into(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        removed
            .hits
            .iter()
            .all(|hit| !hit.path.ends_with("document-01.txt")),
        "the deleted file leaves every index"
    );
    assert_eq!(engine.index_control().status().coverage[0].files_total, 3);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R27: a file whose signature is unchanged is not extracted or
// embedded again, and no job is created for it.
#[test]
fn unchanged_file_is_not_extracted_again() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-unchanged")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    engine.shutdown()?;

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let startup = wait_for_reconcile(&engine);
    assert_eq!(startup.unchanged, 2, "{startup:?}");
    assert_eq!(
        startup.enqueued, 0,
        "no job for an unchanged file: {startup:?}"
    );

    // Subscribe after the startup walk, then run a second walk and assert it
    // emits no fast-lane completion that carries passages.
    let events = engine.index_control().subscribe();
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert_eq!(report.unchanged, 2, "{report:?}");
    assert_eq!(report.enqueued, 0, "{report:?}");
    let mut saw_extraction = false;
    while let Ok(event) = events.try_recv() {
        if let seeky_core::IndexerEvent::JobFinished {
            outcome: seeky_core::JobOutcome::Done { passages, .. },
            ..
        } = event
            && passages > 0
        {
            saw_extraction = true;
        }
    }
    assert!(!saw_extraction, "an unchanged file is not extracted again");
    assert_eq!(engine.index_control().status().lanes[0].pending, 0);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R27: the skip uses whole seconds, so sub-second timestamp noise
// does not re-index a file whose size and content did not change.
#[test]
fn size_and_whole_second_mtime_skip_is_stable() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-whole-second")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let path = corpus.join("renewal.txt");
    write(
        &path,
        "The renewal term is twelve months and this sentence is long enough.",
    )?;
    set_modified(
        &path,
        UNIX_EPOCH + Duration::from_nanos(1_700_000_000_100_000_000),
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    engine.shutdown()?;

    set_modified(
        &path,
        UNIX_EPOCH + Duration::from_nanos(1_700_000_000_900_000_000),
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(report.unchanged, 1, "{report:?}");
    assert_eq!(report.modified, 0, "{report:?}");
    assert_eq!(report.enqueued, 0, "{report:?}");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R28/R52: a rename recognized by the OS identity is a path update
// that keeps the row and costs no extraction or embedding. R52 updates
// `doc_id` to follow the new path, so the old public id deliberately stops
// resolving while the renamed document keeps its file row.
#[cfg(unix)]
#[test]
fn rename_detected_by_file_identity_keeps_file_id() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-rename-identity")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let old = corpus.join("renewal.txt");
    write(
        &old,
        "The contract renewal term is twelve months and this sentence is long enough.",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    let before = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    let doc_id = before
        .hits
        .iter()
        .find(|hit| hit.path.ends_with("renewal.txt"))
        .map(|hit| hit.doc_id.clone())
        .expect("indexed hit");
    engine.shutdown()?;

    std::fs::rename(&old, corpus.join("contract.txt"))?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(report.renamed, 1, "{report:?}");
    assert_eq!(report.created, 0, "{report:?}");
    assert_eq!(report.removed, 0, "{report:?}");
    assert_eq!(report.enqueued, 0, "no job waited: {report:?}");

    let document = engine.document(&doc_id)?;
    assert!(
        document.is_none(),
        "R52 makes doc_id follow the new path instead of the old one"
    );
    let after = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    let renamed = after
        .hits
        .iter()
        .find(|hit| hit.path.ends_with("contract.txt"))
        .expect("the renamed document is searchable");
    assert_ne!(renamed.doc_id, doc_id, "doc_id follows the path hash");
    engine.shutdown()?;
    Ok(())
}

#[allow(dead_code)] // Constructed by the Windows-only cache-reuse test.
struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    passages: Arc<AtomicUsize>,
}

#[allow(dead_code)]
impl FakeEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-embedder".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(8),
                space_id: Some("fake/reconcile".into()),
                parity_group: Some("pg-fake".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            passages: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn vector() -> TaggedVector {
        TaggedVector {
            space_id: "fake/reconcile".into(),
            parity_group: Some("pg-fake".into()),
            modality: Modality::Text,
            values: vec![0.25_f32; 8],
        }
    }
}

impl TextEmbedder for FakeEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        8
    }

    fn embed_query(&self, _text: &str) -> Result<TaggedVector, InferError> {
        Ok(Self::vector())
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages.iter().map(|_| Self::vector()).collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

#[allow(dead_code)]
fn fake_engine(
    test_dir: &TestDir,
    embedder: Arc<FakeEmbedder>,
) -> Result<Engine, Box<dyn std::error::Error>> {
    Ok(Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        embedder,
    )?)
}

// SPEC-0007-R28: on a platform without a stable identity, a rename is a delete
// plus a create and the cache makes it cost zero embeddings.
#[cfg(windows)]
#[test]
fn rename_without_identity_reuses_cached_vectors() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-rename-cache")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let old = corpus.join("renewal.txt");
    write(
        &old,
        "The contract renewal term is twelve months and this sentence is long enough.",
    )?;
    let first = Arc::new(FakeEmbedder::new());
    let engine = fake_engine(&test_dir, first.clone())?;
    engine.index_path(&corpus)?;
    assert!(wait_for_drain(&engine));
    // WP-3.2 lane ordering: the semantic job runs after the fast commit of the
    // same path, in the same session, so the cache is warm without a re-arm.
    assert!(
        first.passages.load(Ordering::SeqCst) > 0,
        "the semantic job embeds: status={:?}",
        engine.index_control().status()
    );
    assert_eq!(
        engine.index_control().status().coverage[0].passages_embedded,
        1
    );
    engine.shutdown()?;

    let embedder = Arc::new(FakeEmbedder::new());
    let engine = fake_engine(&test_dir, embedder.clone())?;
    assert!(wait_for_drain(&engine));
    assert_eq!(
        embedder.passages.load(Ordering::SeqCst),
        0,
        "the warm cache serves the unchanged file"
    );
    engine.shutdown()?;

    std::fs::rename(&old, corpus.join("contract.txt"))?;
    let second = Arc::new(FakeEmbedder::new());
    let engine = fake_engine(&test_dir, second.clone())?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(
        report.renamed, 0,
        "no identity, no rename pairing: {report:?}"
    );
    assert_eq!(report.removed, 1, "{report:?}");
    assert_eq!(report.created, 1, "{report:?}");
    assert!(wait_for_drain(&engine));
    assert_eq!(
        second.passages.load(Ordering::SeqCst),
        0,
        "the cache served every passage"
    );
    let hit = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        hit.hits
            .iter()
            .any(|hit| hit.path.ends_with("contract.txt")),
        "the moved file is findable under its new name"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R30: a cancelled reconcile leaves no duplicate job and the next run
// completes the walk.
#[test]
fn cancelled_reconcile_resumes_without_duplicate_jobs() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-cancel")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for index in 0..300 {
        write(
            &corpus.join(format!("doc-{index:03}.txt")),
            &format!("Reconcile cancellation document {index} with enough lexical text."),
        )?;
    }
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.add_root(&corpus)?;
    let control = engine.index_control();
    control.set_reconcile_cancel_after(Some(1));
    let first = control.reconcile(ReconcileScope::All);
    assert!(first.cancelled, "{first:?}");
    assert_eq!(first.enqueued, 256, "one committed batch: {first:?}");
    control.set_reconcile_cancel_after(None);
    let second = control.reconcile(ReconcileScope::All);
    assert!(!second.cancelled, "{second:?}");
    assert!(wait_for_drain(&engine), "the resumed walk converges");
    assert_eq!(engine.index_control().status().coverage[0].files_total, 300);
    engine.shutdown()?;

    let store = seeky_store::Store::open(
        seeky_store::StoreConfig::new(test_dir.join("data")),
        Arc::new(seeky_store::VolumeDiskSpace::new(test_dir.join("data"))),
    )?;
    let counts = store.read()?.job_counts()?;
    let total: u64 = counts
        .iter()
        .map(|lane| lane.pending + lane.done + lane.skipped + lane.failed)
        .sum();
    assert_eq!(total, 300, "one row per file, no duplicates: {counts:?}");
    store.shutdown()?;
    Ok(())
}

fn reconcile_child() -> ! {
    let test_dir = std::env::var("SEEKY_RECONCILE_DIR").expect("SEEKY_RECONCILE_DIR");
    let engine =
        lexical_engine_from_paths(Path::new(&test_dir).to_path_buf()).expect("child engine");
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(60));
    std::process::exit(0)
}

fn lexical_engine_from_paths(
    data_dir: std::path::PathBuf,
) -> Result<Engine, Box<dyn std::error::Error>> {
    Ok(Engine::open_lexical_for_test(
        EngineConfig {
            data_dir,
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )?)
}

// SPEC-0007-R37: a kill during reconcile leaves a consistent store and the next
// open finishes the walk without duplicating a job.
#[test]
fn kill_during_reconcile_finishes_on_next_open() -> common::TestResult {
    if std::env::var("SEEKY_RECONCILE_DIR").is_ok() {
        reconcile_child();
    }
    let test_dir = TestDir::new("reconcile-kill")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for index in 0..300 {
        write(
            &corpus.join(format!("doc-{index:03}.txt")),
            &format!("Crash reconcile document {index} with enough lexical text for indexing."),
        )?;
    }
    {
        let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
        engine.add_root(&corpus)?;
        engine.shutdown()?;
    }

    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg("--exact")
        .arg("kill_during_reconcile_finishes_on_next_open")
        .arg("--nocapture")
        .env("SEEKY_RECONCILE_DIR", test_dir.join("data"))
        .env("SEEKY_RECONCILE_ABORT_AFTER_BATCH", "1")
        .env("RUST_BACKTRACE", "1");
    let output = command.output()?;
    assert!(
        !output.status.success(),
        "the child aborts at the first batch: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert!(
        report.created >= 44,
        "the rest of the walk runs: {report:?}"
    );
    assert!(
        wait_for_drain(&engine),
        "the replayed and new jobs converge"
    );
    assert_eq!(engine.index_control().status().coverage[0].files_total, 300);
    engine.shutdown()?;

    let store = seeky_store::Store::open(
        seeky_store::StoreConfig::new(test_dir.join("data")),
        Arc::new(seeky_store::VolumeDiskSpace::new(test_dir.join("data"))),
    )?;
    let counts = store.read()?.job_counts()?;
    let total: u64 = counts
        .iter()
        .map(|lane| lane.pending + lane.done + lane.skipped + lane.failed)
        .sum();
    assert_eq!(total, 300, "one row per file after the replay: {counts:?}");
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R29: with no journal source in this build, a reconcile always
// falls back to the stat walk and still completes.
#[test]
fn journal_failure_falls_back_to_stat_walk() -> common::TestResult {
    assert_eq!(
        seeky_engine::indexing::ReconcileConfig::default().journal,
        seeky_engine::indexing::JournalMode::Off
    );
    let test_dir = TestDir::new("reconcile-journal-fallback")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.add_root(&corpus)?;
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(!report.cancelled, "{report:?}");
    assert!(report.scanned >= 2, "the walk saw the corpus: {report:?}");
    assert!(
        report.failed.is_none(),
        "the walk is the fallback: {report:?}"
    );
    assert!(
        !matches!(
            engine.index_control().status().reconcile,
            ReconcileState::JournalReplay { .. }
        ),
        "no journal replay path exists"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R18/R27: a search issued while the walk is paused inside a
// directory returns from the last committed snapshot; the walk holds no store
// lock across I/O.
#[test]
fn search_answers_while_reconcile_walks() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-search")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for index in 0..200 {
        write(
            &corpus.join(format!("doc-{index:03}.txt")),
            &format!("Search isolation document {index} with enough lexical text."),
        )?;
    }
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.add_root(&corpus)?;
    let control = engine.index_control();
    control.set_reconcile_pause_after_scanned(Some(1));
    let walker = {
        let control = control.clone();
        std::thread::spawn(move || control.reconcile(ReconcileScope::All))
    };
    assert!(
        control.wait_for_reconcile_pause(Duration::from_secs(10)),
        "the walk reaches its pause point"
    );
    assert!(matches!(
        control.status().reconcile,
        ReconcileState::Walking { .. }
    ));
    for _ in 0..20 {
        let started = Instant::now();
        let response = engine.search(&SearchRequest {
            query: "isolation".into(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        })?;
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "search does not wait for the walk: {:?}",
            response.took_ms
        );
    }
    control.release_reconcile_pause();
    let report = walker.join().map_err(|_| "walker thread")?;
    assert!(!report.cancelled, "{report:?}");
    assert!(wait_for_drain(&engine));
    assert_eq!(engine.index_control().status().coverage[0].files_total, 200);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R27, SPEC-0008-R6: a walk that runs while a class is switched on
// did not look for it. The rows that the switch adds meanwhile are not missing.
#[test]
fn rows_added_while_the_walk_runs_are_kept() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-added-meanwhile")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(&corpus.join("note.txt"), "A note about the river survey.")?;
    write(&corpus.join("tool.rs"), "fn measure_the_river() {}")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    let control = engine.index_control();
    control.set_reconcile_pause_after_scanned(Some(1));
    let walker = {
        let control = control.clone();
        std::thread::spawn(move || control.reconcile(ReconcileScope::All))
    };
    assert!(
        control.wait_for_reconcile_pause(RECONCILE_FIXTURE_TIMEOUT),
        "the walk reaches its pause point"
    );
    engine.set_code_indexing(true)?;
    common::settle_class_changes(&engine);
    assert!(wait_until(|| engine
        .file_id_for_test(&root.id, "tool.rs")
        .is_ok_and(|file| file.is_some())));
    control.release_reconcile_pause();
    let report = walker.join().map_err(|_| "walker thread")?;
    assert_eq!(report.removed, 0, "{report:?}");
    assert!(engine.file_id_for_test(&root.id, "tool.rs")?.is_some());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R27: a rebuild lists the folder first. A file that is made and
// indexed after that is not in the list, and it is not missing.
#[test]
fn a_rebuild_keeps_files_indexed_while_it_runs() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-rebuild-added-meanwhile")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write(&corpus.join("note.txt"), "A note about the river survey.")?;
    write(&corpus.join("old.txt"), "An old note about the harbour.")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    // Only what the test hands over changes the index besides the rebuild.
    engine.set_root_watching(&root.id, false)?;
    assert!(engine.wait_for_backfills_for_test(RECONCILE_FIXTURE_TIMEOUT));
    let control = engine.index_control();
    control.reindex(ReindexScope::Root(root.id.clone()))?.wait();
    assert!(wait_for_drain(&engine));
    assert!(engine.file_id_for_test(&root.id, "old.txt")?.is_some());
    std::fs::remove_file(corpus.join("old.txt"))?;

    control.set_reconcile_pause_after_scanned(Some(1));
    let rebuild = {
        let control = control.clone();
        let root_id = root.id.clone();
        std::thread::spawn(move || {
            control
                .reindex(ReindexScope::Root(root_id))
                .map(seeky_engine::indexing::JobHandle::wait)
        })
    };
    assert!(
        control.wait_for_reconcile_pause(RECONCILE_FIXTURE_TIMEOUT),
        "the rebuild reaches its pause point"
    );
    write(&corpus.join("late.txt"), "A late note about the estuary.")?;
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root.id.clone(),
        rel_path: RelPath("late.txt".to_string()),
        kind: ChangeKind::Created,
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
    assert!(wait_until(|| engine
        .file_id_for_test(&root.id, "late.txt")
        .is_ok_and(|file| file.is_some())));
    control.release_reconcile_pause();
    let summary = rebuild.join().map_err(|_| "rebuild thread")??;
    assert_eq!(summary.removed, 1, "{summary:?}");
    assert!(engine.file_id_for_test(&root.id, "late.txt")?.is_some());
    assert!(engine.file_id_for_test(&root.id, "old.txt")?.is_none());
    engine.shutdown()?;
    Ok(())
}

/// A root with `files`, indexed, that only the test and a rebuild change.
fn indexed_root(
    engine: &Engine,
    folder: &Path,
    files: &[&str],
) -> Result<seeky_engine::Root, Box<dyn std::error::Error>> {
    for file in files {
        let path = folder.join(file);
        std::fs::create_dir_all(path.parent().ok_or("parent")?)?;
        write(&path, &format!("A note about {file}."))?;
    }
    let root = engine.add_root(folder)?;
    engine.set_root_watching(&root.id, false)?;
    assert!(engine.wait_for_backfills_for_test(RECONCILE_FIXTURE_TIMEOUT));
    engine
        .index_control()
        .reindex(ReindexScope::Root(root.id.clone()))?
        .wait();
    assert!(wait_for_drain(engine));
    for file in files {
        assert!(engine.file_id_for_test(&root.id, file)?.is_some(), "{file}");
    }
    Ok(root)
}

// SPEC-0007 §7 Q11: a root that is not there, as a disk that is not connected,
// is not emptied by a rebuild, and it keeps no other root from its rebuild.
#[test]
fn a_rebuild_of_a_root_that_is_not_there_keeps_its_rows() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-rebuild-root-gone")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let away = indexed_root(&engine, &test_dir.join("away"), &["river.txt"])?;
    let here = indexed_root(&engine, &test_dir.join("here"), &["harbour.txt"])?;
    std::fs::rename(test_dir.join("away"), test_dir.join("unplugged"))?;
    std::fs::remove_file(test_dir.join("here").join("harbour.txt"))?;
    let control = engine.index_control();
    let result = reindex(&engine, &away.id);
    assert!(
        matches!(result, Err(IndexerError::Io(std::io::ErrorKind::NotFound))),
        "{result:?}"
    );
    assert!(engine.file_id_for_test(&away.id, "river.txt")?.is_some());
    // With every folder in the scope, the other one is rebuilt and the result
    // shows the one that is out of reach (R73).
    let summary = control.reindex(ReindexScope::All).map(JobHandle::wait)?;
    assert_eq!(summary.errors, 1, "{summary:?}");
    assert!(engine.file_id_for_test(&away.id, "river.txt")?.is_some());
    assert!(engine.file_id_for_test(&here.id, "harbour.txt")?.is_none());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007 §7 Q11: what a rebuild cannot read is not missing. What it can read
// and does not find is.
#[test]
#[allow(clippy::print_stderr)] // a test that cannot run here says so
fn a_rebuild_keeps_the_rows_of_a_folder_it_cannot_read() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-rebuild-unreadable")?;
    let corpus = test_dir.join("corpus");
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let files = ["kept.txt", "gone.txt", "locked/inside.txt"];
    let root = indexed_root(&engine, &corpus, &files)?;
    std::fs::remove_file(corpus.join("gone.txt"))?;
    let control = engine.index_control();
    let rebuild = || {
        control
            .reindex(ReindexScope::Root(root.id.clone()))
            .map(seeky_engine::indexing::JobHandle::wait)
    };

    let Some(locked) = UnreadableFolder::new(&corpus.join("locked"))? else {
        eprintln!("reconcile: this user can read every folder");
        return Ok(());
    };
    let summary = rebuild()?;
    assert_eq!(summary.removed, 1, "{summary:?}");
    assert!(engine.file_id_for_test(&root.id, "gone.txt")?.is_none());
    assert!(
        engine
            .file_id_for_test(&root.id, "locked/inside.txt")?
            .is_some()
    );
    drop(locked);

    // The root itself is there and cannot be read.
    let locked = UnreadableFolder::new(&corpus)?;
    assert!(locked.is_some());
    let summary = rebuild()?;
    assert_eq!(summary.removed, 0, "{summary:?}");
    drop(locked);
    assert!(engine.file_id_for_test(&root.id, "kept.txt")?.is_some());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007 §7 Q11: a change that is reported after the whole root is gone does
// not say that its file is gone.
#[test]
fn a_change_below_a_root_that_is_not_there_removes_nothing() -> common::TestResult {
    let test_dir = TestDir::new("reconcile-change-root-gone")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let folder = test_dir.join("away");
    let root = indexed_root(&engine, &folder, &["river.txt"])?;
    let index_river = || {
        engine
            .index_control()
            .reindex(ReindexScope::Path {
                root: root.id.clone(),
                rel_path: RelPath("river.txt".to_string()),
            })
            .map(seeky_engine::indexing::JobHandle::wait)
    };
    let report = |kind| {
        engine.submit_index_change_for_test(FileChangeEvent {
            root_id: root.id.clone(),
            rel_path: RelPath("river.txt".to_string()),
            kind,
            observed_at_ms: seeky_engine::indexing::now_ms(),
            file_key: None,
        });
        engine.wait_for_changes_for_test(Duration::from_secs(30))
    };
    let renamed = || ChangeKind::Renamed {
        from: RelPath("river.txt".to_string()),
    };
    std::fs::rename(&folder, test_dir.join("unplugged"))?;
    index_river()?;
    assert!(report(ChangeKind::Removed) && report(renamed()));
    assert!(engine.file_id_for_test(&root.id, "river.txt")?.is_some());

    std::fs::rename(test_dir.join("unplugged"), &folder)?;
    std::fs::remove_file(folder.join("river.txt"))?;
    index_river()?;
    assert!(engine.file_id_for_test(&root.id, "river.txt")?.is_none());
    engine.shutdown()?;
    Ok(())
}

/// Reindex one folder, as the **Reindex** button does, and wait for its work.
fn reindex(engine: &Engine, root_id: &str) -> Result<IndexSummary, IndexerError> {
    engine
        .index_control()
        .reindex(ReindexScope::Root(root_id.to_string()))
        .map(JobHandle::wait)
}

/// The files of a folder in the index, by relative path.
fn indexed(engine: &Engine, root_id: &str) -> Vec<String> {
    let mut paths = engine.known_paths_for_test(root_id).expect("known paths");
    paths.sort();
    paths
}

/// A folder that cannot be listed while this value lives.
struct UnreadableFolder {
    #[cfg(windows)]
    _handle: std::fs::File,
    #[cfg(unix)]
    path: PathBuf,
}

impl UnreadableFolder {
    /// `None` where the system does not let the test take the access away (a
    /// Unix superuser reads every folder).
    fn new(path: &Path) -> std::io::Result<Option<Self>> {
        #[cfg(windows)]
        let locked = {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            // A folder that somebody holds without sharing cannot be listed.
            Self {
                _handle: std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                    .open(path)?,
            }
        };
        #[cfg(unix)]
        let locked = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000))?;
            Self {
                path: path.to_path_buf(),
            }
        };
        Ok(std::fs::read_dir(path).is_err().then_some(locked))
    }
}

#[cfg(unix)]
impl Drop for UnreadableFolder {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o755));
    }
}

// SPEC-0007-R73: a folder out of reach (an unplugged disk, a share that is
// down) keeps its entries, watched or not, and the reindex says that it failed.
#[test]
fn reindex_of_a_folder_out_of_reach_keeps_its_entries() -> common::TestResult {
    for watched in [false, true] {
        let test_dir = TestDir::new("reindex-out-of-reach")?;
        let corpus = test_dir.join("corpus");
        write_documents(&corpus, 3)?;
        let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
        let root = engine.add_root(&corpus)?;
        engine.set_root_watching(&root.id, watched)?;
        // Only a watched folder starts a reconcile here.
        let _ = engine
            .index_control()
            .wait_for_reconcile(RECONCILE_FIXTURE_TIMEOUT);
        reindex(&engine, &root.id)?;
        // A job that still waits would not find its file, and the last reindex
        // would ask for that file again (R75).
        assert!(wait_for_drain(&engine));
        let before = indexed(&engine, &root.id);
        assert_eq!(before.len(), 3, "watched: {watched}");

        let away = test_dir.join("away");
        std::fs::rename(&corpus, &away)?;
        let refused = reindex(&engine, &root.id);
        assert!(
            matches!(refused, Err(IndexerError::Io(_))),
            "watched: {watched}: {refused:?}"
        );
        assert_eq!(indexed(&engine, &root.id), before, "watched: {watched}");
        assert!(matches!(
            engine.index_control().status().reconcile,
            ReconcileState::Failed {
                reason: JobErrorKind::Io
            }
        ));

        // Back in reach, nothing has to be indexed again.
        std::fs::rename(&away, &corpus)?;
        let summary = reindex(&engine, &root.id)?;
        assert_eq!(summary.unchanged, 3, "watched: {watched}: {summary:?}");
        assert_eq!(summary.files, 0, "watched: {watched}: {summary:?}");
        assert_eq!(
            engine.index_control().status().reconcile,
            ReconcileState::Idle,
            "watched: {watched}"
        );
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R73: a subfolder that cannot be listed keeps its entries at any
// depth, and the files that are really gone still leave.
#[test]
#[allow(clippy::print_stderr)] // a test that cannot run here says so
fn reindex_keeps_the_entries_of_an_unreadable_subfolder() -> common::TestResult {
    let test_dir = TestDir::new("reindex-unreadable")?;
    let corpus = test_dir.join("corpus");
    let locked = corpus.join("locked");
    std::fs::create_dir_all(locked.join("deeper"))?;
    write(&corpus.join("kept.txt"), "A renewal note that stays.")?;
    write(&corpus.join("gone.txt"), "A renewal note that is deleted.")?;
    write(&locked.join("inside.txt"), "A renewal note in the folder.")?;
    write(
        &locked.join("deeper").join("below.txt"),
        "A renewal note below the folder.",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    reindex(&engine, &root.id)?;
    assert_eq!(indexed(&engine, &root.id).len(), 4);

    std::fs::remove_file(corpus.join("gone.txt"))?;
    let Some(unreadable) = UnreadableFolder::new(&locked)? else {
        eprintln!("reconcile: this user can read every folder");
        return Ok(());
    };
    let kept = ["kept.txt", "locked/deeper/below.txt", "locked/inside.txt"];
    let summary = reindex(&engine, &root.id)?;
    assert_eq!(indexed(&engine, &root.id), kept);
    assert_eq!(summary.removed, 1, "{summary:?}");
    assert_eq!(summary.errors, 1, "the folder is an error: {summary:?}");
    // The reconcile follows the same rule.
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.degraded && report.unreadable == 1, "{report:?}");
    assert_eq!(indexed(&engine, &root.id), kept);

    drop(unreadable);
    let summary = reindex(&engine, &root.id)?;
    assert_eq!(summary.unchanged, 3, "{summary:?}");
    assert_eq!(summary.errors, 0, "{summary:?}");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R73: with every folder in the scope, one that is out of reach
// does not stop the others, and the result shows it. When none can be read the
// reindex is refused.
#[test]
fn reindex_all_goes_on_after_a_folder_out_of_reach() -> common::TestResult {
    let test_dir = TestDir::new("reindex-all")?;
    let folders: Vec<PathBuf> = ["one", "two", "three"]
        .into_iter()
        .map(|name| test_dir.join(name))
        .collect();
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let mut roots = Vec::new();
    for folder in &folders {
        write_documents(folder, 2)?;
        let root = engine.add_root(folder)?;
        engine.set_root_watching(&root.id, false)?;
        roots.push(root);
    }
    let reindex_all = || {
        engine
            .index_control()
            .reindex(ReindexScope::All)
            .map(JobHandle::wait)
    };
    reindex_all()?;
    let away = |folder: &Path| folder.with_extension("away");
    // The middle one, so that one folder comes before it and one after it.
    std::fs::rename(&folders[1], away(&folders[1]))?;
    for folder in [&folders[0], &folders[2]] {
        write(&folder.join("new.txt"), "A new renewal note.")?;
    }

    let summary = reindex_all()?;
    assert_eq!(summary.files, 2, "{summary:?}");
    assert_eq!(summary.unchanged, 4, "{summary:?}");
    assert_eq!(summary.removed, 0, "{summary:?}");
    assert_eq!(summary.errors, 1, "the folder is an error: {summary:?}");
    let counts: Vec<usize> = roots
        .iter()
        .map(|root| indexed(&engine, &root.id).len())
        .collect();
    assert_eq!(counts, [3, 2, 3]);
    assert!(matches!(
        engine.index_control().status().reconcile,
        ReconcileState::Failed {
            reason: JobErrorKind::Io
        }
    ));

    for folder in [&folders[0], &folders[2]] {
        std::fs::rename(folder, away(folder))?;
    }
    let refused = reindex_all();
    assert!(matches!(refused, Err(IndexerError::Io(_))), "{refused:?}");
    let counts: Vec<usize> = roots
        .iter()
        .map(|root| indexed(&engine, &root.id).len())
        .collect();
    assert_eq!(counts, [3, 2, 3]);
    engine.shutdown()?;
    Ok(())
}

/// Do something in the middle of a walk, right after it has listed the added
/// folder, then let the walk and its work end. The walk is the automatic check,
/// or a reindex `by_hand`.
fn during_a_walk(
    engine: &Engine,
    root_id: &str,
    by_hand: bool,
    happens: impl FnOnce() -> common::TestResult,
) -> Result<Result<(), JobErrorKind>, Box<dyn std::error::Error>> {
    let control = engine.index_control();
    control.set_reconcile_pause_after_scanned(Some(1));
    let walker = {
        let (engine, root_id) = (engine.clone(), root_id.to_string());
        std::thread::spawn(move || {
            if !by_hand {
                let report = engine.index_control().reconcile(ReconcileScope::All);
                return report.failed.map_or(Ok(()), Err);
            }
            match reindex(&engine, &root_id) {
                Ok(_) => Ok(()),
                Err(IndexerError::Io(_)) => Err(JobErrorKind::Io),
                Err(_) => Err(JobErrorKind::Store),
            }
        })
    };
    let paused = control.wait_for_reconcile_pause(RECONCILE_FIXTURE_TIMEOUT);
    let happened = happens();
    control.set_reconcile_pause_after_scanned(None);
    control.release_reconcile_pause();
    let ended = walker.join().map_err(|_| "walker thread")?;
    assert!(paused, "the walk listed the folder");
    happened?;
    assert!(wait_for_drain(engine));
    Ok(ended)
}

/// An engine that has indexed `files` documents of an unwatched folder.
fn indexed_folder(
    test_dir: &TestDir,
    files: usize,
) -> Result<(Engine, String, PathBuf), Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, files)?;
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    reindex(&engine, &root.id)?;
    assert_eq!(indexed(&engine, &root.id).len(), files);
    Ok((engine, root.id, corpus))
}

// SPEC-0007-R74: a file that arrives after the walk has listed its folder is not
// missing. The watcher has already reported it, so nothing would bring it back.
#[test]
fn a_file_that_arrives_during_a_walk_stays_in_the_index() -> common::TestResult {
    for by_hand in [false, true] {
        let test_dir = TestDir::new("walk-arrival")?;
        let (engine, root, corpus) = indexed_folder(&test_dir, 2)?;
        let ended = during_a_walk(&engine, &root, by_hand, || {
            write(&corpus.join("arrived.txt"), "A renewal note that arrived.")?;
            engine.submit_index_change_for_test(FileChangeEvent {
                root_id: root.clone(),
                rel_path: "arrived.txt".into(),
                kind: ChangeKind::Created,
                observed_at_ms: 0,
                file_key: None,
            });
            let files = || engine.index_control().status().coverage[0].files_total;
            if !wait_until(|| files() == 3) {
                return Err("the new file was not indexed while the walk ran".into());
            }
            Ok(())
        })?;
        assert_eq!(ended, Ok(()));
        assert_eq!(
            indexed(&engine, &root),
            ["arrived.txt", "document-00.txt", "document-01.txt"],
            "by hand: {by_hand}"
        );
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R74: many programs save a file by deleting it and writing it again.
// A walk that passes between the two does not take it out of the index.
#[test]
fn a_file_replaced_during_a_walk_stays_in_the_index() -> common::TestResult {
    for by_hand in [false, true] {
        let test_dir = TestDir::new("walk-replaced")?;
        let (engine, root, corpus) = indexed_folder(&test_dir, 3)?;
        let replaced = corpus.join("document-01.txt");
        std::fs::remove_file(&replaced)?;
        std::fs::remove_file(corpus.join("document-02.txt"))?;
        let ended = during_a_walk(&engine, &root, by_hand, || {
            write(&replaced, "A renewal note that was saved again.")
        })?;
        assert_eq!(ended, Ok(()));
        // The one that is really gone still leaves.
        assert_eq!(
            indexed(&engine, &root),
            ["document-00.txt", "document-01.txt"],
            "by hand: {by_hand}"
        );
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R74: where capital letters do not count, the old name still opens a
// file that was renamed from `document` to `Document`. It is one file, with the
// name that the folder shows.
#[test]
fn a_renamed_spelling_leaves_no_second_entry() -> common::TestResult {
    for by_hand in [false, true] {
        let test_dir = TestDir::new("walk-spelling")?;
        let (engine, root, corpus) = indexed_folder(&test_dir, 2)?;
        std::fs::rename(
            corpus.join("document-00.txt"),
            corpus.join("Document-00.txt"),
        )?;
        if by_hand {
            reindex(&engine, &root)?;
        } else {
            let _ = engine.index_control().reconcile(ReconcileScope::All);
        }
        assert!(wait_for_drain(&engine));
        assert_eq!(
            indexed(&engine, &root),
            ["Document-00.txt", "document-01.txt"],
            "by hand: {by_hand}"
        );
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R73: a disk that goes away while it is walked makes every file look
// gone. Nothing leaves then, and the scan shows as failed.
#[test]
fn a_disk_that_goes_away_during_a_walk_keeps_its_entries() -> common::TestResult {
    for by_hand in [false, true] {
        let test_dir = TestDir::new("walk-disk")?;
        let (engine, root, corpus) = indexed_folder(&test_dir, 3)?;
        // The walk misses this one, so there is something to look at again.
        std::fs::remove_file(corpus.join("document-02.txt"))?;
        let away = test_dir.join("away");
        let ended = during_a_walk(&engine, &root, by_hand, || {
            std::fs::rename(&corpus, &away)?;
            Ok(())
        })?;
        assert_eq!(ended, Err(JobErrorKind::Io), "by hand: {by_hand}");
        assert_eq!(indexed(&engine, &root).len(), 3, "by hand: {by_hand}");
        assert!(matches!(
            engine.index_control().status().reconcile,
            ReconcileState::Failed {
                reason: JobErrorKind::Io
            }
        ));
        // Back in reach, the file that is really gone leaves.
        std::fs::rename(&away, &corpus)?;
        reindex(&engine, &root)?;
        assert_eq!(
            indexed(&engine, &root),
            ["document-00.txt", "document-01.txt"]
        );
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R73: with the folder out of reach, neither a change that still waits
// nor a removal takes a file out of the index. Linux reports every folder of an
// unmounted disk as removed.
#[test]
fn a_watched_change_does_not_empty_a_folder_out_of_reach() -> common::TestResult {
    let test_dir = TestDir::new("watched-out-of-reach")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    std::fs::create_dir(corpus.join("folder"))?;
    write(&corpus.join("folder/inside.txt"), "A note in a folder.")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    reindex(&engine, &root.id)?;
    let before = indexed(&engine, &root.id);
    assert_eq!(before.len(), 3);
    // The watcher names the paths below the folder as the engine saved it.
    let watched = Path::new(&root.path);
    let report = || {
        let events = vec![
            TestWatchEvent::Modify(watched.join("document-00.txt")),
            TestWatchEvent::Remove(watched.join("folder")),
        ];
        engine.submit_watch_events_for_test(&root.id, events)?;
        assert!(engine.wait_for_changes_for_test(RECONCILE_FIXTURE_TIMEOUT));
        Ok::<_, Box<dyn std::error::Error>>(indexed(&engine, &root.id))
    };

    let away = test_dir.join("away");
    std::fs::rename(&corpus, &away)?;
    assert_eq!(report()?, before);

    // Back in reach, the same reports are about files that are really gone.
    std::fs::rename(&away, &corpus)?;
    std::fs::remove_file(corpus.join("document-00.txt"))?;
    std::fs::remove_dir_all(corpus.join("folder"))?;
    assert_eq!(report()?, ["document-01.txt"]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R74: a reindex ends when its work is done. A file that the automatic
// check removed meanwhile is no work any more.
#[test]
fn a_scope_does_not_wait_for_a_file_that_a_reconcile_removed() -> common::TestResult {
    let test_dir = TestDir::new("scope-removed")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 2)?;
    let extraction = GatedExtraction::new();
    let engine = Engine::open_lexical_with_extraction_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        extraction.clone(),
    )?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    reindex(&engine, &root.id)?;

    // Both files change, and the lane is held at the first one that it takes.
    for name in ["document-00.txt", "document-01.txt"] {
        write(&corpus.join(name), "A renewal note with a new text.")?;
    }
    let read = extraction.given().len();
    let gate = extraction.gate.lock().unwrap();
    let handle = engine
        .index_control()
        .reindex(ReindexScope::Root(root.id.clone()))?;
    let given = || extraction.given().get(read).cloned();
    let held = wait_until(|| given().is_some()).then(given).flatten();
    let held = held.expect("the lane has begun a file");
    let waiting = if held.ends_with("document-00.txt") {
        "document-01.txt"
    } else {
        "document-00.txt"
    };
    std::fs::remove_file(corpus.join(waiting))?;
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert_eq!(report.removed, 1, "{report:?}");
    drop(gate);

    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(handle.wait()));
    let summary = ended
        .recv_timeout(RECONCILE_FIXTURE_TIMEOUT)
        .expect("the reindex ends");
    assert_eq!(summary.files, 1, "{summary:?}");
    engine.shutdown()?;
    Ok(())
}
