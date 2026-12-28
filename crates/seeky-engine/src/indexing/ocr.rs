//! The OCR pass: candidate selection, typed outcomes, per-page provenance, and
//! the re-OCR rule (SPEC-0009 R11-R15, R19-R22, R25-R28).
//!
//! OCR is the semantic lane's work for one file, not a fourth lane
//! (SPEC-0009 §4.4, R22): the pass runs between the file's extraction and its
//! embedding windows, holds no store lock and no read snapshot across a page
//! transcription, and stops before the next page when the governor pauses or
//! the scope is cancelled. Every page and every file resolves to a typed
//! outcome — there is no free-text reason, no silent skip, and no panic on a
//! malformed stored record.
//!
//! The persistence side is a port (`OcrProvenanceStore`) so this crate keeps no
//! SQL and no `rusqlite` type (SPEC-0001 §4.4, SPEC-0007 §6.3); `seeky-store`
//! implements it over `ocr_files`, `ocr_pages`, and `passages.source = 'ocr'`.
//!
//! Placement note (reported, not silent): SPEC-0009 §4.2 and §4.4 put the
//! outcome enums and `OcrJobSummary` in `seeky-core`. The enums already live in
//! `seeky-extract` (slice 2 could not edit `seeky-core`), so this pass uses them
//! from there and keeps `OcrJobSummary` beside them until the A-3 commit moves
//! all of it into `seeky-core` with the `JobFinished` field.

use super::{Clock, LaneWork};
// `OcrJobSummary` moved to `seeky-core` with the additive `JobFinished.ocr`
// field (SPEC-0007 v0.5 A-3); this module re-exports it so its own tests and the
// lane keep one path (SPEC-0009-R28).
pub use seeky_core::OcrJobSummary;
use seeky_core::{
    CancelToken, FileSignature, GovernorMode, ImageInput, ImageOcrFilterConfig, InferError,
    JobErrorKind, LaneActivity, OcrEngine,
};
use seeky_extract::{
    LanguageDecision, OcrFailure, OcrFileOutcome, OcrPageOutcome, OcrRasterConfig,
    OcrUnavailableReason, PageImage, PageRasterizer, RasterError, USUAL_PAGE_TIME, decide_language,
    fold_page_outcomes, is_relevant_image_ocr_text, scan_candidates,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, SendError, Sender, channel};
use std::thread::Scope;
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;

/// NFC for OCR transcription before it becomes a passage (SPEC-0006-R45).
///
/// The text hash records the normalized bytes, so an unchanged page reuses its
/// stored text on the next pass even when the engine emits NFD again.
fn nfc(text: &str) -> String {
    text.nfc().collect()
}

/// The most pages a draft of the spec allows in flight (`ocr.concurrency`).
pub const MAX_OCR_CONCURRENCY: u8 = 2;

/// One file's OCR settings (SPEC-0009 §4.2 `OcrConfig`, §4.5 defaults).
///
/// `OcrConfig` belongs to `seeky-core` once the A-3 commit lands; this is the
/// subset the pass consumes, and every value comes from configuration rather
/// than from a constant (R5).
#[derive(Clone, Debug, PartialEq)]
pub struct OcrRunConfig {
    /// `ocr.enabled` (default `true`, ADR-0049).
    pub enabled: bool,
    /// `ocr.concurrency`: 1 by default, never above [`MAX_OCR_CONCURRENCY`].
    pub concurrency: u8,
    /// `ocr.page_dpi`.
    pub page_dpi: u16,
    /// `ocr.preprocessing_version`, part of the provenance and of the re-OCR
    /// rule.
    pub preprocessing_version: u32,
    /// `ocr.max_pixels_per_page`.
    pub max_pixels_per_page: u32,
    /// `ocr.max_pages_per_pass`; a cap is counted, never silent (ADR-0058).
    pub max_pages_per_pass: u32,
    /// `ocr.max_pass_ms`; a pass stops before its next page once this much wall
    /// time has passed, after at least one page (ADR-0060, R32). Hidden.
    pub max_pass_ms: u32,
    /// `ocr.session_idle_seconds`.
    pub session_idle_seconds: u32,
    /// `extract.ocr.text_threshold_chars_per_page` (R11, R12).
    pub text_threshold_chars_per_page: u32,
}

impl Default for OcrRunConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            concurrency: 1,
            page_dpi: 300,
            preprocessing_version: 1,
            max_pixels_per_page: 16_777_216,
            max_pages_per_pass: 500,
            max_pass_ms: 10_000,
            session_idle_seconds: 120,
            text_threshold_chars_per_page: 40,
        }
    }
}

impl OcrRunConfig {
    /// Read the configuration's keys from one lookup, defaulting every one
    /// (SPEC-0009 §4.5, R5).
    ///
    /// The values are settings, not constants: a malformed or absent value
    /// falls back to the provisional default rather than failing the open, and
    /// `ocr.concurrency` is clamped to [`MAX_OCR_CONCURRENCY`] here so no stored
    /// value can raise it past the budget (R22).
    #[must_use]
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let defaults = Self::default();
        let get = |key: &str| lookup(key).filter(|value| !value.trim().is_empty());
        let number = |key: &str, fallback: u64| {
            get(key)
                .and_then(|value| value.trim().parse::<u64>().ok())
                .unwrap_or(fallback)
        };
        let boolean = |key: &str, fallback: bool| {
            get(key).map_or(fallback, |value| {
                matches!(value.trim(), "1" | "true" | "yes" | "on")
            })
        };
        Self {
            enabled: boolean("ocr.enabled", defaults.enabled),
            concurrency: u8::try_from(number("ocr.concurrency", u64::from(defaults.concurrency)))
                .unwrap_or(defaults.concurrency)
                .clamp(1, MAX_OCR_CONCURRENCY),
            page_dpi: u16::try_from(number("ocr.page_dpi", u64::from(defaults.page_dpi)))
                .unwrap_or(defaults.page_dpi)
                .max(1),
            preprocessing_version: u32::try_from(number(
                "ocr.preprocessing_version",
                u64::from(defaults.preprocessing_version),
            ))
            .unwrap_or(defaults.preprocessing_version),
            max_pixels_per_page: u32::try_from(number(
                "ocr.max_pixels_per_page",
                u64::from(defaults.max_pixels_per_page),
            ))
            .unwrap_or(defaults.max_pixels_per_page)
            .max(1),
            max_pages_per_pass: u32::try_from(number(
                "ocr.max_pages_per_pass",
                number(
                    "ocr.max_pages_per_file",
                    u64::from(defaults.max_pages_per_pass),
                ),
            ))
            .unwrap_or(defaults.max_pages_per_pass)
            .max(1),
            max_pass_ms: u32::try_from(number("ocr.max_pass_ms", u64::from(defaults.max_pass_ms)))
                .unwrap_or(defaults.max_pass_ms)
                .clamp(1_000, 120_000),
            session_idle_seconds: u32::try_from(number(
                "ocr.session_idle_seconds",
                u64::from(defaults.session_idle_seconds),
            ))
            .unwrap_or(defaults.session_idle_seconds),
            text_threshold_chars_per_page: u32::try_from(number(
                "extract.ocr.text_threshold_chars_per_page",
                u64::from(defaults.text_threshold_chars_per_page),
            ))
            .unwrap_or(defaults.text_threshold_chars_per_page),
        }
    }

    /// The raster settings this pass hands the source (SPEC-0009-R16).
    #[must_use]
    pub fn raster(&self) -> OcrRasterConfig {
        OcrRasterConfig {
            dpi: self.page_dpi,
            concurrency: self.concurrency.clamp(1, MAX_OCR_CONCURRENCY),
            max_pixels_per_page: self.max_pixels_per_page,
            preprocessing_version: self.preprocessing_version,
            recipe: None,
        }
    }
}

/// Whether a pack can transcribe right now (SPEC-0009-R14).
///
/// `ImageOnly` covers the permanent cases (no pack, or the user disabled it);
/// every other reason is recoverable, so the file records `Unavailable` and is
/// re-enqueued by the capability transition instead of being skipped forever.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrAvailability {
    /// The pack is installed and enabled.
    Ready,
    /// Nothing can transcribe, for this typed reason.
    NotReady(OcrUnavailableReason),
}

impl OcrAvailability {
    /// The file outcome a not-ready state records.
    #[must_use]
    pub const fn file_outcome(self) -> OcrFileOutcome {
        match self {
            Self::Ready => OcrFileOutcome::TextOnly,
            Self::NotReady(OcrUnavailableReason::PackAbsent | OcrUnavailableReason::Disabled) => {
                OcrFileOutcome::ImageOnly
            }
            Self::NotReady(reason) => OcrFileOutcome::Unavailable { reason },
        }
    }
}

/// How a pass learns the availability of the pack.
///
/// A pass built for one test takes a fixed state; the engine's long-lived pass
/// takes a live signal, because a capability transition to `Ready` happens
/// while the process runs (SPEC-0009-R14).
pub enum OcrAvailabilitySignal {
    /// One state for the whole pass.
    Fixed(OcrAvailability),
    /// Read on every run.
    Live(Arc<dyn Fn() -> OcrAvailability + Send + Sync>),
}

