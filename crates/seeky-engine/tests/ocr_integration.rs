//! End-to-end integration tests for OCR scheduling through `Engine`
//! (SPEC-0007-R46, SPEC-0009-R11, R12, R14, R28).
//!
//! Hardware-free: uses `Engine::open_with_ocr_for_test` with a counting fake
//! `TextEmbedder`, a counting fake `OcrEngine`, and a synthetic `OcrRasterizers`
//! over a real store and real scheduler. No sleeps as synchronization.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::ocr::{CountingEmbedder, CountingOcrEngine, NoPressure, ocr_lane};
use common::volume::Volume;
use common::{RecordingEvents, TestDir, TestResult, config, wait_until};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, FileId, FileSignature, GenerationId, GovernorHint,
    GovernorMode, ImageInput, IndexerEvent, IndexerEventReceiver, InferError, JobErrorKind,
    JobOutcome, JobState, JobTrigger, Lane, NewJob, OcrCapabilityIdentity, OcrEngine,
    OcrFileOutcome, OcrLine, OcrPageText, PauseReason, ReindexScope, RelPath, Root, TaggedVector,
    TextEmbedder, band_for_change,
};
use seeky_engine::indexing::{
    ChangeKind, FakeClock, FileChangeEvent, OcrLane, OcrPassHooks, OcrPassage, OcrRasterizers,
    OcrRunConfig, ReconcileScope, now_ms, ocr_doc_context,
};
use seeky_engine::{Engine, SearchRequest, StandIns, TestWatchEvent};
use seeky_extract::{PageImage, PageRasterizer, RasterError, RasterRequest};
use seeky_store::{
    FileRecord, OcrCommit, OcrPageRecord, OcrPassageRecord, Store, StoreConfig, VolumeDiskSpace,
    WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The longest a test waits for one signal. Long, because it only ends a test
/// that hangs: a busy machine is slow.
const LIMIT: Duration = Duration::from_secs(120);

fn wait_for_idle(engine: &Engine) {
    let control = engine.index_control();
    let mut quiet_since: Option<Instant> = None;
    let settled = wait_until(|| {
        let status = control.status();
        let idle = status
            .lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0);
        if !idle {
            quiet_since = None;
            return false;
        }
        let since = *quiet_since.get_or_insert_with(Instant::now);
        since.elapsed() >= Duration::from_millis(20)
    });
    assert!(settled, "lanes did not settle: {:?}", control.status());
}

fn open_store(test_dir: &TestDir) -> Store {
    let data = config(test_dir).data_dir;
    Store::open(
        StoreConfig::new(data.clone()),
        Arc::new(VolumeDiskSpace::new(data)),
    )
    .unwrap()
}

// SPEC-0009-R11: a document whose extractable text is at or above the
// threshold is never OCR'd, even with an OCR engine installed and a renderer
// available, so it never carries both text-layer and OCR passages.
#[test]
fn text_layer_page_gets_no_ocr_passages() -> TestResult {
    let test_dir = TestDir::new("ocr-r11-text-layer")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("text-layer.txt"),
        "This document has a full text layer well above the forty-character OCR candidate threshold.\n",
    )?;
    std::fs::write(
        corpus.join("scanned.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;

    let embedder = Arc::new(CountingEmbedder::new());
    let ocr_engine = Arc::new(CountingOcrEngine::new("transcribed scan text"));
    let lane = ocr_lane(OcrRunConfig::default());
    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        Arc::clone(&lane),
    )?;
    engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;

    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    // Only the scanned document reached the OCR engine — never the text file.
    assert_eq!(ocr_engine.calls(), vec![1]);

    let store = open_store(&test_dir);
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.into_iter().next().unwrap();

    let text_file = snapshot.file_ids_under_path(
        &root.id,
        &std::fs::canonicalize(corpus.join("text-layer.txt"))?,
    )?[0];
    let text_passages = snapshot.passages_for_file(text_file)?;
    assert!(!text_passages.is_empty(), "text file keeps its text layer");
    assert!(
        text_passages
            .iter()
            .all(|passage| !passage.text.contains("transcribed scan text")),
        "text-layer document must carry zero OCR passages: {text_passages:?}"
    );
    let (text_file_prov, text_page_prov) = snapshot.ocr_provenance(text_file)?;
    assert!(text_file_prov.is_none());
    assert!(text_page_prov.is_empty());

    let scanned_file = snapshot.file_ids_under_path(
        &root.id,
        &std::fs::canonicalize(corpus.join("scanned.html"))?,
    )?[0];
    let scanned_passages = snapshot.passages_for_file(scanned_file)?;
    assert!(!scanned_passages.is_empty(), "scanned file got OCR text");
    let (scanned_file_prov, scanned_page_prov) = snapshot.ocr_provenance(scanned_file)?;
    assert!(
        scanned_file_prov.is_some(),
        "scanned file recorded OCR provenance"
    );
    assert_eq!(scanned_page_prov.len(), 1);
    assert_eq!(
        scanned_page_prov[0].stored_text.as_deref(),
        Some("transcribed scan text page 1"),
        "scanned document carries source='ocr' passage"
    );
    Ok(())
}

// SPEC-0009-R12: changing `extract.ocr.text_threshold_chars_per_page` creates
// no new generation, re-embeds no passage, and rewrites no stored text.
#[test]
fn threshold_change_creates_no_generation_and_no_reembedding() -> TestResult {
    let test_dir = TestDir::new("ocr-r12-threshold")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("memo.txt"),
        "Quarterly budget review memo with eighty characters of plain extractable text.\n",
    )?;

    // First session: default threshold (40).
    let first_embedder = Arc::new(CountingEmbedder::new());
    {
        let engine = Engine::open_with_ocr_for_test(
            config(&test_dir),
            Arc::new(common::NoopEvents),
            Arc::clone(&first_embedder) as Arc<dyn TextEmbedder>,
            ocr_lane(OcrRunConfig::default()),
        )?;
        engine.index_path(&corpus)?;
        wait_for_idle(&engine);
        engine.shutdown()?;
    }
    assert!(
        first_embedder.calls() >= 1 && first_embedder.passages() >= 1,
        "initial indexing embedded the document"
    );

    let (generations_before, passages_before) = {
        let store = open_store(&test_dir);
        let snapshot = store.read()?;
        let root = snapshot.list_roots()?.into_iter().next().unwrap();
        let file = snapshot
            .file_ids_under_path(&root.id, &std::fs::canonicalize(corpus.join("memo.txt"))?)?[0];
        let gens = snapshot.coverage()?;
        let passages: Vec<(i64, String)> = snapshot
            .passages_for_file(file)?
            .into_iter()
            .map(|p| (p.id, p.text))
            .collect();
        (gens, passages)
    };
    assert!(!generations_before.is_empty());
    assert!(!passages_before.is_empty());

    // Second session: raise the threshold above the document's length (200).
    let second_embedder = Arc::new(CountingEmbedder::new());
    let raised = OcrRunConfig {
        text_threshold_chars_per_page: 200,
        ..OcrRunConfig::default()
    };
    {
        let engine = Engine::open_with_ocr_for_test(
            config(&test_dir),
            Arc::new(common::NoopEvents),
            Arc::clone(&second_embedder) as Arc<dyn TextEmbedder>,
            ocr_lane(raised),
        )?;
        assert_eq!(engine.ocr_config().text_threshold_chars_per_page, 200);
        wait_for_idle(&engine);
        engine.shutdown()?;
    }

    assert_eq!(
        second_embedder.calls(),
        0,
        "changing the OCR threshold must not re-embed any passage"
    );
    let (generations_after, passages_after) = {
        let store = open_store(&test_dir);
        let snapshot = store.read()?;
        let root = snapshot.list_roots()?.into_iter().next().unwrap();
        let file = snapshot
            .file_ids_under_path(&root.id, &std::fs::canonicalize(corpus.join("memo.txt"))?)?[0];
        let gens = snapshot.coverage()?;
        let passages: Vec<(i64, String)> = snapshot
            .passages_for_file(file)?
            .into_iter()
            .map(|p| (p.id, p.text))
            .collect();
        (gens, passages)
    };
    assert_eq!(
        generations_after.len(),
        generations_before.len(),
        "changing the threshold must create no generation"
    );
    assert_eq!(
        generations_after[0].generation, generations_before[0].generation,
        "active generation id must stay identical"
    );
    assert_eq!(
        passages_after, passages_before,
        "stored passages must not be rewritten"
    );
    Ok(())
}

/// The disk, if there is one, gets full while this engine reads the first page.
struct FillsTheDisk(CountingOcrEngine, Mutex<Option<Volume>>);

impl OcrEngine for FillsTheDisk {
    fn identity(&self) -> &OcrCapabilityIdentity {
        self.0.identity()
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        if let Some(volume) = self.1.lock().unwrap().take() {
            volume.fill();
        }
        self.0.recognize_page_detailed(image, cancel)
    }
}

