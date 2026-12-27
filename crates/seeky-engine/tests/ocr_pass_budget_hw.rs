//! Manual OCR pass-budget benchmark for ADR-0060 (plan step S4.5).
//!
//! It runs the product `OcrPass` against the installed PP-OCRv6 pack on a
//! pre-rendered synthetic page repeated over 24 page slots, once without the
//! wall-clock budget (the pre-change behavior) and once with the provisional
//! 10,000 ms budget, and reports the time to the first committed pass and the
//! total wall time. The page raster is a raw RGB file outside the repository;
//! no user document, file name, or recognized text is read or written.
//!
//! Run it manually:
//!
//! ```powershell
//! $env:SEEKY_ORT_LIB = "<onnxruntime.dll>"
//! $env:SEEKY_OCR_DIR = "<ppocrv6-tiny revision dir>"
//! $env:SEEKY_OCR_PAGE_RAW = "<1200x1600 RGB8 page>"
//! cargo test -p seeky-engine --features hw-tests --test ocr_pass_budget_hw -- --ignored --nocapture
//! ```
#![cfg(feature = "hw-tests")]
#![allow(
    clippy::expect_used,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::unwrap_used
)]

use seeky_core::{
    CancelToken, FileSignature, GovernorMode, NoopEventSink, OcrEngine, OcrFileOutcome,
    SessionConfig,
};
use seeky_engine::indexing::{
    NoMemoryPressure, OcrAvailability, OcrEngineSlot, OcrOutcome, OcrPageSource, OcrPass,
    OcrPassRequest, OcrProvenanceStore, OcrReadError, OcrRunConfig, OcrWrite, OcrWriteError,
    RawOcrFileRow, RawOcrPageRow, SystemClock,
};
use seeky_extract::{PageImage, RasterError};
use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The synthetic page's width, matching the speed-test probe (SPEC-0012-R59).
const WIDTH: u32 = 1_200;
/// The synthetic page's height.
const HEIGHT: u32 = 1_600;
/// Pages in each measured pass sequence.
const PAGES: u32 = 24;
/// The provisional budget (ADR-0060).
const BUDGET_MS: u32 = 10_000;
/// The pre-change bound: one pass over every page.
const UNBOUNDED_MS: u32 = 120_000;

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

/// The installed PP-OCRv6 engine, or `None` to skip when the manual
/// environment is absent.
fn ocr_engine() -> Option<Arc<dyn OcrEngine>> {
    let library = env_path("SEEKY_ORT_LIB")?;
    let model_dir = std::env::var_os("SEEKY_OCR_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())?;
    let cache = std::env::temp_dir().join(format!("seeky-ocr-pass-bench-{}", std::process::id()));
    let registry = ModelRegistry::init(
        OrtRuntimeConfig {
            ort_library_path: library,
            cache_dir: cache,
            webgpu_library_path: None,
        },
        Arc::new(NoopEventSink),
    )
    .expect("initialize ONNX Runtime");
    let manifest = registry
        .inspect_manifest(&model_dir, false)
        .expect("the PP-OCRv6 manifest");
    Some(
        registry
            .load_ocr_engine(&manifest, &SessionConfig::default())
            .expect("load the OCR engine"),
    )
}

/// A page source that returns the same pre-rendered page for every slot and
/// counts renders, so a resumed pass re-rendering a committed page is visible.
struct FixedPage {
    bytes: Arc<Vec<u8>>,
    rendered: AtomicUsize,
}

impl OcrPageSource for FixedPage {
    fn page(&self, page: u32) -> Result<PageImage, RasterError> {
        self.rendered.fetch_add(1, Ordering::SeqCst);
        PageImage::new(page, WIDTH, HEIGHT, (*self.bytes).clone(), 300, 1)
    }
}

/// The version of the file that each pass of this run reads.
const VERSION: FileSignature = FileSignature {
    size: 1,
    modified_ns: 1_000_000_000,
};

/// In-memory provenance with commit timestamps.
#[derive(Default)]
struct Store {
    file: Mutex<Option<RawOcrFileRow>>,
    pages: Mutex<Vec<RawOcrPageRow>>,
    commits: Mutex<Vec<(Instant, u32)>>,
}

impl OcrProvenanceStore for Store {
    fn file_version(&self) -> FileSignature {
        VERSION
    }

    fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
        Ok(self.file.lock().expect("file").clone())
    }

    fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
        Ok(self.pages.lock().expect("pages").clone())
    }

    fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
        let mut pages = self.pages.lock().expect("pages");
        for page in &write.pages {
            pages.retain(|row| row.page != i64::from(page.page));
            pages.push(RawOcrPageRow {
                page: i64::from(page.page),
                mean_confidence: page.mean_confidence,
                raster_sha256: page.raster_sha256.to_vec(),
                text_sha256: page.text_sha256.to_vec(),
                characters: i64::from(page.characters),
                stored_text: write
                    .passages
                    .iter()
                    .find(|passage| passage.page == page.page)
                    .map(|passage| passage.text.clone()),
                engine_id: write.file.engine_id.clone(),
                engine_revision: write.file.engine_revision.clone(),
                preprocessing_version: i64::from(write.file.preprocessing_version),
                source: Some(VERSION),
            });
        }
        pages.sort_by_key(|row| row.page);
        *self.file.lock().expect("file") = Some(RawOcrFileRow {
            engine_id: write.file.engine_id.clone(),
            engine_revision: write.file.engine_revision.clone(),
            preprocessing_version: i64::from(write.file.preprocessing_version),
            outcome: seeky_engine::indexing::outcome_label(
                write.file.outcome.unwrap_or(OcrFileOutcome::TextOnly),
            )
            .to_string(),
            pages_total: i64::from(write.file.pages_total),
            pages_ocred: i64::from(write.file.pages_ocred),
        });
        self.commits.lock().expect("commits").push((
            Instant::now(),
            u32::try_from(write.pages.len()).unwrap_or(u32::MAX),
        ));
        Ok(())
    }
}

