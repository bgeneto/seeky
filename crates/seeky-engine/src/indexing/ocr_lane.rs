//! The OCR step as the semantic lane's work for one file (SPEC-0009-R22, §4.4).
//!
//! D-0171 makes OCR the semantic lane's job: there is no fourth lane and no
//! OCR priority rule, so this module is a *step* the lane runs between a file's
//! passages and its embedding windows, inside the same job and under the same
//! governor. Nothing here takes a store lock or a read snapshot across a page
//! transcription, and the pass itself starts no page while the governor is
//! paused (R22, R25).
//!
//! Which files the step runs for is decided from what the store already knows,
//! never from a second extraction pass: a file whose fast job settled with
//! [`JobErrorKind::ImageOnly`] has no text layer at all, so every page is a
//! candidate, and a file that already carries OCR provenance is re-OCR'd per
//! page by the pass's own rule (R11, R20).

use super::Clock;
use super::ocr::{
    OcrActiveIdentity, OcrAvailability, OcrAvailabilitySignal, OcrEngineSlot, OcrFileProvenance,
    OcrInterrupt, OcrMemorySignal, OcrOutcome, OcrPass, OcrPassHooks, OcrPassRequest,
    OcrProvenanceStore, OcrReadError, OcrRunConfig, OcrWrite, OcrWriteError, RasterPages,
    dates_after_commit, settled, take_stored_texts,
};
use seeky_core::{
    CancelToken, GovernorMode, ImageOcrFilterConfig, OcrEngine, OcrFailure, OcrFileOutcome,
    OcrJobSummary, OcrUnavailableReason,
};
use seeky_extract::{
    ImageDecodeCaps, ImageDecodeError, PageImage, PageRasterizer, PdfiumRasterizer, RasterError,
    RasterRequest, decode_image_for_recognition, image_page_count, image_page_count_of,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Rebuilds the installed OCR engine after a release (plan S4.4).
///
/// The lane holds the only strong reference to the loaded engine, so releasing
/// it returns its sessions and their memory; the next job rebuilds it through
/// this factory from the assets the capability transition used.
pub type OcrEngineFactory = Arc<dyn Fn() -> Option<Arc<dyn OcrEngine>> + Send + Sync>;

/// One document's pages and the renderer that produces them (SPEC-0009-R16).
///
/// A seam, not a policy: the engine supplies the PDFium renderer, and a test
/// supplies a synthetic one so the lane's behaviour is provable without a PDF
/// library or a model.
pub trait OcrRasterizers: Send + Sync {
    /// Whether this rasterizer supports `path` at all.
    ///
    /// Used before enqueuing `OcrBackfill` candidates so formats that this
    /// build cannot rasterize (for example image-only HTML under PDFium) are
    /// never queued in an infinite restart loop.
    fn supports_path(&self, _path: &Path) -> bool {
        true
    }

    /// The document's page renderer and its page count.
    ///
    /// # Errors
    ///
    /// [`RasterError::Unreadable`] when the file cannot be read right now, and
    /// any other error when this build cannot rasterize the document at all.
    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError>;
}

/// The production source: PDFium for a PDF, nothing for anything else.
///
/// This build's ingest gate accepts no image file (SPEC-0007-R40, SPEC-0008
/// Appendix A), so an image is never an OCR candidate here and a PDF without a
/// configured PDFium library resolves to no renderer instead of a guess.
pub struct PdfiumPages {
    library: Option<PathBuf>,
}

impl PdfiumPages {
    /// Bind to the PDFium library the extractor already uses.
    #[must_use]
    pub fn new(library: Option<PathBuf>) -> Self {
        Self { library }
    }
}

impl OcrRasterizers for PdfiumPages {
    fn supports_path(&self, path: &Path) -> bool {
        self.library.is_some()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    }

    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        let library = self.library.clone().filter(|_| self.supports_path(path));
        let library = library.ok_or(RasterError::Render)?;
        let rasterizer = PdfiumRasterizer::new(library, path.to_path_buf());
        let count = rasterizer.page_count()?;
        Ok((Arc::new(rasterizer), count))
    }
}

/// Whether `path` has a supported standalone image extension (SPEC-0008 Appendix A, ADR-0078).
#[must_use]
pub(crate) fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .and_then(seeky_core::classify_extension)
        .is_some_and(|(_, class)| class == seeky_core::FileClass::Image)
}

/// Whether the image file has pages after the first: only a TIFF can.
fn has_more_pages(path: &Path) -> bool {
    is_supported_image_path(path)
        && image_page_count(path, ImageDecodeCaps::PROVISIONAL_MAX_BYTES) > 1
}

/// Rasterizer for standalone image files (SPEC-0009-R17, R38, R39): one page,
/// or the pages of a TIFF.
pub struct ImagePageRasterizer {
    path: PathBuf,
    /// The bytes of the file, read once for all its pages.
    bytes: OnceLock<Vec<u8>>,
}

impl ImagePageRasterizer {
    /// Bind to a single image file on disk.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            bytes: OnceLock::new(),
        }
    }

    fn bytes(&self) -> Result<&[u8], RasterError> {
        if let Some(bytes) = self.bytes.get() {
            return Ok(bytes);
        }
        let unreadable = |error: std::io::Error| RasterError::Unreadable(error.kind());
        let metadata = std::fs::metadata(&self.path).map_err(unreadable)?;
        if metadata.len() > ImageDecodeCaps::PROVISIONAL_MAX_BYTES {
            return Err(RasterError::TooLarge);
        }
        let bytes = std::fs::read(&self.path).map_err(unreadable)?;
        Ok(self.bytes.get_or_init(|| bytes))
    }
}

impl PageRasterizer for ImagePageRasterizer {
    fn page_count(&self) -> Result<u32, RasterError> {
        // A file that cannot be read is not a file of one page: the stored pages
        // after the first would leave (SPEC-0009-R40).
        match self.bytes() {
            Ok(bytes) => Ok(image_page_count_of(bytes)),
            // The render says what is wrong with a file over the cap.
            Err(RasterError::TooLarge) => Ok(1),
            Err(error) => Err(error),
        }
    }

    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        let bytes = self.bytes()?;
        let caps = ImageDecodeCaps {
            max_pixels: request.max_pixels,
            max_bytes: ImageDecodeCaps::PROVISIONAL_MAX_BYTES,
        };
        let decoded = ImageOcrFilterConfig::DEFAULT_MAX_DECODED_PIXELS;
        let doc =
            decode_image_for_recognition(bytes, page, &caps, decoded).map_err(|err| match err {
                ImageDecodeError::ImageTooLarge => RasterError::TooLarge,
                ImageDecodeError::UnsupportedImage | ImageDecodeError::DecodeFailed => {
                    RasterError::Render
                }
                ImageDecodeError::Unreadable(kind) => RasterError::Unreadable(kind),
            })?;
        PageImage::new(
            page,
            doc.width,
            doc.height,
            doc.rgb,
            request.dpi,
            request.preprocessing_version,
        )
    }
}

/// Standalone image rasterizer source, independent of PDFium (SPEC-0009-R38).
pub struct ImagePages;

impl OcrRasterizers for ImagePages {
    fn supports_path(&self, path: &Path) -> bool {
        is_supported_image_path(path)
    }

    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        if !self.supports_path(path) {
            return Err(RasterError::Render);
        }
        let rasterizer = ImagePageRasterizer::new(path.to_path_buf());
        let pages = rasterizer.page_count()?;
        Ok((Arc::new(rasterizer), pages))
    }
}

/// Composite production rasterizer: PDFium for `.pdf` and `ImagePages` for
/// standalone images (SPEC-0009-R16, R17, R38, ADR-0078).
pub struct DocumentRasterizers {
    pdfium: PdfiumPages,
    images: ImagePages,
}

impl DocumentRasterizers {
    /// Bind PDFium (optional) alongside standalone image decoding.
    #[must_use]
    pub fn new(library: Option<PathBuf>) -> Self {
        Self {
            pdfium: PdfiumPages::new(library),
            images: ImagePages,
        }
    }
}

impl OcrRasterizers for DocumentRasterizers {
    fn supports_path(&self, path: &Path) -> bool {
        self.pdfium.supports_path(path) || self.images.supports_path(path)
    }

    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        if self.pdfium.supports_path(path) {
            self.pdfium.rasterizer(path)
        } else {
            self.images.rasterizer(path)
        }
    }
}

/// The OCR step's memory-pressure signal: the governor's own ceiling
/// (SPEC-0009-R26).
///
/// Above the ceiling the pass releases its sessions, exactly as the memory
/// gauge pauses the semantic lane the step runs on. An unknown gauge reads `0`
/// and never presses, so a platform without a safe resident-bytes source keeps
/// today's behaviour instead of fabricating pressure.
pub struct CeilingPressure<G: super::MemoryGauge + ?Sized> {
    used: Arc<G>,
    /// Read on every check, so the dynamic host-RAM ceiling the governor
    /// recomputes as it observes the host applies here too (ADR-0071). A fixed
    /// ceiling is the degenerate case: a closure that always answers the same.
    ceiling: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl<G: super::MemoryGauge + ?Sized> CeilingPressure<G> {
    /// A signal over one gauge and a fixed ceiling.
    #[must_use]
    pub fn new(used: Arc<G>, ceiling: u64) -> Self {
        Self {
            used,
            ceiling: Arc::new(move || ceiling),
        }
    }

    /// A signal over one gauge and the ceiling a closure reports right now.
    #[must_use]
    pub fn dynamic(used: Arc<G>, ceiling: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        Self { used, ceiling }
    }
}

impl<G: super::MemoryGauge + ?Sized> OcrMemorySignal for CeilingPressure<G> {
    fn under_pressure(&self) -> bool {
        let ceiling = (self.ceiling)();
        ceiling > 0 && self.used.used_bytes() > ceiling
    }
}

/// What the step did for one file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrStep {
    /// No OCR step ran: this build cannot rasterize the document, or the library
    /// that reads its pages does not load. Nothing rides
    /// `JobFinished`, because nothing was attempted.
    NotRun,
    /// The pass stopped before a page because the governor paused or the work
    /// was cancelled: the job stays pending (R22, R25).
    Deferred,
    /// The file cannot be read right now. Nothing is recorded about it, and the
    /// caller tries again later (SPEC-0007-R10).
    Unreadable(std::io::ErrorKind),
    /// `commit_ocr` failed with a store error; caller must defer with backoff
    /// instead of settling the job as `Skipped { Empty }`.
    StoreFailed,
    /// The file changed or went while it was read: nothing was stored, and the
    /// job starts again (SPEC-0009-R40).
    Stale,
    /// The pass finished and resolved a typed file outcome (R13).
    Ran(OcrJobSummary),
}