// SPEC-0007-R33, SPEC-0009-R14: the disk is full when the OCR becomes ready, or gets
// full while a page is read. The scan is read when there is room, and nothing failed.
#[test]
fn a_scan_is_read_when_there_is_room() -> TestResult {
    for ready_too_late in [true, false] {
        let test_dir = TestDir::new("ocr-no-room")?;
        let corpus = test_dir.join("corpus");
        std::fs::create_dir_all(&corpus)?;
        std::fs::write(
            corpus.join("scanned.html"),
            "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
        )?;
        let volume = Volume::new();
        let stand_ins = StandIns {
            embedder: Some(Arc::new(CountingEmbedder::new())),
            ocr: Some(ocr_lane(OcrRunConfig::default())),
            volume: Some((Arc::new(volume.clone()), volume.hooks())),
            ..StandIns::default()
        };
        let engine = Engine::open_with_stand_ins_for_test(
            config(&test_dir),
            Arc::new(common::NoopEvents),
            stand_ins,
        )?;
        let root = engine.add_root(&corpus)?;
        engine.set_root_watching(&root.id, false)?;
        let ocr = CountingOcrEngine::new("transcribed scan text");
        let fills = (!ready_too_late).then(|| volume.clone());
        let ocr = Arc::new(FillsTheDisk(ocr, Mutex::new(fills)));
        let install = || engine.install_ocr_engine(Arc::clone(&ocr) as Arc<dyn OcrEngine>);
        let index = || {
            let report = engine.index_control().reconcile(ReconcileScope::All);
            assert_eq!(report.created, 1, "{report:?}");
        };
        if ready_too_late {
            index();
            wait_for_idle(&engine);
            volume.fill();
            assert_eq!(install()?, 0, "it is ready, and nothing is queued");
        } else {
            install()?;
            index();
        }
        let lanes = || engine.index_control().status().lanes;
        let full = Some(PauseReason::DiskFull);
        assert!(
            wait_until(|| lanes().map(|lane| lane.paused) == [full, full, None]),
            "{:?}",
            lanes()
        );
        let read = if ready_too_late { vec![] } else { vec![1] };
        assert_eq!(ocr.0.calls(), read);

        volume.make_room();
        let search = SearchRequest {
            query: "transcribed".into(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        };
        // The end of a search wakes the lanes, which look at the disk.
        let found = || {
            let found = engine.search(&search);
            found.is_ok_and(|found| found.hits.len() == 1)
        };
        assert!(wait_until(found), "{:?}", lanes());
        assert_eq!(ocr.0.calls(), [read, vec![1]].concat());
        wait_for_idle(&engine);
        assert_eq!(lanes().map(|lane| lane.failed), [0; 3]);
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0009-R14: a capability transition to `Ready` re-enqueues candidate
// files, with `JobTrigger::OcrBackfill` (SPEC-0007-R46), without re-extracting
// them.
#[test]
fn capability_becoming_ready_reenqueues_candidates_without_reextraction() -> TestResult {
    let test_dir = TestDir::new("ocr-r14-capability-ready")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("scanned.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;
    std::fs::write(
        corpus.join("notes.txt"),
        "Plain text document that already has a full text layer and never needs OCR.\n",
    )?;

    let embedder = Arc::new(CountingEmbedder::new());
    let lane = ocr_lane(OcrRunConfig::default());
    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        Arc::clone(&lane),
    )?;
    let events_rx = engine.index_control().subscribe();

    // First pass: no OCR engine installed yet (`PackAbsent`).
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);

    // Drain initial events.
    let mut initial_events = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        initial_events.push(event);
    }
    assert!(
        initial_events.iter().any(|event| matches!(
            event,
            IndexerEvent::JobFinished {
                lane: Lane::Semantic,
                outcome: JobOutcome::Skipped {
                    reason: JobErrorKind::ImageOnly
                },
                ocr: Some(summary),
            } if summary.outcome == OcrFileOutcome::ImageOnly
        )),
        "before the pack is ready, the scanned file settles as ImageOnly: {initial_events:?}"
    );

    // Capability transitions to Ready: install the fake OCR engine.
    let ocr_engine = Arc::new(CountingOcrEngine::new("recovered scan text"));
    let reenqueued = engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    assert_eq!(
        reenqueued, 1,
        "only the scanned candidate is re-enqueued, never the text file"
    );
    wait_for_idle(&engine);

    let mut ready_events = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        ready_events.push(event);
    }
    // No Fast-lane job ran on the capability transition (no re-extraction).
    assert!(
        !ready_events.iter().any(|event| matches!(
            event,
            IndexerEvent::JobFinished {
                lane: Lane::Fast,
                ..
            }
        )),
        "capability becoming ready must not re-extract files: {ready_events:?}"
    );
    assert!(
        ready_events.iter().any(|event| matches!(
            event,
            IndexerEvent::JobFinished {
                lane: Lane::Semantic,
                outcome: JobOutcome::Done { .. },
                ocr: Some(summary),
            } if summary.pages_ocrd == 1
                && summary.outcome == OcrFileOutcome::Ocred { pages: 1 }
        )),
        "the re-enqueued semantic job ran OCR and committed: {ready_events:?}; status={:?}; calls={:?}",
        engine.index_control().status(),
        ocr_engine.calls()
    );
    assert_eq!(ocr_engine.calls(), vec![1]);

    engine.shutdown()?;

    let store = open_store(&test_dir);
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.into_iter().next().unwrap();
    let scanned = snapshot.file_ids_under_path(
        &root.id,
        &std::fs::canonicalize(corpus.join("scanned.html"))?,
    )?[0];
    let passages = snapshot.passages_for_file(scanned)?;
    assert!(!passages.is_empty());
    let (prov_file, prov_pages) = snapshot.ocr_provenance(scanned)?;
    assert!(prov_file.is_some());
    assert_eq!(prov_pages.len(), 1);
    assert_eq!(
        prov_pages[0].stored_text.as_deref(),
        Some("recovered scan text page 1")
    );

    let generation = snapshot.text().unwrap().generation;
    let sem_job = snapshot
        .job_row(&root.id, "scanned.html", Lane::Semantic, generation)?
        .expect("semantic job row");
    assert_eq!(
        sem_job.trigger,
        JobTrigger::OcrBackfill,
        "re-enqueue used JobTrigger::OcrBackfill"
    );
    Ok(())
}

// SPEC-0002-R71, SPEC-0007-R52: a scan that is renamed before recognition is
// there still waits for it, and is recognized once.
#[test]
fn a_renamed_scan_still_waits_for_its_recognition() -> TestResult {
    let test_dir = TestDir::new("ocr-renamed-scan")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("scanned.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;

    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::new(CountingEmbedder::new()),
        ocr_lane(OcrRunConfig::default()),
    )?;
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);

    let root = engine.list_roots()?.into_iter().next().unwrap();
    engine.set_root_watching(&root.id, false)?;
    let folder = Path::new(&root.path);
    let (old, new) = (folder.join("scanned.html"), folder.join("sub/renamed.html"));
    std::fs::create_dir_all(folder.join("sub"))?;
    std::fs::rename(&old, &new)?;
    engine.submit_watch_events_for_test(
        &root.id,
        vec![
            TestWatchEvent::RenameFrom(old),
            TestWatchEvent::RenameTo(new),
        ],
    )?;
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(10)));
    wait_for_idle(&engine);

    let ocr_engine = Arc::new(CountingOcrEngine::new("recovered scan text"));
    let reenqueued = engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    assert_eq!(reenqueued, 1, "the renamed scan still waits");
    wait_for_idle(&engine);
    assert_eq!(ocr_engine.calls(), vec![1]);
    engine.shutdown()?;

    let store = open_store(&test_dir);
    let snapshot = store.read()?;
    let file = snapshot
        .file_id_by_rel_path(&root.id, "sub/renamed.html")?
        .expect("the renamed row");
    assert!(!snapshot.passages_for_file(file)?.is_empty());
    Ok(())
}

/// An embedder that stays in its call while the test holds `gate`. The
/// semantic lane takes one job at a time, so every later semantic job waits.
struct GatedEmbedder {
    inner: CountingEmbedder,
    gate: Mutex<()>,
    entered: AtomicUsize,
}

impl GatedEmbedder {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: CountingEmbedder::new(),
            gate: Mutex::new(()),
            entered: AtomicUsize::new(0),
        })
    }
}

impl TextEmbedder for GatedEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        self.inner.descriptor()
    }

    fn dimension(&self) -> u32 {
        self.inner.dimension()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.inner.embed_query(text)
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        drop(self.gate.lock());
        self.inner.embed_passages(passages, cancel)
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// What [`engine_in_its_first_embedding`] gives. The guard comes last, so that
/// it is dropped before the engine, whose shutdown waits for the lane.
type BusyEngine<'a> = (Engine, Root, IndexerEventReceiver, MutexGuard<'a, ()>);

/// An engine on a folder of one note, whose semantic lane is in the job of
/// that note. The receiver has the events from before that note.
fn engine_in_its_first_embedding<'a>(
    test_dir: &TestDir,
    embedder: &'a Arc<GatedEmbedder>,
) -> Result<BusyEngine<'a>, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let engine = Engine::open_with_ocr_for_test(
        config(test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(embedder) as Arc<dyn TextEmbedder>,
        ocr_lane(OcrRunConfig::default()),
    )?;
    // The folder is still empty: this call waits for the jobs it makes.
    engine.index_path(&corpus)?;
    let root = engine.list_roots()?.into_iter().next().unwrap();
    // The test hands in the changes itself. The watcher would report them a
    // second time, at any moment.
    engine.set_root_watching(&root.id, false)?;
    let events = engine.index_control().subscribe();
    let held = embedder.gate.lock().unwrap();
    let note = Path::new(&root.path).join("notes.txt");
    std::fs::write(
        &note,
        "Plain text document that keeps the semantic lane busy.\n",
    )?;
    engine.submit_watch_events_for_test(&root.id, vec![TestWatchEvent::Create(note)])?;
    assert!(wait_until(|| embedder.entered.load(Ordering::SeqCst) == 1));
    Ok((engine, root, events, held))
}

/// Wait until the watched changes are taken in and the fast lane is done.
fn wait_for_fast_lane(engine: &Engine) {
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(10)));
    let control = engine.index_control();
    assert!(wait_until(|| {
        control
            .status()
            .lanes
            .iter()
            .any(|lane| lane.lane == Lane::Fast && lane.pending == 0 && lane.in_flight == 0)
    }));
}

/// Rename on disk and tell the watcher.
fn rename_watched(engine: &Engine, root: &Root, from: &str, to: &str) -> TestResult {
    let folder = Path::new(&root.path);
    let (from, to) = (folder.join(from), folder.join(to));
    std::fs::rename(&from, &to)?;
    engine.submit_watch_events_for_test(
        &root.id,
        vec![
            TestWatchEvent::RenameFrom(from),
            TestWatchEvent::RenameTo(to),
        ],
    )?;
    Ok(())
}

