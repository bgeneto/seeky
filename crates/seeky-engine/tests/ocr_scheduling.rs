//! The OCR pass's requirement tests (SPEC-0009 R11-R15, R19-R22, R25-R28).
//!
//! Hardware-free: a fake `OcrEngine`, a fake page source, a fake provenance
//! store, a fake governor mode, a fake clock, and a fake memory signal. No
//! sleep is ever a synchronization point, no network is touched, and every
//! fixture is synthetic. The fake engine encodes the page number in the first
//! pixel byte, so a call count per page is observable.

use seeky_core::{
    CancelToken, FileSignature, GovernorMode, ImageInput, InferError, LaneActivity,
    OcrCapabilityIdentity, OcrEngine, OcrLine, OcrPageText, OcrTier, Processor, ProviderKind,
};
use seeky_engine::indexing::{
    Clock, FakeClock, LaneWork, NoMemoryPressure, OcrAvailability, OcrEngineSlot,
    OcrFileProvenance, OcrFinished, OcrInterrupt, OcrJobSummary, OcrMemorySignal, OcrOutcome,
    OcrPageProvenance, OcrPageSource, OcrPass, OcrPassHooks, OcrPassRequest, OcrProvenanceStore,
    OcrReadError, OcrRunConfig, OcrWrite, OcrWriteError, RawOcrFileRow, RawOcrPageRow,
    decode_provenance, outcome_label, page_hashes,
};
use seeky_extract::{
    OcrFailure, OcrFileOutcome, OcrPageOutcome, OcrUnavailableReason, PageImage, RasterError,
};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The lazy loader an `OcrEngineSlot` is built over.
type EngineLoader = Arc<dyn Fn() -> Option<Arc<dyn OcrEngine>> + Send + Sync>;

/// A page source that renders synthetic pages: `rgb[0]` is the page number.
struct FakePages {
    rendered: Mutex<Vec<u32>>,
    cancel_on: Option<u32>,
    cancel: Option<Arc<CancelToken>>,
    /// Advance this clock after each render, so a pass's wall-clock budget is
    /// exercised without sleeping.
    advance: Option<(Arc<FakeClock>, i64)>,
    /// Observe each rendered page, to flip a governor mode between pages.
    on_page: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    /// The file cannot be read at this page, one time.
    unreadable_once: Mutex<Option<u32>>,
}

impl FakePages {
    fn new() -> Self {
        Self {
            rendered: Mutex::new(Vec::new()),
            cancel_on: None,
            cancel: None,
            advance: None,
            on_page: None,
            unreadable_once: Mutex::new(None),
        }
    }

    fn cancelling_on(page: u32, cancel: &Arc<CancelToken>) -> Self {
        Self {
            cancel_on: Some(page),
            cancel: Some(Arc::clone(cancel)),
            ..Self::new()
        }
    }

    /// A source whose clock advances after every rendered page.
    fn advancing(clock: Arc<FakeClock>, step_ms: i64) -> Self {
        Self {
            advance: Some((clock, step_ms)),
            ..Self::new()
        }
    }

    /// A source that observes each rendered page.
    fn on_page(mut self, hook: Arc<dyn Fn(u32) + Send + Sync>) -> Self {
        self.on_page = Some(hook);
        self
    }

    fn rendered(&self) -> Vec<u32> {
        self.rendered.lock().expect("rendered").clone()
    }
}

/// The synthetic raster of one page.
fn page_image(page: u32) -> PageImage {
    PageImage::new(
        page,
        1,
        1,
        vec![u8::try_from(page).unwrap_or(0), 7, 9],
        300,
        1,
    )
    .expect("a 1x1 raster")
}

/// The raster hash of the synthetic page the fake source renders.
fn raster_of(page: u32) -> [u8; 32] {
    page_hashes(&page_image(page), "").0
}

impl OcrPageSource for FakePages {
    fn page(&self, page: u32) -> Result<PageImage, RasterError> {
        if self.cancel_on == Some(page)
            && let Some(cancel) = &self.cancel
        {
            cancel.cancel();
        }
        if self
            .unreadable_once
            .lock()
            .expect("unreadable")
            .take_if(|unreadable| *unreadable == page)
            .is_some()
        {
            return Err(RasterError::Unreadable(std::io::ErrorKind::NotFound));
        }
        if let Some(hook) = &self.on_page {
            hook(page);
        }
        self.rendered.lock().expect("rendered").push(page);
        let image = page_image(page);
        if let Some((clock, step_ms)) = &self.advance {
            clock.advance(*step_ms);
        }
        Ok(image)
    }
}

/// What a test does inside the reading of a page; `true` fails the page.
type OnRead = Arc<dyn Fn(u32, &CancelToken) -> bool + Send + Sync>;

/// A counting OCR engine. `rgb[0]` selects the page's text; a blank page has
/// none; `fail_on` returns a runtime error.
struct FakeEngine {
    identity: OcrCapabilityIdentity,
    calls: Mutex<Vec<u32>>,
    languages: Vec<String>,
    blank: Vec<u32>,
    fail_on: Option<u32>,
    on_read: Option<OnRead>,
    provider: Mutex<ProviderKind>,
}

impl FakeEngine {
    fn new() -> Self {
        Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "ocr/ppocrv6-tiny".into(),
                revision: "2ba1506".into(),
            },
            calls: Mutex::new(Vec::new()),
            languages: vec!["pt".into(), "en".into()],
            blank: Vec::new(),
            fail_on: None,
            on_read: None,
            provider: Mutex::new(ProviderKind::Cpu),
        }
    }

    fn calls(&self) -> Vec<u32> {
        self.calls.lock().expect("calls").clone()
    }

    fn run_on(&self, provider: ProviderKind) {
        *self.provider.lock().expect("provider") = provider;
    }
}

impl OcrEngine for FakeEngine {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn supported_languages(&self) -> &[String] {
        &self.languages
    }

    fn active_provider(&self) -> ProviderKind {
        *self.provider.lock().expect("provider")
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        let ImageInput::Rgb8 { bytes, .. } = image else {
            return Err(InferError::Cancelled);
        };
        let page = u32::from(*bytes.first().unwrap_or(&0));
        self.calls.lock().expect("calls").push(page);
        let failed = self.on_read.as_ref().is_some_and(|hook| hook(page, cancel));
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        if failed || self.fail_on == Some(page) {
            return Err(InferError::NonFiniteOutput);
        }
        if self.blank.contains(&page) {
            return Ok(OcrPageText {
                text: "   ".into(),
                lines: Vec::new(),
                mean_confidence: None,
                stage_timings: None,
            });
        }
        let text = format!("page {page} verbatim text");
        Ok(OcrPageText {
            text: text.clone(),
            lines: vec![OcrLine {
                text,
                confidence: Some(0.9),
            }],
            mean_confidence: Some(0.9),
            stage_timings: None,
        })
    }
}

/// The version of the file that a pass of these tests reads, and the one after a change.
const VERSION: FileSignature = FileSignature {
    size: 40,
    modified_ns: 1_000_000_000,
};
const CHANGED: FileSignature = FileSignature {
    size: 41,
    modified_ns: 2_000_000_000,
};

/// A provenance store in memory.
#[derive(Default)]
struct FakeStore {
    changed: AtomicBool,
    file: Mutex<Option<RawOcrFileRow>>,
    pages: Mutex<Vec<RawOcrPageRow>>,
    writes: Mutex<Vec<OcrWrite>>,
    fail_writes: AtomicBool,
    fail_reads: AtomicBool,
}

impl FakeStore {
    fn with_provenance(file: RawOcrFileRow, pages: Vec<RawOcrPageRow>) -> Self {
        Self {
            file: Mutex::new(Some(file)),
            pages: Mutex::new(pages),
            ..Self::default()
        }
    }

    fn writes(&self) -> Vec<OcrWrite> {
        self.writes.lock().expect("writes").clone()
    }

    fn readable(&self) -> Result<(), OcrReadError> {
        if self.fail_reads.load(Ordering::SeqCst) {
            Err(OcrReadError)
        } else {
            Ok(())
        }
    }

    /// The file changes: every stored page is of the version before.
    fn change_file(&self) {
        self.changed.store(true, Ordering::SeqCst);
    }

    fn pages(&self) -> Vec<RawOcrPageRow> {
        let mut pages = self.pages.lock().expect("pages").clone();
        pages.sort_by_key(|row| row.page);
        pages
    }
}

impl OcrProvenanceStore for FakeStore {
    fn file_version(&self) -> FileSignature {
        if self.changed.load(Ordering::SeqCst) {
            CHANGED
        } else {
            VERSION
        }
    }

    fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
        self.readable()?;
        Ok(self.file.lock().expect("file").clone())
    }

    fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
        self.readable()?;
        Ok(self.pages.lock().expect("pages").clone())
    }

    fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
        if self.fail_writes.load(Ordering::SeqCst) {
            return Err(OcrWriteError::Store);
        }
        // Like the real writer, a commit replaces the replaced pages and the
        // file row, so a following pass sees what this one stored.
        *self.file.lock().expect("file") = Some(RawOcrFileRow {
            engine_id: write.file.engine_id.clone(),
            engine_revision: write.file.engine_revision.clone(),
            preprocessing_version: i64::from(write.file.preprocessing_version),
            outcome: outcome_label(write.file.outcome.unwrap_or(OcrFileOutcome::TextOnly)).into(),
            pages_total: i64::from(write.file.pages_total),
            pages_ocred: i64::from(write.file.pages_ocred),
        });
        let mut pages = self.pages.lock().expect("pages");
        pages.retain(|row| {
            !write
                .replaced_pages
                .contains(&u32::try_from(row.page).unwrap_or(0))
        });
        for row in pages.iter_mut() {
            let page = u32::try_from(row.page).unwrap_or(0);
            if write.confirmed_pages.contains(&page) {
                row.source = Some(self.file_version());
            }
        }
        for page in &write.pages {
            pages.push(RawOcrPageRow {
                source: Some(self.file_version()),
                ..page_row_of(page, &write)
            });
        }
        drop(pages);
        self.writes.lock().expect("writes").push(write);
        Ok(())
    }
}

fn steady(mode: GovernorMode) -> Arc<dyn Fn() -> GovernorMode + Send + Sync> {
    Arc::new(move || mode)
}

struct Pressure(AtomicBool);

