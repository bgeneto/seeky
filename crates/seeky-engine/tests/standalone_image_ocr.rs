//! End-to-end integration tests for opt-in standalone image OCR
//! (SPEC-0008-R33, SPEC-0009-R38, ADR-0078).
//!
//! Hardware-free: uses `Engine::open_with_ocr_for_test` with `DocumentRasterizers`
//! (no PDFium required) and a deterministic fake `OcrEngine`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, DocumentFormat, ExtractRecipe, FileSignature, GenerationId,
    GovernorHint, GovernorMode, HitUnit, ImageInput, InferError, JobErrorKind, JobState, Lane,
    Modality, ModelRole, NoTextReason, OcrCapabilityIdentity, OcrEngine, OcrPageText, Precision,
    ProviderKind, SearchRequest, TaggedVector, TextEmbedder,
};
use seeky_engine::indexing::{
    DocumentRasterizers, ImagePages, NoMemoryPressure, OcrLane, OcrPassHooks, OcrRasterizers,
    OcrRunConfig, SystemClock,
};
use seeky_engine::{Engine, TestWatchEvent};
use seeky_extract::{PageRasterizer, RasterError};
use seeky_store::{FileRecord, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

const DIMENSION: usize = 8;

struct DeterministicEmbedder {
    descriptor: ActiveModelDescriptor,
}

impl DeterministicEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-img-ocr-embed".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/img-ocr-space".into()),
                parity_group: Some("pg-fake-img-ocr".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
        }
    }
}