impl OcrAvailabilitySignal {
    /// A signal that follows the capability state.
    #[must_use]
    pub fn live(signal: impl Fn() -> OcrAvailability + Send + Sync + 'static) -> Self {
        Self::Live(Arc::new(signal))
    }

    /// The availability in force right now.
    #[must_use]
    pub fn current(&self) -> OcrAvailability {
        match self {
            Self::Fixed(availability) => *availability,
            Self::Live(signal) => signal(),
        }
    }
}

impl From<OcrAvailability> for OcrAvailabilitySignal {
    fn from(availability: OcrAvailability) -> Self {
        Self::Fixed(availability)
    }
}

impl Clone for OcrAvailabilitySignal {
    fn clone(&self) -> Self {
        match self {
            Self::Fixed(availability) => Self::Fixed(*availability),
            Self::Live(signal) => Self::Live(Arc::clone(signal)),
        }
    }
}

impl std::fmt::Debug for OcrAvailabilitySignal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?}", self.current())
    }
}

/// The identity the active engine reports, for provenance (SPEC-0009-R19), with
/// the preprocessing version that decides about reading again (R20).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OcrActiveIdentity {
    /// Engine id: the model id, or the OS API name.
    pub engine_id: String,
    /// Engine revision: the upstream revision, or the OS API revision.
    pub engine_revision: String,
    /// `ocr.preprocessing_version`.
    pub preprocessing_version: u32,
}

impl OcrActiveIdentity {
    /// `engine_id`/`engine_revision` come from `OcrEngine::identity()`, so no
    /// fabricated model identity is ever stored (R19).
    #[must_use]
    pub fn of(engine: &dyn OcrEngine, preprocessing_version: u32) -> Self {
        let identity = engine.identity();
        Self {
            engine_id: identity.engine_id().to_string(),
            engine_revision: identity.engine_revision().to_string(),
            preprocessing_version,
        }
    }

    /// The engine that wrote a file row.
    fn of_row(row: &RawOcrFileRow) -> Self {
        Self {
            engine_id: row.engine_id.clone(),
            engine_revision: row.engine_revision.clone(),
            preprocessing_version: u32::try_from(row.preprocessing_version).unwrap_or(0),
        }
    }
}

/// Whether the file row says what its pages come to, for this preprocessing
/// version when there is one to compare with. The engine that wrote the row
/// decides nothing (SPEC-0009-R20).
fn row_fits(row: &RawOcrFileRow, preprocessing: Option<u32>, outcome: OcrFileOutcome) -> bool {
    preprocessing.is_none_or(|version| i64::from(version) == row.preprocessing_version)
        && row.outcome == outcome_label(outcome)
}

/// One file's stored provenance, decoded from the store's rows.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrFileProvenance {
    /// Engine id.
    pub engine_id: String,
    /// Engine revision.
    pub engine_revision: String,
    /// Preprocessing version.
    pub preprocessing_version: u32,
    /// The recorded outcome, when it can be reconstructed from its label.
    pub outcome: Option<OcrFileOutcome>,
    /// Candidate pages at the time of the pass.
    pub pages_total: u32,
    /// Pages transcribed.
    pub pages_ocred: u32,
}

/// One page's stored provenance, decoded from the store's rows.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrPageProvenance {
    /// One-based page number.
    pub page: u32,
    /// Mean confidence, when the engine scored the page.
    pub mean_confidence: Option<f32>,
    /// SHA-256 of the page raster.
    pub raster_sha256: [u8; 32],
    /// SHA-256 of the transcribed text.
    pub text_sha256: [u8; 32],
    /// Characters transcribed.
    pub characters: u32,
}

/// Decoded provenance for one file.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrProvenance {
    /// The file-level row.
    pub file: OcrFileProvenance,
    /// The page-level rows, ascending.
    pub pages: Vec<OcrPageProvenance>,
}

/// The file-level row exactly as the store returns it (SPEC-0006 §4.2).
#[derive(Clone, Debug, PartialEq)]
pub struct RawOcrFileRow {
    /// Engine id column.
    pub engine_id: String,
    /// Engine revision column.
    pub engine_revision: String,
    /// Preprocessing version column, unvalidated.
    pub preprocessing_version: i64,
    /// The outcome label, unvalidated: a 1:1 label, never free text.
    pub outcome: String,
    /// Candidate pages column.
    pub pages_total: i64,
    /// Pages transcribed column.
    pub pages_ocred: i64,
}

/// One page-level row exactly as the store returns it.
#[derive(Clone, Debug, PartialEq)]
pub struct RawOcrPageRow {
    /// Page column, unvalidated.
    pub page: i64,
    /// Mean confidence column.
    pub mean_confidence: Option<f32>,
    /// Raster hash column, unvalidated (must be 32 bytes).
    pub raster_sha256: Vec<u8>,
    /// Text hash column, unvalidated (must be 32 bytes).
    pub text_sha256: Vec<u8>,
    /// Characters column, unvalidated.
    pub characters: i64,
    /// The stored OCR passage text for this page, joined by the store.
    pub stored_text: Option<String>,
    /// Engine id column of the page.
    pub engine_id: String,
    /// Engine revision column of the page.
    pub engine_revision: String,
    /// Preprocessing version column of the page, unvalidated.
    pub preprocessing_version: i64,
    /// The version of the file from which the page was read, when it is known.
    pub source: Option<FileSignature>,
}

/// A commit of one file's OCR result (SPEC-0009 §4.3, R20, R25).
#[derive(Clone, Debug, PartialEq)]
pub struct OcrWrite {
    /// The file the rows belong to.
    pub file_id: i64,
    /// The replaced file-level provenance row.
    pub file: OcrFileProvenance,
    /// Page rows written or replaced by this pass.
    pub pages: Vec<OcrPageProvenance>,
    /// `source = 'ocr'` passages, in page order (R21).
    pub passages: Vec<OcrPassage>,
    /// Pages whose previously committed OCR passages this write replaces.
    pub replaced_pages: Vec<u32>,
    /// Stored pages whose picture is the same in this version of the file.
    pub confirmed_pages: Vec<u32>,
    /// Deterministic bilingual date context computed from transcribed OCR text
    /// (ADR-0081, SPEC-0007-R60).
    pub doc_context: Option<String>,
}

/// One OCR passage: the verbatim page text that becomes a retrieval unit.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrPassage {
    /// One-based page number.
    pub page: u32,
    /// Verbatim transcribed text (SPEC-0009-R10).
    pub text: String,
}

/// A store fault while reading or writing OCR provenance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrWriteError {
    /// The store could not complete the transaction; nothing was written.
    Store,
    /// The file changed or went while it was read; nothing was written.
    Stale,
}

/// The persistence port the pass writes through.
///
/// Implemented by `seeky-store` over the `ocr_files`/`ocr_pages` tables and the
/// text channel's `source = 'ocr'` passages. A row this build cannot decode is
/// treated as absent, never as an error and never as a panic (SPEC-0009-R19). A
/// read that fails is an error: what is stored is not known then.
pub trait OcrProvenanceStore: Send + Sync {
    /// The version of the file that this pass reads, taken before the file is opened.
    fn file_version(&self) -> FileSignature;
    /// The file-level row, or `None` when absent.
    fn read_file_row(&self, file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError>;
    /// The page-level rows, ascending; empty when absent.
    fn read_page_rows(&self, file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError>;
    /// Write the page rows, the passages, and the file row in one transaction.
    fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError>;
}

/// The store could not be read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OcrReadError;

/// Where one candidate page's image comes from (SPEC-0009-R16).
pub trait OcrPageSource: Send + Sync {
    /// The rendered page. `Err` is a typed raster failure, never a panic.
    fn page(&self, page: u32) -> Result<PageImage, RasterError>;
}

/// A page source over the PDFium path `seeky-extract` already owns.
pub struct RasterPages {
    /// The one-page renderer.
    pub rasterizer: Arc<dyn PageRasterizer>,
    /// The raster settings.
    pub config: OcrRasterConfig,
    /// How long the drawing of a page may take, asked for each page when it is
    /// drawn (SPEC-0009-R18).
    pub page_time: Arc<dyn Fn() -> Duration + Send + Sync>,
}

impl OcrPageSource for RasterPages {
    fn page(&self, page: u32) -> Result<PageImage, RasterError> {
        let _span = tracing::debug_span!("index.ocr.draw").entered();
        let mut request = self.config.request();
        request.time = (self.page_time)();
        self.rasterizer.render(page, &request)
    }
}

/// A memory-pressure signal the pass releases sessions on (SPEC-0009-R26).
pub trait OcrMemorySignal: Send + Sync {
    /// Whether the process is under memory pressure now.
    fn under_pressure(&self) -> bool;
}

/// A signal that is never under pressure.
#[derive(Debug, Default)]
pub struct NoMemoryPressure;

impl OcrMemorySignal for NoMemoryPressure {
    fn under_pressure(&self) -> bool {
        false
    }
}

/// The active OCR engine, loaded at most once per session (SPEC-0009-R27).
///
/// A failed load is cached: the pass reports it once, degrades the candidate
/// pages to `ImageOnly`, and never retries in a loop. [`Self::reset`] is the
/// one place a new session may try again.
pub struct OcrEngineSlot {
    loader: Arc<dyn Fn() -> Option<Arc<dyn OcrEngine>> + Send + Sync>,
    state: Mutex<SlotState>,
}

enum SlotState {
    Unloaded,
    Loaded(Arc<dyn OcrEngine>),
    Failed,
}

impl SlotState {
    /// Drop a loaded engine; a cached failure stays.
    fn unload(&mut self) -> bool {
        let loaded = matches!(self, Self::Loaded(_));
        if loaded {
            *self = Self::Unloaded;
        }
        loaded
    }
}

impl OcrEngineSlot {
    /// A slot over a lazy loader.
    pub fn new(loader: Arc<dyn Fn() -> Option<Arc<dyn OcrEngine>> + Send + Sync>) -> Self {
        Self {
            loader,
            state: Mutex::new(SlotState::Unloaded),
        }
    }

    /// A slot that always loads `engine`.
    #[must_use]
    pub fn fixed(engine: Arc<dyn OcrEngine>) -> Self {
        Self {
            loader: Arc::new(move || Some(Arc::clone(&engine))),
            state: Mutex::new(SlotState::Unloaded),
        }
    }

    /// [`Self::unload`], and then `then` while no load can start. True when one
    /// of them released something.
    fn unload_and(&self, then: impl FnOnce() -> bool) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return then();
        };
        let loaded = state.unload();
        then() || loaded
    }

