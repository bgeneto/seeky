//! Manifest-driven image preprocessing and the optional vision embedder
//! (`VisionEmbedder`) with lazy residency (SPEC-0005-R21–R23, ADR-0023
//! decisions 1.3 and 1.6).
//!
//! Decoding, resizing, color conversion, rescaling, mean/std normalization,
//! and tensor layout are executed here in Rust from the manifest's
//! [`ImagePreprocessingSpec`]; nothing is hardcoded. The same pipeline turns
//! raw `parity.jsonl` image bytes into the tensor a parity check compares, so
//! preprocessing drift is caught like model drift.
//!
//! Resize semantics (documented because the manifest names policies, not
//! pixel-exact behavior):
//!
//! - `exact`: resample to `width` x `height` without preserving aspect ratio.
//! - `shortest_edge`: scale so the shorter side equals `min(width, height)`.
//! - `longest_edge`: scale so the longer side equals `max(width, height)`.
//! - `letterbox`: scale to fit inside `width` x `height` preserving aspect.
//!
//! After `shortest_edge`, `longest_edge`, and `letterbox` the image is centered
//! in a `width` x `height` canvas and padded with zero pixels when the scaled
//! image does not cover it; `shortest_edge` and `longest_edge` are cropped
//! when it does.

use crate::Result;
use crate::manifest::{ParityRecord, ValidatedManifest, cosine, variant_digest};
use crate::session::{
    NamedTensor, SessionFactory, SessionLimits, SessionRunner, SessionSpec, ort_cache_path,
};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ColorSpace, ComponentIo, ImageErrorReason, ImageInput,
    ImageLayout, ImagePreprocessingSpec, InferError, InferEvent, InferEventSink, Interpolation,
    Modality, ModelVariant, ProviderKind, ResizePolicy, TaggedVector, TensorRole, VisionEmbedder,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Largest decoded image this build accepts (16 megapixels, e.g. 4096 x 4096).
///
/// A cap is required by R23 ("oversized images yield a typed error"): decoding
/// is CPU and memory expensive, so an image that large is treated as
/// unindexable rather than allowed to exhaust the process.
pub(crate) const MAX_IMAGE_PIXELS: u64 = 16_777_216;

/// Largest encoded image payload this build accepts, before decoding.
pub(crate) const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;

/// One preprocessed image tensor ready for the vision graph.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ImageTensor {
    /// Values in the declared layout, with the batch dimension of 1.
    pub values: Vec<f32>,
    /// `[1, 3, H, W]` for NCHW, `[1, H, W, 3]` for NHWC.
    pub shape: Vec<usize>,
    /// Soft-token budget copied from the spec for downstream components.
    pub token_budget: Option<u32>,
}

/// Decode one image input into an RGB8 buffer.
pub(crate) fn decode(image: ImageInput<'_>) -> Result<image::RgbImage> {
    let (width, height, pixels) = match image {
        ImageInput::Encoded { format, bytes } => {
            if bytes.is_empty() {
                return Err(InferError::InvalidImage {
                    reason: ImageErrorReason::Empty,
                });
            }
            if bytes.len() > MAX_ENCODED_BYTES {
                return Err(InferError::InvalidImage {
                    reason: ImageErrorReason::Oversized,
                });
            }
            let format = match format {
                seeky_core::EncodedImageFormat::Png => image::ImageFormat::Png,
                seeky_core::EncodedImageFormat::Jpeg => image::ImageFormat::Jpeg,
                seeky_core::EncodedImageFormat::Webp => image::ImageFormat::WebP,
            };
            // Bound the decoder before it allocates: a decompression bomb is
            // reported as `Oversized`, never allowed to exhaust memory.
            let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
            let mut limits = image::Limits::default();
            let side = u32::try_from(MAX_IMAGE_PIXELS).unwrap_or(u32::MAX);
            limits.max_image_width = Some(side);
            limits.max_image_height = Some(side);
            limits.max_alloc = Some(MAX_IMAGE_PIXELS.saturating_mul(4));
            reader.limits(limits);
            let decoded = reader.decode().map_err(|error| InferError::InvalidImage {
                reason: match error {
                    image::ImageError::Limits(_) => ImageErrorReason::Oversized,
                    _ => ImageErrorReason::Malformed,
                },
            })?;
            let rgb = decoded.to_rgb8();
            (rgb.width(), rgb.height(), rgb.into_raw())
        }
        ImageInput::Rgb8 {
            width,
            height,
            bytes,
        } => {
            let expected = u64::from(width)
                .saturating_mul(u64::from(height))
                .saturating_mul(3);
            if width == 0 || height == 0 {
                return Err(InferError::InvalidImage {
                    reason: ImageErrorReason::Empty,
                });
            }
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != expected {
                return Err(InferError::InvalidImage {
                    reason: ImageErrorReason::DimensionsMismatch,
                });
            }
            (width, height, bytes.to_vec())
        }
    };
    check_pixel_budget(width, height)?;
    image::RgbImage::from_raw(width, height, pixels).ok_or(InferError::InvalidImage {
        reason: ImageErrorReason::Malformed,
    })
}