/// The OCR step one engine owns.
///
/// One instance per engine: the pass keeps the session's last-used instant, so
/// `ocr.session_idle_seconds` can unload the engine between jobs (R26).
pub struct OcrLane {
    pass: OcrPass,
    rasterizers: Arc<dyn OcrRasterizers>,
    /// The engine a capability transition installed, read by the slot's loader.
    ///
    /// The lane owns the only strong reference while an engine is loaded, so a
    /// release actually drops it (plan S4.4).
    installed: Arc<Mutex<Option<Arc<dyn OcrEngine>>>>,
    /// Identity of the last installed engine, retained across memory-saving
    /// releases (`drop_installed`) so terminal outcomes for corrupt or
    /// zero-page documents still persist their `ocr_files` provenance row
    /// while `ready` is true.
    last_identity: Mutex<Option<OcrActiveIdentity>>,
    /// Rebuilds the engine a release dropped (plan S4.4).
    factory: Arc<Mutex<Option<OcrEngineFactory>>>,
    /// Whether a pack is installed, which is the availability the pass reads on
    /// every run (R14).
    ready: Arc<AtomicBool>,
    /// Live `ocr.enabled` toggle read on every run so `set_ocr_enabled` takes
    /// effect immediately without restart.
    enabled: Arc<AtomicBool>,
    /// `ocr.preprocessing_version`, part of the provenance identity (R19).
    preprocessing_version: u32,
}

impl OcrLane {
    /// A lane whose engine is installed later, by the capability transition.
    #[must_use]
    pub fn production(
        config: OcrRunConfig,
        rasterizers: Arc<dyn OcrRasterizers>,
        clock: Arc<dyn Clock>,
        pressure: Arc<dyn OcrMemorySignal>,
        mode: Arc<dyn Fn() -> GovernorMode + Send + Sync>,
        hooks: OcrPassHooks,
    ) -> Self {
        let installed: Arc<Mutex<Option<Arc<dyn OcrEngine>>>> = Arc::new(Mutex::new(None));
        let factory: Arc<Mutex<Option<OcrEngineFactory>>> = Arc::new(Mutex::new(None));
        let ready = Arc::new(AtomicBool::new(false));
        let mut config = config;
        let preprocessing_version = config.preprocessing_version;
        let enabled = Arc::new(AtomicBool::new(config.enabled));
        let slot = {
            let installed = Arc::clone(&installed);
            let factory = Arc::clone(&factory);
            Arc::new(OcrEngineSlot::new(Arc::new(move || {
                if let Some(engine) = installed.lock().ok().and_then(|engine| engine.clone()) {
                    return Some(engine);
                }
                // A release dropped the engine; rebuild it from the assets the
                // capability transition installed it from (plan S4.4).
                let factory = factory.lock().ok().and_then(|factory| factory.clone())?;
                let engine = factory()?;
                if let Ok(mut slot) = installed.lock() {
                    *slot = Some(Arc::clone(&engine));
                }
                Some(engine)
            })))
        };
        let availability = live_availability(Arc::clone(&ready), Arc::clone(&enabled));
        // `live_availability` enforces `enabled` dynamically; keep `pass.config.enabled = true`
        // so enabling OCR live after starting disabled takes effect immediately.
        config.enabled = true;
        Self {
            pass: OcrPass::new(
                config,
                availability,
                Vec::new(),
                mode,
                clock,
                pressure,
                slot,
            )
            .with_hooks(hooks),
            rasterizers,
            installed,
            last_identity: Mutex::new(None),
            factory,
            ready,
            enabled,
            preprocessing_version,
        }
    }