impl OcrMemorySignal for Pressure {
    fn under_pressure(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

struct Harness {
    pass: OcrPass,
    engine: Arc<FakeEngine>,
    slot: Arc<OcrEngineSlot>,
    clock: Arc<FakeClock>,
    loads: Arc<AtomicUsize>,
    pressure: Arc<Pressure>,
}

impl Harness {
    fn with(
        config: OcrRunConfig,
        availability: OcrAvailability,
        mode: GovernorMode,
        loader: Option<EngineLoader>,
    ) -> Self {
        Self::with_mode_hooks(
            config,
            availability,
            steady(mode),
            OcrPassHooks::default(),
            loader,
        )
    }

    fn with_mode_hooks(
        config: OcrRunConfig,
        availability: OcrAvailability,
        mode: Arc<dyn Fn() -> GovernorMode + Send + Sync>,
        hooks: OcrPassHooks,
        loader: Option<EngineLoader>,
    ) -> Self {
        let engine = Arc::new(FakeEngine::new());
        let loads = Arc::new(AtomicUsize::new(0));
        let slot = Arc::new(match loader {
            Some(loader) => OcrEngineSlot::new(loader),
            None => {
                let counting = Arc::clone(&engine);
                let loads_for_loader = Arc::clone(&loads);
                OcrEngineSlot::new(Arc::new(move || {
                    loads_for_loader.fetch_add(1, Ordering::SeqCst);
                    Some(Arc::clone(&counting) as Arc<dyn OcrEngine>)
                }))
            }
        });
        let clock = Arc::new(FakeClock::new(1_000));
        let pressure = Arc::new(Pressure(AtomicBool::new(false)));
        let pass = OcrPass::new(
            config,
            availability,
            vec!["pt".into(), "en".into()],
            mode,
            Arc::clone(&clock) as Arc<dyn Clock>,
            Arc::clone(&pressure) as Arc<dyn OcrMemorySignal>,
            Arc::clone(&slot),
        )
        .with_hooks(hooks);
        Self {
            pass,
            engine,
            slot,
            clock,
            loads,
            pressure,
        }
    }

    fn plain() -> Self {
        Self::with(
            OcrRunConfig::default(),
            OcrAvailability::Ready,
            GovernorMode::Default,
            None,
        )
    }

    fn run(&self, file_id: i64, pages: &[u32], chars: &[u32], store: &FakeStore) -> OcrOutcome {
        self.run_with(file_id, pages, chars, Some("en"), &FakePages::new(), store)
    }

    fn run_with(
        &self,
        file_id: i64,
        pages: &[u32],
        chars: &[u32],
        language: Option<&str>,
        source: &FakePages,
        store: &FakeStore,
    ) -> OcrOutcome {
        let cancel = CancelToken::new();
        self.pass.run(OcrPassRequest {
            file_id,
            pages,
            chars_per_page: chars,
            language,
            source,
            store,
            cancel: &cancel,
        })
    }
}

// SPEC-0007-R50 / SPEC-0009-R26: the pause boundary releases the OCR session
// immediately, without waiting for the idle timeout.
#[test]
fn memory_pressure_releases_ocr_session_immediately() {
    let harness = Harness::plain();
    harness.slot.engine().expect("load the OCR engine");
    assert!(harness.slot.is_loaded());
    assert!(harness.pass.release_now());
    assert!(!harness.slot.is_loaded());
    assert!(!harness.pass.release_now(), "idempotent");
}

fn finished(outcome: OcrOutcome) -> OcrFinished {
    match outcome {
        OcrOutcome::Finished(finished) => finished,
        OcrOutcome::Deferred { interrupt } => panic!("expected a finished pass, got {interrupt:?}"),
    }
}

/// The raw row a commit leaves behind for one page.
fn page_row_of(page: &OcrPageProvenance, write: &OcrWrite) -> RawOcrPageRow {
    RawOcrPageRow {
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
    }
}

fn active_identity_row() -> RawOcrFileRow {
    RawOcrFileRow {
        engine_id: "ocr/ppocrv6-tiny".into(),
        engine_revision: "2ba1506".into(),
        preprocessing_version: 1,
        outcome: "ocred".into(),
        pages_total: 2,
        pages_ocred: 2,
    }
}

/// A file row whose recorded candidate count is `pages_total`.
fn provenance_row(pages_total: i64) -> RawOcrFileRow {
    RawOcrFileRow {
        pages_total,
        pages_ocred: pages_total,
        ..active_identity_row()
    }
}

fn page_row(page: u32, raster: [u8; 32], characters: i64) -> RawOcrPageRow {
    RawOcrPageRow {
        page: i64::from(page),
        mean_confidence: Some(0.8),
        raster_sha256: raster.to_vec(),
        text_sha256: [1_u8; 32].to_vec(),
        characters,
        stored_text: Some(format!("page {page} verbatim text")),
        engine_id: "ocr/ppocrv6-tiny".into(),
        engine_revision: "2ba1506".into(),
        preprocessing_version: 1,
        source: Some(VERSION),
    }
}

/// The revision of the model that was there before the one of [`FakeEngine`].
const OLD: &str = "old-revision";

fn old_model_row(pages_total: i64) -> RawOcrFileRow {
    RawOcrFileRow {
        engine_id: "ocr/old".into(),
        engine_revision: OLD.into(),
        ..provenance_row(pages_total)
    }
}

fn old_model_page(page: u32, raster: [u8; 32]) -> RawOcrPageRow {
    RawOcrPageRow {
        engine_id: "ocr/old".into(),
        engine_revision: OLD.into(),
        ..page_row(page, raster, 20)
    }
}

/// The revision in each stored page row, in page order.
fn revisions(store: &FakeStore) -> Vec<String> {
    store
        .pages()
        .into_iter()
        .map(|row| row.engine_revision)
        .collect()
}

// SPEC-0009-R11: a page at or above the threshold is never transcribed, so a
// page never carries both a text-layer passage and an OCR duplicate.
#[test]
fn page_above_threshold_is_never_ocrd() {
    let harness = Harness::plain();
    let source = FakePages::new();
    let store = FakeStore::default();
    // Page 1 has 1,200 characters, page 2 has 3: only page 2 is a candidate.
    let outcome = finished(harness.run_with(1, &[1, 2], &[1_200, 3], Some("en"), &source, &store));
    assert_eq!(source.rendered(), vec![2]);
    assert_eq!(harness.engine.calls(), vec![2]);
    assert_eq!(
        outcome.pages,
        vec![OcrPageOutcome::Transcribed { chars: 20 }]
    );
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 1 });

    // Both pages carry a text layer: no render, no call, no write.
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome =
        finished(harness.run_with(2, &[1, 2], &[1_200, 900], Some("en"), &source, &store));
    assert!(source.rendered().is_empty());
    assert_eq!(harness.engine.calls(), vec![2]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::TextOnly);
    assert!(store.writes().is_empty());
}

// SPEC-0009-R12: the candidate mark is derived at extraction time, so a
// threshold change re-marks candidates on the next pass and creates no
// generation, re-embeds nothing, and rewrites no stored text.
#[test]
fn threshold_change_marks_candidates_on_the_next_pass() {
    let strict = Harness::with(
        OcrRunConfig {
            text_threshold_chars_per_page: 10,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        GovernorMode::Default,
        None,
    );
    let source = FakePages::new();
    let store = FakeStore::default();
    // Both pages are above a threshold of 10 characters: nothing to do.
    let outcome = finished(strict.run_with(1, &[1, 2], &[12, 30], Some("en"), &source, &store));
    assert_eq!(outcome.file_outcome, OcrFileOutcome::TextOnly);
    assert!(strict.engine.calls().is_empty());
    // No generation, no vector, and no stored text of its own.
    assert!(store.writes().is_empty());

    // The same document under the 40-character default marks both pages.
    let loose = Harness::plain();
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome = finished(loose.run_with(1, &[1, 2], &[12, 30], Some("en"), &source, &store));
    assert_eq!(source.rendered(), vec![1, 2]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });
    assert_eq!(store.writes().len(), 1);
}

// SPEC-0009-R13: a page with no recognised text is `NoText`, not a failure, and
// never makes the file partial on its own.
#[test]
fn blank_page_is_no_text_not_a_failure() {
    let mut engine = FakeEngine::new();
    engine.blank = vec![1];
    let engine = Arc::new(engine);
    let pass = OcrPass::new(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        vec!["en".into()],
        steady(GovernorMode::Default),
        Arc::new(FakeClock::new(0)),
        Arc::new(NoMemoryPressure),
        Arc::new(OcrEngineSlot::fixed(
            Arc::clone(&engine) as Arc<dyn OcrEngine>
        )),
    );
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome = finished(pass.run(OcrPassRequest {
        file_id: 1,
        pages: &[1],
        chars_per_page: &[0],
        language: Some("en"),
        source: &source,
        store: &store,
        cancel: &CancelToken::new(),
    }));
    assert_eq!(outcome.pages, vec![OcrPageOutcome::NoText]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 0 });
    let writes = store.writes();
    assert_eq!(writes.len(), 1);
    // No text means no passage, but the page's provenance is still recorded.
    assert!(writes[0].passages.is_empty());
    assert_eq!(writes[0].pages.len(), 1);
    assert_eq!(writes[0].pages[0].characters, 0);
}

// SPEC-0009-R30, ADR-0058: the page budget is per pass; a later pass reuses
// committed pages and continues with the next candidate, then completes.
#[test]
fn ocr_page_budget_is_per_pass_and_resumes() {
    let config = OcrRunConfig {
        max_pages_per_pass: 1,
        ..OcrRunConfig::default()
    };
    let harness = Harness::with(config, OcrAvailability::Ready, GovernorMode::Default, None);
    let source = FakePages::new();
    let store = FakeStore::default();
    let pages = [1, 2, 3];
    let chars = [0, 0, 0];

    let first = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(
        first.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 1,
            pages_skipped: 2
        }
    );
    assert_eq!(first.summary.pages_deferred, 2);
    assert_eq!(harness.engine.calls(), vec![1]);

    let second = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(
        second.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 2,
            pages_skipped: 1
        }
    );
    assert_eq!(second.summary.pages_deferred, 1);
    assert_eq!(harness.engine.calls(), vec![1, 2]);

    let third = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(third.file_outcome, OcrFileOutcome::Ocred { pages: 3 });
    assert_eq!(third.summary.pages_deferred, 0);
    assert_eq!(harness.engine.calls(), vec![1, 2, 3]);
}

// SPEC-0009-R32, ADR-0060: the wall-clock budget stops a pass before the next
// page, commits the pages done, and a resumed pass folds them without
// re-rendering.
#[test]
fn ocr_pass_commits_incrementally_at_time_budget_and_resumes_without_redoing_pages() {
    let config = OcrRunConfig {
        max_pass_ms: 10_000,
        ..OcrRunConfig::default()
    };
    let harness = Harness::with(config, OcrAvailability::Ready, GovernorMode::Default, None);
    // Each rendered page spends 6 s of the 10 s budget.
    let source = FakePages::advancing(Arc::clone(&harness.clock), 6_000);
    let store = FakeStore::default();
    let pages = [1, 2, 3, 4, 5];
    let chars = [0_u32; 5];

    let first = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(
        first.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 2,
            pages_skipped: 3
        }
    );
    assert_eq!(first.summary.pages_deferred, 3);
    assert_eq!(source.rendered(), vec![1, 2]);

    let second = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(
        second.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 4,
            pages_skipped: 1
        }
    );
    assert_eq!(second.summary.pages_deferred, 1);
    assert_eq!(
        source.rendered(),
        vec![1, 2, 3, 4],
        "the resumed pass folds committed pages instead of re-rendering"
    );

    let third = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(third.file_outcome, OcrFileOutcome::Ocred { pages: 5 });
    assert_eq!(third.summary.pages_deferred, 0);
    assert_eq!(
        source.rendered(),
        vec![1, 2, 3, 4, 5],
        "each page is rendered exactly once across the budgeted passes"
    );
    assert_eq!(harness.engine.calls(), vec![1, 2, 3, 4, 5]);
}