impl TextEmbedder for DeterministicEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, query: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values: embed_one(query),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        let space = self.descriptor.space_id.clone().unwrap_or_default();
        Ok(passages
            .iter()
            .map(|p| TaggedVector {
                space_id: space.clone(),
                parity_group: self.descriptor.parity_group.clone(),
                modality: Modality::Text,
                values: embed_one(p),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn embed_one(text: &str) -> Vec<f32> {
    let mut v = vec![0.0_f32; DIMENSION];
    for (idx, b) in text.bytes().enumerate() {
        v[idx % DIMENSION] += f32::from(b) / 255.0;
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    for x in &mut v {
        *x /= norm;
    }
    v
}

/// Fake OCR engine that returns different text based on the first RGB pixel's
/// red channel so one test can distinguish a bill image from a noisy photo.
struct PixelKeyedOcrEngine {
    identity: OcrCapabilityIdentity,
    calls: AtomicUsize,
    /// How many of the next pages fail.
    failures: AtomicUsize,
}

impl PixelKeyedOcrEngine {
    fn new() -> Self {
        Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "ppocrv6-test".to_string(),
                revision: "r1".to_string(),
            },
            calls: AtomicUsize::new(0),
            failures: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl OcrEngine for PixelKeyedOcrEngine {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self
            .failures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
        {
            return Err(InferError::NonFiniteOutput);
        }
        let first_r = match image {
            ImageInput::Rgb8 { bytes, .. } => bytes.first().copied().unwrap_or(0),
            _ => 0,
        };
        // A magenta picture is a page of a TIFF: its green tells which.
        let magenta = match image {
            ImageInput::Rgb8 {
                bytes: [200..=255, green, 200..=255, ..],
                ..
            } => TIFF_PAGES.iter().find(|page| page.0 == *green),
            _ => None,
        };
        let text = if let Some((_, _, text)) = magenta {
            (*text).to_string()
        } else if first_r >= 200 {
            "Fatura energia eletrica vencimento dezembro valor 245 reais".to_string()
        } else {
            // Only 2 words — fails the ADR-0078 D2 `> 2` words relevance rule.
            "EXIT SIGN".to_string()
        };
        Ok(OcrPageText {
            text,
            mean_confidence: Some(0.92),
            lines: Vec::new(),
            stage_timings: None,
        })
    }
}

/// The pages of the test TIFF: the green of the page, a word that only it
/// has, and its text.
const TIFF_PAGES: [(u8, &str, &str); 3] = [
    (
        10,
        "moradia",
        "Contrato de arrendamento da moradia em Lisboa",
    ),
    (
        20,
        "condominio",
        "Anexo das despesas de condominio do predio",
    ),
    (30, "senhorio", "Recibo de caucao assinado pelo senhorio"),
];

fn tiff_page(page: usize) -> Option<[u8; 3]> {
    Some([220, TIFF_PAGES[page].0, 220])
}

/// A corpus with `lease.tif` of the given pages.
fn tiff_corpus(
    test_dir: &TestDir,
    pages: &[Option<[u8; 3]>],
) -> std::io::Result<(PathBuf, PathBuf)> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let lease = corpus.join("lease.tif");
    std::fs::write(&lease, common::tiff_of(pages))?;
    Ok((corpus, lease))
}

/// For each page of the test TIFF, the page of the passage with its word that a
/// search for the word names.
fn pages_found(engine: &Engine) -> Result<[Option<i64>; 3], Box<dyn std::error::Error>> {
    let mut found = [None; 3];
    for (place, (_, word, _)) in found.iter_mut().zip(TIFF_PAGES) {
        *place = engine
            .search(&search_req(word))?
            .hits
            .first()
            .filter(|hit| hit.snippet.contains(word))
            .and_then(|hit| hit.page);
    }
    Ok(found)
}

/// Index `corpus` with recognition of images on.
fn index_corpus(engine: &Engine, corpus: &Path) -> TestResult {
    engine.set_image_ocr(true)?;
    common::settle_class_changes(engine);
    engine.index_path(corpus)?;
    wait_for_idle(engine);
    Ok(())
}

// SPEC-0009-R39
#[test]
fn every_page_of_a_tiff_is_recognized() -> TestResult {
    let test_dir = TestDir::new("img-ocr-tiff")?;
    let (corpus, _) = tiff_corpus(&test_dir, &[tiff_page(0), tiff_page(1), tiff_page(2)])?;

    let (engine, ocr) = open_test_engine(&test_dir);
    index_corpus(&engine, &corpus)?;

    assert_eq!(ocr.calls(), 3);
    assert_eq!(pages_found(&engine)?, [Some(1), Some(2), Some(3)]);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0009-R39 and R13
#[test]
fn a_damaged_tiff_page_fails_alone() -> TestResult {
    let test_dir = TestDir::new("img-ocr-tiff-damaged")?;
    let (corpus, _) = tiff_corpus(&test_dir, &[tiff_page(0), None, tiff_page(2)])?;

    let (engine, ocr) = open_test_engine(&test_dir);
    index_corpus(&engine, &corpus)?;

    assert_eq!(ocr.calls(), 2);
    assert_eq!(pages_found(&engine)?, [Some(1), None, Some(3)]);
    engine.shutdown()?;

    // The failed page is not tried again by the same build.
    let (engine, ocr) = open_test_engine(&test_dir);
    settle(&engine);
    assert_eq!(ocr.calls(), 0);
    engine.shutdown()?;
    Ok(())
}

/// The pictures as an older build read them: one page each.
struct OnePage;

impl OcrRasterizers for OnePage {
    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        ImagePages
            .rasterizer(path)
            .map(|(rasterizer, _)| (rasterizer, 1))
    }
}

/// An index of `lease.tif` as an older build left it: its first page only.
fn index_of_an_older_build(test_dir: &TestDir) -> Result<(), Box<dyn std::error::Error>> {
    let (corpus, lease) = tiff_corpus(test_dir, &[tiff_page(0), tiff_page(1), tiff_page(2)])?;
    let engine = open_with_rasterizers(test_dir, Arc::new(OnePage));
    let ocr = install_ocr_engine(&engine);
    index_corpus(&engine, &corpus)?;
    assert_eq!(ocr.calls(), 1);
    assert_eq!(pages_found(&engine)?, [Some(1), None, None]);
    engine.shutdown()?;
    stamp_as_an_older_build(test_dir, &lease);
    Ok(())
}

/// After the update the other two pages are recognized, once.
fn assert_the_other_pages_are_recognized_once(test_dir: &TestDir) -> TestResult {
    for expected_calls in [2, 0] {
        let (engine, ocr) = open_test_engine(test_dir);
        settle(&engine);
        assert_eq!(ocr.calls(), expected_calls);
        assert_eq!(pages_found(&engine)?, [Some(1), Some(2), Some(3)]);
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0009-R39, SPEC-0008-R38
#[test]
fn the_other_pages_of_an_older_tiff_are_recognized_once() -> TestResult {
    let test_dir = TestDir::new("img-ocr-tiff-older")?;
    index_of_an_older_build(&test_dir)?;
    assert_the_other_pages_are_recognized_once(&test_dir)
}

// SPEC-0009-R39 and R14: recognition is not there at the update.
#[test]
fn the_other_pages_of_a_tiff_wait_for_the_recognition() -> TestResult {
    let test_dir = TestDir::new("img-ocr-tiff-waits")?;
    index_of_an_older_build(&test_dir)?;
    let engine = open_without_ocr_engine(&test_dir);
    settle(&engine);
    assert_eq!(pages_found(&engine)?, [Some(1), None, None]);
    engine.shutdown()?;
    assert_the_other_pages_are_recognized_once(&test_dir)
}

/// Build an uncompressed 24-bit BMP of `(width, height)` filled with RGB `(r, g, b)`.
fn make_bmp(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
    let row_bytes = width * 3;
    let pad = (4 - (row_bytes % 4)) % 4;
    let stride = row_bytes + pad;
    let pixel_bytes = stride * height;
    let file_size = 54 + pixel_bytes;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 24]);

    let mut row = Vec::with_capacity(stride as usize);
    for _ in 0..width {
        // BMP 24-bit stores B, G, R.
        row.push(b);
        row.push(g);
        row.push(r);
    }
    row.resize(stride as usize, 0);
    for _ in 0..height {
        out.extend_from_slice(&row);
    }
    out
}

fn search_req(query: &str) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    }
}

fn open_test_engine(test_dir: &TestDir) -> (Engine, Arc<PixelKeyedOcrEngine>) {
    let engine = open_without_ocr_engine(test_dir);
    let ocr = install_ocr_engine(&engine);
    (engine, ocr)
}

fn install_ocr_engine(engine: &Engine) -> Arc<PixelKeyedOcrEngine> {
    let ocr = Arc::new(PixelKeyedOcrEngine::new());
    engine
        .install_ocr_engine(Arc::clone(&ocr) as Arc<dyn OcrEngine>)
        .expect("install ocr");
    ocr
}

/// The engine as it is while the recognition pack is not there.
fn open_without_ocr_engine(test_dir: &TestDir) -> Engine {
    open_with_rasterizers(test_dir, Arc::new(DocumentRasterizers::new(None)))
}

fn open_with_rasterizers(test_dir: &TestDir, rasterizers: Arc<dyn OcrRasterizers>) -> Engine {
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        rasterizers,
        Arc::new(SystemClock),
        Arc::new(NoMemoryPressure),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    Engine::open_with_ocr_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        Arc::new(DeterministicEmbedder::new()),
        lane,
    )
    .expect("open engine")
}

