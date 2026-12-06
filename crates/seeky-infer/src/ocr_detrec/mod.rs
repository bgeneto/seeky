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
    OcrEngine, OcrLine, OcrPageText, OcrStageTimings, ProviderKind, TensorRole,
};
use std::sync::Mutex;
use std::time::Instant;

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
    /// Lines per recognizer call (plan S4.3); `1` disables batching.
    rec_batch_limit: usize,
}

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

/// Environment knob for the recognizer micro-batch ceiling.
///
/// `OCR_REC_MAX_BATCH=1` disables line batching, which is the rollback
/// affordance of plan S4.3 for a page whose batching changes CER.
pub(crate) const OCR_REC_MAX_BATCH_ENV: &str = "OCR_REC_MAX_BATCH";
/// Padding bucket of a batched recognizer input, in pixels (plan S4.3).
const REC_WIDTH_BUCKET: usize = 32;
/// Widest-to-narrowest padded width one batch may span.
///
/// Without it a page holding one very wide line would pad every narrow line up
/// to that width, which costs frames and can hurt recognition (plan S4.3).
const REC_BATCH_WIDTH_RATIO: usize = 2;

/// One line crop prepared for the recognizer, before batching.
struct PreparedLine {
    /// The resized line image, in the recognizer's channel order.
    image: Raster,
    /// Padded width the line's own aspect ratio asks for, before bucketing.
    padded: usize,
}

/// Lines the recognizer may see in one call (plan S4.3).
///
/// `knob` is `OCR_REC_MAX_BATCH`: a positive integer replaces the ceiling, and
/// `1` disables batching.
fn rec_batch_limit(provider: ProviderKind, knob: Option<&str>) -> usize {
    if let Some(limit) = knob
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|limit| *limit > 0)
    {
        return limit;
    }
    match provider {
        ProviderKind::WebGpu if cfg!(target_os = "windows") => 1,
        ProviderKind::WebGpu => 16,
        _ => 4,
    }
}

/// Width-bucketed micro-batches of `lines`, in width order (plan S4.3).
///
/// Sorting by width means a batch pads to a bucket near its own widest line
/// instead of the page's; the ratio bound keeps one extreme line from padding
/// the narrow ones it was sorted next to.
fn line_batches(lines: &[PreparedLine], limit: usize) -> Vec<Vec<usize>> {
    let limit = limit.max(1);
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|index| (lines[*index].padded, *index));
    let mut batches: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for index in order {
        let width = lines[index].padded.max(1);
        let widest = current
            .iter()
            .map(|candidate| lines[*candidate].padded.max(1))
            .chain(std::iter::once(width))
            .max()
            .unwrap_or(width);
        let narrowest = current
            .iter()
            .map(|candidate| lines[*candidate].padded.max(1))
            .chain(std::iter::once(width))
            .min()
            .unwrap_or(width);
        if !current.is_empty()
            && (current.len() >= limit || widest > narrowest.saturating_mul(REC_BATCH_WIDTH_RATIO))
        {
            batches.push(std::mem::take(&mut current));
        }
        current.push(index);
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

/// The padded width of one batch: its widest line, rounded up to the bucket.
fn batch_width(lines: &[PreparedLine], batch: &[usize]) -> usize {
    let widest = batch
        .iter()
        .map(|index| lines[*index].padded.max(1))
        .max()
        .unwrap_or(1);
    widest.div_ceil(REC_WIDTH_BUCKET) * REC_WIDTH_BUCKET
}

/// One page's recognizer: its session, component I/O, recipe, class table, and
/// the batching ceiling the page runs at (plan S4.3).
struct Recognizer<'a> {
    session: &'a Mutex<Box<dyn SessionRunner>>,
    io: &'a ComponentIo,
    preprocessing: &'a ImagePreprocessingSpec,
    table: &'a CharacterTable,
    limit: usize,
    provider: ProviderKind,
}