// SPEC-0002-R71, SPEC-0007-R52: a rename while the semantic job of a scan still
// waits arms that job only. The reading had ended, so it keeps its record and
// does not run again.
#[test]
fn a_scan_renamed_before_its_semantic_job_keeps_its_record() -> TestResult {
    let test_dir = TestDir::new("ocr-renamed-while-waiting")?;
    let embedder = GatedEmbedder::new();
    let (engine, root, events, held) = engine_in_its_first_embedding(&test_dir, &embedder)?;
    let scan = Path::new(&root.path).join("scanned.html");
    std::fs::write(
        &scan,
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;
    engine.submit_watch_events_for_test(&root.id, vec![TestWatchEvent::Create(scan)])?;
    wait_for_fast_lane(&engine);

    rename_watched(&engine, &root, "scanned.html", "renamed.html")?;
    wait_for_fast_lane(&engine);
    drop(held);
    wait_for_idle(&engine);
    let readings = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|event| {
            matches!(
                event,
                IndexerEvent::JobFinished {
                    lane: Lane::Fast,
                    ..
                }
            )
        })
        .count();
    assert_eq!(readings, 2, "the note and the scan, each read once");

    let ocr_engine = Arc::new(CountingOcrEngine::new("recovered scan text"));
    let reenqueued = engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    assert_eq!(reenqueued, 1, "the renamed scan still waits");
    wait_for_idle(&engine);
    assert_eq!(ocr_engine.calls(), vec![1]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a file that changed before its folder was renamed is read
// again, although only its semantic job still waited.
#[test]
fn a_changed_file_in_a_renamed_folder_is_read_again() -> TestResult {
    let test_dir = TestDir::new("ocr-renamed-changed")?;
    let embedder = GatedEmbedder::new();
    let (engine, root, _events, held) = engine_in_its_first_embedding(&test_dir, &embedder)?;
    let folder = Path::new(&root.path).join("inbox");
    std::fs::create_dir_all(&folder)?;
    let note = folder.join("changed.txt");
    std::fs::write(
        &note,
        "The first wording of this note, long enough to keep.\n",
    )?;
    engine.submit_watch_events_for_test(&root.id, vec![TestWatchEvent::Create(note.clone())])?;
    wait_for_fast_lane(&engine);

    std::fs::write(
        &note,
        "The second wording of this note, which is a longer one.\n",
    )?;
    rename_watched(&engine, &root, "inbox", "archive")?;
    wait_for_fast_lane(&engine);
    drop(held);
    wait_for_idle(&engine);
    engine.shutdown()?;

    let store = open_store(&test_dir);
    let snapshot = store.read()?;
    let file = snapshot
        .file_id_by_rel_path(&root.id, "archive/changed.txt")?
        .expect("the renamed row");
    let text: Vec<String> = snapshot
        .passages_for_file(file)?
        .into_iter()
        .map(|passage| passage.text)
        .collect();
    assert!(text.concat().contains("second wording"), "{text:?}");
    Ok(())
}

// SPEC-0009-R28: OCR outcomes ride SPEC-0007's `IndexerEvent::JobFinished`
// through the single `EngineEvents` sink, with `ocr: None` for every job that
// ran no OCR step and no second event stream.
#[test]
fn ocr_outcomes_ride_indexer_events_without_a_second_stream() -> TestResult {
    let test_dir = TestDir::new("ocr-r28-events")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("plain.txt"),
        "Regular document with enough text to stay strictly above the OCR threshold.\n",
    )?;
    std::fs::write(
        corpus.join("scan.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;

    let recorder = Arc::new(RecordingEvents::default());
    let embedder = Arc::new(CountingEmbedder::new());
    let ocr_engine = Arc::new(CountingOcrEngine::new("SENTINEL_OCR_BODY"));
    let lane = ocr_lane(OcrRunConfig::default());
    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::clone(&recorder) as Arc<dyn seeky_engine::EngineEvents>,
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        Arc::clone(&lane),
    )?;
    engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    let events_rx = engine.index_control().subscribe();

    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    let mut indexer_events = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        indexer_events.push(event);
    }

    // Fast-lane jobs never carry an OCR summary.
    let fast_finished: Vec<_> = indexer_events
        .iter()
        .filter(|event| {
            matches!(
                event,
                IndexerEvent::JobFinished {
                    lane: Lane::Fast,
                    ..
                }
            )
        })
        .collect();
    assert!(!fast_finished.is_empty());
    assert!(
        fast_finished
            .iter()
            .all(|event| matches!(event, IndexerEvent::JobFinished { ocr: None, .. }))
    );

    // Semantic lane emits `ocr: None` for the text file and `ocr: Some(..)` for
    // the scanned file on the exact same `IndexerEvent::JobFinished` variant.
    let sem_without_ocr = indexer_events
        .iter()
        .filter(|event| {
            matches!(
                event,
                IndexerEvent::JobFinished {
                    lane: Lane::Semantic,
                    ocr: None,
                    ..
                }
            )
        })
        .count();
    let sem_with_ocr = indexer_events
        .iter()
        .filter(|event| {
            matches!(
                event,
                IndexerEvent::JobFinished {
                    lane: Lane::Semantic,
                    outcome: JobOutcome::Done { .. },
                    ocr: Some(summary),
                } if summary.pages_total == 1
                    && summary.pages_ocrd == 1
                    && summary.pages_skipped == 0
                    && summary.outcome == OcrFileOutcome::Ocred { pages: 1 }
            )
        })
        .count();
    assert_eq!(sem_without_ocr, 1, "plain.txt ran no OCR step");
    assert_eq!(sem_with_ocr, 1, "scan.html reported its OCR summary");

    // No event payload leaks transcribed text, file names, or paths.
    for event in &indexer_events {
        let rendered = format!("{event:?}");
        assert!(!rendered.contains("SENTINEL_OCR_BODY"), "{rendered}");
        assert!(!rendered.contains("scan.html"), "{rendered}");
        assert!(!rendered.contains("plain.txt"), "{rendered}");
    }

    // The single `EngineEvents` sink received progress/health updates.
    assert!(
        !recorder.progress.lock().unwrap().is_empty()
            || !recorder.health.lock().unwrap().is_empty(),
        "progress/health rode the existing EngineEvents sink"
    );
    Ok(())
}

/// A text corpus file's name.
fn text_name(index: usize) -> String {
    format!("text-{index:03}.txt")
}

/// A scanned, image-only file's name.
fn scan_name(index: usize) -> String {
    format!("scan-{index:02}.html")
}

/// A text file's body: above the 40-character OCR candidate threshold, and
/// different from every other file's.
fn text_body(index: usize) -> String {
    format!(
        "Documento sintético número {index} com texto extraível bem acima do limite de quarenta \
         caracteres por página que marca um candidato a OCR.\n"
    )
}

/// A document with no text layer at all: one image and nothing else.
const SCAN_BODY: &str = "<html><body><img src=\"scan.png\" alt=\"\"></body></html>";

/// The semantic `JobFinished` events, in the order the engine emitted them, as
/// whether each job ran an OCR step.
fn semantic_finish_order(events: &[IndexerEvent]) -> Vec<bool> {
    events
        .iter()
        .filter_map(|event| match event {
            IndexerEvent::JobFinished {
                lane: Lane::Semantic,
                ocr,
                ..
            } => Some(ocr.is_some()),
            _ => None,
        })
        .collect()
}

// SPEC-0007-R46, SPEC-0009-R14: a restart that installs OCR with both a text
// backlog and an OCR backfill pending embeds the text files first and OCRs the
// image-only files afterwards.
//
// The earlier session enumerated the corpus with no OCR pack, so the scans
// settled `image_only` and the text files were embedded. The restart then finds
// what the field log showed: 100 text files pending at `BulkScan`, and a
// capability transition that re-enqueues the 20 scans at `OcrBackfill`
// (SPEC-0009-R31). The store is left paused (`index.paused`, the same user
// setting `IndexControl::set_mode` persists) so no lane claims anything before
// the transition, and the event stream, not a clock, says in which order the
// semantic jobs finished.
#[test]
fn startup_with_text_and_ocr_backlog_embeds_text_files_first_before_ocr() -> TestResult {
    const TEXT_FILES: usize = 100;
    const SCAN_FILES: usize = 20;

    let test_dir = TestDir::new("ocr-restart-order")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for index in 0..TEXT_FILES {
        std::fs::write(corpus.join(text_name(index)), text_body(index))?;
    }
    for index in 0..SCAN_FILES {
        std::fs::write(corpus.join(scan_name(index)), SCAN_BODY)?;
    }

    // The earlier session: every text file embedded, the scans skipped for
    // want of a pack, so both kinds of file carry what a re-OCR candidate and
    // a pending text job need.
    {
        let engine = Engine::open_with_ocr_for_test(
            config(&test_dir),
            Arc::new(common::NoopEvents),
            Arc::new(CountingEmbedder::new()) as Arc<dyn TextEmbedder>,
            ocr_lane(OcrRunConfig::default()),
        )?;
        engine.index_path(&corpus)?;
        wait_for_idle(&engine);
        engine.shutdown()?;
    }

    let (root_id, generation) = {
        let store = open_store(&test_dir);
        let snapshot = store.read()?;
        let root = snapshot.list_roots()?.into_iter().next().unwrap();
        for index in 0..SCAN_FILES {
            let job = snapshot
                .job_row(&root.id, &scan_name(index), Lane::Fast, GenerationId(0))?
                .expect("a fast job row per scanned file");
            assert_eq!(
                job.last_error,
                Some(JobErrorKind::ImageOnly),
                "the earlier session settled {} as image-only",
                scan_name(index)
            );
        }
        let generation = snapshot
            .text()
            .expect("the earlier session built a text generation")
            .generation;
        (root.id, generation)
    };

    // The restart's durable state: 100 text files pending at `BulkScan`, and
    // the indexer paused, as the user left it.
    {
        let store = open_store(&test_dir);
        let now = now_ms();
        let jobs: Vec<NewJob> = (0..TEXT_FILES)
            .map(|index| NewJob {
                root_id: root_id.clone(),
                rel_path: RelPath(text_name(index)),
                lane: Lane::Semantic,
                trigger: JobTrigger::BulkScan,
                priority: band_for_change(JobTrigger::BulkScan, now, None, None),
                generation,
                enqueued_at_ms: now,
            })
            .collect();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(jobs))?
            .wait()?;
        store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                "index.paused".to_string(),
                "1".to_string(),
            )]))?
            .wait()?;
        let snapshot = store.read()?;
        let pending = (0..TEXT_FILES)
            .filter(|index| {
                snapshot
                    .job_row(&root_id, &text_name(*index), Lane::Semantic, generation)
                    .ok()
                    .flatten()
                    .is_some_and(|job| job.state == JobState::Pending)
            })
            .count();
        assert_eq!(
            pending, TEXT_FILES,
            "the restart starts with every text file pending"
        );
        // A clean stop: after a kill the install would wait for the page check
        // (SPEC-0007-R64).
        drop(snapshot);
        store.shutdown()?;
    }

    // The restart. It opens paused, so the install meets the whole text
    // backlog and nothing else has run.
    let embedder = Arc::new(CountingEmbedder::new());
    let ocr_engine = Arc::new(CountingOcrEngine::new("transcribed scan text"));
    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        ocr_lane(OcrRunConfig::default()),
    )?;
    assert_eq!(
        engine.index_control().mode().mode,
        GovernorMode::Paused,
        "the restart honours the persisted pause"
    );
    let events_rx = engine.index_control().subscribe();

    let reenqueued = engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    assert_eq!(
        reenqueued, SCAN_FILES,
        "the install re-enqueues the OCR backlog only"
    );
    let semantic = engine
        .index_control()
        .status()
        .lanes
        .into_iter()
        .find(|lane| lane.lane == Lane::Semantic)
        .expect("a semantic lane");
    assert_eq!(
        semantic.pending,
        (TEXT_FILES + SCAN_FILES) as u64,
        "both backlogs are pending together before either lane starts"
    );
    assert_eq!(semantic.in_flight, 0, "paused means nothing was claimed");

    engine.index_control().set_mode(GovernorMode::Default)?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    let mut events = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        events.push(event);
    }
    let order = semantic_finish_order(&events);
    assert_eq!(
        order.len(),
        TEXT_FILES + SCAN_FILES,
        "every semantic job reported finishing: {events:?}"
    );
    let first_ocr = order
        .iter()
        .position(|ocr| *ocr)
        .unwrap_or_else(|| panic!("no OCR job ran: {events:?}"));
    assert_eq!(
        first_ocr, TEXT_FILES,
        "the {TEXT_FILES} text files finish first, then the OCR jobs: {order:?}"
    );
    assert!(
        order[first_ocr..].iter().all(|ocr| *ocr),
        "no text job finishes after the OCR backfill starts: {order:?}"
    );
    assert_eq!(
        ocr_engine.calls().len(),
        SCAN_FILES,
        "each image-only file was OCR'd once, after the text drained"
    );

    // The backlogs kept their own triggers: the OCR rows are `OcrBackfill`,
    // the text rows `BulkScan`, and both completed.
    let store = open_store(&test_dir);
    let snapshot = store.read()?;
    for index in 0..SCAN_FILES {
        let job = snapshot
            .job_row(&root_id, &scan_name(index), Lane::Semantic, generation)?
            .expect("a semantic job row per scanned file");
        assert_eq!(job.trigger, JobTrigger::OcrBackfill, "{}", scan_name(index));
        assert_eq!(job.state, JobState::Done, "{}", scan_name(index));
    }
    for index in [0, TEXT_FILES - 1] {
        let job = snapshot
            .job_row(&root_id, &text_name(index), Lane::Semantic, generation)?
            .expect("a semantic job row per text file");
        assert_eq!(job.trigger, JobTrigger::BulkScan, "{}", text_name(index));
        assert_eq!(job.state, JobState::Done, "{}", text_name(index));
    }
    Ok(())
}