/// What a pass reports, in order.
type Reports = Arc<Mutex<Vec<Option<LaneWork>>>>;

fn recording_hooks() -> (OcrPassHooks, Reports) {
    let reports = Reports::default();
    let hooks = OcrPassHooks {
        report_activity: Arc::new({
            let reports = Arc::clone(&reports);
            move |work| reports.lock().expect("reports").push(work)
        }),
        ..OcrPassHooks::default()
    };
    (hooks, reports)
}

fn page_of_two(page: u32, processor: Option<Processor>) -> Option<LaneWork> {
    Some(LaneWork {
        activity: LaneActivity::Ocr {
            page,
            total_pages: 2,
        },
        processor,
    })
}

// SPEC-0007-R76: each page says where it runs, so a fallback inside a page shows
// at the next one.
#[test]
fn an_ocr_page_says_where_it_runs() {
    let (hooks, reports) = recording_hooks();
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    harness.engine.run_on(ProviderKind::WebGpu);
    let source = FakePages::new().on_page(Arc::new({
        let engine = Arc::clone(&harness.engine);
        move |page| {
            if page == 1 {
                engine.run_on(ProviderKind::Cpu);
            }
        }
    }));
    let store = FakeStore::default();
    finished(harness.run_with(1, &[1, 2], &[0, 0], Some("en"), &source, &store));
    assert_eq!(
        *reports.lock().expect("reports"),
        vec![
            page_of_two(1, Some(Processor::Gpu)),
            page_of_two(2, Some(Processor::Cpu)),
            None
        ]
    );
}

// SPEC-0007-R76: a page that no model reads names no processor.
#[test]
fn a_page_without_an_engine_names_no_processor() {
    let store = FakeStore::default();
    finished(Harness::plain().run(1, &[1, 2], &[0, 0], &store));
    // The stored pages are of the version before, so they are compared again.
    store.change_file();

    let (hooks, reports) = recording_hooks();
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::NotReady(OcrUnavailableReason::PackAbsent),
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert!(harness.engine.calls().is_empty());
    assert_eq!(
        *reports.lock().expect("reports"),
        vec![page_of_two(1, None), page_of_two(2, None), None]
    );
}

// SPEC-0009-R32: a page slower than the whole budget still gets its one
// attempt; the pass then commits it as a counted partial.
#[test]
fn ocr_pass_always_commits_at_least_one_page() {
    let config = OcrRunConfig {
        max_pass_ms: 1_000,
        ..OcrRunConfig::default()
    };
    let harness = Harness::with(config, OcrAvailability::Ready, GovernorMode::Default, None);
    // The first render alone spends ten times the budget.
    let source = FakePages::advancing(Arc::clone(&harness.clock), 10_000);
    let store = FakeStore::default();

    let outcome =
        finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
    assert_eq!(source.rendered(), vec![1], "the first page is always tried");
    assert_eq!(harness.engine.calls(), vec![1]);
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 1,
            pages_skipped: 2
        }
    );
    assert_eq!(outcome.summary.pages_deferred, 2);
}

// SPEC-0009-R32, R23: the pass yields to an active query between pages, not
// inside one.
#[test]
fn ocr_pass_yields_to_an_active_query_between_pages() {
    let yields = Arc::new(AtomicUsize::new(0));
    let hooks = OcrPassHooks {
        yield_to_queries: Arc::new({
            let yields = Arc::clone(&yields);
            move |_| {
                yields.fetch_add(1, Ordering::SeqCst);
            }
        }),
        report_activity: Arc::new(|_| {}),
        benchmark_quiesced: Arc::new(|| false),
        ..OcrPassHooks::default()
    };
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    let store = FakeStore::default();
    let outcome = finished(harness.run_with(
        1,
        &[1, 2, 3],
        &[0, 0, 0],
        Some("en"),
        &FakePages::new(),
        &store,
    ));
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 3 });
    assert_eq!(
        yields.load(Ordering::SeqCst),
        3,
        "one yield before each page"
    );
}

// SPEC-0007-R6, SPEC-0009-R32: the first page of a pass, and so each picture,
// gives way too, and the pass still reads one page when its time is over.
#[test]
fn the_first_page_of_a_pass_waits_for_a_search() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let hooks = OcrPassHooks {
        yield_to_queries: Arc::new({
            let order = Arc::clone(&order);
            move |_| order.lock().expect("order").push("wait".to_string())
        }),
        ..OcrPassHooks::default()
    };
    let harness = Harness::with_mode_hooks(
        OcrRunConfig {
            max_pass_ms: 0,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    let mut pages = FakePages::new();
    pages.on_page = Some(Arc::new({
        let order = Arc::clone(&order);
        move |page| order.lock().expect("order").push(format!("draw {page}"))
    }));
    let outcome = finished(harness.run_with(
        1,
        &[1, 2, 3],
        &[0, 0, 0],
        Some("en"),
        &pages,
        &FakeStore::default(),
    ));
    assert_eq!(*order.lock().expect("order"), ["wait", "draw 1"]);
    assert_eq!(outcome.summary.pages_deferred, 2);
}

// SPEC-0009-R34, ADR-0060 item 3: a pause after a page commits the pages done
// as a counted partial instead of discarding the pass.
#[test]
fn ocr_pass_paused_mid_pass_commits_completed_pages() {
    let paused = Arc::new(AtomicBool::new(false));
    let mode = {
        let paused = Arc::clone(&paused);
        Arc::new(move || {
            if paused.load(Ordering::SeqCst) {
                GovernorMode::Paused
            } else {
                GovernorMode::Default
            }
        }) as Arc<dyn Fn() -> GovernorMode + Send + Sync>
    };
    let source = FakePages::new().on_page(Arc::new({
        let paused = Arc::clone(&paused);
        move |page| {
            if page == 1 {
                paused.store(true, Ordering::SeqCst);
            }
        }
    }));
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        mode,
        OcrPassHooks::default(),
        None,
    );
    let store = FakeStore::default();
    let outcome =
        finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
    assert_eq!(source.rendered(), vec![1], "the pause starts no next page");
    assert_eq!(harness.engine.calls(), vec![1]);
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 1,
            pages_skipped: 2
        }
    );
    assert_eq!(outcome.summary.pages_deferred, 2);
    assert_eq!(store.writes().len(), 1, "the finished page is committed");
}

// SPEC-0012-R55, SPEC-0009-R19: a change of the mode can move the engine to
// another processor while a long file is read. The next page uses the engine of
// the new mode; another engine stays out of the file.
#[test]
fn ocr_pass_asks_for_the_engine_again_after_a_change_of_the_governor() {
    for (revision, first_reads, second_reads) in [
        ("2ba1506", vec![1], vec![2, 3]),
        ("another", vec![1, 2, 3], vec![]),
    ] {
        let mut second = FakeEngine::new();
        second.identity = OcrCapabilityIdentity::Asset {
            asset_id: "ocr/ppocrv6-tiny".into(),
            revision: revision.into(),
        };
        let engines = [Arc::new(FakeEngine::new()), Arc::new(second)];
        let loader: EngineLoader = Arc::new({
            let engines = engines.clone();
            let loads = AtomicUsize::new(0);
            move || {
                let load = loads.fetch_add(1, Ordering::SeqCst).min(1);
                Some(Arc::clone(&engines[load]) as Arc<dyn OcrEngine>)
            }
        });
        let changes = Arc::new(AtomicU64::new(0));
        let hooks = OcrPassHooks {
            governor_changes: Arc::new({
                let changes = Arc::clone(&changes);
                move || changes.load(Ordering::SeqCst)
            }),
            ..OcrPassHooks::default()
        };
        let harness = Harness::with_mode_hooks(
            OcrRunConfig::default(),
            OcrAvailability::Ready,
            steady(GovernorMode::Default),
            hooks,
            Some(loader),
        );
        // As the engine does while the first page is read: it releases the
        // engine, and the change is counted.
        let slot = Arc::clone(&harness.slot);
        let source = FakePages::new().on_page(Arc::new(move |page| {
            if page == 1 {
                slot.unload();
                changes.store(1, Ordering::SeqCst);
            }
        }));
        let store = FakeStore::default();
        let outcome =
            finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
        assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 3 });
        assert_eq!(engines[0].calls(), first_reads);
        assert_eq!(engines[1].calls(), second_reads);
    }
}

// SPEC-0007-R77: the thread of a long pass asks for its place before each page.
#[test]
fn ocr_pass_takes_its_place_before_each_page() {
    let placed = Arc::new(AtomicUsize::new(0));
    let hooks = OcrPassHooks {
        place_thread: Arc::new({
            let placed = Arc::clone(&placed);
            move || {
                placed.fetch_add(1, Ordering::SeqCst);
            }
        }),
        ..OcrPassHooks::default()
    };
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    let store = FakeStore::default();
    let source = FakePages::new();
    finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
    assert_eq!(placed.load(Ordering::SeqCst), 3);
}

// SPEC-0007-R78: the pass notes its core after each page that the engine read, and not for
// a page that is stored already.
#[test]
fn ocr_pass_notes_its_core_after_each_page() {
    let noted = Arc::new(AtomicUsize::new(0));
    let hooks = OcrPassHooks {
        note_core: Arc::new({
            let noted = Arc::clone(&noted);
            move || {
                noted.fetch_add(1, Ordering::SeqCst);
            }
        }),
        ..OcrPassHooks::default()
    };
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    let store = FakeStore::default();
    let source = FakePages::new();
    finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
    assert_eq!(noted.load(Ordering::SeqCst), 3);
    finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
    assert_eq!(noted.load(Ordering::SeqCst), 3);
}

// SPEC-0012-R60, SPEC-0009-R34: the speed-test guard is not the user's pause;
// a pass that sees it between pages commits the pages done and keeps the rest.
#[test]
fn ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken() {
    let quiesced = Arc::new(AtomicBool::new(false));
    let hooks = OcrPassHooks {
        yield_to_queries: Arc::new(|_| {}),
        report_activity: Arc::new(|_| {}),
        benchmark_quiesced: Arc::new({
            let quiesced = Arc::clone(&quiesced);
            move || quiesced.load(Ordering::SeqCst)
        }),
        ..OcrPassHooks::default()
    };
    let source = FakePages::new().on_page(Arc::new({
        let quiesced = Arc::clone(&quiesced);
        move |page| {
            if page == 1 {
                quiesced.store(true, Ordering::SeqCst);
            }
        }
    }));
    let harness = Harness::with_mode_hooks(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        steady(GovernorMode::Default),
        hooks,
        None,
    );
    let store = FakeStore::default();
    let outcome =
        finished(harness.run_with(1, &[1, 2, 3], &[0, 0, 0], Some("en"), &source, &store));
    assert_eq!(source.rendered(), vec![1], "the guard starts no next page");
    assert_eq!(harness.engine.calls(), vec![1]);
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 1,
            pages_skipped: 2
        }
    );
    assert_eq!(outcome.summary.pages_deferred, 2);
    assert_eq!(store.writes().len(), 1, "the finished page is committed");
}