    /// [`Self::unload_and`] that does not wait: `None` while a load holds the
    /// slot.
    fn try_unload_and(&self, then: impl FnOnce() -> bool) -> Option<bool> {
        let mut state = self.state.try_lock().ok()?;
        let loaded = state.unload();
        Some(then() || loaded)
    }

    /// The engine, loading it on first use.
    ///
    /// # Errors
    ///
    /// `OcrFailure::EngineLoad` when the loader returns nothing; the failure is
    /// cached so the next job does not retry it (SPEC-0009-R27).
    pub fn engine(&self) -> Result<Arc<dyn OcrEngine>, OcrFailure> {
        let Ok(mut state) = self.state.lock() else {
            return Err(OcrFailure::EngineLoad);
        };
        match &*state {
            SlotState::Loaded(engine) => Ok(Arc::clone(engine)),
            SlotState::Failed => Err(OcrFailure::EngineLoad),
            SlotState::Unloaded => match (self.loader)() {
                Some(engine) => {
                    *state = SlotState::Loaded(Arc::clone(&engine));
                    Ok(engine)
                }
                None => {
                    *state = SlotState::Failed;
                    Err(OcrFailure::EngineLoad)
                }
            },
        }
    }

    /// Whether the engine is currently loaded.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.state
            .lock()
            .map(|state| matches!(&*state, SlotState::Loaded(_)))
            .unwrap_or(false)
    }

    /// Release the session (SPEC-0009-R26). A cached load failure stays cached.
    pub fn unload(&self) -> bool {
        self.unload_and(|| false)
    }

    /// Forget a cached engine or load failure so the next call loads the
    /// currently installed engine (SPEC-0009-R14, R27).
    pub fn reset(&self) {
        if let Ok(mut state) = self.state.lock()
            && !matches!(&*state, SlotState::Unloaded)
        {
            *state = SlotState::Unloaded;
        }
    }
}

/// What stopped a pass before it could commit (SPEC-0009-R22, R25).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrInterrupt {
    /// The governor is paused: no new page starts.
    Paused,
    /// The speed-test guard is held: the pass keeps the pages it finished and
    /// starts no new page (SPEC-0012-R60).
    Quiesced,
    /// The scope, the session, or the user cancelled the work.
    Cancelled,
    /// The file cannot be read right now: another program holds it, or its disk
    /// went away.
    Unreadable(std::io::ErrorKind),
    /// The library that reads the pages is missing or does not load.
    NoReader,
}

/// One pass's request.
#[derive(Clone, Copy)]
pub struct OcrPassRequest<'a> {
    /// The file the pages belong to.
    pub file_id: i64,
    /// Every page of the document, ascending (an image file is `[1]`).
    pub pages: &'a [u32],
    /// Extractable text per page, in page order, aligned with `pages`
    /// (R11, R12).
    pub chars_per_page: &'a [u32],
    /// The language extraction recorded, if any (R15).
    pub language: Option<&'a str>,
    /// Candidate-only page rendering (R16).
    pub source: &'a dyn OcrPageSource,
    /// Provenance reads and the one commit (R19-R21).
    pub store: &'a dyn OcrProvenanceStore,
    /// Cancellation, checked before each page and passed into the decoder.
    pub cancel: &'a CancelToken,
}

/// One pass that finished.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrFinished {
    /// The typed file outcome (SPEC-0009-R13).
    pub file_outcome: OcrFileOutcome,
    /// One typed outcome per candidate page, in page order.
    pub pages: Vec<OcrPageOutcome>,
    /// What the job reports (R28).
    pub summary: OcrJobSummary,
    /// Whether this pass reloaded the sessions it had released (R26).
    pub cold_load: bool,
    /// The one typed failure to report, when the engine failed (R27).
    pub failure: Option<OcrFailure>,
    /// Whether this pass wrote provenance or passages.
    pub written: bool,
    /// Whether `commit_ocr` failed with a store error (caller must defer/retry
    /// instead of settling as `Skipped { Empty }`).
    pub store_failed: bool,
    /// The file changed or went while it was read, so nothing was stored.
    pub stale: bool,
    /// The high-water mark of page images held at once; never above
    /// [`OcrPass::effective_concurrency`] (R22).
    pub in_flight_high: u32,
}

impl OcrFinished {
    /// A pass that looked at no page and stored nothing.
    fn untouched(
        pages: Vec<OcrPageOutcome>,
        file_outcome: OcrFileOutcome,
        failure: Option<OcrFailure>,
    ) -> Self {
        let total = u32::try_from(pages.len()).unwrap_or(u32::MAX);
        Self {
            file_outcome,
            summary: summary(total, 0, 0, file_outcome),
            pages,
            cold_load: false,
            failure,
            written: false,
            store_failed: false,
            stale: false,
            in_flight_high: 0,
        }
    }
}

/// The result of one pass.
#[derive(Clone, Debug, PartialEq)]
pub enum OcrOutcome {
    /// Nothing was committed: the pass stopped before its first page or
    /// between pages. The job stays pending (SPEC-0009-R22, R25).
    Deferred {
        /// Why it stopped.
        interrupt: OcrInterrupt,
    },
    /// The pass finished; `finished.written` says whether anything was stored.
    Finished(OcrFinished),
}

/// The side effects a pass reports through while it runs (SPEC-0007-R49,
/// SPEC-0009-R32): yield to an interactive query between pages, and publish the
/// page it is on. The defaults are no-ops for tests and the bench harness.
#[derive(Clone)]
pub struct OcrPassHooks {
    /// Park while an interactive query is served, before the next page.
    pub yield_to_queries: Arc<dyn Fn() + Send + Sync>,
    /// Publish the pass's current page and where it is read, or clear both when
    /// the pass ends.
    pub report_activity: Arc<dyn Fn(Option<LaneWork>) + Send + Sync>,
    /// Whether the speed-test guard is held (SPEC-0012-R60): stop before the
    /// next page as a counted partial, never as the user's pause.
    pub benchmark_quiesced: Arc<dyn Fn() -> bool + Send + Sync>,
    /// A count that each published change of the governor advances. After one
    /// the pass asks for the engine again (SPEC-0012-R55).
    pub governor_changes: Arc<dyn Fn() -> u64 + Send + Sync>,
    /// Puts the thread of the pass where the indexing belongs, before each page
    /// (SPEC-0007-R77).
    pub place_thread: Arc<dyn Fn() + Send + Sync>,
    /// Notes on which kind of core the thread of the pass ran, after each page
    /// that the engine read (SPEC-0007-R78).
    pub note_core: Arc<dyn Fn() + Send + Sync>,
    /// How long the drawing of a page that starts now may take (SPEC-0009-R18).
    pub page_time: Arc<dyn Fn() -> Duration + Send + Sync>,
}

impl Default for OcrPassHooks {
    fn default() -> Self {
        Self {
            yield_to_queries: Arc::new(|| {}),
            report_activity: Arc::new(|_| {}),
            benchmark_quiesced: Arc::new(|| false),
            governor_changes: Arc::new(|| 0),
            place_thread: Arc::new(|| {}),
            note_core: Arc::new(|| {}),
            page_time: Arc::new(|| USUAL_PAGE_TIME),
        }
    }
}

/// The picture of one page, or why there is none.
type Drawn = Result<PageImage, RasterError>;

/// Draw one page. A panic ends this page only. Nothing half done is used after
/// it: the pass has taken nothing of the page yet, and the renderer drops the
/// document that it was reading.
fn draw(source: &dyn OcrPageSource, page: u32) -> Drawn {
    catch_unwind(AssertUnwindSafe(|| source.page(page))).unwrap_or(Err(RasterError::Render))
}

