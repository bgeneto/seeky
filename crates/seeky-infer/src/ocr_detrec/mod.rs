//! Detection + recognition OCR on ONNX Runtime: the CPU default tier's
//! [`OcrEngine`] (SPEC-0009-R2, R7, R8, R9, R29; ADR-0049).
//!
//! A page is bounded, run through the DB text detector, cut into line crops
//! in reading order, and each crop is recognized with greedy CTC decoding.
//! Every size, threshold, tensor name, and the character dictionary come from
//! the model manifest (P8). Spans carry counts only, never page content.

mod detect;
mod raster;
mod recognize;

use crate::Result;
use crate::session::{NamedTensor, SessionRunner};
use detect::{Quad, bounded_page_size, boxes_from_map, detector_input_size, distance};
use raster::Raster;
pub(crate) use recognize::CharacterTable;
use recognize::line_widths;
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ColorSpace, ComponentIo, CtcRecognizerSpec, DbDetectorSpec,
    ImageErrorReason, ImageInput, ImagePreprocessingSpec, InferError, OcrCapabilityIdentity,
    OcrEngine, OcrLine, OcrPageText, ProviderKind, TensorRole,
};
use std::sync::Mutex;

/// One graph with its declared I/O, preprocessing, and session.
pub(crate) struct OcrStage {
    pub io: ComponentIo,
    pub preprocessing: ImagePreprocessingSpec,
    pub session: Box<dyn SessionRunner>,
}

/// The loaded detector + recognizer pair of one OCR family (R2).
pub(crate) struct DetRecOcrEngine {
    identity: OcrCapabilityIdentity,
    descriptor: ActiveModelDescriptor,
    languages: Vec<String>,
    det_io: ComponentIo,
    det_pre: ImagePreprocessingSpec,
    det_spec: DbDetectorSpec,
    det: Mutex<Box<dyn SessionRunner>>,
    rec_io: ComponentIo,
    rec_pre: ImagePreprocessingSpec,
    rec_spec: CtcRecognizerSpec,
    rec: Mutex<Box<dyn SessionRunner>>,
    table: CharacterTable,
}

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

fn tensor_name(io: &[seeky_core::TensorSpec], role: TensorRole) -> Result<&str> {
    io.iter()
        .find(|tensor| tensor.role == role)
        .map(|tensor| tensor.name.as_str())
        .ok_or_else(|| InferError::ShapeMismatch {
            expected: format!("{role:?} tensor"),
            got: "none".to_string(),
        })
}

impl DetRecOcrEngine {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        identity: OcrCapabilityIdentity,
        descriptor: ActiveModelDescriptor,
        languages: Vec<String>,
        det: OcrStage,
        det_spec: DbDetectorSpec,
        rec: OcrStage,
        rec_spec: CtcRecognizerSpec,
        table: CharacterTable,
    ) -> Self {
        Self {
            identity,
            descriptor,
            languages,
            det_io: det.io,
            det_pre: det.preprocessing,
            det_spec,
            det: Mutex::new(det.session),
            rec_io: rec.io,
            rec_pre: rec.preprocessing,
            rec_spec,
            rec: Mutex::new(rec.session),
            table,
        }
    }

    /// Decode the input into a raster in the detector's channel order.
    fn page_raster(&self, image: ImageInput<'_>) -> Result<Raster> {
        let decoded = crate::vision::decode(image)?;
        let (width, height) = (decoded.width() as usize, decoded.height() as usize);
        let mut raster =
            Raster::new(width, height, decoded.into_raw()).ok_or(InferError::InvalidImage {
                reason: ImageErrorReason::Malformed,
            })?;
        if self.det_pre.color_space == ColorSpace::Bgr {
            raster.swap_red_blue();
        }
        Ok(raster)
    }

    fn run(
        &self,
        session: &Mutex<Box<dyn SessionRunner>>,
        io: &ComponentIo,
        output_role: TensorRole,
        input: &NamedTensor,
    ) -> Result<NamedTensor> {
        let outputs = {
            let mut session = session
                .lock()
                .map_err(|_| poisoned(self.descriptor.provider))?;
            session.run(std::slice::from_ref(input), &io.outputs)?
        };
        let name = tensor_name(&io.outputs, output_role)?;
        outputs
            .into_iter()
            .find(|tensor| tensor.name == name)
            .ok_or_else(|| InferError::ShapeMismatch {
                expected: format!("{output_role:?} output"),
                got: "none".to_string(),
            })
    }

    /// Line quads of a bounded page, in reading order.
    fn detect(&self, page: &Raster) -> Result<Vec<Quad>> {
        let Some((width, height)) = detector_input_size(
            page.width,
            page.height,
            self.det_pre.width,
            self.det_pre.resize_policy,
            &self.det_spec,
        ) else {
            return Ok(Vec::new());
        };
        // An extreme aspect ratio can ask the limit rule for a huge tensor;
        // the decode pixel budget bounds it (typed, never an allocation).
        pixel_budget(width, height)?;
        let resized = page.resize_bilinear(width, height);
        let (shape, values) = resized.to_tensor(&self.det_pre, width)?;
        let input = NamedTensor::f32(
            tensor_name(&self.det_io.inputs, TensorRole::PixelValues)?,
            shape,
            values,
        );
        let map = self.run(&self.det, &self.det_io, TensorRole::Boxes, &input)?;
        let values = map.f32_values()?;
        let (map_height, map_width) = match map.shape.as_slice() {
            [.., h, w] => (*h, *w),
            _ => (0, 0),
        };
        if map_width * map_height != values.len() || map_width == 0 {
            return Err(InferError::ShapeMismatch {
                expected: "[1, 1, H, W] probability map".to_string(),
                got: format!("{:?}", map.shape),
            });
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err(InferError::NonFiniteOutput);
        }
        Ok(boxes_from_map(
            values,
            map_width,
            map_height,
            page.width,
            page.height,
            &self.det_spec,
        ))
    }

    /// Recognize one line crop; `None` when the crop is degenerate.
    fn recognize_line(&self, page: &Raster, quad: &Quad) -> Result<Option<(String, f64)>> {
        let width = distance(quad[0], quad[1])
            .max(distance(quad[2], quad[3]))
            .trunc() as usize;
        let height = distance(quad[0], quad[3])
            .max(distance(quad[1], quad[2]))
            .trunc() as usize;
        let Some(mut crop) = page.perspective_crop(quad, width, height) else {
            return Ok(None);
        };
        if crop.height as f64 / crop.width as f64 >= f64::from(self.det_spec.rotate_tall_crop_ratio)
        {
            crop = crop.rotate_ccw();
        }
        if self.rec_pre.color_space != self.det_pre.color_space {
            crop.swap_red_blue();
        }
        let (resized, padded) = line_widths(
            crop.width,
            crop.height,
            self.rec_pre.height,
            self.rec_pre.width,
        );
        let line = crop.resize_bilinear(resized, self.rec_pre.height as usize);
        let (shape, values) = line.to_tensor(&self.rec_pre, padded)?;
        let input = NamedTensor::f32(
            tensor_name(&self.rec_io.inputs, TensorRole::PixelValues)?,
            shape,
            values,
        );
        let logits = self.run(
            &self.rec,
            &self.rec_io,
            TensorRole::RecognitionLogits,
            &input,
        )?;
        let classes = logits.shape.last().copied().unwrap_or(0);
        let decoded = self.table.decode(logits.f32_values()?, classes)?;
        Ok(Some(decoded))
    }
}