#[test]
fn watcher_added_multipage_pdf_resumes_without_rerendering_committed_pages() -> TestResult {
    struct CountingRasterizer {
        pages: u32,
        renders: Arc<Mutex<Vec<u32>>>,
    }
    impl PageRasterizer for CountingRasterizer {
        fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
            self.renders.lock().unwrap().push(page);
            PageImage::new(
                page,
                1,
                1,
                vec![u8::try_from(page).unwrap_or(1), 17, 42],
                request.dpi,
                request.preprocessing_version,
            )
        }
        fn page_count(&self) -> Result<u32, RasterError> {
            Ok(self.pages)
        }
    }
    struct CountingRasterizers {
        pages: u32,
        renders: Arc<Mutex<Vec<u32>>>,
    }
    impl OcrRasterizers for CountingRasterizers {
        fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
            Ok((
                Arc::new(CountingRasterizer {
                    pages: self.pages,
                    renders: Arc::clone(&self.renders),
                }),
                self.pages,
            ))
        }
    }

    let test_dir = TestDir::new("watcher-ocr-resume")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("scanned.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;

    // Session 1: establish the root, active text generation, and Fast ImageOnly row.
    {
        let embedder = Arc::new(CountingEmbedder::new());
        let engine = Engine::open_with_ocr_for_test(
            config(&test_dir),
            Arc::new(common::NoopEvents),
            Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
            ocr_lane(OcrRunConfig::default()),
        )?;
        engine.index_path(&corpus)?;
        wait_for_idle(&engine);
        engine.shutdown()?;
    }

    // Enqueue a Watcher-triggered semantic job (same trigger as a newly added
    // scanned PDF arriving via filesystem watcher).
    {
        let store = open_store(&test_dir);
        let root_id = store.read()?.list_roots()?[0].id.clone();
        let generation = store.read()?.text().expect("text generation").generation;
        let now = now_ms();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![NewJob {
                root_id,
                rel_path: RelPath("scanned.html".into()),
                lane: Lane::Semantic,
                trigger: JobTrigger::Watcher,
                priority: band_for_change(JobTrigger::Watcher, now, None, None),
                generation,
                enqueued_at_ms: now,
            }]))?
            .wait()?;
        store.shutdown()?;
    }

    let renders = Arc::new(Mutex::new(Vec::new()));
    let ocr_engine = Arc::new(CountingOcrEngine::new("transcribed page text"));
    let embedder = Arc::new(CountingEmbedder::new());
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig {
            max_pages_per_pass: 1,
            ..OcrRunConfig::default()
        },
        Arc::new(CountingRasterizers {
            pages: 4,
            renders: Arc::clone(&renders),
        }),
        Arc::new(FakeClock::new(now_ms())),
        Arc::new(NoPressure(AtomicBool::new(false))),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    lane.install(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>);

    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        lane,
    )?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    let rendered_pages = renders.lock().unwrap().clone();
    assert_eq!(
        rendered_pages,
        vec![1, 2, 3, 4],
        "watcher-added multi-page PDF must render each page once across resumed passes, not O(N^2)"
    );
    Ok(())
}

// SPEC-0009-R20: modifying a scanned document on disk preserves ocr_files and
// ocr_pages across the fast-lane metadata update so unchanged pages reuse
// stored OCR text without re-calling the OCR engine.
#[test]
fn modified_scanned_pdf_reuses_unchanged_ocr_pages() -> TestResult {
    struct VersionedRasterizer {
        version: Arc<AtomicUsize>,
    }
    impl PageRasterizer for VersionedRasterizer {
        fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
            let v = self.version.load(Ordering::SeqCst);
            // Page 1 pixels stay identical across v1 and v2; page 2 changes in v2.
            let byte = if page == 2 && v >= 2 {
                99
            } else {
                u8::try_from(page).unwrap_or(1)
            };
            PageImage::new(
                page,
                1,
                1,
                vec![byte, 17, 42],
                request.dpi,
                request.preprocessing_version,
            )
        }
        fn page_count(&self) -> Result<u32, RasterError> {
            Ok(2)
        }
    }
    struct VersionedRasterizers {
        version: Arc<AtomicUsize>,
    }
    impl OcrRasterizers for VersionedRasterizers {
        fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
            Ok((
                Arc::new(VersionedRasterizer {
                    version: Arc::clone(&self.version),
                }),
                2,
            ))
        }
    }

    let test_dir = TestDir::new("modified-scanned-reuse")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let scan_path = corpus.join("scanned.html");
    std::fs::write(
        &scan_path,
        "<html><body><img src=\"v1.png\" alt=\"\"></body></html>",
    )?;

    let version = Arc::new(AtomicUsize::new(1));
    let ocr_engine = Arc::new(CountingOcrEngine::new("transcribed scan text"));
    let embedder = Arc::new(CountingEmbedder::new());
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(VersionedRasterizers {
            version: Arc::clone(&version),
        }),
        Arc::new(FakeClock::new(now_ms())),
        Arc::new(NoPressure(AtomicBool::new(false))),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    lane.install(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>);

    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        lane,
    )?;
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    assert_eq!(
        ocr_engine.calls(),
        vec![1, 2],
        "initial pass OCRs both pages"
    );

    // Modify the scanned file on disk (different size so fast-lane sees a new
    // FileSignature) and bump raster version so only page 2's pixels changed.
    version.store(2, Ordering::SeqCst);
    std::fs::write(
        &scan_path,
        "<html><body><img src=\"v2-modified-longer.png\" alt=\"\"></body></html>",
    )?;
    let handle = engine
        .index_control()
        .reindex(seeky_core::ReindexScope::All)?;
    let _ = handle.wait();
    wait_for_idle(&engine);
    engine.shutdown()?;

    assert_eq!(
        ocr_engine.calls(),
        vec![1, 2, 99],
        "SPEC-0009-R20: modified scanned doc must reuse unchanged page 1 and only re-OCR changed page 2"
    );
    Ok(())
}