// SPEC-0009-R14: with no pack, a candidate page produces no passages, the file
// records `ImageOnly` once, no engine is called, and nothing is retried.
#[test]
fn scanned_page_without_the_pack_is_image_only_and_not_retried() {
    let harness = Harness::with(
        OcrRunConfig::default(),
        OcrAvailability::NotReady(OcrUnavailableReason::PackAbsent),
        GovernorMode::Default,
        None,
    );
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome = finished(harness.run_with(1, &[1, 2], &[0, 0], Some("en"), &source, &store));
    assert!(harness.engine.calls().is_empty());
    assert!(source.rendered().is_empty());
    assert_eq!(
        outcome.pages,
        vec![OcrPageOutcome::ImageOnly, OcrPageOutcome::ImageOnly]
    );
    assert_eq!(outcome.file_outcome, OcrFileOutcome::ImageOnly);
    assert!(outcome.file_outcome.is_permanent_skip());
    assert!(store.writes().is_empty());
    assert_eq!(harness.loads.load(Ordering::SeqCst), 0);

    // A recoverable state is `Unavailable`, never the permanent skip.
    let harness = Harness::with(
        OcrRunConfig::default(),
        OcrAvailability::NotReady(OcrUnavailableReason::LanguagePackMissing),
        GovernorMode::Default,
        None,
    );
    let store = FakeStore::default();
    let outcome = finished(harness.run_with(1, &[1], &[0], Some("en"), &FakePages::new(), &store));
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::Unavailable {
            reason: OcrUnavailableReason::LanguagePackMissing
        }
    );
    assert!(!outcome.file_outcome.is_permanent_skip());
    assert!(harness.engine.calls().is_empty());
}

// SPEC-0009-R15: a language outside a declared set is skipped as a typed,
// counted outcome and never transcribed.
#[test]
fn unsupported_language_is_skipped_not_transcribed() {
    let mut engine = FakeEngine::new();
    engine.languages = vec!["en".into()];
    let engine = Arc::new(engine);
    let pass = OcrPass::new(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        vec!["en".into()],
        steady(GovernorMode::Default),
        Arc::new(FakeClock::new(0)),
        Arc::new(NoMemoryPressure),
        Arc::new(OcrEngineSlot::fixed(
            Arc::clone(&engine) as Arc<dyn OcrEngine>
        )),
    );
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome = finished(pass.run(OcrPassRequest {
        file_id: 1,
        pages: &[1, 2],
        chars_per_page: &[0, 0],
        language: Some("de"),
        source: &source,
        store: &store,
        cancel: &CancelToken::new(),
    }));
    assert!(engine.calls().is_empty());
    assert!(source.rendered().is_empty());
    assert_eq!(
        outcome.pages,
        vec![
            OcrPageOutcome::UnsupportedLanguage {
                language: "de".into()
            };
            2
        ]
    );
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 0,
            pages_skipped: 2
        }
    );
    assert_eq!(outcome.summary.pages_skipped, 2);
    assert!(store.writes().is_empty());
}

// SPEC-0009-R19: provenance keeps page granularity, with the raster and text
// hashes this spec adds.
#[test]
fn ocr_provenance_records_page_granularity() {
    let harness = Harness::plain();
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome = finished(harness.run_with(7, &[1, 2], &[0, 0], Some("en"), &source, &store));
    assert!(outcome.written);
    let writes = store.writes();
    let write = &writes[0];
    assert_eq!(write.file_id, 7);
    assert_eq!(write.pages.len(), 2);
    assert_eq!(write.pages[0].page, 1);
    assert_eq!(write.pages[1].page, 2);
    assert_eq!(write.pages[0].mean_confidence, Some(0.9));
    assert_eq!(write.pages[0].raster_sha256, raster_of(1));
    assert_ne!(write.pages[0].text_sha256, write.pages[1].text_sha256);
    assert_eq!(write.file.pages_total, 2);
    assert_eq!(write.file.pages_ocred, 2);
    // The passage is the verbatim page text with its page number (R10, R21).
    assert_eq!(write.passages.len(), 2);
    assert_eq!(write.passages[0].page, 1);
    assert_eq!(write.passages[0].text, "page 1 verbatim text");
}

// SPEC-0009-R19: the stored identity is `OcrEngine::identity()`, so no
// fabricated model identity is persisted.
#[test]
fn provenance_identity_comes_from_the_engine_identity() {
    let harness = Harness::plain();
    let store = FakeStore::default();
    let _ = finished(harness.run(1, &[1], &[0], &store));
    let writes = store.writes();
    let identity = harness.engine.identity();
    assert_eq!(writes[0].file.engine_id, identity.engine_id());
    assert_eq!(writes[0].file.engine_revision, identity.engine_revision());
    assert_eq!(writes[0].file.preprocessing_version, 1);
}

// SPEC-0009-R19: the hashes are content only, so the same pixels and text hash
// identically whatever the file id, name, or path.
#[test]
fn provenance_hashes_are_this_specs_addition_and_path_independent() {
    let first = Harness::plain();
    let one = FakeStore::default();
    let _ = finished(first.run_with(1, &[1], &[0], None, &FakePages::new(), &one));
    let second = Harness::plain();
    let two = FakeStore::default();
    let _ = finished(second.run_with(9_999, &[1], &[0], None, &FakePages::new(), &two));
    let one = one.writes();
    let two = two.writes();
    assert_eq!(one[0].pages[0].raster_sha256, two[0].pages[0].raster_sha256);
    assert_eq!(one[0].pages[0].text_sha256, two[0].pages[0].text_sha256);
    assert_eq!(one[0].pages[0].raster_sha256, raster_of(1));

    // Different pixels hash differently.
    let third = Harness::plain();
    let other = FakeStore::default();
    let _ = finished(third.run_with(1, &[1, 2], &[1_200, 0], None, &FakePages::new(), &other));
    assert_ne!(other.writes()[0].pages[0].raster_sha256, raster_of(1));
    assert_eq!(other.writes()[0].pages[0].page, 2);
}

// SPEC-0009-R19: a missing, malformed, or unknown provenance record is treated
// as absent — a re-OCR candidate — and never panics or aborts the job.
#[test]
fn malformed_provenance_is_treated_as_absent() {
    let malformed = [
        // The preprocessing version is not a `u32`.
        RawOcrFileRow {
            preprocessing_version: -1,
            ..active_identity_row()
        },
        // The outcome label is free text, not one of the six labels.
        RawOcrFileRow {
            outcome: "half-transcribed, ask a human".into(),
            ..active_identity_row()
        },
    ];
    for row in malformed {
        let harness = Harness::plain();
        let store = FakeStore::with_provenance(
            row,
            vec![RawOcrPageRow {
                page: 0,
                mean_confidence: None,
                raster_sha256: vec![0, 1, 2],
                text_sha256: vec![3],
                characters: -5,
                stored_text: None,
                engine_id: String::new(),
                engine_revision: String::new(),
                preprocessing_version: -1,
                source: None,
            }],
        );
        let outcome = finished(harness.run(1, &[1], &[0], &store));
        // The page was transcribed again rather than reused or failed.
        assert_eq!(harness.engine.calls(), vec![1]);
        assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 1 });
    }

    // An unknown outcome label decodes without inventing a typed reason, and a
    // negative preprocessing version makes the whole record absent.
    let decoded = decode_provenance(
        Some(RawOcrFileRow {
            outcome: "unavailable".into(),
            pages_ocred: 0,
            ..active_identity_row()
        }),
        Vec::new(),
    )
    .expect("the identity is still readable");
    assert!(decoded.file.outcome.is_none());
    assert_eq!(decoded.file.engine_id, "ocr/ppocrv6-tiny");
    assert!(
        decode_provenance(
            Some(RawOcrFileRow {
                preprocessing_version: -1,
                ..active_identity_row()
            }),
            Vec::new()
        )
        .is_none()
    );
    assert!(decode_provenance(None, Vec::new()).is_none());
}

// SPEC-0009-R20: a page of a changed file whose picture is the same keeps its stored
// text without any engine call.
#[test]
fn unchanged_pages_reuse_stored_text_without_engine_calls() {
    let harness = Harness::plain();
    let store = FakeStore::with_provenance(
        provenance_row(2),
        vec![page_row(1, raster_of(1), 20), page_row(2, [9_u8; 32], 20)],
    );
    store.change_file();
    let outcome = finished(harness.run(1, &[1, 2], &[0, 0], &store));
    // Page 1's raster hash matches: page 2 alone is transcribed.
    assert_eq!(harness.engine.calls(), vec![2]);
    assert_eq!(
        outcome.pages,
        vec![
            OcrPageOutcome::Transcribed { chars: 20 },
            OcrPageOutcome::Transcribed { chars: 20 }
        ]
    );
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });
    let writes = store.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].pages.len(), 1);
    assert_eq!(writes[0].pages[0].page, 2);
    assert_eq!(writes[0].replaced_pages, vec![2]);
    assert_eq!(writes[0].confirmed_pages, vec![1]);
}

// SPEC-0009-R20: after a change of the file a changed page alone is
// re-transcribed, and its old passages are replaced in the one write.
#[test]
fn changed_page_is_reocred_alone_and_its_old_passages_replaced() {
    let harness = Harness::plain();
    let store = FakeStore::with_provenance(
        provenance_row(2),
        // Page 1's recorded raster is stale; page 2's is current.
        vec![page_row(1, [4_u8; 32], 20), page_row(2, raster_of(2), 20)],
    );
    store.change_file();
    let outcome = finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert_eq!(harness.engine.calls(), vec![1]);
    let writes = store.writes();
    let write = &writes[0];
    assert_eq!(
        write.pages.iter().map(|row| row.page).collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(write.passages.len(), 1);
    assert_eq!(write.passages[0].page, 1);
    assert_eq!(write.replaced_pages, vec![1]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });
}

// SPEC-0009-R20: another OCR model renders, reads, and writes nothing. Another
// preprocessing version still reads the page again.
#[test]
fn a_new_ocr_model_leaves_read_pages_alone() {
    let harness = Harness::plain();
    let store = FakeStore::with_provenance(old_model_row(1), vec![old_model_page(1, raster_of(1))]);
    let source = FakePages::new();
    let outcome = finished(harness.run_with(1, &[1], &[0], Some("en"), &source, &store));
    assert!(source.rendered().is_empty());
    assert!(harness.engine.calls().is_empty());
    assert!(!outcome.written);
    assert!(store.writes().is_empty());
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 1 });

    let upgraded = OcrPass::new(
        OcrRunConfig {
            preprocessing_version: 2,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        vec!["en".into()],
        steady(GovernorMode::Default),
        Arc::new(FakeClock::new(0)),
        Arc::new(NoMemoryPressure),
        Arc::new(OcrEngineSlot::fixed(
            Arc::new(FakeEngine::new()) as Arc<dyn OcrEngine>
        )),
    );
    let _ = finished(upgraded.run(OcrPassRequest {
        file_id: 1,
        pages: &[1],
        chars_per_page: &[0],
        language: Some("en"),
        source: &FakePages::new(),
        store: &store,
        cancel: &CancelToken::new(),
    }));
    assert_eq!(store.writes()[0].pages.len(), 1);
    assert_eq!(revisions(&store), ["2ba1506"]);
}

