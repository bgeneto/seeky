//! End-to-end integration tests for OCR scheduling through `Engine`
//! (SPEC-0007-R46, SPEC-0009-R11, R12, R14, R28).
//!
//! Hardware-free: uses `Engine::open_with_ocr_for_test` with a counting fake
//! `TextEmbedder`, a counting fake `OcrEngine`, and a synthetic `OcrRasterizers`
//! over a real store and real scheduler. No sleeps as synchronization.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::volume::Volume;
use common::{RecordingEvents, TestDir, TestResult, config};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GenerationId, GovernorHint, GovernorMode, ImageInput,
    IndexerEvent, InferError, JobErrorKind, JobOutcome, JobState, JobTrigger, Lane, Modality,
    ModelRole, NewJob, OcrCapabilityIdentity, OcrEngine, OcrFileOutcome, OcrLine, OcrPageText,
    PauseReason, Precision, ProviderKind, ReindexScope, RelPath, TaggedVector, TextEmbedder,
    band_for_change,
};
use seeky_engine::indexing::{
    FakeClock, OcrLane, OcrMemorySignal, OcrPassHooks, OcrRasterizers, OcrRunConfig,
    ReconcileScope, now_ms,
};
use seeky_engine::{Engine, SearchRequest, StandIns};
use seeky_extract::{PageImage, PageRasterizer, RasterError, RasterRequest};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;

/// Wait for a condition the scheduler reaches asynchronously. Yields between
/// checks instead of sleeping; fails after a generous deadline.
fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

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

/// Counting fake text embedder with deterministic vectors.
struct CountingEmbedder {
    descriptor: ActiveModelDescriptor,
    calls: AtomicUsize,
    passages: AtomicUsize,
}

impl CountingEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-ocr-int-embed".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/ocr-int-space".into()),
                parity_group: Some("pg-fake-ocr-int".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            calls: AtomicUsize::new(0),
            passages: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn passages(&self) -> usize {
        self.passages.load(Ordering::SeqCst)
    }
}

fn vector_for(text: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIMENSION];
    for (index, byte) in text.bytes().enumerate() {
        values[index % DIMENSION] += f32::from(byte);
    }
    values[0] += text.len() as f32;
    values
}

impl TextEmbedder for CountingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: self.descriptor.space_id.clone().unwrap_or_default(),
                parity_group: self.descriptor.parity_group.clone(),
                modality: Modality::Text,
                values: vector_for(text),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// Synthetic page rasterizer that returns a 1-pixel deterministic RGB image
/// per page without needing PDFium.
struct SyntheticPageRasterizer {
    pages: u32,
}

impl PageRasterizer for SyntheticPageRasterizer {
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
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

/// Supplies a synthetic rasterizer for every document path so tests prove the
/// lane skips text-layer documents by decision, not for want of a renderer.
struct AlwaysSyntheticRasterizers {
    pages: u32,
}

impl OcrRasterizers for AlwaysSyntheticRasterizers {
    fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        Ok((
            Arc::new(SyntheticPageRasterizer { pages: self.pages }),
            self.pages,
        ))
    }
}

struct NoPressure(AtomicBool);

impl OcrMemorySignal for NoPressure {
    fn under_pressure(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Counting fake `OcrEngine` that returns deterministic verbatim text.
struct CountingOcrEngine {
    identity: OcrCapabilityIdentity,
    calls: Mutex<Vec<u32>>,
    text: String,
}

impl CountingOcrEngine {
    fn new(text: &str) -> Self {
        Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "fake-ocr-int".into(),
                revision: "rev-1".into(),
            },
            calls: Mutex::new(Vec::new()),
            text: text.into(),
        }
    }

    fn calls(&self) -> Vec<u32> {
        self.calls.lock().unwrap().clone()
    }
}

impl OcrEngine for CountingOcrEngine {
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
        let page = u32::from(*bytes.first().unwrap_or(&0));
        self.calls.lock().unwrap().push(page);
        let text = format!("{} page {page}", self.text);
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

fn ocr_lane(run_config: OcrRunConfig) -> Arc<OcrLane> {
    Arc::new(OcrLane::production(
        run_config,
        Arc::new(AlwaysSyntheticRasterizers { pages: 1 }),
        Arc::new(FakeClock::new(1_000)),
        Arc::new(NoPressure(AtomicBool::new(false))),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ))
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