/// Scans of two pages on a disk that can go away. A page shows its version and number.
struct ScansOnADisk {
    folder: PathBuf,
    away: PathBuf,
    version: AtomicU8,
    leaves: AtomicBool,
}

struct OneVersion(u8);

impl PageRasterizer for OneVersion {
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        let shows = self.0 * 10 + u8::try_from(page).unwrap();
        let (dpi, version) = (request.dpi, request.preprocessing_version);
        PageImage::new(page, 1, 1, vec![shows, 17, 42], dpi, version)
    }

    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(2)
    }
}

impl OcrRasterizers for ScansOnADisk {
    fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        if self.leaves.swap(false, Ordering::SeqCst) {
            std::fs::rename(&self.folder, &self.away).unwrap();
            return Err(RasterError::Unreadable(std::io::ErrorKind::NotFound));
        }
        let version = self.version.load(Ordering::SeqCst);
        Ok((Arc::new(OneVersion(version)), 2))
    }
}

// SPEC-0007-R75: a scan whose disk goes away before its turn is read when the disk is
// back, by a reconcile and by a manual reindex. One that changed gets the text of its
// new pages and not the one that it had (SPEC-0009-R20).
#[test]
fn a_scan_is_read_when_its_disk_is_back() -> TestResult {
    for by_hand in [false, true] {
        let test_dir = TestDir::new("ocr-disk-away")?;
        let folder = test_dir.join("corpus");
        std::fs::create_dir_all(&folder)?;
        let disk = Arc::new(ScansOnADisk {
            folder: folder.clone(),
            away: test_dir.join("away"),
            version: AtomicU8::new(0),
            leaves: AtomicBool::new(false),
        });
        let ocr_engine = Arc::new(CountingOcrEngine::new("transcribed scan text"));
        let lane = Arc::new(OcrLane::production(
            OcrRunConfig::default(),
            Arc::clone(&disk) as Arc<dyn OcrRasterizers>,
            Arc::new(FakeClock::new(now_ms())),
            Arc::new(NoPressure(AtomicBool::new(false))),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        ));
        lane.install(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>);
        let engine = Engine::open_with_ocr_for_test(
            config(&test_dir),
            Arc::new(common::NoopEvents),
            Arc::new(CountingEmbedder::new()),
            lane,
        )?;
        let root = engine.add_root(&folder)?;
        engine.set_root_watching(&root.id, false)?;
        let control = engine.index_control();
        let reindex = || control.reindex(ReindexScope::All).unwrap().wait();
        let walk = || {
            if by_hand {
                let summary = reindex();
                assert_eq!(summary.errors, 0, "{summary:?}");
            } else {
                let report = control.reconcile(ReconcileScope::All);
                assert!(report.failed.is_none(), "{report:?}");
                wait_for_idle(&engine);
            }
        };

        let mut read = Vec::new();
        for version in [1, 2] {
            let image = "v".repeat(usize::from(version));
            std::fs::write(
                folder.join("scanned.html"),
                format!("<html><body><img src=\"{image}.png\" alt=\"\"></body></html>"),
            )?;
            disk.version.store(version, Ordering::SeqCst);
            disk.leaves.store(true, Ordering::SeqCst);
            reindex();
            assert_eq!(ocr_engine.calls(), read, "the disk is away");

            std::fs::rename(&disk.away, &folder)?;
            walk();
            read.extend([1, 2].map(|page| u32::from(version) * 10 + page));
            assert_eq!(ocr_engine.calls(), read, "the disk is back");
        }
        walk();
        assert_eq!(ocr_engine.calls(), read, "what is known is not asked again");
        engine.shutdown()?;

        let store = open_store(&test_dir);
        let snapshot = store.read()?;
        let file = snapshot.file_id_by_rel_path(&root.id, "scanned.html")?;
        let texts: Vec<String> = snapshot
            .passages_for_file(file.ok_or("the scan")?)?
            .into_iter()
            .map(|passage| passage.text)
            .collect();
        assert_eq!(
            texts,
            [
                "transcribed scan text page 21",
                "transcribed scan text page 22"
            ]
        );
    }
    Ok(())
}

// Regression: an image-only HTML file cannot be rasterized by `PdfiumPages`, so
// activating OCR on startup (or reloading it) must not re-enqueue it in a loop.
#[test]
fn unsupported_image_only_html_is_not_reenqueued_on_ocr_activation() -> common::TestResult {
    let test_dir = TestDir::new("ocr-unsupported-html-no-loop")?;
    let corpus = test_dir.0.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("image-only.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;

    let ocr_engine = Arc::new(CountingOcrEngine::new("should never run"));
    let embedder = Arc::new(CountingEmbedder::new());
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(seeky_engine::indexing::PdfiumPages::new(Some(
            std::path::PathBuf::from("pdfium.dll"),
        ))),
        Arc::new(FakeClock::new(now_ms())),
        Arc::new(NoPressure(AtomicBool::new(false))),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));

    let engine = Engine::open_with_ocr_for_test(
        config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
        lane,
    )?;
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);

    let first_reenqueue =
        engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    wait_for_idle(&engine);
    let second_reenqueue =
        engine.install_ocr_engine(Arc::clone(&ocr_engine) as Arc<dyn OcrEngine>)?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    assert_eq!(
        first_reenqueue, 0,
        "non-PDF image-only HTML must not be enqueued for PDFium OCR"
    );
    assert_eq!(
        second_reenqueue, 0,
        "repeated OCR activation must not re-enqueue non-PDF image-only HTML"
    );
    assert!(ocr_engine.calls().is_empty());
    Ok(())
}

/// A picture-only document whose recognized text stands in its source. The
/// extractor reads no text from a comment, so only the OCR step sees it.
fn scan_of(text: &str) -> String {
    format!("<html><body><img src=\"scan.png\" alt=\"\"><!--{text}--></body></html>")
}

/// A one-page renderer whose raster carries the bytes of that text.
struct SourceRasterizer(Vec<u8>);

impl PageRasterizer for SourceRasterizer {
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        let mut bytes = self.0.clone();
        bytes.resize(bytes.len().div_ceil(3) * 3, b' ');
        let width = u32::try_from(bytes.len() / 3).unwrap();
        PageImage::new(
            page,
            width,
            1,
            bytes,
            request.dpi,
            request.preprocessing_version,
        )
    }

    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(1)
    }
}

struct SourceRasterizers;

impl OcrRasterizers for SourceRasterizers {
    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        let source =
            std::fs::read_to_string(path).map_err(|error| RasterError::Unreadable(error.kind()))?;
        let text = source
            .split_once("<!--")
            .and_then(|(_, rest)| rest.split_once("-->"))
            .ok_or(RasterError::Render)?
            .0;
        Ok((Arc::new(SourceRasterizer(text.as_bytes().to_vec())), 1))
    }
}

/// Reads the text that [`SourceRasterizer`] put into the raster.
struct SourceOcrEngine(OcrCapabilityIdentity);

impl OcrEngine for SourceOcrEngine {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.0
    }

    fn supported_languages(&self) -> &[String] {
        &[]
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        let ImageInput::Rgb8 { bytes, .. } = image else {
            return Err(InferError::Cancelled);
        };
        let text = String::from_utf8_lossy(bytes).trim_end().to_string();
        Ok(OcrPageText {
            text: text.clone(),
            lines: vec![OcrLine {
                text,
                confidence: Some(0.95),
            }],
            mean_confidence: Some(0.95),
            stage_timings: None,
        })
    }
}

/// An engine that has recognized every scan of `corpus`.
fn engine_with_scans(test_dir: &TestDir, corpus: &Path) -> Engine {
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(SourceRasterizers),
        Arc::new(FakeClock::new(1_000)),
        Arc::new(NoPressure(AtomicBool::new(false))),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    let engine = Engine::open_with_ocr_for_test(
        config(test_dir),
        Arc::new(common::NoopEvents),
        Arc::new(CountingEmbedder::new()),
        lane,
    )
    .unwrap();
    engine
        .install_ocr_engine(Arc::new(SourceOcrEngine(OcrCapabilityIdentity::Asset {
            asset_id: "fake-ocr-source".into(),
            revision: "rev-1".into(),
        })))
        .unwrap();
    engine.index_path(corpus).unwrap();
    wait_for_idle(&engine);
    engine
}

/// The stored identity of one indexed file; empty when it has none.
fn identity_of(store: &Store, path: &Path) -> Vec<u8> {
    let path = std::fs::canonicalize(path).unwrap();
    store
        .read()
        .unwrap()
        .file_integrity(&path.to_string_lossy())
        .unwrap()
        .expect("the file row")
        .content_hash
}

// SPEC-0006-R71
#[test]
fn two_scans_with_different_text_are_two_results() -> TestResult {
    let test_dir = TestDir::new("ocr-r71-two-scans")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let energy = scan_of("fatura de energia do mes de maio");
    std::fs::write(corpus.join("energia.html"), &energy)?;
    std::fs::write(corpus.join("copia.html"), &energy)?;
    std::fs::write(
        corpus.join("agua.html"),
        scan_of("fatura de agua do mes de junho"),
    )?;
    let engine = engine_with_scans(&test_dir, &corpus);

    let found: Vec<String> = engine
        .search(&SearchRequest {
            query: "fatura".to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })?
        .hits
        .into_iter()
        .map(|hit| hit.title)
        .collect();
    assert_eq!(found.len(), 2, "one hit per text: {found:?}");
    assert!(found.iter().any(|title| title == "agua"), "{found:?}");

    engine.shutdown()?;

    let store = open_store(&test_dir);
    let energy = identity_of(&store, &corpus.join("energia.html"));
    assert_eq!(energy.len(), 32);
    assert_eq!(
        identity_of(&store, &corpus.join("copia.html")),
        energy,
        "a true copy of a scan is the same file to a search"
    );
    assert_ne!(identity_of(&store, &corpus.join("agua.html")), energy);
    Ok(())
}