// SPEC-0009-R22: a paused governor starts no page at all and commits nothing.
#[test]
fn paused_governor_starts_no_ocr_page() {
    let harness = Harness::with(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        GovernorMode::Paused,
        None,
    );
    let source = FakePages::new();
    let store = FakeStore::default();
    let outcome = harness.run_with(1, &[1, 2], &[0, 0], Some("en"), &source, &store);
    assert_eq!(
        outcome,
        OcrOutcome::Deferred {
            interrupt: OcrInterrupt::Paused
        }
    );
    assert!(source.rendered().is_empty());
    assert!(harness.engine.calls().is_empty());
    assert!(store.writes().is_empty());
    assert_eq!(harness.loads.load(Ordering::SeqCst), 0);
}

// SPEC-0009-R22: `full_speed` may raise concurrency to the maximum but never
// changes the tier or relaxes the CPU bounds.
#[test]
fn full_speed_raises_concurrency_but_not_the_tier() {
    let default = Harness::plain();
    assert_eq!(default.pass.effective_concurrency(), 1);
    let fast = Harness::with(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        GovernorMode::FullSpeed,
        None,
    );
    assert_eq!(fast.pass.effective_concurrency(), 2);
    assert_eq!(
        fast.engine.tier(),
        OcrTier::CpuDefault,
        "full_speed never changes the OCR tier"
    );
    // A wider configured value is clamped to the maximum the spec allows.
    let wide = Harness::with(
        OcrRunConfig {
            concurrency: 8,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        GovernorMode::Default,
        None,
    );
    assert_eq!(wide.pass.effective_concurrency(), 2);
}

// SPEC-0009-R22: a page's image is never held beyond the concurrency cap.
#[test]
fn ocr_never_exceeds_the_configured_concurrency() {
    for concurrency in [1_u8, 2] {
        let harness = Harness::with(
            OcrRunConfig {
                concurrency,
                ..OcrRunConfig::default()
            },
            OcrAvailability::Ready,
            GovernorMode::Default,
            None,
        );
        let store = FakeStore::default();
        let outcome = finished(harness.run(1, &[1, 2, 3], &[0, 0, 0], &store));
        assert!(
            outcome.in_flight_high <= u32::from(concurrency),
            "in-flight {} exceeded the configured {concurrency}",
            outcome.in_flight_high
        );
        assert_eq!(outcome.pages.len(), 3);
    }
}

// SPEC-0009-R25: a cancelled pass commits no passage and no provenance for the
// file, so it leaves no partial file behind.
#[test]
fn cancelled_ocr_leaves_no_partial_file() {
    let harness = Harness::plain();
    let cancel = Arc::new(CancelToken::new());
    let source = FakePages::cancelling_on(2, &cancel);
    let store = FakeStore::default();
    let outcome = harness.pass.run(OcrPassRequest {
        file_id: 1,
        pages: &[1, 2],
        chars_per_page: &[0, 0],
        language: Some("en"),
        source: &source,
        store: &store,
        cancel: &cancel,
    });
    assert_eq!(
        outcome,
        OcrOutcome::Deferred {
            interrupt: OcrInterrupt::Cancelled
        }
    );
    // Page 2's call honours the cancel inside the decoder; page 1's work is
    // discarded with it, because the file commits nothing.
    assert_eq!(harness.engine.calls(), vec![1, 2]);
    assert!(store.writes().is_empty());
}

// SPEC-0009-R25: on resume only the pages without committed text are
// transcribed.
#[test]
fn resume_reocrs_only_uncommitted_pages() {
    let harness = Harness::plain();
    // Page 1 is committed from an earlier pass; page 2 is not.
    let store =
        FakeStore::with_provenance(active_identity_row(), vec![page_row(1, raster_of(1), 20)]);
    let outcome = finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert_eq!(harness.engine.calls(), vec![2]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });
    let writes = store.writes();
    assert_eq!(writes[0].pages.len(), 1);
    assert_eq!(writes[0].pages[0].page, 2);
}

// SPEC-0009-R33, ADR-0060 item 4: a resumed pass starts at the first page
// without stored provenance and folds the stored outcomes of the committed
// pages, so it never rasterizes a page it already has.
#[test]
fn ocr_resume_skips_pages_with_stored_provenance_without_rendering_them() {
    let harness = Harness::plain();
    // A four-page scan whose first two pages committed in earlier passes; page
    // 2 recorded no recognised text.
    let store = FakeStore::with_provenance(
        provenance_row(4),
        vec![page_row(1, raster_of(1), 20), page_row(2, raster_of(2), 0)],
    );
    let source = FakePages::new();
    let outcome =
        finished(harness.run_with(1, &[1, 2, 3, 4], &[0, 0, 0, 0], Some("en"), &source, &store));
    // The committed pages are folded from their rows: no render, no engine call.
    assert_eq!(source.rendered(), vec![3, 4]);
    assert_eq!(harness.engine.calls(), vec![3, 4]);
    assert_eq!(
        outcome.pages,
        vec![
            OcrPageOutcome::Transcribed { chars: 20 },
            OcrPageOutcome::NoText,
            OcrPageOutcome::Transcribed { chars: 20 },
            OcrPageOutcome::Transcribed { chars: 20 },
        ]
    );
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 3 });
    assert_eq!(outcome.summary.pages_deferred, 0);
    // Only the new pages are written; a committed page is not rewritten.
    let writes = store.writes();
    assert_eq!(
        writes[0]
            .pages
            .iter()
            .map(|row| row.page)
            .collect::<Vec<_>>(),
        vec![3, 4]
    );
    assert!(writes[0].replaced_pages.is_empty());
}

// SPEC-0009-R33: total pages rasterized for a file over all its passes is its
// page count, so a page cap is no longer quadratic work.
#[test]
fn resumed_ocr_pass_never_rasterizes_committed_pages() {
    let harness = Harness::with(
        OcrRunConfig {
            max_pages_per_pass: 2,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        GovernorMode::Default,
        None,
    );
    let source = FakePages::new();
    let store = FakeStore::default();
    let pages = [1, 2, 3, 4, 5];
    let chars = [0_u32; 5];

    let first = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(
        first.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 2,
            pages_skipped: 3
        }
    );
    assert_eq!(source.rendered(), vec![1, 2]);

    let second = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(
        second.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 4,
            pages_skipped: 1
        }
    );
    assert_eq!(
        source.rendered(),
        vec![1, 2, 3, 4],
        "a resumed pass never renders a committed page"
    );

    let third = finished(harness.run_with(1, &pages, &chars, Some("en"), &source, &store));
    assert_eq!(third.file_outcome, OcrFileOutcome::Ocred { pages: 5 });
    assert_eq!(
        source.rendered(),
        vec![1, 2, 3, 4, 5],
        "each page is rasterized exactly once across every pass"
    );
    assert_eq!(harness.engine.calls(), vec![1, 2, 3, 4, 5]);
}

// SPEC-0009-R33, R20: a page of another preprocessing version is rendered and read
// again, and a page of another version of the file is rendered and keeps its stored
// text only while its pixels hash the same.
#[test]
fn changed_identity_or_content_falls_back_to_raster_hash_reuse() {
    // A changed preprocessing version re-OCRs the file: every page is rendered and
    // transcribed again (R20).
    let harness = Harness::plain();
    let stale = FakeStore::with_provenance(
        RawOcrFileRow {
            preprocessing_version: 0,
            ..provenance_row(2)
        },
        [1, 2]
            .map(|page| RawOcrPageRow {
                preprocessing_version: 0,
                ..page_row(page, raster_of(page), 20)
            })
            .into(),
    );
    let source = FakePages::new();
    let outcome = finished(harness.run_with(1, &[1, 2], &[0, 0], Some("en"), &source, &stale));
    assert_eq!(source.rendered(), vec![1, 2]);
    assert_eq!(harness.engine.calls(), vec![1, 2]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });

    // A changed file compares the rasters: page 1's pixels are
    // unchanged and its stored text is reused, page 2 is transcribed again.
    let revalidating = Harness::plain();
    let changed = FakeStore::with_provenance(
        provenance_row(2),
        vec![page_row(1, raster_of(1), 20), page_row(2, [4_u8; 32], 20)],
    );
    let source = FakePages::new();
    changed.change_file();
    let outcome =
        finished(revalidating.run_with(1, &[1, 2], &[0, 0], Some("en"), &source, &changed));
    assert_eq!(
        source.rendered(),
        vec![1, 2],
        "a content change revalidates every page"
    );
    assert_eq!(
        revalidating.engine.calls(),
        vec![2],
        "only the page whose pixels changed is transcribed again"
    );
    assert_eq!(changed.writes()[0].replaced_pages, vec![2]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });
}

// SPEC-0009-R26: sessions are released after the idle window and on memory
// pressure.
#[test]
fn ocr_sessions_unload_on_idle_and_pressure() {
    let harness = Harness::plain();
    let store = FakeStore::default();
    let _ = finished(harness.run(1, &[1], &[0], &store));
    assert!(harness.slot.is_loaded());
    // One second before the idle window nothing is released.
    harness.clock.set(1_000 + 119_000);
    assert!(!harness.pass.release_if_idle());
    assert!(harness.slot.is_loaded());
    // At the window the session is dropped.
    harness.clock.set(1_000 + 120_000);
    assert!(harness.pass.release_if_idle());
    assert!(!harness.slot.is_loaded());

    // A memory-pressure signal releases it without waiting for idleness.
    let store = FakeStore::default();
    let _ = finished(harness.run(1, &[1], &[0], &store));
    assert!(harness.slot.is_loaded());
    assert!(!harness.pass.release_on_pressure());
    harness.pressure.0.store(true, Ordering::SeqCst);
    assert!(harness.pass.release_on_pressure());
    assert!(!harness.slot.is_loaded());
}

// SPEC-0009-R26: the next job after an unload reloads the session and reports
// the cold load.
#[test]
fn next_ocr_job_reloads_after_unload_and_reports_cold_load() {
    let harness = Harness::plain();
    let first = finished(harness.run(1, &[1], &[0], &FakeStore::default()));
    assert!(first.cold_load, "the first pass loads the session");
    assert_eq!(harness.loads.load(Ordering::SeqCst), 1);
    let warm = finished(harness.run(1, &[1], &[0], &FakeStore::default()));
    assert!(!warm.cold_load, "a loaded session is not a cold load");
    assert_eq!(harness.loads.load(Ordering::SeqCst), 1);
    assert!(harness.slot.unload());
    let cold = finished(harness.run(1, &[1], &[0], &FakeStore::default()));
    assert!(cold.cold_load);
    assert_eq!(harness.loads.load(Ordering::SeqCst), 2);
}

// SPEC-0009-R27: a load failure degrades the candidate pages to `ImageOnly`,
// reports once, and never retries the load in a loop.
#[test]
fn engine_load_failure_degrades_to_image_only() {
    let loads = Arc::new(AtomicUsize::new(0));
    let counting = Arc::clone(&loads);
    let loader: EngineLoader = Arc::new(move || {
        counting.fetch_add(1, Ordering::SeqCst);
        None
    });
    let harness = Harness::with(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        GovernorMode::Default,
        Some(loader),
    );
    let store = FakeStore::default();
    let outcome = finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert_eq!(
        outcome.pages,
        vec![OcrPageOutcome::ImageOnly, OcrPageOutcome::ImageOnly]
    );
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::Failed {
            reason: OcrFailure::EngineLoad
        }
    );
    assert_eq!(outcome.failure, Some(OcrFailure::EngineLoad));
    assert!(store.writes().is_empty());
    // A second job reports the cached failure without a second load attempt.
    let second = finished(harness.run(1, &[1], &[0], &store));
    assert_eq!(second.failure, Some(OcrFailure::EngineLoad));
    assert_eq!(loads.load(Ordering::SeqCst), 1);
}

