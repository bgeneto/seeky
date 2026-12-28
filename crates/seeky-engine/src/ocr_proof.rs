//! The proof that a new OCR pack works on this computer, asked before the record
//! names it (SPEC-0013-R49, ADR-0131 decision 2).

use crate::{EngineError, Result};
use seeky_core::{InferError, OcrEngine};
use seeky_provision::Proof;
use std::path::Path;
use std::sync::Arc;

/// Loads the OCR pack of a folder. A test puts made-up packs here.
#[doc(hidden)]
pub type OpenOcrPack = Arc<
    dyn Fn(&Path) -> std::result::Result<Arc<dyn OcrEngine>, InferError> + Send + Sync + 'static,
>;

/// Why a pack did not read the page.
enum Failed {
    Memory,
    Other,
}

/// Whether the pack in `new` may take the place of the one in `installed`.
/// `open` loads a pack on the processor.
pub(crate) fn prove(
    open: impl Fn(&Path) -> Result<Arc<dyn OcrEngine>>,
    new: &Path,
    installed: &Path,
) -> Proof {
    let proof = match read_the_page(&open, new) {
        Ok(()) => Proof::Works,
        Err(Failed::Memory) => Proof::CannotTell,
        // The control: where the pack in use cannot read the page either, the
        // computer is at fault. Where it can, the new one gets a second try: ONNX
        // Runtime does not say that memory ran out, and a shortage passes.
        Err(Failed::Other) => match read_the_page(&open, installed) {
            Ok(()) => match read_the_page(&open, new) {
                Ok(()) => Proof::Works,
                Err(Failed::Memory) => Proof::CannotTell,
                Err(Failed::Other) => Proof::Broken,
            },
            Err(_) => Proof::CannotTell,
        },
    };
    tracing::info!(?proof, "proved a new OCR pack");
    proof
}

/// Load the pack, read the page of the speed test, and free the engine.
fn read_the_page(
    open: &impl Fn(&Path) -> Result<Arc<dyn OcrEngine>>,
    folder: &Path,
) -> std::result::Result<(), Failed> {
    let read =
        open(folder).and_then(|engine| Ok(seeky_infer::reads_speed_test_page(engine.as_ref())?));
    match read {
        Ok(true) => Ok(()),
        Err(EngineError::Inference(InferError::Io(std::io::ErrorKind::OutOfMemory))) => {
            Err(Failed::Memory)
        }
        _ => Err(Failed::Other),
    }
}

#[cfg(test)]
mod tests;