/// A page whose picture the engine is to read.
struct PageToRead {
    engine: Arc<dyn OcrEngine>,
    page: u32,
    image: PageImage,
}

/// The way to the thread of a pass that reads a page while the next is drawn.
struct Beside {
    pages: Sender<PageToRead>,
    read: Receiver<std::thread::Result<Transcript>>,
}

/// What the engine made of one page.
enum Transcript {
    Read {
        row: OcrPageProvenance,
        /// The text, when it is kept.
        text: Option<String>,
    },
    Failed {
        raster_sha256: [u8; 32],
    },
    /// Cancelled inside the decoder: commit nothing (R25).
    Cancelled,
}

/// Read one picture.
fn transcribe(
    engine: &dyn OcrEngine,
    page: u32,
    image: &PageImage,
    cancel: &CancelToken,
    image_filter: Option<&ImageOcrFilterConfig>,
) -> Transcript {
    let bits = ImageInput::Rgb8 {
        width: image.width,
        height: image.height,
        bytes: &image.rgb,
    };
    let raster_sha256 = sha256_of(&image.rgb);
    let page_text = match engine.recognize_page_detailed(bits, cancel) {
        Ok(page_text) => page_text,
        Err(InferError::Cancelled) => return Transcript::Cancelled,
        // One attempt per page; the file reports one typed failure and never
        // retries in a loop (R27).
        Err(_) => return Transcript::Failed { raster_sha256 },
    };
    let text = nfc(&page_text.text);
    let trimmed = text.trim();
    // No recognised or relevant text is never a failure (R13, R38).
    let accepted = !trimmed.is_empty()
        && image_filter.is_none_or(|filter| {
            is_relevant_image_ocr_text(trimmed, page_text.mean_confidence, filter)
        });
    let characters = if accepted {
        u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
    } else {
        0
    };
    Transcript::Read {
        row: OcrPageProvenance {
            page,
            mean_confidence: page_text.mean_confidence,
            raster_sha256,
            text_sha256: sha256_of(if accepted { text.as_bytes() } else { b"" }),
            characters,
        },
        text: accepted.then_some(text),
    }
}

/// How a candidate page stands without a picture of it, and whether its stored
/// row goes. `None`: the pass has to draw it.
fn without_a_picture(
    stored: &Stored,
    page: u32,
    version: FileSignature,
    preprocessing: Option<u32>,
    reader: &Reader,
) -> Option<(OcrPageOutcome, bool)> {
    let record = stored.pages.get(&page);
    let known = record.and_then(Option::as_ref);
    if let Some(known) = known.filter(|known| known.counts(version, preprocessing)) {
        return Some((page_outcome_of_record(&known.record), false));
    }
    let Reader::Nothing { page: outcome, .. } = reader else {
        return None;
    };
    // Without an engine a page whose text cannot be read is left alone: nothing
    // can read it again.
    if let Some(known) = known.filter(|known| known.unreadable) {
        return Some((page_outcome_of_record(&known.record), false));
    }
    // A stored page whose text stays when its picture is the same has to be
    // drawn. Any other can only go, and a page without a stored one stays as it
    // is (R14).
    known
        .is_none_or(|known| !known.may_keep_text(preprocessing))
        .then(|| (outcome.clone(), record.is_some()))
}

/// The OCR pass over one file.
pub struct OcrPass {
    config: OcrRunConfig,
    availability: OcrAvailabilitySignal,
    declared_languages: Vec<String>,
    mode: Arc<dyn Fn() -> GovernorMode + Send + Sync>,
    clock: Arc<dyn Clock>,
    pressure: Arc<dyn OcrMemorySignal>,
    engine: Arc<OcrEngineSlot>,
    last_used_ms: AtomicI64,
    hooks: OcrPassHooks,
}

impl OcrPass {
    /// A pass over one engine slot and one configuration.
    pub fn new(
        config: OcrRunConfig,
        availability: impl Into<OcrAvailabilitySignal>,
        declared_languages: Vec<String>,
        mode: Arc<dyn Fn() -> GovernorMode + Send + Sync>,
        clock: Arc<dyn Clock>,
        pressure: Arc<dyn OcrMemorySignal>,
        engine: Arc<OcrEngineSlot>,
    ) -> Self {
        Self {
            config,
            availability: availability.into(),
            declared_languages,
            mode,
            clock,
            pressure,
            engine,
            last_used_ms: AtomicI64::new(0),
            hooks: OcrPassHooks::default(),
        }
    }

    /// Install the lane hooks this pass reports through (SPEC-0007-R49,
    /// SPEC-0009-R32).
    #[must_use]
    pub fn with_hooks(mut self, hooks: OcrPassHooks) -> Self {
        self.hooks = hooks;
        self
    }

    /// The page time of the hooks, for the source of a pass's pages.
    pub(super) fn page_time(&self) -> Arc<dyn Fn() -> Duration + Send + Sync> {
        Arc::clone(&self.hooks.page_time)
    }

    /// The settings in force.
    #[must_use]
    pub fn config(&self) -> &OcrRunConfig {
        &self.config
    }

    /// Pages allowed in flight right now (SPEC-0009-R22).
    ///
    /// The configured cap, raised to the maximum in `full_speed` and never
    /// above it. The governor mode never changes the tier.
    #[must_use]
    pub fn effective_concurrency(&self) -> u8 {
        let configured = self.config.concurrency.clamp(1, MAX_OCR_CONCURRENCY);
        match (self.mode)() {
            GovernorMode::FullSpeed => MAX_OCR_CONCURRENCY,
            GovernorMode::Default | GovernorMode::Paused => configured,
        }
    }

    /// Whether at least `ocr.session_idle_seconds` has elapsed since the last
    /// recorded engine activity (SPEC-0009-R26).
    #[must_use]
    pub fn idle_elapsed(&self) -> bool {
        self.idle_in_ms() <= 0
    }

    /// Milliseconds until [`Self::idle_elapsed`]; zero or less after it.
    pub(crate) fn idle_in_ms(&self) -> i64 {
        self.last_used_ms
            .load(Ordering::SeqCst)
            .saturating_add(i64::from(self.config.session_idle_seconds).saturating_mul(1_000))
            .saturating_sub(self.clock.now_ms())
    }

    /// Record the current clock reading as the latest engine activity so the
    /// idle timeout counts from now (SPEC-0009-R26).
    pub fn touch_last_used(&self) {
        self.last_used_ms
            .store(self.clock.now_ms(), Ordering::SeqCst);
    }

    /// Release the engine after `ocr.session_idle_seconds` of idleness
    /// (SPEC-0009-R26).
    pub fn release_if_idle(&self) -> bool {
        if self.idle_elapsed() {
            return self.engine.unload();
        }
        false
    }

    /// Forget a cached engine-load failure after a capability transition.
    ///
    /// The cached failure belongs to the engine that could not load; a new
    /// install is a different one, and R27 forbids a retry loop only for the
    /// failure that already happened.
    pub fn reset_engine_failure(&self) {
        self.engine.reset();
    }

    /// Whether the memory-pressure signal is active right now (SPEC-0009-R26).
    #[must_use]
    pub fn is_under_pressure(&self) -> bool {
        self.pressure.under_pressure()
    }

    /// Release the engine on a memory-pressure signal (SPEC-0009-R26).
    pub fn release_on_pressure(&self) -> bool {
        if self.is_under_pressure() {
            return self.engine.unload();
        }
        false
    }

    /// Release the engine now, without waiting for the pressure signal or the
    /// idle timeout (ADR-0064 / SPEC-0007-R50). Idempotent.
    pub fn release_now(&self) -> bool {
        self.engine.unload()
    }

    /// [`Self::release_now`], and then `then` while no load can start.
    pub(crate) fn release_now_and(&self, then: impl FnOnce() -> bool) -> bool {
        self.engine.unload_and(then)
    }

    /// [`Self::release_now_and`] that does not wait for a load: `None` while one
    /// is under way.
    pub(crate) fn try_release_now_and(&self, then: impl FnOnce() -> bool) -> Option<bool> {
        self.engine.try_unload_and(then)
    }

    /// Run one file's pass. Never panics on a malformed stored record.
    ///
    /// A stored page of this version of the file and of this engine counts and is
    /// not rendered. Any other stored page is rendered and keeps its text when its
    /// picture and its engine are the same (SPEC-0009-R20, R33). Without an engine
    /// only the stored pages are compared (R14).
    pub fn run(&self, request: OcrPassRequest<'_>) -> OcrOutcome {
        self.run_with_image_filter(request, None)
    }