impl OcrEngine for DetRecOcrEngine {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn descriptor(&self) -> Option<&ActiveModelDescriptor> {
        Some(&self.descriptor)
    }

    fn supported_languages(&self) -> &[String] {
        &self.languages
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrPageText> {
        // R29: the span records the model and counts, never text or pixels.
        let span = tracing::info_span!(
            "infer.ocr.page",
            model_id = %self.descriptor.id,
            boxes = tracing::field::Empty,
            lines = tracing::field::Empty,
        );
        let _entered = span.enter();
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        let mut page = self.page_raster(image)?;
        if let Some((width, height)) = bounded_page_size(page.width, page.height, &self.det_spec) {
            if width == 0 || height == 0 {
                return Err(InferError::InvalidImage {
                    reason: ImageErrorReason::UnsupportedLayout,
                });
            }
            pixel_budget(width, height)?;
            page = page.resize_bilinear(width, height);
        }
        let quads = self.detect(&page)?;
        span.record("boxes", quads.len());
        let min_score = f64::from(self.rec_spec.min_line_score);
        let mut lines = Vec::with_capacity(quads.len());
        for quad in &quads {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            let Some((text, score)) = self.recognize_line(&page, quad)? else {
                continue;
            };
            if text.trim().is_empty() || score < min_score {
                continue;
            }
            lines.push(OcrLine {
                text,
                confidence: Some(score as f32),
            });
        }
        span.record("lines", lines.len());
        let mean_confidence = if lines.is_empty() {
            None
        } else {
            let sum: f64 = lines
                .iter()
                .filter_map(|line| line.confidence)
                .map(f64::from)
                .sum();
            Some((sum / lines.len() as f64) as f32)
        };
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(OcrPageText {
            text,
            lines,
            mean_confidence,
        })
    }
}

fn pixel_budget(width: usize, height: usize) -> Result<()> {
    let side = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    crate::vision::check_pixel_budget(side(width), side(height))
}

/// The debug-only `SEEKY_OCR_DIR` development override, mirroring
/// `SEEKY_MODEL_DIR`: a release build never honours it (SPEC-0013-R22).
#[must_use]
pub fn dev_ocr_dir_override() -> Option<std::path::PathBuf> {
    ocr_dir_override(std::env::var_os("SEEKY_OCR_DIR"), cfg!(debug_assertions))
}

fn ocr_dir_override(value: Option<std::ffi::OsString>, allow: bool) -> Option<std::path::PathBuf> {
    if !allow {
        return None;
    }
    value.map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests;
