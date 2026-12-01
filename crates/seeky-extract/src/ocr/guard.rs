//! Deadline, memory cap, and panic isolation for OCR raster and decode
//! (SPEC-0009-R18, SPEC-0008-R10).
//!
//! A spent limit aborts the file. The caller keeps the previous version
//! because this function returns `Err` and does not yield a partial document.
//! The outcome is permanent: the function does not retry.

use crate::ocr::image::{ImageDecodeCaps, ImageDecodeError, ImageDocument, decode_image_file};
use crate::ocr::raster::{
    OcrRasterConfig, PageImage, PageRasterizer, RasterAttempt, RasterDrive, RasterStep,
    drive_candidates,
};
use seeky_core::{CancelToken, ExtractLimits};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::mpsc;

/// Monotonic milliseconds. Tests inject a clock so the deadline needs no sleep.
pub trait OcrClock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// Bytes attributed to the OCR step. Tests inject a gauge.
pub trait OcrMemoryGauge: Send + Sync {
    fn used_bytes(&self) -> u64;
}

/// Why a file's OCR pass stopped under SPEC-0008-R10.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrStop {
    Timeout,
    MemoryLimit,
    PanicContained,
    Cancelled,
}

impl OcrStop {
    /// Deadline, memory, and a contained panic are not retried (SPEC-0008 Q14).
    #[must_use]
    pub const fn is_permanent(self) -> bool {
        !matches!(self, Self::Cancelled)
    }

    /// The file outcome of an aborted pass. Never `PartialOcred`.
    #[must_use]
    pub const fn file_outcome(self) -> OcrFileOutcome {
        let reason = match self {
            Self::Timeout => OcrFailure::Timeout,
            Self::MemoryLimit => OcrFailure::MemoryLimit,
            Self::PanicContained => OcrFailure::Render,
            Self::Cancelled => OcrFailure::Cancelled,
        };
        OcrFileOutcome::Failed { reason }
    }
}

/// Typed per-page OCR outcome (SPEC-0009 §4.2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OcrPageOutcome {
    TextLayer,
    Transcribed { chars: u32 },
    NoText,
    UnsupportedLanguage { language: String },
    ImageOnly,
    Failed { reason: OcrFailure },
}

/// Typed per-file OCR outcome (SPEC-0009 §4.2, R13).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrFileOutcome {
    TextOnly,
    Ocred {
        pages: u32,
    },
    PartialOcred {
        pages: u32,
        pages_skipped: u32,
    },
    /// No text will appear under the current pack state, permanently
    /// (SPEC-0008-R24).
    ImageOnly,
    /// The blocking state is expected to clear by itself, so the file is
    /// neither a permanent skip nor an error (SPEC-0009-R14).
    Unavailable {
        reason: OcrUnavailableReason,
    },
    Failed {
        reason: OcrFailure,
    },
}

/// Why a candidate page produced no text without anything failing
/// (SPEC-0009 §4.2, R14).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrUnavailableReason {
    /// No OCR pack is installed.
    PackAbsent,
    /// OCR is installed but the user disabled it.
    Disabled,
    /// The OS component has no language pack for the document's language.
    LanguagePackMissing,
    /// The OS OCR API is absent on this build.
    OsApiAbsent,
    /// This platform has no OCR implementation at all.
    UnsupportedPlatform,
}

impl OcrFileOutcome {
    /// Whether this outcome is the SPEC-0008-R24 permanent skip.
    ///
    /// Only `ImageOnly` is permanent: the file is never retried, while
    /// `Unavailable` waits for the state to change (a finished download, an
    /// installed OS language pack, a build with the API) and is re-enqueued by
    /// the capability transition instead of being skipped again.
    #[must_use]
    pub const fn is_permanent_skip(self) -> bool {
        matches!(self, Self::ImageOnly)
    }

    /// Whether the file's own extraction/index job must stay successful.
    ///
    /// `Unavailable` defers the OCR step only: the text layer is indexed as
    /// usual and the job is not turned into an error or a skip (SPEC-0009-R14).
    #[must_use]
    pub const fn defers_only(self) -> bool {
        matches!(self, Self::Unavailable { .. } | Self::ImageOnly)
    }