pub(crate) fn check_pixel_budget(width: u32, height: u32) -> Result<()> {
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels == 0 {
        return Err(InferError::InvalidImage {
            reason: ImageErrorReason::Empty,
        });
    }
    if pixels > MAX_IMAGE_PIXELS {
        return Err(InferError::InvalidImage {
            reason: ImageErrorReason::Oversized,
        });
    }
    Ok(())
}

fn filter_for(interpolation: Interpolation) -> image::imageops::FilterType {
    match interpolation {
        Interpolation::Bilinear => image::imageops::FilterType::Triangle,
        Interpolation::Bicubic => image::imageops::FilterType::CatmullRom,
    }
}

/// Scale `image` so one edge reaches `target`; the other follows the aspect.
fn scale_to_edge(image: &image::RgbImage, target: u32, shortest: bool) -> (u32, u32) {
    let (width, height) = image.dimensions();
    let short_side = width.min(height).max(1);
    let long_side = width.max(height).max(1);
    let reference = if shortest { short_side } else { long_side };
    if reference == 0 || target == 0 {
        return (1, 1);
    }
    let width_scaled = u64::from(width) * u64::from(target) / u64::from(reference);
    let height_scaled = u64::from(height) * u64::from(target) / u64::from(reference);
    (
        u32::try_from(width_scaled.max(1)).unwrap_or(u32::MAX),
        u32::try_from(height_scaled.max(1)).unwrap_or(u32::MAX),
    )
}

/// Resize according to the manifest policy, always producing `width` x `height`.
fn resize(image: &image::RgbImage, spec: &ImagePreprocessingSpec) -> Result<image::RgbImage> {
    let filter = filter_for(spec.interpolation);
    let (width, height) = (spec.width, spec.height);
    check_pixel_budget(width, height)?;
    match spec.resize_policy {
        ResizePolicy::Exact => {
            if image.dimensions() == (width, height) {
                return Ok(image.clone());
            }
            Ok(image::imageops::resize(image, width, height, filter))
        }
        ResizePolicy::ShortestEdge | ResizePolicy::LongestEdge | ResizePolicy::Letterbox => {
            let (scaled_width, scaled_height) = match spec.resize_policy {
                ResizePolicy::ShortestEdge => scale_to_edge(image, width.min(height), true),
                ResizePolicy::LongestEdge => scale_to_edge(image, width.max(height), false),
                _ => {
                    // Letterbox: fit inside the target without cropping.
                    let (source_width, source_height) = image.dimensions();
                    let source_width = source_width.max(1);
                    let source_height = source_height.max(1);
                    let scale = (f64::from(width) / f64::from(source_width))
                        .min(f64::from(height) / f64::from(source_height));
                    let scaled_width = (f64::from(source_width) * scale).round().max(1.0);
                    let scaled_height = (f64::from(source_height) * scale).round().max(1.0);
                    (
                        u32::try_from(scaled_width as u64).unwrap_or(u32::MAX),
                        u32::try_from(scaled_height as u64).unwrap_or(u32::MAX),
                    )
                }
            };
            let scaled_width = scaled_width.max(1);
            let scaled_height = scaled_height.max(1);
            let scaled = if image.dimensions() == (scaled_width, scaled_height) {
                image.clone()
            } else {
                image::imageops::resize(image, scaled_width, scaled_height, filter)
            };
            Ok(place_on_canvas(&scaled, width, height))
        }
    }
}

