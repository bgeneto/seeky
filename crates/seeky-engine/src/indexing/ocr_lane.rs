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
    OcrMemorySignal, OcrOutcome, OcrPass, OcrPassHooks, OcrPassRequest, OcrProvenanceStore,
    OcrRunConfig, OcrWrite, RasterPages,
};
use seeky_core::{
    CancelToken, GovernorMode, OcrEngine, OcrFailure, OcrFileOutcome, OcrJobSummary,
    OcrUnavailableReason,
};
use seeky_extract::{PageRasterizer, PdfiumRasterizer};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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

    /// The document's page renderer and its page count, or `None` when this
    /// build cannot rasterize the document at all.
    fn rasterizer(&self, path: &Path) -> Option<(Arc<dyn PageRasterizer>, u32)>;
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

    fn rasterizer(&self, path: &Path) -> Option<(Arc<dyn PageRasterizer>, u32)> {
        if !self.supports_path(path) {
            return None;
        }
        let library = self.library.clone()?;
        let rasterizer = PdfiumRasterizer::new(library, path.to_path_buf());
        let count = rasterizer.page_count().ok()?;
        Some((Arc::new(rasterizer) as Arc<dyn PageRasterizer>, count))
    }
}

/// The OCR step's memory-pressure signal: the governor's own ceiling
/// (SPEC-0009-R26).
///
/// Above the ceiling the pass releases its sessions, exactly as the memory
/// gauge pauses the semantic lane the step runs on. An unknown gauge reads `0`
/// and never presses, so a platform without a safe resident-bytes source keeps
/// today's behaviour instead of fabricating pressure.
pub struct CeilingPressure<G: super::MemoryGauge> {
    used: Arc<G>,
    ceiling: u64,
}

impl<G: super::MemoryGauge> CeilingPressure<G> {
    /// A signal over one gauge and the governor's ceiling.
    #[must_use]
    pub fn new(used: Arc<G>, ceiling: u64) -> Self {
        Self { used, ceiling }
    }
}

impl<G: super::MemoryGauge> OcrMemorySignal for CeilingPressure<G> {
    fn under_pressure(&self) -> bool {
        self.ceiling > 0 && self.used.used_bytes() > self.ceiling
    }
}