// SPEC-0006-R71
#[test]
fn a_new_date_keeps_the_identity_of_a_scan() -> TestResult {
    let test_dir = TestDir::new("ocr-r71-new-date")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let path = corpus.join("energia.html");
    std::fs::write(&path, scan_of("fatura de energia do mes de maio"))?;
    let other = corpus.join("agua.html");
    std::fs::write(&other, scan_of("fatura de agua do mes de junho"))?;
    let indexed = || -> (Vec<u8>, seeky_core::FileSignature) {
        engine_with_scans(&test_dir, &corpus).shutdown().unwrap();
        let store = open_store(&test_dir);
        let signature = store
            .read()
            .unwrap()
            .document_signature(&std::fs::canonicalize(&path).unwrap())
            .unwrap()
            .expect("the signature");
        assert_ne!(
            identity_of(&store, &path),
            identity_of(&store, &other),
            "the identity is of the recognized text"
        );
        (identity_of(&store, &path), signature)
    };
    let (before, old_signature) = indexed();
    assert_eq!(before.len(), 32);

    let file = std::fs::OpenOptions::new().write(true).open(&path)?;
    file.set_times(
        std::fs::FileTimes::new()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000)),
    )?;
    drop(file);
    let (after, new_signature) = indexed();

    assert_ne!(new_signature, old_signature, "the file was read again");
    assert_eq!(after, before);
    Ok(())
}

// SPEC-0006-R71: the open of an older index starts the one-time repair.
#[test]
fn an_open_repairs_the_identities_of_an_older_index() -> TestResult {
    let test_dir = TestDir::new("ocr-r71-open")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let corpus = std::fs::canonicalize(&corpus)?;
    let store = open_store(&test_dir);
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: corpus.to_string_lossy().into_owned(),
        })?
        .wait()?;
    let root_id = store.read()?.list_roots()?[0].id.clone();
    let names = ["energia.txt", "agua.txt"];
    for name in names {
        let path = corpus.join(name);
        std::fs::write(&path, name)?;
        let signature = seeky_core::FileSignature::from_metadata(&std::fs::metadata(&path)?);
        // Passages beside an empty content: the row of a scan as older versions
        // wrote it, with the hash of the empty text.
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: seeky_store::FileRecord {
                    root_id: root_id.clone(),
                    path,
                    title: name.to_string(),
                    ext: "txt".to_string(),
                    size: signature.size,
                    modified: signature.modified_ns / 1_000_000_000,
                    modified_ns: signature.modified_ns,
                    file_key: None,
                    language: None,
                    doc_context: None,
                    lossy_replacements: 0,
                    extract_recipe: None,
                    content: String::new(),
                },
                passages: vec![seeky_store::PassageRecord {
                    ordinal: 0,
                    text: name.to_string(),
                    page: None,
                    start: 0,
                    end: 1,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                }],
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    let old = identity_of(&store, &corpus.join(names[0]));
    assert_eq!(old, identity_of(&store, &corpus.join(names[1])));
    store.shutdown()?;

    let engine = Engine::open_lexical_for_test(config(&test_dir), Arc::new(common::NoopEvents))?;
    assert!(engine.wait_for_backfills_for_test(Duration::from_secs(30)));
    engine.shutdown()?;

    let store = open_store(&test_dir);
    let first = identity_of(&store, &corpus.join(names[0]));
    assert_eq!(first.len(), 32);
    assert_ne!(first, old);
    assert_ne!(first, identity_of(&store, &corpus.join(names[1])));
    Ok(())
}

/// A scan in HTML with one picture for each page; the name of a picture is what its page
/// shows. Names have three letters, one for each colour of the one-pixel page.
fn write_scan(path: &Path, pages: &[&str]) -> std::io::Result<()> {
    let images: String = pages
        .iter()
        .map(|page| format!("<img src=\"{page}.png\" alt=\"\">"))
        .collect();
    std::fs::write(path, format!("<html><body>{images}</body></html>"))
}

/// A later time of change, so that a walk sees the file also when its size stays.
fn touch(path: &Path) -> std::io::Result<()> {
    let later = std::time::SystemTime::now() + Duration::from_secs(120);
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(later)
}

/// Reads the pages of a scan from its HTML. A file that says `no-reader` cannot be
/// opened.
struct PagesFromFile {
    on_render: OnRender,
    /// The library that reads pages does not load while this is set.
    no_library: Arc<AtomicBool>,
}

/// Called before a page is rendered.
type OnRender = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

impl OcrRasterizers for PagesFromFile {
    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        let html =
            std::fs::read_to_string(path).map_err(|error| RasterError::Unreadable(error.kind()))?;
        if self.no_library.load(Ordering::SeqCst) {
            return Err(RasterError::NoReader);
        }
        if html.contains("no-reader") {
            return Err(RasterError::Render);
        }
        let pages: Vec<String> = html
            .split("src=\"")
            .skip(1)
            .filter_map(|rest| rest.split_once(".png").map(|(name, _)| name.to_owned()))
            .collect();
        let count = u32::try_from(pages.len()).unwrap();
        let pages = NamedPages {
            pages,
            on_render: Arc::clone(&self.on_render),
        };
        Ok((Arc::new(pages), count))
    }
}

struct NamedPages {
    pages: Vec<String>,
    on_render: OnRender,
}

impl PageRasterizer for NamedPages {
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        if let Some(on_render) = self.on_render.lock().unwrap().as_ref() {
            on_render();
        }
        let shows = self
            .pages
            .get(usize::try_from(page).unwrap() - 1)
            .ok_or(RasterError::Render)?;
        let (dpi, version) = (request.dpi, request.preprocessing_version);
        PageImage::new(page, 1, 1, shows.as_bytes().to_vec(), dpi, version)
    }

    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(u32::try_from(self.pages.len()).unwrap())
    }
}

type OnPage = Box<dyn Fn(&str) + Send>;

/// Reads the name that a page shows, and keeps the names in the order of the calls.
struct ReadsNames {
    identity: OcrCapabilityIdentity,
    calls: Mutex<Vec<String>>,
    on_page: Mutex<Option<OnPage>>,
}

impl ReadsNames {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "reads-names".into(),
                revision: "rev-1".into(),
            },
            calls: Mutex::new(Vec::new()),
            on_page: Mutex::new(None),
        })
    }

    fn calls(&self) -> Vec<String> {
        let mut calls = self.calls.lock().unwrap().clone();
        calls.sort();
        calls
    }
}

impl OcrEngine for ReadsNames {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn supported_languages(&self) -> &[String] {
        &[]
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        let ImageInput::Rgb8 { bytes, .. } = image else {
            return Err(InferError::Cancelled);
        };
        let shows = String::from_utf8_lossy(bytes).into_owned();
        self.calls.lock().unwrap().push(shows.clone());
        if let Some(on_page) = self.on_page.lock().unwrap().as_ref() {
            on_page(&shows);
        }
        Ok(OcrPageText {
            text: format!("shows {shows}"),
            lines: Vec::new(),
            mean_confidence: Some(0.95),
            stage_timings: None,
        })
    }
}

/// A folder of scans whose only root is walked by hand, so that nothing runs unasked.
struct Scans {
    test_dir: TestDir,
    folder: PathBuf,
    ocr: Arc<ReadsNames>,
    on_render: OnRender,
    no_library: Arc<AtomicBool>,
}

impl Scans {
    fn new(name: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let test_dir = TestDir::new(name)?;
        let folder = test_dir.join("corpus");
        std::fs::create_dir_all(&folder)?;
        Ok(Self {
            test_dir,
            folder,
            ocr: ReadsNames::new(),
            on_render: OnRender::default(),
            no_library: Arc::default(),
        })
    }

    fn scan(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    fn lane(&self, ready: bool) -> Arc<OcrLane> {
        let lane = Arc::new(OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(PagesFromFile {
                on_render: Arc::clone(&self.on_render),
                no_library: Arc::clone(&self.no_library),
            }),
            Arc::new(FakeClock::new(now_ms())),
            Arc::new(NoPressure(AtomicBool::new(false))),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        ));
        if ready {
            lane.install(Arc::clone(&self.ocr) as Arc<dyn OcrEngine>);
        }
        lane
    }

    fn open(&self, stand_ins: StandIns) -> Result<Engine, Box<dyn std::error::Error>> {
        Ok(Engine::open_with_stand_ins_for_test(
            config(&self.test_dir),
            Arc::new(common::NoopEvents),
            StandIns {
                embedder: Some(Arc::new(CountingEmbedder::new())),
                ..stand_ins
            },
        )?)
    }

    fn open_reading(&self) -> Result<Engine, Box<dyn std::error::Error>> {
        self.open(StandIns {
            ocr: Some(self.lane(true)),
            ..StandIns::default()
        })
    }

    /// The first walk: the folder becomes a root and is read.
    fn index(&self, engine: &Engine) -> TestResult {
        let root = engine.add_root(&self.folder)?;
        engine.set_root_watching(&root.id, false)?;
        walk(engine);
        Ok(())
    }

    /// Rename a file, as the watcher reports it. A walk knows a renamed file only on
    /// Unix.
    fn rename(&self, engine: &Engine, root_id: &str, from: &str, to: &str) -> TestResult {
        std::fs::rename(self.scan(from), self.scan(to))?;
        engine.submit_index_change_for_test(FileChangeEvent {
            root_id: root_id.to_owned(),
            rel_path: RelPath(to.into()),
            kind: ChangeKind::Renamed {
                from: RelPath(from.into()),
            },
            observed_at_ms: now_ms(),
            file_key: None,
        });
        assert!(engine.wait_for_changes_for_test(LIMIT));
        assert!(fast_lane_done(engine));
        Ok(())
    }