/// Recognize prepared lines in width-bucketed batches (plan S4.3).
///
/// Returns one `(text, score)` per line, in input order. A batch is one
/// recognizer call: the crops are padded to the batch's bucket width and
/// stacked along the batch dimension, and each row is decoded on its own.
fn recognize_prepared(
    recognizer: &Recognizer<'_>,
    lines: &[PreparedLine],
    cancel: &CancelToken,
) -> Result<Vec<(String, f64)>> {
    let Recognizer {
        session,
        io,
        preprocessing,
        table,
        limit,
        provider,
    } = *recognizer;
    let mut decoded: Vec<Option<(String, f64)>> = vec![None; lines.len()];
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let name = tensor_name(&io.inputs, TensorRole::PixelValues)?.to_string();
    let logits_name = tensor_name(&io.outputs, TensorRole::RecognitionLogits)?.to_string();
    for batch in line_batches(lines, limit) {
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        let width = batch_width(lines, &batch);
        let mut shape: Vec<usize> = Vec::new();
        let mut values: Vec<f32> = Vec::new();
        for index in &batch {
            let (line_shape, line_values) = lines[*index].image.to_tensor(preprocessing, width)?;
            if shape.is_empty() {
                shape = line_shape;
            } else if line_shape != shape {
                return Err(InferError::ShapeMismatch {
                    expected: format!("{shape:?}"),
                    got: format!("{line_shape:?}"),
                });
            }
            values.extend_from_slice(&line_values);
        }
        if shape.is_empty() {
            continue;
        }
        if shape.is_empty() {
            return Err(InferError::ShapeMismatch {
                expected: "[batch, ...] pixel tensor".to_string(),
                got: "scalar".to_string(),
            });
        }
        let mut batched = shape.clone();
        batched[0] = batch.len();
        let input = NamedTensor::f32(&name, batched, values);
        let logits = {
            let mut session = session.lock().map_err(|_| poisoned(provider))?;
            session.run(std::slice::from_ref(&input), &io.outputs)?
        };
        let recognition = logits
            .into_iter()
            .find(|tensor| tensor.name == logits_name)
            .ok_or_else(|| InferError::ShapeMismatch {
                expected: "RecognitionLogits output".to_string(),
                got: "none".to_string(),
            })?;
        let rows = recognition.shape.first().copied().unwrap_or(0);
        let frames = recognition.shape.get(1).copied().unwrap_or(0);
        let classes = recognition.shape.last().copied().unwrap_or(0);
        if rows != batch.len() || frames == 0 || classes == 0 {
            return Err(InferError::ShapeMismatch {
                expected: format!("[{} , frames, classes] logits", batch.len()),
                got: format!("{:?}", recognition.shape),
            });
        }
        let stride = frames * classes;
        let logits = recognition.f32_values()?;
        if logits.len() != rows.saturating_mul(stride) {
            return Err(InferError::ShapeMismatch {
                expected: (rows * stride).to_string(),
                got: logits.len().to_string(),
            });
        }
        for (row, index) in batch.iter().enumerate() {
            let start = row * stride;
            decoded[*index] = Some(table.decode(&logits[start..start + stride], classes)?);
        }
    }
    decoded
        .into_iter()
        .map(|line| {
            line.ok_or_else(|| InferError::ShapeMismatch {
                expected: "one decoded line per crop".to_string(),
                got: "missing line".to_string(),
            })
        })
        .collect()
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
        let provider = descriptor.provider;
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
            rec_batch_limit: rec_batch_limit(
                provider,
                std::env::var(OCR_REC_MAX_BATCH_ENV).ok().as_deref(),
            ),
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

    /// Crop every detected line once, in reading order (plan S4.3).
    ///
    /// Everything that depends on one quad only — the perspective warp, the
    /// tall-crop rotation, the channel order, the width the recognizer's aspect
    /// ratio asks for — happens here, so the recognition loop below is pure
    /// batching.
    fn prepare_lines(&self, page: &Raster, quads: &[Quad]) -> Result<Vec<PreparedLine>> {
        let mut prepared = Vec::with_capacity(quads.len());
        for quad in quads {
            let width = distance(quad[0], quad[1])
                .max(distance(quad[2], quad[3]))
                .trunc() as usize;
            let height = distance(quad[0], quad[3])
                .max(distance(quad[1], quad[2]))
                .trunc() as usize;
            let Some(mut crop) = page.perspective_crop(quad, width, height) else {
                continue;
            };
            if crop.height as f64 / crop.width as f64
                >= f64::from(self.det_spec.rotate_tall_crop_ratio)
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
            let image = crop.resize_bilinear(resized, self.rec_pre.height as usize);
            prepared.push(PreparedLine { image, padded });
        }
        Ok(prepared)
    }

    /// Lines per recognizer call (plan S4.3).
    fn rec_batch_limit(&self) -> usize {
        self.rec_batch_limit
    }

    /// Probe both the detector (`det`) and recognizer (`rec`) sessions with
    /// tiny synthetic inputs on load (SPEC-0012-R7).
    ///
    /// Execution providers such as WebGPU/Dawn compile compute shaders lazily
    /// on the first `session.run()`. Probing a blank page through
    /// `recognize_page` alone only exercises `det` (which returns zero boxes),
    /// leaving a broken `rec` session undetected until background OCR runs on a
    /// real page (where Dawn's `BindGroup` can crash on a null `WGPUBuffer`).
    pub(crate) fn probe_sessions(&self) -> Result<()> {
        let blank_bytes = vec![255u8; 32 * 32 * 3];
        let page = self.page_raster(ImageInput::Rgb8 {
            width: 32,
            height: 32,
            bytes: &blank_bytes,
        })?;
        let _ = self.detect(&page)?;
        let rec_height = usize::try_from(self.rec_pre.height.max(1)).unwrap_or(48);
        let rec_width = usize::try_from(self.rec_pre.width.max(320)).unwrap_or(320);
        let crop_bytes = vec![255u8; rec_width * rec_height * 3];
        let crop =
            Raster::new(rec_width, rec_height, crop_bytes).ok_or(InferError::InvalidImage {
                reason: ImageErrorReason::UnsupportedLayout,
            })?;
        let (shape, values) = crop.to_tensor(&self.rec_pre, rec_width)?;
        let name = tensor_name(&self.rec_io.inputs, TensorRole::PixelValues)?;
        let input = NamedTensor::f32(name, shape, values);
        let mut session = self
            .rec
            .lock()
            .map_err(|_| poisoned(self.descriptor.provider))?;
        let _ = session.run(std::slice::from_ref(&input), &self.rec_io.outputs)?;
        Ok(())
    }
}

