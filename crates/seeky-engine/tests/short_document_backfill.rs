//! End-to-end tests for ADR-0090 / SPEC-0008-R35: the one-time startup
//! backfill re-indexes files an older install skipped as `Empty`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, lexical_engine, write_stored_zip};
use seeky_core::{
    Coverage, FileSignature, GenerationId, JobErrorKind, JobOutcome, JobState, JobTrigger, Lane,
    NewJob, PartialReason, RelPath,
};
use seeky_engine::SearchRequest;
use seeky_store::{FileRecord, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

fn open_store(data_dir: &Path) -> Store {
    Store::open(
        StoreConfig::new(data_dir.to_path_buf()),
        Arc::new(VolumeDiskSpace::new(data_dir.to_path_buf())),
    )
    .unwrap()
}

/// The state an install from before ADR-0090 left for a file it skipped as
/// `Empty`: the file row with its real signature and a `HardSkip` coverage, no
/// passage, and a generation-0 fast job `Skipped` with `Empty`.
fn seed_empty_skip(store: &Store, root_id: &str, root: &Path, name: &str) {
    let path = root.join(name);
    let sig = FileSignature::from_metadata(&std::fs::metadata(&path).unwrap());
    let (stem, ext) = name.rsplit_once('.').unwrap();
    store
        .writer()
        .submit(WriteCommand::CommitFileWithCoverage {
            file: FileRecord {
                root_id: root_id.to_string(),
                path: path.clone(),
                title: stem.to_string(),
                ext: ext.to_string(),
                size: sig.size,
                modified: sig.modified_ns / 1_000_000_000,
                modified_ns: sig.modified_ns,
                file_key: None,
                language: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: String::new(),
            },
            passages: Vec::new(),
            coverage: Coverage::partial(PartialReason::HardSkip),
            pending_job: None,
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root_id.to_string(),
            rel_path: RelPath(name.to_string()),
            lane: Lane::Fast,
            generation: GenerationId(0),
            priority: seeky_core::BAND_RECONCILE,
            trigger: JobTrigger::BulkScan,
            enqueued_at_ms: 1,
        }]))
        .unwrap()
        .wait()
        .unwrap();
    let job = store
        .read()
        .unwrap()
        .job_row(root_id, name, Lane::Fast, GenerationId(0))
        .unwrap()
        .expect("the seeded job");
    store
        .writer()
        .submit(WriteCommand::FinishJob {
            id: job.id,
            outcome: JobOutcome::Skipped {
                reason: JobErrorKind::Empty,
            },
        })
        .unwrap()
        .wait()
        .unwrap();
}

const SEEDED: [&str; 4] = ["deck.pptx", "note.txt", "bullets.txt", "scan.png"];

/// Writes the corpus and seeds a pre-ADR-0090 store for it. Returns the
/// canonical root and its id. `backfill_already_ran` marks the one-time key as
/// done, the control for "the backfill, not the reconcile, re-indexes".
fn seed_old_install(test_dir: &TestDir, backfill_already_ran: bool) -> (PathBuf, String) {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root = std::fs::canonicalize(&corpus).unwrap();
    write_stored_zip(
        &root.join("deck.pptx"),
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (
                "ppt/slides/slide1.xml",
                br#"<p:sld><p:cSld><p:spTree>
                <p:sp><p:txBody><a:p><a:r><a:t>Strategy</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:txBody><a:p><a:r><a:t>zephyrquill</a:t></a:r></a:p></p:txBody></p:sp>
                </p:spTree></p:cSld></p:sld>"#,
            ),
        ],
    );
    std::fs::write(root.join("note.txt"), "brindlewick\n").unwrap();
    std::fs::write(root.join("bullets.txt"), "- • … —\n").unwrap();
    std::fs::write(root.join("scan.png"), b"\x89PNG\r\n\x1a\nnot-a-real-image").unwrap();

    let store = open_store(&config(test_dir).data_dir);
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: root.to_string_lossy().into_owned(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    for name in SEEDED {
        seed_empty_skip(&store, &root_id, &root, name);
    }
    if backfill_already_ran {
        store
            .writer()
            .submit(WriteCommand::MarkShortDocumentBackfillDone)
            .unwrap()
            .wait()
            .unwrap();
    }
    assert_eq!(
        store
            .read()
            .unwrap()
            .short_document_backfill_needed()
            .unwrap(),
        !backfill_already_ran
    );
    store.shutdown().unwrap();
    (root, root_id)
}

fn finds(engine: &seeky_engine::Engine, word: &str, name: &str) -> bool {
    engine
        .search(&SearchRequest {
            query: word.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })
        .is_ok_and(|response| response.hits.iter().any(|hit| hit.path.ends_with(name)))
}

