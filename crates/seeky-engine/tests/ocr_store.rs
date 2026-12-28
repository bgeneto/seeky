//! The OCR pass writing through the real store (SPEC-0009-R19, R20, R21).
//!
//! Hardware-free: a fake `OcrEngine` and a synthetic page source; the store is
//! a real one in a per-test temporary directory, so this proves the passages
//! and provenance the pass produces actually land and are read back.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, config};
use seeky_core::{
    CancelToken, FileId, FileSignature, GovernorMode, ImageInput, InferError,
    OcrCapabilityIdentity, OcrEngine, OcrLine, OcrPageText,
};
use seeky_engine::indexing::{
    Clock, FakeClock, OcrAvailability, OcrEngineSlot, OcrMemorySignal, OcrPageSource, OcrPass,
    OcrPassRequest, OcrRunConfig, StoreOcrProvenance,
};
use seeky_extract::PageImage;
use seeky_store::{FileRecord, PassageRecord, Store, WriteCommand};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The version of the file that these passes say they read.
const VERSION: FileSignature = FileSignature {
    size: 1,
    modified_ns: 1,
};

/// A page source that renders synthetic pages: `rgb[0]` is the page number.
struct FakePages;

impl OcrPageSource for FakePages {
    fn page(&self, page: u32) -> Result<PageImage, seeky_extract::RasterError> {
        PageImage::new(
            page,
            1,
            1,
            vec![u8::try_from(page).unwrap_or(0), 4, 5],
            300,
            1,
        )
        .map_err(|_| seeky_extract::RasterError::Render)
    }
}

/// A counting engine whose text names the page.
struct FakeEngine {
    identity: OcrCapabilityIdentity,
    calls: Mutex<Vec<u32>>,
}

impl OcrEngine for FakeEngine {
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
        let text = format!("scanned page {page}");
        Ok(OcrPageText {
            text: text.clone(),
            lines: vec![OcrLine {
                text,
                confidence: Some(0.8),
            }],
            mean_confidence: Some(0.8),
            stage_timings: None,
        })
    }
}

struct NoPressure(AtomicBool);