impl OcrEngine for DetRecOcrEngine {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn descriptor(&self) -> Option<&ActiveModelDescriptor> {
        Some(&self.descriptor)
    }

    /// CPU once either session fell back at run time, so diagnostics never
    /// report a WebGPU OCR engine that is serving on CPU (SPEC-0012-R62).
    fn active_provider(&self) -> ProviderKind {
        if self.descriptor.provider == ProviderKind::Cpu {
            return ProviderKind::Cpu;
        }
        let fell_back = |session: &Mutex<Box<dyn SessionRunner>>| {
            session
                .lock()
                .is_ok_and(|session| session.serving_cpu_fallback())
        };
        if fell_back(&self.det) || fell_back(&self.rec) {
            return ProviderKind::Cpu;
        }
        self.descriptor.provider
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
        let page_started = Instant::now();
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
        let detection_started = Instant::now();
        let quads = self.detect(&page)?;
        let detection = detection_started.elapsed();
        span.record("boxes", quads.len());
        let recognition_started = Instant::now();
        let prepared = self.prepare_lines(&page, &quads)?;
        let min_score = f64::from(self.rec_spec.min_line_score);
        let recognized = recognize_prepared(
            &Recognizer {
                session: &self.rec,
                io: &self.rec_io,
                preprocessing: &self.rec_pre,
                table: &self.table,
                limit: self.rec_batch_limit(),
                provider: self.descriptor.provider,
            },
            &prepared,
            cancel,
        )?;
        let recognition = recognition_started.elapsed();
        let mut lines = Vec::with_capacity(recognized.len());
        for (text, score) in recognized {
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
            stage_timings: Some(OcrStageTimings {
                detection,
                recognition,
                page: page_started.elapsed(),
            }),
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