/// Center `image` in a `width` x `height` canvas: crop or pad with zeros.
fn place_on_canvas(image: &image::RgbImage, width: u32, height: u32) -> image::RgbImage {
    let mut canvas = image::RgbImage::new(width, height);
    let (source_width, source_height) = image.dimensions();
    let copy_width = source_width.min(width);
    let copy_height = source_height.min(height);
    let source_x = (source_width - copy_width) / 2;
    let source_y = (source_height - copy_height) / 2;
    let target_x = (width - copy_width) / 2;
    let target_y = (height - copy_height) / 2;
    for y in 0..copy_height {
        for x in 0..copy_width {
            let pixel = image.get_pixel(source_x + x, source_y + y);
            canvas.put_pixel(target_x + x, target_y + y, *pixel);
        }
    }
    canvas
}

/// Run the manifest's preprocessing recipe on one image.
///
/// # Errors
///
/// `InvalidImage` for empty, malformed, oversized, mismatched, or unsupported
/// input; never a panic (R23).
pub(crate) fn preprocess(
    spec: &ImagePreprocessingSpec,
    image: ImageInput<'_>,
) -> Result<ImageTensor> {
    if !spec.rescale_factor.is_finite()
        || spec.rescale_factor <= 0.0
        || spec.mean.iter().any(|value| !value.is_finite())
        || spec
            .std
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        || spec.width == 0
        || spec.height == 0
    {
        return Err(InferError::InvalidImage {
            reason: ImageErrorReason::UnsupportedLayout,
        });
    }
    let decoded = decode(image)?;
    let resized = resize(&decoded, spec)?;
    let (width, height) = resized.dimensions();
    let mut values = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for pixel in resized.pixels() {
        let (red, green, blue) = match spec.color_space {
            ColorSpace::Rgb => (pixel[0], pixel[1], pixel[2]),
            ColorSpace::Bgr => (pixel[2], pixel[1], pixel[0]),
        };
        for (channel, byte) in [red, green, blue].into_iter().enumerate() {
            let rescaled = f32::from(byte) * spec.rescale_factor;
            values.push((rescaled - spec.mean[channel]) / spec.std[channel]);
        }
    }
    let shape = match spec.layout {
        ImageLayout::Nchw => vec![1, 3, height as usize, width as usize],
        ImageLayout::Nhwc => vec![1, height as usize, width as usize, 3],
    };
    if spec.layout == ImageLayout::Nchw {
        values = to_nchw(&values, width, height);
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err(InferError::NonFiniteOutput);
    }
    Ok(ImageTensor {
        values,
        shape,
        token_budget: spec.token_budget,
    })
}

/// Reorder interleaved RGB triplets into channel-major NCHW order.
fn to_nchw(interleaved: &[f32], width: u32, height: u32) -> Vec<f32> {
    let pixels = (width as usize) * (height as usize);
    let mut values = Vec::with_capacity(pixels * 3);
    for channel in 0..3 {
        for index in 0..pixels {
            values.push(interleaved[index * 3 + channel]);
        }
    }
    values
}

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

/// Smallest set of inputs a vision session needs to run one batch.
fn build_pixels_input(
    input: &seeky_core::TensorSpec,
    tensors: &[ImageTensor],
) -> Result<NamedTensor> {
    let batch = tensors.len();
    let first = tensors.first().ok_or(InferError::InvalidImage {
        reason: ImageErrorReason::Empty,
    })?;
    let per_image = first.values.len();
    let mut values = Vec::with_capacity(batch * per_image);
    for tensor in tensors {
        if tensor.values.len() != per_image || tensor.shape[1..] != first.shape[1..] {
            return Err(InferError::ShapeMismatch {
                expected: format!("{:?}", first.shape),
                got: format!("{:?}", tensor.shape),
            });
        }
        values.extend_from_slice(&tensor.values);
    }
    let mut shape = first.shape.clone();
    shape[0] = batch;
    Ok(NamedTensor::f32(&input.name, shape, values))
}