    /// Whether the file produced at least one transcribed page.
    #[must_use]
    pub const fn transcribed_pages(self) -> u32 {
        match self {
            Self::Ocred { pages } | Self::PartialOcred { pages, .. } => pages,
            Self::TextOnly | Self::ImageOnly | Self::Unavailable { .. } | Self::Failed { .. } => 0,
        }
    }
}

/// What the active engine's declared language set says about one document
/// (SPEC-0009-R15).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LanguageDecision<'a> {
    /// Attempt the candidate pages: the language is unknown or declared.
    Attempt,
    /// Skip them as a typed, counted, non-failure outcome.
    Unsupported { language: &'a str },
}

/// Decide whether a document's identified language may be transcribed
/// (SPEC-0009-R15).
///
/// An empty declared set means "not declared" — the `supported_languages()`
/// trait default — so the page is attempted and O4 judges quality. An unknown
/// document language is attempted too, and the document keeps `Unknown`: this
/// decision reads the language that extraction already recorded and runs no
/// identifier of its own. Matching is case-insensitive on the primary subtag,
/// so a declared `pt` accepts `pt-BR`.
#[must_use]
pub fn decide_language<'a>(declared: &[String], language: Option<&'a str>) -> LanguageDecision<'a> {
    let Some(language) = language.filter(|tag| !tag.is_empty() && *tag != "und") else {
        return LanguageDecision::Attempt;
    };
    if declared.is_empty() {
        return LanguageDecision::Attempt;
    }
    let primary = language.split(['-', '_']).next().unwrap_or(language);
    let supported = declared.iter().any(|entry| {
        let entry_primary = entry.split(['-', '_']).next().unwrap_or(entry);
        entry.eq_ignore_ascii_case(language) || entry_primary.eq_ignore_ascii_case(primary)
    });
    if supported {
        LanguageDecision::Attempt
    } else {
        LanguageDecision::Unsupported { language }
    }
}

/// Typed OCR failure (SPEC-0009 §4.2). `Cancelled` is the only non-permanent one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OcrFailure {
    Render,
    Decode,
    EngineLoad,
    EngineRuntime,
    Timeout,
    MemoryLimit,
    Cancelled,
}

/// The extraction limits a raster or decode step runs under.
pub struct OcrGuard<'a> {
    pub limits: &'a ExtractLimits,
    pub clock: &'a dyn OcrClock,
    pub gauge: &'a dyn OcrMemoryGauge,
    pub cancel: &'a CancelToken,
}

/// Decode under the extraction deadline and memory cap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundedDecodeError {
    Stop(OcrStop),
    Image(ImageDecodeError),
}

/// Fold candidate page outcomes into the file outcome (SPEC-0009-R18).
///
/// A `Failed` page beside a `Transcribed` page is `PartialOcred`. A file whose
/// candidate pages all fail is `Failed`. `NoText` is not a failure and does
/// not make a file partial on its own.
#[must_use]
pub fn fold_page_outcomes(pages: &[OcrPageOutcome]) -> OcrFileOutcome {
    if pages.is_empty()
        || pages
            .iter()
            .all(|page| matches!(page, OcrPageOutcome::TextLayer))
    {
        return OcrFileOutcome::TextOnly;
    }
    let mut transcribed = 0_u32;
    let mut failed = 0_u32;
    let mut other = 0_u32;
    let mut first_failure = None;
    for page in pages {
        match page {
            OcrPageOutcome::Transcribed { .. } => transcribed = transcribed.saturating_add(1),
            OcrPageOutcome::Failed { reason } => {
                if first_failure.is_none() {
                    first_failure = Some(*reason);
                }
                failed = failed.saturating_add(1);
            }
            OcrPageOutcome::TextLayer => {}
            OcrPageOutcome::NoText
            | OcrPageOutcome::UnsupportedLanguage { .. }
            | OcrPageOutcome::ImageOnly => other = other.saturating_add(1),
        }
    }
    let candidates = transcribed.saturating_add(failed).saturating_add(other);
    if candidates > 0 && failed == candidates {
        let reason = match first_failure {
            Some(reason) => reason,
            None => OcrFailure::Render,
        };
        return OcrFileOutcome::Failed { reason };
    }
    if failed > 0 {
        return OcrFileOutcome::PartialOcred {
            pages: transcribed,
            pages_skipped: failed,
        };
    }
    OcrFileOutcome::Ocred { pages: transcribed }
}