    /// Run one standalone image file's OCR pass with the ADR-0078 relevance
    /// filter (SPEC-0009-R38).
    pub fn run_with_image_filter(
        &self,
        request: OcrPassRequest<'_>,
        image_filter: Option<&ImageOcrFilterConfig>,
    ) -> OcrOutcome {
        // A pause starts no page at all (R22).
        if (self.mode)() == GovernorMode::Paused {
            return OcrOutcome::Deferred {
                interrupt: OcrInterrupt::Paused,
            };
        }
        if request.cancel.is_cancelled() {
            return OcrOutcome::Deferred {
                interrupt: OcrInterrupt::Cancelled,
            };
        }
        self.release_on_pressure();
        let candidates = self.candidates(request.pages, request.chars_per_page);
        let Ok(stored) = Stored::read(request.store, request.file_id) else {
            // What is stored is not known, as after a write that failed.
            return OcrOutcome::Finished(OcrFinished {
                store_failed: true,
                ..OcrFinished::untouched(Vec::new(), OcrFileOutcome::ImageOnly, None)
            });
        };
        if candidates.is_empty() && stored.pages.is_empty() {
            // Every page carries a text layer: OCR never duplicates it (R11).
            return OcrOutcome::Finished(OcrFinished::untouched(
                Vec::new(),
                OcrFileOutcome::TextOnly,
                None,
            ));
        }
        let was_loaded = self.engine.is_loaded();
        let total = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
        let mut reader = self.reader(request.language, total);
        if let Reader::Nothing {
            page,
            file,
            failure,
        } = &reader
            && (stored.pages.is_empty() || stored.file.is_none())
        {
            // Nothing is stored that could be old, and nothing can be recognized.
            let pages = vec![page.clone(); candidates.len()];
            return OcrOutcome::Finished(OcrFinished::untouched(pages, *file, *failure));
        }
        let cold_load = !was_loaded && matches!(reader, Reader::Engine { .. });
        if cold_load {
            self.touch_last_used();
        }
        let progress =
            match self.read_pages(&request, &candidates, &stored, &mut reader, image_filter) {
                Ok(progress) => progress,
                Err(interrupt) => return OcrOutcome::Deferred { interrupt },
            };
        OcrOutcome::Finished(self.commit(
            &request,
            &candidates,
            stored,
            &reader,
            progress,
            cold_load,
        ))
    }

    /// What can be done with a page that has no text of this version.
    fn reader(&self, language: Option<&str>, total: u32) -> Reader {
        let nothing = |page, file, failure| Reader::Nothing {
            page,
            file,
            failure,
        };
        let availability = if self.config.enabled {
            self.availability.current()
        } else {
            OcrAvailability::NotReady(OcrUnavailableReason::Disabled)
        };
        if availability != OcrAvailability::Ready {
            // No engine call at all: absent, disabled, or a recoverable state.
            return nothing(OcrPageOutcome::ImageOnly, availability.file_outcome(), None);
        }
        // The language rule reads what extraction recorded and identifies
        // nothing itself (R15).
        if let LanguageDecision::Unsupported { language } =
            decide_language(&self.declared_languages, language)
        {
            let page = OcrPageOutcome::UnsupportedLanguage {
                language: language.to_string(),
            };
            let file = OcrFileOutcome::PartialOcred {
                pages: 0,
                pages_skipped: total,
            };
            return nothing(page, file, None);
        }
        // Read before the engine is asked for, so that no change between the
        // two is missed.
        let asked_at = (self.hooks.governor_changes)();
        match self.engine.engine() {
            Ok(engine) => Reader::Engine {
                identity: OcrActiveIdentity::of(engine.as_ref(), self.config.preprocessing_version),
                engine,
                asked_at,
            },
            // Degrade to ImageOnly with one typed report and no retry loop (R27).
            Err(failure) => nothing(
                OcrPageOutcome::ImageOnly,
                OcrFileOutcome::Failed { reason: failure },
                Some(failure),
            ),
        }
    }

    /// Look at every candidate page. `Err` is a pass that has nothing to store.
    ///
    /// At full speed a second thread of the pass reads a page while this one
    /// draws the next (SPEC-0009-R22). All pictures are made here, so that one
    /// thread keeps the document (R36).
    fn read_pages(
        &self,
        request: &OcrPassRequest<'_>,
        candidates: &[u32],
        stored: &Stored,
        reader: &mut Reader,
        image_filter: Option<&ImageOcrFilterConfig>,
    ) -> Result<Progress, OcrInterrupt> {
        let version = request.store.file_version();
        // The same for the whole pass, whichever engine reads a page.
        let preprocessing = reader.identity().map(|active| active.preprocessing_version);
        let total = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
        let started = self.clock.now_ms();
        let mut progress = Progress {
            // Pages that the file no longer has go with the first commit (R40).
            replaced: stored
                .pages
                .keys()
                .filter(|page| !candidates.contains(page))
                .copied()
                .collect(),
            ..Progress::default()
        };
        std::thread::scope(|scope| {
            // Started for the first page that is read beside a drawing.
            let mut beside: Option<Beside> = None;
            // The picture that was made ahead of its turn, and its page.
            let mut ahead: Option<(u32, Drawn)> = None;
            for (index, page) in candidates.iter().enumerate() {
                // Stop before the next page, never inside a committed file (R25).
                if request.cancel.is_cancelled() {
                    return Err(self.interrupted(OcrInterrupt::Cancelled));
                }
                if let Some((outcome, goes)) =
                    without_a_picture(stored, *page, version, preprocessing, reader)
                {
                    if goes {
                        progress.replaced.push(*page);
                    }
                    progress.outcomes.push(outcome);
                    continue;
                }
                if !progress.stopped {
                    progress.stopped = !self.may_render(request, &progress, started, index > 0)?;
                }
                if progress.stopped {
                    progress.pending = progress.pending.saturating_add(1);
                    continue;
                }
                (self.hooks.place_thread)();
                self.follow_the_governor(reader);
                (self.hooks.report_activity)(Some(LaneWork {
                    activity: LaneActivity::Ocr {
                        page: *page,
                        total_pages: total,
                    },
                    processor: match reader {
                        Reader::Engine { engine, .. } => engine.active_provider().processor(),
                        Reader::Nothing { .. } => None,
                    },
                }));
                let drawn = match ahead.take() {
                    Some((of, drawn)) if of == *page => drawn,
                    _ => draw(request.source, *page),
                };
                let image = match drawn {
                    Ok(image) => Ok(image),
                    Err(RasterError::Unreadable(kind)) => {
                        // This says nothing about the page, so nothing is recorded
                        // about it. The pages before it are stored.
                        if progress.rendered == 0 {
                            return Err(self.interrupted(OcrInterrupt::Unreadable(kind)));
                        }
                        progress.stopped = true;
                        progress.pending = progress.pending.saturating_add(1);
                        continue;
                    }
                    Err(RasterError::NoReader) => {
                        return Err(self.interrupted(OcrInterrupt::NoReader));
                    }
                    Err(RasterError::TooLarge) => Err(OcrFailure::MemoryLimit),
                    Err(RasterError::Render) => Err(OcrFailure::Render),
                    Err(RasterError::Timeout) => Err(OcrFailure::Timeout),
                };
                progress.rendered = progress.rendered.saturating_add(1);
                let record = stored.pages.get(page);
                // A stored page whose text stays when its picture is the same.
                if let Some(known) = record
                    .and_then(Option::as_ref)
                    .filter(|known| known.may_keep_text(preprocessing))
                    && image
                        .as_ref()
                        .is_ok_and(|image| sha256_of(&image.rgb) == known.record.raster_sha256)
                {
                    progress.confirmed.push(*page);
                    progress
                        .outcomes
                        .push(page_outcome_of_record(&known.record));
                    continue;
                }
                if record.is_some() {
                    progress.replaced.push(*page);
                }
                let engine = match reader {
                    Reader::Nothing { page: outcome, .. } => {
                        progress.outcomes.push(outcome.clone());
                        continue;
                    }
                    Reader::Engine { engine, .. } => Arc::clone(engine),
                };
                progress.recognized = progress.recognized.saturating_add(1);
                let image = match image {
                    Ok(image) => image,
                    Err(reason) => {
                        progress.failed(*page, reason, [0_u8; 32]);
                        (self.hooks.note_core)();
                        continue;
                    }
                };
                let taken = PageToRead {
                    engine,
                    page: *page,
                    image,
                };
                let next = self.to_draw_ahead(
                    request,
                    &candidates[index + 1..],
                    &progress,
                    started,
                    |page| {
                        without_a_picture(stored, page, version, preprocessing, reader).is_none()
                    },
                );
                let transcript = match next {
                    None => self.read_one(taken, request.cancel, image_filter),
                    Some(next) => {
                        let beside = beside.get_or_insert_with(|| {
                            self.read_beside(scope, request.cancel, image_filter)
                        });
                        match beside.pages.send(taken) {
                            // The thread could not be started.
                            Err(SendError(taken)) => {
                                self.read_one(taken, request.cancel, image_filter)
                            }
                            Ok(()) => {
                                let drawn = draw(request.source, next);
                                progress.two_held |= drawn.is_ok();
                                ahead = Some((next, drawn));
                                let read = tracing::debug_span!("index.ocr.wait")
                                    .in_scope(|| beside.read.recv());
                                match read {
                                    Ok(Ok(transcript)) => transcript,
                                    Ok(Err(panic)) => resume_unwind(panic),
                                    // The thread ends with the pass only. If it
                                    // is gone, nothing is stored.
                                    Err(_) => Transcript::Cancelled,
                                }
                            }
                        }
                    }
                };
                progress
                    .take(*page, transcript)
                    .map_err(|interrupt| self.interrupted(interrupt))?;
            }
            (self.hooks.report_activity)(None);
            Ok(progress)
        })
    }