    /// Update `ocr.enabled` live without restarting the engine.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if !enabled {
            self.pass.reset_engine_failure();
        }
    }

    /// Install the factory a release reloads through (plan S4.4).
    ///
    /// Until a factory is installed the lane cannot free a released engine and
    /// reload it, so it keeps today's behaviour: the slot's cache is dropped and
    /// the installed engine stays.
    pub fn set_engine_factory(&self, factory: OcrEngineFactory) {
        if let Ok(mut slot) = self.factory.lock() {
            *slot = Some(factory);
        }
    }

    /// Release the loaded OCR engine when it has been idle for
    /// `ocr.session_idle_seconds` (SPEC-0009-R26).
    pub fn release_if_idle(&self) -> bool {
        // Asked and dropped under one lock: an engine that is installed after
        // the answer stays.
        let dropped = {
            let Ok(mut installed) = self.installed.lock() else {
                return false;
            };
            if !self.pass.idle_elapsed() {
                return false;
            }
            self.take_reloadable(&mut installed)
        };
        self.pass.release_now() || dropped
    }

    /// Milliseconds until [`Self::release_if_idle`] has something to release.
    pub(crate) fn release_in_ms(&self) -> i64 {
        self.pass.idle_in_ms()
    }

    /// Release the loaded OCR engine on a memory-pressure signal
    /// (SPEC-0009-R26).
    pub fn release_on_pressure(&self) -> bool {
        if !self.pass.is_under_pressure() {
            return false;
        }
        self.release_now()
    }

    /// Release the loaded OCR engine now, at a memory-pressure pause boundary
    /// (ADR-0064 / SPEC-0007-R50). Idempotent.
    pub fn release_now(&self) -> bool {
        // An explicit release always drops the engine, even when the slot's
        // cache was already empty: the lane's reference is what keeps its
        // sessions and memory alive (plan S4.4). It goes while the slot is held,
        // so that no load finds it. The slot is locked before `installed`, as in
        // the loader.
        self.pass.release_now_and(|| self.drop_installed())
    }

    /// [`Self::release_now`] that does not wait for an engine that is loading.
    /// `false` when one is: nothing was released.
    pub(crate) fn try_release_now(&self) -> bool {
        self.pass
            .try_release_now_and(|| self.drop_installed())
            .is_some()
    }

    /// Drop the lane's only strong reference to the loaded engine.
    ///
    /// The next job rebuilds one through the factory; with no factory there is
    /// nothing to reload from, so the engine stays installed.
    fn drop_installed(&self) -> bool {
        self.installed
            .lock()
            .is_ok_and(|mut installed| self.take_reloadable(&mut installed))
    }

    /// [`Self::drop_installed`] for a caller that holds the engine.
    fn take_reloadable(&self, installed: &mut Option<Arc<dyn OcrEngine>>) -> bool {
        let has_factory = self.factory.lock().is_ok_and(|factory| factory.is_some());
        has_factory && installed.take().is_some()
    }

    /// Install the engine a capability transition made available (R14).
    ///
    /// The transition is what re-arms the files whose OCR was deferred; the
    /// caller re-enqueues them, this method only makes the engine current.
    pub fn install(&self, engine: Arc<dyn OcrEngine>) {
        let identity = OcrActiveIdentity::of(engine.as_ref(), self.preprocessing_version);
        if let Ok(mut last_identity) = self.last_identity.lock() {
            *last_identity = Some(identity);
        }
        // The idle time starts before the engine can be seen, so that an idle
        // release never finds a new engine with the old time (R26).
        self.pass.touch_last_used();
        if let Ok(mut installed) = self.installed.lock() {
            *installed = Some(engine);
        }
        // A cached load failure belongs to the previous engine (R27).
        self.pass.reset_engine_failure();
        self.ready.store(true, Ordering::SeqCst);
    }

    /// The provider the installed engine serves on right now (SPEC-0012-R62).
    #[must_use]
    pub fn active_provider(&self) -> Option<seeky_core::ProviderKind> {
        let engine = self
            .installed
            .lock()
            .ok()
            .and_then(|engine| engine.clone())?;
        Some(engine.active_provider())
    }

    /// The installed engine's identity, for provenance (R19) and the
    /// preprocessing version (R20).
    #[must_use]
    pub fn active_identity(&self) -> Option<OcrActiveIdentity> {
        let engine = self
            .installed
            .lock()
            .ok()
            .and_then(|engine| engine.clone())?;
        Some(OcrActiveIdentity::of(
            engine.as_ref(),
            self.preprocessing_version,
        ))
    }

    /// The installed OCR engine's active model descriptor, when loaded (SPEC-0012-R62).
    #[must_use]
    pub fn active_descriptor(&self) -> Option<seeky_core::ActiveModelDescriptor> {
        let engine = self
            .installed
            .lock()
            .ok()
            .and_then(|engine| engine.clone())?;
        engine.descriptor().cloned()
    }

    /// The settings in force.
    #[must_use]
    pub fn config(&self) -> &OcrRunConfig {
        self.pass.config()
    }

    /// Whether the configured rasterizer supports `path` for OCR.
    #[must_use]
    pub fn supports_path(&self, path: &Path) -> bool {
        self.rasterizers.supports_path(path)
    }

    /// Run the step for one file.
    ///
    /// `cancel` is the job's token: it is checked before the first page and
    /// inside the decoder, so a cancelled scope commits neither passages nor
    /// provenance (R25). A file whose stored pages all count is not opened.
    pub fn step(
        &self,
        file_id: i64,
        path: &Path,
        store: &dyn OcrProvenanceStore,
        cancel: &CancelToken,
    ) -> OcrStep {
        if !self.rasterizers.supports_path(path) {
            return OcrStep::NotRun;
        }
        let preprocessing = self
            .reading_identity()
            .map(|active| active.preprocessing_version);
        match settled(store, file_id, preprocessing) {
            // An older version read only the first page of a TIFF (R39).
            Ok(Some(summary)) if summary.pages_total != 1 || !has_more_pages(path) => {
                return OcrStep::Ran(summary);
            }
            Ok(_) => {}
            Err(OcrReadError) => return OcrStep::StoreFailed,
        }
        // A panic ends this file only. The rasterizer is new, and nothing of it
        // is used after one.
        let opened = catch_unwind(AssertUnwindSafe(|| self.rasterizers.rasterizer(path)))
            .unwrap_or(Err(RasterError::Render));
        let (rasterizer, count) = match opened {
            Err(RasterError::Unreadable(kind)) => return OcrStep::Unreadable(kind),
            // Nothing is known about the file, so the next search finds it again.
            Err(RasterError::NoReader) => return OcrStep::NotRun,
            Err(RasterError::Render | RasterError::TooLarge | RasterError::Timeout) => {
                return self.record_terminal_outcome(
                    file_id,
                    store,
                    OcrFileOutcome::Failed {
                        reason: OcrFailure::Render,
                    },
                );
            }
            Ok((_, 0)) => {
                return self.record_terminal_outcome(
                    file_id,
                    store,
                    OcrFileOutcome::Ocred { pages: 0 },
                );
            }
            Ok(pair) => pair,
        };
        match self.note_more_pages(file_id, store, count) {
            Ok(()) => {}
            Err(OcrWriteError::Stale) => return OcrStep::Stale,
            Err(OcrWriteError::Store) => return OcrStep::StoreFailed,
        }
        let pages: Vec<u32> = (1..=count).collect();
        // Every page is a candidate because the file has no text layer at all;
        // a page with committed OCR text is reused by the pass's own rule (R20).
        let chars_per_page = vec![0_u32; pages.len()];
        let source = RasterPages {
            rasterizer,
            config: self.pass.config().raster(),
            page_time: self.pass.page_time(),
        };
        let request = OcrPassRequest {
            file_id,
            pages: &pages,
            chars_per_page: &chars_per_page,
            // Extraction identified no language for a file with no text, and
            // this step runs no identifier of its own (R15, A-5).
            language: None,
            source: &source,
            store,
            cancel,
        };
        // Standalone images additionally apply the ADR-0078 relevance filter (R38).
        let image_filter = is_supported_image_path(path).then(ImageOcrFilterConfig::default);
        let outcome = self
            .pass
            .run_with_image_filter(request, image_filter.as_ref());
        match outcome {
            OcrOutcome::Deferred {
                interrupt: OcrInterrupt::Unreadable(kind),
            } => OcrStep::Unreadable(kind),
            OcrOutcome::Deferred {
                interrupt: OcrInterrupt::NoReader,
            } => OcrStep::NotRun,
            OcrOutcome::Deferred { .. } => OcrStep::Deferred,
            OcrOutcome::Finished(finished) if finished.stale => OcrStep::Stale,
            OcrOutcome::Finished(finished) if finished.store_failed => OcrStep::StoreFailed,
            OcrOutcome::Finished(finished) => OcrStep::Ran(finished.summary),
        }
    }

    /// A file with more pages than its stored recognition knows counts as
    /// unfinished from here on (SPEC-0009-R39). This is written also when no
    /// engine can run now, so that the file is found when one can (R14).
    fn note_more_pages(
        &self,
        file_id: i64,
        store: &dyn OcrProvenanceStore,
        pages: u32,
    ) -> Result<(), OcrWriteError> {
        let Ok(row) = store.read_file_row(file_id) else {
            return Err(OcrWriteError::Store);
        };
        let Some(row) = row else {
            return Ok(());
        };
        // A row without pages is a file that could not be opened at all.
        if row.pages_total <= 0 || row.pages_total >= i64::from(pages) {
            return Ok(());
        }
        let pages_ocred = u32::try_from(row.pages_ocred).unwrap_or(0);
        // A commit replaces the dates of a scan, so it carries those of the
        // stored pages (SPEC-0006-R56).
        let Ok(mut rows) = store.read_page_rows(file_id) else {
            return Err(OcrWriteError::Store);
        };
        let doc_context = dates_after_commit(take_stored_texts(&mut rows), &[], &[]);
        store.commit_ocr(OcrWrite {
            file_id,
            file: OcrFileProvenance {
                engine_id: row.engine_id,
                engine_revision: row.engine_revision,
                preprocessing_version: u32::try_from(row.preprocessing_version).unwrap_or(0),
                outcome: Some(OcrFileOutcome::PartialOcred {
                    pages: pages_ocred,
                    pages_skipped: 0,
                }),
                pages_total: pages,
                pages_ocred,
            },
            pages: Vec::new(),
            passages: Vec::new(),
            replaced_pages: Vec::new(),
            confirmed_pages: Vec::new(),
            doc_context,
        })
    }

    /// Persist a terminal `ocr_files` row when a supported document has zero
    /// pages or cannot be opened by the rasterizer, so `reocr_candidates`
    /// converges instead of re-enqueuing the file on every startup.
    ///
    /// Stored pages of another version of the file go, with an engine or without;
    /// those of this version stay (SPEC-0009-R40).
    fn record_terminal_outcome(
        &self,
        file_id: i64,
        store: &dyn OcrProvenanceStore,
        outcome: OcrFileOutcome,
    ) -> OcrStep {
        if file_id < 0 {
            return OcrStep::NotRun;
        }
        let version = store.file_version();
        let Ok(mut rows) = store.read_page_rows(file_id) else {
            return OcrStep::StoreFailed;
        };
        let texts = take_stored_texts(&mut rows);
        let (kept, gone): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .partition(|row| row.source == Some(version));
        let gone: Vec<u32> = gone
            .iter()
            .filter_map(|row| u32::try_from(row.page).ok())
            .collect();
        let kept = u32::try_from(kept.len()).unwrap_or(u32::MAX);
        let file = match self.reading_identity() {
            Some(active) => OcrFileProvenance {
                engine_id: active.engine_id,
                engine_revision: active.engine_revision,
                preprocessing_version: active.preprocessing_version,
                outcome: Some(outcome),
                pages_total: 0,
                pages_ocred: kept,
            },
            // Without an engine only old pages are taken away, and the file waits
            // for OCR.
            None => {
                let Ok(row) = store.read_file_row(file_id) else {
                    return OcrStep::StoreFailed;
                };
                let row = row.filter(|_| !gone.is_empty());
                let Some(row) = row else {
                    return OcrStep::NotRun;
                };
                let outcome = if kept == 0 {
                    OcrFileOutcome::ImageOnly
                } else {
                    OcrFileOutcome::PartialOcred {
                        pages: kept,
                        pages_skipped: 0,
                    }
                };
                OcrFileProvenance {
                    engine_id: row.engine_id,
                    engine_revision: row.engine_revision,
                    preprocessing_version: u32::try_from(row.preprocessing_version).unwrap_or(0),
                    outcome: Some(outcome),
                    pages_total: u32::try_from(row.pages_total).unwrap_or(0),
                    pages_ocred: kept,
                }
            }
        };
        let outcome = file.outcome.unwrap_or(outcome);
        let doc_context = dates_after_commit(texts, &[], &gone);
        let write = OcrWrite {
            file_id,
            file,
            pages: Vec::new(),
            passages: Vec::new(),
            replaced_pages: gone,
            confirmed_pages: Vec::new(),
            doc_context,
        };
        match store.commit_ocr(write) {
            Ok(()) => OcrStep::Ran(OcrJobSummary {
                pages_total: 0,
                pages_ocrd: 0,
                pages_skipped: 0,
                pages_deferred: 0,
                outcome,
            }),
            Err(OcrWriteError::Stale) => OcrStep::Stale,
            Err(OcrWriteError::Store) => OcrStep::StoreFailed,
        }
    }

    /// The engine that would read a page now, also while its sessions are
    /// released; `None` while OCR cannot run.
    pub(crate) fn reading_identity(&self) -> Option<OcrActiveIdentity> {
        if !self.enabled.load(Ordering::SeqCst) || !self.ready.load(Ordering::SeqCst) {
            return None;
        }
        self.active_identity().or_else(|| {
            self.last_identity
                .lock()
                .ok()
                .and_then(|identity| identity.clone())
        })
    }
}

impl std::fmt::Debug for OcrLane {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OcrLane")
            .field("config", self.pass.config())
            .field("ready", &self.ready.load(Ordering::SeqCst))
            .finish()
    }
}