/// Leave the index as an older build would have written it: the file stamped
/// with the first recipe version, and no table of recipes for its root.
fn stamp_as_an_older_build(test_dir: &TestDir, path: &Path) {
    let data = config(test_dir).data_dir;
    let store = Store::open(
        StoreConfig::new(data.clone()),
        Arc::new(VolumeDiskSpace::new(data)),
    )
    .expect("store");
    let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    let signature = FileSignature::from_metadata(&std::fs::metadata(path).unwrap());
    let path = std::fs::canonicalize(path).unwrap();
    for command in [
        // A commit without text keeps the recognition and writes the stamp.
        WriteCommand::CommitFile {
            file: FileRecord {
                root_id: root_id.clone(),
                title: path.file_stem().unwrap().to_string_lossy().into_owned(),
                path: path.clone(),
                ext: path.extension().unwrap().to_string_lossy().into_owned(),
                size: signature.size,
                modified: signature.modified_ns / 1_000_000_000,
                modified_ns: signature.modified_ns,
                file_key: None,
                language: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: Some(ExtractRecipe {
                    format: DocumentFormat::Image,
                    version: 1,
                }),
                content: String::new(),
            },
            passages: Vec::new(),
            jobs_done: Vec::new(),
        },
        WriteCommand::RecordRootExtractRecipes {
            root_id,
            recipes: "{}".to_string(),
        },
    ] {
        store.writer().submit(command).unwrap().wait().unwrap();
    }
    store.shutdown().unwrap();
}

