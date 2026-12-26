//! End-to-end integration tests for opt-in standalone image OCR
//! (SPEC-0008-R33, SPEC-0009-R38, ADR-0078).
//!
//! Hardware-free: uses `Engine::open_with_ocr_for_test` with `DocumentRasterizers`
//! (no PDFium required) and a deterministic fake `OcrEngine`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, DocumentFormat, ExtractRecipe, FileSignature, GovernorHint,
    GovernorMode, ImageInput, InferError, Modality, ModelRole, OcrCapabilityIdentity, OcrEngine,
    OcrPageText, Precision, ProviderKind, SearchRequest, TaggedVector, TextEmbedder,
};
use seeky_engine::Engine;
use seeky_engine::indexing::{
    DocumentRasterizers, NoMemoryPressure, OcrLane, OcrPassHooks, OcrRunConfig, SystemClock,
};
use seeky_store::{FileRecord, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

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
}

impl PixelKeyedOcrEngine {
    fn new() -> Self {
        Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "ppocrv6-test".to_string(),
                revision: "r1".to_string(),
            },
            calls: AtomicUsize::new(0),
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
        let first_r = match image {
            ImageInput::Rgb8 { bytes, .. } => bytes.first().copied().unwrap_or(0),
            _ => 0,
        };
        let text = if first_r >= 200 {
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
    }
}

fn open_test_engine(test_dir: &TestDir) -> (Engine, Arc<PixelKeyedOcrEngine>) {
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(DocumentRasterizers::new(None)),
        Arc::new(SystemClock),
        Arc::new(NoMemoryPressure),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    let ocr = Arc::new(PixelKeyedOcrEngine::new());
    let engine = Engine::open_with_ocr_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        Arc::new(DeterministicEmbedder::new()),
        lane,
    )
    .expect("open engine");
    engine
        .install_ocr_engine(Arc::clone(&ocr) as Arc<dyn OcrEngine>)
        .expect("install ocr");
    (engine, ocr)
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
        assert_eq!(snapshot.file_extract_recipe(file)?, image(2), "{name}");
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

    // Decision D1: NoText photo still keeps its filename entry.
    let name_hits = engine.search(&search_req("vacation_photo"))?;
    assert_eq!(
        name_hits.hits.len(),
        1,
        "NoText standalone image must keep its filename entry (D1)"
    );

    engine.shutdown()?;
    Ok(())
}