impl OcrMemorySignal for NoPressure {
    fn under_pressure(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn steady() -> Arc<dyn Fn() -> GovernorMode + Send + Sync> {
    Arc::new(|| GovernorMode::Default)
}

/// A store with one root and one file whose text layer has two passages.
fn seeded(name: &str) -> (TestDir, Store, i64) {
    let dir = TestDir::new(name).unwrap();
    let data = config(&dir).data_dir;
    std::fs::create_dir_all(&data).unwrap();
    let store = Store::open(
        seeky_store::StoreConfig::new(data.clone()),
        Arc::new(seeky_store::VolumeDiskSpace::new(data)),
    )
    .unwrap();
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: corpus.to_string_lossy().to_string(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let root = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: FileRecord {
                root_id: root,
                path: corpus.join("scan.pdf"),
                title: "scan".into(),
                ext: "pdf".into(),
                size: 10,
                modified: 1_700_000_000,
                modified_ns: 1_700_000_000_000_000_000,
                file_key: None,
                language: Some("en".into()),
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: "typed line".into(),
            },
            passages: vec![PassageRecord {
                ordinal: 0,
                text: "typed line".into(),
                page: Some(1),
                start: 0,
                end: 10,
                token_len: None,
                locator: None,
                heading_path: None,
            }],
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let file_id = store.read().unwrap().list_roots().unwrap()[0].documents;
    assert_eq!(file_id, 1);
    let id = {
        // The only file in the store.
        let snapshot = store.read().unwrap();
        let passages = snapshot
            .passages_for_file(FileId(1))
            .expect("the seeded file");
        assert_eq!(passages.len(), 1);
        1_i64
    };
    (dir, store, id)
}

fn pass(engine: Arc<FakeEngine>) -> OcrPass {
    OcrPass::new(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        Vec::new(),
        steady(),
        Arc::new(FakeClock::new(0)) as Arc<dyn Clock>,
        Arc::new(NoPressure(AtomicBool::new(false))) as Arc<dyn OcrMemorySignal>,
        Arc::new(OcrEngineSlot::fixed(engine as Arc<dyn OcrEngine>)),
    )
}

// SPEC-0009-R19, R21: a scanned page's text reaches the store as an OCR
// passage with its page, and the file and page provenance are readable back,
// while the text layer keeps its own passage.
#[test]
fn ocr_pass_persists_source_ocr_passages_with_provenance() {
    let (_dir, store, file_id) = seeded("ocr-store-persist");
    let engine = Arc::new(FakeEngine {
        identity: OcrCapabilityIdentity::Asset {
            asset_id: "ocr/ppocrv6-tiny".into(),
            revision: "2ba1506".into(),
        },
        calls: Mutex::new(Vec::new()),
    });
    let adapter = StoreOcrProvenance::new(store.clone(), VERSION, None);
    let outcome = pass(Arc::clone(&engine)).run(OcrPassRequest {
        file_id,
        pages: &[1, 2],
        chars_per_page: &[400, 0],
        language: Some("en"),
        source: &FakePages,
        store: &adapter,
        cancel: &CancelToken::new(),
    });
    let seeky_engine::indexing::OcrOutcome::Finished(finished) = outcome else {
        panic!("expected a finished pass");
    };
    assert!(finished.written);
    // Page 1 carries a text layer and is never transcribed (R11).
    assert_eq!(engine.calls.lock().unwrap().clone(), vec![2]);

    let snapshot = store.read().unwrap();
    let (file, pages) = snapshot.ocr_provenance(FileId(file_id)).unwrap();
    let file = file.expect("a file row");
    assert_eq!(file.engine_id, "ocr/ppocrv6-tiny");
    assert_eq!(file.engine_revision, "2ba1506");
    assert_eq!(file.outcome, "ocred");
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].page, 2);
    assert_eq!(
        pages[0].stored_text.as_deref(),
        Some("scanned page 2"),
        "the OCR passage is stored with its page number"
    );
    // The text layer keeps its own passage beside the OCR one.
    let passages = snapshot.passages_for_file(FileId(file_id)).unwrap();
    assert_eq!(passages.len(), 2);
    assert!(passages.iter().any(|passage| passage.text == "typed line"));
}

// SPEC-0009-R20: a second pass over an unchanged file reuses the stored text
// and calls the engine for nothing, through real persistence.
#[test]
fn ocr_second_pass_over_an_unchanged_file_calls_no_engine() {
    let (_dir, store, file_id) = seeded("ocr-store-reuse");
    let engine = Arc::new(FakeEngine {
        identity: OcrCapabilityIdentity::Asset {
            asset_id: "ocr/ppocrv6-tiny".into(),
            revision: "2ba1506".into(),
        },
        calls: Mutex::new(Vec::new()),
    });
    let adapter = StoreOcrProvenance::new(store.clone(), VERSION, None);
    let cancel = CancelToken::new();
    let request = || OcrPassRequest {
        file_id,
        pages: &[1, 2],
        chars_per_page: &[400, 0],
        language: Some("en"),
        source: &FakePages,
        store: &adapter,
        cancel: &cancel,
    };
    let pass = pass(Arc::clone(&engine));
    let first = pass.run(request());
    assert!(matches!(
        first,
        seeky_engine::indexing::OcrOutcome::Finished(ref finished) if finished.written
    ));
    assert_eq!(engine.calls.lock().unwrap().len(), 1);

    let second = pass.run(request());
    let seeky_engine::indexing::OcrOutcome::Finished(finished) = second else {
        panic!("expected a finished pass");
    };
    assert_eq!(
        engine.calls.lock().unwrap().len(),
        1,
        "the unchanged page reuses its stored text"
    );
    assert!(
        !finished.written,
        "nothing changed, so nothing is rewritten"
    );
    assert_eq!(
        finished.pages,
        vec![seeky_extract::OcrPageOutcome::Transcribed { chars: 14 }]
    );

    // SPEC-0009-R20: another engine revision reads and writes nothing. Another
    // preprocessing version reads the page again, and its row names the new engine.
    let next = Arc::new(FakeEngine {
        identity: OcrCapabilityIdentity::Asset {
            asset_id: "ocr/ppocrv6-tiny".into(),
            revision: "next-revision".into(),
        },
        calls: Mutex::new(Vec::new()),
    });
    let upgraded = |preprocessing_version| {
        OcrPass::new(
            OcrRunConfig {
                preprocessing_version,
                ..OcrRunConfig::default()
            },
            OcrAvailability::Ready,
            Vec::new(),
            steady(),
            Arc::new(FakeClock::new(0)) as Arc<dyn Clock>,
            Arc::new(NoPressure(AtomicBool::new(false))) as Arc<dyn OcrMemorySignal>,
            Arc::new(OcrEngineSlot::fixed(Arc::clone(&next) as Arc<dyn OcrEngine>)),
        )
    };
    let revision = || {
        let snapshot = store.read().unwrap();
        let (file, _) = snapshot.ocr_provenance(FileId(file_id)).unwrap();
        file.expect("a file row").engine_revision
    };
    let third = upgraded(OcrRunConfig::default().preprocessing_version).run(request());
    assert!(matches!(
        third,
        seeky_engine::indexing::OcrOutcome::Finished(ref finished) if !finished.written
    ));
    assert!(next.calls.lock().unwrap().is_empty());
    assert_eq!(revision(), "2ba1506");

    let fourth = upgraded(OcrRunConfig::default().preprocessing_version + 1).run(request());
    assert!(matches!(
        fourth,
        seeky_engine::indexing::OcrOutcome::Finished(ref finished) if finished.written
    ));
    assert_eq!(next.calls.lock().unwrap().len(), 1);
    assert_eq!(revision(), "next-revision");
}

/// An engine whose text of a page carries a date of its own.
struct DatedEngine(OcrCapabilityIdentity);

impl OcrEngine for DatedEngine {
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
        let month = if bytes.first() == Some(&1) {
            "10/2025"
        } else {
            "05/2026"
        };
        Ok(OcrPageText {
            text: format!("Invoice {month}"),
            lines: Vec::new(),
            mean_confidence: Some(0.8),
            stage_timings: None,
        })
    }
}