// SPEC-0009-R27: a runtime failure is a typed file failure, reported once, and
// the page is not retried.
#[test]
fn runtime_failure_is_reported_once_and_not_retried() {
    let mut engine = FakeEngine::new();
    engine.fail_on = Some(1);
    let engine = Arc::new(engine);
    let pass = OcrPass::new(
        OcrRunConfig::default(),
        OcrAvailability::Ready,
        vec!["en".into()],
        steady(GovernorMode::Default),
        Arc::new(FakeClock::new(0)),
        Arc::new(NoMemoryPressure),
        Arc::new(OcrEngineSlot::fixed(
            Arc::clone(&engine) as Arc<dyn OcrEngine>
        )),
    );
    let store = FakeStore::default();
    let outcome = finished(pass.run(OcrPassRequest {
        file_id: 1,
        pages: &[1],
        chars_per_page: &[0],
        language: Some("en"),
        source: &FakePages::new(),
        store: &store,
        cancel: &CancelToken::new(),
    }));
    assert_eq!(
        outcome.file_outcome,
        OcrFileOutcome::Failed {
            reason: OcrFailure::EngineRuntime
        }
    );
    assert_eq!(outcome.failure, Some(OcrFailure::EngineRuntime));
    assert_eq!(engine.calls(), vec![1], "one attempt, no retry loop");
}

// SPEC-0009-R28: the per-file detail is counts and a typed outcome only — no
// text, no file name, no path.
#[test]
fn ocr_job_summary_carries_no_text_name_or_path() {
    let harness = Harness::plain();
    let store = FakeStore::default();
    let outcome = finished(harness.run(4242, &[1], &[0], &store));
    let summary = outcome.summary;
    assert_eq!(summary.pages_total, 1);
    assert_eq!(summary.pages_ocrd, 1);
    assert_eq!(summary.pages_skipped, 0);
    let rendered = format!("{summary:?}");
    // The transcribed text and the file are not in the payload.
    assert!(!rendered.contains("verbatim"), "{rendered}");
    assert!(!rendered.contains("4242"), "{rendered}");
    assert!(!rendered.contains('/'), "{rendered}");
    assert!(!rendered.contains('\\'), "{rendered}");
    // The type itself carries nothing but counts and a typed outcome.
    let typed: OcrJobSummary = OcrJobSummary {
        pages_total: 0,
        pages_ocrd: 0,
        pages_skipped: 0,
        pages_deferred: 0,
        outcome: OcrFileOutcome::TextOnly,
    };
    assert_eq!(typed.outcome, OcrFileOutcome::TextOnly);
}

// SPEC-0009-R19/R21: the write carries provenance and OCR passages and nothing
// else — no generation, channel, vector, or file row.
#[test]
fn ocr_write_carries_only_provenance_and_ocr_passages() {
    let harness = Harness::plain();
    let store = FakeStore::default();
    let _ = finished(harness.run(3, &[1], &[0], &store));
    let writes = store.writes();
    let write = &writes[0];
    let file: OcrFileProvenance = write.file.clone();
    assert_eq!(file.pages_total, 1);
    let pages: Vec<&OcrPageProvenance> = write.pages.iter().collect();
    assert_eq!(pages.len(), 1);
    assert_eq!(write.passages.len(), 1);
    // Nothing older to replace on a first pass.
    assert!(write.replaced_pages.is_empty());
    let as_port: &dyn OcrProvenanceStore = &store;
    assert!(as_port.read_file_row(3).expect("read").is_some());
}

// SPEC-0009-R14: a store fault leaves nothing written and does not panic; the
// pass reports that it did not write.
#[test]
fn failed_store_write_leaves_no_partial_file() {
    let harness = Harness::plain();
    let store = FakeStore::default();
    store.fail_writes.store(true, Ordering::SeqCst);
    let outcome = finished(harness.run(1, &[1], &[0], &store));
    assert!(!outcome.written);
    assert!(store.writes().is_empty());
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 1 });
}

// Determinism: two identical passes agree exactly, counts and hashes.
#[test]
fn identical_passes_agree_deterministically() {
    let first = Harness::plain();
    let one = FakeStore::default();
    let a = finished(first.run(1, &[1, 2], &[0, 0], &one));
    let second = Harness::plain();
    let two = FakeStore::default();
    let b = finished(second.run(1, &[1, 2], &[0, 0], &two));
    assert_eq!(a.pages, b.pages);
    assert_eq!(a.summary, b.summary);
    assert_eq!(one.writes()[0].pages, two.writes()[0].pages);
    assert_eq!(
        one.writes()[0].passages,
        two.writes()[0].passages,
        "the same page pixels produce byte-identical text"
    );
}

// SPEC-0009-R30, ADR-0058: the same three-pass budget fixture proves that a
// reused page is never sent to the engine twice and that the file completes.
#[test]
fn ocr_backfill_never_reprocesses_a_page() {
    ocr_page_budget_is_per_pass_and_resumes();
}

#[test]
fn ocr_page_budget_reaches_complete_over_multiple_passes() {
    ocr_page_budget_is_per_pass_and_resumes();
}

// SPEC-0009-R27: a failing page is attempted once per file version and skipped
// on resumed passes, and a final pass where the remaining page fails still
// updates ocr_files out of partial_ocred.
#[test]
fn failed_ocr_page_is_not_retried_across_resumed_passes() {
    // Part 1: page 1 fails on pass 1; pass 2 must skip page 1 (not loop) and transcribe page 2.
    let mut engine = FakeEngine::new();
    engine.fail_on = Some(1);
    let engine = Arc::new(engine);
    let pass = OcrPass::new(
        OcrRunConfig {
            max_pages_per_pass: 1,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        vec!["en".into()],
        steady(GovernorMode::Default),
        Arc::new(FakeClock::new(1_000)),
        Arc::new(NoMemoryPressure),
        Arc::new(OcrEngineSlot::fixed(
            Arc::clone(&engine) as Arc<dyn OcrEngine>
        )),
    );
    let store = FakeStore::default();
    let pages = FakePages::new();
    let cancel = CancelToken::new();

    let p1 = finished(pass.run(OcrPassRequest {
        file_id: 1,
        pages: &[1, 2],
        chars_per_page: &[0, 0],
        language: Some("en"),
        source: &pages,
        store: &store,
        cancel: &cancel,
    }));
    assert_eq!(p1.summary.pages_deferred, 1);

    let p2 = finished(pass.run(OcrPassRequest {
        file_id: 1,
        pages: &[1, 2],
        chars_per_page: &[0, 0],
        language: Some("en"),
        source: &pages,
        store: &store,
        cancel: &cancel,
    }));
    assert_eq!(p2.summary.pages_deferred, 0);
    assert_eq!(
        p2.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 1,
            pages_skipped: 1,
        }
    );
    assert_eq!(
        engine.calls(),
        vec![1, 2],
        "failing page 1 must not be retried on resumed pass 2"
    );

    // Part 2: page 1 succeeds on pass 1 (PartialOcred); page 2 fails on final pass 2;
    // both pages are recorded so a 3rd pass makes zero engine calls.
    let mut engine2 = FakeEngine::new();
    engine2.fail_on = Some(2);
    let engine2 = Arc::new(engine2);
    let pass2 = OcrPass::new(
        OcrRunConfig {
            max_pages_per_pass: 1,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        vec!["en".into()],
        steady(GovernorMode::Default),
        Arc::new(FakeClock::new(1_000)),
        Arc::new(NoMemoryPressure),
        Arc::new(OcrEngineSlot::fixed(
            Arc::clone(&engine2) as Arc<dyn OcrEngine>
        )),
    );
    let store2 = FakeStore::default();
    let q1 = finished(pass2.run(OcrPassRequest {
        file_id: 2,
        pages: &[1, 2],
        chars_per_page: &[0, 0],
        language: Some("en"),
        source: &pages,
        store: &store2,
        cancel: &cancel,
    }));
    assert_eq!(q1.summary.pages_deferred, 1);

    let q2 = finished(pass2.run(OcrPassRequest {
        file_id: 2,
        pages: &[1, 2],
        chars_per_page: &[0, 0],
        language: Some("en"),
        source: &pages,
        store: &store2,
        cancel: &cancel,
    }));
    assert_eq!(q2.summary.pages_deferred, 0);
    assert_eq!(
        q2.file_outcome,
        OcrFileOutcome::PartialOcred {
            pages: 1,
            pages_skipped: 1,
        }
    );
    assert_eq!(engine2.calls(), vec![1, 2]);
    assert_eq!(
        store2.read_page_rows(2).expect("read").len(),
        2,
        "failed page 2 must be recorded in ocr_pages so later passes never retry it"
    );
}

/// Two pages at most of one pass are recognized.
fn two_pages_a_pass() -> Harness {
    Harness::with(
        OcrRunConfig {
            max_pages_per_pass: 2,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        GovernorMode::Default,
        None,
    )
}

fn four_stored_pages() -> Vec<RawOcrPageRow> {
    (1..=4)
        .map(|page| page_row(page, raster_of(page), 20))
        .collect()
}

/// The pages whose row is of this version of the file.
fn current_pages(store: &FakeStore) -> Vec<i64> {
    store
        .pages()
        .iter()
        .filter(|row| row.source == Some(store.file_version()))
        .map(|row| row.page)
        .collect()
}

// SPEC-0009-R33: every page of a changed scan is compared, also when the scan is too
// long for one pass.
#[test]
fn changed_scan_longer_than_one_pass_is_compared_page_by_page() {
    let harness = two_pages_a_pass();
    let mut pages = four_stored_pages();
    for changed in [0, 2, 3] {
        pages[changed].raster_sha256 = vec![4; 32];
    }
    let store = FakeStore::with_provenance(provenance_row(4), pages);
    store.change_file();
    let source = FakePages::new();
    let pages = [1, 2, 3, 4];
    let pass = || finished(harness.run_with(1, &pages, &[0; 4], Some("en"), &source, &store));

    let first = pass();
    assert_eq!(first.summary.pages_deferred, 1);
    assert_eq!(current_pages(&store), [1, 2, 3]);
    assert_eq!(store.writes()[0].file.pages_ocred, 3);

    let second = pass();
    assert_eq!(second.file_outcome, OcrFileOutcome::Ocred { pages: 4 });
    assert_eq!(source.rendered(), [1, 2, 3, 4]);
    assert_eq!(harness.engine.calls(), [1, 3, 4]);
    assert_eq!(current_pages(&store), [1, 2, 3, 4]);
    assert_eq!(store.writes()[1].file.pages_ocred, 4);
}

// SPEC-0009-R20: a scan that the model before read in part is read to its end by the
// new one, and each page keeps the name of its model.
#[test]
fn a_new_ocr_model_reads_only_the_rest_of_a_long_scan() {
    let harness = two_pages_a_pass();
    let row = RawOcrFileRow {
        outcome: "partial_ocred".into(),
        pages_ocred: 2,
        ..old_model_row(5)
    };
    let read = [1, 2].map(|page| old_model_page(page, raster_of(page)));
    let store = FakeStore::with_provenance(row, read.into());
    let source = FakePages::new();
    let pages = [1, 2, 3, 4, 5];
    let pass = || finished(harness.run_with(1, &pages, &[0; 5], Some("en"), &source, &store));

    assert_eq!(pass().summary.pages_deferred, 1);
    let second = pass();
    assert_eq!(second.file_outcome, OcrFileOutcome::Ocred { pages: 5 });
    assert_eq!(source.rendered(), [3, 4, 5]);
    assert_eq!(harness.engine.calls(), [3, 4, 5]);
    assert_eq!(
        revisions(&store),
        [OLD, OLD, "2ba1506", "2ba1506", "2ba1506"]
    );
}

// SPEC-0009-R20: after a change of the file, a page with the same picture keeps the
// text of the model before, and the new one reads only the other.
#[test]
fn an_unchanged_picture_keeps_its_text_with_another_model() {
    let harness = Harness::plain();
    let store = FakeStore::with_provenance(
        old_model_row(2),
        vec![old_model_page(1, raster_of(1)), old_model_page(2, [9; 32])],
    );
    store.change_file();
    let outcome = finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert_eq!(harness.engine.calls(), [2]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 2 });
    assert_eq!(store.writes()[0].confirmed_pages, [1]);
    assert_eq!(store.writes()[0].replaced_pages, [2]);
    assert_eq!(revisions(&store), [OLD, "2ba1506"]);
}

// SPEC-0009-R20, R27: a page on which the model before failed is not tried again
// because of the new one.
#[test]
fn a_failed_page_waits_for_a_change_of_the_file_not_of_the_model() {
    let harness = Harness::plain();
    let row = RawOcrFileRow {
        outcome: "failed".into(),
        pages_ocred: 1,
        ..old_model_row(1)
    };
    let failed = RawOcrPageRow {
        text_sha256: vec![0; 32],
        characters: 0,
        stored_text: None,
        ..old_model_page(1, raster_of(1))
    };
    let store = FakeStore::with_provenance(row, vec![failed]);
    let source = FakePages::new();
    let pass = || finished(harness.run_with(1, &[1], &[0], Some("en"), &source, &store));

    assert!(matches!(pass().file_outcome, OcrFileOutcome::Failed { .. }));
    assert!(source.rendered().is_empty());
    assert!(store.writes().is_empty());

    store.change_file();
    assert_eq!(pass().file_outcome, OcrFileOutcome::Ocred { pages: 1 });
    assert_eq!(harness.engine.calls(), [1]);
}

// SPEC-0009-R19, R20: a file row that says less than its pages do is written again,
// although no page is looked at. A reading that another model ended early left such
// a row.
#[test]
fn a_file_row_that_no_longer_fits_its_pages_is_written_again() {
    let harness = Harness::plain();
    let row = RawOcrFileRow {
        outcome: "partial_ocred".into(),
        ..old_model_row(2)
    };
    let read = [1, 2].map(|page| old_model_page(page, raster_of(page)));
    let store = FakeStore::with_provenance(row, read.into());
    let outcome = finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert!(harness.engine.calls().is_empty());
    assert!(outcome.written);
    assert_eq!(
        store.writes()[0].file.outcome,
        Some(OcrFileOutcome::Ocred { pages: 2 })
    );
    assert_eq!(revisions(&store), [OLD, OLD]);
}

// SPEC-0009-R27: a page that failed is read again when the file changes, also when
// its picture is the same.
#[test]
fn a_failed_page_of_a_changed_scan_is_read_again() {
    let harness = Harness::plain();
    let failed = RawOcrPageRow {
        text_sha256: vec![0; 32],
        characters: 0,
        stored_text: None,
        ..page_row(1, raster_of(1), 0)
    };
    let store = FakeStore::with_provenance(provenance_row(1), vec![failed]);
    store.change_file();
    let outcome = finished(harness.run(1, &[1], &[0], &store));
    assert_eq!(harness.engine.calls(), [1]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 1 });
}

