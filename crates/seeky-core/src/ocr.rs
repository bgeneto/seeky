//! OCR identity, outcome, and event types shared by the engine and its
//! implementations (SPEC-0009 §4.2, §4.4).
//!
//! The typed page and file outcomes live here because `OcrJobSummary` rides
//! `IndexerEvent::JobFinished` (SPEC-0007 v0.5 A-3) and `seeky-core` cannot
//! depend on the extractor that produces them. `OcrConfig` is the engine's
//! run-time view of the same keys and stays in `seeky-engine` until a slice
//! needs it here.
//!
//! Every type here is serializable: `IndexerEvent` is (SPEC-0002 §4.1), and the
//! payloads carry counts and typed variants only.

use serde::{Deserialize, Serialize};

/// How the active OCR engine is identified (SPEC-0009-R7, R19).
///
/// The OS component is not an asset: it has no manifest, so its id and
/// revision come from the capability probe.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum OcrCapabilityIdentity {
    /// A redistributed model pack installed by SPEC-0013.
    Asset { asset_id: String, revision: String },
    /// A non-downloadable OS component (no `files[]`, no licence record).
    OsComponent { api: String, revision: String },
}

impl OcrCapabilityIdentity {
    /// SPEC-0008's provenance `engine_id`: the model id, or the OS API name.
    #[must_use]
    pub fn engine_id(&self) -> &str {
        match self {
            Self::Asset { asset_id, .. } => asset_id,
            Self::OsComponent { api, .. } => api,
        }
    }

    /// SPEC-0008's provenance `engine_revision`: the upstream revision, or the
    /// OS API revision the probe reported.
    #[must_use]
    pub fn engine_revision(&self) -> &str {
        match self {
            Self::Asset { revision, .. } | Self::OsComponent { revision, .. } => revision,
        }
    }
}

/// Typed per-page OCR outcome (SPEC-0009 §4.2, R13).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum OcrPageOutcome {
    /// The page carries its own text layer and was never a candidate (R11).
    TextLayer,
    /// The page was transcribed; `chars` is the stored text's length.
    Transcribed { chars: u32 },
    /// Nothing was recognised: a blank page, never a failure (R13).
    NoText,
    /// The document's language is known and the engine does not declare it
    /// (R15): skipped, counted, and not a failure.
    UnsupportedLanguage { language: String },
    /// No text will appear under the current pack state (R14).
    ImageOnly,
    /// The page could not be transcribed; the reason is typed (R13).
    Failed { reason: OcrFailure },
}

/// Typed per-file OCR outcome (SPEC-0009 §4.2, R13).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum OcrFileOutcome {
    /// No page was a candidate: the file's text layer is complete.
    TextOnly,
    /// Some or all candidate pages were transcribed.
    Ocred {
        /// Pages transcribed.
        pages: u32,
    },
    /// Some candidate pages were transcribed and some were skipped.
    PartialOcred {
        /// Pages transcribed.
        pages: u32,
        /// Pages skipped for a typed reason.
        pages_skipped: u32,
    },
    /// No text will appear under the current pack state, permanently
    /// (SPEC-0008-R24).
    ImageOnly,
    /// The blocking state is expected to clear by itself, so the file is
    /// neither a permanent skip nor an error (SPEC-0009-R14).
    Unavailable {
        /// Why the OCR step deferred.
        reason: OcrUnavailableReason,
    },
    /// The pass failed with a typed reason.
    Failed {
        /// Why it failed.
        reason: OcrFailure,
    },
}

/// Why a candidate page produced no text without anything failing
/// (SPEC-0009 §4.2, R14).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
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

/// Typed OCR failure (SPEC-0009 §4.2). `Cancelled` is the only non-permanent one.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum OcrFailure {
    /// Page rasterization failed.
    Render,
    /// An image could not be decoded.
    Decode,
    /// The engine could not be loaded.
    EngineLoad,
    /// The engine failed while running.
    EngineRuntime,
    /// The extraction deadline was spent.
    Timeout,
    /// The memory ceiling was reached.
    MemoryLimit,
    /// The work was cancelled; it is retried, not recorded as a failure.
    Cancelled,
}

