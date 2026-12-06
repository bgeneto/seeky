//! A stand-in OCR engine for the engine-side wiring tests (plan S4.4).
//!
//! It lives under `indexing/` on purpose: the text-path inspection test forbids
//! the vision-facing names in the crate's top-level modules (SPEC-0005-R22), so
//! the engine itself never names them. A test double may, and this is where it
//! lives so a wiring test can install one without a model, a runtime, or a
//! rasterizer.

use seeky_core::{
    CancelToken, ImageInput, InferError, OcrCapabilityIdentity, OcrEngine, OcrPageText,
};
use std::sync::Arc;

/// An engine whose identity is all the lane reads (SPEC-0009-R19).
pub(crate) struct StandInOcr {
    identity: OcrCapabilityIdentity,
}

impl StandInOcr {
    /// The installed engine a capability transition hands the lane (R14).
    pub(crate) fn installed(asset_id: &str) -> Arc<dyn OcrEngine> {
        Arc::new(Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: asset_id.to_string(),
                revision: "r1".to_string(),
            },
        })
    }
}

impl OcrEngine for StandInOcr {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn recognize_page_detailed(
        &self,
        _image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        // A wiring test never transcribes a page; a call here would be a bug in
        // the test, and a typed cancellation is the honest answer.
        Err(InferError::Cancelled)
    }
}