/// Rasterize candidates under the extraction deadline, memory cap, and panic
/// isolation. `Err` means the previous file version stays.
pub fn run_bounded_raster(
    pages: &[u32],
    candidates: &[u32],
    rasterizer: &Arc<dyn PageRasterizer>,
    config: &OcrRasterConfig,
    guard: &OcrGuard<'_>,
    on_page: impl FnMut(&PageImage),
) -> Result<Vec<RasterAttempt>, OcrStop> {
    let drive: RasterDrive<OcrStop> = drive_candidates(
        pages,
        candidates,
        config,
        |page, request| {
            let rasterizer = Arc::clone(rasterizer);
            let owned = OwnedRequest::from_request(request);
            match guard_step(
                guard,
                |image: &PageImage| image.byte_len(),
                move || {
                    let request = owned.request();
                    rasterizer.render(page, &request)
                },
            ) {
                Err(stop) => RasterStep::Stop(stop),
                Ok(Err(error)) => RasterStep::Failed(error),
                Ok(Ok(image)) => RasterStep::Ready(image),
            }
        },
        on_page,
    );
    match drive.stopped {
        Some(stop) => Err(stop),
        None => Ok(drive.attempts),
    }
}

/// Decode one image file under the same guard. `Err(Stop(_))` keeps the
/// previous version; a typed image error is not a limit failure.
pub fn decode_image_bounded(
    bytes: Vec<u8>,
    caps: ImageDecodeCaps,
    guard: &OcrGuard<'_>,
) -> Result<ImageDocument, BoundedDecodeError> {
    match guard_step(
        guard,
        |document: &ImageDocument| u64::try_from(document.rgb.len()).unwrap_or(u64::MAX),
        move || decode_image_file(&bytes, &caps),
    ) {
        Err(stop) => Err(BoundedDecodeError::Stop(stop)),
        Ok(Err(error)) => Err(BoundedDecodeError::Image(error)),
        Ok(Ok(document)) => Ok(document),
    }
}

struct OwnedRequest {
    dpi: u16,
    max_pixels: u32,
    preprocessing_version: u32,
    recipe: Option<seeky_core::ImagePreprocessingSpec>,
}

impl OwnedRequest {
    fn from_request(request: &crate::ocr::raster::RasterRequest<'_>) -> Self {
        Self {
            dpi: request.dpi,
            max_pixels: request.max_pixels,
            preprocessing_version: request.preprocessing_version,
            recipe: request.recipe.cloned(),
        }
    }

    fn request(&self) -> crate::ocr::raster::RasterRequest<'_> {
        crate::ocr::raster::RasterRequest {
            dpi: self.dpi,
            max_pixels: self.max_pixels,
            preprocessing_version: self.preprocessing_version,
            recipe: self.recipe.as_ref(),
        }
    }
}