    /// The text of each page of a file, from a closed index.
    fn texts(&self, name: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let snapshot = open_store(&self.test_dir).read()?;
        let root = snapshot.list_roots()?.into_iter().next().ok_or("a root")?;
        let file = snapshot
            .file_id_by_rel_path(&root.id, name)?
            .ok_or("the file")?;
        Ok(snapshot
            .passages_for_file(file)?
            .into_iter()
            .map(|passage| passage.text)
            .collect())
    }
}

fn walk(engine: &Engine) {
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_none(), "{report:?}");
    wait_for_idle(engine);
}

// SPEC-0009-R14, R40: a scan that changes while OCR is off loses the text of its changed
// page and gets it when OCR is back. One that was only touched keeps its text.
#[test]
fn a_scan_that_changes_while_ocr_is_off_loses_its_old_text_and_is_read_later() -> TestResult {
    let scans = Scans::new("ocr-changes-while-off")?;
    write_scan(&scans.scan("changed.html"), &["one", "two"])?;
    write_scan(&scans.scan("touched.html"), &["six"])?;
    let engine = scans.open_reading()?;
    scans.index(&engine)?;
    assert_eq!(scans.ocr.calls(), ["one", "six", "two"]);

    engine.set_ocr_enabled(false)?;
    write_scan(&scans.scan("changed.html"), &["one", "new"])?;
    touch(&scans.scan("changed.html"))?;
    touch(&scans.scan("touched.html"))?;
    walk(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("changed.html")?, ["shows one"]);
    assert_eq!(scans.texts("touched.html")?, ["shows six"]);
    assert_eq!(scans.ocr.calls(), ["one", "six", "two"]);

    // No engine at the open, so that no job is queued before OCR is on again. Reading
    // the texts above made the next open check the pages first, and the search can
    // run after that check, so the test waits for the page to be read.
    let engine = scans.open(StandIns {
        ocr: Some(scans.lane(false)),
        ..StandIns::default()
    })?;
    engine.set_ocr_enabled(true)?;
    engine.install_ocr_engine(Arc::clone(&scans.ocr) as Arc<dyn OcrEngine>)?;
    let read = || scans.ocr.calls() == ["new", "one", "six", "two"];
    assert!(wait_until(read), "{:?}", scans.ocr.calls());
    wait_for_idle(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("changed.html")?, ["shows one", "shows new"]);
    assert_eq!(scans.ocr.calls(), ["new", "one", "six", "two"]);
    Ok(())
}

// SPEC-0009-R14: the switch alone brings back the page that changed while OCR was off,
// without a new start.
#[test]
fn a_scan_that_changed_while_ocr_was_off_is_read_when_it_is_on_again() -> TestResult {
    let scans = Scans::new("ocr-off-and-on")?;
    write_scan(&scans.scan("scan.html"), &["one", "two"])?;
    let engine = scans.open_reading()?;
    scans.index(&engine)?;
    engine.set_ocr_enabled(false)?;
    write_scan(&scans.scan("scan.html"), &["one", "two", "new"])?;
    walk(&engine);
    assert_eq!(scans.ocr.calls(), ["one", "two"]);

    engine.set_ocr_enabled(true)?;
    wait_for_idle(&engine);
    engine.shutdown()?;
    assert_eq!(scans.ocr.calls(), ["new", "one", "two"]);
    let texts = scans.texts("scan.html")?;
    assert_eq!(texts, ["shows one", "shows two", "shows new"]);
    Ok(())
}

// SPEC-0009-R14: OCR that comes back while a scan is compared without it reads the scan
// too: the search leaves out a file whose job has not ended (R31).
#[test]
fn a_scan_is_read_when_ocr_comes_back_during_its_comparison() -> TestResult {
    let scans = Scans::new("ocr-back-during")?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    let engine = scans.open_reading()?;
    scans.index(&engine)?;
    engine.set_ocr_enabled(false)?;
    write_scan(&scans.scan("scan.html"), &["one", "new"])?;

    let (rendering, rendered) = std::sync::mpsc::channel();
    let (go_on, wait) = std::sync::mpsc::channel::<()>();
    *scans.on_render.lock().unwrap() = Some(Box::new(move || {
        // Only the first time: the test ends its side then.
        if rendering.send(()).is_ok() {
            let _ = wait.recv();
        }
    }));
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_none(), "{report:?}");
    rendered.recv_timeout(LIMIT)?;
    drop(rendered);
    engine.set_ocr_enabled(true)?;
    drop(go_on);
    wait_for_idle(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("scan.html")?, ["shows one", "shows new"]);
    Ok(())
}

// SPEC-0009-R40: the pages that a scan loses take their text with them.
#[test]
fn a_scan_that_loses_pages_loses_their_text() -> TestResult {
    let scans = Scans::new("ocr-loses-pages")?;
    write_scan(&scans.scan("scan.html"), &["one", "two", "six"])?;
    let engine = scans.open_reading()?;
    scans.index(&engine)?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    walk(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("scan.html")?, ["shows one"]);
    assert_eq!(scans.ocr.calls(), ["one", "six", "two"]);
    Ok(())
}

// SPEC-0009-R40: a changed scan that the page reader cannot open loses its old text,
// with OCR and without it.
#[test]
fn a_scan_that_cannot_be_opened_any_more_loses_its_old_text() -> TestResult {
    for ocr_on in [true, false] {
        let scans = Scans::new("ocr-cannot-open")?;
        write_scan(&scans.scan("scan.html"), &["one"])?;
        let engine = scans.open_reading()?;
        scans.index(&engine)?;
        engine.set_ocr_enabled(ocr_on)?;
        write_scan(&scans.scan("scan.html"), &["no-reader"])?;
        walk(&engine);
        engine.shutdown()?;
        assert_eq!(
            scans.texts("scan.html")?,
            Vec::<String>::new(),
            "OCR on: {ocr_on}"
        );
    }
    Ok(())
}

// SPEC-0009-R40: a scan that changes into a file without any content loses its old text.
#[test]
fn a_scan_without_content_loses_its_old_text() -> TestResult {
    let scans = Scans::new("ocr-no-content")?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    let engine = scans.open_reading()?;
    scans.index(&engine)?;
    write_scan(&scans.scan("scan.html"), &[])?;
    walk(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("scan.html")?, Vec::<String>::new());
    Ok(())
}

// SPEC-0009-R40: a scan that changes while its OCR runs is read again, and nothing of the
// old version stays.
#[test]
fn a_scan_that_changes_during_its_ocr_is_read_again() -> TestResult {
    let scans = Scans::new("ocr-changes-during")?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    let (reading, started) = std::sync::mpsc::channel();
    let (go_on, wait) = std::sync::mpsc::channel::<()>();
    *scans.ocr.on_page.lock().unwrap() = Some(Box::new(move |shows| {
        if shows == "one" {
            reading.send(()).unwrap();
            wait.recv().unwrap();
        }
    }));
    let engine = scans.open_reading()?;
    let root = engine.add_root(&scans.folder)?;
    engine.set_root_watching(&root.id, false)?;
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_none(), "{report:?}");
    started.recv_timeout(LIMIT)?;

    write_scan(&scans.scan("scan.html"), &["two", "six"])?;
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_none(), "{report:?}");
    let control = engine.index_control();
    let fast_done = || {
        let status = control.status();
        let mut fast = status.lanes.iter().filter(|lane| lane.lane == Lane::Fast);
        fast.all(|lane| lane.pending == 0 && lane.in_flight == 0)
    };
    assert!(wait_until(fast_done), "{:?}", control.status());
    go_on.send(())?;
    wait_for_idle(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("scan.html")?, ["shows two", "shows six"]);
    assert_eq!(scans.ocr.calls(), ["one", "six", "two"]);
    Ok(())
}

/// Writer hooks that take a closed index back to a schema 15 that cannot be upgraded,
/// and give the upgrade its way again, when the test says so.
struct OldSchema {
    take_back: AtomicBool,
    give_way: AtomicBool,
    commits: AtomicUsize,
}

impl OldSchema {
    fn hooks(self: &Arc<Self>) -> seeky_store::TestHooks {
        let sql = Arc::clone(self);
        let count = Arc::clone(self);
        let mut hooks = seeky_store::TestHooks {
            before_commit_sql: Some(Arc::new(move || {
                if sql.take_back.swap(false, Ordering::SeqCst) {
                    return Some(
                        "ALTER TABLE ocr_pages DROP COLUMN source_size;
                         ALTER TABLE ocr_pages DROP COLUMN source_modified_ns;
                         PRAGMA user_version = 15;
                         ALTER TABLE ocr_pages RENAME TO ocr_pages_kept;
                         CREATE VIEW ocr_pages AS SELECT * FROM ocr_pages_kept;
                         CREATE TRIGGER ocr_pages_delete INSTEAD OF DELETE ON ocr_pages
                             BEGIN SELECT 1; END;"
                            .to_owned(),
                    );
                }
                sql.give_way.swap(false, Ordering::SeqCst).then(|| {
                    "DROP VIEW ocr_pages; ALTER TABLE ocr_pages_kept RENAME TO ocr_pages;"
                        .to_owned()
                })
            })),
            before_commit: Some(Arc::new(move || {
                count.commits.fetch_add(1, Ordering::SeqCst);
            })),
            ..seeky_store::TestHooks::default()
        };
        hooks.counting.retry = Duration::from_millis(10);
        hooks
    }
}

/// Whether nothing is written for a while, as when no job is taken again and again.
fn writes_stop(commits: &AtomicUsize) -> bool {
    let mut seen = (commits.load(Ordering::SeqCst), Instant::now());
    wait_until(|| {
        let now = commits.load(Ordering::SeqCst);
        if now != seen.0 {
            seen = (now, Instant::now());
        }
        seen.1.elapsed() >= Duration::from_millis(200)
    })
}