fn settle(engine: &Engine) {
    engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(15))
        .expect("startup reconcile");
    wait_for_idle(engine);
}

/// An index in which the recognition of the only page of `bill.bmp` failed.
fn index_with_a_failed_page(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let bill = corpus.join("bill.bmp");
    std::fs::write(&bill, make_bmp(160, 160, 220, 40, 40))?;

    let (engine, ocr) = open_test_engine(test_dir);
    ocr.failures.store(1, Ordering::SeqCst);
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    assert_eq!(ocr.calls(), 1);
    engine.shutdown()?;
    Ok(bill)
}

/// Open with recognition, let the upgrade and the lanes end, and report how
/// many pages were given to recognition and how many files have the bill.
fn open_and_settle(test_dir: &TestDir) -> Result<(usize, usize), Box<dyn std::error::Error>> {
    let (engine, ocr) = open_test_engine(test_dir);
    settle(&engine);
    let hits = engine.search(&search_req("Fatura energia eletrica"))?;
    engine.shutdown()?;
    Ok((ocr.calls(), hits.hits.len()))
}

// SPEC-0009-R33, ADR-0107: the new stamp of a file that was touched around the
// update must not leave its failed page behind for ever. A start without a change
// of the file and without an update is no reason to try the page again.
#[test]
fn a_failed_page_is_tried_again_although_the_file_was_touched() -> TestResult {
    let test_dir = TestDir::new("img-ocr-retry-touched")?;
    let bill = index_with_a_failed_page(&test_dir)?;
    let touch = |seconds_ago| -> std::io::Result<()> {
        std::fs::File::options()
            .write(true)
            .open(&bill)?
            .set_modified(SystemTime::now() - Duration::from_secs(seconds_ago))
    };
    assert_eq!(open_and_settle(&test_dir)?, (0, 0));

    stamp_as_an_older_build(&test_dir, &bill);
    touch(3_600)?;
    assert_eq!(open_and_settle(&test_dir)?, (1, 1));
    Ok(())
}

/// A build that cannot open the document at all.
struct CannotOpen;

impl OcrRasterizers for CannotOpen {
    fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        Err(RasterError::Render)
    }
}

// SPEC-0009-R33, ADR-0107: a record of a failure as a whole has no page to try
// again; without its removal nothing finds the file later.
#[test]
fn a_recognition_that_failed_as_a_whole_is_tried_again_when_recognition_comes_later() -> TestResult
{
    let test_dir = TestDir::new("img-ocr-retry-whole")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let bill = corpus.join("bill.bmp");
    std::fs::write(&bill, make_bmp(160, 160, 220, 40, 40))?;
    let engine = open_with_rasterizers(&test_dir, Arc::new(CannotOpen));
    let ocr = install_ocr_engine(&engine);
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    assert_eq!(ocr.calls(), 0);
    engine.shutdown()?;

    stamp_as_an_older_build(&test_dir, &bill);
    let engine = open_without_ocr_engine(&test_dir);
    settle(&engine);
    engine.shutdown()?;

    assert_eq!(open_and_settle(&test_dir)?, (1, 1));
    Ok(())
}

// SPEC-0009-R17, ADR-0107: a picture that an older build refused as too large
// gets its text after the update.
#[test]
fn a_refused_picture_of_an_older_index_gets_its_text() -> TestResult {
    let test_dir = TestDir::new("img-ocr-refused")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let (engine, _ocr) = open_test_engine(&test_dir);
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    engine.shutdown()?;

    // What the older build kept of such a picture: its name and its stamp.
    let scan = corpus.join("scan.bmp");
    std::fs::write(&scan, common::one_color_bmp(4_200, 4_200, [220, 40, 40]))?;
    stamp_as_an_older_build(&test_dir, &scan);

    assert_eq!(open_and_settle(&test_dir)?, (1, 1));
    Ok(())
}