fn wait_idle(engine: &seeky_engine::Engine) -> bool {
    wait_until(|| {
        let status = engine.index_control().status();
        status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    })
}

fn fast_job(store: &Store, root_id: &str, name: &str) -> seeky_core::IndexJob {
    store
        .read()
        .unwrap()
        .job_row(root_id, name, Lane::Fast, GenerationId(0))
        .unwrap()
        .expect("the fast job row")
}

// SPEC-0008-R35 (ADR-0090): upgrading an install that skipped short documents
// as `Empty` indexes them once at startup; images are not touched; the
// one-time key is set, and without the backfill nothing re-indexes them.
#[test]
fn short_document_backfill_reindexes_previously_empty_files_once() {
    let test_dir = TestDir::new("short-doc-backfill").unwrap();
    let (_root, root_id) = seed_old_install(&test_dir, false);

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents)).unwrap();
    assert!(
        wait_until(|| finds(&engine, "zephyrquill", "deck.pptx")
            && finds(&engine, "brindlewick", "note.txt")),
        "the backfill re-indexes the short documents"
    );
    assert!(wait_idle(&engine));
    engine.shutdown().unwrap();

    let store = open_store(&config(&test_dir).data_dir);
    assert!(
        !store
            .read()
            .unwrap()
            .short_document_backfill_needed()
            .unwrap()
    );
    for name in ["deck.pptx", "note.txt"] {
        assert_eq!(
            fast_job(&store, &root_id, name).state,
            JobState::Done,
            "{name}"
        );
    }
    // Images are excluded by extension (unit
    // `short_document_backfill_candidates_select_empty_documents_only`); with
    // image OCR off the startup reconcile owns the image row, which never
    // gains a passage.
    let snapshot = store.read().unwrap();
    if let Some(image) = snapshot.file_id_by_rel_path(&root_id, "scan.png").unwrap() {
        assert!(snapshot.passages_for_file(image).unwrap().is_empty());
    }
    drop(snapshot);
    store.shutdown().unwrap();

    // Control: the same old install whose key is already set stays as it was,
    // so the backfill, not the startup reconcile, does the work. The control
    // watches `note.txt`: plain text is still at recipe version 1, so the
    // ADR-0091 recipe sweep leaves its unstamped row alone, whereas it
    // legitimately re-extracts the unstamped `deck.pptx` (pptx is at 2).
    let control_dir = TestDir::new("short-doc-backfill-control").unwrap();
    let (_root, control_root) = seed_old_install(&control_dir, true);
    let engine = lexical_engine(&control_dir, Arc::new(NoopEvents)).unwrap();
    assert!(wait_idle(&engine));
    assert!(!finds(&engine, "brindlewick", "note.txt"));
    engine.shutdown().unwrap();
    let store = open_store(&config(&control_dir).data_dir);
    let note = fast_job(&store, &control_root, "note.txt");
    assert_eq!(note.state, JobState::Skipped);
    assert_eq!(note.trigger, JobTrigger::BulkScan);
    store.shutdown().unwrap();
}

// SPEC-0008-R35 (ADR-0090): a file that is still textless re-skips as `Empty`
// once, and a later startup does not re-arm it again.
#[test]
fn backfill_does_not_requeue_textless_files_forever() {
    let test_dir = TestDir::new("short-doc-backfill-textless").unwrap();
    let (_root, root_id) = seed_old_install(&test_dir, false);

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents)).unwrap();
    assert!(wait_until(|| finds(&engine, "brindlewick", "note.txt")));
    assert!(wait_idle(&engine));
    engine.shutdown().unwrap();

    let store = open_store(&config(&test_dir).data_dir);
    let first = fast_job(&store, &root_id, "bullets.txt");
    assert_eq!(first.state, JobState::Skipped);
    assert_eq!(first.last_error, Some(JobErrorKind::Empty));
    assert_eq!(
        first.trigger,
        JobTrigger::Reconcile,
        "the backfill re-armed it once"
    );
    assert!(
        store
            .read()
            .unwrap()
            .short_document_backfill_candidates(&["txt"])
            .unwrap()
            .len()
            == 1
    );
    assert!(
        !store
            .read()
            .unwrap()
            .short_document_backfill_needed()
            .unwrap()
    );
    store.shutdown().unwrap();

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents)).unwrap();
    assert!(wait_idle(&engine));
    engine.shutdown().unwrap();
    let store = open_store(&config(&test_dir).data_dir);
    let second = fast_job(&store, &root_id, "bullets.txt");
    assert_eq!(second.state, JobState::Skipped);
    assert_eq!(
        second.enqueued_at_ms, first.enqueued_at_ms,
        "a later startup does not re-arm the textless file"
    );
    store.shutdown().unwrap();
}