    /// The page to draw while another is read: the next one that needs a picture,
    /// when two pages may be in flight (SPEC-0009-R22) and the pass, as it stands
    /// now, would get to it.
    fn to_draw_ahead(
        &self,
        request: &OcrPassRequest<'_>,
        after: &[u32],
        progress: &Progress,
        started: i64,
        needs_a_picture: impl Fn(u32) -> bool,
    ) -> Option<u32> {
        let may = self.effective_concurrency() > 1
            && !self.pressure.under_pressure()
            && !request.cancel.is_cancelled()
            && self.halted().is_none()
            && !self.spent(progress, started);
        may.then(|| after.iter().copied().find(|&page| needs_a_picture(page)))
            .flatten()
    }

    /// Start the thread that reads pages while this one draws. It lasts until
    /// the pass drops what this returns.
    fn read_beside<'scope, 'env>(
        &'env self,
        scope: &'scope Scope<'scope, 'env>,
        cancel: &'env CancelToken,
        image_filter: Option<&'env ImageOcrFilterConfig>,
    ) -> Beside {
        let (pages, taken) = channel::<PageToRead>();
        let (done, read) = channel();
        let span = tracing::Span::current();
        // A thread that cannot be started drops its end, and the pass reads the
        // page itself.
        let _ = std::thread::Builder::new()
            .name("seeky-ocr-read".into())
            .spawn_scoped(scope, move || {
                for page in taken {
                    // For each page, so that the wait for the next is not counted
                    // as work of the job.
                    let _entered = span.enter();
                    let transcript = catch_unwind(AssertUnwindSafe(|| {
                        (self.hooks.place_thread)();
                        self.read_one(page, cancel, image_filter)
                    }));
                    if done.send(transcript).is_err() {
                        break;
                    }
                }
            });
        Beside { pages, read }
    }

    /// Read one page on this thread. Its picture is dropped here.
    fn read_one(
        &self,
        taken: PageToRead,
        cancel: &CancelToken,
        image_filter: Option<&ImageOcrFilterConfig>,
    ) -> Transcript {
        let PageToRead {
            engine,
            page,
            image,
        } = taken;
        let transcript = transcribe(engine.as_ref(), page, &image, cancel, image_filter);
        if !matches!(transcript, Transcript::Cancelled) {
            (self.hooks.note_core)();
        }
        transcript
    }

    /// A change of the mode can move the engine to another processor, so after
    /// one the slot is asked again. An engine of another identity stays out: the
    /// pages of one file come from one engine (R19).
    fn follow_the_governor(&self, reader: &mut Reader) {
        let Reader::Engine {
            engine,
            identity,
            asked_at,
        } = reader
        else {
            return;
        };
        let changes = (self.hooks.governor_changes)();
        if changes == *asked_at {
            return;
        }
        *asked_at = changes;
        if let Ok(current) = self.engine.engine()
            && OcrActiveIdentity::of(current.as_ref(), self.config.preprocessing_version)
                == *identity
        {
            *engine = current;
        }
    }

    /// Clear the reported activity of a pass that ends without a result.
    fn interrupted(&self, interrupt: OcrInterrupt) -> OcrInterrupt {
        (self.hooks.report_activity)(None);
        interrupt
    }