// SPEC-0009-R33, ADR-0107: a page that failed is tried once more after an
// update that reads the file again, also when recognition comes later.
#[test]
fn failed_pages_are_tried_again_once_after_an_update() -> TestResult {
    for (fails_again, comes_later) in [(false, false), (true, false), (false, true)] {
        let case = format!("fails again {fails_again}, comes later {comes_later}");
        let test_dir = TestDir::new(&format!("img-ocr-retry-{fails_again}-{comes_later}"))?;
        let corpus = test_dir.join("corpus");
        std::fs::create_dir_all(&corpus)?;
        let bill = corpus.join("bill.bmp");
        std::fs::write(&bill, make_bmp(160, 160, 220, 40, 40))?;

        let (engine, ocr) = open_test_engine(&test_dir);
        ocr.failures.store(1, Ordering::SeqCst);
        engine.set_image_ocr(true)?;
        common::settle_class_changes(&engine);
        engine.index_path(&corpus)?;
        wait_for_idle(&engine);
        assert_eq!(ocr.calls(), 1, "{case}");
        engine.shutdown()?;

        // The same build never tries it again.
        let (engine, ocr) = open_test_engine(&test_dir);
        settle(&engine);
        assert_eq!(ocr.calls(), 0, "{case}");
        engine.shutdown()?;

        stamp_as_an_older_build(&test_dir, &bill);
        if comes_later {
            // The file is read again while recognition is not there.
            let engine = open_without_ocr_engine(&test_dir);
            settle(&engine);
            engine.shutdown()?;
        }
        let engine = open_without_ocr_engine(&test_dir);
        let ocr = Arc::new(PixelKeyedOcrEngine::new());
        ocr.failures
            .store(usize::from(fails_again), Ordering::SeqCst);
        engine.install_ocr_engine(Arc::clone(&ocr) as Arc<dyn OcrEngine>)?;
        settle(&engine);
        assert_eq!(ocr.calls(), 1, "{case}");
        let hits = engine.search(&search_req("Fatura energia eletrica"))?;
        assert_eq!(hits.hits.len(), usize::from(!fails_again), "{case}");
        engine.shutdown()?;

        let (engine, ocr) = open_test_engine(&test_dir);
        settle(&engine);
        assert_eq!(ocr.calls(), 0, "{case}");
        engine.shutdown()?;
    }
    Ok(())
}

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let data = config(test_dir).data_dir;
    Ok(Store::open(
        StoreConfig::new(data.clone()),
        Arc::new(VolumeDiskSpace::new(data)),
    )?)
}

fn wait_for_idle(engine: &Engine) {
    let control = engine.index_control();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut quiet_since: Option<Instant> = None;
    while Instant::now() < deadline {
        let status = control.status();
        let idle = status
            .lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0);
        if idle {
            let since = *quiet_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(20) {
                return;
            }
        } else {
            quiet_since = None;
        }
        std::thread::yield_now();
    }
    panic!("lanes did not settle: {:?}", control.status());
}