// SPEC-0009-R32, R34: the time limit, a pause, and a file that cannot be read any more
// end a pass that compares, and what it compared is stored.
#[test]
fn a_page_of_a_changed_scan_is_rendered_once() {
    for stopped_by in ["time", "pause", "unreadable"] {
        let paused = Arc::new(AtomicBool::new(false));
        let mode = Arc::clone(&paused);
        let harness = Harness::with_mode_hooks(
            OcrRunConfig {
                max_pass_ms: 1_000,
                ..OcrRunConfig::default()
            },
            OcrAvailability::Ready,
            Arc::new(move || {
                if mode.load(Ordering::SeqCst) {
                    GovernorMode::Paused
                } else {
                    GovernorMode::Default
                }
            }),
            OcrPassHooks::default(),
            None,
        );
        let mut source = FakePages::new();
        match stopped_by {
            "time" => source.advance = Some((Arc::clone(&harness.clock), 600)),
            "pause" => {
                let paused = Arc::clone(&paused);
                source.on_page = Some(Arc::new(move |page| {
                    if page == 2 {
                        paused.store(true, Ordering::SeqCst);
                    }
                }));
            }
            _ => source.unreadable_once = Mutex::new(Some(3)),
        }
        let store = FakeStore::with_provenance(provenance_row(4), four_stored_pages());
        store.change_file();
        let pages = [1, 2, 3, 4];
        let pass = || finished(harness.run_with(1, &pages, &[0; 4], Some("en"), &source, &store));

        let first = pass();
        assert_eq!(first.summary.pages_deferred, 2, "{stopped_by}");
        assert_eq!(current_pages(&store), [1, 2], "{stopped_by}");

        paused.store(false, Ordering::SeqCst);
        let second = pass();
        assert_eq!(second.summary.pages_deferred, 0, "{stopped_by}");
        assert_eq!(source.rendered(), [1, 2, 3, 4], "{stopped_by}");
        assert!(harness.engine.calls().is_empty(), "{stopped_by}");
    }
}

// SPEC-0009-R14, R40: without an engine only stored pages of another version are
// rendered: the same picture keeps its text and any other goes. The job ends.
#[test]
fn without_an_engine_only_stored_pages_are_compared_and_the_job_ends() {
    let absent = OcrAvailability::NotReady(OcrUnavailableReason::PackAbsent);
    let harnesses = [
        Harness::with(OcrRunConfig::default(), absent, GovernorMode::Default, None),
        Harness::with(
            OcrRunConfig::default(),
            OcrAvailability::Ready,
            GovernorMode::Default,
            Some(Arc::new(|| None)),
        ),
    ];
    for harness in harnesses {
        // Page 2 has another picture, page 3 had failed, and page 4 is new.
        let mut stored = four_stored_pages();
        stored.truncate(3);
        stored[1].raster_sha256 = vec![4; 32];
        stored[2].text_sha256 = vec![0; 32];
        let store = FakeStore::with_provenance(provenance_row(3), stored);
        store.change_file();
        let source = FakePages::new();
        let pages = [1, 2, 3, 4];
        let pass = || finished(harness.run_with(1, &pages, &[0; 4], Some("en"), &source, &store));

        let first = pass();
        assert_eq!(first.summary.pages_deferred, 0);
        let write = &store.writes()[0];
        assert_eq!(write.confirmed_pages, [1]);
        assert_eq!(write.replaced_pages, [2, 3]);
        assert!(write.pages.is_empty() && write.passages.is_empty());
        assert!(matches!(
            write.file.outcome,
            Some(OcrFileOutcome::PartialOcred { .. })
        ));
        assert_eq!(write.file.pages_total, 4);
        assert_eq!(write.file.pages_ocred, 1);
        assert_eq!(write.file.engine_revision, "2ba1506");

        let second = pass();
        assert_eq!(second.summary.pages_deferred, 0);
        assert_eq!(store.writes().len(), 1, "nothing is left to do");
        assert_eq!(source.rendered(), [1, 2]);
        assert!(harness.engine.calls().is_empty());

        // With no page left the file is one that waits for OCR.
        store.change_file();
        store.pages.lock().expect("pages")[0].source = Some(VERSION);
        store.pages.lock().expect("pages")[0].raster_sha256 = vec![4; 32];
        let third = pass();
        assert_eq!(third.file_outcome, OcrFileOutcome::ImageOnly);
        assert!(store.pages().is_empty());
    }
}

// SPEC-0009-R19 (F123): when the store cannot be read, nobody knows what is stored: the
// pass ends like one whose write failed, and writes nothing.
#[test]
fn a_read_error_of_the_store_ends_the_pass() {
    let harness = Harness::plain();
    let store = FakeStore::with_provenance(provenance_row(1), vec![page_row(1, raster_of(1), 24)]);
    store.change_file();
    store.fail_reads.store(true, Ordering::SeqCst);

    let outcome = finished(harness.run(1, &[1], &[0], &store));

    assert!(outcome.store_failed);
    assert!(store.writes().is_empty());
    assert!(harness.engine.calls().is_empty());
}

// SPEC-0009-R19, R40 (F123): a stored page whose text cannot be read neither counts nor
// keeps its text, so it is recognized again, alone. Without an engine it is left alone.
#[test]
fn a_page_without_readable_text_is_read_again() {
    let pages = || {
        let unreadable = RawOcrPageRow {
            stored_text: None,
            ..page_row(2, raster_of(2), 24)
        };
        FakeStore::with_provenance(
            provenance_row(2),
            vec![page_row(1, raster_of(1), 24), unreadable],
        )
    };
    let harness = Harness::plain();
    let store = pages();
    finished(harness.run(1, &[1, 2], &[0, 0], &store));
    assert_eq!(harness.engine.calls(), vec![2]);
    assert_eq!(store.writes()[0].replaced_pages, [2]);

    let absent = OcrAvailability::NotReady(OcrUnavailableReason::PackAbsent);
    let harness = Harness::with(OcrRunConfig::default(), absent, GovernorMode::Default, None);
    let store = pages();
    let source = FakePages::new();
    finished(harness.run_with(1, &[1, 2], &[0, 0], Some("en"), &source, &store));
    assert!(store.writes().is_empty());
    assert!(source.rendered().is_empty());
}

// SPEC-0009-R22: the pages of a full-speed pass, whose next one is drawn while
// the engine reads.

/// A harness at full speed, or in `mode`'s mode, over an engine with a hook.
fn harness_reading(
    config: OcrRunConfig,
    mode: Arc<dyn Fn() -> GovernorMode + Send + Sync>,
    on_read: OnRead,
) -> (Harness, Arc<FakeEngine>) {
    let engine = Arc::new(FakeEngine {
        on_read: Some(on_read),
        ..FakeEngine::new()
    });
    let loaded = Arc::clone(&engine);
    let loader: EngineLoader = Arc::new(move || Some(Arc::clone(&loaded) as Arc<dyn OcrEngine>));
    let harness = Harness::with_mode_hooks(
        config,
        OcrAvailability::Ready,
        mode,
        OcrPassHooks::default(),
        Some(loader),
    );
    (harness, engine)
}