    /// Whether the pass renders one more page. A pause, the speed test, and the
    /// time limit count from the first page that was rendered: what was rendered
    /// is stored (R32, R34).
    fn may_render(
        &self,
        request: &OcrPassRequest<'_>,
        progress: &Progress,
        started: i64,
        may_yield: bool,
    ) -> Result<bool, OcrInterrupt> {
        let stop = |interrupt| {
            if progress.rendered == 0 {
                Err(self.interrupted(interrupt))
            } else {
                Ok(false)
            }
        };
        if let Some(interrupt) = self.halted() {
            return stop(interrupt);
        }
        if self.spent(progress, started) {
            return Ok(false);
        }
        if may_yield {
            // Between pages, let an interactive query finish (R23, R32).
            (self.hooks.yield_to_queries)();
            if request.cancel.is_cancelled() {
                return Err(self.interrupted(OcrInterrupt::Cancelled));
            }
            if let Some(interrupt) = self.halted() {
                return stop(interrupt);
            }
            if self.spent(progress, started) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Why no page is started now: a pause, or the speed test, which is not the
    /// user's pause (SPEC-0012-R60).
    fn halted(&self) -> Option<OcrInterrupt> {
        if (self.mode)() == GovernorMode::Paused {
            Some(OcrInterrupt::Paused)
        } else {
            (self.hooks.benchmark_quiesced)().then_some(OcrInterrupt::Quiesced)
        }
    }

    /// Whether the pass has had its pages or its time.
    fn spent(&self, progress: &Progress, started: i64) -> bool {
        // The cap counts recognized pages and stops the pass before the next
        // page, not after rendering it (R30, R32).
        progress.recognized >= self.config.max_pages_per_pass.max(1)
            || (progress.rendered > 0
                && self.clock.now_ms().saturating_sub(started)
                    >= i64::from(self.config.max_pass_ms))
    }

    /// Store what the pass found, and say how the file stands.
    fn commit(
        &self,
        request: &OcrPassRequest<'_>,
        candidates: &[u32],
        stored: Stored,
        reader: &Reader,
        progress: Progress,
        cold_load: bool,
    ) -> OcrFinished {
        log_failed_pages(&progress.newly_failed);
        let total = u32::try_from(candidates.len()).unwrap_or(u32::MAX);
        let transcribed = transcribed(&progress.outcomes);
        let (left, current) = stored.after(&progress, request.store.file_version());
        let file_outcome = match reader {
            // ADR-0058: pages left for a later pass make this a counted partial
            // outcome, never a permanent skip and never a silent truncation.
            Reader::Engine { .. } if progress.pending > 0 => OcrFileOutcome::PartialOcred {
                pages: transcribed,
                pages_skipped: progress.pending,
            },
            Reader::Engine { .. } => fold_page_outcomes(&progress.outcomes),
            // Without an engine the outcome stays only while every page of the
            // file has a stored one.
            Reader::Nothing { .. } if left == 0 => OcrFileOutcome::ImageOnly,
            Reader::Nothing { .. } if left == total && progress.pending == 0 => {
                fold_page_outcomes(&progress.outcomes)
            }
            Reader::Nothing { .. } => OcrFileOutcome::PartialOcred {
                pages: transcribed,
                pages_skipped: total.saturating_sub(transcribed),
            },
        };
        let changed = !progress.pages.is_empty()
            || !progress.confirmed.is_empty()
            || !progress.replaced.is_empty();
        // A first record, and one that no longer fits, is written without any page.
        let new_record = reader.identity().is_some_and(|identity| {
            let preprocessing = Some(identity.preprocessing_version);
            !matches!(file_outcome, OcrFileOutcome::TextOnly)
                && !stored
                    .file
                    .as_ref()
                    .is_some_and(|row| row_fits(row, preprocessing, file_outcome))
        });
        let identity = reader
            .identity()
            .cloned()
            .or_else(|| stored.file.as_ref().map(OcrActiveIdentity::of_row));
        let mut written = false;
        let mut write_error = None;
        if (changed || new_record)
            && let Some(identity) = identity
        {
            let doc_context =
                dates_after_commit(stored.texts, &progress.passages, &progress.replaced);
            let write = OcrWrite {
                file_id: request.file_id,
                file: OcrFileProvenance {
                    engine_id: identity.engine_id,
                    engine_revision: identity.engine_revision,
                    preprocessing_version: identity.preprocessing_version,
                    outcome: Some(file_outcome),
                    pages_total: total,
                    pages_ocred: current,
                },
                pages: progress.pages,
                passages: progress.passages,
                replaced_pages: progress.replaced,
                confirmed_pages: progress.confirmed,
                doc_context,
            };
            match request.store.commit_ocr(write) {
                Ok(()) => {
                    written = true;
                    if matches!(reader, Reader::Engine { .. }) {
                        self.touch_last_used();
                    }
                }
                Err(error) => write_error = Some(error),
            }
        }
        OcrFinished {
            file_outcome,
            summary: summary(total, transcribed, progress.pending, file_outcome),
            pages: progress.outcomes,
            cold_load,
            failure: match reader {
                Reader::Nothing { failure, .. } => *failure,
                Reader::Engine { .. } => progress.failure,
            },
            written,
            store_failed: write_error == Some(OcrWriteError::Store),
            stale: write_error == Some(OcrWriteError::Stale),
            in_flight_high: if progress.two_held {
                2
            } else {
                u32::from(progress.rendered > 0)
            },
        }
    }

    /// The candidate pages of one document: those below the threshold, never
    /// above it (SPEC-0009-R11, R12).
    ///
    /// The mark is derived here, on every pass, so a threshold change re-marks
    /// the same document without a migration and without rewriting anything.
    #[must_use]
    pub fn candidates(&self, pages: &[u32], chars_per_page: &[u32]) -> Vec<u32> {
        // `scan_candidates` marks positions, so the position is mapped back to
        // the page number the document reports.
        let candidates = scan_candidates(chars_per_page, self.config.text_threshold_chars_per_page)
            .into_iter()
            .filter_map(|position| {
                let index = usize::try_from(position).ok()?.checked_sub(1)?;
                pages.get(index).copied()
            })
            .collect::<Vec<u32>>();
        // ADR-0058: the page budget is applied per pass in `run`, after pages
        // with valid provenance are reused, so a resumed file makes progress.
        candidates
    }
}

/// Sentinel `text_sha256` marking a page that failed OCR in this file version
/// (SPEC-0009-R27). No real SHA-256 digest (including `sha256("")`) is all
/// zeroes, so this requires no SQLite schema change. The page is tried again when
/// the file or `ocr.preprocessing_version` changes, not the engine.
const FAILED_PAGE_TEXT_SENTINEL: [u8; 32] = [0_u8; 32];

fn page_outcome_of_record(stored: &OcrPageProvenance) -> OcrPageOutcome {
    if stored.text_sha256 == FAILED_PAGE_TEXT_SENTINEL {
        let reason = if stored.raster_sha256 == [0_u8; 32] {
            OcrFailure::Render
        } else {
            OcrFailure::EngineRuntime
        };
        OcrPageOutcome::Failed { reason }
    } else {
        page_outcome_of(stored.characters)
    }
}

fn page_outcome_of(chars: u32) -> OcrPageOutcome {
    if chars == 0 {
        OcrPageOutcome::NoText
    } else {
        OcrPageOutcome::Transcribed { chars }
    }
}

/// The two hashes SPEC-0009-R19 adds to SPEC-0008-R23's value: the raster the
/// engine saw and the text it produced.
///
/// They are content only — no page number, file id, name, or path enters them,
/// so the same page pixels and text hash identically in any document.
#[must_use]
pub fn page_hashes(image: &PageImage, text: &str) -> ([u8; 32], [u8; 32]) {
    (sha256_of(&image.rgb), sha256_of(text.as_bytes()))
}

fn sha256_of(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0_u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// One stored page, with the version of the file it was read from.
struct StoredPage {
    record: OcrPageProvenance,
    preprocessing_version: u32,
    source: Option<FileSignature>,
    /// The page has a text that cannot be read.
    unreadable: bool,
}

impl StoredPage {
    /// Whether the page counts without a look at it: it is read from this version of
    /// the file, with this preprocessing version when there is one to compare with.
    /// Whichever engine read it (SPEC-0009-R20).
    fn counts(&self, version: FileSignature, preprocessing: Option<u32>) -> bool {
        self.source == Some(version) && self.may_be_used(preprocessing)
    }

    /// Whether the same picture lets the page keep its text. A page that failed is
    /// recognized again (R27).
    fn may_keep_text(&self, preprocessing: Option<u32>) -> bool {
        self.record.text_sha256 != FAILED_PAGE_TEXT_SENTINEL && self.may_be_used(preprocessing)
    }

    fn may_be_used(&self, preprocessing: Option<u32>) -> bool {
        !self.unreadable
            && preprocessing.is_none_or(|version| version == self.preprocessing_version)
    }
}

/// A stored page, or `None` for a row that this build cannot read (R19).
fn decode_page(row: &RawOcrPageRow) -> Option<StoredPage> {
    Some(StoredPage {
        record: OcrPageProvenance {
            page: u32::try_from(row.page).ok().filter(|page| *page >= 1)?,
            mean_confidence: row.mean_confidence,
            raster_sha256: <[u8; 32]>::try_from(row.raster_sha256.as_slice()).ok()?,
            text_sha256: <[u8; 32]>::try_from(row.text_sha256.as_slice()).ok()?,
            characters: u32::try_from(row.characters).ok()?,
        },
        preprocessing_version: u32::try_from(row.preprocessing_version).ok()?,
        source: row.source,
        unreadable: row.characters > 0 && row.stored_text.is_none(),
    })
}

/// What the store holds about one file at the start of a pass.
struct Stored {
    file: Option<RawOcrFileRow>,
    /// By page number; `None` for a row that this build cannot read.
    pages: BTreeMap<u32, Option<StoredPage>>,
    texts: BTreeMap<u32, String>,
}

impl Stored {
    fn read(store: &dyn OcrProvenanceStore, file_id: i64) -> Result<Self, OcrReadError> {
        let mut rows = store.read_page_rows(file_id)?;
        let pages = rows
            .iter()
            .filter_map(|row| Some((u32::try_from(row.page).ok()?, decode_page(row))))
            .collect();
        Ok(Self {
            file: store.read_file_row(file_id)?,
            pages,
            texts: take_stored_texts(&mut rows),
        })
    }

    /// How many pages of the file have a stored one after the commit of `progress`,
    /// and how many of them are of this version.
    fn after(&self, progress: &Progress, version: FileSignature) -> (u32, u32) {
        let mut pages: BTreeMap<u32, bool> = self
            .pages
            .iter()
            .filter(|(page, _)| !progress.replaced.contains(page))
            .map(|(page, stored)| {
                let current = stored.as_ref().and_then(|stored| stored.source) == Some(version);
                (*page, current || progress.confirmed.contains(page))
            })
            .collect();
        pages.extend(progress.pages.iter().map(|page| (page.page, true)));
        let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        let current = pages.values().filter(|current| **current).count();
        (count(pages.len()), count(current))
    }
}

/// What a pass can do with a page that has no text of this version.
enum Reader {
    Engine {
        engine: Arc<dyn OcrEngine>,
        identity: OcrActiveIdentity,
        /// The count of governor changes when the engine was asked for.
        asked_at: u64,
    },
    /// Nothing can recognize: stored pages are only compared (SPEC-0009-R14).
    Nothing {
        /// How a page without text stands.
        page: OcrPageOutcome,
        /// How a file without a stored page stands.
        file: OcrFileOutcome,
        failure: Option<OcrFailure>,
    },
}

impl Reader {
    fn identity(&self) -> Option<&OcrActiveIdentity> {
        match self {
            Self::Engine { identity, .. } => Some(identity),
            Self::Nothing { .. } => None,
        }
    }
}

/// What one pass has found so far.
#[derive(Default)]
struct Progress {
    outcomes: Vec<OcrPageOutcome>,
    pages: Vec<OcrPageProvenance>,
    passages: Vec<OcrPassage>,
    confirmed: Vec<u32>,
    replaced: Vec<u32>,
    rendered: u32,
    recognized: u32,
    /// Pages that a later pass has to look at.
    pending: u32,
    /// Two pictures were held at once.
    two_held: bool,
    stopped: bool,
    failure: Option<OcrFailure>,
    /// The reason of each page that failed in this pass.
    newly_failed: Vec<OcrFailure>,
}

impl Progress {
    /// Add what the engine said of one page.
    fn take(&mut self, page: u32, transcript: Transcript) -> Result<(), OcrInterrupt> {
        match transcript {
            Transcript::Read { row, text } => {
                self.outcomes.push(page_outcome_of(row.characters));
                self.pages.push(row);
                if let Some(text) = text {
                    self.passages.push(OcrPassage { page, text });
                }
            }
            Transcript::Failed { raster_sha256 } => {
                self.failed(page, OcrFailure::EngineRuntime, raster_sha256);
            }
            Transcript::Cancelled => return Err(OcrInterrupt::Cancelled),
        }
        Ok(())
    }

    fn failed(&mut self, page: u32, reason: OcrFailure, raster_sha256: [u8; 32]) {
        self.failure = self.failure.or(Some(reason));
        self.newly_failed.push(reason);
        self.outcomes.push(OcrPageOutcome::Failed { reason });
        self.pages.push(OcrPageProvenance {
            page,
            mean_confidence: None,
            raster_sha256,
            text_sha256: FAILED_PAGE_TEXT_SENTINEL,
            characters: 0,
        });
    }
}

/// One line for a pass with failed pages: counts only, no name and no path.
fn log_failed_pages(failed: &[OcrFailure]) {
    if failed.is_empty() {
        return;
    }
    let count = |reason| failed.iter().filter(|failed| **failed == reason).count();
    tracing::warn!(
        timeout = count(OcrFailure::Timeout),
        memory_limit = count(OcrFailure::MemoryLimit),
        render = count(OcrFailure::Render),
        decode = count(OcrFailure::Decode),
        engine_load = count(OcrFailure::EngineLoad),
        engine_runtime = count(OcrFailure::EngineRuntime),
        "pages of a file failed in OCR"
    );
}

fn transcribed(outcomes: &[OcrPageOutcome]) -> u32 {
    let count = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, OcrPageOutcome::Transcribed { .. }))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn summary(total: u32, transcribed: u32, deferred: u32, outcome: OcrFileOutcome) -> OcrJobSummary {
    OcrJobSummary {
        pages_total: total,
        pages_ocrd: transcribed,
        pages_skipped: total.saturating_sub(transcribed),
        pages_deferred: deferred,
        outcome,
    }
}

/// The summary of a file whose stored pages all count and whose row says so, so
/// that nobody has to open it.
pub(super) fn settled(
    store: &dyn OcrProvenanceStore,
    file_id: i64,
    preprocessing: Option<u32>,
) -> Result<Option<OcrJobSummary>, OcrReadError> {
    let Some(file) = store.read_file_row(file_id)? else {
        return Ok(None);
    };
    let rows = store.read_page_rows(file_id)?;
    Ok(all_counted(
        &file,
        &rows,
        store.file_version(),
        preprocessing,
    ))
}

fn all_counted(
    file: &RawOcrFileRow,
    rows: &[RawOcrPageRow],
    version: FileSignature,
    preprocessing: Option<u32>,
) -> Option<OcrJobSummary> {
    if rows.is_empty() || i64::try_from(rows.len()).ok() != Some(file.pages_total) {
        return None;
    }
    let outcomes = (1..)
        .zip(rows)
        .map(|(number, row)| {
            decode_page(row)
                .filter(|page| page.record.page == number && page.counts(version, preprocessing))
                .map(|page| page_outcome_of_record(&page.record))
        })
        .collect::<Option<Vec<_>>>()?;
    let total = u32::try_from(outcomes.len()).unwrap_or(u32::MAX);
    let outcome = fold_page_outcomes(&outcomes);
    row_fits(file, preprocessing, outcome)
        .then(|| summary(total, transcribed(&outcomes), 0, outcome))
}

/// Decode the store's rows into provenance, treating anything this build cannot
/// read as absent (SPEC-0009-R19).
#[must_use]
pub fn decode_provenance(
    file: Option<RawOcrFileRow>,
    pages: Vec<RawOcrPageRow>,
) -> Option<OcrProvenance> {
    let file = file?;
    let preprocessing_version = u32::try_from(file.preprocessing_version).ok()?;
    let pages = pages
        .into_iter()
        .filter_map(|row| Some(decode_page(&row)?.record))
        .collect();
    Some(OcrProvenance {
        file: OcrFileProvenance {
            engine_id: file.engine_id,
            engine_revision: file.engine_revision,
            preprocessing_version,
            outcome: decode_outcome(&file.outcome, file.pages_ocred),
            pages_total: u32::try_from(file.pages_total).unwrap_or(u32::MAX),
            pages_ocred: u32::try_from(file.pages_ocred).unwrap_or(u32::MAX),
        },
        pages,
    })
}

/// The stored OCR text of each page that has one, taken out of its row.
pub(super) fn take_stored_texts(rows: &mut [RawOcrPageRow]) -> BTreeMap<u32, String> {
    rows.iter_mut()
        .filter_map(|row| Some((u32::try_from(row.page).ok()?, row.stored_text.take()?)))
        .collect()
}

/// The dates of all pages that the file has after a commit of `new` and
/// `replaced`: the text of the new passages and the stored text of the pages
/// that stay (SPEC-0006-R56).
pub(super) fn dates_after_commit(
    mut texts: BTreeMap<u32, String>,
    new: &[OcrPassage],
    replaced: &[u32],
) -> Option<String> {
    for page in replaced {
        texts.remove(page);
    }
    texts.extend(
        new.iter()
            .map(|passage| (passage.page, passage.text.clone())),
    );
    let passages: Vec<OcrPassage> = texts
        .into_iter()
        .map(|(page, text)| OcrPassage { page, text })
        .collect();
    ocr_doc_context(&passages)
}

/// The stored outcome label of a typed file outcome (SPEC-0006 §4.2's 1:1
/// labels).
#[must_use]
pub fn outcome_label(outcome: OcrFileOutcome) -> &'static str {
    match outcome {
        OcrFileOutcome::TextOnly => "text_only",
        OcrFileOutcome::Ocred { .. } => "ocred",
        OcrFileOutcome::PartialOcred { .. } => "partial_ocred",
        OcrFileOutcome::ImageOnly => "image_only",
        OcrFileOutcome::Unavailable { .. } => "unavailable",
        OcrFileOutcome::Failed { .. } => "failed",
    }
}

/// Decode a stored label. `unavailable` and `failed` are stored without their
/// reason, so they decode to `None`: the reason is health state, not
/// provenance, and inventing one would fabricate a typed value.
fn decode_outcome(label: &str, pages_ocred: i64) -> Option<OcrFileOutcome> {
    match label {
        "text_only" => Some(OcrFileOutcome::TextOnly),
        "ocred" => Some(OcrFileOutcome::Ocred {
            pages: u32::try_from(pages_ocred).unwrap_or(0),
        }),
        "partial_ocred" => Some(OcrFileOutcome::PartialOcred {
            pages: u32::try_from(pages_ocred).unwrap_or(0),
            pages_skipped: 0,
        }),
        "image_only" => Some(OcrFileOutcome::ImageOnly),
        _ => None,
    }
}

/// The pipeline failure class for a store fault on an OCR write.
#[must_use]
pub const fn write_error_kind(_error: OcrWriteError) -> JobErrorKind {
    JobErrorKind::Store
}

/// Compute deterministic bilingual date context from transcribed OCR passages
/// (ADR-0081, SPEC-0007-R60), detecting language so Portuguese OCR documents
/// disambiguate `DD/MM/YYYY` accurately.
pub fn ocr_doc_context(passages: &[OcrPassage]) -> Option<String> {
    if passages.is_empty() {
        return None;
    }
    let mut combined = String::new();
    for (idx, passage) in passages.iter().enumerate() {
        if idx > 0 {
            combined.push('\n');
        }
        combined.push_str(&passage.text);
    }
    use seeky_core::LanguageIdentifier;
    let guess = seeky_extract::HeuristicLanguageIdentifier::new().identify(&combined);
    let lang = (!guess.unknown).then_some(guess.tag.as_str());
    seeky_extract::extract_bilingual_date_context(&combined, lang)
}

#[cfg(test)]
mod doc_context_tests {
    use super::*;