// SPEC-0008-R33 (ADR-0078): image files are ignored while index.image_ocr is off.
#[test]
fn image_file_change_is_not_accepted_while_image_ocr_is_off() -> TestResult {
    let test_dir = TestDir::new("img-ocr-off")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("bill.bmp"), make_bmp(160, 160, 220, 40, 40))?;
    std::fs::write(
        corpus.join("note.txt"),
        "Regular text document content prepared for quarterly review and archival indexing.\n",
    )?;

    let (engine, ocr) = open_test_engine(&test_dir);
    assert!(!engine.image_ocr(), "image_ocr must default off");
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);

    assert_eq!(ocr.calls(), 0, "OCR must not run while image_ocr is off");
    let hits = engine.search(&search_req("Fatura energia eletrica"))?;
    assert!(
        hits.hits.iter().all(|h| !h.path.ends_with("bill.bmp")),
        "bill.bmp must not be indexed while image_ocr is off: {:?}",
        hits.hits
    );
    let doc_hits = engine.search(&search_req("Regular text document"))?;
    assert!(
        doc_hits.hits.iter().any(|h| h.path.ends_with("note.txt")),
        "note.txt must be indexed: {:?}",
        doc_hits.hits
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0008-R33, SPEC-0009-R38: enabling index.image_ocr backfills existing images
// and makes their OCR text searchable.
#[test]
fn enabling_image_ocr_enqueues_existing_images_and_indexes_text() -> TestResult {
    let test_dir = TestDir::new("img-ocr-enable")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("bill.bmp"), make_bmp(160, 160, 220, 40, 40))?;

    let (engine, ocr) = open_test_engine(&test_dir);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    assert_eq!(ocr.calls(), 0);

    assert!(engine.set_image_ocr(true)?);
    assert!(engine.image_ocr());
    common::settle_class_changes(&engine);
    wait_for_idle(&engine);

    assert_eq!(ocr.calls(), 1);
    let hits = engine.search(&search_req("Fatura energia eletrica"))?;
    assert_eq!(
        hits.hits.len(),
        1,
        "bill image should be searchable via OCR"
    );
    assert!(hits.hits[0].path.ends_with("bill.bmp"));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0008-R33: disabling index.image_ocr removes image entries while leaving
// documents intact.
#[test]
fn disabling_image_ocr_removes_image_entries_only() -> TestResult {
    let test_dir = TestDir::new("img-ocr-disable")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("bill.bmp"), make_bmp(160, 160, 220, 40, 40))?;
    std::fs::write(
        corpus.join("lease.txt"),
        "Residential lease agreement terms for twelve months with annual maintenance clauses.\n",
    )?;

    let (engine, _ocr) = open_test_engine(&test_dir);
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);

    let before_bill = engine.search(&search_req("Fatura energia eletrica"))?;
    assert!(
        before_bill
            .hits
            .iter()
            .any(|h| h.path.ends_with("bill.bmp")),
        "bill.bmp should be indexed before disabling: {:?}",
        before_bill.hits
    );
    let before_lease = engine.search(&search_req("Residential lease agreement"))?;
    assert!(
        before_lease
            .hits
            .iter()
            .any(|h| h.path.ends_with("lease.txt")),
        "lease.txt should be indexed before disabling: {:?}",
        before_lease.hits
    );

    assert!(!engine.set_image_ocr(false)?);
    assert!(!engine.image_ocr());
    common::settle_class_changes(&engine);
    wait_for_idle(&engine);

    let after_bill = engine.search(&search_req("Fatura energia eletrica"))?;
    assert!(
        after_bill
            .hits
            .iter()
            .all(|h| !h.path.ends_with("bill.bmp")),
        "image entry must be removed when image_ocr is disabled: {:?}",
        after_bill.hits
    );
    let after_lease = engine.search(&search_req("Residential lease agreement"))?;
    assert!(
        after_lease
            .hits
            .iter()
            .any(|h| h.path.ends_with("lease.txt")),
        "regular documents must remain indexed: {:?}",
        after_lease.hits
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R62, SPEC-0009-R20: an update may ask for every image to be read once
// more. What the OCR found stays, and no image goes through the OCR again.
#[test]
fn an_image_that_is_read_once_more_keeps_its_ocr_text() -> TestResult {
    let test_dir = TestDir::new("img-ocr-recipe")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("bill.bmp"), make_bmp(160, 160, 220, 40, 40))?;
    std::fs::write(corpus.join("photo.bmp"), make_bmp(160, 160, 30, 120, 200))?;
    let (engine, ocr) = open_test_engine(&test_dir);
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);
    assert_eq!(ocr.calls(), 2);
    engine.shutdown()?;

    let image = |version| {
        Some(ExtractRecipe {
            format: DocumentFormat::Image,
            version,
        })
    };
    let names = ["bill", "photo"];
    // As an older version left them.
    let store = open_store(&test_dir)?;
    let root = store.read()?.list_roots()?.remove(0);
    for name in names {
        let path = std::path::Path::new(&root.path).join(format!("{name}.bmp"));
        let sig = FileSignature::from_metadata(&std::fs::metadata(&path)?);
        let file = FileRecord {
            root_id: root.id.clone(),
            path,
            title: name.into(),
            ext: "bmp".into(),
            size: sig.size,
            modified: sig.modified_ns / 1_000_000_000,
            modified_ns: sig.modified_ns,
            file_key: None,
            language: None,
            doc_context: None,
            lossy_replacements: 0,
            extract_recipe: image(1),
            content: String::new(),
        };
        let command = WriteCommand::CommitFile {
            file,
            passages: Vec::new(),
            jobs_done: Vec::new(),
        };
        store.writer().submit(command)?.wait()?;
    }
    let command = WriteCommand::RecordRootExtractRecipes {
        root_id: root.id.clone(),
        recipes: "{}".into(),
    };
    store.writer().submit(command)?.wait()?;
    store.shutdown()?;

    let (engine, ocr) = open_test_engine(&test_dir);
    engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(60))
        .expect("the check of the start");
    wait_for_idle(&engine);
    assert_eq!(ocr.calls(), 0, "no image goes through the OCR again");
    let hits = engine.search(&search_req("Fatura energia eletrica"))?.hits;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].path.ends_with("bill.bmp"));
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    for name in names {
        let file = snapshot
            .file_id_by_rel_path(&root.id, &format!("{name}.bmp"))?
            .expect(name);
        assert_eq!(snapshot.file_extract_recipe(file)?, image(3), "{name}");
    }
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R33, SPEC-0009-R38: end-to-end filtering of tiny icons (before OCR)
// and noisy/irrelevant photos (after OCR), while indexing real bill text.
#[test]
fn standalone_image_ocr_end_to_end_filters_small_and_irrelevant() -> TestResult {
    let test_dir = TestDir::new("img-ocr-e2e-filter")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;

    // 1) Tiny 16x16 icon (< 4 KiB) -> skipped in fast lane, never hits OCR.
    std::fs::write(corpus.join("favicon.bmp"), make_bmp(16, 16, 220, 40, 40))?;
    // 2) Full-sized photo with irrelevant 2-word OCR -> NoText, 0 passages, filename kept.
    std::fs::write(
        corpus.join("vacation_photo.bmp"),
        make_bmp(160, 160, 30, 120, 200),
    )?;
    // 3) Full-sized scanned bill with relevant OCR -> indexed and searchable.
    std::fs::write(
        corpus.join("electricity_bill.bmp"),
        make_bmp(160, 160, 220, 40, 40),
    )?;

    let (engine, ocr) = open_test_engine(&test_dir);
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    wait_for_idle(&engine);

    // Only the 2 document-sized images reached OCR; the tiny icon never woke OCR.
    assert_eq!(ocr.calls(), 2, "tiny icon must not be sent to OCR");

    // The bill's OCR text is searchable.
    let bill_hits = engine.search(&search_req("Fatura energia eletrica"))?;
    assert_eq!(bill_hits.hits.len(), 1);
    assert!(bill_hits.hits[0].path.ends_with("electricity_bill.bmp"));

    // The noisy photo's rejected 2-word OCR text ("EXIT SIGN") is NOT indexed
    // on `vacation_photo.bmp` (it must have zero passages).
    let noise_hits = engine.search(&search_req("EXIT SIGN"))?;
    assert!(
        noise_hits
            .hits
            .iter()
            .all(|h| !h.path.ends_with("vacation_photo.bmp")),
        "irrelevant 2-word OCR text must not be indexed on vacation_photo.bmp: {:?}",
        noise_hits.hits
    );

    // Decision D1: NoText photo still keeps its filename entry, so its name
    // finds it (SPEC-0006-R72). The bill follows as a neighbour by meaning.
    let name_hits = engine.search(&search_req("vacation_photo"))?;
    let photo = name_hits.hits.first().ok_or("the photo")?;
    assert!(
        photo.path.ends_with("vacation_photo.bmp"),
        "NoText standalone image must keep its filename entry (D1): {:?}",
        name_hits.hits
    );
    assert_eq!(
        (photo.unit, photo.no_text),
        (Some(HitUnit::File), Some(NoTextReason::NoTextFound))
    );

    engine.shutdown()?;
    Ok(())
}