/// The per-file OCR detail that rides `IndexerEvent::JobFinished`
/// (SPEC-0009-R28, SPEC-0007 v0.5 A-3).
///
/// Counts and one typed outcome only: no text, no file name, no path.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OcrJobSummary {
    /// Candidate pages for this file, not the document's page count.
    pub pages_total: u32,
    /// Pages transcribed by the engine in this pass.
    pub pages_ocrd: u32,
    /// Pages skipped: capped, unsupported language, failed, or not ready.
    pub pages_skipped: u32,
    /// Pages left for a later pass because the per-pass page budget was
    /// reached (ADR-0058); `0` means no resumable page work remains.
    #[serde(default)]
    pub pages_deferred: u32,
    /// The typed file outcome.
    pub outcome: OcrFileOutcome,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CancelToken, ImageInput, InferError, OcrEngine, OcrLine, OcrPageText, OcrTier};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Fake engine that counts detailed calls and returns two scored lines.
    struct CountingEngine {
        identity: OcrCapabilityIdentity,
        detailed_calls: AtomicUsize,
    }

    impl OcrEngine for CountingEngine {
        fn identity(&self) -> &OcrCapabilityIdentity {
            &self.identity
        }

        fn recognize_page_detailed(
            &self,
            _image: ImageInput<'_>,
            cancel: &CancelToken,
        ) -> Result<OcrPageText, InferError> {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            self.detailed_calls.fetch_add(1, Ordering::SeqCst);
            Ok(OcrPageText {
                text: "first line\nsecond line".into(),
                lines: vec![
                    OcrLine {
                        text: "first line".into(),
                        confidence: Some(0.9),
                    },
                    OcrLine {
                        text: "second line".into(),
                        confidence: Some(0.7),
                    },
                ],
                mean_confidence: Some(0.8),
                stage_timings: None,
            })
        }
    }

    fn engine(identity: OcrCapabilityIdentity) -> CountingEngine {
        CountingEngine {
            identity,
            detailed_calls: AtomicUsize::new(0),
        }
    }

    fn page() -> ImageInput<'static> {
        ImageInput::Rgb8 {
            width: 1,
            height: 1,
            bytes: &[0, 0, 0],
        }
    }

    // SPEC-0009-R8
    #[test]
    fn recognize_page_delegates_to_detailed() {
        let engine = engine(OcrCapabilityIdentity::Asset {
            asset_id: "ocr/fixture".into(),
            revision: "r1".into(),
        });
        let detailed = engine
            .recognize_page_detailed(page(), &CancelToken::new())
            .expect("detailed");
        let text = engine
            .recognize_page(page(), &CancelToken::new())
            .expect("text");
        assert_eq!(text, detailed.text);
        assert_eq!(engine.detailed_calls.load(Ordering::SeqCst), 2);
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert!(matches!(
            engine.recognize_page(page(), &cancelled),
            Err(InferError::Cancelled)
        ));
    }

    // SPEC-0009-R8: the only per-page inputs are pixels and a cancel token.
    // A prompt, temperature, or sampling argument would not type-check here.
    #[test]
    fn ocr_engine_detailed_api_is_prompt_free() {
        fn assert_shape(
            _detailed: fn(
                &dyn OcrEngine,
                ImageInput<'_>,
                &CancelToken,
            ) -> Result<OcrPageText, InferError>,
            _text: fn(&dyn OcrEngine, ImageInput<'_>, &CancelToken) -> Result<String, InferError>,
        ) {
        }
        assert_shape(
            |engine, image, cancel| engine.recognize_page_detailed(image, cancel),
            |engine, image, cancel| engine.recognize_page(image, cancel),
        );
        fn assert_send_sync<T: Send + Sync + ?Sized>() {}
        assert_send_sync::<dyn OcrEngine>();
    }

    // SPEC-0009-R7, R19
    #[test]
    fn identity_feeds_provenance_engine_id_and_revision() {
        let asset = OcrCapabilityIdentity::Asset {
            asset_id: "ocr/ppocrv6-tiny".into(),
            revision: "2ba1506".into(),
        };
        assert_eq!(asset.engine_id(), "ocr/ppocrv6-tiny");
        assert_eq!(asset.engine_revision(), "2ba1506");
        let os = OcrCapabilityIdentity::OsComponent {
            api: "Windows.Media.Ocr".into(),
            revision: "10.0.26200".into(),
        };
        assert_eq!(os.engine_id(), "Windows.Media.Ocr");
        assert_eq!(os.engine_revision(), "10.0.26200");
    }

    // SPEC-0009-R7: the provided defaults fabricate no model facts.
    #[test]
    fn engine_defaults_report_no_descriptor_cpu_tier_and_undeclared_languages() {
        let engine = engine(OcrCapabilityIdentity::OsComponent {
            api: "os-ocr".into(),
            revision: "1".into(),
        });
        assert!(engine.descriptor().is_none());
        assert_eq!(engine.tier(), OcrTier::CpuDefault);
        assert!(engine.supported_languages().is_empty());
        engine.unload();
    }
}