    // SPEC-0007-R60 / ADR-0081: Portuguese OCR text disambiguates DD/MM/YYYY.
    #[test]
    fn ocr_commit_disambiguates_portuguese_dates_for_doc_context() {
        let passages = vec![OcrPassage {
            page: 1,
            text: "NOTA FISCAL DE ENERGIA ELÉTRICA DISTRIBUIÇÃO BRASÍLIA\nData de emissão: 05/10/2026\nReferência: 10/2026\nVencimento: 09/11/2026".to_string(),
        }];
        let ctx = ocr_doc_context(&passages).expect("Portuguese OCR bill must yield doc_context");
        assert!(
            ctx.contains("2026-10 outubro october 2026"),
            "expected October 2026 (DD/MM), got: {ctx}"
        );
        assert!(
            !ctx.contains("2026-05"),
            "05/10/2026 must be parsed as October 5 (pt), not May 10 (en): {ctx}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0009-R20: a file is left unopened only when its row says what its pages
    // do, whichever model read them.
    #[test]
    fn a_file_is_settled_when_its_row_fits_its_pages() {
        let version = FileSignature {
            size: 1,
            modified_ns: 1,
        };
        let row = |outcome: &str| RawOcrFileRow {
            engine_id: "ocr/old".into(),
            engine_revision: "1".into(),
            preprocessing_version: 1,
            outcome: outcome.into(),
            pages_total: 1,
            pages_ocred: 1,
        };
        let pages = [RawOcrPageRow {
            page: 1,
            mean_confidence: None,
            raster_sha256: vec![1; 32],
            text_sha256: vec![2; 32],
            characters: 4,
            stored_text: Some("text".into()),
            engine_id: "ocr/old".into(),
            engine_revision: "1".into(),
            preprocessing_version: 1,
            source: Some(version),
        }];
        let settled = |outcome, preprocessing| {
            all_counted(&row(outcome), &pages, version, preprocessing).is_some()
        };
        assert!(settled("ocred", Some(1)));
        assert!(!settled("ocred", Some(2)));
        assert!(!settled("partial_ocred", Some(1)));
    }

    fn read_max_pass_ms(value: Option<&str>) -> u32 {
        OcrRunConfig::from_lookup(|key| {
            (key == "ocr.max_pass_ms").then(|| value.unwrap_or_default().to_string())
        })
        .max_pass_ms
    }

    // SPEC-0009-R32, ADR-0060 item 5: the hidden budget defaults to 10 s,
    // clamps to 1,000-120,000 ms, and a malformed or absent value falls back
    // instead of failing the open.
    #[test]
    fn ocr_max_pass_ms_is_clamped_and_defaults_when_malformed() {
        assert_eq!(OcrRunConfig::default().max_pass_ms, 10_000);
        assert_eq!(read_max_pass_ms(None), 10_000);
        assert_eq!(read_max_pass_ms(Some("")), 10_000);
        assert_eq!(read_max_pass_ms(Some("soon")), 10_000);
        assert_eq!(read_max_pass_ms(Some("1")), 1_000);
        assert_eq!(read_max_pass_ms(Some("999999")), 120_000);
        assert_eq!(read_max_pass_ms(Some("25000")), 25_000);
    }
}