/// The state and the typed reason of the fast and the semantic job of a path.
type Record = [Option<(JobState, Option<JobErrorKind>)>; 2];

fn record_of(snapshot: &seeky_store::ReadSnapshot, root: &str, rel_path: &str) -> Record {
    let generation = snapshot.text().unwrap().generation;
    [(Lane::Fast, GenerationId(0)), (Lane::Semantic, generation)].map(|(lane, generation)| {
        snapshot
            .job_row(root, rel_path, lane, generation)
            .unwrap()
            .map(|job| (job.state, job.last_error))
    })
}

// SPEC-0002-R71, SPEC-0007-R52: a renamed or moved file takes along why its
// reading gave no text.
#[test]
fn a_renamed_file_keeps_the_record_of_its_reading() -> TestResult {
    let test_dir = TestDir::new("img-ocr-renamed-record")?;
    let (first, second) = (test_dir.join("first"), test_dir.join("second"));
    std::fs::create_dir_all(&first)?;
    std::fs::create_dir_all(&second)?;
    let picture = make_bmp(160, 160, 220, 40, 40);
    for name in ["stays.txt", "renamed.txt", "moved.txt"] {
        std::fs::write(first.join(name), "")?;
    }
    for name in ["stays.bmp", "renamed.bmp", "moved.bmp"] {
        std::fs::write(first.join(name), &picture)?;
    }
    std::fs::write(
        second.join("note.txt"),
        "A note about the quarterly review.\n",
    )?;

    // No recognition engine: the pictures wait for one.
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(DeterministicEmbedder::new()),
    )?;
    engine.set_image_ocr(true)?;
    engine.index_path(&first)?;
    engine.index_path(&second)?;
    wait_for_idle(&engine);
    let root = |name: &str| {
        engine
            .list_roots()
            .unwrap()
            .into_iter()
            .find(|root| Path::new(&root.path).ends_with(name))
            .unwrap()
    };
    let (first, second) = (root("first"), root("second"));
    // The test hands in the changes itself.
    for root in [&first, &second] {
        engine.set_root_watching(&root.id, false)?;
    }
    let (from, to) = (Path::new(&first.path), Path::new(&second.path));

    let renames = [
        (from, "renamed.txt", &first, "sub/blank.txt"),
        (from, "renamed.bmp", &first, "sub/holiday.bmp"),
        (from, "moved.txt", &second, "moved.txt"),
        (from, "moved.bmp", &second, "moved.bmp"),
    ];
    std::fs::create_dir_all(from.join("sub"))?;
    for (old_root, old, new_root, new) in renames {
        let (old, new) = (old_root.join(old), Path::new(&new_root.path).join(new));
        std::fs::rename(&old, &new)?;
        engine.submit_watch_batch_for_test(vec![
            (first.id.clone(), TestWatchEvent::RenameFrom(old)),
            (new_root.id.clone(), TestWatchEvent::RenameTo(new)),
        ])?;
    }
    assert!(to.join("moved.txt").exists());
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(10)));
    wait_for_idle(&engine);
    engine.shutdown()?;

    let data = config(&test_dir).data_dir;
    let store = Store::open(
        StoreConfig::new(data.clone()),
        Arc::new(VolumeDiskSpace::new(data)),
    )?;
    let snapshot = store.read()?;
    for (_, old, new_root, new) in renames {
        let twin = if old.ends_with("txt") {
            "stays.txt"
        } else {
            "stays.bmp"
        };
        let expected = record_of(&snapshot, &first.id, twin);
        assert!(expected.iter().all(Option::is_some), "{twin}: {expected:?}");
        assert_eq!(record_of(&snapshot, &new_root.id, new), expected, "{new}");
        assert_eq!(record_of(&snapshot, &first.id, old), [None, None], "{old}");
    }
    for (name, reason) in [
        ("stays.txt", JobErrorKind::Empty),
        ("stays.bmp", JobErrorKind::ImageOnly),
    ] {
        assert_eq!(
            record_of(&snapshot, &first.id, name)[0],
            Some((JobState::Skipped, Some(reason))),
            "{name}"
        );
    }
    Ok(())
}