fn guard_step<T, E>(
    guard: &OcrGuard<'_>,
    retained: impl FnOnce(&T) -> u64,
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<Result<T, E>, OcrStop>
where
    T: Send + 'static,
    E: Send + 'static,
{
    if guard.cancel.is_cancelled() {
        return Err(OcrStop::Cancelled);
    }
    let budget_ms = i64::try_from(guard.limits.deadline.as_millis()).unwrap_or(i64::MAX);
    if budget_ms <= 0 {
        return Err(OcrStop::Timeout);
    }
    let started = guard.clock.now_ms();
    let baseline = guard.gauge.used_bytes();
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("seeky-ocr".to_string())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(work));
            let message = match outcome {
                Ok(value) => WorkerMessage::Value(value),
                Err(_) => WorkerMessage::Panicked,
            };
            let _ = sender.send(message);
        });
    if spawned.is_err() {
        return Err(OcrStop::PanicContained);
    }
    let message = match receiver.recv_timeout(guard.limits.deadline) {
        Ok(message) => message,
        Err(mpsc::RecvTimeoutError::Timeout) => return Err(OcrStop::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => return Err(OcrStop::PanicContained),
    };
    let value = match message {
        WorkerMessage::Panicked => return Err(OcrStop::PanicContained),
        WorkerMessage::Value(Err(error)) => return Ok(Err(error)),
        WorkerMessage::Value(Ok(value)) => value,
    };
    let elapsed = guard.clock.now_ms().saturating_sub(started);
    if elapsed >= budget_ms {
        return Err(OcrStop::Timeout);
    }
    let grown = guard.gauge.used_bytes().saturating_sub(baseline);
    if grown > guard.limits.max_memory_bytes || retained(&value) > guard.limits.max_memory_bytes {
        return Err(OcrStop::MemoryLimit);
    }
    Ok(Ok(value))
}

enum WorkerMessage<T, E> {
    Value(Result<T, E>),
    Panicked,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::raster::{
        Flight, PageRasterizer, RasterError, RasterRequest, RecordingRasterizer,
    };
    use seeky_core::DocumentFormat;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    struct JumpClock {
        jumped: AtomicBool,
    }

    impl OcrClock for JumpClock {
        fn now_ms(&self) -> i64 {
            if self.jumped.swap(true, Ordering::SeqCst) {
                100_000
            } else {
                0
            }
        }
    }

    struct SteadyClock;

    impl OcrClock for SteadyClock {
        fn now_ms(&self) -> i64 {
            0
        }
    }

    struct JumpGauge {
        jumped: AtomicBool,
        breach: u64,
    }

    impl OcrMemoryGauge for JumpGauge {
        fn used_bytes(&self) -> u64 {
            if self.jumped.swap(true, Ordering::SeqCst) {
                self.breach
            } else {
                0
            }
        }
    }

    struct ZeroGauge;

    impl OcrMemoryGauge for ZeroGauge {
        fn used_bytes(&self) -> u64 {
            0
        }
    }

    fn limits(deadline_ms: u64, memory: u64) -> ExtractLimits {
        ExtractLimits {
            deadline: Duration::from_millis(deadline_ms),
            max_memory_bytes: memory,
            ..ExtractLimits::for_format(DocumentFormat::Pdf)
        }
    }

