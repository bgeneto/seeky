//! A stand-in OCR engine for the tests of the engine and of `seeky-bench`, which
//! may not depend on `seeky-core` and so cannot write one (plan S4.4).
//!
//! It lives under `indexing/` on purpose: the text-path inspection test forbids
//! the vision-facing names in the crate's top-level modules (SPEC-0005-R22), so
//! the engine itself never names them. A test double may, and this is where it
//! lives so a wiring test can install one without a model, a runtime, or a
//! rasterizer.

use seeky_core::{
    ActiveModelDescriptor, CancelToken, ImageInput, InferError, Modality, ModelRole,
    OcrCapabilityIdentity, OcrEngine, OcrPageText, Precision, ProviderKind,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// An engine that gives one text for every image. It has a descriptor, so the
/// routing shows a recognition in use.
#[must_use]
pub fn reading(asset_id: &str, revision: &str) -> Arc<dyn OcrEngine> {
    counted(asset_id, revision, Arc::default())
}

/// The same, which counts in `reads` the images that it reads.
#[must_use]
pub fn counted(asset_id: &str, revision: &str, reads: Arc<AtomicUsize>) -> Arc<dyn OcrEngine> {
    let descriptor = ActiveModelDescriptor {
        role: ModelRole::OcrRecognize,
        id: asset_id.to_string(),
        revision: revision.to_string(),
        component: "ocr".into(),
        modality: Modality::Text,
        variant_id: "fake".into(),
        precision: Precision::Fp32,
        provider: ProviderKind::Cpu,
        dimension: None,
        space_id: None,
        parity_group: None,
        tokenizer_revision: None,
        preprocessing: "fake".into(),
        sha256: "0".repeat(64),
    };
    Arc::new(StandInOcr {
        identity: OcrCapabilityIdentity::Asset {
            asset_id: asset_id.to_string(),
            revision: revision.to_string(),
        },
        descriptor: Some(descriptor),
        active: ProviderKind::Cpu,
        text: Some("Fatura de energia eletrica com vencimento em dezembro"),
        reads,
    })
}

/// An engine whose identity, descriptor, and live provider a test chooses.
pub(crate) struct StandInOcr {
    identity: OcrCapabilityIdentity,
    descriptor: Option<ActiveModelDescriptor>,
    active: ProviderKind,
    /// What it reads in every image; `None` when a test must not ask.
    text: Option<&'static str>,
    reads: Arc<AtomicUsize>,
}

impl StandInOcr {
    /// The installed engine a capability transition hands the lane (R14).
    #[cfg(test)]
    pub(crate) fn installed(asset_id: &str) -> Arc<dyn OcrEngine> {
        Arc::new(Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: asset_id.to_string(),
                revision: "r1".to_string(),
            },
            descriptor: None,
            active: ProviderKind::Cpu,
            text: None,
            reads: Arc::default(),
        })
    }

    /// An engine loaded for `descriptor`'s provider whose live sessions have
    /// fallen back to `active` (SPEC-0012-R64).
    #[cfg(test)]
    pub(crate) fn falling_back(
        descriptor: ActiveModelDescriptor,
        active: ProviderKind,
    ) -> Arc<dyn OcrEngine> {
        Arc::new(Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: descriptor.id.clone(),
                revision: descriptor.revision.clone(),
            },
            descriptor: Some(descriptor),
            active,
            text: None,
            reads: Arc::default(),
        })
    }
}

impl OcrEngine for StandInOcr {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn descriptor(&self) -> Option<&ActiveModelDescriptor> {
        self.descriptor.as_ref()
    }

    fn active_provider(&self) -> ProviderKind {
        self.active
    }

    fn recognize_page_detailed(
        &self,
        _image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        // A wiring test never transcribes a page; a call there would be a bug
        // in the test, and a typed cancellation is the honest answer.
        let text = self.text.ok_or(InferError::Cancelled)?;
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(OcrPageText {
            text: text.into(),
            mean_confidence: Some(0.92),
            lines: Vec::new(),
            stage_timings: None,
        })
    }
}