/// What the step did for one file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrStep {
    /// No OCR step ran: this build cannot rasterize the document. Nothing rides
    /// `JobFinished`, because nothing was attempted.
    NotRun,
    /// The pass stopped before a page because the governor paused or the work
    /// was cancelled: the job stays pending (R22, R25).
    Deferred,
    /// `commit_ocr` failed with a store error; caller must defer with backoff
    /// instead of settling the job as `Skipped { Empty }`.
    StoreFailed,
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
    installed: Arc<Mutex<Option<Arc<dyn OcrEngine>>>>,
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
        let ready = Arc::new(AtomicBool::new(false));
        let mut config = config;
        let preprocessing_version = config.preprocessing_version;
        let enabled = Arc::new(AtomicBool::new(config.enabled));
        let slot = {
            let installed = Arc::clone(&installed);
            Arc::new(OcrEngineSlot::new(Arc::new(move || {
                installed.lock().ok().and_then(|engine| engine.clone())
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

    /// Release the loaded OCR session when it has been idle for
    /// `ocr.session_idle_seconds` (SPEC-0009-R26).
    pub fn release_if_idle(&self) -> bool {
        self.pass.release_if_idle()
    }

    /// Release the loaded OCR session now, at a memory-pressure pause boundary
    /// (ADR-0064 / SPEC-0007-R50). Idempotent.
    pub fn release_now(&self) -> bool {
        self.pass.release_now()
    }

    /// Install the engine a capability transition made available (R14).
    ///
    /// The transition is what re-arms the files whose OCR was deferred; the
    /// caller re-enqueues them, this method only makes the engine current.
    pub fn install(&self, engine: Arc<dyn OcrEngine>) {
        if let Ok(mut installed) = self.installed.lock() {
            *installed = Some(engine);
        }
        // A cached load failure belongs to the previous engine (R27).
        self.pass.reset_engine_failure();
        self.ready.store(true, Ordering::SeqCst);
    }

    /// The installed engine's identity, for the re-OCR rule (R19, R20).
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
    /// provenance (R25). `content_changed` says the job came from a change that
    /// may have altered the file's pixels, so the pass revalidates the stored
    /// provenance instead of trusting it (R33).
    pub fn step(
        &self,
        file_id: i64,
        path: &Path,
        store: &dyn OcrProvenanceStore,
        cancel: &CancelToken,
        content_changed: bool,
    ) -> OcrStep {
        if !self.rasterizers.supports_path(path) {
            return OcrStep::NotRun;
        }
        let (rasterizer, count) = match self.rasterizers.rasterizer(path) {
            None => {
                return self.record_terminal_outcome(
                    file_id,
                    store,
                    OcrFileOutcome::Failed {
                        reason: OcrFailure::Render,
                    },
                );
            }
            Some((_, 0)) => {
                return self.record_terminal_outcome(
                    file_id,
                    store,
                    OcrFileOutcome::Ocred { pages: 0 },
                );
            }
            Some(pair) => pair,
        };
        let pages: Vec<u32> = (1..=count).collect();
        // Every page is a candidate because the file has no text layer at all;
        // a page with committed OCR text is reused by the pass's own rule (R20).
        let chars_per_page = vec![0_u32; pages.len()];
        let source = RasterPages {
            rasterizer,
            config: self.pass.config().raster(),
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
        // A pass that only resumes trusts the stored provenance and rasterizes
        // no committed page; a change revalidates it against the rasters (R33).
        let outcome = if content_changed {
            self.pass.run_revalidating(request)
        } else {
            self.pass.run(request)
        };
        match outcome {
            OcrOutcome::Deferred { .. } => OcrStep::Deferred,
            OcrOutcome::Finished(finished) if finished.store_failed => OcrStep::StoreFailed,
            OcrOutcome::Finished(finished) => OcrStep::Ran(finished.summary),
        }
    }

    /// Persist a terminal `ocr_files` row when a supported document has zero
    /// pages or cannot be opened by the rasterizer, so `reocr_candidates`
    /// converges instead of re-enqueuing the file on every startup.
    fn record_terminal_outcome(
        &self,
        file_id: i64,
        store: &dyn OcrProvenanceStore,
        outcome: OcrFileOutcome,
    ) -> OcrStep {
        if file_id < 0 || !self.enabled.load(Ordering::SeqCst) || !self.ready.load(Ordering::SeqCst)
        {
            return OcrStep::NotRun;
        }
        let Some(active) = self.active_identity() else {
            return OcrStep::NotRun;
        };
        let write = OcrWrite {
            file_id,
            file: OcrFileProvenance {
                engine_id: active.engine_id,
                engine_revision: active.engine_revision,
                preprocessing_version: active.preprocessing_version,
                outcome: Some(outcome),
                pages_total: 0,
                pages_ocred: 0,
            },
            pages: Vec::new(),
            passages: Vec::new(),
            replaced_pages: Vec::new(),
        };
        if store.commit_ocr(write).is_err() {
            return OcrStep::StoreFailed;
        }
        OcrStep::Ran(OcrJobSummary {
            pages_total: 0,
            pages_ocrd: 0,
            pages_skipped: 0,
            pages_deferred: 0,
            outcome,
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
    use crate::indexing::ocr::{OcrWrite, OcrWriteError, RawOcrFileRow, RawOcrPageRow};
    use crate::indexing::{NoMemoryPressure, SystemClock};
    use seeky_core::{ImageInput, InferError, OcrCapabilityIdentity, OcrLine, OcrPageText};
    use seeky_extract::{PageImage, RasterError, RasterRequest};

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
        fn rasterizer(&self, _path: &Path) -> Option<(Arc<dyn PageRasterizer>, u32)> {
            Some((Arc::new(OnePageRasterizer), 1))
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
            })
        }
    }
    struct FailingOcrStore;
    impl OcrProvenanceStore for FailingOcrStore {
        fn read_file_row(&self, _file_id: i64) -> Option<RawOcrFileRow> {
            None
        }
        fn read_page_rows(&self, _file_id: i64) -> Vec<RawOcrPageRow> {
            Vec::new()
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
            false,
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
                })
            }
        }
        struct CapturingOcrStore {
            passages: Mutex<Vec<String>>,
        }
        impl OcrProvenanceStore for CapturingOcrStore {
            fn read_file_row(&self, _file_id: i64) -> Option<RawOcrFileRow> {
                None
            }
            fn read_page_rows(&self, _file_id: i64) -> Vec<RawOcrPageRow> {
                Vec::new()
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
        let step = lane.step(1, Path::new("scan.pdf"), &store, &CancelToken::new(), false);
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
                })
            }
        }
        struct OkStore;
        impl OcrProvenanceStore for OkStore {
            fn read_file_row(&self, _file_id: i64) -> Option<RawOcrFileRow> {
                None
            }
            fn read_page_rows(&self, _file_id: i64) -> Vec<RawOcrPageRow> {
                Vec::new()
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
        let disabled_step = lane.step(1, Path::new("a.pdf"), &OkStore, &CancelToken::new(), false);
        assert_eq!(calls_v1.load(Ordering::SeqCst), 0, "disabled initially");
        assert!(matches!(disabled_step, OcrStep::Ran(s) if s.pages_ocrd == 0));

        lane.set_enabled(true);
        let enabled_step = lane.step(1, Path::new("a.pdf"), &OkStore, &CancelToken::new(), false);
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
        let _ = lane.step(2, Path::new("b.pdf"), &OkStore, &CancelToken::new(), false);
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
        let _ = lane.step(3, Path::new("c.pdf"), &OkStore, &CancelToken::new(), false);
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
            fn rasterizer(&self, _path: &Path) -> Option<(Arc<dyn PageRasterizer>, u32)> {
                None
            }
        }
        struct ZeroPageRasterizers;
        impl OcrRasterizers for ZeroPageRasterizers {
            fn rasterizer(&self, _path: &Path) -> Option<(Arc<dyn PageRasterizer>, u32)> {
                Some((Arc::new(OnePageRasterizer), 0))
            }
        }
        struct RecordingStore {
            writes: Mutex<Vec<OcrWrite>>,
        }
        impl OcrProvenanceStore for RecordingStore {
            fn read_file_row(&self, _file_id: i64) -> Option<RawOcrFileRow> {
                None
            }
            fn read_page_rows(&self, _file_id: i64) -> Vec<RawOcrPageRow> {
                Vec::new()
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
        let step = failing_lane.step(
            42,
            Path::new("corrupt.pdf"),
            &store,
            &CancelToken::new(),
            false,
        );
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
        let step = zero_lane.step(
            43,
            Path::new("empty.pdf"),
            &zero_store,
            &CancelToken::new(),
            false,
        );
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
}