    fn guard<'a>(
        limits: &'a ExtractLimits,
        clock: &'a dyn OcrClock,
        gauge: &'a dyn OcrMemoryGauge,
    ) -> OcrGuard<'a> {
        OcrGuard {
            limits,
            clock,
            gauge,
            cancel: &CANCEL,
        }
    }

    static CANCEL: std::sync::LazyLock<CancelToken> = std::sync::LazyLock::new(CancelToken::new);

    fn png_1x1() -> Vec<u8> {
        let image = image::RgbImage::from_raw(1, 1, vec![1, 2, 3]).expect("rgb");
        let mut cursor = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut cursor, image::ImageFormat::Png)
            .expect("png");
        cursor.into_inner()
    }

    // SPEC-0009-R18: a spent deadline is a permanent file failure and does not
    // replace the previous version. Raster and decode share the guard.
    #[test]
    fn ocr_deadline_is_permanent_and_keeps_the_previous_version() {
        let flight = Flight::new();
        let rasterizer = Arc::new(RecordingRasterizer {
            flight: Some(Arc::clone(&flight)),
            ..RecordingRasterizer::default()
        });
        let cloned = Arc::clone(&rasterizer);
        let renderer: Arc<dyn PageRasterizer> = cloned;
        let config = OcrRasterConfig::provisional();
        let previous = "first version".to_string();
        let mut committed = previous.clone();
        let clock = JumpClock {
            jumped: AtomicBool::new(false),
        };
        let bounded = limits(20_000, u64::MAX);
        let outcome = run_bounded_raster(
            &[1, 2],
            &[1, 2],
            &renderer,
            &config,
            &guard(&bounded, &clock, &ZeroGauge),
            |_| {},
        );
        assert_eq!(outcome, Err(OcrStop::Timeout));
        if outcome.is_ok() {
            committed = "replaced".to_string();
        }
        assert_eq!(committed, previous);
        assert!(OcrStop::Timeout.is_permanent());
        assert_eq!(
            OcrStop::Timeout.file_outcome(),
            OcrFileOutcome::Failed {
                reason: OcrFailure::Timeout
            }
        );
        assert_eq!(rasterizer.pages.lock().expect("pages").len(), 1);
        assert_eq!(flight.current(), 0);

        let decode_limits = limits(20_000, u64::MAX);
        let decode_clock = JumpClock {
            jumped: AtomicBool::new(false),
        };
        let decode = decode_image_bounded(
            png_1x1(),
            ImageDecodeCaps::provisional(),
            &guard(&decode_limits, &decode_clock, &ZeroGauge),
        );
        assert_eq!(decode, Err(BoundedDecodeError::Stop(OcrStop::Timeout)));

        let steady = Arc::new(RecordingRasterizer::default());
        let steady_cloned = Arc::clone(&steady);
        let steady_renderer: Arc<dyn PageRasterizer> = steady_cloned;
        let steady_limits = limits(20_000, u64::MAX);
        let rendered = run_bounded_raster(
            &[1, 2],
            &[1, 2],
            &steady_renderer,
            &config,
            &guard(&steady_limits, &SteadyClock, &ZeroGauge),
            |_| {},
        )
        .expect("within the deadline");
        assert_eq!(rendered.len(), 2);
        assert_eq!(steady.pages.lock().expect("pages").len(), 2);
    }

    // SPEC-0009-R18: the memory gauge stops the page, drops the image, and
    // does not render the next candidate.
    #[test]
    fn ocr_memory_cap_stops_the_page() {
        let flight = Flight::new();
        let rasterizer = Arc::new(RecordingRasterizer {
            flight: Some(Arc::clone(&flight)),
            ..RecordingRasterizer::default()
        });
        let cloned = Arc::clone(&rasterizer);
        let renderer: Arc<dyn PageRasterizer> = cloned;
        let previous = "first version".to_string();
        let mut committed = previous.clone();
        let bounded = limits(20_000, 1024);
        let gauge = JumpGauge {
            jumped: AtomicBool::new(false),
            breach: 8 * 1024 * 1024,
        };
        let outcome = run_bounded_raster(
            &[1, 2, 3],
            &[1, 2, 3],
            &renderer,
            &OcrRasterConfig::provisional(),
            &guard(&bounded, &SteadyClock, &gauge),
            |_| {},
        );
        assert_eq!(outcome, Err(OcrStop::MemoryLimit));
        if outcome.is_ok() {
            committed = "replaced".to_string();
        }
        assert_eq!(committed, previous);
        assert!(OcrStop::MemoryLimit.is_permanent());
        assert_ne!(
            OcrStop::MemoryLimit.file_outcome(),
            OcrFileOutcome::PartialOcred {
                pages: 0,
                pages_skipped: 0
            }
        );
        assert!(matches!(
            OcrStop::MemoryLimit.file_outcome(),
            OcrFileOutcome::Failed {
                reason: OcrFailure::MemoryLimit
            }
        ));
        assert_eq!(rasterizer.pages.lock().expect("pages").as_slice(), &[1]);
        assert_eq!(flight.current(), 0);

        let decode_limits = limits(20_000, 1024);
        let decode_gauge = JumpGauge {
            jumped: AtomicBool::new(false),
            breach: 8 * 1024 * 1024,
        };
        let decode = decode_image_bounded(
            png_1x1(),
            ImageDecodeCaps::provisional(),
            &guard(&decode_limits, &SteadyClock, &decode_gauge),
        );
        assert_eq!(decode, Err(BoundedDecodeError::Stop(OcrStop::MemoryLimit)));
    }

    // SPEC-0009-R18: a contained raster panic is permanent and keeps the
    // previous version. The pass does not retry.
    #[test]
    fn ocr_panic_is_contained_and_keeps_the_previous_version() {
        let calls = Arc::new(AtomicUsize::new(0));
        struct CountingPanic {
            calls: Arc<AtomicUsize>,
        }
        impl PageRasterizer for CountingPanic {
            fn render(
                &self,
                _page: u32,
                _request: &RasterRequest<'_>,
            ) -> Result<PageImage, RasterError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                panic!("hostile raster");
            }
        }
        let rasterizer: Arc<dyn PageRasterizer> = Arc::new(CountingPanic {
            calls: Arc::clone(&calls),
        });
        let previous = "first version".to_string();
        let bounded = limits(20_000, u64::MAX);
        let outcome = run_bounded_raster(
            &[1, 2],
            &[1, 2],
            &rasterizer,
            &OcrRasterConfig::provisional(),
            &guard(&bounded, &SteadyClock, &ZeroGauge),
            |_| {},
        );
        assert_eq!(outcome, Err(OcrStop::PanicContained));
        assert!(OcrStop::PanicContained.is_permanent());
        assert!(matches!(
            OcrStop::PanicContained.file_outcome(),
            OcrFileOutcome::Failed { .. }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _kept = previous;
    }

    // SPEC-0009-R18: page failures fold, and NoText never makes a file partial
    // on its own.
    #[test]
    fn partial_page_failures_yield_partial_ocred_and_all_page_failures_fail_the_file() {
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Transcribed { chars: 12 },
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Render
                },
            ]),
            OcrFileOutcome::PartialOcred {
                pages: 1,
                pages_skipped: 1
            }
        );
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Decode
                },
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Decode
                },
            ]),
            OcrFileOutcome::Failed {
                reason: OcrFailure::Decode
            }
        );
        assert_eq!(
            fold_page_outcomes(&[OcrPageOutcome::NoText]),
            OcrFileOutcome::Ocred { pages: 0 }
        );
        assert_eq!(
            fold_page_outcomes(&[OcrPageOutcome::NoText, OcrPageOutcome::NoText]),
            OcrFileOutcome::Ocred { pages: 0 }
        );
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Transcribed { chars: 4 },
                OcrPageOutcome::NoText,
            ]),
            OcrFileOutcome::Ocred { pages: 1 }
        );
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Render
                },
                OcrPageOutcome::NoText,
            ]),
            OcrFileOutcome::PartialOcred {
                pages: 0,
                pages_skipped: 1
            }
        );
    }

    // SPEC-0009-R13: both outcome enums are typed, exhaustive, and carry no
    // free-text or catch-all variant. Every arm is matched explicitly here, so
    // adding a variant breaks this match instead of silently falling through,
    // and no variant carries a `String` other than a declared language tag.
    #[test]
    fn page_and_file_outcomes_are_typed_and_exhaustive() {
        fn page_label(outcome: &OcrPageOutcome) -> &'static str {
            match outcome {
                OcrPageOutcome::TextLayer => "text_layer",
                OcrPageOutcome::Transcribed { .. } => "transcribed",
                OcrPageOutcome::NoText => "no_text",
                OcrPageOutcome::UnsupportedLanguage { .. } => "unsupported_language",
                OcrPageOutcome::ImageOnly => "image_only",
                OcrPageOutcome::Failed { .. } => "failed",
            }
        }
        fn file_label(outcome: OcrFileOutcome) -> &'static str {
            match outcome {
                OcrFileOutcome::TextOnly => "text_only",
                OcrFileOutcome::Ocred { .. } => "ocred",
                OcrFileOutcome::PartialOcred { .. } => "partial_ocred",
                OcrFileOutcome::ImageOnly => "image_only",
                OcrFileOutcome::Unavailable { .. } => "unavailable",
                OcrFileOutcome::Failed { .. } => "failed",
            }
        }
        let pages = [
            OcrPageOutcome::TextLayer,
            OcrPageOutcome::Transcribed { chars: 7 },
            OcrPageOutcome::NoText,
            OcrPageOutcome::UnsupportedLanguage {
                language: "de".into(),
            },
            OcrPageOutcome::ImageOnly,
            OcrPageOutcome::Failed {
                reason: OcrFailure::Decode,
            },
        ];
        assert_eq!(pages.len(), 6);
        for page in &pages {
            assert!(!page_label(page).is_empty());
        }
        let files = [
            OcrFileOutcome::TextOnly,
            OcrFileOutcome::Ocred { pages: 2 },
            OcrFileOutcome::PartialOcred {
                pages: 1,
                pages_skipped: 1,
            },
            OcrFileOutcome::ImageOnly,
            OcrFileOutcome::Unavailable {
                reason: OcrUnavailableReason::PackAbsent,
            },
            OcrFileOutcome::Failed {
                reason: OcrFailure::EngineLoad,
            },
        ];
        assert_eq!(files.len(), 6);
        for file in files {
            assert!(!file_label(file).is_empty());
        }
    }

    // SPEC-0009-R14: `ImageOnly` is the permanent skip and never retried;
    // `Unavailable` is a recoverable state that defers the OCR step without
    // making the file's job a skip or a failure.
    #[test]
    fn image_only_is_a_permanent_skip_and_unavailable_is_not() {
        assert!(OcrFileOutcome::ImageOnly.is_permanent_skip());
        assert!(
            !OcrFileOutcome::Unavailable {
                reason: OcrUnavailableReason::PackAbsent
            }
            .is_permanent_skip()
        );
        for reason in [
            OcrUnavailableReason::PackAbsent,
            OcrUnavailableReason::Disabled,
            OcrUnavailableReason::LanguagePackMissing,
            OcrUnavailableReason::OsApiAbsent,
            OcrUnavailableReason::UnsupportedPlatform,
        ] {
            let outcome = OcrFileOutcome::Unavailable { reason };
            assert!(outcome.defers_only());
            assert_eq!(outcome.transcribed_pages(), 0);
        }
        assert!(OcrFileOutcome::ImageOnly.defers_only());
        assert!(
            !OcrFileOutcome::Failed {
                reason: OcrFailure::EngineRuntime
            }
            .defers_only()
        );
        assert_eq!(OcrFileOutcome::Ocred { pages: 3 }.transcribed_pages(), 3);
    }

    // SPEC-0009-R15: an undeclared language set means "not declared", so the
    // page is attempted and O4 judges the quality instead of every language
    // being marked unsupported.
    #[test]
    fn undeclared_languages_means_attempt_not_unsupported() {
        assert_eq!(
            decide_language(&[], Some("pt-BR")),
            LanguageDecision::Attempt
        );
        assert_eq!(decide_language(&[], Some("ja")), LanguageDecision::Attempt);
        // A declared set accepts the tag or its primary subtag, any casing.
        let declared = vec!["pt".to_string(), "en".to_string()];
        assert_eq!(
            decide_language(&declared, Some("pt-BR")),
            LanguageDecision::Attempt
        );
        assert_eq!(
            decide_language(&declared, Some("EN")),
            LanguageDecision::Attempt
        );
        assert_eq!(
            decide_language(&declared, Some("ja-JP")),
            LanguageDecision::Unsupported { language: "ja-JP" }
        );
    }

    // SPEC-0009-R15: an unknown document language is attempted and stays
    // unknown — this decision reads the recorded language and identifies
    // nothing itself, so no second identifier runs.
    #[test]
    fn unknown_language_is_attempted_and_left_unknown_without_a_second_identifier() {
        let declared = vec!["pt".to_string(), "en".to_string()];
        assert_eq!(decide_language(&declared, None), LanguageDecision::Attempt);
        assert_eq!(
            decide_language(&declared, Some("")),
            LanguageDecision::Attempt
        );
        assert_eq!(
            decide_language(&declared, Some("und")),
            LanguageDecision::Attempt
        );
    }
}