// SPEC-0006-R56: a scan that takes two passes has the dates of all its pages,
// not only of those of the last one.
#[test]
fn the_dates_of_a_scan_are_those_of_every_page() {
    let (dir, store, _) = seeded("ocr-store-dates");
    let root = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: FileRecord {
                root_id: root.clone(),
                path: dir.join("corpus").join("paper.pdf"),
                title: "paper".into(),
                ext: "pdf".into(),
                size: 10,
                modified: 1_700_000_000,
                modified_ns: 1_700_000_000_000_000_000,
                file_key: None,
                language: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: String::new(),
            },
            passages: Vec::new(),
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let file_id = store
        .read()
        .unwrap()
        .file_id_by_rel_path(&root, "paper.pdf")
        .unwrap()
        .unwrap();
    let identity = OcrCapabilityIdentity::Asset {
        asset_id: "ocr/ppocrv6-tiny".into(),
        revision: "2ba1506".into(),
    };
    let one_page_a_pass = OcrPass::new(
        OcrRunConfig {
            max_pages_per_pass: 1,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        Vec::new(),
        steady(),
        Arc::new(FakeClock::new(0)) as Arc<dyn Clock>,
        Arc::new(NoPressure(AtomicBool::new(false))) as Arc<dyn OcrMemorySignal>,
        Arc::new(OcrEngineSlot::fixed(
            Arc::new(DatedEngine(identity)) as Arc<dyn OcrEngine>
        )),
    );
    let adapter = StoreOcrProvenance::new(store.clone(), VERSION, None);
    let cancel = CancelToken::new();
    for _pass in 0..2 {
        one_page_a_pass.run(OcrPassRequest {
            file_id: file_id.0,
            pages: &[1, 2],
            chars_per_page: &[0, 0],
            language: None,
            source: &FakePages,
            store: &adapter,
            cancel: &cancel,
        });
    }

    let dates = store.read().unwrap().file_doc_context(file_id).unwrap();
    let dates = dates.expect("the scan has dates");
    assert!(
        dates.contains("2025-10") && dates.contains("2026-05"),
        "{dates}"
    );
}