// SPEC-0006-R80: no OCR runs while the store cannot say from which version a page was
// read. The job waits, other jobs go on, and the search for files runs after the upgrade.
#[test]
fn no_ocr_runs_before_schema_16() -> TestResult {
    let scans = Scans::new("ocr-before-16")?;
    write_scan(&scans.scan("old.html"), &["one"])?;
    let schema = Arc::new(OldSchema {
        take_back: AtomicBool::new(false),
        give_way: AtomicBool::new(false),
        commits: AtomicUsize::new(0),
    });
    let volume = || {
        let disk = VolumeDiskSpace::new(config(&scans.test_dir).data_dir);
        Some((Arc::new(disk) as _, schema.hooks()))
    };
    // Without OCR the scan stays to be read.
    let engine = scans.open(StandIns {
        ocr: Some(scans.lane(false)),
        volume: volume(),
        ..StandIns::default()
    })?;
    scans.index(&engine)?;
    schema.take_back.store(true, Ordering::SeqCst);
    engine.set_ocr_enabled(true)?;
    engine.shutdown()?;

    let engine = scans.open(StandIns {
        ocr: Some(scans.lane(true)),
        volume: volume(),
        ..StandIns::default()
    })?;
    write_scan(&scans.scan("new.html"), &["two"])?;
    std::fs::write(scans.scan("note.txt"), "A note that is read at once.\n")?;
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_none(), "{report:?}");
    let control = engine.index_control();
    let only_the_scan_waits = || {
        let status = control.status();
        status.lanes.iter().all(|lane| {
            let waiting = u64::from(lane.lane == Lane::Semantic);
            lane.pending == waiting && lane.in_flight == 0
        })
    };
    assert!(wait_until(only_the_scan_waits), "{:?}", control.status());
    assert!(writes_stop(&schema.commits), "the waiting job spins");
    assert_eq!(scans.ocr.calls(), Vec::<String>::new());

    schema.give_way.store(true, Ordering::SeqCst);
    engine.set_ocr_enabled(true)?;
    let read = || scans.ocr.calls() == ["one"];
    assert!(wait_until(read), "{:?}", scans.ocr.calls());
    engine.shutdown()?;
    assert_eq!(scans.texts("old.html")?, ["shows one"]);
    Ok(())
}

// SPEC-0006-R56: a start makes the dates of a scan again from its stored text,
// as a pass makes them. The folder is away: no user file is read.
#[test]
fn a_start_repairs_the_dates_of_a_scan() -> TestResult {
    let test_dir = TestDir::new("ocr-r56-repair")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let texts = ["Invoice of 05/10/2025", "Paid on 09/05/2026"];
    let file_id = {
        let store = open_store(&test_dir);
        let file_id = commit_dated_scan(&store, &corpus, &texts, "1999-01")?;
        store.shutdown()?;
        file_id
    };
    std::fs::remove_dir_all(&corpus)?;

    let engine = Engine::open_lexical_for_test(config(&test_dir), Arc::new(common::NoopEvents))?;
    // Waits for the one-time backfills.
    let _ = engine.store_commit_seq_for_test();
    engine.shutdown()?;

    let pages: Vec<_> = (1..)
        .zip(texts)
        .map(|(page, text)| OcrPassage {
            page,
            text: text.to_string(),
        })
        .collect();
    let dates = open_store(&test_dir).read()?.file_doc_context(file_id)?;
    assert_eq!(dates, ocr_doc_context(&pages));
    assert!(dates.is_some());
    Ok(())
}

/// A scan of these pages in `corpus`, recognized with `dates`, whatever its
/// text says.
fn commit_dated_scan(
    store: &Store,
    corpus: &Path,
    texts: &[&str],
    dates: &str,
) -> Result<FileId, Box<dyn std::error::Error>> {
    let write = |command| store.writer().submit(command)?.wait();
    write(WriteCommand::AddRoot {
        path: corpus.to_string_lossy().into_owned(),
    })?;
    let root = store.read()?.list_roots()?[0].id.clone();
    write(WriteCommand::CommitFile {
        file: FileRecord {
            root_id: root.clone(),
            path: corpus.join("scan.pdf"),
            title: "scan".into(),
            ext: "pdf".into(),
            size: 10,
            modified: 1,
            modified_ns: 1,
            file_key: None,
            language: None,
            doc_context: None,
            lossy_replacements: 0,
            extract_recipe: None,
            content: String::new(),
        },
        passages: Vec::new(),
        jobs_done: Vec::new(),
    })?;
    let file_id = store
        .read()?
        .file_id_by_rel_path(&root, "scan.pdf")?
        .expect("the scan is committed");
    let pages = u32::try_from(texts.len())?;
    write(WriteCommand::CommitOcr(OcrCommit {
        file_id: file_id.0,
        engine_id: "ocr/fake".into(),
        engine_revision: "1".into(),
        preprocessing_version: 1,
        outcome: "ocred".into(),
        pages_total: pages,
        pages_ocred: pages,
        pages: (1..=pages)
            .map(|page| OcrPageRecord {
                page,
                mean_confidence: None,
                raster_sha256: [1; 32],
                text_sha256: [2; 32],
                characters: 1,
            })
            .collect(),
        passages: (1..)
            .zip(texts)
            .map(|(page, text)| OcrPassageRecord {
                page,
                text: (*text).to_string(),
            })
            .collect(),
        version: FileSignature {
            size: 10,
            modified_ns: 1,
        },
        confirmed_pages: Vec::new(),
        expected_row: None,
        replaced_pages: Vec::new(),
        doc_context: Some(dates.to_string()),
    }))?;
    Ok(file_id)
}

/// Whether the fast lane has no work left.
fn fast_lane_done(engine: &Engine) -> bool {
    let control = engine.index_control();
    wait_until(|| {
        let status = control.status();
        let mut fast = status.lanes.iter().filter(|lane| lane.lane == Lane::Fast);
        fast.all(|lane| lane.pending == 0 && lane.in_flight == 0)
    })
}

/// Walk the folder and wait until its files are read, not until they are embedded.
fn walk_fast(engine: &Engine) {
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_none(), "{report:?}");
    assert!(fast_lane_done(engine));
}

// SPEC-0009-R40 (F121): a changed scan that is renamed while its pass waits still loses
// its old text.
#[test]
fn a_changed_scan_that_is_renamed_before_its_pass_loses_its_old_text() -> TestResult {
    let scans = Scans::new("ocr-renamed-before-pass")?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    let (reading, started) = std::sync::mpsc::channel();
    let (go_on, wait) = std::sync::mpsc::channel::<()>();
    *scans.ocr.on_page.lock().unwrap() = Some(Box::new(move |shows| {
        if shows == "six" {
            reading.send(()).unwrap();
            wait.recv().unwrap();
        }
    }));
    let engine = scans.open_reading()?;
    let root = engine.add_root(&scans.folder)?;
    engine.set_root_watching(&root.id, false)?;
    walk(&engine);

    // Another scan holds the lane of the passes.
    write_scan(&scans.scan("other.html"), &["six"])?;
    walk_fast(&engine);
    started.recv_timeout(LIMIT)?;
    write_scan(&scans.scan("scan.html"), &["two"])?;
    touch(&scans.scan("scan.html"))?;
    walk_fast(&engine);
    scans.rename(&engine, &root.id, "scan.html", "moved.html")?;
    go_on.send(())?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    assert_eq!(scans.texts("moved.html")?, ["shows two"]);
    assert_eq!(scans.ocr.calls(), ["one", "six", "two"]);
    Ok(())
}

// SPEC-0009-R14, R40 (F125): a scan that changes while OCR is off, and gets another name
// and then its old one again, is read when OCR is back.
#[test]
fn a_changed_scan_that_gets_its_old_name_again_is_read() -> TestResult {
    let scans = Scans::new("ocr-renamed-and-back")?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    let engine = scans.open_reading()?;
    let root = engine.add_root(&scans.folder)?;
    engine.set_root_watching(&root.id, false)?;
    walk(&engine);
    engine.set_ocr_enabled(false)?;
    write_scan(&scans.scan("scan.html"), &["one", "two"])?;
    walk(&engine);
    for (from, to) in [("scan.html", "moved.html"), ("moved.html", "scan.html")] {
        scans.rename(&engine, &root.id, from, to)?;
        wait_for_idle(&engine);
    }
    assert_eq!(scans.ocr.calls(), ["one"]);

    engine.set_ocr_enabled(true)?;
    wait_for_idle(&engine);
    engine.shutdown()?;
    assert_eq!(scans.ocr.calls(), ["one", "two"]);
    assert_eq!(scans.texts("scan.html")?, ["shows one", "shows two"]);
    Ok(())
}

// SPEC-0009-R40 (F122): without the library that reads the pages no text is removed and
// nothing is recorded. The next search for files finds the scans again.
#[test]
fn without_the_page_reader_no_text_is_removed() -> TestResult {
    let scans = Scans::new("ocr-no-library")?;
    write_scan(&scans.scan("scan.html"), &["one"])?;
    let engine = scans.open_reading()?;
    scans.index(&engine)?;
    scans.no_library.store(true, Ordering::SeqCst);
    write_scan(&scans.scan("scan.html"), &["two"])?;
    touch(&scans.scan("scan.html"))?;
    write_scan(&scans.scan("new.html"), &["six"])?;
    walk(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("scan.html")?, ["shows one"]);
    assert_eq!(scans.texts("new.html")?, Vec::<String>::new());
    assert_eq!(scans.ocr.calls(), ["one"]);

    scans.no_library.store(false, Ordering::SeqCst);
    let engine = scans.open_reading()?;
    let read = || scans.ocr.calls() == ["one", "six", "two"];
    assert!(wait_until(read), "{:?}", scans.ocr.calls());
    wait_for_idle(&engine);
    engine.shutdown()?;
    assert_eq!(scans.texts("scan.html")?, ["shows two"]);
    assert_eq!(scans.texts("new.html")?, ["shows six"]);
    Ok(())
}