fn live_availability(ready: Arc<AtomicBool>, enabled: Arc<AtomicBool>) -> OcrAvailabilitySignal {
    OcrAvailabilitySignal::live(move || {
        if !enabled.load(Ordering::SeqCst) {
            OcrAvailability::NotReady(OcrUnavailableReason::Disabled)
        } else if ready.load(Ordering::SeqCst) {
            OcrAvailability::Ready
        } else {
            OcrAvailability::NotReady(OcrUnavailableReason::PackAbsent)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::capture::capture;
    use crate::indexing::ocr::{
        OcrReadError, OcrWrite, OcrWriteError, RawOcrFileRow, RawOcrPageRow,
    };
    use crate::indexing::{
        Control, EventBus, FakeClock, Governor, HostCpu, NoMemoryPressure, SystemClock,
        SystemPower, page_time,
    };
    use seeky_core::{
        CpuTopology, FileSignature, GovernorCeilings, ImageInput, InferError, LogicalCpu,
        OcrCapabilityIdentity, OcrLine, OcrPageText,
    };
    use seeky_extract::{PageImage, RasterError, RasterRequest};
    use std::time::Duration;

    /// The version of the file that each pass of these tests reads.
    const VERSION: FileSignature = FileSignature {
        size: 70,
        modified_ns: 1_000_000_000,
    };

    struct OnePageRasterizer;
    impl PageRasterizer for OnePageRasterizer {
        fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
            PageImage::new(
                page,
                1,
                1,
                vec![1, 2, 3],
                request.dpi,
                request.preprocessing_version,
            )
        }
        fn page_count(&self) -> Result<u32, RasterError> {
            Ok(1)
        }
    }
    struct OnePageRasterizers;
    impl OcrRasterizers for OnePageRasterizers {
        fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
            Ok((Arc::new(OnePageRasterizer), 1))
        }
    }
    struct FixedOcrEngine(OcrCapabilityIdentity);
    impl OcrEngine for FixedOcrEngine {
        fn identity(&self) -> &OcrCapabilityIdentity {
            &self.0
        }
        fn supported_languages(&self) -> &[String] {
            &[]
        }
        fn recognize_page_detailed(
            &self,
            _image: ImageInput<'_>,
            _cancel: &CancelToken,
        ) -> Result<OcrPageText, InferError> {
            Ok(OcrPageText {
                text: "hello ocr".into(),
                lines: vec![OcrLine {
                    text: "hello ocr".into(),
                    confidence: Some(0.95),
                }],
                mean_confidence: Some(0.95),
                stage_timings: None,
            })
        }
    }
    struct FailingOcrStore;
    impl OcrProvenanceStore for FailingOcrStore {
        fn file_version(&self) -> FileSignature {
            VERSION
        }

        fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
            Ok(None)
        }
        fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
            Ok(Vec::new())
        }
        fn commit_ocr(&self, _write: OcrWrite) -> Result<(), OcrWriteError> {
            Err(OcrWriteError::Store)
        }
    }

    #[test]
    fn commit_ocr_store_error_is_deferred_not_skipped_empty() {
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(OnePageRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.install(Arc::new(FixedOcrEngine(OcrCapabilityIdentity::Asset {
            asset_id: "fake".into(),
            revision: "r1".into(),
        })));
        let step = lane.step(
            1,
            Path::new("scan.pdf"),
            &FailingOcrStore,
            &CancelToken::new(),
        );
        assert_eq!(
            step,
            OcrStep::StoreFailed,
            "commit_ocr store failure must surface as OcrStep::StoreFailed so semantic lane defers with backoff instead of settling Skipped(Empty)"
        );
    }

    #[test]
    fn nfd_ocr_passage_normalizes_to_nfc_before_commit() {
        // SPEC-0006-R45 / SPEC-0009-R10: an NFD transcription (a decomposed
        // cedilla and tilde) is committed as NFC, so it matches an NFC query
        // and the stored hash is the hash of the committed text.
        struct NfdOcrEngine(OcrCapabilityIdentity);
        impl OcrEngine for NfdOcrEngine {
            fn identity(&self) -> &OcrCapabilityIdentity {
                &self.0
            }
            fn supported_languages(&self) -> &[String] {
                &[]
            }
            fn recognize_page_detailed(
                &self,
                _image: ImageInput<'_>,
                _cancel: &CancelToken,
            ) -> Result<OcrPageText, InferError> {
                let nfd = "Manutenc\u{327}a\u{303}o do contrato".to_string();
                Ok(OcrPageText {
                    text: nfd.clone(),
                    lines: vec![OcrLine {
                        text: nfd,
                        confidence: Some(0.95),
                    }],
                    mean_confidence: Some(0.95),
                    stage_timings: None,
                })
            }
        }
        struct CapturingOcrStore {
            passages: Mutex<Vec<String>>,
        }
        impl OcrProvenanceStore for CapturingOcrStore {
            fn file_version(&self) -> FileSignature {
                VERSION
            }

            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(None)
            }
            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(Vec::new())
            }
            fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
                if let Ok(mut passages) = self.passages.lock() {
                    *passages = write
                        .passages
                        .into_iter()
                        .map(|passage| passage.text)
                        .collect();
                }
                Ok(())
            }
        }

        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(OnePageRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.install(Arc::new(NfdOcrEngine(OcrCapabilityIdentity::Asset {
            asset_id: "nfd-ocr".into(),
            revision: "r1".into(),
        })));
        let store = CapturingOcrStore {
            passages: Mutex::new(Vec::new()),
        };
        let step = lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new());
        assert!(matches!(step, OcrStep::Ran(summary) if summary.pages_ocrd == 1));
        let passages = store.passages.lock().expect("captured passages").clone();
        assert_eq!(
            passages,
            vec!["Manutenção do contrato".to_string()],
            "the committed OCR passage must be NFC"
        );
    }

    #[test]
    fn set_ocr_enabled_and_engine_slot_reset_apply_live() {
        struct CountingOcr {
            id: OcrCapabilityIdentity,
            calls: Arc<std::sync::atomic::AtomicUsize>,
        }
        impl OcrEngine for CountingOcr {
            fn identity(&self) -> &OcrCapabilityIdentity {
                &self.id
            }
            fn supported_languages(&self) -> &[String] {
                &[]
            }
            fn recognize_page_detailed(
                &self,
                _image: ImageInput<'_>,
                _cancel: &CancelToken,
            ) -> Result<OcrPageText, InferError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(OcrPageText {
                    text: "ok".into(),
                    lines: vec![OcrLine {
                        text: "ok".into(),
                        confidence: Some(0.9),
                    }],
                    mean_confidence: Some(0.9),
                    stage_timings: None,
                })
            }
        }
        struct OkStore;
        impl OcrProvenanceStore for OkStore {
            fn file_version(&self) -> FileSignature {
                VERSION
            }

            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(None)
            }
            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(Vec::new())
            }
            fn commit_ocr(&self, _write: OcrWrite) -> Result<(), OcrWriteError> {
                Ok(())
            }
        }

        // Start disabled, then enable live and verify engine runs; then disable live.
        let lane = OcrLane::production(
            OcrRunConfig {
                enabled: false,
                ..OcrRunConfig::default()
            },
            Arc::new(OnePageRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        let calls_v1 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        lane.install(Arc::new(CountingOcr {
            id: OcrCapabilityIdentity::Asset {
                asset_id: "ocr".into(),
                revision: "v1".into(),
            },
            calls: Arc::clone(&calls_v1),
        }));
        let disabled_step = lane.step(1, Path::new("a.pdf"), &OkStore, &CancelToken::new());
        assert_eq!(calls_v1.load(Ordering::SeqCst), 0, "disabled initially");
        assert!(matches!(disabled_step, OcrStep::Ran(s) if s.pages_ocrd == 0));

        lane.set_enabled(true);
        let enabled_step = lane.step(1, Path::new("a.pdf"), &OkStore, &CancelToken::new());
        assert_eq!(
            calls_v1.load(Ordering::SeqCst),
            1,
            "set_enabled(true) applies live"
        );
        assert!(matches!(enabled_step, OcrStep::Ran(s) if s.pages_ocrd == 1));

        // Install a new engine (e.g. after provider speed test) while the slot
        // is already Loaded: reset() must clear SlotState::Loaded so v2 runs.
        let calls_v2 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        lane.install(Arc::new(CountingOcr {
            id: OcrCapabilityIdentity::Asset {
                asset_id: "ocr".into(),
                revision: "v2".into(),
            },
            calls: Arc::clone(&calls_v2),
        }));
        let _ = lane.step(2, Path::new("b.pdf"), &OkStore, &CancelToken::new());
        assert_eq!(
            calls_v2.load(Ordering::SeqCst),
            1,
            "OcrEngineSlot::reset() must evict SlotState::Loaded so the newly installed engine runs"
        );
        assert_eq!(
            calls_v1.load(Ordering::SeqCst),
            1,
            "old engine must not run again"
        );

        lane.set_enabled(false);
        let _ = lane.step(3, Path::new("c.pdf"), &OkStore, &CancelToken::new());
        assert_eq!(
            calls_v2.load(Ordering::SeqCst),
            1,
            "set_enabled(false) must stop OCR live without restart"
        );
    }

    #[test]
    fn pdfium_pages_only_supports_pdfs_when_library_is_configured() {
        let with_lib = PdfiumPages::new(Some(PathBuf::from("pdfium.dll")));
        assert!(with_lib.supports_path(Path::new("scan.pdf")));
        assert!(with_lib.supports_path(Path::new("nested/SCAN.PDF")));
        assert!(!with_lib.supports_path(Path::new("image-only.html")));
        assert!(!with_lib.supports_path(Path::new("notes.txt")));

        let without_lib = PdfiumPages::new(None);
        assert!(!without_lib.supports_path(Path::new("scan.pdf")));
        assert!(!without_lib.supports_path(Path::new("image-only.html")));
    }

    #[test]
    fn unrasterizable_or_zero_page_supported_file_records_terminal_provenance() {
        struct FailingRasterizers;
        impl OcrRasterizers for FailingRasterizers {
            fn rasterizer(
                &self,
                _path: &Path,
            ) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
                Err(RasterError::Render)
            }
        }
        struct ZeroPageRasterizers;
        impl OcrRasterizers for ZeroPageRasterizers {
            fn rasterizer(
                &self,
                _path: &Path,
            ) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
                Ok((Arc::new(OnePageRasterizer), 0))
            }
        }
        struct RecordingStore {
            writes: Mutex<Vec<OcrWrite>>,
        }
        impl OcrProvenanceStore for RecordingStore {
            fn file_version(&self) -> FileSignature {
                VERSION
            }

            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(None)
            }
            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(Vec::new())
            }
            fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
                self.writes.lock().expect("writes lock").push(write);
                Ok(())
            }
        }
        let identity = OcrCapabilityIdentity::Asset {
            asset_id: "ocr/test".into(),
            revision: "rev1".into(),
        };

        let store = RecordingStore {
            writes: Mutex::new(Vec::new()),
        };
        let failing_lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(FailingRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        failing_lane.install(Arc::new(FixedOcrEngine(identity.clone())));
        let step = failing_lane.step(42, Path::new("corrupt.pdf"), &store, &CancelToken::new());
        assert!(matches!(
            step,
            OcrStep::Ran(OcrJobSummary {
                outcome: OcrFileOutcome::Failed {
                    reason: OcrFailure::Render
                },
                ..
            })
        ));
        let writes = store.writes.lock().expect("writes lock");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].file_id, 42);
        assert_eq!(writes[0].file.engine_id, "ocr/test");
        assert_eq!(writes[0].file.engine_revision, "rev1");
        assert_eq!(
            writes[0].file.outcome,
            Some(OcrFileOutcome::Failed {
                reason: OcrFailure::Render
            })
        );
        drop(writes);

        let zero_store = RecordingStore {
            writes: Mutex::new(Vec::new()),
        };
        let zero_lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(ZeroPageRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        zero_lane.install(Arc::new(FixedOcrEngine(identity)));
        let step = zero_lane.step(43, Path::new("empty.pdf"), &zero_store, &CancelToken::new());
        assert!(matches!(
            step,
            OcrStep::Ran(OcrJobSummary {
                outcome: OcrFileOutcome::Ocred { pages: 0 },
                ..
            })
        ));
        let writes = zero_store.writes.lock().expect("writes lock");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].file_id, 43);
        assert_eq!(
            writes[0].file.outcome,
            Some(OcrFileOutcome::Ocred { pages: 0 })
        );
    }

    // SPEC-0009-R40: a result that the store refuses because the file changed is no
    // failure of the store: the job starts again.
    #[test]
    fn a_result_of_an_older_file_is_no_failure() {
        struct Outrun;
        impl OcrProvenanceStore for Outrun {
            fn file_version(&self) -> FileSignature {
                VERSION
            }

            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(None)
            }
            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(Vec::new())
            }
            fn commit_ocr(&self, _write: OcrWrite) -> Result<(), OcrWriteError> {
                Err(OcrWriteError::Stale)
            }
        }
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(OnePageRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.install(Arc::new(FixedOcrEngine(OcrCapabilityIdentity::Asset {
            asset_id: "fake".into(),
            revision: "r1".into(),
        })));
        let step = lane.step(1, Path::new("scan.pdf"), &Outrun, &CancelToken::new());
        assert_eq!(step, OcrStep::Stale);
    }

    /// A store with one dated page of a scan, and `row` for the file.
    struct DatedPages {
        row: Option<RawOcrFileRow>,
        writes: Mutex<Vec<OcrWrite>>,
    }
    impl OcrProvenanceStore for DatedPages {
        fn file_version(&self) -> FileSignature {
            VERSION
        }

        fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
            Ok(self.row.clone())
        }
        fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
            Ok({
                vec![RawOcrPageRow {
                    page: 1,
                    mean_confidence: None,
                    raster_sha256: vec![1; 32],
                    text_sha256: vec![2; 32],
                    characters: 15,
                    stored_text: Some("Invoice 10/2025".into()),
                    engine_id: "engine".into(),
                    engine_revision: "1".into(),
                    preprocessing_version: 1,
                    source: Some(VERSION),
                }]
            })
        }
        fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
            self.writes.lock().expect("writes").push(write);
            Ok(())
        }
    }

    // SPEC-0006-R56: a commit that stores no page keeps the dates of the pages
    // that the file has.
    #[test]
    fn a_terminal_outcome_keeps_the_dates_of_the_stored_pages() {
        struct NoPages;
        impl OcrRasterizers for NoPages {
            fn rasterizer(
                &self,
                _path: &Path,
            ) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
                Err(RasterError::Render)
            }
        }
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(NoPages),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.install(Arc::new(FixedOcrEngine(OcrCapabilityIdentity::Asset {
            asset_id: "fake".into(),
            revision: "r1".into(),
        })));
        let store = DatedPages {
            row: None,
            writes: Mutex::new(Vec::new()),
        };
        lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new());

        let writes = store.writes.lock().expect("writes");
        let dates = writes[0].doc_context.as_deref().unwrap_or_default();
        assert!(dates.contains("2025-10"), "{dates:?}");
    }

    // SPEC-0006-R56, SPEC-0009-R39: so does the commit that only notes that the
    // file has more pages than its recognition knows.
    #[test]
    fn noting_more_pages_keeps_the_dates_of_the_stored_pages() {
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(ImagePages),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        let store = DatedPages {
            row: Some(RawOcrFileRow {
                engine_id: "engine".into(),
                engine_revision: "1".into(),
                preprocessing_version: 1,
                outcome: "ocred".into(),
                pages_total: 1,
                pages_ocred: 1,
            }),
            writes: Mutex::new(Vec::new()),
        };
        lane.note_more_pages(1, &store, 2).expect("noted");

        let writes = store.writes.lock().expect("writes");
        let dates = writes[0].doc_context.as_deref().unwrap_or_default();
        assert!(dates.contains("2025-10"), "{dates:?}");
    }

    /// An engine whose drop is observable, so "the last reference went away" is
    /// an assertion about the engine itself and not about a state flag.
    struct DroppableOcrEngine {
        id: OcrCapabilityIdentity,
        drops: Arc<std::sync::atomic::AtomicUsize>,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl OcrEngine for DroppableOcrEngine {
        fn identity(&self) -> &OcrCapabilityIdentity {
            &self.id
        }
        fn supported_languages(&self) -> &[String] {
            &[]
        }
        fn recognize_page_detailed(
            &self,
            _image: ImageInput<'_>,
            _cancel: &CancelToken,
        ) -> Result<OcrPageText, InferError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(OcrPageText {
                text: "ok".into(),
                lines: vec![OcrLine {
                    text: "ok".into(),
                    confidence: Some(0.9),
                }],
                mean_confidence: Some(0.9),
                stage_timings: None,
            })
        }
    }

    impl Drop for DroppableOcrEngine {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn droppable_engine(
        asset_id: &str,
        drops: &Arc<std::sync::atomic::AtomicUsize>,
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> Arc<dyn OcrEngine> {
        Arc::new(DroppableOcrEngine {
            id: OcrCapabilityIdentity::Asset {
                asset_id: asset_id.into(),
                revision: "r1".into(),
            },
            drops: Arc::clone(drops),
            calls: Arc::clone(calls),
        })
    }

    struct OkayStore;
    impl OcrProvenanceStore for OkayStore {
        fn file_version(&self) -> FileSignature {
            VERSION
        }

        fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
            Ok(None)
        }
        fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
            Ok(Vec::new())
        }
        fn commit_ocr(&self, _write: OcrWrite) -> Result<(), OcrWriteError> {
            Ok(())
        }
    }

    /// A memory gauge that reports one fixed number of resident bytes.
    struct FixedUsed(u64);
    impl crate::indexing::MemoryGauge for FixedUsed {
        fn used_bytes(&self) -> u64 {
            self.0
        }
    }

    // SPEC-0009-R26, ADR-0071, plan S4.4: the step's pressure signal reads the
    // ceiling on every check, so the governor's dynamic host-RAM ceiling applies
    // instead of a value captured once (the 1.75 GB floor forever).
    #[test]
    fn ocr_ceiling_pressure_reads_the_dynamic_ceiling() {
        let ceiling = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let pressure = CeilingPressure::dynamic(Arc::new(FixedUsed(3_000_000_000)), {
            let ceiling = Arc::clone(&ceiling);
            Arc::new(move || ceiling.load(Ordering::SeqCst))
        });
        assert!(
            !pressure.under_pressure(),
            "an unknown ceiling never presses"
        );
        ceiling.store(4_000_000_000, Ordering::SeqCst);
        assert!(
            !pressure.under_pressure(),
            "3 GB resident is below a 4 GB ceiling"
        );
        ceiling.store(2_000_000_000, Ordering::SeqCst);
        assert!(
            pressure.under_pressure(),
            "the same resident set presses once the ceiling drops below it"
        );

        // The fixed form is the degenerate case: the ADR-0064 floor.
        let floor = CeilingPressure::new(Arc::new(FixedUsed(2_000_000_000)), 1_750_000_000);
        assert!(
            floor.under_pressure(),
            "2 GB resident exceeds the 1.75 GB floor"
        );
        let under = CeilingPressure::new(Arc::new(FixedUsed(1_000_000_000)), 1_750_000_000);
        assert!(!under.under_pressure());
    }

    // SPEC-0009-R26, ADR-0064: the lane holds the only strong reference to the
    // loaded engine, so each release frees the engine's sessions and memory
    // instead of dropping a slot clone while the lane keeps the engine alive.
    // The next job rebuilds one through the factory (plan S4.4).
    #[test]
    fn ocr_lane_release_drops_last_engine_arc() {
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let clock = Arc::new(FakeClock::new(0));
        let lane = OcrLane::production(
            OcrRunConfig {
                session_idle_seconds: 1,
                ..OcrRunConfig::default()
            },
            Arc::new(OnePageRasterizers),
            clock.clone(),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.set_engine_factory(Arc::new({
            let drops = Arc::clone(&drops);
            let calls = Arc::clone(&calls);
            let builds = Arc::clone(&builds);
            move || {
                builds.fetch_add(1, Ordering::SeqCst);
                Some(droppable_engine("ocr/reload", &drops, &calls))
            }
        }));
        lane.install(droppable_engine("ocr/installed", &drops, &calls));
        assert!(matches!(
            lane.step(1, Path::new("scan.pdf"), &OkayStore, &CancelToken::new()),
            OcrStep::Ran(_)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let installed = lane.active_identity().expect("installed engine");

        // An explicit release drops the last reference.
        assert!(lane.release_now(), "release_now reports the release");
        assert_eq!(
            drops.load(Ordering::SeqCst),
            1,
            "the lane's only Arc is gone, so the engine's sessions are freed"
        );
        assert!(lane.active_identity().is_none());

        // The next job reloads through the factory and serves normally.
        assert!(matches!(
            lane.step(2, Path::new("scan.pdf"), &OkayStore, &CancelToken::new()),
            OcrStep::Ran(_)
        ));
        assert_eq!(builds.load(Ordering::SeqCst), 1, "one reload");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            lane.active_identity().map(|active| active.engine_id),
            Some("ocr/reload".to_string()),
            "the reloaded engine is the one installed again"
        );

        // An idle release behaves the same.
        clock.advance(2_000);
        assert!(lane.release_if_idle(), "idle for longer than the ceiling");
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        assert!(matches!(
            lane.step(3, Path::new("scan.pdf"), &OkayStore, &CancelToken::new()),
            OcrStep::Ran(_)
        ));
        assert_eq!(builds.load(Ordering::SeqCst), 2);

        // And so does a pressure release.
        struct PressedSignal;
        impl OcrMemorySignal for PressedSignal {
            fn under_pressure(&self) -> bool {
                true
            }
        }
        let pressed = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(OnePageRasterizers),
            Arc::new(SystemClock),
            Arc::new(PressedSignal),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        pressed.set_engine_factory(Arc::new({
            let drops = Arc::clone(&drops);
            let calls = Arc::clone(&calls);
            move || Some(droppable_engine("ocr/pressed", &drops, &calls))
        }));
        pressed.install(droppable_engine("ocr/pressed", &drops, &calls));
        let _ = pressed.step(4, Path::new("scan.pdf"), &OkayStore, &CancelToken::new());
        assert!(
            pressed.release_on_pressure(),
            "a pressed signal releases the engine"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 3);

        // Without a factory there is nothing to reload from, so a release keeps
        // the installed engine instead of stranding the lane (R14).
        let bare = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(OnePageRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        bare.install(droppable_engine("ocr/bare", &drops, &calls));
        assert!(!bare.release_now(), "no factory, no release");
        assert!(bare.active_identity().is_some());
        assert_eq!(drops.load(Ordering::SeqCst), 3, "nothing was dropped");
        assert_eq!(installed.engine_id, "ocr/installed");
    }

    // SPEC-0012-R56: a lane that asks during a release waits for it. Else it takes the engine
    // that is about to go, and keeps it.
    #[test]
    fn a_release_holds_the_slot_until_the_engine_is_gone() {
        /// Notes at its drop whether the slot of the lane was held.
        struct Probe {
            identity: OcrCapabilityIdentity,
            lane: std::sync::Weak<OcrLane>,
            held: Arc<Mutex<Option<bool>>>,
        }
        impl OcrEngine for Probe {
            fn identity(&self) -> &OcrCapabilityIdentity {
                &self.identity
            }
            fn supported_languages(&self) -> &[String] {
                &[]
            }
            fn recognize_page_detailed(
                &self,
                _image: ImageInput<'_>,
                _cancel: &CancelToken,
            ) -> Result<OcrPageText, InferError> {
                Err(InferError::Cancelled)
            }
        }
        impl Drop for Probe {
            fn drop(&mut self) {
                if let Some(lane) = self.lane.upgrade() {
                    *self.held.lock().unwrap() =
                        Some(lane.pass.try_release_now_and(|| false).is_none());
                }
            }
        }
        struct Pressed;
        impl OcrMemorySignal for Pressed {
            fn under_pressure(&self) -> bool {
                true
            }
        }
        type Release = fn(&OcrLane) -> bool;
        let releases: [(&str, Release); 3] = [
            ("now", OcrLane::release_now),
            ("without waiting", OcrLane::try_release_now),
            ("under pressure", OcrLane::release_on_pressure),
        ];
        let mut held_by = Vec::new();
        for (name, release) in releases {
            let lane = Arc::new(OcrLane::production(
                OcrRunConfig::default(),
                Arc::new(OnePageRasterizers),
                Arc::new(SystemClock),
                Arc::new(Pressed),
                Arc::new(|| GovernorMode::Default),
                OcrPassHooks::default(),
            ));
            lane.set_engine_factory(Arc::new(|| None));
            let held = Arc::new(Mutex::new(None));
            lane.install(Arc::new(Probe {
                identity: OcrCapabilityIdentity::Asset {
                    asset_id: "ocr/probe".into(),
                    revision: "r1".into(),
                },
                lane: Arc::downgrade(&lane),
                held: Arc::clone(&held),
            }));
            assert!(release(&lane), "{name}");
            held_by.push((name, *held.lock().unwrap()));
        }
        assert_eq!(held_by, releases.map(|(name, _)| (name, Some(true))));
    }

    /// Runs one action at the next read of the time, so that a test can put
    /// it between two steps of the lane.
    #[derive(Default)]
    struct HookClock {
        next: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Clock for HookClock {
        fn now_ms(&self) -> i64 {
            let action = self.next.lock().unwrap().take();
            if let Some(action) = action {
                action();
            }
            10_000
        }
    }

    // SPEC-0009-R26: the idle time of an engine starts when it is installed.
    // An idle release that runs at the same time must leave it: a factory that
    // finds no pack brings nothing back, and every later picture stays unread.
    #[test]
    fn an_idle_release_during_an_install_keeps_the_new_engine() {
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let never_used = |clock: &Arc<HookClock>| {
            let lane = OcrLane::production(
                OcrRunConfig {
                    session_idle_seconds: 1,
                    ..OcrRunConfig::default()
                },
                Arc::new(OnePageRasterizers),
                clock.clone(),
                Arc::new(NoMemoryPressure),
                Arc::new(|| GovernorMode::Default),
                OcrPassHooks::default(),
            );
            lane.set_engine_factory(Arc::new(|| None));
            Arc::new(lane)
        };

        // The release runs while the install reads the time.
        let clock = Arc::new(HookClock::default());
        let lane = never_used(&clock);
        let releasing = Arc::clone(&lane);
        *clock.next.lock().unwrap() = Some(Box::new(move || {
            releasing.release_if_idle();
        }));
        lane.install(droppable_engine("ocr/first", &drops, &calls));
        assert!(lane.active_identity().is_some(), "released in its install");

        // The install runs while the release asks how long the lane was idle.
        let clock = Arc::new(HookClock::default());
        let lane = never_used(&clock);
        let installing = Arc::clone(&lane);
        let engine = droppable_engine("ocr/second", &drops, &calls);
        let waiting = Arc::new(Mutex::new(None));
        let installer = Arc::clone(&waiting);
        *clock.next.lock().unwrap() = Some(Box::new(move || {
            // A release that holds the engine while it asks makes the install
            // wait, so the install needs a thread of its own then.
            if installing.installed.try_lock().is_ok() {
                installing.install(engine);
            } else {
                let install = std::thread::spawn(move || installing.install(engine));
                *installer.lock().unwrap() = Some(install);
            }
        }));
        lane.release_if_idle();
        if let Some(install) = waiting.lock().unwrap().take() {
            install.join().unwrap();
        }
        assert!(
            lane.active_identity().is_some(),
            "released after its install"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 0);
    }

    // SPEC-0009-R26: `release_if_idle` and `release_on_pressure` must drop
    // `self.installed` even when `OcrEngineSlot` is already `Unloaded` (both
    // after `install` with no jobs run and after a mid-pass slot unload), while
    // still respecting `ocr.session_idle_seconds`.
    #[test]
    fn ocr_lane_release_if_idle_and_on_pressure_drop_installed_when_slot_unloaded() {
        struct TogglePressure(Arc<AtomicBool>);
        impl OcrMemorySignal for TogglePressure {
            fn under_pressure(&self) -> bool {
                self.0.load(Ordering::SeqCst)
            }
        }

        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let pressed = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(FakeClock::new(10_000));
        let lane = OcrLane::production(
            OcrRunConfig {
                session_idle_seconds: 60,
                ..OcrRunConfig::default()
            },
            Arc::new(OnePageRasterizers),
            clock.clone(),
            Arc::new(TogglePressure(Arc::clone(&pressed))),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.set_engine_factory(Arc::new({
            let drops = Arc::clone(&drops);
            let calls = Arc::clone(&calls);
            move || Some(droppable_engine("ocr/factory", &drops, &calls))
        }));

        // Case 1a: installed at startup with no jobs run (`OcrEngineSlot` is
        // `Unloaded`); `release_if_idle` respects `session_idle_seconds` and
        // drops the last `Arc` once the timeout elapses.
        lane.install(droppable_engine("ocr/idle-unused", &drops, &calls));
        assert!(
            !lane.release_if_idle(),
            "must not drop immediately after install"
        );
        clock.advance(59_999);
        assert!(
            !lane.release_if_idle(),
            "must not drop before session_idle_seconds elapses"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        assert!(lane.active_identity().is_some());

        clock.advance(1);
        assert!(
            lane.release_if_idle(),
            "idle timeout elapsed; must drop installed engine even when slot is Unloaded"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(lane.active_identity().is_none());
        assert!(
            !lane.release_if_idle(),
            "second release_if_idle is a no-op once installed is already dropped"
        );

        // Case 1b: installed with no jobs run (`OcrEngineSlot` is `Unloaded`);
        // `release_on_pressure` drops only when pressure is active.
        lane.install(droppable_engine("ocr/pressure-unused", &drops, &calls));
        assert!(
            !lane.release_on_pressure(),
            "must not drop when not under pressure"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        pressed.store(true, Ordering::SeqCst);
        assert!(
            lane.release_on_pressure(),
            "active pressure must drop installed engine even when slot is Unloaded"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        assert!(lane.active_identity().is_none());
        assert!(
            !lane.release_on_pressure(),
            "second release_on_pressure is a no-op once installed is already dropped"
        );

        // Case 2: mid-pass pressure unloads `OcrEngineSlot` while `installed`
        // still holds the engine; a subsequent `OcrLane::release_on_pressure`
        // must still drop `installed` and free the last `Arc`.
        pressed.store(false, Ordering::SeqCst);
        assert!(matches!(
            lane.step(1, Path::new("scan.pdf"), &OkayStore, &CancelToken::new()),
            OcrStep::Ran(_)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(lane.active_identity().is_some());

        pressed.store(true, Ordering::SeqCst);
        assert!(
            lane.pass.release_on_pressure(),
            "mid-pass pressure transitions OcrEngineSlot from Loaded to Unloaded"
        );
        assert_eq!(
            drops.load(Ordering::SeqCst),
            2,
            "lane.installed still holds the last Arc until OcrLane releases it"
        );
        assert!(
            lane.release_on_pressure(),
            "OcrLane::release_on_pressure must still drop installed when slot is already Unloaded"
        );
        assert_eq!(drops.load(Ordering::SeqCst), 3);
        assert!(lane.active_identity().is_none());
    }

    #[test]
    fn ocr_lane_records_terminal_outcome_after_engine_release() {
        struct UnopenablePdfRasterizers;
        impl OcrRasterizers for UnopenablePdfRasterizers {
            fn supports_path(&self, _path: &Path) -> bool {
                true
            }
            fn rasterizer(
                &self,
                _path: &Path,
            ) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
                Err(RasterError::Render)
            }
        }
        struct RecordingStore {
            writes: Mutex<Vec<OcrWrite>>,
        }
        impl OcrProvenanceStore for RecordingStore {
            fn file_version(&self) -> FileSignature {
                VERSION
            }

            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(None)
            }
            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(Vec::new())
            }
            fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
                self.writes.lock().expect("writes lock").push(write);
                Ok(())
            }
        }

        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(UnopenablePdfRasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.set_engine_factory(Arc::new({
            let drops = Arc::clone(&drops);
            let calls = Arc::clone(&calls);
            move || Some(droppable_engine("ocr/released", &drops, &calls))
        }));
        lane.install(droppable_engine("ocr/released", &drops, &calls));
        assert!(lane.release_now());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(
            lane.active_identity().is_none(),
            "engine is unloaded after release_now"
        );

        let store = RecordingStore {
            writes: Mutex::new(Vec::new()),
        };
        let step = lane.step(99, Path::new("corrupt.pdf"), &store, &CancelToken::new());
        assert!(matches!(
            step,
            OcrStep::Ran(OcrJobSummary {
                outcome: OcrFileOutcome::Failed {
                    reason: OcrFailure::Render
                },
                ..
            })
        ));
        let writes = store.writes.lock().expect("writes lock");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].file_id, 99);
        assert_eq!(writes[0].file.engine_id, "ocr/released");
        assert_eq!(writes[0].file.engine_revision, "r1");
        assert_eq!(
            writes[0].file.outcome,
            Some(OcrFileOutcome::Failed {
                reason: OcrFailure::Render
            })
        );
    }

    // SPEC-0009-R38 (ADR-0078): DocumentRasterizers decodes standalone images
    // even when PDFium is absent (library = None).
    #[test]
    fn image_pages_rasterizes_without_pdfium() {
        let dir = std::env::temp_dir().join(format!("seeky-img-raster-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let img_path = dir.join("bill.bmp");
        // Write a tiny valid 4x4 24-bit BMP without needing image crate in seeky-engine dev-deps:
        // Build a minimal valid 2x2 uncompressed 24-bit BMP (70 bytes).
        let mut bmp = Vec::with_capacity(70);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&70u32.to_le_bytes()); // file size
        bmp.extend_from_slice(&0u32.to_le_bytes()); // reserved
        bmp.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
        bmp.extend_from_slice(&40u32.to_le_bytes()); // DIB header size
        bmp.extend_from_slice(&2i32.to_le_bytes()); // width = 2
        bmp.extend_from_slice(&2i32.to_le_bytes()); // height = 2
        bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp.extend_from_slice(&24u16.to_le_bytes()); // bpp
        bmp.extend_from_slice(&[0u8; 24]); // compression..important colors
        // 2 rows of 2 RGB pixels (6 bytes + 2 bytes padding each = 16 bytes)
        bmp.extend_from_slice(&[10, 20, 30, 40, 50, 60, 0, 0]);
        bmp.extend_from_slice(&[70, 80, 90, 100, 110, 120, 0, 0]);
        std::fs::write(&img_path, &bmp).expect("write bmp");

        let rasterizers = DocumentRasterizers::new(None);
        assert!(!rasterizers.supports_path(Path::new("doc.pdf")));
        assert!(rasterizers.supports_path(&img_path));
        assert!(rasterizers.supports_path(Path::new("scan.TIFF")));
        assert!(!rasterizers.supports_path(Path::new("photo.avif")));

        let (rasterizer, count) = rasterizers
            .rasterizer(&img_path)
            .expect("image rasterizer without pdfium");
        assert_eq!(count, 1);
        let request = RasterRequest {
            dpi: 300,
            max_pixels: 16_777_216,
            preprocessing_version: 1,
            recipe: None,
            time: seeky_extract::USUAL_PAGE_TIME,
        };
        let page = rasterizer.render(1, &request).expect("render page 1");
        assert_eq!(page.page, 1);
        assert_eq!((page.width, page.height), (2, 2));
        assert_eq!(page.rgb.len(), 12);

        // SPEC-0009 §5.6: a picture without a picture in it is broken; about one
        // that cannot be read nothing is known. A rasterizer reads its file
        // once, so each new state of the file has its own.
        std::fs::write(&img_path, "no picture").expect("write");
        let rasterizer = ImagePageRasterizer::new(img_path.clone());
        let broken = rasterizer.render(1, &request).map(|_| ());
        assert_eq!(broken, Err(RasterError::Render));
        std::fs::remove_file(&img_path).expect("remove");
        let rasterizer = ImagePageRasterizer::new(img_path.clone());
        let gone = rasterizer.render(1, &request).map(|_| ());
        let kind = std::io::ErrorKind::NotFound;
        assert_eq!(gone, Err(RasterError::Unreadable(kind)));
    }

    // SPEC-0009-R40: a file that cannot be read is not a file of one page, whose
    // other stored pages would leave.
    #[test]
    fn an_image_that_cannot_be_read_has_no_page_count() {
        let missing = std::env::temp_dir().join(format!(
            "seeky-ocr-no-page-count-{}.tif",
            std::process::id()
        ));
        let count = ImagePageRasterizer::new(missing).page_count();
        let kind = std::io::ErrorKind::NotFound;
        assert_eq!(count, Err(RasterError::Unreadable(kind)));
    }

    // SPEC-0009-R38 (ADR-0078 D2): irrelevant / short OCR text on a standalone
    // image resolves to NoText, persists zero passages, records provenance, and
    // is not retried on a second pass.
    #[test]
    fn standalone_image_irrelevant_ocr_writes_no_passages_and_is_not_retried() {
        struct NoisyPhotoEngine {
            identity: OcrCapabilityIdentity,
            calls: Arc<std::sync::atomic::AtomicUsize>,
        }

        impl OcrEngine for NoisyPhotoEngine {
            fn identity(&self) -> &OcrCapabilityIdentity {
                &self.identity
            }

            fn recognize_page_detailed(
                &self,
                _image: ImageInput<'_>,
                _cancel: &CancelToken,
            ) -> Result<OcrPageText, InferError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                // Only 2 words — fails the `> 2` words rule (ADR-0078 D2).
                Ok(OcrPageText {
                    text: "EXIT SIGN".to_string(),
                    mean_confidence: Some(0.92),
                    lines: Vec::new(),
                    stage_timings: None,
                })
            }
        }

        struct StatefulStore {
            file_row: Mutex<Option<RawOcrFileRow>>,
            page_rows: Mutex<Vec<RawOcrPageRow>>,
            passages: Mutex<Vec<super::super::ocr::OcrPassage>>,
        }

        impl OcrProvenanceStore for StatefulStore {
            fn file_version(&self) -> FileSignature {
                VERSION
            }

            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                Ok(self.file_row.lock().expect("file_row").clone())
            }

            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Ok(self.page_rows.lock().expect("page_rows").clone())
            }

            fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
                let (engine_id, engine_revision, preprocessing_version) = (
                    write.file.engine_id.clone(),
                    write.file.engine_revision.clone(),
                    i64::from(write.file.preprocessing_version),
                );
                *self.file_row.lock().expect("file_row") = Some(RawOcrFileRow {
                    engine_id: write.file.engine_id,
                    engine_revision: write.file.engine_revision,
                    preprocessing_version: i64::from(write.file.preprocessing_version),
                    outcome: "ocred".to_string(),
                    pages_total: i64::from(write.file.pages_total),
                    pages_ocred: i64::from(write.file.pages_ocred),
                });
                let pages = write
                    .pages
                    .into_iter()
                    .map(|p| RawOcrPageRow {
                        page: i64::from(p.page),
                        mean_confidence: p.mean_confidence,
                        raster_sha256: p.raster_sha256.to_vec(),
                        text_sha256: p.text_sha256.to_vec(),
                        characters: i64::from(p.characters),
                        stored_text: None,
                        engine_id: engine_id.clone(),
                        engine_revision: engine_revision.clone(),
                        preprocessing_version,
                        source: Some(VERSION),
                    })
                    .collect();
                *self.page_rows.lock().expect("page_rows") = pages;
                self.passages
                    .lock()
                    .expect("passages")
                    .extend(write.passages);
                Ok(())
            }
        }

        let dir = std::env::temp_dir().join(format!("seeky-img-noisy-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let img_path = dir.join("vacation.bmp");
        let mut bmp = Vec::with_capacity(70);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&70u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&2i32.to_le_bytes());
        bmp.extend_from_slice(&2i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 24]);
        bmp.extend_from_slice(&[1, 2, 3, 4, 5, 6, 0, 0]);
        bmp.extend_from_slice(&[7, 8, 9, 10, 11, 12, 0, 0]);
        std::fs::write(&img_path, &bmp).expect("write bmp");

        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(DocumentRasterizers::new(None)),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            OcrPassHooks::default(),
        );
        lane.install(Arc::new(NoisyPhotoEngine {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "ppocrv6-test".to_string(),
                revision: "r1".to_string(),
            },
            calls: Arc::clone(&calls),
        }));

        let store = StatefulStore {
            file_row: Mutex::new(None),
            page_rows: Mutex::new(Vec::new()),
            passages: Mutex::new(Vec::new()),
        };

        // Pass 1: OCR runs, relevance filter rejects "EXIT SIGN" -> NoText, 0 passages.
        let step1 = lane.step(7, &img_path, &store, &CancelToken::new());
        assert!(matches!(
            step1,
            OcrStep::Ran(OcrJobSummary {
                outcome: OcrFileOutcome::Ocred { pages: 0 },
                ..
            })
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(store.passages.lock().expect("passages").is_empty());
        assert!(store.file_row.lock().expect("file_row").is_some());

        // Pass 2 (resumed / unchanged): provenance is reused, OCR engine is NOT called again.
        let step2 = lane.step(7, &img_path, &store, &CancelToken::new());
        assert!(matches!(step2, OcrStep::Ran(_)));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_file(&img_path);
    }

    // SPEC-0009-R19 (F123): a read of the store that fails is not "nothing stored",
    // neither for a file that could be left unopened nor for one that cannot be
    // opened. Both end as a failed write does, with nothing written.
    #[test]
    fn a_read_error_of_the_store_ends_the_step() {
        /// The file row can be read when `file_row` says so; the page rows never.
        struct Unread {
            file_row: bool,
        }
        impl OcrProvenanceStore for Unread {
            fn file_version(&self) -> FileSignature {
                VERSION
            }
            fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
                if self.file_row {
                    Ok(None)
                } else {
                    Err(OcrReadError)
                }
            }
            fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
                Err(OcrReadError)
            }
            fn commit_ocr(&self, _write: OcrWrite) -> Result<(), OcrWriteError> {
                panic!("nothing is written")
            }
        }
        struct CannotOpen;
        impl OcrRasterizers for CannotOpen {
            fn rasterizer(
                &self,
                _path: &Path,
            ) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
                Err(RasterError::Render)
            }
        }
        let step = |rasterizers: Arc<dyn OcrRasterizers>, file_row| {
            let lane = OcrLane::production(
                OcrRunConfig::default(),
                rasterizers,
                Arc::new(SystemClock),
                Arc::new(NoMemoryPressure),
                Arc::new(|| seeky_core::GovernorMode::Default),
                OcrPassHooks::default(),
            );
            let store = Unread { file_row };
            lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new())
        };
        // The file row decides whether the file is opened at all.
        assert_eq!(
            step(Arc::new(OnePageRasterizers), false),
            OcrStep::StoreFailed
        );
        // A file that cannot be opened loses pages only when they can be read.
        assert_eq!(step(Arc::new(CannotOpen), true), OcrStep::StoreFailed);
    }

    /// How the drawing of one page ends, from its number and the time it has.
    type Draw = Arc<dyn Fn(u32, Duration) -> Result<(), RasterError> + Send + Sync>;

    /// A document of three pages.
    #[derive(Clone)]
    struct ThreePages(Draw);
    impl PageRasterizer for ThreePages {
        fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
            (self.0)(page, request.time)?;
            OnePageRasterizer.render(page, request)
        }
        fn page_count(&self) -> Result<u32, RasterError> {
            Ok(3)
        }
    }
    impl OcrRasterizers for ThreePages {
        fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
            Ok((Arc::new(self.clone()), 3))
        }
    }

    /// Keeps what the first commit of a file wrote.
    #[derive(Default)]
    struct KeptStore {
        file: Mutex<Option<RawOcrFileRow>>,
        pages: Mutex<Vec<RawOcrPageRow>>,
    }
    impl OcrProvenanceStore for KeptStore {
        fn file_version(&self) -> FileSignature {
            VERSION
        }
        fn read_file_row(&self, _file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
            Ok(self.file.lock().expect("file row").clone())
        }
        fn read_page_rows(&self, _file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
            Ok(self.pages.lock().expect("page rows").clone())
        }
        fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
            let preprocessing_version = i64::from(write.file.preprocessing_version);
            *self.pages.lock().expect("page rows") = write
                .pages
                .iter()
                .map(|page| RawOcrPageRow {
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
                    preprocessing_version,
                    source: Some(VERSION),
                })
                .collect();
            *self.file.lock().expect("file row") = Some(RawOcrFileRow {
                engine_id: write.file.engine_id,
                engine_revision: write.file.engine_revision,
                preprocessing_version,
                outcome: "partial_ocred".to_string(),
                pages_total: i64::from(write.file.pages_total),
                pages_ocred: i64::from(write.file.pages_ocred),
            });
            Ok(())
        }
    }

    fn lane_over(rasterizers: impl OcrRasterizers + 'static, hooks: OcrPassHooks) -> OcrLane {
        let lane = OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(rasterizers),
            Arc::new(SystemClock),
            Arc::new(NoMemoryPressure),
            Arc::new(|| GovernorMode::Default),
            hooks,
        );
        lane.install(Arc::new(FixedOcrEngine(OcrCapabilityIdentity::Asset {
            asset_id: "fake".into(),
            revision: "r1".into(),
        })));
        lane
    }

    /// Reads a file of three pages whose second page ends as `second` says, and
    /// checks that this page fails alone and is not drawn again.
    fn the_second_page_fails_alone(second: fn() -> Result<(), RasterError>) {
        let drawn = Arc::new(Mutex::new(Vec::new()));
        let pages = ThreePages(Arc::new({
            let drawn = Arc::clone(&drawn);
            move |page, _| {
                drawn.lock().expect("drawn").push(page);
                if page == 2 { second() } else { Ok(()) }
            }
        }));
        let lane = lane_over(pages, OcrPassHooks::default());
        let store = KeptStore::default();
        let step = || lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new());

        let first = step();
        assert!(
            matches!(
                first,
                OcrStep::Ran(OcrJobSummary {
                    pages_total: 3,
                    pages_ocrd: 2,
                    pages_deferred: 0,
                    outcome: OcrFileOutcome::PartialOcred { pages: 2, .. },
                    ..
                })
            ),
            "{first:?}"
        );
        let rows = store.pages.lock().expect("page rows").clone();
        let texts: Vec<_> = rows
            .iter()
            .map(|row| (row.page, row.stored_text.as_deref()))
            .collect();
        assert_eq!(
            texts,
            [(1, Some("hello ocr")), (2, None), (3, Some("hello ocr"))]
        );
        // How a failed page is stored.
        assert_eq!(rows[1].text_sha256, [0_u8; 32]);
        assert_eq!(rows[1].characters, 0);

        assert_eq!(step(), first, "the same version of the file again");
        assert_eq!(*drawn.lock().expect("drawn"), [1, 2, 3]);

        // The lane goes on with the next file.
        let other = KeptStore::default();
        let next = lane.step(2, Path::new("other.pdf"), &other, &CancelToken::new());
        assert_eq!(next, first);
    }

    // SPEC-0009-R18
    #[test]
    fn a_page_over_its_time_fails_alone() {
        the_second_page_fails_alone(|| Err(RasterError::Timeout));
    }

    // SPEC-0009-R18
    #[test]
    fn a_page_has_twice_the_time_in_the_economical_mode() {
        // Two kinds of cores: at full speed the thread plan asks for no EcoQoS.
        let cpus = (0..)
            .zip([1_u8, 1, 0, 0])
            .map(|(number, class)| LogicalCpu {
                id: u32::from(number),
                group: 0,
                number,
                core: u32::from(number),
                class,
            });
        let governor = Governor::with_cpu(
            GovernorCeilings::default(),
            Arc::new(SystemPower),
            Arc::new(EventBus::default()),
            Control::new(),
            Arc::new(SystemClock),
            false,
            HostCpu::without_placing(CpuTopology::new(cpus.collect())),
        );
        governor
            .set_mode(GovernorMode::FullSpeed)
            .expect("full speed");
        let times = Arc::new(Mutex::new(Vec::new()));
        let pages = ThreePages(Arc::new({
            let (times, governor) = (Arc::clone(&times), Arc::clone(&governor));
            move |_, time| {
                times.lock().expect("times").push(time);
                // The mode changes while the first page is drawn.
                governor
                    .set_mode(GovernorMode::Default)
                    .expect("economical");
                Ok(())
            }
        }));
        let hooks = OcrPassHooks {
            page_time: Arc::new(move || page_time(&governor)),
            ..OcrPassHooks::default()
        };
        let lane = lane_over(pages, hooks);
        let store = KeptStore::default();
        lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new());
        assert_eq!(
            *times.lock().expect("times"),
            [20, 40, 40].map(Duration::from_secs)
        );
    }

    // SPEC-0009-R18
    #[test]
    fn a_page_whose_reader_panics_fails_alone() {
        the_second_page_fails_alone(|| panic!("the reader panics"));

        // So does a file whose reader panics while it is opened.
        struct PanicsOnOpen;
        impl OcrRasterizers for PanicsOnOpen {
            fn rasterizer(
                &self,
                _path: &Path,
            ) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
                panic!("the reader panics")
            }
        }
        let lane = lane_over(PanicsOnOpen, OcrPassHooks::default());
        let store = KeptStore::default();
        let step = lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new());
        assert!(
            matches!(
                step,
                OcrStep::Ran(OcrJobSummary {
                    outcome: OcrFileOutcome::Failed {
                        reason: OcrFailure::Render
                    },
                    ..
                })
            ),
            "{step:?}"
        );
    }

    // SPEC-0009-R18
    #[test]
    fn failed_pages_are_logged_with_their_reason_and_no_name() {
        let pages = |failing: bool| {
            ThreePages(Arc::new(move |page, _| match page {
                1 if failing => Err(RasterError::Timeout),
                2 if failing => Err(RasterError::TooLarge),
                _ => Ok(()),
            }))
        };
        let warnings = |failing: bool| {
            let lane = lane_over(pages(failing), OcrPassHooks::default());
            let store = KeptStore::default();
            let path = Path::new("private-folder/salary-of-ana.pdf");
            let events = capture(|| {
                // The second step finds every page stored and reads nothing.
                for _ in 0..2 {
                    lane.step(7, path, &store, &CancelToken::new());
                }
            });
            let said = format!("{events:?}");
            assert!(
                !said.contains("salary") && !said.contains("private-folder"),
                "{said}"
            );
            events
                .into_iter()
                .filter(|event| event.level == tracing::Level::WARN)
                .collect::<Vec<_>>()
        };

        assert!(warnings(false).is_empty());
        let failed = warnings(true);
        assert_eq!(failed.len(), 1, "{failed:?}");
        let line = &failed[0];
        assert_eq!(line.get("message"), Some("pages of a file failed in OCR"));
        assert_eq!(line.get("timeout"), Some("1"));
        assert_eq!(line.get("memory_limit"), Some("1"));
        assert_eq!(line.get("render"), Some("0"));
        assert_eq!(line.get("engine_runtime"), Some("0"));
        assert_eq!(line.get("file_id"), None);
    }
}