/// One lazily loaded vision embedder (SPEC-0005-R21, R22).
pub(crate) struct OrtVisionEmbedder {
    descriptor: ActiveModelDescriptor,
    spec: ImagePreprocessingSpec,
    io: ComponentIo,
    manifest: ValidatedManifest,
    component: String,
    variant: ModelVariant,
    provider: ProviderKind,
    factory: Arc<dyn SessionFactory>,
    events: Arc<dyn InferEventSink>,
    cache_dir: PathBuf,
    limits: SessionLimits,
    truncation: Option<u32>,
    session: Mutex<Option<Box<dyn SessionRunner>>>,
}

impl OrtVisionEmbedder {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        descriptor: ActiveModelDescriptor,
        spec: ImagePreprocessingSpec,
        io: ComponentIo,
        manifest: ValidatedManifest,
        component: String,
        variant: ModelVariant,
        provider: ProviderKind,
        factory: Arc<dyn SessionFactory>,
        events: Arc<dyn InferEventSink>,
        cache_dir: PathBuf,
        limits: SessionLimits,
        truncation: Option<u32>,
        session: Box<dyn SessionRunner>,
    ) -> Self {
        Self {
            descriptor,
            spec,
            io,
            manifest,
            component,
            variant,
            provider,
            factory,
            events,
            cache_dir,
            limits,
            truncation,
            session: Mutex::new(Some(session)),
        }
    }

    /// Run `call` with a session, reloading lazily after an explicit unload.
    fn with_session<T>(&self, call: impl FnOnce(&mut dyn SessionRunner) -> Result<T>) -> Result<T> {
        let mut guard = self.session.lock().map_err(|_| poisoned(self.provider))?;
        if guard.is_none() {
            let spec = vision_session_spec(
                &self.manifest,
                &self.cache_dir,
                &self.variant,
                self.provider,
                self.limits,
            )?;
            *guard = Some(self.factory.create(&spec)?);
        }
        let runner = guard.as_mut().ok_or_else(|| poisoned(self.provider))?;
        call(runner.as_mut())
    }

    fn embed_batch(&self, tensors: &[ImageTensor]) -> Result<Vec<Vec<f32>>> {
        let pixel_input = self
            .io
            .inputs
            .iter()
            .find(|tensor| tensor.role == TensorRole::PixelValues)
            .ok_or(InferError::ManifestInvalid {
                reason: seeky_core::ManifestViolation::TensorRole,
                field: "components.io.inputs",
            })?;
        let pixels = build_pixels_input(pixel_input, tensors)?;
        let batch = tensors.len();
        let outputs = self
            .with_session(|runner| runner.run(std::slice::from_ref(&pixels), &self.io.outputs))?;
        let embedding = outputs
            .iter()
            .find(|tensor| {
                self.io
                    .outputs
                    .iter()
                    .any(|spec| spec.name == tensor.name && spec.role == TensorRole::Embeddings)
            })
            .or_else(|| outputs.first())
            .ok_or(InferError::ShapeMismatch {
                expected: "embeddings".to_string(),
                got: "none".to_string(),
            })?;
        postprocess_vision(embedding, &self.io, batch, self.truncation)
    }

    fn tagged(&self, values: Vec<f32>) -> TaggedVector {
        TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Image,
            values,
        }
    }

    /// Parity-on-load over raw image bytes (R23).
    pub(crate) fn parity(&self, records: &[ParityRecord], tolerance: f64) -> Result<f64> {
        let mut mean = 0.0;
        let mut count = 0.0;
        let mut worst: Option<f64> = None;
        for record in records {
            let ParityRecord::Image { expected, .. } = record else {
                continue;
            };
            let tensor = preprocess(&self.spec, record.image_input()?)?;
            let mut rows = self.embed_batch(std::slice::from_ref(&tensor))?;
            let vector = rows.pop().ok_or(InferError::ParityFailed {
                provider: self.provider,
                measured: 0.0,
                required: tolerance,
            })?;
            let similarity = cosine(&vector, expected).ok_or(InferError::ParityFailed {
                provider: self.provider,
                measured: 0.0,
                required: tolerance,
            })?;
            mean += similarity;
            count += 1.0;
            worst = Some(worst.map_or(similarity, |value: f64| value.min(similarity)));
        }
        if count == 0.0 {
            return Err(InferError::ManifestInvalid {
                reason: seeky_core::ManifestViolation::ParityInvariant,
                field: "parity",
            });
        }
        let mean = mean / count;
        if let Some(worst) = worst
            && (mean < tolerance || worst < tolerance - 0.02)
        {
            return Err(InferError::ParityFailed {
                provider: self.provider,
                measured: mean.min(worst),
                required: tolerance,
            });
        }
        Ok(mean)
    }
}