fn pass(engine: &Arc<dyn OcrEngine>, max_pass_ms: u32) -> OcrPass {
    OcrPass::new(
        OcrRunConfig {
            max_pass_ms,
            max_pages_per_pass: 500,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        vec!["en".into(), "pt".into()],
        Arc::new(|| GovernorMode::Default),
        Arc::new(SystemClock),
        Arc::new(NoMemoryPressure),
        OcrEngineSlot::fixed(Arc::clone(engine)).into(),
    )
}

/// Run passes until the file is complete; return (start, commit times, rendered
/// pages).
fn run_sequence(engine: &Arc<dyn OcrEngine>, max_pass_ms: u32, bytes: Arc<Vec<u8>>) -> Measured {
    let pass = pass(engine, max_pass_ms);
    let source = FixedPage {
        bytes,
        rendered: AtomicUsize::new(0),
    };
    let store = Store::default();
    let pages: Vec<u32> = (1..=PAGES).collect();
    let chars = vec![0_u32; PAGES as usize];
    let cancel = CancelToken::new();
    let started = Instant::now();
    let mut passes = 0_u32;
    loop {
        passes = passes.saturating_add(1);
        let outcome = pass.run(OcrPassRequest {
            file_id: 1,
            pages: &pages,
            chars_per_page: &chars,
            language: Some("en"),
            source: &source,
            store: &store,
            cancel: &cancel,
        });
        match outcome {
            OcrOutcome::Finished(finished) => {
                if matches!(finished.file_outcome, OcrFileOutcome::Ocred { .. }) {
                    break;
                }
            }
            OcrOutcome::Deferred { .. } => break,
        }
        assert!(passes < PAGES, "the pass makes progress on every run");
    }
    let commits = store.commits.lock().expect("commits").clone();
    Measured {
        first_commit: commits
            .first()
            .map(|(at, _)| at.saturating_duration_since(started)),
        total: started.elapsed(),
        commits: u32::try_from(commits.len()).unwrap_or(u32::MAX),
        passes,
        rendered: u32::try_from(source.rendered.load(Ordering::SeqCst)).unwrap_or(u32::MAX),
    }
}

struct Measured {
    first_commit: Option<Duration>,
    total: Duration,
    commits: u32,
    passes: u32,
    rendered: u32,
}

#[test]
#[ignore = "manual OCR pass-budget benchmark; needs SEEKY_ORT_LIB, SEEKY_OCR_DIR, SEEKY_OCR_PAGE_RAW"]
fn ocr_pass_budget_before_after_hw() {
    let Some(engine) = ocr_engine() else {
        eprintln!("skipping: set SEEKY_ORT_LIB, SEEKY_OCR_DIR, and SEEKY_OCR_PAGE_RAW");
        return;
    };
    let Some(path) = env_path("SEEKY_OCR_PAGE_RAW") else {
        eprintln!("skipping: SEEKY_OCR_PAGE_RAW is not a file");
        return;
    };
    let bytes = Arc::new(std::fs::read(path).expect("read the synthetic page"));
    assert_eq!(
        bytes.len(),
        (WIDTH * HEIGHT * 3) as usize,
        "the page is 1200x1600 RGB8"
    );

    let before = run_sequence(&engine, UNBOUNDED_MS, Arc::clone(&bytes));
    let after = run_sequence(&engine, BUDGET_MS, Arc::clone(&bytes));

    println!(
        "S45 before_first_commit_ms={} before_total_ms={} before_commits={} before_passes={} before_rendered={}",
        ms(before.first_commit),
        before.total.as_millis(),
        before.commits,
        before.passes,
        before.rendered
    );
    println!(
        "S45 after_first_commit_ms={} after_total_ms={} after_commits={} after_passes={} after_rendered={}",
        ms(after.first_commit),
        after.total.as_millis(),
        after.commits,
        after.passes,
        after.rendered
    );

    assert_eq!(
        before.rendered, PAGES,
        "the unbounded pass renders each page once"
    );
    assert_eq!(
        after.rendered, PAGES,
        "the budgeted passes resume without re-rendering committed pages"
    );
    assert!(
        after.first_commit < before.first_commit,
        "the first commit lands earlier with the budget"
    );
}

fn ms(value: Option<Duration>) -> String {
    value
        .map(|value| value.as_millis().to_string())
        .unwrap_or_else(|| "none".to_string())
}