/// A mode that a test can change.
type Mode = Arc<Mutex<GovernorMode>>;

fn switched(mode: &Mode) -> Arc<dyn Fn() -> GovernorMode + Send + Sync> {
    let mode = Arc::clone(mode);
    Arc::new(move || *mode.lock().expect("mode"))
}

/// Where each page was read, and which pages were drawn before the reading of
/// the page before them had ended.
#[derive(Default)]
struct Seen {
    read: Mutex<Vec<u32>>,
    readers: Mutex<Vec<(u32, bool)>>,
    drawn_ahead: Mutex<Vec<u32>>,
}

/// Pages 1 to 5 through a pass that records what runs beside what. `on_read` is
/// called while the reading of a page lasts. A page that is read on a thread of
/// its own lasts until the next page is drawn, so that the two meet.
fn five_pages(
    mode: &Mode,
    pressure: bool,
    on_read: impl Fn(u32) + Send + Sync + 'static,
) -> (Vec<(u32, bool)>, Vec<u32>, OcrFinished) {
    let seen = Arc::new(Seen::default());
    let caller = std::thread::current().id();
    let (drawn, next_drawn) = std::sync::mpsc::channel::<u32>();
    let next_drawn = Mutex::new(next_drawn);
    let (harness, _) = harness_reading(OcrRunConfig::default(), switched(mode), {
        let seen = Arc::clone(&seen);
        Arc::new(move |page, _| {
            let elsewhere = std::thread::current().id() != caller;
            seen.readers
                .lock()
                .expect("readers")
                .push((page, elsewhere));
            on_read(page);
            if elsewhere && page < 5 {
                let next_drawn = next_drawn.lock().expect("drawn");
                let limit = std::time::Duration::from_secs(30);
                while next_drawn.recv_timeout(limit).expect("the next page") <= page {}
            }
            seen.read.lock().expect("read").push(page);
            false
        })
    });
    harness.pressure.0.store(pressure, Ordering::SeqCst);
    let source = FakePages::new().on_page({
        let seen = Arc::clone(&seen);
        Arc::new(move |page| {
            if page > 1 && !seen.read.lock().expect("read").contains(&(page - 1)) {
                seen.drawn_ahead.lock().expect("drawn").push(page);
            }
            let _ = drawn.send(page);
        })
    });
    let outcome = finished(harness.run_with(
        1,
        &[1, 2, 3, 4, 5],
        &[0; 5],
        Some("en"),
        &source,
        &FakeStore::default(),
    ));
    let readers = seen.readers.lock().expect("readers").clone();
    let ahead = seen.drawn_ahead.lock().expect("drawn").clone();
    (readers, ahead, outcome)
}

// SPEC-0009-R22: the engine is held inside a page until the next one is drawn.
#[test]
fn full_speed_reads_two_pages_ahead() {
    let mode = Mode::new(Mutex::new(GovernorMode::FullSpeed));
    let (readers, beside, outcome) = five_pages(&mode, false, |_| {});

    assert_eq!(
        readers,
        [(1, true), (2, true), (3, true), (4, true), (5, false)],
        "each page but the last is read while the next is drawn"
    );
    assert_eq!(beside, [2, 3, 4, 5]);
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 5 });
    assert_eq!(outcome.in_flight_high, 2);
}

// SPEC-0009-R22: after full speed, the pages are drawn and read one after the
// other again.
#[test]
fn leaving_full_speed_ends_the_extra_workers() {
    let mode = Mode::new(Mutex::new(GovernorMode::FullSpeed));
    let leaving = Arc::clone(&mode);
    let (readers, beside, outcome) = five_pages(&mode, false, move |page| {
        if page == 2 {
            *leaving.lock().expect("mode") = GovernorMode::Default;
        }
    });

    assert_eq!(
        readers,
        [(1, true), (2, true), (3, false), (4, false), (5, false)]
    );
    assert_eq!(
        beside,
        [2, 3],
        "page 3 was on its way when the mode changed"
    );
    assert_eq!(outcome.file_outcome, OcrFileOutcome::Ocred { pages: 5 });
}

// SPEC-0009-R22, R26: under memory pressure no second picture is made ahead.
#[test]
fn memory_pressure_stops_the_drawing_ahead() {
    let mode = Mode::new(Mutex::new(GovernorMode::FullSpeed));
    let (readers, beside, outcome) = five_pages(&mode, true, |_| {});

    assert!(
        readers.iter().all(|&(_, elsewhere)| !elsewhere),
        "{readers:?}"
    );
    assert!(beside.is_empty(), "{beside:?}");
    assert_eq!(outcome.in_flight_high, 1);
}

// SPEC-0009-R22, R32: a page that the cap of the pass would stop is not drawn.
#[test]
fn the_cap_of_a_pass_stops_the_drawing_ahead() {
    let config = OcrRunConfig {
        max_pages_per_pass: 2,
        ..OcrRunConfig::default()
    };
    let (harness, engine) = harness_reading(
        config,
        steady(GovernorMode::FullSpeed),
        Arc::new(|_, _| false),
    );
    let source = FakePages::new();
    let outcome = finished(harness.run_with(
        1,
        &[1, 2, 3, 4],
        &[0; 4],
        Some("en"),
        &source,
        &FakeStore::default(),
    ));
    assert_eq!(source.rendered(), [1, 2]);
    assert_eq!(engine.calls(), [1, 2]);
    assert_eq!(outcome.summary.pages_deferred, 2);
}

/// How one page of a made-up file goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fate {
    /// Its stored text counts.
    Stored,
    /// Its stored picture is of another version of the file and still the same.
    SamePicture,
    /// The same, and the picture changed.
    ChangedPicture,
    Text,
    Empty,
    EngineFails,
    RenderFails,
    Timeout,
    TooLarge,
    DrawPanics,
    Unreadable,
    CancelledInTheRead,
    PausedInTheRead,
}

struct Fated {
    fates: Vec<Fate>,
    drawn: Mutex<Vec<u32>>,
}

impl OcrPageSource for Fated {
    fn page(&self, page: u32) -> Result<PageImage, RasterError> {
        self.drawn.lock().expect("drawn").push(page);
        match self.fates[page as usize - 1] {
            Fate::RenderFails => Err(RasterError::Render),
            Fate::Timeout => Err(RasterError::Timeout),
            Fate::TooLarge => Err(RasterError::TooLarge),
            Fate::DrawPanics => panic!("the reader of a page panics"),
            Fate::Unreadable => Err(RasterError::Unreadable(std::io::ErrorKind::NotFound)),
            _ => Ok(page_image(page)),
        }
    }
}

/// One pass over pages of these fates: how it ended, what it stored, and the
/// pages that it read and drew.
fn pass_over(fates: &[Fate], cap: u32, mode: GovernorMode) -> (String, String, Vec<u32>, Vec<u32>) {
    let pages: Vec<u32> = (1..=u32::try_from(fates.len()).expect("few pages")).collect();
    let fate = {
        let fates = fates.to_vec();
        move |page: u32| fates[page as usize - 1]
    };
    let mode = Mode::new(Mutex::new(mode));
    let on_read: OnRead = Arc::new({
        let (fate, mode) = (fate.clone(), Arc::clone(&mode));
        move |page, cancel| {
            match fate(page) {
                Fate::CancelledInTheRead => cancel.cancel(),
                Fate::PausedInTheRead => *mode.lock().expect("mode") = GovernorMode::Paused,
                _ => {}
            }
            fate(page) == Fate::EngineFails
        }
    });
    let engine = Arc::new(FakeEngine {
        on_read: Some(on_read),
        blank: pages
            .iter()
            .copied()
            .filter(|&page| fate(page) == Fate::Empty)
            .collect(),
        ..FakeEngine::new()
    });
    let loaded = Arc::clone(&engine);
    let harness = Harness::with_mode_hooks(
        OcrRunConfig {
            max_pages_per_pass: cap,
            ..OcrRunConfig::default()
        },
        OcrAvailability::Ready,
        switched(&mode),
        OcrPassHooks::default(),
        Some(Arc::new(move || {
            Some(Arc::clone(&loaded) as Arc<dyn OcrEngine>)
        })),
    );
    let rows: Vec<RawOcrPageRow> = pages
        .iter()
        .filter_map(|&page| {
            let row = page_row(page, raster_of(page), 20);
            let old = RawOcrPageRow {
                source: Some(CHANGED),
                ..row.clone()
            };
            match fate(page) {
                Fate::Stored => Some(row),
                Fate::SamePicture => Some(old),
                Fate::ChangedPicture => Some(RawOcrPageRow {
                    raster_sha256: vec![4; 32],
                    ..old
                }),
                _ => None,
            }
        })
        .collect();
    let store = FakeStore::with_provenance(provenance_row(pages.len() as i64), rows);
    let source = Fated {
        fates: fates.to_vec(),
        drawn: Mutex::new(Vec::new()),
    };
    let cancel = CancelToken::new();
    let mut outcome = harness.pass.run(OcrPassRequest {
        file_id: 1,
        pages: &pages,
        chars_per_page: &vec![0; pages.len()],
        language: Some("en"),
        source: &source,
        store: &store,
        cancel: &cancel,
    });
    if let OcrOutcome::Finished(finished) = &mut outcome {
        finished.in_flight_high = 0;
    }
    let drawn = source.drawn.lock().expect("drawn").clone();
    (
        format!("{outcome:?}"),
        format!("{:?}", store.writes()),
        engine.calls(),
        drawn,
    )
}

fn any_fate() -> impl proptest::strategy::Strategy<Value = Fate> {
    use Fate::*;
    // The ends of a pass come less often, so that most files are read far.
    proptest::prop_oneof![
        3 => proptest::sample::select(vec![Stored, SamePicture, ChangedPicture, Text, Text, Empty]),
        2 => proptest::sample::select(vec![
            EngineFails, RenderFails, Timeout, TooLarge, DrawPanics,
        ]),
        1 => proptest::sample::select(vec![Unreadable, CancelledInTheRead, PausedInTheRead]),
    ]
}

proptest::proptest! {
    // SPEC-0009-R22: drawing ahead changes when a page is drawn and nothing else.
    #[test]
    fn a_pass_that_draws_ahead_stores_what_one_that_does_not_stores(
        fates in proptest::collection::vec(any_fate(), 1..9),
        cap in 1_u32..9,
    ) {
        let one_by_one = pass_over(&fates, cap, GovernorMode::Default);
        let ahead = pass_over(&fates, cap, GovernorMode::FullSpeed);
        proptest::prop_assert_eq!(&ahead.0, &one_by_one.0, "the outcome");
        proptest::prop_assert_eq!(&ahead.1, &one_by_one.1, "what was stored");
        proptest::prop_assert_eq!(&ahead.2, &one_by_one.2, "the pages read");
        // At most one picture is made that no turn comes for.
        proptest::prop_assert!(ahead.3.starts_with(&one_by_one.3), "{:?}", ahead.3);
        proptest::prop_assert!(ahead.3.len() <= one_by_one.3.len() + 1, "{:?}", ahead.3);
    }
}
