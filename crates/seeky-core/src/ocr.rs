//! OCR identity types shared by the engine and its implementations
//! (SPEC-0009 §4.2). Outcomes, configuration, and the job summary arrive with
//! the later WP-3.8 slices that use them.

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
