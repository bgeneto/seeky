//! Startup reconcile end to end: differences, the unchanged skip, identity
//! renames, cancellation/resumption, and the crash-interrupted open
//! (SPEC-0007 R27-R30, R37).
//!
//! Hardware-free: lexical engines and synthetic corpora, with a fake embedder
//! for the cache-reuse case. No test sleeps as a synchronization mechanism.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine, write_documents};
use seeky_core::{
    ActiveModelDescriptor, BAND_RECONCILE, CancelToken, GovernorHint, InferError, JobTrigger, Lane,
    Modality, ModelRole, NewJob, Precision, ProviderKind, ReconcileReport, ReconcileState, RelPath,
    TaggedVector, TextEmbedder,
};
use seeky_engine::indexing::ReconcileScope;
use seeky_engine::{Engine, EngineConfig, SearchRequest};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn wait_for_reconcile(engine: &Engine) -> ReconcileReport {
    engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30))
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

// SPEC-0007-R28: a rename recognized by the OS identity is a path update that
// keeps the row and costs no extraction or embedding.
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
    assert!(
        report.enqueued >= 1,
        "the renamed path's jobs re-arm: {report:?}"
    );

    let document = engine
        .document(&doc_id)?
        .expect("the row keeps its public document id");
    assert!(document.path.ends_with("contract.txt"), "{}", document.path);
    engine.shutdown()?;
    Ok(())
}

struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    passages: Arc<AtomicUsize>,
}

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

/// Re-arm the one file's semantic job after the fast commit.
///
/// WP-3.2 owns the lane ordering; this harness needs a committed passage and a
/// live generation before it can measure cache reuse on a rename.
fn rearm_semantic_job(test_dir: &TestDir) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = test_dir.join("data");
    let store = Store::open(
        StoreConfig::new(data_dir.clone()),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    let (root, generation) = {
        let snapshot = store.read()?;
        let root = snapshot.list_roots()?.into_iter().next().ok_or("root")?;
        let generation = snapshot
            .text()
            .map(|text| text.generation)
            .ok_or("generation")?;
        (root.id, generation)
    };
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root,
            rel_path: RelPath("renewal.txt".into()),
            lane: Lane::Semantic,
            trigger: JobTrigger::Reconcile,
            priority: BAND_RECONCILE,
            generation,
            enqueued_at_ms: seeky_engine::indexing::now_ms(),
        }]))?
        .wait()?;
    store.shutdown()?;
    Ok(())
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
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new()))?;
    engine.index_path(&corpus)?;
    assert!(wait_for_drain(&engine));
    engine.shutdown()?;

    // The fast commit is durable; re-arm the semantic job so the cache is warm
    // before the rename (lane ordering is WP-3.2's).
    rearm_semantic_job(&test_dir)?;
    let embedder = Arc::new(FakeEmbedder::new());
    let engine = fake_engine(&test_dir, embedder.clone())?;
    assert!(wait_for_drain(&engine));
    assert!(
        embedder.passages.load(Ordering::SeqCst) > 0,
        "the semantic job embeds: status={:?}",
        engine.index_control().status()
    );
    assert_eq!(
        engine.index_control().status().coverage[0].passages_embedded,
        1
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

// The helper module's `common::TestResult` is a boxed error; keep the unused
// recording surface out of the test binary.
#[allow(dead_code)]
fn unused<T>(value: T) -> T {
    value
}