impl VisionEmbedder for OrtVisionEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        self.descriptor.dimension.unwrap_or(0)
    }

    fn embed_image_query(&self, image: ImageInput<'_>) -> Result<TaggedVector> {
        let _span = tracing::info_span!(
            "infer.vision.embed",
            model_id = %self.descriptor.id,
            workload = "query"
        )
        .entered();
        let tensor = {
            let _preprocess = tracing::info_span!("infer.vision.preprocess").entered();
            preprocess(&self.spec, image)?
        };
        let mut rows = self.embed_batch(std::slice::from_ref(&tensor))?;
        let values = rows.pop().ok_or(InferError::ShapeMismatch {
            expected: "one vector".to_string(),
            got: "none".to_string(),
        })?;
        Ok(self.tagged(values))
    }

    fn embed_images(
        &self,
        images: &[ImageInput<'_>],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>> {
        if images.is_empty() {
            return Ok(Vec::new());
        }
        if cancel.is_cancelled() {
            return Err(InferError::Cancelled);
        }
        let _span = tracing::info_span!(
            "infer.vision.embed",
            model_id = %self.descriptor.id,
            workload = "indexing",
            batch_size = images.len()
        )
        .entered();
        let mut tensors = Vec::with_capacity(images.len());
        for image in images {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            tensors.push(preprocess(&self.spec, *image)?);
        }
        let rows = self.embed_batch(&tensors)?;
        Ok(rows.into_iter().map(|values| self.tagged(values)).collect())
    }

    fn unload(&self) {
        // Drop the ORT session immediately so model RSS is released; a later
        // vision call reloads lazily from the verified manifest (ADR-0023
        // decision 1.6).
        if let Ok(mut session) = self.session.lock() {
            *session = None;
        }
        self.events.emit(InferEvent::VisionComponentUnloaded {
            model_id: self.descriptor.id.clone(),
            revision: self.descriptor.revision.clone(),
        });
        tracing::info!(
            model_id = %self.descriptor.id,
            component = %self.component,
            "vision component unloaded"
        );
    }
}

/// Post-process one vision output tensor into normalized embedding rows.
fn postprocess_vision(
    tensor: &NamedTensor,
    io: &ComponentIo,
    batch: usize,
    truncation: Option<u32>,
) -> Result<Vec<Vec<f32>>> {
    let data = tensor.f32_values()?;
    if data.iter().any(|value| !value.is_finite()) {
        return Err(InferError::NonFiniteOutput);
    }
    let dimension = io.dimension.unwrap_or(0) as usize;
    if tensor.shape.len() != 2 || tensor.shape[0] < batch || tensor.shape[1] != dimension {
        return Err(InferError::ShapeMismatch {
            expected: format!("[{batch}, {dimension}]"),
            got: format!("{:?}", tensor.shape),
        });
    }
    let mut rows = Vec::with_capacity(batch);
    for row in 0..batch {
        rows.push(data[row * dimension..(row + 1) * dimension].to_vec());
    }
    crate::embedder::finish_rows(&mut rows, io, truncation)?;
    Ok(rows)
}

/// Session spec of one vision variant.
fn vision_session_spec(
    manifest: &ValidatedManifest,
    cache_dir: &std::path::Path,
    variant: &ModelVariant,
    provider: ProviderKind,
    limits: SessionLimits,
) -> Result<SessionSpec> {
    let primary = variant
        .files
        .iter()
        .find(|file| file.path.ends_with(".onnx") && !file.path.ends_with(".onnx.data"))
        .ok_or(InferError::MissingAsset {
            kind: seeky_core::AssetKind::ModelWeights,
        })?;
    Ok(SessionSpec {
        provider,
        workload: seeky_core::Workload::Query,
        precision: variant.precision,
        file: manifest.asset_path(&primary.path),
        intra_op_threads: limits.intra_op_threads,
        inter_op_threads: limits.inter_op_threads,
        placement: seeky_core::ThreadPlacement::default(),
        graph_optimization: variant
            .ep_hints
            .as_ref()
            .and_then(|hints| hints.graph_optimization.clone()),
        cache_path: Some(ort_cache_path(
            cache_dir,
            &variant_digest(variant),
            &variant.variant_id,
            provider,
        )),
        shape_mode: variant.shape_mode.clone(),
        model_id: manifest.manifest().id.clone(),
        variant_id: variant.variant_id.clone(),
        shared_weights: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeFactory, FakeRunner};
    use crate::manifest::{ParityRecord, component_descriptor, inspect_manifest, variant_digest};
    use crate::session::{SessionLimits, SessionRunner};
    use crate::test_support::{
        TestDir, VISION_PIXELS, fake_image_embedding, write_multimodal_model_dir,
    };
    use seeky_core::{SessionConfig, Workload};

    fn spec() -> ImagePreprocessingSpec {
        ImagePreprocessingSpec {
            recipe_id: "test".into(),
            resize_policy: ResizePolicy::Exact,
            width: 2,
            height: 2,
            interpolation: Interpolation::Bilinear,
            color_space: ColorSpace::Rgb,
            rescale_factor: 1.0 / 255.0,
            mean: [0.5, 0.5, 0.5],
            std: [0.5, 0.5, 0.5],
            layout: ImageLayout::Nchw,
            token_budget: Some(4),
        }
    }

    // SPEC-0005-R23
    #[test]
    fn image_preprocess_matches_reference_tensor_values() {
        // 2x2 RGB: black, red, green, blue.
        let pixels = [0u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        let tensor = preprocess(
            &spec(),
            ImageInput::Rgb8 {
                width: 2,
                height: 2,
                bytes: &pixels,
            },
        )
        .expect("preprocess");
        assert_eq!(tensor.shape, vec![1, 3, 2, 2]);
        assert_eq!(tensor.token_budget, Some(4));
        let expected = [
            -1.0f32, 1.0, -1.0, -1.0, -1.0, -1.0, 1.0, -1.0, -1.0, -1.0, -1.0, 1.0,
        ];
        assert_eq!(tensor.values.len(), expected.len());
        for (value, wanted) in tensor.values.iter().zip(expected) {
            assert!((value - wanted).abs() < 1e-6, "{value} != {wanted}");
        }

        // NHWC + BGR orders the same pixel differently.
        let mut nhwc = spec();
        nhwc.layout = ImageLayout::Nhwc;
        nhwc.color_space = ColorSpace::Bgr;
        let tensor = preprocess(
            &nhwc,
            ImageInput::Rgb8 {
                width: 2,
                height: 2,
                bytes: &pixels,
            },
        )
        .expect("preprocess");
        assert_eq!(tensor.shape, vec![1, 2, 2, 3]);
        // First pixel (black) is all -1; second pixel (red) becomes B,G,R.
        assert!((tensor.values[0] + 1.0).abs() < 1e-6);
        assert!((tensor.values[3] + 1.0).abs() < 1e-6);
        assert!((tensor.values[4] + 1.0).abs() < 1e-6);
        assert!((tensor.values[5] - 1.0).abs() < 1e-6);
    }

    // SPEC-0005-R23
    #[test]
    fn letterbox_preserves_aspect_and_pads_with_zeros() {
        let pixels = vec![255u8; 4 * 2 * 3];
        let mut letterbox = spec();
        letterbox.resize_policy = ResizePolicy::Letterbox;
        letterbox.width = 4;
        letterbox.height = 4;
        letterbox.rescale_factor = 1.0;
        letterbox.mean = [0.0, 0.0, 0.0];
        letterbox.std = [1.0, 1.0, 1.0];
        let tensor = preprocess(
            &letterbox,
            ImageInput::Rgb8 {
                width: 4,
                height: 2,
                bytes: &pixels,
            },
        )
        .expect("preprocess");
        assert_eq!(tensor.shape, vec![1, 3, 4, 4]);
        // The top padded row is zero, the centered rows are 255.
        assert_eq!(&tensor.values[0..4], &[0.0, 0.0, 0.0, 0.0]);
        assert_eq!(&tensor.values[4..8], &[255.0, 255.0, 255.0, 255.0]);
    }

    // SPEC-0005-R23
    #[test]
    fn malformed_or_oversized_image_yields_typed_error() {
        let spec = spec();
        assert!(matches!(
            preprocess(
                &spec,
                ImageInput::Encoded {
                    format: seeky_core::EncodedImageFormat::Png,
                    bytes: &[],
                }
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::Empty
            })
        ));
        assert!(matches!(
            preprocess(
                &spec,
                ImageInput::Encoded {
                    format: seeky_core::EncodedImageFormat::Png,
                    bytes: b"not a png at all",
                }
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::Malformed
            })
        ));
        assert!(matches!(
            preprocess(
                &spec,
                ImageInput::Rgb8 {
                    width: 2,
                    height: 2,
                    bytes: &[0, 0, 0],
                }
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::DimensionsMismatch
            })
        ));
        assert!(matches!(
            preprocess(
                &spec,
                ImageInput::Rgb8 {
                    width: 0,
                    height: 2,
                    bytes: &[],
                }
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::Empty
            })
        ));
        // A target tensor above the pixel cap is refused before allocation.
        let mut huge = spec;
        huge.width = 5000;
        huge.height = 5000;
        assert!(matches!(
            preprocess(
                &huge,
                ImageInput::Rgb8 {
                    width: 2,
                    height: 2,
                    bytes: &VISION_PIXELS,
                }
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::Oversized
            })
        ));
    }

    /// Build a loaded vision embedder around one fake session.
    fn vision(dir: &TestDir, session: Box<dyn SessionRunner>) -> OrtVisionEmbedder {
        let model_dir = write_multimodal_model_dir(dir, "model", true);
        let manifest = inspect_manifest(&model_dir, false).expect("manifest");
        let component = manifest.component("vision").expect("vision").clone();
        let variant = component.variants[0].clone();
        let descriptor = component_descriptor(
            manifest.manifest(),
            &component,
            &variant,
            ProviderKind::Cpu,
            &SessionConfig::default(),
            variant_digest(&variant),
        )
        .expect("descriptor");
        let factory = std::sync::Arc::new(FakeFactory::new(|_| {
            Err(InferError::ProviderUnavailable {
                provider: ProviderKind::Cpu,
            })
        }));
        OrtVisionEmbedder::new(
            descriptor,
            component.image_preprocessing.clone().expect("preprocess"),
            component.io.clone(),
            manifest,
            component.name.clone(),
            variant,
            ProviderKind::Cpu,
            factory,
            std::sync::Arc::new(seeky_core::NoopEventSink),
            dir.path().join("cache"),
            SessionLimits {
                intra_op_threads: 1,
                inter_op_threads: 1,
                placement: seeky_core::ThreadPlacement::default(),
            },
            None,
            session,
        )
    }

    // SPEC-0005-R23
    #[test]
    fn vision_parity_runs_from_raw_image_bytes() {
        let dir = TestDir::new("vision-parity");
        let embedder = vision(
            &dir,
            Box::new(FakeRunner::vision(ProviderKind::Cpu, Workload::Query, 8)),
        );
        let expected = fake_image_embedding(8);
        let records = vec![ParityRecord::Image {
            id: "v0".into(),
            format: "rgb8".into(),
            bytes: VISION_PIXELS.to_vec(),
            width: Some(2),
            height: Some(2),
            expected: expected.clone(),
        }];
        let measured = embedder.parity(&records, 0.99).expect("parity passes");
        assert!(measured > 0.99);

        let mismatched = vec![ParityRecord::Image {
            id: "v0".into(),
            format: "rgb8".into(),
            bytes: VISION_PIXELS.to_vec(),
            width: Some(2),
            height: Some(2),
            expected: expected.iter().map(|value| -value).collect(),
        }];
        assert!(matches!(
            embedder.parity(&mismatched, 0.99),
            Err(InferError::ParityFailed { .. })
        ));

        // A PNG parity record proves decoding runs inside the same pipeline.
        let png = png_bytes(2, 2, &VISION_PIXELS);
        let records = vec![ParityRecord::Image {
            id: "v1".into(),
            format: "png".into(),
            bytes: png,
            width: None,
            height: None,
            expected,
        }];
        embedder.parity(&records, 0.99).expect("png parity passes");
    }

    fn png_bytes(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
        let image = image::RgbImage::from_raw(width, height, rgb.to_vec()).expect("rgb image");
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("encode png");
        bytes
    }
}
